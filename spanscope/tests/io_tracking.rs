//! I/O calls of the C library are charged to the function that made them.
#![cfg(all(
    feature = "io-tracker",
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use serde_json::Value;
use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::Profile;
use spanscope::trace;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const WRITES: usize = 1_500;

#[trace(name = "io.write_bytes")]
fn write_bytes(path: &Path) {
    let mut file = File::create(path).unwrap();
    for _ in 0..WRITES {
        file.write_all(b"abcd").unwrap();
    }
}

#[trace(name = "io.read_all")]
fn read_all(path: &Path) -> usize {
    let mut buffer = [0; 64 << 10];
    let mut file = File::open(path).unwrap();
    let mut total = 0;
    loop {
        match file.read(&mut buffer).unwrap() {
            0 => return total,
            count => total += count,
        }
    }
}

#[trace(name = "io.resolve")]
fn resolve(path: &Path) {
    for _ in 0..1_000 {
        fs::canonicalize(path).unwrap();
    }
    assert!(fs::metadata("/nonexistent/spanscope").is_err());
}

#[trace(root, name = "io.run")]
fn run(path: &Path) {
    write_bytes(path);
    assert_eq!(read_all(path), WRITES * 4);
    // Between two children: this belongs to the caller.
    std::thread::sleep(Duration::from_millis(3));
    resolve(path);
}

#[trace(name = "io.async", root)]
async fn asynchronous(path: PathBuf) {
    drop(File::open(&path).unwrap());
    tokio::task::yield_now().await;
    drop(File::open(&path).unwrap());
}

fn export(path: &Path) -> Profile {
    let config = ConfigBuilder::new()
        .output(path)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .resolve()
        .unwrap();
    spanscope::export::write_snapshot(&snapshot(), &config).unwrap();
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn function<'a>(profile: &'a Profile, name: &str) -> &'a Value {
    let functions = &profile.analysis.sections["io"].data["functions"];
    let named =
        |function: &&Value| profile.spans[function["span"].as_u64().unwrap() as usize].name == name;
    functions.as_array().unwrap().iter().find(named).unwrap()
}

/// Calls, errors, and bytes of one operation.
fn operation(function: &Value, names: &[&str]) -> (u64, u64, u64) {
    let operations = function["operations"].as_array().unwrap().iter();
    operations
        .filter(|operation| names.contains(&operation["name"].as_str().unwrap()))
        .fold((0, 0, 0), |sum, operation| {
            let number = |field: &str| operation[field].as_u64().unwrap();
            (
                sum.0 + number("calls"),
                sum.1 + number("errors"),
                sum.2 + number("bytes"),
            )
        })
}

#[test]
fn calls_belong_to_the_innermost_function() {
    let base = std::env::temp_dir().join(format!("spanscope-io-{}", std::process::id()));
    let (data, output) = (base.with_extension("data"), base.with_extension("json"));
    // Outside any span: forgotten.
    fs::write(&data, "before").unwrap();
    run(&data);
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(asynchronous(data.clone()));
    export(&output);
    // The first export must not show up in the second.
    let profile = export(&output);
    let _ = (fs::remove_file(&data), fs::remove_file(&output));

    let writer = function(&profile, "io.write_bytes");
    let bytes = WRITES as u64 * 4;
    assert_eq!(operation(writer, &["write"]), (WRITES as u64, 0, bytes));
    let opens = ["open", "open64", "openat", "openat64"];
    assert_eq!(operation(writer, &opens).0, 1);
    assert_eq!(operation(writer, &["close"]).0, 1);

    let reader = function(&profile, "io.read_all");
    assert_eq!(operation(reader, &["read"]), (2, 0, bytes));
    assert_eq!(operation(reader, &["write"]).0, 0);

    let resolver = function(&profile, "io.resolve");
    assert_eq!(operation(resolver, &["realpath"]).0, 1_000);
    assert_eq!(operation(resolver, &["statx", "stat", "stat64"]).1, 1);

    let caller = function(&profile, "io.run");
    assert_eq!(operation(caller, &["nanosleep", "clock_nanosleep"]).0, 1);
    assert_eq!(caller["calls"], 1);
    assert!(caller["total_ns"].as_u64().unwrap() >= 3_000_000);
    let sum = |field: &str| {
        let functions = [caller, writer, reader, resolver].into_iter();
        functions.map(|f| f[field].as_u64().unwrap()).sum::<u64>()
    };
    assert_eq!(caller["inclusive_calls"], sum("calls"));
    assert_eq!(caller["inclusive_ns"], sum("total_ns"));

    assert_eq!(operation(function(&profile, "io.async"), &opens).0, 2);

    let insight = |kind: &str| {
        let mut insights = profile.analysis.insights.iter();
        let insight = insights.find(|insight| insight.kind == kind).unwrap();
        (
            profile.spans[insight.evidence.spans[0] as usize]
                .name
                .as_str(),
            insight.data["operation"].as_str().unwrap(),
        )
    };
    assert_eq!(insight("io.small_transfers"), ("io.write_bytes", "write"));
    assert_eq!(insight("io.metadata"), ("io.resolve", "realpath"));
}
