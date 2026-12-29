//! `#[trace(memo_probe)]`: argument and result fingerprints per call.

use crate::memo::MemoKey;
use crate::runtime::{uncharged, SpanGuard};
use spanscope_core::probe;
pub use spanscope_core::probe::MemoProbe;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};

/// Deterministic 64-bit fingerprint of a value's memo key.
pub fn memo_fingerprint<T: MemoKey + ?Sized>(value: &T) -> u64 {
    // Fixed keys: the same value has the same fingerprint for the whole run.
    uncharged(|| {
        let mut hasher = std::hash::DefaultHasher::new();
        value.memo_key().hash(&mut hasher);
        hasher.finish()
    })
}

/// Keeps the text of arguments that repeat, before the body can change them.
pub fn probe_value(probe: &'static MemoProbe, fingerprint: u64, arguments: &dyn Debug) {
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    uncharged(|| probe::value(probe, fingerprint, || probe::shortened(arguments)));
}

/// Records one completed call; called before the span guard drops.
pub fn probe_record(
    probe: &'static MemoProbe,
    guard: &SpanGuard,
    arguments: u64,
    result: Option<u64>,
) {
    let Some(times) = guard.elapsed() else {
        return;
    };
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    uncharged(|| probe::observe(probe, times, arguments, result));
}

/// Counts one completed call whose result the program did not declare; for C.
pub fn probe_unreadable(probe: &'static MemoProbe, guard: &SpanGuard) {
    let Some(times) = guard.elapsed() else {
        return;
    };
    uncharged(|| probe::unobservable(probe, times));
}
