#!/usr/bin/env python3
"""Run the scenarios of `conformance/` and compare their profiles with the reference.

    scripts/check_conformance.py [--write] [--scenario NAME] [language ...]

The reference is the Rust program: `--write` stores its profiles in the scenarios. All
programs run on a clock that only they advance, so apart from what names the run and the
language, the profiles must be identical. The exceptions of a language are listed with
their reasons in `conformance/languages/<language>.json`.
"""
import argparse
import difflib
import fnmatch
import functools
import json
import os
from pathlib import Path
import re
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
FOLDER = ROOT / "conformance"
TEXTS = json.loads((ROOT / "spanscope-core/src/languages.json").read_text(encoding="utf-8"))


def cargo(*features):
    """Builds the reference program and returns its path."""
    target = ROOT / "target/conformance" / ("off" if features else "on")
    environment = {**os.environ, "RUSTFLAGS": "--cfg spanscope_fake_clock"}
    subprocess.run(["cargo", "build", "--release", "--quiet", "--locked", "--target-dir", target,
                    *features], cwd=FOLDER / "rust", env=environment, check=True)
    name = "spanscope-conformance" + (".exe" if os.name == "nt" else "")
    return [str(target / "release" / name)]


def rust(scenario):
    # Rust switches collection off when it compiles.
    return cargo("--no-default-features") if scenario == "disabled" else cargo()


@functools.lru_cache
def python_library():
    build_python.copy_library("release")


def python(_):
    """The package from the source tree, with a library that was just built."""
    python_library()
    os.environ["PYTHONPATH"] = str(ROOT / "languages/python/src")
    return [sys.executable, str(FOLDER / "python/scenarios.py")]


@functools.lru_cache
def javascript_package():
    build_javascript.copy_library("release")
    build_javascript.npm("run", "build:testing")


def javascript(_):
    javascript_package()
    return ["node", str(FOLDER / "javascript/scenarios.mjs")]


def go(_):
    build_go.copy_library("release")
    program = ROOT / "target/conformance" / ("go.exe" if os.name == "nt" else "go")
    subprocess.run(["go", "build", "-o", program, "."], cwd=FOLDER / "go", check=True)
    return [str(program)]


@functools.lru_cache
def jvm_programs():
    build_jvm.copy_library("release")
    build_jvm.gradle(":conformance:classes", ":conformance:writeClassPath", ":spanscope-agent:shadowJar")
    path = (FOLDER / "jvm/build/classpath.txt").read_text(encoding="utf-8")
    return ["java", "-Xshare:auto", "-XX:TieredStopAtLevel=1", f"-javaagent:{build_jvm.agent()}", "-cp", path]


def java(_):
    return [*jvm_programs(), "conformance.Scenarios"]


def kotlin(_):
    return [*jvm_programs(), "conformance.KotlinScenariosKt"]


@functools.lru_cache
def ruby_library():
    build_ruby.copy_library("release")


def ruby(_):
    """The package from the source tree, with a library that was just built."""
    ruby_library()
    return ["ruby", "-I", str(ROOT / "languages/ruby/lib"), str(FOLDER / "ruby/scenarios.rb")]


@functools.lru_cache
def csharp_program():
    build_dotnet.copy_library("release")
    build_dotnet.build_weaver()
    out = ROOT / "target/conformance/csharp"
    subprocess.run(["dotnet", "build", "-c", "Release", "--nologo", "-v", "quiet", "-o", out,
                    FOLDER / "csharp"], check=True)
    return ["dotnet", str(out / "conformance.dll")]


def csharp(_):
    return csharp_program()


@functools.lru_cache
def swift_program():
    build_swift.copy_library("release")
    folder = FOLDER / "swift/scenarios"
    subprocess.run(["swift", "build"], cwd=folder, check=True)
    path = subprocess.check_output(["swift", "build", "--show-bin-path"], cwd=folder, text=True)
    return str(Path(path.strip()) / "Scenarios")


def swift(_):
    return [swift_program()]


@functools.lru_cache
def c_program():
    """spanscope-c on the clock of the program, and the program that uses it."""
    target = ROOT / "target/conformance/c-library"
    environment = {**os.environ, "RUSTFLAGS": "--cfg spanscope_fake_clock"}
    subprocess.run(["cargo", "build", "--release", "--quiet", "--locked", "--package", "spanscope-c",
                    "--features", "spanscope-c/ml",
                    "--target-dir", target], cwd=ROOT, env=environment, check=True)
    program = ROOT / "target/conformance/c"
    system = ["-ldl"] if sys.platform.startswith("linux") else []
    subprocess.run([os.environ.get("CC", "cc"), "-std=c11", "-Wall", "-Wextra", "-Werror", "-g",
                    "-I", ROOT / "spanscope-c/include", FOLDER / "c/scenarios.c",
                    target / "release/libspanscope_c.a", "-lpthread", "-lm", *system, "-o", program],
                   check=True)
    return str(program)


def c(_):
    return [c_program()]


# Both write the same package name into the profile, and get the same advice.
TEXTS["kotlin"] = TEXTS["java"]

# Language: the command that plays a scenario, whose name is appended.
PROGRAMS = {
    "ruby": ruby,
    "rust": rust,
    "csharp": csharp,
    "python": python,
    "javascript": javascript,
    "go": go,
    "java": java,
    "kotlin": kotlin,
    "swift": swift,
}
if os.name != "nt":
    PROGRAMS["c"] = c


def neutral_text(text, language):
    """Replaces what the advice says differently in each language."""
    texts = {**TEXTS["other"], **TEXTS[language]}
    for advice in texts.get("overlap", {}).values():
        text = text.replace(f" {advice}", "")
    words = {**texts, "hidden": ", ".join(texts["hidden"])}
    for key in ("hidden", "contention", "purity", "memo_probe_result", "flow", "trace"):
        text = text.replace(words[key], f"{{{key}}}")
    return text


def neutral(profile, language):
    """Leaves only what must be the same everywhere."""
    meta = profile["meta"]
    # What a runtime allocates differs from run to run, and the reference counts nothing.
    # The tests of each package check the numbers.
    if meta["capture"].pop("alloc_bytes_tracked", False):
        for chain in profile["chains"]:
            chain["alloc_bytes"] = 0
            chain.pop("alloc_unknown", None)
        analysis = profile["analysis"]
        analysis["insights"] = [insight for insight in analysis["insights"]
                                if not insight["kind"].startswith("allocation.")]
    for key in ("program", "started_at", "host", "features", "build", "runtime"):
        meta.pop(key, None)
    for span in profile["spans"]:
        del span["file"], span["line"]
    # Labels in order of appearance: which values are equal matters, not their hashes.
    labels = {root["uid"]: f"run {number}" for number, root in enumerate(profile["roots"])}
    prints = {}

    def walk(value):
        if isinstance(value, dict):
            return {key: found for key, item in value.items()
                    if (found := entry(key, item)) is not DROPPED}
        if isinstance(value, list):
            return [walk(item) for item in value]
        return labels.get(value, value) if isinstance(value, str) else value

    def entry(key, item):
        if key in ("file", "line"):
            return DROPPED
        # Lines of a version of an object: how many must be the same, not which.
        if key == "lines":
            return len(item)
        if key == "fingerprint" and isinstance(item, str):
            return prints.setdefault(item, f"value {len(prints)}")
        # Names of types, as in `Vec<f64>` and `list`.
        if key in ("type_name", "label", "example", "type"):
            return DROPPED
        if key == "blind_spots":
            hidden = {**TEXTS["other"], **TEXTS[language]}["hidden"]
            return [text for text in item if text not in hidden]
        if key in ("explanation", "title"):
            return neutral_text(item, language)
        return walk(item)

    profile = walk(profile)
    for cache in (profile.get("memo") or {}).get("functions", []):
        # What the values occupy in the memory of the language.
        del cache["bytes"]
    for kind in (profile.get("objects") or {}).get("types", []):
        kind["name"] = re.split(r"[.:]+", kind["name"])[-1]
    return profile


DROPPED = object()


def leaves(value, path=""):
    """Flat `path: value` lines."""
    if isinstance(value, dict) and value:
        for key in sorted(value):
            yield from leaves(value[key], f"{path}.{key}" if path else key)
    elif isinstance(value, list) and value:
        for number, item in enumerate(value):
            yield from leaves(item, f"{path}[{number}]")
    else:
        yield path, json.dumps(value, ensure_ascii=False)


def play(language, name, scenario):
    """Returns the output and the neutral profile, or `None` if there is none."""
    command = [*PROGRAMS[language](name), name]
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder) / "profile.json"
        environment = {key: value for key, value in os.environ.items()
                       if not key.startswith("SPANSCOPE_")}
        environment.update(scenario.get("environment", {}))
        environment.update(SPANSCOPE_OUTPUT=str(output), SPANSCOPE_FAKE_CLOCK="1")
        run = subprocess.run(command, cwd=ROOT, env=environment,
                             capture_output=True, text=True, encoding="utf-8", timeout=120)
        if run.returncode != 0:
            raise RuntimeError(f"exit code {run.returncode}\n{run.stderr}")
        profile = None
        if output.exists():
            profile = neutral(json.loads(output.read_text(encoding="utf-8")), language)
        return run.stdout.split(), profile


def compare(expected, found, exceptions):
    """The differences that no exception allows, and the exceptions that allowed one."""
    used = set()

    def allowed(path):
        plain = re.sub(r"\[\d+\]", "[]", path)
        for position, exception in enumerate(exceptions):
            if any(fnmatch.fnmatchcase(plain, pattern.replace("[]", "[[]]"))
                   for pattern in exception["paths"]):
                return position
        return None

    lines = []
    for side in (expected, found):
        lines.append([f"{path} = {value}" for path, value in leaves(side)])
    differences = [line for line in difflib.unified_diff(*lines, "expected", "found", lineterm="", n=0)
                   if line[:1] in "+-" and line[:3] not in ("+++", "---")]
    rest = []
    for line in differences:
        position = allowed(line[1:].split(" = ", 1)[0])
        if position is None:
            rest.append(line)
        else:
            used.add(position)
    return rest, used


def check_the_check():
    """A changed count and a missing insight must not pass."""
    expected = {"insights": ["memo.candidate"], "count": 3}
    for found in ({**expected, "count": 4}, {**expected, "insights": []}):
        assert compare(expected, found, [])[0], found
    exception = {"paths": ["count"]}
    assert compare(expected, {**expected, "count": 4}, [exception]) == ([], {0})
    assert compare(expected, {**expected, "insights": []}, [exception])[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--write", action="store_true", help="store what the reference does")
    parser.add_argument("--scenario", action="append")
    parser.add_argument("languages", nargs="*", metavar="language")
    options = parser.parse_args()
    paths = sorted((FOLDER / "scenarios").glob("*.json"))
    if options.scenario:
        paths = [path for path in paths if path.stem in options.scenario]
    assert paths, "no such scenario"
    if options.write:
        for path in paths:
            scenario = json.loads(path.read_text(encoding="utf-8"))
            scenario["output"], scenario["profile"] = play("rust", path.stem, scenario)
            text = json.dumps(scenario, ensure_ascii=False, indent=1, sort_keys=False)
            path.write_text(text + "\n", encoding="utf-8", newline="\n")
        print(f"wrote {len(paths)} scenarios")
        return
    check_the_check()
    features = set(json.loads((FOLDER / "features.json").read_text(encoding="utf-8")))
    failed = 0
    for language in options.languages or PROGRAMS:
        about = json.loads((FOLDER / "languages" / f"{language}.json").read_text(encoding="utf-8"))
        assert set(about["features"]) == features, f"{language}: features of conformance/features.json"
        skipped = about.get("skipped", {})
        for path in paths:
            if path.stem in skipped:
                print(f"{language} {path.stem}: skipped, {skipped[path.stem]}")
                continue
            scenario = json.loads(path.read_text(encoding="utf-8"))
            exceptions = [exception for exception in about["differences"]
                          if path.stem in exception["scenarios"] or "*" in exception["scenarios"]]
            try:
                output, profile = play(language, path.stem, scenario)
                rest, used = compare({"output": scenario["output"], "profile": scenario["profile"]},
                                     {"output": output, "profile": profile}, exceptions)
            except (RuntimeError, subprocess.SubprocessError, ValueError) as error:
                rest, used = [str(error)], set()
            else:
                # An exception that is not needed hides the next real difference.
                rest += [f"needless exception: {exception['reason']}"
                         for position, exception in enumerate(exceptions)
                         if position not in used and "*" not in exception["scenarios"]]
            failed += bool(rest)
            print(f"{language} {path.stem}: {'FAILED' if rest else 'ok'}")
            for line in rest[:40]:
                print(f"    {line}")
            if len(rest) > 40:
                print(f"    and {len(rest) - 40} more lines")
    if failed:
        sys.exit(f"{failed} scenarios failed")


if __name__ == "__main__":
    main()
