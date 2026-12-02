#!/usr/bin/env python3
"""Pack generated cut-out and trim images into a private PBR overlay library (AGF_PBR_OVERLAY).

The images are NOT CC0 and never go into assets/: the library is written to an output directory
outside the repository (e.g. code2-support/rge/records/...). Each set gets albedo.png (RGBA for
cut-outs, colour under zero alpha dilated so mips do not bleed), a normal map (flat for cut-outs,
derived from luminance for trim sheets), an ARM map, SHA-256 per file and `generated_from`
provenance, so pbr_library accepts it as `generated-private`.

Run: python3 -I tools/pack_generated_overlay.py --src <dir with door.png ...> --out <library dir>
Needs Pillow (local tool; not used by the engine build).
"""
import argparse
import hashlib
import json
from pathlib import Path

from PIL import Image, ImageFilter

SETS = {
    # id: (source file, kind, roughness, world_size_m)
    "gx_door": ("door.png", "cutout", 0.75, 1.0),
    "gx_window": ("window.png", "cutout", 0.45, 1.0),
    "gx_shutters": ("shutters.png", "cutout", 0.75, 1.0),
    "gx_trim": ("trim.png", "trim", 0.7, 1.0),
}


def dilate(img: Image.Image) -> Image.Image:
    """Fill RGB under zero alpha with nearby colour (keeps alpha)."""
    rgba = img.convert("RGBA")
    alpha = rgba.getchannel("A")
    rgb = rgba.convert("RGB")
    filled = rgb.copy()
    mask = alpha.point(lambda a: 255 if a > 8 else 0)
    for radius in (2, 6, 16, 48):
        blurred = filled.filter(ImageFilter.GaussianBlur(radius))
        weight = mask.filter(ImageFilter.GaussianBlur(radius))
        filled = Image.composite(filled, blurred, mask)
        mask = weight.point(lambda w: 255 if w > 2 else 0)
    out = filled.convert("RGBA")
    out.putalpha(alpha)
    return out


def height_normal(img: Image.Image, strength: float) -> Image.Image:
    luma = img.convert("L").filter(ImageFilter.GaussianBlur(1.2))
    w, h = luma.size
    px = luma.load()
    out = Image.new("RGB", (w, h))
    op = out.load()
    for y in range(h):
        for x in range(w):
            dx = (px[(x + 1) % w, y] - px[(x - 1) % w, y]) / 255.0 * strength
            dy = (px[x, (y + 1) % h] - px[x, (y - 1) % h]) / 255.0 * strength
            nx, ny, nz = -dx, dy, 1.0
            n = (nx * nx + ny * ny + nz * nz) ** 0.5
            op[x, y] = tuple(int((c / n * 0.5 + 0.5) * 255) for c in (nx, ny, nz))
    return out


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--size", type=int, default=1024)
    a = ap.parse_args()
    src, out = Path(a.src), Path(a.out)
    manifest = {"schema": "rge-pbr-library/0.1", "sets": {}}
    for sid, (name, kind, rough, size_m) in SETS.items():
        img = Image.open(src / name)
        d = out / sid
        d.mkdir(parents=True, exist_ok=True)
        if kind == "cutout":
            albedo = dilate(img).resize((a.size, a.size), Image.LANCZOS)
            normal = Image.new("RGB", (8, 8), (128, 128, 255))
        else:
            albedo = img.convert("RGBA").resize((a.size, a.size), Image.LANCZOS)
            normal = height_normal(img.convert("RGB").resize((a.size // 2, a.size // 2), Image.LANCZOS), 6.0)
        albedo.save(d / "albedo.png")
        normal.save(d / "normal.png")
        Image.new("RGB", (8, 8), (255, int(rough * 255), 0)).save(d / "arm.png")
        files = {k: {"path": f"{k}.png", "sha256": sha(d / f"{k}.png")} for k in ("albedo", "normal", "arm")}
        manifest["sets"][sid] = {
            "source": "generated",
            "source_url": f"generated:{name}",
            "license": "generated-private",
            "author": "generated",
            "world_size_m": size_m,
            "roles": [],
            "files": files,
            "generated_from": {
                "input_image": str(src / name),
                "input_sha256": sha(src / name),
                "model": "Codex built-in image generation (G-TEX trial, docs/research/gentex-trial)",
                "kind": kind,
                "terms": "generated image; not CC0; keep out of the repository",
            },
        }
        print(sid, "->", d)
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
