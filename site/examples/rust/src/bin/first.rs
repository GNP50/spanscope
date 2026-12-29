#[spanscope::trace(root)]
fn run(lines: &[&str]) -> u32 {
    let numbers = {
        let _span = spanscope::span!("parse");
        lines.iter().map(|line| line.parse().unwrap()).collect::<Vec<u32>>()
    };
    spanscope::metric!("lines", lines.len() as f64);
    add_up(&numbers)
}

#[spanscope::trace]
fn add_up(numbers: &[u32]) -> u32 {
    numbers.iter().sum()
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    println!("{}", run(&["10", "20", "12"]));
}
