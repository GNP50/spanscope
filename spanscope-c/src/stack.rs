//! Open spans of each thread.
//!
//! C has no destructors, so guards live here until the matching end arrives. An
//! end also closes everything opened after it: `longjmp` leaves such entries.

use spanscope::__private::SpanGuard;
use spanscope::context::AttachGuard;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};

/// What an end must match.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Owner {
    /// Returned to the program by `spanscope_enter` or `spanscope_context_attach`.
    Token(u64),
    /// A function reported by the compiler, with its return address.
    Function(usize, usize),
}

/// What an entry keeps open.
pub enum Kind {
    /// A span.
    Span(SpanGuard),
    /// A context captured elsewhere, held only for its `Drop`.
    Attached(#[allow(dead_code)] AttachGuard),
    /// A function below the depth limit, kept so that its end is recognized.
    Skipped,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    /// Nothing was opened on this thread yet.
    Unused,
    Idle,
    /// The profiler is running: events it causes itself are ignored.
    Busy,
    /// The thread is exiting.
    Closed,
}

struct Stack(RefCell<Vec<(Owner, Kind)>>);

impl Drop for Stack {
    fn drop(&mut self) {
        STATE.set(State::Closed);
        let entries = self.0.get_mut();
        if !crate::process::collecting() {
            // A forked child: closing a span could wait forever for a lock.
            std::mem::take(entries)
                .into_iter()
                .for_each(std::mem::forget);
        }
        while entries.pop().is_some() {}
    }
}

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State::Unused) };
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    // Thread-locals are destroyed in reverse order of first use. `open` touches
    // this one only after the engine's own state, so at thread exit, and at
    // `exit()` inside `main`, spans still open are closed and then published.
    static STACK: Stack = const { Stack(RefCell::new(Vec::new())) };
}

/// A process-wide unique token, so one used on the wrong thread matches nothing.
pub fn next_token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Runs `f` with events from this thread ignored, unless they already are.
pub fn quietly<R>(f: impl FnOnce() -> R) -> Option<R> {
    let before = STATE.get();
    if matches!(before, State::Busy | State::Closed) {
        return None;
    }
    STATE.set(State::Busy);
    let result = f();
    STATE.set(before);
    Some(result)
}

/// Opens an entry; `kind` receives the number of entries already open.
pub fn open(owner: Owner, kind: impl FnOnce(usize) -> Kind) -> bool {
    let opened = quietly(|| {
        let kind = kind(DEPTH.get());
        STACK
            .try_with(|stack| {
                let mut entries = stack.0.borrow_mut();
                entries.push((owner, kind));
                DEPTH.set(entries.len());
            })
            .is_ok()
    });
    if opened == Some(true) {
        STATE.set(State::Idle);
        return true;
    }
    false
}

/// Closes the innermost entry of `owner` and all entries above it.
pub fn close(owner: Owner) {
    if STATE.get() != State::Idle || !crate::process::collecting() {
        return;
    }
    quietly(|| {
        STACK.try_with(|stack| {
            let mut entries = stack.0.borrow_mut();
            let Some(position) = entries.iter().rposition(|(other, _)| *other == owner) else {
                return;
            };
            while entries.len() > position + 1 {
                if let Some((_, Kind::Span(guard))) = entries.pop() {
                    guard.cancel();
                }
            }
            entries.pop();
            DEPTH.set(entries.len());
        })
    });
}
