#!/usr/bin/env python3
"""Side-by-side before/after review sheet for DRAGON-PERCH-ACTS frames (Mac, Pillow).

Each row shows the same camera/time from two runs; every cell is stamped with its run label
(request, commit, host, backend). Output long edge <= 2000 px, JPEG q=88.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


def font(size: int):
    for c in ["/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Supplemental/Menlo.ttc"]:
        try:
            return ImageFont.truetype(c, size)
        except OSError:
            pass
    return ImageFont.load_default()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--before-dir", type=Path, required=True)
    ap.add_argument("--after-dir", type=Path, required=True)
    ap.add_argument("--before-label", required=True)
    ap.add_argument("--after-label", required=True)
    ap.add_argument("--files", nargs="+", required=True)
    ap.add_argument("--title", required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--cell-width", type=int, default=960)
    args = ap.parse_args()

    rows = []
    for name in args.files:
        a = Image.open(args.before_dir / name).convert("RGB")
        b = Image.open(args.after_dir / name).convert("RGB")
        rows.append((name, a, b))
    cw = args.cell_width
    ch = int(round(rows[0][1].height * cw / rows[0][1].width))
    head = 44
    W, H = 2 * cw + 12, head + len(rows) * (ch + 6)
    sheet = Image.new("RGB", (W, H), (18, 20, 24))
    d = ImageDraw.Draw(sheet)
    d.text((10, 10), args.title, fill=(235, 235, 235), font=font(20))
    f = font(16)
    for r, (name, a, b) in enumerate(rows):
        y = head + r * (ch + 6)
        for c, (img, lab) in enumerate([(a, args.before_label), (b, args.after_label)]):
            x = c * (cw + 12)
            sheet.paste(img.resize((cw, ch), Image.LANCZOS), (x, y))
            txt = f"{'BEFORE' if c == 0 else 'AFTER'} {lab} | {name}"
            tw = d.textlength(txt, font=f)
            d.rectangle([x + 6, y + 6, x + 14 + tw, y + 30], fill=(0, 0, 0))
            d.text((x + 10, y + 9), txt, fill=(255, 225, 120) if c == 0 else (140, 235, 160), font=f)
    scale = min(1.0, 2000 / max(W, H))
    if scale < 1.0:
        sheet = sheet.resize((int(W * scale), int(H * scale)), Image.LANCZOS)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    sheet.save(args.out, quality=88)
    h = hashlib.sha256(args.out.read_bytes()).hexdigest()
    print(json.dumps({"out": str(args.out), "size": sheet.size, "sha256": h}))


if __name__ == "__main__":
    main()
