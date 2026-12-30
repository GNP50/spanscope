# cargo-spanscope

Generate an offline HTML report from a spanscope JSON or gzip profile:

```sh
cargo spanscope profile.json --output report
# Open report/index.html directly with file:// in a modern browser.
```

Compare a candidate capture with an earlier baseline in the same offline report:

```sh
cargo spanscope candidate.json --baseline baseline.json --output report
```

Two recordings always differ. Give several of each version, at least five and best taken
in turns, to see which differences are larger than the noise:

```sh
cargo spanscope after-*.json \
  --baseline before-1.json --baseline before-2.json --baseline before-3.json \
  --baseline before-4.json --baseline before-5.json
```

The report and the summary then show the median, lowest, and highest value, and the result
of a Mann-Whitney test at 1%. The report embeds the recording with the median
elapsed time of each version. A warning tells when the versions were compiled with
different options.

Turn the same comparison into a CI regression gate. Thresholds are repeatable,
and the HTML report is still written when the gate fails so it can be retained
as a build artifact:

```sh
cargo spanscope candidate.json \
  --baseline baseline.json \
  --fail-if 'p99:+10%' \
  --fail-if 'self:+15%' \
  --summary spanscope-summary.md \
  --output spanscope-report
```

Supported metrics are `self`, `p99`, `calls`, `alloc`, and `wall`. A threshold compares
each routine matched by fully qualified name and source file, except `wall`: that is
the time during which at least one retained run was active, for the whole profile.
Self times add up over threads, so only `wall` shows what running in parallel gained. Percentage gates
skip baseline values of zero because their relative increase is undefined; new
routines and newly nonzero metrics remain visible in the HTML comparison.
`--summary` emits Markdown suitable for a CI job summary, including up to 50
violations. With several recordings, a gate compares medians; with at least five of each
version it also ignores differences within the noise. A failing gate exits unsuccessfully after writing both artifacts.

`--summary` also works without a baseline. For a profile recorded with the
`dataflow` feature it lists the ten groups of calls that could save the most time
by overlapping: only groups with complete evidence or at most 5% of cases in doubt, at least 10 observed cases for
each pair, no observed data conflict, and an estimated saving above 5% of the runs'
active time. The savings are upper bounds, and the absence of an observed conflict
does not prove independence:

```sh
cargo spanscope profile.json --summary summary.md
```

Export the same capture to Chrome/Perfetto Trace Event JSON or the Speedscope
sampled-profile format. `--export` is repeatable and creates parent directories:

```sh
cargo spanscope profile.json \
  --export chrome:artifacts/trace.json \
  --export speedscope:artifacts/profile.speedscope.json
```

The Chrome/Perfetto export contains the retained per-invocation intervals and
their thread ids. The Speedscope export represents aggregate chain self time;
it is a weighted structural profile rather than an execution timeline.

Open the profiles of many projects, from a folder or a zip archive, in one offline report:

```sh
cargo spanscope catalog deliveries.zip --output report --open
```

`report/index.html` lists every case with its elapsed time before and after, and compares
chosen cases side by side. Each case has its own report in `report/casi/`. A project is a
folder with `manifest.json`:

```json
{
  "progetto": "parser",
  "sistema": { "cpu": "Apple M4" },
  "profili": [
    { "caso": "large file", "prima": "profili/large-prima.json.gz", "dopo": "profili/large-dopo.json.gz" },
    { "caso": "startup", "profilo": "profili/startup.json.gz" }
  ]
}
```

Only `profili` matters, and without it files called `NAME-prima` and `NAME-dopo`, or `prima`
and `dopo`, are paired. Archives are untrusted input: absolute paths, `..`, and links are
refused, and their depth, number of files, and decompressed size are limited. A profile that
cannot be read is listed and does not stop the others. `--list` only prints what was found.
The [guide](https://gnp50.github.io/spanscope/guides/catalog/) has the details.

`cargo-spanscope profile.json` also works when invoking the binary directly.
`--open` launches the generated report with the platform opener;
`SPANSCOPE_OPEN=1` has the same effect, and `--no-open` overrides it. The CLI
validates schema version 1, detects gzip from its magic bytes, and writes
`index.html` in the output directory. Profiles up to 50 MiB uncompressed are
embedded in the HTML by default. Set `--inline-limit-mib N` to change that
threshold. Larger profiles produce a sidecar and a report that asks the user
to choose or drop the profile; browser `file://` rules do not permit automatic
fetching of the neighboring file. The CLI refuses to run when an output would
replace an input profile, another output, an `index.html` that is not a
spanscope report, or a profile that an earlier report did not copy there. The
report needs no server, CDN, or npm at runtime.

Embedded JSON escapes HTML script terminators, and the browser worker validates
against schema v1 before indexing. Integer counters above JavaScript's safe
integer range are retained as `BigInt`; charts use approximate coordinates,
while the raw explorer presents exact decimal strings.

Install with
`cargo install --git https://github.com/GNP50/spanscope --branch multilanguage cargo-spanscope --locked`;
the crate is not on crates.io yet. Version 0.1.0 is an early release and requires
Rust 1.85 or later. Licensed under MIT OR Apache-2.0; both license texts are included in this package.
