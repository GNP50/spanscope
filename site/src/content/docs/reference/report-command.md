---
title: The report command
description: Options of the command that makes the report.
sidebar:
  order: 4
---

```sh
spanscope report PROFILE... [options]      # Python
npx spanscope report PROFILE... [options]  # JavaScript
go run github.com/GNP50/spanscope/languages/go/cmd/spanscope report PROFILE... [options]  # Go
java -jar spanscope-agent-0.1.0.jar report PROFILE... [options]  # Java and Kotlin
spanscope report PROFILE... [options]      # C#, after `dotnet tool install spanscope-csharp-tool`
spanscope report PROFILE... [options]      # Ruby
swift run spanscope-cli report PROFILE... [options]  # Swift
cargo spanscope PROFILE... [options]       # Rust and C
```

It is the same program, and it opens profiles of every language.

| Option | Meaning |
| --- | --- |
| `--output DIR` | Where to put `index.html` |
| `--open`, `--no-open` | Open it in the browser |
| `--baseline PROFILE` | Compare with an earlier profile. Repeat it for [several recordings](/spanscope/guides/compare/) |
| `--fail-if METRIC:+PERCENT%` | Fail when `self`, `p99`, `calls`, `alloc`, or `wall` grew by more |
| `--summary FILE` | Write the comparison, or the calls that could overlap, as Markdown |
| `--export FORMAT:FILE` | Also write a `chrome`, `perfetto`, or `speedscope` trace |
| `--inline-limit-mib N` | Largest profile to put into the page itself (50) |
