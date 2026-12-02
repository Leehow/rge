#!/usr/bin/env python3
"""BLENDER-ARCH evidence helpers (Mac side, no GPU).

  arch_evidence.py world  --base W --props props.json --camera JSON --out W2
      Copy world W, add the kit props (arch_props from `agf arch assemble --kit`) and a camera;
      `--drop ID` leaves out a prop or windmill standing where the evidence goes.
  arch_evidence.py sheet  --concept IMG --crop x0,y0,x1,y1 --render IMG [--render-crop ...]
                          --kit-report report.json --lint lint.json --title T --out sheet.jpg
      Concept crop | engine render side by side, plus the measured numbers (course height,
      texel density, triangles) and the structure-lint table.
"""
import argparse
import re
import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont


def cmd_world(a):
    w = json.load(open(a.base))
    props = json.load(open(a.props))
    # World ids are `[A-Za-z0-9][A-Za-z0-9_.-]*` (props from older agf builds used `/` and `#`).
    for p in props["props"]:
        p["id"] = re.sub(r"[^A-Za-z0-9_.-]", ".", p["id"])
    ids = {p["id"] for p in props["props"]}
    drop = set(a.drop or [])
    for key in ("props", "windmills"):
        if key in w:
            w[key] = [p for p in w[key] if p["id"] not in drop and p["id"] not in ids]
    w["props"] = w.get("props", []) + props["props"]
    if a.relief:
        rel = json.load(open(a.relief))["relief"]
        ids = {r["id"] for r in rel}
        w["relief"] = [r for r in w.get("relief", []) if r["id"] not in ids] + rel
    for cj in a.camera:
        cam = json.loads(cj)
        w["cameras"] = [c for c in w["cameras"] if c["name"] != cam["name"]] + [cam]
    if a.id:
        w["id"] = a.id
    with open(a.out, "w") as f:
        json.dump(w, f, indent=1)
        f.write("\n")
    print(json.dumps({"out": a.out, "props": len(props["props"]), "cameras": len(a.camera), "relief": len(w.get("relief", []))}))


def font(size):
    for p in ("/System/Library/Fonts/Helvetica.ttc", "/System/Library/Fonts/Supplemental/Arial.ttf"):
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    return ImageFont.load_default()


def fit(im, h):
    return im.resize((max(1, round(im.width * h / im.height)), h), Image.LANCZOS)


def cmd_sheet(a):
    concept = Image.open(a.concept).convert("RGB")
    if a.crop:
        concept = concept.crop(tuple(int(v) for v in a.crop.split(",")))
    renders = []
    for i, r in enumerate(a.render):
        im = Image.open(r).convert("RGB")
        if a.render_crop and i < len(a.render_crop) and a.render_crop[i] != "-":
            im = im.crop(tuple(int(v) for v in a.render_crop[i].split(",")))
        renders.append(im)
    H = a.height
    tiles = [("Concept (target, crop)", fit(concept, H))] + [(lab, fit(im, H)) for lab, im in zip(a.label, renders)]
    W = sum(t[1].width for t in tiles) + 20 * (len(tiles) + 1)
    kit = json.load(open(a.kit_report))
    lint = json.load(open(a.lint))
    lines = []
    st = kit["materials"].get("stone", {})
    c = st.get("course", {})
    lines.append("Stone %s at %.1f m tile: %s px/m; course on the scan: dominant %s m (top 3 %s), plan course %s m" % (
        st.get("pbr"), st.get("world_size_m", 0), st.get("texel_density_px_per_m"), c.get("course_m"), c.get("top3_course_m"), a.plan_course))
    for m, info in kit["materials"].items():
        if "texture_px" in info:
            g = info.get("albedo_median_srgb", {})
            lines.append("  %-6s %-22s %4d px over %.1f m = %6.1f px/m; albedo median sRGB %s -> %s" % (
                m, info["pbr"], info["texture_px"], info["world_size_m"], info["texel_density_px_per_m"], g.get("source"), g.get("graded")))
    td = {}
    for pid, pc in kit["pieces"].items():
        for m, d in pc["texel_density"].items():
            td.setdefault(m, []).append(d)
    lines.append("Measured texel density over all pieces (p5 / median / p95 px/m): " + "; ".join(
        "%s %.0f/%.0f/%.0f" % (m, min(d[0] for d in v), sorted(d[1] for d in v)[len(v) // 2], max(d[2] for d in v)) for m, v in td.items()))
    lines.append("Pieces: %d; LOD0/1/2 triangles: %s" % (len(kit["pieces"]), ", ".join("%s %s" % (k, v["triangles"]) for k, v in sorted(kit["pieces"].items()))[:400]))
    lines.append("Structure lint (%s): %s" % (lint.get("plan"), "PASS" if lint.get("pass") else "FAIL"))
    for ch in lint["checks"]:
        lines.append("  %-28s %-8s %s" % (ch["rule"], ch["status"], ch["detail"] if not ch.get("items") else "; ".join(ch["items"][:3])))
    for n in a.note or []:
        lines.append(n)
    f, fb = font(22), font(26)
    text_h = 34 * (len(lines) + 1)
    sheet = Image.new("RGB", (W, H + 80 + text_h), (244, 244, 244))
    d = ImageDraw.Draw(sheet)
    d.text((20, 12), a.title, fill=(10, 10, 10), font=fb)
    x = 20
    for lab, im in tiles:
        d.text((x, 46), lab, fill=(30, 30, 30), font=f)
        sheet.paste(im, (x, 76))
        x += im.width + 20
    y = H + 92
    for ln in lines:
        d.text((20, y), ln, fill=(20, 20, 60), font=f)
        y += 34
    sheet.save(a.out, quality=90)
    print(json.dumps({"out": a.out, "size": sheet.size}))


def main():
    ap = argparse.ArgumentParser()
    sp = ap.add_subparsers(dest="cmd", required=True)
    w = sp.add_parser("world")
    w.add_argument("--base", required=True)
    w.add_argument("--props", required=True)
    w.add_argument("--camera", action="append", default=[])
    w.add_argument("--id")
    w.add_argument("--drop", action="append", help="prop or windmill id to leave out (it stands where the evidence goes)")
    w.add_argument("--relief", help="`agf arch site` output: its relief entries are added (site conform)")
    w.add_argument("--out", required=True)
    s = sp.add_parser("sheet")
    s.add_argument("--concept", required=True)
    s.add_argument("--crop")
    s.add_argument("--render", action="append", required=True)
    s.add_argument("--render-crop", action="append")
    s.add_argument("--label", action="append", required=True)
    s.add_argument("--kit-report", required=True)
    s.add_argument("--lint", required=True)
    s.add_argument("--plan-course", default="0.3")
    s.add_argument("--note", action="append")
    s.add_argument("--title", required=True)
    s.add_argument("--height", type=int, default=720)
    s.add_argument("--out", required=True)
    a = ap.parse_args()
    {"world": cmd_world, "sheet": cmd_sheet}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
