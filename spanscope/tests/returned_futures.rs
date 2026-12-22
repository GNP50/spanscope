//! Functions that return a future are measured over its polls, and blocking on
//! traced async work inside a synchronous span keeps self times consistent.
#![cfg(feature = "enabled")]

use spanscope::collection::{snapshot, ChainSnapshot, Snapshot};
use std::future::Future;
use std::pin::{pin, Pin};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

const WORK: Duration = Duration::from_millis(20);

fn spin(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        std::hint::spin_loop();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
}

#[async_trait::async_trait]
trait Service {
    async fn call(&self, input: &str) -> Result<usize, String>;
}

struct Worker;

#[async_trait::async_trait]
impl Service for Worker {
    #[spanscope::trace(name = "returned.async_trait")]
    async fn call(&self, input: &str) -> Result<usize, String> {
        spin(WORK);
        leaf();
        if input.is_empty() {
            return Err("empty".to_owned());
        }
        Ok(input.len())
    }
}

#[spanscope::trace(name = "returned.leaf")]
fn leaf() {}

#[spanscope::trace(name = "returned.opaque")]
fn opaque(value: &u32) -> impl Future<Output = u32> + Send + '_ {
    async move {
        spin(WORK);
        *value
    }
}

#[spanscope::trace(name = "returned.boxed")]
fn boxed(early: bool) -> Pin<Box<dyn Future<Output = u8> + Send>> {
    if early {
        return Box::pin(async {
            spin(WORK);
            1
        });
    }
    match early {
        true => Box::pin(std::future::ready(0)),
        false => Box::pin(async {
            spin(WORK);
            2
        }),
    }
}

#[spanscope::trace(root, name = "returned.caller")]
async fn caller() {
    assert_eq!(Worker.call("abc").await, Ok(3));
    assert_eq!(opaque(&7).await, 7);
    assert_eq!(boxed(true).await, 1);
    assert_eq!(boxed(false).await, 2);
}

#[spanscope::trace(name = "blocking.leaf")]
fn blocking_leaf() {
    spin(WORK * 2);
}

#[spanscope::trace(name = "blocking.middle")]
async fn middle() {
    blocking_leaf();
}

#[spanscope::trace(root, name = "blocking.root")]
fn sync_root() {
    spin(WORK);
    block_on(middle());
}

#[spanscope::trace(name = "nested.sync")]
fn nested_sync() {
    block_on(middle());
}

#[spanscope::trace(root, name = "nested.root")]
async fn async_root() {
    spin(WORK);
    nested_sync();
}

fn chain<'a>(snapshot: &'a Snapshot, names: &[&str]) -> &'a ChainSnapshot {
    snapshot
        .chains
        .iter()
        .find(|chain| {
            chain
                .path
                .iter()
                .map(|span| snapshot.spans[*span as usize].name)
                .eq(names.iter().copied())
        })
        .unwrap_or_else(|| panic!("missing chain {names:?}"))
}

/// The self times below `root` add up to the root's own total.
fn assert_consistent(snapshot: &Snapshot, root: &str) {
    let total = chain(snapshot, &[root]).total_ns;
    let sum: u64 = snapshot
        .chains
        .iter()
        .filter(|chain| snapshot.spans[chain.path[0] as usize].name == root)
        .map(|chain| chain.self_ns)
        .sum();
    // Starting and recording a span falls between two clock reads.
    let difference = total.abs_diff(sum);
    assert!(
        difference < WORK.as_nanos() as u64 / 4,
        "{root}: total {total}, self times {sum}"
    );
}

#[test]
fn returned_futures_and_blocking_calls_attribute_time_to_the_right_span() {
    let work = WORK.as_nanos() as u64;
    block_on(caller());
    sync_root();
    block_on(async_root());
    let snapshot = snapshot();

    for (name, calls) in [
        ("returned.async_trait", 1),
        ("returned.opaque", 1),
        ("returned.boxed", 2),
    ] {
        let chain = chain(&snapshot, &["returned.caller", name]);
        assert_eq!(chain.count, calls, "{name}");
        assert!(chain.self_ns >= work * calls, "{name}: {}", chain.self_ns);
    }
    chain(
        &snapshot,
        &["returned.caller", "returned.async_trait", "returned.leaf"],
    );
    assert_consistent(&snapshot, "returned.caller");

    assert!(chain(&snapshot, &["blocking.root"]).self_ns >= work);
    let path = ["blocking.root", "blocking.middle", "blocking.leaf"];
    assert!(chain(&snapshot, &path[..2]).self_ns < work);
    assert!(chain(&snapshot, &path).self_ns >= work * 2);
    assert_consistent(&snapshot, "blocking.root");

    assert!(chain(&snapshot, &["nested.root"]).self_ns >= work);
    assert!(chain(&snapshot, &["nested.root", "nested.sync"]).self_ns < work);
    assert_consistent(&snapshot, "nested.root");
}
