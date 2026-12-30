---
title: The profile file
description: JSON with a published schema.
sidebar:
  order: 5
---

A profile is JSON, or JSON compressed with gzip. It is described by a
[JSON schema](https://github.com/GNP50/spanscope/blob/multilanguage/schema/profile-v1.schema.json),
which every change is checked against, so you can read profiles with your own tools.

| Part | Content |
| --- | --- |
| `meta` | Program, machine, language, and how complete the recording is |
| `spans` | Marked functions and blocks, with file and line |
| `chains` | Every path of calls, with counts, times, and percentiles |
| `roots` | Every run with its metrics and, for recent ones, its single calls in `execution` |
| `memo`, `objects` | Repeated arguments, caches, and tracked objects |
| `analysis` | Insights and what they are based on |

- Whole numbers are exact. Charts may round very large ones.
- `self_ns` leaves out the calls inside and the cost of recording. `total_ns` is what the clock
  said.
- `meta.capture.dropped_records` counts what was lost. `snapshot_complete` says whether calls
  were still open on other threads.
- `meta.capture.alloc_bytes_tracked` says that `alloc_bytes` of the chains holds what the calls
  allocated, as the runtime counts it (Java, Kotlin, C#). There are then no `memory` parts, and
  `allocs` is 0 because nobody counts them. A chain with `alloc_unknown` has no number: its
  `alloc_bytes` of 0 means nothing.
- `meta.runtime` names the language and says in `parallelism` what can run at the same time
  there. It is missing in profiles of Rust programs.
- Evidence of a run is `complete` only when nothing was lost and every piece of work that ran
  elsewhere has a declared wait. Otherwise it is `partial` or `truncated`.
