# Memoize pure functions

The `memo` feature caches results of pure functions. Unlike the other features it changes behaviour, so it does not imply `enabled` and pulls in no extra dependencies; without it, `#[memo]` returns the function unchanged.

```rust
use std::sync::Arc;

#[spanscope::memo(
    key = (fiber.length, frequency, baud_rate), // default: every argument
    max_entries = 32,                            // or max_bytes = 512 << 20
    on_full = skip,                              // or clear
    toggle = "APP_ETA_CACHE",                    // "0" bypasses the cache
    verify = "APP_ETA_VERIFY",                   // "1" recomputes every hit and panics on mismatch
    name = "eta",                                // default: module::function
)]
fn eta(fiber: &Fiber, frequency: f64, baud_rate: u32) -> Option<Arc<Grid>> { /* ... */ }
```

Keys are stored in full through `MemoKey`, never as a hash; floats compare by bit pattern, so `0.0` and `-0.0` are different keys. Results are cloned on every hit, so return `Arc<T>` for large values. `Some`/`Ok` results are cached and `None`/`Err` are not, unless `cache_none = true`. `max_bytes` measures keys and values with `MemoSize` (or `value_size = path`), and `verify` compares with `MemoEq` (or `verify_eq = path`). `scope = field(self.cache)` uses a per-instance `spanscope::memo::Cache<K, V>` field whose clone is empty. `spanscope::memo::stats("eta")` and `clear("eta")` address a function by name. With `enabled`, the counters (hits, misses, inserts, evictions, bypasses, verify failures, entries, estimated bytes) are exported in the profile's `memo.functions`, and each traced root records `memo.<name> = hit | miss | bypass`. Place `#[memo]` either above or below `#[trace]`: hits are timed either way.

Methods of a generic `impl` and trait default methods keep a separate cache for each concrete type; `stats` and `clear` cover all of them.

Limits: functions with their own type parameters, `async`, `const`, and `unsafe` functions and `impl Trait` arguments are rejected at compile time. `&mut` arguments must be left out of an explicit `key`, and you are responsible for them not affecting the result. No lock is held while the body runs, so concurrent misses on the same key may compute it more than once; the first result is kept. Run `cargo run -p spanscope --features memo --example memo`.

To find candidates before caching anything, add `memo_probe` to a traced function (needs only `enabled`):

```rust
#[spanscope::trace(memo_probe(result))]           // or memo_probe, memo_probe(key = (a, b), result, values)
fn propagate(state: &State, hops: u32) -> Option<Path> { /* ... */ }
```

Each observed call records a 64-bit fingerprint of its arguments (through `MemoKey`, receiver excluded by default) and, with `result`, of its return value. The profile's `memo.probes` reports per span the calls, distinct argument fingerprints, repeated calls, and the inclusive and exclusive time spent on repetitions, which is what a cache could save. `small_caches` tells how many calls a cache of the last 1, 16, or 64 results would have answered: when the last result alone answers most of them, a local variable does the job and no cache is needed. `top_args` lists the most repeated arguments by fingerprint. With `values` it also shows the first 120 bytes of their `Debug` text, which then **ends up in the profile**: leave it out where arguments may hold passwords or personal data. Export turns them into deterministic insights: `memo.candidate` when at least 10 calls repeat their arguments at least half the time, and `memo.inconsistent` when the same arguments produced different results, a sign that the function depends on outside state. Fingerprints are hashes, so these are hints: check purity, for example with `#[memo]` verify mode, before caching. Up to 100,000 distinct fingerprints are kept per span; each call takes a lock and clones its key; sampled-out calls and calls that unwind are not recorded; async functions and `track(...)` are not supported.
