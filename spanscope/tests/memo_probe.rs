//! `#[trace(memo_probe)]` fingerprints and memoization insights in exported profiles.
#![cfg(feature = "enabled")]

use spanscope::collection::snapshot;
use spanscope::config::{ConfigBuilder, OutputFormat};
use spanscope::export::write_snapshot;
use spanscope::profile::{Profile, Severity};
use std::sync::atomic::{AtomicU64, Ordering};

#[spanscope::trace(root, name = "probe.pure", memo_probe(result))]
fn pure(value: u32) -> u64 {
    std::hint::black_box(u64::from(value) * 3)
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[spanscope::trace(root, name = "probe.impure", memo_probe(result))]
fn impure(value: u32) -> u64 {
    u64::from(value) + COUNTER.fetch_add(1, Ordering::Relaxed)
}

#[spanscope::trace(root, name = "probe.partial", memo_probe(key = (value)))]
fn partial(value: f64, log: &mut Vec<f64>) -> f64 {
    log.push(value);
    value * 2.0
}

#[spanscope::trace(root, name = "probe.unique", memo_probe)]
fn unique(value: u32) -> u32 {
    value
}

#[spanscope::trace(root, name = "probe.cast", memo_probe(key = (value as usize,)))]
fn cast(value: u8) -> u8 {
    value
}

#[spanscope::trace(root, name = "probe.expressions", memo_probe(key = (a as usize, a + b)))]
fn expressions(a: u8, b: u8) -> u8 {
    a.max(b)
}

#[spanscope::trace(root, name = "probe.runs", memo_probe(result, values))]
fn runs(word: &str) -> usize {
    word.len()
}

#[spanscope::trace(root, name = "probe.cycle", memo_probe(values))]
fn cycle(mut value: u32, long: &str) -> usize {
    value += 1;
    value as usize + long.len()
}

struct Grid(u32);

impl Grid {
    #[spanscope::trace(root, name = "probe.method", memo_probe(result))]
    fn cell(&self, row: u32, label: &str) -> Option<String> {
        (row < self.0).then(|| format!("{label}{row}"))
    }
}

fn export() -> Profile {
    // The tests run at the same time in one process.
    static EXPORTS: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "spanscope-probe-{}-{}.json",
        std::process::id(),
        EXPORTS.fetch_add(1, Ordering::Relaxed)
    ));
    let config = ConfigBuilder::new()
        .output(&path)
        .format(OutputFormat::Json)
        .auto_flush(false)
        .program("probe")
        .resolve()
        .unwrap();
    write_snapshot(&snapshot(), &config).unwrap();
    let profile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    profile
}

#[test]
fn probes_report_repetition_and_consistency() {
    for _ in 0..5 {
        for value in 0..4 {
            pure(value);
            impure(value);
        }
    }
    for value in [1, 1, 2] {
        cast(value);
    }
    for (a, b) in [(1, 2), (1, 2), (2, 1)] {
        expressions(a, b);
    }
    let mut log = Vec::new();
    for value in [1.0, 1.0, -0.0, 0.0] {
        partial(value, &mut log);
    }
    for value in 0..20 {
        unique(value);
    }
    let grid = Grid(2);
    for row in [0, 0, 1, 3, 3] {
        grid.cell(row, "r");
    }

    let profile = export();
    let memo = profile.memo.as_ref().expect("memo section");
    let span = |name: &str| {
        profile
            .spans
            .iter()
            .find(|span| span.name == name)
            .unwrap()
            .id
    };
    let probe = |name: &str| {
        memo.probes
            .iter()
            .find(|probe| probe.span == span(name))
            .unwrap()
    };

    let pure_probe = probe("probe.pure");
    assert_eq!(
        (
            pure_probe.calls,
            pure_probe.distinct_args,
            pure_probe.repeated_calls
        ),
        (20, 4, 16)
    );
    assert!(pure_probe.results_checked);
    assert_eq!(pure_probe.inconsistent_args, 0);
    assert!(pure_probe.repeated_ns <= pure_probe.total_ns);
    assert!(pure_probe.repeated_self_ns <= pure_probe.self_ns);

    let impure_probe = probe("probe.impure");
    assert_eq!(
        (
            impure_probe.inconsistent_args,
            impure_probe.inconsistent_calls
        ),
        (4, 16)
    );

    // Keys may be any expression, not only names and fields.
    for name in ["probe.cast", "probe.expressions"] {
        let probe = probe(name);
        assert_eq!((probe.calls, probe.distinct_args), (3, 2), "{name}");
    }

    // Floats fingerprint by bit pattern: 0.0 and -0.0 are distinct.
    let partial_probe = probe("probe.partial");
    assert_eq!(
        (partial_probe.distinct_args, partial_probe.repeated_calls),
        (3, 1)
    );
    assert!(!partial_probe.results_checked);

    let method = probe("probe.method");
    assert_eq!((method.distinct_args, method.repeated_calls), (3, 2));
    assert_eq!(probe("probe.unique").repeated_calls, 0);

    let insights = |kind: &str| {
        profile
            .analysis
            .insights
            .iter()
            .filter(|insight| insight.kind == kind)
            .map(|insight| insight.evidence.spans[0])
            .collect::<Vec<_>>()
    };
    assert!(insights("memo.candidate").contains(&span("probe.pure")));
    assert_eq!(insights("memo.inconsistent"), [span("probe.impure")]);
    let candidate = profile
        .analysis
        .insights
        .iter()
        .find(|insight| insight.kind == "memo.candidate")
        .unwrap();
    assert!(matches!(
        candidate.severity,
        Severity::Info | Severity::Warning
    ));
    assert!(candidate.explanation.contains("20 calls, 4 distinct"));
    assert_eq!(candidate.data["repeated_fraction"], 0.8);
    assert!(!candidate.evidence.chains.is_empty());
}

#[test]
fn probes_say_which_cache_would_do_and_which_values_repeat() {
    // Long runs of one value: a cache of one answers almost everything.
    for word in ["alpha", "beta"] {
        for _ in 0..20 {
            runs(word);
        }
    }
    // Ten values in turn never repeat directly.
    let long = "x".repeat(1_000);
    for _ in 0..6 {
        for value in 0..10 {
            cycle(value, &long);
        }
        // One value is a little more frequent.
        cycle(3, &long);
    }
    let profile = export();
    let probe = |name: &str| {
        let mut probes = profile.memo.as_ref().unwrap().probes.iter();
        probes
            .find(|probe| profile.spans[probe.span as usize].name == name)
            .unwrap()
    };
    let hits = |name: &str| {
        let caches = probe(name).small_caches.iter();
        caches
            .map(|cache| (cache.entries, cache.hits))
            .collect::<Vec<_>>()
    };
    assert_eq!(hits("probe.runs"), [(1, 38), (16, 38), (64, 38)]);
    let top = &probe("probe.runs").top_args;
    assert_eq!(top.len(), 2);
    let mut values = top.iter().map(|top| top.value.as_deref().unwrap());
    assert!(top.iter().all(|top| top.calls == 20));
    assert!(values.any(|value| value == "\"alpha\""));

    assert_eq!(hits("probe.cycle"), [(1, 0), (16, 56), (64, 56)]);
    let top = &probe("probe.cycle").top_args[0];
    assert_eq!(top.calls, 12);
    let value = top.value.as_deref().unwrap();
    // The value on entry, cut after a fixed length.
    assert!(value.starts_with("(3, \"xxx") && value.ends_with('…') && value.len() < 130);
    // Other probes keep no values.
    let mut others = profile.memo.iter().flat_map(|memo| &memo.probes);
    assert!(others.all(|probe| {
        let name = &profile.spans[probe.span as usize].name;
        ["probe.runs", "probe.cycle"].contains(&name.as_str())
            || probe.top_args.iter().all(|top| top.value.is_none())
    }));

    let explanation = |name: &str| {
        let mut insights = profile.analysis.insights.iter();
        let insight = insights.find(|insight| {
            insight.kind == "memo.candidate"
                && profile.spans[insight.evidence.spans[0] as usize].name == name
        });
        insight.unwrap().explanation.as_str()
    };
    assert!(explanation("probe.runs").contains("remembering the last result is enough"));
    assert!(explanation("probe.runs").contains("make up 50% of the calls"));
    assert!(explanation("probe.cycle").contains("A cache of the 16 most recent arguments"));
}
