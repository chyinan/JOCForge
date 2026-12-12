"""Exercise the public checker against real Cargo manifests with empty Rust targets."""
# pattern: Imperative Shell

from pathlib import Path
from shutil import copyfile
import subprocess
import sys
from tempfile import TemporaryDirectory
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[1]


class WorkspaceChecks(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.script = self.root / "scripts/check-boundaries.py"
        self.script.parent.mkdir()
        copyfile(ROOT / "scripts/check-boundaries.py", self.script)
        for file in ("Cargo.toml", "Cargo.lock"):
            copyfile(ROOT / file, self.root / file)
        manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        for member in manifest["workspace"]["members"]:
            crate = self.root / member
            (crate / "src").mkdir(parents=True)
            (crate / "src/lib.rs").touch()
            copyfile(ROOT / member / "Cargo.toml", crate / "Cargo.toml")
            if (ROOT / member / "build.rs").exists():
                (crate / "build.rs").touch()

    def append(self, crate, text):
        with (self.root / f"crates/jocforge-{crate}/Cargo.toml").open("a", encoding="utf-8") as file:
            file.write("\n" + text + "\n")

    def gate(self, error=None):
        result = subprocess.run(
            [sys.executable, "-O", str(self.script)], capture_output=True, encoding="utf-8"
        )
        if error is None:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, result.stderr)

    def test_source_edits_and_dev_dependencies_need_no_inventory(self):
        self.append("validation", '[dev-dependencies]\njocforge-io = { path = "../jocforge-io" }')
        source = self.root / "crates/jocforge-domain/src/lib.rs"
        source.write_text("pub fn legacy_fallback() {}\n", encoding="utf-8")
        self.gate()

    def test_renamed_optional_target_dependency(self):
        self.append("application", """
[target.'cfg(windows)'.dependencies]
alias = { package = "jocforge-io", path = "../jocforge-io", optional = true }
""")
        self.gate("forbidden dependency: jocforge-application -> jocforge-io")

    def test_production_cannot_call_validation(self):
        self.append("io", '[dependencies.jocforge-validation]\npath = "../jocforge-validation"')
        self.gate("forbidden dependency: jocforge-io -> jocforge-validation")

    def test_unexpected_build_script(self):
        (self.root / "crates/jocforge-domain/build.rs").touch()
        self.gate("jocforge-domain: only the pipeline may own a build script")

    def test_local_build_dependency(self):
        self.append("pipeline", '[build-dependencies]\njocforge-io = { path = "../jocforge-io" }')
        self.gate("forbidden dependency: jocforge-pipeline -> jocforge-io (build")

    def test_feature_alias_leak(self):
        self.append("validation", '[features]\ndefault = ["extra"]\nextra = ["jocforge-domain/test-support"]')
        self.gate("extra must not enable test-support")

    def test_production_feature_leak(self):
        self.append("validation", """
[target.'cfg(unix)'.dependencies]
jocforge-domain = { path = "../jocforge-domain", features = ["test-support"] }
""")
        self.gate("test-support in production: jocforge-validation -> jocforge-domain")

    def test_native_host_cannot_pull_pipeline_on_wasm(self):
        self.append("capi", '[dependencies]\njocforge-pipeline = { path = "../jocforge-pipeline" }')
        self.gate("dependency must be native-only: jocforge-capi -> jocforge-pipeline")

    def test_member_without_policy(self):
        other = self.root / "crates/other"
        (other / "src").mkdir(parents=True)
        (other / "src/lib.rs").touch()
        (other / "Cargo.toml").write_text('[package]\nname = "other"\nversion = "1.0.0"\n', encoding="utf-8")
        self.append("validation", '[dependencies.other]\npath = "../other"')
        self.gate("workspace packages differ from policy")

    def test_manifest_without_workspace_lints(self):
        path = self.root / "crates/jocforge-validation/Cargo.toml"
        path.write_text('[package]\nname = "jocforge-validation"\nversion.workspace = true\n', encoding="utf-8")
        self.gate("jocforge-validation: must inherit workspace lints")


if __name__ == "__main__":
    unittest.main()
