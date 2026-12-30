import spanscope

spanscope.init(
    output="checkout.json",
    sample_rate=0.5,  # half of the runs
    version="1.4.0",
    auto_flush=False,
)


@spanscope.trace(root=True)
def run(): ...


for _ in range(10):
    run()
spanscope.flush()  # reports errors
