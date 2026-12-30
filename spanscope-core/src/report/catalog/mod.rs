//! Many projects at once: `catalog FOLDER` writes one page that lists every case, and a
//! report for each.

mod archive;
mod files;
mod projects;
mod write;

use super::{page, Name, Outcome};
use files::{Files, Issue, Limits};
use projects::{Project, Recording};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug)]
struct Options {
    input: PathBuf,
    output: PathBuf,
    open: bool,
    list: bool,
    inline_limit: usize,
}

fn usage(name: Name<'_>) -> String {
    const USAGE: &str = " catalog <folder or zip> [--output DIR] [--open] [--list] [--inline-limit-mib N]\n\nCreates DIR/index.html, spanscope-catalog/index.html by default, with the cases of every project in a folder or a zip archive, and of the archives inside. Each case has its own report in DIR/casi. --list only prints the projects. A project is a folder with manifest.json: {\"progetto\": NAME, \"sistema\": {...}, \"profili\": [{\"caso\": NAME, \"prima\": PATH, \"dopo\": PATH}, {\"caso\": NAME, \"profilo\": PATH}]}. Without a list of profiles, files called CASE-prima and CASE-dopo, or prima and dopo, are paired.";
    format!("{}{USAGE}", name.command)
}

/// `None` when the arguments ask for help.
fn parse_args(args: &[OsString]) -> Result<Option<Options>, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let mut input = None;
    let mut output = PathBuf::from("spanscope-catalog");
    let mut open = std::env::var("SPANSCOPE_OPEN").is_ok_and(|value| value == "1");
    let mut list = false;
    let mut inline_limit = page::INLINE_LIMIT;
    let mut args = args.iter();
    while let Some(argument) = args.next() {
        match &*argument.to_string_lossy() {
            "--output" | "-o" => {
                output = args.next().ok_or("--output needs a directory")?.into();
            }
            "--inline-limit-mib" => {
                let amount = args.next().ok_or("--inline-limit-mib needs a number")?;
                inline_limit = super::parse_mebibytes(amount)?;
            }
            "--open" => open = true,
            "--no-open" => open = false,
            "--list" => list = true,
            option if option.starts_with('-') => {
                return Err(format!("unknown option: {option}"));
            }
            _ => {
                if input.replace(PathBuf::from(argument)).is_some() {
                    return Err("give one folder or archive; it can hold many projects".into());
                }
            }
        }
    }
    Ok(Some(Options {
        input: input.ok_or("provide a folder or a zip archive")?,
        output,
        open,
        list,
        inline_limit,
    }))
}

/// Such as `2 cases`.
fn count(number: usize, noun: &str) -> String {
    format!("{number} {noun}{}", if number == 1 { "" } else { "s" })
}

/// Text for a terminal, which names from an archive must not control.
fn plain(text: &str) -> String {
    text.replace(
        |character: char| character.is_control() && character != '\n',
        "?",
    )
}

fn listing(projects: &[Project]) -> String {
    let mut output = String::new();
    for project in projects {
        output += &format!(
            "{} ({})\n",
            project.name,
            match project.folder.as_str() {
                "" => ".",
                folder => folder,
            }
        );
        for case in &project.cases {
            let sides = match (&case.before, &case.after) {
                (Recording::At(_), Recording::At(_)) => "before and after",
                (Recording::Broken, _) | (_, Recording::Broken) => "incomplete",
                _ => "one profile",
            };
            output += &format!("  {}: {sides}\n", case.name);
        }
    }
    let cases = projects.iter().flat_map(|project| &project.cases);
    output += &format!(
        "{}, {}, {}\n",
        count(projects.len(), "project"),
        count(cases.clone().count(), "case"),
        count(cases.map(projects::Case::profiles).sum(), "profile"),
    );
    output
}

fn warnings(program: &str, issues: &[Issue]) -> String {
    issues
        .iter()
        .map(|issue| format!("{}: {}", issue.place, issue.problem).replace('\n', "?"))
        .map(|issue| format!("{program}: warning: {}\n", plain(&issue)))
        .collect()
}

/// Runs `catalog` with the arguments after it.
pub(super) fn command(name: Name<'_>, args: &[OsString]) -> Outcome {
    let program = name.program;
    let options = match parse_args(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            return Outcome {
                success: true,
                output: format!("{}\n", usage(name)),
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
    let mut issues = Vec::new();
    let result = run(&options, &mut issues);
    let mut errors = warnings(program, &issues);
    let (success, output) = match result {
        Ok(output) => (true, output),
        Err(error) => {
            errors += &format!("{program}: {error}\n");
            (false, String::new())
        }
    };
    Outcome {
        success,
        output,
        errors,
    }
}

fn run(options: &Options, issues: &mut Vec<Issue>) -> Result<String, String> {
    let same = |path: &PathBuf| std::fs::canonicalize(path).ok();
    if !options.list && same(&options.output).is_some_and(|at| Some(at) == same(&options.input)) {
        return Err("--output cannot be the folder that is read".into());
    }
    let output = Some(options.output.as_path());
    let files = Files::open(&options.input, output, Limits::DEFAULT, issues)?;
    let projects = projects::find(&files, issues);
    if projects.is_empty() {
        return Err(format!("{} holds no project", options.input.display()));
    }
    if options.list {
        return Ok(plain(&listing(&projects)));
    }
    let path = write::report(&files, &projects, options, issues)?;
    if options.open {
        super::open_browser(&path).map_err(|error| error.to_string())?;
    }
    Ok(format!("{}\n", path.display()))
}
