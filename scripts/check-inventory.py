"""Optional check of public file records in the historical implementation map."""
# pattern: Imperative Shell

import hashlib
import json
from pathlib import Path
import sys


ROOT = Path(__file__).resolve().parents[1]


class BoundaryError(ValueError):
    pass


def check_inventory_file(root, record):
    relative = record.get("path") or record["file"]
    path = root / relative
    if not path.resolve().is_relative_to(root.resolve()) or not path.is_file():
        raise BoundaryError(f"missing inventory file: {relative}")
    # Sources and manifests evolve. Text fixtures have format-specific checks
    # and may differ in checkout line endings. Never rewrite their recorded bytes.
    fixture = "/tests/fixtures/" in relative
    if not fixture and (path.suffix in {".rs", ".py"} or path.name == "Cargo.toml"):
        return False
    if fixture and path.suffix in {".json", ".jsonl", ".md", ".xml", ".txt"}:
        return False
    data = path.read_bytes()
    if len(data) != record.get("bytes") or hashlib.sha256(data).hexdigest() != record.get("sha256"):
        raise BoundaryError(f"inventory asset identity: {relative}")
    return True


def records(value):
    # The map nests file inventories under multiple stages and evidence types.
    if isinstance(value, dict):
        name = value.get("path") or value.get("file")
        if isinstance(name, str) and name.startswith(("crates/", "scripts/")):
            yield value
        for item in value.values():
            yield from records(item)
    elif isinstance(value, list):
        for item in value:
            yield from records(item)


if __name__ == "__main__":
    try:
        path = ROOT / "docs/implementation/IMPLEMENTATION-MAP.json"
        entries = list(records(json.loads(path.read_text(encoding="utf-8"))))
        if not entries:
            raise BoundaryError("no public file records found")
        exact = sum(check_inventory_file(ROOT, entry) for entry in entries)
    except (OSError, ValueError) as error:
        sys.exit(f"inventory check failed: {error}")
    print(f"inventory: {len(entries)} records, {exact} exact asset checks, {len(entries) - exact} presence only")
