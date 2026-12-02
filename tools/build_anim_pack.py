#!/usr/bin/env python3
"""Build the `humanoid-anim-ual` pack (agf-pack/0.1, ADR-024) outside the repo.

Inputs: the two Quaternius UAL Standard *_RM GLBs + their License.txt (official itch.io download),
the `agf anim retarget` output dir (clip GLBs + retarget-report.json), the UAL skeleton map, and
a proposed `actors[].motion` snippet. Deterministic: sorted keys, no timestamps, copied bytes.

usage: build_anim_pack.py --ual-dir D --ual-zip-sha1 SHA --ual-zip-sha2 SHA --retarget DIR
                          --map FILE --snippet FILE --sheets DIR --out PACKDIR
"""
import argparse, hashlib, json, os, shutil

p = argparse.ArgumentParser()
for k in ["ual-dir", "ual-zip-sha1", "ual-zip-sha2", "retarget", "map", "snippet", "out"]:
    p.add_argument("--" + k, required=True)
a = p.parse_args()

def sha(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()

out = a.out
if os.path.exists(out):
    shutil.rmtree(out)
os.makedirs(out)
assets, data = {}, {}
roles = {}

def put(asset_id, src, name):
    d = os.path.join(out, "assets", asset_id)
    os.makedirs(d, exist_ok=True)
    dst = os.path.join(d, name)
    shutil.copyfile(src, dst)
    return {"path": f"assets/{asset_id}/{name}", "sha256": sha(dst), "bytes": os.path.getsize(dst)}

ual = [
    ("ual1_standard_rm", "Universal Animation Library[Standard]", "UAL1_Standard_RM.glb", a.ual_zip_sha1,
     "https://quaternius.itch.io/universal-animation-library", "https://quaternius.com/packs/universalanimationlibrary.html",
     "Universal Animation Library[Standard].zip"),
    ("ual2_standard_rm", "Universal Animation Library 2[Standard]", "UAL2_Standard_RM.glb", a.ual_zip_sha2,
     "https://quaternius.itch.io/universal-animation-library-2", "https://quaternius.com/packs/universalanimationlibrary2.html",
     "Universal Animation Library 2[Standard].zip"),
]
for aid, folder, glb, zsha, itch, page, zname in ual:
    base = next(b for b in (os.path.join(a.ual_dir, x, folder) for x in ("", "x1", "x2")) if os.path.isdir(b))
    files = {glb: put(aid, os.path.join(base, "Unreal-Godot", glb), glb),
             "License.txt": put(aid, os.path.join(base, "License.txt"), "License.txt")}
    files[glb]["format"] = "glb (glTF 2.0), Quaternius universal humanoid rig, 65 joints, root motion baked (_RM)"
    assets[aid] = {
        "role": "anim:humanoid_library",
        "tags": ["animation", "humanoid", "source", "root_motion"],
        "license": "CC0-1.0",
        "source": itch,
        "author": "Quaternius",
        "redistribution": "allowed",
        "bytes": sum(f["bytes"] for f in files.values()),
        "files": files,
        "provenance": {
            "official_page": page,
            "licence_evidence": [page + " (License: CC0, links creativecommons.org/publicdomain/zero/1.0/)",
                                 f"{zname}/License.txt: CC0 1.0 Universal Public Domain Dedication"],
            "download": f"free 'Standard' upload of {itch} (name-your-own-price, $0); Pro/Source uploads are paid and NOT used",
            "input_zip": zname, "input_zip_sha256": zsha,
            "processing": "none (byte copy of Unreal-Godot/" + glb + ")",
        },
    }
    roles.setdefault("anim:humanoid_library", []).append(aid)

rep = json.load(open(os.path.join(a.retarget, "retarget-report.json")))
for c in rep["clips"]:
    aid = "fighter_" + c["name"]
    files = {c["file"]: put(aid, os.path.join(a.retarget, c["file"]), c["file"])}
    files[c["file"]]["format"] = "animation-only glb on fighter_hero_rig joint names (merge with actors[].motion.extra_clips)"
    src_lib = "ual2_standard_rm" if c["source_clip"] in json.load(open(a.snippet)).get("_ual2_clips", []) else "ual1_standard_rm"
    assets[aid] = {
        "role": "anim:fighter_clip",
        "tags": ["animation", "humanoid", "retargeted", c["name"]],
        "license": "CC0-1.0",
        "source": f"retargeted from {src_lib} clip `{c['source_clip']}`",
        "author": "Quaternius (motion); retargeted by agf anim retarget",
        "redistribution": "flagged: carries fighter_hero_rig joint names and rest transforms (Tripo-generated asset; confirm before public release)",
        "bytes": files[c["file"]]["bytes"],
        "files": files,
        "provenance": {"input": src_lib, "source_clip": c["source_clip"], "tool": "agf anim retarget",
                       "options": rep["options"], "leg_ratio": rep["leg_ratio"],
                       "metrics": {k: c[k] for k in ["slip_max_cm_per_frame", "slip_mean_cm_per_frame", "slip_max_before_ik_cm_per_frame",
                                                     "flipped_joints", "max_rotation_jump_excess_deg", "root_speed_m_s", "contact_frames"]}},
    }
    roles.setdefault("anim:fighter_clip", []).append(aid)

os.makedirs(os.path.join(out, "data"))
for src, name, kind in [(a.map, "ual_standard.skeleton.json", "skeleton map (agf-skeleton-map/0.1) for the UAL rig"),
                        (os.path.join(a.retarget, "retarget-report.json"), "retarget-report.json", "retarget report (agf-retarget-report/0.1)"),
                        (a.snippet, "fighter-motion.proposed.json", "proposed actors[].motion for the castle-demo hero (not wired)")]:
    dst = os.path.join(out, "data", name)
    shutil.copyfile(src, dst)
    data["data/" + name] = {"kind": kind, "sha256": sha(dst), "bytes": os.path.getsize(dst), "license": "CC0-1.0"}

manifest = {
    "schema": "agf-pack/0.1", "id": "humanoid-anim-ual", "version": "0.1.0",
    "description": "Quaternius Universal Animation Library 1+2 Standard (CC0) humanoid clips, and the subset retargeted onto the Tripo fighter_hero_rig with agf anim retarget.",
    "visibility": "private",
    "compat": {"engine_min": "0.1.0", "engine_max_exclusive": "0.2.0",
               "schemas": {"skeleton_map": "agf-skeleton-map/0.1", "retarget_report": "agf-retarget-report/0.1", "world": "agf-world/0.1"}},
    "merge_note": "Animation assets are files, not model-library entries; asset_pack.rs (claude/asset-library) carries library models only, like the audio-base pack.",
    "roles": {k: sorted(v) for k, v in roles.items()},
    "assets": assets, "data": data,
    "redistribution": {"public_ok": False, "licenses": {"CC0-1.0": len(assets)},
                       "flagged": {k: v["redistribution"] for k, v in assets.items() if v["redistribution"] != "allowed"}, "excluded": []},
    "totals": {"assets": len(assets), "files": sum(len(v["files"]) for v in assets.values()) + len(data),
               "payload_bytes": sum(v["bytes"] for v in assets.values()) + sum(d["bytes"] for d in data.values())},
}
json.dump(manifest, open(os.path.join(out, "pack.json"), "w"), indent=2, sort_keys=True)
with open(os.path.join(out, "LICENSES.md"), "w") as f:
    f.write("# Licences — pack `humanoid-anim-ual` 0.1.0\n\nGenerated by `tools/build_anim_pack.py` (`agf-pack/0.1`, ADR-024). Visibility: private.\n\n")
    f.write("| asset | file | licence | author | source | redistribution |\n|---|---|---|---|---|---|\n")
    for k in sorted(assets):
        v = assets[k]
        for fn in sorted(v["files"]):
            f.write(f"| {k} | `{fn}` | {v['license']} | {v['author']} | {v['source']} | {v['redistribution']} |\n")
    for k in sorted(data):
        f.write(f"| data | `{k}` | CC0-1.0 | rge | generated | allowed |\n")
    f.write("\nQuaternius UAL: CC0 1.0 Universal (https://creativecommons.org/publicdomain/zero/1.0/). No attribution required; credit: Quaternius (https://quaternius.com).\n")
print(json.dumps(manifest["totals"]))
