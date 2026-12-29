# spanscope-c

C interface of the [spanscope](https://github.com/GNP50/spanscope) profiler. A C or C++
program records spans, metrics and attributes, and the profile opens in the same offline
report as a Rust one. There are two ways to use it, alone or together:

- **Macros** in the source, for the phases you care about.
- **`-finstrument-functions`**, an option of GCC and Clang, for every function without
  touching the source.

Releases will have archives for Linux and macOS with the header, the libraries, and the report
command `bin/cargo-spanscope`, which need no Rust. Until the first one, build the library, which
needs Rust 1.85 or newer:

```sh
cargo build --release -p spanscope-c   # target/release/libspanscope_c.a and .so or .dylib
```

## Macros

```c
#include "spanscope.h"

static void parse(const char *text) {
    SPANSCOPE_SPAN("parse");            /* ends with the block, also on return */
    /* ... */
}

static void handle(const char *request) {
    SPANSCOPE_ROOT("request");          /* each call is a run in the report */
    SPANSCOPE_ATTRIBUTE("kind", "get");
    parse(request);
    SPANSCOPE_METRIC("bytes", 512);
    SPANSCOPE_OUTCOME("ok");
}
```

```sh
cc -Ispanscope-c/include app.c target/release/libspanscope_c.a -lpthread -ldl -lm -o app
SPANSCOPE_OUTPUT=profile.json ./app
cargo run -p cargo-spanscope -- profile.json --output report
```

| Macro | Use |
| --- | --- |
| `SPANSCOPE_SPAN(name)`, `SPANSCOPE_ROOT(name)` | Span until the end of the block (GCC and Clang). The name must be constant; `__func__` works. |
| `SPANSCOPE_BEGIN(id, name)`, `SPANSCOPE_BEGIN_ROOT(id, name)`, `SPANSCOPE_END(id)` | Explicit start and end, for any compiler. |
| `SPANSCOPE_METRIC(name, value)`, `SPANSCOPE_ATTRIBUTE(name, text)`, `SPANSCOPE_OUTCOME(text)` | Annotate the open runs. |
| `SPANSCOPE_ATTACH(context)` | Continue the caller's position on another thread, with `spanscope_context_capture()` in the parent. |

With `-DSPANSCOPE_DISABLED` the macros compile to nothing and the library is not needed.
[`examples/pipeline.c`](examples/pipeline.c) uses all of this, with worker threads.

The profile is written at normal exit. `spanscope_init("profile.json")` chooses the path from
code when called before the first event, and `spanscope_flush()` writes at once and reports
errors.

## Every function

```sh
cc -g -finstrument-functions app.c target/release/libspanscope_c.a -lpthread -ldl -lm -o app
./app
```

On Linux with glibc you can skip linking the library, and load it only when you want a profile:

```sh
SPANSCOPE_OUTPUT=profile.json LD_PRELOAD=target/release/libspanscope_c.so ./app
```

The first function of each thread is a run in the report. Names, files and lines come from
debug information (`-g`). Without it, names come from the symbol table; in a stripped program
they look like `app+0x1234`.

**Exclude small hot functions.** Recording a call costs a few hundred nanoseconds, so a helper
called millions of times slows the program down and makes its caller look expensive. Sort
**Routines** by calls, then rebuild without the functions at the top:

```sh
cc -g -finstrument-functions \
   -finstrument-functions-exclude-function-list=to_float,clamp ...   # GCC; matches substrings
cc -g -finstrument-functions-after-inlining ...                       # Clang; skips inlined functions
```

`__attribute__((no_instrument_function))` does the same in the source.
`SPANSCOPE_FUNCTION_DEPTH=N` records only the first N levels of calls; deeper calls count as
time of the last recorded one, and their hooks still run.

## Settings

`SPANSCOPE_OUTPUT`, `FORMAT`, `SAMPLE_RATE`, `MAX_ROOTS`, `SUBTRACT_OVERHEAD`, `AUTO_FLUSH`,
`OVERWRITE`, `PROGRAM`, `VERSION` and `GIT_SHA` work as in the [runtime guide](../spanscope/README.md), each with the
`SPANSCOPE_` prefix. Invalid settings turn profiling off with one message; the program runs on.
The Cargo features `ml` and `viewer` enable those of the runtime.

## Limits

- Not available from C: heap tracking, object tracking, memoization and async spans.
- A process that ends with `_exit`, `abort` or a signal writes no profile. Threads still
  inside a call at exit lose that call, which `snapshot_complete` reports.
- Children created by `fork` are not recorded and never write the profile. That includes a
  daemon that forks at startup: run it in the foreground.
- After `longjmp`, the functions it skipped end when a function further out returns. They count
  as cancelled, and calls made in between appear below them.
- Do not record from signal handlers; with `-finstrument-functions`, exclude them.
- Functions of a library unloaded with `dlclose` can lose their names.
- With Microsoft's compiler only the explicit macros are available, and this is not tested.
