# spanscope

Runtime facade, collector, and profile schema v1. Default features leave
tracing disabled. With `enabled`, `#[trace]`, `span!`, `metric!`, `attribute!`,
and `outcome!` collect
synchronous and async call chains, bounded root snapshots and per-thread
aggregates. Async bodies are traced only after their first poll; their context is
installed for each poll and removed before suspension.

`attribute!("request.kind", value)` attaches bounded string context to active
roots and `outcome!("ok")` records the application-defined result. Each root
keeps at most 64 attributes; values are truncated to 1024 UTF-8 bytes and the
outcome to 128 bytes. Repeated keys keep their last value.

`spanscope::context::propagate()` captures logical ancestry and root identity.
Use `handle.attach()` in a synchronous worker scope or `handle.wrap(future)`
for a spawned future. A root retained while a propagation handle or attached
child remains outstanding is marked incomplete. Call `handle.join_point()` in the
parent right after it waited for the attached work: that records the join, which is
never inferred. `snapshot()` contains every call that has ended on any thread,
also on threads that sleep or never exit; `pending_threads` names the other
threads that were still inside a call.

Tracing a call costs a few hundred nanoseconds, most of it in the caller. The cost is
measured on empty calls at the first span and left out of every `self_ns`, so
a loop over many tiny functions does not look expensive by itself. Inclusive
times, percentiles, and run durations stay raw clock readings; `overhead_ns` of each
chain estimates how much of them is tracing, `meta.capture.span_cost` holds the
measured cost, and the `capture.overhead` insight names functions that cost more to
trace than to run. The estimate is deliberately low, does not cover async functions
or contention between threads, and can be switched off with
`SPANSCOPE_SUBTRACT_OVERHEAD=0`.

With `memory`, Linux roots sample process RSS at entry and exit. With
`alloc-tracker`, applications can explicitly install:

```rust
#[global_allocator]
static ALLOC: spanscope::TrackingAllocator<std::alloc::System> =
    spanscope::TrackingAllocator::new(std::alloc::System);
```

The wrapper is never installed automatically. Once installed, every chain
reports a heap balance in its optional `memory` section, and every root its
own: bytes allocated and freed directly and including children, the net
change per call (positive values mean memory still alive after return), the
per-call high-water mark above the entry level with a histogram and
p50/p90/p99, and the number of calls that retained memory. A deallocation is
charged to the span that frees the block; a reallocation counts as allocating
the new size and then freeing the old one. Sizes are requested bytes, not
allocator block sizes. Export adds `memory.retention`, `memory.peak`,
`memory.churn`, and `memory.peak_variance` insights, and the text report a
heap table. The `memory_profile` example generates
`viewer/fixtures/memory.json`. Runnable `tokio_tasks`,
`rayon_workers`, `recursion`, and `export_profile` examples show usage.

With `memo`, `#[memo]` caches results of pure functions, independently of
`enabled`; see `spanscope::memo` for keys (`MemoKey`), limits, the `toggle`
and `verify` switches, and per-instance `Cache` fields. With both features,
export adds per-function counters in the profile's `memo.functions`.
`#[trace(memo_probe)]` (only `enabled` needed) fingerprints arguments and
results and reports memoization candidates in `memo.probes` and insights, with the
calls that a cache of 1, 16, or 64 results would have answered. The `memo`
example and the `memo_hit` benchmark show usage and the cost of a hit.

`#[trace(size = items.len())]`, or `spanscope::size!(n)` inside the function, declares
the size of a call's input. Export fits the durations of single calls against it in
`analysis.sections["growth"]` and reports growth above linear.

With `io-tracker`, the crate wraps the I/O functions of the GNU C library on Linux and
charges their calls, bytes, errors, and time to the innermost open span, in
`analysis.sections["io"]`. System calls made without the C library, for example through
`rustix` or `io_uring`, are not seen. The same section counts the time that a function
slept to wait for a lock (`lock`), to be woken (`park`), for a condition variable or a
lock of another library (`futex`), or for a thread to end (`pthread_join`). With `sampler`, a
thread interrupts the working threads `SAMPLER_RATE` times per second of their processor
time (250 by default, at most 1000, 0 to stop it) with `SIGPROF`, so it cannot be combined with another profiler that uses that signal. It
costs about 3% at the default rate and starts with `ConfigBuilder::init` or
`init_from_args`. `analysis.sections["sampling"]` then lists untraced functions that take
processor time. Build with `debug = "line-tables-only"` to name them and with
`-C force-frame-pointers=yes` to see their callers. The
[hidden costs guide](https://gnp50.github.io/spanscope/guides/hidden-costs/)
has the details, and the `hidden_costs` example shows all of it.

On Linux and macOS, `analysis.sections["cores"]` tells how many processors the process
kept busy while roots were open. `meta.build` keeps the compiler options of the crates
with `#[trace]` functions that change speed, never paths, so that two profiles can be
checked to come from equal builds.

The macros find the crate through `CARGO_MANIFEST_DIR`. Without it, as in Bazel, they
use the name `spanscope`.

To write a profile, initialize before the first span and flush after workers join:

```rust,no_run
use spanscope::config::{ConfigBuilder, OutputFormat};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    ConfigBuilder::new()
        .output("profile.json.gz")
        .format(OutputFormat::Gzip)
        .auto_flush(false)
        .init()?;
    // Run instrumented application work, then join its workers.
    spanscope::export::flush()?;
    Ok(())
}
```

`ConfigBuilder::init` is required for file output. It resolves builder values
over `SPANSCOPE_*` environment values over defaults. Supported keys are
`OUTPUT`, `FORMAT` (`json`, `gzip`, `text`), `SAMPLE_RATE`, `MAX_ROOTS`,
`SUBTRACT_OVERHEAD`, `SAMPLER_RATE`, `AUTO_FLUSH`, `OVERWRITE`, `PROGRAM`, `VERSION`, and `GIT_SHA`.
`init_from_args(args)` recognizes the corresponding `--spanscope-*` flags and
returns application arguments unchanged. Automatic flush defaults to on after
explicit initialization and is best effort at normal process exit only; a forked
child does not write the profile of its parent. Explicit
flush returns I/O errors and is the reliable path. Flushes replace the file
atomically by default; `overwrite(false)` refuses an existing destination. A
symbolic link is kept and its target replaced; devices, pipes, and
`/dev/stdout` are written to directly.

Memory is bounded. Completed roots share about 32 MiB beyond the `MAX_ROOTS`
count: the oldest roots first lose their intervals, with evidence marked
`truncated`, and are then evicted and counted in `evicted_roots`. Roots still
running share another 32 MiB for their own evidence. Chains keep 1024 levels;
deeper recursion is counted at the last level and reported by the
`capture.depth_limit` insight. Beyond 262,144 distinct chains, calls on new
chains are counted in `dropped_records`.

JSON and gzip arrays are serialized incrementally through a buffered writer.
Stable descriptor and chain IDs are assigned at export time after sorting;
root UUIDs and timings remain specific to each run. `snapshot_complete` reports
thread acknowledgement, while active invocations are still excluded.

Each retained root divides its invocations into exclusive active segments, cut at
calls, `propagate()`, `join_point()`, and suspensions, and lists what ordered them:

- `sequential`: consecutive segments of one invocation, a call, or a return;
- `spawn`: from the segment that ended at `propagate()` to the first span of the
  worker that called `attach()` (or of the wrapped future);
- `join`: from the last attached span to the segment that starts at `join_point()`.

The evidence is `complete` only when no invocation was lost, no attached work was
still running, and every attachment that ran a span has a declared join. Otherwise it
is `partial`, or `truncated` past 4,096 invocations or 16,384 events per root; a
truncated root has no segments, because time of the lost calls would be charged to
their callers. Work started without a propagation handle is not visible at all.

With `dataflow`, `#[trace(flow)]` or
`#[trace(flow(in = (a, b), inout = (state), out = result))]` declares what a function
reads and writes. Each root's `execution.flow` then lists the data (`Tracked` instances
with versions, `MemoKey` fingerprints, or bare addresses), every access, and the
`read_after_write`, `write_after_read`, and `write_after_write` dependencies between
calls that do not contain each other. Small or uniform values are `weak`
(`SPANSCOPE_FLOW_MIN_BYTES`, default 16) and links through addresses alone are
`approximate`. `SPANSCOPE_FLOW_LIMIT` (default 16,384) bounds the accesses of a root;
beyond it the status is `truncated`. A call is complete only if all its data could be
identified. Export adds `analysis.sections["parallelism"]`: pairs of sibling calls
classified as `independent_observed`, `likely_independent` (a few cases in doubt), `conflict`, or `unknown`, optimistic T1, T∞, and
per-core estimates for each root, and groups of calls without a conflict, from which
come the `parallel.candidate` insights. None of this proves that code is safe to run at
the same time. Outside a root nothing is hashed. Without the feature, the option is
checked and expands to nothing. The
[data flow guide](https://gnp50.github.io/spanscope/guides/parallelism/)
lists what it cannot see.

Export computes
bounded deterministic diagnostics for self-time hotspots, long tails, high
variance, cancellations, allocation concentration, and high call-graph fanout.
The text report shows aggregate chains and capture quality.

The `export_profile` example generates `viewer/fixtures/example.json`, which is
validated against `schema/profile-v1.schema.json`. With the `viewer` feature,
`SPANSCOPE_OPEN=1` also emits a neighboring offline HTML report
(`profile.json` gives `profile.report.html`) and asks the platform opener to
display it. It replaces only an earlier report, and none with
`overwrite(false)`. Without that feature the flush still writes the
profile and prints an actionable diagnostic. Run
`scripts/benchmark_sync.sh` to record host details and Criterion distributions.
The measured warmed synchronous instrumentation cost is about 151 ns on the
development i7-7700, above the <50 ns goal; optimization remains open.

Version 0.1.0 is an early release. Add
`spanscope = { git = "https://github.com/GNP50/spanscope", branch = "multilanguage", features = ["enabled"] }`
to instrument an application; the crate is not on crates.io yet. Requires Rust 1.85 or later.

Licensed under MIT OR Apache-2.0; both license texts are included in this package.
