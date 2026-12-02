"""Fetch the CC0 photoscanned models used by the outdoor worlds into assets/models/.

Reads the request list in assets/models/sources.json and downloads each Poly Haven model as
glTF (separate .gltf JSON + .bin + 1k JPG textures). Before downloading anything it reads the
Poly Haven file metadata for every request and refuses to start when the planned total exceeds
the budget; `--dry-run` only prints that plan. Each file is checked against the API's MD5,
staged in a fresh temporary directory, and only the files the API lists for that glTF are
copied out (no archive extraction, nothing executed). The .gltf is parsed to check that every
URI it references is one of those files. Poly Haven's glTF base colour is a JPG, so foliage cut-outs
lose their alpha; when the asset has a separate `Alpha` map it is fetched as a PNG next to the
textures and recorded as `alpha_mask` (the engine merges it into the base colour alpha).

Writes assets/models/manifest.json (schema rge-model-library/0.1): per model the source URL,
licence, authors, physical dimensions, polycount, the glTF entry file, the scatter tags, and the
SHA-256 + size of every stored file. The engine verifies those hashes when it loads a model.

Stdlib only. Run: python3 -I tools/fetch_model_assets.py [--dry-run] [--budget-mb N]
"""

import argparse
import hashlib
import json
import shutil
import sys
import tempfile
import urllib.request
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
MODELS = ROOT / "assets" / "models"
UA = {"User-Agent": "rge-asset-fetch/0.1"}
API = "https://api.polyhaven.com"
SCHEMA = "rge-model-library/0.1"


def get(url: str) -> bytes:
    if not url.startswith("https://"):
        raise SystemExit(f"refusing non-https URL {url}")
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=180) as r:
        return r.read()


def get_json(url: str):
    return json.loads(get(url))


def safe_rel(path: str) -> str:
    p = PurePosixPath(path)
    if p.is_absolute() or ".." in p.parts or not p.parts or "\\" in path or ":" in path:
        raise SystemExit(f"unsafe path in API metadata: {path!r}")
    if p.suffix.lower() not in {".gltf", ".bin", ".jpg", ".jpeg", ".png"}:
        raise SystemExit(f"unexpected file type in API metadata: {path!r}")
    return str(p)


def plan(entry, resolution: str):
    aid = entry["id"]
    files = get_json(f"{API}/files/{aid}")
    info = get_json(f"{API}/info/{aid}")
    g = files["gltf"][resolution]["gltf"]
    entry_name = safe_rel(PurePosixPath(g["url"]).name)
    items = {entry_name: g}
    for rel, meta in g.get("include", {}).items():
        items[safe_rel(rel)] = meta
    alpha = None
    if "Alpha" in files and resolution in files["Alpha"]:
        meta = files["Alpha"][resolution]["png"]
        alpha = safe_rel(f"textures/{aid}_alpha_{resolution}.png")
        items[alpha] = meta
    size = sum(m["size"] for m in items.values())
    return aid, entry_name, items, info, size, alpha


def fetch(aid: str, entry_name, items, stage: Path):
    out = {}
    for rel, meta in sorted(items.items()):
        data = get(meta["url"])
        if hashlib.md5(data).hexdigest() != meta["md5"]:
            raise SystemExit(f"{aid}/{rel}: md5 mismatch from Poly Haven API")
        dest = stage / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        out[rel] = {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
    if entry_name is None:
        return out, None
    # Every URI the glTF references must be one of the listed files.
    doc = json.loads((stage / entry_name).read_text())
    uris = [b.get("uri") for b in doc.get("buffers", [])] + [i.get("uri") for i in doc.get("images", [])]
    for u in uris:
        if u is None:
            continue
        if u not in out:
            raise SystemExit(f"{aid}: glTF references unlisted file {u!r}")
    return out, doc


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry-run", action="store_true", help="only report the planned download size")
    ap.add_argument("--budget-mb", type=float, default=None)
    ap.add_argument("--resolution", default="1k")
    args = ap.parse_args()
    sources = json.loads((MODELS / "sources.json").read_text())
    budget = args.budget_mb if args.budget_mb is not None else float(sources.get("budget_mb", 90))
    manifest_path = MODELS / "manifest.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {"schema": SCHEMA, "models": {}}

    # 1. Metadata-only plan: refuse before any file download if it would exceed the budget.
    plans, total = [], 0
    for entry in sources["models"]:
        aid, entry_name, items, info, size, alpha = plan(entry, args.resolution)
        cached = aid in manifest["models"]
        if cached and alpha and alpha not in manifest["models"][aid]["files"]:
            # Present but stored before alpha masks were fetched: only the mask is new.
            items = {alpha: items[alpha]}
            size = items[alpha]["size"]
            cached = "alpha"
        if cached is not True:
            total += size
        plans.append((entry, aid, entry_name, items, info, size, cached, alpha))
        note = {True: "(present)", "alpha": "(alpha mask only)"}.get(cached, "")
        print(f"{aid:22s} {size / 1e6:6.2f} MB  {note} cumulative new {total / 1e6:6.2f} MB")
    print(f"planned new download {total / 1e6:.2f} MB (budget {budget} MB)")
    if total / 1e6 > budget:
        raise SystemExit("download budget exceeded; trim assets/models/sources.json")
    if args.dry_run:
        return 0

    # 2. Download each model into its own fresh staging directory, then copy the listed files.
    with tempfile.TemporaryDirectory(prefix="rge-models-") as tmp:
        for entry, aid, entry_name, items, info, size, cached, alpha in plans:
            if cached is True:
                print(f"skip {aid} (already in manifest)")
                continue
            stage = Path(tmp) / aid
            stage.mkdir()
            if cached == "alpha":
                files, _ = fetch(aid, None, items, stage)
                rec = manifest["models"][aid]
                (MODELS / aid / alpha).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(stage / alpha, MODELS / aid / alpha)
                rec["files"].update(files)
                rec["alpha_mask"] = alpha
                manifest_path.write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n")
                print(f"stored {aid} alpha mask")
                continue
            files, doc = fetch(aid, entry_name, items, stage)
            dims = info.get("dimensions") or []
            dest = MODELS / aid
            if dest.exists():
                shutil.rmtree(dest)
            dest.mkdir(parents=True)
            for rel in files:
                (dest / rel).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(stage / rel, dest / rel)
            manifest["models"][aid] = {
                "source": "polyhaven",
                "source_url": f"https://polyhaven.com/a/{aid}",
                "license": "CC0-1.0",
                "author": ", ".join(info.get("authors", {}).keys()),
                "name": info.get("name", aid),
                # Poly Haven lists Blender dimensions (x, y, z-up) in millimetres.
                "dimensions_m": [round(v / 1000.0, 3) for v in dims],
                "polycount": info.get("polycount"),
                "resolution": args.resolution,
                "gltf": entry_name,
                "tags": entry["tags"],
                "extensions_used": sorted(doc.get("extensionsUsed", [])),
                "files": files,
            }
            if alpha:
                manifest["models"][aid]["alpha_mask"] = alpha
            manifest_path.write_text(json.dumps(manifest, indent=1, sort_keys=True) + "\n")
            print(f"stored {aid}: {len(files)} files, {sum(f['bytes'] for f in files.values()) / 1e6:.2f} MB")
    print(f"downloaded {total / 1e6:.2f} MB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
