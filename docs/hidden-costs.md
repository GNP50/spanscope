# Find hidden costs

A list of traced functions shows only what you thought of tracing, and only how long it took. The **Hidden costs** view of the report adds five things that such a list misses. Each works alone; add the ones you need.

## Untraced functions

A slow function without a span hides in the self time of its caller. The `sampler` feature finds it: while the program runs, a thread interrupts the others, once for every 4 ms of processor time that each has used, and notes their call stacks with the open span. The samples therefore follow the work done, not the threads that only queue for a processor. The report lists the untraced functions of your program with at least 5% of the samples, the span whose time hides them, and the line where to add `#[trace]`.

```toml
[dependencies]
spanscope = { git = "https://github.com/GNP50/spanscope", features = ["sampler"] }

[profile.release]
debug = "line-tables-only"   # names and lines; does not slow the program down
```

```sh
RUSTFLAGS="-C force-frame-pointers=yes" cargo run --release
```

Without line tables the sampler cannot tell your code from its dependencies. For an async program prefer `debug = 1`: line tables leave out the names of inlined async functions, and the time of one without `#[trace]` then goes to the function that awaits it. Without frame pointers it still sees the function that was running, but often not its callers; the report counts those stacks and says so. The sampler starts with `ConfigBuilder::init` or `init_from_args`. `SPANSCOPE_SAMPLER_RATE` changes the rate, up to 1000 per second, and `0` turns it off. The default slowed a busy test program down by about 3%.

It runs on Linux with the GNU C library (x86-64 and ARM64) and needs no privileges. It uses the `SIGPROF` signal, so do not combine it with another profiler that does. Waiting threads are not sampled: use the I/O calls below to find waiting. At least 100 samples, less than half a second of work, are needed for a suggestion.

## I/O calls

The `io-tracker` feature counts the I/O functions of the C library that each traced function calls: reads and writes, with their bytes, file lookups such as `open` and `stat`, and waits. The time includes waiting. Two insights come from it: `io.small_transfers` when data moves in many small pieces, which a buffer would avoid, and `io.metadata` when a function looks up files again and again.

Calls are charged to the innermost open span; the report shows them with and without callees. It works on the same platforms as the sampler. Not seen are system calls that a program makes without the C library, for example through `rustix` or `io_uring`, statically linked C libraries, and calls that the C library makes inside others, such as those of `realpath`.

## Waits for other threads

A function that waits for a lock looks slow, although it does nothing. `io-tracker` also counts how often and how long each function slept to wait for another thread:

| Operation | The function waited for |
| --- | --- |
| `lock` | A `Mutex` or `RwLock` of the standard library that another thread held |
| `park` | Another thread to wake it: `thread::park`, channels, the end of `thread::scope` |
| `futex` | A `Condvar`, or a lock of another library such as `parking_lot` |
| `pthread_join` | The end of a thread, in `JoinHandle::join` |

The insight `wait.lock` names functions that lost at least 5% of the recorded time to locks, and a hotspot says how much of its time was waiting. A thread that gets the lock without going to sleep is not counted, nor is the short spinning before it sleeps. The kinds are read from the values that the standard library passes to the kernel, so another library that uses the same values can be counted as `lock` or `park`.

The report also shows how many cores the process kept busy while runs were open; this needs only the `enabled` feature, on Linux or macOS. When several threads did less than half of what they could, and runs were open for at least half of the recording, the insight `cores.idle` says so. It counts the whole process, so work without spans is included. It cannot tell a thread that waits from one that other programs keep off the processor, so record on a quiet machine.

## Growth with the input

Declare the size of the input, and export relates it to the duration of every single call:

```rust
#[spanscope::trace(size = items.len())]
fn deduplicate(items: &[Item]) -> Vec<Item> { /* ... */ }

#[spanscope::trace]
fn load(path: &Path) -> Vec<Row> {
    let rows = read(path);
    spanscope::size!(rows.len());   // when the size is known only later
    parse(rows)
}
```

The report names the simplest model, from O(1) to O(n³), that describes the durations with a typical error of at most 25%, and draws it over the measurements. Growth above linear becomes the insight `growth.superlinear`, with the factor to expect for an input of twice the size. It takes at least 8 calls and 4 different sizes, the largest 8 times the smallest. Caches make large inputs slower per element, so a linear function can look slightly worse than it is.

This needs only the `enabled` feature. To relate whole runs to a metric, see [Find patterns across runs](patterns.md).

## Repeated calls

`#[trace(memo_probe)]` counts the calls whose arguments came before, the time they took, and how many of them a cache of the last 1, 16, or 64 results would have answered. See [Memoize pure functions](memoization.md).

## Try it

The example has one of each:

```sh
RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  cargo run --release -p spanscope --features io-tracker,sampler --example hidden_costs \
  -- --spanscope-output profile.json
cargo spanscope profile.json --open
```
