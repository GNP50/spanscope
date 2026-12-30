#[derive(spanscope::Tracked)]
struct Cart {
    #[tracked(id)]
    number: u64,
    prices: Vec<u32>,
    total: u32,
}

#[spanscope::trace(root)]
fn run(cart: &mut Cart) {
    add_up(cart);
    add_up(cart); // changes nothing
    check(cart);
}

#[spanscope::trace(track(cart))]
fn add_up(cart: &mut Cart) {
    cart.total = cart.prices.iter().sum();
}

#[spanscope::trace(track(cart))]
fn check(cart: &Cart) {
    assert!(cart.total > 0);
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    run(&mut Cart { number: 7, prices: vec![10, 20], total: 0 });
}
