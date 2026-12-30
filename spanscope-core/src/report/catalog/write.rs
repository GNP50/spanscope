//! The pages: one report for each case, and the one that lists them.

use super::files::{Files, Issue};
use super::projects::{Project, Recording};
use super::Options;
use crate::profile::{Profile, Severity};
use crate::report::compare::{self, Metric, Routine};
use crate::report::{output, page, Input};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// The most bytes of one profile, compressed or not. Parsed, it takes several times more.
const PROFILE_LIMIT: u64 = 1 << 30;
/// Folder of the reports of the cases.
const CASES: &str = "casi";

/// A name for a file on any system, different from those in `taken`.
fn file_name(name: &str, fallback: &str, taken: &mut BTreeSet<String>) -> String {
    const LONGEST: usize = 80;
    let mut safe = String::new();
    for character in name.chars() {
        let kept = character.is_alphanumeric() || matches!(character, '-' | '_' | '.');
        let character = if kept { character } else { '-' };
        if safe.len() + character.len_utf8() > LONGEST {
            break;
        }
        if character != '-' || !safe.ends_with('-') {
            safe.push(character);
        }
    }
    let safe = match safe.trim_matches(['.', '-']) {
        "" => fallback,
        safe => safe,
    };
    // Names of devices on Windows, whatever comes after a dot.
    let device = safe.split('.').next().unwrap_or(safe).to_ascii_lowercase();
    let is_device = matches!(&*device, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|port| {
            device
                .strip_prefix(port)
                .is_some_and(|number| number.chars().count() == 1)
        });
    let safe = if is_device {
        format!("_{safe}")
    } else {
        safe.to_owned()
    };
    // Many disks do not tell upper from lower case.
    let mut unique = safe.clone();
    let mut number = 2;
    while !taken.insert(unique.to_lowercase()) {
        unique = format!("{safe}-{number}");
        number += 1;
    }
    unique
}

/// Functions and insights that the comparison of cases shows; the reports have them all.
const FUNCTIONS: usize = 10;
const INSIGHTS: usize = 10;

/// What is kept of one profile.
struct Summary {
    /// For the page as it is.
    listed: Value,
    routines: HashMap<String, Routine>,
    self_ns: u128,
    /// Whether the program counted the bytes that its calls allocated.
    counts_bytes: bool,
}

/// Exact in JavaScript up to 2^53: 104 days, or 8 PiB.
fn exact(number: u128) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

impl Summary {
    fn new(profile: &Profile) -> Self {
        let meta = &profile.meta;
        let routines = compare::aggregate(profile);
        let bytes = routines
            .values()
            .map(Routine::allocated)
            .try_fold(0u128, |sum, bytes| Some(sum + bytes?));
        // Zero without a counter is no measurement.
        let counts_bytes = meta.capture.heap_tracked
            || meta.capture.alloc_bytes_tracked
            || bytes.is_some_and(|bytes| bytes > 0);
        let wall_ns = (!profile.roots.is_empty()).then(|| exact(compare::wall_ns(profile)));
        let runtime = meta.runtime.as_ref().map(|runtime| {
            let name = &crate::language::of(Some(runtime)).name;
            format!("{name} {}", runtime.version)
        });
        let mut insights = profile.analysis.insights.iter().collect::<Vec<_>>();
        insights.sort_by_key(|insight| match insight.severity {
            Severity::Critical => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        });
        Self {
            listed: json!({
                "wall_ns": wall_ns,
                "runs": profile.roots.len(),
                "evicted": meta.capture.evicted_roots > 0,
                "functions": routines.len(),
                "started_at": meta.started_at,
                "alloc_bytes": bytes.filter(|_| counts_bytes).map(exact),
                "build": meta.build,
                "host": meta.host,
                "runtime": runtime,
                "insight_count": insights.len(),
                "insights": insights
                    .iter()
                    .take(INSIGHTS)
                    .map(|insight| json!({
                        "severity": insight.severity,
                        "title": insight.title,
                        "explanation": insight.explanation,
                    }))
                    .collect::<Vec<_>>(),
            }),
            self_ns: routines
                .values()
                .map(|routine| routine.value(Metric::SelfTime))
                .sum(),
            counts_bytes,
            routines,
        }
    }

    /// The functions with the most self time, beside the same ones in an earlier profile.
    fn top(&self, before: Option<&Self>) -> Vec<Value> {
        let self_ns = |routine: &Routine| routine.value(Metric::SelfTime);
        let mut routines = self.routines.iter().collect::<Vec<_>>();
        routines.sort_by_key(|(key, routine)| (Reverse(self_ns(routine)), *key));
        routines
            .into_iter()
            .take(FUNCTIONS)
            .map(|(key, routine)| {
                let earlier = before.and_then(|before| before.routines.get(key));
                json!({
                    "name": routine.name,
                    "file": routine.file,
                    "self_ns": exact(self_ns(routine)),
                    "share": self_ns(routine) as f64 / self.self_ns.max(1) as f64,
                    "before_self_ns": earlier.map(self_ns).map(exact),
                    "alloc_bytes": routine.allocated().filter(|_| self.counts_bytes).map(exact),
                })
            })
            .collect()
    }
}

/// One profile, ready for the report of its case.
struct Side {
    summary: Summary,
    contents: Contents,
}

enum Contents {
    Inline(String),
    /// Too large: a file beside the report.
    Beside {
        name: String,
        raw: Vec<u8>,
    },
}

/// The parsed profile is gone when this returns: only one is in memory at a time.
fn read(files: &Files, path: &str, id: &str, stem: &str, inline: usize) -> Result<Side, String> {
    let raw = files.read(path, PROFILE_LIMIT)?;
    let input = Input::new(raw, PROFILE_LIMIT).map_err(|error| error.to_string())?;
    let summary = Summary::new(&input.profile("")?);
    let contents = if input.json().len() <= inline {
        let json = std::str::from_utf8(input.json()).map_err(|error| error.to_string())?;
        Contents::Inline(page::embed(id, json))
    } else {
        Contents::Beside {
            name: input.sidecar_name(stem),
            raw: input.raw,
        }
    };
    Ok(Side { summary, contents })
}

/// Writes every page and returns the path of the list.
pub(super) fn report(
    files: &Files,
    projects: &[Project],
    options: &Options,
    issues: &mut Vec<Issue>,
) -> Result<PathBuf, String> {
    let index = options.output.join("index.html");
    // Every page is checked before the first write.
    let mut plan = output::Plan::new(files.on_disk());
    plan.catalog(&index)?;
    let mut folders = BTreeSet::new();
    let mut planned = Vec::new();
    for (position, project) in projects.iter().enumerate() {
        let folder = file_name(&project.name, "progetto", &mut folders);
        let mut names = BTreeSet::new();
        for case in &project.cases {
            let name = file_name(&case.name, "caso", &mut names);
            let path = options.output.join(CASES).join(&folder);
            plan.report(&path.join(format!("{name}.html")))?;
            planned.push((position, case, folder.clone(), name, path));
        }
    }
    let mut cases = Vec::new();
    let mut read_any = false;
    for (position, case, folder, name, path) in planned {
        let page = format!("{name}.html");
        let mut side = |recording: &Recording, id: &str, role: &str| match recording {
            Recording::Absent => (Value::Null, None, None),
            Recording::Broken => (json!({"broken": true}), None, None),
            Recording::At(at) => {
                let stem = format!("{name}.{role}");
                match read(files, at, id, &stem, options.inline_limit) {
                    Ok(Side { summary, contents }) => {
                        (summary.listed.clone(), Some(summary), Some(contents))
                    }
                    Err(problem) => {
                        issues.push(Issue::new(at, problem));
                        (json!({"broken": true}), None, None)
                    }
                }
            }
        };
        let (after, last, candidate) = side(&case.after, "spanscope-profile", "profile");
        // Alone, the earlier profile is what the report is about.
        let (before, first, baseline) = if candidate.is_some() {
            side(&case.before, "spanscope-baseline", "baseline")
        } else {
            side(&case.before, "spanscope-profile", "profile")
        };
        let (main, baseline) = match candidate {
            Some(candidate) => (Some(candidate), baseline),
            None => (baseline, None),
        };
        let report = if let Some(main) = main {
            read_any = true;
            let title = format!("{} · {}", case.name, projects[position].name);
            write_case(&mut plan, &path, &page, &title, main, baseline)?;
            json!([CASES, folder, page])
        } else {
            Value::Null
        };
        cases.push(json!({
            "project": position,
            "name": case.name,
            "report": report,
            "before": before,
            "after": after,
            "top": match (&last, &first) {
                (Some(last), first) => last.top(first.as_ref()),
                (None, Some(first)) => first.top(None),
                (None, None) => Vec::new(),
            },
        }));
    }
    let listed = json!({
        "source": files.name,
        "projects": projects
            .iter()
            .map(|project| json!({
                "name": project.name,
                "folder": project.folder,
                "system": project.system,
            }))
            .collect::<Vec<_>>(),
        "cases": cases,
        "issues": issues
            .iter()
            .map(|issue| json!({"place": issue.place, "problem": issue.problem}))
            .collect::<Vec<_>>(),
    });
    let error = |error: std::io::Error| format!("{}: {error}", index.display());
    fs::create_dir_all(&options.output).map_err(error)?;
    output::write(&index, page::catalog(&listed).as_bytes()).map_err(error)?;
    if !read_any {
        return Err(format!(
            "no profile could be read; {} lists why",
            index.display()
        ));
    }
    Ok(index)
}

fn write_case(
    plan: &mut output::Plan,
    folder: &Path,
    page: &str,
    title: &str,
    main: Contents,
    baseline: Option<Contents>,
) -> Result<(), String> {
    let path = folder.join(page);
    let error = |error: std::io::Error| format!("{}: {error}", path.display());
    fs::create_dir_all(folder).map_err(error)?;
    let mut bootstrap = json!({});
    let mut elements = String::new();
    let mut copied = Vec::new();
    let baseline = baseline.map(|contents| (contents, "baseline_mode", "baseline_suggested"));
    for (contents, mode, suggested) in [Some((main, "mode", "suggested")), baseline]
        .into_iter()
        .flatten()
    {
        match contents {
            Contents::Inline(element) => {
                bootstrap[mode] = "inline".into();
                elements.push_str(&element);
                elements.push('\n');
            }
            Contents::Beside { name, raw } => {
                let destination = folder.join(&name);
                let before = plan.copied().len();
                if plan.sidecar(&path, &destination, &raw)? {
                    output::write(&destination, &raw).map_err(error)?;
                }
                bootstrap[mode] = "picker".into();
                bootstrap[suggested] = name.clone().into();
                // Not when the file was there and is no copy of ours.
                if plan.copied().len() > before {
                    copied.push(name);
                }
            }
        }
    }
    if !copied.is_empty() {
        bootstrap["copied"] = copied.into();
    }
    let html = page::titled_page(title, &bootstrap, &elements);
    output::write(&path, html.as_bytes()).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files_are_safe_and_different() {
        let mut taken = BTreeSet::new();
        let mut name = |name: &str| file_name(name, "caso", &mut taken);
        assert_eq!(name("Città 1/2"), "Città-1-2");
        assert_eq!(name("città 1 2"), "città-1-2-2");
        assert_eq!(name("../../etc"), "etc");
        assert_eq!(name("<b>"), "b");
        assert_eq!(name(" "), "caso");
        assert_eq!(name("..."), "caso-2");
        assert_eq!(name("Con.x"), "_Con.x");
        assert_eq!(name("COM1"), "_COM1");
        assert_eq!(name("comune"), "comune");
        assert_eq!(name(&"è".repeat(99)).len(), 80);
    }
}
