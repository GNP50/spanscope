"""Collects events and hands them to the engine in blocks.

Events wait in one list per thread, four integers each. Appending them with one call of
`list.extend` cannot be interrupted halfway, not even by a signal handler, and packing a
whole block at once costs less than packing every event. The format is described in
`site/src/content/docs/project/events.md`.
"""

from __future__ import annotations

import array
import atexit
import contextvars
import itertools
import os
import platform
import struct
import sys
import threading
import weakref
from collections.abc import Callable, Sequence
from typing import TYPE_CHECKING, Any

from . import _clock, _wire
from ._version import __version__

if TYPE_CHECKING:
    from . import _ffi

now = _clock.now
# Words of a full block: 2048 events, 64 KiB.
LIMIT = 4 * 2048

# Numbers of calls, spawns, and attachments. `next` on a count is atomic.
new_id: Callable[[], int] = itertools.count(1).__next__
# The innermost open call, 0 outside of any. It follows threads and tasks like every
# context variable, so asyncio needs no code of its own.
current: contextvars.ContextVar[int] = contextvars.ContextVar("spanscope", default=0)


class Unavailable(RuntimeError):
    """Raised by explicit calls when nothing can be collected in this process."""


class Track:
    """The events of one thread."""

    def __init__(self, number: int | None) -> None:
        self.number = number
        self.events: list[int] = []
        self.lock = threading.Lock()
        # The coroutine or generator that runs here now, for the blocks inside it.
        self.driver: Any = None
        # Functions that `spanscope run` has seen starting: code, call, and caller.
        self.open: list[tuple[Any, int, int]] = []

    def deliver(self, wait: bool = False) -> None:
        """Submits what was recorded. Never raises: the program goes on without it.

        A flush waits for a delivery of the thread itself, but not forever: it may have
        interrupted that delivery in a signal handler.
        """
        start = now()
        if not self.lock.acquire(blocking=wait, timeout=1 if wait else -1):
            return
        events = self.events
        try:
            words = events[:]
            del events[: len(words)]
            if self.number is None or not words:
                return
            block = array.array("Q", words)
            if sys.byteorder == "big":
                block.byteswap()
            address, count = block.buffer_info()
            _library().submit_at(self.number, address, count * 8)
        except Exception:  # noqa: BLE001
            _lose(len(self.events) // 4)
        finally:
            self.lock.release()
        spent = now() - start
        if spent > 0 and not wait:
            # The engine takes this out of the time of the call that had to wait.
            events.extend((_wire.KIND_OVERHEAD, current.get(), spent, now()))


class _Holder:
    """Ends the track with its thread, when the thread-local storage goes away."""

    def __init__(self, track: Track) -> None:
        self.track = track

    def __del__(self) -> None:
        track = self.track
        try:
            track.deliver()
            _tracks.discard(track)
            if track.number is not None and _state.library is not None:
                number, track.number = track.number, None
                _state.library.track_close(number)
        except Exception:  # noqa: BLE001, S110
            pass


class _Local(threading.local):
    """`local.track` exists after the first event of a thread."""

    track: Track
    holder: _Holder


class _State:
    library: Any = None
    # Whether starting was tried, so that a failure is reported once.
    tried = False
    starting = False
    collecting = False
    forked = False


local = _Local()
_state = _State()
_tracks: weakref.WeakSet[Track] = weakref.WeakSet()
_start_lock = threading.RLock()


def enabled() -> bool:
    """`SPANSCOPE_ENABLED=0` turns the package off without a change to the program."""
    return os.environ.get("SPANSCOPE_ENABLED", "1").strip().lower() not in ("0", "false", "off")


def warn(message: str) -> None:
    print(f"spanscope: {message}", file=sys.stderr)


def _library() -> Any:
    """Loads the engine once."""
    if _state.library is None:
        from . import _ffi

        version = _ffi.contract_version()
        if version != _wire.CONTRACT_VERSION:
            raise Unavailable(
                f"the library speaks version {version} of the event format, this package "
                f"version {_wire.CONTRACT_VERSION}; reinstall spanscope-python"
            )
        _state.library = _ffi
    return _state.library


def library() -> Any:
    """The engine, for commands that do not collect."""
    try:
        return _library()
    except Unavailable:
        raise
    except Exception as error:
        raise Unavailable(f"could not load the spanscope library: {error}") from error


def is_child() -> bool:
    """Whether `multiprocessing` started this process."""
    multiprocessing = sys.modules.get("multiprocessing.process")
    return multiprocessing is not None and multiprocessing.parent_process() is not None


def own_output(output: str | None) -> str | None:
    """Every process writes its own profile: `shop.json` becomes `shop.1234.json`."""
    if not is_child():
        return output
    from pathlib import Path

    path = Path(output or os.environ.get("SPANSCOPE_OUTPUT") or "spanscope.json")
    return str(path.with_name(f"{path.stem}.{os.getpid()}{path.suffix}"))


def start(**settings: Any) -> None:
    """Starts the collection. Raises when that is impossible."""
    with _start_lock:
        _state.starting = True
        try:
            _start(settings)
        finally:
            _state.tried = True
            _state.starting = False


def _start(settings: dict[str, Any]) -> None:
    ffi: _ffi = library()  # type: ignore[valid-type]
    is_gil_enabled = getattr(sys, "_is_gil_enabled", lambda: True)
    runtime = ffi.Runtime(  # type: ignore[attr-defined]
        language="python",
        version=platform.python_version(),
        package="spanscope-python",
        package_version=__version__,
        parallelism=(
            ffi.Parallelism.WAITS  # type: ignore[attr-defined]
            if is_gil_enabled()
            else ffi.Parallelism.THREADS  # type: ignore[attr-defined]
        ),
    )
    auto_flush = settings.pop("auto_flush", None)
    if auto_flush is None:
        auto_flush = os.environ.get("SPANSCOPE_AUTO_FLUSH", "1") not in ("0", "false", "no")
    form = settings.pop("format", None)
    if form is not None:
        form = ffi.OutputFormat[form.upper()]  # type: ignore[attr-defined]
    if settings.get("program") is None:
        settings["program"] = _program()
    settings["output"] = own_output(settings.get("output"))
    config = ffi.Config(  # type: ignore[attr-defined]
        origin_ns=0 if _clock.is_fake else now(), format=form, **settings
    )
    ffi.start(config, runtime)  # type: ignore[attr-defined]
    _state.collecting = True
    if auto_flush:
        _flush_at_exit()
    if not _clock.is_fake:
        from ._calibrate import measure, measure_steps

        ffi.calibrate(*measure())  # type: ignore[attr-defined]
        measure_steps()


def _program() -> str:
    main = sys.modules.get("__main__")
    spec = getattr(main, "__spec__", None)
    if spec is not None and spec.name:
        return str(spec.name).removesuffix(".__main__")
    return os.path.splitext(os.path.basename(sys.argv[0] or "python"))[0] if sys.argv else "python"


def _flush_at_exit() -> None:
    def last_flush() -> None:
        if not _state.collecting:
            return
        try:
            flush()
        except Exception as error:  # noqa: BLE001
            warn(f"could not write the profile: {error}")

    if is_child():
        # These processes end without the handlers of `atexit`.
        from multiprocessing import util

        util.Finalize(None, last_flush, exitpriority=0)
    else:
        atexit.register(last_flush)


def make_track() -> Track:
    """The track of this thread, made at its first event. Starts the collection then."""
    if not _state.tried and enabled():
        with _start_lock:
            if _state.starting:
                # A signal handler interrupted the start. Its events are lost.
                return Track(None)
            if not _state.tried:
                try:
                    start()
                except Exception as error:  # noqa: BLE001
                    warn(f"{error}; the program runs without a profile")
    number = None
    if _state.forked and is_child():
        _state.forked = False
        warn('a process made by fork writes no profile; use multiprocessing.get_context("spawn")')
    if _state.collecting:
        try:
            thread = threading.current_thread()
            # Called the same in every language.
            name = "main" if thread is threading.main_thread() else thread.name
            number = _library().track_open(name)
        except Exception:  # noqa: BLE001, S110
            pass
    track = Track(number)
    local.track = track
    local.holder = _Holder(track)
    _tracks.add(track)
    return track


def get_track() -> Track:
    try:
        return local.track
    except AttributeError:
        return make_track()


def is_collecting() -> bool:
    """Whether events of this thread reach the engine."""
    return get_track().number is not None


def _lose(events: int) -> None:
    try:
        if events > 0 and _state.library is not None:
            _state.library.lose(events)
    except Exception:  # noqa: BLE001, S110
        pass


def _after_fork() -> None:
    # The engine refuses the child. Its events must not pile up either.
    if not _state.tried:
        # A server that only waits to be forked: its children start on their own.
        return
    _state.collecting = False
    for track in list(_tracks):
        track.number = None
        track.events.clear()
        track.lock = threading.Lock()
    _state.forked = True
    if hasattr(local, "track"):
        # The next event finds out that there is no profile, and says so.
        del local.track


if hasattr(os, "register_at_fork"):
    os.register_at_fork(after_in_child=_after_fork)


def flush() -> str:
    """Writes everything recorded until now and returns the path of the profile."""
    if not _state.collecting:
        raise Unavailable("spanscope collects nothing in this process")
    for track in list(_tracks):
        track.deliver(wait=True)
    path: str = _library().flush(get_track().number, now())
    return path


def words_of(payload: bytes) -> Sequence[int]:
    """A payload as words, filled up to whole records."""
    padded = payload + bytes(-len(payload) % _wire.RECORD_SIZE)
    return struct.unpack(f"<{len(padded) // 8}Q", padded)


_names: dict[str, int] = {}


def name_id(name: str) -> int | None:
    """Registers a name once. `None` when the engine takes no more names."""
    number = _names.get(name)
    if number is None:
        try:
            number = _names[name] = _library().intern(name)
        except Exception:  # noqa: BLE001
            return None
    return number


def emit(track: Track, kind: int, call: int, value: int = 0, name: int = 0) -> None:
    events = track.events
    events.extend((kind | name << 32, call, value, now()))
    if len(events) >= LIMIT:
        track.deliver()


def emit_payload(track: Track, kind: int, call: int, payload: bytes, name: int = 0) -> None:
    """`kind` includes the flags."""
    head = kind | _wire.FLAG_PAYLOAD << 8 | name << 32
    events = track.events
    events.extend((head, call, len(payload), now(), *words_of(payload)))
    if len(events) >= LIMIT:
        track.deliver()
