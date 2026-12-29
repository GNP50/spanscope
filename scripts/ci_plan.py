#!/usr/bin/env python3
"""Say which languages a change can affect, and where their packages are installed.

    scripts/ci_plan.py [--base COMMIT] [--languages NAME,NAME]

Without `--base`, as on `main`, every language. Prints lines for `$GITHUB_OUTPUT`:

    languages   the languages to build and test
    install     the matrix of the installation checks
    musl        the matrix of the checks in Alpine containers
"""
import argparse
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
# A change here can affect every language.
SHARED = [
    "spanscope-core/", "spanscope-ffi/", "Cargo.toml", "Cargo.lock", "THIRD-PARTY-NOTICES",
    "schema/", "site/languages.json", "conformance/scenarios/", "conformance/rust/",
    "conformance/features.json", "conformance/values.json", "scripts/build_native.py",
    "scripts/build_packages.py", "scripts/check_", "scripts/ci_plan.py", "scripts/generate_",
    "scripts/notices.py", "scripts/set_version.py", ".github/workflows/ci.yml",
    ".github/workflows/native.yml", ".github/workflows/packages.yml",
]
PATHS = {
    "python": ["languages/python/", "conformance/python/", "conformance/languages/python.json",
               "site/examples/python/", "scripts/build_python.py"],
    "javascript": ["languages/javascript/", "conformance/javascript/",
                   "conformance/languages/javascript.json", "site/examples/javascript/",
                   "scripts/build_javascript.py"],
    "go": ["languages/go/", "conformance/go/", "conformance/languages/go.json",
           "site/examples/go/", "scripts/build_go.py"],
    "jvm": ["languages/jvm/", "conformance/java/", "conformance/kotlin/", "conformance/jvm/",
            "conformance/languages/java.json", "conformance/languages/kotlin.json",
            "site/examples/java/", "site/examples/kotlin/", "scripts/build_jvm.py"],
    "csharp": ["languages/dotnet/", "conformance/csharp/", "conformance/languages/csharp.json",
               "site/examples/csharp/", "scripts/build_dotnet.py"],
    "ruby": ["languages/ruby/", "conformance/ruby/", "conformance/languages/ruby.json",
             "site/examples/ruby/", "scripts/build_ruby.py"],
    "swift": ["languages/swift/", "conformance/swift/", "conformance/languages/swift.json",
              "site/examples/swift/", "scripts/build_swift.py"],
    "c": ["spanscope-c/", "spanscope/", "spanscope-macros/", "cargo-spanscope/",
          "site/examples/c/"],
}
EVERY_SYSTEM = ["ubuntu-latest", "ubuntu-24.04-arm", "macos-latest", "macos-26-intel",
                "windows-latest"]
# Ruby has not been tried on Windows, and the C library has no release for it.
UNIX_ONLY = {"ruby", "c"}
# Swift is not built for Windows, and needs Xcode 26 on macOS.
SYSTEMS = {"swift": ["ubuntu-latest", "ubuntu-24.04-arm", "macos-26"]}
# What the installation check names each language.
CHECKS = {"jvm": ["java", "kotlin"]}
# Language: Alpine image, and the packages it needs besides.
ALPINE = {
    "python": ("python:3.13-alpine", ""),
    "javascript": ("node:24-alpine", "python3"),
    "go": ("golang:1.27-alpine", "python3 gcc musl-dev"),
    "java": ("maven:3.9-eclipse-temurin-21-alpine", "python3"),
    "kotlin": ("maven:3.9-eclipse-temurin-21-alpine", "python3"),
    "csharp": ("mcr.microsoft.com/dotnet/sdk:10.0-alpine", "python3"),
    "ruby": ("ruby:3.4-alpine", "python3"),
    "c": ("alpine:3", "python3 gcc musl-dev"),
}


def affected(changed):
    if any(path.startswith(tuple(SHARED)) for path in changed):
        return list(PATHS)
    return [language for language, paths in PATHS.items()
            if any(path.startswith(tuple(paths)) for path in changed)]


def plan(languages):
    install, musl = [], []
    for language in languages:
        for check in CHECKS.get(language, [language]):
            systems = SYSTEMS.get(check) or [
                s for s in EVERY_SYSTEM if not (check in UNIX_ONLY and s.startswith("windows"))]
            install += [{"language": check, "packages": language, "os": s} for s in systems]
            if check not in ALPINE:
                continue
            image, needs = ALPINE[check]
            musl += [{"language": check, "packages": language, "image": image,
                      "needs": needs, "os": s} for s in ("ubuntu-latest", "ubuntu-24.04-arm")]
    return {"languages": languages, "install": install, "musl": musl}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--base")
    group.add_argument("--languages")
    options = parser.parse_args()
    if options.base:
        changed = subprocess.check_output(
            ["git", "diff", "--name-only", f"{options.base}...HEAD"], cwd=ROOT,
            text=True).splitlines()
        languages = affected(changed)
    elif options.languages:
        languages = options.languages.split(",")
        if unknown := set(languages) - set(PATHS):
            parser.error(f"unknown language: {', '.join(sorted(unknown))}")
    else:
        languages = list(PATHS)
    for name, value in plan(languages).items():
        print(f"{name}={json.dumps(value, separators=(',', ':'))}")


if __name__ == "__main__":
    main()
