#!/usr/bin/env python3
"""Put the engine and the weaver where the .NET package takes them from.

    scripts/build_dotnet.py [--library RID=PATH ...]

The package holds one library for each platform, named like `linux-x64`, `osx-arm64`,
`win-x64`, or `linux-musl-x64`. Without `--library` it compiles `spanscope-ffi` for this
machine.
"""
import argparse
from pathlib import Path
import platform
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/dotnet"
NAMES = {"win": "spanscope_ffi.dll", "osx": "libspanscope_ffi.dylib", "linux": "libspanscope_ffi.so"}


def this_platform():
    system = {"Darwin": "osx", "Windows": "win"}.get(platform.system(), "linux")
    machine = {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64"}.get(
        platform.machine().lower(), platform.machine().lower())
    if system == "linux" and platform.libc_ver()[0] != "glibc":
        system += "-musl"
    return f"{system}-{machine}"


def place(rid, library):
    target = PACKAGE / "runtimes" / rid / "native" / NAMES[rid.split("-")[0]]
    target.parent.mkdir(parents=True, exist_ok=True)
    target.unlink(missing_ok=True)
    shutil.copy(library, target)
    # The `strip` of this machine cannot read the files of another architecture; the release
    # strips those where it builds them.
    if rid == this_platform() and rid.startswith("linux") and shutil.which("strip"):
        subprocess.run(["strip", "--strip-unneeded", target], check=True)


def copy_library(profile):
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                    "-p", "spanscope-ffi"], cwd=ROOT, check=True)
    rid = this_platform()
    place(rid, ROOT / "target" / ("debug" if profile == "dev" else profile)
          / NAMES[rid.split("-")[0]])


def build_weaver():
    subprocess.run(["dotnet", "build", "-c", "Release", "--nologo", "-v", "quiet",
                    PACKAGE / "src/Spanscope.Weaver"], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", action="append", default=[], metavar="RID=PATH")
    options = parser.parse_args()
    if not options.library:
        copy_library("release")
    for library in options.library:
        rid, _, path = library.partition("=")
        place(rid, path)
    build_weaver()


if __name__ == "__main__":
    main()
