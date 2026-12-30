//! The program behind the live report: a shop that handles orders.
use std::{thread, time::Duration};

#[derive(spanscope::Tracked)]
struct Cart {
    #[tracked(id)]
    number: u64,
    prices: Vec<f64>,
    total: f64,
}

#[spanscope::trace(root, name = "handle_order")]
fn handle_order(number: u64) {
    let items = 500 << (number % 6);
    spanscope::metric!("items", items as f64);
    spanscope::attribute!("country", ["IT", "FR", "DE"][number as usize % 3]);
    let codes = (0..items).collect::<Vec<u32>>();
    let codes = unique(&codes);
    let mut cart = Cart {
        number: number % 4,
        prices: codes.iter().take(8).map(|code| f64::from(*code) + number as f64).collect(),
        total: 0.0,
    };
    add_up(&mut cart);
    shipping_cost(["IT", "FR", "DE"][number as usize % 3]);
    let stock = reserve_stock(&cart.prices);
    let taxes = compute_taxes(&cart.prices);
    write_invoice(&stock, &taxes);
    spanscope::outcome!(if number % 10 == 9 { "refused" } else { "paid" });
}

#[spanscope::trace(name = "unique", size = codes.len())]
fn unique(codes: &[u32]) -> Vec<u32> {
    let mut seen = Vec::new();
    for code in codes {
        if !seen.contains(code) {
            seen.push(*code);
        }
    }
    seen
}

#[spanscope::trace(name = "add_up", track(cart))]
fn add_up(cart: &mut Cart) {
    cart.total = cart.prices.iter().sum();
}

#[spanscope::trace(name = "shipping_cost", memo_probe(result))]
fn shipping_cost(country: &str) -> usize {
    thread::sleep(Duration::from_millis(1));
    country.len()
}

#[spanscope::trace(name = "reserve_stock", flow)]
fn reserve_stock(prices: &[f64]) -> Vec<f64> {
    thread::sleep(Duration::from_millis(4));
    prices.iter().map(|price| price + 1.0).collect()
}

#[spanscope::trace(name = "compute_taxes", flow)]
fn compute_taxes(prices: &[f64]) -> Vec<f64> {
    thread::sleep(Duration::from_millis(3));
    prices.iter().map(|price| price * 0.2).collect()
}

#[spanscope::trace(name = "write_invoice", flow)]
fn write_invoice(stock: &[f64], taxes: &[f64]) -> f64 {
    thread::sleep(Duration::from_millis(1));
    stock.iter().chain(taxes).sum()
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    (0..60).for_each(handle_order);
}
