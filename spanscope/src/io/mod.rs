//! Counters behind `analysis.sections["io"]`: file, network, and waiting calls.
//!
//! With the `io-tracker` feature the program contains its own definitions of the C
//! library's I/O functions, which the linker prefers over the shared library's.
//! Each one calls the original and adds the call to thread-local counters. Those
//! hold the calls of the innermost open span; the engine moves them to its chain
//! whenever another span opens or closes.
//!
//! The wrappers may run inside signal handlers and before `main`, so they touch
//! nothing but thread-local cells that need no initialization and no destructor.

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    not(target_feature = "crt-static"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod hooks;

/// Platforms without the wrappers record nothing.
#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    not(target_feature = "crt-static"),
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod hooks {
    use spanscope_core::io::{Calls, Kind};

    pub(crate) const OPERATIONS: [(&str, Kind); 0] = [];

    pub(crate) fn pause(_paused: bool) -> bool {
        false
    }

    pub(crate) fn take() -> Option<Calls> {
        None
    }

    pub(crate) fn keep_linked() {}
}

pub(crate) use hooks::{keep_linked, pause, take, OPERATIONS};
