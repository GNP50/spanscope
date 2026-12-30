#!/usr/bin/env python3
"""Put the engine where the Swift package links it.

    scripts/build_swift.py [--library PLATFORM=PATH ...]

`languages/swift/artifacts` gets an artifact bundle with a static library for each Linux
platform, such as `linux-x64`, and on macOS an XCFramework with one library for all macOS
platforms, `macos-arm64` and `macos-x64`. Without `--library` it compiles `spanscope-ffi` for
this machine. Only `xcodebuild`, that is a Mac, can make the XCFramework.

    scripts/build_swift.py --manifest URL LINUX.zip MACOS.zip

prints the `Package.swift` for the root of the repository, which the tag of a release holds:
SwiftPM reads no other. It takes the engine from the two files, downloaded from `URL`.
"""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

import set_version

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/swift"
NAME = "spanscope_ffiFFI"
BUNDLE = PACKAGE / f"artifacts/{NAME}.artifactbundle"
FRAMEWORK = PACKAGE / f"artifacts/{NAME}.xcframework"
# Platform of `build_native.py`: the triple of Swift.
LINUX = {
    "linux-x64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
}


def this_platform():
    machine = {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64", "arm64": "arm64"}[
        platform.machine().lower()]
    return ("macos-" if platform.system() == "Darwin" else "linux-") + machine


def bundle(libraries):
    shutil.rmtree(BUNDLE, ignore_errors=True)
    shutil.copytree(PACKAGE / "include", BUNDLE / "include")
    variants = []
    for name, library in sorted(libraries.items()):
        (BUNDLE / name).mkdir()
        target = BUNDLE / name / "libspanscope_ffi.a"
        shutil.copy(library, target)
        # The `strip` of this machine cannot read the files of another architecture.
        if name == this_platform() and shutil.which("strip"):
            subprocess.run(["strip", "--strip-debug", target], check=True)
        variants.append({
            "path": f"{name}/{target.name}",
            "supportedTriples": [LINUX[name]],
            "staticLibraryMetadata": {
                "headerPaths": ["include"], "moduleMapPath": "include/module.modulemap"},
        })
    info = {"schemaVersion": "1.0", "artifacts": {NAME: {
        "type": "staticLibrary", "version": set_version.current(), "variants": variants}}}
    (BUNDLE / "info.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")


def framework(libraries):
    shutil.rmtree(FRAMEWORK, ignore_errors=True)
    FRAMEWORK.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        universal = Path(folder) / "libspanscope_ffi.a"
        subprocess.run(["lipo", "-create", *libraries.values(), "-output", universal], check=True)
        subprocess.run(["strip", "-S", universal], check=True)
        subprocess.run(["xcodebuild", "-create-xcframework", "-library", universal, "-headers",
                        PACKAGE / "include", "-output", FRAMEWORK], check=True)


def copy_library(profile):
    subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                    "-p", "spanscope-ffi"], cwd=ROOT, check=True)
    folder = "debug" if profile == "dev" else profile
    place({this_platform(): ROOT / "target" / folder / "libspanscope_ffi.a"})


def place(libraries):
    linux = {name: path for name, path in libraries.items() if name.startswith("linux-")}
    macos = {name: path for name, path in libraries.items() if name.startswith("macos-")}
    if unknown := set(libraries) - set(LINUX) - {"macos-x64", "macos-arm64"}:
        sys.exit(f"Swift has no platform {', '.join(sorted(unknown))}")
    if linux:
        bundle(linux)
    if macos:
        framework(macos)


def manifest(url, linux, macos):
    """The manifest of the package with the engine of a release and paths from the root."""
    text = (PACKAGE / "Package.swift").read_text(encoding="utf-8")
    start, end = text.index("#if os(macOS)"), text.index("#endif\n") + len("#endif\n")

    def engine(archive):
        archive = Path(archive)
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        return (f'let engine = Target.binaryTarget(\n    name: "{NAME}",\n'
                f'    url: "{url.rstrip("/")}/{archive.name}",\n    checksum: "{checksum}")\n')

    text = f"{text[:start]}#if os(macOS)\n{engine(macos)}#else\n{engine(linux)}#endif\n{text[end:]}"
    # The tests stay in the clone.
    text = text[:text.index("        .testTarget(")] + text[text.index("    ]\n)"):]
    local = 'let sources = "Sources"'
    assert local in text
    text = text.replace(local, 'let sources = "languages/swift/Sources"')
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", action="append", default=[], metavar="PLATFORM=PATH")
    parser.add_argument("--manifest", nargs=3, metavar=("URL", "LINUX", "MACOS"))
    options = parser.parse_args()
    if options.manifest:
        print(manifest(*options.manifest), end="")
    elif not options.library:
        copy_library("release")
    else:
        place(dict(library.split("=", 1) for library in options.library))


if __name__ == "__main__":
    main()
