# Contributing to spanscope

Thanks for taking the time to help. Bug reports, fixes, documentation, new diagnostics and
report views are all welcome. For a larger change (the profile schema, the macro syntax, a
new feature flag or a new report view), please open an issue first so the approach can be
agreed on before you spend time on it.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Security
problems go through [private reporting](SECURITY.md), not public issues.

## Toolchain

- **Rust 1.85 or newer** (the `rust-version` in `Cargo.toml`); CI tests on stable and 1.85.0,
  on Linux, macOS and Windows. Lint runs on stable with `rustfmt` and `clippy`.
- **Python 3** for the scripts in `scripts/` (CI uses 3.12). `check_contract.py` needs the
  packages in [scripts/requirements.txt](scripts/requirements.txt):

  ```sh
  python3 -m pip install -r scripts/requirements.txt
  ```

- **For the viewer only**: Node.js 22 and npm, plus Rust with the WebAssembly target and
  `wasm-bindgen-cli` 0.2.100, because `npm ci` builds the pinned `skeinmap` dependency:

  ```sh
  rustup target add wasm32-unknown-unknown
  cargo install wasm-bindgen-cli --version 0.2.100 --locked
  ```

  Browser tests use Chromium through Playwright (`npx playwright install chromium` in
  `viewer/`).

## Repository layout

| Path                | What lives there                                                                                    |
| ------------------- | --------------------------------------------------------------------------------------------------- |
| `spanscope-core/`   | The engine: span state machine, analyses, profile format, export. No macros, clock or `unsafe`.     |
| `spanscope/`        | The Rust runtime: guards, futures, observers, feature flags ([guide](spanscope/README.md)).         |
| `spanscope-macros/` | The `#[trace]` and `#[derive(Tracked)]` procedural macros.                                          |
| `cargo-spanscope/`  | The report CLI ([guide](cargo-spanscope/README.md)).                                                |
| `spanscope-c/`      | The C library, header and compiler hooks ([guide](spanscope-c/README.md)).                          |
| `spanscope-ffi/`    | The library that the packages of other languages load, generated with UniFFI. No logic.             |
| `languages/`        | One package per language. The files that say "generated" come from `scripts/generate_*.py`.          |
| `conformance/`      | What every language package must reproduce.                                                         |
| `viewer/`           | The source of the single-file HTML report ([guide](viewer/README.md)).                              |
| `site/`             | The documentation site and its examples, which the tests run.                                      |
| `schema/`           | The profile JSON schema (`profile-v1.schema.json`).                                                 |
| `scripts/`          | Contract, feature, package and expansion checks run by CI, and a benchmark helper.                  |

## Checks

The Rust side (see also "Develop and verify" in the [README](README.md)):

```sh
cargo test --workspace --locked
cargo test --workspace --all-features --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
RUSTDOCFLAGS=-D\ warnings cargo doc --workspace --no-deps --all-features --locked
python3 scripts/check_features.py
python3 scripts/check_renamed_dependency.py
python3 scripts/check_contract.py
python3 scripts/check_packages.py
```

CI also runs `python scripts/check_disabled_expansion.py`, which needs
`cargo install cargo-expand --version 1.0.118 --locked`.

The Python package, in `languages/python` with `pip install pytest mypy ruff`. The first
command builds the library that the package loads:

```sh
python3 scripts/build_python.py
python -m pytest
python -m mypy
ruff check . && ruff format --check .
```

The JavaScript package, in `languages/javascript` with Node.js 22.15 or later:

```sh
python3 scripts/build_javascript.py    # the library, dist/, and target/packages/*.tgz
npm run check
npm run build:testing && npm test      # with a clock that the tests control
```

The Go module, in `languages/go` with Go 1.26 or later and a C compiler:

```sh
python3 scripts/build_go.py            # the library, for this machine
gofmt -l . && go vet ./...
go test ./... && go test -race .
```

The Java and Kotlin packages, in `languages/jvm` with JDK 17 or later:

```sh
python3 scripts/build_jvm.py           # the library, for this machine, and target/maven
./gradlew test
```

The C# packages, in `languages/dotnet` with the .NET 10 SDK:

```sh
python3 scripts/build_dotnet.py        # the library, for this machine, and the weaver
dotnet test -c Release tests/Spanscope.Tests
```

The Ruby package, in `languages/ruby` with Ruby 3.3 or later and `gem install ffi async minitest rack`:

```sh
python3 scripts/build_ruby.py          # the library, for this machine, and target/gems
ruby -I lib -e 'Dir["test/test_*.rb"].each { require File.expand_path(_1) }'
```

The Swift package, in `languages/swift` with Swift 6.2 or later:

```sh
python3 scripts/build_swift.py         # the library, for this machine
swift test
```

The viewer:

```sh
npm ci --prefix viewer
npm run build --prefix viewer
npm run verify:asset --prefix viewer
npm test --prefix viewer
cargo build -p cargo-spanscope --locked
npm run test:e2e --prefix viewer
```

`npm run build` writes `viewer.html` and `catalog.html` into `spanscope-core/assets`. If you change the viewer,
commit the rebuilt copy; `npm run verify:asset` fails when it is out of date. A change
to the production dependencies also changes
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and its copy beside that file, which
`npm run build` refreshes.

The workspace denies `missing_docs` and `unsafe_code`: every public item needs rustdoc, and
`unsafe` is confined to a few functions with a `SAFETY` comment. `spanscope-c` is the
exception, because every C entry point is unsafe; there each `unsafe` block needs the comment.
Its tests compile C programs with the system compiler (`CC` and `CXX` override it).

## Conformance

The same annotations must give the same profile in every language. `conformance/scenarios/`
holds one small program per file: what it does in words, and the profile that the Rust
version in `conformance/rust/` gives. Time passes only when a program says so, so the
profiles can be compared exactly:

```sh
python3 scripts/check_conformance.py            # every language
python3 scripts/check_conformance.py python     # one of them
```

To add a scenario, describe it in a new file as `{"program": "…"}`, write it in every
language, and store the reference with `--write --scenario NAME`. Read the stored profile:
it is what every language will have to reproduce. `--write` is also needed when the engine
changes a profile on purpose.

To add a language, write its scenarios in `conformance/<language>/`, name the command that
runs them in `scripts/check_conformance.py`, and list in
`conformance/languages/<language>.json` what the language cannot do, with the reason, and
which of the features in `conformance/features.json` it has. The
events that a package sends are described in [Event format](site/src/content/docs/project/events.md), and
`conformance/values.json` holds the encoded values to test against. Then add the numbers of
the format to `scripts/generate_wire.py`, the generated code to
`scripts/generate_bindings.py`, and the texts of the advice to
`spanscope-core/src/languages.json`.

## Packages and releases

CI builds the libraries for every platform and installs each package where there is no Rust,
for the languages that a change can affect (`scripts/ci_plan.py`). The version is the same
everywhere and is changed with `scripts/set_version.py`. After a change to the Rust
dependencies run `scripts/notices.py`. See [docs/releasing.md](docs/releasing.md).

## Documentation

The site is in `site/`, made with [Starlight](https://starlight.astro.build). Its examples are
files in `site/examples/`, one folder for each language, and every one is run and its profile
checked:

```sh
python3 scripts/check_examples.py --reports site/public/reports
npm ci --prefix site
npm run dev --prefix site
```

## Pull requests

- Keep each pull request focused on one change; add or update tests with it. A bug fix comes
  with a test that reproduces the bug.
- Run the checks for the parts you touched before pushing.
- The profile schema is derived from the Rust types. After changing them, refresh
  `schema/profile-v1.schema.json` with `python3 scripts/check_contract.py --write` (CI fails
  on drift); `npm run build --prefix viewer` refreshes the viewer's types from the schema.
- Update the READMEs when you change behaviour, a feature flag or the CLI.
- Use [conventional commits](https://www.conventionalcommits.org/) for commit messages and
  pull request titles (`feat`, `fix`, `docs`, `build`, `chore`, `test`, `refactor`).

## License of contributions

spanscope is dual licensed under MIT or Apache-2.0, at the user's option. Unless you
explicitly state otherwise, any contribution intentionally submitted for inclusion in this
project by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
