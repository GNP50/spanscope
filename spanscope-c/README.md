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
git clone --branch multilanguage https://github.com/GNP50/spanscope
cd spanscope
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
`SPANSCOPE_ENABLED=0` turns recording off without a new build.
[`examples/pipeline.c`](examples/pipeline.c) uses all of this, with worker threads.

The profile is written at normal exit. `spanscope_init("profile.json")` chooses the path from
code when called before the first event, and `spanscope_flush()` writes at once and reports
errors.

## Declare what C cannot see

C cannot read the arguments or the fields of anything by itself. Say what they are, in the body of
the function that opened the span, and the report has the same views as for other languages.

```c
static double price(const char *country, int kilograms) {
    SPANSCOPE_SPAN("price");
    SPANSCOPE_SIZE(kilograms);                  /* growth with the input */
    SPANSCOPE_PROBE_CHECK();                    /* repeated arguments, results compared */
    SPANSCOPE_PROBE_ARG(country, strlen(country));
    SPANSCOPE_PROBE_ARG(&kilograms, sizeof kilograms);
    double result = /* ... */;
    SPANSCOPE_PROBE_RETURN(&result, sizeof result);
    return result;
}

static void scale(double *totals, size_t count) {
    SPANSCOPE_SPAN("scale");
    SPANSCOPE_READS(SPANSCOPE_DATA("totals", totals, count * sizeof *totals));
    /* ... */
    SPANSCOPE_WRITES(SPANSCOPE_DATA("totals", totals, count * sizeof *totals));
}
```

| Macro or function | Use |
| --- | --- |
| `SPANSCOPE_SIZE(n)` | Size of the input of this call. |
| `SPANSCOPE_PROBE_ARG(data, len)` | One argument, at the start, in the same order in every call. |
| `SPANSCOPE_PROBE_CHECK()`, `SPANSCOPE_PROBE_RETURN(data, len)` | Compare the results too. A call that declares no result counts as not compared. |
| `SPANSCOPE_READS(…)`, `SPANSCOPE_WRITES(…)`, `SPANSCOPE_WRITES_NOTHING()` | Data of the call, each once: reads before any other measured call, writes at the end, also when nothing is written. A call that leaves earlier is only partly known. |
| `SPANSCOPE_DATA(name, ptr, len)` | Memory that other calls can reach; its address counts. |
| `SPANSCOPE_VALUE(name, ptr, len)`, `SPANSCOPE_RETURNED(ptr, len)` | A copy, such as a number passed by value, and what is returned by value. |
| `SPANSCOPE_TRACK(type, describe, object)` | Compare an object before and after the block (GCC and Clang), or `spanscope_track_begin` and `spanscope_track_end`. |
| `spanscope_context_join(context)` | This thread waited here for the work that attached the context. |

A function of yours lists the fields of a tracked object:

```c
static void describe_cart(const void *object, spanscope_state *state) {
    const cart *seen = object;
    spanscope_state_id(state, seen->number);    /* without it, the address */
    spanscope_state_field(state, "total", &seen->total, sizeof seen->total);
}
```

**Rules for the memory.**

- Declared bytes are read at once and not kept. They must be initialized: declare the fields of a
  struct one by one, because the padding between them has no value, and declare what a pointer
  points to, not the pointer.
- A tracked object is the one exception: it must stay alive until the end of the block or
  `spanscope_track_end`, when `describe` reads it again. Its fields may move, for example by
  `realloc`. Do not track an object in the function that frees it.
- `describe` must return normally, without `longjmp` or a C++ exception.

In C++, `spanscope::probe_arg(x)` and `spanscope::probe_return(x)` take numbers, enums,
`std::string`, and `std::vector` of numbers, and `spanscope::data("name", vector)` builds a value for
`SPANSCOPE_READS`.

## Cache

```c
static int square(int value) {
    static spanscope_cache cache = SPANSCOPE_CACHE("square", sizeof(int), 1000);
    int result;
    if (spanscope_cache_get(&cache, &value, sizeof value, &result)) return result;
    result = value * value;
    spanscope_cache_put(&cache, &value, sizeof value, &result);
    return result;
}
```

The arguments of `SPANSCOPE_CACHE` are the name, the size of every value, and the limit of entries
(0: none). The key is every byte you give: put into it everything that the result depends on. The
value is copied, so it must not hold pointers to memory that can be freed. A full cache keeps what
it has; set the field `clear_on_full` to empty it instead. A cache changes what the program does,
so it works with and without recording; with `-DSPANSCOPE_DISABLED` every lookup misses, and in a
child created by `fork` too.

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

- Not available from C: heap tracking, async spans, tags, and the count of single reads and writes
  of fields. Repeated arguments, caches, data, and objects use only what the program declares.
- The threads of the report are called `main` and, on Linux and macOS, what the program named them
  with `pthread_setname_np`.
- A process that ends with `_exit`, `abort` or a signal writes no profile. Threads still
  inside a call at exit lose that call, which `snapshot_complete` reports.
- Children created by `fork` are not recorded and never write the profile. That includes a
  daemon that forks at startup: run it in the foreground.
- After `longjmp`, the functions it skipped end when a function further out returns. They count
  as cancelled, and calls made in between appear below them.
- Do not record from signal handlers; with `-finstrument-functions`, exclude them.
- Functions of a library unloaded with `dlclose` can lose their names.
- With Microsoft's compiler only the explicit macros are available, and this is not tested.
