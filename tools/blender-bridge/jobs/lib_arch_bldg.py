# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Unique pieces of the `arch-kit` job: gatehouses, buildings (keep, hall, ...), windmills and
# their footings. Same conventions as lib_arch (engine axes, Builder faces, slot names).
#   gatehouse: centred on x = 0 along the wall, outer face z = 0, ward toward +Z, y = 0 at the
#              ground line.
#   building:  centred on the origin, local +X along the long axis, y = 0 at the ground line.
#   windmill:  tower axis on the origin, the sails on the local -Z side.
import math

from lib_arch import TAU, Builder, _hash01, _ring, slate_cone, worn_block

UP = (0.0, 1.0, 0.0)


def _arch_opening(b, x0, x1, spring, z0, z1, mat, steps=10, pointed=False):
    """Stone above an opening's arch between spring line and crown: thin vertical slices whose
    bottoms follow the arch (round or pointed), so the opening reads as an arch."""
    w = (x1 - x0) / 2
    cx = (x0 + x1) / 2
    rise = w * (1.4 if pointed else 1.0)
    for i in range(steps):
        a, c = x0 + 2 * w * i / steps, x0 + 2 * w * (i + 1) / steps
        m = (a + c) / 2 - cx
        u = abs(m) / w
        if pointed:
            y = spring + rise * math.sqrt(max(0.0, 1 - (u * 0.75 + 0.25) ** 2)) / math.sqrt(1 - 0.0625)
        else:
            y = spring + w * math.sqrt(max(0.0, 1 - u * u))
        b.box(a, c, y, spring + rise + 0.05, z0, z1, mat, skip=("y1",))


def _merlons(b, x0, x1, y, pa, z0, z1, stone, trim, seed, lod, wear=0.06):
    ph, ch = pa["height_m"], pa["crenel_height_m"]
    mw, cw = pa["merlon_width_m"], pa["crenel_width_m"]
    sill = ph - ch
    b.box(x0, x1, y, y + sill, z0, z1, stone, skip=("y0",))
    L = x1 - x0
    n = max(1, int(round((L + cw) / (mw + cw))))
    w = (L - (n - 1) * cw) / n
    for k in range(n):
        a = x0 + k * (w + cw)
        worn_block(b, a, a + w, y + sill, y + ph, z0, z1, stone, seed + (k,), wear if lod < 2 else 0.0, skip=("y0",))
        if pa.get("cap_m", 0) > 0 and lod < 2:
            b.box(a - 0.03, a + w + 0.03, y + ph - wear * 0.5, y + ph - wear * 0.5 + pa["cap_m"], z0 - 0.04, z1 + 0.04, trim)


def _parapet_ring_box(b, hx, hz, y, pa, stone, trim, seed, lod, out=0.0):
    """Crenellated parapet around a rectangle [-hx, hx] x [-hz, hz] (outer edge `out` beyond it)."""
    pt = pa["thickness_m"]
    X, Z = hx + out, hz + out
    _merlons(b, -X, X, y, pa, -Z, -Z + pt, stone, trim, seed + ("s",), lod)
    _merlons(b, -X, X, y, pa, Z - pt, Z, stone, trim, seed + ("n",), lod)
    # Short sides as boxes rotated into x: build along z with swapped axes.
    for sx in (-1, 1):
        x0 = sx * X - (pt if sx > 0 else 0.0)
        b.box(x0, x0 + pt, y, y + pa["height_m"] - pa["crenel_height_m"], -Z + pt, Z - pt, stone, skip=("y0",))
        n = max(1, int(round(2 * Z / (pa["merlon_width_m"] + pa["crenel_width_m"]))))
        step = (2 * Z - 2 * pt) / n
        for k in range(n):
            z0 = -Z + pt + k * step + pa["crenel_width_m"] / 2
            z1 = z0 + step - pa["crenel_width_m"]
            if z1 > z0:
                worn_block(b, x0, x0 + pt, y + pa["height_m"] - pa["crenel_height_m"], y + pa["height_m"], z0, z1, stone, seed + (sx, k), 0.05 if lod < 2 else 0.0, skip=("y0",))


def _corbel_band(b, hx, hz, y, drop, out, spacing, mat, lod):
    if lod >= 2:
        b.box(-hx - out * 0.5, hx + out * 0.5, y - drop, y, -hz - out * 0.5, hz + out * 0.5, mat, skip=())
        return
    for (ax, half, sign_axis) in ((0, hx, hz), (2, hz, hx)):
        n = max(2, int(round(2 * half / spacing)))
        for k in range(n):
            u = -half + (k + 0.5) * 2 * half / n
            for s in (-1, 1):
                if ax == 0:
                    b.box(u - 0.15, u + 0.15, y - drop, y, s * sign_axis - (out if s < 0 else 0), s * sign_axis + (out if s > 0 else 0), mat)
                else:
                    b.box(s * sign_axis - (out if s < 0 else 0), s * sign_axis + (out if s > 0 else 0), y - drop, y, u - 0.15, u + 0.15, mat)


def _quoin_column(b, cx, cz, y0, y1, mas, mat, lod, sx, sz):
    """Dressed corner stones at a rectangle corner (cx, cz), alternating along the two faces."""
    if lod > 0:
        return
    qh, ql = mas["quoin_m"]
    jd = mas["joint_depth_m"]
    y, k = y0, 0
    while y < y1 - 0.05:
        top = min(y1, y + qh)
        la, lb = (ql, ql * 0.55) if k % 2 == 0 else (ql * 0.55, ql)
        # Along x from the corner, proud of the z face; and along z, proud of the x face.
        xa = sorted((cx, cx - sx * la))
        b.box(xa[0], xa[1], y + 0.01, top - 0.01, cz - (jd if sz < 0 else 0), cz + (jd if sz > 0 else 0), mat)
        za = sorted((cz, cz - sz * lb))
        b.box(cx - (jd if sx < 0 else 0), cx + (jd if sx > 0 else 0), y + 0.01, top - 0.01, za[0], za[1], mat)
        y = top
        k += 1


def _openings_on_box(b, bld, hx, hz, base, plan, stone, trim, lod):
    """Windows and doors from the plan's `openings` uses, spread along each face."""
    for use in bld.get("openings", []):
        o = plan["openings"].get(use["opening"])
        if not o:
            continue
        face = use["face"]
        n = int(use["count"])
        storey = int(use.get("storey", 0))
        sm = float(use.get("storey_m", 4.0))
        y = base + storey * sm + o.get("sill_m", 0.0) + o["height_m"] / 2
        along = 2 * hx if face in ("front", "back") else 2 * hz
        for i in range(n):
            u = -along / 2 + (i + 0.5) * along / n
            if face in ("front", "back"):
                zf = hz if face == "front" else -hz
                s = 1 if face == "front" else -1
                _recess_xy(b, u, y, o["width_m"], o["height_m"], zf, s, stone, trim, lod, o.get("head") == "pointed")
            else:
                xf = hx if face == "right" else -hx
                s = 1 if face == "right" else -1
                _recess_zy(b, u, y, o["width_m"], o["height_m"], xf, s, stone, trim, lod)


def _recess_xy(b, cx, cy, w, h, zf, s, stone, trim, lod, pointed=False):
    """Splayed opening on a face z = zf facing s*Z: surround proud, a 0.6 m deep dark recess
    (the reveals splay inward), drawn over the wall face."""
    hw, fr, fd, dep = w / 2, 0.18, 0.05, 0.6
    if lod < 2:
        for (x0, x1, y0, y1) in ((cx - hw - fr, cx - hw, cy - h / 2, cy + h / 2), (cx + hw, cx + hw + fr, cy - h / 2, cy + h / 2),
                                 (cx - hw - fr, cx + hw + fr, cy - h / 2 - fr, cy - h / 2), (cx - hw - fr, cx + hw + fr, cy + h / 2, cy + h / 2 + fr)):
            za, zb = sorted((zf, zf + s * fd))
            b.box(x0, x1, y0, y1, za, zb, trim)
    o = zf + s * 0.004
    P = lambda x, y, d: (x, y, o - s * d)
    hb = hw + 0.15
    for q in ([P(cx - hw, cy - h / 2, 0), P(cx + hw, cy - h / 2, 0), P(cx + hb, cy - h / 2 - 0.08, dep), P(cx - hb, cy - h / 2 - 0.08, dep)],
              [P(cx - hw, cy + h / 2, 0), P(cx - hb, cy + h / 2 + 0.08, dep), P(cx + hb, cy + h / 2 + 0.08, dep), P(cx + hw, cy + h / 2, 0)],
              [P(cx - hw, cy - h / 2, 0), P(cx - hb, cy - h / 2 - 0.08, dep), P(cx - hb, cy + h / 2 + 0.08, dep), P(cx - hw, cy + h / 2, 0)],
              [P(cx + hw, cy - h / 2, 0), P(cx + hw, cy + h / 2, 0), P(cx + hb, cy + h / 2 + 0.08, dep), P(cx + hb, cy - h / 2 - 0.08, dep)]):
        c = tuple(sum(v[k] for v in q) / 4 for k in range(3))
        b.face(q, stone, (2 * c[0] - cx, 2 * c[1] - cy, c[2]))
    b.face([P(cx - hb, cy - h / 2 - 0.08, dep), P(cx + hb, cy - h / 2 - 0.08, dep), P(cx + hb, cy + h / 2 + 0.08, dep), P(cx - hb, cy + h / 2 + 0.08, dep)], "timber", (cx, cy, o - s * (dep + 1)))


def _recess_zy(b, cz, cy, w, h, xf, s, stone, trim, lod):
    hw, fr, fd, dep = w / 2, 0.18, 0.05, 0.6
    if lod < 2:
        for (z0, z1, y0, y1) in ((cz - hw - fr, cz - hw, cy - h / 2, cy + h / 2), (cz + hw, cz + hw + fr, cy - h / 2, cy + h / 2),
                                 (cz - hw - fr, cz + hw + fr, cy - h / 2 - fr, cy - h / 2), (cz - hw - fr, cz + hw + fr, cy + h / 2, cy + h / 2 + fr)):
            xa, xb = sorted((xf, xf + s * fd))
            b.box(xa, xb, y0, y1, z0, z1, trim)
    o = xf + s * 0.004
    b.face([(o, cy - h / 2, cz - hw), (o, cy - h / 2, cz + hw), (o, cy + h / 2, cz + hw), (o, cy + h / 2, cz - hw)], "timber", (o - s, cy, cz))


def _body_box(b, hx, hz, y0, y1, mat):
    b.box(-hx, hx, y0, y1, -hz, hz, mat)


def well(plan, params, lod):
    """A well: a round stone kerb, two timber posts, a windlass and a small gabled canopy."""
    b = Builder()
    seg = (20, 12, 8)[lod]
    b.frustum(1.2, 1.2, 0.0, 0.9, seg, params.get("material", "stone"), cap0=True)
    b.frustum(0.9, 0.9, 0.0, 0.9, seg, params.get("material", "stone"))
    b.face([_ring(0.9, TAU * k / seg, 0.85) for k in range(seg)], "timber", (0.0, 2.0, 0.0))
    for sx in (-1, 1):
        b.box(sx * 1.05 - 0.08, sx * 1.05 + 0.08, 0.9, 2.6, -0.08, 0.08, "timber")
    b.box(-1.0, 1.0, 1.9, 2.05, -0.06, 0.06, "timber")
    _gable(b, 1.4, 1.0, 2.6, 0.8, params["roof"].get("material", "roof"), "timber", 0.0, 0.0)
    return b


def building(plan, params, lod):
    """Keep / hall / chapel / house body from plan data: quoined masonry box, string course,
    windows and doors with splayed reveals, then either a corbelled crenellated parapet with a
    pyramid or hipped roof inside (keeps), or a gable roof with chimneys and buttresses (halls)."""
    if params.get("role") == "well":
        return well(plan, params, lod)
    mat_s = params.get("material", "stone")
    trim = "trim" if "trim" in plan["materials"] else mat_s
    mas = plan["masonry"]
    L, W = params["footprint_m"]
    H = float(params["height_m"])
    hx, hz = L / 2, W / 2
    seed = (params["id"],)
    b = Builder()
    _body_box(b, hx, hz, 0.0, H, mat_s)
    for sx in (-1, 1):
        for sz in (-1, 1):
            _quoin_column(b, sx * hx, sz * hz, 0.0, H, mas, trim, lod, sx, sz)
    # Plinth course and string course.
    if lod < 2:
        b.box(-hx - 0.12, hx + 0.12, 0.0, 0.45, -hz - 0.12, hz + 0.12, trim, skip=("y0",))
        b.box(-hx - 0.06, hx + 0.06, H * 0.55, H * 0.55 + 0.2, -hz - 0.06, hz + 0.06, trim)
    _openings_on_box(b, params, hx, hz, 0.0, plan, mat_s, trim, lod)
    # Buttresses along the long sides.
    bs = float(params.get("buttress_spacing_m", 0.0))
    if bs > 0 and lod < 2:
        n = max(1, int(L / bs) - 1)
        for i in range(n):
            u = -hx + (i + 1) * L / (n + 1)
            for s in (-1, 1):
                z0, z1 = sorted((s * hz, s * (hz + 0.7)))
                b.box(u - 0.4, u + 0.4, 0.0, H * 0.8, z0, z1, mat_s, skip=())
                z0, z1 = sorted((s * hz, s * (hz + 0.4)))
                b.box(u - 0.4, u + 0.4, H * 0.8, H * 0.95, z0, z1, mat_s)
    roof = params["roof"]
    pa = params.get("parapet")
    rmat = roof.get("material", "roof")
    if pa:
        # Corbelled parapet, roof inside it.
        _corbel_band(b, hx, hz, H, 0.5, 0.3, 0.8, mat_s, lod)
        b.box(-hx - 0.3, hx + 0.3, H, H + 0.25, -hz - 0.3, hz + 0.3, mat_s, skip=("y1",))
        _parapet_ring_box(b, hx, hz, H + 0.25, pa, mat_s, trim, seed, lod, out=0.3)
        rh = float(roof.get("height_m", 0.0))
        if roof["kind"] in ("pyramid", "hip", "gable") and rh > 0:
            ri = min(hx, hz) - 0.4
            _pyramid(b, hx - 0.5, hz - 0.5, H + 0.25, rh, rmat)
        # Bartizans at the corners and a stair turret.
        nb = int(params.get("bartizans", 0))
        for i, (sx, sz) in enumerate(((1, 1), (-1, 1), (-1, -1), (1, -1))[:nb]):
            _bartizan(b, sx * (hx + 0.3), sz * (hz + 0.3), H - 1.2, pa, mat_s, trim, rmat, seed + (i,), lod)
        if params.get("stair_turret"):
            _turret(b, hx - 0.2, -hz + 0.2, 0.0, H + pa["height_m"] + 3.5, 1.7, mat_s, rmat, trim, lod)
    else:
        rh = float(roof.get("height_m", 3.0))
        ov = float(roof.get("overhang_m", 0.3))
        _gable(b, hx + ov, hz + ov, H, rh, rmat, mat_s, hx, hz)
        for i in range(int(params.get("chimneys", 0))):
            u = -hx * 0.6 + i * (1.2 * hx / max(1, int(params.get("chimneys", 0)) - 1 or 1))
            b.box(u - 0.45, u + 0.45, H + rh * 0.5, H + rh + 1.4, -0.45, 0.45, mat_s)
            if lod < 2:
                b.box(u - 0.55, u + 0.55, H + rh + 1.4, H + rh + 1.6, -0.55, 0.55, trim)
    return b


def _pyramid(b, hx, hz, y, h, mat):
    apex = (0.0, y + h, 0.0)
    c = [(-hx, y, -hz), (hx, y, -hz), (hx, y, hz), (-hx, y, hz)]
    for i in range(4):
        b.face([c[i], c[(i + 1) % 4], apex], mat, (0.0, y + h * 0.3, 0.0), proj="box_slope")


def _gable(b, hx, hz, y, h, mat, wall, wx, wz):
    """Gable roof along x: two slopes, the gable ends filled with wall stone."""
    ridge = [(-hx, y + h, 0.0), (hx, y + h, 0.0)]
    for s in (-1, 1):
        q = [(-hx, y, s * hz), (hx, y, s * hz), ridge[1], ridge[0]]
        b.face(q, mat, (0.0, y, 0.0), proj="box_slope")
        b.face([(-hx, y - 0.01, s * hz), (hx, y - 0.01, s * hz), (hx, y - 0.01, 0.0), (-hx, y - 0.01, 0.0)], mat, (0.0, y + 1.0, 0.0))
    if wx > 0 and wz > 0:
        for sx in (-1, 1):
            b.face([(sx * wx, y, -wz), (sx * wx, y, wz), (sx * wx, y + h * wz / hz, 0.0)], wall, (0.0, y + h * 0.3, 0.0))


def _bartizan(b, cx, cz, y, pa, stone, trim, roof, seed, lod):
    """Corbelled corner turret: a cone of corbels, a short round body, a pointed cap."""
    r = 1.1
    seg = (20, 12, 8)[lod]
    g = Builder()
    g.frustum(0.2, r, 0.0, 1.2, seg, stone, cap0=True)
    g.frustum(r, r, 1.2, 1.2 + 2.6, seg, stone)
    slate_cone(g, r, 0.2, 2.6, seg, roof, lod, roof)
    for f in g.faces:
        f["v"] = [(v[0] + cx, v[1] + y + (3.8 if f["mat"] == roof else 0.0), v[2] + cz) for v in f["v"]]
        if f.get("axis") is not None:
            f["axis"] = f["axis"] + y + 3.8
        if f.get("c") is not None:
            f["c"] = (f["c"][0] + cx, f["c"][1] + cz)
        else:
            f["c"] = (cx, cz)
        b.faces.append(f)


def _turret(b, cx, cz, y0, y1, r, stone, roof, trim, lod):
    seg = (24, 16, 8)[lod]
    g = Builder()
    g.frustum(r, r, y0, y1, seg, stone, cap1=True)
    slate_cone(g, r, 0.25, 3.4, seg, roof, lod, roof)
    for f in g.faces:
        dy = y1 if f["mat"] == roof else 0.0
        f["v"] = [(v[0] + cx, v[1] + dy, v[2] + cz) for v in f["v"]]
        if f.get("axis") is not None:
            f["axis"] = f["axis"] + dy
        f["c"] = (cx, cz)
        b.faces.append(f)


def gatehouse(plan, params, lod):
    """Twin-tower gatehouse (or a plain gateway): a block across the curtain with an arched
    passage, a portcullis in its groove, timber doors behind, two half-round towers on the
    field side (gatehouse), a corbelled crenellated top."""
    pr = plan["profiles"][params["profile"]]
    stone = pr["material"]
    trim = pr.get("trim") or stone
    D, Wd = params["block_m"]
    H = float(params["height_m"])
    rise = float(params.get("rise_m", 0.0))
    ow, oh = params["opening_m"]
    top = H + rise
    hw = Wd / 2
    z0, z1 = -0.6, D - 0.6
    b = Builder()
    gw = ow / 2
    # Piers either side of the passage, and the stone over the arch.
    b.box(-hw, -gw, 0.0, top, z0, z1, stone)
    b.box(gw, hw, 0.0, top, z0, z1, stone)
    spring = oh - gw
    b.box(-gw, gw, oh + 0.6, top, z0, z1, stone, skip=("y0",))
    _arch_opening(b, -gw, gw, spring, z0, z1, stone, steps=12 if lod == 0 else 6, pointed=params.get("head") == "pointed")
    # Dressed voussoirs (arch ring) on the field face.
    if lod < 2:
        n = 9
        for i in range(n):
            t0, t1 = math.pi * i / n, math.pi * (i + 1) / n
            tm = (t0 + t1) / 2
            rr = gw + 0.25
            cx, cy = -math.cos(tm) * rr, spring + math.sin(tm) * rr
            b.box(cx - 0.18, cx + 0.18, cy - 0.18, cy + 0.18, z0 - 0.06, z0 + 0.02, trim)
    # Drawbridge over a stone-lined pit in front of the gate.
    pit = params.get("drawbridge_pit_m")
    if pit:
        pl, pd = pit
        for sx in (-1, 1):
            xa, xb = sorted((sx * (gw + 0.4), sx * (gw + 1.2)))
            b.box(xa, xb, -pd, 0.0, z0 - pl, z0, stone, skip=("y1",))
        b.box(-gw - 0.4, gw + 0.4, -pd - 0.3, -pd, z0 - pl, z0, stone, skip=("y0",))
        b.box(-gw - 0.4, gw + 0.4, -pd, 0.0, z0 - pl - 0.6, z0 - pl, stone, skip=("y1",))
        b.box(-gw + 0.1, gw - 0.1, -0.05, 0.2, z0 - pl - 0.2, z0, "timber")
        if lod < 2:
            for sx in (-1, 1):
                b.box(sx * (gw - 0.25) - 0.05, sx * (gw - 0.25) + 0.05, 0.2, oh * 0.9, z0 - 0.15, z0 - 0.05, "timber")
    # Passage ceiling, portcullis and doors.
    if lod < 2 and params.get("portcullis", True) and params.get("kind") != "postern":
        pz = z0 + 0.8
        for i in range(7):
            x = -gw + 0.1 + i * (2 * gw - 0.2) / 6
            b.box(x - 0.05, x + 0.05, 1.4, spring + gw * 0.8, pz - 0.05, pz + 0.05, "timber")
        for y in (1.6, 2.4, 3.2):
            b.box(-gw + 0.05, gw - 0.05, y - 0.04, y + 0.04, pz - 0.06, pz + 0.06, "timber")
    if lod < 2:
        b.box(-gw, gw, 0.0, oh - 0.2, z1 - 1.2, z1 - 1.05, "timber")
    # Corbelled crenellated top.
    pa = pr.get("parapet")
    if pa:
        g = Builder()
        _parapet_ring_box(g, hw, (z1 - z0) / 2, 0.0, pa, stone, trim, ("gate",), lod, out=0.0)
        zc = (z0 + z1) / 2
        for f in g.faces:
            f["v"] = [(v[0], v[1] + top, v[2] + zc) for v in f["v"]]
            b.faces.append(f)
    # Twin half-round towers on the field side.
    if params.get("kind") == "gatehouse":
        r = min(2.6, Wd / 4)
        seg = (32, 16, 10)[lod]
        th = top + 2.5
        for sx in (-1, 1):
            cx = sx * (hw - r)
            g = Builder()
            g.frustum(r + 0.4, r, 0.0, 1.6, seg, stone, a0=-math.pi / 2, a1=math.pi / 2)
            g.frustum(r, r, 1.6, th, seg, stone, a0=-math.pi / 2, a1=math.pi / 2)
            if pa:
                for k in range(10):
                    ta = -math.pi / 2 + math.pi * k / 10
                    tb = ta + math.pi / 10 * 0.62
                    g.arc_block(r - pa["thickness_m"], r + 0.15, ta, tb, th, th + pa["crenel_height_m"], stone)
                g.arc_block(r - pa["thickness_m"], r + 0.15, -math.pi / 2, math.pi / 2, th - 0.9, th, stone, steps=8)
            for f in g.faces:
                f["v"] = [(v[0] + cx, v[1], v[2] + 0.0) for v in f["v"]]
                f["c"] = (cx, 0.0)
                b.faces.append(f)
            # Loops on the towers.
            if lod < 2:
                for yy in (3.0, 7.0):
                    if yy < th - 1:
                        b.box(cx - 0.07, cx + 0.07, yy, yy + 1.3, -r - 0.05, -r + 0.02, "timber")
                        b.box(cx - 0.2, cx + 0.2, yy - 0.15, yy + 1.45, -r - 0.07, -r - 0.02, trim)
    return b


def windmill(plan, params, lod):
    """Existing static export, preserving face order, materials and coordinates."""
    body, rotor, _ = windmill_parts(plan, params, lod)
    body.faces.extend(rotor.faces)
    return body


def windmill_parts(plan, params, lod):
    """Return the stationary tower/axle, moving sails, and shared pivot in model metres."""
    r0, r1 = params["radius_m"]
    H = float(params["height_m"])
    stone = params.get("material", "stone")
    trim = "trim" if "trim" in plan["materials"] else stone
    cap = params["cap"]
    sails = params["sails"]
    smat = sails.get("material", "timber")
    seg = (40, 20, 10)[lod]
    b = Builder()
    b.frustum(r0, r1, 0.0, H, seg, stone, cap0=True, cap1=True)
    if lod < 2:
        b.frustum(r1 + 0.15, r1 + 0.15, H - 0.3, H, seg, trim, cap0=True, cap1=True)
    g = Builder()
    slate_cone(g, r1, float(cap.get("overhang_m", 0.4)), float(cap.get("height_m", 4.0)), seg, cap.get("material", "roof"), lod, cap.get("material", "roof"))
    for f in g.faces:
        f["v"] = [(v[0], v[1] + H, v[2]) for v in f["v"]]
        if f.get("axis") is not None:
            f["axis"] += H
        b.faces.append(f)
    # Door (back, +Z) and windows on the front quarter.
    if lod < 2:
        rz = r0 - (r0 - r1) * 0.1
        b.box(-0.6, 0.6, 0.0, 2.3, rz - 0.15, rz + 0.08, "timber")
        b.box(-0.8, 0.8, 2.3, 2.5, rz - 0.1, rz + 0.12, trim)
        for yy, xx in ((H * 0.45, 0.0), (H * 0.75, 0.0)):
            rr = r0 + (r1 - r0) * yy / H
            b.box(xx - 0.35, xx + 0.35, yy - 0.45, yy + 0.45, -rr - 0.06, -rr + 0.15, "timber")
            b.box(xx - 0.5, xx + 0.5, yy - 0.6, yy + 0.6, -rr - 0.08, -rr - 0.02, trim)
    # The axle stays stationary; only the sails in the plane z = zs turn.
    hy = H + 1.0
    zs = -(r1 + 1.0)
    b.oriented_box((0.0, hy, zs * 0.5), ((1, 0, 0), UP, (0, 0, 1)), (0.22, 0.22, abs(zs) * 0.5 + 0.3), smat)
    rotor = Builder()
    n = int(sails["count"])
    Ls, Ws, bars = float(sails["length_m"]), float(sails["width_m"]), int(sails["bars"])
    for i in range(n):
        a = math.radians(sails["angle_deg"]) + TAU * i / n
        ex = (math.cos(a), math.sin(a), 0.0)
        ey = (-math.sin(a), math.cos(a), 0.0)
        ez = (0.0, 0.0, 1.0)
        def at(u, v, w=0.0):
            return (ex[0] * u + ey[0] * v, hy + ex[1] * u + ey[1] * v, zs + w)
        # Stock (the arm) from the hub to the tip.
        rotor.oriented_box(at(Ls / 2, 0.0), (ex, ey, ez), (Ls / 2, 0.11, 0.11), smat)
        if lod < 2:
            # Lattice: two rails along the sail and cross bars, on the leading side.
            s0 = Ls * 0.22
            for v in (0.15, Ws):
                rotor.oriented_box(at((s0 + Ls) / 2, v, -0.05), (ex, ey, ez), ((Ls - s0) / 2, 0.05, 0.05), smat)
            for k in range(bars + 1):
                u = s0 + (Ls - s0) * k / bars
                rotor.oriented_box(at(u, Ws / 2 + 0.07, -0.05), (ex, ey, ez), (0.04, Ws / 2 + 0.05, 0.04), smat)
        else:
            rotor.oriented_box(at((Ls * 0.22 + Ls) / 2, Ws / 2, -0.05), (ex, ey, ez), (Ls * 0.39, Ws / 2, 0.03), smat)
    return b, rotor, (0.0, hy, zs)


def gate_footing(plan, params, lod):
    D, Wd = params["block_m"]
    pr = plan["profiles"][params["profile"]]
    b = Builder()
    b.box(-Wd / 2, Wd / 2, 0.0, float(params["height_m"]), -0.6, D - 0.6, pr["material"])
    return b


def building_footing(plan, params, lod):
    L, W = params["footprint_m"]
    b = Builder()
    b.box(-L / 2 - 0.2, L / 2 + 0.2, 0.0, float(params["height_m"]), -W / 2 - 0.2, W / 2 + 0.2, params.get("material", "stone"))
    return b


def windmill_footing(plan, params, lod):
    b = Builder()
    b.frustum(params["radius_m"], params["radius_m"], 0.0, float(params["height_m"]), (24, 16, 8)[lod], params.get("material", "stone"), cap0=True, cap1=True)
    return b


PIECES = {"gatehouse": gatehouse, "building": building, "windmill": windmill,
          "gate_footing": gate_footing, "building_footing": building_footing, "windmill_footing": windmill_footing}


def hulls(plan, kind, params):
    if kind in ("gatehouse", "gate_footing"):
        D, Wd = params["block_m"]
        h = float(params["height_m"]) + (float(params.get("rise_m", 0.0)) if kind == "gatehouse" else 0.0)
        ow, oh = params.get("opening_m", [0.0, 0.0])
        if kind == "gatehouse":
            return [{"box": {"min": [-Wd / 2, 0.0, -0.6], "max": [-ow / 2, h, D - 0.6]}, "role": "pier"},
                    {"box": {"min": [ow / 2, 0.0, -0.6], "max": [Wd / 2, h, D - 0.6]}, "role": "pier"},
                    {"box": {"min": [-ow / 2, oh, -0.6], "max": [ow / 2, h, D - 0.6]}, "role": "arch"}]
        return [{"box": {"min": [-Wd / 2, 0.0, -0.6], "max": [Wd / 2, h, D - 0.6]}, "role": "footing"}]
    if kind in ("building", "building_footing"):
        L, W = params["footprint_m"]
        h = float(params["height_m"])
        return [{"box": {"min": [-L / 2, 0.0, -W / 2], "max": [L / 2, h, W / 2]}, "role": kind}]
    if kind in ("windmill", "windmill_footing"):
        r = params["radius_m"][0] if kind == "windmill" else params["radius_m"]
        return [{"cylinder": {"center_xz": [0.0, 0.0], "radius": r, "y": [0.0, float(params["height_m"])]}, "role": kind}]
    return []


def walkable(plan, kind, params):
    if kind == "gatehouse":
        D, Wd = params["block_m"]
        ow = params["opening_m"][0]
        h = float(params["height_m"]) + float(params.get("rise_m", 0.0))
        return [{"kind": "passage", "polygon_m": [[-ow / 2, 0.0, -0.6], [ow / 2, 0.0, -0.6], [ow / 2, 0.0, D - 0.6], [-ow / 2, 0.0, D - 0.6]]},
                {"kind": "deck", "polygon_m": [[-Wd / 2, h, -0.6], [Wd / 2, h, -0.6], [Wd / 2, h, D - 0.6], [-Wd / 2, h, D - 0.6]]}]
    return []
