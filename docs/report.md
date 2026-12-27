# The report

Open `index.html` directly in a modern browser. The report works over `file://`; it does not need a web server or a network connection. Start with **Insights** for evidence-backed diagnostics covering hotspots, tail latency, variance, cancellations, allocations, and graph fanout. **Routines** shows observed call counts, exclusive active cost, inclusive wall sums, direct callers, callees, full paths, and copyable source locations. **Compare** loads an earlier baseline and starts with the elapsed time of all runs: the time during which at least one of them was active. Self times add up over threads, so only the elapsed time shows what running in parallel gained. Below, it highlights the self-time, mean, p99, call-count, and allocation deltas of each routine. **Hidden costs** shows what a list of traced functions misses: untraced functions, I/O calls, growth with the input, and repeated calls; see [Find hidden costs](hidden-costs.md). **Timeline** shows retained intervals by thread and highlights the critical path of runs whose causal evidence is complete. **Runs & metrics** breaks down one root invocation, including its attributes, outcome, individual call intervals, and metrics. **Dependencies** draws the interactive caller graph, adds the data edges recorded by the `dataflow` feature with a filter for each type, and shows captured causal segment edges when available. **Parallelism** (with `dataflow`) lists T1, T∞ and upper bounds by core count for each run, and the sibling calls that showed no data conflict, with their source locations. **Patterns** (with the `ml` feature) groups runs by shape and shows outliers, level shifts and growth fits; **Objects** (with `object-tracking`) explores tracked instances. The structural flame graph, sortable chains and raw records remain available. Filters and selections are linked across views and stored in the URL hash.

For a gzip profile, pass `profile.json.gz` instead. The CLI embeds profiles of up to 50 MiB uncompressed by default. For a larger profile it copies a sidecar file and asks you to select or drop it in the report, because a browser cannot automatically read a neighboring file under `file://`. Use `--inline-limit-mib N` to change that threshold. `--open` launches the generated page with the system opener; `--no-open` overrides `SPANSCOPE_OPEN=1`.

For CI, add `--baseline baseline.json` and repeat thresholds such as
`--fail-if 'p99:+10%'` or `--fail-if 'self:+15%'`, or `--fail-if 'wall:+10%'` for
the elapsed time of all runs. The command exits
unsuccessfully on a regression while still producing the offline report;
`--summary result.md` also writes a Markdown job summary. Without a baseline,
`cargo spanscope profile.json --summary result.md` lists the leading calls without
an observed data conflict; see [Declare data flow](data-flow.md).

Repeat `--export` to create Chrome/Perfetto Trace Event JSON and Speedscope
artifacts alongside the report, for example `--export chrome:trace.json` and
`--export speedscope:profile.speedscope.json`.
