#!/usr/bin/env python3
"""Check that the code in the README is that of the examples, which the tests run."""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
README = (ROOT / "README.md").read_text(encoding="utf-8")

missing = [str(path.relative_to(ROOT)) for path in sorted((ROOT / "site/examples").rglob("first.*"))
           if "target" not in path.parts and path.read_text(encoding="utf-8").strip() not in README]
if missing:
    sys.exit(f"the README shows other code than {', '.join(missing)}")
