#!/usr/bin/env python3
"""Build the packages of the languages from libraries that `build_native.py` made.

    scripts/build_packages.py [--native DIRECTORY] [--out DIRECTORY] [--require-all] [language ...]

Each package holds the libraries of the platforms that are in `--native`; `--require-all`
fails when one that the language supports is missing, as a release does. The result of each
language is in `target/artifacts/<language>`. Nothing is published.

Swift takes the static libraries. Only a Mac can build its XCFramework, so the workflows
build this one package on macOS; elsewhere it holds the Linux libraries alone.
"""
import argparse
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import time
import zipfile

import notices
import set_version

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
UNIX = ["linux-x64", "linux-arm64", "linux-musl-x64", "linux-musl-arm64", "macos-x64",
        "macos-arm64"]

# Platform of `build_native.py`: its name in each package. A language has only the platforms
# listed here.
NAMES = {
    # The wheel tag says which systems it runs on.
    "python": dict(zip(UNIX + ["windows-x64"], [
        "manylinux_2_28_x86_64", "manylinux_2_28_aarch64", "musllinux_1_2_x86_64",
        "musllinux_1_2_aarch64", "macosx_10_12_x86_64", "macosx_11_0_arm64", "win_amd64"])),
    "javascript": dict(zip(UNIX + ["windows-x64"], [
        "linux-x64", "linux-arm64", "linux-x64-musl", "linux-arm64-musl", "darwin-x64",
        "darwin-arm64", "win32-x64"])),
    "go": dict(zip(UNIX + ["windows-gnu-x64"], [
        "linux-amd64", "linux-arm64", "linux-amd64-musl", "linux-arm64-musl", "darwin-amd64",
        "darwin-arm64", "windows-amd64"])),
    "jvm": dict(zip(UNIX + ["windows-x64"], [
        "linux-x86-64", "linux-aarch64", "linux-x86-64-musl", "linux-aarch64-musl",
        "darwin-x86-64", "darwin-aarch64", "win32-x86-64"])),
    "csharp": dict(zip(UNIX + ["windows-x64"], [
        "linux-x64", "linux-arm64", "linux-musl-x64", "linux-musl-arm64", "osx-x64",
        "osx-arm64", "win-x64"])),
    # Ruby on Windows has not been tried.
    "ruby": dict(zip(UNIX, [
        "x86_64-linux", "aarch64-linux", "x86_64-linux-musl", "aarch64-linux-musl",
        "x86_64-darwin", "arm64-darwin"])),
    # The Linux ones are for glibc; Swift has no image for Alpine.
    "swift": dict(zip(["linux-x64", "linux-arm64", "macos-x64", "macos-arm64"],
                      ["linux-x64", "linux-arm64", "macos-x64", "macos-arm64"])),
    # `spanscope-c` has no release for Windows: Microsoft's compiler is not tested.
    "c": dict(zip(UNIX, UNIX)),
}


def run(*command, **options):
    subprocess.run([str(part) for part in command], check=True, **options)


def script(name, *arguments, **options):
    run(sys.executable, SCRIPTS / name, *arguments, **options)


def shared(folder):
    path, = (folder / "lib").iterdir()
    return path


def build_python(found, out):
    for platform, folder in found.items():
        script("build_python.py", "--library", shared(folder), "--out", out,
               env={**os.environ, "SPANSCOPE_WHEEL_PLATFORM": NAMES["python"][platform]})


def build_ruby(found, out):
    for platform, folder in found.items():
        script("build_ruby.py", "--library", shared(folder), "--out", out,
               env={**os.environ, "SPANSCOPE_GEM_PLATFORM": NAMES["ruby"][platform]})


def libraries(language, found, library=shared):
    return [argument for platform, folder in found.items()
            for argument in ("--library", f"{NAMES[language][platform]}={library(folder)}")]


def build_javascript(found, out):
    script("build_javascript.py", *libraries("javascript", found), "--out", out)


def build_go(found, out):
    """A module proxy in a folder: what `go get` receives once the tag exists."""
    module = ROOT / "languages/go"
    shutil.rmtree(module / "lib", ignore_errors=True)
    script("build_go.py", *libraries("go", found, lambda f: f / "static/libspanscope_ffi.a"))
    name, version = "github.com/GNP50/spanscope/languages/go", f"v{set_version.current()}"
    # Capitals are written with `!` in a proxy.
    escaped = "".join(f"!{c.lower()}" if c.isupper() else c for c in name)
    target = out / escaped / "@v"
    target.mkdir(parents=True)
    listed = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "."],
        cwd=module, text=True).splitlines()
    listed += [p.relative_to(module).as_posix() for p in (module / "lib").rglob("*.a")]
    # A folder with its own go.mod is another module.
    nested = [f"{Path(p).parent.as_posix()}/" for p in listed if p.endswith("/go.mod")]
    with zipfile.ZipFile(target / f"{version}.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(listed):
            if (module / path).is_file() and not path.startswith(tuple(nested)):
                archive.write(module / path, f"{name}@{version}/{path}")
    shutil.copy(module / "go.mod", target / f"{version}.mod")
    info = {"Version": version, "Time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    (target / f"{version}.info").write_text(json.dumps(info))
    (target / "list").write_text(f"{version}\n")


def build_jvm(found, out):
    shutil.rmtree(ROOT / "languages/jvm/java/src/main/resources", ignore_errors=True)
    script("build_jvm.py", *libraries("jvm", found))
    shutil.copytree(ROOT / "target/maven", out / "maven")


def build_dotnet(found, out):
    # The folder must not be called `dotnet`: `dotnet pack -o` takes it for another project.
    package = ROOT / "languages/dotnet"
    shutil.rmtree(package / "runtimes", ignore_errors=True)
    script("build_dotnet.py", *libraries("csharp", found))
    for project in ("Spanscope", "Spanscope.AspNetCore", "Spanscope.Tool"):
        run("dotnet", "pack", package / "src" / project, "--nologo", "-v", "quiet", "-o", out)


def build_c(found, out):
    version = set_version.current()
    for platform, folder in found.items():
        name = f"spanscope-c-{version}-{platform}"
        with tarfile.open(out / f"{name}.tar.gz", "w:gz") as archive:
            archive.add(folder / "c", name)
            for license in ("LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY-NOTICES-RUST.md"):
                archive.add(ROOT / license, f"{name}/{license}")
            archive.add(ROOT / "spanscope-core/assets/THIRD-PARTY-NOTICES.md",
                        f"{name}/THIRD-PARTY-NOTICES.md")
            archive.add(ROOT / "spanscope-c/README.md", f"{name}/README.md")


def build_swift(found, out):
    """The sources with the engine in them, and the engine alone for each system, which the
    manifest of a release downloads (`build_swift.py --manifest`)."""
    package = ROOT / "languages/swift"
    shutil.rmtree(package / "artifacts", ignore_errors=True)
    if sys.platform != "darwin":
        found = {name: folder for name, folder in found.items() if name.startswith("linux")}
    script("build_swift.py",
           *libraries("swift", found, lambda f: f / "static/libspanscope_ffi.a"))
    version = set_version.current()
    name = f"spanscope-swift-{version}"
    listed = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "."],
        cwd=package, text=True).splitlines()
    notices.write(out / "THIRD-PARTY-NOTICES.md")
    with tarfile.open(out / f"{name}.tar.gz", "w:gz") as archive:
        for path in sorted(listed):
            if (package / path).is_file() and not path.startswith("Benchmarks/"):
                archive.add(package / path, f"{name}/{path}")
        archive.add(package / "artifacts", f"{name}/artifacts")
        archive.add(out / "THIRD-PARTY-NOTICES.md", f"{name}/THIRD-PARTY-NOTICES.md")
    (out / "THIRD-PARTY-NOTICES.md").unlink()
    for system, folder in (("linux", "artifactbundle"), ("macos", "xcframework")):
        binary = package / f"artifacts/spanscope_ffiFFI.{folder}"
        if not binary.is_dir():
            continue
        with zipfile.ZipFile(out / f"spanscope_ffiFFI-{system}-{version}.{folder}.zip", "w",
                             zipfile.ZIP_DEFLATED) as archive:
            for path in sorted(binary.rglob("*")):
                if path.is_file():
                    archive.write(path, f"{binary.name}/{path.relative_to(binary).as_posix()}")


BUILDERS = {"swift": build_swift, "python": build_python, "javascript": build_javascript, "go": build_go,
            "jvm": build_jvm, "csharp": build_dotnet, "ruby": build_ruby, "c": build_c}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--native", type=Path, default=ROOT / "target/native")
    parser.add_argument("--out", type=Path, default=ROOT / "target/artifacts")
    parser.add_argument("--require-all", action="store_true")
    parser.add_argument("languages", nargs="*", metavar="language")
    options = parser.parse_args()
    if unknown := set(options.languages) - set(BUILDERS):
        parser.error(f"unknown language: {', '.join(sorted(unknown))}")
    native = options.native.resolve()
    for language in options.languages or BUILDERS:
        need = "static" if language in ("go", "swift") else "c" if language == "c" else "lib"
        found = {platform: native / platform for platform in NAMES[language]
                 if (native / platform / need).is_dir()}
        missing = [platform for platform in NAMES[language] if platform not in found]
        if not found or (missing and options.require_all):
            sys.exit(f"{language}: no libraries for {', '.join(missing)} in {native}")
        out = options.out.resolve() / language
        shutil.rmtree(out, ignore_errors=True)
        out.mkdir(parents=True)
        BUILDERS[language](found, out)
        print(f"{language}: built for {', '.join(found)}"
              + (f"; without {', '.join(missing)}" if missing else ""))


if __name__ == "__main__":
    main()
