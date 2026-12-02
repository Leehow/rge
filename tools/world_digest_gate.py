#!/usr/bin/env python3
"""Compare all example worlds using the two revisions' world_build_determinism executables."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


RIVER_NO_STONES = "examples/worlds/rivervale-river-no-stones.world.json"
RIVER_WITH_STONES = "examples/worlds/rivervale-river.world.json"
RIVER_CASES = {RIVER_NO_STONES, RIVER_WITH_STONES}
DIGEST_KEYS = ("all", "shapes", "outdoor", "scatter_and_trees", "building_lods", "lights")


def world_paths(root):
    return {
        path.relative_to(root).as_posix(): path
        for path in (root / "examples" / "worlds").rglob("*.world.json")
        if path.is_file()
    }


def read_digest(root, exe, world, *, river_evidence=None):
    env = os.environ.copy()
    env.pop("AGF_DIGEST_DUMP", None)
    env["AGF_WORLD_DETERMINISM_CHILD"] = str(world)
    result = subprocess.run(
        [str(exe), "--exact", "determinism_child", "--nocapture", "--test-threads", "1"],
        cwd=root,
        env=env,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
    )
    if result.returncode:
        raise ValueError(f"test exited {result.returncode}:\n{result.stdout}{result.stderr}")
    digests = [
        line.partition("DIGEST ")[2]
        for line in result.stdout.splitlines()
        if line.startswith(("DIGEST ", "test determinism_child ... DIGEST "))
    ]
    if len(digests) != 1:
        raise ValueError(f"expected one DIGEST record, got {len(digests)}:\n{result.stdout}{result.stderr}")
    digest = json.loads(digests[0])
    if not isinstance(digest, dict) or any(
        not isinstance(digest.get(key), str) or not re.fullmatch(r"[0-9a-f]{64}", digest[key])
        for key in DIGEST_KEYS
    ):
        raise ValueError(f"invalid world_digest: {digest!r}")
    if river_evidence is not None:
        lines = [line.partition("RIVER ")[2] for line in result.stdout.splitlines()
                 if line.startswith(("RIVER ", "test determinism_child ... RIVER "))]
        if len(lines) != 1:
            raise ValueError(f"expected one RIVER record, got {len(lines)}")
        evidence = json.loads(lines[0])
        fields = ("triangles", "wet_texels", "placements", "instances")
        if not isinstance(evidence, dict) or any(
            type(evidence.get(key)) is not int or evidence[key] < 0 for key in fields
        ):
            raise ValueError(f"invalid river evidence: {evidence!r}")
        river_evidence.update(evidence)
    return digest


def different(a, b):
    return [key for key in DIGEST_KEYS if a[key] != b[key]]


def candidate_river_row(root, exe, path, *, stones):
    """New worlds have no historical digest; compare two independent candidate processes."""
    evidence = [{}, {}]
    a, b = [read_digest(root, exe, path, river_evidence=receipt) for receipt in evidence]
    if evidence[0] != evidence[1]:
        raise ValueError(f"non-deterministic river counts: {evidence!r}")
    positive = evidence[0]
    if not positive["triangles"] or not positive["wet_texels"]:
        raise ValueError(f"missing river geometry or wetness: {positive!r}")
    if stones and (not positive["placements"] or not positive["instances"]):
        raise ValueError(f"missing river stone placements or installed meshes: {positive!r}")
    if not stones and (positive["placements"] or positive["instances"]):
        raise ValueError(f"unexpected stones in the no-stones control: {positive!r}")
    return {"mode": "new_world_determinism", "candidate": a, "candidate_repeat": b,
            "river": positive, "different": different(a, b)}


def river_off_row(revisions, paths):
    """Strip the declaration at its inheritance source and feed both binaries the same file."""
    source = paths[RIVER_NO_STONES]
    no_stones = json.loads(source.read_text(encoding="utf-8"))
    with_stones = json.loads(paths[RIVER_WITH_STONES].read_text(encoding="utf-8"))
    # The stone child must contribute no non-river content to the shared OFF control.
    if (with_stones.get("extends") != source.name
            or set(with_stones) != {"schema", "extends", "terrain"}
            or set(with_stones["terrain"]) != {"river"}):
        raise ValueError("river stone child's non-river inputs no longer match the OFF control")
    del no_stones["terrain"]["river"]
    ancestor = source.parent / no_stones["extends"]
    for _ in range(7):
        parent = json.loads(ancestor.read_text(encoding="utf-8"))
        if "river" in parent.get("terrain", {}):
            raise ValueError(f"river still supplied by an ancestor: {ancestor.name}")
        if "extends" not in parent:
            break
        ancestor = ancestor.parent / parent["extends"]
    else:
        raise ValueError("OFF world inheritance exceeded the world loader's depth")
    # Windows children must be able to open this file after the writer has closed it.
    with tempfile.NamedTemporaryFile(dir=source.parent, suffix=".json", delete=False) as handle:
        off = Path(handle.name)
    try:
        off.write_text(json.dumps(no_stones), encoding="utf-8")
        row = {side: read_digest(root, exe, off) for side, (root, exe) in revisions.items()}
        row["mode"] = "same_input_river_off"
        row["different"] = different(row["base"], row["candidate"])
        return row
    finally:
        off.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base_root", type=Path)
    parser.add_argument("base_exe", type=Path)
    parser.add_argument("candidate_root", type=Path)
    parser.add_argument("candidate_exe", type=Path)
    parser.add_argument("--river-slice-b", action="store_true",
                        help="require new river ON positive controls and the paired OFF input")
    args = parser.parse_args()

    revisions = {
        "base": (args.base_root.resolve(), args.base_exe.resolve()),
        "candidate": (args.candidate_root.resolve(), args.candidate_exe.resolve()),
    }
    inventory = {}
    for side, (root, exe) in revisions.items():
        inventory[side] = world_paths(root)
        if not inventory[side] or not exe.is_file():
            parser.error(f"{side}: expected example worlds in {root} and a test executable at {exe}")

    rows = {}
    for world in sorted(inventory["base"].keys() | inventory["candidate"].keys()):
        print(world, file=sys.stderr, flush=True)
        row = rows[world] = {}
        if args.river_slice_b and world in RIVER_CASES and world not in inventory["base"]:
            try:
                rows[world] = candidate_river_row(*revisions["candidate"],
                                                inventory["candidate"][world],
                                                stones=world == RIVER_WITH_STONES)
            except (OSError, ValueError, KeyError) as error:
                row["errors"] = {"candidate": str(error)}
            continue
        errors = {}
        for side, (root, exe) in revisions.items():
            path = inventory[side].get(world)
            if path is None:
                errors[side] = "world missing from checkout"
                continue
            try:
                row[side] = read_digest(root, exe, path)
            except (OSError, ValueError) as error:
                errors[side] = str(error)
        if errors:
            row["errors"] = errors
        else:
            row["different"] = different(row["base"], row["candidate"])

    if args.river_slice_b:
        for world in RIVER_CASES:
            if world in inventory["base"] or world not in inventory["candidate"]:
                rows.setdefault(world, {})["errors"] = {"inventory": "expected candidate-only river world"}
        try:
            rows["rivervale-river:off"] = river_off_row(revisions, inventory["candidate"])
        except (OSError, ValueError, KeyError, TypeError) as error:
            rows["rivervale-river:off"] = {"errors": {"off": str(error)}}

    passed = all(not (row.get("errors") or row.get("different")) for row in rows.values())
    print(json.dumps({"passed": passed, "worlds": rows}, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
