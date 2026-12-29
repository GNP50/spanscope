//! What tracing one call costs, measured once per process.
//!
//! A traced call reads the clock twice and updates its aggregates. Part of that
//! falls inside the call's own duration and the rest inside its caller, where it
//! would look like work: a loop over a million tiny calls would seem to spend a
//! quarter of a second by itself. Exclusive times therefore leave the cost out.

use super::{lock, open_root, ActiveRoot, GuardKind, Interval, Slot, SpanDescriptor};
use super::{ThreadState, ROOT_EVIDENCE_LIMIT};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

const ROUNDS: usize = 9;
const CALLS: u64 = 256;

/// Cost of one synchronous call, split by where its caller sees it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CallCost {
    /// Inside the call's own duration.
    pub(super) inner_ns: u64,
    /// Before and after it, in the caller.
    pub(super) outer_ns: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Cost {
    plain: CallCost,
    /// Under a root, which also records the call's interval.
    observed: CallCost,
}

impl Cost {
    pub(super) fn of(&self, observed: bool) -> CallCost {
        if observed {
            self.observed
        } else {
            self.plain
        }
    }
}

/// Estimated nanoseconds that tracing adds to one synchronous call. All zero when
/// the correction is switched off.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SpanCost {
    /// Part inside the call's own duration.
    pub inner_ns: u64,
    /// Part in the caller, around the call.
    pub outer_ns: u64,
    /// `inner_ns` for calls under a root.
    pub root_inner_ns: u64,
    /// `outer_ns` for calls under a root.
    pub root_outer_ns: u64,
}

impl From<Cost> for SpanCost {
    fn from(cost: Cost) -> Self {
        Self {
            inner_ns: cost.plain.inner_ns,
            outer_ns: cost.plain.outer_ns,
            root_inner_ns: cost.observed.inner_ns,
            root_outer_ns: cost.observed.outer_ns,
        }
    }
}

/// Measures the cost on first use, which takes about a millisecond.
pub(super) fn estimate() -> Cost {
    static COST: OnceLock<Cost> = OnceLock::new();
    *COST.get_or_init(|| {
        if !crate::config::subtract_overhead() {
            return Cost::default();
        }
        Cost {
            plain: measure(false),
            observed: measure(true),
        }
    })
}

/// Traces empty calls on a thread state that no snapshot can see.
fn measure(observed: bool) -> CallCost {
    // The calls below carry a chain that is not in the table.
    #[cfg(feature = "sampler")]
    let _pause = crate::sampler::Pause::new();
    static EMPTY: SpanDescriptor = SpanDescriptor::with_id(0);
    let mut state = ThreadState::with_slot(Arc::new(Slot::new(0, None)), Cost::default());
    // Known chains keep the calls away from the process-wide table.
    state.intern.insert((None, 0), 0);
    state.intern.insert((Some(0), 0), 0);
    if observed {
        let shared = open_root(0, 0, 0, 1, 0);
        let interval = Interval {
            id: 0,
            parent: None,
            chain: 0,
            thread: 0,
            start_ns: 0,
            end_ns: 0,
        };
        // Past the interval limit a call costs a little less. Long loops, where
        // the estimate matters, spend nearly all their calls there.
        lock(&shared).invocations = vec![interval; ROOT_EVIDENCE_LIMIT];
        state.active_roots.push(ActiveRoot {
            frame_id: 0,
            shared,
        });
    }
    state.push_frame(0, 0, None, false);
    // The fastest round: an estimate that is too high would hide real work.
    let (mut inner, mut pair) = (u64::MAX, u64::MAX);
    for _ in 0..ROUNDS {
        let before = state.frames[0].child_ns;
        let start = Instant::now();
        for _ in 0..CALLS {
            if let GuardKind::Active(id) = std::hint::black_box(&mut state).enter(&EMPTY, false) {
                state.finish(id, false);
            }
        }
        pair = pair.min(start.elapsed().as_nanos() as u64);
        inner = inner.min(state.frames[0].child_ns - before);
    }
    #[cfg(feature = "sampler")]
    crate::sampler::set_chain(None);
    let inner_ns = inner / CALLS;
    CallCost {
        inner_ns,
        outer_ns: (pair / CALLS).saturating_sub(inner_ns),
    }
}

#[cfg(all(
    test,
    feature = "sampler",
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::*;

    #[test]
    fn samples_never_carry_the_chain_of_the_measurement() {
        for observed in [false, true] {
            measure(observed);
            assert_eq!(crate::sampler::sampled_chain(), Some(None));
        }
    }
}
