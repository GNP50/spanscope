"""`@trace` and `span`."""

from __future__ import annotations

import functools
import inspect
import sys
import time
from collections.abc import Callable, Iterable, Sequence
from typing import (
    TYPE_CHECKING,
    Any,
    TypeVar,
    Union,
    overload,
)

from . import _clock, _wire
from ._data import Flow, Probe, Recorder
from ._drive import Driver, steps
from ._record import (
    LIMIT,
    Track,
    _library,
    current,
    emit,
    enabled,
    get_track,
    local,
    make_track,
    new_id,
    now,
)

if TYPE_CHECKING:
    from types import CodeType, TracebackType

F = TypeVar("F", bound=Callable[..., Any])

START = _wire.KIND_START
END = _wire.KIND_END
CANCELLED = _wire.KIND_END | _wire.FLAG_CANCELLED << 8
ROOT = _wire.FLAG_ROOT << 8
ASYNC = _wire.FLAG_ASYNC << 8
DETACHED = _wire.FLAG_DETACHED << 8
# Kinds of functions whose frames can stop: generators, coroutines, and both.
SUSPENDS = (
    inspect.CO_GENERATOR
    | inspect.CO_COROUTINE
    | inspect.CO_ITERABLE_COROUTINE
    | inspect.CO_ASYNC_GENERATOR
)


def register(name: str, file: str, line: int, tags: Iterable[str], flags: int = 0) -> int:
    """The first word of the `START` events of a place in the code; 0 when refused."""
    try:
        site: int = _library().site(name, file, line, list(tags))
    except Exception:  # noqa: BLE001
        return 0
    return START | flags | site << 32


def display_name(function: Callable[..., Any]) -> str:
    """`module.Class.method`, without the module of the script itself."""
    name = str(getattr(function, "__qualname__", None) or getattr(function, "__name__", "function"))
    name = name.replace(".<locals>", "")
    module = getattr(function, "__module__", None)
    return name if module in (None, "__main__") else f"{module}.{name}"


class Place:
    """Where a traced function is. Known to the engine from the first call on."""

    def __init__(
        self, function: Callable[..., Any], name: str | None, root: bool, tags: Sequence[str]
    ) -> None:
        code: CodeType | None = getattr(inspect.unwrap(function), "__code__", None)
        self.name = name or display_name(function)
        self.file = code.co_filename if code else "unknown"
        self.line = code.co_firstlineno if code else 0
        self.tags = tuple(tags)
        self.flags = ROOT if root else 0

    def head(self, flags: int = 0) -> int:
        return register(self.name, self.file, self.line, self.tags, self.flags | flags)


def processor_time(track: Track) -> None:
    """Tells how busy the process is while a run is open."""
    if not _clock.is_fake:
        events = track.events
        events.extend((_wire.KIND_PROCESSOR, 0, time.process_time_ns(), now()))


def _plain(function: Callable[..., Any], place: Place) -> Callable[..., Any]:
    """A function without options: nothing here is more than the events need."""
    if place.flags & ROOT:
        return _recorded(function, place, None)
    get_current, set_current = current.get, current.set
    head = 0

    @functools.wraps(function)
    def wrapper(*args: Any, **kwargs: Any) -> Any:
        nonlocal head
        try:
            track = local.track
        except AttributeError:
            track = make_track()
        if track.number is None:
            return function(*args, **kwargs)
        if not head:
            head = place.head()
        events = track.events
        parent = get_current()
        call = new_id()
        # In this order a signal handler in between never sees a call that is not open.
        events.extend((head, call, parent, now()))
        set_current(call)
        try:
            result = function(*args, **kwargs)
        except BaseException:
            set_current(parent)
            events.extend((CANCELLED, call, 0, now()))
            raise
        set_current(parent)
        events.extend((END, call, 0, now()))
        if len(events) >= LIMIT:
            track.deliver()
        return result

    return wrapper


def _recorded(
    function: Callable[..., Any], place: Place, recorder: Recorder | None
) -> Callable[..., Any]:
    """A run, or a function that tells about its input, its data, or its arguments."""
    head = 0
    is_root = bool(place.flags & ROOT)

    @functools.wraps(function)
    def wrapper(*args: Any, **kwargs: Any) -> Any:
        nonlocal head
        track = get_track()
        if track.number is None:
            return function(*args, **kwargs)
        head = head or place.head()
        parent = current.get()
        call = new_id()
        if is_root:
            processor_time(track)
        track.events.extend((head, call, parent, now()))
        current.set(call)
        try:
            values = recorder.before(track, call, args, kwargs) if recorder else None
            result = function(*args, **kwargs)
            if recorder:
                recorder.after(track, call, values, result)
        except BaseException:
            if is_root:
                processor_time(track)
            current.set(parent)
            track.events.extend((CANCELLED, call, 0, now()))
            raise
        if is_root:
            processor_time(track)
        current.set(parent)
        track.events.extend((END, call, 0, now()))
        if len(track.events) >= LIMIT:
            track.deliver()
        return result

    return wrapper


class _Suspending:
    """Starts the calls of a coroutine function or generator function."""

    def __init__(self, place: Place, recorder: Recorder | None) -> None:
        self.place = place
        self.recorder = recorder
        self.head = 0

    def start(self, args: Any, kwargs: Any) -> tuple[Driver, Any] | None:
        track = get_track()
        if track.number is None:
            return None
        self.head = self.head or self.place.head(ASYNC)
        call = new_id()
        if self.place.flags & ROOT:
            processor_time(track)
        track.events.extend((self.head, call, current.get(), now()))
        values = self.recorder.before(track, call, args, kwargs) if self.recorder else None
        return Driver(call, call), values

    def finish(self, driver: Driver, values: Any, result: Any) -> None:
        if self.recorder:
            self.recorder.after(get_track(), driver.call, values, result)
        self.end(driver, False)

    def end(self, driver: Driver, cancelled: bool) -> None:
        if self.place.flags & ROOT:
            processor_time(get_track())
        driver.end(cancelled)


def _coroutine(
    function: Callable[..., Any], place: Place, recorder: Recorder | None
) -> Callable[..., Any]:
    calls = _Suspending(place, recorder)

    @functools.wraps(function)
    async def wrapper(*args: Any, **kwargs: Any) -> Any:
        started = calls.start(args, kwargs)
        if started is None:
            return await function(*args, **kwargs)
        driver, values = started
        try:
            result = await steps(driver, function(*args, **kwargs))
        except BaseException:
            calls.end(driver, True)
            raise
        calls.finish(driver, values, result)
        return result

    return wrapper


def _generator(
    function: Callable[..., Any], place: Place, recorder: Recorder | None
) -> Callable[..., Any]:
    calls = _Suspending(place, recorder)

    @functools.wraps(function)
    def wrapper(*args: Any, **kwargs: Any) -> Any:
        started = calls.start(args, kwargs)
        if started is None:
            return (yield from function(*args, **kwargs))
        driver, values = started
        generator = function(*args, **kwargs)
        value: Any = None
        error: BaseException | None = None
        try:
            while True:
                driver.resume()
                try:
                    item = generator.send(value) if error is None else generator.throw(error)
                except StopIteration as stop:
                    result = stop.value
                    break
                finally:
                    driver.suspend()
                try:
                    value = yield item
                    error = None
                except GeneratorExit:
                    driver.resume()
                    try:
                        generator.close()
                    finally:
                        driver.suspend()
                    # Leaving a loop early is a normal end.
                    calls.finish(driver, values, None)
                    return None
                except BaseException as raised:  # noqa: BLE001
                    error = raised
        except BaseException:
            calls.end(driver, True)
            raise
        calls.finish(driver, values, result)
        return result

    return wrapper


def _async_generator(
    function: Callable[..., Any], place: Place, recorder: Recorder | None
) -> Callable[..., Any]:
    calls = _Suspending(place, recorder)

    @functools.wraps(function)
    async def wrapper(*args: Any, **kwargs: Any) -> Any:
        started = calls.start(args, kwargs)
        generator = function(*args, **kwargs)
        if started is None:
            driver = values = None
        else:
            driver, values = started

        async def step(awaitable: Any) -> Any:
            return await (steps(driver, awaitable) if driver else awaitable)

        value: Any = None
        error: BaseException | None = None
        try:
            while True:
                try:
                    if error is None:
                        item = await step(generator.asend(value))
                    else:
                        item = await step(generator.athrow(error))
                except StopAsyncIteration:
                    break
                try:
                    value = yield item
                    error = None
                except GeneratorExit:
                    await step(generator.aclose())
                    raise
                except BaseException as raised:  # noqa: BLE001
                    error = raised
        except GeneratorExit:
            if driver:
                calls.finish(driver, values, None)
            raise
        except BaseException:
            if driver:
                calls.end(driver, True)
            raise
        if driver:
            calls.finish(driver, values, None)

    return wrapper


@overload
def trace(function: F, /) -> F: ...


@overload
def trace(
    *,
    name: str | None = None,
    root: bool = False,
    tags: Sequence[str] = (),
    size: Callable[..., int] | None = None,
    memo_probe: Union[bool, Probe] = False,
    flow: Union[bool, Flow] = False,
    track: Sequence[str] = (),
) -> Callable[[F], F]: ...


def trace(
    function: Any = None,
    /,
    *,
    name: str | None = None,
    root: bool = False,
    tags: Sequence[str] = (),
    size: Callable[..., int] | None = None,
    memo_probe: Union[bool, Probe] = False,
    flow: Union[bool, Flow] = False,
    track: Sequence[str] = (),
) -> Any:
    """Measures every call of a function, coroutine function, or generator function.

    `root` makes each call a run of its own in the report. `size` gets the arguments and
    returns how large the input is. `memo_probe` finds calls with repeated arguments,
    `flow` declares which data a call reads and writes, and `track` names the arguments
    whose changes are followed.
    """
    if function is None:
        return functools.partial(_trace, options=(name, root, tags, size, memo_probe, flow, track))
    return _trace(function, options=(name, root, tags, size, memo_probe, flow, track))


def _trace(function: Any, options: Any) -> Any:
    if not enabled():
        return function
    if isinstance(function, (classmethod, staticmethod)):
        return type(function)(_trace(function.__func__, options))
    if isinstance(function, property):
        getter = function.fget and _trace(function.fget, options)
        return property(getter, function.fset, function.fdel, function.__doc__)
    if inspect.isclass(function):
        raise TypeError("trace measures functions; use trace_class for the methods of a class")
    name, root, tags, size, memo_probe, flow, track = options
    place = Place(function, name, root, tags)
    suspends = (
        inspect.iscoroutinefunction(function)
        or inspect.isgeneratorfunction(function)
        or inspect.isasyncgenfunction(function)
    )
    recorder = None
    if size or memo_probe or flow or track:
        if suspends and (size or memo_probe or track):
            raise TypeError(
                f"{place.name}: size, memo_probe, and track need a function that returns "
                "without stopping; use them on the synchronous functions it calls"
            )
        recorder = Recorder(function, size, memo_probe, flow, track)
    if inspect.iscoroutinefunction(function):
        return _coroutine(function, place, recorder)
    if inspect.isgeneratorfunction(function):
        return _generator(function, place, recorder)
    if inspect.isasyncgenfunction(function):
        return _async_generator(function, place, recorder)
    return _recorded(function, place, recorder) if recorder else _plain(function, place)


C = TypeVar("C", bound=type)
_NO_OPTIONS = (None, False, (), None, False, False, ())


@overload
def trace_class(cls: C, /) -> C: ...


@overload
def trace_class(*, include_private: bool = False) -> Callable[[C], C]: ...


def trace_class(cls: Any = None, /, *, include_private: bool = False) -> Any:
    """Traces the methods that a class defines itself, without the private ones."""
    if cls is None:
        return functools.partial(trace_class, include_private=include_private)
    for name, member in list(vars(cls).items()):
        is_method = inspect.isfunction(member) or isinstance(member, (classmethod, staticmethod))
        if is_method and (include_private or not name.startswith("_")):
            setattr(cls, name, _trace(member, _NO_OPTIONS))
    return cls


_blocks: dict[tuple[CodeType, int, str], int] = {}


class span:
    """Measures a block: `with span("parse"): ...`, also around an `await`."""

    __slots__ = ("_call", "_driver", "_head", "_parent", "_track", "_waits")

    def __init__(self, name: str, *, root: bool = False, tags: Sequence[str] = ()) -> None:
        track = self._track = get_track()
        self._head = 0
        self._driver: Driver | None = None
        self._call = self._parent = 0
        self._waits = False
        if track.number is None:
            return
        frame = sys._getframe(1)
        code = frame.f_code
        # Such a frame can stop inside the block, and other work would run in between.
        self._waits = bool(code.co_flags & SUSPENDS)
        key = (code, frame.f_lasti, name)
        head = _blocks.get(key)
        if head is None:
            flags = ROOT if root else 0
            head = register(name, code.co_filename, frame.f_lineno, tags, flags)
            if len(_blocks) < 1 << 16:
                _blocks[key] = head
        self._head = head

    def __enter__(self) -> span:
        head = self._head
        if not head:
            return self
        track = self._track
        call = self._call = new_id()
        parent = self._parent = current.get()
        if self._waits:
            driver = self._driver = track.driver
            head |= ASYNC if driver else ASYNC | DETACHED
        if head & ROOT:
            processor_time(track)
        track.events.extend((head, call, parent, now()))
        current.set(call)
        if self._driver:
            self._driver.blocks.append(call)
            track.events.extend((_wire.KIND_RESUME, call, 0, now()))
        return self

    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        if not self._head:
            return
        # The block may end on another thread than the one it began on.
        track = get_track() if self._waits else self._track
        events = track.events
        call = self._call
        current.set(self._parent)
        driver = self._driver
        if driver:
            events.extend((_wire.KIND_SUSPEND, call, 0, now()))
            if call in driver.blocks:
                driver.blocks.remove(call)
        if self._head & ROOT:
            processor_time(track)
        events.extend((CANCELLED if kind else END, call, 0, now()))
        if len(events) >= LIMIT:
            track.deliver()


def size(value: int) -> None:
    """Declares the size of the input of the innermost traced function."""
    call = current.get()
    if call:
        emit(get_track(), _wire.KIND_SIZE, call, min(max(int(value), 0), (1 << 64) - 1))
