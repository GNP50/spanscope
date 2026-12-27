//! Exclusive times leave out what tracing costs; inclusive times say how much.
#![cfg(feature = "enabled")]

use spanscope::collection::{snapshot, ChainSnapshot, Snapshot};
use std::time::{Duration, Instant};

const CALLS: u64 = 200_000;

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

#[test]
fn a_loop_over_tiny_calls_is_not_charged_for_tracing_them() {
    root_loop();
    plain_loop();
    spin();
    let profile = snapshot();
    let cost = profile.span_cost;
    assert!(cost.inner_ns + cost.outer_ns > 0);
    assert!(cost.root_inner_ns + cost.root_outer_ns > 0);
    for name in ["overhead.root", "overhead.plain"] {
        let chain = chain(&profile, name);
        assert!(chain.overhead_ns > 0, "{name}");
        assert!(chain.self_ns + chain.overhead_ns <= chain.total_ns + 1_000);
        // Nearly all of the loop is tracing. The bound is loose for busy machines.
        assert!(
            chain.self_ns < chain.total_ns / 2,
            "{name}: {} of {} ns",
            chain.self_ns,
            chain.total_ns
        );
    }
    // Real work stays.
    assert!(chain(&profile, "overhead.spin").self_ns >= 19_900_000);
}
