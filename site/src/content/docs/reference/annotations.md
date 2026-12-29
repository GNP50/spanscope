---
title: Marks in every language
description: The same marks, side by side.
sidebar:
  order: 1
---

| Meaning | Rust | Python | JavaScript | Go | C |
| --- | --- | --- | --- | --- | --- |
| Measure a function | `#[trace]` | `@trace` | `trace(fn)`, `@traced` | `ctx, span := Start(ctx, "name")`, `defer span.End()` | `SPANSCOPE_SPAN(__func__)` |
| A run of its own | `#[trace(root)]` | `@trace(root=True)` | `trace({ root: true }, fn)` | `Start(ctx, "name", Root())` | `SPANSCOPE_ROOT("name")` |
| Name and tags | `name = "x", tags("a")` | `name="x", tags=["a"]` | `name: "x", tags: ["a"]` | The name, `Tags("a")` | The name |
| Measure a block | `let _span = span!("x")` | `with span("x"):` | `span("x", work)`, `using s = span("x")` | The same, in a `func() { … }()` | `SPANSCOPE_SPAN("x")` |
| Size of the input | `#[trace(size = v.len())]`, `size!(n)` | `@trace(size=lambda v: len(v))`, `size(n)` | `trace({ size: (v) => v.length }, fn)`, `size(n)` | `Size(len(v))`, `span.Size(n)` | |
| Number of a run | `metric!("rows", n)` | `metric("rows", n)` | `metric("rows", n)` | `span.Metric("rows", n)` | `SPANSCOPE_METRIC("rows", n)` |
| Text of a run | `attribute!("kind", s)` | `attribute("kind", s)` | `attribute("kind", s)` | `span.Attribute("kind", s)` | `SPANSCOPE_ATTRIBUTE("kind", s)` |
| How a run ended | `outcome!("ok")` | `outcome("ok")` | `outcome("ok")` | `span.Outcome("ok")` | `SPANSCOPE_OUTCOME("ok")` |
| Repeated arguments | `#[trace(memo_probe)]` | `@trace(memo_probe=True)` | `trace({ memoProbe: true }, fn)` | `Arguments(a, b)` | |
| … with options | `memo_probe(key = (a), result, values)` | `memo_probe=probe(key=…, result=True, values=True)` | `memoProbe: { key: …, result: true, values: true }` | `Arguments(a)`, `ShowArguments()`, `End(Result(&out))` | |
| Data | `#[trace(flow(in = (a), inout = (b), out = result))]` | `@trace(flow=flow(reads=["a", "b"], writes=["b"], result=True))` | `trace({ flow: { reads: ["a", "b"], writes: ["b"], result: true } }, fn)` | `Reads("a", a)`, `Updates("b", &b)`, `End(Result(&out))` | |
| Changes to an object | `#[trace(track(cart))]` | `@trace(track=["cart"])` | `trace({ track: ["cart"] }, fn)` | `Track(cart)` | |
| A class to track | `#[derive(Tracked)]`, `#[tracked(id)]` | `@tracked(id="number")` | `tracked({ id: "number" })` | The tag `spanscope:"id"` | |
| Cache | `#[memo(max_entries = 32)]` | `@memo(max_entries=32)` | `memo({ maxEntries: 32 }, fn)` | `NewMemo[K, V]("name", MaxEntries(32))` | |
| Remember the open call | `context::propagate()` | `propagate()` | `propagate()` | `Propagate(ctx)` | `spanscope_context_capture()` |
| Go on elsewhere | `.attach()`, `.wrap(future)` | `.attach()`, `.run(f)`, `.wrap(coroutine)` | `attach(context, work)` | `.Attach(ctx)`, `Go(ctx, work)`, `NewGroup(ctx)` | `SPANSCOPE_ATTACH(context)` |
| Waited for that work | `.join_point()` | `.join_point()` | `join(context)` | `.Join()` | |
| Settings | `ConfigBuilder` | `init(...)` | `init({ … })` | `Init(...)` | `spanscope_init(path)` |
| Write the profile now | `export::flush()` | `flush()` | `flush()` | `Flush()` | `spanscope_flush()` |

In Rust the names are in the crate `spanscope`, in Python in the module
`spanscope`, in JavaScript in the package `spanscope-javascript`, in Go in the package
`github.com/GNP50/spanscope/languages/go`, called `spanscope`.
