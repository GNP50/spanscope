"""The canonical encoding of values: the same data has the same bytes in every language.

The format is described in `site/src/content/docs/project/events.md`, and
`conformance/values.json` holds examples. Only types whose content can be read without
running code of the program are read. Everything else, and anything that reading would
consume, is written as unobservable.
"""

from __future__ import annotations

import array
import collections
import dataclasses
import datetime
import decimal
import enum
import fractions
import pathlib
import struct
import sys
import types
import uuid
from collections.abc import Callable, Iterable, Sequence
from typing import Any, TypeVar, overload

from . import _wire

# The engine refuses values nested deeper than 64.
MAX_DEPTH = 60
# Larger arguments are unobservable: comparing them would cost more than it tells.
MAX_BYTES = 256 << 20

_pack_u32 = struct.Struct("<I").pack
_pack_u64 = struct.Struct("<Q").pack
_pack_f64 = struct.Struct("<d").pack

NULL = bytes([_wire.TAG_NULL])
UNOBSERVABLE = bytes([_wire.TAG_UNOBSERVABLE])
FALSE = bytes([_wire.TAG_FALSE])
TRUE = bytes([_wire.TAG_TRUE])
INTEGER = bytes([_wire.TAG_INTEGER])
FLOAT = bytes([_wire.TAG_FLOAT])
TEXT = bytes([_wire.TAG_TEXT])
BYTES = bytes([_wire.TAG_BYTES])
LIST = bytes([_wire.TAG_LIST])
TUPLE = bytes([_wire.TAG_TUPLE])
SET = bytes([_wire.TAG_SET])
MAP = bytes([_wire.TAG_MAP])
OBJECT = bytes([_wire.TAG_OBJECT])
BUFFER = bytes([_wire.TAG_BUFFER])
ADDRESS = bytes([_wire.TAG_ADDRESS])


class TooLarge(Exception):
    pass


class Encoder:
    """Encodes one value and what is inside."""

    __slots__ = ("depth", "every_object", "open", "size", "unobservable")

    def __init__(self, every_object: bool = False) -> None:
        # Whether objects of any class are read field by field, as `track` does.
        self.every_object = every_object
        self.depth = 0
        self.size = 0
        # Containers that are being read, to notice one that contains itself.
        self.open: set[int] = set()
        self.unobservable = False

    def encode(self, value: Any) -> bytes:
        kind = type(value)
        encoder = _encoders.get(kind) or _find(kind, value)
        return encoder(self, value)

    def nested(self, value: Any, encode: Callable[[], bytes]) -> bytes:
        """Encodes the inside of a container."""
        me = id(value)
        if me in self.open or self.depth >= MAX_DEPTH:
            return self.nothing()
        self.open.add(me)
        self.depth += 1
        try:
            encoded = encode()
        finally:
            self.depth -= 1
            self.open.discard(me)
        # The inside counts again on every level. That is meant: it is copied again.
        self.size += len(encoded)
        if self.size > MAX_BYTES:
            raise TooLarge
        return encoded

    def nothing(self) -> bytes:
        self.unobservable = True
        return UNOBSERVABLE

    def items(self, tag: bytes, value: Any, items: Iterable[Any]) -> bytes:
        def encode() -> bytes:
            encoded = [self.encode(item) for item in items]
            return b"".join((tag, _pack_u32(len(encoded)), *encoded))

        return self.nested(value, encode)

    def object(self, value: Any, name: str, key: bytes, fields: Iterable[tuple[str, Any]]) -> bytes:
        def encode() -> bytes:
            parts: list[bytes] = []
            for field, content in fields:
                parts += (_data(field), self.encode(content))
            return b"".join((OBJECT, _data(name), key, _pack_u32(len(parts) // 2), *parts))

        return self.nested(value, encode)


Encode = Callable[[Encoder, Any], bytes]


def _data(text: str) -> bytes:
    encoded = text.encode("utf-8", "backslashreplace")
    return _pack_u32(len(encoded)) + encoded


def _null(_: Encoder, value: object) -> bytes:
    return NULL


def _bool(_: Encoder, value: bool) -> bytes:
    return TRUE if value else FALSE


def _integer(_: Encoder, value: int) -> bytes:
    length = value.bit_length() // 8 + 1
    return INTEGER + _pack_u32(length) + value.to_bytes(length, "little", signed=True)


def _float(_: Encoder, value: float) -> bytes:
    return FLOAT + _pack_f64(value)


def _text(encoder: Encoder, value: str) -> bytes:
    try:
        encoded = value.encode()
    except UnicodeEncodeError:
        # Half a surrogate pair, for example from a file name. UTF-8 cannot hold it.
        return _simple("str", [("bytes", value.encode("utf-8", "surrogatepass"))])
    return TEXT + _pack_u32(len(encoded)) + encoded


def _bytes(_: Encoder, value: bytes) -> bytes:
    return BYTES + _pack_u32(len(value)) + value


def _list(encoder: Encoder, value: list[Any]) -> bytes:
    # The methods of the built-in class, whatever a subclass does.
    return encoder.items(LIST, value, list.__iter__(value))


def _deque(encoder: Encoder, value: Any) -> bytes:
    return encoder.items(LIST, value, collections.deque.__iter__(value))


def _tuple(encoder: Encoder, value: tuple[Any, ...]) -> bytes:
    names = getattr(type(value), "_fields", None)
    if isinstance(names, tuple) and len(names) == len(value):
        fields = zip(names, tuple.__iter__(value))
        return encoder.object(value, type_name(type(value)), NULL, fields)
    return encoder.items(TUPLE, value, tuple.__iter__(value))


def _set(encoder: Encoder, value: Any) -> bytes:
    kind: Any = set if isinstance(value, set) else frozenset

    def encode() -> bytes:
        encoded = sorted(encoder.encode(item) for item in kind.__iter__(value))
        return b"".join((SET, _pack_u32(len(encoded)), *encoded))

    return encoder.nested(value, encode)


def _map(encoder: Encoder, value: dict[Any, Any]) -> bytes:
    def encode() -> bytes:
        entries = [(encoder.encode(key), encoder.encode(item)) for key, item in dict.items(value)]
        entries.sort(key=_first)
        parts = [part for entry in entries for part in entry]
        return b"".join((MAP, _pack_u32(len(entries)), *parts))

    return encoder.nested(value, encode)


def _first(entry: tuple[bytes, bytes]) -> bytes:
    return entry[0]


def _proxy(encoder: Encoder, value: Any) -> bytes:
    return _map(encoder, dict(value))


def _simple(name: str, fields: Sequence[tuple[str, Any]]) -> bytes:
    return Encoder().object(fields, name, NULL, fields)


def _by_text(_: Encoder, value: Any) -> bytes:
    """Built-in classes whose text says everything about a value."""
    return _simple(type_name(type(value)), [("value", repr(value))])


def _enum(encoder: Encoder, value: enum.Enum) -> bytes:
    # Combined flags have no name of their own.
    content = value._value_ if value._name_ is None else value._name_
    return encoder.object(value, type_name(type(value)), NULL, [("name", content)])


def _named(encoder: Encoder, value: Any) -> bytes:
    """Classes, modules, and functions: their name says which one it is."""
    if getattr(value, "__closure__", None) or getattr(value, "__self__", None) is not None:
        owner = getattr(value, "__self__", None)
        if not isinstance(owner, (types.ModuleType, type)):
            return encoder.nothing()
    name = f"{getattr(value, '__module__', None)}.{getattr(value, '__qualname__', value.__name__)}"
    return _simple(type(value).__name__, [("name", name)])


def _buffer(encoder: Encoder, value: Any) -> bytes:
    with memoryview(value) as view:
        if len(view.format or "") > 1 and (view.format or "").strip("<>=@!")[1:]:
            return encoder.nothing()
        name = view.format or "B"
        if view.ndim != 1:
            name += str(list(view.shape or ()))
        return _content(encoder, name, view.nbytes, view.tobytes)


def _content(encoder: Encoder, name: str, size: int, read: Callable[[], bytes]) -> bytes:
    encoder.size += size
    if encoder.size > MAX_BYTES or size >= 1 << 32:
        raise TooLarge
    return b"".join((BUFFER, _data(name), _pack_u32(size), read()))


def _ndarray(encoder: Encoder, value: Any) -> bytes:
    if value.dtype.hasobject:
        return encoder.items(LIST, value, [value.shape, value.ravel().tolist()])
    name = f"{value.dtype.str}{list(value.shape)}"
    return _content(encoder, name, value.nbytes, value.tobytes)


def _numpy_scalar(encoder: Encoder, value: Any) -> bytes:
    if value.dtype.kind in "biufSU":
        plain = value.item()
        if type(plain) is not type(value):
            return encoder.encode(plain)
    return _content(encoder, value.dtype.str, value.nbytes, value.tobytes)


def _frame(encoder: Encoder, value: Any) -> bytes:
    fields = [("index", value.index), ("names", value.columns.tolist())]
    fields += [(str(at), value.iloc[:, at]) for at in range(value.shape[1])]
    return encoder.object(value, "pandas.DataFrame", NULL, fields)


def _series(encoder: Encoder, value: Any) -> bytes:
    fields = [("name", value.name), ("type", str(value.dtype)), ("values", value.to_numpy())]
    if hasattr(value, "index"):
        fields.append(("index", value.index))
    return encoder.object(value, f"pandas.{type(value).__name__}", NULL, fields)


def _unobservable(encoder: Encoder, value: object) -> bytes:
    return encoder.nothing()


_BY_TEXT = (
    complex,
    range,
    slice,
    type(...),
    decimal.Decimal,
    fractions.Fraction,
    uuid.UUID,
    datetime.date,
    datetime.time,
    datetime.datetime,
    datetime.timedelta,
    datetime.timezone,
    pathlib.PurePosixPath,
    pathlib.PureWindowsPath,
    pathlib.PosixPath,
    pathlib.WindowsPath,
)
_NAMED = (
    type,
    types.FunctionType,
    types.BuiltinFunctionType,
    types.MethodType,
    types.ModuleType,
)

# Every class that was met, with the function that encodes its instances.
_encoders: dict[type, Encode] = {
    type(None): _null,
    bool: _bool,
    int: _integer,
    float: _float,
    str: _text,
    bytes: _bytes,
    list: _list,
    tuple: _tuple,
    dict: _map,
    set: _set,
    frozenset: _set,
    collections.deque: _deque,
    types.MappingProxyType: _proxy,
    bytearray: _buffer,
    memoryview: _buffer,
    array.array: _buffer,
    **dict.fromkeys(_BY_TEXT, _by_text),
    **dict.fromkeys(_NAMED, _named),
}
# Subclasses of these are read like the class itself.
_BASES: tuple[tuple[type, Encode], ...] = (
    (enum.Enum, _enum),
    (int, _integer),
    (float, _float),
    (str, _text),
    (bytes, _bytes),
    (list, _list),
    (tuple, _tuple),
    (dict, _map),
    (set, _set),
    (frozenset, _set),
    (type, _named),
)


def type_name(cls: type) -> str:
    module = cls.__module__
    name = cls.__qualname__.replace("<locals>.", "")
    return name if module in ("__main__", "builtins") else f"{module}.{name}"


def _find(kind: type, value: Any) -> Encode:
    encoder = _look_up(kind)
    # Classes made at run time would otherwise stay in memory without end.
    if len(_encoders) < 10_000 and kind is not types.SimpleNamespace:
        _encoders[kind] = encoder
    return encoder


def _look_up(kind: type) -> Encode:
    numpy = sys.modules.get("numpy")
    if numpy is not None and hasattr(numpy, "generic"):
        if issubclass(kind, numpy.ndarray):
            return _ndarray
        if issubclass(kind, numpy.generic):
            return _numpy_scalar
    pandas = sys.modules.get("pandas")
    if pandas is not None and hasattr(pandas, "DataFrame"):
        if issubclass(kind, pandas.DataFrame):
            return _frame
        if issubclass(kind, (pandas.Series, pandas.Index)):
            return _series
        if kind.__module__.startswith("pandas._libs") or kind is pandas.Timestamp:
            return _by_text
    for base, encoder in _BASES:
        if issubclass(kind, base):
            return encoder
    names = _declared_fields(kind)
    if names is None:
        return _any_object
    return _Fields(kind, names, None)


def _declared_fields(kind: type) -> list[str] | None:
    """The fields of classes that say which ones they have."""
    if dataclasses.is_dataclass(kind):
        return [field.name for field in dataclasses.fields(kind)]
    attributes = getattr(kind, "__attrs_attrs__", None)
    if attributes is not None:
        return [attribute.name for attribute in attributes]
    # Pydantic.
    fields = getattr(kind, "__pydantic_fields__", None)
    return list(fields) if isinstance(fields, dict) else None


_MISSING = object()


class _Fields:
    """Encodes objects of one class, field by field."""

    def __init__(self, kind: type, names: Sequence[str], key: str | None) -> None:
        self.name = type_name(kind)
        self.names = names
        self.key = key

    def __call__(self, encoder: Encoder, value: Any) -> bytes:
        key = NULL
        if self.key is not None:
            key = encoder.encode(_read(value, self.key))
        elif encoder.every_object:
            key = ADDRESS + _pack_u64(id(value))
        fields = [
            (name, content)
            for name in self.names
            if (content := _read(value, name)) is not _MISSING
        ]
        return encoder.object(value, self.name, key, fields)


def _read(value: Any, name: str) -> Any:
    # Not `getattr`: a property or `__getattr__` is code of the program.
    try:
        attributes = object.__getattribute__(value, "__dict__")
        if name in attributes:
            return attributes[name]
    except AttributeError:
        pass
    for cls in type(value).__mro__:
        member = cls.__dict__.get(name)
        if isinstance(member, types.MemberDescriptorType):
            try:
                return member.__get__(value)
            except AttributeError:
                return _MISSING
    return _MISSING


def _slots(kind: type) -> list[str]:
    return [
        name
        for cls in reversed(kind.__mro__)
        for name, member in cls.__dict__.items()
        if isinstance(member, types.MemberDescriptorType)
    ]


def _any_object(encoder: Encoder, value: Any) -> bytes:
    """An object of an ordinary class. Only `track` looks inside, because it was asked to."""
    if not encoder.every_object or hasattr(type(value), "__next__"):
        return encoder.nothing()
    names = _slots(type(value))
    try:
        names += list(object.__getattribute__(value, "__dict__"))
    except AttributeError:
        if not names:
            return encoder.nothing()
    return _Fields(type(value), names, None)(encoder, value)


C = TypeVar("C", bound=type)


@overload
def tracked(cls: C, /) -> C: ...


@overload
def tracked(*, id: str | None = None, skip: Sequence[str] = ()) -> Callable[[C], C]: ...


def tracked(cls: Any = None, /, *, id: str | None = None, skip: Sequence[str] = ()) -> Any:
    """Lets `track`, `flow`, and `memo_probe` read the objects of a class.

    `id` names the attribute that tells which object it is, for example a primary key.
    Attributes in `skip` do not count as part of its state.
    """

    def register(cls: Any) -> Any:
        declared = _declared_fields(cls)
        if declared is not None:
            _encoders[cls] = _Fields(cls, [name for name in declared if name not in skip], id)
            return cls
        slots = _slots(cls)

        def encode(encoder: Encoder, value: Any) -> bytes:
            names = [*slots, *getattr(value, "__dict__", ())]
            names = [name for name in names if name not in skip]
            return _Fields(cls, names, id)(encoder, value)

        _encoders[cls] = encode
        return cls

    return register if cls is None else register(cls)


def encode(value: Any, every_object: bool = False) -> bytes | None:
    """The bytes of a value, or `None` when a part of it cannot be read."""
    encoder = Encoder(every_object)
    try:
        encoded = encoder.encode(value)
    except Exception:  # noqa: BLE001
        # Changed by another thread meanwhile, too large, or stranger than expected.
        return None
    return None if encoder.unobservable else encoded
