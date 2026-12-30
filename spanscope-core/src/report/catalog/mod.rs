//! Many projects at once: `catalog FOLDER`.

mod archive;
mod files;
mod projects;

use super::{Name, Outcome};
use files::{Files, Issue, Limits};
use projects::{Project, Recording};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug)]
struct Options {
    input: PathBuf,
}

fn usage(name: Name<'_>) -> String {
    const USAGE: &str = " catalog <folder or zip>\n\nLists the projects of a folder or a zip archive, and of the archives inside, the cases of each, and what cannot be used. A project is a folder with manifest.json: {\"progetto\": NAME, \"sistema\": {...}, \"profili\": [{\"caso\": NAME, \"prima\": PATH, \"dopo\": PATH}, {\"caso\": NAME, \"profilo\": PATH}]}. Without a list of profiles, files called CASE-prima and CASE-dopo, or prima and dopo, are paired.";
    format!("{}{USAGE}", name.command)
}

/// `None` when the arguments ask for help.
fn parse_args(args: &[OsString]) -> Result<Option<Options>, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let mut input = None;
    for argument in args {
        if argument.to_string_lossy().starts_with('-') {
            return Err(format!("unknown option: {}", argument.to_string_lossy()));
        }
        if input.replace(PathBuf::from(argument)).is_some() {
            return Err("give one folder or archive; it can hold many projects".into());
        }
    }
    let input = input.ok_or("provide a folder or a zip archive")?;
    Ok(Some(Options { input }))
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
    let found = Files::open(&options.input, None, Limits::DEFAULT, &mut issues).and_then(|files| {
        let projects = projects::find(&files, &mut issues);
        if projects.is_empty() {
            return Err(format!("{} holds no project", options.input.display()));
        }
        Ok(projects)
    });
    let mut errors = warnings(program, &issues);
    match found {
        Ok(projects) => Outcome {
            success: true,
            output: plain(&listing(&projects)),
            errors,
        },
        Err(error) => {
            errors += &format!("{program}: {error}\n");
            Outcome {
                success: false,
                output: String::new(),
                errors,
            }
        }
    }
}
