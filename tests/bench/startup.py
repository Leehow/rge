"""Measure a cold project cook and first presented frame using the release executables."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import time


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def measure(cli, player, source, out):
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="agf-cold-project-") as temp:
        root = Path(temp) / "project"
        shutil.copytree(source.parent, root, ignore=shutil.ignore_patterns(".agf"))
        project = root / source.name
        start = time.monotonic()
        cook = subprocess.run(
            [cli, "asset", "cook", "--project", project, "--json"],
            capture_output=True,
            timeout=60,
            check=True,
        )
        cook_ms = (time.monotonic() - start) * 1000
        result = json.loads(cook.stdout)
        (out / "cook.json").write_bytes(cook.stdout)
        if not result["ok"] or not result["built"] or result["cache_hits"]:
            raise RuntimeError("first cook did not rebuild all project assets")

        command = [
            player,
            "--3d",
            "--project",
            project,
            "--snapshot",
            root / "initial-view.json",
            "--window-probe",
            out / "first.png",
        ]
        launch = time.monotonic()
        record = None
        with subprocess.Popen(
            command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
        ) as proc:
            timeout = threading.Timer(60, proc.kill)
            timeout.start()
            try:
                with (out / "window.log").open("wb") as log:
                    for line in proc.stdout:
                        observed = time.monotonic()
                        log.write(line)
                        if line.startswith(b"AGF_FIRST_READY_PRESENT "):
                            record = json.loads(line.split(b" ", 1)[1])
                            record["process_launch_to_present_notice_ms"] = (
                                observed - launch
                            ) * 1000
                if proc.wait() or record is None or not (out / "first.png").is_file():
                    raise RuntimeError("missing successful first-frame evidence")
            finally:
                timeout.cancel()
                if proc.poll() is None:
                    proc.kill()
                proc.wait()
        record.update(
            first_cook_process_ms=cook_ms,
            assets_built=result["built"],
            content_hash=result["content_hash"],
            cli_sha256=sha(cli),
            player_sha256=sha(player),
            endpoint="Parent observed the ready frame notice after queue.present; GPU completion and PNG follow.",
            cache="Fresh process, device, and project cook directory. OS file and driver caches are retained.",
        )
        (out / "startup.json").write_text(
            json.dumps(record, indent=2, ensure_ascii=False), encoding="utf8"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("cli", "player", "project", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    measure(
        args.cli.resolve(),
        args.player.resolve(),
        args.project.resolve(),
        args.out.resolve(),
    )
