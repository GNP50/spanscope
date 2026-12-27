//! The sampler names the untraced functions where the time goes.
#![cfg(all(
    feature = "sampler",
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::{AnalysisStatus, Profile};
use std::time::{Duration, Instant};

fn spin(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        for step in 0..1_000 {
            std::hint::black_box(step);
        }
    }
}

#[inline(never)]
fn hidden_hot() {
    spin(Duration::from_millis(9));
    std::hint::black_box(());
}

#[inline(never)]
#[spanscope::trace(name = "sampler.known")]
fn known() {
    spin(Duration::from_millis(3));
}

#[spanscope::trace(root, name = "sampler.run")]
fn run() {
    hidden_hot();
    known();
    // Not running: no samples.
    std::thread::sleep(Duration::from_millis(4));
}

#[test]
fn untraced_time_gets_a_name() {
    let output =
        std::env::temp_dir().join(format!("spanscope-sampler-{}.json", std::process::id()));
    ConfigBuilder::new()
        .output(&output)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .init()
        .unwrap();
    // The signal must not disturb a blocking read or a long sleep.
    let sleeper = std::thread::spawn(|| {
        let start = Instant::now();
        std::thread::sleep(Duration::from_millis(500));
        start.elapsed()
    });
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1_600) {
        run();
    }
    assert!(sleeper.join().unwrap() >= Duration::from_millis(500));
    spanscope::export::flush().unwrap();
    let profile: Profile = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    let _ = std::fs::remove_file(&output);
    let section = &profile.analysis.sections["sampling"];
    let data = &section.data;
    let samples = data["samples"].as_u64().unwrap();
    // A busy machine may deliver fewer than the 300 expected ones.
    if samples < 100 {
        assert_eq!(section.status, AnalysisStatus::InsufficientData);
        return;
    }
    assert_eq!(section.status, AnalysisStatus::Complete);
    if !cfg!(debug_assertions) {
        // Without line tables nothing tells the program from its dependencies.
        return;
    }
    let span = |name: &str| {
        let mut spans = profile.spans.iter();
        spans.find(|span| span.name == name).unwrap().id
    };
    let functions = data["functions"].as_array().unwrap();
    let function = |name: &str| {
        let mut functions = functions.iter();
        functions.find(|function| {
            let full = function["name"].as_str().unwrap();
            full.ends_with(name)
        })
    };
    let share = |name: &str| {
        let inclusive = function(name).map_or(0, |f| f["inclusive_samples"].as_u64().unwrap());
        inclusive as f64 / samples as f64
    };
    // Callers are only visible in a build with frame pointers.
    if data["incomplete_stacks"].as_u64().unwrap() * 10 < samples {
        assert!((0.55..0.95).contains(&share("::hidden_hot")), "{data:#}");
        assert!((0.10..0.45).contains(&share("::known")));
        assert_eq!(function("::known").unwrap()["span"], span("sampler.known"));
        assert!(function("::hidden_hot").unwrap()["span"].is_null());
        assert!(data["outside_spans"].as_u64().unwrap() < samples / 5);
    }
    let suggestions = data["suggestions"].as_array().unwrap();
    assert!(!suggestions.is_empty());
    for suggestion in suggestions {
        let name = suggestion["name"].as_str().unwrap();
        assert!(
            !name.ends_with("::known") && !name.ends_with("::run"),
            "{name}"
        );
        assert!(suggestion["file"].as_str().unwrap().ends_with("sampler.rs"));
    }
    assert!(profile
        .analysis
        .insights
        .iter()
        .any(|insight| insight.kind == "sampling.untraced"));
}
