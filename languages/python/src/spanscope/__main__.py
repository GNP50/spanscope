"""The command `spanscope`, also as `python -m spanscope`."""

from __future__ import annotations

import argparse
import os
import sys
from collections.abc import Sequence

from . import _record

USAGE = """\
usage: spanscope run [options] program.py [arguments]
       spanscope run [options] -m module [arguments]
       spanscope report PROFILE [options]

run     Measures the functions of a program without a change to it (Python 3.12).
report  Makes a report from a profile. See `spanscope report --help`.
"""


def _run(arguments: Sequence[str]) -> int:
    parser = argparse.ArgumentParser(
        prog="spanscope run",
        description="Measures the functions of a program without a change to it. "
        "Without --include these are the functions in the folder of the program.",
    )
    parser.add_argument("-o", "--output", help="the profile, spanscope.json if left out")
    parser.add_argument(
        "--include",
        action="append",
        default=[],
        metavar="MODULE",
        help="measure this module or package instead, also an installed one; can be repeated",
    )
    parser.add_argument(
        "--exclude",
        action="append",
        default=[],
        metavar="MODULE",
        help="leave out this module or package; can be repeated",
    )
    parser.add_argument("-m", dest="is_module", action="store_true", help="run a module")
    parser.add_argument("program", help="a file, or with -m the name of a module")
    parser.add_argument("arguments", nargs=argparse.REMAINDER, help="passed to the program")
    options = parser.parse_args(arguments)

    import spanscope

    from . import _auto

    name = os.path.splitext(os.path.basename(options.program))[0]
    try:
        spanscope.init(output=options.output, program=name)
        spanscope.patch()
        _auto.run(
            options.program,
            options.arguments,
            is_module=options.is_module,
            include=options.include,
            exclude=options.exclude,
        )
    except (_auto.NotAvailable, _record.Unavailable, ValueError) as error:
        _record.warn(str(error))
        return 1
    return 0


def main(arguments: Sequence[str] | None = None) -> int:
    given = list(sys.argv[1:] if arguments is None else arguments)
    command = given.pop(0) if given else "--help"
    if command == "run":
        return _run(given)
    if command == "report":
        try:
            found = _record.library().report(given)
        except _record.Unavailable as error:
            _record.warn(str(error))
            return 1
        sys.stdout.write(found.output)
        sys.stderr.write(found.errors)
        return 0 if found.success else 1
    if command in ("--version", "-V"):
        from ._version import __version__

        print(f"spanscope-python {__version__}")
        return 0
    is_help = command in ("--help", "-h", "help")
    (sys.stdout if is_help else sys.stderr).write(USAGE)
    return 0 if is_help else 2


if __name__ == "__main__":
    sys.exit(main())
