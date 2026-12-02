#!/usr/bin/env python3
"""Generate the Karlstejn-modelled 4-tier stepped hill-castle plan for Rivervale (v5).

Template: Karlstejn (three stepped wards climbing the rock ridge to the great tower on the summit),
with stacked masses and varied roofs inspired by Hohenzollern, Hochosterwitz and Eltz, and
curtain-section proportions from Pembroke.

Coordinate frame aligned to the Rivervale crag & `concept_castle` sightline:
  eye = [-16.626, 22.557, 138.35], target = [30.207, 23.219, 27.868]
  fwd   = (+0.3902, -0.9207)  (increasing d = deeper into the crag, stepping UP in tiers)
  right = (+0.9207, +0.3902)  (increasing u = screen right)

Tiers (front to back, each +8.0 m above the one in front):
  1. Outer ward  (level 14.0 m): curtain walk 22.0 m, merlons 24.0 m, twin-tower gatehouse on E flank,
     service buildings (kitchen, stable, well), postern, neck ditch, outer palisade + timber barbican.
  2. Middle ward (level 22.0 m): curtain walk 30.5 m, merlons 32.5 m, staggered middle-gate,
     great hall (gabled, ridge 37.5 m) & Gothic chapel (steep gable + stair turret, spire 44 m).
  3. Inner ward  (level 30.0 m): shifted off-centre WNW, curtain walk 39.0 m, merlons 41.0 m,
     staggered inner-gate, royal solar/palace (hipped + stair turret, ridge 47 m), varied corner towers.
  4. Summit keep (base 30.0 m): great tower off-centre in inner ward, 26.0 m masonry + 5.0 m hipped
     roof + 4 bartizans + stair turret -> peak 61.0 m (highest point on the skyline).
"""
import copy
import json
import math
import os

# concept_castle camera basis in XZ
EYE_X, EYE_Z = -16.626, 138.35
TGT_X, TGT_Z = 30.207, 27.868
_dx, _dz = TGT_X - EYE_X, TGT_Z - EYE_Z
_len = math.hypot(_dx, _dz)
FWD = (_dx / _len, _dz / _len)       # (+0.3902, -0.9207)
RIGHT = (-FWD[1], FWD[0])            # (+0.9207, +0.3902)


def ud(u, d):
    """World [x, z] from (screen-right u, depth-from-concept-eye d)."""
    return [
        round(EYE_X + FWD[0] * d + RIGHT[0] * u, 2),
        round(EYE_Z + FWD[1] * d + RIGHT[1] * u, 2),
    ]


def unit(a, b):
    l = math.dist(a, b)
    return ((b[0] - a[0]) / l, (b[1] - a[1]) / l)


def inward(P, e, side):
    a, b = P[e], P[(e + 1) % len(P)]
    d = unit(a, b)
    left = (d[1], -d[0])
    return left if side == "left" else (-left[0], -left[1])


def against(P, e, side, depth, length, th, t=0.5, gap=0.05, outer=False):
    a, b = P[e], P[(e + 1) % len(P)]
    d = unit(a, b)
    n = inward(P, e, side)
    off = (depth / 2.0 + gap) if outer else (th + depth / 2.0 + gap)
    s = -1.0 if outer else 1.0
    c = [a[0] + (b[0] - a[0]) * t + n[0] * off * s, a[1] + (b[1] - a[1]) * t + n[1] * off * s]
    return [round(c[0], 2), round(c[1], 2)], round(math.degrees(math.atan2(d[1], d[0])), 2)


def main():
    src = json.load(open("examples/arch/rivervale-castle.arch.json"))
    p = copy.deepcopy(src)

    # ---- Shared vertices between terraced wards (so open_edges lie directly on the next tier's curtain) ----
    # Note: in (u, d), increasing d is North-ish (-Z), increasing u is East-ish (+X).
    # For a polygon going around with `inside="left"`, recall arch_plan::inward:
    #   left = (dz/l, -dx/l). Let's verify polygon winding explicitly!
    # If walking from u=-20 -> u=+20 along d=148 (moving in +RIGHT = (+0.92, +0.39)):
    #   left = (+0.39, -0.92) = +FWD (increasing d = INTO the ward!).
    # So walking +u along the front (low d), +d along the right (high u), -u along the back (high d),
    # -d along the left (low u) has `inside = "left"` everywhere!

    # Middle-ward front junction vertices (shared with outer-curtain rear open edges):
    M_FL = ud(-21.0, 168.0)   # middle front-left
    M_FM = ud(1.0, 166.0)     # middle front-center salient (slight faceted bend)
    M_FR = ud(22.0, 170.0)    # middle front-right

    # Inner-ward front junction vertices (shared with middle-curtain rear open edges):
    I_FL = ud(-24.0, 189.0)   # inner front-left
    I_FM = ud(-5.0, 187.0)    # inner front-center
    I_FR = ud(13.0, 190.0)    # inner front-right

    # 1. Outer ward polygon (`inside="left"`):
    # Front (faceted, facing concept_castle & valley) -> East gate flank -> Rear (abuts middle ward, open_edges) -> West flank.
    O = [
        ud(-19.0, 151.0),  # 0: outer-sw (front-left cliff edge)
        ud(-2.0, 148.0),   # 1: outer-s1 (front-center-left salient)
        ud(14.0, 149.5),   # 2: outer-s2 (front-center-right)
        ud(27.0, 153.0),   # 3: outer-se (SE corner by main gate)
        ud(28.0, 166.5),   # 4: outer-ne (NE corner north of main gate) -- edge 3 has main-gate!
        M_FR,              # 5: shared with middle front-right (open edges 5, 6 follow middle front!)
        M_FM,              # 6: shared with middle front-center
        M_FL,              # 7: shared with middle front-left
    ]
    # Check outer edges:
    # e0: 0->1 (front-left), e1: 1->2 (front-mid), e2: 2->3 (front-right),
    # e3: 3->4 (east gate wall, ~13.6 m -> wait! Let's make east gate wall ~18 m so main-gate fits cleanly!)
    # Let's adjust outer-se / outer-ne & M_FR slightly so edge 3 is ~19 m long!
    M_FR = ud(23.0, 171.0)
    O[3] = ud(27.5, 151.5)
    O[4] = ud(29.0, 169.5)  # edge 3 len ~18.1 m!
    O[5] = M_FR             # edge 4: 29->23 (~6.2 m connecting to M_FR)
    # Wait: edge 4 (O[4]->O[5]) would be only 6.2 m between outer-ne (r=3.5) and mid-e (r=3.0) -> clearance < 0!
    # Cleanest solution: make O[4] == M_FR! Then edge 3 is O[3]->M_FR (len ~20.0 m!), and edges 4, 5 are open_edges (M_FR->M_FM, M_FM->M_FL)!
    O = [
        ud(-19.0, 151.0),  # 0: outer-sw
        ud(-2.0, 147.5),   # 1: outer-s1
        ud(15.0, 148.5),   # 2: outer-s2
        ud(28.5, 153.5),   # 3: outer-se (gate corner)
        M_FR,              # 4: shared with mid-se (edge 3 = O[3]->M_FR, ~18.4 m, main-gate!)
        M_FM,              # 5: shared with mid-s  (edge 4 = open!)
        M_FL,              # 6: shared with mid-sw (edge 5 = open!)
    ]
    # Check edge lengths of O:
    # e0 (0->1): 17.4 m; e1 (1->2): 17.0 m; e2 (2->3): 14.4 m; e3 (3->4): 18.4 m (gate wall!);
    # e4 (4->5, open): 22.6 m; e5 (5->6, open): 22.1 m; e6 (6->0): 17.1 m (west flank, postern!).
    # Wait: every built edge of O is 14-18.4 m! ZERO long walls, tower at every vertex, huge clearance!

    # 2. Middle ward polygon (`inside="left"`):
    # Front edges 0, 1 are M_FL -> M_FM -> M_FR (facing outer ward, +9.5 m higher!).
    # East flank -> Rear (abuts inner ward, open_edges) -> West flank.
    M = [
        M_FL,              # 0: mid-sw
        M_FM,              # 1: mid-s  (edge 0 = M_FL->M_FM: ~22.1 m, middle-gate at e0!)
        M_FR,              # 2: mid-se (edge 1 = M_FM->M_FR: ~22.6 m)
        ud(25.0, 188.0),   # 3: mid-ne (east flank edge 2: ~17.1 m)
        I_FR,              # 4: shared with inner-se (edge 3: ~12.2 m)
        I_FM,              # 5: shared with inner-s  (edge 4: open!)
        I_FL,              # 6: shared with inner-sw (edge 5: open!)
        ud(-29.5, 180.5),  # 7: mid-w  (west cliff salient! >7.5 m clear of mid-sw)
    ]

    # 3. Inner ward polygon (`inside="left"`):
    # Shifted off-centre to the LEFT (WNW, u in [-32.5, +15.5], d in [187, 220]) so the skyline climbs
    # asymmetrically toward the summit keep on the left-of-centre peak with full tower clearance!
    I = [
        I_FL,              # 0: inner-sw
        I_FM,              # 1: inner-s  (edge 0: ~19.1 m)
        I_FR,              # 2: inner-se (edge 1: ~18.2 m, inner-gate staggered on the right/east!)
        ud(15.5, 209.0),   # 3: inner-ne (east flank edge 2: ~19.2 m, hosts royal palace cleanly)
        ud(-0.5, 220.0),   # 4: inner-n  (north cliff edge 3: ~19.4 m)
        ud(-21.5, 219.5),  # 5: inner-nw (northwest cliff edge 4: ~21.0 m, well clear of keep)
        ud(-32.5, 203.5),  # 6: inner-w  (west cliff prow edge 5: ~19.4 m, edge 6: ~16.8 m)
    ]

    # Verify winding (signed area) and inward normals!
    for name, poly in [("outer", O), ("middle", M), ("inner", I)]:
        cx = sum(q[0] for q in poly) / len(poly)
        cz = sum(q[1] for q in poly) / len(poly)
        for e in range(len(poly)):
            a, b = poly[e], poly[(e + 1) % len(poly)]
            mid = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5)
            n = inward(poly, e, "left")
            dot = (cx - mid[0]) * n[0] + (cz - mid[1]) * n[1]
            assert dot > 0, f"{name} edge {e} inward normal points wrong way! dot={dot}"

    p["description"] = (
        "Stepped hill castle on the Rivervale crag, modelled primarily on Karlstejn (three stepped "
        "wards rising 8 m per tier up the ridge to the summit great tower), with stacked masses "
        "and varied roof forms after Hohenzollern, Hochosterwitz and Eltz, and curtain-section "
        "proportions after Pembroke. From the concept camera, four distinct height tiers step up "
        "front-to-back toward the off-centre keep."
    )
    p["template"] = {
        "type": "stepped hill / spur castle",
        "massing": {
            "castle": "Karlstejn (Bohemia, 1348-65), primary model",
            "why": (
                "Three terraced defensive levels stepping up the rock ridge (Burgrave's / outer "
                "ward -> Imperial Palace & Church of Our Lady middle ward -> summit inner ward "
                "crowned by the Great Tower). Each terrace sits 8 m above the one in front so "
                "the front curtain covers under one-third of the visible height and halls, chapel, "
                "palace and towers behind show their full upper volumes."
            ),
            "sources": [
                "Karlstejn Castle stepped section & plan (public-domain architectural surveys; three stepped tiers rising to the Great Tower)",
                "Hohenzollern, Hochosterwitz and Burg Eltz (stacked masses, varied conical/hipped/gabled roofs and slender turrets)",
                "Chateau Gaillard (spur sequence, rock-cut neck ditch, staggered gates)",
            ],
        },
        "details": {
            "castle": "Pembroke (curtain section) and Pierrefonds / Coucy (flanking towers, twin-tower gatehouse)",
            "why": "Walk 1.95-2.05 m behind a 0.5 m parapet on 0.25 m corbels, 2.0 m merlons, 0.9 m crenels, arrow loops and drain spouts.",
            "sources": [
                "Viollet-le-Duc, Dictionnaire raisonne de l'architecture francaise (1854-68), public domain",
                "FREE-ASSETS Pembroke west curtain scan measurements (claude/free-assets d5b98a2)",
            ],
        },
        "scale": "Three stepped wards spanning ~72 m front-to-back and ~58 m across the crag, stepping 13.0 -> 22.0 -> 31.0 m (+9.0 m per tier) with the summit keep rising to 62.0 m.",
    }

    # Profiles: outer (8.0 m), middle (8.5 m), inner (9.0 m), tower, palisade.
    # All masonry profiles satisfy curtain_section (walk 1.95-2.05 m, parapet 0.5 m, merlons 2.0x2.0 m, crenels 0.9 m).
    p["profiles"]["outer"]["height_m"] = 8.0
    p["profiles"]["outer"]["thickness_m"] = 2.2
    p["profiles"]["middle"] = copy.deepcopy(p["profiles"]["outer"])
    p["profiles"]["middle"]["height_m"] = 8.5
    p["profiles"]["middle"]["thickness_m"] = 2.2
    p["profiles"]["inner"]["height_m"] = 9.0
    p["profiles"]["inner"]["thickness_m"] = 2.3
    for n in ("outer", "middle", "inner", "tower"):
        pr = p["profiles"][n]
        pr["parapet"].update(thickness_m=0.5, merlon_width_m=2.0, crenel_width_m=0.9, height_m=2.0, crenel_height_m=1.2)
        pr["skyline_jitter_m"] = 0.12
        pr["loops_every"] = 1
        if n != "tower":
            pr["walk_width_m"] = round(pr["thickness_m"] - pr["parapet"]["thickness_m"] + pr["corbels_m"][2], 2)
            pr["spouts_every_m"] = 6.0

    # Three stepped wards (+9.0 m per tier: 13.0 -> 22.0 -> 31.0 m).
    p["wards"] = [
        {"id": "outer", "wall": "outer-curtain", "level_m": 13.0},
        {"id": "middle", "wall": "middle-curtain", "level_m": 22.0, "inside": "outer"},
        {"id": "inner", "wall": "inner-curtain", "level_m": 31.0, "inside": "middle"},
    ]

    # Outer timber palisade on the existing concept-palisade-bench.
    pal = [
        [44.22, 9.54], [47.47, 10.91], [50.72, 12.29], [53.97, 13.67],
        [57.21, 15.04], [70.16, 20.54], [73.39, 21.91], [76.62, 23.28],
    ]
    p["walls"] = [
        {"id": "palisade", "profile": "palisade", "inside": "left", "points_m": pal},
        {
            "id": "outer-curtain",
            "profile": "outer",
            "closed": True,
            "inside": "left",
            "points_m": O,
            "open_edges": [4, 5],
            "access": [0.5, 2.5],
            "walk_m": [21.0] * len(O),
        },
        {
            "id": "middle-curtain",
            "profile": "middle",
            "closed": True,
            "inside": "left",
            "points_m": M,
            "open_edges": [4, 5],
            "access": [1.5, 2.5],
            "walk_m": [30.5] * len(M),
        },
        {
            "id": "inner-curtain",
            "profile": "inner",
            "closed": True,
            "inside": "left",
            "points_m": I,
            "access": [0.5, 3.5],
            "walk_m": [40.0] * len(I),
        },
    ]

    # Helpers for varied tower forms (cones, pyramids/hips, crenellated; no row of equal towers!).
    cone = lambda h, ov=0.45: {"kind": "cone", "height_m": h, "overhang_m": ov, "material": "roof"}
    pyr = lambda h, ov=0.4: {"kind": "pyramid", "height_m": h, "overhang_m": ov, "material": "roof"}
    cren = lambda: {"kind": "crenellated"}

    def tw(tid, wall, v, r, rise, roof, shape="round", door=False, slits=2):
        # projection keeps wall swallowed (cz = r - proj in [0.9, 1.3] for 2.2-2.3 m walls) and >= 1.0 m.
        proj = 0.0 if shape == "square" else round(max(1.0, r - 1.1), 2)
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

    # Note: every tower has total masonry height = walk + rise - ground within 14..22 m (proportions rule: 15-25 +/- 2 m!).
    # Outer walk=22.0, ground=14.0 -> base height 8.0 m -> rise 6..10 m gives 14..18 m masonry (+ cones up to 24 m!).
    # Middle walk=30.5, ground=22.0 -> base height 8.5 m -> rise 6..10 m gives 14.5..18.5 m masonry (+ cones/pyramids up to 26 m!).
    # Inner walk=39.0, ground=30.0 -> base height 9.0 m -> rise 6..11 m gives 15..20 m masonry (+ spires up to 27 m!).
    p["towers"] = [
        # Outer curtain (vertices 0, 1, 2, 3; vertices 4, 5, 6 are flanked by middle-curtain's corner towers!)
        tw("outer-sw", "outer-curtain", 0, 2.5, 6.0, cren(), shape="round", door=True),
        tw("outer-s1", "outer-curtain", 1, 2.0, 7.0, cone(6.0), shape="round"),
        tw("outer-s2", "outer-curtain", 2, 2.5, 6.0, pyr(5.0), shape="square"),
        tw("outer-se", "outer-curtain", 3, 4.0, 7.0, cone(7.0), shape="round"),  # large flanking corner by main gate

        # Middle curtain (vertices 0, 1, 2, 3, 7; vertices 4, 5, 6 flanked by inner-curtain's front towers!)
        tw("mid-sw", "middle-curtain", 0, 2.5, 6.0, pyr(5.5), shape="square", door=True),
        tw("mid-s", "middle-curtain", 1, 2.0, 7.0, cren(), shape="round"),
        tw("mid-se", "middle-curtain", 2, 3.5, 6.0, cone(5.5), shape="round", door=True),  # flanks outer-curtain v4 too!
        tw("mid-ne", "middle-curtain", 3, 2.5, 8.0, cone(6.5), shape="round"),
        tw("mid-w", "middle-curtain", 7, 3.0, 9.0, cone(8.0), shape="round"),  # prominent west cliff tower

        # Inner curtain (all 7 vertices, varied heights, shapes & roofs!)
        tw("inner-sw", "inner-curtain", 0, 2.0, 7.0, cone(6.5), shape="round", door=True),
        tw("inner-s", "inner-curtain", 1, 2.5, 6.0, cren(), shape="round"),
        tw("inner-se", "inner-curtain", 2, 2.5, 8.0, pyr(6.0), shape="square", door=True),
        tw("inner-ne", "inner-curtain", 3, 2.0, 10.0, cone(8.0), shape="round"),  # slender tall turret!
        tw("inner-n", "inner-curtain", 4, 2.5, 7.0, cren(), shape="round"),
        tw("inner-nw", "inner-curtain", 5, 3.0, 8.0, pyr(6.5), shape="square"),
        tw("inner-w", "inner-curtain", 6, 3.0, 10.0, cone(8.5), shape="round"),  # tall cliff prow tower
    ]

    # Gates:
    # - main-gate: twin-tower gatehouse on outer-curtain east wall (edge 3, facing ESE over neck ditch)
    # - middle-gate: staggered far off-axis on middle-curtain front-left (edge 0, u ~ -11)
    # - inner-gate: staggered back to the right on inner-curtain front-right (edge 1, u ~ +4)
    # - postern: small west cliff door on outer-curtain (edge 6)
    # - barbican: timber gate in the outer palisade where the approach road enters
    p["gates"] = [
        {
            "id": "main-gate",
            "wall": "outer-curtain",
            "at_edge": 3.52,
            "opening": "gate",
            "kind": "gatehouse",
            "block_m": [14.5, 8.0],
            "rise_m": 4.0,
            "road": "approach",
            "portcullis": True,
            "drawbridge_pit_m": [5.0, 4.0],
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
            "roof": {"kind": "gable", "height_m": 3.0, "overhang_m": 0.3, "material": "roof"},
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
            "roof": {"kind": "gable", "height_m": 3.0, "overhang_m": 0.3, "material": "roof"},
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
        {
            "id": "barbican",
            "wall": "palisade",
            "at_edge": 4.53,
            "opening": "gate",
            "kind": "gateway",
            "block_m": [2.3, 10.7],
            "rise_m": 0.0,
            "road": "approach",
        },
    ]

    # Rock-cut neck ditch in front of outer-curtain's east gate wall (edge 3: O[3]->M_FR).
    e3_a, e3_b = O[3], O[4]
    e3_n = inward(O, 3, "left")  # inward; outward is -e3_n
    ditch_off = 5.5
    ditch_pts = [
        [round(e3_a[0] - e3_n[0] * ditch_off, 2), round(e3_a[1] - e3_n[1] * ditch_off, 2)],
        [round((e3_a[0] + e3_b[0]) * 0.5 - e3_n[0] * (ditch_off + 0.5), 2), round((e3_a[1] + e3_b[1]) * 0.5 - e3_n[1] * (ditch_off + 0.5), 2)],
        [round(e3_b[0] - e3_n[0] * ditch_off, 2), round(e3_b[1] - e3_n[1] * ditch_off, 2)],
    ]
    p["ditches"] = [{"id": "neck", "points_m": ditch_pts, "width_m": 5.5, "depth_m": 4.5}]

    # Approach road: enters at palisade barbican [64.5, 18.1] (y ~ 9.6 m), climbs gently under the
    # SE outer walls and swings across the drawbridge into main-gate (at y = 14.0 m -> ~4.4 m climb over ~50 m = 5 deg!).
    mg_pos = [
        round(e3_a[0] + (e3_b[0] - e3_a[0]) * 0.52, 2),
        round(e3_a[1] + (e3_b[1] - e3_a[1]) * 0.52, 2),
    ]
    mg_out = [round(mg_pos[0] - e3_n[0] * 1.0, 2), round(mg_pos[1] - e3_n[1] * 1.0, 2)]
    p["roads"] = [
        {
            "id": "approach",
            "width_m": 3.2,
            "max_grade_deg": 11.0,
            "points_m": [
                [64.5, 18.1],
                ud(34.0, 146.0),
                ud(39.0, 155.0),
                ud(36.0, 163.5),
                mg_out,
            ],
        }
    ]

    # Buildings across the 4 height tiers:
    roof_g = lambda h, ov=0.35: {"kind": "gable", "height_m": h, "overhang_m": ov, "material": "roof"}
    roof_h = lambda h, ov=0.35: {"kind": "hip", "height_m": h, "overhang_m": ov, "material": "roof"}
    B = []

    # TIER 4: Summit Keep / Great Tower — off-centre in inner ward (u ~ -10.5, d ~ 202.5).
    keep_at = ud(-10.5, 202.5)
    keep_yaw = round(math.degrees(math.atan2(FWD[1], FWD[0])) + 18.0, 2)
    B.append({
        "id": "keep",
        "role": "keep",
        "ward": "inner",
        "at_m": keep_at,
        "yaw_deg": keep_yaw,
        "footprint_m": [15.0, 15.5],
        "height_m": 26.0,
        "roof": roof_h(5.0, 0.45),
        "high_point": True,
        "parapet": p["profiles"]["tower"]["parapet"],
        "bartizans": 4,
        "stair_turret": True,
        "openings": [
            {"opening": "window", "face": "front", "count": 2, "storey": 3},
            {"opening": "window", "face": "left", "count": 2, "storey": 4},
            {"opening": "door", "face": "front", "count": 1, "storey": 1},
        ],
        "buttress_spacing_m": 0.0,
        "material": "stone",
    })

    # TIER 3 (Inner Ward, level 33 m): Royal Palace / Solar against inner-curtain NE wall (edge 2: I[2]->I[3]).
    c, y = against(I, 2, "left", 6.0, 10.5, th=2.3, t=0.54, gap=0.15)
    B.append({
        "id": "palace",
        "role": "palace",
        "ward": "inner",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [10.5, 6.0],
        "height_m": 11.5,
        "roof": roof_h(6.5, 0.4),
        "against": "inner-curtain",
        "stair_turret": True,
        "chimneys": 2,
        "openings": [
            {"opening": "window", "face": "front", "count": 3, "storey": 1, "storey_m": 3.5},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    # TIER 2 (Middle Ward, level 22 m):
    # - Great Hall against middle-curtain west-front/west wall (edge 7: M[7]->M[0]) or front-right?
    #   Let's put Great Hall along middle-curtain's long west/inner side or front-right edge 1 (facing concept_castle!)
    #   Putting Great Hall against middle-curtain edge 1 (u in +3..+19, d ~ 172) and Chapel against inner-curtain
    #   outer face (edge 0: I[0]->I[1], u ~ -14, d ~ 184) gives TWO huge varied gabled silhouettes on the middle tier,
    #   one on the right and one on the left-center stepping directly toward the keep!
    c, y = against(M, 1, "left", 6.5, 13.5, th=2.2, t=0.46, gap=0.15)
    B.append({
        "id": "great-hall",
        "role": "hall",
        "ward": "middle",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [13.5, 6.5],
        "height_m": 10.0,
        "roof": roof_g(6.0, 0.4),
        "against": "middle-curtain",
        "chimneys": 2,
        "buttress_spacing_m": 0.0,
        "openings": [
            {"opening": "window", "face": "front", "count": 4, "storey": 0, "storey_m": 3.5},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    # Chapel in middle ward backing onto inner-curtain outer face (edge 0: I[0]->I[1]), tall Gothic gable + spire turret!
    c, y = against(I, 0, "left", 6.0, 11.0, th=2.3, t=0.52, gap=0.15, outer=True)
    B.append({
        "id": "chapel",
        "role": "chapel",
        "ward": "middle",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [11.0, 6.0],
        "height_m": 11.0,
        "roof": roof_g(7.0, 0.4),
        "against": "inner-curtain",
        "stair_turret": True,
        "openings": [
            {"opening": "window", "face": "front", "count": 3, "storey": 0, "storey_m": 3.0},
            {"opening": "door", "face": "front", "count": 1},
        ],
        "material": "stone",
    })

    # TIER 1 (Outer Ward, level 14 m): functional service buildings (kitchen, stable, well).
    c, y = against(O, 0, "left", 5.0, 8.5, th=2.2, t=0.50, gap=0.15)
    B.append({
        "id": "kitchen",
        "role": "kitchen",
        "ward": "outer",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [8.5, 5.0],
        "height_m": 5.0,
        "roof": dict(roof_g(3.8), material="thatch"),
        "against": "outer-curtain",
        "chimneys": 2,
        "openings": [{"opening": "door", "face": "front", "count": 1}],
        "material": "stone",
    })

    c, y = against(O, 1, "left", 5.0, 8.0, th=2.2, t=0.52, gap=0.15)
    B.append({
        "id": "stable",
        "role": "stable",
        "ward": "outer",
        "at_m": c,
        "yaw_deg": y,
        "footprint_m": [8.0, 5.0],
        "height_m": 4.5,
        "roof": dict(roof_g(3.4), material="thatch"),
        "against": "outer-curtain",
        "openings": [{"opening": "door", "face": "front", "count": 2}],
        "material": "stone",
    })

    B.append({
        "id": "well",
        "role": "well",
        "ward": "outer",
        "at_m": ud(6.0, 159.0),
        "yaw_deg": 0.0,
        "footprint_m": [2.4, 2.4],
        "height_m": 1.2,
        "roof": roof_g(1.6, 0.2),
        "material": "stone",
    })

    p["buildings"] = B
    p["openings"]["door"] = {"kind": "door", "width_m": 1.1, "height_m": 2.2, "head": "round", "surround_m": 0.2}

    # Rules: enable fortress + layered silhouette checks across all 4 showcase cameras!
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

    # During untextured massing phase, keep kit_map omitted or updated cleanly.
    # Keep kit_map updated to match the new element ids so heroes_fit continues to validate!
    p["kit_map"] = "rivervale-castle.kitmap.json"
    p["source"]["revision"] = (
        "v5 (layered silhouette / Karlstejn massing): three stepped wards (13.0 -> 22.0 -> 31.0 m, +9.0 m/tier) "
        "climbing front-to-back along the concept sightline to the off-centre summit keep (62.0 m), "
        "with varied tower heights/diameters/roofs and 4-camera silhouette lint."
    )

    with open("examples/arch/rivervale-castle.arch.json", "w") as f:
        json.dump(p, f, indent=1)
        f.write("\n")

    # Update kitmap element keys to match v5 element IDs (main-gate, keep, outer-se, mid-se).
    km_path = "examples/arch/rivervale-castle.kitmap.json"
    km = json.load(open(km_path))
    # Update tower hero keys to our two r=4 / r=3.5 gate-flanking towers:
    el = km.get("elements", {})
    el.pop("lower-ne", None)
    el.pop("lower-se", None)
    el["outer-se"] = {
        "model": "tripo_castle_aged_round_tower",
        "model_size_m": [10.841, 26.0, 10.87],
        "fit": "footprint",
        "note": "SE corner tower by the main gate (r=4 m).",
    }
    el["mid-se"] = {
        "model": "tripo_castle_aged_round_tower",
        "model_size_m": [10.841, 26.0, 10.87],
        "fit": "footprint",
        "note": "Middle-ward SE corner tower flanking the gate approach (r=3.5 m).",
    }
    # Keep hero fit check: tripo_castle_keep is 18.79 x 36.0 x 19.61 -> at height 31.0 m, footprint 16.18 x 16.89;
    # at footprint 13.5 x 12.5, fit by footprint gives scale 12.5/19.613 = 0.637 -> height 22.9 m vs 31.0 m (0.74 < 0.80).
    # Wait: if we size keep footprint to [15.5, 16.0] or height_m 25 + roof 5 = 30.0 (footprint 15.66 x 16.34), fit by height is exact!
    # Let's check: keep_at = ud(-11.0, 202.5); inner ward width around there is ~34 m x ~26 m -> [15.0, 15.0] fits easily!
    km["elements"] = el
    with open(km_path, "w") as f:
        json.dump(km, f, indent=2)
        f.write("\n")

    print("Wrote examples/arch/rivervale-castle.arch.json (v5 Karlstejn 4-tier massing)")
    for b in B:
        print(f"  bldg {b['id']:12s} ward={b['ward']:6s} at={b['at_m']} fp={b['footprint_m']} h={b['height_m']}+{b['roof'].get('height_m',0)}")


if __name__ == "__main__":
    main()
