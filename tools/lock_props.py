"""Re-lock assets/props/manifest.json: recompute the SHA-256 of every prop source file.

Run after editing a recipe under assets/props/recipes/ (review the diff). Stdlib only.
Run: python3 -I tools/lock_props.py
"""

import hashlib
import json
from pathlib import Path

PROPS = Path(__file__).resolve().parent.parent / "assets" / "props"


def main():
    path = PROPS / "manifest.json"
    manifest = json.loads(path.read_text())
    for pid, entry in manifest["props"].items():
        src = entry["source"]
        if "model" in src:
            continue  # scanned models are hash-locked per file in assets/models/manifest.json
        rel = src.get("recipe") or src.get("glb")
        digest = hashlib.sha256((PROPS / rel).read_bytes()).hexdigest()
        if src.get("sha256") != digest:
            print(f"{pid}: {rel} -> {digest}")
        src["sha256"] = digest
    path.write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
