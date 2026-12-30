"""Measures what tracing one call costs, so that the engine can leave it out.

A traced call reads the clock twice and appends two events. Part of that falls inside the
time of the call, the rest into its caller, where it would look like work.
"""

from __future__ import annotations

import contextlib
from collections.abc import Callable, Iterable, Iterator

from . import _clock
from ._drive import Driver
from ._record import Track, local
from ._trace import trace

ROUNDS = 7
CALLS = 200


def _empty() -> None:
    pass


def _steps() -> Iterator[None]:
    for _ in range(CALLS):
        yield


@contextlib.contextmanager
def _own_track() -> Iterator[Track]:
    """Events that no profile sees."""
    previous = getattr(local, "track", None)
    track = local.track = Track(-1)
    try:
        yield track
    finally:
        track.events.clear()
        if previous is None:
            del local.track
        else:
            local.track = previous


def measure_steps(traced: Callable[[], Iterable[None]] | None = None) -> None:
    """Measures what one step of a generator or coroutine costs."""
    now = _clock.now
    traced = traced or trace(name="spanscope.calibrate")(_steps)
    inner = pair = 1 << 60
    Driver.step_cost = (0, 0)
    with _own_track() as track:
        for _ in range(ROUNDS):
            track.events.clear()
            start = now()
            for _ in _steps():
                pass
            plain = now() - start
            start = now()
            for _ in traced():
                pass
            total = now() - start
            # Without the start and the end of the call: `RESUME`, `SUSPEND`, and so on.
            times = track.events[7:-4:4]
            inside = sum(times[1::2]) - sum(times[::2])
            inner = min(inner, max(0, inside - plain) // CALLS)
            pair = min(pair, max(0, total - plain) // CALLS)
    Driver.step_cost = (inner, max(0, pair - inner))


def measure(traced: Callable[[], None] | None = None) -> tuple[int, int, int, int]:
    """Nanoseconds inside and outside of a call, plain and under a root.

    `traced` is an empty function that something else than `@trace` measures.
    """
    now = _clock.now
    traced = traced or trace(name="spanscope.calibrate")(_empty)
    inner = pair = 1 << 60
    with _own_track() as track:
        # The fastest round: an estimate that is too high would hide real work.
        for _ in range(ROUNDS):
            track.events.clear()
            start = now()
            for _ in range(CALLS):
                _empty()
            plain = now() - start
            start = now()
            for _ in range(CALLS):
                traced()
            total = now() - start
            times = track.events[3::4]
            inside = sum(times[1::2]) - sum(times[::2])
            inner = min(inner, max(0, inside - plain) // CALLS)
            pair = min(pair, max(0, total - plain) // CALLS)
    outer = max(0, pair - inner)
    # Runs cost the same here: what they need in addition happens in the engine.
    return inner, outer, inner, outer
