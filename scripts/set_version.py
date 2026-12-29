#!/usr/bin/env python3
"""One version for the whole project: check or change it everywhere.

    scripts/set_version.py --check      # every place holds the version of Cargo.toml
    scripts/set_version.py --print
    scripts/set_version.py 0.2.0        # then review the diff and add it to CHANGELOG.md

A place that no longer matches its pattern is an error, so none is left behind unnoticed.
"""
import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
# What every registry accepts as it is. Pre-releases are written differently by each.
NUMBER = r"\d+\.\d+\.\d+"
VERSION = f"(?P<version>{NUMBER})"
# The names that the lock files give to the crates of this repository.
CRATES = r"(?:cargo-spanscope|spanscope(?:-core|-macros|-c|-ffi)?)"
# Text that names a file or a package of a release.
MENTIONS = [
    rf"spanscope-agent-{VERSION}\.jar",
    rf"io\.github\.gnp50:spanscope-[a-z]+:{VERSION}",
    rf"`spanscope-[a-z]+:{VERSION}`",
    rf"io/github/gnp50/spanscope-agent/{VERSION}/",
    rf"spanscope-javascript-{VERSION}\.tgz",
    rf"spanscope-ruby-{VERSION}-",
    rf"Version {VERSION} is an early release",
    rf'Include="spanscope-csharp" Version="{VERSION}"',
]
DOCUMENTS = ["README.md", "spanscope/README.md", "cargo-spanscope/README.md",
             "languages/jvm/README.md", "site/examples/csharp/examples.csproj",
             "site/src/content/docs/**/*.md", "site/src/content/docs/**/*.mdx"]
# File: patterns, each with the version in the group `version`.
PLACES = {
    "Cargo.toml": [rf'(?m)^version = "{VERSION}"'],
    "spanscope/Cargo.toml": [rf'version = "={VERSION}"'],
    "spanscope-c/Cargo.toml": [rf'version = "={VERSION}"'],
    "spanscope-ffi/Cargo.toml": [rf'version = "={VERSION}"'],
    "cargo-spanscope/Cargo.toml": [rf'version = "={VERSION}"'],
    **{lock: [rf'name = "{CRATES}"\nversion = "{VERSION}"']
       for lock in ("Cargo.lock", "conformance/rust/Cargo.lock", "site/examples/rust/Cargo.lock")},
    "languages/python/src/spanscope/_version.py": [rf'__version__ = "{VERSION}"'],
    "languages/javascript/package.json": [rf'(?m)^  "version": "{VERSION}"'],
    "languages/javascript/package-lock.json": [
        rf'"name": "spanscope-javascript",\s+"version": "{VERSION}"'],
    "languages/javascript/src/version.ts": [rf'VERSION = "{VERSION}"'],
    "languages/go/internal/record/collect.go": [rf'const Version = "{VERSION}"'],
    "conformance/go/go.mod": [rf"spanscope/languages/go v{VERSION}"],
    "site/examples/go/go.mod": [rf"spanscope/languages/go v{VERSION}"],
    "languages/jvm/build.gradle.kts": [rf'version = "{VERSION}"'],
    "languages/jvm/java/src/main/java/io/github/gnp50/spanscope/internal/Collector.java": [
        rf'VERSION = "{VERSION}"'],
    "languages/dotnet/Directory.Build.props": [rf"<Version>{VERSION}</Version>"],
    "languages/dotnet/src/Spanscope/Internal/Collector.cs": [rf'Version = "{VERSION}"'],
    "languages/ruby/lib/spanscope/version.rb": [rf'VERSION = "{VERSION}"'],
    "languages/swift/Sources/SpanscopeRuntime/Collector.swift": [rf'packageVersion = "{VERSION}"'],
    "viewer/package.json": [rf'(?m)^  "version": "{VERSION}"'],
    "viewer/package-lock.json": [rf'"name": "spanscope-viewer",\s+"version": "{VERSION}"'],
}


def current():
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    return re.search(PLACES["Cargo.toml"][0], text)["version"]


def replaced(pattern, text, version, found):
    def swap(match):
        found.append(match["version"])
        start, end = (at - match.start() for at in match.span("version"))
        return match[0][:start] + version + match[0][end:]
    return re.sub(pattern, swap, text)


def apply(version, write):
    """Returns what differs from `version` or could not be found."""
    problems, mentions = [], {pattern: [] for pattern in MENTIONS}
    documents = sorted({path for glob in DOCUMENTS for path in ROOT.glob(glob)})
    targets = [(ROOT / name, patterns, True) for name, patterns in PLACES.items()]
    targets += [(path, MENTIONS, False) for path in documents]
    for path, patterns, is_required in targets:
        name = path.relative_to(ROOT).as_posix()
        old = text = path.read_text(encoding="utf-8")
        for pattern in patterns:
            found = []
            text = replaced(pattern, text, version, found)
            if is_required and not found:
                problems.append(f"{name}: nothing matches {pattern}")
            problems += [f"{name}: has {other}" for other in found
                         if other != version and not write]
        if write and text != old:
            path.write_text(text, encoding="utf-8", newline="")
            print(f"wrote {name}")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("version", nargs="?")
    action.add_argument("--check", action="store_true")
    action.add_argument("--print", action="store_true")
    options = parser.parse_args()
    if options.print:
        print(current())
        return
    if options.version and not re.fullmatch(NUMBER, options.version):
        parser.error("a version is three numbers, such as 0.2.0")
    problems = apply(options.version or current(), write=options.version is not None)
    if problems:
        sys.exit("\n".join(problems))
    print(f"version {current()}")


if __name__ == "__main__":
    main()
