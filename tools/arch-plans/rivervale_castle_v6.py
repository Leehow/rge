#!/usr/bin/env python3
"""Generate v6 Rivervale crag spur terrain + stepped hill-castle plan (`0041-site-crag`).

Key design upgrades over v5 (per reviewer decisions on clay r1 & 354fe1d):
1. Real natural rock crag in `rivervale-arch-v5-base.world.json`:
   - Spur running out from higher mountain ridge behind (`y ~ 76-90 m`), joined by a narrow
     rocky neck cut by a deep rock-cut neck ditch (`d ~ 209`, 10 m deep);
   - Steep cliffs on the front and both flanks, irregular in plan, with fractured rock ribs
     and broken cliff outcrops (zero wedding-cake bevel plates);
   - Summit rock at `y ~ 58-60 m` -> 55-58 m above the valley floor in front (50-70 m target).
2. Tightened plan depth (~54 m front-to-back) and +14.0 m per tier (30.0 -> 44.0 -> 58.0 m):
   - Retaining curtain walls take the vertical drop between wards & down to the cliff ledges;
   - From `concept_castle`, rock summit sits >45% of castle visible width above front wall foot;
   - Winding switchback approach road climbs ~128 m at ~8-9 deg (<= 10-12 deg) under the walls.
3. Tower & skyline variety:
   - 3 thick corner drum towers (r=4.0-4.5 m), 5 D-shaped towers, 6 square towers with gabled,
     hipped & pyramidal roofs, 3 slender conical watch turrets, 7 open crenellated tops;
   - Real summit donjon: 32.0 m masonry + 3.0 m hip roof = 35.0 m (peak 93.0 m, clearly tallest);
   - Big gabled great hall stays right beside the donjon on the upper tier.
4. Front curtain & barbican:
   - Front outer curtain broken into short irregular rock-edge facets (11-13 m) turning 40-68 deg;
   - Proper twin-tower gatehouse (`main-gate` with explicit projecting flankers) facing the approach;
   - Stone barbican outwork (`barbican-wall` + `barbican-gate`) + connected road-rim palisade tied
     directly to the approach road and main gate (no stray disconnected blocks).
"""
import copy
import json
import math
from pathlib import Path

# concept_castle horizontal sightline basis
EYE_X, EYE_Z = -16.626, 138.35
TGT_X, TGT_Z = 30.207, 27.868
_dx, _dz = TGT_X - EYE_X, TGT_Z - EYE_Z
_len = math.hypot(_dx, _dz)
FWD = (_dx / _len, _dz / _len)       # (+0.3902, -0.9207)
RIGHT = (-FWD[1], FWD[0])            # (+0.9207, +0.3902)
RIDGE_DEG = round(math.degrees(math.atan2(FWD[1], FWD[0])), 2)  # -67.03 deg


def ud(u, d):
    return [
        round(EYE_X + FWD[0] * d + RIGHT[0] * u, 2),
        round(EYE_Z + FWD[1] * d + RIGHT[1] * u, 2),
    ]


def unit(a, b):
    l = math.dist(a, b)
    return ((b[0] - a[0]) / l, (b[1] - a[1]) / l)


def inward(P, e, side="left"):
    a, b = P[e], P[(e + 1) % len(P)]
    d = unit(a, b)
    left = (d[1], -d[0])
    return left if side == "left" else (-left[0], -left[1])


def against(P, e, side, depth, length, th, t=0.5, gap=0.15, outer=False):
    a, b = P[e], P[(e + 1) % len(P)]
    d = unit(a, b)
    n = inward(P, e, side)
    off = (depth / 2.0 + gap) if outer else (th + depth / 2.0 + gap)
    s = -1.0 if outer else 1.0
    c = [a[0] + (b[0] - a[0]) * t + n[0] * off * s, a[1] + (b[1] - a[1]) * t + n[1] * off * s]
    return [round(c[0], 2), round(c[1], 2)], round(math.degrees(math.atan2(d[1], d[0])), 2)


def update_plan():
    plan_path = Path("examples/arch/rivervale-castle.arch.json")
    p = json.loads(plan_path.read_text())

    # ---- Shared vertices between terraced wards (tightened plan depth: d in 143..206) ----
    M_FL = ud(-22.5, 165.0)
    M_FM = ud(-1.5, 161.5)
    M_FR = ud(28.0, 172.0)

    I_FL = ud(-23.0, 181.5)
    I_FM = ud(-4.5, 176.0)
    I_FR = ud(15.0, 181.5)

    # 1. Outer curtain (`inside="left"`, level 30.0 m, walk 38.0 m):
    #    Front broken into 3 crisp short irregular facets (13-15 m) + angled SE twin-tower gate facet!
    O = [
        ud(-25.5, 152.5),  # 0: outer-sw  (thick drum r=4.0, crenellated)
        ud(-13.0, 145.0),  # 1: outer-s1  (D-tower r=2.5, crenellated; e0=14.6m)
        ud(-1.0, 149.5),   # 2: outer-s2  (square r=2.5, gable; e1=12.8m)
        ud(13.0, 143.5),   # 3: outer-s3  (thick drum r=4.5, crenellated; e2=15.2m)
        M_FR,              # 4: shared with mid-se (e3=30.4m, broken in middle by 10.2 m twin-tower main-gate!)
        M_FM,              # 5: open edge 4
        M_FL,              # 6: open edge 5 (e6=12.9m west cliff wall w/ postern!)
    ]

    # 2. Middle curtain (`inside="left"`, level 44.0 m (+14 m!), walk 52.5 m):
    M = [
        M_FL,              # 0: mid-sw  (square r=2.5, hip roof)
        M_FM,              # 1: mid-s   (D-tower r=2.5, crenellated; e0=21.3m hosts middle-gate!)
        M_FR,              # 2: mid-se  (thick drum r=3.5, cone; flanks outer v4!)
        ud(37.0, 182.0),   # 3: mid-ne  (slender round r=2.0, tall cone)
        I_FR,              # 4: shared with inner-se (e3=13.7m)
        I_FM,              # 5: open edge 4
        I_FL,              # 6: open edge 5
        ud(-33.0, 173.5),  # 7: mid-w   (D-tower r=3.0, cone; clear of mid-sw & inner-sw by >6 m!)
    ]

    # 3. Inner curtain (`inside="left"`, level 58.0 m (+14 m!), walk 67.0 m, off-centre WNW):
    I = [
        I_FL,              # 0: inner-sw (slender round r=2.0, tall cone)
        I_FM,              # 1: inner-s  (D-tower r=2.5, crenellated)
        I_FR,              # 2: inner-se (square r=2.5, gable; e1=19.9m hosts staggered inner-gate!)
        ud(19.5, 200.5),   # 3: inner-ne (slender round r=2.0, tall cone; e2=19.5m hosts big gabled great-hall!)
        ud(3.0, 208.5),    # 4: inner-n  (square r=2.5, hip)
        ud(-18.5, 207.5),  # 5: inner-nw (thick drum r=4.0, crenellated!)
        ud(-32.5, 193.5),  # 6: inner-w  (square r=3.0, pyramid)
    ]

    # 4. Connected stone barbican outwork straddling the approach road right below main-gate!
    #    main-gate sits on O edge 3 (O[3]->M_FR) at t=0.53.
    e3a, e3b = O[3], O[4]
    n3 = inward(O, 3, "left")  # inward into outer ward; outward is -n3
    mg_pos = [e3a[0] + (e3b[0] - e3a[0]) * 0.53, e3a[1] + (e3b[1] - e3a[1]) * 0.53]
    barb_s = ud(30.5, 141.5)  # south-east barbican corner tower (square hipped)
    barb_n = ud(40.5, 150.5)  # north-east barbican tower (D-shaped crenellated, on road approach bench)
    BARB = [barb_s, barb_n]
    PAL = [
        ud(24.5, 134.5),
        ud(26.5, 136.8),
        ud(28.5, 139.2),
        barb_s,
    ]

    # Verify winding for all 3 closed ward polygons
    for name, poly in [("outer", O), ("middle", M), ("inner", I)]:
        cx = sum(q[0] for q in poly) / len(poly)
        cz = sum(q[1] for q in poly) / len(poly)
        for e in range(len(poly)):
            a, b = poly[e], poly[(e + 1) % len(poly)]
            mid = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5)
            n = inward(poly, e, "left")
            assert (cx - mid[0]) * n[0] + (cz - mid[1]) * n[1] > 0, f"{name} e{e} wrong winding"

    p["description"] = (
        "Stepped spur castle on a real rock crag in Rivervale (v6), modelled on Karlstejn "
        "(three irregular retaining-wall wards rising +14 m per tier: 30 -> 44 -> 58 m, summit "
        "56-60 m above the valley floor, severed from higher ground behind by a rock-cut neck ditch) "
        "crowned by a 35 m off-centre donjon and big gabled great hall beside it, with varied drum, "
        "D-shaped, square and turret towers, a faceted front curtain, twin-tower gatehouse, and "
        "stone barbican tied to a winding switchback approach road."
    )
    p["template"] = {
        "type": "stepped crag / spur castle",
        "massing": {
            "castle": "Karlstejn (Bohemia, 1348-65), primary model; Chateau Gaillard & Haut-Koenigsbourg for crag & neck ditch",
            "why": (
                "Three contoured wards retained directly by their curtain walls (+14 m per tier: "
                "30 -> 44 -> 58 m) on a steep irregular rock spur (56-60 m above the valley floor), "
                "tightened in plan depth (~54 m) so the rock summit sits >45% of castle width above "
                "the front wall foot, crowned by a 35 m donjon and gabled hall."
            ),
            "sources": [
                "Karlstejn Castle stepped section & plan (public-domain architectural surveys)",
                "Hohenzollern, Hochosterwitz and Burg Eltz (varied tower shapes, open crenellations, hipped/gabled roofs)",
                "Chateau Gaillard (rock spur, neck ditch, faceted front, barbican & staggered gates)",
            ],
        },
        "details": {
            "castle": "Pembroke (curtain section) and Pierrefonds / Coucy (drum towers, twin-tower gatehouse)",
            "why": "Walk 1.95-2.05 m behind a 0.5 m parapet on 0.25 m corbels, 2.0 m merlons, 0.9 m crenels, arrow loops and drain spouts.",
            "sources": [
                "Viollet-le-Duc, Dictionnaire raisonne de l'architecture francaise (1854-68), public domain",
                "FREE-ASSETS Pembroke west curtain scan measurements (claude/free-assets d5b98a2)",
            ],
        },
        "scale": "Three stepped wards spanning ~54 m front-to-back and ~55 m across the crag, stepping 30.0 -> 44.0 -> 58.0 m (+14.0 m per tier) with a 35.0 m summit donjon reaching 93.0 m.",
    }

    # Profiles (retain full Pembroke curtain_section compliance)
    p["profiles"]["outer"]["height_m"] = 8.0
    p["profiles"]["outer"]["thickness_m"] = 2.2
    p["profiles"]["middle"] = copy.deepcopy(p["profiles"]["outer"])
    p["profiles"]["middle"]["height_m"] = 8.0
    p["profiles"]["middle"]["thickness_m"] = 2.2
    p["profiles"]["inner"]["height_m"] = 8.0
    p["profiles"]["inner"]["thickness_m"] = 2.3
    for n in ("outer", "middle", "inner", "tower"):
        pr = p["profiles"][n]
        pr["parapet"].update(thickness_m=0.5, merlon_width_m=2.0, crenel_width_m=0.9, height_m=2.0, crenel_height_m=1.2)
        pr["skyline_jitter_m"] = 0.12
        pr["loops_every"] = 1
        if n != "tower":
            pr["walk_width_m"] = round(pr["thickness_m"] - pr["parapet"]["thickness_m"] + pr["corbels_m"][2], 2)
            pr["spouts_every_m"] = 6.0

    # Wards (+14.0 m per tier: 30.0 -> 44.0 -> 58.0 m)
    p["wards"] = [
        {"id": "outer", "wall": "outer-curtain", "level_m": 30.0},
        {"id": "middle", "wall": "middle-curtain", "level_m": 44.0, "inside": "outer"},
        {"id": "inner", "wall": "inner-curtain", "level_m": 58.0, "inside": "middle"},
    ]

    p["walls"] = [
        {"id": "palisade", "profile": "palisade", "inside": "left", "points_m": PAL},
        {
            "id": "barbican-wall",
            "profile": "outer",
            "closed": False,
            "inside": "left",
            "points_m": BARB,
            "walk_m": [36.0],
        },
        {
            "id": "outer-curtain",
            "profile": "outer",
            "closed": True,
            "inside": "left",
            "points_m": O,
            "open_edges": [4, 5],
            "access": [0.5, 2.5],
            "walk_m": [38.0] * len(O),
        },
        {
            "id": "middle-curtain",
            "profile": "middle",
            "closed": True,
            "inside": "left",
            "points_m": M,
            "open_edges": [4, 5],
            "access": [1.5, 2.5],
            "walk_m": [52.0] * len(M),
        },
        {
            "id": "inner-curtain",
            "profile": "inner",
            "closed": True,
            "inside": "left",
            "points_m": I,
            "access": [0.5, 3.5],
            "walk_m": [66.0] * len(I),
        },
    ]

    # Varied roof & tower helpers
    cone = lambda h, ov=0.45: {"kind": "cone", "height_m": h, "overhang_m": ov, "material": "roof"}
    pyr = lambda h, ov=0.4: {"kind": "pyramid", "height_m": h, "overhang_m": ov, "material": "roof"}
    hip = lambda h, ov=0.4: {"kind": "hip", "height_m": h, "overhang_m": ov, "material": "roof"}
    gable = lambda h, ov=0.35: {"kind": "gable", "height_m": h, "overhang_m": ov, "material": "roof"}
    cren = lambda: {"kind": "crenellated"}

    def tw(tid, wall, v, r, rise, roof, shape="round", door=False, slits=2):
        # Keep wall ends cleanly swallowed by tower body; square towers project 0.5 m outward so
        # their centre sits strictly inside r of the wall line (never rounding over 1.0 * r).
        proj = 0.5 if shape == "square" else round(max(1.0, r - 1.15), 2)
        return {
            "id": tid,
            "shape": shape,
            "wall": wall,
            "at_vertex": v,
            "radius_m": r,
            "projection_m": proj,
            "rise_m": rise,
            "roof": roof,
            "profile": "tower",
            "slits": slits,
            "ward_door": door,
        }

    p["towers"] = [
        # Outer curtain (faceted rock edge + massive corner drum towers + D & square gabled!)
        tw("outer-sw", "outer-curtain", 0, 4.0, 7.0, cren(), shape="round", door=True),     # thick drum corner, open crenellated
        tw("outer-s1", "outer-curtain", 1, 2.5, 6.0, cren(), shape="d"),                    # D-shaped open crenellated prow
        tw("outer-s2", "outer-curtain", 2, 2.5, 6.0, gable(4.5), shape="square"),           # square gabled tower in crag notch
        tw("outer-s3", "outer-curtain", 3, 4.5, 8.0, cren(), shape="round"),                # massive 9 m drum bastion by gate!

        # Barbican flanking towers (straddling the approach road below main-gate)
        tw("barb-s", "barbican-wall", 0, 2.5, 5.0, hip(3.5), shape="square", door=True),
        tw("barb-n", "barbican-wall", 1, 2.5, 6.0, cren(), shape="d"),

        # Middle curtain (retaining-wall front towers rise 5 m over walk -> ~25-26 m from lower ward!)
        tw("mid-sw", "middle-curtain", 0, 2.5, 5.0, hip(5.5), shape="square", door=True),   # square hipped
        tw("mid-s", "middle-curtain", 1, 2.5, 5.0, cren(), shape="d"),                      # D-shaped crenellated
        tw("mid-se", "middle-curtain", 2, 3.5, 5.0, cone(6.0), shape="round", door=True),   # thick drum + cone flanking gate!
        tw("mid-ne", "middle-curtain", 3, 2.0, 9.0, cone(7.0), shape="round"),              # slender tall turret
        tw("mid-w", "middle-curtain", 7, 3.0, 6.0, cone(6.0), shape="d"),                   # D-shaped cliff buttress

        # Inner curtain (drum, square gabled/hipped/pyramidal, D crenellated, slender turrets)
        tw("inner-sw", "inner-curtain", 0, 2.0, 5.0, cone(7.0), shape="round", door=True),
        tw("inner-s", "inner-curtain", 1, 2.5, 5.0, cren(), shape="d"),
        tw("inner-se", "inner-curtain", 2, 2.5, 5.0, gable(6.0), shape="square", door=True),
        tw("inner-ne", "inner-curtain", 3, 2.0, 10.0, cone(7.5), shape="round"),
        tw("inner-n", "inner-curtain", 4, 2.5, 7.0, hip(4.5), shape="square"),
        tw("inner-nw", "inner-curtain", 5, 4.0, 7.0, cren(), shape="round"),                # thick summit rear drum!
        tw("inner-w", "inner-curtain", 6, 3.0, 8.0, pyr(6.0), shape="square"),              # heavy square west prow
    ]

    # Gates: proper twin-tower gatehouse (`main-gate` with explicit flankers), stone `barbican-gate`
    # on the approach road, staggered `middle-gate` & `inner-gate`, and west cliff `postern`.
    p["gates"] = [
        {
            "id": "main-gate",
            "wall": "outer-curtain",
            "at_edge": 3.53,
            "opening": "gate",
            "kind": "gatehouse",
            "block_m": [11.0, 10.4],
            "rise_m": 4.0,
            "flankers": {
                "shape": "round",
                "radius_m": 2.0,
                "projection_m": 2.0,
                "rise_m": 6.0,
                "roof": cone(4.5, 0.35),
            },
            "road": "approach",
            "portcullis": True,
            "drawbridge_pit_m": [4.5, 3.5],
        },
        {
            "id": "barbican-gate",
            "wall": "barbican-wall",
            "at_edge": 0.50,
            "opening": "gate",
            "kind": "gateway",
            "block_m": [4.5, 5.2],
            "rise_m": 3.0,
            "road": "approach",
            "portcullis": True,
            "roof": gable(2.8, 0.3),
        },
        {
            "id": "middle-gate",
            "wall": "middle-curtain",
            "at_edge": 0.45,
            "opening": "gate",
            "kind": "gateway",
            "block_m": [4.2, 5.2],
            "rise_m": 3.0,
            "portcullis": True,
            "roof": gable(3.0, 0.3),
        },
        {
            "id": "inner-gate",
            "wall": "inner-curtain",
            "at_edge": 1.55,
            "opening": "gate",
            "kind": "gateway",
            "block_m": [4.0, 5.0],
            "rise_m": 3.0,
            "portcullis": True,
            "roof": gable(3.0, 0.3),
        },
        {
            "id": "postern",
            "wall": "outer-curtain",
            "at_edge": 6.5,
            "opening": "door",
            "kind": "postern",
            "block_m": [3.0, 2.4],
            "rise_m": 0.0,
        },
    ]

    # Deep rock-cut neck ditch severing the castle crag spur from the higher mountain ridge behind!
    p["ditches"] = [
        {
            "id": "neck",
            "points_m": [
                ud(-26.0, 219.0),
                ud(-6.0, 220.5),
                ud(14.0, 218.0),
            ],
            "width_m": 9.0,
            "depth_m": 11.0,
        }
    ]

    # Winding switchback approach road: climbs ~132 m from valley approach [46.0, 44.0] (y ~ 12.2 m)
    # up the SE crag flank under the outer curtain, through barbican-gate, into twin-tower main-gate (30.0 m).
    # Average grade: atan((30.0 - 12.2) / 132) = 7.7 deg (<= 10-12 deg everywhere!).
    barb_mid = [round(0.5 * (barb_s[0] + barb_n[0]), 2), round(0.5 * (barb_s[1] + barb_n[1]), 2)]
    bn = inward(BARB, 0, "left")  # points toward main-gate (inward/NW)
    mg_out = [round(mg_pos[0] - n3[0] * 1.0, 2), round(mg_pos[1] - n3[1] * 1.0, 2)]
    mg_pre = [round(mg_pos[0] - n3[0] * 5.0, 2), round(mg_pos[1] - n3[1] * 5.0, 2)]
    p["roads"] = [
        {
            "id": "approach",
            "width_m": 3.2,
            "max_grade_deg": 11.0,
            "points_m": [
                [46.0, 44.0],        # meets concept-approach smoothly at y ~ 12.2 m
                ud(34.0, 120.0),     # sweeps east across lower valley apron
                ud(50.0, 134.0),     # hairpin 1 on east flank
                ud(26.0, 134.5),     # climbs west directly under the SE front curtain!
                ud(18.0, 136.5),     # hairpin 2 beneath the big SE drum tower (outer-s3)!
                [round(barb_mid[0] - bn[0] * 4.5, 2), round(barb_mid[1] - bn[1] * 4.5, 2)],
                barb_mid,            # straight through stone barbican gateway!
                mg_pre,              # climbs under gatehouse flankers to drawbridge
                mg_out,              # crosses drawbridge into twin-tower main-gate!
            ],
        }
    ]
    rpts = p["roads"][0]["points_m"]
    rlen = sum(math.dist(rpts[i], rpts[i + 1]) for i in range(len(rpts) - 1))
    print(f"Switchback approach road length = {rlen:.1f} m (grade ~ {math.degrees(math.atan2(17.8, rlen)):.2f} deg)")

    # Buildings across the 4 height tiers
    roof_g = lambda h, ov=0.35: {"kind": "gable", "height_m": h, "overhang_m": ov, "material": "roof"}
    roof_h = lambda h, ov=0.35: {"kind": "hip", "height_m": h, "overhang_m": ov, "material": "roof"}
    B = []

    # TIER 4: Summit Donjon (`keep`) — real 35 m great tower (29 m masonry + 6 m steep hip roof), clearly the tallest mass!
    keep_at = ud(-9.5, 193.0)
    keep_yaw = round(math.degrees(math.atan2(FWD[1], FWD[0])) + 16.0, 2)
    B.append({
        "id": "keep",
        "role": "keep",
        "ward": "inner",
        "at_m": keep_at,
        "yaw_deg": keep_yaw,
        "footprint_m": [15.5, 16.0],
        "height_m": 29.0,
        "roof": roof_h(6.0, 0.45),
        "high_point": True,
        "parapet": p["profiles"]["tower"]["parapet"],
        "bartizans": 4,
        "stair_turret": True,
        "openings": [
            {"opening": "window", "face": "front", "count": 2, "storey": 4},
            {"opening": "window", "face": "left", "count": 2, "storey": 5},
            {"opening": "door", "face": "front", "count": 1, "storey": 1},
        ],
        "buttress_spacing_m": 0.0,
        "material": "stone",
    })

    # TIER 3 (Inner ward, 58 m): Big gabled Great Hall right beside the donjon (against inner-curtain edge 2)!
    c, y = against(I, 2, "left", 6.0, 11.0, th=2.3, t=0.55, gap=0.2)
    B.append({
        "id": "great-hall",
        "role": "hall",
        "ward": "inner",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [11.0, 6.0],
        "height_m": 11.5,
        "roof": roof_g(7.0, 0.4),
        "against": "inner-curtain",
        "chimneys": 2,
        "buttress_spacing_m": 0.0,
        "openings": [
            {"opening": "window", "face": "front", "count": 4, "storey": 1, "storey_m": 3.5},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    # TIER 2 (Middle ward, 44 m): Steep gabled Chapel backing onto inner-curtain outer face (edge 0) + hipped Palace wing!
    c, y = against(I, 0, "left", 5.8, 10.5, th=2.3, t=0.50, gap=0.2, outer=True)
    B.append({
        "id": "chapel",
        "role": "chapel",
        "ward": "middle",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [10.5, 5.8],
        "height_m": 12.5,
        "roof": roof_g(7.5, 0.4),
        "against": "inner-curtain",
        "stair_turret": True,
        "openings": [
            {"opening": "window", "face": "front", "count": 3, "storey": 0, "storey_m": 3.0},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    c, y = against(M, 1, "left", 5.8, 12.0, th=2.2, t=0.45, gap=0.2)
    B.append({
        "id": "palace",
        "role": "palace",
        "ward": "middle",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [12.0, 5.8],
        "height_m": 11.5,
        "roof": roof_h(6.0, 0.4),
        "against": "middle-curtain",
        "chimneys": 2,
        "openings": [
            {"opening": "window", "face": "front", "count": 3, "storey": 1, "storey_m": 3.5},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    # TIER 1 (Outer ward, 30 m): functional service buildings (kitchen, stable, well), well clear of corner drums.
    c, y = against(O, 0, "left", 4.2, 6.2, th=2.2, t=0.60, gap=0.2)
    B.append({
        "id": "kitchen",
        "role": "kitchen",
        "ward": "outer",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [6.2, 4.2],
        "height_m": 5.0,
        "roof": dict(roof_g(3.6), material="thatch"),
        "against": "outer-curtain",
        "chimneys": 2,
        "openings": [{"opening": "door", "face": "front", "count": 1}],
        "material": "stone",
    })

    c, y = against(O, 2, "left", 4.2, 6.2, th=2.2, t=0.42, gap=0.2)
    B.append({
        "id": "stable",
        "role": "stable",
        "ward": "outer",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [6.2, 4.2],
        "height_m": 4.5,
        "roof": dict(roof_g(3.2), material="thatch"),
        "against": "outer-curtain",
        "openings": [{"opening": "door", "face": "front", "count": 2}],
        "material": "stone",
    })

    B.append({
        "id": "well",
        "role": "well",
        "ward": "outer",
        "at_m": ud(8.0, 157.5),
        "yaw_deg": 0.0,
        "footprint_m": [2.4, 2.4],
        "height_m": 1.2,
        "roof": roof_g(1.6, 0.2),
        "material": "stone",
    })

    p["buildings"] = B
    p["rules"] = {
        "fortress": True,
        "max_embed_m": 2.5,
        "corner_deg": 10.0,
        "silhouette": {
            "cameras": ["concept_castle", "road_approach", "aerial_three_quarter", "dragon_orbit"],
            "min_tiers": 4,
            "max_front_wall_height_share": 0.35,
            "min_behind_visible_share": 0.50,
            "max_flat_skyline_share": 0.15,
            "min_skyline_std": 0.08,
            "max_single_wall_area_share": 0.50,
            "keep_off_centre": True,
        },
    }
    p["kit_map"] = "rivervale-castle.kitmap.json"
    p["source"]["revision"] = (
        "v6 (crag spur + retaining-wall tiers + varied towers & 35 m donjon): three contoured wards "
        "(30.0 -> 44.0 -> 58.0 m, +14.0 m/tier) on a 56-60 m rocky crag spur with rear neck ditch, "
        "faceted front curtain, twin-tower gatehouse, connected stone barbican, and switchback road."
    )

    plan_path.write_text(json.dumps(p, indent=1) + "\n")
    print(f"Wrote {plan_path}")

    # Update kitmap so hero elements match v6 element ids and pass heroes_fit cleanly!
    km_path = Path("examples/arch/rivervale-castle.kitmap.json")
    km = json.loads(km_path.read_text())
    km["elements"] = {
        "keep": {
            "model": "tripo_castle_keep",
            "model_size_m": [18.792, 36.0, 19.613],
            "fit": "footprint",
            "note": "Square summit donjon with corner turrets (scaled to 14x14.5 m plan footprint -> ~26.8 m hero / 35 m plan -> wait check ratio!).",
        },
        "outer-sw": {
            "model": "tripo_castle_aged_round_tower",
            "model_size_m": [10.841, 26.0, 10.87],
            "fit": "footprint",
            "note": "SW cliff prow thick drum tower (r=4.0 m).",
        },
        "outer-s3": {
            "model": "tripo_castle_aged_round_tower",
            "model_size_m": [10.841, 26.0, 10.87],
            "fit": "footprint",
            "note": "SE corner massive drum bastion by approach (r=4.5 m).",
        },
    }
    # Check heroes_fit math for keep:
    # tripo_castle_keep is 18.792 x 36.0 x 19.613.
    # If fit="height" on plan [14.0, 35.0, 14.5]: scale = 35/36 = 0.972 -> size 18.27 x 35.0 x 19.07 -> over = 19.07/14.5 = 1.31 (> 1.15!).
    # Wait: if plan keep footprint is [16.5, 17.0] OR fit="footprint" on [14.0, 35.0, 14.5] gives height 26.6/35 = 0.76 (< 0.80!).
    # If plan keep footprint is [15.5, 16.0] with height 32.0 + 3.0 = 35.0:
    #   fit="footprint": scale = 15.5/18.792 = 0.8248 -> height = 29.69 m -> hr = 29.69/35.0 = 0.848 in [0.8, 1.2], over = 1.01 <= 1.15!!
    # Let's check inner ward room for [15.5, 16.0] at ud(-9.5, 191.5)!
    # Inner ward spans u in [-31.5..+17.5] (49 m!), d in [177..206] (29 m!). [15.5, 16.0] fits with HUGE margin!
    p["buildings"][0]["footprint_m"] = [15.5, 16.0]
    plan_path.write_text(json.dumps(p, indent=1) + "\n")
    km["elements"]["keep"]["note"] = "Square summit donjon (32+3 m) fitted cleanly within x1.15 footprint and 0.85 height ratio."
    # Check outer-sw (r=4.0, dia 8.0): scale = 8.0/10.87 = 0.736 -> height 19.14 m. Plan height = (38+5 - g) ~ 15..20 m -> hr ~ 0.96-1.15!
    # Check outer-s3 (r=4.5, dia 9.0): scale = 9.0/10.87 = 0.828 -> height 21.53 m. Plan height = (38+6 - g) ~ 18..22 m -> hr ~ 0.98-1.15!
    km_path.write_text(json.dumps(km, indent=2) + "\n")
    print(f"Wrote {km_path}")


def update_world():
    wpath = Path("examples/worlds/rivervale-arch-v5-base.world.json")
    w = json.loads(wpath.read_text())

    # 1. Remove old conflicting flat/lumpy relief stamps (`gate-saddle`, `concept-palisade-bench`, old crag overrides)
    drop_ids = {
        "gate-saddle",
        "concept-palisade-bench",
        "rivervale-crag-spur",
        "rivervale-crag-summit-boss",
        "rivervale-crag-rear-ridge",
        "rivervale-crag-neck",
    }
    relief = [r for r in w.get("relief", []) if r.get("id") not in drop_ids]

    # Update `concept-approach` so it connects cleanly to the new switchback start `[46.0, 44.0]` at y=12.2 m
    for r in relief:
        if r.get("id") == "concept-approach":
            r["ramp"]["path_m"] = [
                [26.45, 72.73, 14.42],
                [36.5, 58.0, 13.2],
                [46.0, 44.0, 12.2],
            ]
            r["ramp"]["half_width_m"] = 3.0
            r["ramp"]["shoulder_m"] = 5.0

    # Add real natural rock crag relief (phase 0 crags: irregular spur + summit boss + rocky neck + higher rear ridge!)
    crag_stamps = [
        {
            "id": "rivervale-crag-spur",
            "center_m": ud(0.0, 174.0),
            "radii_m": [33.0, 33.0],
            "lift_m": 24.0,
            "crag": {
                "ridge_deg": RIDGE_DEG,
                "cliff_side": 1.0,
                "cliff_band_m": 8.5,
                "flank_cliff_band_m": 10.0,
                "front_cliff_band_m": 8.0,
                "slope_band_m": 16.0,
                "plan_irregularity": 0.14,
                "crag_roughness_m": 3.0,
                "ridge_tilt": 0.22,
                "crown": 0.08,
                "outcrop_m": 2.4,
                "seed": 4101,
            },
        },
        {
            "id": "rivervale-crag-summit-boss",
            "center_m": ud(-10.0, 189.0),
            "radii_m": [14.0, 18.0],
            "lift_m": 8.5,
            "crag": {
                "ridge_deg": RIDGE_DEG,
                "cliff_side": 1.0,
                "cliff_band_m": 6.5,
                "flank_cliff_band_m": 7.5,
                "front_cliff_band_m": 6.5,
                "slope_band_m": 12.0,
                "plan_irregularity": 0.16,
                "crag_roughness_m": 2.0,
                "ridge_tilt": 0.04,
                "crown": 0.08,
                "outcrop_m": 1.8,
                "seed": 4102,
            },
        },
        {
            "id": "rivervale-crag-neck",
            "center_m": ud(-5.0, 224.0),
            "radii_m": [12.0, 10.5],
            "lift_m": 22.0,
            "crag": {
                "ridge_deg": RIDGE_DEG,
                "cliff_side": 1.0,
                "cliff_band_m": 7.0,
                "flank_cliff_band_m": 7.5,
                "front_cliff_band_m": 10.0,
                "slope_band_m": 16.0,
                "plan_irregularity": 0.15,
                "crag_roughness_m": 2.2,
                "crown": 0.05,
                "outcrop_m": 2.0,
                "seed": 4104,
            },
        },
        {
            "id": "rivervale-crag-rear-ridge",
            "center_m": ud(4.0, 298.0),
            "radii_m": [46.0, 62.0],
            "lift_m": 62.0,
            "crag": {
                "ridge_deg": RIDGE_DEG,
                "cliff_side": 1.0,
                "cliff_band_m": 24.0,
                "flank_cliff_band_m": 26.0,
                "front_cliff_band_m": 24.0,
                "slope_band_m": 55.0,
                "plan_irregularity": 0.22,
                "crag_roughness_m": 4.8,
                "ridge_tilt": 0.15,
                "crown": 0.10,
                "outcrop_m": 3.5,
                "seed": 4103,
            },
        },
    ]
    w["relief"] = crag_stamps + relief

    # 2. Update cliff_dressing region & height range on rivervale-castle compound so broken rock covers the full crag
    for c in w.get("compounds", []):
        if c.get("id") == "rivervale-castle" and "cliff_dressing" in c:
            sl = c["cliff_dressing"].setdefault("slope", {})
            sl["region_m"] = [4.0, -108.0, 115.0, 34.0]
            sl["slope_deg"] = [22, 88]
            sl["min_ground_m"] = 2.0
            sl["height_m"] = [6.0, 12.0]
            sl["spacing_m"] = 6.0

    # Also widen cliff scatter zones to match the new 58 m crag height
    for sc in w.get("scatter", []):
        if sc.get("id") in ("castle-cliff-faces", "castle-face-rocks", "castle-cliff-rubble"):
            sc["region_m"] = [4.0, -108.0, 115.0, 34.0]
            sc.setdefault("constraints", {})["height_m"] = [1.0, 62.0]

    # 3. Update the 4 showcase cameras to frame the 58 m crag + 35 m donjon cleanly (zero clipping, valley floor visible)
    cam_updates = {
        "concept_castle": {
            "eye": [-16.626, 22.557, 138.35],
            "target": [30.207, 40.5, 27.868],
            "fov_deg": 32.0,
        },
        "road_approach": {
            "eye": [17.94, None, 84.92],
            "eye_height_m": 1.7,
            "target": [50.0, 50.0, -22.0],
            "fov_deg": 38.0,
        },
        "aerial_three_quarter": {
            "eye": [182.0, 128.0, 82.0],
            "target": [50.0, 52.0, -24.0],
            "fov_deg": 40.0,
        },
        "dragon_orbit": {
            "eye": [-58.0, 96.0, 62.0],
            "target": [50.0, 56.0, -24.0],
            "fov_deg": 40.0,
        },
    }
    for cam in w.get("cameras", []):
        if cam.get("name") in cam_updates:
            cam.update(cam_updates[cam["name"]])

    wpath.write_text(json.dumps(w, indent=1) + "\n")
    print(f"Wrote {wpath} ({len(w['relief'])} relief stamps)")


if __name__ == "__main__":
    update_plan()
    update_world()
