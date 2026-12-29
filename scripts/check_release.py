#!/usr/bin/env python3
"""Check that the built packages hold what a release must hold. Publishes nothing.

    scripts/check_release.py [--dist DIRECTORY] [--require-all] [language ...]

Each package needs a library for every platform that it was built for, the licenses of the
project, and the notices of what it links. `--require-all` asks for every platform.
"""
import argparse
from pathlib import Path
import re
import tarfile
import zipfile

from build_packages import BUILDERS, NAMES, ROOT
import set_version

LIBRARY = re.compile(r"(lib)?spanscope_(ffi|c)\.(so|dll|dylib|a)$")


def names(path):
    if path.name.endswith((".tar.gz", ".tgz")):
        with tarfile.open(path) as archive:
            return archive.getnames()
    if path.suffix == ".gem":
        with tarfile.open(path) as gem, tarfile.open(fileobj=gem.extractfile("data.tar.gz")) as data:
            return data.getnames()
    with zipfile.ZipFile(path) as archive:
        return archive.namelist()


def require(path, entries, *wanted):
    for pattern in wanted:
        assert any(re.search(pattern, entry) for entry in entries), f"{path.name}: no {pattern}"


def libraries(entries):
    return [entry for entry in entries if LIBRARY.search(entry)]


def check(language, folder, require_all):
    version = re.escape(set_version.current())
    expected = len(NAMES[language])
    notices = [r"THIRD-PARTY-NOTICES"]
    licenses = [r"LICENSE-MIT", r"LICENSE-APACHE"]
    if language in ("python", "ruby", "c"):
        pattern = {"python": "*.whl", "ruby": "*.gem", "c": "*.tar.gz"}[language]
        found = sorted(folder.glob(pattern))
        assert found and (len(found) == expected or not require_all), \
            f"{language}: {len(found)} of {expected} packages"
        for path in found:
            entries = names(path)
            assert re.search(version, path.name), f"{path.name}: not the version of the project"
            assert libraries(entries), f"{path.name}: no library"
            require(path, entries, *licenses, *notices)
            if language != "c":
                assert len(libraries(entries)) == 1, f"{path.name}: {libraries(entries)}"
    elif language == "swift":
        path, = folder.glob(f"spanscope-swift-{set_version.current()}.tar.gz")
        entries = names(path)
        require(path, entries, *licenses, *notices, r"/Package\.swift$", r"/include/")
        found = libraries(entries)
        assert len(found) >= 2 or not require_all, found
        zips = sorted(folder.glob("*.zip"))
        assert len(zips) == 2 or not require_all, zips
        assert zips, "swift: no file with the engine alone"
        for path in zips:
            assert libraries(names(path)), f"{path.name}: no library"
    elif language == "javascript":
        path, = folder.glob(f"*-{set_version.current()}.tgz")
        entries = names(path)
        require(path, entries, *licenses, *notices)
        assert len(libraries(entries)) == expected or not require_all, libraries(entries)
    elif language == "go":
        path, = folder.rglob(f"v{set_version.current()}.zip")
        entries = names(path)
        require(path, entries, r"/LICENSE-MIT", r"/LICENSE-APACHE", *notices)
        assert len(libraries(entries)) == expected or not require_all, libraries(entries)
    elif language == "jvm":
        jars = {artifact: folder / f"maven/io/github/gnp50/spanscope-{artifact}/"
                f"{set_version.current()}/spanscope-{artifact}-{set_version.current()}"
                for artifact in ("java", "kotlin", "servlet", "agent")}
        for artifact, base in jars.items():
            for suffix in (".jar", ".pom", "-sources.jar", "-javadoc.jar"):
                assert Path(f"{base}{suffix}").is_file(), f"missing {base.name}{suffix}"
            pom = Path(f"{base}.pom").read_text(encoding="utf-8")
            for element in ("name", "description", "url", "licenses", "developers", "scm"):
                assert f"<{element}>" in pom, f"{base.name}.pom: no {element}"
        for artifact in ("java", "agent"):
            path = Path(f"{jars[artifact]}.jar")
            entries = names(path)
            require(path, entries, *licenses, *notices)
            assert len(libraries(entries)) == expected or not require_all, libraries(entries)
    elif language == "csharp":
        for package in ("spanscope-csharp", "spanscope-csharp-aspnetcore",
                        "spanscope-csharp-tool"):
            path = folder / f"{package}.{set_version.current()}.nupkg"
            entries = names(path)
            if package != "spanscope-csharp-aspnetcore":
                require(path, entries, *notices)
                found = libraries(entries)
                assert len(found) == expected or not require_all, found
                # A library outside `runtimes` would be that of the machine that packed.
                assert all("runtimes/" in entry for entry in found), found
    print(f"{language}: the packages hold what a release needs")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dist", type=Path, default=ROOT / "target/artifacts")
    parser.add_argument("--require-all", action="store_true")
    parser.add_argument("languages", nargs="*", metavar="language")
    options = parser.parse_args()
    for language in options.languages or BUILDERS:
        check(language, options.dist / language, options.require_all)


if __name__ == "__main__":
    main()
