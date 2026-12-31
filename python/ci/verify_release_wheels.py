"""Fail closed if the grouped platform artifacts do not match one immutable release."""
from email.parser import BytesParser
from pathlib import Path
import re
import sys
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from macos_wheel_tag import macos_archive_tag


def manylinux_compatible(platform):
    if platform in {"manylinux1_x86_64", "manylinux2010_x86_64", "manylinux2014_x86_64"}:
        return True
    match = re.fullmatch(r"manylinux_2_(\d+)_x86_64", platform)
    return match is not None and int(match[1]) <= 28


def main(directory, tag):
    if not re.fullmatch(r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", tag):
        raise ValueError("not a stable release tag")
    path = Path(directory)
    files = sorted(path.iterdir())
    expected = {"linux", "win", "mac-arm", "mac-x86"}
    if len(files) != len(expected):
        raise ValueError("exactly four platform wheels are required")
    for entry in files:
        if not entry.name.endswith(".whl"):
            raise ValueError(f"not a wheel: {entry.name}")
        fields = entry.name[:-4].split("-")
        if len(fields) != 5 or fields[:4] != ["jocforge", tag[1:], "py3", "none"]:
            raise ValueError(f"unexpected name/build/version/ABI: {entry.name}")
        platform_tags = set(fields[4].split("."))
        if all(manylinux_compatible(p) for p in platform_tags) and "manylinux_2_28_x86_64" in platform_tags:
            kind = "linux"
        elif platform_tags == {"win_amd64"}:
            kind = "win"
        elif len(platform_tags) == 1 and all(p.startswith("macosx_") and p.endswith("_arm64") for p in platform_tags):
            kind = "mac-arm"
        elif len(platform_tags) == 1 and all(p.startswith("macosx_") and p.endswith("_x86_64") for p in platform_tags):
            kind = "mac-x86"
        else:
            raise ValueError(f"unsupported wheel platform: {entry.name}")
        expected.remove(kind)  # reject duplicates and absent platform artifacts
        with ZipFile(entry) as archive:
            metadata_files = [p for p in archive.namelist() if p.endswith(".dist-info/METADATA")]
            wheel_files = [p for p in archive.namelist() if p.endswith(".dist-info/WHEEL")]
            if len(metadata_files) != 1 or len(wheel_files) != 1:
                raise ValueError(f"invalid wheel metadata: {entry.name}")
            metadata = BytesParser().parsebytes(archive.read(metadata_files[0]))
            wheel = BytesParser().parsebytes(archive.read(wheel_files[0]))
            if metadata["Name"] != "jocforge" or metadata["Version"] != tag[1:] or wheel["Root-Is-Purelib"] != "false":
                raise ValueError(f"wheel metadata/version mismatch: {entry.name}")
            if set(wheel.get_all("Tag")) != {f"py3-none-{p}" for p in platform_tags}:
                raise ValueError(f"wheel file name and internal tags disagree: {entry.name}")
            binaries = {"win": ("jocforge_capi.dll", "jocforge.exe"),
                        "linux": ("libjocforge_capi.so", "jocforge"),
                        "mac-arm": ("libjocforge_capi.dylib", "jocforge"),
                        "mac-x86": ("libjocforge_capi.dylib", "jocforge")}
            required = {*binaries[kind], "LICENSE", "THIRD_PARTY_NOTICES.md", "pcm.cdef"}
            missing = {p for p in required if "jocforge/_vendor/"+p not in archive.namelist()}
            if missing:
                raise ValueError(f"wheel missing files: {missing}")
            if kind.startswith("mac-") and {macos_archive_tag(archive)} != platform_tags:
                raise ValueError(f"macOS wheel platform does not match bundled binaries: {entry.name}")
        print(entry.name)
    if expected:
        raise ValueError(f"unbuilt wheel platforms: {expected}")


if __name__ == "__main__":
    main(*sys.argv[1:])
