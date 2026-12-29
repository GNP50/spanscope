//! What one event costs the observed program, which waits while a block is read.
#![allow(missing_docs)]

use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use spanscope_core::config::ConfigBuilder;
use spanscope_core::ingest::{self, wire::flag, wire::kind};
use spanscope_core::profile::Runtime;

fn put(block: &mut Vec<u8>, kind: u8, flags: u8, site: u32, words: [u64; 3]) {
    block.extend([kind, flags, 0, 0]);
    block.extend(site.to_le_bytes());
    words
        .iter()
        .for_each(|word| block.extend(word.to_le_bytes()));
}

fn events(criterion: &mut Criterion) {
    let runtime = Runtime {
        language: "bench".into(),
        version: "1".into(),
        package: "bench".into(),
        package_version: "1".into(),
        parallelism: None,
    };
    let output = std::env::temp_dir().join("spanscope-bench-ingest.json");
    ingest::start(ConfigBuilder::new().output(output), runtime).unwrap();
    let outer = ingest::site("outer", "bench.x", 1, &[]).unwrap();
    let inner = ingest::site("inner", "bench.x", 2, &[]).unwrap();
    let track = ingest::open_track(None).unwrap();
    let mut group = criterion.benchmark_group("ingest");
    // 64 KiB: one outer call with 1023 inner ones.
    group.throughput(Throughput::Elements(2_048));
    for (name, root) in [("plain", 0), ("under_a_root", flag::ROOT)] {
        let mut block = Vec::new();
        put(&mut block, kind::START, root, outer, [1, 0, 1_000]);
        for call in 1..1_024 {
            let at = 1_000 + call * 100;
            put(&mut block, kind::START, 0, inner, [1 + call, 1, at]);
            put(&mut block, kind::END, 0, 0, [1 + call, 0, at + 50]);
        }
        put(&mut block, kind::END, 0, 0, [1, 0, 200_000]);
        group.bench_function(name, |bencher| {
            bencher.iter(|| ingest::submit(track, &block).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, events);
criterion_main!(benches);
