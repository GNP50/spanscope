# Changelog

All notable changes to spanscope. The format follows [Keep a Changelog](https://keepachangelog.com/),
and the project uses one [semantic version](https://semver.org/) for every package.

## [0.1.0] - unreleased

The first release. Nothing has been published yet.

### Rust

- `#[trace]`, `span!`, metrics, memoization, object and data tracking, memory, I/O, and sampling.
- The command `cargo spanscope` and the self-contained HTML report.
- `cargo spanscope catalog` lists the cases of many projects, from a folder or a zip archive, and
  compares them side by side.
- The C interface `spanscope-c`, with macros and `-finstrument-functions`. What C cannot see, the
  program declares: input sizes, arguments, data, and objects. It has a cache keyed by bytes.
- The engine is the crate `spanscope-core`, which every language shares.

### Other languages

- Packages for Python, JavaScript and TypeScript, Go, Java, Kotlin, C#, Ruby, and Swift, with the same
  annotations, profile, and advice. Each contains the compiled engine, so installing one needs no
  Rust, and each checks that the engine speaks its version of the event format.
- Java, Kotlin, and C# say how many bytes each call allocated, from the counter of the runtime.
  Calls on virtual threads of Java are not counted.
- Java, Kotlin, and C# count single reads, writes, and calls on the fields of tracked arguments,
  with their lines: Java and Kotlin in the methods that the agent changes, C# in marked methods
  that are not `async`.
- Archives of the C library with the report command.
- The Swift package is for Linux with glibc and for macOS 13 or later, with Swift 6.2 or later.
  It has no self time for `async` functions, and there is no package for iOS.
