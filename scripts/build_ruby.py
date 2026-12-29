#!/usr/bin/env python3
"""Build the gem of the Ruby package for this platform.

    scripts/build_ruby.py [--library PATH] [--out DIRECTORY]

Without `--library` it compiles `spanscope-ffi` first. To test from the source tree, set
`RUBYLIB=languages/ruby/lib`: this script leaves the library there.
"""
import argparse
from pathlib import Path
import shutil
import subprocess

from generate_bindings import LIBRARY

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "languages/ruby"


def copy_library(profile, library=None):
    """Puts the library where the package looks for it."""
    if library is None:
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--profile", profile,
                        "-p", "spanscope-ffi"], cwd=ROOT, check=True)
        library = ROOT / "target" / profile / LIBRARY
    target = PACKAGE / "lib/spanscope" / LIBRARY
    # A new file: a program that runs now keeps the old one.
    target.unlink(missing_ok=True)
    shutil.copy(library, target)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--library", type=Path)
    parser.add_argument("--out", type=Path, default=ROOT / "target/gems")
    options = parser.parse_args()
    copy_library("release", options.library)
    shutil.copy(ROOT / "spanscope-core/assets/THIRD-PARTY-NOTICES.md", PACKAGE)
    options.out.mkdir(parents=True, exist_ok=True)
    out = options.out.resolve()
    # Run in the folder of the gem: the list of its files is relative to it.
    subprocess.run(["ruby", "-S", "gem", "build", "spanscope-ruby.gemspec", "--output",
                    out / "spanscope-ruby.gem"], cwd=PACKAGE, check=True)
    platform = subprocess.run(["ruby", "-rrubygems", "-e", "puts Gem::Platform.local"],
                              capture_output=True, text=True, check=True).stdout.strip()
    version = subprocess.run(["ruby", "-r", PACKAGE / "lib/spanscope/version.rb", "-e",
                              "puts Spanscope::VERSION"], capture_output=True, text=True,
                             check=True).stdout.strip()
    target = out / f"spanscope-ruby-{version}-{platform}.gem"
    (out / "spanscope-ruby.gem").replace(target)
    print(target)


if __name__ == "__main__":
    main()
