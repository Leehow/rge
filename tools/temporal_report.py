#!/usr/bin/env python3
"""Evidence for the temporal stage (docs/08 §8.3c, R-5a) from `agf scene-gate` rounds.

Subcommands (all paths explicit; nothing here renders):

  vs-reference ROUND_DIR
      ROUND_DIR/vs-reference.jpg: the three target-reference panels (left) next to the
      round's hero shots (right), 800x450 each, as in earlier rounds.

  crops OUT.jpg LABEL=DIR [LABEL=DIR ...]
      Side-by-side 2x crops (foliage, roof edge, water, ...) of the same hero shots from
      several rounds, one column per round.

  metrics OUT.json REFERENCE_DIR LABEL=DIR [LABEL=DIR ...]
      SSIM (luma, 11x11 Gaussian, sigma 1.5) and mean CIE76 delta E (Lab) of each round's
      hero shots against REFERENCE_DIR (resized to the round's size with a box filter in
      linear light when larger, e.g. a 2x supersampled render).

  strip OUT.jpg CAMERA LABEL=DIR [LABEL=DIR ...]
      One row per round: DIR/CAMERA.jpg followed by DIR/seq/CAMERA_01..NN.jpg cropped to
      the camera's motion region, plus a per-frame mean abs difference against the first
      round's frames (the no-temporal reference) written next to OUT as JSON.

Needs Pillow and numpy.
"""
import json
import os
import sys

import numpy as np
from PIL import Image, ImageDraw

HEROES = ["hero_alley", "hero_castle", "hero_lakeside"]
ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
REFERENCE = os.path.join(ROOT, "docs/research/reference/target-reference.png")
# Panels of the target reference (alley, castle over water, lakeside), pixel boxes.
REF_PANELS = [(10, 30, 1152, 1082), (1158, 30, 1920, 552), (1158, 560, 1920, 1082)]

# Crop regions as fractions of the frame: (label, camera, (x0, y0, x1, y1)).
CROPS = [
    ("foliage", "hero_lakeside", (0.47, 0.02, 0.62, 0.22)),
    ("roof edge", "hero_lakeside", (0.30, 0.20, 0.45, 0.40)),
    ("water", "hero_lakeside", (0.30, 0.70, 0.45, 0.90)),
    ("castle spires", "hero_castle", (0.40, 0.10, 0.55, 0.30)),
    ("autumn foliage", "hero_castle", (0.10, 0.50, 0.25, 0.70)),
    ("eave + cloth", "hero_alley", (0.30, 0.10, 0.45, 0.30)),
]
# Motion regions for the sequence strips (fractions).
MOTION = {
    "windmill_lane": (0.30, 0.0, 0.70, 0.45),
    "hero_lakeside": (0.0, 0.30, 0.45, 0.70),
}


def center_crop(img, aspect):
    w, h = img.size
    if w / h > aspect:
        nw = int(h * aspect)
        x = (w - nw) // 2
        return img.crop((x, 0, x + nw, h))
    nh = int(w / aspect)
    y = (h - nh) // 2
    return img.crop((0, y, w, y + nh))


def vs_reference(round_dir):
    ref = Image.open(REFERENCE).convert("RGB")
    out = Image.new("RGB", (1600, 1350), (20, 20, 20))
    for i, (box, name) in enumerate(zip(REF_PANELS, HEROES)):
        panel = center_crop(ref.crop(box), 16 / 9).resize((800, 450), Image.LANCZOS)
        ours = Image.open(os.path.join(round_dir, name + ".jpg")).convert("RGB")
        out.paste(panel, (0, i * 450))
        out.paste(ours.resize((800, 450), Image.LANCZOS), (800, i * 450))
    path = os.path.join(round_dir, "vs-reference.jpg")
    out.save(path, quality=90)
    print("wrote", path)


def frac_box(size, f):
    w, h = size
    return (int(f[0] * w), int(f[1] * h), int(f[2] * w), int(f[3] * h))


def crops(out_path, rounds):
    cell = 2  # zoom
    rows = []
    for label, cam, f in CROPS:
        row = []
        for _, d in rounds:
            img = Image.open(os.path.join(d, cam + ".jpg")).convert("RGB")
            c = img.crop(frac_box(img.size, f))
            row.append(c.resize((c.width * cell, c.height * cell), Image.NEAREST))
        rows.append((label, cam, row))
    cw = max(c.width for _, _, r in rows for c in r)
    ch = max(c.height for _, _, r in rows for c in r)
    head = 28
    sheet = Image.new("RGB", (cw * len(rounds), head + (ch + head) * len(rows)), (16, 16, 16))
    draw = ImageDraw.Draw(sheet)
    for i, (name, _) in enumerate(rounds):
        draw.text((i * cw + 8, 8), name, fill=(240, 240, 240))
    for r, (label, cam, row) in enumerate(rows):
        y = head + r * (ch + head)
        draw.text((8, y + 6), f"{label} ({cam})", fill=(200, 200, 120))
        for i, c in enumerate(row):
            sheet.paste(c, (i * cw, y + head))
    sheet.save(out_path, quality=90)
    print("wrote", out_path)


def to_linear(a):
    a = a / 255.0
    return np.where(a <= 0.04045, a / 12.92, ((a + 0.055) / 1.055) ** 2.4)


def to_srgb(a):
    a = np.clip(a, 0, 1)
    return np.where(a <= 0.0031308, a * 12.92, 1.055 * a ** (1 / 2.4) - 0.055) * 255.0


def load(path, size=None):
    img = np.asarray(Image.open(path).convert("RGB"), dtype=np.float64)
    if size is not None and (img.shape[1], img.shape[0]) != tuple(size):
        k = img.shape[1] // size[0]
        assert k * size[0] == img.shape[1] and k * size[1] == img.shape[0], "integer factor"
        lin = to_linear(img).reshape(size[1], k, size[0], k, 3).mean(axis=(1, 3))
        img = to_srgb(lin)
    return img


def gaussian_filter(a, sigma=1.5, radius=5):
    x = np.arange(-radius, radius + 1)
    k = np.exp(-(x * x) / (2 * sigma * sigma))
    k /= k.sum()
    pad = np.pad(a, radius, mode="reflect")
    tmp = sum(k[i] * pad[:, i:i + a.shape[1]] for i in range(len(k)))
    out = sum(k[i] * tmp[i:i + a.shape[0], :] for i in range(len(k)))
    return out


def ssim(a, b):
    ya = a @ np.array([0.299, 0.587, 0.114])
    yb = b @ np.array([0.299, 0.587, 0.114])
    c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
    mu_a, mu_b = gaussian_filter(ya), gaussian_filter(yb)
    saa = gaussian_filter(ya * ya) - mu_a * mu_a
    sbb = gaussian_filter(yb * yb) - mu_b * mu_b
    sab = gaussian_filter(ya * yb) - mu_a * mu_b
    m = ((2 * mu_a * mu_b + c1) * (2 * sab + c2)) / ((mu_a ** 2 + mu_b ** 2 + c1) * (saa + sbb + c2))
    return float(m.mean())


def to_lab(rgb):
    lin = to_linear(rgb)
    m = np.array([[0.4124, 0.3576, 0.1805], [0.2126, 0.7152, 0.0722], [0.0193, 0.1192, 0.9505]])
    xyz = lin @ m.T / np.array([0.95047, 1.0, 1.08883])
    f = np.where(xyz > 216 / 24389, np.cbrt(xyz), (24389 / 27 * xyz + 16) / 116)
    return np.stack([116 * f[..., 1] - 16, 500 * (f[..., 0] - f[..., 1]), 200 * (f[..., 1] - f[..., 2])], -1)


def delta_e(a, b):
    return float(np.sqrt(((to_lab(a) - to_lab(b)) ** 2).sum(-1)).mean())


def metrics(out_path, ref_dir, rounds):
    result = {"reference": ref_dir, "metric": "SSIM on luma (11x11 Gaussian, sigma 1.5); mean CIE76 dE in Lab", "rounds": {}}
    for label, d in rounds:
        per = {}
        for cam in HEROES:
            p = os.path.join(d, cam + ".jpg")
            if not os.path.exists(p):
                continue
            img = load(p)
            ref = load(os.path.join(ref_dir, cam + ".jpg"), (img.shape[1], img.shape[0]))
            per[cam] = {"ssim": round(ssim(img, ref), 4), "delta_e": round(delta_e(img, ref), 3)}
            print(label, cam, per[cam])
        result["rounds"][label] = per
    with open(out_path, "w") as f:
        json.dump(result, f, indent=1)
    print("wrote", out_path)


def strip(out_path, cam, rounds):
    f = MOTION.get(cam, (0.0, 0.0, 1.0, 1.0))
    seqs = []
    for label, d in rounds:
        names = sorted(n for n in os.listdir(os.path.join(d, "seq")) if n.startswith(cam + "_"))
        seqs.append((label, [os.path.join(d, "seq", n) for n in names]))
    n = min(len(s) for _, s in seqs)
    tiles = []
    for label, paths in seqs:
        row = []
        for p in paths[:n]:
            img = Image.open(p).convert("RGB")
            c = img.crop(frac_box(img.size, f))
            row.append(c.resize((c.width // 2, c.height // 2), Image.LANCZOS))
        tiles.append((label, row))
    tw, th = tiles[0][1][0].size
    head = 24
    sheet = Image.new("RGB", (tw * n, (th + head) * len(tiles)), (16, 16, 16))
    draw = ImageDraw.Draw(sheet)
    for r, (label, row) in enumerate(tiles):
        y = r * (th + head)
        draw.text((8, y + 5), f"{label}: {cam} frames 1..{n}", fill=(230, 230, 230))
        for i, t in enumerate(row):
            sheet.paste(t, (i * tw, y + head))
    sheet.save(out_path, quality=90)
    # Lag against the first round (no temporal): mean abs difference per frame in the region.
    base = seqs[0][1]
    lag = {}
    for label, paths in seqs[1:]:
        vals = []
        for a, b in zip(base[:n], paths[:n]):
            ia = np.asarray(Image.open(a).convert("RGB").crop(frac_box(Image.open(a).size, f)), dtype=np.float64)
            ib = np.asarray(Image.open(b).convert("RGB").crop(frac_box(Image.open(b).size, f)), dtype=np.float64)
            if ia.shape != ib.shape:
                continue
            vals.append(round(float(np.abs(ia - ib).mean()), 2))
        lag[label] = vals
    with open(os.path.splitext(out_path)[0] + ".json", "w") as fjs:
        json.dump({"camera": cam, "region": f, "mean_abs_diff_vs_" + seqs[0][0]: lag}, fjs, indent=1)
    print("wrote", out_path, lag)


def pairs(args):
    return [tuple(a.split("=", 1)) for a in args]


if __name__ == "__main__":
    cmd, rest = sys.argv[1], sys.argv[2:]
    if cmd == "vs-reference":
        vs_reference(rest[0])
    elif cmd == "crops":
        crops(rest[0], pairs(rest[1:]))
    elif cmd == "metrics":
        metrics(rest[0], rest[1], pairs(rest[2:]))
    elif cmd == "strip":
        strip(rest[0], rest[1], pairs(rest[2:]))
    else:
        sys.exit(__doc__)
