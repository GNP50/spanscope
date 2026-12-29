---
title: Marks in every language
description: The same marks, side by side.
sidebar:
  order: 1
---

| Meaning | Rust | Python | JavaScript | Go | Java, Kotlin | C# | Ruby | Swift | C |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Measure a function | `#[trace]` | `@trace` | `trace(fn)`, `@traced` | `ctx, span := Start(ctx, "name")`, `defer span.End()` | `@Trace` | `[Trace]` | `trace def f`, `trace` before `def` | `@Traced` | `SPANSCOPE_SPAN(__func__)` |
| A run of its own | `#[trace(root)]` | `@trace(root=True)` | `trace({ root: true }, fn)` | `Start(ctx, "name", Root())` | `@Trace(root = true)` | `[Trace(Root = true)]` | `trace root: true` | `@Traced(root: true)` | `SPANSCOPE_ROOT("name")` |
| Name and tags | `name = "x", tags("a")` | `name="x", tags=["a"]` | `name: "x", tags: ["a"]` | The name, `Tags("a")` | `name = "x"`, `tags = ["a"]` | `Name = "x"`, `Tags = ["a"]` | `name: "x", tags: ["a"]` | `name: "x", tags: ["a"]` | The name |
| Measure a block | `let _span = span!("x")` | `with span("x"):` | `span("x", work)`, `using s = span("x")` | The same, in a `func() { … }()` | `try (var s = Spanscope.span("x"))`, `span("x") { … }` | `using (Spanscope.Span("x"))`, `AsyncSpan("x")` around an `await` | `Spanscope.span("x") { … }` | `withSpan("x") { … }` | `SPANSCOPE_SPAN("x")` |
| Size of the input | `#[trace(size = v.len())]`, `size!(n)` | `@trace(size=lambda v: len(v))`, `size(n)` | `trace({ size: (v) => v.length }, fn)`, `size(n)` | `Size(len(v))`, `span.Size(n)` | `@Trace(size = "v")`, `Spanscope.size(n)` | `[Trace(Size = "v")]`, `Spanscope.Size(n)` | `trace size: ->(v) { v.size }`, `Spanscope.size(n)` | `size: { (v: [Int]) in v.count }`, `Spanscope.size(n)` | `SPANSCOPE_SIZE(n)` |
| Number of a run | `metric!("rows", n)` | `metric("rows", n)` | `metric("rows", n)` | `span.Metric("rows", n)` | `Spanscope.metric("rows", n)` | `Spanscope.Metric("rows", n)` | `Spanscope.metric("rows", n)` | `Spanscope.metric("rows", n)` | `SPANSCOPE_METRIC("rows", n)` |
| Text of a run | `attribute!("kind", s)` | `attribute("kind", s)` | `attribute("kind", s)` | `span.Attribute("kind", s)` | `Spanscope.attribute("kind", s)` | `Spanscope.Attribute("kind", s)` | `Spanscope.attribute("kind", s)` | `Spanscope.attribute("kind", s)` | `SPANSCOPE_ATTRIBUTE("kind", s)` |
| How a run ended | `outcome!("ok")` | `outcome("ok")` | `outcome("ok")` | `span.Outcome("ok")` | `Spanscope.outcome("ok")` | `Spanscope.Outcome("ok")` | `Spanscope.outcome("ok")` | `Spanscope.outcome("ok")` | `SPANSCOPE_OUTCOME("ok")` |
| Repeated arguments | `#[trace(memo_probe)]` | `@trace(memo_probe=True)` | `trace({ memoProbe: true }, fn)` | `Arguments(a, b)` | `@Trace(memoProbe = true)` | `[Trace(MemoProbe = true)]` | `trace memo_probe: true` | `@Traced(memoProbe: true)` | `SPANSCOPE_PROBE_ARG(ptr, len)` |
| … with options | `memo_probe(key = (a), result, values)` | `memo_probe=probe(key=…, result=True, values=True)` | `memoProbe: { key: …, result: true, values: true }` | `Arguments(a)`, `ShowArguments()`, `End(Result(&out))` | `key = ["a"]`, `probeResult = true`, `showArguments = true` | `Key = ["a"]`, `ProbeResult = true`, `ShowArguments = true` | `memo_probe: { key: ->(a) { a }, result: true, values: true }` | `memoKey: { (a: A) in a }`, `probeResult: true`, `showArguments: true` | `SPANSCOPE_PROBE_CHECK()`, `SPANSCOPE_PROBE_RETURN(ptr, len)` |
| Data | `#[trace(flow(in = (a), inout = (b), out = result))]` | `@trace(flow=flow(reads=["a", "b"], writes=["b"], result=True))` | `trace({ flow: { reads: ["a", "b"], writes: ["b"], result: true } }, fn)` | `Reads("a", a)`, `Updates("b", &b)`, `End(Result(&out))` | `@Trace(flow = true)`, `reads = ["a", "b"]`, `writes = ["b"]` | `[Trace(Flow = true)]`, `Reads = ["a", "b"]`, `Writes = ["b"]` | `trace flow: { reads: [:a, :b], writes: [:b], result: true }` | `@Traced(flow: true)`, `reads: ["a", "b"]`, `writes: ["b"]` | `SPANSCOPE_READS(…)`, `SPANSCOPE_WRITES(…)` |
| Changes to an object | `#[trace(track(cart))]` | `@trace(track=["cart"])` | `trace({ track: ["cart"] }, fn)` | `Track(cart)` | `@Trace(track = ["cart"])` | `[Trace(Track = ["cart"])]` | `trace track: [:cart]` | `@Traced(track: ["cart"])` | `SPANSCOPE_TRACK("Cart", describe, cart)` |
| A class to track | `#[derive(Tracked)]`, `#[tracked(id)]` | `@tracked(id="number")` | `tracked({ id: "number" })` | The tag `spanscope:"id"` | `@Tracked(id = "number")` | `[Identity]` on a member | `Spanscope.tracked(Cart, id: :number)` | `@Tracked(id: "number")` | A `describe` function with `spanscope_state_id` and `spanscope_state_field` |
| Cache | `#[memo(max_entries = 32)]` | `@memo(max_entries=32)` | `memo({ maxEntries: 32 }, fn)` | `NewMemo[K, V]("name", MaxEntries(32))` | `Memo.named("x").maxEntries(32).build()` | `new Memo<T>("x", maxEntries: 32)` | `memo max_entries: 32` | `Memo<K, V>("x", maxEntries: 32)` | `SPANSCOPE_CACHE("x", size, 32)`, `spanscope_cache_get`, `spanscope_cache_put` |
| Remember the open call | `context::propagate()` | `propagate()` | `propagate()` | `Propagate(ctx)` | `Spanscope.propagate()` | `Spanscope.Propagate()` | `Spanscope.propagate` | `Spanscope.propagate()` | `spanscope_context_capture()` |
| Go on elsewhere | `.attach()`, `.wrap(future)` | `.attach()`, `.run(f)`, `.wrap(coroutine)` | `attach(context, work)` | `.Attach(ctx)`, `Go(ctx, work)`, `NewGroup(ctx)` | `.attach()`, `.wrap(work)`, `Spanscope.executor(pool)` | `.Attach()`, `.Run(work)`, `.RunAsync(work)`, `Spanscope.Run(work)` | `.attach { }`, `.run { }`, `.wrap { }`, `Spanscope::Thread` | `.run { }`; tasks need nothing | `SPANSCOPE_ATTACH(context)` |
| Waited for that work | `.join_point()` | `.join_point()` | `join(context)` | `.Join()` | `.join()` | `.Join()` | `.join_point` | `.join()`, `Spanscope.join()` | `spanscope_context_join(context)` |
| Settings | `ConfigBuilder` | `init(...)` | `init({ … })` | `Init(...)` | `Spanscope.settings()…start()` | `Spanscope.Configure()…Start()` | `Spanscope.init(...)` | `Spanscope.initialize(…)` | `spanscope_init(path)` |
| Write the profile now | `export::flush()` | `flush()` | `flush()` | `Flush()` | `Spanscope.flush()` | `Spanscope.Flush()` | `Spanscope.flush` | `Spanscope.flush()` | `spanscope_flush()` |

In Rust the names are in the crate `spanscope`, in Python in the module
`spanscope`, in JavaScript in the package `spanscope-javascript`, in Go in the package
`github.com/GNP50/spanscope/languages/go`, called `spanscope`. For Java and Kotlin they are in the
package `io.github.gnp50.spanscope`, and `span { … }` in `io.github.gnp50.spanscope.kotlin`. In C#
they are in the namespace `GNP50.Spanscope`. In Ruby they are in the module `Spanscope`, and
`trace` and `memo` come with `extend Spanscope::Trace`. In Swift they are in the module
`Spanscope`. The annotations of Java and Kotlin are
shown as in Kotlin: Java writes a list as `{"a", "b"}`.
