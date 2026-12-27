//! Exclusive times leave out what tracing costs; inclusive times say how much.
#![cfg(feature = "enabled")]

use spanscope::collection::{snapshot, ChainSnapshot, Snapshot};
use std::time::{Duration, Instant};

const CALLS: u64 = 5_000;
const ROUNDS: usize = 12;

#[spanscope::trace(name = "overhead.tiny")]
fn tiny(value: u64) -> u64 {
    std::hint::black_box(value + 1)
}

#[spanscope::trace(root, name = "overhead.root")]
fn root_loop() {
    (0..CALLS).fold(0, |value, _| tiny(value));
}

#[spanscope::trace(name = "overhead.plain")]
fn plain_loop() {
    (0..CALLS).fold(0, |value, _| tiny(value));
}

#[spanscope::trace(root, name = "overhead.spin")]
fn spin() {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(20) {}
}

fn chain<'a>(profile: &'a Snapshot, name: &str) -> &'a ChainSnapshot {
    let named = |chain: &&ChainSnapshot| {
        chain.path.len() == 1 && profile.spans[chain.path[0] as usize].name == name
    };
    profile.chains.iter().find(named).unwrap()
}

/// Self time and inclusive time of `run`, a loop recorded as `name`.
fn measure(name: &str, run: fn()) -> (u64, u64) {
    run();
    let before = snapshot();
    run();
    let after = snapshot();
    let (before, after) = (chain(&before, name), chain(&after, name));
    let charged = after.overhead_ns - before.overhead_ns;
    assert!(charged > 0, "{name}");
    let own = after.self_ns - before.self_ns;
    let total = after.total_ns - before.total_ns;
    assert!(own + charged <= total + 1_000, "{name}");
    (own, total)
}

#[test]
fn a_loop_over_tiny_calls_is_not_charged_for_tracing_them() {
    for (name, run) in [
        ("overhead.root", root_loop as fn()),
        ("overhead.plain", plain_loop),
    ] {
        // Nearly all of the loop is tracing. Other programs can only slow a round down,
        // so the best one counts. Uncorrected, over 0.8 of it would be left.
        let shares = (0..ROUNDS).map(|_| measure(name, run));
        let best = shares
            .map(|(own, total)| own as f64 / total as f64)
            .fold(1.0, f64::min);
        assert!(best < 0.65, "{name}: {best:.2} of the loop is left");
    }
    let cost = snapshot().span_cost;
    assert!(cost.inner_ns + cost.outer_ns > 0);
    assert!(cost.root_inner_ns + cost.root_outer_ns > 0);
    // Real work stays.
    spin();
    assert!(chain(&snapshot(), "overhead.spin").self_ns >= 19_900_000);
}
