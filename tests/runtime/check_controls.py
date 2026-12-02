"""Confirm that a wrong pixel fails and a planned fixture cannot pass."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(__file__).resolve().parents[2]
engine, evidence = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
with tempfile.TemporaryDirectory(prefix="agf-control-", dir=root) as tmp:
    suite = json.loads(
        (root / "tests/runtime/suites/06-color-readback.json").read_text()
    )
    for step in suite["cases"][0]["steps"]:
        a = step.get("assertion", {})
        if a.get("kind") == "pixel_rgba8":
            a["expected"] = [0, 0, 0, 255]
    wrong = Path(tmp) / "wrong-gray.json"
    wrong.write_text(json.dumps(suite))
    for src, folder, code, statuses in [
        (wrong.relative_to(root), "wrong-gray", 7, ["failed", "passed"]),
        ("examples/tests/valid/01-cpu-replay.json", "planned", 3, ["blocked"]),
    ]:
        out = evidence / folder
        result = subprocess.run(
            [
                str(engine),
                "test",
                "run",
                "--suite",
                str(src),
                "--out",
                str(out),
                "--json",
            ],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if result.returncode != code:
            raise RuntimeError(
                f"Expected exit {code}, received {result.returncode}: {result.stderr}"
            )
        report = json.loads((out / "run.json").read_text())
        assert [case["status"] for case in report["cases"]] == statuses
        print(src, result.returncode, statuses)
