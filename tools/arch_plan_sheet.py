#!/usr/bin/env python3
"""Top-view sheet: a template castle (schematic redraw from a published plan's proportions) beside
an rge-arch-plan, at the same scale (pixels per metre), spur axis horizontal.

  arch_plan_sheet.py --plan P.arch.json --template gaillard --out sheet.png [--ppm 4]
"""
import argparse
import json
import math
import os

from PIL import Image, ImageDraw, ImageFont

# Château Gaillard, schematic after Viollet-le-Duc's plan (Dictionnaire, "Château"; Commons
# Plan.Chateau.Gaillard.png): proportions only, ~200 x 80 m, spur axis along +x from the neck.
GAILLARD = {
    "title": "Château Gaillard (schematic after Viollet-le-Duc's plan; 200 x 80 m)",
    "walls": [
        ("outer bailey", [(200, 0), (160, 32), (138, 26), (138, -26), (160, -32)], True),
        ("middle bailey", [(132, 34), (95, 42), (55, 38), (35, 18), (30, -12), (52, -36), (95, -40), (132, -32)], True),
        ("inner bailey (scalloped)", [(78, 0), (72, 16), (58, 24), (40, 22), (28, 10), (27, -6), (36, -18), (52, -22), (68, -16)], True),
    ],
    "towers": [(200, 0, 7), (160, 32, 5), (160, -32, 5), (138, 26, 4), (138, -26, 4), (132, 34, 4), (95, 42, 3.5), (55, 38, 3.5), (52, -36, 3.5), (95, -40, 3.5), (132, -32, 4)],
    "keep": (31, -2, 8),
    "ditches": [[(136, -40), (136, 40)], [(84, -30), (84, 30)]],
    "gates": [(150, 30), (133, 0), (76, 6)],
    "labels": [(170, 0, "outer"), (110, 0, "middle"), (55, 2, "inner"), (31, -14, "donjon")],
}


# Karlštejn Castle (Bohemia, 1348–65), schematic plan from published stepped-tier surveys:
# ~160 x 65 m climbing left-to-right from the Burgrave's outer ward -> middle Imperial Palace &
# Church of Our Lady ward -> upper inner ward & Great Tower on the summit rock.
KARLSTEJN = {
    "title": "Karlštejn (schematic stepped hill castle; ~160 x 65 m, 3 wards + Great Tower)",
    "walls": [
        ("outer / burgrave", [(160, 4), (132, 22), (108, 18), (108, -16), (138, -20)], True),
        ("middle (palace & church)", [(108, 22), (76, 26), (52, 22), (52, -20), (80, -24), (108, -18)], True),
        ("inner / summit", [(52, 18), (28, 20), (14, 6), (16, -12), (34, -18), (52, -16)], True),
    ],
    "towers": [(160, 4, 4.5), (132, 22, 3.5), (108, 18, 4), (108, -16, 4), (76, 26, 3.5), (52, 22, 4), (52, -20, 4), (28, 20, 3.5), (14, 6, 4)],
    "keep": (28, 0, 7.5),
    "ditches": [[(164, -22), (164, 24)], [(106, -24), (106, 26)]],
    "gates": [(146, 14), (108, -4), (52, 6)],
    "labels": [(132, 0, "outer (+0 m)"), (78, 0, "middle (+8 m)"), (36, 10, "inner (+16 m)"), (24, -12, "great tower")],
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--plan", required=True)
    ap.add_argument("--template", default="karlstejn", choices=["karlstejn", "gaillard"])
    ap.add_argument("--out", required=True)
    ap.add_argument("--ppm", type=float, default=4.0)
    a = ap.parse_args()
    TPL = KARLSTEJN if a.template == "karlstejn" else GAILLARD
    plan = json.load(open(a.plan))
    s = a.ppm
    W, H = int(230 * s) * 2 + 60, int(110 * s) + 170
    im = Image.new("RGB", (W, H), (246, 244, 238))
    d = ImageDraw.Draw(im)
    try:
        f = ImageFont.truetype("/System/Library/Fonts/Helvetica.ttc", 16)
    except OSError:
        f = ImageFont.load_default()
    # Left: template.
    ox, oy = 20, 60 + 55 * s
    T = lambda p: (ox + (p[0] + 10) * s, oy - p[1] * s)
    d.text((20, 10), TPL["title"], fill=(0, 0, 0), font=f)
    for x0 in range(0, 230, 10):
        d.line([T((x0, -52)), T((x0, -50))], fill=(120, 120, 120))
    d.text(T((0, -48)), "10 m ticks", fill=(80, 80, 80), font=f)
    for line in TPL["ditches"]:
        d.line([T(q) for q in line], fill=(120, 90, 50), width=int(4 * s))
    for name, P, _ in TPL["walls"]:
        d.line([T(q) for q in P + [P[0]]], fill=(80, 75, 65), width=int(2.6 * s))
    for (x, y, r) in TPL["towers"]:
        c = T((x, y)); d.ellipse([c[0] - r * s, c[1] - r * s, c[0] + r * s, c[1] + r * s], fill=(120, 110, 95))
    kx, ky, kr = TPL["keep"]; c = T((kx, ky)); d.ellipse([c[0] - kr * s, c[1] - kr * s, c[0] + kr * s, c[1] + kr * s], fill=(60, 55, 45))
    for g in TPL["gates"]:
        c = T(g); d.rectangle([c[0] - 6, c[1] - 6, c[0] + 6, c[1] + 6], outline=(200, 0, 0), width=3)
    for (x, y, t) in TPL["labels"]:
        d.text(T((x, y)), t, fill=(20, 20, 120), font=f)
    # Right: our plan, rotated so its spur axis (keep -> main gate) runs along +x, same scale.
    keep = next(b for b in plan["buildings"] if b.get("high_point"))
    gate = next(g for g in plan["gates"] if g.get("road"))
    gw = next(w for w in plan["walls"] if w["id"] == gate["wall"])
    e = int(gate["at_edge"]); t = gate["at_edge"] - e
    A, B = gw["points_m"][e], gw["points_m"][(e + 1) % len(gw["points_m"])]
    gp = (A[0] + (B[0] - A[0]) * t, A[1] + (B[1] - A[1]) * t)
    ang = math.atan2(gp[1] - keep["at_m"][1], gp[0] - keep["at_m"][0])
    ca, sa = math.cos(-ang), math.sin(-ang)
    def R(q):
        x, y = q[0] - keep["at_m"][0], q[1] - keep["at_m"][1]
        return (x * ca - y * sa + 20, x * sa + y * ca)
    ox2 = W // 2 + 10
    T2 = lambda p: (ox2 + (R(p)[0] + 10) * s, oy - R(p)[1] * s)
    d.text((W // 2 + 10, 10), "%s (rge-arch-plan, same scale)" % plan["id"], fill=(0, 0, 0), font=f)
    for x0 in range(0, 230, 10):
        d.line([(ox2 + (x0 + 10) * s, oy + 52 * s), (ox2 + (x0 + 10) * s, oy + 50 * s)], fill=(120, 120, 120))
    for dch in plan.get("ditches", []):
        d.line([T2(q) for q in dch["points_m"]], fill=(120, 90, 50), width=int(dch["width_m"] * s * 0.7))
    for r in plan.get("roads", []):
        d.line([T2(q) for q in r["points_m"]], fill=(190, 160, 110), width=int(r["width_m"] * s))
    for w in plan["walls"]:
        P = w["points_m"] + ([w["points_m"][0]] if w.get("closed") else [])
        col = (150, 110, 70) if w["profile"] == "palisade" else (80, 75, 65)
        for k in range(len(P) - 1):
            if k in w.get("open_edges", []):
                continue
            d.line([T2(P[k]), T2(P[k + 1])], fill=col, width=int((0.5 if w["profile"] == "palisade" else 2.5) * s))
    walls = {w["id"]: w for w in plan["walls"]}
    heroes = {}
    if plan.get("kit_map"):
        heroes = json.load(open(os.path.join(os.path.dirname(a.plan), plan["kit_map"]))).get("elements", {})
    for t_ in plan["towers"]:
        w = walls[t_["wall"]]; q = w["points_m"][t_["at_vertex"]]; c = T2(q); r = t_["radius_m"] * s
        d.ellipse([c[0] - r, c[1] - r, c[0] + r, c[1] + r], fill=(120, 110, 95))
    for b in plan["buildings"]:
        L, Wd = b["footprint_m"]; yaw = math.radians(b["yaw_deg"])
        pts = [(b["at_m"][0] + x * math.cos(yaw) - z * math.sin(yaw), b["at_m"][1] + x * math.sin(yaw) + z * math.cos(yaw)) for x, z in ((-L / 2, -Wd / 2), (L / 2, -Wd / 2), (L / 2, Wd / 2), (-L / 2, Wd / 2))]
        d.polygon([T2(q) for q in pts], fill=(60, 55, 45) if b.get("high_point") else (170, 150, 120), outline=(200, 0, 0) if b["id"] in heroes else None)
        d.text(T2(b["at_m"]), b["role"], fill=(20, 20, 120), font=f)
    for g in plan["gates"]:
        w = walls[g["wall"]]; e = int(g["at_edge"]); t = g["at_edge"] - e
        A, B = w["points_m"][e], w["points_m"][(e + 1) % len(w["points_m"])]
        gp = (A[0] + (B[0] - A[0]) * t, A[1] + (B[1] - A[1]) * t)
        bm = g.get("block_m")
        if bm and w["profile"] != "palisade":
            # Gate block: depth across the wall, width along it (hero offset inward when mapped).
            L = math.dist(A, B); dx, dz = (B[0] - A[0]) / L, (B[1] - A[1]) / L
            nx, nz = -dz, dx
            cx, cz = sum(q[0] for q in w["points_m"]) / len(w["points_m"]), sum(q[1] for q in w["points_m"]) / len(w["points_m"])
            if (cx - gp[0]) * nx + (cz - gp[1]) * nz < 0:
                nx, nz = -nx, -nz
            off = heroes.get(g["id"], {}).get("offset_m", [0, 0])[1]
            o = (gp[0] + nx * off, gp[1] + nz * off)
            de, wi = bm[0] / 2, bm[1] / 2
            pts = [(o[0] + dx * u + nx * v, o[1] + dz * u + nz * v) for u, v in ((-wi, -de), (wi, -de), (wi, de), (-wi, de))]
            d.polygon([T2(q) for q in pts], fill=(150, 140, 125), outline=(200, 0, 0) if g["id"] in heroes else None)
        c = T2(gp); d.rectangle([c[0] - 6, c[1] - 6, c[0] + 6, c[1] + 6], outline=(200, 0, 0), width=3)
        d.text((c[0] + 8, c[1] - 14), g["id"], fill=(200, 0, 0), font=f)
    for t_ in plan["towers"]:
        if t_["id"] in heroes:
            w = walls[t_["wall"]]; c = T2(w["points_m"][t_["at_vertex"]]); r = t_["radius_m"] * s
            d.ellipse([c[0] - r, c[1] - r, c[0] + r, c[1] + r], outline=(200, 0, 0), width=2)
    hy = H - 140
    d.text((ox2, hy), "red outline = Tripo hero placed by the plan (kit map elements):", fill=(200, 0, 0), font=f)
    for i, (k, v) in enumerate(heroes.items()):
        d.text((ox2 + 20, hy + 16 * (i + 1)), "%s: %s" % (k, v["model"]), fill=(200, 0, 0), font=f)
    for wd in plan["wards"]:
        P = walls[wd["wall"]]["points_m"]; cx = sum(q[0] for q in P) / len(P); cz = sum(q[1] for q in P) / len(P)
        d.text((ox2 + 520, H - 140 + 16 * plan["wards"].index(wd)), "%s ward: level %s m" % (wd["id"], wd.get("level_m")), fill=(0, 90, 0), font=f)
    im.save(a.out)
    print(a.out)


if __name__ == "__main__":
    main()
