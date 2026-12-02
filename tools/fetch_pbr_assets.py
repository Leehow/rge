"""Fetch the CC0 scanned PBR sets used by the outdoor village into assets/pbr/.

Reads the request list in assets/pbr/sources.json, downloads each set at the requested
resolution from Poly Haven (single JPG maps) or ambientCG (zip, only known map members are
extracted), and writes assets/pbr/manifest.json with the source URL, licence, author, physical
tile size and the SHA-256 of every stored file. The engine verifies those hashes at load time,
so the imported data is hash-locked rather than regenerated from code.

Stdlib only. Downloads go to a fresh staging directory first; nothing in it is executed.
Run: python3 -I tools/fetch_pbr_assets.py [--dry-run]
"""

import argparse
import hashlib
import io
import json
import shutil
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PBR = ROOT / "assets" / "pbr"
UA = {"User-Agent": "rge-asset-fetch/0.1"}

# ambientCG map suffix -> our role name
ACG_MAPS = {
    "_Color.jpg": "albedo",
    "_NormalGL.jpg": "normal",
    "_Roughness.jpg": "roughness",
    "_AmbientOcclusion.jpg": "ao",
    "_Opacity.jpg": "opacity",
    "_Translucency.jpg": "translucency",
}


def get(url: str) -> bytes:
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=120) as r:
        return r.read()


def get_json(url: str):
    return json.loads(get(url))


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def polyhaven(entry, stage: Path, dry: bool):
    aid, res = entry["asset"], entry.get("resolution", "1k")
    files = get_json(f"https://api.polyhaven.com/files/{aid}")
    info = get_json(f"https://api.polyhaven.com/info/{aid}")
    plan = {"albedo": files["Diffuse"][res]["jpg"], "normal": files["nor_gl"][res]["jpg"], "arm": files["arm"][res]["jpg"]}
    if entry.get("height") and "Displacement" in files and res in files["Displacement"] and "jpg" in files["Displacement"][res]:
        plan["height"] = files["Displacement"][res]["jpg"]
    size = sum(v["size"] for v in plan.values())
    out = {}
    if not dry:
        for role, meta in plan.items():
            data = get(meta["url"])
            if hashlib.md5(data).hexdigest() != meta.get("md5", hashlib.md5(data).hexdigest()):
                raise SystemExit(f"{aid}/{role}: md5 mismatch from Poly Haven API")
            name = f"{role}.jpg"
            (stage / name).write_bytes(data)
            out[role] = {"path": name, "sha256": sha256(data), "bytes": len(data)}
    dims = info.get("dimensions") or [1000, 1000]
    return {
        "source": "polyhaven",
        "source_url": f"https://polyhaven.com/a/{aid}",
        "license": "CC0-1.0",
        "author": ", ".join(info.get("authors", {}).keys()),
        "world_size_m": round(dims[0] / 1000.0, 3),
        "resolution": res,
        "files": out,
    }, size


def ambientcg(entry, stage: Path, dry: bool):
    aid, res = entry["asset"], entry.get("resolution", "1K")
    meta = get_json(f"https://ambientcg.com/api/v2/full_json?id={aid}&include=downloadData,dimensionsData")
    asset = meta["foundAssets"][0]
    want = f"{res}-JPG"
    dl = None
    for folder in asset["downloadFolders"].values():
        for cat in folder["downloadFiletypeCategories"].values():
            for d in cat["downloads"]:
                if d["attribute"] == want:
                    dl = d
    if dl is None:
        raise SystemExit(f"{aid}: no {want} download")
    out = {}
    if not dry:
        blob = get(dl["downloadLink"])
        with zipfile.ZipFile(io.BytesIO(blob)) as z:
            for member in z.namelist():
                base = Path(member).name
                for suffix, role in ACG_MAPS.items():
                    if base == f"{aid}_{want}{suffix}":
                        data = z.read(member)
                        name = f"{role}.jpg"
                        (stage / name).write_bytes(data)
                        out[role] = {"path": name, "sha256": sha256(data), "bytes": len(data)}
    dim = asset.get("dimensionX") or entry.get("world_size_m", 2.0)
    return {
        "source": "ambientcg",
        "source_url": f"https://ambientcg.com/view?id={aid}",
        "license": "CC0-1.0",
        "author": "ambientCG (Lennart Demes)",
        "world_size_m": entry.get("world_size_m", dim),
        "resolution": res,
        "files": out,
    }, dl["size"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true", help="only report planned download size")
    ap.add_argument("--update-height", action="store_true", help="fetch missing CC0 height/displacement maps for sets marked height:true without re-downloading existing maps")
    ap.add_argument("--budget-mb", type=float, default=95.0)
    args = ap.parse_args()
    sources = json.loads((PBR / "sources.json").read_text())
    manifest_path = PBR / "manifest.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {"schema": "rge-pbr-library/0.1", "sets": {}}
    total = 0
    with tempfile.TemporaryDirectory(prefix="rge-pbr-") as tmp:
        for entry in sources["sets"]:
            sid = entry["id"]
            if sid in manifest["sets"] and not args.dry_run:
                if args.update_height and entry.get("height") and "height" not in manifest["sets"][sid]["files"]:
                    aid, res = entry["asset"], entry.get("resolution", "1k")
                    files = get_json(f"https://api.polyhaven.com/files/{aid}")
                    meta = files["Displacement"][res]["jpg"]
                    total += meta["size"]
                    if total / 1e6 > args.budget_mb:
                        raise SystemExit(f"download budget {args.budget_mb} MB exceeded; stop")
                    data = get(meta["url"])
                    if hashlib.md5(data).hexdigest() != meta.get("md5", hashlib.md5(data).hexdigest()):
                        raise SystemExit(f"{aid}/height: md5 mismatch from Poly Haven API")
                    dest_file = PBR / sid / "height.jpg"
                    dest_file.write_bytes(data)
                    manifest["sets"][sid]["files"]["height"] = {"path": "height.jpg", "sha256": sha256(data), "bytes": len(data)}
                    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
                    print(f"added height for {sid:14s} ({aid}) {len(data) / 1e3:6.1f} KB")
                else:
                    print(f"skip {sid} (already in manifest)")
                continue
            stage = Path(tmp) / sid
            stage.mkdir()
            fetch = polyhaven if entry["source"] == "polyhaven" else ambientcg
            record, size = fetch(entry, stage, args.dry_run)
            total += size
            print(f"{sid:18s} {entry['source']:9s} {entry['asset']:24s} {size / 1e6:6.1f} MB  cumulative {total / 1e6:6.1f} MB")
            if total / 1e6 > args.budget_mb:
                raise SystemExit(f"download budget {args.budget_mb} MB exceeded; stop")
            if args.dry_run:
                continue
            record.update({"asset": entry["asset"], "roles": entry["roles"]})
            dest = PBR / sid
            if dest.exists():
                shutil.rmtree(dest)
            shutil.copytree(stage, dest)
            manifest["sets"][sid] = record
            manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    print(f"total {total / 1e6:.1f} MB")


if __name__ == "__main__":
    sys.exit(main())
