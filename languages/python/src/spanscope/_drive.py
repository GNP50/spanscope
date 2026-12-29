"""Follows coroutines and generators: when they run, and when they only wait."""

from __future__ import annotations

import types
import weakref
from collections.abc import Callable, Generator
from typing import Any

from . import _wire
from ._record import LIMIT, Track, current, get_track, now

SUSPEND = _wire.KIND_SUSPEND
RESUME = _wire.KIND_RESUME
OVERHEAD = _wire.KIND_OVERHEAD
END = _wire.KIND_END
CANCELLED = _wire.KIND_END | _wire.FLAG_CANCELLED << 8


class Driver:
    """Something that can stop and go on: it runs between `resume` and `suspend`."""

    __slots__ = (
        "before",
        "blocks",
        "call",
        "inner",
        "outer",
        "last",
        "start",
        "steps",
        "stop",
        "track",
        "value",
    )

    # Nanoseconds that measuring one step adds inside of the call, and to whoever runs it.
    # The engine knows only the cost of whole calls. Set by the calibration.
    step_cost = (0, 0)

    def __init__(
        self, call: int, inner: int, start: int = RESUME, stop: int = SUSPEND, value: int = 0
    ) -> None:
        self.call = call
        # The innermost open call inside, while this does not run.
        self.inner = inner
        # Kinds and value of the events around every step.
        self.start = start
        self.stop = stop
        # What to write instead of `stop` after the last step.
        self.last = stop | _wire.FLAG_LAST << 8 if stop != SUSPEND else stop
        self.value = value
        self.steps = 0
        # Blocks inside it that are open now. They stop and go on with it.
        self.blocks: list[int] = []
        self.before = 0
        self.outer: Driver | None = None
        self.track: Track | None = None

    def resume(self) -> None:
        self.steps += 1
        self.track = track = get_track()
        self.before = current.get()
        current.set(self.inner)
        self.outer = track.driver
        track.driver = self
        events = track.events
        events.extend((self.start, self.call, self.value, now()))
        for block in self.blocks:
            events.extend((RESUME, block, 0, now()))

    def suspend(self, last: bool = False) -> None:
        track = self.track
        assert track is not None
        events = track.events
        for block in reversed(self.blocks):
            events.extend((SUSPEND, block, 0, now()))
        inside, outside = self.step_cost
        if last and inside:
            events.extend((OVERHEAD, self.call, self.steps * inside, now()))
        events.extend((self.last if last else self.stop, self.call, 0, now()))
        track.driver = self.outer
        self.inner = current.get()
        current.set(self.before)
        if last and outside and self.before:
            events.extend((OVERHEAD, self.before, self.steps * outside, now()))
        if len(events) >= LIMIT:
            track.deliver()

    def end(self, cancelled: bool) -> None:
        """Writes the end of the call."""
        get_track().events.extend((CANCELLED if cancelled else END, self.call, 0, now()))


# Futures of work that was started elsewhere, with what to write when a coroutine has
# waited for one of them. A coroutine that awaits a future yields that future.
awaited: weakref.WeakKeyDictionary[Any, Callable[[], None]] = weakref.WeakKeyDictionary()


@types.coroutine
def steps(driver: Any, awaitable: Any) -> Generator[Any, Any, Any]:
    """Awaits `awaitable`, telling the driver about every step."""
    value: Any = None
    error: BaseException | None = None
    yielded: Any = None
    while True:
        driver.resume()
        if yielded is not None and awaited:
            join = awaited.get(yielded)
            if join is not None and yielded.done():
                join()
        ended = True
        try:
            if error is None:
                yielded = awaitable.send(value)
            else:
                yielded = awaitable.throw(error)
            ended = False
        except StopIteration as stop:
            return stop.value
        finally:
            driver.suspend(ended)
        try:
            value = yield yielded
            error = None
        except GeneratorExit:
            # Nobody waits any more. Its `finally` blocks run now.
            driver.resume()
            try:
                awaitable.close()
            finally:
                driver.suspend(True)
            raise
        except BaseException as raised:  # noqa: BLE001
            error = raised
