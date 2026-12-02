# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 the AGF/RGE authors.
#
# Geometry for the `arch-kit` job: parametric architecture pieces built in ENGINE axes (metres,
# y up, right-handed) as plain Python lists, then turned into a Blender mesh. Every face carries
# a material slot name and a UV projection rule so all pieces project the shared materials at
# one world scale (uniform texel density). No bpy here except in `to_mesh`.
#
# Piece frames (match crates/agf-assets/src/arch_kit.rs):
#   wall:   runs along +X from 0 to its length; outer face is z = 0; the ward is toward +Z;
#           y = 0 is the bottom of the footing.
#   tower*: centred on the Y axis, y = 0 at the piece bottom; local -Z faces out of the ward.
import math

TAU = math.tau


def _sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def _cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def _dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _norm(a):
    l = math.sqrt(_dot(a, a)) or 1.0
    return (a[0] / l, a[1] / l, a[2] / l)


class Builder:
    """Faces with their own vertices per surface group (no normals averaged across groups)."""

    def __init__(self):
        self.faces = []  # dict(v=[(x,y,z)...], mat, proj, smooth, group)

    def face(self, verts, mat, inside, proj="box", smooth=False, axis=None, c=None):
        """Add a polygon; flip it so its normal points away from the `inside` point."""
        if len(verts) < 3:
            return
        n = (0.0, 0.0, 0.0)
        for i in range(len(verts)):
            a, b = verts[i], verts[(i + 1) % len(verts)]
            n = (n[0] + (a[1] - b[1]) * (a[2] + b[2]), n[1] + (a[2] - b[2]) * (a[0] + b[0]), n[2] + (a[0] - b[0]) * (a[1] + b[1]))
        cen = tuple(sum(v[k] for v in verts) / len(verts) for k in range(3))
        if _dot(n, _sub(cen, inside)) < 0:
            verts = list(reversed(verts))
        self.faces.append({"v": [tuple(v) for v in verts], "mat": mat, "proj": proj, "smooth": smooth, "axis": axis, "c": c})

    # -- primitives ------------------------------------------------------------------------
    def box(self, x0, x1, y0, y1, z0, z1, mat, skip=()):
        c = ((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2)
        P = lambda x, y, z: (x, y, z)
        sides = {
            "x0": [P(x0, y0, z0), P(x0, y1, z0), P(x0, y1, z1), P(x0, y0, z1)],
            "x1": [P(x1, y0, z0), P(x1, y0, z1), P(x1, y1, z1), P(x1, y1, z0)],
            "y0": [P(x0, y0, z0), P(x0, y0, z1), P(x1, y0, z1), P(x1, y0, z0)],
            "y1": [P(x0, y1, z0), P(x1, y1, z0), P(x1, y1, z1), P(x0, y1, z1)],
            "z0": [P(x0, y0, z0), P(x1, y0, z0), P(x1, y1, z0), P(x0, y1, z0)],
            "z1": [P(x0, y0, z1), P(x0, y1, z1), P(x1, y1, z1), P(x1, y0, z1)],
        }
        for k, v in sides.items():
            if k not in skip:
                self.face(v, mat, c)

    def oriented_box(self, center, frame, half, mat, skip=()):
        """Box with half extents `half` in a local frame (ex, ey, ez unit vectors)."""
        ex, ey, ez = frame
        def P(a, b, c):
            return (center[0] + ex[0] * a + ey[0] * b + ez[0] * c,
                    center[1] + ex[1] * a + ey[1] * b + ez[1] * c,
                    center[2] + ex[2] * a + ey[2] * b + ez[2] * c)
        hx, hy, hz = half
        sides = {
            "x0": [P(-hx, -hy, -hz), P(-hx, hy, -hz), P(-hx, hy, hz), P(-hx, -hy, hz)],
            "x1": [P(hx, -hy, -hz), P(hx, -hy, hz), P(hx, hy, hz), P(hx, hy, -hz)],
            "y0": [P(-hx, -hy, -hz), P(-hx, -hy, hz), P(hx, -hy, hz), P(hx, -hy, -hz)],
            "y1": [P(-hx, hy, -hz), P(hx, hy, -hz), P(hx, hy, hz), P(-hx, hy, hz)],
            "z0": [P(-hx, -hy, -hz), P(hx, -hy, -hz), P(hx, hy, -hz), P(-hx, hy, -hz)],
            "z1": [P(-hx, -hy, hz), P(-hx, hy, hz), P(hx, hy, hz), P(hx, -hy, hz)],
        }
        for k, v in sides.items():
            if k not in skip:
                self.face(v, mat, center, proj="plane")

    def prism_x(self, x0, x1, section, mat, caps=True, skip_edges=()):
        """Extrude a convex (z, y) cross-section along x (`skip_edges`: section edges left open)."""
        cz = sum(p[0] for p in section) / len(section)
        cy = sum(p[1] for p in section) / len(section)
        inside = ((x0 + x1) / 2, cy, cz)
        n = len(section)
        for i in range(n):
            if i in skip_edges:
                continue
            (za, ya), (zb, yb) = section[i], section[(i + 1) % n]
            self.face([(x0, ya, za), (x1, ya, za), (x1, yb, zb), (x0, yb, zb)], mat, inside)
        if caps:
            self.face([(x0, y, z) for z, y in section], mat, inside)
            self.face([(x1, y, z) for z, y in section], mat, inside)

    def frustum(self, r0, r1, y0, y1, seg, mat, a0=0.0, a1=TAU, smooth=True, cap0=False, cap1=False, skip_seg=()):
        """Round side between radius r0 at y0 and r1 at y1; angle 0 faces local -Z."""
        inside = (0.0, (y0 + y1) / 2, 0.0)
        full = abs(a1 - a0 - TAU) < 1e-9
        n = seg
        for k in range(n):
            if k in skip_seg:
                continue
            ta = a0 + (a1 - a0) * k / n
            tb = a0 + (a1 - a0) * (k + 1) / n
            q = [_ring(r0, ta, y0), _ring(r0, tb, y0), _ring(r1, tb, y1), _ring(r1, ta, y1)]
            self.face(q, mat, inside, proj="cyl", smooth=smooth)
        if full and cap0:
            self.face([_ring(r0, a0 + TAU * k / n, y0) for k in range(n)], mat, (0.0, y0 + 1.0, 0.0))
        if full and cap1:
            self.face([_ring(r1, a0 + TAU * k / n, y1) for k in range(n)], mat, (0.0, y1 - 1.0, 0.0))

    def annulus(self, ri, ro, y, seg, mat, up=True):
        inside = (0.0, y - 1.0 if up else y + 1.0, 0.0)
        for k in range(seg):
            ta, tb = TAU * k / seg, TAU * (k + 1) / seg
            self.face([_ring(ri, ta, y), _ring(ro, ta, y), _ring(ro, tb, y), _ring(ri, tb, y)], mat, inside)

    def arc_block(self, ri, ro, ta, tb, y0, y1, mat, steps=2):
        """Solid ring segment (merlons, base-course blocks of round towers)."""
        tm = (ta + tb) / 2
        inside = _ring((ri + ro) / 2, tm, (y0 + y1) / 2)
        ts = [ta + (tb - ta) * i / steps for i in range(steps + 1)]
        for i in range(steps):
            a, b = ts[i], ts[i + 1]
            self.face([_ring(ro, a, y0), _ring(ro, b, y0), _ring(ro, b, y1), _ring(ro, a, y1)], mat, inside, proj="cyl", smooth=True)
            self.face([_ring(ri, a, y0), _ring(ri, b, y0), _ring(ri, b, y1), _ring(ri, a, y1)], mat, inside, proj="cyl", smooth=True)
            self.face([_ring(ri, a, y1), _ring(ro, a, y1), _ring(ro, b, y1), _ring(ri, b, y1)], mat, inside)
            self.face([_ring(ri, a, y0), _ring(ro, a, y0), _ring(ro, b, y0), _ring(ri, b, y0)], mat, inside)
        for t in (ta, tb):
            self.face([_ring(ri, t, y0), _ring(ro, t, y0), _ring(ro, t, y1), _ring(ri, t, y1)], mat, inside)

    def cone(self, r, y0, h, seg, rings, mat, overhang_soffit=True):
        inside = (0.0, y0 + h * 0.3, 0.0)
        for j in range(rings):
            ra, rb = r * (1 - j / rings), r * (1 - (j + 1) / rings)
            ya, yb = y0 + h * j / rings, y0 + h * (j + 1) / rings
            for k in range(seg):
                ta, tb = TAU * k / seg, TAU * (k + 1) / seg
                if rb < 1e-6:
                    self.face([_ring(ra, ta, ya), _ring(ra, tb, ya), (0.0, yb, 0.0)], mat, inside, proj="roof", smooth=True, axis=y0 + h)
                else:
                    self.face([_ring(ra, ta, ya), _ring(ra, tb, ya), _ring(rb, tb, yb), _ring(rb, ta, yb)], mat, inside, proj="roof", smooth=True, axis=y0 + h)
        if overhang_soffit:
            self.face([_ring(r, TAU * k / seg, y0) for k in range(seg)], mat, (0.0, y0 + 1.0, 0.0))


def slate_cone(b, r, ov, h, seg, mat, lod, finial_mat):
    """Conical slate roof: courses as stepped rings (each course's lower edge kicked out so the
    rows read at distance), a bell-cast flare over the eaves, the eave `ov` beyond the wall
    with a soffit, and a finial."""
    R = r + ov
    flare_h = min(0.9, h * 0.12)
    course = 0.42 if lod == 0 else (0.9 if lod == 1 else h)
    # Profile radius at height y: straight cone from (r, flare_h) to the apex, flared below.
    def rad(y):
        if y <= flare_h:
            t = y / flare_h
            return R + (r * (1 - flare_h / h) - R) * (1 - (1 - t) ** 2)
        return r * (1 - y / h) / (1 - 0.0) if h > 0 else 0.0
    ys = [0.0]
    y = 0.0
    while y < h - 1e-6:
        y = min(h, y + course)
        ys.append(y)
    kick = 0.035 if lod == 0 else 0.0
    inside = (0.0, h * 0.3, 0.0)
    for i in range(len(ys) - 1):
        ya, yb = ys[i], ys[i + 1]
        ra, rb = rad(ya) + kick, rad(yb)
        for k in range(seg):
            ta, tb = TAU * k / seg, TAU * (k + 1) / seg
            if rb < 1e-4:
                b.face([_ring(ra, ta, ya), _ring(ra, tb, ya), (0.0, yb, 0.0)], mat, inside, proj="roof", smooth=True, axis=h)
            else:
                b.face([_ring(ra, ta, ya), _ring(ra, tb, ya), _ring(rb, tb, yb), _ring(rb, ta, yb)], mat, inside, proj="roof", smooth=True, axis=h)
        if kick > 0 and rb > 1e-4:
            # The short riser under the next course's lip.
            for k in range(seg):
                ta, tb = TAU * k / seg, TAU * (k + 1) / seg
                b.face([_ring(rb, ta, yb), _ring(rb, tb, yb), _ring(rb + kick, tb, yb), _ring(rb + kick, ta, yb)], mat, (0.0, yb - 1.0, 0.0), proj="roof", axis=h)
    b.face([_ring(R + kick, TAU * k / seg, 0.0) for k in range(seg)], mat, (0.0, 1.0, 0.0))
    if lod < 2:
        # Finial: a short shaft and a pointed cap.
        b.frustum(0.09, 0.07, h - 0.3, h + 0.5, 8, finial_mat, cap1=False)
        b.frustum(0.16, 0.0, h + 0.5, h + 1.0, 8, finial_mat, cap0=True)


def _ring(r, t, y):
    # Angle 0 faces local -Z (out of the ward), increasing toward +X.
    return (r * math.sin(t), y, -r * math.cos(t))


# ------------------------------------------------------------------------------------------
# Pieces
# ------------------------------------------------------------------------------------------

def _courses_blocks(length, quoin, joint, phase=0.0):
    """Block spans [a, b] along a length, alternating long/short with joints between."""
    spans, x, k = [], phase, 0
    lengths = (quoin[1], quoin[1] * 0.6)
    while x < length - 1e-6:
        L = lengths[k % 2]
        a, b = x + joint / 2, min(length, x + L) - joint / 2
        if b - a > 0.05:
            spans.append((max(0.0, a), b))
        x += L
        k += 1
    return spans


def worn_block(b, x0, x1, y0, y1, z0, z1, mat, seed, wear, skip=()):
    """Box whose top edge is worn: each top corner drops by up to `wear` and the top front
    corners are chipped back, seeded so every block differs but the piece is reproducible."""
    if wear <= 0:
        b.box(x0, x1, y0, y1, z0, z1, mat, skip=skip)
        return
    h = [wear * _hash01(seed, k) for k in range(4)]
    e = [wear * 0.6 * _hash01(seed, k, "e") for k in range(4)]
    # Bottom ring, then the worn top ring (x0z0, x1z0, x1z1, x0z1).
    bot = [(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)]
    top = [(x0 + e[0], y1 - h[0], z0 + e[0] * 0.5), (x1 - e[1], y1 - h[1], z0 + e[1] * 0.5),
           (x1 - e[2] * 0.3, y1 - h[2], z1), (x0 + e[3] * 0.3, y1 - h[3], z1)]
    inside = ((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2)
    names = ("z0", "x1", "z1", "x0")
    for i in range(4):
        if names[i] in skip:
            continue
        j = (i + 1) % 4
        b.face([bot[i], bot[j], top[j], top[i]], mat, inside)
    b.face(top, mat, inside)
    if "y0" not in skip:
        b.face(bot, mat, inside)


def face_with_holes(b, x0, x1, y0, y1, z, holes, depth, mat, inside_dir):
    """Plane z = const over [x0, x1] x [y0, y1] with square recesses `holes` [(cx, cy, s)].
    `inside_dir` = +1 when the solid lies toward +z."""
    inside = lambda q: (q[0], q[1], q[2] + inside_dir)
    rows = sorted({(cy - s / 2, cy + s / 2) for cx, cy, s in holes})
    ys = [y0]
    for a, c in rows:
        ys += [a, c]
    ys.append(y1)
    for i in range(len(ys) - 1):
        ya, yb = ys[i], ys[i + 1]
        if yb - ya < 1e-6:
            continue
        band = [(cx, s) for cx, cy, s in holes if abs((cy - s / 2) - ya) < 1e-6]
        xs = [x0]
        for cx, sz in sorted(band):
            xs += [cx - sz / 2, cx + sz / 2]
        xs.append(x1)
        for k in range(0, len(xs) - 1, 2 if band else 1):
            xa, xc = xs[k], xs[k + 1]
            if xc - xa > 1e-6:
                q = [(xa, ya, z), (xc, ya, z), (xc, yb, z), (xa, yb, z)]
                b.face(q, mat, inside(q[0]))
    d = depth * inside_dir
    for cx, cy, sz in holes:
        h = sz / 2
        c = (cx, cy, z + d / 2)
        P = lambda u, v, w: (cx + u, cy + v, z + w)
        for q in ([P(-h, -h, 0), P(h, -h, 0), P(h, -h, d), P(-h, -h, d)], [P(-h, h, 0), P(-h, h, d), P(h, h, d), P(h, h, 0)],
                  [P(-h, -h, 0), P(-h, -h, d), P(-h, h, d), P(-h, h, 0)], [P(h, -h, 0), P(h, h, 0), P(h, h, d), P(h, -h, d)]):
            qc = tuple(sum(v[k] for v in q) / 4 for k in range(3))
            b.face(q, mat, (2 * qc[0] - c[0], 2 * qc[1] - c[1], 2 * qc[2] - c[2]))
        back = [P(-h, -h, d), P(h, -h, d), P(h, h, d), P(-h, h, d)]
        b.face(back, mat, (cx, cy, z + d + inside_dir))


def wall_piece(plan, profile, length, height, lod):
    """A straight curtain module from the ground line (y = 0) to the wall-walk (`height`, m);
    the footing below the ground line is a separate `footing` piece."""
    pr = plan["profiles"][profile]
    mas = plan["masonry"]
    T = pr["thickness_m"]
    pa = pr.get("parapet")
    bh, bo = pr.get("batter_m") or (0.0, 0.0)
    yb = min(height - 0.5, bh)
    trim = pr.get("trim") or pr["material"]
    stone = pr["material"]
    jd, jw = mas["joint_depth_m"], mas["joint_width_m"]
    wear = pr.get("wear_m", 0.0) if lod < 2 else 0.0
    seed = (profile, length, height)
    b = Builder()
    L, H = float(length), float(height)
    bc = pr.get("base_course_m", 0.0)
    # Body with the batter on the outer foot; the vertical outer face is built separately
    # (putlog holes).
    b.prism_x(0.0, L, [(-bo, 0.0), (T, 0.0), (T, H), (0.0, H), (0.0, yb)], stone, caps=True, skip_edges=(3,))
    holes = []
    put = pr.get("putlogs_m")
    if put and lod == 0:
        sz, dy, dx = put
        y = yb + bc + 1.0
        row = 0
        while y < H - 1.0:
            x = dx / 2 + (dx / 2 if row % 2 else 0.0)
            while x < L - 0.3:
                if x > 0.3:
                    holes.append((x, y, sz))
                x += dx
            y += dy
            row += 1
    face_with_holes(b, 0.0, L, yb, H, 0.0, holes, 0.3, stone, +1)
    # Dressed base course above the batter: blocks proud of the face with cut joints.
    if bc > 0:
        if lod == 0:
            for a, c in _courses_blocks(L, mas["quoin_m"], jw):
                b.box(a, c, yb, yb + bc, -jd, 0.02, trim, skip=("z1",))
        else:
            b.box(0.0, L, yb, yb + bc, -jd, 0.02, trim, skip=("z1", "x0", "x1"))
    if pa:
        ph, pt = pa["height_m"], pa["thickness_m"]
        mw, cw, ch = pa["merlon_width_m"], pa["crenel_width_m"], pa["crenel_height_m"]
        cs, cd, co = pr.get("corbels_m") or (0.0, 0.0, 0.0)
        z0, z1 = -co, pt - co
        sill = ph - ch
        # Corbel table: stepped brackets carrying the parapet out over the face.
        if co > 0:
            if lod < 2:
                n = max(1, int(round(L / cs)))
                for i in range(n):
                    cx = (i + 0.5) * L / n
                    b.box(cx - 0.17, cx + 0.17, H - cd, H - cd * 0.5, -co * 0.55, 0.02, stone, skip=("z1",))
                    b.box(cx - 0.17, cx + 0.17, H - cd * 0.5, H, -co, 0.02, stone, skip=("z1",))
            else:
                b.box(0.0, L, H - cd, H, -co * 0.5, 0.02, stone, skip=("z1", "x0", "x1"))
        # String course: a dressed band proud of the face.
        sc = pr.get("string_course_m")
        if sc and lod < 2:
            b.box(0.0, L, sc[0], sc[0] + sc[1], -0.07, 0.02, trim, skip=("z1",))
        # Drain spouts: dressed stone channels through the parapet foot, thrown clear of the
        # face (their undersides are streak sources in the weather masks).
        se = pr.get("spouts_every_m", 0.0)
        if se > 0 and lod < 2:
            sx = se / 2
            while sx < L - 0.3:
                if sx > 0.3:
                    b.box(sx - 0.11, sx + 0.11, H + 0.02, H + 0.2, z0 - 0.45, z0 + 0.05, trim)
                sx += se
        # Lower parapet up to the embrasure sills (worn per crenel).
        b.box(0.0, L, H, H + sill * 0.6, z0, z1, stone, skip=("x0", "x1"))
        pitch = mw + cw
        x, k = 0.0, 0
        loops = pr.get("loops_every", 0)
        slit = plan["openings"].get("slit", {"width_m": 0.1, "height_m": 0.8})
        jit = pr.get("skyline_jitter_m", 0.0)
        while x < L - 1e-6:
            # Merlon top, seeded lower by up to `skyline_jitter_m` so the skyline is never a ruler.
            mt = H + ph - jit * _hash01(seed, k, "sky")
            # Sill block under the embrasure, worn.
            s0, s1 = x, min(L, x + cw / 2)
            m0, m1 = x + cw / 2, min(L, x + cw / 2 + mw)
            c0, c1 = m1, min(L, x + pitch)
            for (a, c) in ((s0, s1), (c0, c1)):
                if c - a > 0.02:
                    worn_block(b, a, c, H + sill * 0.6, H + sill, z0, z1, stone, seed + (round(a, 3), "s"), wear * 0.5, skip=("y0",))
            if m1 - m0 > 0.1:
                worn_block(b, m0, m1, H + sill * 0.6, H + sill, z0, z1, stone, seed + (k, "b"), 0.0, skip=("y0", "y1"))
                if loops and k % loops == 0 and m1 - m0 > 0.8 and lod < 2:
                    # Arrow loop: a narrow slot through the merlon, built around it.
                    mc = (m0 + m1) / 2
                    w = slit["width_m"] / 2
                    lo, hi = H + sill + 0.12, mt - 0.18
                    b.box(m0, mc - w, H + sill, mt - 0.18, z0, z1, stone, skip=("y0", "y1"))
                    b.box(mc + w, m1, H + sill, mt - 0.18, z0, z1, stone, skip=("y0", "y1"))
                    b.box(mc - w, mc + w, H + sill, lo, z0, z1, stone, skip=("y0", "x0", "x1"))
                    b.box(mc - w, mc + w, lo, hi, z1 - 0.12, z1, stone, skip=("x0", "x1"))
                    worn_block(b, m0, m1, mt - 0.18, mt, z0, z1, stone, seed + (k, "t"), wear)
                else:
                    worn_block(b, m0, m1, H + sill, mt, z0, z1, stone, seed + (k, "m"), wear, skip=("y0",))
                cap = pa.get("cap_m", 0.0)
                if cap > 0 and lod < 2:
                    # Coping stone on the merlon, slightly overhanging, in the dressed stone.
                    top = mt - wear * 0.5
                    b.box(max(0.0, m0 - 0.03), min(L, m1 + 0.03), top, top + cap, z0 - 0.04, z1 + 0.04, trim)
            x += pitch
            k += 1
    return b


def _tower_dims(plan, params):
    pr = plan["profiles"][params["profile"]]
    return pr, params["radius_m"], params["shape"]


def tower_base(plan, params, lod):
    pr, r, shape = _tower_dims(plan, params)
    mas = plan["masonry"]
    h = float(params["height_m"])
    bh, bo = pr.get("batter_m") or (0.0, 0.0)
    yb = min(h, bh)
    stone, trim = pr["material"], pr.get("trim") or pr["material"]
    jd, jw = mas["joint_depth_m"], mas["joint_width_m"]
    bc = pr.get("base_course_m", 0.0)
    b = Builder()
    seg = (48, 24, 12)[lod]
    if shape == "square":
        _square_frustum(b, r + bo, r, 0.0, yb, stone)
        _square_frustum(b, r, r, yb, h, stone, cap1=False)
        if bc > 0:
            _square_band(b, r, yb, min(h, yb + bc), jd, trim, mas, lod)
    else:
        b.frustum(r + bo, r, 0.0, yb, seg, stone, cap0=True)
        b.frustum(r, r, yb, h, seg, stone)
        if bc > 0:
            y1 = min(h, yb + bc)
            if lod == 0:
                n = max(8, int(round(TAU * r / (mas["quoin_m"][1] * 0.8))))
                gap = jw / r
                for k in range(n):
                    ta, tb = TAU * k / n + gap / 2, TAU * (k + 1) / n - gap / 2
                    b.arc_block(r - 0.02, r + jd, ta, tb, yb, y1, trim, steps=2)
            else:
                b.frustum(r + jd, r + jd, yb, y1, seg, trim)
    return b


def _square_frustum(b, h0, h1, y0, y1, mat, cap1=False):
    inside = (0.0, (y0 + y1) / 2, 0.0)
    c0 = [(-h0, y0, -h0), (h0, y0, -h0), (h0, y0, h0), (-h0, y0, h0)]
    c1 = [(-h1, y1, -h1), (h1, y1, -h1), (h1, y1, h1), (-h1, y1, h1)]
    for i in range(4):
        j = (i + 1) % 4
        b.face([c0[i], c0[j], c1[j], c1[i]], mat, inside)
    b.face(c0, mat, (0.0, y0 + 1, 0.0))
    if cap1:
        b.face(c1, mat, (0.0, y1 - 1, 0.0))


def _square_band(b, r, y0, y1, jd, mat, mas, lod):
    for i in range(4):
        # Face i: outward normal along -Z rotated by i * 90 deg.
        t = i * math.pi / 2
        ex = (math.cos(t), 0.0, math.sin(t))
        ez = (math.sin(t), 0.0, -math.cos(t))
        c = (ez[0] * (r + jd / 2), (y0 + y1) / 2, ez[2] * (r + jd / 2))
        b.oriented_box(c, (ex, (0.0, 1.0, 0.0), ez), (r + jd, (y1 - y0) / 2, jd / 2 + 0.01), mat)


def _quoins(b, r, y0, y1, mas, mat, lod):
    """Dressed corner stones of a square tower, alternating long/short, proud with joints."""
    if lod > 0:
        return
    qh, ql = mas["quoin_m"]
    jd, jw = mas["joint_depth_m"], mas["joint_width_m"]
    y, k = y0, 0
    while y < y1 - 0.05:
        top = min(y1, y + qh)
        for i in range(4):
            t = i * math.pi / 2
            ex = (math.cos(t), 0.0, math.sin(t))
            ez = (math.sin(t), 0.0, -math.cos(t))
            corner = (ez[0] * r + ex[0] * r, 0.0, ez[2] * r + ex[2] * r)
            la, lb = (ql, ql * 0.55) if k % 2 == 0 else (ql * 0.55, ql)
            # Along this face (back from the corner along -ex) and along the next face.
            c1 = (corner[0] - ex[0] * la / 2 + ez[0] * jd / 2, (y + top) / 2, corner[2] - ex[2] * la / 2 + ez[2] * jd / 2)
            b.oriented_box(c1, (ex, (0.0, 1.0, 0.0), ez), (la / 2, (top - y - jw) / 2, jd / 2 + 0.01), mat)
            c2 = (corner[0] + ex[0] * jd / 2 + ez[0] * (-lb / 2), (y + top) / 2, corner[2] + ex[2] * jd / 2 + ez[2] * (-lb / 2))
            b.oriented_box(c2, (ez, (0.0, 1.0, 0.0), ex), (lb / 2, (top - y - jw) / 2, jd / 2 + 0.01), mat)
        y = top
        k += 1


def tower_body(plan, params, lod):
    pr, r, shape = _tower_dims(plan, params)
    mas = plan["masonry"]
    h = float(params["height_m"])
    slits = int(params.get("slits", 0))
    stone, trim = pr["material"], pr.get("trim") or pr["material"]
    slit = plan["openings"].get("slit", {"width_m": 0.12, "height_m": 1.4})
    b = Builder()
    if shape == "square":
        _square_frustum(b, r, r, 0.0, h, stone)
        _quoins(b, r, 0.0, h, mas, trim, lod)
        if slits and lod < 2:
            _slit_flat(b, (0.0, h / 2, -r), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0), slit, trim, stone, lod)
        return b
    seg = (48, 24, 12)[lod]
    if slits and lod < 2:
        # The segment centred on angle 0 (facing out) is replaced by a flat panel with the slit.
        b.frustum(r, r, 0.0, h, seg, stone, a0=-math.pi / seg, a1=TAU - math.pi / seg, skip_seg=(0,))
        ta, tb = -math.pi / seg, math.pi / seg
        pa, pb = _ring(r, ta, 0.0), _ring(r, tb, 0.0)
        _panel_with_slit(b, pa, pb, 0.0, h, slit, stone, trim, lod)
    else:
        b.frustum(r, r, 0.0, h, seg, stone)
    return b


def _panel_with_slit(b, pa, pb, y0, y1, slit, stone, trim, lod):
    """Flat quad from pa to pb (y0..y1) with a recessed slit in its centre and a dressed frame."""
    ex = _norm(_sub(pb, pa))
    out = _norm(_cross(ex, (0.0, 1.0, 0.0)))
    mid = ((pa[0] + pb[0]) / 2, 0.0, (pa[2] + pb[2]) / 2)
    if _dot(out, mid) < 0:
        out = (-out[0], -out[1], -out[2])
    half = math.dist((pa[0], pa[2]), (pb[0], pb[2])) / 2
    w, sh = slit["width_m"] / 2, slit["height_m"]
    ys0, ys1 = (y0 + y1) / 2 - sh / 2, (y0 + y1) / 2 + sh / 2
    inside = (mid[0] - out[0], (y0 + y1) / 2, mid[2] - out[2])
    P = lambda u, y, d=0.0: (mid[0] + ex[0] * u - out[0] * d, y, mid[2] + ex[2] * u - out[2] * d)
    for (u0, u1, ya, yb) in ((-half, half, y0, ys0), (-half, half, ys1, y1), (-half, -w, ys0, ys1), (w, half, ys0, ys1)):
        b.face([P(u0, ya), P(u1, ya), P(u1, yb), P(u0, yb)], stone, inside)
    depth = 0.55
    # Splayed recess: the slit is narrow at the face and opens inward (embrasure), with a
    # dark back far enough in that it reads as a hole.
    ws, hs = w + 0.18, 0.12
    for quad in (
        [P(-w, ys0), P(w, ys0), P(ws, ys0 - hs, depth), P(-ws, ys0 - hs, depth)],
        [P(-w, ys1), P(-ws, ys1 + hs, depth), P(ws, ys1 + hs, depth), P(w, ys1)],
        [P(-w, ys0), P(-ws, ys0 - hs, depth), P(-ws, ys1 + hs, depth), P(-w, ys1)],
        [P(w, ys0), P(w, ys1), P(ws, ys1 + hs, depth), P(ws, ys0 - hs, depth)],
    ):
        b.face(quad, stone, _away_from_opening(quad, P(0.0, (ys0 + ys1) / 2, depth / 2)))
    b.face([P(-ws, ys0 - hs, depth), P(ws, ys0 - hs, depth), P(ws, ys1 + hs, depth), P(-ws, ys1 + hs, depth)], stone, P(0.0, (ys0 + ys1) / 2, depth + 1.0))
    if lod == 0:
        fr, fd = 0.14, 0.04
        frame = (ex, (0.0, 1.0, 0.0), (-out[0], -out[1], -out[2]))
        for (cu, cy, hu, hy) in ((-(w + fr / 2), (ys0 + ys1) / 2, fr / 2, sh / 2), ((w + fr / 2), (ys0 + ys1) / 2, fr / 2, sh / 2),
                                 (0.0, ys1 + fr / 2, w + fr, fr / 2), (0.0, ys0 - fr / 2, w + fr, fr / 2)):
            b.oriented_box(P(cu, cy, -fd / 2), frame, (hu, hy, fd / 2 + 0.005), trim)


def _away_from_opening(quad, opening_center):
    # A point on the opposite side of the reveal from the opening's centre line.
    c = tuple(sum(v[k] for v in quad) / 4 for k in range(3))
    return (2 * opening_center[0] - c[0], 2 * opening_center[1] - c[1], 2 * opening_center[2] - c[2])


def _slit_flat(b, center, ex, out, slit, trim, stone, lod):
    # Square towers: draw the dressed frame only (the face is one quad; the slit reads by its
    # dark recess on round towers, by the frame here).
    w, sh = slit["width_m"] / 2, slit["height_m"]
    frame = (ex, (0.0, 1.0, 0.0), (-out[0], -out[1], -out[2]))
    c = (center[0] + out[0] * 0.02, center[1], center[2] + out[2] * 0.02)
    b.oriented_box(c, frame, (w + 0.14, sh / 2 + 0.14, 0.03), trim)


def tower_top(plan, params, lod):
    pr, r, shape = _tower_dims(plan, params)
    mas = plan["masonry"]
    h = float(params["height_m"])
    stone, trim = pr["material"], pr.get("trim") or pr["material"]
    b = Builder()
    seg = (48, 24, 12)[lod]
    roof = params["roof"]
    if roof != "crenellated":
        # Eave band with a dressed cornice the roof sits on.
        if shape == "square":
            _square_frustum(b, r, r, 0.0, h, stone, cap1=True)
            _square_band(b, r, h - 0.25, h, 0.12, trim, mas, lod)
        else:
            b.frustum(r, r, 0.0, h, seg, stone, cap1=True)
            # Corbel ring: brackets under a projecting dressed band that carries the eave.
            if lod < 2:
                n = max(10, int(round(TAU * r / 0.6)))
                for k in range(n):
                    t = TAU * (k + 0.5) / n
                    radial = (math.sin(t), 0.0, -math.cos(t))
                    tang = (math.cos(t), 0.0, math.sin(t))
                    c = (radial[0] * (r + 0.12), h - 0.45, radial[2] * (r + 0.12))
                    b.oriented_box(c, (tang, (0.0, 1.0, 0.0), radial), (0.1, 0.2, 0.13), trim)
            b.frustum(r + 0.28, r + 0.28, h - 0.25, h, seg, trim, cap0=True, cap1=True)
        return b
    pa = pr["parapet"]
    ph, pt = pa["height_m"], pa["thickness_m"]
    cs, cd, co = pr.get("corbels_m") or (0.0, 0.0, 0.0)
    yp = h - ph  # deck / parapet foot
    ro, ri = r + co, r + co - pt
    if shape == "square":
        _square_frustum(b, r, r, 0.0, yp, stone, cap1=False)
        _quoins(b, r, 0.0, yp - cd, mas, trim, lod)
        _square_frustum(b, ri, ri, yp, yp, stone, cap1=True)
        # Square parapet: four walls with merlons.
        for i in range(4):
            t = i * math.pi / 2
            ex = (math.cos(t), 0.0, math.sin(t))
            ez = (math.sin(t), 0.0, -math.cos(t))
            c = (ez[0] * (ro - pt / 2), yp + (ph - pa["crenel_height_m"]) / 2, ez[2] * (ro - pt / 2))
            b.oriented_box(c, (ex, (0, 1, 0), ez), (ro, (ph - pa["crenel_height_m"]) / 2, pt / 2), stone)
            n = max(2, int(round(2 * ro / (pa["merlon_width_m"] + pa["crenel_width_m"]))))
            for k in range(n):
                u = -ro + (k + 0.5) * 2 * ro / n
                cm = (c[0] + ex[0] * u, yp + ph - pa["crenel_height_m"] / 2, c[2] + ex[2] * u)
                b.oriented_box(cm, (ex, (0, 1, 0), ez), (pa["merlon_width_m"] / 2, pa["crenel_height_m"] / 2, pt / 2), stone)
            if co > 0 and lod < 2:
                nc = max(3, int(2 * r / max(cs, 0.3)))
                for k in range(nc):
                    u = -r + (k + 0.5) * 2 * r / nc
                    cc = (ez[0] * (r + co / 2) + ex[0] * u, yp - cd / 2, ez[2] * (r + co / 2) + ex[2] * u)
                    b.oriented_box(cc, (ex, (0, 1, 0), ez), (0.18, cd / 2, co / 2), trim)
        return b
    b.frustum(r, r, 0.0, yp, seg, stone)
    # Corbel table: dressed brackets under the projecting parapet.
    if co > 0 and lod < 2:
        n = max(8, int(round(TAU * r / max(cs, 0.3))))
        for k in range(n):
            t = TAU * (k + 0.5) / n
            radial = (math.sin(t), 0.0, -math.cos(t))
            tang = (math.cos(t), 0.0, math.sin(t))
            c = (radial[0] * (r + co / 2), yp - cd / 2, radial[2] * (r + co / 2))
            b.oriented_box(c, (tang, (0.0, 1.0, 0.0), radial), (0.17, cd / 2, co / 2 + 0.02), trim)
    # Parapet floor: the deck inside the parapet and the soffit over the corbels.
    b.face([_ring(ri, TAU * k / seg, yp) for k in range(seg)], stone, (0.0, yp - 1.0, 0.0))
    b.annulus(r, ro, yp, seg, stone, up=False)
    sill = ph - pa["crenel_height_m"]
    b.frustum(ro, ro, yp, yp + sill, seg, stone)
    b.frustum(ri, ri, yp, yp + sill, seg, stone)
    b.annulus(ri, ro, yp + sill, seg, trim if lod < 2 else stone)
    pitch = pa["merlon_width_m"] + pa["crenel_width_m"]
    n = max(4, int(round(TAU * ro / pitch)))
    frac = pa["merlon_width_m"] / pitch
    for k in range(n):
        ta = TAU * k / n
        tb = ta + TAU / n * frac
        b.arc_block(ri, ro, ta, tb, yp + sill, yp + ph, stone, steps=2 if lod == 0 else 1)
    return b


def tower_roof(plan, params, lod):
    _, r, shape = _tower_dims(plan, params)
    h = float(params["roof_height_m"])
    ov = float(params.get("overhang_m", 0.0))
    mat = params.get("material", "roof")
    b = Builder()
    if shape == "square":
        R = r + ov
        apex = (0.0, h, 0.0)
        c = [(-R, 0.0, -R), (R, 0.0, -R), (R, 0.0, R), (-R, 0.0, R)]
        for i in range(4):
            b.face([c[i], c[(i + 1) % 4], apex], mat, (0.0, h * 0.3, 0.0), proj="box_slope")
        b.face(c, mat, (0.0, 1.0, 0.0))
        return b
    seg = (48, 24, 12)[lod]
    slate_cone(b, r, ov, h, seg, mat, lod, mat)
    return b


def _hash01(*k):
    h = 2166136261
    for x in repr(k).encode():
        h = ((h ^ x) * 16777619) & 0xFFFFFFFF
    return h / 4294967295.0


def palisade_piece(plan, params, lod):
    """Timber palisade module: sharpened round posts on a fixed spacing from the piece start
    (so modules tile), sunk `footing_m`, with rails on the inner face. Frame as for walls:
    along +X, outer face z = 0, ward toward +Z, y = 0 at the bottom of the sunk posts."""
    pr = plan["profiles"][params["profile"]]
    pa = pr["palisade"]
    mat = pr["material"]
    L, H = float(params["length_m"]), float(params["height_m"])
    d, sp, tip = pa["post_diameter_m"], pa["spacing_m"], pa["point_m"]
    r = d / 2
    sides = (10, 6, 4)[lod]
    b = Builder()
    n = max(1, int(round(L / sp)))
    for i in range(n):
        x = (i + 0.5) * L / n
        cx, cz = x, r
        hj = (_hash01(params["profile"], L, H, i, "h") - 0.5) * 2 * pa.get("height_jitter_m", 0.0)
        lean = math.radians((_hash01(params["profile"], L, H, i, "l") - 0.5) * 2 * pa.get("lean_jitter_deg", 0.0))
        rot = _hash01(params["profile"], L, H, i, "r") * TAU
        top = H + hj - tip
        lx = math.sin(lean)
        ring = lambda y, rr: [(cx + rr * math.sin(rot + TAU * k / sides) + lx * y, y, cz - rr * math.cos(rot + TAU * k / sides)) for k in range(sides)]
        r0, r1 = ring(0.0, r), ring(top, r * 0.96)
        inside = (cx + lx * top / 2, top / 2, cz)
        for k in range(sides):
            j = (k + 1) % sides
            b.face([r0[k], r0[j], r1[j], r1[k]], mat, inside, proj="cyl_v", smooth=lod < 2, c=(cx + lx * top / 2, cz))
        apex = (cx + lx * (top + tip), top + tip, cz)
        for k in range(sides):
            j = (k + 1) % sides
            b.face([r1[k], r1[j], apex], mat, (cx + lx * top, top - 0.1, cz), proj="plane", smooth=lod < 2)
    if lod < 2:
        rh, rd = pa.get("rail_section_m", [0.14, 0.1])
        for y in pa.get("rails_m", []):
            yy = pr.get("footing_m", 0.6) + y
            b.box(0.0, L, yy - rh / 2, yy + rh / 2, d, d + rd, mat)
    return b


def footing_piece(plan, params, lod):
    """Foundation under a wall module: the batter's foot carried straight down (rough stone)."""
    pr = plan["profiles"][params["profile"]]
    bo = (pr.get("batter_m") or (0.0, 0.0))[1]
    b = Builder()
    b.box(0.0, float(params["length_m"]), 0.0, float(params["height_m"]), -bo, pr["thickness_m"], pr["material"])
    return b


def tower_footing(plan, params, lod):
    pr, r, shape = _tower_dims(plan, params)
    r = r + (pr.get("batter_m") or (0.0, 0.0))[1]
    h = float(params["height_m"])
    b = Builder()
    if shape == "square":
        _square_frustum(b, r, r, 0.0, h, pr["material"], cap1=True)
    else:
        b.frustum(r, r, 0.0, h, (48, 24, 12)[lod], pr["material"], cap0=True, cap1=True)
    return b


PIECES = {"wall": None, "footing": footing_piece, "tower_footing": tower_footing, "palisade": palisade_piece, "tower_base": tower_base, "tower_body": tower_body, "tower_top": tower_top, "tower_roof": tower_roof}


def build(plan, kind, params, lod):
    import lib_arch_bldg
    if kind in lib_arch_bldg.PIECES:
        return lib_arch_bldg.PIECES[kind](plan, params, lod)
    if kind == "wall":
        return wall_piece(plan, params["profile"], params["length_m"], params["height_m"], lod)
    return PIECES[kind](plan, params, lod)


def collision(plan, kind, params):
    """Convex-ish proxy: boxes for walls, a 12-sided prism or a box for tower pieces."""
    b = Builder()
    import lib_arch_bldg
    if kind in ("footing", "tower_footing") or kind in lib_arch_bldg.PIECES:
        for h in hulls(plan, kind, params):
            if "box" in h:
                b.box(*[h["box"]["min"][0], h["box"]["max"][0], h["box"]["min"][1], h["box"]["max"][1], h["box"]["min"][2], h["box"]["max"][2]], "col")
            else:
                c = h["cylinder"]
                b.frustum(c["radius"], c["radius"], c["y"][0], c["y"][1], 12, "col", cap0=True, cap1=True, smooth=False)
        return b
    if kind == "palisade":
        pr = plan["profiles"][params["profile"]]
        pa = pr["palisade"]
        rd = pa.get("rail_section_m", [0.14, 0.1])[1] if pa.get("rails_m") else 0.0
        b.box(0.0, float(params["length_m"]), 0.0, float(params["height_m"]), 0.0, pa["post_diameter_m"] + rd, "col")
        return b
    if kind == "wall":
        pr = plan["profiles"][params["profile"]]
        L, H, T = float(params["length_m"]), float(params["height_m"]), pr["thickness_m"]
        bo = (pr.get("batter_m") or (0, 0))[1]
        b.box(0.0, L, 0.0, H, -bo, T, "col")
        pa = pr.get("parapet")
        if pa:
            b.box(0.0, L, H, H + pa["height_m"], 0.0, pa["thickness_m"], "col")
        return b
    pr, r, shape = _tower_dims(plan, params)
    h = float(params.get("height_m", params.get("roof_height_m", 1.0)))
    if kind == "tower_top" and params.get("roof") == "crenellated":
        r = r + (pr.get("corbels_m") or (0, 0, 0))[2]
    if kind == "tower_base":
        r = r + (pr.get("batter_m") or (0, 0))[1]
    if shape == "square":
        b.box(-r, r, 0.0, h, -r, r, "col")
    else:
        b.frustum(r, r if kind != "tower_roof" else 0.05, 0.0, h, 12, "col", cap0=True, cap1=True, smooth=False)
    return b


# ------------------------------------------------------------------------------------------
# UVs, masks, Blender mesh
# ------------------------------------------------------------------------------------------

def face_normal(v):
    n = (0.0, 0.0, 0.0)
    for i in range(len(v)):
        a, b = v[i], v[(i + 1) % len(v)]
        n = (n[0] + (a[1] - b[1]) * (a[2] + b[2]), n[1] + (a[2] - b[2]) * (a[0] + b[0]), n[2] + (a[0] - b[0]) * (a[1] + b[1]))
    return _norm(n)


def face_uvs(f, world_size):
    """Per-corner UVs at the slot's world scale. `box`: planar by the dominant axis; `cyl`: arc
    length around the Y axis at the face's own radius; `roof`: arc length by slant distance."""
    v = f["v"]
    n = face_normal(v)
    s = 1.0 / world_size
    if f["proj"] in ("cyl", "roof", "cyl_v", "roof_v"):
        # Around the face's own vertical axis (`c` = [x, z]; default the piece axis).
        ox, oz = f.get("c") or (0.0, 0.0)
        v = [(p[0] - ox, p[1], p[2] - oz) for p in v]
        cx = sum(p[0] for p in v) / len(v)
        cz = sum(p[2] for p in v) / len(v)
        rc = math.hypot(cx, cz)
        tc = math.atan2(cx, -cz)
        out = []
        for p in v:
            t = math.atan2(p[0], -p[2]) if math.hypot(p[0], p[2]) > 1e-6 else tc
            d = (t - tc + math.pi) % TAU - math.pi
            if f["proj"] == "cyl":
                out.append(((tc + d) * rc * s, p[1] * s))
            elif f["proj"] == "cyl_v":
                # Grain along the post: u up the axis, v around it.
                out.append((p[1] * s, (tc + d) * rc * s))
            elif f["proj"] == "roof_v":
                apex = f["axis"] if f["axis"] is not None else max(q[1] for q in v)
                out.append((-math.hypot(math.hypot(p[0], p[2]), apex - p[1]) * s, (tc + d) * rc * s))
            else:
                # Arc at the centroid radius across, slant distance from the apex down.
                apex = f["axis"] if f["axis"] is not None else max(q[1] for q in v)
                out.append(((tc + d) * rc * s, -math.hypot(math.hypot(p[0], p[2]), apex - p[1]) * s))
        return out
    if f["proj"] == "plane":
        # Exact planar mapping in the face's own plane (rotated boxes: sails, corbels).
        e = _norm(_sub(v[1], v[0]))
        up = _cross(n, e)
        return [(_dot(p, e) * s, _dot(p, up) * s) for p in v]
    if f["proj"] == "box_slope":
        # Planar sloped face: u along its horizontal edge direction, v up the slope.
        e = _norm((n[2], 0.0, -n[0])) if abs(n[1]) < 0.999 else (1.0, 0.0, 0.0)
        up = _cross(n, e)
        return [(_dot(p, e) * s, _dot(p, up) * s) for p in v]
    ax, ay, az = abs(n[0]), abs(n[1]), abs(n[2])
    if ay >= ax and ay >= az:
        return [(p[0] * s, p[2] * s) for p in v]
    if ax >= az:
        sg = 1.0 if n[0] > 0 else -1.0
        return [(-p[2] * s * sg, p[1] * s) for p in v]
    sg = 1.0 if n[2] < 0 else -1.0
    return [(p[0] * s * sg, p[1] * s) for p in v]


def tri_area3(a, b, c):
    x = _cross(_sub(b, a), _sub(c, a))
    return 0.5 * math.sqrt(_dot(x, x))


def tri_area2(a, b, c):
    return 0.5 * abs((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))


def texel_density(builder, slots):
    """Per material: (p5, median, p95) px/m over faces, area weighted."""
    out = {}
    for f in builder.faces:
        slot = slots.get(f["mat"])
        if not slot:
            continue
        uv = face_uvs(f, slot["world_size_m"])
        v = f["v"]
        A3 = sum(tri_area3(v[0], v[i], v[i + 1]) for i in range(1, len(v) - 1))
        A2 = sum(tri_area2(uv[0], uv[i], uv[i + 1]) for i in range(1, len(v) - 1))
        if A3 < 1e-5:
            continue
        d = slot["texture_px"] * math.sqrt(A2 / A3)
        out.setdefault(f["mat"], []).append((d, A3))
    res = {}
    for m, vals in out.items():
        vals.sort()
        tot = sum(a for _, a in vals)
        def q(p):
            acc = 0.0
            for d, a in vals:
                acc += a
                if acc >= p * tot:
                    return d
            return vals[-1][0]
        res[m] = [round(q(0.05), 1), round(q(0.5), 1), round(q(0.95), 1)]
    return res


def _stations(n, max_edge, support):
    """Parameters 0..1 along an edge of length `n`: uniform cuts at most `max_edge` apart plus
    support loops `support` from each end (only on edges long enough to carry them)."""
    if n <= 1e-9:
        return [0.0, 1.0]
    k = max(1, int(math.ceil(n / max_edge - 1e-9)))
    ts = {i / k for i in range(k + 1)}
    if n > 4 * support and k > 1:
        ts |= {support / n, 1.0 - support / n}
    return sorted(ts)


def densify(b, max_edge, support=0.06, min_edge=1.0):
    """Split planar quads whose longest edge exceeds `min_edge` into a grid at most `max_edge`
    apart, with support loops near the boundary (masks, arrises). Same stations for the same edge
    length, so neighbours sharing an edge split it alike. Roof and post faces (UVs from the face
    apex / axis) and non-planar quads stay whole. `max_edge` None leaves the builder untouched."""
    if max_edge is None:
        return
    out = []
    for f in b.faces:
        v = f["v"]
        if len(v) != 4 or f["proj"] in ("roof", "roof_v", "cyl_v"):
            out.append(f)
            continue
        a, bb, c, d = v
        n = face_normal(v)
        cen = tuple(sum(p[k] for p in v) / 4 for k in range(3))
        if max(abs(_dot(_sub(p, cen), n)) for p in v) > 1e-4:
            out.append(f)
            continue
        lu = max(math.dist(a, bb), math.dist(d, c))
        lv = max(math.dist(a, d), math.dist(bb, c))
        if max(lu, lv) <= min_edge:
            out.append(f)
            continue
        us, vs = _stations(lu, max_edge, support), _stations(lv, max_edge, support)
        P = lambda u, t: tuple((1 - u) * (1 - t) * a[k] + u * (1 - t) * bb[k] + u * t * c[k] + (1 - u) * t * d[k] for k in range(3))
        for i in range(len(us) - 1):
            for j in range(len(vs) - 1):
                g = dict(f)
                g["v"] = [P(us[i], vs[j]), P(us[i + 1], vs[j]), P(us[i + 1], vs[j + 1]), P(us[i], vs[j + 1])]
                out.append(g)
    b.faces = out


HEIGHT_REF_M = 2.5    # agf-weather-masks/0.1 default (docs/04 §11.3w)
STREAK_LENGTH_M = 3.0
STREAK_HALF_WIDTH_M = 0.35


def masks(builder, ground_y):
    """Per-corner weathering masks in the engine-wide convention (agf-weather-masks/0.1, docs/04
    §11.3w), RGBA 0..1: R convex edge wear, G concave cavity (corner sharpness; no AO bake),
    B height above the piece's ground (1 at `ground_y` -> 0 at HEIGHT_REF_M, 0 above; all 0 for
    pieces with no ground line such as roofs and upper tower segments), A streak source (drip
    edges of down-facing overhangs projected straight down, fading to 0 over STREAK_LENGTH_M)."""
    # Positions shared across faces (rounded) carry the set of face normals meeting there.
    key = lambda p: (round(p[0], 3), round(p[1], 3), round(p[2], 3))
    normals, cents = {}, {}
    drips = {}
    for f in builder.faces:
        n = face_normal(f["v"])
        c = tuple(sum(p[k] for p in f["v"]) / len(f["v"]) for k in range(3))
        for p in f["v"]:
            normals.setdefault(key(p), []).append(n)
            cents.setdefault(key(p), []).append(c)
        if n[1] < -0.5:
            # Drip line: the corners of an overhang's underside (sill, corbel, coping, string
            # course). Bucketed on a 0.5 m xz grid for the downward search.
            for p in f["v"]:
                drips.setdefault((math.floor(p[0] / 0.5), math.floor(p[2] / 0.5)), []).append(p)
    edge, cav = {}, {}
    for k, ns in normals.items():
        sharp = 0.0
        for i in range(len(ns)):
            for j in range(i + 1, len(ns)):
                sharp = max(sharp, 1.0 - _dot(ns[i], ns[j]))
        sharp = min(1.0, sharp)
        avg = _norm(tuple(sum(n[a] for n in ns) for a in range(3)))
        mc = tuple(sum(c[a] for c in cents[k]) / len(cents[k]) for a in range(3))
        convex = _dot(_sub(k, mc), avg) > 0
        edge[k] = sharp if convex else 0.0
        cav[k] = 0.0 if convex else sharp

    def streak(p):
        gx, gz = math.floor(p[0] / 0.5), math.floor(p[2] / 0.5)
        best = 0.0
        for dx in (-1, 0, 1):
            for dz in (-1, 0, 1):
                for d in drips.get((gx + dx, gz + dz), ()):
                    dy = d[1] - p[1]
                    if dy < 0.0 or dy > STREAK_LENGTH_M:
                        continue
                    if math.hypot(d[0] - p[0], d[2] - p[2]) > STREAK_HALF_WIDTH_M:
                        continue
                    best = max(best, 1.0 - dy / STREAK_LENGTH_M)
        return best

    out = []
    for f in builder.faces:
        down = face_normal(f["v"])[1] < -0.5
        row = []
        for p in f["v"]:
            hb = 0.0 if ground_y is None else max(0.0, min(1.0, 1.0 - (p[1] - ground_y) / HEIGHT_REF_M))
            row.append((edge[key(p)], cav[key(p)], hb, 0.0 if down else streak(p)))
        out.append(row)
    return out


def to_mesh(bpy, name, builder, slots, materials, ground_y=None, weather=True):
    """Blender mesh object from a builder. Engine (x, y, z) -> Blender (x, -z, y)."""
    verts, faces, mats, uvs, smooth = [], [], [], [], []
    order = list(materials.keys())
    for f in builder.faces:
        base = len(verts)
        for p in f["v"]:
            verts.append((p[0], -p[2], p[1]))
        faces.append(list(range(base, base + len(f["v"]))))
        mats.append(order.index(f["mat"]) if f["mat"] in order else 0)
        ws = slots[f["mat"]]["world_size_m"] if f["mat"] in slots else 1.0
        uvs.append(face_uvs(f, ws))
        smooth.append(f["smooth"])
    me = bpy.data.meshes.new(name)
    me.from_pydata(verts, [], faces)
    me.update()
    uvl = me.uv_layers.new(name="UVMap")
    li = 0
    for fi, poly in enumerate(me.polygons):
        for k, loop in enumerate(poly.loop_indices):
            u, v = uvs[fi][k]
            uvl.data[loop].uv = (u, v)
        li += 1
    for fi, poly in enumerate(me.polygons):
        poly.material_index = mats[fi]
        poly.use_smooth = smooth[fi]
    if weather:
        # COLOR_0 = weathering masks (agf-weather-masks/0.1). A float colour attribute so the
        # exporter writes the values untouched (no sRGB transform); the library entry declares
        # `weather_masks` so the engine never multiplies them into the base colour.
        m = masks(builder, ground_y)
        ca = me.color_attributes.new(name="Col", type="FLOAT_COLOR", domain="CORNER")
        for fi, poly in enumerate(me.polygons):
            for k, loop in enumerate(poly.loop_indices):
                ca.data[loop].color = m[fi][k]
        me.color_attributes.active_color = ca
        try:
            me.color_attributes.render_color_index = me.color_attributes.active_color_index
        except AttributeError:
            pass
    me.uv_layers.active = uvl
    try:
        uvl.active_render = True
    except AttributeError:
        pass
    for mat in materials.values():
        me.materials.append(mat)
    # Merge the per-face vertices of each smooth/flat surface so shading and triangles stay
    # sane; split normals keep flat faces flat.
    import bmesh
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-4)
    for e in bm.edges:
        fs = e.link_faces
        if len(fs) == 2 and (not fs[0].smooth or not fs[1].smooth or fs[0].material_index != fs[1].material_index):
            e.smooth = False
        elif len(fs) == 2 and fs[0].normal.dot(fs[1].normal) < math.cos(math.radians(40)):
            e.smooth = False
    # Triangles only (tangents need tris/quads; caps are n-gons).
    bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 4])
    bm.to_mesh(me)
    bm.free()
    obj = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def walkable(plan, kind, params):
    import lib_arch_bldg
    if kind in lib_arch_bldg.PIECES:
        return lib_arch_bldg.walkable(plan, kind, params)
    return _walkable(plan, kind, params)


def _walkable(plan, kind, params):
    """Walkable surfaces of a piece in its own frame (interaction contract §10.8): wall-walk
    strips, tower decks. Polygons `[x, y, z]`; the world navmesh is baked from the collision,
    these say which kit surfaces are meant to be walked."""
    if kind == "wall":
        pr = plan["profiles"][params["profile"]]
        L, H, T = float(params["length_m"]), float(params["height_m"]), pr["thickness_m"]
        pt = (pr.get("parapet") or {}).get("thickness_m", 0.0)
        return [{"kind": "walk", "polygon_m": [[0.0, H, pt], [L, H, pt], [L, H, T], [0.0, H, T]]}]
    if kind == "tower_top" and params.get("roof") == "crenellated":
        pr, r, shape = _tower_dims(plan, params)
        pa = pr["parapet"]
        co = (pr.get("corbels_m") or (0, 0, 0))[2]
        ri = r + co - pa["thickness_m"]
        yp = float(params["height_m"]) - pa["height_m"]
        n = 16
        if shape == "square":
            return [{"kind": "deck", "polygon_m": [[-ri, yp, -ri], [ri, yp, -ri], [ri, yp, ri], [-ri, yp, ri]]}]
        return [{"kind": "deck", "polygon_m": [[round(v, 4) for v in _ring(ri, TAU * k / n, yp)] for k in range(n)]}]
    return []


def hulls(plan, kind, params):
    import lib_arch_bldg
    if kind in lib_arch_bldg.PIECES:
        return lib_arch_bldg.hulls(plan, kind, params)
    return _hulls(plan, kind, params)


def _hulls(plan, kind, params):
    """Simple collision shapes in the piece frame, for physics that should not collide with the
    LOD0 triangles: `box` {min, max} (axis-aligned in the piece frame, so oriented in the world),
    `cylinder` {center_xz, radius, y} and `cone` {center_xz, radius, y} (y = [bottom, top])."""
    out = []
    if kind == "wall":
        pr = plan["profiles"][params["profile"]]
        L, H, T = float(params["length_m"]), float(params["height_m"]), pr["thickness_m"]
        bh, bo = pr.get("batter_m") or (0.0, 0.0)
        yb = min(H - 0.5, bh)
        out.append({"box": {"min": [0.0, 0.0, -bo], "max": [L, yb, T]}, "role": "batter"})
        out.append({"box": {"min": [0.0, yb, 0.0], "max": [L, H, T]}, "role": "body"})
        pa = pr.get("parapet")
        if pa:
            out.append({"box": {"min": [0.0, H, 0.0], "max": [L, H + pa["height_m"], pa["thickness_m"]]}, "role": "parapet"})
        return out
    if kind == "footing":
        pr = plan["profiles"][params["profile"]]
        bo = (pr.get("batter_m") or (0.0, 0.0))[1]
        out.append({"box": {"min": [0.0, 0.0, -bo], "max": [float(params["length_m"]), float(params["height_m"]), pr["thickness_m"]]}, "role": "footing"})
        return out
    if kind == "palisade":
        pr = plan["profiles"][params["profile"]]
        pa = pr["palisade"]
        rd = pa.get("rail_section_m", [0.14, 0.1])[1] if pa.get("rails_m") else 0.0
        out.append({"box": {"min": [0.0, 0.0, 0.0], "max": [float(params["length_m"]), float(params["height_m"]), pa["post_diameter_m"] + rd]}, "role": "fence"})
        return out
    pr, r, shape = _tower_dims(plan, params)
    h = float(params.get("height_m", 0.0))
    if kind in ("tower_base", "tower_footing"):
        r = r + (pr.get("batter_m") or (0, 0))[1]
    if kind == "tower_top" and params.get("roof") == "crenellated":
        r = r + (pr.get("corbels_m") or (0, 0, 0))[2]
    if kind == "tower_roof":
        R = r + float(params.get("overhang_m", 0.0))
        h = float(params["roof_height_m"])
        if shape == "square":
            out.append({"box": {"min": [-R, 0.0, -R], "max": [R, h * 0.5, R]}, "role": "roof"})
        else:
            out.append({"cone": {"center_xz": [0.0, 0.0], "radius": R, "y": [0.0, h]}, "role": "roof"})
        return out
    if shape == "square":
        out.append({"box": {"min": [-r, 0.0, -r], "max": [r, h, r]}, "role": kind})
    else:
        out.append({"cylinder": {"center_xz": [0.0, 0.0], "radius": r, "y": [0.0, h]}, "role": kind})
    return out
