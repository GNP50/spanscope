"""The clock of all events: monotonic nanoseconds, or for tests one that stands still."""

import os
import time
from collections.abc import Callable

now: Callable[[], int] = time.monotonic_ns
# Set by the conformance suite: time passes only in `advance`.
is_fake = os.environ.get("SPANSCOPE_FAKE_CLOCK") == "1"

if is_fake:
    _time = 0

    def _fake_now() -> int:
        return _time

    now = _fake_now


def advance(nanoseconds: int) -> None:
    """Lets time pass on the fake clock."""
    global _time
    _time += nanoseconds
