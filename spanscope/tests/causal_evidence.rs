//! Segments and causal dependencies between them, on real threads and futures.
#![cfg(feature = "enabled")]

mod common;

use common::{export, only_root, owner};
use spanscope::profile::{DependencyKind, EvidenceStatus, Profile, Root};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

fn edges<'a>(profile: &'a Profile, root: &Root, kind: DependencyKind) -> Vec<(&'a str, &'a str)> {
    root.execution
        .dependencies
        .iter()
        .filter(|edge| edge.kind == kind)
        .map(|edge| {
            (
                owner(profile, root, edge.from),
                owner(profile, root, edge.to),
            )
        })
        .collect()
}

fn segments_of(profile: &Profile, root: &Root, name: &str) -> usize {
    root.execution
        .segments
        .iter()
        .filter(|segment| owner(profile, root, segment.id) == name)
        .count()
}

#[spanscope::trace(name = "leaf")]
fn leaf() {
    std::hint::black_box(1);
}

#[spanscope::trace(name = "middle")]
fn middle() {
    leaf();
}

#[spanscope::trace(root, name = "sequential_root")]
fn sequential_root() {
    middle();
    leaf();
}

#[test]
fn synchronous_calls_divide_the_caller_and_are_complete() {
    sequential_root();
    let profile = export();
    let root = only_root(&profile, "sequential_root");
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    // The root before, between, and after its two calls; `middle` around one.
    assert_eq!(segments_of(&profile, root, "sequential_root"), 3);
    assert_eq!(segments_of(&profile, root, "middle"), 2);
    assert_eq!(segments_of(&profile, root, "leaf"), 2);
    // One thread without gaps: segments add up to the whole root.
    let active = root
        .execution
        .segments
        .iter()
        .map(|segment| segment.t_end_ns - segment.t_start_ns)
        .sum::<u64>();
    // Equal, except that a coarse clock is nudged to keep its events apart.
    assert!(root.duration_ns - active < 100);
    let sequential = edges(&profile, root, DependencyKind::Sequential);
    assert_eq!(sequential.len(), root.execution.dependencies.len());
    for edge in [
        ("sequential_root", "middle"),
        ("middle", "leaf"),
        ("leaf", "middle"),
        ("middle", "sequential_root"),
        ("sequential_root", "sequential_root"),
    ] {
        assert!(sequential.contains(&edge), "{edge:?} in {sequential:?}");
    }
    let parents = root
        .execution
        .invocations
        .iter()
        .filter(|invocation| invocation.parent.is_none())
        .count();
    assert_eq!(parents, 1, "only the root has no parent");
}

#[spanscope::trace(name = "worker")]
fn worker() {
    std::thread::sleep(std::time::Duration::from_millis(1));
}

#[spanscope::trace(root, name = "joined_root")]
fn joined_root() {
    let parent = spanscope::context::propagate();
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let _attached = parent.attach();
                worker();
                leaf();
            });
        }
    });
    parent.join_point();
    middle();
}

#[test]
fn spawn_and_join_on_real_threads_are_complete() {
    joined_root();
    let profile = export();
    let root = only_root(&profile, "joined_root");
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    assert_eq!(
        edges(&profile, root, DependencyKind::Spawn),
        vec![("joined_root", "worker"); 2]
    );
    assert_eq!(
        edges(&profile, root, DependencyKind::Join),
        vec![("leaf", "joined_root"); 2]
    );
    // Both joins lead to the segment that starts at the join point.
    let joins = root
        .execution
        .dependencies
        .iter()
        .filter(|edge| edge.kind == DependencyKind::Join)
        .map(|edge| edge.to)
        .collect::<Vec<_>>();
    assert_eq!(joins[0], joins[1]);
    let sequential = edges(&profile, root, DependencyKind::Sequential);
    assert!(sequential.contains(&("worker", "leaf")));
    let threads = root
        .execution
        .segments
        .iter()
        .map(|segment| segment.thread)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(threads.len(), 3);
}

#[spanscope::trace(root, name = "undeclared_join_root")]
fn undeclared_join_root() {
    let parent = spanscope::context::propagate();
    std::thread::spawn(move || {
        let _attached = parent.attach();
        worker();
    })
    .join()
    .unwrap();
}

#[test]
fn an_undeclared_join_is_not_inferred() {
    undeclared_join_root();
    let profile = export();
    let root = only_root(&profile, "undeclared_join_root");
    assert_eq!(root.execution.status, EvidenceStatus::Partial);
    assert_eq!(edges(&profile, root, DependencyKind::Spawn).len(), 1);
    assert!(edges(&profile, root, DependencyKind::Join).is_empty());
}

#[spanscope::trace(root, name = "early_join_root")]
fn early_join_root() {
    let parent = spanscope::context::propagate();
    let gate = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _attached = parent.attach();
            gate.wait();
            gate.wait();
            worker();
        });
        gate.wait();
        parent.join_point();
        gate.wait();
    });
}

#[test]
fn a_join_before_the_work_ended_does_not_count() {
    early_join_root();
    let profile = export();
    let root = only_root(&profile, "early_join_root");
    assert_eq!(root.execution.status, EvidenceStatus::Partial);
    assert!(edges(&profile, root, DependencyKind::Join).is_empty());
}

#[spanscope::trace(root, name = "inline_root")]
fn inline_root() {
    let parent = spanscope::context::propagate();
    {
        let _attached = parent.attach();
        worker();
    }
    parent.join_point();
}

#[test]
fn work_attached_on_the_same_thread_is_not_charged_to_the_caller() {
    inline_root();
    let profile = export();
    let root = only_root(&profile, "inline_root");
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    assert_eq!(edges(&profile, root, DependencyKind::Spawn).len(), 1);
    assert_eq!(edges(&profile, root, DependencyKind::Join).len(), 1);
    let own = root
        .execution
        .segments
        .iter()
        .filter(|segment| owner(&profile, root, segment.id) == "inline_root")
        .map(|segment| segment.t_end_ns - segment.t_start_ns)
        .sum::<u64>();
    assert!(own + 1_000_000 <= root.duration_ns);
}

struct YieldOnce(bool);
impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

fn poll<F: Future + Unpin>(future: &mut F) -> Poll<F::Output> {
    Pin::new(future).poll(&mut Context::from_waker(Waker::noop()))
}

#[spanscope::trace(name = "async_step")]
async fn async_step() {
    YieldOnce(false).await;
    leaf();
}

#[spanscope::trace(root, name = "suspended_root")]
async fn suspended_root() {
    async_step().await;
}

#[test]
fn suspension_divides_a_future_that_migrates() {
    let mut future = Box::pin(suspended_root());
    assert!(poll(&mut future).is_pending());
    std::thread::sleep(std::time::Duration::from_millis(5));
    std::thread::spawn(move || assert!(poll(&mut future).is_ready()))
        .join()
        .unwrap();
    let profile = export();
    let root = only_root(&profile, "suspended_root");
    assert_eq!(root.execution.status, EvidenceStatus::Complete);
    // Two polls, each around one poll of the child; the child's second poll
    // is divided by `leaf`.
    assert_eq!(segments_of(&profile, root, "suspended_root"), 4);
    assert_eq!(segments_of(&profile, root, "async_step"), 3);
    let active = root
        .execution
        .segments
        .iter()
        .map(|segment| segment.t_end_ns - segment.t_start_ns)
        .sum::<u64>();
    assert!(
        active + 5_000_000 <= root.duration_ns,
        "suspension is not active"
    );
}

#[spanscope::trace(root, name = "wrapped_root")]
fn wrapped_root(drop_early: bool) {
    let parent = spanscope::context::propagate();
    let mut future = Box::pin(parent.wrap(async_step()));
    std::thread::spawn(move || {
        assert!(poll(&mut future).is_pending());
        if !drop_early {
            assert!(poll(&mut future).is_ready());
        }
    })
    .join()
    .unwrap();
    parent.join_point();
}

#[test]
fn wrapped_futures_spawn_and_join_even_when_dropped_early() {
    wrapped_root(false);
    wrapped_root(true);
    let profile = export();
    for root in &profile.roots {
        if profile.spans[root.span as usize].name != "wrapped_root" {
            continue;
        }
        assert_eq!(root.execution.status, EvidenceStatus::Complete);
        assert_eq!(
            edges(&profile, root, DependencyKind::Spawn),
            [("wrapped_root", "async_step")]
        );
        assert_eq!(
            edges(&profile, root, DependencyKind::Join),
            [("async_step", "wrapped_root")]
        );
    }
}

#[spanscope::trace(root, name = "large_root")]
fn large_root() {
    for _ in 0..4_200 {
        leaf();
    }
}

#[test]
fn truncated_roots_do_not_claim_segments() {
    large_root();
    let profile = export();
    let root = only_root(&profile, "large_root");
    assert_eq!(root.execution.status, EvidenceStatus::Truncated);
    assert!(root.execution.segments.is_empty());
    assert!(root.execution.dependencies.is_empty());
}

#[test]
fn guards_dropped_out_of_order_leave_partial_evidence() {
    #[spanscope::trace(root, name = "unordered_root")]
    fn unordered_root() {
        let outer = spanscope::span!("outer_guard");
        let inner = spanscope::span!("inner_guard");
        drop(outer);
        leaf();
        drop(inner);
    }
    unordered_root();
    let profile = export();
    let root = only_root(&profile, "unordered_root");
    assert_eq!(root.execution.status, EvidenceStatus::Partial);
}
