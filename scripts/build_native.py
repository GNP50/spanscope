#!/usr/bin/env python3
"""Compile what the packages of one platform hold, as releases ship it.

    scripts/build_native.py PLATFORM [--out DIRECTORY]

Writes `DIRECTORY/PLATFORM` (by default under `target/native`):

    lib/     the shared library that Python, JavaScript, the JVM, .NET, and Ruby load
    static/  the static library that Go links
    c/       the C library, its header, and the command that makes reports

The shared library is built with the profile `dist`, the static one with `release`, because
whole-program optimization makes it larger. The Rust target must be installed. A shared
library above the size limit is an error.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
LIMIT = 5_000_000
# Platform: Rust target.
TARGETS = {
    "linux-x64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "linux-musl-x64": "x86_64-unknown-linux-musl",
    "linux-musl-arm64": "aarch64-unknown-linux-musl",
    "macos-x64": "x86_64-apple-darwin",
    "macos-arm64": "aarch64-apple-darwin",
    "windows-x64": "x86_64-pc-windows-msvc",
    # Only for Go: cgo links with MinGW.
    "windows-gnu-x64": "x86_64-pc-windows-gnu",
}


def library_name(platform, crate="spanscope_ffi"):
    if platform.startswith("windows"):
        return f"{crate}.dll"
    return f"lib{crate}.dylib" if platform.startswith("macos") else f"lib{crate}.so"


def musl_flags():
    # Without `-crt-static` the target makes no shared library. Then Rust links `libgcc_s`,
    # which images such as `python:alpine` lack; a script of that name brings in the same
    # functions from the static libraries of GCC.
    stub = ROOT / "target/musl-stub"
    stub.mkdir(parents=True, exist_ok=True)
    (stub / "libgcc_s.so").write_text("GROUP ( libgcc_eh.a libgcc.a )\n")
    return ["-C", "target-feature=-crt-static", "-C", f"link-arg=-L{stub}"]


def compile_crate(platform, package, profile, *extra):
    target = TARGETS[platform]
    environment = dict(os.environ)
    if "-musl-" in platform:
        environment["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(musl_flags())
    if platform == "macos-x64":
        environment.setdefault("MACOSX_DEPLOYMENT_TARGET", "10.12")
    elif platform == "macos-arm64":
        environment.setdefault("MACOSX_DEPLOYMENT_TARGET", "11.0")
    subprocess.run(["cargo", "build", "--locked", "--quiet", "--target", target, "--profile",
                    profile, "-p", package, *extra], cwd=ROOT, env=environment, check=True)
    directory = Path(environment.get("CARGO_TARGET_DIR", ROOT / "target"))
    return directory / target / profile


def copy(source, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, target)
    return target


def strip_debug(path):
    # MSVC keeps the debug information elsewhere. The names of symbols stay.
    subprocess.run(["strip", "-S", path], check=True)


def newest_glibc(library):
    symbols = subprocess.check_output(["objdump", "-T", library], text=True)
    found = [tuple(map(int, v.split("."))) for v in re.findall(r"GLIBC_(\d+(?:\.\d+)+)", symbols)]
    return max(found, default=(0,))


def needed_libraries(binary):
    listing = subprocess.check_output(["readelf", "-d", binary], text=True)
    return re.findall(r"NEEDED.*\[(.+)\]", listing)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("platform", choices=TARGETS)
    parser.add_argument("--out", type=Path, default=ROOT / "target/native")
    parser.add_argument("--glibc", help="fail if the Linux libraries need a newer glibc")
    options = parser.parse_args()
    platform, out = options.platform, options.out.resolve() / options.platform
    shutil.rmtree(out, ignore_errors=True)
    shared = []

    if platform != "windows-gnu-x64":
        folder = compile_crate(platform, "spanscope-ffi", "dist")
        shared.append(copy(folder / library_name(platform), out / "lib" / library_name(platform)))

    if platform != "windows-x64":
        folder = compile_crate(platform, "spanscope-ffi", "release")
        static = copy(folder / "libspanscope_ffi.a", out / "static/libspanscope_ffi.a")
        strip_debug(static)

    if not platform.startswith("windows"):
        folder = compile_crate(platform, "spanscope-c", "release", "--features", "ml,viewer")
        static = copy(folder / "libspanscope_c.a", out / "c/lib/libspanscope_c.a")
        strip_debug(static)
        # The shared library uses the smaller profile, like the one of the other languages.
        small = compile_crate(platform, "spanscope-c", "dist", "--features", "ml,viewer")
        name = library_name(platform, "spanscope_c")
        library = copy(small / name, out / "c/lib" / name)
        shared.append(library)
        copy(ROOT / "spanscope-c/include/spanscope.h", out / "c/include/spanscope.h")
        folder = compile_crate(platform, "cargo-spanscope", "dist")
        copy(folder / "cargo-spanscope", out / "c/bin/cargo-spanscope")

    problems = []
    for path in sorted(p for p in out.rglob("*") if p.is_file()):
        print(f"{path.stat().st_size:>12,}  {path.relative_to(out.parent).as_posix()}")
    for library in shared:
        if library.stat().st_size > LIMIT:
            problems.append(f"{library.name} is larger than {LIMIT:,} bytes")
        if options.glibc and platform.startswith("linux") and "musl" not in platform:
            needed = newest_glibc(library)
            print(f"{library.name} needs glibc {'.'.join(map(str, needed))}")
            if needed > tuple(map(int, options.glibc.split("."))):
                problems.append(f"{library.name} needs a glibc newer than {options.glibc}")
    if "-musl-" in platform:
        for binary in [*shared, *out.glob("c/bin/*")]:
            extra = [n for n in needed_libraries(binary) if not n.startswith("libc.")]
            if extra:
                problems.append(f"{binary.name} needs {', '.join(extra)}, which musl may lack")
    if problems:
        sys.exit("\n".join(problems))


if __name__ == "__main__":
    main()
