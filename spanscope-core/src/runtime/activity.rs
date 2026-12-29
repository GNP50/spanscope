//! How many processors the program kept busy while its roots were open.
//!
//! Durations of spans cannot tell a thread that works from one that waits. The
//! processor time of the process can, and it also covers threads without spans.

use super::lock;
use crate::host::Edge;
use std::sync::Mutex;

/// Both clocks over the periods with at least one open root.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Busy {
    pub(crate) elapsed_ns: u64,
    pub(crate) cpu_ns: u64,
}

/// The clock and the processor time of the process at one moment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reading {
    /// Nanoseconds since the start of the collection.
    pub now_ns: u64,
    /// Nanoseconds that all threads together have run.
    pub cpu_ns: u64,
}

/// Reading the processor time takes longer than a short root, so a shorter pause
/// between two roots counts as part of them and needs no reading at its end.
const PAUSE_NS: u64 = 100_000;

#[derive(Default)]
struct State {
    open: u64,
    since: Option<Reading>,
    /// When the last root closed.
    closed: Option<Reading>,
    total: Busy,
}

impl State {
    fn total_at(&self, now: Option<Reading>) -> Busy {
        let Some((start, end)) = self.since.zip(now) else {
            return self.total;
        };
        Busy {
            elapsed_ns: self.total.elapsed_ns + end.now_ns.saturating_sub(start.now_ns),
            cpu_ns: self.total.cpu_ns + end.cpu_ns.saturating_sub(start.cpu_ns),
        }
    }
}

#[derive(Default)]
pub(super) struct Activity(Mutex<State>);

impl Activity {
    pub(super) fn open(&self, edge: &impl Edge) {
        let mut state = lock(&self.0);
        state.open += 1;
        if state.open == 1 {
            let recent = state
                .closed
                .filter(|at| edge.now().saturating_sub(at.now_ns) < PAUSE_NS);
            state.since = recent.or_else(|| edge.processor());
        }
    }

    pub(super) fn close(&self, edge: &impl Edge) {
        let mut state = lock(&self.0);
        state.open = state.open.saturating_sub(1);
        if state.open == 0 {
            state.closed = edge.processor();
            state.total = state.total_at(state.closed);
            state.since = None;
        }
    }

    /// Nothing before the first root and where the clock does not exist.
    pub(super) fn total(&self, read: impl FnOnce() -> Option<Reading>) -> Option<Busy> {
        let state = lock(&self.0);
        let total = state.total_at(state.since.and_then(|_| read()));
        (total.elapsed_ns > 0).then_some(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Fake(Cell<u64>);

    impl Edge for Fake {
        fn now(&self) -> u64 {
            self.0.get()
        }

        fn processor(&self) -> Option<Reading> {
            Some(Reading {
                now_ns: self.now(),
                cpu_ns: 2 * self.now(),
            })
        }
    }

    #[test]
    fn overlapping_roots_count_once() {
        let (activity, clock) = (Activity::default(), Fake::default());
        assert_eq!(activity.total(|| clock.processor()), None);
        activity.open(&clock);
        activity.open(&clock);
        clock.0.set(5_000_000);
        activity.close(&clock);
        let open = activity.total(|| clock.processor());
        activity.close(&clock);
        let expected = Some(Busy {
            elapsed_ns: 5_000_000,
            cpu_ns: 10_000_000,
        });
        assert_eq!(open, expected);
        clock.0.set(6_000_000);
        assert_eq!(activity.total(|| clock.processor()), expected);
    }

    #[test]
    fn a_long_pause_between_roots_does_not_count() {
        let (activity, clock) = (Activity::default(), Fake::default());
        for start in [0, 20_000_000] {
            clock.0.set(start);
            activity.open(&clock);
            clock.0.set(start + 1_000);
            activity.close(&clock);
        }
        let total = activity.total(|| None).unwrap();
        assert_eq!(total.elapsed_ns, 2_000);
    }
}
