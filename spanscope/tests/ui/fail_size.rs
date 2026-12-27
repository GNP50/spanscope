#[spanscope::trace(size = values.len())]
async fn load(values: Vec<u32>) -> usize {
    values.len()
}

#[spanscope::trace(size = 1, size = 2)]
fn twice() {}

fn main() {}
