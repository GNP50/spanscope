//! Cargo subcommand that turns a spanscope profile into a single-file offline report.

mod candidates;
mod compare;
mod interop;
mod output;
mod repeat;

use compare::{GateRule, Violation};
use flate2::read::GzDecoder;
use repeat::Side;
use spanscope::profile::Profile;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const TEMPLATE: &str = include_str!("../assets/viewer.html");
const DEFAULT_INLINE_LIMIT: usize = 50 * 1024 * 1024;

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
}

fn usage() -> &'static str {
    "cargo spanscope <candidate.json|candidate.json.gz>... [--baseline PROFILE]... [--fail-if METRIC:+PERCENT%] [--summary FILE] [--export FORMAT:FILE] [--output DIR] [--open] [--inline-limit-mib N]\n\nCreates DIR/index.html. --baseline embeds an earlier profile for comparison. Give several recordings of each version, at least 5, to tell a difference from noise: the medians are compared. Repeat --fail-if with self, p99, calls, alloc, or wall (elapsed time of all runs) to fail a regression gate. --summary writes Markdown: the comparison, if any, and the leading groups of calls without an observed data conflict. Repeat --export with chrome, perfetto, or speedscope for interoperable traces."
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args
        .first()
        .is_some_and(|arg| arg == OsStr::new("spanscope"))
    {
        args.remove(0);
    }
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", usage());
        return Ok(None);
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("cargo-spanscope {}", env!("CARGO_PKG_VERSION"));
        return Ok(None);
    }
    let mut inputs = Vec::new();
    let mut baselines = Vec::new();
    let mut output = None;
    let mut open = std::env::var("SPANSCOPE_OPEN").is_ok_and(|value| value == "1");
    let mut inline_limit = DEFAULT_INLINE_LIMIT;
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
            let number = amount
                .to_string_lossy()
                .parse::<usize>()
                .map_err(|_| "invalid inline limit")?;
            inline_limit = number
                .checked_mul(1024 * 1024)
                .ok_or("inline limit is too large")?;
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
    Ok(Some(Options {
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

/// A profile as read from disk, plus its JSON when the file is compressed.
struct Input {
    raw: Vec<u8>,
    decoded: Option<Vec<u8>>,
}

impl Input {
    fn read(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let raw = fs::read(path)?;
        let decoded = if raw.starts_with(&[0x1f, 0x8b]) {
            let mut decoded = Vec::new();
            GzDecoder::new(raw.as_slice()).read_to_end(&mut decoded)?;
            Some(decoded)
        } else {
            None
        };
        Ok(Self { raw, decoded })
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

fn escape_embedded_json(bytes: &[u8]) -> Result<String, Box<dyn std::error::Error>> {
    let source = std::str::from_utf8(bytes)?;
    let mut escaped = String::with_capacity(source.len());
    for character in source.chars() {
        match character {
            '<' => escaped.push_str("\\u003c"),
            '>' => escaped.push_str("\\u003e"),
            '&' => escaped.push_str("\\u0026"),
            '\u{2028}' => escaped.push_str("\\u2028"),
            '\u{2029}' => escaped.push_str("\\u2029"),
            _ => escaped.push(character),
        }
    }
    Ok(escaped)
}

/// Reads the recordings of one version. Returns the typical one in full.
fn read_side(
    paths: &[PathBuf],
    role: &str,
) -> Result<(Input, Profile, Side), Box<dyn std::error::Error>> {
    let parse = |path: &PathBuf| -> Result<(Input, Profile), Box<dyn std::error::Error>> {
        let named = |error: String| format!("{}: {error}", path.display());
        let input = Input::read(path).map_err(|error| named(error.to_string()))?;
        let profile: Profile =
            serde_json::from_slice(input.json()).map_err(|error| named(error.to_string()))?;
        if profile.schema_version != 1 {
            return Err(format!(
                "unsupported {role}schema_version {}; expected 1",
                profile.schema_version
            )
            .into());
        }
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
        let escaped = escape_embedded_json(input.json())?;
        (
            serde_json::json!({"mode":"inline"}),
            format!(
                "<script id=\"spanscope-profile\" type=\"application/json\">{escaped}</script>"
            ),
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
            let escaped = escape_embedded_json(baseline.json())?;
            bootstrap["baseline_mode"] = "inline".into();
            extra.push_str(&format!(
                "\n<script id=\"spanscope-baseline\" type=\"application/json\">{escaped}</script>"
            ));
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
    let mut warnings = Vec::new();
    if let Some((_, _, baseline)) = &baseline {
        warnings = repeat::build_differences(baseline, &candidate);
        if baseline.recordings() > 1 || candidate.recordings() > 1 {
            let repeated = repeat::report(baseline, &candidate).to_string();
            let escaped = escape_embedded_json(repeated.as_bytes())?;
            extra.push_str(&format!(
                "\n<script id=\"spanscope-repetitions\" type=\"application/json\">{escaped}</script>"
            ));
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
    if !TEMPLATE.contains("__SPANSCOPE_BOOTSTRAP__") || !TEMPLATE.contains("</body>") {
        return Err("packaged viewer template is invalid".into());
    }
    let safe_bootstrap = escape_embedded_json(bootstrap.to_string().as_bytes())?;
    let html = TEMPLATE
        .replace("__SPANSCOPE_BOOTSTRAP__", &safe_bootstrap)
        .replace("</body>", &format!("{extra}\n</body>"));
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

fn main() -> ExitCode {
    match parse_args().and_then(|options| match options {
        Some(options) => render(&options)
            .map(Some)
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }) {
        Ok(Some(outcome)) => {
            println!("{}", outcome.path.display());
            if !outcome.warnings.is_empty() {
                eprintln!("cargo-spanscope: warning: the programs were compiled differently");
                for warning in &outcome.warnings {
                    eprintln!("  {warning}");
                }
            }
            if outcome.violations.is_empty() {
                ExitCode::SUCCESS
            } else {
                eprintln!(
                    "cargo-spanscope: regression gate failed with {} violation(s)",
                    outcome.violations.len()
                );
                for violation in outcome.violations.iter().take(10) {
                    eprintln!(
                        "  {} {}: {} -> {} ({:+.2}%, limit +{:.2}%)",
                        violation.metric.name(),
                        violation.routine,
                        violation.baseline,
                        violation.candidate,
                        violation.delta_percent(),
                        violation.threshold_percent,
                    );
                }
                ExitCode::FAILURE
            }
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cargo-spanscope: {error}\n\n{}", usage());
            ExitCode::FAILURE
        }
    }
}
