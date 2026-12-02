//! Roof planes (gable, hip, pyramid) and their coverings: layered thatch with a ragged eave
//! fringe, ridge roll and ridge cap; overlapping tile rows with jitter, ridge and hip capping;
//! decks, soffits, rafter tails, brackets, fascias and barge boards; conical tower roofs.
use crate::kit::{BeamPiece, EavePiece, Kit, RoofType, ThatchPiece, TilesPiece};
use crate::kit_mesh::{Frame, KitMesh, Rng, Trim, UvXf, beam_look, vnoise3};
use glam::{Vec2, Vec3};

/// One roof plane: a trapezoid (or triangle) from the eave edge up to the ridge.
#[derive(Clone, Copy, Debug)]
pub struct RoofPlane {
    pub eave_l: Vec3,
    pub eave_r: Vec3,
    pub ridge_l: Vec3,
    pub ridge_r: Vec3,
    /// Exposed side edges (gable verges) get finished edges.
    pub verge: bool,
    /// Fraction of the slope (from the eave) where the plane crosses the wall face.
    pub t_wall: f32,
}

impl RoofPlane {
    pub fn at(&self, u: f32, t: f32) -> Vec3 {
        let l = self.eave_l.lerp(self.ridge_l, t);
        let r = self.eave_r.lerp(self.ridge_r, t);
        l.lerp(r, u)
    }
    pub fn normal(&self) -> Vec3 {
        let across = (self.eave_r - self.eave_l).normalize();
        let up =
            ((self.ridge_l + self.ridge_r) * 0.5 - (self.eave_l + self.eave_r) * 0.5).normalize();
        across.cross(up).normalize()
    }
    pub fn slope_len(&self) -> f32 {
        ((self.ridge_l + self.ridge_r) * 0.5).distance((self.eave_l + self.eave_r) * 0.5)
    }
    pub fn width_at(&self, t: f32) -> f32 {
        self.at(0.0, t).distance(self.at(1.0, t))
    }
    fn across(&self) -> Vec3 {
        (self.eave_r - self.eave_l).normalize()
    }
    fn up(&self) -> Vec3 {
        let n = self.normal();
        n.cross(self.across()).normalize()
    }
}

/// Resolved roof geometry for a rectangular top storey.
pub struct RoofLayout {
    pub planes: Vec<RoofPlane>,
    /// Ridge line (equal points for a pyramid).
    pub ridge: (Vec3, Vec3),
    /// Hip lines from the eave corners to the ridge ends.
    pub hips: Vec<(Vec3, Vec3)>,
    pub ridge_y: f32,
    pub eave_y: f32,
}

/// Planes over a `w x d` top storey whose walls end at `y_top`; the ridge runs along X.
pub fn layout(
    kind: RoofType,
    w: f32,
    d: f32,
    y_top: f32,
    pitch_deg: f32,
    eave: f32,
    verge: f32,
) -> RoofLayout {
    let tan = pitch_deg.to_radians().tan();
    let (hw, hd) = (w * 0.5, d * 0.5);
    let ridge_y = y_top + hd * tan;
    let eave_y = y_top - eave * tan;
    let t_wall = eave / (hd + eave);
    match kind {
        RoofType::Gable | RoofType::Flat => {
            let x = hw + verge;
            let front = RoofPlane {
                eave_l: Vec3::new(-x, eave_y, hd + eave),
                eave_r: Vec3::new(x, eave_y, hd + eave),
                ridge_l: Vec3::new(-x, ridge_y, 0.0),
                ridge_r: Vec3::new(x, ridge_y, 0.0),
                verge: true,
                t_wall,
            };
            let back = RoofPlane {
                eave_l: Vec3::new(x, eave_y, -hd - eave),
                eave_r: Vec3::new(-x, eave_y, -hd - eave),
                ridge_l: Vec3::new(x, ridge_y, 0.0),
                ridge_r: Vec3::new(-x, ridge_y, 0.0),
                verge: true,
                t_wall,
            };
            RoofLayout {
                planes: vec![front, back],
                ridge: (Vec3::new(-x, ridge_y, 0.0), Vec3::new(x, ridge_y, 0.0)),
                hips: vec![],
                ridge_y,
                eave_y,
            }
        }
        RoofType::Hip | RoofType::Pyramid => {
            let (ex, ez) = (hw + eave, hd + eave);
            let rh = if kind == RoofType::Pyramid {
                0.0
            } else {
                (hw - hd).max(0.0)
            };
            // Pyramid over a non-square plan: the apex height follows the short side.
            let ry = ridge_y;
            let (rl, rr) = (Vec3::new(-rh, ry, 0.0), Vec3::new(rh, ry, 0.0));
            let c = |x: f32, z: f32| Vec3::new(x, eave_y, z);
            let side_t = eave / (hw - rh + eave).max(1e-3);
            let planes = vec![
                RoofPlane {
                    eave_l: c(-ex, ez),
                    eave_r: c(ex, ez),
                    ridge_l: rl,
                    ridge_r: rr,
                    verge: false,
                    t_wall,
                },
                RoofPlane {
                    eave_l: c(ex, -ez),
                    eave_r: c(-ex, -ez),
                    ridge_l: rr,
                    ridge_r: rl,
                    verge: false,
                    t_wall,
                },
                RoofPlane {
                    eave_l: c(ex, ez),
                    eave_r: c(ex, -ez),
                    ridge_l: rr,
                    ridge_r: rr,
                    verge: false,
                    t_wall: side_t,
                },
                RoofPlane {
                    eave_l: c(-ex, -ez),
                    eave_r: c(-ex, ez),
                    ridge_l: rl,
                    ridge_r: rl,
                    verge: false,
                    t_wall: side_t,
                },
            ];
            let hips = vec![
                (c(-ex, ez), rl),
                (c(ex, ez), rr),
                (c(ex, -ez), rr),
                (c(-ex, -ez), rl),
            ];
            RoofLayout {
                planes,
                ridge: (rl, rr),
                hips,
                ridge_y: ry,
                eave_y,
            }
        }
    }
}

/// Deck under the covering: top (covering material for proxies), soffit underneath, fascia.
fn deck(m: &mut KitMesh, p: &RoofPlane, top: Option<usize>, under: usize, thick: f32) {
    let n = p.normal();
    let uv = |q: Vec3| {
        let l = q - p.eave_l;
        Vec2::new(l.dot(p.across()), -l.dot(p.up()))
    };
    let pts = [p.eave_l, p.eave_r, p.ridge_r, p.ridge_l];
    if let Some(s) = top {
        m.quad_uv(s, pts, n, uv);
    }
    let down = pts.map(|q| q - n * thick);
    m.quad_uv(under, down, -n, uv);
    // Fascia along the eave and (for verges) the sides.
    m.quad_uv(under, [p.eave_l, p.eave_r, down[1], down[0]], -p.up(), uv);
    if p.verge {
        m.quad_uv(
            under,
            [p.eave_l, p.ridge_l, down[3], down[0]],
            -p.across(),
            uv,
        );
        m.quad_uv(
            under,
            [p.eave_r, p.ridge_r, down[2], down[1]],
            p.across(),
            uv,
        );
    }
}

/// Overlapping tile rows over a plane.
pub fn tiles(
    m: &mut KitMesh,
    t: &TilesPiece,
    p: &RoofPlane,
    moss: Option<(usize, f32)>,
    proxy: bool,
    rng: &mut Rng,
) -> usize {
    let deck_slot = m.slot(t.deck_material.as_deref().unwrap_or(&t.material), 0);
    if proxy {
        let s = m.slot(&t.material, 0);
        deck(m, p, Some(s), deck_slot, 0.06);
        return 0;
    }
    deck(m, p, None, deck_slot, 0.06);
    let [tw, tl] = t.tile_size_m;
    let rp = tl * (1.0 - t.overlap);
    let slen = p.slope_len();
    let rows = (slen / rp).ceil().max(1.0) as usize;
    let (n, across, up) = (p.normal(), p.across(), p.up());
    let tilt = (t.thickness_m / rp).atan();
    let mut count = 0;
    for row in 0..rows {
        let s0 = row as f32 * rp;
        let tc = ((s0 + tl * 0.5) / slen).min(1.0);
        let width = p.width_at(tc);
        if width < tw * 0.3 {
            continue;
        }
        let stagger = if row % 2 == 1 { 0.5 } else { 0.0 };
        let cols = (width / tw + stagger).ceil() as i32 + 1;
        let row_l = p.at(0.0, tc);
        for c in 0..cols {
            let mut a = (c as f32 - stagger) * tw;
            let mut b = a + tw;
            a = a.max(0.0);
            b = b.min(width);
            if b - a < tw * 0.25 {
                continue;
            }
            let gap = tw * 0.03;
            let ctr_along = (a + b) * 0.5 + rng.sym(t.jitter_m);
            let len = tl.min(slen - s0 + 0.02);
            let lift = t.thickness_m * 0.5 + len * 0.5 * tilt.sin();
            let o = row_l
                + across * ctr_along
                + up * (len * 0.5 - (tc * slen - s0 - tl * 0.5))
                + n * lift;
            let tj = rng.sym(t.jitter_deg.to_radians());
            let (sa, ca) = (tilt + tj * 0.3).sin_cos();
            let y = up * ca - n * sa;
            let z = n * ca + up * sa;
            let f = Frame { o, x: across, y, z }.roll_z(tj);
            let slot = match moss {
                Some((s, prob)) if rng.f01() < prob * 0.5 => s,
                _ => m.slot(&t.material, rng.u32()),
            };
            let uv = UvXf::random(rng, 0.8, 0.0, 1.0);
            m.chamfer_box(
                slot,
                &f,
                Vec3::new(((b - a) - gap) * 0.5, len * 0.5, t.thickness_m * 0.5),
                0.0,
                uv,
            );
            count += 1;
        }
    }
    count
}

/// Half-round capping along `a..b` (ridge or hip) for tile roofs.
pub fn tile_cap(m: &mut KitMesh, t: &TilesPiece, a: Vec3, b: Vec3, lift: f32, rng: &mut Rng) {
    let len = a.distance(b);
    if len < 0.05 {
        return;
    }
    let r = if t.ridge_radius_m > 0.0 {
        t.ridge_radius_m
    } else {
        t.tile_size_m[0] * 0.4
    };
    let n = (len / 0.42).ceil().max(1.0) as usize;
    for k in 0..n {
        let (p0, p1) = (
            a.lerp(b, k as f32 / n as f32),
            a.lerp(b, (k + 1) as f32 / n as f32 + 0.04 / len),
        );
        let s = m.slot(&t.material, rng.u32());
        let up = Vec3::Y * (lift + rng.sym(0.01));
        m.cylinder(
            s,
            p0 + up,
            p1.min(b.max(p1)) + up,
            r,
            r * 0.92,
            8,
            k == 0 || k + 1 == n,
            UvXf::random(rng, 0.6, 0.0, 1.0),
        );
    }
}

/// Move a point offset from the plane's ridge edge up the slope into the ridge's vertical
/// bisector, so two slopes' thick coverings meet (mitre) instead of leaving a gap.
fn mitre(p: &RoofPlane, pos: Vec3, ridge: Vec3) -> Vec3 {
    let (n, up) = (p.normal(), p.up());
    let nh = Vec3::new(n.x, 0.0, n.z).normalize_or(Vec3::Z);
    let s_out = (pos - ridge).dot(nh);
    let along = -up.dot(nh);
    if along > 0.05 && s_out > 0.0 {
        pos + up * (s_out / along)
    } else {
        pos
    }
}

/// Layered thatch over a plane: stacked courses stepping out toward the eave, a ragged fringe,
/// finished verges. `extra` adds thickness (style), `ragged` scales the fringe noise.
#[allow(clippy::too_many_arguments)]
pub fn thatch(
    m: &mut KitMesh,
    th: &ThatchPiece,
    p: &RoofPlane,
    extra: f32,
    ragged: f32,
    proxy: bool,
    rng: &mut Rng,
) -> usize {
    let slot = m.slot(&th.material, 0);
    let slot_b = m.slot(&th.material, 1);
    let total = th.thickness_m + extra;
    let (n, across, up) = (p.normal(), p.across(), p.up());
    let slen = p.slope_len();
    let w0 = p.width_at(0.0);
    let seed = rng.u32();
    if proxy {
        let t = thatch_top(th, extra);
        let mut top: Vec<Vec3> = [p.eave_l, p.eave_r, p.ridge_r, p.ridge_l]
            .iter()
            .map(|q| *q + n * t)
            .collect();
        top[2] = mitre(p, top[2], p.ridge_r);
        top[3] = mitre(p, top[3], p.ridge_l);
        let uv = |q: Vec3| {
            let l = q - p.eave_l;
            Vec2::new(l.dot(across), -l.dot(up))
        };
        m.quad_uv(slot, [top[0], top[1], top[2], top[3]], n, uv);
        m.quad_uv(slot, [p.eave_l, p.eave_r, top[1], top[0]], -up, uv);
        m.quad_uv(slot, [p.eave_l, p.eave_r, p.ridge_r, p.ridge_l], -n, uv);
        if p.verge {
            m.quad_uv(slot, [p.eave_l, p.ridge_l, top[3], top[0]], -across, uv);
            m.quad_uv(slot, [p.eave_r, p.ridge_r, top[2], top[1]], across, uv);
        }
        return 4;
    }
    let layers = th.layers.max(1);
    let step = total * THATCH_STEP;
    let seg = th.fringe_segment_m.max(0.05);
    let nu = ((w0 / seg).ceil() as u32).clamp(4, 160);
    let mut tris = 0;
    for k in 0..layers {
        // Layer k starts higher up the slope and sits a step further out; its top is hidden
        // under layer k + 1 beyond that layer's start, so it stops there.
        let t_of = |k: u32| {
            if k == 0 {
                0.0
            } else {
                (k as f32 / layers as f32) * 0.55
            }
        };
        let t0 = t_of(k);
        let t_end = if k + 1 == layers {
            1.0
        } else {
            (t_of(k + 1) + 0.08).min(1.0)
        };
        let zb = step * k as f32;
        let zt = zb + total;
        let nt = (((t_end - t0) * slen / 0.45).ceil() as u32).clamp(2, 40);
        let layer_seed = seed ^ (k * 7919);
        // Fringe: per column extension down the slope and thickness taper.
        let fringe: Vec<f32> = (0..=nu)
            .map(|i| {
                let x = i as f32 / nu as f32 * w0;
                let r =
                    vnoise3(Vec3::new(x / seg * 0.9, k as f32 * 3.1, 0.0), layer_seed) * 0.5 + 0.5;
                let fine = ((crate::kit_mesh::hash(layer_seed, i) & 0xff) as f32 / 255.0) * 0.6;
                th.eave_fringe_m * (0.25 + 0.75 * (r * 0.6 + fine)) * (0.6 + ragged * 2.0)
            })
            .collect();
        let bulge = |u: f32, t: f32| {
            let q = Vec3::new(u * w0 * 0.55, t * slen * 0.55, k as f32 * 1.7);
            th.bulge_m
                * (vnoise3(q, layer_seed ^ 0x77) * 0.7 + vnoise3(q * 2.7, layer_seed ^ 0x99) * 0.3)
        };
        let side_round = |u: f32| {
            // Verges roll over: thinner right at the edge.
            if p.verge {
                (u.min(1.0 - u) * w0 / 0.25).clamp(0.0, 1.0).sqrt()
            } else {
                1.0
            }
        };
        let mut verts: Vec<(Vec3, Vec3, Vec2)> = Vec::new();
        let mut idx: Vec<[u32; 3]> = Vec::new();
        let row = nu + 1;
        // Top surface.
        for j in 0..=nt {
            let t = t0 + (t_end - t0) * j as f32 / nt as f32;
            for i in 0..=nu {
                let u = i as f32 / nu as f32;
                let mut q = p.at(u, t);
                let ext = if j == 0 { fringe[i as usize] } else { 0.0 };
                q -= up * ext;
                let r = side_round(u);
                let h = zb + (zt - zb) * (0.55 + 0.45 * r) + bulge(u, t)
                    - if j == 0 { (zt - zb) * 0.25 } else { 0.0 };
                let mut pos = q + n * h;
                if j == nt && k + 1 == layers {
                    // The top course meets the other slope under the ridge roll.
                    pos = mitre(p, pos, p.at(u, 1.0));
                }
                let uv = Vec2::new(u * w0, (1.0 - t) * slen + ext);
                verts.push((pos, n, uv));
            }
        }
        for j in 0..nt {
            for i in 0..nu {
                let a = j * row + i;
                idx.push([a, a + 1, a + row + 1]);
                idx.push([a, a + row + 1, a + row]);
            }
        }
        // Lip (cut ends of the straw) from the top surface's lower edge down to the layer base.
        let base = verts.len() as u32;
        for i in 0..=nu {
            let u = i as f32 / nu as f32;
            let q = p.at(u, t0) - up * (fringe[i as usize] * 1.15);
            verts.push((q + n * zb, -up, Vec2::new(u * w0, 0.0)));
        }
        for i in 0..nu {
            let (a, b) = (i, i + 1);
            idx.push([a, base + i, base + i + 1]);
            idx.push([a, base + i + 1, b]);
        }
        // Underside of the lowest layer (seen from below the eave).
        if k == 0 {
            let ub = verts.len() as u32;
            for j in 0..=1u32 {
                let t = j as f32;
                for i in 0..=nu {
                    let u = i as f32 / nu as f32;
                    let q = p.at(u, t)
                        - up * if j == 0 {
                            fringe[i as usize] * 1.15
                        } else {
                            0.0
                        };
                    verts.push((q + n * zb, -n, Vec2::new(u * w0, (1.0 - t) * slen)));
                }
            }
            for i in 0..nu {
                let a = ub + i;
                idx.push([a, a + row + 1, a + 1]);
                idx.push([a, a + row, a + row + 1]);
            }
        }
        // Verges: close the sides from the base to the top surface.
        if p.verge {
            for side in [0u32, nu] {
                let vb = verts.len() as u32;
                let u = side as f32 / nu as f32;
                for j in 0..=nt {
                    let t = t0 + (t_end - t0) * j as f32 / nt as f32;
                    let top = verts[(j * row + side) as usize].0;
                    let q = p.at(u, t)
                        - if j == 0 {
                            up * fringe[side as usize] * 1.15
                        } else {
                            Vec3::ZERO
                        };
                    let out = if side == 0 { -across } else { across };
                    verts.push((q, out, Vec2::new(t * slen, 0.0)));
                    verts.push((top, out, Vec2::new(t * slen, zt - zb)));
                }
                for j in 0..nt {
                    let a = vb + 2 * j;
                    idx.push([a, a + 2, a + 1]);
                    idx.push([a + 1, a + 2, a + 3]);
                }
            }
        }
        // Orient every triangle away from the layer's interior (the slab mid-surface).
        let centre = p.at(0.5, (t0 + t_end) * 0.5) + n * ((zb + zt) * 0.5);
        for tri in &mut idx {
            let [a, b, c] = tri.map(|i| verts[i as usize].0);
            let nn = (b - a).cross(c - a);
            let want = verts[tri[0] as usize].1;
            let dir = if want.dot(n).abs() > 0.5 {
                want
            } else {
                ((a + b + c) / 3.0 - centre).normalize_or(want)
            };
            if nn.dot(dir) < 0.0 {
                tri.swap(1, 2);
            }
        }
        // Smooth the top normals from the surface.
        let mut acc = vec![Vec3::ZERO; verts.len()];
        for tri in &idx {
            let [a, b, c] = tri.map(|i| verts[i as usize].0);
            let nn = (b - a).cross(c - a);
            for i in tri {
                acc[*i as usize] += nn;
            }
        }
        let top_count = ((nt + 1) * row) as usize;
        for (i, v) in verts.iter_mut().enumerate().take(top_count) {
            v.1 = acc[i].normalize_or(n);
        }
        tris += idx.len();
        m.raw(if k + 1 == layers { slot_b } else { slot }, &verts, &idx);
    }
    tris
}

/// Outward step of each thatch course over the one below (fraction of the thickness).
const THATCH_STEP: f32 = 0.12;

/// Height of the thatch surface above the roof plane at the ridge.
pub fn thatch_top(th: &ThatchPiece, extra: f32) -> f32 {
    let total = th.thickness_m + extra;
    total + total * THATCH_STEP * (th.layers.max(1) - 1) as f32
}

/// Thatch ridge roll along `ridge[0]..ridge[1]` plus a ridge cap band with a scalloped lower edge.
pub fn thatch_ridge(
    m: &mut KitMesh,
    th: &ThatchPiece,
    planes: &[RoofPlane],
    ridge: [Vec3; 2],
    extra: f32,
    proxy: bool,
    rng: &mut Rng,
) {
    let [a, b] = ridge;
    let total = thatch_top(th, extra);
    let slot = m.slot(&th.material, 1);
    let r = th.ridge_roll_radius_m;
    if r > 0.0 {
        // The mitred slopes meet at `total / cos(pitch)` above the ridge line.
        let cos_p = planes.first().map_or(1.0, |p| p.normal().y.max(0.3));
        let lift = Vec3::Y * (total / cos_p - r * 0.55);
        let n = if proxy {
            1
        } else {
            ((a.distance(b) / 0.6).ceil() as usize).max(1)
        };
        for k in 0..n {
            let (p0, p1) = (
                a.lerp(b, k as f32 / n as f32),
                a.lerp(b, (k + 1) as f32 / n as f32),
            );
            let rr = r * if proxy { 1.0 } else { 1.0 + rng.sym(0.08) };
            m.cylinder(
                slot,
                p0 + lift,
                p1 + lift,
                rr,
                rr,
                if proxy { 6 } else { 12 },
                k == 0 || k + 1 == n,
                UvXf {
                    end_scale: 1.0,
                    ..UvXf::random(rng, 1.0, 0.0, 1.0)
                },
            );
        }
    }
    if proxy || th.ridge_cap_m <= 0.0 {
        return;
    }
    // Cap band on each plane whose top edge lies on the ridge.
    for p in planes {
        if p.ridge_l.distance(p.ridge_r) < 0.1 {
            continue;
        }
        let slen = p.slope_len();
        let t0 = (1.0 - th.ridge_cap_m / slen).max(0.0);
        let (n, up) = (p.normal(), p.up());
        let w = p.width_at(1.0);
        let teeth = ((w / 0.45).round() as u32).max(2);
        let segs = teeth * 2;
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let z = total + 0.05;
        for i in 0..=segs {
            let u = i as f32 / segs as f32;
            let tooth = if i % 2 == 1 { 0.18 } else { 0.0 };
            let lo = p.at(u, t0) - up * tooth + n * (z - 0.02);
            let hi = p.at(u, 1.0) + n * (z + 0.06);
            verts.push((lo, n, Vec2::new(u * w, th.ridge_cap_m + tooth)));
            verts.push((hi, n, Vec2::new(u * w, 0.0)));
        }
        for i in 0..segs {
            let a = 2 * i;
            idx.push([a, a + 2, a + 1]);
            idx.push([a + 1, a + 2, a + 3]);
        }
        for tri in &mut idx {
            let [a, b, c] = tri.map(|i: u32| verts[i as usize].0);
            if (b - a).cross(c - a).dot(n) < 0.0 {
                tri.swap(1, 2);
            }
        }
        m.raw(slot, &verts, &idx);
        // Lip of the cap.
        let mut lip = Vec::new();
        let mut li = Vec::new();
        for i in 0..=segs {
            let u = i as f32 / segs as f32;
            let tooth = if i % 2 == 1 { 0.18 } else { 0.0 };
            let lo = p.at(u, t0) - up * tooth;
            lip.push((lo + n * (z - 0.02), -up, Vec2::new(u * w, 0.0)));
            lip.push((lo + n * (total - 0.06), -up, Vec2::new(u * w, 0.08)));
        }
        for i in 0..segs {
            let a = 2 * i;
            li.push([a, a + 1, a + 2]);
            li.push([a + 1, a + 3, a + 2]);
        }
        for tri in &mut li {
            let [a, b, c] = tri.map(|i: u32| lip[i as usize].0);
            let want = lip[tri[0] as usize].1;
            if (b - a).cross(c - a).dot(want) < 0.0 {
                tri.swap(1, 2);
            }
        }
        m.raw(slot, &lip, &li);
    }
}

/// Moss pads lying on a roof plane (`density` per m², scaled by coverage 0..1).
pub fn moss_pads(
    m: &mut KitMesh,
    slot: usize,
    p: &RoofPlane,
    lift: f32,
    coverage: f32,
    rng: &mut Rng,
) {
    let area = p.width_at(0.5) * p.slope_len();
    let count = (area * coverage * 0.35).round() as usize;
    let (n, across, up) = (p.normal(), p.across(), p.up());
    for _ in 0..count.min(60) {
        // Moss favours the lower, damper part of the slope.
        let t = rng.f01().powf(1.6) * 0.85;
        let u = rng.range(0.05, 0.95);
        let c = p.at(u, t) + n * lift;
        let (rx, ry) = (rng.range(0.25, 0.7), rng.range(0.2, 0.5));
        let seed = rng.u32();
        let seg = 6u32;
        let mut verts = vec![(c + n * 0.035, n, Vec2::ZERO)];
        let mut idx = Vec::new();
        for k in 0..seg {
            let a = k as f32 / seg as f32 * std::f32::consts::TAU;
            let wob = 0.75
                + 0.5 * (vnoise3(Vec3::new(a.cos() * 2.0, a.sin() * 2.0, 0.0), seed) * 0.5 + 0.5);
            let q = c + (across * a.cos() * rx + up * a.sin() * ry) * wob;
            verts.push((q, n, Vec2::new(a.cos() * rx, a.sin() * ry)));
            idx.push([0, 1 + k, 1 + (k + 1) % seg]);
        }
        for tri in &mut idx {
            let [a, b, c] = tri.map(|i: u32| verts[i as usize].0);
            if (b - a).cross(c - a).dot(n) < 0.0 {
                tri.swap(1, 2);
            }
        }
        m.raw(slot, &verts, &idx);
    }
}

/// Rafter tails (and brackets, fascia) under the eave of `p`.
#[allow(clippy::too_many_arguments)]
pub fn eaves(
    m: &mut KitMesh,
    kit: &Kit,
    e: &EavePiece,
    p: &RoofPlane,
    deck: f32,
    wall_drop: f32,
    proxy: bool,
    trim: Option<&Trim>,
    rng: &mut Rng,
) -> anyhow::Result<usize> {
    let rafter: &BeamPiece = kit.beam(&e.rafter)?;
    let (n, across, up) = (p.normal(), p.across(), p.up());
    let slen = p.slope_len();
    let w = p.width_at(0.0);
    let count = (w / e.spacing_m).floor().max(1.0) as usize;
    let tw = p.t_wall;
    let mut n_out = 0;
    for k in 0..=count {
        let u = (k as f32 / count as f32).clamp(0.02, 0.98);
        let a = p.at(u, 0.0) + up * 0.02;
        let b = p.at(u, (tw + 0.35 / slen).min(1.0));
        if a.distance(b) < 0.1 {
            continue;
        }
        let drop = n * (deck + rafter.section_m[1] * 0.5);
        let (s, uv) = beam_look(m, trim, rafter, rng);
        // Tails run along the slope; their depth axis is the roof normal.
        m.beam(
            s,
            [a - drop, b - drop],
            n,
            [rafter.section_m[0], rafter.section_m[1]],
            if proxy { 0.0 } else { rafter.chamfer_m },
            uv,
        );
        n_out += 1;
        if let Some(bid) = &e.bracket
            && k % e.bracket_every.max(1) as usize == 0
            && !proxy
        {
            let br = kit.beam(bid)?;
            let wall = p.at(u, tw) - drop;
            let mid = a.lerp(wall, 0.45) - drop * 0.6;
            let foot = wall - Vec3::Y * wall_drop;
            let (s, uv) = beam_look(m, trim, br, rng);
            m.beam(s, [foot, mid], across, br.section_m, br.chamfer_m, uv);
            n_out += 1;
        }
    }
    if let Some(fid) = &e.fascia {
        let fb = kit.beam(fid)?;
        let (s, uv) = beam_look(m, trim, fb, rng);
        let off = n * (deck + fb.section_m[0] * 0.5) - up * 0.01;
        m.beam(
            s,
            [p.eave_l - off, p.eave_r - off],
            -up,
            fb.section_m,
            if proxy { 0.0 } else { fb.chamfer_m },
            uv,
        );
        n_out += 1;
    }
    Ok(n_out)
}

/// Barge boards along both verges of a gable plane.
pub fn barge(
    m: &mut KitMesh,
    b: &BeamPiece,
    p: &RoofPlane,
    deck: f32,
    proxy: bool,
    trim: Option<&Trim>,
    rng: &mut Rng,
) {
    let n = p.normal();
    for (e0, e1, out) in [
        (p.eave_l, p.ridge_l, -p.across()),
        (p.eave_r, p.ridge_r, p.across()),
    ] {
        let off = n * (deck + b.section_m[0] * 0.5 - 0.02) - out * (b.section_m[1] * 0.5);
        let (s, uv) = beam_look(m, trim, b, rng);
        m.beam(
            s,
            [e0 - off, e1 - off],
            out,
            b.section_m,
            if proxy { 0.0 } else { b.chamfer_m },
            uv,
        );
    }
}

/// Conical roof of tile rings over a drum (centre `c` at the eave base, radius incl. overhang).
pub fn cone_tiles(
    m: &mut KitMesh,
    t: &TilesPiece,
    c: Vec3,
    r: f32,
    height: f32,
    proxy: bool,
    rng: &mut Rng,
) -> usize {
    let apex = c + Vec3::Y * height;
    let slen = (r * r + height * height).sqrt();
    let deck_slot = m.slot(t.deck_material.as_deref().unwrap_or(&t.material), 0);
    // Smooth cone deck (soffit underneath) so gaps never show through.
    m.cylinder(
        deck_slot,
        c,
        apex,
        r,
        0.0,
        24,
        true,
        UvXf {
            end_scale: 1.0,
            ..Default::default()
        },
    );
    if proxy {
        let s = m.slot(&t.material, 0);
        m.cylinder(
            s,
            c + Vec3::Y * 0.02,
            apex + Vec3::Y * 0.02,
            r + 0.02,
            0.0,
            24,
            false,
            UvXf {
                end_scale: 1.0,
                ..Default::default()
            },
        );
        return 0;
    }
    let [tw, tl] = t.tile_size_m;
    let rp = tl * (1.0 - t.overlap);
    let rows = (slen / rp).ceil() as usize;
    let tilt = (t.thickness_m / rp).atan();
    let mut count = 0;
    for row in 0..rows {
        let s = row as f32 * rp + tl * 0.5;
        if s > slen - tl * 0.3 {
            break;
        }
        let k = 1.0 - s / slen;
        let rr = r * k;
        let circ = std::f32::consts::TAU * rr;
        let cols = (circ / tw).ceil().max(3.0) as usize;
        let off = if row % 2 == 1 { 0.5 } else { 0.0 };
        for col in 0..cols {
            let a = (col as f32 + off) / cols as f32 * std::f32::consts::TAU + rng.sym(0.01);
            let radial = Vec3::new(a.cos(), 0.0, a.sin());
            let base = c + radial * rr + Vec3::Y * (height * (1.0 - k));
            let up = (apex - (c + radial * r)).normalize();
            let tang = Vec3::Y.cross(radial).normalize();
            let nrm = tang.cross(up).normalize();
            let nrm = if nrm.dot(radial) < 0.0 { -nrm } else { nrm };
            let (sa, ca) = (tilt + rng.sym(t.jitter_deg.to_radians()) * 0.3).sin_cos();
            let y = up * ca - nrm * sa;
            let z = nrm * ca + up * sa;
            let o = base + nrm * (t.thickness_m * 0.5 + tl * 0.5 * tilt.sin());
            let f = Frame { o, x: tang, y, z };
            let w = (circ / cols as f32) * 0.97;
            let slot = m.slot(&t.material, rng.u32());
            m.chamfer_box(
                slot,
                &f,
                Vec3::new(w * 0.5, tl * 0.5, t.thickness_m * 0.5),
                0.0,
                UvXf::random(rng, 0.8, 0.0, 1.0),
            );
            count += 1;
        }
    }
    count
}
