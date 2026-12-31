"""Imperative shell: package the CLI and C ABI built from this exact checkout."""
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

from setuptools import Distribution, setup
from setuptools.command.bdist_wheel import bdist_wheel
from setuptools.command.build_py import build_py
from setuptools.command.sdist import sdist

sys.path.insert(0, str(Path(__file__).resolve().parent))
from macos_wheel_tag import macos_wheel_tag

ROOT = Path(__file__).resolve().parents[1]
if not (ROOT / "Cargo.lock").is_file():
    raise RuntimeError("Build a wheel from the full JOCForge repository")
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT
))
versions = {p["name"]: p["version"] for p in meta["packages"]}
native_version = versions["jocforge"]
if versions["jocforge-capi"] != native_version:
    raise RuntimeError("CLI and native PCM C ABI package versions must match")


release_tag = os.environ.get("JOCFORGE_RELEASE_TAG", "")
if release_tag:
    if not re.fullmatch(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", release_tag) or release_tag != f"v{native_version}":
        raise RuntimeError("stable release tag must match the locked native package version")
python_version = native_version if release_tag else native_version + ".dev0"


class Build(build_py):
    def run(self):
        super().run()
        dest = Path(self.build_lib) / "jocforge" / "_vendor"
        dest.mkdir(parents=True, exist_ok=True)
        result = subprocess.run(
            ["cargo", "build", "--locked", "--release", "-p", "jocforge-capi", "-p", "jocforge",
             "--message-format=json-render-diagnostics"], cwd=ROOT, check=True,
            stdout=subprocess.PIPE, text=True)
        files = {}
        for line in result.stdout.splitlines():
            rec = json.loads(line)
            if rec["reason"] != "compiler-artifact":
                continue
            if rec["target"]["name"] == "jocforge" and rec["executable"]:
                files["exe"] = rec["executable"]
            if rec["target"]["name"] == "jocforge_capi":
                files["lib"] = next(p for p in rec["filenames"] if p.endswith((".so", ".dylib", ".dll")))
        for key in ("exe", "lib"):
            shutil.copy2(files[key], dest)
        # Keep CFFI declarations derived from the very header compiled for this wheel.
        # Only remove include guards/includes and C++ linkage; keep enum/struct declarations.
        header = (ROOT / "crates/jocforge-capi/include/jocforge_pcm.h").read_text()
        declarations = "\n".join(l for l in header.splitlines()
                                 if not l.lstrip().startswith("#") and l.strip() not in ('extern "C" {', '}'))
        (dest / "pcm.cdef").write_text(declarations)
        for doc in ("LICENSE", "THIRD_PARTY_NOTICES.md"):
            shutil.copy2(ROOT / doc, dest)


class NativeDistribution(Distribution):
    def has_ext_modules(self):
        # Compiled code is a private C ABI library rather than a CPython extension.
        return True


class NativeWheel(bdist_wheel):
    def get_tag(self):
        if sys.platform == "darwin":
            # Python itself may be universal2 while Cargo built a single native slice.
            # The installed staging directory, not sysconfig, determines this wheel tag.
            dest = Path(self.bdist_dir) / "jocforge" / "_vendor"
            with (dest / "libjocforge_capi.dylib").open("rb") as dylib, \
                    (dest / "jocforge").open("rb") as executable:
                return "py3", "none", macos_wheel_tag(dylib, executable)
        return "py3", "none", super().get_tag()[2]


class SourceDist(sdist):
    def run(self):
        raise RuntimeError("Source builds require the full Rust checkout; use pip wheel ./python")


setup(distclass=NativeDistribution, version=python_version, cmdclass={
    "build_py": Build, "bdist_wheel": NativeWheel, "sdist": SourceDist,
})
