#!/usr/bin/env python3
"""Measure what one traced call costs in a language, and say when it grew.

    scripts/measure_overhead.py LANGUAGE

The result is the median time of a traced call beyond the plain one. Above twice the value
in `scripts/overhead_baseline.json` it prints a warning for GitHub Actions. Shared runners
are noisy, so a slow result never fails: only a measurement that cannot run does.
"""
import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import tempfile

import build_dotnet
import build_go
import build_javascript
import build_jvm
import build_python
import build_ruby

ROOT = Path(__file__).resolve().parents[1]
BASELINE = ROOT / "scripts/overhead_baseline.json"


def output(*command, cwd=ROOT, env=None):
    done = subprocess.run([str(part) for part in command], cwd=cwd, env=env, check=True,
                          stdout=subprocess.PIPE, text=True)
    print(done.stdout, flush=True)
    return done.stdout


def line(text, label):
    return float(re.search(rf"(?m)^{re.escape(label)}\s+(-?[\d.]+)", text)[1])


def rust(folder):
    output("cargo", "bench", "--quiet", "--locked", "-p", "spanscope", "--features", "enabled",
           "--bench", "sync_span", "--", "^(plain_call|rooted_call)$")
    criterion = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "criterion"
    traced, plain = (json.loads((criterion / name / "new/estimates.json").read_text())
                     ["median"]["point_estimate"] for name in ("rooted_call", "plain_call"))
    return traced - plain


def python(folder):
    build_python.copy_library("release")
    env = {**os.environ, "PYTHONPATH": str(ROOT / "languages/python/src")}
    return line(output(sys.executable, ROOT / "languages/python/examples/overhead.py", env=env),
                "@trace")


def javascript(folder):
    build_javascript.copy_library("release")
    build_javascript.npm("run", "build")
    package = ROOT / "languages/javascript"
    return line(output("node", "examples/overhead.mjs", cwd=package), "trace ")


def ruby(folder):
    build_ruby.copy_library("release")
    package = ROOT / "languages/ruby"
    return line(output("ruby", "-I", "lib", "bench/overhead.rb", cwd=package), "trace ")


def go(folder):
    build_go.copy_library("release")
    found = output("go", "test", "-run", "^$", "-bench", "^Benchmark(Plain|Start)$", "-count", "7",
                   ".", cwd=ROOT / "languages/go")
    times = {name: statistics.median(float(value) for value in re.findall(
        rf"(?m)^{name}(?:-\d+)?\s+\d+\s+([\d.]+) ns/op", found))
        for name in ("BenchmarkPlain", "BenchmarkStart")}
    return times["BenchmarkStart"] - times["BenchmarkPlain"]


def csharp(folder):
    build_dotnet.copy_library("release")
    build_dotnet.build_weaver()
    output("dotnet", "run", "-c", "Release", "--project", ROOT / "languages/dotnet/benchmarks",
           "--", "--filter", "*Calls.Trace", "*Calls.Call", "--exporters", "json", "--artifacts",
           folder)
    report, = (folder / "results").glob("*.json")
    times = {entry["Method"]: entry["Statistics"]["Median"]
             for entry in json.loads(report.read_text())["Benchmarks"]}
    return times["Trace"] - times["Call"]


def java(folder):
    build_jvm.copy_library("release")
    build_jvm.gradle(":spanscope-agent:shadowJar")
    agent = build_jvm.agent()
    output("javac", "-d", folder, "-cp", agent, ROOT / "scripts/overhead/Overhead.java")
    env = {**os.environ, "SPANSCOPE_OUTPUT": str(folder / "profile.json")}
    return line(output("java", f"-javaagent:{agent}", "-cp",
                       os.pathsep.join([str(agent), str(folder)]), "Overhead", env=env), "overhead")


def c(folder):
    output("cargo", "build", "--release", "--quiet", "--locked", "-p", "spanscope-c")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "release"
    output("cc", "-O2", f"-I{ROOT / 'spanscope-c/include'}", ROOT / "scripts/overhead/overhead.c",
           target / "libspanscope_c.a", "-lpthread", "-ldl", "-lm", "-o", folder / "overhead")
    env = {**os.environ, "SPANSCOPE_OUTPUT": str(folder / "profile.json")}
    return line(output(folder / "overhead", env=env), "overhead")


# Kotlin records through the same code as Java.
LANGUAGES = {"rust": rust, "c": c, "python": python, "javascript": javascript, "go": go,
             "java": java, "csharp": csharp, "ruby": ruby}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("language", choices=LANGUAGES)
    language = parser.parse_args().language
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        found = LANGUAGES[language](Path(folder))
    baseline = json.loads(BASELINE.read_text(encoding="utf-8"))["ns_per_call"].get(language)
    report = f"{language}: {found:.0f} ns per traced call; baseline {baseline or 'none'} ns"
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write(f"- {report}\n")
    if baseline and found > 2 * baseline:
        print(f"::warning title=Overhead of {language}::{report}")


if __name__ == "__main__":
    main()
