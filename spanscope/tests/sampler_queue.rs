//! Threads that queue for a processor are not sampled where they queue.
#![cfg(all(
    feature = "sampler",
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::Profile;
use std::time::{Duration, Instant};

#[inline(never)]
fn work() {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1) {
        for step in 0..10_000 {
            std::hint::black_box(step);
        }
    }
}

#[test]
fn giving_way_is_no_work() {
    let output = std::env::temp_dir().join(format!("spanscope-queue-{}.json", std::process::id()));
    ConfigBuilder::new()
        .output(&output)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .init()
        .unwrap();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..3 * cores {
            scope.spawn(|| {
                while start.elapsed() < Duration::from_millis(1_200) {
                    work();
                    std::thread::yield_now();
                }
            });
        }
    });
    spanscope::export::flush().unwrap();
    let profile: Profile = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    let _ = std::fs::remove_file(&output);
    let data = &profile.analysis.sections["sampling"].data;
    let samples = data["samples"].as_u64().unwrap();
    assert!(samples >= 100, "{samples}");
    let functions = data["functions"].as_array().unwrap().iter();
    let queued = functions
        .filter(|function| function["name"].as_str().unwrap().contains("yield"))
        .map(|function| function["own_samples"].as_u64().unwrap())
        .sum::<u64>();
    assert!(queued * 10 < samples, "{queued} of {samples}");
}
