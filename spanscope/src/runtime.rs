//! Guards and futures that feed the engine from the threads of a Rust program.

use crate::edge::{cost, now, Rust, Thread};
use spanscope_core::config::Platform;
#[cfg(feature = "object-tracking")]
pub(crate) use spanscope_core::runtime::descriptor_id;
use spanscope_core::runtime::{
    drop_record, Attachment, GuardKind, Handle, Polled, Task, ThreadState,
};
pub use spanscope_core::runtime::{
    ChainSnapshot, InvocationSnapshot, RootChainSnapshot, RootSnapshot, Snapshot, SpanDescriptor,
    SpanSnapshot, Symbol, ThreadSnapshot,
};
use std::cell::RefCell;
use std::future::Future;
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

type State = ThreadState<Thread>;

struct ThreadOwner(RefCell<State>);

static NAME_THREAD: std::sync::OnceLock<fn() -> Option<String>> = std::sync::OnceLock::new();

/// Names the threads that Rust did not start, for C. Call it before the first event.
pub fn set_thread_namer(namer: fn() -> Option<String>) {
    let _ = NAME_THREAD.set(namer);
}

impl ThreadOwner {
    fn new() -> Self {
        Rust::install();
        #[cfg(feature = "io-tracker")]
        crate::io::keep_linked();
        let name = std::thread::current().name().map(str::to_owned);
        let name = name.or_else(|| NAME_THREAD.get().and_then(|namer| namer()));
        Self(RefCell::new(State::new(Thread, name, cost())))
    }
}

impl Drop for ThreadOwner {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        #[cfg(feature = "alloc-tracker")]
        crate::allocation::set_active(false);
        self.0.get_mut().close();
    }
}

thread_local! {
    static THREAD: ThreadOwner = ThreadOwner::new();
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    THREAD
        .try_with(|owner| {
            owner.0.try_borrow_mut().ok().map(|mut state| {
                let result = f(&mut state);
                #[cfg(feature = "alloc-tracker")]
                crate::allocation::set_active(state.tracking_active());
                result
            })
        })
        .ok()
        .flatten()
}

#[cfg(feature = "alloc-tracker")]
pub(crate) fn charge(f: impl FnOnce(&mut State)) {
    let _ = THREAD.try_with(|owner| {
        if let Ok(mut state) = owner.0.try_borrow_mut() {
            f(&mut state);
        }
    });
}

/// Runs work of the profiler inside a traced function without charging it.
pub(crate) fn uncharged<R>(work: impl FnOnce() -> R) -> R {
    let start = now();
    let result = work();
    let spent_ns = now() - start;
    let _ = with_state(|state| state.absorb_time(spent_ns, spent_ns));
    result
}

/// Innermost invocation of this thread, if a root observes it.
#[cfg(feature = "dataflow")]
pub(crate) fn observed_invocation() -> Option<u64> {
    with_state(|state| state.observed_invocation()).flatten()
}

/// Thread and evidence time of a recording that starts now.
#[cfg(feature = "dataflow")]
pub(crate) fn evidence_now() -> Option<(u32, u64)> {
    with_state(|state| (state.id(), state.evidence_now()))
}

/// Ends a recording and hands it to every root that observes this thread.
#[cfg(feature = "dataflow")]
pub(crate) fn record_flow(record: spanscope_core::dataflow::Record) {
    let _ = with_state(|state| state.record_flow(record));
}

/// A Send + Sync logical parent that can be attached on another thread.
#[derive(Clone)]
pub struct Propagation(Parent);

/// Pauses heap accounting while the handle is copied or dropped.
struct Parent(Option<Handle>);

impl Parent {
    fn handle(&self) -> &Handle {
        self.0.as_ref().expect("present until dropped")
    }
}

impl Clone for Parent {
    fn clone(&self) -> Self {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        Self(self.0.clone())
    }
}

impl Drop for Parent {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        drop(self.0.take());
    }
}

/// Captures the current chain and root identity for explicit child work.
pub fn propagate() -> Propagation {
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    let handle = with_state(|state| state.propagate()).unwrap_or_else(Handle::detached);
    Propagation(Parent(Some(handle)))
}

impl Propagation {
    /// Installs this parent until the returned guard is dropped on this thread.
    pub fn attach(&self) -> AttachGuard {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        let attachment = self.0.handle().attachment();
        let installed = with_state(|state| state.attach(&attachment)).is_some();
        AttachGuard {
            attachment: installed.then_some(attachment),
            _thread_bound: PhantomData,
        }
    }

    /// Attaches the parent during each poll of a future, including after migration.
    pub fn wrap<F: Future>(&self, future: F) -> AttachedFuture<F> {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        AttachedFuture {
            future: Some(Box::pin(future)),
            attachment: Some(self.0.handle().attachment()),
            finished: false,
        }
    }

    /// Declares that the calling invocation has waited for all work attached
    /// through this handle and its clones.
    ///
    /// Call it right after the wait, for example after `JoinHandle::join` or a
    /// scope's end. The profile records a join only where it is declared: without
    /// this call the run's causal evidence stays partial, because the profiler
    /// cannot tell when the caller started to depend on the attached work.
    ///
    /// ```
    /// # #[cfg(feature = "enabled")] {
    /// #[spanscope::trace(root)]
    /// fn run() {
    ///     let parent = spanscope::context::propagate();
    ///     std::thread::scope(|scope| {
    ///         scope.spawn(|| {
    ///             let _attached = parent.attach();
    ///             let _span = spanscope::span!("worker");
    ///         });
    ///     });
    ///     parent.join_point();
    /// }
    /// run();
    /// # }
    /// ```
    pub fn join_point(&self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        let _ = with_state(|state| state.join(self.0.handle()));
    }
}

/// Thread-bound attachment guard. It must not cross an await point.
pub struct AttachGuard {
    /// Empty if the thread could not install it.
    attachment: Option<Attachment>,
    _thread_bound: PhantomData<Rc<()>>,
}

impl Drop for AttachGuard {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        if let Some(attachment) = self.attachment.take() {
            let _ = with_state(|state| state.detach(&attachment));
        }
    }
}

/// A future with explicit propagated ancestry.
pub struct AttachedFuture<F: Future> {
    future: Option<Pin<Box<F>>>,
    attachment: Option<Attachment>,
    finished: bool,
}

impl<F: Future> Future for AttachedFuture<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        #[cfg(feature = "alloc-tracker")]
        let pause = crate::allocation::Pause::new();
        let attachment = this.attachment.as_ref().expect("present until dropped");
        let scope = PollScope::new(|state| state.begin_attached(attachment));
        #[cfg(feature = "alloc-tracker")]
        drop(pause);
        let result = this
            .future
            .as_mut()
            .expect("polled after drop")
            .as_mut()
            .poll(cx);
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        attachment.polled(&scope.finish(result.is_ready()));
        this.finished = result.is_ready();
        result
    }
}

impl<F: Future> Drop for AttachedFuture<F> {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        drop(self.future.take());
        let Some(attachment) = self.attachment.take() else {
            return;
        };
        if !self.finished {
            // Dropped early: an empty last window closes the attachment.
            let scope = PollScope::new(|state| state.begin_attached(&attachment));
            attachment.polled(&scope.finish(true));
        }
    }
}

struct PollScope {
    start: u64,
    installed: bool,
    _thread_bound: PhantomData<Rc<()>>,
}

impl PollScope {
    /// Installs a context for one poll.
    fn new(begin: impl FnOnce(&mut State)) -> Self {
        let installed = with_state(begin).is_some();
        Self {
            start: now(),
            installed,
            _thread_bound: PhantomData,
        }
    }

    fn finish(mut self, last: bool) -> Polled {
        let result = self.remove(last);
        self.installed = false;
        result
    }

    fn remove(&self, last: bool) -> Polled {
        let elapsed = now() - self.start;
        let observed = if self.installed {
            with_state(|state| state.end_poll(elapsed, last))
        } else {
            None
        };
        observed.unwrap_or_else(|| Polled::unobserved(elapsed))
    }
}

impl Drop for PollScope {
    fn drop(&mut self) {
        if self.installed {
            self.remove(false);
        }
    }
}

/// Poll-scoped tracing wrapper for an async function body.
pub struct TraceFuture<F: Future> {
    future: Option<Pin<Box<F>>>,
    descriptor: &'static SpanDescriptor,
    is_root: bool,
    task: Option<Task>,
    completed: bool,
}

/// Wraps an async body without installing a thread-local guard across suspension.
pub fn trace_future<F: Future>(
    future: F,
    descriptor: &'static SpanDescriptor,
    root: bool,
) -> TraceFuture<F> {
    TraceFuture {
        future: Some(Box::pin(future)),
        descriptor,
        is_root: root,
        task: None,
        completed: false,
    }
}

impl<F: Future> TraceFuture<F> {
    fn record(&mut self, cancelled: bool) {
        let recorded = catch_unwind(AssertUnwindSafe(|| {
            let Some(task) = self.task.take() else {
                return;
            };
            let mut task = Some(task);
            let _ = with_state(|state| {
                if let Some(task) = task.take() {
                    state.finish_task(task, cancelled);
                }
            });
            // The thread is ending and has no state any more.
            if let Some(task) = task {
                task.lose();
            }
        }));
        if recorded.is_err() {
            drop_record();
        }
    }
}

impl<F: Future> Future for TraceFuture<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        assert!(!this.completed, "traced future polled after completion");
        #[cfg(feature = "alloc-tracker")]
        let pause = crate::allocation::Pause::new();
        let task = this.task.get_or_insert_with(|| {
            with_state(|state| state.start_task(this.descriptor, this.is_root))
                .unwrap_or_else(Task::unobserved)
        });
        task.count_poll();
        let scope = PollScope::new(|state| state.begin_poll(task));
        #[cfg(feature = "alloc-tracker")]
        drop(pause);
        let result = catch_unwind(AssertUnwindSafe(|| {
            this.future
                .as_mut()
                .expect("polled after drop")
                .as_mut()
                .poll(cx)
        }));
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        task.polled(&scope.finish(false));
        let result = match result {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        };
        if result.is_ready() {
            this.record(false);
            this.completed = true;
        }
        result
    }
}

impl<F: Future> Drop for TraceFuture<F> {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        drop(self.future.take());
        if !self.completed {
            self.record(true);
        }
    }
}

/// Guard that records one synchronous invocation when dropped.
pub struct SpanGuard {
    kind: GuardKind,
    cancelled: bool,
    _thread_bound: PhantomData<Rc<()>>,
}

impl Drop for SpanGuard {
    fn drop(&mut self) {
        #[cfg(feature = "alloc-tracker")]
        let _pause = crate::allocation::Pause::new();
        let recorded = catch_unwind(AssertUnwindSafe(|| {
            with_state(|state| {
                state.exit(&self.kind, self.cancelled || std::thread::panicking());
            })
            .is_some()
        }));
        if !recorded.unwrap_or(false) {
            drop_record();
        }
    }
}

impl SpanGuard {
    /// Ends the invocation as one that never returned normally.
    pub fn cancel(mut self) {
        self.cancelled = true;
    }

    /// Inclusive and exclusive nanoseconds of this still-open invocation, when it
    /// is collected (not sampled out or suppressed). Children must have exited.
    pub(crate) fn elapsed(&self) -> Option<(u64, u64)> {
        let GuardKind::Active(id) = self.kind else {
            return None;
        };
        THREAD
            .try_with(|owner| owner.0.try_borrow().ok()?.elapsed(id))
            .ok()
            .flatten()
    }
}

/// Enters a descriptor, returning an invocation guard.
pub fn enter(descriptor: &'static SpanDescriptor, root: bool) -> SpanGuard {
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    let entered = catch_unwind(AssertUnwindSafe(|| {
        with_state(|state| state.enter(descriptor, root)).unwrap_or(GuardKind::Inactive)
    }));
    SpanGuard {
        kind: entered.unwrap_or_else(|_| {
            drop_record();
            GuardKind::Inactive
        }),
        cancelled: false,
        _thread_bound: PhantomData,
    }
}

/// Records a bounded string attribute on every active root invocation.
pub fn attribute(name: &str, value: String) {
    let _ = with_state(|state| state.attribute(name, value));
}

/// Sets the application-defined outcome on every active root invocation.
pub fn outcome(value: String) {
    let _ = with_state(|state| state.outcome(value));
}

/// Declares the input size of the innermost open synchronous call.
pub fn size(value: u64) {
    let _ = with_state(|state| state.size(value));
}

/// Attaches one finite metric to active root calls on this thread.
pub fn metric(name: &str, value: f64) {
    #[cfg(feature = "alloc-tracker")]
    let _pause = crate::allocation::Pause::new();
    let _ = catch_unwind(AssertUnwindSafe(|| {
        with_state(|state| state.metric(name, value))
    }));
}

/// This thread, whose open calls a snapshot does not report as pending.
pub(crate) fn current() -> Option<u32> {
    Rust::install();
    with_state(|state| {
        #[cfg(feature = "io-tracker")]
        state.charge_io();
        state.id()
    })
}

/// Captures every call that has ended on any thread, without waiting for others.
///
/// Calls still open are not included; `pending_threads` names the other threads
/// that had one. Snapshot again after joining workers for a complete result.
pub fn snapshot() -> Snapshot {
    spanscope_core::runtime::snapshot(current())
}

/// Changes the top-level subtree sampling probability for future entries.
///
/// Existing active subtrees keep their prior decision. Use
/// [`crate::config::ConfigBuilder`] for startup configuration and file output.
pub fn set_sample_rate(rate: f64) -> Result<(), &'static str> {
    Rust::install();
    spanscope_core::runtime::set_sample_rate(rate)
}
