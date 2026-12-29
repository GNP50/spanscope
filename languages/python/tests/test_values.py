import array
import collections
import dataclasses
import datetime
import decimal
import enum
import functools
import json
import struct
from pathlib import Path

import pytest

import spanscope
from spanscope import _values
from spanscope._values import encode

VECTORS = Path(__file__).resolve().parents[3] / "conformance/values.json"


def build(value):
    """The Python value that a vector describes."""
    kind, *content = value
    if kind == "null":
        return None
    if kind == "integer":
        return int(content[0])
    if kind == "float":
        return struct.unpack(">d", bytes.fromhex(content[0]))[0]
    if kind == "bytes":
        return bytes.fromhex(content[0])
    if kind in ("list", "tuple", "set"):
        return {"list": list, "tuple": tuple, "set": set}[kind](map(build, content[0]))
    if kind == "map":
        return {build(key): build(item) for key, item in content[0]}
    if kind == "unobservable":
        return iter(())
    return content[0]


@pytest.mark.parametrize(
    "vector",
    json.loads(VECTORS.read_text(encoding="utf-8")),
    ids=lambda vector: str(vector["value"])[:40],
)
def test_the_common_examples(vector):
    value, expected = vector["value"], vector["bytes"]
    encoder = _values.Encoder()
    if value[0] == "object":
        _, name, key, fields = value
        fields = [(field, build(item)) for field, item in fields]
        found = encoder.object(value, name, encoder.encode(build(key)), fields)
    elif value[0] == "buffer":
        content = bytes.fromhex(value[2])
        found = _values._content(encoder, value[1], len(content), lambda: content)
    else:
        found = encoder.encode(build(value))
    assert found.hex() == expected


class Color(enum.Enum):
    RED = 1


class Level(enum.IntEnum):
    LOW = 1


Pair = collections.namedtuple("Pair", "left right")


@dataclasses.dataclass
class Point:
    x: float
    y: float = 0.0


@dataclasses.dataclass(slots=True)
class Slotted:
    x: float


def test_values_with_different_content_differ():
    values = [
        None,
        False,
        True,
        0,
        1,
        0.0,
        -0.0,
        1.0,
        "1",
        b"1",
        [1],
        (1,),
        {1},
        {1: 1},
        1j,
        "\ud800",
        Color.RED,
        Level.LOW,
        Pair(1, 2),
        Pair(2, 1),
        (1, 2),
        Point(1),
        Point(2),
        Slotted(1),
        range(3),
        range(4),
        slice(1),
        decimal.Decimal("1.0"),
        decimal.Decimal("1"),
        datetime.date(2024, 1, 1),
        datetime.datetime(2024, 1, 1),
        Path("a"),
        Path("b"),
        bytearray(b"1"),
        array.array("d", [1]),
        array.array("q", [1]),
        len,
        max,
        int,
        str,
        encode,
        build,
        collections.deque([1, 2]),
        collections.OrderedDict(a=1),
        frozenset({7}),
    ]
    encoded = [encode(value) for value in values]
    assert None not in encoded
    assert len(set(encoded)) == len(values)


def test_equal_content_is_equal():
    assert encode({"a": 1, "b": 2}) == encode({"b": 2, "a": 1})
    assert encode({3, 1, 2}) == encode({2, 3, 1}) == encode(frozenset({1, 2, 3}))
    assert encode(collections.defaultdict(int, a=1)) == encode({"a": 1})
    assert encode(float("nan")) == encode(float("nan"))
    assert encode(Point(1, 2)) == encode(Point(1, 2))
    assert encode(memoryview(b"abc")) == encode(memoryview(b"abc"))


class Loud:
    """Runs no code of the program: every call would raise."""

    def __init__(self):
        self.name = "loud"

    def _never(self, *_):
        raise AssertionError("called")

    __eq__ = __hash__ = __repr__ = __str__ = __iter__ = __len__ = __bool__ = __reduce_ex__ = _never
    size = property(_never)


def test_what_cannot_be_read_is_unobservable_and_untouched():
    generator = (number for number in range(3))
    captured = 1
    for value in (
        generator,
        iter([1]),
        Loud(),
        object(),
        lambda: captured,
        open(__file__),
        [1, Loud()],
        {"a": iter(())},
        functools.partial(int),
    ):
        assert encode(value) is None, value
    assert list(generator) == [0, 1, 2]
    assert encode(Loud(), every_object=True) is not None


def test_values_that_contain_themselves():
    loop = [1]
    loop.append(loop)
    assert encode(loop) is None
    deep = []
    for _ in range(10_000):
        deep = [deep]
    assert encode(deep) is None
    shared = [1, 2]
    assert encode([shared, shared]) is not None


def test_huge_values_are_given_up(monkeypatch):
    monkeypatch.setattr(_values, "MAX_BYTES", 1000)
    assert encode(b"x" * 10 + b"y") is not None
    assert encode(bytearray(2000)) is None
    assert encode([["x" * 100] * 5] * 5) is None


def test_tracked_classes():
    @spanscope.tracked(id="number", skip=["scratch"])
    class Order:
        __slots__ = ("number", "scratch")

        def __init__(self, number, scratch):
            self.number, self.scratch = number, scratch

    assert encode(Order(1, "a")) == encode(Order(1, "b")) != encode(Order(2, "a"))


def test_numpy_and_pandas():
    np = pytest.importorskip("numpy")
    a = np.arange(6)
    assert encode(a) == encode(np.arange(6)) != encode(a.reshape(2, 3))
    assert encode(a) != encode(a.astype("float32"))
    assert encode(a.reshape(2, 3).T) == encode(np.array([[0, 3], [1, 4], [2, 5]]))
    assert encode(np.int64(3)) == encode(3)
    assert encode(np.float64(0.5)) == encode(0.5)
    assert encode(np.array([1, "a", None], dtype=object)) is not None
    assert encode(np.datetime64("2024-01-01")) is not None
    pd = pytest.importorskip("pandas")
    frame = pd.DataFrame({"a": [1, 2], "b": ["x", None], "c": pd.to_datetime(["2024", "2025"])})
    assert encode(frame) == encode(frame.copy()) is not None
    changed = frame.copy()
    changed.loc[0, "a"] = 9
    assert encode(changed) != encode(frame) != encode(frame.rename(columns={"a": "z"}))
    assert encode(frame["a"]) == encode(frame["a"].copy()) != encode(frame["b"])
    assert encode(pd.Series([1, 2], dtype="category")) is not None
    assert encode(pd.Timestamp("2024-01-01")) is not None
