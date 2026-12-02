"""Exercise image_diff and failure replay in a disposable, machine-test-only registry."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
from datetime import datetime, timezone

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]


def sha(path):
    return "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()


def main(engine, run, evidence):
    evidence.mkdir(exist_ok=False, parents=True)
    with tempfile.TemporaryDirectory(dir=ROOT, prefix="agf-visual-test-") as temp:
        tmp = Path(temp)
        env = dict(os.environ, AGF_BASELINES_ROOT=str(tmp / "test-registry"))

        def cli(code, *args):
            result = subprocess.run(
                [str(engine), "test", *map(str, args), "--json"],
                cwd=ROOT,
                env=env,
                capture_output=True,
                text=True,
            )
            assert result.returncode == code, (
                result.returncode,
                result.stdout,
                result.stderr,
            )
            return json.loads(result.stdout)

        proposal = evidence / "candidates"
        cli(
            0,
            "baseline",
            "propose",
            "--run",
            run,
            "--reason",
            "Automated comparison oracle controls only",
            "--out",
            proposal,
        )
        path = proposal / "proposal.json"
        data = json.loads(path.read_bytes())
        suite = json.loads(
            (ROOT / "tests/runtime/suites/06-color-readback.json").read_bytes()
        )
        for item in data["items"]:
            cid = item["key"]["case_id"]
            if cid == "TC-ALPHA-257":
                # Deliberate image mismatch, bound to the test-only review hash.
                image = proposal / item["candidate"]["path"]
                Image.new("RGBA", (257, 257), (0, 0, 0, 0)).save(image)
                item["candidate"]["sha256"] = sha(image)
            case = next(c for c in suite["cases"] if c["id"] == cid)
            case["steps"].append(
                {
                    "op": "assert",
                    "assertion": {
                        "kind": "image_diff",
                        "capture": item["capture"],
                        "baseline_id": "BL-" + item["key_id"][:24],
                    },
                }
            )
        path.write_text(json.dumps(data))
        review = evidence / "synthetic-review.json"
        review.write_text(
            json.dumps(
                {
                    "decision": "accept",
                    "proposal_sha256": sha(path),
                    "reviewer": "automated-test",
                    "role": "isolated fixture",
                    "reason": "Synthetic control values, including one deliberately incorrect image. No product baseline approval.",
                    "reviewed_at": datetime.now(timezone.utc).isoformat(),
                    "scope": [
                        {
                            "key_id": i["key_id"],
                            "image_sha256": i["candidate"]["sha256"],
                        }
                        for i in data["items"]
                    ],
                }
            )
        )
        cli(0, "baseline", "accept", "--proposal", path, "--review-record", review)
        file = tmp / "visual.json"
        file.write_text(json.dumps(suite))
        archive = evidence / "run"
        report = cli(7, "run", "--suite", file.relative_to(ROOT), "--out", archive)
        assert [c["status"] for c in report["cases"]] == ["passed", "failed"]
        env["AGF_BASELINES_ROOT"] = str(tmp / "unavailable-registry")
        report = cli(7, "replay", "--bundle", archive, "--out", evidence / "replay")
        assert report["reproduced_failure"]
        # No authority exists to approve a frozen, planned design reference.
        door = json.loads((ROOT / "tests/runtime/suites/02-door-2d.json").read_bytes())
        door["cases"][0]["steps"].append(
            {
                "op": "assert",
                "assertion": {
                    "kind": "image_diff",
                    "baseline_id": "BL-DOOR-2D-REF-METAL",
                    "capture": "door-open",
                },
            }
        )
        file.write_text(json.dumps(door))
        report = cli(
            3, "run", "--suite", file.relative_to(ROOT), "--out", evidence / "planned"
        )
        assert report["cases"][0]["status"] == "blocked"
        print(
            "Matching image passed, wrong RGBA image failed, failure replayed without registry, planned baseline blocked."
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    for arg in ("engine", "run", "evidence"):
        p.add_argument(arg, type=Path)
    a = p.parse_args()
    main(a.engine.resolve(), a.run.resolve(), a.evidence.resolve())
