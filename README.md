# spanscope

[![GitHub stars](https://img.shields.io/github/stars/GNP50/spanscope?style=social)](https://github.com/GNP50/spanscope/stargazers)

**A profiler for Rust that suggests what to change, not only where the time goes.** Annotate the functions you care about, run your program, and open an offline HTML report. It points to calls you could cache, calls that look independent enough to run in parallel, and functions whose time grows quadratically.

![The Parallelism view: four sibling functions showed no data conflict, and overlapping them could save at most 53% of the time of their runs](docs/images/parallelism.png)

## Results on real projects

| Project | What the profile pointed to | Result | Status |
| --- | --- | --- | --- |
| [Qdrant](https://github.com/qdrant/qdrant/pull/12389) | Payload field indexes are built one after the other, but do not depend on each other | Indexing stage with 24 fields on 8 threads: 15.1 s → 2.4 s. The Qdrant team then took it further with a single pass over the payloads | Merged |
| [sculta](https://github.com/wrong-nebula/sculta/issues/908) | Each cut scanned every face once per cylinder, so many holes got very slow | Plate with 400 holes: 3.4 s → 0.67 s | [Merged](https://github.com/wrong-nebula/sculta/commit/34f8c0003ba385028db191e54b840762da9e9eb1) |
| [LALRPOP](https://github.com/lalrpop/lalrpop/pull/1155) | Hot spots in lane table construction | Parser generation for the Solidity grammar: 645 ms → 63 ms | Under review |

The links have the full measurements and how they were taken.

## What it can tell you

| Finding | What you add |
| --- | --- |
| Where the time goes: hotspots, slow tails, high variance | `#[spanscope::trace]` |
| The same arguments come back again and again: [a cache could help](docs/memoization.md) | `#[spanscope::trace(memo_probe)]` |
| Sibling calls showed no data conflict: [they may run in parallel](docs/data-flow.md) | `#[spanscope::trace(flow)]` and the `dataflow` feature |
| Time grows like n² with the input: [an algorithm to replace](docs/hidden-costs.md#growth-with-the-input) | `#[spanscope::trace(size = items.len())]` |
| Time hides in a function without a span: [where to add one](docs/hidden-costs.md#untraced-functions) | The `sampler` feature (Linux) |
| Many small reads, or the same file looked up again: [too many system calls](docs/hidden-costs.md#io-calls) | The `io-tracker` feature (Linux) |
| Threads take turns instead of working at once: [waits for locks](docs/hidden-costs.md#waits-for-other-threads) | The `io-tracker` feature (Linux) |
| A change is faster, or only the noise is different: [compare several recordings](docs/report.md#is-it-really-faster) | Nothing: record each version five times |

spanscope says how much it knows. Calls are reported as independent only when every observed case has complete evidence. With a few cases in doubt they are `likely_independent`, with the number of those cases, and `unknown` otherwise. Possible savings are upper bounds. Read the code before you act on a suggestion.

## Quick start

You need Rust 1.85 or newer. spanscope is not on crates.io yet, so install it from Git.

**1. Install the report command.**

```sh
cargo install --git https://github.com/GNP50/spanscope cargo-spanscope --locked
```

**2. Add the library** to your `Cargo.toml`:

```toml
[dependencies]
spanscope = { git = "https://github.com/GNP50/spanscope", features = ["enabled"] }
```

**3. Annotate your code.** `root` marks one run of the work you want to study:

```rust
use spanscope::config::ConfigBuilder;

#[spanscope::trace(root)]
fn run_job() {
    let result = calculate();
    spanscope::metric!("result", result);
}

#[spanscope::trace]
fn calculate() -> u64 {
    42
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    ConfigBuilder::new()
        .output("profile.json")
        .auto_flush(false)
        .init()?;
    run_job();
    spanscope::export::flush()?;
    Ok(())
}
```

**4. Run it and open the report.** Start from **Insights**:

```sh
cargo run --release
cargo spanscope profile.json --output report --open
```

To see a full report before touching your own code, clone this repository and profile the example in the screenshot:

```sh
cargo run --release -p spanscope --features dataflow,object-tracking --example independent_branches -- \
  --spanscope-output profile.json
cargo run --release -p cargo-spanscope -- profile.json --output report --open
```

## When to use something else

- **Small functions called very often.** A span costs about 150 ns on our i7-7700, and the goal of less than 50 ns is not met yet. On functions that take about that long, the measurement distorts the result. Start with a sampling profiler such as `perf`, then use spanscope on the larger functions around the hot spot.
- **A first look at a large codebase you do not know.** In Rust you choose and annotate the functions by hand. Use a sampling profiler to find the area, then annotate that part.

Version 0.1.0 is an early release. The profile and its index are held in memory by the browser, so very large profiles can be slow or fail to open. See [features and current limits](docs/features.md).

## Learn more

| Guide | What it covers |
| --- | --- |
| [Record a profile](docs/recording.md) | Async code, threads, Tokio, Rayon, configuration |
| [The report](docs/report.md) | Every view, large profiles, CI regression gates, Perfetto and Speedscope export |
| [Data flow and parallelism](docs/data-flow.md) | Declaring what functions read and write, and what the analysis cannot see |
| [Memoization](docs/memoization.md) | Finding cache candidates, and the `#[memo]` cache |
| [Hidden costs](docs/hidden-costs.md) | Untraced functions, I/O calls, growth with the input, repeated calls |
| [Patterns across runs](docs/patterns.md) | Outliers, level shifts, growth fits |
| [Object tracking](docs/objects.md) | Which calls change which instances and fields |
| [C and C++](spanscope-c/README.md) | Macros, or `-finstrument-functions` to record every function without changing the source |
| [Features and limits](docs/features.md) | Cargo features and what the numbers do not prove |
| [Runtime reference](spanscope/README.md) | All settings and lifecycle details |

## Develop and verify

```sh
cargo test --workspace --all-features --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
npm ci --prefix viewer
npm run build --prefix viewer
npm test --prefix viewer
npm run test:e2e --prefix viewer
python3 scripts/check_contract.py
python3 scripts/check_packages.py
```

The viewer build creates byte-identical single-file HTML assets embedded by the Rust crates. Browser tests use Chromium through Playwright. `check_contract.py` needs the packages in [scripts/requirements.txt](scripts/requirements.txt). The [runtime guide](spanscope/README.md), [CLI guide](cargo-spanscope/README.md), [viewer guide](viewer/README.md), and [profile schema](schema/profile-v1.schema.json) document the public interfaces.

## Contributing

Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md). Security problems go through
[private reporting](SECURITY.md).

If spanscope saves you time, you can [sponsor its development](https://github.com/sponsors/GNP50).

## License

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Each Rust package includes both license texts.

The HTML report generated by `cargo-spanscope` embeds third-party JavaScript
libraries. Their licenses are reproduced in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md), which is generated from the
production build by `npm run notices --prefix viewer`, shipped inside both
crates and embedded in every generated report.

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=GNP50/spanscope&type=Date)](https://star-history.com/#GNP50/spanscope&Date)
