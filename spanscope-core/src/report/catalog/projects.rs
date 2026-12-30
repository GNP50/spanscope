//! Which projects a delivery holds, and the profiles of their cases.

use super::files::{is_archive, join, split, Files, Issue};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const MANIFEST: &str = "manifest.json";
const MANIFEST_LIMIT: u64 = 1024 * 1024;
/// Folders that only hold the profiles of the project around them.
const PROFILE_FOLDERS: [&str; 2] = ["profili", "profiles"];

/// One side of a case.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Recording {
    /// The delivery does not mention it.
    Absent,
    /// Mentioned but not usable; an issue says why.
    Broken,
    /// Path of the profile.
    At(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Case {
    pub(super) name: String,
    pub(super) before: Recording,
    /// Also the profile of a case that has only one.
    pub(super) after: Recording,
}

impl Case {
    pub(super) fn profiles(&self) -> usize {
        [&self.before, &self.after]
            .into_iter()
            .filter(|side| matches!(side, Recording::At(_)))
            .count()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Project {
    pub(super) name: String,
    /// Where it is in the delivery; empty at the top.
    pub(super) folder: String,
    /// What the manifest says about the machine.
    pub(super) system: Option<Value>,
    pub(super) cases: Vec<Case>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Moment {
    Before,
    After,
}

/// The case and the moment that the name of a file tells. The case is empty for a file
/// called only `prima` or `dopo`.
fn moment(name: &str) -> Option<(&str, Moment)> {
    let lower = name.to_ascii_lowercase();
    let extension = [".json.gz", ".json"]
        .into_iter()
        .find(|extension| lower.ends_with(extension))?;
    let stem = &name[..name.len() - extension.len()];
    [("prima", Moment::Before), ("dopo", Moment::After)]
        .into_iter()
        .find_map(|(word, moment)| {
            let case = stem.strip_suffix(word)?;
            if case.is_empty() {
                return Some(("", moment));
            }
            let case = case.strip_suffix('-').filter(|case| !case.is_empty())?;
            Some((case, moment))
        })
}

/// The folder of the project that a folder with profiles belongs to.
fn project_folder(folder: &str) -> &str {
    let (parent, name) = split(folder);
    if PROFILE_FOLDERS.contains(&name) {
        parent
    } else {
        folder
    }
}

/// The name of a folder, or of an archive without its extension.
fn folder_name<'a>(files: &'a Files, folder: &'a str) -> &'a str {
    let name = if folder.is_empty() {
        &files.name
    } else {
        split(folder).1
    };
    if is_archive(name) {
        &name[..name.len() - ".zip".len()]
    } else {
        name
    }
}

fn is_inside(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A path that a manifest gives, from the top of the delivery. It cannot leave the project.
fn resolve(folder: &str, path: &str) -> Result<String, &'static str> {
    // Manifests written on Windows can have its separators.
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        return Err("the path must be relative to the manifest");
    }
    let mut resolved = folder.to_owned();
    for part in path.split('/').filter(|part| !matches!(*part, "" | ".")) {
        if part == ".." {
            return Err("the path must stay in the folder of the manifest");
        }
        resolved = join(&resolved, part);
    }
    Ok(resolved)
}

/// Text without the spaces around it, if any is left.
fn text<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    let value = object.get(key)?.as_str()?.trim();
    (!value.is_empty()).then_some(value)
}

fn read_manifest(files: &Files, path: &str) -> Result<Map<String, Value>, String> {
    let bytes = files.read(path, MANIFEST_LIMIT)?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    match serde_json::from_slice(bytes).map_err(|error| error.to_string())? {
        Value::Object(manifest) => Ok(manifest),
        _ => Err("expected a JSON object".into()),
    }
}

/// The cases that a manifest lists.
fn listed(files: &Files, folder: &str, entries: &[Value], issues: &mut Vec<Issue>) -> Vec<Case> {
    let mut cases = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let place = format!("{}, profile {}", join(folder, MANIFEST), position + 1);
        let Some(entry) = entry.as_object() else {
            issues.push(Issue::new(place, "expected a JSON object"));
            continue;
        };
        let mut side = |key: &str| match entry.get(key) {
            None | Some(Value::Null) => Recording::Absent,
            Some(Value::String(path)) => match resolve(folder, path) {
                Ok(path) if files.contains(&path) => Recording::At(path),
                Ok(path) => {
                    issues.push(Issue::new(path, format!("missing, but listed in {place}")));
                    Recording::Broken
                }
                Err(problem) => {
                    issues.push(Issue::new(&place, format!("{path:?}: {problem}")));
                    Recording::Broken
                }
            },
            Some(_) => {
                issues.push(Issue::new(&place, format!("{key:?} is not a path")));
                Recording::Broken
            }
        };
        let (before, after, only) = (side("prima"), side("dopo"), side("profilo"));
        let after = match (after, only) {
            (Recording::Absent, only) => only,
            (after, Recording::Absent) => after,
            (after, _) => {
                let problem = "\"profilo\" is ignored, because there is \"dopo\"";
                issues.push(Issue::new(&place, problem));
                after
            }
        };
        if before == Recording::Absent && after == Recording::Absent {
            let problem = "expected \"prima\" and \"dopo\", or \"profilo\"";
            issues.push(Issue::new(place, problem));
            continue;
        }
        let name = text(entry, "caso").map_or_else(
            || {
                let path = [&after, &before].into_iter().find_map(|side| match side {
                    Recording::At(path) => Some(split(path).1),
                    _ => None,
                });
                match path.map(|name| (name, moment(name))) {
                    Some((_, Some((case, _)))) if !case.is_empty() => case.to_owned(),
                    Some((name, _)) => name.split('.').next().unwrap_or(name).to_owned(),
                    None => format!("{}", position + 1),
                }
            },
            str::to_owned,
        );
        cases.push(Case {
            name,
            before,
            after,
        });
    }
    cases
}

/// The cases that the names of files tell, for a project without a list.
fn paired(
    files: &Files,
    folder: &str,
    project: &str,
    paths: &[&str],
    issues: &mut Vec<Issue>,
) -> Vec<Case> {
    let mut cases = BTreeMap::<(&str, &str), Case>::new();
    for path in paths {
        let (at, name) = split(path);
        let Some((case, moment)) = moment(name) else {
            continue;
        };
        let entry = cases.entry((at, case)).or_insert_with(|| {
            let own = project_folder(at);
            let name = match case {
                "" if own == folder => project,
                "" => folder_name(files, own),
                case => case,
            };
            Case {
                name: name.to_owned(),
                before: Recording::Absent,
                after: Recording::Absent,
            }
        });
        let side = match moment {
            Moment::Before => &mut entry.before,
            Moment::After => &mut entry.after,
        };
        if let Recording::At(first) = side {
            issues.push(Issue::new(
                *path,
                format!("ignored, because there is {first}"),
            ));
        } else {
            *side = Recording::At((*path).to_owned());
        }
    }
    cases.into_values().collect()
}

/// Says which names appear twice. Nothing is dropped.
fn report_repeated(projects: &[Project], issues: &mut Vec<Issue>) {
    let mut deliveries = BTreeMap::<&str, Vec<&str>>::new();
    for project in projects {
        let folder = match project.folder.as_str() {
            "" => "the top folder",
            folder => folder,
        };
        deliveries.entry(&project.name).or_default().push(folder);
        let mut seen = BTreeSet::new();
        let mut repeated = BTreeSet::new();
        for case in &project.cases {
            if !seen.insert(&case.name) {
                repeated.insert(&case.name);
            }
        }
        for name in repeated {
            let problem = format!("several cases are called {name:?}; all are kept");
            issues.push(Issue::new(folder, problem));
        }
    }
    for (name, folders) in deliveries {
        if folders.len() > 1 {
            let problem = format!(
                "{} deliveries of this project; all are kept: {}",
                folders.len(),
                folders.join(", ")
            );
            issues.push(Issue::new(name, problem));
        }
    }
}

pub(super) fn find(files: &Files, issues: &mut Vec<Issue>) -> Vec<Project> {
    let manifests = files
        .paths()
        .filter(|path| split(path).1 == MANIFEST)
        .map(|path| split(path).0)
        .collect::<Vec<_>>();
    // What the names of files tell, by the folder of the project.
    let mut unlisted = BTreeMap::<&str, Vec<&str>>::new();
    let mut nameless = BTreeMap::<&str, usize>::new();
    for path in files.paths() {
        let (at, name) = split(path);
        let owner = manifests
            .iter()
            .filter(|folder| is_inside(path, folder))
            .max_by_key(|folder| folder.len());
        let folder = owner.copied().unwrap_or_else(|| project_folder(at));
        if moment(name).is_some() {
            unlisted.entry(folder).or_default().push(path);
        } else if owner.is_none() && name.to_ascii_lowercase().ends_with(".json.gz") {
            *nameless.entry(at).or_default() += 1;
        }
    }
    for (folder, count) in nameless {
        let problem = format!(
            "{count} compressed JSON files without a manifest or a name in -prima or -dopo were ignored"
        );
        issues.push(Issue::new(join(folder, "*.json.gz"), problem));
    }

    let mut projects = Vec::new();
    for folder in manifests {
        let place = join(folder, MANIFEST);
        let manifest = read_manifest(files, &place).unwrap_or_else(|problem| {
            issues.push(Issue::new(&place, problem));
            Map::new()
        });
        let name = text(&manifest, "progetto").unwrap_or_else(|| folder_name(files, folder));
        let by_name = unlisted.remove(folder).unwrap_or_default();
        let cases = match manifest.get("profili") {
            Some(Value::Array(entries)) => listed(files, folder, entries, issues),
            other => {
                if other.is_some() {
                    issues.push(Issue::new(&place, "\"profili\" is not a list"));
                }
                paired(files, folder, name, &by_name, issues)
            }
        };
        if cases.is_empty() {
            issues.push(Issue::new(&place, "the project has no profiles"));
            continue;
        }
        projects.push(Project {
            name: name.to_owned(),
            folder: folder.to_owned(),
            system: manifest.get("sistema").filter(|at| !at.is_null()).cloned(),
            cases,
        });
    }
    for (folder, paths) in unlisted {
        let name = folder_name(files, folder);
        projects.push(Project {
            name: name.to_owned(),
            folder: folder.to_owned(),
            system: None,
            cases: paired(files, folder, name, &paths, issues),
        });
    }
    projects.sort_by(|left, right| {
        (left.name.to_lowercase(), &left.folder).cmp(&(right.name.to_lowercase(), &right.folder))
    });
    report_repeated(&projects, issues);
    projects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files_tell_the_case_and_the_moment() {
        assert_eq!(moment("x-prima.json.gz"), Some(("x", Moment::Before)));
        assert_eq!(moment("a-b-dopo.JSON"), Some(("a-b", Moment::After)));
        assert_eq!(moment("prima.json"), Some(("", Moment::Before)));
        assert_eq!(moment("dopo.json.gz"), Some(("", Moment::After)));
        for name in [
            "x.json.gz",
            "xprima.json",
            "-prima.json",
            "x-prima.txt",
            "é.json",
        ] {
            assert_eq!(moment(name), None, "{name}");
        }
    }

    #[test]
    fn paths_stay_in_the_project() {
        assert_eq!(resolve("a", "b/./c.json").unwrap(), "a/b/c.json");
        assert_eq!(resolve("", "b\\c.json").unwrap(), "b/c.json");
        for path in [
            "/etc/passwd",
            "../b",
            "b/../../c",
            "C:\\x",
            "\\\\host\\x",
            "b\\..\\c",
        ] {
            assert!(resolve("a", path).is_err(), "{path}");
        }
    }
}
