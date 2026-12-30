"""`pytest --spanscope`: a profile of the tests, with a run for each test."""

from __future__ import annotations

from collections.abc import Generator
from typing import Any

import pytest


def pytest_addoption(parser: Any) -> None:
    group = parser.getgroup("spanscope")
    group.addoption(
        "--spanscope",
        metavar="PROFILE",
        nargs="?",
        const="spanscope.json",
        default=None,
        help="write a profile with a run for each test (without a name: spanscope.json)",
    )


def pytest_configure(config: Any) -> None:
    output = config.getoption("--spanscope")
    if output is None:
        return
    # Workers of pytest-xdist each write their own file.
    worker = getattr(config, "workerinput", {}).get("workerid")
    if worker:
        stem, dot, suffix = output.rpartition(".")
        output = f"{stem}.{worker}.{suffix}" if dot else f"{output}.{worker}"
    import spanscope

    try:
        spanscope.init(output=output, program="pytest", auto_flush=False)
    except (spanscope.Unavailable, ValueError) as error:
        raise pytest.UsageError(f"--spanscope: {error}") from None
    config.pluginmanager.register(_Runs(), "spanscope-runs")


class _Runs:
    @pytest.hookimpl(hookwrapper=True)
    def pytest_runtest_call(self, item: Any) -> Generator[None, Any, None]:
        import spanscope

        with spanscope.span("test", root=True):
            spanscope.attribute("test", item.nodeid)
            result = yield
            spanscope.outcome("failed" if result.excinfo else "passed")

    def pytest_terminal_summary(self, terminalreporter: Any) -> None:
        import spanscope

        try:
            path = spanscope.flush()
        except Exception as error:  # noqa: BLE001
            terminalreporter.write_line(f"spanscope: no profile was written: {error}")
        else:
            terminalreporter.write_line(f"spanscope: spanscope report {path}")
