#!/usr/bin/env python3
"""Build the npm package of the JavaScript package.

    scripts/build_javascript.py [--library PLATFORM=PATH ...] [--out DIRECTORY]

The package holds one library for each platform, named like `linux-x64`, `darwin-arm64`, or
`linux-x64-musl`. Without `--library` it compiles `spanscope-ffi` for this machine. The
result works from the source tree as well.
"""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess

from generate_bindings import LIBRARY

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/javascript"
LIBRARIES = {"linux": "libspanscope_ffi.so", "darwin": "libspanscope_ffi.dylib",
             "win32": "spanscope_ffi.dll"}


def npm(*arguments):
    if not (PACKAGE / "node_modules").exists():
        subprocess.run([shutil.which("npm"), "ci", "--silent"], cwd=PACKAGE, check=True)
    subprocess.run([shutil.which("npm"), *arguments, "--silent"], cwd=PACKAGE, check=True)


def this_platform():
    system = {"Darwin": "darwin", "Windows": "win32"}.get(platform.system(), "linux")
    machine = {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64"}.get(
        platform.machine().lower(), platform.machine().lower())
    is_musl = system == "linux" and platform.libc_ver()[0] != "glibc"
    return f"{system}-{machine}" + ("-musl" if is_musl else "")


def place(name, library):
    """Puts a library where the package looks for it."""
    target = PACKAGE / "dist/lib" / name / LIBRARIES[name.split("-")[0]]
    target.parent.mkdir(parents=True, exist_ok=True)
    # A new file: a program that runs now keeps the old one.
    target.unlink(missing_ok=True)
    shutil.copy(library, target)


def copy_library(profile):
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                    "-p", "spanscope-ffi"], cwd=ROOT, check=True)
    folder = "debug" if profile == "dev" else profile
    place(this_platform(), ROOT / "target" / folder / LIBRARY)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", action="append", default=[], metavar="PLATFORM=PATH")
    parser.add_argument("--out", type=Path, default=ROOT / "target/packages")
    options = parser.parse_args()
    shutil.rmtree(PACKAGE / "dist", ignore_errors=True)
    if not options.library:
        copy_library("release")
    for library in options.library:
        name, _, path = library.partition("=")
        place(name, path)
    npm("run", "build")
    shutil.copy(ROOT / "spanscope-core/assets/THIRD-PARTY-NOTICES.md", PACKAGE)
    options.out.mkdir(parents=True, exist_ok=True)
    npm("pack", "--pack-destination", os.path.abspath(options.out))


if __name__ == "__main__":
    main()
