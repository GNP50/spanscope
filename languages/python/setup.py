"""Builds the wheel for one platform: it holds a library, but no extension module.

In a clone of the repository without that library, also when pip installs from Git, it
compiles the library, which needs Rust.
"""

import os
import platform
import shutil
import subprocess
from pathlib import Path
from typing import Any

from setuptools import Distribution, setup
from setuptools.command.bdist_wheel import bdist_wheel

HERE = Path(__file__).resolve().parent
LIBRARY = {"Darwin": "libspanscope_ffi.dylib", "Windows": "spanscope_ffi.dll"}.get(
    platform.system(), "libspanscope_ffi.so"
)


def compile_library() -> None:
    target = HERE / "src/spanscope" / LIBRARY
    root = HERE.parents[1]
    # A release puts the library of the wheel's system there, which may not be this one.
    given = any(target.parent.glob("*spanscope_ffi.*"))
    if given or not (root / "spanscope-ffi/Cargo.toml").exists():
        return
    if shutil.which("cargo") is None:
        raise SystemExit("Installing spanscope from its source needs Rust: https://rustup.rs")
    command = ["cargo", "build", "--release", "--locked", "-p", "spanscope-ffi"]
    subprocess.run([*command, "--target-dir", str(root / "target")], cwd=root, check=True)
    shutil.copy(root / "target/release" / LIBRARY, target)


class PlatformWheel(bdist_wheel):
    def finalize_options(self) -> None:
        super().finalize_options()
        self.root_is_pure = False

    def get_tag(self) -> Any:
        # Any Python 3 can load the library. The release says for which systems it was
        # built, for example `manylinux_2_28_x86_64`.
        name = os.environ.get("SPANSCOPE_WHEEL_PLATFORM") or super().get_tag()[2]
        return "py3", "none", name


class PlatformDistribution(Distribution):
    def has_ext_modules(self) -> bool:
        return True


compile_library()
setup(cmdclass={"bdist_wheel": PlatformWheel}, distclass=PlatformDistribution)
