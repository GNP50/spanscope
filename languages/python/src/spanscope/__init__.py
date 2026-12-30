"""Find out which functions make a program slow, and why.

    import spanscope

    @spanscope.trace(root=True)
    def run(): ...

The profile, `spanscope.json`, is written when the program ends, and
`python -m spanscope report spanscope.json --open` shows it. Everything else is in the
documentation of the functions below.
"""

from __future__ import annotations

import os as _os
import struct as _struct
import sys as _sys
from typing import Literal as _Literal

from . import _record, _wire
from ._context import Context, Thread, ThreadPoolExecutor, gather, patch, propagate
from ._data import Flow, Probe, flow, probe
from ._memo import MemoStats, VerifyError, memo, memo_clear, memo_stats
from ._record import Unavailable, flush
from ._trace import size, span, trace, trace_class
from ._values import tracked
from ._version import __version__

if _sys.version_info >= (3, 11):
    from ._context import TaskGroup

__all__ = [
    "Context",
    "Flow",
    "MemoStats",
    "Probe",
    "TaskGroup",
    "Thread",
    "ThreadPoolExecutor",
    "Unavailable",
    "VerifyError",
    "__version__",
    "attribute",
    "flow",
    "flush",
    "gather",
    "init",
    "memo",
    "memo_clear",
    "memo_stats",
    "metric",
    "outcome",
    "patch",
    "probe",
    "propagate",
    "report",
    "size",
    "span",
    "trace",
    "trace_class",
    "tracked",
]
if _sys.version_info < (3, 11):
    __all__.remove("TaskGroup")


def init(
    *,
    output: str | _os.PathLike[str] | None = None,
    format: _Literal["json", "gzip", "text"] | None = None,
    sample_rate: float | None = None,
    max_roots: int | None = None,
    subtract_overhead: bool | None = None,
    overwrite: bool | None = None,
    program: str | None = None,
    version: str | None = None,
    git_sha: str | None = None,
    auto_flush: bool | None = None,
) -> None:
    """Sets what is recorded and where it goes. Only needed for other than the defaults.

    Call it once, before the first traced call. What is left out comes from environment
    variables such as `SPANSCOPE_OUTPUT`, then from the defaults. Raises `Unavailable`
    when nothing can be collected here, and `ValueError` for settings that are not valid.
    """
    if not _record.enabled():
        return
    if _record._state.collecting:
        raise ValueError("spanscope already collects: call init before the first traced call")
    ffi = _record.library()
    try:
        _record.start(
            output=None if output is None else _os.fspath(output),
            format=format,
            sample_rate=sample_rate,
            max_roots=max_roots,
            subtract_overhead=subtract_overhead,
            overwrite=overwrite,
            program=program,
            version=version,
            git_sha=git_sha,
            auto_flush=auto_flush,
        )
    except ffi.SpanscopeError.Config as error:
        raise ValueError(str(error)) from None


def metric(name: str, value: float) -> None:
    """Sets a number of the open runs, for example how many rows were read."""
    call = _record.current.get()
    if call:
        number = _record.name_id(name)
        if number is not None:
            bits = _struct.unpack("<Q", _struct.pack("<d", value))[0]
            _record.emit(_record.get_track(), _wire.KIND_METRIC, call, bits, number)


def attribute(name: str, value: object) -> None:
    """Sets a text of the open runs, for example where the rows came from."""
    call = _record.current.get()
    if call:
        number = _record.name_id(name)
        if number is not None:
            text = str(value).encode("utf-8", "backslashreplace")
            track = _record.get_track()
            _record.emit_payload(track, _wire.KIND_ATTRIBUTE, call, text, number)


def outcome(value: object) -> None:
    """Says how the open runs ended, to compare runs that ended alike."""
    call = _record.current.get()
    if call:
        text = str(value).encode("utf-8", "backslashreplace")
        _record.emit_payload(_record.get_track(), _wire.KIND_OUTCOME, call, text)


def report(profile: str | _os.PathLike[str], *options: str) -> str:
    """Writes the report of a profile, like `spanscope report`, and returns its output.

    Raises `ValueError` when that fails.
    """
    found = _record.library().report([_os.fspath(profile), *options])
    if not found.success:
        raise ValueError(found.errors.strip())
    return str(found.output)
