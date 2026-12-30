use std::{thread, time::Duration};

#[spanscope::trace(root)]
fn run() {
    let context = spanscope::context::propagate();
    thread::scope(|scope| {
        for page in 0..3 {
            let context = context.clone();
            scope.spawn(move || {
                let _attached = context.attach();
                download(page);
            });
        }
    });
    context.join_point();
}

#[spanscope::trace]
fn download(page: u64) {
    thread::sleep(Duration::from_millis(5 + page));
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    run();
}
