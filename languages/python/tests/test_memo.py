import dataclasses

import pytest

import spanscope


def test_arguments_are_compared_by_content_and_type():
    calls = []

    @spanscope.memo
    def double(value, *, times=2):
        calls.append(value)
        return [value] * times

    first = double([1, 2])
    assert double([1, 2]) is first
    assert double([1, 2], times=2) is first
    for value in (1, 1.0, True, 0.0, -0.0):
        double(value)
    assert len(calls) == 6


def test_limits():
    @spanscope.memo(max_entries=2, name="limits.skip")
    def skip(value):
        return value

    @spanscope.memo(max_entries=2, on_full="clear", name="limits.clear")
    def clear(value):
        return value

    @spanscope.memo(max_bytes=1000, name="limits.bytes")
    def large(value):
        return "x" * value

    for value in (1, 2, 3, 3, 1):
        skip(value), clear(value)
    assert spanscope.memo_stats("limits.skip")[:5] == (1, 4, 2, 0, 0)
    assert spanscope.memo_stats("limits.clear")[:4] == (1, 4, 4, 2)
    for value in (400, 400, 700, 5000):
        large(value)
    stats = spanscope.memo_stats("limits.bytes")
    assert (stats.hits, stats.entries) == (1, 1)
    assert 400 < stats.bytes < 500
    assert spanscope.memo_clear("limits.bytes") == 1
    assert spanscope.memo_stats("limits.bytes").entries == 0
    assert spanscope.memo_stats("unknown") is None


def test_none_toggle_and_verify(monkeypatch):
    counter = iter(range(100))

    @spanscope.memo(toggle="APP_CACHE", verify="APP_VERIFY", name="modes")
    def impure(value):
        return next(counter) if value else next(counter) and None

    assert impure(1) == impure(1)
    impure(0), impure(0)
    assert spanscope.memo_stats("modes").entries == 1
    monkeypatch.setenv("APP_CACHE", "0")
    assert impure(1) != impure(1)
    monkeypatch.setenv("APP_CACHE", "1")
    monkeypatch.setenv("APP_VERIFY", "1")
    with pytest.raises(spanscope.VerifyError, match="modes"):
        impure(1)
    assert spanscope.memo_stats("modes").bypasses == 2
    assert spanscope.memo_stats("modes").verify_failures == 1


def test_methods_need_a_key():
    with pytest.raises(TypeError, match="key=lambda self"):

        class Shop:
            @spanscope.memo
            def price(self): ...

    @dataclasses.dataclass
    class Fiber:
        length: float
        calls: int = 0

        @spanscope.memo(key=lambda self, rate: (self.length, rate))
        def eta(self, rate):
            self.calls += 1
            return self.length * rate

    fiber = Fiber(2.0)
    assert fiber.eta(3) == fiber.eta(rate=3) == Fiber(2.0).eta(3) == 6
    assert fiber.calls == 1


def test_mistakes():
    @spanscope.memo
    def total(values):
        return sum(values)

    with pytest.raises(TypeError, match="cannot be compared by its content"):
        total(iter([1]))
    with pytest.raises(TypeError):
        total()
    with pytest.raises(TypeError, match="only once"):

        @spanscope.memo
        async def load(): ...

    with pytest.raises(ValueError):
        spanscope.memo(on_full="drop")(total)


def test_counters_and_attributes_reach_the_profile(record):
    profile = record("""
        import spanscope

        @spanscope.memo(name="square")
        def square(value): return value * value

        @spanscope.trace(root=True)
        def run(value): return square(value)

        run(2), run(2), run(3)
    """)
    (cache,) = profile.data["memo"]["functions"]
    assert (cache["hits"], cache["misses"], cache["entries"]) == (1, 2, 2)
    text = str([root["metrics"] for root in profile.data["roots"]]) + str(profile.data)
    assert "memo.square" in text
