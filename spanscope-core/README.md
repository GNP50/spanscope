# spanscope-core

The engine of [spanscope](https://github.com/GNP50/spanscope): the state machine of
spans, the statistics and analyses, the profile format, and the report.

Do not depend on this crate to profile a program. Use
[`spanscope`](https://crates.io/crates/spanscope) in Rust, or the package for your
language. Only the `profile` module, the serializable form of a profile, is meant for
other tools.

The crate has no macros, no thread-local state, no clock, and no `unsafe` code. Whoever
observes a program installs a `Host` with the services the engine needs, and passes an
`Edge` with the clock to every stream of calls.
