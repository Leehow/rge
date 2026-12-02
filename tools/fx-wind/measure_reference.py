#!/usr/bin/env python3
"""Measure apparent motion in fixed-view B1/B2 reference clips (no rendering)."""
import argparse
import hashlib
import json
from pathlib import Path

import cv2 as cv
import numpy as np
from PIL import Image, ImageDraw

FPS = 24
SIZE = (1280, 720)
GRASS = [(224, 566, 1136, 596), (224, 608, 1136, 638), (224, 650, 1136, 680)]
# Local troughs identified on the signed horizontal flow x–t plot. These
# windows describe individual events; they do not define a clip-wide speed.
EVENTS_S = [(.75, 2.1), (2., 3.6), (1.9, 3.4)]
TIP_ROI = (224, 630, 1136, 703)
SMOKE = (389, 409, 550, 539)
SOURCE = (383, 459)


def crop(frame, box):
    x, y, r, b = box
    return frame[y:b, x:r]


def stats(values):
    if not len(values):
        return None
    return [round(float(x), 3) for x in np.percentile(values, [25, 50, 75])]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_clip(path, anchor):
    cap = cv.VideoCapture(str(path))
    if not np.isclose(cap.get(cv.CAP_PROP_FPS), FPS):
        raise ValueError("Expected 24 fps")
    gray, rgb, shifts, responses = [], [], [], []
    x, y, r, b = anchor
    window = cv.createHanningWindow((r - x, b - y), cv.CV_32F)
    for i in range(5 * FPS + 1):
        ok, frame = cap.read()
        if not ok or frame.shape[:2] != SIZE[::-1]:
            raise ValueError(f"Missing or wrong-sized frame {i}")
        g = cv.cvtColor(frame, cv.COLOR_BGR2GRAY)
        patch = crop(g, anchor).astype(np.float32)
        if i == 0:
            first = patch.copy()
        (dx, dy), response = cv.phaseCorrelate(first.copy(), patch, window)
        shifts.append([dx, dy])
        responses.append(response)
        matrix = np.float32([[1, 0, -dx], [0, 1, -dy]])
        gray.append(cv.warpAffine(g, matrix, SIZE, borderMode=cv.BORDER_REPLICATE))
        if i in (0, 60, 120):
            rgb.append(cv.warpAffine(frame, matrix, SIZE, borderMode=cv.BORDER_REPLICATE))
    cap.release()
    if min(responses) < 0.3 or np.max(np.abs(shifts)) > 12:
        raise ValueError("Fixed-view registration failed quality checks")
    return gray, rgb, {
        "sha256": digest(path), "size_px": list(SIZE), "fps": FPS, "frames": len(gray),
        "registered_window_s": [0, 5], "anchor_xyxy": list(anchor),
        "shift_max_abs_px": np.max(np.abs(shifts), axis=0).round(3).tolist(),
        "registration_response_min": round(min(responses), 3),
    }


def dense(a, b, window):
    return cv.calcOpticalFlowFarneback(a, b, None, .5, 3, window, 3, 5, 1.2, 0)


def corr(a, b):
    a = a - a.mean(axis=-1, keepdims=True)
    b = b - b.mean(axis=-1, keepdims=True)
    return float(np.sum(a * b) / max(1e-12, np.sqrt(np.sum(a*a) * np.sum(b*b))))


def propagation(profile):
    # Remove persistent columns, then measure travel of the flow envelope,
    # not the velocity of the grass texture used to build that envelope.
    profile = profile - np.median(profile, axis=0)
    profile = cv.GaussianBlur(profile, (0, 0), sigmaX=10, sigmaY=1)
    margin = 120
    lag_rows = []
    for dt in (3, 6, 9, 12):
        dx = max(range(-margin, margin + 1, 3), key=lambda s: corr(
            profile[:-dt, margin:-margin], profile[dt:, margin+s:profile.shape[1]-margin+s]))
        peak = corr(profile[:-dt, margin:-margin],
                    profile[dt:, margin+dx:profile.shape[1]-margin+dx])
        lag_rows.append({"lag_frames": dt, "dx_px": dx, "r": round(peak, 3),
                         "at_search_boundary": abs(dx) == margin})
    # Spatial autocorrelation of the same flow envelope. A positive local
    # maximum beyond the zero-lag lobe indicates recurrent band spacing.
    rs = np.array([corr(profile[:, :profile.shape[1]-d], profile[:, d:])
                   for d in range(321)])
    peaks = [d for d in range(41, 320) if rs[d-1] < rs[d] >= rs[d+1] and rs[d] > 0]
    return lag_rows, [{"dx_px": d, "r": round(float(rs[d]), 3)} for d in peaks]


def trough_arrival(profile, x, bounds):
    n_bins = 12
    start, end = (round(t * FPS) for t in bounds)
    profile = profile - np.median(profile, axis=0)
    profile = cv.GaussianBlur(profile, (0, 0), 10, 1.5)
    parts = np.array_split(profile, n_bins, axis=1)
    centers = x + np.cumsum([p.shape[1] for p in parts]) - np.array([p.shape[1]/2 for p in parts])
    bins = np.array([p.mean(axis=1) for p in parts])
    local = np.argmin(bins[:, start:end], axis=1)
    times = (local + start + .5) / FPS
    slope = np.polyfit(centers, times, 1)[0]
    r = float(np.corrcoef(centers, times)[0, 1]) if np.ptp(times) else 0.
    fit_valid = abs(r) >= .8 and np.all((local > 0) & (local < end-start-1))
    return {"window_s": bounds, "bin_centers_x_px": centers.tolist(),
            "arrival_s": times.round(3).tolist(), "arrival_x_correlation_r": round(r, 3),
            "local_horizontal_front_speed_px_s": round(1/slope, 1) if fit_valid else None}


def tip_tracks(frames):
    # Short tracks only: do not integrate optical flow across appearance changes.
    x, y, r, b = TIP_ROI
    patches = [crop(g, TIP_ROI) for g in frames]
    ranges, count = [], 0
    for i in range(0, len(frames)-12, 12):
        a = patches[i]
        points = cv.goodFeaturesToTrack(a, 240, .015, 5, blockSize=3)
        if points is None:
            continue
        stable = ((points[:, 0] >= 12) & (points[:, 0] < np.array([r-x-12, b-y-12]))).all(1)
        count += int(stable.sum())
        path = [points.copy()]
        for j in range(i, i+12):
            if not np.any(stable):
                break
            moved, ok, _ = cv.calcOpticalFlowPyrLK(
                patches[j], patches[j+1], points, None, winSize=(15, 15), maxLevel=1)
            back, ok2, _ = cv.calcOpticalFlowPyrLK(
                patches[j+1], patches[j], moved, None, winSize=(15, 15), maxLevel=1)
            stable &= (ok[:, 0] > 0) & (ok2[:, 0] > 0)
            stable &= np.linalg.norm(back[:, 0] - points[:, 0], axis=1) < .5
            stable &= ((moved[:, 0] >= 8) &
                       (moved[:, 0] < np.array([r-x-8, b-y-8]))).all(1)
            path.append(moved.copy())
            points = moved
        if np.any(stable):
            xy = np.stack(path)[:, stable, 0, :]
            excursion = np.linalg.norm(xy[:, None] - xy[None, :], axis=-1).max(axis=(0, 1))
            ranges.extend(excursion * .5)
    return {"roi_xyxy": TIP_ROI, "tracks": len(ranges), "initial_tracks": count,
            "window_s": .5, "texture_half_excursion_px_q25_q50_q75": stats(ranges)}


def measure_grass(frames):
    strips = []
    for (x, y, r, b), bounds in zip(GRASS, EVENTS_S):
        patches = [g[y-16:b+16, x:r] for g in frames]
        flows = (dense(a, b_, 17)[16:-16] for a, b_ in zip(patches, patches[1:]))
        profiles = [(np.linalg.norm(uv, axis=-1).mean(axis=0), uv[..., 0].mean(axis=0))
                    for uv in flows]
        strength, signed_u = np.array(profiles).transpose(1, 0, 2)
        lags, peaks = propagation(strength)
        strips.append({"roi_xyxy": [x, y, r, b], "lag_matches": lags,
                       "spatial_peaks": peaks,
                       "signed_trough_arrival": [
                           trough_arrival(signed_u, x, bounds),
                           trough_arrival(signed_u, x, (bounds[0]-.2, bounds[1]+.2)),
                       ]})
    return {"strips": strips, "clip_wide_horizontal_front_speed_px_s": None,
            "resolved_horizontal_wavelength_px": None,
            "grass_tip_texture_proxy": tip_tracks(frames)}


def measure_smoke(frames, threshold):
    # Fixed chimney crop: exclude the castle flag and the ground.
    padded = (SMOKE[0]-12, SMOKE[1]-12, SMOKE[2]+12, SMOKE[3]+12)
    gray = np.array([crop(g, padded) for g in frames])
    bg = np.percentile(gray, 15, axis=0)
    weight = np.maximum(gray - bg - threshold, 0).astype(np.float32)
    # Suppress isolated edge/codec outliers.
    mask = np.array([cv.morphologyEx((w > 0).astype(np.uint8), cv.MORPH_OPEN,
                                     np.ones((3, 3), np.uint8)).astype(bool) for w in weight])
    weight *= mask
    yy, xx = np.indices(bg.shape, dtype=np.float32)
    x, y = xx + padded[0] - SOURCE[0], yy + padded[1] - SOURCE[1]
    inside = ((xx >= 12) & (xx < bg.shape[1]-12) & (yy >= 12) & (yy < bg.shape[0]-12))
    near = inside & (x >= 12) & (x < 40)
    far = inside & (x >= 65) & (x < 100)
    angles, widths, rise, horizontal = [], [], [], []
    for w in weight:
        if (w * inside).sum() < 300:
            continue
        # Geometric lean relative to image vertical (90 degrees = level).
        a = np.arctan2(np.sum(w * inside * x), -np.sum(w * inside * y))
        angles.append(np.degrees(a))
        perp = x * np.cos(a) + y * np.sin(a)
        if w[near].sum() >= 120 and w[far].sum() >= 120:
            widths.append([np.sqrt(np.average((perp[s] - np.average(perp[s], weights=w[s]))**2,
                                              weights=w[s])) for s in (near, far)])
    # Positive brightness residual only defines support; track actual image
    # texture within it, checking both mask persistence and reverse consistency.
    for i in range(len(gray)-2):
        a, b = gray[i], gray[i+2]
        ab, ba = dense(a, b, 17), dense(b, a, 17)
        dest = np.dstack([xx, yy]) + ab
        reverse = cv.remap(ba, dest, None, cv.INTER_LINEAR)
        persists = cv.remap(weight[i+2], dest, None, cv.INTER_LINEAR) > 0
        eig = cv.cornerMinEigenVal(a, 7)
        keep = (inside & (weight[i] > 0) & persists &
                (np.linalg.norm(ab + reverse, axis=-1) < .65) & (eig > 1e-5))
        if keep.sum() >= 50:
            rise.append(-np.median(ab[:, :, 1][keep]) * FPS/2)
            horizontal.append(np.median(ab[:, :, 0][keep]) * FPS/2)
    widths = np.array(widths).reshape(-1, 2)
    return {
        "roi_xyxy": SMOKE, "chimney_xy": SOURCE, "residual_threshold_luma_levels": threshold,
        "lean_frames": len(angles), "lean_from_vertical_deg_q25_q50_q75": stats(angles),
        "flow_pairs": len(rise), "flow_lag_frames": 2,
        "vertical_velocity_px_s_q25_q50_q75": stats(rise),
        "horizontal_velocity_px_s_q25_q50_q75": stats(horizontal),
        "spread_frames_paired": len(widths),
        "spread_near_x_from_chimney_px": [12, 40], "spread_far_x_from_chimney_px": [65, 100],
        "near_transverse_sigma_px_q25_q50_q75": stats(widths[:, 0]),
        "far_transverse_sigma_px_q25_q50_q75": stats(widths[:, 1]),
        "paired_sigma_growth_px_q25_q50_q75": stats(widths[:, 1] - widths[:, 0]),
    }


def review_sheet(path, b1, b2, still, commit, job):
    im = Image.new("RGB", (1440, 770), "#131923")
    draw = ImageDraw.Draw(im)
    draw.text((18, 12), "FX-WIND 0003 | generated motion references / AGF static context (NOT a matched camera pair)", fill="white")
    assets = [(b1, (190, 535, 1160, 710), "B1 grass only | originals / local analysis | 62913220"),
              (b2, (350, 396, 566, 555), "B2 smoke only | chimney at left | 62913220")]
    for idx, (clip, box, label) in enumerate(assets):
        y = (39, 174)[idx]
        draw.text((18, y), label, fill="white")
        for j, frame in enumerate(clip):
            rgb = cv.cvtColor(crop(frame, box), cv.COLOR_BGR2RGB)
            panel = Image.fromarray(rgb)
            if idx == 0:
                panel.thumbnail((454, 146))
            else:
                panel = panel.resize((285, 210), Image.Resampling.LANCZOS)
            x = 18 + j * 475
            im.paste(panel, (x, y+18))
            draw.text((x, y+22+panel.height), f"t = {[0, 2.5, 5][j]} s", fill="white")
    panel = Image.open(still).convert("RGB")
    panel.thumbnail((456, 310))
    im.paste(panel, (18, 435))
    labels = [
        f"AGF | {commit} | leehowpc / DX12", f"Desk 011 | {job}",
        "rivervale / concept_castle | pack-free, ambient wind OFF",
        "Single frame; no matched grass or smoke motion measurements.",
        "Different view/scene from B1 and B2. Not a pixel or visual acceptance gate.",
        "B1 crops omit tree. B2 crops omit flag. Original clips not included.",
    ]
    for i, label in enumerate(labels):
        draw.text((500, 450+i*24), label, fill="white")
    im.save(path, quality=88)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("grass", "smoke", "still", "out"):
        p.add_argument(f"--{name}", required=True, type=Path)
    p.add_argument("--commit", required=True)
    p.add_argument("--job", required=True)
    args = p.parse_args()
    cv.setNumThreads(2)
    b1, b1_review, grass = read_clip(args.grass, (846, 113, 1050, 285))
    b2, b2_review, smoke = read_clip(args.smoke, (721, 150, 1010, 380))
    grass.update(measure_grass(b1))
    smoke["threshold_sensitivity"] = [measure_smoke(b2, t) for t in (8, 12, 16)]
    summary = {
        "reference_branch_commit": "62913220", "reference_kind": "generated, not ground truth",
        "opencv": cv.__version__, "numpy": np.__version__, "grass": grass, "smoke": smoke,
        "agf": {"commit": args.commit, "host": "leehowpc", "backend": "dx12",
                "job_id": args.job, "request": "011", "world": "rivervale",
                "camera": "concept_castle", "still_png_sha256": digest(args.still),
                "ambient_wind": "off", "motion": "not_run", "pack_free": True},
    }
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out/"measurements.json").write_text(json.dumps(summary, indent=2)+"\n", encoding="utf-8")
    review_sheet(args.out/"comparison.jpg", b1_review, b2_review, args.still, args.commit, args.job)


if __name__ == "__main__":
    main()
