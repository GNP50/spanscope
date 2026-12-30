"""What a traced function tells about its data: `size`, `memo_probe`, `flow`, `track`."""

from __future__ import annotations

import dataclasses
import inspect
import sys
from collections.abc import Callable, Mapping, Sequence
from typing import Any, Union

from . import _values, _wire
from ._record import Track, emit, emit_payload, name_id, now

EXIT = _wire.FLAG_EXIT << 8
MORE = _wire.FLAG_MORE << 8


@dataclasses.dataclass(frozen=True)
class Probe:
    """Options of `memo_probe`. Make one with `probe(...)`."""

    key: Callable[..., Any] | None = None
    result: bool = False
    values: bool = False


def probe(
    *, key: Callable[..., Any] | None = None, result: bool = False, values: bool = False
) -> Probe:
    """Says what `memo_probe` compares.

    `key` gets the arguments and returns what the result depends on. `result` also
    compares the results. `values` writes the most frequent arguments into the profile:
    leave it out where they may hold passwords or personal data.
    """
    return Probe(key, result, values)


@dataclasses.dataclass(frozen=True)
class Flow:
    """Data that a function reads and writes. Make one with `flow(...)`."""

    reads: tuple[str, ...] = ()
    writes: tuple[str, ...] = ()
    result: bool = False


def flow(*, reads: Sequence[str] = (), writes: Sequence[str] = (), result: bool = False) -> Flow:
    """Declares which arguments a function reads and which it changes.

    An argument may be in both. `self.rows` names an attribute of an argument. `result`
    says that the return value is new data. What is left out counts as irrelevant.
    """
    return Flow(tuple(reads), tuple(writes), result)


Binder = Callable[[Any, Any], Mapping[str, Any]]


def parameters(function: Callable[..., Any]) -> list[str]:
    return list(inspect.signature(function).parameters)


def binder(function: Callable[..., Any]) -> Binder:
    """Gives the arguments of a call their names, with the defaults filled in."""
    signature = inspect.signature(function)
    named = list(signature.parameters.values())
    is_simple = all(p.kind in (p.POSITIONAL_ONLY, p.POSITIONAL_OR_KEYWORD) for p in named)
    names = [p.name for p in named]
    defaults = {p.name: p.default for p in named if p.default is not p.empty}

    def bind(args: Any, kwargs: Any) -> Mapping[str, Any]:
        # Much faster than `Signature.bind`, for the usual calls.
        if is_simple and len(args) <= len(names):
            values = {**defaults, **dict(zip(names, args)), **kwargs}
            if len(values) == len(names):
                return values
        bound = signature.bind(*args, **kwargs)
        bound.apply_defaults()
        return bound.arguments

    return bind


def receiver(function: Callable[..., Any]) -> str | None:
    """`self` or `cls`, when the function is a method."""
    names = parameters(function)
    owner = getattr(function, "__qualname__", "").rpartition(".")[0]
    is_method = bool(owner) and not owner.endswith("<locals>")
    return names[0] if is_method and names and names[0] in ("self", "cls") else None


def _check(function: Callable[..., Any], option: str, names: Sequence[str]) -> None:
    known = parameters(function)
    for name in names:
        if name.split(".")[0] not in known:
            place = getattr(function, "__qualname__", function)
            raise ValueError(f"{option} names {name!r}, which is no parameter of {place}")


def _pick(values: Mapping[str, Any], path: str) -> Any:
    name, *attributes = path.split(".")
    value = values[name]
    for attribute in attributes:
        value = getattr(value, attribute)
    return value


class Recorder:
    """Writes what one function declared, before and after each call."""

    def __init__(
        self,
        function: Callable[..., Any],
        size: Callable[..., int] | None,
        memo_probe: Union[bool, Probe],
        flow: Union[bool, Flow],
        track: Sequence[str],
    ) -> None:
        self.function = function
        self.size = size
        self.probe = Probe() if memo_probe is True else memo_probe or None
        if flow is True:
            names = [name for name in parameters(function) if name != receiver(function)]
            flow = Flow(tuple(names), (), True)
        self.flow = flow or None
        if isinstance(track, str):
            raise TypeError('track takes a list of names, such as track=["cart"]')
        self.track = tuple(track)
        if self.flow:
            _check(function, "flow", (*self.flow.reads, *self.flow.writes))
        _check(function, "track", self.track)
        self.bind = binder(function)
        self.receiver = receiver(function)

    def before(self, track: Track, call: int, args: Any, kwargs: Any) -> Any:
        start = now()
        values = None
        try:
            if self.size:
                emit(track, _wire.KIND_SIZE, call, max(0, int(self.size(*args, **kwargs))))
            if self.probe or self.flow or self.track:
                values = self.bind(args, kwargs)
            if self.probe:
                self._arguments(track, call, self.probe, args, kwargs, values)
            if self.flow and self.flow.reads:
                reads = [(path, _pick(values or {}, path)) for path in self.flow.reads]
                _accesses(track, call, 0, reads)
            for name in self.track:
                _tracked(track, call, 0, (values or {})[name])
        except TypeError:
            # Arguments that do not fit: the call itself raises the clearer error.
            inspect.signature(self.function).bind(*args, **kwargs)
            raise
        _worked(track, call, start)
        return values

    def _arguments(
        self, track: Track, call: int, options: Probe, args: Any, kwargs: Any, values: Any
    ) -> None:
        if options.key:
            compared = options.key(*args, **kwargs)
        else:
            compared = [value for name, value in values.items() if name != self.receiver]
        encoded = _values.encode(compared)
        if encoded is None:
            emit(track, _wire.KIND_PROBE_ARGUMENTS, call)
            return
        emit_payload(track, _wire.KIND_PROBE_ARGUMENTS, call, encoded)
        if options.values:
            if isinstance(compared, (list, tuple)):
                text = ", ".join(map(repr, compared))
            else:
                text = repr(compared)
            encoded = text[:1000].encode("utf-8", "backslashreplace")
            emit_payload(track, _wire.KIND_PROBE_TEXT, call, encoded)

    def after(self, track: Track, call: int, values: Any, result: Any) -> None:
        start = now()
        if self.probe and self.probe.result:
            encoded = _values.encode(result)
            if encoded is not None:
                emit_payload(track, _wire.KIND_PROBE_RESULT, call, encoded)
        if self.flow:
            writes = [(path, _pick(values, path)) for path in self.flow.writes]
            if self.flow.result:
                writes.append(("result", result))
            if writes:
                _accesses(track, call, EXIT, writes)
        for name in self.track:
            _tracked(track, call, EXIT, values[name])
        _worked(track, call, start)


def _worked(track: Track, call: int, start: int) -> None:
    """The time that reading the data took is no work of the program."""
    spent = now() - start
    if spent > 0:
        emit(track, _wire.KIND_OVERHEAD, call, spent)


def _accesses(track: Track, call: int, flags: int, data: Sequence[tuple[str, Any]]) -> None:
    for position, (path, value) in enumerate(data):
        name = name_id(path)
        if name is None:
            continue
        more = MORE if position + 1 < len(data) else 0
        emit_payload(track, _wire.KIND_FLOW | flags | more, call, _datum(value), name)


# Values that nobody can change. Where they are in memory says nothing.
_CONSTANT = (type(None), bool, int, float, complex, str, bytes, tuple, frozenset, range)


def _datum(value: Any) -> bytes:
    """`(type name, address, size, value)`.

    The address shows that two calls wrote to the same object, whatever it contained.
    """
    encoded = _values.encode(value) or _values.UNOBSERVABLE
    address = size = _values.NULL
    if type(value) not in _CONSTANT:
        start, length = _place(value)
        address = _values.ADDRESS + start.to_bytes(8, "little")
        size = _values.encode(length) or size
    name = _values.encode(_values.type_name(type(value))) or b""
    return b"".join((_values.LIST, b"\4\0\0\0", name, address, size, encoded))


def _place(value: Any) -> tuple[int, int]:
    numpy = sys.modules.get("numpy")
    if numpy is not None and type(value) is getattr(numpy, "ndarray", None):
        # Views of one array overlap. Every other object has a place of its own.
        bounds = getattr(numpy, "byte_bounds", None) or numpy.lib.array_utils.byte_bounds
        low, high = bounds(value)
        return low, high - low
    return id(value), 1


def _tracked(track: Track, call: int, flags: int, value: Any) -> None:
    encoded = _values.encode(value, every_object=True)
    if encoded is not None:
        emit_payload(track, _wire.KIND_TRACK | flags, call, encoded)
