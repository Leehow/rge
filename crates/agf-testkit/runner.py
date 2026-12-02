"""Execute validated suite steps against native providers and bind artifacts to this run."""

import argparse
import hashlib
import contextlib
import io
import os
import math
import shutil
import json
from pathlib import Path
import platform
import queue
import signal
import threading
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import validate_test_specs as contract
from PIL import Image
from image_compare import difference

CPU_PROVIDERS = {"trace_happy_path", "atomic_bad_patch", "reconnect_duplicate"}
GPU_PROVIDERS = {
    "linear_gray_patch",
    "alpha_overlap_patch",
    "door_mock",
    "overlap_pick",
    "occlusion_pick",
    "asset_reload_invalid",
    "shader_bad_binding",
}
PROVIDERS = CPU_PROVIDERS | GPU_PROVIDERS


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")


def record(stream, data):
    stream.write(json.dumps(data, ensure_ascii=False) + "\n")
    stream.flush()


def reference(root, name):
    return {"path": Path(name).as_posix(), "sha256": contract.digest(root / name)}


def mirror(out, name):
    src = contract.safe_path(name)
    dest = out / name
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(src.read_bytes())


def collect_responses(stream, replies):
    for line in stream:
        replies.put(line)
    replies.put(None)


cancelled = threading.Event()


class RunCancelled(Exception):
    pass


def check_cancel():
    if cancelled.is_set():
        raise RunCancelled("CANCELLED: run owner exited or requested cancellation")


def watch_owner():
    # The Rust CLI holds the writer until this process finishes.
    # This also covers a desktop force-close that delivers no Python signal.
    while os.read(sys.stdin.fileno(), 4096):
        pass
    cancelled.set()


def response(replies, timeout):
    end = time.monotonic() + timeout
    while True:
        check_cancel()
        remaining = end - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("Provider deadline exceeded")
        try:
            line = replies.get(timeout=min(remaining, 0.1))
        except queue.Empty:
            continue
        if line is None:
            raise RuntimeError("Native provider exited. See provider stderr.")
        return json.loads(line)


class BaselineUnavailable(Exception):
    pass


def bundle_baselines(bundle):
    path = bundle / "baseline-catalog.json"
    return contract.load(path) if path.is_file() else None


def pinned_baselines(suite, out):
    requested = {
        step["assertion"]["baseline_id"]
        for case in suite["cases"]
        for step in case.get("steps", [])
        if step["op"] == "assert" and step["assertion"]["kind"] == "image_diff"
    }
    if not requested:
        return []
    existing = bundle_baselines(contract.ROOT)
    if existing is not None:
        sources = [(contract.ROOT, b) for b in existing]
    else:
        sources = [
            (contract.ROOT, contract.load(p))
            for p in (contract.ROOT / "examples/tests/baselines").glob("*.json")
        ]
        registry = Path(
            os.environ.get("AGF_BASELINES_ROOT", contract.ROOT / "tests/runtime/baselines")
        ).resolve()
        index = registry / "index.json"
        for ref in contract.load(index).values() if index.exists() else []:
            path = (registry / ref["path"]).resolve()
            if (
                not path.is_relative_to(registry)
                or contract.digest(path) != ref["sha256"]
            ):
                raise ValueError("invalid baseline index entry")
            sources.append((registry, contract.load(path)))
    entries = {}
    for owner, meta in sources:
        bid = meta["baseline_id"]
        if bid not in requested:
            continue
        if bid in entries:
            raise ValueError("duplicate baseline " + bid)
        contract.shape(meta)
        if meta["approval_status"] == "approved":
            for label, rel in [
                ("image", meta["image"]["path"]),
                ("review", meta["review_record_path"]),
            ]:
                src = (owner / rel).resolve()
                if not src.is_relative_to(owner) or not src.is_file():
                    raise ValueError("baseline artifact unavailable")
                sha = contract.digest(src)
                if label == "image" and sha != meta["image"]["sha256"]:
                    raise ValueError("baseline image hash mismatch")
                if label == "review" and src.stem != sha[7:]:
                    raise ValueError("review record hash mismatch")
                target = out / rel
                if (
                    Path(rel).is_absolute()
                    or ".." in Path(rel).parts
                    or not target.resolve().is_relative_to(out)
                ):
                    raise ValueError("invalid baseline artifact name")
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(src, target)
        entries[bid] = meta
    return list(entries.values())


def equal(actual, expected):
    if isinstance(expected, list):
        return (
            isinstance(actual, list)
            and len(actual) == len(expected)
            and all(equal(a, b) for a, b in zip(actual, expected))
        )
    if type(expected) in (int, float):
        return type(actual) in (int, float) and actual == expected
    return type(actual) is type(expected) and actual == expected


def compare(assertion, observed, captures):
    kind = assertion["kind"]
    if kind in ("approx", "eq", "contains"):
        actual = observed
        for key in assertion["pointer"][1:].split("/"):
            actual = actual[key.replace("~1", "/").replace("~0", "~")]
        expected = assertion["expected"]
        if kind == "eq":
            good = equal(actual, expected)
        elif kind == "contains":
            good = isinstance(actual, list) and any(equal(v, expected) for v in actual)
        else:
            good = (
                type(actual) in (int, float)
                and math.isfinite(actual)
                and abs(actual - expected)
                <= assertion["abs_tolerance"]
                + assertion["rel_tolerance"] * abs(expected)
            )
    elif assertion["kind"] == "pixel_rgba8":
        with Image.open(captures[assertion["capture"]]) as image:
            actual = list(image.getpixel((assertion["x"], assertion["y"])))
        good = all(
            abs(a - b) <= assertion["channel_tolerance"]
            for a, b in zip(actual, assertion["expected"], strict=True)
        )
    else:
        raise ValueError(f'Unsupported assertion {assertion["kind"]}')
    if not good:
        raise AssertionError(f"{assertion} observed {actual}")
    return actual


def execute(args):
    suite = contract.load(contract.safe_path(args.suite))
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=False)
    baselines = pinned_baselines(suite, out)
    contract.check_suite(suite, baselines)
    if baselines:
        save(out / "baseline-catalog.json", baselines)
    mirror(out, args.suite)
    execution = suite["execution"]
    # Without a Git checkout, identify the exact running build by its binary digest.
    binary = Path(args.engine).resolve()
    env = {
        "os": platform.platform(),
        "engine_commit": "binary-" + contract.digest(binary),
        "available_capabilities": ["cpu_core"],
        "gpu": None,
        "backend": None,
        "driver": None,
        "driver_unavailable_reason": None,
    }
    proof = {"fixture_content": {}}
    cases = []
    attempted = False
    exitcode = 0
    with (out / "steps.jsonl").open("w") as steps, (out / "diagnostics.jsonl").open(
        "w"
    ) as diagnostics:
        for case in suite["cases"]:
            result = {
                "case_id": case["id"],
                "required": case["required"],
                "status": "blocked",
                "reason": None,
                "assertions_run": 0,
                "artifacts": [],
                "review_record": None,
            }
            cases.append(result)
            fixpath = case["fixture"]["path"]
            fixture = contract.load(contract.safe_path(fixpath))
            mirror(out, fixpath)
            for source in fixture["sources"]:
                mirror(out, source["path"])
            if cancelled.is_set():
                result["reason"] = (
                    "CANCELLED: run owner exited or requested cancellation"
                )
                exitcode = max(exitcode, 8)
                continue
            provider = fixture["provider"]
            supported = (
                (provider in CPU_PROVIDERS and execution["mode"] == "cpu_replay")
                or (provider in GPU_PROVIDERS and execution["mode"] == "offscreen_gpu")
                or (provider == "door_mock" and execution["mode"] == "window")
            )
            if (
                provider not in PROVIDERS
                or fixture["implementation_status"] != "implemented"
                or not supported
                or (
                    execution["profile"] != "2d"
                    and provider not in {"door_mock", "occlusion_pick"}
                )
                or execution["render_profile"] != "reference_v1"
                or execution["execution_path"] != "reference"
                or case["automation"] != "automatic"
            ):
                result["reason"] = (
                    "No implemented provider for this fixture and execution configuration"
                )
                exitcode = max(exitcode, 3)
                continue
            folder = out / case["id"]
            folder.mkdir()
            cmd = [
                str(binary),
                "--fixture-provider",
                (
                    "door_window"
                    if execution["mode"] == "window" and provider == "door_mock"
                    else provider
                ),
                str(execution["viewport"]["width"]),
                str(execution["viewport"]["height"]),
                str(execution["seed"]),
                execution["profile"],
            ]
            observed = {}
            captures = {}
            visual_artifacts = []
            with (folder / "provider.log").open("w") as errors, subprocess.Popen(
                cmd,
                cwd=out,
                text=True,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=errors,
            ) as proc:
                replies = queue.Queue()
                reader = threading.Thread(
                    target=collect_responses, args=(proc.stdout, replies), daemon=True
                )
                reader.start()
                step = None
                number = None
                try:
                    caps = response(replies, 30)
                    if "blocked" in caps:
                        result["reason"] = caps["blocked"]
                        exitcode = max(exitcode, 5)
                        continue
                    shader = caps.pop("shader_sha256", None)
                    if shader:
                        proof["shader"] = shader
                    env.update(caps)
                    os_name = {
                        "Darwin": "macos",
                        "Windows": "windows",
                        "Linux": "linux",
                    }.get(platform.system(), platform.system().lower())
                    proof["platform_class"] = "-".join(
                        (os_name, platform.machine().lower(), caps["backend"] or "cpu")
                    )
                    content = hashlib.sha256(b"AGF-FIXTURE-CONTENT-1\n")
                    for src in [{"path": fixpath}, *fixture["sources"]]:
                        content.update(
                            src["path"].encode()
                            + b"\0"
                            + contract.digest(out / src["path"]).encode()
                            + b"\n"
                        )
                    proof["fixture_content"][case["id"]] = (
                        "sha256:" + content.hexdigest()
                    )
                    missing = (set(suite["requires"]) | set(case["requires"])) - set(
                        caps["available_capabilities"]
                    )
                    if missing:
                        result["reason"] = f"Missing capabilities {sorted(missing)}"
                        exitcode = max(exitcode, 5)
                        continue
                    attempted = True
                    for number, step in enumerate(case["steps"]):
                        check_cancel()
                        record(
                            steps, {"case": case["id"], "index": number, "step": step}
                        )
                        if step["op"] == "assert":
                            assertion = step["assertion"]
                            if assertion["kind"] == "image_diff":
                                meta = next(
                                    b
                                    for b in baselines
                                    if b["baseline_id"] == assertion["baseline_id"]
                                )
                                if (
                                    meta["approval_status"] != "approved"
                                    or meta["key"]["platform_class"]
                                    != proof["platform_class"]
                                ):
                                    raise BaselineUnavailable(
                                        "No approved baseline for the measured platform"
                                    )
                                result["assertions_run"] += 1
                                ref = out / meta["image"]["path"]
                                diff = folder / f"diff-{number}.png"
                                metrics = folder / f"diff-{number}.json"
                                value = difference(
                                    ref,
                                    captures[assertion["capture"]],
                                    diff,
                                    meta["comparison"],
                                )
                                save(metrics, value)
                                visual_artifacts.extend(
                                    [
                                        ref,
                                        diff,
                                        metrics,
                                        out / meta["review_record_path"],
                                    ]
                                )
                                if not value["passed"]:
                                    raise AssertionError(
                                        f"{assertion} observed {value}"
                                    )
                            else:
                                result["assertions_run"] += 1
                                value = compare(assertion, observed, captures)
                            record(
                                steps,
                                {
                                    "case": case["id"],
                                    "index": number,
                                    "observed": value,
                                },
                            )
                            continue
                        native = dict(step)
                        if step["op"] == "load_trace":
                            if step["path"] not in {
                                s["path"] for s in fixture["sources"]
                            }:
                                raise ValueError("Trace not declared by fixture")
                        if step["op"] == "capture":
                            name = step["capture_id"]
                            path = folder / (name + ".png")
                            native["path"] = str(path)
                            captures[name] = path
                        record(proc.stdin, native)
                        reply = response(replies, step.get("deadline_ms", 10000) / 1000)
                        observed = reply["inspect"]
                        if (
                            step["op"] == "inject_fault"
                            and step["expected_diagnostic"]
                            not in observed["diagnostics"]["codes"]
                        ):
                            raise AssertionError("Missing expected fault diagnostic")
                        record(
                            steps,
                            {
                                "case": case["id"],
                                "index": number,
                                "tick": reply["tick"],
                                "seed": reply["seed"],
                            },
                        )
                    result["status"] = "passed"
                except RunCancelled as exc:
                    result.update(status="blocked", reason=str(exc))
                    exitcode = 8
                    record(
                        diagnostics,
                        {
                            "case": case["id"],
                            "index": number,
                            "error": str(exc),
                            "step": step,
                        },
                    )
                except BaselineUnavailable as exc:
                    result.update(status="blocked", reason=str(exc))
                    exitcode = max(exitcode, 3)
                except Exception as exc:
                    result.update(status="failed", reason=str(exc))
                    exitcode = max(exitcode, 7)
                    record(
                        diagnostics,
                        {
                            "case": case["id"],
                            "index": number,
                            "error": str(exc),
                            "step": step,
                        },
                    )
                finally:
                    with contextlib.suppress(BrokenPipeError):
                        proc.stdin.close()
                    try:
                        proc.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait()
                    if proc.returncode and result["status"] == "passed":
                        result.update(
                            status="failed", reason=f"Provider exit {proc.returncode}"
                        )
                        exitcode = 7
                    save(folder / "inspect.json", observed)
                    for path in [
                        folder / "inspect.json",
                        folder / "provider.log",
                        *captures.values(),
                        *dict.fromkeys(visual_artifacts),
                    ]:
                        if path.is_file():
                            result["artifacts"].append(
                                reference(out, path.relative_to(out))
                            )
    status = (
        "failed"
        if any(c["status"] == "failed" for c in cases)
        else "blocked" if any(c["status"] == "blocked" for c in cases) else "passed"
    )
    report = {
        "schema_version": "agf-test/0.1",
        "kind": "run_report",
        "run_id": f"run-{time.time_ns()}",
        "suite_id": suite["suite_id"],
        "suite_path": args.suite,
        "suite_sha256": contract.digest(out / args.suite),
        "execution": execution,
        "engine_executed": attempted,
        "environment": env,
        "status": status,
        "cases": cases,
    }
    save(out / "provenance.json", proof)
    save(out / "environment.json", env)
    save(out / "run.json", report)
    contract.ROOT = out
    contract.check_report(report, baselines)
    print(
        json.dumps(dict(report, artifacts=[str(out / "run.json")]), ensure_ascii=False)
    )
    return exitcode


def replay(args):
    bundle = Path(args.bundle).resolve()
    contract.ROOT = bundle
    recorded = contract.load(contract.safe_path("run.json"))
    contract.check_report(recorded, bundle_baselines(bundle))
    suite = contract.load(contract.safe_path(recorded["suite_path"]))
    contract.check_suite(suite, bundle_baselines(bundle))
    actual_build = "binary-" + contract.digest(Path(args.engine).resolve())
    if recorded["environment"]["engine_commit"] != actual_build:
        raise ValueError(
            "BUILD_MISMATCH: cannot replay this bundle with the current executable"
        )
    request = argparse.Namespace(
        engine=args.engine, suite=recorded["suite_path"], out=args.out
    )
    with contextlib.redirect_stdout(io.StringIO()):
        code = execute(request)
    out = Path(args.out).resolve()
    replayed = contract.load(out / "run.json")

    def faults(folder):
        return [
            (v["case"], v.get("index"), v["step"], v["error"])
            for line in (folder / "diagnostics.jsonl").read_text().splitlines()
            if line
            for v in [json.loads(line)]
        ]

    old = faults(bundle)
    new = faults(out)
    exact = all(
        recorded["environment"][k] == replayed["environment"][k]
        for k in ("os", "gpu", "backend", "driver", "available_capabilities")
    )
    reproduced = bool(old) and exact and old == new and replayed["status"] == "failed"
    result = {
        "command": "test.replay",
        "same_environment": exact,
        "original_status": recorded["status"],
        "replayed_status": replayed["status"],
        "reproduced_failure": reproduced,
        "original_first_failure": old[:1],
        "replayed_first_failure": new[:1],
        "report": "run.json",
    }
    save(out / "replay.json", result)
    print(
        json.dumps(
            dict(result, artifacts=[str(out / "replay.json"), str(out / "run.json")]),
            ensure_ascii=False,
        )
    )
    if old and not reproduced:
        return 7
    return code


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--owner-stdin", action="store_true")
    parser.add_argument("--operation", choices=["run", "replay"], default="run")
    parser.add_argument("--engine", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--suite")
    parser.add_argument("--bundle")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    if args.owner_stdin:
        threading.Thread(target=watch_owner, daemon=True).start()
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, lambda *_: cancelled.set())
    try:
        if args.operation == "replay":
            if not args.bundle:
                parser.error("--bundle is required")
            sys.exit(replay(args))
        if not args.suite:
            parser.error("--suite is required")
        contract.ROOT = Path.cwd().resolve()
        submitted = Path(args.suite)
        canonical = (contract.ROOT / submitted).resolve()
        if not canonical.is_relative_to(contract.ROOT):
            raise ValueError("suite outside the test project root")
        args.suite = canonical.relative_to(contract.ROOT).as_posix()
        sys.exit(execute(args))
    except (ValueError, OSError, contract.SpecError) as error:
        message = str(error)
        if isinstance(error, FileExistsError):
            code, kind = 6, "CONTENT_CONFLICT"
        elif isinstance(error, FileNotFoundError) or "FILE_MISSING" in message:
            code, kind = 3, "DEPENDENCY_MISSING"
        else:
            code, kind = 2, "INVALID_EVIDENCE"
        print(
            json.dumps(
                {
                    "ok": False,
                    "errors": [{"code": kind, "message": message, "retryable": False}],
                },
                ensure_ascii=False,
            )
        )
        sys.exit(code)
