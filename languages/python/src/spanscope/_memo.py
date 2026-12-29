"""`@memo`: keeps the results of a function that depends only on its arguments."""

from __future__ import annotations

import functools
import inspect
import os
import sys
import threading
import weakref
from collections.abc import Callable
from typing import Any, Literal, NamedTuple, TypeVar, overload

from . import _values, _wire
from ._data import binder, receiver
from ._record import current, emit, emit_payload, enabled, get_track, name_id

F = TypeVar("F", bound=Callable[..., Any])

_NO_RESULT = object()


class VerifyError(AssertionError):
    """A cached result differs from a new one: the function depends on something else."""


class MemoStats(NamedTuple):
    """Counters of a cache."""

    hits: int = 0
    misses: int = 0
    inserts: int = 0
    evictions: int = 0
    bypasses: int = 0
    verify_failures: int = 0
    entries: int = 0
    # Estimated, and only counted with `max_bytes`.
    bytes: int = 0


class Cache:
    """The results of one function."""

    def __init__(self, name: str) -> None:
        self.name = name
        self.results: dict[bytes, tuple[Any, int]] = {}
        self.bytes = 0
        # `MEMO_HIT` to `MEMO_VERIFY_FAILURE`.
        self.counts = [0] * 6
        self.lock = threading.Lock()

    def count(self, operation: int, amount: int = 1) -> None:
        with self.lock:
            self.counts[operation] += amount
        self.tell(operation, amount)

    def tell(self, operation: int, amount: int) -> None:
        track = get_track() if enabled() else None
        if track is not None and track.number is not None:
            name = name_id(self.name)
            if name is not None:
                emit(track, _wire.KIND_MEMO, operation, amount, name)

    def outcome(self, what: bytes) -> None:
        """`memo.<name>` of the run says whether it needed the function."""
        call = current.get()
        if call and enabled():
            name = name_id(f"memo.{self.name}")
            if name is not None:
                emit_payload(get_track(), _wire.KIND_ATTRIBUTE, call, what, name)

    def insert(
        self, key: bytes, result: Any, max_entries: int | None, max_bytes: int | None, clear: bool
    ) -> Any:
        """Stores a result and returns the one that is in the cache now."""
        size = len(key) + _values_size(result) if max_bytes is not None else 0
        dropped = 0
        with self.lock:
            known = self.results.get(key)
            if known is not None:
                # Another thread was faster. Everybody gets the same object.
                return known[0]
            entries = len(self.results)
            is_full = (max_entries is not None and entries >= max_entries) or (
                max_bytes is not None and self.bytes + size > max_bytes
            )
            if is_full:
                fits = max_bytes is None or size <= max_bytes
                if not clear or not fits or max_entries == 0:
                    return result
                self.results.clear()
                dropped, self.bytes = entries, 0
            self.results[key] = (result, size)
            self.bytes += size
        if dropped:
            self.count(_wire.MEMO_EVICTION, dropped)
        self.count(_wire.MEMO_INSERT)
        self.tell(_wire.MEMO_ENTRIES, len(self.results))
        self.tell(_wire.MEMO_BYTES, self.bytes)
        return result

    def clear(self) -> int:
        with self.lock:
            entries = len(self.results)
            self.results.clear()
            self.bytes = 0
        self.tell(_wire.MEMO_ENTRIES, 0)
        self.tell(_wire.MEMO_BYTES, 0)
        return entries

    def stats(self) -> MemoStats:
        with self.lock:
            return MemoStats._make([*self.counts, len(self.results), self.bytes])


def _values_size(value: Any) -> int:
    encoded = _values.encode(value)
    return sys.getsizeof(value, 0) if encoded is None else len(encoded)


_caches: weakref.WeakSet[Cache] = weakref.WeakSet()


def memo_stats(name: str) -> MemoStats | None:
    """The counters of the functions cached under `name`, added up."""
    found = [cache.stats() for cache in list(_caches) if cache.name == name]
    return MemoStats._make(map(sum, zip(*found))) if found else None


def memo_clear(name: str) -> int:
    """Empties the caches called `name` and returns how many results they held."""
    return sum(cache.clear() for cache in list(_caches) if cache.name == name)


@overload
def memo(function: F, /) -> F: ...


@overload
def memo(
    *,
    key: Callable[..., Any] | None = None,
    max_entries: int | None = None,
    max_bytes: int | None = None,
    on_full: Literal["skip", "clear"] = "skip",
    toggle: str | None = None,
    verify: str | bool = False,
    name: str | None = None,
    cache_none: bool = False,
) -> Callable[[F], F]: ...


def memo(
    function: Any = None,
    /,
    *,
    key: Callable[..., Any] | None = None,
    max_entries: int | None = None,
    max_bytes: int | None = None,
    on_full: Literal["skip", "clear"] = "skip",
    toggle: str | None = None,
    verify: str | bool = False,
    name: str | None = None,
    cache_none: bool = False,
) -> Any:
    """Keeps the results of a pure function.

    All arguments are compared by their content; `key` gets them and returns only what
    matters. `toggle` names an environment variable that switches the cache off with
    "0". With `verify`, or when the environment variable it names is "1", every hit is
    computed again and a different result raises `VerifyError`. Callers share the stored
    object, so nobody may change it. `None` is not stored unless `cache_none` is set.

    Works with and without a profile, also with `SPANSCOPE_ENABLED=0`.
    """
    options = (key, max_entries, max_bytes, on_full, toggle, verify, name, cache_none)
    if function is None:
        return functools.partial(_memo, options=options)
    return _memo(function, options)


def _memo(function: Any, options: Any) -> Any:
    from ._trace import display_name

    if isinstance(function, staticmethod):
        return staticmethod(_memo(function.__func__, options))
    key, max_entries, max_bytes, on_full, toggle, verify, name, cache_none = options
    if on_full not in ("skip", "clear"):
        raise ValueError('on_full is "skip" or "clear"')
    if isinstance(function, classmethod) or not callable(function):
        raise TypeError("memo needs a function; put it below @classmethod")
    if (
        inspect.iscoroutinefunction(function)
        or inspect.isgeneratorfunction(function)
        or inspect.isasyncgenfunction(function)
    ):
        raise TypeError(
            f"{display_name(function)}: memo cannot keep a coroutine or generator, which "
            "runs only once; cache the function that computes the value"
        )
    if key is None and receiver(function):
        raise TypeError(
            f"{display_name(function)}: say with key=lambda self, ...: (...) which parts "
            "of the object the result depends on"
        )
    bind = binder(function)
    cache = Cache(name or display_name(function))
    _caches.add(cache)

    @functools.wraps(function)
    def wrapper(*args: Any, **kwargs: Any) -> Any:
        if toggle is not None and os.environ.get(toggle) == "0":
            cache.count(_wire.MEMO_BYPASS)
            cache.outcome(b"bypass")
            return function(*args, **kwargs)
        compared = key(*args, **kwargs) if key else list(bind(args, kwargs).values())
        encoded = _values.encode(compared)
        if encoded is None:
            raise TypeError(
                f"{cache.name}: an argument cannot be compared by its content; "
                "say with key=... what the result depends on"
            )
        found = cache.results.get(encoded)
        if found is not None:
            cache.count(_wire.MEMO_HIT)
            cache.outcome(b"hit")
            result = found[0]
            if verify is True or (verify and os.environ.get(verify) == "1"):
                again = function(*args, **kwargs)
                if not _same(result, again):
                    cache.count(_wire.MEMO_VERIFY_FAILURE)
                    raise VerifyError(
                        f"{cache.name} returned another result for the same arguments: "
                        "it depends on something that is not part of the key"
                    )
            return result
        cache.count(_wire.MEMO_MISS)
        cache.outcome(b"miss")
        # No lock is held here: two threads may compute the same result.
        result = function(*args, **kwargs)
        if result is None and not cache_none:
            return result
        return cache.insert(encoded, result, max_entries, max_bytes, on_full == "clear")

    wrapper.memo_cache = cache  # type: ignore[attr-defined]
    return wrapper


def _same(first: Any, second: Any) -> bool:
    encoded = _values.encode(first)
    if encoded is None:
        return bool(first == second)
    return encoded == _values.encode(second)
