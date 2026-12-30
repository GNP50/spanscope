//! `cargo spanscope catalog` on folders like the ones that projects deliver.

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::Value;
use std::fs;
use std::io::Write;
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

/// What the command finds, without a report.
fn catalog(input: &Path, args: &[&str]) -> Ran {
    run(input, &[&["--list"], args].concat())
}

fn run(input: &Path, args: &[&str]) -> Ran {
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

/// Names, Unix modes, and contents.
fn zip(files: &[(&str, u32, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut archive = rawzip::ZipArchiveWriter::new(&mut bytes);
    for (name, mode, contents) in files {
        let (mut entry, config) = archive
            .new_file(rawzip::path::EntryPath::verbatim(name.as_bytes()))
            .unix_permissions(*mode)
            .start()
            .unwrap();
        let mut writer = config.wrap(&mut entry);
        writer.write_all(contents).unwrap();
        let (_, descriptor) = writer.finish().unwrap();
        entry.finish(descriptor).unwrap();
    }
    archive.finish().unwrap();
    bytes
}

const FILE: u32 = 0o100_644;

#[test]
fn archives_are_folders_wherever_they_are() {
    let dir = Workdir::new();
    let manifest = br#"{"progetto": "Dentro", "profili": [{"caso": "c", "profilo": "p/x.json"}]}"#;
    let inner = zip(&[("manifest.json", FILE, manifest), ("p/x.json", FILE, b"")]);
    let outer = zip(&[
        ("a/prima.json", FILE, b""),
        ("a/dopo.json", FILE, b""),
        ("__MACOSX/a/._prima.json", FILE, b""),
        ("due/consegna.zip", FILE, &inner),
    ]);
    dir.write("tutto.zip", &outer);
    let listed = "2 projects, 2 cases, 3 profiles\n";
    // The archive itself, then a folder with it.
    let ran = catalog(&dir.0.join("tutto.zip"), &[]);
    assert!(ran.success, "{}", ran.errors);
    assert_eq!(ran.errors, "");
    assert_eq!(
        ran.output,
        format!(
            "a (a)\n  a: before and after\nDentro (due/consegna.zip)\n  c: one profile\n{listed}"
        )
    );
    let ran = catalog(&dir.0, &[]);
    assert!(ran.output.contains("Dentro (tutto.zip/due/consegna.zip)"));
    assert!(ran.output.ends_with(listed));
    // A project at the top of an archive takes its name.
    dir.write("solo/Nome.zip", zip(&[("x-dopo.json", FILE, b"")]));
    assert!(catalog(&dir.0.join("solo/Nome.zip"), &[])
        .output
        .starts_with("Nome (.)\n"));
}

#[test]
fn what_an_archive_must_not_hold_is_refused_and_the_rest_is_kept() {
    let dir = Workdir::new();
    let input = dir.0.join("in/x.zip");
    dir.write(
        "in/x.zip",
        zip(&[
            ("../../fuori-prima.json", FILE, b""),
            ("/assoluto-prima.json", FILE, b""),
            ("C:\\disco-prima.json", FILE, b""),
            ("p/link-prima.json", 0o120_777, b"/etc/passwd"),
            ("p/rotto.zip", FILE, b"not an archive"),
            ("p/x-prima.json", FILE, b""),
            ("p/x-prima.json", FILE, b"again"),
            ("../\u{1b}[2J", FILE, b""),
        ]),
    );
    let ran = catalog(&input, &[]);
    assert!(ran.success, "{}", ran.errors);
    assert_eq!(
        ran.output,
        "p (p)\n  x: one profile\n1 project, 1 case, 1 profile\n"
    );
    for problem in [
        "../../fuori-prima.json: refused: the path leaves",
        "/assoluto-prima.json: refused: the archive gives an absolute path",
        "C:\\disco-prima.json: refused: the archive gives an absolute path",
        "p/link-prima.json: refused: the archive holds a link",
        "p/rotto.zip: not a readable zip archive",
        "p/x-prima.json: several files of the archive have this name",
    ] {
        assert!(ran.errors.contains(problem), "{problem} in {}", ran.errors);
    }
    assert!(ran.errors.contains("../?[2J: refused"), "{}", ran.errors);
    // Nothing was unpacked.
    assert_eq!(fs::read_dir(dir.0.join("in")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    dir.write("in/y.zip", "not an archive");
    assert!(!catalog(&dir.0.join("in/y.zip"), &[]).success);
}

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../viewer/fixtures/example.json");
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn gzip(profile: &Value) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, profile).unwrap();
    encoder.finish().unwrap()
}

/// The data that the list was written with.
fn listed(report: &Path) -> Value {
    let html = fs::read_to_string(report.join("index.html")).unwrap();
    let (_, rest) = html.split_once("<script id=\"spanscope-catalog\"").unwrap();
    let (_, json) = rest.split_once('>').unwrap();
    serde_json::from_str(json.split_once("</script>").unwrap().0).unwrap()
}

#[test]
fn every_case_has_a_report_and_a_row() {
    let dir = Workdir::new();
    let mut empty = fixture();
    empty["roots"] = serde_json::json!([]);
    let hostile = "</script><script>window.__pwned=1</script>";
    let manifest = serde_json::json!({"progetto": hostile, "sistema": {"cpu": "A"}, "profili": [
        {"caso": "a/b", "prima": "prima.json.gz", "dopo": "dopo.json.gz"},
        {"caso": "A b", "profilo": "vuoto.json.gz"},
        {"caso": "rotto", "prima": "prima.json.gz", "dopo": "rotto.json.gz"},
        {"caso": "perso", "profilo": "rotto.json.gz"},
    ]});
    dir.write(
        "in/tutto.zip",
        zip(&[
            ("manifest.json", FILE, manifest.to_string().as_bytes()),
            ("prima.json.gz", FILE, &gzip(&fixture())),
            ("dopo.json.gz", FILE, &gzip(&fixture())),
            ("vuoto.json.gz", FILE, &gzip(&empty)),
            ("rotto.json.gz", FILE, b"\x1f\x8bbroken"),
        ]),
    );
    let report = dir.0.join("out");
    let output = ["--output", report.to_str().unwrap()];
    // A second run replaces the pages of the first.
    for _ in 0..2 {
        let ran = run(&dir.0.join("in"), &output);
        assert!(ran.success, "{}", ran.errors);
        assert!(ran.output.trim_end().ends_with("index.html"));
        assert!(ran.errors.contains("tutto.zip/rotto.json.gz: "));
    }
    let folder = "script-script-window.__pwned-1-script";
    let data = listed(&report);
    let case = |position: usize| &data["cases"][position];
    assert_eq!(data["projects"][0]["name"], hostile);
    assert_eq!(
        case(0)["report"],
        serde_json::json!(["casi", folder, "a-b.html"])
    );
    assert_eq!(case(1)["report"][2], "A-b-2.html");
    assert_eq!(case(0)["before"]["wall_ns"], case(0)["after"]["wall_ns"]);
    assert!(case(0)["after"]["wall_ns"].as_u64().unwrap() > 0);
    assert!(case(0)["after"]["functions"].as_u64().unwrap() > 0);
    // For the comparison of cases: the most expensive function first, with its earlier time.
    let top = case(0)["top"].as_array().unwrap();
    assert!(top[0]["self_ns"].as_u64() >= top[1]["self_ns"].as_u64());
    assert_eq!(top[0]["self_ns"], top[0]["before_self_ns"]);
    assert_eq!(case(1)["top"][0]["before_self_ns"], Value::Null);
    assert_eq!(case(0)["after"]["host"], fixture()["meta"]["host"]);
    assert_eq!(data["projects"][0]["system"]["cpu"], "A");
    // Without runs there is no elapsed time, which is not the same as zero.
    assert_eq!(case(1)["after"]["wall_ns"], Value::Null);
    assert_eq!(case(1)["before"], Value::Null);
    assert_eq!(case(2)["after"]["broken"], true);
    assert_eq!(case(3)["report"], Value::Null);
    assert_eq!(data["issues"].as_array().unwrap().len(), 2);
    assert!(!fs::read_to_string(report.join("index.html"))
        .unwrap()
        .contains(hostile));

    let page =
        |name: &str| fs::read_to_string(report.join("casi").join(folder).join(name)).unwrap();
    let both = page("a-b.html");
    assert!(
        both.contains("id=\"spanscope-profile\"") && both.contains("id=\"spanscope-baseline\"")
    );
    assert!(both.contains("<title>a/b · &lt;/script&gt;"));
    assert!(!both.contains(hostile));
    // The profile that can be read is shown alone.
    let one = page("rotto.html");
    assert!(one.contains("id=\"spanscope-profile\"") && !one.contains("id=\"spanscope-baseline\""));
}

#[test]
fn large_profiles_are_copied_beside_the_report() {
    let dir = Workdir::new();
    dir.write("in/x-prima.json.gz", gzip(&fixture()));
    dir.write("in/x-dopo.json", fixture().to_string());
    // The report can be inside the folder; its copies are no projects.
    let report = dir.0.join("in/out");
    let args = [
        "--output",
        report.to_str().unwrap(),
        "--inline-limit-mib",
        "0",
    ];
    for _ in 0..2 {
        let ran = run(&dir.0.join("in"), &args);
        assert!(ran.success, "{}", ran.errors);
        assert_eq!(ran.errors, "");
    }
    let case = report.join("casi/in");
    let html = fs::read_to_string(case.join("x.html")).unwrap();
    assert!(html.contains("\"suggested\":\"x.profile.json\""));
    assert!(html.contains("\"baseline_suggested\":\"x.baseline.json.gz\""));
    assert_eq!(
        fs::read(case.join("x.baseline.json.gz")).unwrap(),
        gzip(&fixture())
    );
}

#[test]
fn nothing_else_is_overwritten() {
    let dir = Workdir::new();
    dir.write("in/x-dopo.json", fixture().to_string());
    dir.write("out/index.html", "mine");
    let input = dir.0.join("in");
    let output = |path: &str| run(&input, &["--output", dir.0.join(path).to_str().unwrap()]);
    let ran = output("out");
    assert!(!ran.success && ran.errors.contains("is not a spanscope catalog"));
    dir.write("other/casi/in/x.html", "mine");
    let ran = output("other");
    assert!(!ran.success && ran.errors.contains("is not a spanscope report"));
    assert!(!dir.0.join("other/index.html").exists());
    let ran = output("in");
    assert!(!ran.success && ran.errors.contains("cannot be the folder"));
    dir.write("bad/x-dopo.json", "{}");
    let report = dir.0.join("empty");
    let ran = run(&dir.0.join("bad"), &["--output", report.to_str().unwrap()]);
    assert!(!ran.success && ran.errors.contains("no profile could be read"));
    assert_eq!(listed(&report)["issues"][0]["place"], "x-dopo.json");
}
