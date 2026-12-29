---
title: Architecture
description: One engine, and a thin package for each language.
sidebar:
  order: 1
---

| Part | Role |
| --- | --- |
| `spanscope-core` | The engine: counts, evidence, analysis, export, and the report |
| `spanscope`, `spanscope-macros` | The Rust crate and its macros |
| `spanscope-c` | The C interface, on top of the Rust crate |
| `spanscope-ffi` | The engine as a library for other languages, made with [UniFFI](https://mozilla.github.io/uniffi-rs/) |
| `languages/<name>` | The package of each other language |
| `cargo-spanscope` | The report command |
| `viewer` | The source of the report page |
| `conformance` | Programs that must give the same profile in every language |

A language package only observes: it writes [events](/spanscope/project/events/) into a buffer
and hands it to the engine when it is full. A span is never a call into the library, because
that alone would cost more than everything else. All analysis is in the engine, so an
improvement there reaches every language.

## The same result everywhere

The programs in `conformance/scenarios` exist in every language. They run on a clock that only
they move, so the profiles must be equal, value by value. What a language does differently is
listed in `conformance/languages`, with the reason.
