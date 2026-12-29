"""Marks the wheel as one for this platform: it holds a library, but no extension module."""

import os
from typing import Any

from setuptools import Distribution, setup
from setuptools.command.bdist_wheel import bdist_wheel


class PlatformWheel(bdist_wheel):
    def finalize_options(self) -> None:
        super().finalize_options()
        self.root_is_pure = False

    def get_tag(self) -> Any:
        # Any Python 3 can load the library. The release says for which systems it was
        # built, for example `manylinux_2_28_x86_64`.
        platform = os.environ.get("SPANSCOPE_WHEEL_PLATFORM") or super().get_tag()[2]
        return "py3", "none", platform


class PlatformDistribution(Distribution):
    def has_ext_modules(self) -> bool:
        return True


setup(cmdclass={"bdist_wheel": PlatformWheel}, distclass=PlatformDistribution)
