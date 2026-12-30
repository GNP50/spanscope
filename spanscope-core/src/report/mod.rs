//! The report command, which every language offers under its own name.
//!
//! Nothing here prints: the command returns its texts, because the output of a program
//! is not always the one that the language around it writes to.

mod candidates;
#[cfg(feature = "catalog")]
mod catalog;
mod compare;
mod interop;
mod output;
pub(crate) mod page;
mod repeat;

use crate::profile::Profile;
use compare::{GateRule, Violation};
use flate2::read::GzDecoder;
use repeat::Side;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// How a language calls the command.
#[derive(Clone, Copy, Debug)]
pub struct Name<'a> {
    /// What the user types, such as `cargo spanscope`.
    pub command: &'a str,
    /// Prefix of messages.
    pub program: &'a str,
    /// Version to report.
    pub version: &'a str,
}

/// What the command did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outcome {
    /// Whether the exit code is zero.
    pub success: bool,
    /// Text for the standard output.
    pub output: String,
    /// Text for the standard error.
    pub errors: String,
}

#[derive(Debug)]
struct Options {
    /// Recordings of the version under test.
    inputs: Vec<PathBuf>,
    /// Recordings of the earlier version.
    baselines: Vec<PathBuf>,
    output: PathBuf,
    open: bool,
    inline_limit: usize,
    fail_if: Vec<GateRule>,
    summary: Option<PathBuf>,
    exports: Vec<interop::ExportSpec>,
}

struct ReportOutcome {
    path: PathBuf,
    violations: Vec<Violation>,
    /// Settings that differ between the compared programs.
    warnings: Vec<String>,
    /// Versions of the language, if the compared programs ran on several.
    runtimes: Vec<String>,
}

fn usage(name: Name<'_>) -> String {
    const USAGE: &str = " <candidate.json|candidate.json.gz>... [--baseline PROFILE]... [--fail-if METRIC:+PERCENT%] [--summary FILE] [--export FORMAT:FILE] [--output DIR] [--open] [--inline-limit-mib N]\n\nCreates DIR/index.html. --baseline embeds an earlier profile for comparison. Give several recordings of each version, at least 5, to tell a difference from noise: the medians are compared. Repeat --fail-if with self, p99, calls, alloc, or wall (elapsed time of all runs) to fail a regression gate. --summary writes Markdown: the comparison, if any, and the leading groups of calls without an observed data conflict. Repeat --export with chrome, perfetto, or speedscope for interoperable traces.";
    let command = name.command;
    let many = if cfg!(feature = "catalog") {
        format!("\n\nFor many projects at once, see {command} catalog --help.")
    } else {
        String::new()
    };
    format!("{command}{USAGE}{many}")
}

/// What the arguments ask for.
enum Request {
    Text(String),
    Report(Options),
}

fn parse_args(name: Name<'_>, args: &[OsString]) -> Result<Request, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Request::Text(usage(name)));
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        return Ok(Request::Text(format!("{} {}", name.program, name.version)));
    }
    let mut inputs = Vec::new();
    let mut baselines = Vec::new();
    let mut output = None;
    let mut open = std::env::var("SPANSCOPE_OPEN").is_ok_and(|value| value == "1");
    let mut inline_limit = page::INLINE_LIMIT;
    let mut fail_if = Vec::new();
    let mut summary = None;
    let mut exports = Vec::new();
    let mut position = 0;
    while position < args.len() {
        let argument = &args[position];
        if argument == "--output" || argument == "-o" {
            position += 1;
            output = Some(PathBuf::from(
                args.get(position).ok_or("--output needs a directory")?,
            ));
        } else if argument == "--baseline" {
            position += 1;
            baselines.push(PathBuf::from(
                args.get(position)
                    .ok_or("--baseline needs a profile path")?,
            ));
        } else if argument == "--fail-if" {
            position += 1;
            let value = args
                .get(position)
                .ok_or("--fail-if needs METRIC:+PERCENT%")?
                .to_string_lossy();
            fail_if.push(GateRule::parse(&value)?);
        } else if argument == "--summary" {
            position += 1;
            summary = Some(PathBuf::from(
                args.get(position).ok_or("--summary needs a file path")?,
            ));
        } else if argument == "--export" {
            position += 1;
            let value = args
                .get(position)
                .ok_or("--export needs FORMAT:PATH")?
                .to_string_lossy();
            exports.push(interop::ExportSpec::parse(&value)?);
        } else if argument == "--inline-limit-mib" {
            position += 1;
            let amount = args
                .get(position)
                .ok_or("--inline-limit-mib needs a number")?;
            inline_limit = parse_mebibytes(amount)?;
        } else if argument == "--open" {
            open = true;
        } else if argument == "--no-open" {
            open = false;
        } else if argument.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option: {}", argument.to_string_lossy()));
        } else {
            inputs.push(PathBuf::from(argument));
        }
        position += 1;
    }
    let first = inputs.first().ok_or("provide a profile path")?;
    if baselines.is_empty() && !fail_if.is_empty() {
        return Err("--fail-if requires --baseline".into());
    }
    if baselines.is_empty() && inputs.len() > 1 {
        return Err("several profiles are recordings to compare with --baseline".into());
    }
    let output = output.unwrap_or_else(|| {
        first
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("spanscope-report")
    });
    Ok(Request::Report(Options {
        inputs,
        baselines,
        output,
        open,
        inline_limit,
        fail_if,
        summary,
        exports,
    }))
}

fn parse_mebibytes(amount: &OsString) -> Result<usize, String> {
    let number = amount
        .to_string_lossy()
        .parse::<usize>()
        .map_err(|_| "invalid inline limit")?;
    let bytes = number.checked_mul(1024 * 1024);
    Ok(bytes.ok_or("inline limit is too large")?)
}

/// A profile as read from disk, plus its JSON when the file is compressed.
struct Input {
    raw: Vec<u8>,
    decoded: Option<Vec<u8>>,
}

impl Input {
    /// `limit` is the most bytes that a compressed file can hold.
    fn new(raw: Vec<u8>, limit: u64) -> std::io::Result<Self> {
        let decoded = if raw.starts_with(&[0x1f, 0x8b]) {
            let mut decoded = Vec::new();
            GzDecoder::new(raw.as_slice())
                .take(limit.saturating_add(1))
                .read_to_end(&mut decoded)?;
            if decoded.len() as u64 > limit {
                let problem = format!("decompresses to more than {limit} bytes");
                return Err(std::io::Error::other(problem));
            }
            Some(decoded)
        } else {
            None
        };
        Ok(Self { raw, decoded })
    }

    /// `role` is empty, or says which profile it is and ends with a space.
    fn profile(&self, role: &str) -> Result<Profile, String> {
        let profile: Profile =
            serde_json::from_slice(self.json()).map_err(|error| error.to_string())?;
        if profile.schema_version != 1 {
            return Err(format!(
                "unsupported {role}schema_version {}; expected 1",
                profile.schema_version
            ));
        }
        Ok(profile)
    }

    fn json(&self) -> &[u8] {
        self.decoded.as_deref().unwrap_or(&self.raw)
    }

    /// Name of the copy placed beside a report too large to embed the profile.
    fn sidecar_name(&self, stem: &str) -> String {
        let extension = if self.decoded.is_some() { ".gz" } else { "" };
        format!("{stem}.json{extension}")
    }
}

/// Reads the recordings of one version. Returns the typical one in full.
fn read_side(
    paths: &[PathBuf],
    role: &str,
) -> Result<(Input, Profile, Side), Box<dyn std::error::Error>> {
    let parse = |path: &PathBuf| -> Result<(Input, Profile), Box<dyn std::error::Error>> {
        let named = |error: String| format!("{}: {error}", path.display());
        let input = fs::read(path)
            .and_then(|raw| Input::new(raw, u64::MAX))
            .map_err(|error| named(error.to_string()))?;
        let profile = input.profile(role).map_err(named)?;
        Ok((input, profile))
    };
    let mut side = Side::new();
    let mut last = None;
    // Profiles can be large, so only one is in memory at a time.
    for path in paths {
        drop(last.take());
        let read = parse(path)?;
        side.add(&read.1);
        last = Some(read);
    }
    let typical = side.typical();
    let (input, profile) = match last {
        Some(read) if typical + 1 == paths.len() => read,
        _ => parse(&paths[typical])?,
    };
    Ok((input, profile, side))
}

fn render(options: &Options) -> Result<ReportOutcome, Box<dyn std::error::Error>> {
    let (input, profile, candidate) = read_side(&options.inputs, "")?;
    let baseline = if options.baselines.is_empty() {
        None
    } else {
        Some(read_side(&options.baselines, "baseline ")?)
    };
    // Every destination is checked before the first write.
    let path = options.output.join("index.html");
    let mut plan = output::Plan::new(
        options
            .inputs
            .iter()
            .chain(&options.baselines)
            .map(PathBuf::as_path),
    );
    plan.report(&path)?;
    let mut sidecars = Vec::new();
    let (mut bootstrap, mut extra) = if input.json().len() <= options.inline_limit {
        let json = std::str::from_utf8(input.json())?;
        (
            serde_json::json!({"mode":"inline"}),
            page::embed("spanscope-profile", json),
        )
    } else {
        let name = input.sidecar_name("profile");
        let destination = options.output.join(&name);
        if plan.sidecar(&path, &destination, &input.raw)? {
            sidecars.push((destination, &input.raw));
        }
        (
            serde_json::json!({"mode":"picker","suggested":name}),
            String::new(),
        )
    };
    if let Some((baseline, ..)) = &baseline {
        if baseline.json().len() <= options.inline_limit {
            let json = std::str::from_utf8(baseline.json())?;
            bootstrap["baseline_mode"] = "inline".into();
            extra.push('\n');
            extra.push_str(&page::embed("spanscope-baseline", json));
        } else {
            let name = baseline.sidecar_name("baseline");
            let destination = options.output.join(&name);
            if plan.sidecar(&path, &destination, &baseline.raw)? {
                sidecars.push((destination, &baseline.raw));
            }
            bootstrap["baseline_mode"] = "picker".into();
            bootstrap["baseline_suggested"] = name.into();
        }
    }
    let (mut warnings, mut runtimes) = (Vec::new(), Vec::new());
    if let Some((_, _, baseline)) = &baseline {
        warnings = repeat::build_differences(baseline, &candidate);
        runtimes = repeat::runtime_differences(baseline, &candidate)
            .into_iter()
            .cloned()
            .collect();
        if baseline.recordings() > 1 || candidate.recordings() > 1 {
            let repeated = repeat::report(baseline, &candidate).to_string();
            extra.push('\n');
            extra.push_str(&page::embed("spanscope-repetitions", &repeated));
        }
    }
    if !plan.copied().is_empty() {
        bootstrap["copied"] = plan.copied().into();
    }
    if let Some(summary) = &options.summary {
        plan.output(summary)?;
    }
    for spec in &options.exports {
        plan.output(&spec.path)?;
    }
    let html = page::page(&bootstrap, &extra);
    fs::create_dir_all(&options.output)?;
    for (destination, bytes) in sidecars {
        output::write(&destination, bytes)?;
    }
    output::write(&path, html.as_bytes())?;
    let baseline = baseline.map(|(_, _, side)| side);
    let violations = baseline
        .as_ref()
        .map(|baseline| compare::evaluate(baseline, &candidate, &options.fail_if))
        .unwrap_or_default();
    if let Some(summary) = &options.summary {
        fs::write(
            summary,
            summarize(
                options,
                baseline.as_ref(),
                (&candidate, &profile),
                &violations,
            ),
        )?;
    }
    for spec in &options.exports {
        interop::write(&profile, spec)?;
    }
    if options.open {
        open_browser(&path)?;
    }
    Ok(ReportOutcome {
        path,
        violations,
        warnings,
        runtimes,
    })
}

fn names(paths: &[PathBuf]) -> String {
    let names = paths.iter().map(|path| path.to_string_lossy());
    names.collect::<Vec<_>>().join(", ")
}

/// Comparison with the baseline, if there is one, then the candidate calls.
fn summarize(
    options: &Options,
    baseline: Option<&Side>,
    (candidate, profile): (&Side, &Profile),
    violations: &[Violation],
) -> String {
    let input = names(&options.inputs);
    let mut contents = match baseline {
        Some(baseline) => compare::markdown(
            (&names(&options.baselines), baseline),
            (&input, candidate),
            &options.fail_if,
            violations,
        ),
        None => format!(
            "# SpanScope summary\n\nProfile: `{}`\n",
            compare::markdown_text(&input)
        ),
    };
    match candidates::markdown(profile) {
        Some(candidates) => contents.push_str(&format!("\n{candidates}")),
        None if baseline.is_none() => contents.push_str(
            "\nThe profile has no parallelism analysis; record it with the `dataflow` feature.\n",
        ),
        None => {}
    }
    contents
}

fn open_browser(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let path = fs::canonicalize(path)?;
    #[cfg(target_os = "linux")]
    let status = Command::new("xdg-open").arg(&path).status()?;
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(&path).status()?;
    #[cfg(target_os = "windows")]
    let status = Command::new("explorer").arg(&path).status()?;
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    return Err("automatic opening is unsupported on this platform".into());
    if !status.success() {
        return Err("could not open the report in a browser".into());
    }
    Ok(())
}

/// Runs the command with the arguments after its name.
pub fn command(name: Name<'_>, args: &[OsString]) -> Outcome {
    #[cfg(feature = "catalog")]
    if let Some((first, rest)) = args.split_first() {
        if first == "catalog" {
            return catalog::command(name, rest);
        }
    }
    let program = name.program;
    let done = parse_args(name, args).and_then(|request| match request {
        Request::Text(text) => Ok(Err(text)),
        Request::Report(options) => render(&options).map(Ok).map_err(|error| error.to_string()),
    });
    let report = match done {
        Ok(Ok(report)) => report,
        Ok(Err(text)) => {
            return Outcome {
                success: true,
                output: format!("{text}\n"),
                errors: String::new(),
            }
        }
        Err(error) => {
            return Outcome {
                success: false,
                output: String::new(),
                errors: format!("{program}: {error}\n\n{}\n", usage(name)),
            }
        }
    };
    let mut errors = String::new();
    if !report.warnings.is_empty() {
        errors += &format!("{program}: warning: the programs were compiled differently\n");
        for warning in &report.warnings {
            errors += &format!("  {warning}\n");
        }
    }
    if !report.runtimes.is_empty() {
        let runtimes = report.runtimes.join(", ");
        errors += &format!("{program}: warning: the programs ran on {runtimes}\n");
    }
    if !report.violations.is_empty() {
        errors += &format!(
            "{program}: regression gate failed with {} violation(s)\n",
            report.violations.len()
        );
        for violation in report.violations.iter().take(10) {
            errors += &format!(
                "  {} {}: {} -> {} ({:+.2}%, limit +{:.2}%)\n",
                violation.metric.name(),
                violation.routine,
                violation.baseline,
                violation.candidate,
                violation.delta_percent(),
                violation.threshold_percent,
            );
        }
    }
    Outcome {
        success: report.violations.is_empty(),
        output: format!("{}\n", report.path.display()),
        errors,
    }
}
