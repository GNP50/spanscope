//! Deep recursion is recorded in bounded space, with a visible marker.
#![cfg(feature = "enabled")]

use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};

const DEPTH: usize = 6_000;
const LIMIT: usize = 1_024;

#[spanscope::trace(name = "descend")]
fn descend(remaining: usize) {
    if remaining > 1 {
        descend(remaining - 1);
    }
}

#[spanscope::trace(root, name = "descent")]
fn descent() {
    descend(DEPTH);
}

#[test]
fn recursion_past_the_limit_is_counted_at_the_last_level() {
    // With raw exclusive times, the sum below is exact.
    ConfigBuilder::new()
        .subtract_overhead(false)
        .auto_flush(false)
        .init()
        .unwrap();
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(descent)
        .unwrap()
        .join()
        .unwrap();
    let profile = snapshot();
    let calls = |deepest: bool| {
        profile
            .chains
            .iter()
            .filter(|chain| (chain.path.len() == LIMIT) == deepest)
            .map(|chain| chain.count)
            .sum::<u64>()
    };
    assert_eq!(profile.chains.len(), LIMIT);
    // The root is level one, so the levels before the last hold one call each.
    assert_eq!(calls(false), LIMIT as u64 - 1);
    assert_eq!(calls(true), (DEPTH + 1 - (LIMIT - 1)) as u64);
    assert_eq!(profile.dropped_records, 0);

    let root = &profile.roots[0];
    assert_eq!(root.chains.len(), LIMIT);
    assert_eq!(root.invocations.len(), 4_096);
    // Self time is still conserved when calls share a level.
    let self_ns = root.chains.iter().map(|chain| chain.self_ns).sum::<u64>();
    assert_eq!(self_ns, root.duration_ns);

    let output = std::env::temp_dir().join(format!("spanscope-deep-{}.json", std::process::id()));
    let config = ConfigBuilder::new()
        .output(output.clone())
        .format(OutputFormat::Json)
        .auto_flush(false)
        .resolve()
        .unwrap();
    spanscope::export::write_snapshot(&profile, &config).unwrap();
    let json = std::fs::read(&output).unwrap();
    std::fs::remove_file(output).unwrap();
    assert!(json.len() < 16 << 20, "{} bytes", json.len());
    let exported: spanscope::profile::Profile = serde_json::from_slice(&json).unwrap();
    assert!(exported
        .analysis
        .insights
        .iter()
        .any(|insight| insight.kind == "capture.depth_limit"));
}
