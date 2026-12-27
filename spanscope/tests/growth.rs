//! `#[trace(size = ...)]` and `size!`: growth of single calls within one run.
#![cfg(feature = "enabled")]

use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::profile::Profile;
use spanscope::trace;

/// Work whose duration follows `steps`.
fn work(steps: u64) {
    for step in 0..steps {
        std::hint::black_box(step);
    }
}

#[trace(name = "growth.pairs", size = items.len())]
fn pairs(items: Vec<u32>) {
    work((items.len() * items.len()) as u64);
}

#[trace(name = "growth.scan", size = count, memo_probe(key = (count)))]
fn scan(count: u64) -> u64 {
    work(count * 200);
    count
}

fn manual(count: u64) {
    let _span = spanscope::span!("growth.manual");
    spanscope::size!(count);
    // A child's size does not replace the caller's.
    scan(8);
    work(count * 200);
}

#[trace(name = "growth.few", size = count)]
fn few(count: u64) {
    work(count);
}

/// A size with no open call has nowhere to go.
fn unmeasured() {
    spanscope::size!(3_u32);
}

#[trace(root, name = "growth.run")]
fn run() {
    for size in [16, 32, 64, 128, 256, 512, 1_024] {
        for _ in 0..6 {
            pairs(vec![0; size]);
            scan(size as u64);
            manual(size as u64);
        }
    }
    few(1);
}

fn export() -> Profile {
    let path = std::env::temp_dir().join(format!("spanscope-growth-{}.json", std::process::id()));
    let config = ConfigBuilder::new()
        .output(&path)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .resolve()
        .unwrap();
    spanscope::export::write_snapshot(&snapshot(), &config).unwrap();
    let profile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    profile
}

#[test]
fn one_run_is_enough_to_see_how_calls_grow() {
    unmeasured();
    run();
    let profile = export();
    let functions = profile.analysis.sections["growth"].data["functions"]
        .as_array()
        .unwrap();
    let function = |name: &str| {
        let named = |id: u64| profile.spans[id as usize].name == name;
        let mut functions = functions.iter();
        functions
            .find(|function| named(function["span"].as_u64().unwrap()))
            .unwrap()
    };
    assert_eq!(functions.len(), 4);
    assert_eq!(function("growth.pairs")["calls"], 42);
    assert_eq!(
        function("growth.pairs")["points"].as_array().unwrap().len(),
        7
    );
    assert_eq!(function("growth.scan")["calls"], 84);
    assert_eq!(function("growth.manual")["calls"], 42);
    let few = function("growth.few");
    assert_eq!(
        (&few["enough_data"], &few["model"]),
        (&false.into(), &().into())
    );

    // A busy machine can blur a curve, but not turn a square into a line.
    let quadratic = &function("growth.pairs")["model"];
    assert!(quadratic == "O(n²)" || quadratic.is_null(), "{quadratic}");
    let superlinear = profile
        .analysis
        .insights
        .iter()
        .filter(|insight| insight.kind == "growth.superlinear")
        .map(|insight| {
            profile.spans[insight.evidence.spans[0] as usize]
                .name
                .as_str()
        });
    assert!(superlinear.clone().all(|name| name == "growth.pairs"));
    assert_eq!(superlinear.count(), usize::from(!quadratic.is_null()));
}
