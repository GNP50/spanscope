---
title: Marks in every language
description: The same marks, side by side.
sidebar:
  order: 1
---

| Meaning | Rust | Python | C |
| --- | --- | --- | --- |
| Measure a function | `#[trace]` | `@trace` | `SPANSCOPE_SPAN(__func__)` |
| A run of its own | `#[trace(root)]` | `@trace(root=True)` | `SPANSCOPE_ROOT("name")` |
| Name and tags | `name = "x", tags("a")` | `name="x", tags=["a"]` | The name |
| Measure a block | `let _span = span!("x")` | `with span("x"):` | `SPANSCOPE_SPAN("x")` |
| Size of the input | `#[trace(size = v.len())]`, `size!(n)` | `@trace(size=lambda v: len(v))`, `size(n)` | |
| Number of a run | `metric!("rows", n)` | `metric("rows", n)` | `SPANSCOPE_METRIC("rows", n)` |
| Text of a run | `attribute!("kind", s)` | `attribute("kind", s)` | `SPANSCOPE_ATTRIBUTE("kind", s)` |
| How a run ended | `outcome!("ok")` | `outcome("ok")` | `SPANSCOPE_OUTCOME("ok")` |
| Repeated arguments | `#[trace(memo_probe)]` | `@trace(memo_probe=True)` | |
| … with options | `memo_probe(key = (a), result, values)` | `memo_probe=probe(key=…, result=True, values=True)` | |
| Data | `#[trace(flow(in = (a), inout = (b), out = result))]` | `@trace(flow=flow(reads=["a", "b"], writes=["b"], result=True))` | |
| Changes to an object | `#[trace(track(cart))]` | `@trace(track=["cart"])` | |
| A class to track | `#[derive(Tracked)]`, `#[tracked(id)]` | `@tracked(id="number")` | |
| Cache | `#[memo(max_entries = 32)]` | `@memo(max_entries=32)` | |
| Remember the open call | `context::propagate()` | `propagate()` | `spanscope_context_capture()` |
| Go on elsewhere | `.attach()`, `.wrap(future)` | `.attach()`, `.run(f)`, `.wrap(coroutine)` | `SPANSCOPE_ATTACH(context)` |
| Waited for that work | `.join_point()` | `.join_point()` | |
| Settings | `ConfigBuilder` | `init(...)` | `spanscope_init(path)` |
| Write the profile now | `export::flush()` | `flush()` | `spanscope_flush()` |

In Rust the names are in the crate `spanscope`, in Python in the module `spanscope`.
