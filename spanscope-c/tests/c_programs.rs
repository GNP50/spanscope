//! Compiles real C programs with the system compiler and reads their profiles.
#![cfg(unix)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn compiler() -> String {
    std::env::var("CC").unwrap_or_else(|_| "cc".into())
}

/// Builds the static library as a user would. Cargo reports where it is, because
/// the layout of its build directory changes between versions.
fn library() -> &'static Path {
    static LIBRARY: OnceLock<PathBuf> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let output = Command::new(env!("CARGO"))
            .args(["build", "--locked", "--lib", "--message-format=json"])
            .arg("--manifest-path")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .arg("--target-dir")
            .arg(Path::new(env!("CARGO_TARGET_TMPDIR")).join("library"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|message| message["filenames"].as_array().cloned())
            .flatten()
            .filter_map(|file| file.as_str().map(PathBuf::from))
            .find(|file| file.ends_with("libspanscope_c.a"))
            .expect("Cargo reports libspanscope_c.a")
    })
}

struct Program {
    directory: PathBuf,
    binary: PathBuf,
}

impl Program {
    fn compile(source: &str, compiler: &str, flags: &[&str], link: bool) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let name = format!(
            "{}-{}",
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "_"),
            std::process::id()
        );
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::create_dir_all(&directory).unwrap();
        let binary = directory.join("program");
        let mut command = Command::new(compiler);
        command
            .args(["-Wall", "-Wextra", "-Werror", "-g"])
            .args(flags)
            .arg("-I")
            .arg(root.join("include"))
            .arg(root.join(source));
        if link {
            command.arg(library()).args(["-lpthread", "-lm"]);
            if cfg!(target_os = "linux") {
                command.arg("-ldl");
            }
        }
        let output = command.arg("-o").arg(&binary).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self { directory, binary }
    }

    fn profile_path(&self) -> PathBuf {
        self.directory.join("profile.json")
    }

    fn run(&self, arguments: &[&str], environment: &[(&str, &str)]) -> Value {
        let output = Command::new(&self.binary)
            .args(arguments)
            .env("SPANSCOPE_OUTPUT", self.profile_path())
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
        serde_json::from_slice(&std::fs::read(self.profile_path()).unwrap()).unwrap()
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// Every chain as `a > b`, with its call and cancellation counts.
fn chains(profile: &Value) -> Vec<(String, u64, u64)> {
    let name = |id: &Value| {
        profile["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|span| span["id"] == *id)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    profile["chains"]
        .as_array()
        .unwrap()
        .iter()
        .map(|chain| {
            let path = chain["path"].as_array().unwrap();
            let path = path.iter().map(name).collect::<Vec<_>>().join(" > ");
            let count = |key: &str| chain[key].as_u64().unwrap();
            (path, count("count"), count("cancelled"))
        })
        .collect()
}

fn assert_chain(profile: &Value, path: &str, calls: u64, cancelled: u64) {
    let chains = chains(profile);
    assert!(
        chains.contains(&(path.to_owned(), calls, cancelled)),
        "{path}: {chains:#?}"
    );
}

#[test]
fn macros_record_threads_metrics_and_attributes() {
    let program = Program::compile("examples/pipeline.c", &compiler(), &["-std=c99"], true);
    let path = program.profile_path();
    let profile = program.run(&[path.to_str().unwrap()], &[]);
    assert_chain(&profile, "batch", 4, 0);
    assert_chain(&profile, "batch > join", 4, 0);
    assert_chain(&profile, "batch > worker > mix", 8, 0);
    let roots = profile["roots"].as_array().unwrap();
    assert_eq!(roots.len(), 4);
    assert!(roots.iter().all(|root| root["outcome"] == "ok"));
    assert!(roots.iter().all(|root| root["metrics"]["total"].is_f64()));
    assert_eq!(roots[0]["attributes"]["kind"], "even");
}

#[test]
fn unusual_calls_are_harmless() {
    let program = Program::compile("tests/edge_cases.c", &compiler(), &["-std=c99"], true);
    let path = program.profile_path();
    let profile = program.run(&[path.to_str().unwrap()], &[]);
    assert_chain(&profile, "run", 1, 0);
    assert_chain(&profile, "run > early_return", 1, 0);
    assert_chain(&profile, "run > forgotten", 1, 1);
    assert_chain(&profile, "foreign", 1, 0);
    let root = &profile["roots"][0];
    assert_eq!(root["metrics"]["copied"], 7.0);
    assert_eq!(root["attributes"]["bytes"], "caf\u{fffd}");
    assert_eq!(root["outcome"], "done");
}

#[test]
fn header_works_from_cpp() {
    let compiler = std::env::var("CXX").unwrap_or_else(|_| "c++".into());
    let flags = ["-std=c++11", "-x", "c++"];
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(compiler)
        .args(["-Wall", "-Wextra", "-Werror", "-fsyntax-only"])
        .args(flags)
        .arg("-I")
        .arg(root.join("include"))
        .arg(root.join("tests/edge_cases.c"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn disabled_macros_need_no_library() {
    let program = Program::compile("tests/disabled.c", &compiler(), &["-std=c99"], false);
    assert!(Command::new(&program.binary).status().unwrap().success());
}

#[test]
fn instrumented_functions_need_no_source_change() {
    let program = Program::compile(
        "tests/instrumented.c",
        &compiler(),
        &["-finstrument-functions", "-O1"],
        true,
    );
    let profile = program.run(&[], &[]);
    // `main` never returns: `exit` closes what is still open.
    assert_chain(&profile, "main", 1, 0);
    assert_chain(&profile, "main > leave", 1, 0);
    assert_chain(&profile, "main > repeated > leaf", 1000, 0);
    // `longjmp` skips the end of `fails`. That shows only when `guarded` ends,
    // so its later call to `leaf` still counts below `fails`.
    assert_chain(&profile, "main > guarded", 1, 0);
    assert_chain(&profile, "main > guarded > fails", 1, 1);
    assert_chain(&profile, "main > guarded > fails > leaf", 2, 0);
    assert_chain(&profile, "thread_main > leaf", 1, 0);
    let recursion = ["recursive"; 4].join(" > ");
    assert_chain(&profile, &format!("main > {recursion}"), 1, 0);
    assert_eq!(profile["roots"].as_array().unwrap().len(), 2);
    let spans = profile["spans"].as_array().unwrap();
    let leaf = spans.iter().find(|span| span["name"] == "leaf").unwrap();
    // macOS keeps line tables outside the executable.
    if cfg!(target_os = "linux") {
        assert!(leaf["file"].as_str().unwrap().ends_with("instrumented.c"));
        assert_eq!(leaf["line"], 13);
    }
}

#[test]
fn function_depth_is_limited() {
    let program = Program::compile(
        "tests/instrumented.c",
        &compiler(),
        &["-finstrument-functions", "-O1"],
        true,
    );
    let profile = program.run(&[], &[("SPANSCOPE_FUNCTION_DEPTH", "2")]);
    assert_chain(&profile, "main > repeated", 1, 0);
    assert_chain(&profile, "main > guarded", 1, 0);
    assert!(chains(&profile)
        .iter()
        .all(|(path, ..)| path.matches(" > ").count() < 2));
}

#[test]
fn forked_children_do_not_write_the_profile() {
    let program = Program::compile(
        "tests/instrumented.c",
        &compiler(),
        &["-finstrument-functions", "-O1"],
        true,
    );
    let path = program.profile_path();
    let profile = program.run(&["fork", path.to_str().unwrap()], &[]);
    assert_eq!(chains(&profile), [("main".to_owned(), 1, 0)]);
}

#[test]
fn invalid_settings_turn_profiling_off() {
    let program = Program::compile(
        "tests/instrumented.c",
        &compiler(),
        &["-finstrument-functions"],
        true,
    );
    let output = Command::new(&program.binary)
        .env("SPANSCOPE_OUTPUT", program.profile_path())
        .env("SPANSCOPE_FUNCTION_DEPTH", "none")
        .output()
        .unwrap();
    assert!(output.status.success());
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(message.contains("SPANSCOPE_FUNCTION_DEPTH"), "{message}");
    assert!(!program.profile_path().exists());
}
