"""Check CLI ownership, deadline cleanup and isolated project resolution on POSIX."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]


def wait(predicate, seconds=8):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(0.03)
    raise TimeoutError("cancellation barrier did not complete")


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def main(engine, out):
    if os.name != "posix":
        raise RuntimeError("this process-control self-test requires POSIX")
    out.mkdir(exist_ok=False, parents=True)
    with tempfile.TemporaryDirectory() as t:
        project = Path(t) / "project"
        project.mkdir()
        suite_file = ROOT / "tests/runtime/suites/01-cpu-replay.json"
        suite = json.loads(suite_file.read_text())
        fixture = suite["cases"][0]["fixture"]["path"]
        sources = [
            v["path"] for v in json.loads((ROOT / fixture).read_text())["sources"]
        ]
        for name in [fixture, *sources]:
            dest = project / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, dest)
        local_suite = project / "suite.json"
        local_suite.write_text(json.dumps(suite))
        # Only this synthetic provider stalls. The CLI and its actual Python
        # case runner own and clean it using the same pipes as a real provider.
        fake = Path(t) / "provider"
        fake.write_text(
            f"#!{sys.executable}\n"
            + """import json,os,sys,time
from pathlib import Path
Path(os.environ['AGF_OWNER_TEST_PID']).write_text(str(os.getpid()))
print(json.dumps({'available_capabilities':['cpu_core'],'backend':None,'gpu':None,'driver':None,'driver_unavailable_reason':None}),flush=True)
for line in sys.stdin:
    Path(os.environ['AGF_OWNER_TEST_STARTED']).touch()
    time.sleep(120)
"""
        )
        fake.chmod(0o700)
        shim = Path(t) / "python-shim"
        shim.write_text(
            f"#!{sys.executable}\n"
            + """import os,sys
args=sys.argv[1:]
args[args.index('--engine')+1]=os.environ['AGF_OWNER_TEST_PROVIDER']
os.execv(sys.executable,[sys.executable,*args])
"""
        )
        shim.chmod(0o700)

        def execute(case, abort):
            pidfile = Path(t) / (case + ".pid")
            started = Path(t) / (case + ".ready")
            env = dict(
                os.environ,
                AGF_TEST_PYTHON=str(shim),
                AGF_OWNER_TEST_PROVIDER=str(fake),
                AGF_OWNER_TEST_PID=str(pidfile),
                AGF_OWNER_TEST_STARTED=str(started),
            )
            result_dir = out / case
            process = subprocess.Popen(
                [
                    str(engine),
                    "test",
                    "run",
                    "--suite",
                    str(local_suite),
                    "--out",
                    str(result_dir),
                    "--json",
                ],
                cwd=project,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
            try:
                wait(started.exists)
                child = int(pidfile.read_text())
                if abort:
                    process.terminate()
                stdout, stderr = process.communicate(timeout=20)
                wait(lambda: (result_dir / "run.json").is_file())
                wait(lambda: not alive(child))
                data = json.loads((result_dir / "run.json").read_bytes())
                assert data["status"] == ("blocked" if abort else "failed"), data
                assert ("CANCELLED" if abort else "deadline") in data["cases"][0][
                    "reason"
                ]
                if not abort:
                    tool = json.loads(stdout)
                    assert (
                        process.returncode == 7
                        and not tool["ok"]
                        and tool["schema_version"] == "agf-tool/0.1"
                    ), stderr
                return {
                    "status": data["status"],
                    "reason": data["cases"][0]["reason"],
                    "provider_exited": True,
                }
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
                if pidfile.exists() and alive(int(pidfile.read_text())):
                    os.kill(int(pidfile.read_text()), 9)

        checks = {
            "owner_exits": execute("owner-closed", True),
            "deadline": execute("deadline", False),
        }
        # Absolute suite paths are allowed only inside the explicitly selected CWD.
        refused = subprocess.run(
            [
                str(engine),
                "test",
                "run",
                "--suite",
                str(suite_file),
                "--out",
                str(out / "outside"),
                "--json",
            ],
            cwd=project,
            env=dict(os.environ, AGF_TEST_PYTHON=sys.executable),
            capture_output=True,
        )
        assert refused.returncode == 2 and not (out / "outside").exists()
        checks["outside_suite_rejected"] = True
        (out / "checks.json").write_text(json.dumps(checks, indent=2))
        print(json.dumps(checks))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("engine", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    main(args.engine.resolve(), args.out.resolve())
