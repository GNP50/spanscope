"""Measures the functions of a program without a change to it, with `sys.monitoring`."""

from __future__ import annotations

import fnmatch
import os
import sys
import sysconfig
from collections.abc import Callable, Iterator, Sequence
from types import CodeType, FrameType
from typing import Any

from . import _drive, _trace
from ._calibrate import CALLS, measure, measure_steps
from ._record import LIMIT, current, get_track, library, new_id, now

NAME = "spanscope"
END, CANCELLED = _drive.END, _drive.CANCELLED


def _nothing() -> None:
    pass


class NotAvailable(RuntimeError):
    pass


def _library_folders() -> tuple[str, ...]:
    """Where installed packages and the standard library are."""
    names = ("stdlib", "platstdlib", "purelib", "platlib")
    folders = {os.path.realpath(sysconfig.get_path(name)) for name in names}
    folders.update(os.path.realpath(path) for path in sys.path if path.endswith("-packages"))
    return tuple(folder + os.sep for folder in folders)


class Selection:
    """Which functions are measured: those of the program, or of the modules asked for."""

    def __init__(self, include: Sequence[str], exclude: Sequence[str], folder: str) -> None:
        self.include = tuple(include)
        self.exclude = tuple(exclude)
        self.folder = os.path.realpath(folder) + os.sep
        self.libraries = _library_folders()
        self.own = os.path.dirname(os.path.realpath(__file__)) + os.sep

    def has(self, code: CodeType, module: str) -> bool:
        name = code.co_name
        # Bodies of modules and classes, comprehensions, and code without a file.
        if name.startswith("<") and name != "<lambda>" or not code.co_flags & 0x2:
            return False
        path = code.co_filename
        if path.startswith("<"):
            return False
        path = os.path.realpath(path)
        if path.startswith(self.own) or _matches(module, self.exclude):
            return False
        if self.include:
            return _matches(module, self.include)
        return path.startswith(self.folder) and not path.startswith(self.libraries)


def _matches(module: str, patterns: Sequence[str]) -> bool:
    """`shop` stands for the package and everything in it."""
    return any(
        module == pattern or module.startswith(f"{pattern}.") or fnmatch.fnmatch(module, pattern)
        for pattern in patterns
    )


class Monitor:
    """Turns what the interpreter reports into events."""

    def __init__(self, selection: Selection) -> None:
        self.selection = selection
        # By identity: the hash of code covers all its instructions, on every call.
        self.heads: dict[int, int] = {}
        self.codes: list[CodeType] = []
        # Generators and coroutines that have started, by their frame.
        self.suspended: dict[FrameType, _drive.Driver] = {}

    def start(self) -> None:
        monitoring = getattr(sys, "monitoring", None)
        if monitoring is None:
            version = ".".join(map(str, sys.version_info[:2]))
            raise NotAvailable(f"spanscope run needs Python 3.12, this is {version}; use @trace")
        tool = monitoring.PROFILER_ID
        owner = monitoring.get_tool(tool)
        if owner is not None:
            raise NotAvailable(f"another profiler is active: {owner}")
        monitoring.use_tool_id(tool, NAME)
        self.tool = tool
        self.monitoring = monitoring
        events = monitoring.events
        self.local = events.PY_RETURN | events.PY_YIELD | events.PY_RESUME
        self.disable = monitoring.DISABLE
        callbacks: dict[int, Callable[..., Any]] = {
            events.PY_START: self.started,
            events.PY_RETURN: self.returned,
            events.PY_YIELD: self.yielded,
            events.PY_RESUME: self.resumed,
            events.PY_THROW: self.resumed,
            events.PY_UNWIND: self.unwound,
        }
        for event, callback in callbacks.items():
            monitoring.register_callback(tool, event, callback)
        # These two are reported for every function; the others only where it matters.
        monitoring.set_events(tool, events.PY_START | events.PY_UNWIND | events.PY_THROW)

        self.calibrate()

    def calibrate(self) -> None:
        """These callbacks cost more than `@trace`, for which the engine was told."""

        def steps() -> Iterator[None]:
            for _ in range(CALLS):
                yield

        for code, flags in ((_nothing.__code__, 0), (steps.__code__, _trace.ASYNC)):
            head = _trace.register("spanscope.calibrate", __file__, 1, (), flags)
            self.heads[id(code)] = head
            self.codes.append(code)
            self.monitoring.set_local_events(self.tool, code, self.local)
        try:
            library().calibrate(*measure(_nothing))
            measure_steps(steps)
        except Exception:  # noqa: BLE001, S110
            pass

    def stop(self) -> None:
        self.monitoring.set_events(self.tool, 0)
        self.monitoring.free_tool_id(self.tool)

    def started(self, code: CodeType, offset: int) -> Any:
        head = self.heads.get(id(code))
        if head is None:
            module = str(sys._getframe(1).f_globals.get("__name__") or "")
            if not self.selection.has(code, module):
                return self.disable
            name = code.co_qualname.replace(".<locals>", "")
            if module and module != "__main__":
                name = f"{module}.{name}"
            flags = _trace.ASYNC if code.co_flags & _trace.SUSPENDS else 0
            head = _trace.register(name, code.co_filename, code.co_firstlineno, (), flags)
            if not head:
                return self.disable
            self.heads[id(code)] = head
            self.codes.append(code)
            self.monitoring.set_local_events(self.tool, code, self.local)
        track = get_track()
        parent = current.get()
        call = new_id()
        if head & _trace.ASYNC:
            track.events.extend((head, call, parent, now()))
            driver = _drive.Driver(call, call)
            self.suspended[sys._getframe(1)] = driver
            driver.resume()
            return None
        track.open.append((code, call, parent))
        track.events.extend((head, call, parent, now()))
        current.set(call)
        return None

    def _ended(self, code: CodeType, cancelled: bool) -> None:
        if code.co_flags & _trace.SUSPENDS:
            driver = self.suspended.pop(sys._getframe(2), None)
            if driver is not None:
                driver.suspend(True)
                driver.end(cancelled)
            return
        track = get_track()
        # A call that began before the measurement has no entry.
        if not track.open or track.open[-1][0] is not code:
            return
        _, call, parent = track.open.pop()
        current.set(parent)
        events = track.events
        events.extend((CANCELLED if cancelled else END, call, 0, now()))
        if len(events) >= LIMIT:
            track.deliver()

    def returned(self, code: CodeType, offset: int, value: object) -> Any:
        self._ended(code, False)

    def unwound(self, code: CodeType, offset: int, error: BaseException) -> Any:
        if id(code) in self.heads:
            # Closing a generator that nobody needs any more is no failure.
            self._ended(code, not isinstance(error, GeneratorExit))

    def yielded(self, code: CodeType, offset: int, value: object) -> Any:
        driver = self.suspended.get(sys._getframe(1))
        if driver is not None:
            driver.suspend()

    def resumed(self, code: CodeType, offset: int, error: object = None) -> Any:
        if id(code) in self.heads:
            driver = self.suspended.get(sys._getframe(1))
            if driver is not None:
                driver.resume()


def run(
    target: str,
    arguments: Sequence[str],
    *,
    is_module: bool,
    include: Sequence[str],
    exclude: Sequence[str],
) -> None:
    """Runs a script or module as `python` would, as one run of the report."""
    import runpy

    folder = os.getcwd()
    if is_module:
        sys.path.insert(0, folder)
    else:
        folder = os.path.dirname(os.path.abspath(target))
        sys.path.insert(0, folder)
    sys.argv = [target, *arguments]
    monitor = Monitor(Selection(include, exclude, folder))
    monitor.start()
    try:
        with _trace.span(os.path.basename(target), root=True):
            if is_module:
                runpy.run_module(target, run_name="__main__", alter_sys=True)
            else:
                runpy.run_path(target, run_name="__main__")
    finally:
        monitor.stop()
