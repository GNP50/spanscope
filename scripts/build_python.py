#!/usr/bin/env python3
"""Build the wheel of the Python package for this platform.

    scripts/build_python.py [--library PATH] [--out DIRECTORY]

Without `--library` it compiles `spanscope-ffi` first. To test from the source tree, set
`PYTHONPATH=languages/python/src`: this script leaves the library there.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

from generate_bindings import LIBRARY, LIBRARY_NAMES
import notices

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/python"


def copy_library(profile, library=None):
    """Puts the library where the package looks for it."""
    if library is None:
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                        "-p", "spanscope-ffi"], cwd=ROOT, check=True)
        library = ROOT / "target" / profile / LIBRARY
    library = Path(library)
    folder = PACKAGE / "src/spanscope"
    # A wheel for one system must not carry the library of another that was built before.
    for name in LIBRARY_NAMES:
        (folder / name).unlink(missing_ok=True)
    shutil.rmtree(PACKAGE / "build", ignore_errors=True)
    target = folder / (library.name if library.name in LIBRARY_NAMES else LIBRARY)
    # A new file: a program that runs now keeps the old one.
    target.unlink(missing_ok=True)
    shutil.copy(library, target)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "target/wheels")
    options = parser.parse_args()
    copy_library("release", options.library)
    notices.write(PACKAGE / "THIRD-PARTY-NOTICES.md")
    options.out.mkdir(parents=True, exist_ok=True)
    subprocess.run([sys.executable, "-m", "pip", "wheel", "--no-deps", "--wheel-dir", options.out,
                    PACKAGE], check=True)


if __name__ == "__main__":
    main()
