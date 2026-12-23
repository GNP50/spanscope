#[spanscope::trace(flow(input = (value)))]
fn unknown_list(value: u32) -> u32 {
    value
}

#[spanscope::trace(flow(in = (value), in = (value)))]
fn repeated_list(value: u32) -> u32 {
    value
}

#[spanscope::trace(flow(out = result))]
fn no_result(_value: u32) {}

#[spanscope::trace(flow(inout = (value + 1)))]
fn not_a_place(value: u32) -> u32 {
    value
}

#[spanscope::trace(flow)]
fn borrowed(values: &mut Vec<u32>) -> &mut u32 {
    &mut values[0]
}

#[spanscope::trace(flow)]
fn pattern((left, right): (u32, u32)) -> u32 {
    left + right
}

#[spanscope::trace(flow)]
fn boxed(value: u32) -> std::pin::Pin<Box<dyn std::future::Future<Output = u32>>> {
    Box::pin(async move { value })
}

fn main() {}
