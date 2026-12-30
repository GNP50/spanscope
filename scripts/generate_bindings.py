#!/usr/bin/env python3
"""Generate the foreign code of `spanscope-ffi` for the language packages.

    scripts/generate_bindings.py [--check] [language ...]

The generated files are committed and never edited by hand. `--check` generates them
elsewhere and fails when they differ. Every generator has a fixed version, which must
support the UniFFI version of `spanscope-ffi`.
"""
import argparse
from pathlib import Path
import re
import platform
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
LIBRARY_NAMES = ("libspanscope_ffi.so", "libspanscope_ffi.dylib", "spanscope_ffi.dll")
LIBRARY = {"Darwin": "libspanscope_ffi.dylib", "Windows": "spanscope_ffi.dll"}.get(
    platform.system(), "libspanscope_ffi.so")


def run(*command, **options):
    subprocess.run([str(part) for part in command], check=True, cwd=ROOT, **options)


def official(language):
    def generate(library, out):
        run("cargo", "run", "--quiet", "--locked", "-p", "spanscope-ffi", "--features", "bindgen",
            "--bin", "spanscope-bindgen", "--", "generate", "--no-format",
            "--language", language, "--out-dir", out, library)
    return generate


def kotlin(library, out):
    """The official generator, with a checksum that Windows reads correctly.

    It declares the result of 16 bits as `Int`. Windows leaves the other 16 bits as
    they are, so only the lower ones count.
    """
    official("kotlin")(library, out)
    for path in out.rglob("*.kt"):
        code = path.read_text(encoding="utf-8")
        code, count = re.subn(r"(lib\.uniffi_\w+_checksum_\w+\(\)) != ", r"(\1 and 0xFFFF) != ", code)
        assert count, "no checksums to correct"
        path.write_text(code, encoding="utf-8", newline="\n")


def react_native(library, out):
    """`uniffi-bindgen-react-native` also writes code for Node. npm installs it, cargo compiles it."""
    package = ROOT / "languages/javascript"
    tool = package / "node_modules/uniffi-bindgen-react-native/bin/cli.cjs"
    if not tool.exists():
        run("npm", "ci", "--prefix", package, shell=platform.system() == "Windows")
    run("node", tool, "generate", "napi", "bindings", "--no-format", "--lib-colocated",
        "--library", library, "--ts-dir", out)


def go(library, out):
    """`uniffi-bindgen-go` is not in the registry: cargo compiles its tag for UniFFI 0.31 once."""
    tools = ROOT / "target/tools"
    tool = tools / "bin" / ("uniffi-bindgen-go" + (".exe" if platform.system() == "Windows" else ""))
    if not tool.exists():
        run("cargo", "install", "--quiet", "uniffi-bindgen-go", "--locked", "--root", tools,
            "--git", "https://github.com/NordSecurity/uniffi-bindgen-go",
            "--tag", "v0.7.1+v0.31.0")
    # Formats with gofmt.
    run(tool, "--library", library, "--out-dir", out)


def csharp(library, out):
    """`uniffi-bindgen-cs` is not in the registry: cargo compiles its tag for UniFFI 0.31 once."""
    tools = ROOT / "target/tools"
    tool = tools / "bin" / ("uniffi-bindgen-cs" + (".exe" if platform.system() == "Windows" else ""))
    if not tool.exists():
        run("cargo", "install", "--quiet", "uniffi-bindgen-cs", "--locked", "--root", tools,
            "--git", "https://github.com/NordSecurity/uniffi-bindgen-cs",
            "--tag", "v0.11.1+v0.31.0")
    run(tool, "--library", library, "--out-dir", out, "--no-format")


# Language: what generates it, and the files to keep with their place in the repository.
LANGUAGES = {
    # The header and the module map go into the binary that `build_swift.py` makes.
    "swift": (official("swift"), {
        "spanscope_ffi.swift": "languages/swift/Sources/SpanscopeFFI/spanscope_ffi.swift",
        "spanscope_ffiFFI.h": "languages/swift/include/spanscope_ffiFFI.h",
        "spanscope_ffiFFI.modulemap": "languages/swift/include/module.modulemap",
    }),
    "ruby": (official("ruby"), {
        "spanscope_ffi.rb": "languages/ruby/lib/spanscope/ffi.rb",
    }),
    "csharp": (csharp, {
        "spanscope_ffi.cs": "languages/dotnet/src/Spanscope/Ffi.g.cs",
    }),
    "python": (official("python"), {
        "spanscope_ffi.py": "languages/python/src/spanscope/_ffi.py",
    }),
    "javascript": (react_native, {
        "spanscope_ffi.ts": "languages/javascript/src/ffi/spanscope_ffi.ts",
        "spanscope_ffi-ffi.ts": "languages/javascript/src/ffi/spanscope_ffi-ffi.ts",
    }),
    "java": (kotlin, {
        "io/github/gnp50/spanscope/ffi/spanscope_ffi.kt":
            "languages/jvm/java/src/main/kotlin/io/github/gnp50/spanscope/ffi/spanscope_ffi.kt",
    }),
    "go": (go, {
        "spanscope_ffi/spanscope_ffi.go": "languages/go/internal/ffi/spanscope_ffi.go",
        "spanscope_ffi/spanscope_ffi.h": "languages/go/internal/ffi/spanscope_ffi.h",
    }),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("languages", nargs="*", metavar="language")
    options = parser.parse_args()
    if unknown := set(options.languages) - set(LANGUAGES):
        parser.error(f"unknown language: {', '.join(sorted(unknown))}")
    run("cargo", "build", "--quiet", "--locked", "-p", "spanscope-ffi")
    library, stale = ROOT / "target/debug" / LIBRARY, []
    for language in options.languages or LANGUAGES:
        generate, files = LANGUAGES[language]
        with tempfile.TemporaryDirectory() as out:
            generate(library, Path(out))
            for source, target in files.items():
                # Generators leave spaces at the end of lines, which Git complains about.
                text = (Path(out) / source).read_text(encoding="utf-8")
                text = "\n".join(line.rstrip() for line in text.splitlines()).rstrip("\n") + "\n"
                target = ROOT / target
                if target.exists() and target.read_text(encoding="utf-8") == text:
                    continue
                if options.check:
                    stale.append(str(target.relative_to(ROOT)))
                else:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text(text, encoding="utf-8", newline="\n")
                    print(f"wrote {target.relative_to(ROOT)}")
    if stale:
        sys.exit(f"out of date, run scripts/generate_bindings.py: {', '.join(stale)}")


if __name__ == "__main__":
    main()
