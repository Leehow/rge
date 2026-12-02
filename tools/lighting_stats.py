#!/usr/bin/env python3
"""Linear-luminance statistics of a rendered frame (or a reference image) for the lighting review.

    lighting_stats.py IMAGE [--classes CLASS_PNG] [--regions REGIONS_JSON] [--json OUT]

The image is decoded from sRGB to linear light; luminance is Rec.709 Y. Reported:

- frame median / mean / p5 / share of pure-black pixels (Y < 0.0005) and of pixels below 0.003;
- castle (subject) median, p95, p25 and the p95/p25 sun-to-shadow spread;
- sky p99 ("highlight") and median HSV saturation of the sky (display sRGB, max-min / max);
- ground median luminance and saturation.

Regions come either from the composition gate's class PNG (`<shot>-composition.png`, colours
from `composition_gate.rs`: subject red, sky light blue, ground brown, anchor yellow, foliage green)
or from a JSON file of normalised rectangles `{"subject": [[x0,y0,x1,y1], ...], "sky": [...], ...}`
for a reference image that has no class buffer (docs/research/renders/p9-castle/concept-regions.json).

This only measures images. It does not render anything and proves nothing about a backend.
"""
import argparse
import json
import sys

import numpy as np
from PIL import Image

# composition_gate.rs class colours (sRGB, shaded by depth, so match by nearest hue family).
CLASS_REF = {
    "sky": (170, 200, 235),
    "subject": (215, 70, 60),
    "anchor": (235, 195, 45),
    "foliage": (50, 130, 50),
    "ground": (120, 105, 80),
    "rock": (150, 150, 150),
}


def srgb_to_linear(a):
    a = a / 255.0
    return np.where(a <= 0.04045, a / 12.92, ((a + 0.055) / 1.055) ** 2.4)


def class_masks(png, size):
    im = Image.open(png).convert("RGB").resize(size, Image.NEAREST)
    c = np.asarray(im).astype(np.float32)
    names = list(CLASS_REF)
    refs = np.array([CLASS_REF[n] for n in names], np.float32)
    # chroma-normalised distance so depth shading does not change the class
    cn = c / np.maximum(c.sum(-1, keepdims=True), 1.0)
    rn = refs / refs.sum(-1, keepdims=True)
    d = ((cn[:, :, None, :] - rn[None, None]) ** 2).sum(-1)
    # grey vs ground: the brightness-free distance cannot separate grey rock from pale sky well,
    # so add a small absolute term
    d += ((c[:, :, None, :] - refs[None, None]) ** 2).sum(-1) * 1e-6
    k = d.argmin(-1)
    return {n: k == i for i, n in enumerate(names)}


def rect_masks(regions, size):
    w, h = size
    out = {}
    for name, rects in regions.items():
        if name.startswith("_"):
            continue
        m = np.zeros((h, w), bool)
        for x0, y0, x1, y1 in rects:
            m[int(y0 * h):int(y1 * h), int(x0 * w):int(x1 * w)] = True
        out[name] = m
    return out


def stats(image, masks):
    srgb = np.asarray(Image.open(image).convert("RGB")).astype(np.float64)
    rgb = srgb_to_linear(srgb)
    y = rgb @ np.array([0.2126, 0.7152, 0.0722])
    # display-space (sRGB) HSV saturation, the measure used in the lighting review
    mx = srgb.max(-1)
    sat = np.where(mx > 0.5, (mx - srgb.min(-1)) / np.maximum(mx, 1e-6), 0.0)
    r = {
        "image": image,
        "size": [y.shape[1], y.shape[0]],
        "frame_median": float(np.median(y)),
        "frame_mean": float(y.mean()),
        "frame_p5": float(np.percentile(y, 5)),
        "black_share": float((y < 0.0005).mean()),
        "below_0p003_share": float((y < 0.003).mean()),
    }
    if "subject" in masks and masks["subject"].any():
        s = y[masks["subject"]]
        p95, p25 = np.percentile(s, 95), np.percentile(s, 25)
        r.update(
            castle_median=float(np.median(s)),
            castle_p95=float(p95),
            castle_p25=float(p25),
            castle_spread=float(p95 / max(p25, 1e-5)),
        )
    if "sky" in masks and masks["sky"].any():
        s = y[masks["sky"]]
        r.update(
            sky_p99=float(np.percentile(s, 99)),
            sky_median=float(np.median(s)),
            sky_saturation=float(np.median(sat[masks["sky"]])),
        )
    if "ground" in masks and masks["ground"].any():
        r.update(
            ground_median=float(np.median(y[masks["ground"]])),
            ground_saturation=float(np.median(sat[masks["ground"]])),
        )
    if "foliage" in masks and masks["foliage"].any():
        r.update(foliage_median=float(np.median(y[masks["foliage"]])))
    return r


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("image")
    ap.add_argument("--classes")
    ap.add_argument("--regions")
    ap.add_argument("--json")
    a = ap.parse_args()
    size = Image.open(a.image).size
    masks = {}
    if a.classes:
        masks = class_masks(a.classes, size)
    elif a.regions:
        masks = rect_masks(json.load(open(a.regions)), size)
    r = stats(a.image, masks)
    txt = json.dumps(r, indent=1)
    if a.json:
        open(a.json, "w").write(txt + "\n")
    print(txt)


if __name__ == "__main__":
    sys.exit(main())
