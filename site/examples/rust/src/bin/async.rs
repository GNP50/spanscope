use futures::{executor::block_on, future::join};

#[spanscope::trace(root)]
async fn run() {
    let context = spanscope::context::propagate();
    join(context.wrap(download(1)), context.wrap(download(2))).await;
    context.join_point();
}

// Its active time leaves out the time it waits.
#[spanscope::trace]
async fn download(page: u32) -> u32 {
    std::future::ready(page).await
}

fn main() {
    spanscope::config::ConfigBuilder::new().init().unwrap();
    block_on(run());
}
