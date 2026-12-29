#!/usr/bin/env python3
"""Build the packages for Java and Kotlin into `target/maven`.

    scripts/build_jvm.py [--library PLATFORM=PATH ...]

The package `spanscope-java` holds one library for each platform, in folders named the way JNA
looks for them, such as `linux-x86-64`. Without `--library` it compiles `spanscope-ffi` for this
machine.
"""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/jvm"
RESOURCES = PACKAGE / "java/src/main/resources"
LIBRARY = {"Darwin": "libspanscope_ffi.dylib", "Windows": "spanscope_ffi.dll"}.get(
    platform.system(), "libspanscope_ffi.so")


def this_platform():
    system = {"Darwin": "darwin", "Windows": "win32"}.get(platform.system(), "linux")
    machine = {"x86_64": "x86-64", "amd64": "x86-64", "arm64": "aarch64"}.get(
        platform.machine().lower(), platform.machine().lower())
    is_musl = system == "linux" and platform.libc_ver()[0] != "glibc"
    return f"{system}-{machine}" + ("-musl" if is_musl else "")


def place(name, library):
    target = RESOURCES / name / Path(library).name
    target.parent.mkdir(parents=True, exist_ok=True)
    target.unlink(missing_ok=True)
    shutil.copy(library, target)


def copy_library(profile):
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                    "-p", "spanscope-ffi"], cwd=ROOT, check=True)
    place(this_platform(), ROOT / "target" / ("debug" if profile == "dev" else profile) / LIBRARY)


def gradle(*arguments):
    wrapper = PACKAGE / ("gradlew.bat" if os.name == "nt" else "gradlew")
    subprocess.run([wrapper, "--quiet", "--console=plain", *arguments], cwd=PACKAGE, check=True)


def agent():
    """The file that `:spanscope-agent:shadowJar` makes."""
    path, = (PACKAGE / "agent/build/libs").glob("spanscope-agent-*.*.?.jar")
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", action="append", default=[], metavar="PLATFORM=PATH")
    options = parser.parse_args()
    if not options.library:
        copy_library("release")
    for library in options.library:
        name, _, path = library.partition("=")
        place(name, path)
    shutil.rmtree(ROOT / "target/maven", ignore_errors=True)
    gradle("publishAllPublicationsToFolderRepository")


if __name__ == "__main__":
    main()
