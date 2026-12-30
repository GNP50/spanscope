---
title: Is it really faster?
description: Compare two versions of a program, by hand or in CI.
---

Two recordings of the same program never take the same time. To tell a change from that noise, record each version at least five times and give all the files:

```sh
for i in 1 2 3 4 5; do
  SPANSCOPE_OUTPUT=before-$i.json ./before
  SPANSCOPE_OUTPUT=after-$i.json  ./after
done
spanscope report after-*.json $(printf -- '--baseline %s ' before-*.json) --summary result.md --open
```

Take the recordings in turns, as above: a machine that gets warmer or busier then slows down both versions. **Compare** shows the median, the lowest and the highest recording of the elapsed time and of each routine, and says for each whether it is lower, higher, or within the noise. That is a Mann-Whitney test at 1%: it looks only at the order of the recordings, so a single slow one does not decide. The rest of the report shows the recording with the median elapsed time. The comparison covers many routines, so a small one can still pass the test by chance now and then.

`--fail-if` then compares the medians and ignores differences within the noise. With fewer than five recordings of a version the medians alone decide.

For Rust programs, the profile also keeps the compiler options that change speed, such as `opt-level`, `lto`, `codegen-units` and `target-cpu`. The report and the command warn when the two versions were compiled differently, because the comparison then covers more than the code. The insight `capture.unoptimized` marks a recording of a build without optimization. Options are those of the crates with `#[trace]` functions; other settings, such as the allocator or the version of a dependency, are not seen.

## In CI

```sh
spanscope report candidate.json --baseline baseline.json \
  --fail-if 'p99:+10%' --fail-if 'wall:+10%' --summary result.md
```

The command fails when a threshold is passed, and still writes the report. `--summary` writes
Markdown for the job page. The thresholds are `self`, `p99`, `calls`, `alloc`, and `wall`, the
elapsed time of all runs. `alloc` needs a profile with allocated bytes: Rust with `alloc-tracker`,
Java, Kotlin, or C#.

Rust and C programs use `cargo spanscope` in place of `spanscope report`, with the same
options.
