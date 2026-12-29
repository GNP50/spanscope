//! Waits for locks and other threads are told apart from work.
#![cfg(all(
    feature = "io-tracker",
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::{Insight, Profile};
use spanscope::trace;
use std::sync::{Condvar, Mutex, RwLock};
use std::time::Duration;

const HOLD: Duration = Duration::from_millis(10);

#[trace(name = "waits.exclusive")]
fn exclusive(lock: &Mutex<u32>) {
    for _ in 0..5 {
        let mut value = lock.lock().unwrap();
        std::thread::sleep(HOLD);
        *value += 1;
    }
}

#[trace(name = "waits.reader")]
fn reader(lock: &RwLock<u32>) -> u32 {
    *lock.read().unwrap()
}

#[trace(root, name = "waits.locks")]
fn locks() {
    let lock = Mutex::new(0);
    let shared = RwLock::new(0);
    let context = spanscope::context::propagate();
    let writer = shared.write().unwrap();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let _attached = context.attach();
                exclusive(&lock);
            });
        }
        scope.spawn(|| {
            let _attached = context.attach();
            reader(&shared);
        });
        std::thread::sleep(3 * HOLD);
        drop(writer);
    });
    context.join_point();
}

#[trace(root, name = "waits.condition")]
fn condition() {
    let (ready, changed) = (Mutex::new(false), Condvar::new());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(3 * HOLD);
            *ready.lock().unwrap() = true;
            changed.notify_all();
        });
        let mut done = ready.lock().unwrap();
        while !*done {
            done = changed.wait(done).unwrap();
        }
    });
}

fn export() -> Profile {
    let path = std::env::temp_dir().join(format!("spanscope-waits-{}.json", std::process::id()));
    let config = ConfigBuilder::new()
        .output(&path)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .resolve()
        .unwrap();
    spanscope::export::write_snapshot(&snapshot(), &config).unwrap();
    let profile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    profile
}

/// Time that a function spent in one operation.
fn waited(profile: &Profile, name: &str, operation: &str) -> Duration {
    let functions = &profile.analysis.sections["io"].data["functions"];
    let functions = functions.as_array().unwrap().iter();
    let named = functions
        .filter(|function| profile.spans[function["span"].as_u64().unwrap() as usize].name == name);
    let operations = named.flat_map(|function| function["operations"].as_array().unwrap());
    let matching = operations.filter(|at| at["name"] == operation);
    Duration::from_nanos(matching.map(|at| at["total_ns"].as_u64().unwrap()).sum())
}

fn insights<'a>(profile: &'a Profile, kind: &str) -> Vec<(&'a str, &'a Insight)> {
    let insights = profile.analysis.insights.iter();
    let of_kind = insights.filter(|insight| insight.kind == kind);
    let name = |insight: &'a Insight| match insight.evidence.spans[..] {
        [span] => profile.spans[span as usize].name.as_str(),
        _ => "",
    };
    of_kind.map(|insight| (name(insight), insight)).collect()
}

#[test]
fn waits_are_named_and_charged_to_the_waiting_function() {
    locks();
    condition();
    let profile = export();

    // Four threads queue for 20 turns of 10 ms.
    assert!(waited(&profile, "waits.exclusive", "lock") > 20 * HOLD);
    assert!(waited(&profile, "waits.reader", "lock") > HOLD);
    // The scope waits for its threads: that is no lock.
    assert_eq!(waited(&profile, "waits.locks", "lock"), Duration::ZERO);
    assert!(waited(&profile, "waits.locks", "park") > 10 * HOLD);
    assert_eq!(waited(&profile, "waits.condition", "lock"), Duration::ZERO);
    assert!(waited(&profile, "waits.condition", "futex") > HOLD);

    let locked = insights(&profile, "wait.lock");
    assert_eq!(locked[0].0, "waits.exclusive");
    assert!(locked.iter().all(|(name, _)| *name != "waits.locks"));

    let hotspots = insights(&profile, "hotspot.self_time");
    let (_, hotspot) = hotspots
        .iter()
        .find(|(name, _)| *name == "waits.exclusive")
        .unwrap();
    assert!(hotspot.data["waiting_ns"].as_u64().unwrap() > 0);
    assert!(hotspot.explanation.contains("went to waiting"));

    // Everyone sleeps, so hardly any processor was used.
    let cores = &profile.analysis.sections["cores"].data;
    assert!(cores["average_cores"].as_f64().unwrap() < 0.5);
    let idle = !insights(&profile, "cores.idle").is_empty();
    assert_eq!(idle, cores["available_cores"].as_u64().unwrap() >= 2);
}
