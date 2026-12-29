//! What the engine needs from the program that embeds it.
//!
//! The engine has no clock, no thread-local state and no `unsafe` code. Whoever
//! observes a program, the `spanscope` crate for Rust or an event stream for other
//! languages, installs a [`Host`] once and passes an [`Edge`] to every recorder.

use crate::config::{Config, ConfigError};
#[cfg(feature = "io-tracker")]
use crate::io;
use crate::profile::MemoFunction;
use crate::runtime::{Reading, SpanCost};
#[cfg(feature = "sampler")]
use crate::sampler;
use std::path::Path;
use std::sync::OnceLock;

/// Process-wide services, called outside the hot path.
#[derive(Clone, Copy)]
pub struct Host {
    /// Nanoseconds since the start of the collection, on the clock of the events.
    pub now: fn() -> u64,
    /// That clock and the processor time of the process, where it can be read.
    pub processor: fn() -> Option<Reading>,
    /// Stops observing this thread while the engine works; returns what to restore.
    pub pause: fn() -> u8,
    /// Restores what `pause` returned.
    pub resume: fn(u8),
    /// Arranges a last flush at the normal end of the process.
    pub at_exit: fn() -> Result<(), ConfigError>,
    /// Cost of tracing one call.
    pub span_cost: fn() -> SpanCost,
    /// Whether heap operations were attributed.
    pub heap_tracked: fn() -> bool,
    /// Counters of the caches of the program.
    pub memo_functions: fn() -> Vec<MemoFunction>,
    /// Makes the HTML report of a profile just written and opens it, for
    /// `SPANSCOPE_OPEN=1`.
    pub open_report: Option<fn(&Path, &Config)>,
    /// The C library functions observed, by index. Empty where there are none.
    #[cfg(feature = "io-tracker")]
    pub io_operations: &'static [(&'static str, io::Kind)],
    /// Starts taking call stacks, so many per second.
    #[cfg(feature = "sampler")]
    pub start_sampler: fn(u32) -> bool,
    /// The call stacks taken so far; `None` where the platform has no sampler.
    #[cfg(feature = "sampler")]
    pub sampling: fn() -> Option<sampler::Sampling>,
    /// Source directory of the observing crate, which is no code of the program.
    #[cfg(feature = "sampler")]
    pub sources: &'static str,
}

impl Host {
    /// A host that observes nothing by itself.
    pub const fn new(now: fn() -> u64) -> Self {
        Self {
            now,
            processor: || None,
            pause: || 0,
            resume: |_| {},
            at_exit: || Ok(()),
            span_cost: || SpanCost {
                inner_ns: 0,
                outer_ns: 0,
                root_inner_ns: 0,
                root_outer_ns: 0,
            },
            heap_tracked: || false,
            memo_functions: Vec::new,
            open_report: None,
            #[cfg(feature = "io-tracker")]
            io_operations: &[],
            #[cfg(feature = "sampler")]
            start_sampler: |_| false,
            #[cfg(feature = "sampler")]
            sampling: || None,
            #[cfg(feature = "sampler")]
            sources: "",
        }
    }
}

static HOST: OnceLock<Host> = OnceLock::new();
static NONE: Host = Host::new(|| 0);

/// Installs the host of this process. Only the first one counts.
pub fn install(host: Host) {
    let _ = HOST.set(host);
}

pub(crate) fn host() -> &'static Host {
    HOST.get().unwrap_or(&NONE)
}

/// Keeps the engine's own work out of the observations of this thread.
pub struct Quiet(u8);

impl Quiet {
    /// Stops observing until dropped.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self((host().pause)())
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        (host().resume)(self.0);
    }
}

/// What one stream of calls sees of the world. Calls are resolved at compile time,
/// because every span makes several.
pub trait Edge {
    /// Nanoseconds since the start of the collection. Never goes back.
    fn now(&self) -> u64;

    /// This clock and the processor time of the process, where it can be read.
    fn processor(&self) -> Option<Reading> {
        None
    }

    /// Tells the sampler which chain is open on this thread.
    #[inline]
    fn set_chain(&self, _chain: Option<u32>) {}

    /// Takes the I/O calls made since the last time.
    #[cfg(feature = "io-tracker")]
    #[inline]
    fn take_io(&self) -> Option<io::Calls> {
        None
    }
}
