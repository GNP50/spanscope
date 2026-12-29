use std::{thread, time::Duration};

#[spanscope::trace(root)]
fn run(order: Vec<f64>) {
    let stock = reserve_stock(&order);
    let taxes = compute_taxes(&order);
    write_invoice(&stock, &taxes);
}

// `flow` alone: every argument is read, the result is new.
#[spanscope::trace(flow)]
fn reserve_stock(order: &[f64]) -> Vec<f64> {
    thread::sleep(Duration::from_millis(4));
    order.iter().map(|price| price + 1.0).collect()
}

#[spanscope::trace(flow)]
fn compute_taxes(order: &[f64]) -> Vec<f64> {
    thread::sleep(Duration::from_millis(3));
    order.iter().map(|price| price * 0.2).collect()
}

#[spanscope::trace(flow)]
fn write_invoice(stock: &[f64], taxes: &[f64]) -> f64 {
    thread::sleep(Duration::from_millis(1));
    stock.iter().chain(taxes).sum()
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    for number in 1..=12 {
        run((0..8).map(|item| f64::from(number * 10 + item)).collect());
    }
}
