#!/usr/bin/env python3
"""Albedo lint for imported (generated) models (docs/09 §7.5, LIGHT-1).

    albedo_lint.py LIBRARY_DIR [--bands examples/lighting/albedo-bands.json] [--json OUT] [--only ID,...]

LIBRARY_DIR is an `rge-model-library` directory (manifest.json + <id>/<id>.glb), for example
records/tripo/library. For every model the base-colour texture (times baseColorFactor) is decoded
to linear and measured per material family when the manifest carries `material_families` (the
family index mask `<id>_families.png`, channel R = family index, 0 = unused texels), otherwise over
the whole texture:

- linear luminance median / p5 / p95 and the share of texels below the floor (default 0.03);
- `baked_shading_ev`: spread (p90 - p10, in EV) of the family's luminance after a 1/32 box blur,
  i.e. large-scale light/dark variation in what should be a flat albedo (baked AO, sun or
  shadow from the generator). Stone that is evenly weathered stays under ~1 EV;
- the band check: families are mapped to bands by exact name in the bands file (data, no name
  guessing); unmapped families only get the floor check and are listed as `unclassified`.

Corrections belong in the world's material layer (stone_grade / tint / weathering), never in the
textures; `suggested_tint` is the scalar that would bring the family median into its band centre.
Reads files only.
"""
import argparse
import io
import json
import os
import struct
import sys

import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None


def srgb_to_linear(a):
    return np.where(a <= 0.04045, a / 12.92, ((a + 0.055) / 1.055) ** 2.4)


def glb_base_color(path):
    """(image RGB float 0..1 sRGB, factor rgba) of the first material's base colour."""
    data = open(path, "rb").read()
    magic, _version, _length = struct.unpack_from("<4sII", data, 0)
    assert magic == b"glTF", path
    off, js, binc = 12, None, None
    while off < len(data):
        clen, ctype = struct.unpack_from("<I4s", data, off)
        chunk = data[off + 8: off + 8 + clen]
        if ctype == b"JSON":
            js = json.loads(chunk)
        elif ctype == b"BIN\x00":
            binc = chunk
        off += 8 + clen
    mats = js.get("materials") or [{}]
    pbr = mats[0].get("pbrMetallicRoughness", {})
    factor = pbr.get("baseColorFactor", [1, 1, 1, 1])
    tex = pbr.get("baseColorTexture")
    if tex is None:
        return None, factor
    src = js["textures"][tex["index"]]["source"]
    img = js["images"][src]
    bv = js["bufferViews"][img["bufferView"]]
    raw = binc[bv.get("byteOffset", 0): bv.get("byteOffset", 0) + bv["byteLength"]]
    im = Image.open(io.BytesIO(raw)).convert("RGB")
    return im, factor


def box_blur_mean(lum, mask, k):
    """Mean of `lum` over `mask` in k x k blocks (NaN where a block has no masked texels)."""
    h, w = lum.shape
    h2, w2 = h // k, w // k
    l = (lum * mask)[: h2 * k, : w2 * k].reshape(h2, k, w2, k).sum((1, 3))
    m = mask[: h2 * k, : w2 * k].reshape(h2, k, w2, k).sum((1, 3))
    out = np.full(l.shape, np.nan)
    ok = m > k * k * 0.5
    out[ok] = l[ok] / m[ok]
    return out


def measure(lum, mask, floor):
    v = lum[mask]
    if v.size == 0:
        return None
    blur = box_blur_mean(lum, mask.astype(np.float64), 32)
    b = blur[~np.isnan(blur)]
    baked = float(np.log2(np.percentile(b, 90) / max(np.percentile(b, 10), 1e-5))) if b.size > 8 else None
    return {
        "texels": int(v.size),
        "median": float(np.median(v)),
        "p5": float(np.percentile(v, 5)),
        "p95": float(np.percentile(v, 95)),
        "below_floor_share": float((v < floor).mean()),
        "baked_shading_ev": baked,
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("library")
    here = os.path.dirname(os.path.abspath(__file__))
    ap.add_argument("--bands", default=os.path.join(here, "..", "examples", "lighting", "albedo-bands.json"))
    ap.add_argument("--json")
    ap.add_argument("--only")
    a = ap.parse_args()
    cfg = json.load(open(a.bands))
    floor = cfg["floor"]
    bands = cfg["bands"]
    fam_band = cfg["families"]
    man = json.load(open(os.path.join(a.library, "manifest.json")))["models"]
    only = set(a.only.split(",")) if a.only else None
    rows = []
    for mid, e in sorted(man.items()):
        if only and mid not in only:
            continue
        glb = os.path.join(a.library, mid, e.get("gltf", mid + ".glb"))
        if not os.path.exists(glb):
            rows.append({"model": mid, "status": "missing_glb"})
            continue
        im, factor = glb_base_color(glb)
        if im is None:
            rows.append({"model": mid, "status": "no_base_color_texture", "factor": factor})
            continue
        fams = (e.get("material_families") or {})
        mask_path = os.path.join(a.library, mid, fams["mask"]) if fams.get("mask") else None
        if mask_path and os.path.exists(mask_path):
            mask = np.asarray(Image.open(mask_path))[..., 0]
            im = im.resize((mask.shape[1], mask.shape[0]), Image.BILINEAR)
        else:
            im.thumbnail((1024, 1024), Image.BILINEAR)
            mask = None
        rgb = srgb_to_linear(np.asarray(im).astype(np.float64) / 255.0) * np.array(factor[:3])
        lum = rgb @ np.array([0.2126, 0.7152, 0.0722])
        out = {"model": mid, "status": "measured", "families": []}
        groups = []
        if mask is not None:
            for f in fams.get("families", []):
                groups.append((f["name"], mask == f["index"]))
        else:
            groups.append(("(whole texture)", np.ones(lum.shape, bool)))
        for name, m in groups:
            r = measure(lum, m, floor)
            if r is None:
                continue
            band_name = fam_band.get(name)
            r["family"] = name
            r["band"] = band_name or "unclassified"
            checks = {"floor": r["below_floor_share"] <= cfg["below_floor_share_max"]}
            if band_name:
                lo, hi = bands[band_name]
                checks["band"] = lo <= r["median"] <= hi
                r["suggested_tint"] = round((lo + hi) / 2 / max(r["median"], 1e-5), 3)
            if r["baked_shading_ev"] is not None:
                checks["baked_shading"] = r["baked_shading_ev"] <= cfg["baked_shading_ev_max"]
            r["checks"] = checks
            r["pass"] = all(checks.values())
            out["families"].append(r)
        rows.append(out)
    report = {"tool": "tools/albedo_lint.py", "library": os.path.abspath(a.library), "config": cfg, "models": rows}
    if a.json:
        open(a.json, "w").write(json.dumps(report, indent=1) + "\n")
    for r in rows:
        for f in r.get("families", []):
            flag = "ok " if f["pass"] else "BAD"
            print(f"{flag} {r['model']:<36} {f['family']:<22} {f['band']:<12} med {f['median']:.3f} p5 {f['p5']:.3f} "
                  f"<floor {f['below_floor_share']*100:4.1f}% baked {f['baked_shading_ev'] if f['baked_shading_ev'] is None else round(f['baked_shading_ev'],2)}"
                  + (f" tint x{f['suggested_tint']}" if 'suggested_tint' in f else ""))
        if r.get("status") != "measured":
            print(f"--  {r['model']:<36} {r['status']}")


if __name__ == "__main__":
    sys.exit(main())
