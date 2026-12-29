use std::{thread, time::Duration};

#[spanscope::trace(root)]
fn run() {
    for order in 0..60 {
        shipping_cost(["IT", "FR", "DE"][order % 3], 2);
    }
}

#[spanscope::trace]
#[spanscope::memo(max_entries = 1000)]
fn shipping_cost(country: &str, kilograms: u32) -> u32 {
    thread::sleep(Duration::from_millis(1)); // a slow lookup
    country.len() as u32 * kilograms
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    run();
}
