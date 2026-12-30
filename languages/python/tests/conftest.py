"""Runs programs in processes of their own, because a process collects only once."""

import json
import os
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

# Tests that need a profile start a program of their own. This process writes none.
os.environ["SPANSCOPE_ENABLED"] = "0"

PACKAGE = Path(__file__).resolve().parents[1]


class Profile:
    """A profile with the few questions the tests ask."""

    def __init__(self, data, output, errors):
        self.data = data
        self.output = output
        self.errors = errors
        self.names = {span["id"]: span["name"] for span in data["spans"]}

    @property
    def tree(self):
        """`caller > function`: how often it was called."""
        return {
            " > ".join(self.names[span] for span in chain["path"]): chain["count"]
            for chain in self.data["chains"]
        }

    def chain(self, path):
        for chain in self.data["chains"]:
            if " > ".join(self.names[span] for span in chain["path"]) == path:
                return chain
        raise KeyError(f"{path} is not in {self.tree}")

    @property
    def completions(self):
        return {root["completion"] for root in self.data["roots"]}

    @property
    def dropped(self):
        return self.data["meta"]["capture"]["dropped_records"]


@pytest.fixture
def run(tmp_path):
    """Runs a program and returns the finished process."""

    def run(code, *arguments, check=True, prefix=(), **environment):
        program = tmp_path / "program.py"
        program.write_text(textwrap.dedent(code), encoding="utf-8")
        clean = {key: value for key, value in os.environ.items() if not key.startswith("SPANSCOPE")}
        clean.update(
            PYTHONPATH=str(PACKAGE / "src"), SPANSCOPE_OUTPUT=str(tmp_path / "profile.json")
        )
        clean.update(environment)
        done = subprocess.run(
            [sys.executable, *prefix, str(program), *arguments],
            cwd=tmp_path,
            env=clean,
            capture_output=True,
            text=True,
            timeout=60,
        )
        assert not check or done.returncode == 0, done.stderr
        return done

    return run


@pytest.fixture
def record(run, tmp_path):
    """Runs a program and returns its profile."""

    def record(code, *arguments, **options):
        done = run(code, *arguments, **options)
        path = tmp_path / "profile.json"
        assert path.exists(), done.stderr
        return Profile(json.loads(path.read_text(encoding="utf-8")), done.stdout, done.stderr)

    return record
