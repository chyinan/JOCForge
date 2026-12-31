"""Metadata-only release gate tests. Actual platform code uses installed-wheel smoke tests."""
from pathlib import Path
from io import BytesIO
import struct
import sys
import tempfile
import unittest
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci"))
from verify_release_wheels import main
from macos_wheel_tag import macos_wheel_tag

PLATFORMS = [
    ("manylinux_2_28_x86_64", "libjocforge_capi.so", "jocforge"),
    ("win_amd64", "jocforge_capi.dll", "jocforge.exe"),
    ("macosx_11_0_arm64", "libjocforge_capi.dylib", "jocforge"),
    ("macosx_11_0_x86_64", "libjocforge_capi.dylib", "jocforge"),
]


def macho(arch, kind, version=(11, 0, 0), target=1, *, legacy=False):
    """A minimal thin header/load-command fixture, not an executable."""
    cpu, subtype = {"arm64": (0x0100000C, 0), "x86_64": (0x01000007, 3)}[arch]
    major, minor, patch = version
    packed = major << 16 | minor << 8 | patch
    if legacy:
        load = struct.pack("<4I",0x24,16,packed,packed)
    else:
        load = struct.pack("<6I",0x32,24,target,packed,packed,0)
    return struct.pack("<8I",0xFEEDFACF,cpu,subtype,kind,1,len(load),0,0) + load


def wheel(root, platform, lib, cli, *, version="1.3.0", metadata_version=None, pure=False, payload_arch=None):
    """Create a minimal ZIP exercising metadata checks; not an installable binary."""
    target = root / f"jocforge-{version}-py3-none-{platform}.whl"
    with ZipFile(target, "w") as out:
        dist = f"jocforge-{version}.dist-info"
        out.writestr(dist+"/METADATA", f"Name: jocforge\nVersion: {metadata_version or version}\n")
        out.writestr(dist+"/WHEEL", f"Root-Is-Purelib: {str(pure).lower()}\n" +
                      "".join(f"Tag: py3-none-{p}\n" for p in platform.split(".")))
        for name in (lib, cli, "LICENSE", "THIRD_PARTY_NOTICES.md", "pcm.cdef"):
            payload = b"placeholder"
            if platform.startswith("macosx_") and name in (lib, cli):
                arch = payload_arch or ("arm64" if platform.endswith("_arm64") else "x86_64")
                payload = macho(arch,6 if name==lib else 2)
            out.writestr("jocforge/_vendor/"+name, payload)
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


    def test_mislabelled_macos_payload_and_universal2(self):
        for platform, payload_arch in (("macosx_11_0_arm64","x86_64"),
                                        ("macosx_11_0_universal2","arm64")):
            with self.subTest(platform=platform), tempfile.TemporaryDirectory() as tmp:
                for p, lib, cli in PLATFORMS:
                    if p=="macosx_11_0_arm64":
                        wheel(Path(tmp),platform,lib,cli,payload_arch=payload_arch)
                    else:
                        wheel(Path(tmp),p,lib,cli)
                with self.assertRaises(ValueError):
                    main(tmp,"v1.3.0")

    def test_payload_architecture_and_deployment_floor(self):
        def tag(lib, cli):
            return macos_wheel_tag(BytesIO(lib),BytesIO(cli))
        x = macho("x86_64",6,(10,12,0),legacy=True)
        arm = macho("arm64",2)
        self.assertEqual(tag(x,macho("x86_64",2)), "macosx_11_0_x86_64")
        self.assertEqual(tag(macho("arm64",6),arm), "macosx_11_0_arm64")
        for lib,cli in (
            (x,arm),
            (macho("arm64",6,(11,1,0)),arm),
            (macho("arm64",6,(11,0,1)),arm),
            (macho("arm64",6,target=2),arm),
            (macho("arm64",2),arm),
            (macho("arm64",6)[:-1],arm),
            (b"\xca\xfe\xba\xbe"+macho("arm64",6)[4:],arm),
        ):
            with self.subTest(lib=lib), self.assertRaises(ValueError):
                tag(lib,cli)

    def test_incomplete_set(self):
        with tempfile.TemporaryDirectory() as tmp:
            for platform,lib,cli in PLATFORMS[1:]:
                wheel(Path(tmp),platform,lib,cli)
            with self.assertRaises(ValueError):
                main(tmp, "v1.3.0")


if __name__ == "__main__":
    unittest.main()
