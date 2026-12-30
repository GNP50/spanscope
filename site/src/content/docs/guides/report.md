---
title: The report
description: What every view shows, and how to export it.
---

Open `index.html` in a modern browser. It needs no server and no network connection. Filters
and selections are shared by all views and stored in the address.

| View | Shows |
| --- | --- |
| **Insights** | What deserves attention, with the evidence. Begin here |
| **Compare** | An earlier profile next to this one; see [Is it really faster?](/spanscope/guides/compare/) |
| **Routines** | Calls, active time, callers and callees of each function, and where it is in the source |
| **Runs & metrics** | One run with its calls, metrics, attributes, and outcome |
| **Timeline** | Calls by thread. The critical path is drawn only for runs with complete evidence |
| **Dependencies** | Who calls whom, and the data that passes between calls |
| **Parallelism** | Calls next to each other that share no data, and what overlapping them could save |
| **Hidden costs** | What a list of functions misses; see [Hidden costs](/spanscope/guides/hidden-costs/) |
| **Patterns** | Runs of similar shape, outliers, and shifts |
| **Objects** | Which calls changed which objects, and in Rust, Java, Kotlin, and C# the single reads and writes with their lines |
| **Memory** | Bytes that each function allocated (Rust with `alloc-tracker`, Java, Kotlin, C#), and for Rust also what it kept and the peak |
| **Flame graph**, **Call chains**, **Raw explorer** | All data without interpretation |

A view without data says what to add to your program to fill it.

The flame graph and the dependency graph add up many calls. They are not an exact picture of
what ran at the same time: only the timeline is.

To list and compare the profiles of many projects in one page, see
[Many projects at once](/spanscope/guides/catalog/).

## Large profiles

A profile that ends in `.gz` works too. Profiles of up to 50 MiB are part of the page. A
larger one is copied next to it, and the page asks you to select it, because a browser may
not read files on its own. `--inline-limit-mib N` changes the limit.

In Chromium, **Live follow** loads the profile again whenever the file changes.

## Export

Repeat `--export` to write traces for other tools next to the report:

```sh
--export chrome:trace.json --export speedscope:profile.speedscope.json
```

The first opens in Perfetto, the second in Speedscope.
