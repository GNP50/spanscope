# The report

Open `index.html` directly in a modern browser. The report works over `file://`; it does not need a web server or a network connection. Start with **Insights** for evidence-backed diagnostics covering hotspots, tail latency, variance, cancellations, allocations, and graph fanout. **Routines** shows observed call counts, exclusive active cost, inclusive wall sums, direct callers, callees, full paths, and copyable source locations. **Compare** loads an earlier baseline and starts with the elapsed time of all runs: the time during which at least one of them was active. Self times add up over threads, so only the elapsed time shows what running in parallel gained. Below, it highlights the self-time, mean, p99, call-count, and allocation deltas of each routine. **Hidden costs** shows what a list of traced functions misses: untraced functions, I/O calls, waits for other threads, growth with the input, and repeated calls; see [Find hidden costs](hidden-costs.md). **Timeline** shows retained intervals by thread and highlights the critical path of runs whose causal evidence is complete. **Runs & metrics** breaks down one root invocation, including its attributes, outcome, individual call intervals, and metrics. **Dependencies** draws the interactive caller graph, adds the data edges recorded by the `dataflow` feature with a filter for each type, and shows captured causal segment edges when available. **Parallelism** (with `dataflow`) lists T1, T∞ and upper bounds by core count for each run, and the sibling calls that showed no data conflict, with their source locations. **Patterns** (with the `ml` feature) groups runs by shape and shows outliers, level shifts and growth fits; **Objects** (with `object-tracking`) explores tracked instances. The structural flame graph, sortable chains and raw records remain available. Filters and selections are linked across views and stored in the URL hash.

For a gzip profile, pass `profile.json.gz` instead. The CLI embeds profiles of up to 50 MiB uncompressed by default. For a larger profile it copies a sidecar file and asks you to select or drop it in the report, because a browser cannot automatically read a neighboring file under `file://`. Use `--inline-limit-mib N` to change that threshold. `--open` launches the generated page with the system opener; `--no-open` overrides `SPANSCOPE_OPEN=1`.

For CI, add `--baseline baseline.json` and repeat thresholds such as
`--fail-if 'p99:+10%'` or `--fail-if 'self:+15%'`, or `--fail-if 'wall:+10%'` for
the elapsed time of all runs. The command exits
unsuccessfully on a regression while still producing the offline report;
`--summary result.md` also writes a Markdown job summary. Without a baseline,
`cargo spanscope profile.json --summary result.md` lists the leading calls without
an observed data conflict; see [Declare data flow](data-flow.md).

## Is it really faster?

Two recordings of the same program never take the same time. To tell a change from that noise, record each version at least five times and give all the files:

```sh
for i in 1 2 3 4 5; do
  ./before --spanscope-output before-$i.json
  ./after  --spanscope-output after-$i.json
done
cargo spanscope after-*.json $(printf -- '--baseline %s ' before-*.json) --summary result.md --open
```

Take the recordings in turns, as above: a machine that gets warmer or busier then slows down both versions. **Compare** shows the median, the lowest and the highest recording of the elapsed time and of each routine, and says for each whether it is lower, higher, or within the noise. That is a Mann-Whitney test at 1%: it looks only at the order of the recordings, so a single slow one does not decide. The rest of the report shows the recording with the median elapsed time. The comparison covers many routines, so a small one can still pass the test by chance now and then.

`--fail-if` then compares the medians and ignores differences within the noise. With fewer than five recordings of a version the medians alone decide.

The profile also keeps the compiler options that change speed, such as `opt-level`, `lto`, `codegen-units` and `target-cpu`. The report and the command warn when the two versions were compiled differently, because the comparison then covers more than the code. The insight `capture.unoptimized` marks a recording of a build without optimization. Options are those of the crates with `#[trace]` functions; other settings, such as the allocator or the version of a dependency, are not seen.

## Exports

Repeat `--export` to create Chrome/Perfetto Trace Event JSON and Speedscope
artifacts alongside the report, for example `--export chrome:trace.json` and
`--export speedscope:profile.speedscope.json`.
