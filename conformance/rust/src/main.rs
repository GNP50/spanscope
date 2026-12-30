//! The reference of every scenario in `conformance/scenarios/`.
//!
//! `scripts/check_conformance.py` builds this with `--cfg spanscope_fake_clock`, where
//! time passes only in `advance`. The packages of other languages contain the same
//! programs, written in the usual way of their language.

use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::{pin, Pin};
use std::task::{Context, Poll, Waker};

#[cfg(all(feature = "record", not(spanscope_fake_clock)))]
compile_error!("build with RUSTFLAGS='--cfg spanscope_fake_clock'");

fn advance(nanoseconds: u64) {
    #[cfg(feature = "record")]
    spanscope::clock::advance(nanoseconds);
    let _ = nanoseconds;
}

mod nested {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        advance(100);
        for _ in 0..3 {
            parse();
        }
        {
            let _span = spanscope::span!("report");
            advance(400);
        }
        advance(7);
    }

    #[spanscope::trace(name = "parse", tags("text", "cpu"))]
    fn parse() {
        advance(200);
        token();
        token();
    }

    #[spanscope::trace(name = "token")]
    fn token() {
        advance(50);
    }
}

mod recursion {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        visit(40);
        visit(2);
    }

    #[spanscope::trace(name = "visit")]
    fn visit(depth: u32) {
        advance(10);
        if depth > 1 {
            visit(depth - 1);
        }
        advance(1);
    }
}

mod errors {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run(caught: bool) {
        advance(10);
        if caught {
            let _ = std::panic::catch_unwind(outer);
        } else {
            outer();
        }
        advance(10);
    }

    #[spanscope::trace(name = "outer")]
    fn outer() {
        advance(20);
        inner();
        advance(1_000);
    }

    #[spanscope::trace(name = "inner")]
    fn inner() {
        advance(30);
        panic!("expected");
    }
}

mod metrics {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run(round: u32) {
        spanscope::metric!("rows", 10 * round);
        spanscope::metric!("ratio", 0.5);
        spanscope::metric!("invalid", f64::NAN);
        spanscope::attribute!("source", "csv");
        spanscope::attribute!("città", "Milano");
        inside();
        spanscope::outcome!(if round == 0 { "empty" } else { "ok" });
        advance(10);
    }

    #[spanscope::trace(name = "inside")]
    fn inside() {
        advance(10);
        // The last value counts, wherever it is set.
        spanscope::metric!("ratio", 0.75);
        spanscope::attribute!("long", "x".repeat(5_000));
    }
}

mod growth {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        for size in [8, 16, 32, 64, 128, 256] {
            for _ in 0..3 {
                search(size);
            }
        }
    }

    #[spanscope::trace(name = "search", size = size)]
    fn search(size: u64) {
        advance(100 * size * size);
    }
}

mod repeated {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        for call in 0..30 {
            eta(1.5, call % 3);
        }
    }

    #[spanscope::trace(name = "eta", memo_probe(result))]
    fn eta(length: f64, rate: i64) -> f64 {
        advance(1_000);
        length * rate as f64
    }
}

mod inconsistent {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        for call in 0..20 {
            next_id("order", call);
        }
    }

    #[spanscope::trace(name = "next_id", memo_probe(key = (kind), result))]
    fn next_id(kind: &str, counter: i64) -> String {
        advance(1_000);
        format!("{kind}-{counter}")
    }
}

mod parallel {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run(order: Vec<f64>) {
        advance(10);
        let stock = stock(&order);
        let rates = rates(&order);
        combine(&stock, &rates);
        advance(10);
    }

    #[spanscope::trace(name = "stock", flow)]
    fn stock(order: &[f64]) -> Vec<f64> {
        advance(4_000);
        order.iter().map(|value| value + 1.0).collect()
    }

    #[spanscope::trace(name = "rates", flow)]
    fn rates(order: &[f64]) -> Vec<f64> {
        advance(3_000);
        order.iter().map(|value| value * 2.0).collect()
    }

    #[spanscope::trace(name = "combine", flow)]
    fn combine(stock: &[f64], rates: &[f64]) -> Vec<f64> {
        advance(1_000);
        stock.iter().zip(rates).map(|(a, b)| a * b).collect()
    }
}

mod conflict {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run(mut totals: Vec<f64>) {
        add(&mut totals);
        scale(&mut totals);
    }

    #[spanscope::trace(name = "add", flow)]
    fn add(totals: &mut Vec<f64>) {
        advance(2_000);
        totals.iter_mut().for_each(|total| *total += 1.0);
    }

    #[spanscope::trace(name = "scale", flow)]
    fn scale(totals: &mut Vec<f64>) {
        advance(2_000);
        totals.iter_mut().for_each(|total| *total *= 3.0);
    }
}

mod threads {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        advance(100);
        for _ in 0..2 {
            let context = spanscope::context::propagate();
            std::thread::scope(|scope| {
                let worker = std::thread::Builder::new().name("worker".into());
                let handle = context.clone();
                worker
                    .spawn_scoped(scope, move || {
                        let _attached = handle.attach();
                        load();
                    })
                    .unwrap();
            });
            context.join_point();
            advance(50);
        }
    }

    #[spanscope::trace(name = "load")]
    fn load() {
        advance(300);
    }
}

/// Gives way once, like `asyncio.sleep(0)`.
#[derive(Default)]
struct Yield(bool);

impl Future for Yield {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

type Work = Pin<Box<dyn Future<Output = ()>>>;

/// Polls the work in turns until all of it is done, then lets the caller go on. The
/// caller is asleep meanwhile, as if a scheduler did this.
struct InTurns<'a>(&'a std::cell::RefCell<Vec<Work>>);

impl Future for InTurns<'_> {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if self.0.borrow().is_empty() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// One thread that runs the root and what it has queued.
fn schedule(root: impl Future<Output = ()>, queue: &std::cell::RefCell<Vec<Work>>) {
    let mut root = pin!(root);
    let mut context = Context::from_waker(Waker::noop());
    while root.as_mut().poll(&mut context).is_pending() {
        while !queue.borrow().is_empty() {
            let turn = std::mem::take(&mut *queue.borrow_mut());
            let turn = turn.into_iter();
            let rest = turn.filter_map(|mut work| {
                let pending = work.as_mut().poll(&mut context).is_pending();
                pending.then_some(work)
            });
            let rest = rest.collect::<Vec<_>>();
            queue.borrow_mut().extend(rest);
        }
    }
}

mod async_interleaved {
    use super::{advance, InTurns, Work, Yield};
    use std::cell::RefCell;

    #[spanscope::trace(root, name = "run")]
    pub async fn run(queue: &RefCell<Vec<Work>>) {
        advance(10);
        let context = spanscope::context::propagate();
        for steps in [1, 2] {
            queue.borrow_mut().push(Box::pin(context.wrap(load(steps))));
        }
        InTurns(queue).await;
        context.join_point();
        advance(10);
    }

    #[spanscope::trace(name = "load")]
    async fn load(steps: u32) {
        advance(100);
        for _ in 0..steps {
            Yield::default().await;
            parse();
        }
    }

    #[spanscope::trace(name = "parse")]
    fn parse() {
        advance(40);
    }
}

mod cancelled {
    use super::{advance, Work, Yield};
    use std::task::{Context, Waker};

    #[spanscope::trace(root, name = "run")]
    pub async fn run() {
        advance(10);
        let context = spanscope::context::propagate();
        let mut work: Work = Box::pin(context.wrap(wait()));
        // Runs until it first waits, then nobody needs it any more.
        let mut waker = Context::from_waker(Waker::noop());
        assert!(work.as_mut().poll(&mut waker).is_pending());
        advance(500);
        drop(work);
        context.join_point();
        advance(10);
    }

    #[spanscope::trace(name = "wait")]
    async fn wait() {
        advance(100);
        loop {
            Yield::default().await;
        }
    }
}

mod objects {
    use super::advance;

    #[derive(spanscope::Tracked)]
    pub struct Cart {
        #[tracked(id)]
        pub id: u64,
        pub items: Vec<i64>,
        pub total: i64,
    }

    #[spanscope::trace(root, name = "run")]
    pub fn run(carts: &mut [Cart]) {
        for cart in carts {
            audit(cart);
            // The second time the total is right already.
            reprice(cart);
            reprice(cart);
            audit(cart);
        }
    }

    #[spanscope::trace(name = "reprice", track(cart))]
    fn reprice(cart: &mut Cart) {
        advance(200);
        cart.total = cart.items.iter().sum();
    }

    #[spanscope::trace(name = "audit", track(cart))]
    fn audit(cart: &Cart) -> bool {
        advance(100);
        cart.total > 0
    }
}

mod memo {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() -> i64 {
        [1, 1, 2, 3, 3, 2, 1].into_iter().map(square).sum()
    }

    #[spanscope::trace(name = "square")]
    #[spanscope::memo(name = "square", max_entries = 2)]
    fn square(value: i64) -> i64 {
        advance(1_000);
        value * value
    }
}

mod sampling {
    use super::advance;

    #[spanscope::trace(root, name = "run")]
    pub fn run() {
        advance(10);
        inside();
    }

    #[spanscope::trace(name = "inside")]
    fn inside() {
        advance(10);
    }
}

mod disabled {
    #[spanscope::trace(root, name = "run", size = values.len(), memo_probe(result))]
    pub fn run(values: Vec<i64>) -> i64 {
        spanscope::metric!("values", values.len() as f64);
        values.into_iter().map(square).sum()
    }

    #[spanscope::trace(name = "square", flow)]
    #[spanscope::memo]
    fn square(value: i64) -> i64 {
        value * value
    }
}

fn play(scenario: &str) {
    let numbers = |start: u32| (0..8).map(|at| f64::from(start * 10 + at)).collect();
    match scenario {
        "nested" => nested::run(),
        "recursion" => recursion::run(),
        "errors" => {
            std::panic::set_hook(Box::new(|_| {}));
            errors::run(true);
            let _ = catch_unwind(AssertUnwindSafe(|| errors::run(false)));
        }
        "metrics" => (0..3).for_each(metrics::run),
        "growth" => growth::run(),
        "repeated" => repeated::run(),
        "inconsistent" => inconsistent::run(),
        "parallel" => (1..13).for_each(|run| parallel::run(numbers(run))),
        "conflict" => (1..13).for_each(|run| conflict::run(numbers(run))),
        "threads" => threads::run(),
        "async_interleaved" => {
            let queue = Default::default();
            schedule(async_interleaved::run(&queue), &queue);
        }
        "cancelled" => schedule(cancelled::run(), &Default::default()),
        "objects" => {
            let cart = |id: u64| objects::Cart {
                id,
                items: vec![id as i64, 20, 30],
                total: 0,
            };
            for _ in 0..2 {
                objects::run(&mut [cart(7), cart(8)]);
            }
        }
        "memo" => println!("{}", memo::run()),
        "sampling" => (0..40).for_each(|_| sampling::run()),
        "disabled" => println!("{}", disabled::run((1..11).collect())),
        other => panic!("no such scenario: {other}"),
    }
}

fn main() {
    let scenario = std::env::args().nth(1).expect("the name of a scenario");
    #[cfg(feature = "record")]
    spanscope::config::ConfigBuilder::new()
        .program("conformance")
        .subtract_overhead(false)
        .auto_flush(false)
        .init()
        .unwrap();
    play(&scenario);
    #[cfg(feature = "record")]
    spanscope::export::flush().unwrap();
}
