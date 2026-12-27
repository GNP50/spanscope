# Declare data flow

With the `dataflow` feature, a traced function can declare which data it reads and writes:

```rust
#[spanscope::trace(flow)]                                      // from the signature
fn score(rows: &[Row], state: &mut Totals) -> Vec<f64> { /* ... */ }

#[spanscope::trace(flow(in = (rows, self.scale), inout = (state), out = result))]
fn score_scaled(&self, rows: &[Row], state: &mut Totals, log: &Log) -> Vec<f64> { /* ... */ }
```

Alone, `flow` treats every argument as read, `&mut` arguments also as written, and the return value as written. Explicit lists replace that; `result` is the return value, and whatever they leave out counts as irrelevant, which is a promise you make. Inside a root, each call then records its inputs on entry and its outputs on exit, and export links the calls that touched the same datum:

| Dependency | Meaning |
| --- | --- |
| `read_after_write` | The later call used what the earlier one produced. |
| `write_after_read`, `write_after_write` | The later call overwrote the same datum. Working on a copy would remove the conflict. |

A datum is recognized in one of these ways, and the profile says which:

- `object`: a `#[derive(Tracked)]` instance with an ID, plus a version that grows with each change of its state (needs `object-tracking`). Nested instances count separately.
- `fingerprint`: a 64-bit hash of the content through `MemoKey`. Values of less than `SPANSCOPE_FLOW_MIN_BYTES` (default 16) and uniform content such as zeros and empty collections are marked `weak`: equal values may well be a coincidence. Scalars are therefore always weak.
- `address`: only a memory address, for a reference whose type is neither `Tracked` nor `MemoKey`. Addresses are reused, so this never proves a dependency by itself, and the call's evidence is partial. Dependencies found only through overlapping addresses are marked `approximate`.

Export also adds `analysis.sections["parallelism"]`, which looks for calls that run one after the other without needing each other:

- **Pairs.** Two functions called by the same caller are `conflict` when at least one observed case ordered them, directly or through other calls, with the data that did; `independent_observed` when no case did and the evidence of every case is complete; `likely_independent` when no case did but the evidence of a few, at most 5% of at least 10, is incomplete; and `unknown` otherwise, for example because one of them has no `flow` or because they share a weak value.
- **Runs.** For each root with complete causal evidence: T1 (all active time), T∞ (the longest chain of dependencies), T1/T∞, and the time a list scheduler would need on 2, 4, 8, and 16 cores. Declared calls may start as soon as their caller reaches them and their data exists; calls without a declaration keep their place.
- **Groups.** Sibling functions without a conflict between any two, by the time that overlapping them would save. A `parallel.candidate` insight appears only for at least 10 cases of every pair and a saving above 5% of the runs' active time. A group with `likely_independent` pairs says how many cases are in doubt; it is listed only where it would save more than the proven groups of the same caller.

All these times are upper bounds: they ignore threads, locks, the allocator, and shared caches. `independent_observed` describes what these runs declared, not what the code may do, so read the functions before changing anything. Runs whose evidence was released to save memory are counted but not analysed. Try `cargo run --release -p spanscope --features dataflow,object-tracking --example independent_branches`.

What this cannot see: globals, `thread_local!`, interior mutability, I/O, memory behind a nested pointer of an unhashed type, and code without a declaration, including the lines between two calls. If the caller computes `x + 1` from one result and passes it to the next call, there is no link; the second call's input is then marked `untraced`. A missing dependency is never proof of independence. Hashing takes time proportional to the size of the data on every call, and `MemoKey` clones it; that time is left out of self times and segments, but not of inclusive durations. Each root keeps 16,384 accesses (`SPANSCOPE_FLOW_LIMIT`) and is marked `truncated` beyond that. Functions returning a boxed future are rejected, as are written arguments on functions returning borrowed data.
