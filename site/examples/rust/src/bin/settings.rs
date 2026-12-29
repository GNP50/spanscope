use spanscope::config::ConfigBuilder;

#[spanscope::trace(root)]
fn run() {}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    ConfigBuilder::new()
        .output("checkout.json")
        .sample_rate(0.5) // half of the runs
        .version("1.4.0")
        .auto_flush(false)
        .init()?;
    for _ in 0..10 {
        run();
    }
    spanscope::export::flush()?; // reports errors
    Ok(())
}
