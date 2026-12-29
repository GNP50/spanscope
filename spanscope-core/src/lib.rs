//! The engine of the [spanscope](https://docs.rs/spanscope) profiler.
//!
//! Rust programs use the `spanscope` crate, and programs in other languages the
//! package for that language. Both feed this crate, which turns calls into one
//! profile format, finds what is worth a look, and writes the report. It contains no
//! macros, no thread-local state, no clock, and no `unsafe` code.
//!
//! [`profile`] is the public contract. Everything hidden from this documentation is
//! shared between the crates of this repository and changes without notice.

/// Version of the draft profile format; not yet a released compatibility promise.
pub const SCHEMA_VERSION: u32 = 1;

pub mod profile;

#[cfg(feature = "enabled")]
mod analysis;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod config;
#[cfg(feature = "enabled")]
mod cores;
#[cfg(feature = "dataflow")]
#[doc(hidden)]
pub mod dataflow;
#[cfg(feature = "enabled")]
mod evidence;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod export;
#[cfg(feature = "enabled")]
mod growth;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod host;
#[cfg(feature = "viewer")]
#[doc(hidden)]
pub mod host_viewer;
#[cfg(feature = "ingest")]
#[doc(hidden)]
pub mod ingest;
#[cfg(feature = "io-tracker")]
#[doc(hidden)]
pub mod io;
#[cfg(any(feature = "enabled", feature = "report"))]
mod language;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub use language::declare_runtime;
#[cfg(feature = "ml")]
mod ml;
#[cfg(feature = "object-tracking")]
#[doc(hidden)]
pub mod objects;
#[cfg(feature = "dataflow")]
mod parallelism;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod probe;
#[cfg(feature = "report")]
#[doc(hidden)]
pub mod report;
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod runtime;
#[cfg(feature = "sampler")]
#[doc(hidden)]
pub mod sampler;
#[cfg(feature = "enabled")]
mod stats;
