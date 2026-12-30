#!/usr/bin/env python3
"""Install the package of a language as a user does, and profile the first example with it.

    check_install.py LANGUAGE PACKAGES [--examples DIRECTORY]

PACKAGES is the folder that `build_packages.py` wrote for that language. The check needs
only this file and the examples: it works in an empty folder, removes Rust from the `PATH`,
and caches nothing from earlier installations. The languages are `python`, `javascript`,
`go`, `java`, `kotlin`, `csharp`, `ruby`, `swift`, and `c`.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile

# Older releases lack what the Kotlin example needs; the version that the packages use.
KOTLIN = "2.4.21"
IS_WINDOWS = os.name == "nt"


def run(*command, cwd, env):
    command = [str(part) for part in command]
    # On Windows `npm` and `mvn` are scripts, which need their full name.
    command[0] = shutil.which(command[0], path=env["PATH"]) or command[0]
    print("$", " ".join(command), flush=True)
    subprocess.run(command, cwd=cwd, env=env, check=True)


def without_rust(env):
    folders = [folder for folder in env["PATH"].split(os.pathsep)
               if not any(shutil.which(tool, path=folder) for tool in ("cargo", "rustc"))]
    # A folder such as /usr/bin can hold Rust and much else: that machine cannot run this.
    env["PATH"] = os.pathsep.join(folders)
    for tool in ("cargo", "rustc"):
        assert shutil.which(tool, path=env["PATH"]) is None, f"{tool} is still on the PATH"
    for name in ("CARGO_HOME", "RUSTUP_HOME"):
        env.pop(name, None)


def install_python(packages, examples, folder, env):
    run(sys.executable, "-m", "venv", "venv", cwd=folder, env=env)
    python = folder / "venv" / ("Scripts/python.exe" if IS_WINDOWS else "bin/python")
    run(python, "-m", "pip", "install", "--quiet", "--no-cache-dir", "--no-index",
        "--find-links", packages, "spanscope-python", cwd=folder, env=env)
    shutil.copy(examples / "python/first.py", folder)
    run(python, "first.py", cwd=folder, env=env)
    return [python.parent / "spanscope"]


def install_javascript(packages, examples, folder, env):
    env["npm_config_cache"] = str(folder / "npm-cache")
    (folder / "package.json").write_text('{ "type": "module" }')
    package, = packages.glob("*.tgz")
    run("npm", "install", "--no-audit", "--no-fund", package, cwd=folder, env=env)
    shutil.copy(examples / "javascript/first.ts", folder)
    run("node", "first.ts", cwd=folder, env=env)
    return ["npx", "--no-install", "spanscope"]


def install_go(packages, examples, folder, env):
    module = "github.com/GNP50/spanscope/languages/go"
    versions, = packages.rglob("list")
    version = versions.read_text().strip()
    env.update(GOPROXY=packages.resolve().as_uri(), GOSUMDB="off", GOTOOLCHAIN="local",
               GOMODCACHE=str(folder / "modules"), GOFLAGS="-modcacherw", CGO_ENABLED="1")
    if platform.system() == "Linux" and platform.libc_ver()[0] != "glibc":
        env["GOFLAGS"] += " -tags=musl"
    shutil.copy(examples / "go/first.go", folder)
    run("go", "mod", "init", "first", cwd=folder, env=env)
    run("go", "get", f"{module}@{version}", cwd=folder, env=env)
    run("go", "run", "first.go", cwd=folder, env=env)
    return ["go", "run", f"{module}/cmd/spanscope"]


def install_jvm(language, packages, examples, folder, env):
    repository = (packages / "maven").resolve()
    agent, = repository.glob("io/github/gnp50/spanscope-agent/*/spanscope-agent-*[0-9].jar")
    version = agent.parent.name
    source = folder / "src/main" / language
    source.mkdir(parents=True)
    shutil.copy(examples / language / f"first.{'java' if language == 'java' else 'kt'}", source)
    plugin = "" if language == "java" else f"""
  <build><sourceDirectory>src/main/kotlin</sourceDirectory><plugins><plugin>
    <groupId>org.jetbrains.kotlin</groupId><artifactId>kotlin-maven-plugin</artifactId>
    <version>{KOTLIN}</version>
    <executions><execution><id>compile</id><goals><goal>compile</goal></goals></execution></executions>
    <configuration><jvmTarget>17</jvmTarget></configuration>
  </plugin></plugins></build>"""
    (folder / "pom.xml").write_text(f"""<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>first</groupId><artifactId>first</artifactId><version>1</version>
  <properties><maven.compiler.release>17</maven.compiler.release>
    <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties>
  <repositories><repository><id>spanscope</id><url>{repository.as_uri()}</url></repository></repositories>
  <dependencies><dependency>
    <groupId>io.github.gnp50</groupId><artifactId>spanscope-{language}</artifactId>
    <version>{version}</version>
  </dependency></dependencies>{plugin}
</project>""")
    run("mvn", "--batch-mode", "--quiet", f"-Dmaven.repo.local={folder / 'repository'}",
        "compile", "dependency:copy-dependencies", cwd=folder, env=env)
    main = "First" if language == "java" else "first.FirstKt"
    classes = os.pathsep.join(["target/classes", "target/dependency/*"])
    run("java", f"-javaagent:{agent}", "-cp", classes, main, cwd=folder, env=env)
    return ["java", "-jar", agent]


def install_dotnet(packages, examples, folder, env):
    env.update(NUGET_PACKAGES=str(folder / "nuget"), DOTNET_CLI_TELEMETRY_OPTOUT="1",
               DOTNET_NOLOGO="1")
    feed = packages.resolve()
    run("dotnet", "new", "console", "-o", "app", cwd=folder, env=env)
    shutil.copy(examples / "csharp/first.cs", folder / "app/Program.cs")
    run("dotnet", "add", "package", "spanscope-csharp", "--source", feed, cwd=folder / "app",
        env=env)
    run("dotnet", "run", "-c", "Release", cwd=folder / "app", env=env)
    shutil.copy(folder / "app/profile.json", folder)
    run("dotnet", "tool", "install", "spanscope-csharp-tool", "--tool-path", folder / "tool",
        "--source", feed, cwd=folder, env=env)
    return [folder / "tool/spanscope"]


def install_ruby(packages, examples, folder, env):
    gems = folder / "gems"
    env.update(GEM_HOME=str(gems), GEM_PATH=str(gems))
    env["PATH"] = os.pathsep.join([str(gems / "bin"), env["PATH"]])
    # The one dependency comes from RubyGems, the package from the folder, which holds a
    # gem for each platform. The names on macOS carry no version of the system.
    local = subprocess.check_output(
        [shutil.which("ruby", path=env["PATH"]), "-rrubygems", "-e", "puts Gem::Platform.local"],
        env=env, text=True).strip()
    if "darwin" in local:
        local = local[:local.index("darwin") + len("darwin")]
    package, = packages.glob(f"spanscope-ruby-*[0-9]-{local}.gem")
    run("gem", "install", "ffi", "--no-document", cwd=folder, env=env)
    run("gem", "install", "--local", package, "--ignore-dependencies", "--no-document",
        cwd=folder, env=env)
    shutil.copy(examples / "ruby/first.rb", folder)
    run("ruby", "first.rb", cwd=folder, env=env)
    return ["ruby", gems / "bin/spanscope"]


def install_swift(packages, examples, folder, env):
    archive, = packages.glob("spanscope-swift-*[0-9].tar.gz")
    with tarfile.open(archive) as unpacked:
        unpacked.extractall(folder, filter="data")
    # The folder names the package, as the address of the repository does for a release.
    (folder / archive.name.removesuffix(".tar.gz")).rename(folder / "spanscope")
    program = folder / "first"
    (program / "Sources/First").mkdir(parents=True)
    shutil.copy(examples / "swift/first.swift", program / "Sources/First")
    (program / "Package.swift").write_text("""// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "first",
    platforms: [.macOS(.v13)],
    dependencies: [.package(path: "../spanscope")],
    targets: [.executableTarget(
        name: "First", dependencies: [.product(name: "Spanscope", package: "spanscope")])])
""")
    run("swift", "build", cwd=program, env=env)
    run("swift", "run", "First", cwd=program, env=env)
    return ["swift", "run", "--package-path", program, "spanscope-cli"]


def install_c(packages, examples, folder, env):
    system = {"Darwin": "macos", "Linux": "linux"}[platform.system()]
    machine = {"x86_64": "x64", "amd64": "x64", "arm64": "arm64", "aarch64": "arm64"}[
        platform.machine().lower()]
    if system == "linux" and platform.libc_ver()[0] != "glibc":
        system = "linux-musl"
    archive, = packages.glob(f"spanscope-c-*[0-9]-{system}-{machine}.tar.gz")
    with tarfile.open(archive) as unpacked:
        unpacked.extractall(folder, filter="data")
    root = folder / archive.name.removesuffix(".tar.gz")
    shutil.copy(examples / "c/first.c", folder)
    libraries = ["-lpthread", "-ldl", "-lm"]
    run("cc", f"-I{root / 'include'}", "first.c", root / "lib/libspanscope_c.a", *libraries,
        "-o", "first", cwd=folder, env=env)
    run(folder / "first", cwd=folder, env=env)
    return [root / "bin/cargo-spanscope"]


INSTALLERS = {
    "python": install_python, "javascript": install_javascript, "go": install_go,
    "java": lambda *a: install_jvm("java", *a), "kotlin": lambda *a: install_jvm("kotlin", *a),
    "csharp": install_dotnet, "ruby": install_ruby, "c": install_c,
    "swift": install_swift,
}


def check(folder):
    profile = json.loads((folder / "profile.json").read_text(encoding="utf-8"))
    names = {span["name"].split("::")[-1].split(".")[-1].lower() for span in profile["spans"]}
    assert {"run", "parse"} <= names, f"the profile has {names}"
    assert profile["roots"] and profile["roots"][0]["metrics"], "no run with a metric"
    report = folder / "report"
    pages = [report] if report.is_file() else list(report.rglob("*.html"))
    assert pages and all(page.stat().st_size > 100_000 for page in pages), "no report"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("language", choices=INSTALLERS)
    parser.add_argument("packages", type=Path)
    parser.add_argument("--examples", type=Path,
                        default=Path(__file__).resolve().parents[1] / "site/examples")
    options = parser.parse_args()
    env = {key: value for key, value in os.environ.items() if not key.startswith("SPANSCOPE_")}
    without_rust(env)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as name:
        folder = Path(name).resolve()
        env["SPANSCOPE_OUTPUT"] = str(folder / "profile.json")
        if options.language == "csharp":
            # The program and the tool run in different folders.
            env["SPANSCOPE_OUTPUT"] = str(folder / "app/profile.json")
        command = INSTALLERS[options.language](options.packages.resolve(),
                                               options.examples.resolve(), folder, env)
        env.pop("SPANSCOPE_OUTPUT")
        run(*command, *([] if options.language == "c" else ["report"]), "profile.json",
            "--output", "report", "--no-open", cwd=folder, env=env)
        check(folder)
    print(f"{options.language}: installs, records, and reports without Rust")


if __name__ == "__main__":
    main()
