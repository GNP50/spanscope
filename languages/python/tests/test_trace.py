import asyncio
import inspect

import pytest

import spanscope


@pytest.fixture
def enabled(monkeypatch):
    """For functions that are only decorated here and never called."""
    monkeypatch.setenv("SPANSCOPE_ENABLED", "1")


@pytest.mark.usefixtures("enabled")
def test_the_wrapper_looks_like_the_function():
    @spanscope.trace
    def add(a: int, b: int = 2) -> int:
        """Adds."""
        return a + b

    @spanscope.trace
    async def later(): ...

    @spanscope.trace
    def each():
        yield

    @spanscope.trace
    async def stream():
        yield

    assert str(inspect.signature(add)) == "(a: int, b: int = 2) -> int"
    assert add.__doc__ == "Adds."
    assert inspect.iscoroutinefunction(later)
    assert asyncio.iscoroutinefunction(later)
    assert inspect.isgeneratorfunction(each)
    assert inspect.isasyncgenfunction(stream)


@pytest.mark.usefixtures("enabled")
def test_mistakes_are_reported_when_the_function_is_defined():
    with pytest.raises(TypeError, match="trace_class"):
        spanscope.trace(type("Shop", (), {}))
    with pytest.raises(ValueError, match="'rows', which is no parameter of"):
        spanscope.trace(flow=spanscope.flow(reads=["rows"]))(lambda items: None)
    with pytest.raises(TypeError, match="takes a list"):
        spanscope.trace(track="cart")(lambda cart: None)
    with pytest.raises(TypeError, match="without stopping"):

        @spanscope.trace(memo_probe=True)
        async def load(): ...


def test_functions_methods_and_blocks(record):
    profile = record("""
        import spanscope

        @spanscope.trace_class
        class Shop:
            def open(self): return self.price
            @classmethod
            def make(cls): return cls()
            @staticmethod
            def tax(): return 1
            def _private(self): pass
            @property
            @spanscope.trace
            def price(self): return self.tax()

        @spanscope.trace(root=True)
        def run():
            shop = Shop.make()
            shop._private()
            with spanscope.span("open"):
                assert shop.open() == 1

        run()
    """)
    assert profile.tree == {
        "run": 1,
        "run > Shop.make": 1,
        "run > open": 1,
        "run > open > Shop.open": 1,
        "run > open > Shop.open > Shop.price": 1,
        "run > open > Shop.open > Shop.price > Shop.tax": 1,
    }
    assert profile.dropped == 0
    assert profile.data["meta"]["program"] == "program"
    assert profile.data["meta"]["runtime"]["language"] == "python"


def test_arguments_exceptions_and_results_pass_through(record):
    profile = record("""
        import spanscope

        @spanscope.trace(size=lambda *items, **named: len(items))
        def collect(*items, **named):
            return items, named

        @spanscope.trace
        def fail(): raise KeyError("lost")

        @spanscope.trace(root=True)
        def run():
            assert collect(1, 2, a=3) == ((1, 2), {"a": 3})
            try:
                fail()
            except KeyError as error:
                assert error.args == ("lost",)
            else:
                raise AssertionError

        run()
    """)
    assert profile.chain("run > fail")["cancelled"] == 1
    assert profile.chain("run")["cancelled"] == 0


def test_generators_are_measured_only_while_they_run(record):
    profile = record("""
        import time
        import spanscope

        @spanscope.trace
        def numbers():
            try:
                received = yield 1
                assert received == "sent"
                try:
                    yield 2
                except ValueError:
                    helper()
                    yield 3
                return 4
            finally:
                helper()

        @spanscope.trace
        def helper(): time.sleep(0.002)

        @spanscope.trace
        def outside(): time.sleep(0.05)

        @spanscope.trace(root=True)
        def run():
            generator = numbers()
            assert next(generator) == 1
            outside()
            assert generator.send("sent") == 2
            assert generator.throw(ValueError()) == 3
            try:
                next(generator)
            except StopIteration as stop:
                assert stop.value == 4
            for number in numbers():
                break

        run()
    """)
    assert profile.tree == {
        "run": 1,
        "run > numbers": 2,
        "run > numbers > helper": 3,
        "run > outside": 1,
    }
    numbers = profile.chain("run > numbers")
    assert numbers["cancelled"] == 0
    assert numbers["active_ns"] < 40_000_000 < numbers["total_ns"]
    assert profile.dropped == 0


def test_coroutines_and_blocks_that_wait(record):
    profile = record("""
        import asyncio
        import spanscope

        @spanscope.trace
        async def load(name):
            with spanscope.span("fetch"):
                await asyncio.sleep(0.02)
                parse()
            return name

        @spanscope.trace
        async def rows():
            for row in range(3):
                await asyncio.sleep(0)
                yield row

        @spanscope.trace
        def parse(): pass

        async def untraced():
            # Nothing says when this coroutine runs.
            with spanscope.span("loose"):
                await asyncio.sleep(0)

        @spanscope.trace(root=True)
        async def run():
            assert await spanscope.gather(load("a"), load("b")) == ["a", "b"]
            assert [row async for row in rows()] == [0, 1, 2]
            await untraced()

        asyncio.run(run())
    """)
    assert profile.tree == {
        "run": 1,
        "run > load": 2,
        "run > load > fetch": 2,
        "run > load > fetch > parse": 2,
        "run > rows": 1,
        "run > loose": 1,
    }
    for path in ("run > load", "run > load > fetch"):
        chain = profile.chain(path)
        assert chain["active_ns"] < 10_000_000 < chain["total_ns"], path
    assert profile.completions == {"complete"}
    assert profile.dropped == 0


def test_a_cancelled_task_runs_its_cleanup(record):
    profile = record("""
        import asyncio
        import spanscope

        @spanscope.trace
        def clean(): pass

        @spanscope.trace
        async def wait():
            try:
                await asyncio.Event().wait()
            finally:
                clean()

        @spanscope.trace(root=True)
        async def run():
            context = spanscope.propagate()
            task = asyncio.create_task(context.wrap(wait()))
            await asyncio.sleep(0)
            task.cancel()
            try:
                await task
            except asyncio.CancelledError:
                pass
            context.join_point()

        asyncio.run(run())
    """)
    assert profile.tree["run > wait > clean"] == 1
    assert profile.chain("run > wait")["cancelled"] == 1
    assert profile.completions == {"complete"}
