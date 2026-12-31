"""Metadata-only release gate tests. Actual platform code uses installed-wheel smoke tests."""
from pathlib import Path
import sys
import tempfile
import unittest
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci"))
from verify_release_wheels import main

PLATFORMS = [
    ("manylinux_2_28_x86_64", "libjocforge_capi.so", "jocforge"),
    ("win_amd64", "jocforge_capi.dll", "jocforge.exe"),
    ("macosx_11_0_arm64", "libjocforge_capi.dylib", "jocforge"),
    ("macosx_11_0_x86_64", "libjocforge_capi.dylib", "jocforge"),
]


def wheel(root, platform, lib, cli, *, version="1.3.0", metadata_version=None, pure=False):
    """Create a minimal ZIP exercising metadata checks; not an installable binary."""
    target = root / f"jocforge-{version}-py3-none-{platform}.whl"
    with ZipFile(target, "w") as out:
        dist = f"jocforge-{version}.dist-info"
        out.writestr(dist+"/METADATA", f"Name: jocforge\nVersion: {metadata_version or version}\n")
        out.writestr(dist+"/WHEEL", f"Root-Is-Purelib: {str(pure).lower()}\n" +
                      "".join(f"Tag: py3-none-{p}\n" for p in platform.split(".")))
        for name in (lib, cli, "LICENSE", "THIRD_PARTY_NOTICES.md", "pcm.cdef"):
            out.writestr("jocforge/_vendor/"+name, b"placeholder")
    return target


class ReleaseGateTests(unittest.TestCase):
    def test_complete_stable_set(self):
        with tempfile.TemporaryDirectory() as tmp:
            for platform, lib, cli in PLATFORMS:
                wheel(Path(tmp), platform, lib, cli)
            main(tmp, "v1.3.0")

    def test_bad_metadata_platform_or_version(self):
        for args, kw, tag in [
            (PLATFORMS[0], {"version":"1.3.0.dev0"}, "v1.3.0"),
            (PLATFORMS[0], {"metadata_version":"1.3.1"}, "v1.3.0"),
            (PLATFORMS[0], {"pure":True}, "v1.3.0"),
            (("linux_x86_64",*PLATFORMS[0][1:]), {}, "v1.3.0"),
            (PLATFORMS[0], {}, "v1.3.0-dev"),
        ]:
            with self.subTest(args=args, kw=kw, tag=tag), tempfile.TemporaryDirectory() as tmp:
                wheel(Path(tmp), *args, **kw)
                for platform, lib, cli in PLATFORMS[1:]:
                    wheel(Path(tmp), platform, lib, cli)
                with self.assertRaises(ValueError):
                    main(tmp, tag)

    def test_incomplete_set(self):
        with tempfile.TemporaryDirectory() as tmp:
            for platform,lib,cli in PLATFORMS[1:]:
                wheel(Path(tmp),platform,lib,cli)
            with self.assertRaises(ValueError):
                main(tmp, "v1.3.0")


if __name__ == "__main__":
    unittest.main()
