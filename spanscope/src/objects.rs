//! Object tracking: per-instance hash trees, field access counters, and change history.
//!
//! A type opts in with `#[derive(Tracked)]`; a function opts in with
//! `#[trace(track(arg))]`. The function's macro expansion records every
//! syntactic field access to the tracked argument and compares the argument's
//! hash tree on entry and exit, so the profile shows both where a field was
//! touched and whether its value actually changed. Everything here requires
//! the `object-tracking` feature.

use spanscope_core::objects::record_calls;
pub use spanscope_core::objects::{
    Access, FieldSnapshot, InstanceCallSnapshot, InstanceKey, InstanceKeySource, InstanceSnapshot,
    ObjectBuilder, ObjectRef, ObjectSnapshot, SiteSnapshot, Track, TrackContext, TrackNode,
    VersionSnapshot,
};
#[doc(hidden)]
pub use spanscope_core::objects::{FieldSite, Observed};
use std::sync::atomic::{AtomicU64, Ordering};

impl InstanceKeySource for crate::InstanceId {
    fn instance_key(&self) -> InstanceKey {
        InstanceKey::Generated(self.value().unwrap_or(0))
    }
}

/// Expansion support: the state of a tracked argument.
#[doc(hidden)]
pub fn observe<T: Track + ?Sized>(value: &T) -> Observed {
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    spanscope_core::objects::observe(value)
}

/// Per-call tracking state created by the `#[trace(track(...))]` expansion.
#[doc(hidden)]
pub struct TrackCall {
    span: Option<u32>,
    sites: &'static [FieldSite],
    counts: Vec<AtomicU64>,
    before: Vec<Observed>,
}

impl TrackCall {
    /// Captures the tracked arguments on entry.
    pub fn enter<const N: usize>(
        descriptor: &'static crate::runtime::SpanDescriptor,
        sites: &'static [FieldSite],
        before: [Observed; N],
    ) -> Self {
        Self {
            span: crate::runtime::descriptor_id(descriptor),
            sites,
            counts: sites.iter().map(|_| AtomicU64::new(0)).collect(),
            before: before.into(),
        }
    }

    /// Counts one execution of an access site.
    pub fn touch(&self, site: usize) {
        if let Some(count) = self.counts.get(site) {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Compares the tracked arguments on exit and records the call.
    pub fn exit<const N: usize>(self, after: [Observed; N]) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        let Some(span) = self.span else { return };
        let now = crate::edge::now();
        record_calls(span, now, self.sites, &self.counts, &self.before, &after);
    }
}
