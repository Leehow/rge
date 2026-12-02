#!/usr/bin/env python3
"""pixel_diff.py A.png B.png [--json] : exact pixel comparison of two lossless captures (8-bit RGB).

Prints identical / max and mean absolute channel difference (0-255), the share of pixels that
differ at all and by more than 1, 2 and 8 levels, and where the largest differences sit (bounding
box of pixels > 2). Used for the FXC/DXC shader-compiler equivalence check (docs/09 start-up)."""
import json
import sys

import numpy as np
from PIL import Image

a, b = sys.argv[1], sys.argv[2]
A = np.asarray(Image.open(a).convert("RGB")).astype(np.int16)
B = np.asarray(Image.open(b).convert("RGB")).astype(np.int16)
assert A.shape == B.shape, (A.shape, B.shape)
d = np.abs(A - B)
m = d.max(axis=2)
ys, xs = np.nonzero(m > 2)
r = {
    "a": a,
    "b": b,
    "size": [int(A.shape[1]), int(A.shape[0])],
    "identical": bool((d == 0).all()),
    "max_abs": int(d.max()),
    "mean_abs": round(float(d.mean()), 5),
    "pixels_differing_pct": round(100 * float((m > 0).mean()), 4),
    "pixels_gt1_pct": round(100 * float((m > 1).mean()), 4),
    "pixels_gt2_pct": round(100 * float((m > 2).mean()), 4),
    "pixels_gt8_pct": round(100 * float((m > 8).mean()), 4),
    "bbox_gt2": [int(xs.min()), int(ys.min()), int(xs.max()), int(ys.max())] if len(xs) else None,
    "signed_mean_b_minus_a": [round(float(v), 4) for v in (B - A).mean(axis=(0, 1))],
}
if "--json" in sys.argv:
    print(json.dumps(r))
else:
    for k, v in r.items():
        print(f"{k}: {v}")
