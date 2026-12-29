"""`%load_ext spanscope.notebook`, then `%%spanscope` shows the report of a cell."""

from __future__ import annotations

import html
import tempfile
from pathlib import Path
from typing import Any

import spanscope

from . import _record

_folder: tempfile.TemporaryDirectory[str] | None = None


def _start() -> None:
    global _folder
    if not _record._state.collecting:
        _folder = tempfile.TemporaryDirectory(prefix="spanscope-")
        output = Path(_folder.name) / "profile.json"
        spanscope.init(output=output, program="notebook", overwrite=True, auto_flush=False)


def report_html(height: int = 720) -> str:
    """The report of everything recorded until now, as a frame for a notebook."""
    profile = Path(spanscope.flush())
    with tempfile.TemporaryDirectory(prefix="spanscope-") as folder:
        # Everything in one page: a notebook cannot load files next to it.
        spanscope.report(
            profile, "--no-open", "--output", folder, "--inline-limit-mib", str(1 << 10)
        )
        page = (Path(folder) / "index.html").read_text(encoding="utf-8")
    return (
        f'<iframe srcdoc="{html.escape(page)}" style="width:100%;height:{height}px;border:0"'
        ' sandbox="allow-scripts allow-downloads"></iframe>'
    )


class Report:
    """Shows the report where a notebook displays a value."""

    def __init__(self) -> None:
        self.html = report_html()

    def _repr_html_(self) -> str:
        return self.html

    def __repr__(self) -> str:
        return "<spanscope report: open this notebook in a browser to see it>"


def load_ipython_extension(shell: Any) -> None:
    def measure(line: str, cell: str) -> None:
        """Runs the cell as one run called by the text after `%%spanscope`."""
        from IPython.display import display

        _start()
        with spanscope.span(line.strip() or "cell", root=True):
            result = shell.run_cell(cell)
        if result.success:
            display(Report())  # type: ignore[no-untyped-call,unused-ignore]

    shell.register_magic_function(measure, magic_kind="cell", magic_name="spanscope")
