# Features and current limits

| Feature | Effect |
| --- | --- |
| default | Instrumentation is disabled; annotated functions remain usable. |
| `enabled` | Collects sync/async spans, metrics, root samples, and profile export. |
| `serialization`, `schema` | Expose profile contracts and schema generation without requiring collection. |
| `memory` | Samples Linux process RSS at root entry and exit. |
| `alloc-tracker` | Adds an opt-in `TrackingAllocator` wrapper for gross allocation counts and requested bytes; the application must install it as its global allocator. |
| `viewer` | With `SPANSCOPE_OPEN=1`, emits the offline HTML alongside a runtime-exported profile and asks the system to open it. |
| `io-tracker` | Counts the I/O calls of each function (reads, writes, file lookups) and its waits for locks and other threads, with their bytes and time. Implies `enabled`; Linux with the GNU C library, and nothing elsewhere. |
| `sampler` | Interrupts working threads 250 times per second of their processor time to find untraced functions that take processor time. Implies `enabled`; same platforms. |
| `ml` | Adds pattern analysis at export: run clustering, outlier runs, duration level shifts, growth-model fits against root metrics, and object churn, each with evidence-backed insights. |
| `object-tracking` | Records field accesses and value changes of `#[derive(Tracked)]` instances passed to `#[trace(track(...))]` functions. Implies `enabled`. |
| `dataflow` | Records the data that `#[trace(flow)]` functions declare to read and write, the dependencies between calls, and an estimate of what overlapping them could save. Implies `enabled`; add `object-tracking` to recognize `Tracked` instances. |
| `memo` | Activates `#[memo]` function memoization. Does not imply `enabled`; combined with it, exports per-function cache counters. |

The profile contains exact integer counters, but charts may use approximate floating-point coordinates for very large values. Root interval evidence can be partial or truncated; the flame graph and caller network are aggregates, **not an exact concurrent critical path**. Each retained root also has exclusive segments and the spawn, join and sequential edges between them. Their status is `complete` only when nothing was lost and every attached piece of work has a declared join; the Timeline view highlights a critical path only then. The individual-call list only shows retained evidence. Deterministic insights describe observed evidence rather than proving a defect, and pattern sections report insufficient data rather than guessing. File reading, gzip decompression, validation, and indexing run in a worker, but the complete profile and index are still held in memory; the 50 MiB inline setting is a delivery threshold, not a tested capacity limit. Chromium browsers exposing the File System Access API also show **Live follow**, which reloads a selected profile when it changes. Synchronous instrumentation has not yet met the project's <50 ns median target.
