#!/usr/bin/env python3
"""Summarize the Castle Play chase differential, optionally archiving GPU review JPEGs."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import sys

CAMERA = "follow:dragon_chase"
TICK = 3600
LIMIT_M = 0.01
HEX_SHA256 = re.compile(r"[0-9a-f]{64}")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def number(value):
    require(type(value) in (int, float) and math.isfinite(value), "expected a finite number")
    return value


def vec3(value):
    require(isinstance(value, list) and len(value) == 3, "expected a three-component vector")
    return [number(v) for v in value]


def compare(rust, script, *, a3_wrap=False):
    tick, seconds, state = (11280, 94, "perch") if a3_wrap else (TICK, 30, "flap")
    frames = {}
    for role, report, source in (("rust", rust, "routine"), ("script", script, "script")):
        require(report["world"] == "castle-demo", f"{role}: expected the real castle-demo world")
        frame = report["cpu_summary"]
        require(frame["tick"] == tick and abs(number(frame["world_t"]) - seconds) < 1e-4,
                f"{role}: expected tick {tick} at {seconds} s")
        require(frame["active_camera"]["mode"] == CAMERA, f"{role}: replay did not select {CAMERA}")
        require("hero" in frame["actors"], f"{role}: hero asset not loaded")
        dragon = frame["actors"]["dragon"]
        require(dragon["source"] == source and dragon["state"] == state,
                f"{role}: expected dragon in {state} state from {source}")
        require(HEX_SHA256.fullmatch(frame["digest_sha256"]), f"{role}: missing CPU digest")
        frames[role] = frame

    a, b = (frames[role]["active_camera"] for role in ("rust", "script"))
    distance = {f"{field}_error_m": math.dist(vec3(a[field]), vec3(b[field]))
                for field in ("eye", "target")}
    fov = number(a["fov_deg"])
    require(0 < fov < 180 and fov == number(b["fov_deg"]), "active FOV must match exactly")
    require(max(distance.values()) < LIMIT_M, f"active camera delta exceeds < {LIMIT_M} m: {distance}")
    require(frames["rust"]["world_t"] == frames["script"]["world_t"], "final world times differ")
    return {
        "world": "castle-demo", "camera": CAMERA, "tick": tick,
        "world_t": frames["rust"]["world_t"], "fov_deg": fov,
        **distance, "max_error_m": max(distance.values()), "limit_m_exclusive": LIMIT_M,
        "exact_camera_match": max(distance.values()) == 0,
        "runs": {role: {
            "cpu_sha256": frame["digest_sha256"], "dragon_source": frame["actors"]["dragon"]["source"],
            "camera_eye": frame["active_camera"]["eye"], "camera_target": frame["active_camera"]["target"],
        } for role, frame in frames.items()},
    }


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def review_images(paths, reports, summary, out, *, prefix="a2"):
    tick = summary["tick"]
    # Pillow is needed only for GPU review, not the CPU comparison.
    from PIL import Image, ImageDraw

    roles = ("rust", "script")
    captures = [report["capture"] for report in reports]
    match_fields = ("adapter", "quality", "samples", "temporal", "size", "render_size")
    require(all(captures[0][key] == captures[1][key] for key in match_fields),
            "captures must use the same adapter and render settings")
    adapter = captures[0]["adapter"]
    require(adapter["backend"].lower() == summary["backend"].lower(), "capture backend differs from job stamp")
    images = []
    for role, path, cap in zip(roles, paths, captures):
        require(cap["image"] == "final.jpg" and cap["tick"] == tick and cap["world_t"] == summary["world_t"],
                f"{role}: capture does not identify the verified replay frame")
        jpg = path.parent / "final.jpg"
        with Image.open(jpg) as image:
            require(image.format == "JPEG" and list(image.size) == cap["size"] and max(image.size) <= 2000,
                    f"{role}: JPEG size differs from capture record or exceeds 2000 px")
            images.append((jpg, image.convert("RGB")))

    # Copy the original review JPEGs unchanged, and scale only the sheet.
    for role, (jpg, image) in zip(roles, images):
        dest = out / f"{prefix}-{role}.jpg"
        dest.write_bytes(jpg.read_bytes())
        summary["runs"][role]["review_jpeg"] = {"file": dest.name, "sha256": digest(dest)}
        image.thumbnail((1000, 1940), Image.Resampling.LANCZOS)
    w, h = images[0][1].size
    sheet = Image.new("RGB", (2 * w, h + 60), (24, 27, 32))
    draw = ImageDraw.Draw(sheet)
    draw.text((10, 8), f"{summary['commit'][:12]} | {summary['host']} / {summary['backend']} | "
              f"{CAMERA} @ tick {tick}", fill="white")
    for i, (label, (_, image)) in enumerate(zip(("Rust / JSON", "Luau / script"), images)):
        draw.text((i * w + 10, 34), label, fill="white")
        sheet.paste(image, (i * w, 60))
    path = out / f"{prefix}-comparison.jpg"
    sheet.save(path, quality=88)
    return {"file": path.name, "sha256": digest(path),
            "render": {key: captures[0][key] for key in match_fields}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rust", type=Path)
    parser.add_argument("script", type=Path)
    parser.add_argument("--out", type=Path, required=True, help="directory for summary and optional review JPEGs")
    parser.add_argument("--commit", required=True)
    parser.add_argument("--host", required=True)
    parser.add_argument("--backend", required=True, help="job backend, or cpu for inspect-only runs")
    parser.add_argument("--rust-job", required=True)
    parser.add_argument("--script-job", required=True)
    parser.add_argument("--images", action="store_true", help="validate and archive final.jpg next to each report")
    parser.add_argument("--a3-wrap", action="store_true", help="verify the 94 s wrap frame instead of A2 at 30 s")
    args = parser.parse_args()
    prefix = "a3" if args.a3_wrap else "a2"
    try:
        require(re.fullmatch(r"[0-9a-f]{7,40}", args.commit), "expected a Git commit hex ID")
        for value in (args.host, args.backend, args.rust_job, args.script_job):
            require(re.fullmatch(r"[A-Za-z0-9_.-]+", value), "host/backend/job ID must be a label, not a path")
        paths = (args.rust, args.script)
        raw = [path.read_bytes() for path in paths]
        reports = [json.loads(data) for data in raw]
        summary = compare(*reports, a3_wrap=args.a3_wrap)
        summary.update(commit=args.commit, host=args.host, backend=args.backend, capture_status="not_run")
        for role, data, job in zip(("rust", "script"), raw, (args.rust_job, args.script_job)):
            summary["runs"][role].update(job=job, inspect_sha256=hashlib.sha256(data).hexdigest())
        args.out.mkdir(parents=True, exist_ok=True)
        if args.images:
            summary["comparison_sheet"] = review_images(paths, reports, summary, args.out, prefix=prefix)
            summary["capture_status"] = "generated_requires_visual_review"
        path = args.out / f"{prefix}-summary.json"
        path.write_text(json.dumps(summary, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        print(f"{prefix.upper()} camera gate passed: max error {summary['max_error_m']:.9f} m (exact={summary['exact_camera_match']}); {path}")
    except (OSError, ValueError, KeyError, TypeError, ImportError, OverflowError) as error:
        print(f"{prefix.upper()} evidence rejected: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
