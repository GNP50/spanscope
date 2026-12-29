"""The scenarios of `conformance/scenarios/`, written the usual way for Python."""

import asyncio
import sys

import spanscope
from spanscope._clock import advance


class Nested:
    @staticmethod
    @spanscope.trace(root=True, name="run")
    def run():
        advance(100)
        for _ in range(3):
            Nested.parse()
        with spanscope.span("report"):
            advance(400)
        advance(7)

    @staticmethod
    @spanscope.trace(name="parse", tags=["text", "cpu"])
    def parse():
        advance(200)
        Nested.token()
        Nested.token()

    @staticmethod
    @spanscope.trace(name="token")
    def token():
        advance(50)


def nested():
    Nested.run()


def recursion():
    @spanscope.trace(root=True, name="run")
    def run():
        visit(40)
        visit(2)

    @spanscope.trace(name="visit")
    def visit(depth):
        advance(10)
        if depth > 1:
            visit(depth - 1)
        advance(1)

    run()


def errors():
    @spanscope.trace(root=True, name="run")
    def run(caught):
        advance(10)
        try:
            outer()
        except RuntimeError:
            if not caught:
                raise
        advance(10)

    @spanscope.trace(name="outer")
    def outer():
        advance(20)
        inner()
        advance(1_000)

    @spanscope.trace(name="inner")
    def inner():
        advance(30)
        raise RuntimeError("expected")

    run(True)
    try:
        run(False)
    except RuntimeError:
        pass


def metrics():
    @spanscope.trace(root=True, name="run")
    def run(number):
        spanscope.metric("rows", 10 * number)
        spanscope.metric("ratio", 0.5)
        spanscope.metric("invalid", float("nan"))
        spanscope.attribute("source", "csv")
        spanscope.attribute("città", "Milano")
        inside()
        spanscope.outcome("empty" if number == 0 else "ok")
        advance(10)

    @spanscope.trace(name="inside")
    def inside():
        advance(10)
        spanscope.metric("ratio", 0.75)
        spanscope.attribute("long", "x" * 5_000)

    for number in range(3):
        run(number)


def growth():
    @spanscope.trace(root=True, name="run")
    def run():
        for size in (8, 16, 32, 64, 128, 256):
            for _ in range(3):
                search(size)

    @spanscope.trace(name="search", size=lambda size: size)
    def search(size):
        advance(100 * size * size)

    run()


def repeated():
    @spanscope.trace(root=True, name="run")
    def run():
        for call in range(30):
            eta(1.5, call % 3)

    @spanscope.trace(name="eta", memo_probe=spanscope.probe(result=True))
    def eta(length, rate):
        advance(1_000)
        return length * rate

    run()


def inconsistent():
    @spanscope.trace(root=True, name="run")
    def run():
        for call in range(20):
            next_id("order", call)

    @spanscope.trace(
        name="next_id",
        memo_probe=spanscope.probe(key=lambda kind, counter: kind, result=True),
    )
    def next_id(kind, counter):
        advance(1_000)
        return f"{kind}-{counter}"

    run()


def _numbers(start):
    return [float(start * 10 + at) for at in range(8)]


def parallel():
    @spanscope.trace(root=True, name="run")
    def run(order):
        advance(10)
        combine(stock(order), rates(order))
        advance(10)

    @spanscope.trace(name="stock", flow=True)
    def stock(order):
        advance(4_000)
        return [value + 1.0 for value in order]

    @spanscope.trace(name="rates", flow=True)
    def rates(order):
        advance(3_000)
        return [value * 2.0 for value in order]

    @spanscope.trace(name="combine", flow=True)
    def combine(stock, rates):
        advance(1_000)
        return [a * b for a, b in zip(stock, rates)]

    for number in range(1, 13):
        run(_numbers(number))


def conflict():
    @spanscope.trace(root=True, name="run")
    def run(totals):
        add(totals)
        scale(totals)

    changes = spanscope.flow(reads=["totals"], writes=["totals"])

    @spanscope.trace(name="add", flow=changes)
    def add(totals):
        advance(2_000)
        totals[:] = [total + 1.0 for total in totals]

    @spanscope.trace(name="scale", flow=changes)
    def scale(totals):
        advance(2_000)
        totals[:] = [total * 3.0 for total in totals]

    for number in range(1, 13):
        run(_numbers(number))


def threads():
    @spanscope.trace(root=True, name="run")
    def run():
        advance(100)
        for _ in range(2):
            worker = spanscope.Thread(target=load, name="worker")
            worker.start()
            worker.join()
            advance(50)

    @spanscope.trace(name="load")
    def load():
        advance(300)

    run()


def async_interleaved():
    @spanscope.trace(root=True, name="run")
    async def run():
        advance(10)
        await spanscope.gather(load(1), load(2))
        advance(10)

    @spanscope.trace(name="load")
    async def load(steps):
        advance(100)
        for _ in range(steps):
            await asyncio.sleep(0)
            parse()

    @spanscope.trace(name="parse")
    def parse():
        advance(40)

    asyncio.run(run())


def cancelled():
    @spanscope.trace(root=True, name="run")
    async def run():
        advance(10)
        context = spanscope.propagate()
        work = context.wrap(wait())
        # What a loop does: a step until it waits, and later the cancellation.
        work.send(None)
        advance(500)
        work.close()
        context.join_point()
        advance(10)

    @spanscope.trace(name="wait")
    async def wait():
        advance(100)
        while True:
            await asyncio.sleep(0)

    asyncio.run(run())


def objects():
    @spanscope.tracked(id="id")
    class Cart:
        def __init__(self, id):
            self.id = id
            self.items = [id, 20, 30]
            self.total = 0

    @spanscope.trace(root=True, name="run")
    def run(carts):
        for cart in carts:
            audit(cart)
            reprice(cart)
            reprice(cart)
            audit(cart)

    @spanscope.trace(name="reprice", track=["cart"])
    def reprice(cart):
        advance(200)
        cart.total = sum(cart.items)

    @spanscope.trace(name="audit", track=["cart"])
    def audit(cart):
        advance(100)
        return cart.total > 0

    for _ in range(2):
        run([Cart(7), Cart(8)])


def memo():
    @spanscope.trace(root=True, name="run")
    def run():
        return sum(map(square, (1, 1, 2, 3, 3, 2, 1)))

    @spanscope.trace(name="square")
    @spanscope.memo(name="square", max_entries=2)
    def square(value):
        advance(1_000)
        return value * value

    print(run())


def sampling():
    @spanscope.trace(root=True, name="run")
    def run():
        advance(10)
        inside()

    @spanscope.trace(name="inside")
    def inside():
        advance(10)

    for _ in range(40):
        run()


def disabled():
    @spanscope.trace(root=True, name="run", size=len, memo_probe=spanscope.probe(result=True))
    def run(values):
        spanscope.metric("values", len(values))
        return sum(map(square, values))

    @spanscope.trace(name="square", flow=True)
    @spanscope.memo
    def square(value):
        return value * value

    print(run(list(range(1, 11))))


def main():
    spanscope.init(program="conformance", subtract_overhead=False, auto_flush=False)
    globals()[sys.argv[1]]()
    try:
        spanscope.flush()
    except spanscope.Unavailable:
        pass


if __name__ == "__main__":
    main()
