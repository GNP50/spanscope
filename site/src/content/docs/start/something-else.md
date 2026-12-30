---
title: When to use something else
description: Cases in which another tool answers faster.
---

- **Small functions called very often.** Recording a call costs about 150 ns in Rust,
  330 ns in Go, 430 ns in JavaScript, 820 ns in Python, 225 ns in Java and Kotlin,
  190 ns in C#, 900 ns in Ruby 3.3, and 320 ns in Swift; the page of each language says how that was measured. In functions
  that take about that long, the measurement distorts the result. Start with a sampling
  profiler such as `perf` or `py-spy`, then use spanscope on the larger functions around the
  hot spot.
- **A first look at a large codebase you do not know.** In most languages you choose and mark
  the functions by hand. Use a sampling profiler to find the area, then mark that part. In
  Python, JavaScript, Go, and Ruby, `spanscope run` measures a program without marks, and for Java
  and Kotlin the agent's `run` does. C# is built with `-p:SpanscopeAutomatic=true` for that, and C
  with `-finstrument-functions`. Rust and Swift have no such mode.
- **Production.** spanscope keeps every recent run in memory and writes a file at the end. It
  is a tool for development, tests, and benchmarks. For requests across services use
  OpenTelemetry.

Version 0.1.0 is an early release. The browser holds the profile and its index in memory, so
very large profiles can be slow or fail to open.
