"""Run the renderer's GPU assertions on one USB-connected arm64 Android device."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from build_android_test import ABI, rust_environment


def run(serial, out):
    out.mkdir(parents=True, exist_ok=False)
    adb = ["adb", "-s", serial]

    def call(*args):
        return subprocess.run([*adb, *map(str, args)], check=True, capture_output=True)

    if "arm64-v8a" not in call(
        "shell", "getprop", "ro.product.cpu.abilist"
    ).stdout.decode().strip().split(","):
        raise ValueError("device lacks arm64-v8a support")
    with (out / "build.log").open("w") as log:
        build = subprocess.run(
            [
                "cargo",
                "test",
                "--locked",
                "--offline",
                "--release",
                "-j2",
                "-p",
                "agf-render",
                "--features",
                "gpu-tests",
                "--target",
                ABI,
                "--test",
                "scene",
                "--no-run",
                "--message-format=json-render-diagnostics",
            ],
            cwd=ROOT,
            env=rust_environment(),
            stdout=subprocess.PIPE,
            text=True,
            stderr=log,
            check=True,
        )
    artifacts = [json.loads(line) for line in build.stdout.splitlines()]
    (exe,) = [
        Path(a["executable"])
        for a in artifacts
        if a.get("executable") and a["target"]["name"] == "scene"
    ]
    digest = hashlib.sha256(exe.read_bytes()).hexdigest()
    stage = (
        call("shell", "mktemp", "-d", "/data/local/tmp/agf-render.XXXXXX")
        .stdout.decode()
        .strip()
    )
    if not re.fullmatch(r"/data/local/tmp/agf-render\.[A-Za-z0-9]+", stage):
        raise RuntimeError("unexpected Android staging path")
    runner = stage + "/scene"
    sampler = stage + "/samples.png"
    try:
        call("push", exe, runner)
        if call("shell", "sha256sum", runner).stdout.decode().split()[0] != digest:
            raise RuntimeError("test executable digest mismatch")
        call("shell", "chmod", "700", runner)
        with (out / "gpu-tests.log").open("wb") as log:
            result = subprocess.run(
                [
                    *adb,
                    "shell",
                    "env",
                    "AGF_SAMPLER_ORACLE_CAPTURE=" + sampler,
                    runner,
                    "--test-threads=1",
                    "--nocapture",
                ],
                stdout=log,
                stderr=subprocess.STDOUT,
                timeout=180,
            )
        if subprocess.run([*adb, "shell", "test", "-f", sampler]).returncode == 0:
            call("pull", sampler, out / "samples.png")
        lines = (out / "gpu-tests.log").read_text(errors="replace").splitlines()
        report = {
            "model": call("shell", "getprop", "ro.product.model")
            .stdout.decode()
            .strip(),
            "sdk": call("shell", "getprop", "ro.build.version.sdk")
            .stdout.decode()
            .strip(),
            "target": ABI,
            "executable_sha256": digest,
            "exit": result.returncode,
            "results": [
                line for line in lines if line.startswith("test ") and " ... " in line
            ],
            "tests_passed": sum(
                line.startswith("test ") and line.endswith(" ... ok") for line in lines
            ),
            "summary": next(
                (line for line in lines if line.startswith("test result:")), None
            ),
        }
        (out / "report.json").write_text(json.dumps(report, indent=2))
        print(json.dumps(report))
        return result.returncode
    finally:
        call("shell", "rm", "-f", runner, sampler)
        call("shell", "rmdir", stage)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--serial", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    sys.exit(run(args.serial, args.out.resolve()))
