//! How many processors the program kept busy while its roots were open.
//!
//! Durations of spans cannot tell a thread that works from one that waits. The
//! processor time of the process can, and it also covers threads without spans.

use super::lock;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Both clocks over the periods with at least one open root.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Busy {
    pub(crate) elapsed_ns: u64,
    pub(crate) cpu_ns: u64,
}

/// The clock and the processor time at one moment.
type Reading = (Instant, u64);

/// Reading the processor time takes longer than a short root, so a shorter pause
/// between two roots counts as part of them and needs no reading at its end.
const PAUSE: Duration = Duration::from_micros(100);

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
        let Some(((start, before), (end, after))) = self.since.zip(now) else {
            return self.total;
        };
        Busy {
            elapsed_ns: self.total.elapsed_ns + (end - start).as_nanos() as u64,
            cpu_ns: self.total.cpu_ns + after.saturating_sub(before),
        }
    }
}

fn read() -> Option<Reading> {
    process_ns().map(|cpu| (Instant::now(), cpu))
}

#[derive(Default)]
pub(super) struct Activity(Mutex<State>);

impl Activity {
    pub(super) fn open(&self) {
        let mut state = lock(&self.0);
        state.open += 1;
        if state.open == 1 {
            let recent = state.closed.filter(|(at, _)| at.elapsed() < PAUSE);
            state.since = recent.or_else(read);
        }
    }

    pub(super) fn close(&self) {
        let mut state = lock(&self.0);
        state.open = state.open.saturating_sub(1);
        if state.open == 0 {
            state.closed = read();
            state.total = state.total_at(state.closed);
            state.since = None;
        }
    }

    /// Nothing before the first root and where the clock does not exist.
    pub(super) fn total(&self) -> Option<Busy> {
        let state = lock(&self.0);
        let total = state.total_at(state.since.and_then(|_| read()));
        (total.elapsed_ns > 0).then_some(total)
    }
}

/// Processor time of all threads of the process so far.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
fn process_ns() -> Option<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid for the duration of the call.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
    (status == 0).then(|| time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_ns() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_roots_count_once() {
        let activity = Activity::default();
        assert_eq!(activity.total(), None);
        activity.open();
        activity.open();
        std::thread::sleep(Duration::from_millis(5));
        activity.close();
        let open = activity.total();
        activity.close();
        let closed = activity.total();
        assert_eq!(open.is_some(), process_ns().is_some());
        if let (Some(open), Some(closed)) = (open, closed) {
            assert!(open.elapsed_ns >= 5_000_000 && open.elapsed_ns <= closed.elapsed_ns);
            std::thread::sleep(Duration::from_millis(1));
            assert_eq!(activity.total(), Some(closed));
        }
    }

    #[test]
    fn a_long_pause_between_roots_does_not_count() {
        let activity = Activity::default();
        for _ in 0..2 {
            activity.open();
            activity.close();
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(total) = activity.total() {
            assert!(total.elapsed_ns < 20_000_000, "{total:?}");
        }
    }
}
