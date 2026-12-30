"""Measures what a traced call costs, in nanoseconds more than the plain call.

python examples/overhead.py [rounds]
"""

import os
import statistics
import sys
import tempfile
import time
from collections.abc import Callable
from typing import Any

import spanscope

CALLS = 20_000


def body(value: int) -> int:
    return value


@spanscope.trace(root=True, name="run")
def run(function: Callable[[int], Any]) -> int:
    start = time.perf_counter_ns()
    for value in range(CALLS):
        function(value)
    return time.perf_counter_ns() - start


def block(value: int) -> int:
    with spanscope.span("block"):
        return value


async def coroutine(value: int) -> int:
    return value


def awaited(function: Callable[[int], Any]) -> Callable[[int], Any]:
    def call(value: int) -> None:
        try:
            function(value).send(None)
        except StopIteration:
            pass

    return call


def same(_: int) -> int:
    return 1


def main() -> None:
    rounds = int(sys.argv[1]) if len(sys.argv) > 1 else 9
    folder = tempfile.mkdtemp()
    spanscope.init(output=os.path.join(folder, "profile.json"), auto_flush=False)
    trace = spanscope.trace
    cases: dict[str, tuple[Callable[[int], Any], Callable[[int], Any]]] = {
        "@trace": (body, trace(name="plain")(body)),
        "with span": (body, block),
        "size": (body, trace(name="size", size=same)(body)),
        "memo_probe": (body, trace(name="probe", memo_probe=True)(body)),
        "flow": (body, trace(name="flow", flow=True)(body)),
        "async @trace": (awaited(coroutine), awaited(trace(name="async")(coroutine))),
        "@memo, hit": (body, spanscope.memo(name="memo", key=same)(body)),
    }
    print(f"Python {sys.version.split()[0]}, {rounds} rounds of {CALLS} calls, median (range)")
    results: dict[str, list[float]] = {name: [] for name in cases}
    for _ in range(rounds):
        for name, (plain, measured) in cases.items():
            # Inside a run, where every call is recorded in full.
            results[name].append((run(measured) - run(plain)) / CALLS)
    for name, found in results.items():
        spread = f"{min(found):.0f} to {max(found):.0f}"
        print(f"{name:14} {statistics.median(found):6.0f} ns ({spread})")


if __name__ == "__main__":
    main()
