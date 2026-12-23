//! Initial synchronous instrumentation baseline; interpretation lives in docs.
//!
//! Run it with and without the `dataflow` feature to see what `flow` costs: the
//! declared functions are then the same as the others, or also record their data.
#![allow(missing_docs)] // Criterion generates public benchmark functions.

use criterion::{black_box, criterion_group, criterion_main, BenchmarkId, Criterion};
use std::time::{Duration, Instant};

/// Calls in one root, below its evidence limits.
const CALLS: u64 = 1_000;

#[spanscope::trace]
#[inline(never)]
fn instrumented(value: u64) -> u64 {
    black_box(value.wrapping_add(1))
}

#[spanscope::trace(flow)]
#[inline(never)]
fn declared(value: u64) -> u64 {
    black_box(value.wrapping_add(1))
}

#[spanscope::trace]
#[inline(never)]
fn instrumented_slice(values: &[u64]) -> u64 {
    black_box(values.len() as u64)
}

#[spanscope::trace(flow)]
#[inline(never)]
fn declared_slice(values: &[u64]) -> u64 {
    black_box(values.len() as u64)
}

#[inline(never)]
fn plain(value: u64) -> u64 {
    black_box(value.wrapping_add(1))
}

#[spanscope::trace(root)]
fn repeat(calls: u64, mut call: impl FnMut() -> u64) -> Duration {
    let start = Instant::now();
    for _ in 0..calls {
        black_box(call());
    }
    start.elapsed()
}

/// Mean cost of a call inside roots of [`CALLS`] calls each.
fn rooted(iterations: u64, mut call: impl FnMut() -> u64) -> Duration {
    let full = (0..iterations / CALLS).map(|_| CALLS);
    full.chain([iterations % CALLS])
        .map(|calls| repeat(calls, &mut call))
        .sum()
}

fn compare(c: &mut Criterion) {
    c.bench_function("plain_call", |b| b.iter(|| black_box(plain(black_box(1)))));
    c.bench_function("instrumented_call", |b| {
        b.iter(|| black_box(instrumented(black_box(1))))
    });
    c.bench_function("flow_call", |b| {
        b.iter(|| black_box(declared(black_box(1))))
    });
    c.bench_function("rooted_call", |b| {
        b.iter_custom(|n| rooted(n, || instrumented(black_box(1))))
    });
    c.bench_function("rooted_flow_call", |b| {
        b.iter_custom(|n| rooted(n, || declared(black_box(1))))
    });
    for length in [16_u64, 1_024] {
        let values = (0..length).collect::<Vec<_>>();
        c.bench_with_input(
            BenchmarkId::new("rooted_slice", 8 * length),
            &values,
            |b, values| b.iter_custom(|n| rooted(n, || instrumented_slice(black_box(values)))),
        );
        c.bench_with_input(
            BenchmarkId::new("rooted_flow_slice", 8 * length),
            &values,
            |b, values| b.iter_custom(|n| rooted(n, || declared_slice(black_box(values)))),
        );
    }
}

criterion_group!(benches, compare);
criterion_main!(benches);
