"""Connects work on other threads and in other tasks with the call that started it."""

from __future__ import annotations

import asyncio
import concurrent.futures
import contextlib
import functools
import inspect
import sys
import threading
from collections.abc import Awaitable, Callable, Coroutine, Iterator
from typing import Any, TypeVar

from . import _drive, _wire
from ._record import Track, current, get_track, local, new_id, now

T = TypeVar("T")

ATTACH = _wire.KIND_ATTACH
DETACH = _wire.KIND_DETACH
LAST = _wire.FLAG_LAST << 8
# The attachment comes and goes with the steps of a task.
IN_STEPS = _wire.FLAG_ASYNC << 8


class Context:
    """The call that was open in `propagate()`, for work that runs elsewhere."""

    def __init__(self) -> None:
        self.parent = current.get()
        self.spawn = 0
        self._track: Track | None = None
        # Attachments that have not ended yet.
        self._open: set[int] = set()
        self._begin()

    def _begin(self) -> None:
        if self.parent:
            self._track = track = get_track()
            self.spawn = new_id()
            track.events.extend((_wire.KIND_SPAWN, self.spawn, self.parent, now()))

    def _attachment(self) -> int:
        """The number of a new attachment, 0 outside of any call."""
        if not self.parent:
            return 0
        if not self.spawn:
            # Used again after `join_point`.
            self._begin()
        # The start of the work must be known before the work itself.
        track = self._track
        if track is not None and track is not getattr(local, "track", None):
            track.deliver(wait=True)
        attachment = new_id()
        self._open.add(attachment)
        return attachment

    @contextlib.contextmanager
    def attach(self) -> Iterator[None]:
        """Makes calls on this thread children of the call, until the block ends."""
        attachment = self._attachment()
        if not attachment:
            yield
            return
        track = get_track()
        before = current.get()
        track.events.extend((ATTACH, attachment, self.spawn, now()))
        current.set(self.parent)
        try:
            yield
        finally:
            current.set(before)
            track.events.extend((DETACH | LAST, attachment, 0, now()))
            # Whoever waits for this work goes on after it: the engine must know first.
            track.deliver()
            self._open.discard(attachment)

    def run(self, function: Callable[..., T], /, *args: Any, **kwargs: Any) -> T:
        """Calls a function as part of the call."""
        with self.attach():
            return function(*args, **kwargs)

    def wrap(self, awaitable: Awaitable[T]) -> Coroutine[Any, Any, T]:
        """Makes a coroutine part of the call, whichever task or thread runs it."""
        attachment = self._attachment() if inspect.iscoroutine(awaitable) else 0
        if not attachment:
            return _await(awaitable)
        driver = _drive.Driver(
            attachment, self.parent, ATTACH | IN_STEPS, DETACH | IN_STEPS, self.spawn
        )
        return self._attached(driver, awaitable)

    async def _attached(self, driver: _drive.Driver, coroutine: Any) -> Any:
        try:
            return await _drive.steps(driver, coroutine)
        finally:
            self._open.discard(driver.call)

    def join_point(self) -> None:
        """Declares that the call has waited for all the work it started here."""
        if self.spawn:
            events = get_track().events
            events.extend((_wire.KIND_JOIN, self.spawn, self.parent, now()))
            if not self._open:
                # Now, and not when Python happens to free this object: until then the
                # run would count as unfinished.
                self._release()

    def _release(self) -> None:
        spawn, self.spawn = self.spawn, 0
        # On the track that knows the start, behind a `JOIN` that may still wait there.
        track = self._track
        if track is None or track.number is None:
            track = get_track()
        track.events.extend((_wire.KIND_RELEASE, spawn, 0, now()))

    def __del__(self) -> None:
        if self.spawn:
            try:
                self._release()
            except Exception:  # noqa: BLE001, S110
                pass


async def _await(awaitable: Awaitable[T]) -> T:
    return await awaitable


def propagate() -> Context:
    """Remembers the open call for work that is started now and runs elsewhere."""
    return Context()


# asyncio


def _wrap_all(context: Context, awaitables: Any) -> list[Any]:
    return [context.wrap(one) if inspect.iscoroutine(one) else one for one in awaitables]


async def gather(*awaitables: Awaitable[Any], return_exceptions: bool = False) -> list[Any]:
    """`asyncio.gather`, whose coroutines belong to the open call."""
    context = propagate()
    try:
        return await _gather(*_wrap_all(context, awaitables), return_exceptions=return_exceptions)
    finally:
        context.join_point()


_gather = asyncio.gather


def _patched_gather(*awaitables: Any, **options: Any) -> Any:
    context = propagate()
    future = _gather(*_wrap_all(context, awaitables), **options)
    if context.spawn:
        _drive.awaited[future] = context.join_point
    return future


def _create_task(original: Callable[..., Any]) -> Callable[..., Any]:
    @functools.wraps(original)
    def create_task(coroutine: Any, **options: Any) -> Any:
        if not current.get() or not inspect.iscoroutine(coroutine):
            return original(coroutine, **options)
        context = propagate()
        options["name"] = options.get("name") or getattr(coroutine, "__name__", None)
        task = original(context.wrap(coroutine), **options)
        _drive.awaited[task] = context.join_point
        return task

    return create_task


def _outside(function: Callable[..., T], *args: Any, **kwargs: Any) -> T:
    """Hides the open call: a thread that a pool starts now works for others later."""
    before = current.get()
    current.set(0)
    try:
        return function(*args, **kwargs)
    finally:
        current.set(before)


_run_in_executor = asyncio.BaseEventLoop.run_in_executor


def _run_attached(self: Any, executor: Any, func: Any, *args: Any) -> Any:
    in_threads = executor is None or isinstance(executor, concurrent.futures.ThreadPoolExecutor)
    if not current.get() or not in_threads:
        return _run_in_executor(self, executor, func, *args)
    context = propagate()
    get_track().deliver()
    future: Any = _outside(_run_in_executor, self, executor, context.run, func, *args)
    _drive.awaited[future] = context.join_point
    return future


if sys.version_info >= (3, 11):

    def _group_methods(base: Any) -> dict[str, Any]:
        """`TaskGroup` with one start and one wait for all tasks."""
        enter, leave, create = base.__aenter__, base.__aexit__, base.create_task

        @functools.wraps(enter)
        async def __aenter__(self: Any) -> Any:
            self._spanscope = propagate()
            return await enter(self)

        @functools.wraps(leave)
        async def __aexit__(self: Any, *error: Any) -> Any:
            try:
                return await leave(self, *error)
            finally:
                self._spanscope.join_point()

        @functools.wraps(create)
        def create_task(self: Any, coro: Any, **options: Any) -> Any:
            return create(self, self._spanscope.wrap(coro), **options)

        return {"__aenter__": __aenter__, "__aexit__": __aexit__, "create_task": create_task}

    class TaskGroup(asyncio.TaskGroup):
        """`asyncio.TaskGroup`, whose tasks belong to the open call."""

    for _name, _method in _group_methods(asyncio.TaskGroup).items():
        setattr(TaskGroup, _name, _method)


# Threads


class _Future(concurrent.futures.Future):  # type: ignore[type-arg]
    """Notes who has waited for the result."""

    _spanscope: Context | None

    def result(self, timeout: float | None = None) -> Any:
        try:
            return super().result(timeout)
        finally:
            self._waited()

    def exception(self, timeout: float | None = None) -> BaseException | None:
        try:
            return super().exception(timeout)
        finally:
            self._waited()

    def _waited(self) -> None:
        context = self._spanscope
        if context is not None and self.done() and current.get() == context.parent:
            self._spanscope = None
            context.join_point()


_Pool = concurrent.futures.ThreadPoolExecutor
_submit = _Pool.submit
_shutdown = _Pool.shutdown


def _submit_attached(self: Any, fn: Any, /, *args: Any, **kwargs: Any) -> Any:
    if not current.get():
        return _submit(self, fn, *args, **kwargs)
    context = propagate()
    get_track().deliver()
    future: Any = _outside(_submit, self, context.run, fn, *args, **kwargs)
    if type(future) is concurrent.futures.Future:
        future.__class__ = _Future
        future._spanscope = context  # type: ignore[attr-defined]
        if asyncio._get_running_loop() is None:
            # `shutdown` waits for all of them. An event loop never calls it in between.
            vars(self).setdefault("_spanscope", []).append(future)
    return future


def _shutdown_joined(self: Any, wait: bool = True, *, cancel_futures: bool = False) -> None:
    _shutdown(self, wait, cancel_futures=cancel_futures)
    futures = vars(self).pop("_spanscope", [])
    if wait:
        for future in futures:
            future._waited()


class ThreadPoolExecutor(_Pool):
    """`concurrent.futures.ThreadPoolExecutor`, whose work belongs to the open call."""

    submit = _submit_attached
    shutdown = _shutdown_joined


_start = threading.Thread.start
_join = threading.Thread.join


def _start_attached(self: Any) -> None:
    if current.get():
        context = self._spanscope = propagate()
        get_track().deliver()
        run = self.run

        def attached() -> None:
            # Otherwise the thread would keep itself alive.
            del self.run
            context.run(run)

        self.run = attached
    _start(self)


def _join_attached(self: Any, timeout: float | None = None) -> None:
    _join(self, timeout)
    context = vars(self).get("_spanscope")
    if context is not None and not self.is_alive() and current.get() == context.parent:
        del self._spanscope
        context.join_point()


class Thread(threading.Thread):
    """`threading.Thread`, whose work belongs to the call that starts it."""

    start = _start_attached
    join = _join_attached


_is_patched = False


def patch() -> None:
    """Follows work through the standard library, without a change to the program.

    Covers `threading.Thread`, `ThreadPoolExecutor`, `asyncio.gather`,
    `asyncio.create_task`, `asyncio.to_thread`, and `asyncio.TaskGroup`. Call it before
    other modules are imported: a name they imported from `asyncio` stays as it was.
    """
    global _is_patched
    if _is_patched:
        return
    _is_patched = True
    threading.Thread.start = _start_attached  # type: ignore[method-assign]
    threading.Thread.join = _join_attached  # type: ignore[method-assign]
    _Pool.submit = _submit_attached  # type: ignore[method-assign]
    _Pool.shutdown = _shutdown_joined  # type: ignore[method-assign]
    asyncio.BaseEventLoop.run_in_executor = _run_attached  # type: ignore
    asyncio.gather = _patched_gather
    asyncio.create_task = _create_task(asyncio.create_task)
    if sys.version_info >= (3, 11):
        for name, method in _group_methods(asyncio.TaskGroup).items():
            setattr(asyncio.TaskGroup, name, method)
