"""Immutable screenshot history and explicit, hash-bound review of candidate baselines."""

import argparse
from contextlib import contextmanager
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import sys
import tempfile

from image_compare import difference
import runner

contract = runner.contract


def encoded(value):
    return (
        json.dumps(value, ensure_ascii=False, sort_keys=True, indent=2) + "\n"
    ).encode()


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def immutable(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        with path.open("xb") as stream:
            stream.write(data)
    except FileExistsError:
        if path.read_bytes() != data:
            raise ValueError("CONTENT_CONFLICT: immutable history differs")


def registry():
    return Path(
        os.environ.get("AGF_BASELINES_ROOT", Path.cwd() / "tests/runtime/baselines")
    ).resolve()


def read_index(root):
    path = root / "index.json"
    return json.loads(path.read_bytes()) if path.exists() else {}


def name(key, capture):
    return hashlib.sha256(encoded([key, capture])).hexdigest()


def checked(root, relative, expected):
    if Path(relative).is_absolute() or ".." in Path(relative).parts:
        raise ValueError("unsafe artifact path")
    p = (root / relative).resolve()
    if not p.is_relative_to(root.resolve()) or contract.digest(p) != expected:
        raise ValueError("artifact hash mismatch")
    return p


def propose(args):
    run = Path(args.run).resolve()
    out = Path(args.out).resolve()
    contract.ROOT = run
    report = contract.load(contract.safe_path("run.json"))
    contract.check_report(report, runner.bundle_baselines(run))
    if not report["engine_executed"]:
        raise ValueError("run contains no executed cases")
    suite = contract.load(contract.safe_path(report["suite_path"]))
    index = read_index(registry())
    items = []
    out.mkdir(parents=True, exist_ok=False)
    proof = (
        json.loads((run / "provenance.json").read_bytes())
        if (run / "provenance.json").is_file()
        else {}
    )
    for case, definition in zip(report["cases"], suite["cases"], strict=True):
        if case["case_id"] != definition["id"]:
            raise ValueError("case order mismatch")
        declared = {
            f"{case['case_id']}/{step['capture_id']}.png"
            for step in definition.get("steps", [])
            if step["op"] == "capture"
        }
        for a in case["artifacts"]:
            if a["path"] not in declared:
                continue
            image = checked(run, a["path"], a["sha256"])
            cap = image.stem
            ex = report["execution"]
            env = report["environment"]
            key = dict(
                case_id=case["case_id"],
                profile=ex["profile"],
                render_profile=ex["render_profile"],
                platform_class=proof.get(
                    "platform_class", env["os"] + "-" + str(env["backend"])
                ),
                viewport=ex["viewport"],
            )
            key_id = name(key, cap)
            sub = out / key_id
            sub.mkdir()
            current = sub / "candidate.png"
            current.write_bytes(image.read_bytes())
            previous = index.get(key_id)
            settings = {
                "color_space": "srgb8",
                "rmse_max": 0.01,
                "outlier_channel_delta": 8,
                "outlier_fraction_max": 0.005,
                "masks": [],
            }
            metrics = None
            if previous:
                metadata = json.loads(
                    checked(
                        registry(), previous["path"], previous["sha256"]
                    ).read_bytes()
                )
                settings = metadata["comparison"]
                old = checked(
                    registry(), metadata["image"]["path"], metadata["image"]["sha256"]
                )
                (sub / "previous.png").write_bytes(old.read_bytes())
                metrics = difference(old, current, sub / "difference.png", settings)
            items.append(
                {
                    "key": key,
                    "capture": cap,
                    "key_id": key_id,
                    "candidate": {
                        "path": current.relative_to(out).as_posix(),
                        "sha256": contract.digest(current),
                    },
                    "previous": previous,
                    "comparison": settings,
                    "difference": metrics,
                    "original_status": case["status"],
                    "original_reason": case["reason"],
                    "produced_by_execution_path": ex["execution_path"],
                    "source_hashes": {
                        "content": proof.get("fixture_content", {}).get(
                            definition["id"]
                        ),
                        "shader": proof.get("shader"),
                        "fixture": definition["fixture"]["sha256"],
                        "engine_commit": env["engine_commit"],
                    },
                }
            )
    if not items:
        raise ValueError("no captured PNGs in run")
    proposal = {
        "version": 1,
        "run_sha256": contract.digest(run / "run.json"),
        "reason": args.reason,
        "items": items,
    }
    (out / "proposal.json").write_bytes(encoded(proposal))
    return {
        "ok": True,
        "command": "test.baseline.propose",
        "items": len(items),
        "proposal_sha256": contract.digest(out / "proposal.json"),
        "artifacts": [str(out / "proposal.json")],
    }


@contextmanager
def locked(root):
    root.mkdir(parents=True, exist_ok=True)
    with (root / "review.lock").open("a+b") as f:
        if os.name == "nt":
            import msvcrt

            if f.seek(0, 2) == 0:
                f.write(b"0")
                f.flush()
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl

            fcntl.flock(f, fcntl.LOCK_EX)
        yield


def accept(args):
    p = Path(args.proposal).resolve()
    proposal = json.loads(p.read_bytes())
    root = registry()
    review_data = Path(args.review_record).read_bytes()
    review = json.loads(review_data)
    if review.get("decision") != "accept" or review.get(
        "proposal_sha256"
    ) != contract.digest(p):
        raise ValueError("REVIEW_HASH_MISMATCH")
    for key in ("reviewer", "role", "reason", "reviewed_at"):
        if not isinstance(review.get(key), str) or not review[key].strip():
            raise ValueError("incomplete review")
    if (
        datetime.fromisoformat(review["reviewed_at"].replace("Z", "+00:00")).utcoffset()
        is None
    ):
        raise ValueError("missing review timezone")
    selected = review.get("scope")
    if (
        not isinstance(selected, list)
        or not selected
        or len({s["key_id"] for s in selected}) != len(selected)
    ):
        raise ValueError("invalid review scope")
    items = {i["key_id"]: i for i in proposal["items"]}
    with locked(root):
        index = read_index(root)
        prepared = []
        review_hash = digest(review_data)
        for entry in selected:
            item = items[entry["key_id"]]
            kid = name(item["key"], item["capture"])
            if (
                kid != entry["key_id"]
                or entry.get("image_sha256") != item["candidate"]["sha256"]
            ):
                raise ValueError("image scope mismatch")
            if index.get(kid) != item["previous"]:
                raise ValueError("CONTENT_CONFLICT: prior baseline has changed")
            if not all(item["source_hashes"].values()):
                raise ValueError("incomplete source provenance")
            data = checked(
                p.parent, item["candidate"]["path"], entry["image_sha256"]
            ).read_bytes()
            img_rel = "images/" + entry["image_sha256"][7:] + ".png"
            rev_rel = "reviews/" + review_hash[7:] + ".json"
            meta = {
                "schema_version": "agf-test/0.1",
                "kind": "capture_baseline",
                "baseline_id": "BL-" + kid[:24],
                "key": item["key"],
                "approval_status": "approved",
                "review_record_path": rev_rel,
                "image": {"path": img_rel, "sha256": entry["image_sha256"]},
                "comparison": item["comparison"],
                "produced_by_execution_path": item["produced_by_execution_path"],
                "source_hashes": item["source_hashes"],
            }
            contract.shape(meta)
            prepared.append((kid, data, img_rel, meta))
        immutable(root / rev_rel, review_data)
        for kid, data, img_rel, meta in prepared:
            immutable(root / img_rel, data)
            content = encoded(meta)
            sha = digest(content)
            dest = "history/" + sha[7:] + ".json"
            immutable(root / dest, content)
            index[kid] = {"path": dest, "sha256": sha}
        with tempfile.NamedTemporaryFile(dir=root, delete=False) as f:
            temp = Path(f.name)
            f.write(encoded(index))
            f.flush()
            os.fsync(f.fileno())
        try:
            os.replace(temp, root / "index.json")
        finally:
            temp.unlink(missing_ok=True)
    return {
        "ok": True,
        "command": "test.baseline.accept",
        "accepted": len(prepared),
        "review_sha256": review_hash,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    subs = parser.add_subparsers(dest="op", required=True)
    make = subs.add_parser("propose")
    make.add_argument("--run", required=True)
    make.add_argument("--out", required=True)
    make.add_argument("--reason", default="")
    take = subs.add_parser("accept")
    take.add_argument("--proposal", required=True)
    take.add_argument("--review-record", required=True)
    for sub in (make, take):
        sub.add_argument("--json", action="store_true")
    args = parser.parse_args()
    try:
        print(
            json.dumps(
                (propose if args.op == "propose" else accept)(args), ensure_ascii=False
            )
        )
    except (ValueError, KeyError, OSError, contract.SpecError) as e:
        print(
            json.dumps(
                {
                    "ok": False,
                    "errors": [
                        {"code": "INVALID_BASELINE_EVIDENCE", "message": str(e)}
                    ],
                },
                ensure_ascii=False,
            )
        )
        sys.exit(6 if "CONFLICT" in str(e) else 2)
