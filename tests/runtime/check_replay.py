"""Compare every trace prefix with the supplied independent state verifier."""

import argparse
import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from validate_contract import ContractError, TraceVerifier


def scenarios():
    trace = [
        json.loads(line)
        for line in (ROOT / "examples/happy-path.trace.jsonl").read_text().splitlines()
    ]
    duplicate = [event for message in trace for event in (message, message)]
    replay = copy.deepcopy(trace)
    for event in replay[1:]:
        event["delivery"] = "replay"
    after = copy.deepcopy(trace[1])
    after["seq"] = len(trace) + 1
    gap = dict(trace[2], seq=trace[2]["seq"] + 1)
    invalid = json.loads(
        (ROOT / "examples/invalid/atomic-invalid-remove.json").read_bytes()
    )
    return {
        "happy": trace,
        "duplicates": duplicate,
        "replay_then_live": [*replay, after],
        "gap": [*trace[:2], gap],
        "atomic_invalid": [*trace[:2], invalid],
    }


def check(engine, out):
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory() as temp:
        prefix = Path(temp) / "prefix.jsonl"
        for name, events in scenarios().items():
            model = TraceVerifier()
            expected_error = {
                "gap": "STREAM_GAP",
                "atomic_invalid": "UNKNOWN_VIEW_ENTITY",
            }.get(name)
            rejected = False
            prefix.write_text("")
            with (out / (name + ".jsonl")).open("w", encoding="utf8") as observations:
                for index, event in enumerate(events, start=1):
                    with prefix.open("a", encoding="utf8") as stream:
                        stream.write(json.dumps(event) + "\n")
                    proc = subprocess.run(
                        [engine, "inspect-trace", prefix],
                        capture_output=True,
                        timeout=10,
                    )
                    try:
                        model.accept(event)
                    except ContractError as error:
                        assert error.code == expected_error and index == len(events), (
                            name,
                            index,
                            error,
                        )
                        rejected = True
                        if (
                            proc.returncode == 0
                            or f"event {index}" not in proc.stderr.decode()
                        ):
                            raise AssertionError(
                                f"{name} expected rejection at event {index}"
                            )
                        row = {
                            "step": index,
                            "reference_rejection": str(error),
                            "actual_error": proc.stderr.decode(),
                        }
                        observations.write(json.dumps(row, ensure_ascii=False) + "\n")
                        break
                    expected = {
                        "seq": model.seq,
                        "revision": model.revision,
                        "ready": model.ready,
                        "presentation_effect_count": model.effects,
                        "entities_by_object": {
                            v["object_id"]: v
                            for v in model.view["entities"]
                            if v.get("object_id")
                        },
                    }
                    proc.check_returncode()
                    actual = json.loads(proc.stdout)["semantic"]
                    observations.write(
                        json.dumps(
                            {"step": index, "expected": expected, "actual": actual},
                            ensure_ascii=False,
                        )
                        + "\n"
                    )
                    if actual != expected:
                        raise AssertionError(
                            f"{name}: first semantic difference at event {index}"
                        )
            assert rejected == (expected_error is not None), name
            print(name, index)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    check(args.engine.resolve(), args.out)
