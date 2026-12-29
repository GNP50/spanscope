#[spanscope::trace(root)]
fn run() {
    for size in [250, 500, 1000, 2000, 4000] {
        for _ in 0..3 {
            unique(&(0..size).collect::<Vec<u32>>());
        }
    }
}

#[spanscope::trace(size = items.len())]
fn unique(items: &[u32]) -> Vec<u32> {
    let mut seen = Vec::new();
    for item in items {
        if !seen.contains(item) {
            seen.push(*item);
        }
    }
    seen
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    run();
}
