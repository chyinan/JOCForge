"""Test the installed wheel away from the checkout, comparing to the native release CLI."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import venv

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel_dir", type=Path)
    parser.add_argument("native_dir", type=Path)
    parser.add_argument("--c-baseline", action="store_true")
    args = parser.parse_args()
    wheels = list(args.wheel_dir.resolve().glob("*.whl"))
    if len(wheels) != 1:
        parser.error("expected exactly one wheel")
    wheel = wheels[0]
    native = args.native_dir.resolve()
    suffix = ".exe" if os.name == "nt" else ""
    cli = native / f"jocforge{suffix}"
    name, version = subprocess.check_output([str(cli), "--version"], text=True).strip().split()
    if name != "jocforge":
        raise RuntimeError(f"unexpected CLI version banner: {name}")
    tag = os.environ.get("JOCFORGE_RELEASE_TAG", "")
    expected = version if tag else version + ".dev0"
    with tempfile.TemporaryDirectory() as tmp_str:
        tmp = Path(tmp_str)
        env = os.environ | {"JOCFORGE_CLI": str(cli)}
        venv.create(tmp / "venv", with_pip=True)
        py = tmp / "venv" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        subprocess.run([str(py), "-m", "pip", "install", str(wheel)], check=True, cwd=tmp)
        # Verify import and version from the actual installed artifact, including the bundled CLI.
        check = """import sys, subprocess, importlib.metadata
from pathlib import Path
import jocforge
assert importlib.metadata.version("jocforge") == sys.argv[1]
path = Path(jocforge.__file__).parent / "_vendor" / sys.argv[2]
assert subprocess.check_output([str(path),"--version"], text=True).strip() == "jocforge " + sys.argv[3]
"""
        subprocess.run([str(py), "-I", "-c", check, expected, cli.name, version], check=True, cwd=tmp)
        fixture_generator = tmp / f"make-adm{suffix}"
        fixture = tmp / "synthetic.adm.wav"
        subprocess.run(["rustc", "--edition=2024", str(ROOT/"scripts/generate-wasm-test-adm.rs"),
                        "-o", str(fixture_generator)], check=True, cwd=tmp)
        subprocess.run([str(fixture_generator), str(fixture)], check=True, cwd=tmp)
        env["JOCFORGE_ADM_FIXTURE"] = str(fixture)
        if args.c_baseline:
            c_host = tmp / "c-host"
            result = tmp / "c-baseline.ec3"
            subprocess.run(["cc", "-std=c17", "-Wall", "-Werror",
                            "-I"+str(ROOT/"crates/jocforge-capi/include"),
                            str(ROOT/"crates/jocforge-capi/examples/encode_speaker_tone.c"),
                            "-L"+str(native), "-Wl,-rpath,"+str(native), "-ljocforge_capi",
                            "-o", str(c_host)], check=True, cwd=tmp)
            subprocess.run([str(c_host), str(result)], check=True, cwd=tmp)
            env["JOCFORGE_C_FIXTURE"] = str(result)
        subprocess.run([str(py), "-I", str(ROOT/"python/tests/test_installed.py"), "-v"],
                       cwd=tmp, env=env, check=True)


if __name__ == "__main__":
    main()
