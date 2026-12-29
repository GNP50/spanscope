# spanscope-ffi

The library that the spanscope packages for Python, JavaScript, Go, and other languages
load. It connects them to `spanscope-core` through [UniFFI](https://mozilla.github.io/uniffi-rs/)
and holds no logic of its own.

A package registers its places in the code, writes events into a buffer, and hands over
the buffer when it is full. A span is therefore never a foreign call. The event format is
described in [Event format](https://gnp50.github.io/spanscope/project/events/).

Programs do not use this crate directly: they install the package of their language.
Rust programs use the `spanscope` crate, C and C++ programs use `spanscope-c`.
