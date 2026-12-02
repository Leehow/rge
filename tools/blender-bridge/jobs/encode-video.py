# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Blender job `encode-video` (docs/12 §9.7): image sequence -> H.264 MP4 with the FFmpeg that
# ships inside Blender, so machines without an ffmpeg on PATH can still make videos.
#
#   blender -b --factory-startup --python encode-video.py -- --spec in/job.json --out out/
# in/job.json: inputs {"frames": "frames"} (a directory), params {fps, pattern ("*.jpg"),
# codec ("H264"), quality ("HIGH" | "MEDIUM" | "PERC_LOSSLESS" ...), output ("video.mp4")}.
# Frames are taken in file-name order. Writes out/<output> and out/report.json.
import argparse
import fnmatch
import json
import os
import sys
import time

import bpy

T0 = time.time()


def args():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    p = argparse.ArgumentParser()
    p.add_argument("--spec", required=True)
    p.add_argument("--out", required=True)
    return p.parse_args(argv)


def strips(ed):
    """Strip collection across versions (`sequences` up to 4.x, `strips` from 5.0)."""
    return ed.strips if hasattr(ed, "strips") else ed.sequences


def set_video_format(s):
    if hasattr(s, "media_type"):
        s.media_type = "VIDEO"
    s.file_format = "FFMPEG"


def main():
    a = args()
    spec = json.load(open(a.spec))
    base = os.path.dirname(os.path.abspath(a.spec))
    out = os.path.abspath(a.out)
    os.makedirs(out, exist_ok=True)
    P = spec.get("params", {})
    frames_dir = os.path.join(base, spec["inputs"]["frames"])
    pattern = P.get("pattern", "*.jpg")
    files = sorted(f for f in os.listdir(frames_dir) if fnmatch.fnmatch(f, pattern))
    if not files:
        raise RuntimeError("no frames matching %s in %s" % (pattern, frames_dir))
    fps = float(P.get("fps", 30))

    bpy.ops.wm.read_factory_settings(use_empty=True)
    sc = bpy.context.scene
    img = bpy.data.images.load(os.path.join(frames_dir, files[0]))
    w, h = img.size
    sc.render.resolution_x, sc.render.resolution_y = w + (w % 2), h + (h % 2)  # H.264 wants even sizes
    sc.render.resolution_percentage = 100
    num = round(fps)
    sc.render.fps, sc.render.fps_base = (num, num / fps) if abs(num - fps) > 1e-6 else (int(fps), 1.0)
    ed = sc.sequence_editor_create()
    strip = strips(ed).new_image(name="frames", filepath=os.path.join(frames_dir, files[0]), channel=1, frame_start=1)
    for f in files[1:]:
        strip.elements.append(f)
    sc.frame_start, sc.frame_end = 1, len(files)
    sc.view_settings.view_transform = "Standard"  # frames are already display-encoded
    s = sc.render.image_settings
    set_video_format(s)
    ff = sc.render.ffmpeg
    ff.format = "MPEG4"
    ff.codec = P.get("codec", "H264")
    ff.constant_rate_factor = P.get("quality", "HIGH")
    ff.ffmpeg_preset = P.get("preset", "GOOD")
    ff.audio_codec = "NONE"
    stem = os.path.join(out, "encoded_")
    sc.render.filepath = stem
    t = time.time()
    bpy.ops.render.render(animation=True)
    secs = time.time() - t
    made = [f for f in os.listdir(out) if f.startswith("encoded_") and f.lower().endswith((".mp4", ".mov", ".mkv"))]
    if not made:
        raise RuntimeError("Blender wrote no video in %s" % out)
    target = os.path.join(out, P.get("output", "video.mp4"))
    os.replace(os.path.join(out, made[0]), target)
    report = {
        "ok": True,
        "job": "encode-video",
        "blender": bpy.app.version_string,
        "frames": len(files),
        "first": files[0],
        "last": files[-1],
        "size": [sc.render.resolution_x, sc.render.resolution_y],
        "fps": fps,
        "codec": ff.codec,
        "quality": ff.constant_rate_factor,
        "output": os.path.basename(target),
        "bytes": os.path.getsize(target),
        "seconds": {"encode": secs, "total": time.time() - T0},
    }
    with open(os.path.join(out, "report.json"), "w") as f:
        json.dump(report, f, indent=2)
    print("agf encode-video: %d frames -> %s" % (len(files), target))


try:
    main()
except Exception:  # noqa: BLE001
    import traceback
    traceback.print_exc()
    sys.exit(3)
