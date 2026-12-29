//! Execution profiling for Rust, including synchronous and async spans.
//!
//! The default feature set preserves annotated functions without runtime work.
//! Enable `enabled` to collect spans and inspect a published snapshot.
//! Call `config::ConfigBuilder::init` before the first span, then
//! `export::flush` after joining workers to write JSON, gzip, or text.
//! `serialization` exposes the profile schema without enabling tracing.
//! `memo` enables `#[memo]` function memoization without enabling tracing.
//!
//! ```
//! assert_eq!(spanscope::SCHEMA_VERSION, 1);
//! ```

/// Attribute macro for function instrumentation.
pub use spanscope_macros::trace;

/// Attribute macro for function memoization; see [`memo`](mod@memo).
pub use spanscope_macros::memo;

/// Derive macro that makes a type trackable by `#[trace(track(...))]`.
///
/// Field attributes: `#[tracked(id)]` marks the instance identity (an
/// [`InstanceId`] or a domain key such as an integer or string),
/// `#[tracked(skip)]` excludes a field, and `#[tracked(opaque)]` compares a
/// field through its `Hash` implementation. Without the `object-tracking`
/// feature the derive generates nothing.
pub use spanscope_macros::Tracked;

/// Stable identity for tracked object instances.
pub use instance::InstanceId;

mod instance;

pub mod memo;

/// Expansion support for `#[memo]`; not a stable user API.
#[cfg(feature = "memo")]
#[doc(hidden)]
pub use memo::private as __memo;

extern crate self as spanscope;

/// Version of the draft profile format; not yet a released compatibility promise.
pub const SCHEMA_VERSION: u32 = 1;

/// Serializable profile contracts, independent of collection.
#[cfg(feature = "serialization")]
pub mod profile;

#[cfg(feature = "alloc-tracker")]
mod allocation;
#[cfg(feature = "enabled")]
mod analysis;
#[cfg(feature = "enabled")]
pub mod config;
#[cfg(feature = "enabled")]
mod cores;
#[cfg(feature = "dataflow")]
mod dataflow;
#[cfg(feature = "enabled")]
mod evidence;
#[cfg(feature = "enabled")]
pub mod export;
#[cfg(feature = "enabled")]
mod growth;
#[cfg(feature = "viewer")]
mod host_viewer;
#[cfg(feature = "io-tracker")]
mod io;
#[cfg(feature = "ml")]
mod ml;
#[cfg(feature = "dataflow")]
mod parallelism;
#[cfg(feature = "enabled")]
mod probe;
#[cfg(feature = "enabled")]
mod runtime;
#[cfg(feature = "sampler")]
mod sampler;
#[cfg(feature = "enabled")]
mod stats;

/// Object tracking: hash trees, access counters, and per-instance history.
#[cfg(feature = "object-tracking")]
pub mod objects;

/// Application-installed gross allocation counter.
#[cfg(feature = "alloc-tracker")]
pub use allocation::TrackingAllocator;

/// Inspectable collection types and the snapshot operation.
#[cfg(feature = "enabled")]
pub mod collection {
    pub use crate::runtime::{
        set_sample_rate, snapshot, ChainSnapshot, InvocationSnapshot, RootChainSnapshot,
        RootSnapshot, Snapshot, SpanSnapshot, ThreadSnapshot,
    };
}

/// Explicit cross-thread and cross-task ancestry propagation.
#[cfg(feature = "enabled")]
pub mod context {
    pub use crate::runtime::{propagate, AttachGuard, AttachedFuture, Propagation};
}

/// Zero-cost propagation stubs when tracing is disabled.
#[cfg(not(feature = "enabled"))]
pub mod context {
    use std::future::Future;

    /// Inert logical parent in disabled builds.
    #[derive(Clone, Copy, Default)]
    pub struct Propagation;

    /// Inert scope guard in disabled builds.
    pub struct AttachGuard;

    /// Captures no state when tracing is disabled.
    pub fn propagate() -> Propagation {
        Propagation
    }

    impl Propagation {
        /// Returns an inert guard.
        pub fn attach(&self) -> AttachGuard {
            AttachGuard
        }

        /// Records nothing.
        pub fn join_point(&self) {}

        /// Returns the original future unchanged.
        pub fn wrap<F: Future>(&self, future: F) -> F {
            future
        }
    }
}

/// Compile-time no-op guard returned by `span!` without the enabled feature.
#[cfg(not(feature = "enabled"))]
pub struct DisabledGuard;

/// Enters a manual span for the lifetime of the returned guard.
///
/// Names must be static strings. In disabled mode the argument is not evaluated.
#[cfg(feature = "enabled")]
#[macro_export]
macro_rules! span {
    ($name:expr) => {{
        static DESCRIPTOR: $crate::__private::SpanDescriptor =
            $crate::__private::SpanDescriptor::new($name, file!(), line!(), &[]);
        $crate::__private::enter(&DESCRIPTOR, false)
    }};
}

#[cfg(not(feature = "enabled"))]
/// Returns a no-op guard when collection is disabled, without evaluating its name.
#[macro_export]
macro_rules! span {
    ($name:expr) => {{
        $crate::DisabledGuard
    }};
}

/// Records a finite numeric feature on active root calls.
///
/// In disabled mode neither argument is evaluated.
#[cfg(feature = "enabled")]
#[macro_export]
macro_rules! metric {
    ($name:expr, $value:expr) => {{
        $crate::__private::metric($name, ($value) as f64)
    }};
}

/// Declares the input size of the innermost open synchronous span.
///
/// Export fits how the duration of single calls grows with it, so one run is
/// enough. `#[trace(size = expr)]` does the same for a function. The last value of
/// a call counts. In disabled mode the argument is not evaluated.
///
/// ```
/// fn parse(input: &str) {
///     let _span = spanscope::span!("parse");
///     spanscope::size!(input.len());
/// }
/// parse("1,2,3");
/// ```
#[cfg(feature = "enabled")]
#[macro_export]
macro_rules! size {
    ($value:expr) => {{
        $crate::__private::size(($value) as u64)
    }};
}

#[cfg(not(feature = "enabled"))]
/// Records nothing when collection is disabled.
#[macro_export]
macro_rules! size {
    ($value:expr) => {{
        ()
    }};
}

/// Records a bounded string attribute on every active root call.
///
/// In disabled mode neither argument is evaluated.
#[cfg(feature = "enabled")]
#[macro_export]
macro_rules! attribute {
    ($name:expr, $value:expr) => {{
        $crate::__private::attribute($name, ($value).to_string())
    }};
}

#[cfg(not(feature = "enabled"))]
/// Records nothing when collection is disabled.
#[macro_export]
macro_rules! attribute {
    ($name:expr, $value:expr) => {{
        ()
    }};
}

/// Sets an application-defined root result such as `ok`, `error`, or `timeout`.
///
/// In disabled mode the argument is not evaluated.
#[cfg(feature = "enabled")]
#[macro_export]
macro_rules! outcome {
    ($value:expr) => {{
        $crate::__private::outcome(($value).to_string())
    }};
}

#[cfg(not(feature = "enabled"))]
/// Records nothing when collection is disabled.
#[macro_export]
macro_rules! outcome {
    ($value:expr) => {{
        ()
    }};
}

#[cfg(not(feature = "enabled"))]
/// Evaluates no arguments and records nothing when collection is disabled.
#[macro_export]
macro_rules! metric {
    ($name:expr, $value:expr) => {{
        ()
    }};
}

/// Expansion support for the public macros; not a stable user API.
#[cfg(feature = "enabled")]
#[doc(hidden)]
pub mod __private {
    #[cfg(feature = "dataflow")]
    pub use crate::dataflow::{levels as flow_identity, FlowCall, Identify, Place, NOWHERE};
    #[cfg(feature = "object-tracking")]
    pub use crate::objects::{observe, Access, FieldSite, Observed, TrackCall};
    pub use crate::probe::{memo_fingerprint, probe_record, probe_value, MemoProbe};
    pub use crate::runtime::{
        attribute, enter, metric, outcome, size, trace_future, SpanDescriptor, SpanGuard, Symbol,
    };
}
