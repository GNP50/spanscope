//! A daily report whose middle steps do not use each other's results.
//!
//! Every step declares its data with `#[trace(flow)]`, except one, so the report's
//! Parallelism view shows a candidate group, conflicts, and an unknown pair.
//!
//! It also generates `viewer/fixtures/parallel.json`. Run with `cargo run --release -p spanscope --features dataflow,object-tracking \
//! --example independent_branches -- --spanscope-output profile.json`.

use spanscope::{trace, InstanceId, Tracked};

/// Prices of one day, in cents, by product.
fn day(seed: u64, products: u64) -> Vec<u64> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..products)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            100 + state % 9_900
        })
        .collect()
}

#[derive(Tracked)]
struct Ledger {
    #[tracked(id)]
    id: InstanceId,
    entries: u64,
    balance: u64,
}

#[trace(name = "store::load", flow)]
fn load(date: u64) -> Vec<u64> {
    day(date, 400)
}

/// Quadratic on purpose: how much each price deviates from every other.
#[trace(name = "store::spread", flow)]
fn spread(prices: &[u64]) -> Vec<u64> {
    let distance = |price: &u64| prices.iter().map(|other| price.abs_diff(*other)).sum();
    prices.iter().map(distance).collect()
}

#[trace(name = "store::trend", flow)]
fn trend(prices: &[u64]) -> Vec<u64> {
    let window = |start: usize| {
        prices[start..].iter().scan(0, |total, price| {
            *total = (*total * 7 + price) / 8;
            Some(*total)
        })
    };
    (0..prices.len())
        .filter_map(|start| window(start).last())
        .collect()
}

#[trace(name = "store::ranking", flow)]
fn ranking(prices: &[u64]) -> Vec<u64> {
    let rank = |price: &u64| prices.iter().filter(|other| *other < price).count() as u64;
    prices.iter().map(rank).collect()
}

#[trace(name = "store::summary", flow)]
fn summary(spread: &[u64], trend: &[u64], ranking: &[u64]) -> Vec<u64> {
    let rows = spread.iter().zip(trend).zip(ranking);
    rows.map(|((spread, trend), rank)| spread / 100 + trend * (rank + 1))
        .collect()
}

#[trace(name = "ledger::record_sales", flow)]
fn record_sales(ledger: &mut Ledger, prices: &[u64]) {
    ledger.entries += 1;
    ledger.balance += prices.iter().sum::<u64>();
}

#[trace(name = "ledger::apply_fees", flow)]
fn apply_fees(ledger: &mut Ledger) {
    ledger.balance -= ledger.balance / 50;
}

/// Says nothing about its data, so nothing can be said about it.
#[trace(name = "store::archive")]
fn archive(rows: &[u64]) -> u64 {
    rows.iter().fold(7, |hash, row| (hash ^ row).rotate_left(5))
}

#[trace(root, name = "store::daily_report")]
fn daily_report(date: u64, ledger: &mut Ledger) -> u64 {
    let prices = load(date);
    let spread = spread(&prices);
    let trend = trend(&prices);
    let ranking = ranking(&prices);
    record_sales(ledger, &prices);
    apply_fees(ledger);
    archive(&summary(&spread, &trend, &ranking))
}

/// The same work, with the three branches on threads and a declared join.
#[trace(root, name = "store::daily_report_on_threads")]
fn daily_report_on_threads(date: u64) -> u64 {
    let prices = load(date);
    let parent = spanscope::context::propagate();
    let (spread, trend, ranking) = std::thread::scope(|scope| {
        let trend = scope.spawn(|| {
            let _attached = parent.attach();
            trend(&prices)
        });
        let ranking = scope.spawn(|| {
            let _attached = parent.attach();
            ranking(&prices)
        });
        let spread = spread(&prices);
        (spread, trend.join().unwrap(), ranking.join().unwrap())
    });
    parent.join_point();
    summary(&spread, &trend, &ranking).iter().sum()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    spanscope::config::init_from_args(std::env::args())?;
    let mut ledger = Ledger {
        id: InstanceId::new(),
        entries: 0,
        balance: 0,
    };
    for date in 1..=12 {
        std::hint::black_box(daily_report(date, &mut ledger));
    }
    for date in 13..=14 {
        std::hint::black_box(daily_report_on_threads(date));
    }
    let path = spanscope::export::flush()?;
    println!("profile written to {}", path.display());
    Ok(())
}
