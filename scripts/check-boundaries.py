"""Check public workspace boundaries without building or reading historical evidence."""
# pattern: Imperative Shell

import json
from pathlib import Path
import subprocess
import sys
import tomllib


ROOT = Path(__file__).resolve().parents[1]
# Allowed production edges, not a snapshot: removing an unused dependency is fine.
ALLOWED = {
    "jocforge-domain": set(),
    "jocforge-application": {"jocforge-domain"},
    "jocforge-io": {"jocforge-domain"},
    "jocforge-pipeline": {"jocforge-application", "jocforge-io"},
    "jocforge": {"jocforge-pipeline", "jocforge-application"},
    "jocforge-capi": {"jocforge-pipeline"},
    "jocforge-wasm": {"jocforge-pipeline"},
    "jocforge-validation": {"jocforge-domain"},
}
NATIVE_ONLY = {
    ("jocforge", "jocforge-application"),
    ("jocforge-capi", "jocforge-pipeline"),
}


def check(root):
    # Cargo resolves inherited and renamed declarations and exposes every target
    # condition, including dependencies inactive on the machine running the check.
    data = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline", "--locked"],
        cwd=root,
    )
    packages = json.loads(data)["packages"]
    members = {p["name"]: Path(p["manifest_path"]) for p in packages}
    if len(members) != len(packages):
        raise ValueError("workspace package names must be unique")
    if members.keys() != ALLOWED.keys():
        differing = sorted(members.keys() ^ ALLOWED.keys())
        raise ValueError(f"workspace packages differ from policy: {differing}")

    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
    if workspace.get("lints", {}).get("rust", {}).get("unsafe_code") != "deny":
        raise ValueError("workspace must deny unsafe_code")

    for package in packages:
        name = package["name"]
        manifest = tomllib.loads(members[name].read_text(encoding="utf-8"))
        if manifest.get("lints", {}).get("workspace") is not True:
            raise ValueError(f"{name}: must inherit workspace lints")
        if name != "jocforge-pipeline" and any("custom-build" in t["kind"] for t in package["targets"]):
            raise ValueError(f"{name}: only the pipeline may own a build script")

        for feature, enables in package["features"].items():
            if feature != "test-support" and any(f.split("/")[-1] == "test-support" for f in enables):
                raise ValueError(f"{name}: {feature} must not enable test-support")

        for dep in package["dependencies"]:
            if dep["kind"] == "dev":
                continue
            # 'name' is the package, not the alias used by Rust source.
            target = dep["name"]
            if target not in members and not dep.get("path"):
                continue  # Third-party versions and checksums belong to Cargo.
            edge = f"{name} -> {target} ({dep['kind'] or 'normal'}, {dep['target'] or 'all targets'})"
            if dep["kind"] == "build" or target not in ALLOWED[name]:
                raise ValueError(f"forbidden dependency: {edge}")
            if not dep.get("path") or Path(dep["path"]) != members[target].parent:
                raise ValueError(f"must use the workspace package: {edge}")
            if (name, target) in NATIVE_ONLY and dep["target"] != 'cfg(not(target_arch = "wasm32"))':
                raise ValueError(f"dependency must be native-only: {edge}")
            if "test-support" in dep["features"]:
                raise ValueError(f"test-support in production: {edge}")

    return len(packages)


if __name__ == "__main__":
    try:
        count = check(ROOT)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"boundary check failed: {error}")
    print(f"workspace boundaries passed ({count} packages)")
