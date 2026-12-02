#!/usr/bin/env python3
"""Check AGF test specifications. This is NOT the engine test runner.

No GPU, window, backend, scene renderer, operating-system IME or engine executable
is run. Fixture providers remain planned. A passing report means that the test
contracts are internally consistent; it does not mean the scenarios have passed.
"""
from pathlib import Path
import hashlib
import importlib.metadata
import json
import re
import sys

from jsonschema import Draft202012Validator, validators

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / "examples/tests"


class SpecError(Exception):
    def __init__(self, code, detail=""):
        self.code = code
        super().__init__(f"{code}: {detail}")


def load(path):
    def pairs(items):
        result = {}
        for key, value in items:
            if key in result:
                raise SpecError("DUPLICATE_JSON_KEY", key)
            result[key] = value
        return result

    def reject(value):
        raise SpecError("NON_FINITE_NUMBER", value)

    return json.loads(Path(path).read_text(encoding="utf-8"),
                      object_pairs_hook=pairs, parse_constant=reject)


SCHEMA = load(ROOT / "schemas/agf-test-v0.1.schema.json")
Draft202012Validator.check_schema(SCHEMA)
# AGF requires plain integer JSON tokens at fields typed integer. JSON Schema's
# mathematical integer also accepts 1.0; preserve number-valued expected results.
StrictTestValidator = validators.extend(
    Draft202012Validator,
    type_checker=Draft202012Validator.TYPE_CHECKER.redefine(
        "integer", lambda checker, value: type(value) is int
    ),
)
VALIDATOR = StrictTestValidator(SCHEMA)


def shape(value):
    errors = list(VALIDATOR.iter_errors(value))
    if errors:
        raise SpecError("SCHEMA_INVALID", errors[0].message[:240])


def safe_path(relative):
    path = ROOT / relative
    if path.is_absolute() and (relative.startswith("/") or "\\" in relative):
        raise SpecError("PATH_INVALID", relative)
    if ".." in Path(relative).parts:
        raise SpecError("PATH_INVALID", relative)
    resolved = path.resolve()
    if not resolved.is_relative_to(ROOT.resolve()):
        raise SpecError("PATH_INVALID", relative)
    if not resolved.is_file():
        raise SpecError("FILE_MISSING", relative)
    return resolved


def digest(path):
    return "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()


def check_file(value, mismatch="SOURCE_HASH_MISMATCH"):
    path = safe_path(value["path"])
    if digest(path) != value["sha256"]:
        raise SpecError(mismatch, value["path"])
    return path


def check_fixture(fixture):
    shape(fixture)
    if fixture["kind"] != "fixture":
        raise SpecError("FIXTURE_KIND_INVALID")
    paths = [source["path"] for source in fixture["sources"]]
    if len(paths) != len(set(paths)):
        raise SpecError("DUPLICATE_FIXTURE_SOURCE")
    for source in fixture["sources"]:
        check_file(source)


EXACT_POINTERS = {
    "/semantic/revision", "/semantic/seq", "/semantic/ready",
    "/semantic/scene_id", "/semantic/selection", "/semantic/visible_object_ids",
    "/semantic/command_count", "/semantic/narration_commit_count",
    "/semantic/presentation_effect_count", "/input/last_intent_text",
    "/input/map_click_count", "/input/map_key_count", "/input/map_camera_focus", "/input/focus_control",
    "/input/last_command_target_ids", "/render/uncaptured_gpu_error_count",
    "/render/frame_id", "/render/device_epoch", "/render/pipeline_generation",
    "/render/draw_count", "/render/readback/width",
    "/render/readback/padded_bytes_per_row", "/render/readback/png_bytes_per_row",
    "/assets/active_generation", "/assets/reload_failures", "/diagnostics/codes",
}
OBJECT_POINTER = re.compile(r"^/semantic/entities_by_object/(?:[^~/]|~[01])+/state$")
FAULTS = {
    "invalid_patch_unknown_remove": ("atomic_bad_patch", "UNKNOWN_VIEW_ENTITY"),
    "transport_disconnect_duplicate_replay": ("reconnect_duplicate", "TRANSPORT_DISCONNECTED"),
    "asset_reload_invalid": ("asset_reload_invalid", "ASSET_RELOAD_FAILED"),
    "shader_bad_binding": ("shader_bad_binding", "SHADER_VALIDATION_FAILED"),
}


def check_execution(execution):
    # JSON Schema integer accepts 1.0; counters in this contract use integer tokens.
    for value in (execution["seed"], execution["tick_hz"],
                  execution["viewport"]["width"], execution["viewport"]["height"]):
        if type(value) is not int:
            raise SpecError("INTEGER_TOKEN_REQUIRED")


def check_suite(suite, baseline_catalog=None):
    shape(suite)
    execution = suite["execution"]
    check_execution(execution)
    mode = execution["mode"]
    ids = [case["id"] for case in suite["cases"]]
    if len(ids) != len(set(ids)):
        raise SpecError("DUPLICATE_CASE_ID")
    for case in suite["cases"]:
        caps = set(suite["requires"]) | set(case["requires"])
        if "cpu_core" not in caps:
            raise SpecError("CPU_CAPABILITY_REQUIRED", case["id"])
        if mode != "cpu_replay" and "gpu_render" not in caps:
            raise SpecError("GPU_CAPABILITY_REQUIRED", case["id"])
        if mode == "window" and "window" not in caps:
            raise SpecError("WINDOW_CAPABILITY_REQUIRED", case["id"])
        if mode == "cpu_replay" and caps & {"gpu_render", "window", "capture_rgba8", "msaa4"}:
            raise SpecError("CPU_MODE_GPU_REQUIREMENT", case["id"])
        if mode != "cpu_replay" and execution["render_profile"] == "standard_v1" and "msaa4" not in caps:
            raise SpecError("MSAA_CAPABILITY_REQUIRED", case["id"])
        fixture_path = check_file(case["fixture"], "FIXTURE_HASH_MISMATCH")
        fixture = load(fixture_path)
        check_fixture(fixture)
        if fixture["fixture_id"] != case["fixture"]["id"]:
            raise SpecError("FIXTURE_ID_MISMATCH", case["id"])
        if mode not in fixture["supported_modes"] or execution["profile"] not in fixture["supported_profiles"]:
            raise SpecError("FIXTURE_MODE_UNSUPPORTED", case["id"])
        if case["automation"] == "manual":
            if mode != "window" or "os_ime_manual" not in caps:
                raise SpecError("MANUAL_CAPABILITY_REQUIRED", case["id"])
            continue
        ready = False
        idle = False
        captures = set()
        assertions = 0
        expected_codes = set()
        observed_codes = set()
        for step in case["steps"]:
            op = step["op"]
            if op in {"input", "load_trace", "advance_ticks", "inject_fault"}:
                idle = False
                ready = False
            if op == "load_trace":
                path = safe_path(step["path"])
                if step["path"] not in {s["path"] for s in fixture["sources"]}:
                    raise SpecError("TRACE_NOT_IN_FIXTURE", step["path"])
                for line in path.read_text(encoding="utf-8").splitlines():
                    if line.strip():
                        json.loads(line)
            elif op == "await":
                kind = step["barrier"]["kind"]
                if kind in {"scene_ready", "assets_ready", "gpu_idle"} and mode == "cpu_replay":
                    raise SpecError("GPU_BARRIER_IN_CPU_MODE", case["id"])
                if kind == "scene_ready":
                    ready = True
                if kind == "gpu_idle":
                    idle = True
            elif op == "input":
                if "input_router" not in caps:
                    raise SpecError("INPUT_CAPABILITY_REQUIRED", case["id"])
                event = step["event"]
                if event["kind"] == "pointer_click" and event["position"]["kind"] == "pixel":
                    position = event["position"]
                    if position["x"] >= execution["viewport"]["width"] or position["y"] >= execution["viewport"]["height"]:
                        raise SpecError("INPUT_PIXEL_OUT_OF_BOUNDS", case["id"])
            elif op == "inject_fault":
                if "fault_injection" not in caps:
                    raise SpecError("FAULT_CAPABILITY_REQUIRED", case["id"])
                provider, code = FAULTS[step["fault"]]
                if fixture["provider"] != provider or step["expected_diagnostic"] != code:
                    raise SpecError("FAULT_CONTRACT_MISMATCH", case["id"])
                expected_codes.add(code)
            elif op == "capture":
                if not ready or not idle:
                    raise SpecError("CAPTURE_BARRIER_REQUIRED", case["id"])
                if "capture_rgba8" not in caps or mode == "cpu_replay":
                    raise SpecError("CAPTURE_CAPABILITY_REQUIRED", case["id"])
                if step["capture_id"] in captures:
                    raise SpecError("DUPLICATE_CAPTURE_ID", case["id"])
                captures.add(step["capture_id"])
            elif op == "assert":
                assertions += 1
                assertion = step["assertion"]
                kind = assertion["kind"]
                pointer = assertion.get("pointer")
                if pointer and pointer not in EXACT_POINTERS and not OBJECT_POINTER.fullmatch(pointer):
                    raise SpecError("UNKNOWN_INSPECT_POINTER", pointer)
                if kind in {"pixel_rgba8", "image_diff"} and assertion["capture"] not in captures:
                    raise SpecError("UNKNOWN_CAPTURE", case["id"])
                if kind == "pixel_rgba8":
                    if assertion["x"] >= execution["viewport"]["width"] or assertion["y"] >= execution["viewport"]["height"]:
                        raise SpecError("SAMPLE_PIXEL_OUT_OF_BOUNDS", case["id"])
                if kind == "image_diff":
                    baselines = baseline_catalog if baseline_catalog is not None else [load(p) for p in (TESTS / "baselines").glob("*.json")]
                    matching = [b for b in baselines if b["baseline_id"] == assertion["baseline_id"]]
                    if len(matching) != 1:
                        raise SpecError("BASELINE_UNKNOWN", assertion["baseline_id"])
                    key = matching[0]["key"]
                    for name, expected in (("case_id", case["id"]), ("profile", execution["profile"]),
                                           ("render_profile", execution["render_profile"]), ("viewport", execution["viewport"])):
                        if key[name] != expected:
                            raise SpecError("BASELINE_KEY_MISMATCH", name)
                if kind == "contains" and pointer == "/diagnostics/codes":
                    observed_codes.add(assertion["expected"])
        if not assertions:
            raise SpecError("ASSERTION_REQUIRED", case["id"])
        if not expected_codes <= observed_codes:
            raise SpecError("EXPECTED_DIAGNOSTIC_ASSERTION_REQUIRED", case["id"])


def check_baseline(baseline):
    shape(baseline)
    width = baseline["key"]["viewport"]["width"]
    height = baseline["key"]["viewport"]["height"]
    for mask in baseline["comparison"]["masks"]:
        if mask["x"] + mask["width"] > width or mask["y"] + mask["height"] > height:
            raise SpecError("MASK_OUT_OF_BOUNDS")
    if baseline["approval_status"] == "planned":
        if baseline["image"]["path"] is not None or baseline["image"]["sha256"] is not None:
            raise SpecError("PLANNED_BASELINE_HAS_IMAGE")
        return
    if (baseline["image"]["path"] is None or baseline["image"]["sha256"] is None
            or baseline["review_record_path"] is None
            or any(value is None for value in baseline["source_hashes"].values())):
        raise SpecError("BASELINE_APPROVAL_INCOMPLETE")
    check_file(baseline["image"])
    safe_path(baseline["review_record_path"])


def check_report(report, baseline_catalog=None):
    shape(report)
    check_execution(report["execution"])
    suite_path = check_file({"path": report["suite_path"], "sha256": report["suite_sha256"]},
                            "SUITE_HASH_MISMATCH")
    suite = load(suite_path)
    check_suite(suite, baseline_catalog)
    if suite["suite_id"] != report["suite_id"] or suite["execution"] != report["execution"]:
        raise SpecError("REPORT_SUITE_MISMATCH")
    expected = {case["id"]: case for case in suite["cases"]}
    actual_ids = [case["case_id"] for case in report["cases"]]
    if len(actual_ids) != len(set(actual_ids)) or set(actual_ids) != set(expected):
        raise SpecError("REPORT_CASE_COVERAGE_MISMATCH")
    results = report["cases"]
    if report["status"] == "passed":
        if (not report["engine_executed"]
                or any(case["status"] not in {"passed", "skipped"} for case in results)
                or any(case["required"] and case["status"] != "passed" for case in results)):
            raise SpecError("REPORT_FALSE_PASS")
        env = report["environment"]
        if not env["engine_commit"] or not env["os"]:
            raise SpecError("REPORT_ENVIRONMENT_INCOMPLETE")
        if report["execution"]["mode"] != "cpu_replay" and any(not env[k] for k in ("gpu", "backend")):
            raise SpecError("REPORT_GPU_EVIDENCE_REQUIRED")
        if report["execution"]["mode"] != "cpu_replay" and env["driver"] is None and not env["driver_unavailable_reason"]:
            raise SpecError("REPORT_DRIVER_REASON_REQUIRED")
    if report["status"] == "not_run" and any(case["status"] != "not_run" for case in results):
        raise SpecError("REPORT_AGGREGATE_MISMATCH")
    if report["status"] == "failed" and not any(case["status"] == "failed" for case in results):
        raise SpecError("REPORT_AGGREGATE_MISMATCH")
    for result in results:
        case = expected[result["case_id"]]
        if case["required"] != result["required"]:
            raise SpecError("REPORT_REQUIRED_FLAG_MISMATCH")
        if result["status"] != "passed" and not result["reason"]:
            raise SpecError("REPORT_REASON_REQUIRED")
        if result["status"] == "passed":
            if not report["engine_executed"]:
                raise SpecError("REPORT_FALSE_PASS")
            caps = set(suite["requires"]) | set(case["requires"])
            if not caps <= set(report["environment"]["available_capabilities"]):
                raise SpecError("REPORT_MISSING_CAPABILITY")
            if case["automation"] == "automatic":
                planned_assertions = sum(step["op"] == "assert" for step in case["steps"])
                if result["assertions_run"] < planned_assertions:
                    raise SpecError("REPORT_ASSERTION_COUNT_MISMATCH")
            fixture = load(safe_path(case["fixture"]["path"]))
            if fixture["implementation_status"] == "planned":
                raise SpecError("PLANNED_FIXTURE_CANNOT_PASS")
            if case["automation"] == "manual" and result["review_record"] is None:
                raise SpecError("REPORT_MANUAL_REVIEW_REQUIRED")
            if not result["artifacts"]:
                raise SpecError("REPORT_ARTIFACT_REQUIRED")
        if result["status"] == "skipped" and (result["required"] or result["review_record"] is None):
            raise SpecError("REPORT_SKIP_NOT_APPROVED")
        for artifact in result["artifacts"]:
            check_file(artifact, "ARTIFACT_HASH_MISMATCH")
        if result["review_record"] is not None:
            check_file(result["review_record"], "REVIEW_HASH_MISMATCH")


def validate(value):
    shape(value)
    kind = value["kind"]
    {"suite": check_suite, "fixture": check_fixture,
     "capture_baseline": check_baseline, "run_report": check_report}[kind](value)


def main():
    positives = sorted((TESTS / "valid").glob("*.json"))
    positives += sorted((TESTS / "fixtures").glob("*.json"))
    positives += sorted((TESTS / "baselines").glob("*.json"))
    for path in positives:
        validate(load(path))
    negative_results = []
    for entry in load(TESTS / "invalid/index.json")["negative_cases"]:
        try:
            validate(load(TESTS / "invalid" / entry["file"]))
        except SpecError as error:
            if error.code != entry["expected_code"]:
                raise SpecError("UNEXPECTED_REJECTION", f"{entry['file']}: {error.code}") from error
            negative_results.append({"file": entry["file"], "observed_code": error.code})
        else:
            raise SpecError("NEGATIVE_ACCEPTED", entry["file"])
    suites = [load(path) for path in (TESTS / "valid").glob("*.json") if load(path)["kind"] == "suite"]
    report = {
        "kind": "test_spec_validation_report",
        "status": "passed",
        "scope": "JSON Schema, fixture references and hashes, barriers, capability declarations, evidence rules",
        "python": sys.version.split()[0],
        "jsonschema": importlib.metadata.version("jsonschema"),
        "schemas_checked": 1,
        "positive_documents_checked": len(positives),
        "suite_definitions_checked": len(suites),
        "case_definitions_checked": sum(len(suite["cases"]) for suite in suites),
        "negative_documents_rejected": len(negative_results),
        "negative_results": negative_results,
        "engine_implemented": False,
        "engine_tests_run": False,
        "gpu_tests_run": False,
        "fixture_providers_implemented": False,
        "approved_image_baselines": 0,
    }
    destination = TESTS / "SPEC_VALIDATION_REPORT.json"
    destination.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        main()
    except SpecError as error:
        print(json.dumps({"status": "failed", "code": error.code, "detail": str(error)}, ensure_ascii=False), file=sys.stderr)
        raise SystemExit(1)
