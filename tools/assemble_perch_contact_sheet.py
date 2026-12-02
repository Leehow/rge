#!/usr/bin/env python3
"""Assemble a stamped 1 fps perch-act contact sheet on the Mac using Pillow.

Reads raw numbered frames (`frame_00.jpg` .. `frame_19.jpg`) and `frames_manifest.json`
pulled from a leehowpc `dragon_perch_acts contact-frames` run, verifies minimum subject
visibility (>= 0.50 in every frame), renders a reduced review contact sheet with long
edge <= 2000 px (JPEG q=88), and emits a compact JSON summary with SHA-256 hashes.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFont


PHASE_COLORS: dict[str, tuple[int, int, int]] = {
    "land": (90, 195, 255),
    "crouch": (110, 230, 145),
    "head_scratch": (245, 115, 225),
    "perch": (210, 215, 225),
    "takeoff": (255, 185, 85),
}

# 0105 review limits, applied to the combined sequence and to the low-camera samples.
FOOT_MAX_LIMITS = {
    "gap_m": 0.015,
    "penetration_m": 0.015,
    "toe_spread_m": 0.05,
    "slide_m": 0.005,
    "speed_m_s": 0.05,
}
FOOT_MIN_FORWARD_DOT = 0.3


def foot_contact_failures(manifest: dict[str, Any]) -> list[str]:
    """Return every missing or out-of-range measurement required for contact review."""
    failures: list[str] = []

    def check(label: str, value: Any, limit: float, *, minimum: bool = False) -> None:
        if type(value) not in (int, float) or not math.isfinite(value):
            failures.append(f"{label}: missing or non-finite")
        elif minimum and not limit < value <= 1:
            failures.append(f"{label}: {value:.6f}, expected > {limit} and <= 1")
        elif not minimum and not 0 <= value < limit:
            failures.append(f"{label}: {value:.6f}, expected >= 0 and < {limit}")

    summary = manifest.get("foot_contact_summary_t05_t15") or {}
    if summary.get("window_s") != [5, 15]:
        failures.append("sequence: expected a planted-contact summary over t=5..15 s")
    closeups = manifest.get("foot_closeups") or []
    if [entry.get("time_s") for entry in closeups] != [5, 9, 14]:
        failures.append("close-ups: expected t=5, 9, 14 s in order")
    for side in ("left", "right"):
        for field, limit in FOOT_MAX_LIMITS.items():
            check(f"sequence {side} {field}", summary.get(f"{side}_max_{field}"), limit)
        check(f"sequence {side} forward dot", summary.get(f"{side}_min_forward_dot"), FOOT_MIN_FORWARD_DOT, minimum=True)
        for entry in closeups:
            prefix = f"t={entry.get('time_s')} {side}"
            foot = entry.get(f"{side}_foot") or {}
            for field in ("gap_m", "penetration_m", "toe_spread_m"):
                check(f"{prefix} {field}", foot.get(field), FOOT_MAX_LIMITS[field])
            check(f"{prefix} slide_m", entry.get(f"{side}_slide_vs_t05_m"), FOOT_MAX_LIMITS["slide_m"])
            check(f"{prefix} forward dot", foot.get("front_toe_forward_dot"), FOOT_MIN_FORWARD_DOT, minimum=True)
            heights = foot.get("toe_min_y_m") or []
            if len(heights) < 2 or any(type(h) not in (int, float) or not math.isfinite(h) for h in heights):
                failures.append(f"{prefix}: missing or invalid per-toe heights")
            else:
                check(f"{prefix} measured toe spread", max(heights) - min(heights), FOOT_MAX_LIMITS["toe_spread_m"])
    return failures


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def load_font(size: int) -> ImageFont.ImageFont:
    candidates = [
        "/System/Library/Fonts/Menlo.ttc",
        "/System/Library/Fonts/Supplemental/Menlo.ttc",
        "/System/Library/Fonts/SFNSMono.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ]
    for cand in candidates:
        p = Path(cand)
        if p.is_file():
            try:
                return ImageFont.truetype(str(p), size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def assemble_foot_closeups(
    frames_dir: Path,
    manifest: dict[str, Any],
    out_closeups: Path,
    tile_width: int = 640,
    quality: int = 88,
    contact_failures: list[str] | None = None,
) -> dict[str, Any] | None:
    closeups = manifest.get("foot_closeups") or []
    if not closeups:
        return None
    src_w, src_h = manifest["frame_size_px"]
    tile_h = round(tile_width * src_h / src_w)
    cols = len(closeups)
    gap = 8
    caption_h = 64
    header_h = 58
    pad = 10
    sheet_w = pad * 2 + cols * tile_width + (cols - 1) * gap
    sheet_h = pad * 2 + header_h + tile_h + caption_h
    if max(sheet_w, sheet_h) > 2000:
        raise ValueError(f"foot close-up strip {sheet_w}x{sheet_h} exceeds 2000 px limit")

    sheet = Image.new("RGB", (sheet_w, sheet_h), (18, 20, 24))
    draw = ImageDraw.Draw(sheet)
    title_font = load_font(17)
    sub_font = load_font(13)
    cap_font = load_font(12)

    commit = manifest.get("commit", "UNKNOWN")
    host = manifest.get("host", "leehowpc")
    backend = manifest.get("backend", "dx12")
    fsum = manifest.get("foot_contact_summary_t05_t15", {})
    title = "GROUND CONTACT LOW-CAMERA FOOT CLOSE-UPS (t=05s, 09s, 14s)"
    if contact_failures:
        title += "  |  CONTACT LIMITS FAILED"
    draw.text(
        (pad + 4, pad + 4),
        title,
        fill=(242, 246, 252),
        font=title_font,
    )
    draw.text(
        (pad + 4, pad + 30),
        (
            f"commit={commit}  host={host}  backend={backend}  t=5..15 planted max: "
            f"gap L={fsum.get('left_max_gap_m', 0):.4f}m R={fsum.get('right_max_gap_m', 0):.4f}m  "
            f"pen L={fsum.get('left_max_penetration_m', 0):.4f}m R={fsum.get('right_max_penetration_m', 0):.4f}m  "
            f"slide L={fsum.get('left_max_slide_m', 0):.4f}m R={fsum.get('right_max_slide_m', 0):.4f}m"
        ),
        fill=(176, 186, 200),
        font=sub_font,
    )

    records: list[dict[str, Any]] = []
    for idx, entry in enumerate(closeups):
        fpath = frames_dir / entry["file"]
        with Image.open(fpath) as im:
            tile = im.convert("RGB").resize((tile_width, tile_h), Image.Resampling.LANCZOS)
        x0 = pad + idx * (tile_width + gap)
        y0 = pad + header_h
        sheet.paste(tile, (x0, y0))
        draw.rectangle([x0, y0 + tile_h, x0 + tile_width - 1, y0 + tile_h + caption_h - 1], fill=(26, 29, 35))
        draw.rectangle([x0, y0 + tile_h, x0 + 5, y0 + tile_h + caption_h - 1], fill=(110, 230, 145))
        lf = entry["left_foot"]
        rf = entry["right_foot"]
        line1 = f"{entry['label']}  |  slide vs t=5: L={entry['left_slide_vs_t05_m']:.4f}m  R={entry['right_slide_vs_t05_m']:.4f}m"
        line2 = (
            f"L min_y={lf['min_mesh_y_m']:+.4f}m (gap={lf['gap_m']:.4f} pen={lf['penetration_m']:.4f})  "
            f"R min_y={rf['min_mesh_y_m']:+.4f}m (gap={rf['gap_m']:.4f} pen={rf['penetration_m']:.4f})"
        )
        draw.text((x0 + 10, y0 + tile_h + 5), line1, fill=(130, 240, 165), font=cap_font)
        draw.text((x0 + 10, y0 + tile_h + 24), line2, fill=(215, 222, 232), font=cap_font)
        toe_heights = {
            side: [round(y, 4) for y in foot.get("toe_min_y_m", [])]
            for side, foot in (("left", lf), ("right", rf))
        }
        toe_caption = "  ".join(
            f"{side[0].upper()} [{', '.join(f'{y:+.3f}' for y in heights)}]"
            for side, heights in toe_heights.items()
            if heights
        )
        if toe_caption:
            draw.text((x0 + 10, y0 + tile_h + 43), f"toe min Y (m)  {toe_caption}", fill=(215, 222, 232), font=cap_font)
        records.append({
            "file": entry["file"],
            "time_s": entry["time_s"],
            "label": entry["label"],
            "left_min_mesh_y_m": round(float(lf["min_mesh_y_m"]), 4),
            "left_gap_m": round(float(lf["gap_m"]), 4),
            "left_penetration_m": round(float(lf["penetration_m"]), 4),
            "left_slide_vs_t05_m": round(float(entry["left_slide_vs_t05_m"]), 4),
            "right_min_mesh_y_m": round(float(rf["min_mesh_y_m"]), 4),
            "right_gap_m": round(float(rf["gap_m"]), 4),
            "right_penetration_m": round(float(rf["penetration_m"]), 4),
            "right_slide_vs_t05_m": round(float(entry["right_slide_vs_t05_m"]), 4),
            "toe_min_y_m": toe_heights,
            "sha256": sha256_file(fpath),
        })

    out_closeups.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_closeups, format="JPEG", quality=quality, optimize=True)
    return {
        "file": out_closeups.name,
        "size_px": [sheet_w, sheet_h],
        "jpeg_quality": quality,
        "bytes": out_closeups.stat().st_size,
        "sha256": sha256_file(out_closeups),
        "samples": records,
    }


def assemble_sheet(
    frames_dir: Path,
    out_sheet: Path,
    out_summary: Path | None,
    out_foot_closeups: Path | None = None,
    cols: int = 4,
    tile_width: int = 480,
    quality: int = 88,
    min_visible: float = 0.50,
    job_id: str | None = None,
    request_id: str | None = None,
    desk_result_rel: str | None = None,
    clip_paths: list[Path] | None = None,
    require_planted_contact: bool = False,
) -> dict[str, Any]:
    manifest_path = frames_dir / "frames_manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    frames = manifest["frames"]
    if not frames:
        raise ValueError(f"no frames in {manifest_path}")

    low_vis = [
        (f["index"], f["time_s"], f["tag"], f["subject_visible_fraction"])
        for f in frames
        if float(f.get("subject_visible_fraction", 0.0)) < min_visible
    ]
    if low_vis:
        raise RuntimeError(
            f"subject visibility below {min_visible:.2f} on frames: {low_vis}"
        )

    contact_failures = None
    if manifest.get("foot_closeups") or require_planted_contact:
        contact_failures = foot_contact_failures(manifest)
    if require_planted_contact and [f.get("time_s") for f in frames] != list(range(20)):
        raise RuntimeError("0105 contact sheet requires t=0..19 s in order")
    if require_planted_contact and contact_failures:
        raise RuntimeError("planted-contact review failed:\n  " + "\n  ".join(contact_failures))

    src_w, src_h = manifest["frame_size_px"]
    tile_h = round(tile_width * src_h / src_w)
    rows = (len(frames) + cols - 1) // cols

    gap = 6
    caption_h = 26
    header_h = 62
    pad = 10

    sheet_w = pad * 2 + cols * tile_width + (cols - 1) * gap
    sheet_h = pad * 2 + header_h + rows * (tile_h + caption_h) + (rows - 1) * gap
    if max(sheet_w, sheet_h) > 2000:
        raise ValueError(
            f"sheet dimensions {sheet_w}x{sheet_h} exceed 2000 px long-edge limit"
        )

    sheet = Image.new("RGB", (sheet_w, sheet_h), (18, 20, 24))
    draw = ImageDraw.Draw(sheet)
    title_font = load_font(18)
    sub_font = load_font(13)
    cap_font = load_font(12)
    cap_font_compact = load_font(11)

    commit = manifest.get("commit", "UNKNOWN")
    host = manifest.get("host", "leehowpc")
    backend = manifest.get("backend", "dx12")
    light = manifest.get("light", {})
    title = (
        f"DRAGON PERCH ACTS 1 FPS CONTACT SHEET  |  LAND / CROUCH / HEAD SCRATCH / TAKE OFF"
    )
    subtitle = (
        f"commit={commit}  host={host}  backend={backend}  "
        f"light=1014 (front-left {light.get('key_azimuth_deg', 60):.0f} deg, "
        f"elev {light.get('sun_elevation_deg', 35):.0f} deg, "
        f"{light.get('effective_sun_cct_k', 5164):.0f} K, EV100 {light.get('ev100', 14.01):.2f})  "
        f"stage=castle-bldg donjon"
    )
    draw.text((pad + 4, pad + 4), title, fill=(242, 246, 252), font=title_font)
    draw.text((pad + 4, pad + 32), subtitle, fill=(176, 186, 200), font=sub_font)

    frame_hashes: list[dict[str, Any]] = []
    for idx, entry in enumerate(frames):
        fpath = frames_dir / entry["file"]
        with Image.open(fpath) as im:
            rgb = im.convert("RGB")
            tile = rgb.resize((tile_width, tile_h), Image.Resampling.LANCZOS)

        r, c = divmod(idx, cols)
        x0 = pad + c * (tile_width + gap)
        y0 = pad + header_h + r * (tile_h + caption_h + gap)
        sheet.paste(tile, (x0, y0))

        phase = str(entry.get("phase", "perch"))
        color = PHASE_COLORS.get(phase, (215, 220, 230))
        draw.rectangle([x0, y0 + tile_h, x0 + tile_width - 1, y0 + tile_h + caption_h - 1], fill=(26, 29, 35))
        draw.rectangle([x0, y0 + tile_h, x0 + 5, y0 + tile_h + caption_h - 1], fill=color)

        t = float(entry["time_s"])
        tag = str(entry.get("tag", ""))
        vis = float(entry.get("subject_visible_fraction", 1.0)) * 100.0
        contact_badge = " [CLAW]" if entry.get("claw_contact") else ""
        cam_badge = " [CAM]" if entry.get("camera") == "scratch_profile" else ""
        label = f"t={t:02.0f}s  {phase.upper()} · {tag}{contact_badge}{cam_badge}  (vis {vis:.0f}%)"
        chosen_font = cap_font_compact if len(label) > 54 else cap_font
        draw.text((x0 + 10, y0 + tile_h + 6), label, fill=color, font=chosen_font)

        frame_hashes.append({
            "index": idx,
            "file": entry["file"],
            "time_s": t,
            "phase": phase,
            "tag": tag,
            "camera": entry.get("camera", "base"),
            "subject_visible_fraction": round(float(entry["subject_visible_fraction"]), 4),
            "bbox_width_frac": round(float(entry.get("bbox_width_frac", 0.0)), 4),
            "bbox_height_frac": round(float(entry.get("bbox_height_frac", 0.0)), 4),
            "claw_contact": bool(entry.get("claw_contact", False)),
            "sha256": sha256_file(fpath),
        })

    out_sheet.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(out_sheet, format="JPEG", quality=quality, optimize=True)

    foot_closeups_info = None
    if out_foot_closeups is not None:
        foot_closeups_info = assemble_foot_closeups(
            frames_dir=frames_dir,
            manifest=manifest,
            out_closeups=out_foot_closeups,
            quality=quality,
            contact_failures=contact_failures,
        )

    min_vis_obs = min(f["subject_visible_fraction"] for f in frame_hashes)
    summary: dict[str, Any] = {
        "schema": "agf-perch-contact-sheet-summary/0.2",
        "commit": commit,
        "host": host,
        "backend": backend,
        "adapter": manifest.get("adapter"),
        "driver": manifest.get("driver"),
        "job_id": job_id,
        "request_id": request_id,
        "desk_result": desk_result_rel,
        "fps": manifest.get("fps", 1.0),
        "frame_count": len(frame_hashes),
        "grid": {"cols": cols, "rows": rows, "tile_px": [tile_width, tile_h]},
        "stage": manifest.get("stage"),
        "light_preset": manifest.get("light_preset"),
        "light": light,
        "sole_pad_m": manifest.get("sole_pad_m"),
        "jaw_detected": manifest.get("jaw_detected"),
        "has_eyelids": manifest.get("has_eyelids"),
        "min_subject_visible_fraction": min_vis_obs,
        "subject_visible_gate_min": min_visible,
        "subject_visible_gate_pass": min_vis_obs >= min_visible,
        "contact_sheet": {
            "file": out_sheet.name,
            "size_px": [sheet_w, sheet_h],
            "jpeg_quality": quality,
            "bytes": out_sheet.stat().st_size,
            "sha256": sha256_file(out_sheet),
        },
        "foot_contact_summary_t05_t15": manifest.get("foot_contact_summary_t05_t15"),
        "planted_contact_gate": None if contact_failures is None else {
            "pass": not contact_failures,
            "failures": contact_failures,
        },
        "foot_closeups_strip": foot_closeups_info,
        "frames_manifest_sha256": sha256_file(manifest_path),
        "clips_sha256": {
            p.name: sha256_file(p) for p in (clip_paths or []) if p.is_file()
        },
        "frames": frame_hashes,
    }
    if out_summary is not None:
        out_summary.parent.mkdir(parents=True, exist_ok=True)
        out_summary.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return summary


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--frames-dir", type=Path, required=True)
    ap.add_argument("--out-sheet", type=Path, required=True)
    ap.add_argument("--out-summary", type=Path, required=True)
    ap.add_argument("--out-foot-closeups", type=Path, default=None)
    ap.add_argument("--require-planted-contact", action="store_true", help="reject sheets that fail 0105 planted-contact limits")
    ap.add_argument("--cols", type=int, default=4)
    ap.add_argument("--tile-width", type=int, default=480)
    ap.add_argument("--quality", type=int, default=88)
    ap.add_argument("--job-id", type=str, default=None)
    ap.add_argument("--request-id", type=str, default=None)
    ap.add_argument("--desk-result", type=str, default=None)
    ap.add_argument("--clip", type=Path, action="append", default=[])
    args = ap.parse_args()

    summary = assemble_sheet(
        frames_dir=args.frames_dir,
        out_sheet=args.out_sheet,
        out_summary=args.out_summary,
        out_foot_closeups=args.out_foot_closeups,
        cols=args.cols,
        tile_width=args.tile_width,
        quality=args.quality,
        job_id=args.job_id,
        request_id=args.request_id,
        desk_result_rel=args.desk_result,
        clip_paths=args.clip,
        require_planted_contact=args.require_planted_contact,
    )
    print(
        f"assembled {args.out_sheet} ({summary['contact_sheet']['size_px'][0]}x"
        f"{summary['contact_sheet']['size_px'][1]}, sha256={summary['contact_sheet']['sha256'][:12]}, "
        f"min_vis={summary['min_subject_visible_fraction']:.3f})"
    )


if __name__ == "__main__":
    main()
