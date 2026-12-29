//! End-to-end package-level report generation from the real runtime fixture.

use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
fn workdir() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "spanscope-cli-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    path
}
fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../viewer/fixtures/example.json")
}
fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-spanscope"))
        .args(args)
        .env("SPANSCOPE_OPEN", "0")
        .output()
        .unwrap()
}

#[test]
fn inline_report_is_self_contained_and_escapes_hostile_names() {
    let dir = workdir();
    let mut profile: Value = serde_json::from_slice(&fs::read(fixture()).unwrap()).unwrap();
    profile["spans"][0]["name"] = "</script><script>window.__pwned=1</script>".into();
    let input = dir.join("hostile.json");
    fs::write(&input, serde_json::to_vec(&profile).unwrap()).unwrap();
    let report = dir.join("report");
    let output = run(&[
        "spanscope",
        input.to_str().unwrap(),
        "--output",
        report.to_str().unwrap(),
        "--no-open",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(report.join("index.html")).unwrap();
    assert!(html.contains("\"mode\":\"inline\""));
    assert!(!html.contains("</script><script>window.__pwned"));
    assert!(html.contains("\\u003c/script\\u003e\\u003cscript\\u003ewindow.__pwned"));
    assert!(!html.contains("src=\"./assets/") && !html.contains("href=\"./assets/"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gzip_inline_and_forced_sidecar() {
    let dir = workdir();
    let raw = fs::read(fixture()).unwrap();
    let input = dir.join("profile.json.gz");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw).unwrap();
    fs::write(&input, encoder.finish().unwrap()).unwrap();
    let inline = dir.join("inline");
    let result = run(&[input.to_str().unwrap(), "-o", inline.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(fs::read_to_string(inline.join("index.html"))
        .unwrap()
        .contains("\"mode\":\"inline\""));
    let sidecar = dir.join("sidecar");
    let result = run(&[
        input.to_str().unwrap(),
        "--output",
        sidecar.to_str().unwrap(),
        "--inline-limit-mib",
        "0",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(fs::read_to_string(sidecar.join("index.html"))
        .unwrap()
        .contains("\"mode\":\"picker\""));
    assert_eq!(
        fs::read(sidecar.join("profile.json.gz")).unwrap(),
        fs::read(input).unwrap()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_schema_fails_before_output() {
    let dir = workdir();
    let mut profile: Value = serde_json::from_slice(&fs::read(fixture()).unwrap()).unwrap();
    profile["schema_version"] = 2.into();
    let input = dir.join("future.json");
    fs::write(&input, serde_json::to_vec(&profile).unwrap()).unwrap();
    let report = dir.join("report");
    let output = run(&[
        input.to_str().unwrap(),
        "--output",
        report.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unsupported schema_version"));
    assert!(!report.join("index.html").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn embeds_candidate_and_baseline_for_offline_comparison() {
    let dir = workdir();
    let report = dir.join("report");
    let fixture = fixture();
    let output = run(&[
        fixture.to_str().unwrap(),
        "--baseline",
        fixture.to_str().unwrap(),
        "--output",
        report.to_str().unwrap(),
        "--no-open",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let html = fs::read_to_string(report.join("index.html")).unwrap();
    assert!(html.contains("id=\"spanscope-profile\""));
    assert!(html.contains("id=\"spanscope-baseline\""));
    assert!(html.contains("\"baseline_mode\":\"inline\""));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn regression_gate_writes_markdown_and_keeps_the_report() {
    let dir = workdir();
    let baseline = fixture();
    let mut candidate: Value = serde_json::from_slice(&fs::read(&baseline).unwrap()).unwrap();
    let original = candidate["chains"][1]["self_ns"].as_u64().unwrap();
    candidate["chains"][1]["self_ns"] = (original * 2).into();
    let candidate_path = dir.join("candidate.json");
    fs::write(&candidate_path, serde_json::to_vec(&candidate).unwrap()).unwrap();
    let report = dir.join("report");
    let summary = dir.join("summary.md");
    let output = run(&[
        candidate_path.to_str().unwrap(),
        "--baseline",
        baseline.to_str().unwrap(),
        "--fail-if",
        "self:+10%",
        "--summary",
        summary.to_str().unwrap(),
        "--output",
        report.to_str().unwrap(),
        "--no-open",
    ]);
    assert!(!output.status.success());
    assert!(report.join("index.html").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("regression gate failed"));
    let markdown = fs::read_to_string(summary).unwrap();
    assert!(markdown.contains("**Result: FAIL**"));
    assert!(markdown.contains("demo::transform"));
    assert!(markdown.contains("self:+10%"));

    let passing = run(&[
        candidate_path.to_str().unwrap(),
        "--baseline",
        baseline.to_str().unwrap(),
        "--fail-if",
        "self:+200%",
        "--output",
        dir.join("passing").to_str().unwrap(),
        "--no-open",
    ]);
    assert!(
        passing.status.success(),
        "{}",
        String::from_utf8_lossy(&passing.stderr)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn summary_lists_the_leading_candidates_without_a_baseline() {
    let dir = workdir();
    let parallel = fixture().with_file_name("parallel.json");
    let mut profile: Value = serde_json::from_slice(&fs::read(&parallel).unwrap()).unwrap();
    let summary = dir.join("summary.md");
    let summarize = |profile: &Value| {
        let path = dir.join("profile.json");
        fs::write(&path, serde_json::to_vec(profile).unwrap()).unwrap();
        let output = run(&[
            path.to_str().unwrap(),
            "--summary",
            summary.to_str().unwrap(),
            "--output",
            dir.join("report").to_str().unwrap(),
        ]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{error}");
        fs::read_to_string(&summary).unwrap()
    };

    let markdown = summarize(&profile);
    assert_eq!(markdown.matches("<sub>").count(), 4, "{markdown}");
    assert!(markdown.contains("store::trend<br><sub>spanscope/examples/independent\\_branches.rs:"));
    assert!(markdown.contains("| prices |"));
    assert!(markdown.contains("I/O"));

    // Ten rows at most, and names cannot break out of the table.
    let groups = &mut profile["analysis"]["sections"]["parallelism"]["data"]["groups"];
    groups[0]["members"][0]["name"] = "a|b<script>".into();
    *groups = vec![groups[0].clone(); 12].into();
    let markdown = summarize(&profile);
    assert_eq!(markdown.matches("a\\|b&lt;script&gt;").count(), 10);
    assert!(markdown.contains("2 more candidates"));

    // An earlier profile has no such section, and still opens.
    let old = serde_json::from_slice(&fs::read(fixture()).unwrap()).unwrap();
    assert!(summarize(&old).contains("no parallelism analysis"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn regression_options_require_a_baseline_and_valid_rule() {
    let dir = workdir();
    let fixture = fixture();
    let without_baseline = run(&[
        fixture.to_str().unwrap(),
        "--fail-if",
        "p99:+10%",
        "--output",
        dir.to_str().unwrap(),
    ]);
    assert!(!without_baseline.status.success());
    assert!(
        String::from_utf8_lossy(&without_baseline.stderr).contains("--fail-if requires --baseline")
    );
    let invalid = run(&[
        fixture.to_str().unwrap(),
        "--baseline",
        fixture.to_str().unwrap(),
        "--fail-if",
        "mean:+10%",
    ]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("unknown comparison metric"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn writes_chrome_and_speedscope_exports() {
    let dir = workdir();
    let fixture = fixture();
    let chrome = dir.join("exports/trace.json");
    let speedscope = dir.join("exports/profile.speedscope.json");
    let output = run(&[
        fixture.to_str().unwrap(),
        "--export",
        &format!("chrome:{}", chrome.display()),
        "--export",
        &format!("speedscope:{}", speedscope.display()),
        "--output",
        dir.join("report").to_str().unwrap(),
        "--no-open",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let chrome: Value = serde_json::from_slice(&fs::read(chrome).unwrap()).unwrap();
    assert!(chrome["traceEvents"].as_array().unwrap().len() > 1);
    assert_eq!(chrome["traceEvents"][1]["ph"], "X");

    let speedscope: Value = serde_json::from_slice(&fs::read(speedscope).unwrap()).unwrap();
    assert_eq!(
        speedscope["$schema"],
        "https://www.speedscope.app/file-format-schema.json"
    );
    assert!(!speedscope["profiles"][0]["samples"]
        .as_array()
        .unwrap()
        .is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn outputs_never_replace_inputs_or_foreign_files() {
    let dir = workdir();
    let original = fs::read(fixture()).unwrap();
    let mut candidate = original.clone();
    candidate.push(b'\n');
    let text = |path: &PathBuf| path.to_str().unwrap().to_owned();
    let run = |args: &[String]| run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    let input = dir.join("new.json");
    fs::write(&input, &candidate).unwrap();

    // The baseline sits where the candidate's sidecar would go.
    let report = dir.join("report");
    fs::create_dir(&report).unwrap();
    let baseline = report.join("profile.json");
    fs::write(&baseline, &original).unwrap();
    let sidecar = [
        "-o".to_owned(),
        text(&report),
        "--inline-limit-mib".to_owned(),
        "0".to_owned(),
    ];
    let mut args = vec![text(&input), "--baseline".to_owned(), text(&baseline)];
    args.extend(sidecar.clone());
    let output = run(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("is an input profile"));
    assert_eq!(fs::read(&baseline).unwrap(), original);
    assert!(!report.join("index.html").exists());

    // Unrelated profile with the same name, not given as an input.
    let mut args = vec![text(&input)];
    args.extend(sidecar.clone());
    assert!(!run(&args).status.success());
    assert_eq!(fs::read(&baseline).unwrap(), original);

    // The profile itself can live in the report directory: it is not a copy, so
    // a later report of another profile still leaves it alone.
    let mut own = vec![text(&baseline)];
    own.extend(sidecar);
    assert!(run(&own).status.success());
    assert!(!run(&args).status.success());
    assert_eq!(fs::read(&baseline).unwrap(), original);

    // A copy made by an earlier report is replaced, however often it is rebuilt.
    fs::remove_file(&baseline).unwrap();
    assert!(run(&args).status.success());
    assert!(run(&args).status.success());
    assert_eq!(fs::read(&baseline).unwrap(), candidate);
    args[0] = text(&fixture());
    assert!(run(&args).status.success());
    assert_eq!(fs::read(&baseline).unwrap(), original);

    for option in ["--summary", "--export"] {
        let target = |path: &PathBuf| match option {
            "--export" => format!("chrome:{}", path.display()),
            _ => text(path),
        };
        // A different spelling of the input path is still the input.
        let alias = dir.join("report").join("..").join("new.json");
        for path in [&input, &alias, &dir.join("page").join("index.html")] {
            let output = run(&[
                text(&input),
                "--baseline".into(),
                text(&fixture()),
                "-o".into(),
                text(&dir.join("page")),
                option.into(),
                target(path),
            ]);
            assert!(!output.status.success(), "{option} {}", path.display());
            assert_eq!(fs::read(&input).unwrap(), candidate);
            assert!(!dir.join("page").exists());
        }
    }

    let site = dir.join("site");
    fs::create_dir(&site).unwrap();
    fs::write(site.join("index.html"), "<p>mine</p>").unwrap();
    assert!(!run(&[text(&input), "-o".into(), text(&site)])
        .status
        .success());
    assert_eq!(
        fs::read_to_string(site.join("index.html")).unwrap(),
        "<p>mine</p>"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn elapsed_time_shows_what_running_in_parallel_gained() {
    let dir = workdir();
    let mut profile: Value = serde_json::from_slice(&fs::read(fixture()).unwrap()).unwrap();
    let mut root = profile["roots"][0].clone();
    // Two runs of 10 ms, one after the other, then at the same time.
    root["duration_ns"] = 10_000_000.into();
    let mut write = |name: &str, starts: [u64; 2]| {
        let roots = starts.map(|start| {
            root["t_start_ns"] = start.into();
            root["uid"] = format!("run-{start}").into();
            root.clone()
        });
        profile["roots"] = roots.to_vec().into();
        let path = dir.join(name);
        fs::write(&path, serde_json::to_vec(&profile).unwrap()).unwrap();
        path
    };
    let serial = write("serial.json", [0, 10_000_000]);
    let parallel = write("parallel.json", [0, 2_000_000]);
    let summary = dir.join("summary.md");
    let compare = |baseline: &Path, candidate: &Path| {
        let output = run(&[
            candidate.to_str().unwrap(),
            "--baseline",
            baseline.to_str().unwrap(),
            "--fail-if",
            "wall:+20%",
            "--fail-if",
            "self:+1%",
            "--summary",
            summary.to_str().unwrap(),
            "--output",
            dir.join("report").to_str().unwrap(),
        ]);
        (
            output.status.success(),
            fs::read_to_string(&summary).unwrap(),
        )
    };

    let (passed, markdown) = compare(&serial, &parallel);
    assert!(passed, "{markdown}");
    assert!(markdown.contains("20.000 ms → 12.000 ms (-40.0%), 2 → 2 runs"));
    let (passed, markdown) = compare(&parallel, &serial);
    assert!(!passed, "{markdown}");
    assert!(markdown.contains("| all runs<br><sub></sub> | wall | 12000000 | 20000000 |"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn repeated_recordings_tell_a_change_from_noise() {
    let dir = workdir();
    let base: Value = serde_json::from_slice(&fs::read(fixture()).unwrap()).unwrap();
    let chain = 1;
    let span = base["chains"][chain]["path"].as_array().unwrap().last();
    let name = base["spans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| Some(&entry["id"]) == span)
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .replace('_', "\\_");
    // Self time and elapsed time of each recording, in milliseconds.
    let write = |side: &str, times: &[u64], level: &str| -> Vec<String> {
        let recordings = times.iter().enumerate().map(|(position, time)| {
            let mut profile = base.clone();
            profile["chains"][chain]["self_ns"] = (time * 1_000_000).into();
            let mut root = base["roots"][0].clone();
            root["duration_ns"] = (time * 1_000_000).into();
            profile["roots"] = vec![root].into();
            profile["meta"]["program"] = format!("{side}-{time}").into();
            profile["meta"]["build"] = serde_json::json!({
                "debug_assertions": false,
                "target_features": [],
                "options": [{ "values": { "opt-level": level }, "functions": 1 }],
            });
            let path = dir.join(format!("{side}-{position}.json"));
            fs::write(&path, serde_json::to_vec(&profile).unwrap()).unwrap();
            path.to_str().unwrap().to_owned()
        });
        recordings.collect()
    };
    let summary = dir.join("summary.md");
    let report = dir.join("report");
    let compare = |baseline: &[String], candidate: &[String]| {
        let mut args = candidate.iter().map(String::as_str).collect::<Vec<_>>();
        for path in baseline {
            args.extend(["--baseline", path]);
        }
        args.extend(["--fail-if", "wall:+5%", "--fail-if", "self:+5%"]);
        args.extend(["--summary", summary.to_str().unwrap()]);
        args.extend(["--output", report.to_str().unwrap()]);
        let output = run(&args);
        (
            output.status.success(),
            fs::read_to_string(&summary).unwrap(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };

    let before = write("before", &[100, 104, 101, 180, 102], "3");
    let slower = write("slower", &[140, 131, 133, 181, 190], "3");
    let (passed, markdown, errors) = compare(&before, &slower);
    // One slow recording of the baseline overlaps: not proof enough.
    assert!(passed, "{markdown}{errors}");
    assert!(markdown.contains("102.000 (100.000-180.000)"), "{markdown}");
    assert!(markdown.contains("within the noise"), "{markdown}");
    let html = fs::read_to_string(report.join("index.html")).unwrap();
    assert!(html.contains("id=\"spanscope-repetitions\""));
    // The recordings with the median time stand for the others.
    assert!(html.contains("before-102") && html.contains("slower-140"));
    assert!(!html.contains("before-180") && !html.contains("slower-190"));

    let steady = write("steady", &[100, 104, 101, 103, 102], "3");
    let (passed, markdown, _) = compare(&steady, &slower);
    assert!(!passed, "{markdown}");
    let row = format!("| {name}, self | 102.000 (100.000-104.000) | 140.000 (131.000-190.000) | +37.3% | higher |");
    assert!(markdown.contains(&row), "{row}\n{markdown}");

    // Too few to judge: the medians alone decide, as with single recordings.
    let (passed, markdown, _) = compare(&before[..3], &slower[..3]);
    assert!(!passed, "{markdown}");
    assert!(markdown.contains("too few recordings"), "{markdown}");

    let unoptimized = write("unoptimized", &[100], "0");
    let (_, markdown, errors) = compare(&before[..1], &unoptimized);
    assert!(!markdown.contains("Repeated recordings"));
    assert!(errors.contains("opt-level: 3 and 0"), "{errors}");
    assert!(markdown.contains("compiled differently"), "{markdown}");

    let alone = run(&[&before[0], &before[1]]);
    assert!(!alone.status.success());
    assert!(String::from_utf8_lossy(&alone.stderr).contains("--baseline"));
    fs::remove_dir_all(dir).unwrap();
}
