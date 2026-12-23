#!/usr/bin/env python3
"""Compare cargo-expand output for the disabled annotated const functions."""
import os
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
expand = os.environ.get("CARGO_EXPAND") or shutil.which("cargo-expand")
if not expand:
    raise SystemExit("cargo-expand is required for this snapshot check")
expanded = subprocess.check_output(
    [expand, "expand", "-p", "spanscope", "--test", "disabled",
     "--no-default-features", "--color", "never"],
    cwd=ROOT,
    text=True,
)
match = re.search(
    r"^const fn unchanged\(value: u32\) -> u32 \{\n    value \+ 1\n\}",
    expanded,
    flags=re.MULTILINE,
)
assert match, "disabled annotated function missing or altered in expansion"
actual = match.group(0) + "\n"
expected = (ROOT / "spanscope/tests/snapshots/disabled_expanded.txt").read_text()
assert actual == expected, "disabled expansion differs from committed snapshot"
assert "__private::enter" not in expanded, "disabled target contains runtime entry call"
assert re.search(
    r"^const fn unchanged_flow\(value: u32\) -> u32 \{\n    value \+ 2\n\}",
    expanded,
    flags=re.MULTILINE,
), "disabled flow declaration alters its function"
print("disabled const function expansion matches original tokens")

# Collecting without `dataflow`, a declaration must expand like a plain `#[trace]`.
collected = subprocess.check_output(
    [expand, "expand", "-p", "spanscope", "--test", "flow_ignored",
     "--no-default-features", "--features", "enabled", "--color", "never"],
    cwd=ROOT,
    text=True,
)
bodies = [
    re.search(rf"^    pub fn {name}\(.*?^    \}}", collected, flags=re.MULTILINE | re.DOTALL)
    for name in ("plain", "declared")
]
assert all(bodies), "functions missing from the flow_ignored expansion"
plain, declared = (re.sub(r"\d+u32", "LINE", body.group(0)) for body in bodies)
assert plain.replace("plain", "declared") == declared, "flow alters code without dataflow"
print("flow declaration adds nothing without the dataflow feature")

memo_expanded = subprocess.check_output(
    [expand, "expand", "-p", "spanscope", "--test", "memo_disabled",
     "--no-default-features", "--color", "never"],
    cwd=ROOT,
    text=True,
)
match = re.search(
    r"^const fn unchanged_memo\(value: u32\) -> u32 \{\n    value \* 2\n\}",
    memo_expanded,
    flags=re.MULTILINE,
)
assert match, "disabled memoized function missing or altered in expansion"
expected = (ROOT / "spanscope/tests/snapshots/memo_disabled_expanded.txt").read_text()
assert match.group(0) + "\n" == expected, "disabled memo expansion differs from committed snapshot"
assert "__memo" not in memo_expanded, "disabled target contains memo runtime calls"
print("disabled memo function expansion matches original tokens")
