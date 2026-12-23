//! Exports the current capture and checks the evidence every root must satisfy.
#![allow(dead_code)]

use spanscope::profile::{Profile, Root};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The profile as a reader sees it, after a round trip through JSON.
pub fn export() -> Profile {
    let path = std::env::temp_dir().join(format!(
        "spanscope-evidence-{}-{}.json",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let config = spanscope::config::ConfigBuilder::new()
        .output(&path)
        .format(spanscope::config::OutputFormat::Json)
        .auto_flush(false)
        .overwrite(true)
        .resolve()
        .unwrap();
    let snapshot = spanscope::collection::snapshot();
    spanscope::export::write_snapshot(&snapshot, &config).unwrap();
    let profile: Profile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    for root in &profile.roots {
        check(root);
    }
    profile
}

/// Invariants of the exported causal evidence.
fn check(root: &Root) {
    let execution = &root.execution;
    let invocations = execution
        .invocations
        .iter()
        .map(|invocation| (invocation.id, invocation))
        .collect::<HashMap<_, _>>();
    let segments = execution
        .segments
        .iter()
        .map(|segment| (segment.id, segment))
        .collect::<HashMap<_, _>>();
    let mut threads = HashMap::<u32, Vec<(u64, u64)>>::new();
    for segment in &execution.segments {
        let owner = invocations[&segment.invocation];
        assert!(owner.t_start_ns <= segment.t_start_ns);
        assert!(segment.t_start_ns <= segment.t_end_ns);
        assert!(segment.t_end_ns <= owner.t_end_ns);
        threads
            .entry(segment.thread)
            .or_default()
            .push((segment.t_start_ns, segment.t_end_ns));
    }
    for intervals in threads.values_mut() {
        intervals.sort_unstable();
        assert!(intervals.windows(2).all(|pair| pair[0].1 <= pair[1].0));
    }
    for edge in &execution.dependencies {
        assert!(edge.from < edge.to);
        assert!(segments[&edge.from].t_end_ns <= segments[&edge.to].t_start_ns);
    }
}

pub fn span_name(profile: &Profile, chain: u32) -> &str {
    let span = *profile.chains[chain as usize].path.last().unwrap();
    &profile.spans[span as usize].name
}

/// The only retained root of the named function.
pub fn only_root<'a>(profile: &'a Profile, name: &str) -> &'a Root {
    let mut roots = profile
        .roots
        .iter()
        .filter(|root| profile.spans[root.span as usize].name == name);
    let root = roots.next().expect("root was retained");
    assert!(roots.next().is_none(), "{name} ran more than once");
    root
}

/// Function that owns a segment.
pub fn owner<'a>(profile: &'a Profile, root: &Root, segment: u64) -> &'a str {
    let segment = root
        .execution
        .segments
        .iter()
        .find(|item| item.id == segment)
        .unwrap();
    let invocation = root
        .execution
        .invocations
        .iter()
        .find(|item| item.id == segment.invocation)
        .unwrap();
    span_name(profile, invocation.chain)
}
