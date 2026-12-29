import spanscope


@spanscope.trace(root=True)
def run(lines):
    with spanscope.span("parse"):
        numbers = [int(line) for line in lines]
    spanscope.metric("lines", len(lines))
    return add_up(numbers)


@spanscope.trace
def add_up(numbers):
    return sum(numbers)


print(run(["10", "20", "12"]))
