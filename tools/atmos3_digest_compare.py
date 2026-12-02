#!/usr/bin/env python3
"""Compare two successful ATMOS-3 CPU digest dumps, retaining every world."""

import argparse
import json
import re
from pathlib import Path

MINIMAL = "examples/worlds/minimal.world.json"
MARKER = "ATMOS3_DIGEST "
NEAR_PARTS = ("shapes", "near_outdoor", "scatter_and_trees", "building_lods", "lights")


def read_side(path):
    rows = {}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if MARKER not in line:
            continue
        world, payload = line.split(MARKER, 1)[1].split(maxsplit=1)
        if not re.fullmatch(r"examples/worlds/[\w.-]+\.world\.json", world) or world in rows:
            raise ValueError(f"{path}: invalid or duplicate world {world!r}")
        digest = json.loads(payload)
        for key in (*NEAR_PARTS, "near", "outdoor", "all", "ring"):
            value = digest[key]
            if key == "ring" and world == MINIMAL:
                if value is not None:
                    raise ValueError(f"{path}: minimal unexpectedly has a ring")
            elif not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{64}", value):
                raise ValueError(f"{path}: {world}: invalid {key} digest")
        rows[world] = digest
    if MINIMAL not in rows or len(rows) < 2:
        raise ValueError(f"{path}: missing minimal and/or far-ring worlds")
    minimal = rows[MINIMAL]
    if minimal["near"] != minimal["all"] or minimal["near_outdoor"] != minimal["outdoor"]:
        raise ValueError(f"{path}: minimal's near digest does not equal its whole digest")
    return rows


def compare(base, candidate):
    if base.keys() != candidate.keys():
        raise ValueError(
            f"world sets differ: base-only {sorted(base.keys() - candidate.keys())}; "
            f"C1-only {sorted(candidate.keys() - base.keys())}"
        )
    worlds = {}
    for name in sorted(base):
        a, b = base[name], candidate[name]
        changed = [key for key in NEAR_PARTS if a[key] != b[key]]
        if a["near"] != b["near"]:
            changed.append("near")
        ring_changed = a["ring"] != b["ring"]
        if not ring_changed and a["all"] != b["all"]:
            changed.append("minimal_whole" if name == MINIMAL else "all_without_ring_change")
        worlds[name] = {"base": a, "c1": b, "unexpected_changes": changed, "ring_changed": ring_changed}
    return {"status": "FAIL" if any(row["unexpected_changes"] for row in worlds.values()) else "PASS", "worlds": worlds}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base_log", type=Path)
    parser.add_argument("c1_log", type=Path)
    parser.add_argument("--base-exit", type=int, required=True)
    parser.add_argument("--c1-exit", type=int, required=True)
    args = parser.parse_args()
    try:
        if args.base_exit or args.c1_exit:
            raise ValueError(f"nonzero dump exit: base={args.base_exit}, C1={args.c1_exit}")
        result = compare(read_side(args.base_log), read_side(args.c1_log))
    except (OSError, KeyError, TypeError, ValueError) as err:
        result = {"status": "INVALID", "reason": str(err)}
    print(json.dumps(result, indent=2))
    return {"PASS": 0, "FAIL": 1, "INVALID": 2}[result["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
