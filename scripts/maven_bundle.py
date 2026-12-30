#!/usr/bin/env python3
"""Pack the Java and Kotlin packages as Maven Central takes them.

    scripts/maven_bundle.py REPOSITORY BUNDLE.zip [--sign]

REPOSITORY is the folder that `build_packages.py` wrote, `.../jvm/maven`. Each file gets its
checksums and, with `--sign`, a signature of the default GPG key, whose passphrase is read
from `GPG_PASSPHRASE`. This uploads nothing: without `--sign` it shows what the bundle
would hold.
"""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import zipfile

# Gradle also writes checksums and the index of a repository, which the bundle does not take.
SKIPPED = (".md5", ".sha1", ".sha256", ".sha512", ".asc")


def signature(path):
    return subprocess.run(
        ["gpg", "--batch", "--pinentry-mode", "loopback", "--passphrase-fd", "0", "--armor",
         "--detach-sign", "--output", "-", str(path)],
        input=os.environ.get("GPG_PASSPHRASE", "").encode(), stdout=subprocess.PIPE,
        check=True).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("repository", type=Path)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--sign", action="store_true")
    options = parser.parse_args()
    files = sorted(path for path in options.repository.rglob("*") if path.is_file()
                   and not path.name.startswith("maven-metadata") and path.suffix not in SKIPPED)
    assert files, f"nothing in {options.repository}"
    with zipfile.ZipFile(options.bundle, "w", zipfile.ZIP_DEFLATED) as bundle:
        for path in files:
            name = path.relative_to(options.repository).as_posix()
            content = path.read_bytes()
            bundle.writestr(name, content)
            for algorithm in ("md5", "sha1"):
                bundle.writestr(f"{name}.{algorithm}", hashlib.new(algorithm, content).hexdigest())
            if options.sign:
                bundle.writestr(f"{name}.asc", signature(path))
    print(f"{options.bundle}: {len(files)} files{', signed' if options.sign else ', not signed'}")


if __name__ == "__main__":
    main()
