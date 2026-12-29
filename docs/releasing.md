# Releasing

One version covers every package. Nothing publishes by itself: the workflow
[`release.yml`](../.github/workflows/release.yml) starts only by hand, and unless told
otherwise it rehearses.

## Before the first release

Only the owner of the repository can do these. Do them for the registries that are wanted;
each is separate.

**In the repository on GitHub**

1. Settings > Environments > New environment `release`. Add *required reviewers*, and limit
   deployments to the branch `main`. The workflow refuses to publish without a reviewer.
2. If tags are protected by a rule, let GitHub Actions create `v*`, `languages/go/v*`, and the tags
   of Swift, which are the bare version.

**At the registries**

Check first that each name is free: `spanscope`, `spanscope-core`, `spanscope-macros`,
`spanscope-c`, `spanscope-ffi`, and `cargo-spanscope` on crates.io; `spanscope-python` on
PyPI; `spanscope-javascript` on npm; `spanscope-csharp`, `spanscope-csharp-aspnetcore`, and
`spanscope-csharp-tool` on NuGet; `spanscope-ruby` on RubyGems; `io.github.gnp50` on Maven
Central.

A *trusted publisher* lets one workflow publish without a stored token. Where a registry asks:
owner `GNP50`, repository `spanscope`, workflow `release.yml`, environment `release`.

| Registry | What to create |
| --- | --- |
| PyPI | An account, then a *pending publisher* for the project `spanscope-python` |
| npm | An account. A trusted publisher is set on the page of a package, so publish the first version by hand: `npm publish --access public ./spanscope-javascript-<version>.tgz`, with the file that a rehearsal built |
| crates.io | An account. Trusted publishing is set on crates that exist: publish the first version by hand with `cargo publish --workspace` and a token, then add a trusted publisher to each of the six crates |
| NuGet | An account, a trusted publishing policy, and the secret `NUGET_USER` (the profile name) in the environment `release` |
| RubyGems | An account, then a *pending trusted publisher* for `spanscope-ruby` |
| Maven Central | An account on central.sonatype.com with the namespace `io.github.gnp50` verified, a user token, and a GPG key whose public part is on a key server. Secrets in the environment `release`: `MAVEN_CENTRAL_USERNAME`, `MAVEN_CENTRAL_PASSWORD`, `MAVEN_GPG_PRIVATE_KEY` (ASCII armored), `MAVEN_GPG_PASSPHRASE` |
| Go | Nothing. The workflow pushes the tag `languages/go/v<version>` on a commit that holds the libraries |
| Swift | Nothing. SwiftPM takes packages from Git: the workflow pushes the tag `<version>`, without `v`, on a commit that holds a manifest at the root, and makes a release with the engine |
| GitHub | Nothing. The C archives go on a release with the tag `v<version>` |

The package name of a first release that was published by hand cannot be published again by
the workflow: leave that registry out for that version.

## Each release

1. `python3 scripts/set_version.py X.Y.Z`, then date the section `## [X.Y.Z]` in
   `CHANGELOG.md`. If `Cargo.lock` changed, run `python3 scripts/notices.py`.
2. Merge that into `main` and wait for CI.
3. Actions > Release > *Run workflow*, with the version and `dry_run` on. It builds the
   libraries for every platform, builds the packages, installs each one where there is no
   Rust, and runs the checks of the registries. It publishes nothing and reads no secret.
4. Run it again with `dry_run` off and the registries in `registries`, for example
   `pypi,rubygems`. Approve the deployment when GitHub asks.
5. Maven Central: open central.sonatype.com > Deployments, look at the upload, and press
   *Publish*.

A version cannot be published twice anywhere, and a tag of Go must never move: the module
proxy keeps the first content. To fix a release, release the next version. From version 2
on, the path of the Go module needs the suffix `/v2`.

## What is shipped

| Platform | Python, npm, JVM, .NET | Ruby | Go | Swift | C |
| --- | --- | --- | --- | --- | --- |
| Linux x64 and arm64, glibc 2.28 or later | yes | yes | yes | yes | yes |
| Linux x64 and arm64, musl | yes | yes | yes, `-tags musl` | no | yes |
| macOS x64 (10.12) and arm64 (11.0) | yes | yes | yes | yes, the package needs macOS 13 | yes |
| Windows x64 | yes | no, never tried | yes, with MinGW-w64 | no | no, Microsoft's compiler is not tested |

`scripts/build_native.py` compiles the libraries and fails above 5 MB for a shared one. The
files built by the workflow get a build attestation: `gh attestation verify FILE --repo
GNP50/spanscope`. The licenses of the linked Rust crates are in
`THIRD-PARTY-NOTICES-RUST.md`.

The Swift package is built on macOS, because only Xcode makes the XCFramework
(`packages.yml`, job `swift`). The Linux library of Swift is linked into programs, so it needs
the glibc it was built for. The package has not been built or run on macOS yet: run CI and a
rehearsal before the first release.

## Rehearsing on one machine

```sh
python3 scripts/build_native.py linux-x64          # one platform; CI does all of them
python3 scripts/build_packages.py                  # target/artifacts/<language>
python3 scripts/check_release.py
python3 scripts/check_install.py python target/artifacts/python
```

A library built this way needs the glibc of the machine. To build for old systems, run
`build_native.py` in an image such as `quay.io/pypa/manylinux_2_28_x86_64`.
