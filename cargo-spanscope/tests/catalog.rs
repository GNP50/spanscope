//! `cargo spanscope catalog` on folders like the ones that projects deliver.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A folder of its own, removed at the end.
struct Workdir(PathBuf);

impl Workdir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "spanscope-catalog-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
}

impl Drop for Workdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Ran {
    success: bool,
    output: String,
    errors: String,
}

fn catalog(input: &Path, args: &[&str]) -> Ran {
    let output = Command::new(env!("CARGO_BIN_EXE_cargo-spanscope"))
        .args(["spanscope", "catalog"])
        .arg(input)
        .args(args)
        .env("SPANSCOPE_OPEN", "0")
        .output()
        .unwrap();
    Ran {
        success: output.status.success(),
        output: String::from_utf8(output.stdout).unwrap(),
        errors: String::from_utf8(output.stderr).unwrap(),
    }
}

#[test]
fn a_manifest_lists_the_cases() {
    let dir = Workdir::new();
    dir.write(
        "uno/manifest.json",
        "\u{feff}{\"progetto\": \"Primo\", \"altro\": 1, \"profili\": [
            {\"caso\": \"coppia\", \"prima\": \"profili/x-prima.json.gz\", \"dopo\": \"profili\\\\x-dopo.json.gz\"},
            {\"caso\": \"solo\", \"profilo\": \"./profili/y.json.gz\", \"nota\": \"x\"},
            {\"prima\": \"profili/x-prima.json.gz\", \"dopo\": \"profili/x-dopo.json.gz\"}]}",
    );
    for name in ["x-prima", "x-dopo", "y"] {
        dir.write(&format!("uno/profili/{name}.json.gz"), "");
    }
    // The name of the folder stands in for a missing one.
    dir.write(
        "due/manifest.json",
        r#"{"profili": [{"profilo": "a.json"}]}"#,
    );
    dir.write("due/a.json", "");
    let ran = catalog(&dir.0, &[]);
    assert!(ran.success, "{}", ran.errors);
    assert_eq!(
        ran.output,
        "due (due)\n  a: one profile\nPrimo (uno)\n  coppia: before and after\n  solo: one profile\n  \
         x: before and after\n2 projects, 4 cases, 6 profiles\n"
    );
    assert_eq!(ran.errors, "");
}

#[test]
fn without_a_manifest_the_names_of_files_make_the_pairs() {
    let dir = Workdir::new();
    for path in [
        "a/profili/x-prima.json.gz",
        "a/profili/x-dopo.json.gz",
        "a/profili/y-dopo.json",
        "a/profili/other.json.gz",
        "b/prima.json.gz",
        "b/dopo.json.gz",
        "b/package.json",
        // A manifest without a list still names the project.
        "c/run/prima.json",
        "c/run/dopo.json",
    ] {
        dir.write(path, "");
    }
    dir.write("c/manifest.json", r#"{"progetto": "Terzo"}"#);
    let ran = catalog(&dir.0, &[]);
    assert!(ran.success, "{}", ran.errors);
    assert_eq!(
        ran.output,
        "a (a)\n  x: before and after\n  y: one profile\nb (b)\n  b: before and after\n\
         Terzo (c)\n  run: before and after\n3 projects, 4 cases, 7 profiles\n"
    );
    assert!(
        ran.errors.contains("a/profili/*.json.gz: 1 compressed"),
        "{}",
        ran.errors
    );
}

#[test]
fn two_deliveries_of_a_project_are_both_kept_and_reported() {
    let dir = Workdir::new();
    for folder in ["lunedi", "martedi"] {
        dir.write(
            &format!("{folder}/manifest.json"),
            r#"{"progetto": "Uguale", "profili": [{"caso": "c", "profilo": "p.json"}, {"caso": "c", "profilo": "p.json"}]}"#,
        );
        dir.write(&format!("{folder}/p.json"), "");
    }
    let ran = catalog(&dir.0, &[]);
    assert!(ran.success);
    assert!(ran.output.contains("Uguale (lunedi)") && ran.output.contains("Uguale (martedi)"));
    assert!(ran
        .errors
        .contains("Uguale: 2 deliveries of this project; all are kept: lunedi, martedi"));
    assert!(ran
        .errors
        .contains("lunedi: several cases are called \"c\""));
}

#[test]
fn what_is_wrong_in_one_project_does_not_hide_the_others() {
    let dir = Workdir::new();
    dir.write("good/prima.json", "");
    dir.write("syntax/manifest.json", "{");
    dir.write("syntax/x-dopo.json", "");
    dir.write(
        "entries/manifest.json",
        r#"{"profili": [3, {"caso": "none"}, {"caso": "out", "profilo": "../good/prima.json"},
            {"caso": "gone", "prima": "gone.json", "dopo": "here.json"}, {"caso": "type", "profilo": 4}]}"#,
    );
    dir.write("entries/here.json", "");
    let ran = catalog(&dir.0, &[]);
    assert!(ran.success);
    assert!(ran.output.contains("good (good)\n  good: one profile\n"));
    assert!(ran.output.contains("syntax (syntax)\n  x: one profile\n"));
    assert!(ran.output.contains("  gone: incomplete\n"));
    for problem in [
        "syntax/manifest.json: EOF",
        "entries/manifest.json, profile 1: expected a JSON object",
        "entries/manifest.json, profile 2: expected \"prima\"",
        "\"../good/prima.json\": the path must stay in the folder",
        "entries/gone.json: missing",
        "\"profilo\" is not a path",
    ] {
        assert!(ran.errors.contains(problem), "{problem} in {}", ran.errors);
    }
}

#[cfg(unix)]
#[test]
fn links_are_reported_and_not_followed() {
    let dir = Workdir::new();
    dir.write("p/prima.json", "");
    std::os::unix::fs::symlink(&dir.0, dir.0.join("p/loop")).unwrap();
    let ran = catalog(&dir.0, &[]);
    assert!(ran.success);
    assert!(ran.output.ends_with("1 project, 1 case, 1 profile\n"));
    assert!(ran.errors.contains("p/loop: links are not followed"));
}

#[test]
fn a_folder_without_projects_fails() {
    let dir = Workdir::new();
    let ran = catalog(&dir.0, &[]);
    assert!(!ran.success);
    assert!(ran.errors.contains("holds no project"));
    assert!(!catalog(&dir.0.join("missing"), &[]).success);
    assert!(!catalog(&dir.0, &["--unknown"]).success);
    assert!(catalog(&dir.0, &["--help"])
        .output
        .contains("manifest.json"));
}
