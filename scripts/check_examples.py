#!/usr/bin/env python3
"""Run every example of the documentation and check that its profile shows what it should.

    scripts/check_examples.py [--reports DIRECTORY] [language ...]

The pages show these very files. `--reports` also writes the live report of every
language, from its example `tour`.
"""
import argparse
import functools
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import build_dotnet
import build_go
import build_javascript
import build_jvm
import build_python
import build_ruby
import build_swift

ROOT = Path(__file__).resolve().parents[1]
EXAMPLES = ROOT / "site/examples"
LANGUAGES = json.loads((ROOT / "site/languages.json").read_text(encoding="utf-8"))


def spans(profile):
    return {span["name"].split("::")[-1].split(".")[-1] for span in profile["spans"]}


def has_insight(*kinds):
    def check(profile):
        found = {insight["kind"] for insight in profile["analysis"]["insights"]}
        assert set(kinds) <= found, f"{set(kinds) - found} missing, there are only {found}"
    return check


def check_first(profile):
    # C# writes the names of methods with a capital letter.
    assert {"run", "parse"} <= {name.lower() for name in spans(profile)}, spans(profile)
    assert profile["roots"][0]["metrics"], "no metric"


def check_cache(profile):
    cache, = profile["memo"]["functions"]
    assert (cache["hits"], cache["misses"]) == (57, 3), cache


def check_objects(profile):
    calls = sum(call["changed_calls"] for call in profile["objects"]["instances"][0]["calls"])
    assert calls == 1, f"{calls} calls changed the cart"


def check_context(count):
    def check(profile):
        names = {span["id"]: span["name"] for span in profile["spans"]}
        counts = {len(chain["path"]): chain["count"] for chain in profile["chains"]
                  if "download" in names[chain["path"][-1]].lower()}
        assert counts == {2: count}, f"downloads by depth: {counts}"
        assert {root["completion"] for root in profile["roots"]} == {"complete"}
    return check


def check_settings(profile):
    assert len(profile["roots"]) <= 10


# What must be true for every language that has the example.
CHECKS = {
    "first": check_first,
    "repeated": has_insight("memo.candidate"),
    "cache": check_cache,
    "growth": has_insight("growth.superlinear"),
    "flow": has_insight("parallel.candidate"),
    "objects": check_objects,
    "threads": check_context(3),
    "async": check_context(2),
    "settings": check_settings,
    "tour": has_insight("memo.candidate", "growth.superlinear", "parallel.candidate"),
}


@functools.cache
def once(*command, cwd=ROOT):
    subprocess.run([str(part) for part in command], cwd=cwd, check=True)


def rust(path, _):
    once("cargo", "build", "--release", "--quiet", "--locked", "--target-dir",
         ROOT / "target/examples", cwd=EXAMPLES / "rust")
    return [ROOT / "target/examples/release" / path.stem]


def python(path, _):
    if not getattr(python, "is_ready", False):
        build_python.copy_library("release")
        python.is_ready = True
        os.environ["PYTHONPATH"] = str(ROOT / "languages/python/src")
    return [sys.executable, path]


def javascript(path, _):
    folder = EXAMPLES / "javascript"
    if not getattr(javascript, "is_ready", False):
        build_javascript.copy_library("release")
        build_javascript.npm("run", "build")
        javascript.is_ready = True
        once(shutil.which("npm"), "install", "--no-package-lock", "--silent", cwd=folder)
        once("node", build_javascript.PACKAGE / "node_modules/typescript/bin/tsc", "-p", folder)
    return ["node", path]


def go(path, folder):
    if not getattr(go, "is_ready", False):
        build_go.copy_library("release")
        go.is_ready = True
    program = folder / (path.stem + ".exe")
    subprocess.run(["go", "build", "-o", program, path.name], cwd=path.parent, check=True)
    return [program]


def ruby(path, _):
    if not getattr(ruby, "is_ready", False):
        build_ruby.copy_library("release")
        ruby.is_ready = True
    return ["ruby", "-I", ROOT / "languages/ruby/lib", path]


def csharp(path, folder):
    if not getattr(csharp, "is_ready", False):
        build_dotnet.copy_library("release")
        build_dotnet.build_weaver()
        csharp.is_ready = True
    out = folder / "build"
    subprocess.run(["dotnet", "build", "-c", "Release", "--nologo", "-v", "quiet",
                    f"-p:Example={path.stem}", "-o", out], cwd=path.parent, check=True,
                   stdout=subprocess.DEVNULL)
    # Compiled once, fully: compiling again while it runs can hide how the time grows.
    os.environ["DOTNET_TieredCompilation"] = "0"
    return ["dotnet", out / f"{path.stem}.dll"]


def swift(path, _):
    """One package in `target` with a program for each example, so that they build once.

    The examples are optimized, or their loops would hide what they show. The package
    stays in debug mode: an optimized SwiftSyntax takes minutes to compile.
    """
    package = ROOT / "target/examples-swift"
    if not getattr(swift, "is_ready", False):
        build_swift.copy_library("release")
        swift.is_ready = True
        shutil.rmtree(package / "Sources", ignore_errors=True)
        targets = []
        for source in sorted(path.parent.glob("*.swift")):
            folder = package / "Sources" / f"example_{source.stem}"
            folder.mkdir(parents=True)
            shutil.copy(source, folder)
            targets.append(f"""
        .executableTarget(
            name: "example_{source.stem}",
            dependencies: [.product(name: "Spanscope", package: "swift")],
            swiftSettings: [.unsafeFlags(["-O"])]),""")
        (package / "Package.swift").write_text(f"""// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "examples",
    platforms: [.macOS(.v13)],
    dependencies: [.package(path: {json.dumps(str(ROOT / "languages/swift"))})],
    targets: [{"".join(targets)}
    ])
""", encoding="utf-8")
        once("swift", "build", cwd=package)
    binaries = subprocess.check_output(["swift", "build", "--show-bin-path"], cwd=package, text=True)
    return [Path(binaries.strip()) / f"example_{path.stem}"]


def c(path, folder):
    once("cargo", "build", "--release", "--quiet", "--locked", "-p", "spanscope-c")
    program = folder / path.stem
    subprocess.run(["cc", "-I", ROOT / "spanscope-c/include", path,
                    ROOT / "target/release/libspanscope_c.a", "-lpthread", "-ldl", "-lm",
                    "-o", program], check=True)
    return [program]


def jvm(name):
    if not getattr(jvm, "is_ready", False):
        build_jvm.copy_library("release")
        build_jvm.gradle(":examples:classes", ":examples:writeClassPath", ":spanscope-agent:shadowJar")
        jvm.is_ready = True
    path = (EXAMPLES / "jvm/build/classpath.txt").read_text(encoding="utf-8")
    return ["java", f"-javaagent:{build_jvm.agent()}", "-cp", path, name]


def java(path, _):
    return jvm(path.stem.capitalize())


def kotlin(path, _):
    return jvm(f"{path.stem}.{path.stem.capitalize()}Kt")


# Language: returns the command that runs an example.
RUNNERS = {"swift": swift, "csharp": csharp, "ruby": ruby, "rust": rust, "python": python, "javascript": javascript, "go": go, "java": java,
           "kotlin": kotlin, "c": c}


def play(language, path, reports):
    with tempfile.TemporaryDirectory() as name:
        folder = Path(name)
        command = RUNNERS[language](path, folder)
        output = folder / "profile.json"
        environment = {**os.environ, "SPANSCOPE_OUTPUT": str(output)}
        done = subprocess.run([str(part) for part in command], cwd=folder, env=environment,
                              capture_output=True, text=True, timeout=120)
        assert done.returncode == 0, done.stderr
        if path.stem == "settings":
            output = folder / "checkout.json"
        assert output.exists(), f"no {output.name}\n{done.stderr}"
        CHECKS[path.stem](json.loads(output.read_text(encoding="utf-8")))
        if reports and path.stem == "tour":
            target = reports / language
            shutil.rmtree(target, ignore_errors=True)
            once("cargo", "build", "--release", "--quiet", "--locked", "-p", "cargo-spanscope")
            subprocess.run([ROOT / "target/release/cargo-spanscope", output, "--output", target,
                            "--no-open"], check=True, stdout=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--reports", type=lambda path: Path(path).resolve())
    parser.add_argument("languages", nargs="*", metavar="language")
    options = parser.parse_args()
    failed = 0
    for language in LANGUAGES:
        if options.languages and language["id"] not in options.languages:
            continue
        paths = sorted(EXAMPLES.glob(language["example"]))
        assert paths, f"no examples for {language['name']}"
        for path in paths:
            assert path.stem in CHECKS, f"{path.relative_to(ROOT)}: no check for this example"
            try:
                for left in reversed(range(3)):
                    try:
                        play(language["id"], path, options.reports)
                        break
                    except AssertionError:
                        # A pause of the machine can hide how the time grows.
                        if not left or path.stem not in ("growth", "tour"):
                            raise
            except (AssertionError, KeyError, ValueError, subprocess.SubprocessError) as error:
                failed += 1
                print(f"{language['id']} {path.stem}: FAILED\n    {error}")
            else:
                print(f"{language['id']} {path.stem}: ok")
    if failed:
        sys.exit(f"{failed} examples failed")


if __name__ == "__main__":
    main()
