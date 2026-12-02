#!/usr/bin/env python3
"""Capture the fixed FX-WIND review shot using the desk's existing pc-python kind."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

CAMERA = "concept_castle"
WIDTH, HEIGHT, FPS, FRAMES, SAMPLES = 1920, 1080, 24, 192, 4
WORLD = "examples/worlds/showcase-v6.world.json"
LIBRARY = "target/showcase-kit/library"
FALLBACK = re.compile(
    r"not installed|default role kept|missing: (?:prop|tree|rock|grass|pack|role)"
    r"|capture: world: (?:model library .* not opened|props.*not placed|windmills.*generator windmill used)",
    re.IGNORECASE,
)


def checked_capture(report, scratch, diagnostics):
    """Reject a partial run before publishing the review bundle."""
    failed = [line for line in diagnostics.splitlines() if FALLBACK.search(line)]
    if failed:
        raise ValueError("asset fallback: " + "\n".join(failed[:12]))
    expected = {
        "camera": CAMERA, "frames": FRAMES, "fps": FPS, "size": [WIDTH, HEIGHT],
        "msaa_samples": SAMPLES, "start_s": 0.0,
    }
    for key, value in expected.items():
        if report.get(key) != value:
            raise ValueError(f"{key}: expected {value!r}, got {report.get(key)!r}")

    video = scratch / f"{CAMERA}.mp4"
    mp4 = report.get("mp4")
    if not isinstance(mp4, dict) or mp4.get("file") != video.name or not video.is_file():
        raise ValueError(f"capture did not encode an MP4: {mp4!r}")
    with video.open("rb") as handle:
        if handle.read(8)[4:] != b"ftyp":
            raise ValueError("output does not have an MP4 file header")
    frames = sorted((scratch / "frames").glob("*.jpg"))
    if [p.name for p in frames] != [f"{i:05}.jpg" for i in range(FRAMES)]:
        raise ValueError(f"missing, extra or misnumbered JPEGs ({len(frames)} frames)")
    return video, frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--render", action="store_true", required=True)
    parser.add_argument("--agf", type=Path, required=True)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--stamp", required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"commit=[0-9a-f]{8,40},host=leehowpc,backend=dx12", args.stamp):
        parser.error("--stamp must identify the pushed commit and leehowpc/DX12")
    if not (Path(LIBRARY) / "manifest.json").is_file():
        parser.error(f"missing showcase module library: {LIBRARY}")
    if args.work_dir.resolve() == args.out.resolve():
        parser.error("scratch and review output must differ")
    args.work_dir.mkdir(parents=True)
    cmd = [
        str(args.agf.resolve()), "capture", "--world", WORLD, "--module-library", LIBRARY,
        "--camera", CAMERA, "--size", f"{WIDTH}x{HEIGHT}", "--fps", str(FPS),
        "--frames", str(FRAMES), "--samples", str(SAMPLES), "--time-s", "0", "--mp4", "on",
        "--out", args.work_dir.as_posix(),
    ]
    result = subprocess.run(cmd, capture_output=True, encoding="utf-8", errors="replace")
    print(result.stderr, file=sys.stderr, end="")
    result.check_returncode()
    report = json.loads(result.stdout)
    video, frames = checked_capture(report, args.work_dir, result.stderr)

    args.out.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(video, args.out / video.name)
    review_frames = [0, FRAMES // 2, FRAMES - 1]
    for i in review_frames:
        shutil.copyfile(frames[i], args.out / frames[i].name)
    digest = hashlib.sha256()
    with video.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    summary = {
        "stamp": dict(field.split("=", 1) for field in args.stamp.split(",")),
        "world": WORLD,
        "camera": CAMERA,
        "size": [WIDTH, HEIGHT],
        "fps": FPS,
        "frames": FRAMES,
        "seconds": FRAMES / FPS,
        "samples": SAMPLES,
        "adapter": report.get("adapter"),
        "render_seconds": report.get("render_seconds"),
        "video": video.name,
        "video_sha256": digest.hexdigest(),
        "review_frames": [frames[i].name for i in review_frames],
    }
    (args.out / "capture-summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
