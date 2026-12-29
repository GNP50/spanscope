#!/usr/bin/env python3
"""Put the engine where the Go module links it.

    scripts/build_go.py [--library PLATFORM=PATH ...]

The module holds one static library for each platform, named like `linux-amd64`,
`darwin-arm64`, or `linux-amd64-musl`. Without `--library` it compiles `spanscope-ffi` for this
machine. On Windows cgo needs MinGW, and so does the library.
"""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
MODULE = ROOT / "languages/go"
WINDOWS = "x86_64-pc-windows-gnu"


def this_platform():
    system = {"Darwin": "darwin", "Windows": "windows"}.get(platform.system(), "linux")
    machine = {"x86_64": "amd64", "aarch64": "arm64"}.get(
        platform.machine().lower(), platform.machine().lower())
    is_musl = system == "linux" and platform.libc_ver()[0] != "glibc"
    return f"{system}-{machine}" + ("-musl" if is_musl else "")


def place(name, library):
    target = MODULE / "lib" / name / "libspanscope_ffi.a"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.unlink(missing_ok=True)
    shutil.copy(library, target)
    # The `strip` of this machine cannot read the files of another architecture; the release
    # strips those where it builds them.
    if name == this_platform() and name.startswith("linux") and shutil.which("strip"):
        # Without the names of local symbols and lines, which only a debugger needs.
        subprocess.run(["strip", "--strip-debug", target], check=True)


def copy_library(profile):
    is_windows = os.name == "nt"
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                    "-p", "spanscope-ffi", *(["--target", WINDOWS] if is_windows else [])],
                   cwd=ROOT, check=True)
    folder = ROOT / "target" / (WINDOWS if is_windows else "")
    place(this_platform(),
          folder / ("debug" if profile == "dev" else profile) / "libspanscope_ffi.a")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", action="append", default=[], metavar="PLATFORM=PATH")
    options = parser.parse_args()
    if not options.library:
        copy_library("release")
    for library in options.library:
        name, _, path = library.partition("=")
        place(name, path)


if __name__ == "__main__":
    main()
