//! Geometry primitives the kit assembler builds buildings from: chamfered beams with long-grain
//! and end-grain UVs, displaced rounded stones, recessed infill panels with a broken edge,
//! cylinders and hanging cloth. Output is one [`agf_geom::mesh::Mesh`] with a part per material
//! slot (material × tint variant), UVs in metres with a per-piece offset/rotation so a later
//! texture stage can paint pieces independently.
use crate::kit::Kit;
use agf_geom::mesh::{Material, Mesh, Part, Vertex, WindSway};
use glam::{Vec2, Vec3};
use std::collections::HashMap;

/// Deterministic 32-bit hash (FNV-style mix with avalanche).
pub fn hash(seed: u32, k: u32) -> u32 {
    let mut h = seed ^ k.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

pub fn hash_str(seed: u32, s: &str) -> u32 {
    s.bytes().fold(seed ^ 0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// Small deterministic generator for assembly decisions.
#[derive(Clone)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(hash(seed, 0x51ed_270b))
    }
    pub fn u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        hash(self.0, 0x2545_f491)
    }
    pub fn f01(&mut self) -> f32 {
        (self.u32() >> 8) as f32 / 16_777_216.0
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f01()
    }
    pub fn sym(&mut self, a: f32) -> f32 {
        self.range(-a, a)
    }
    pub fn fork(&mut self) -> Rng {
        Rng::new(self.u32())
    }
}

/// Value noise in [-1, 1].
pub fn vnoise3(p: Vec3, seed: u32) -> f32 {
    let f = p.floor();
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let (ix, iy, iz) = (f.x as i32, f.y as i32, f.z as i32);
    let h = |x: i32, y: i32, z: i32| {
        let v = hash(hash(hash(seed, x as u32), y as u32), z as u32);
        (v & 0xffff) as f32 / 32767.5 - 1.0
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(h(ix, iy, iz), h(ix + 1, iy, iz), s.x);
    let x10 = lerp(h(ix, iy + 1, iz), h(ix + 1, iy + 1, iz), s.x);
    let x01 = lerp(h(ix, iy, iz + 1), h(ix + 1, iy, iz + 1), s.x);
    let x11 = lerp(h(ix, iy + 1, iz + 1), h(ix + 1, iy + 1, iz + 1), s.x);
    lerp(lerp(x00, x10, s.y), lerp(x01, x11, s.y), s.z)
}

/// Orthonormal local frame.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub o: Vec3,
    pub x: Vec3,
    pub y: Vec3,
    pub z: Vec3,
}

impl Frame {
    pub fn world() -> Self {
        Self {
            o: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
            z: Vec3::Z,
        }
    }
    pub fn p(&self, l: Vec3) -> Vec3 {
        self.o + self.x * l.x + self.y * l.y + self.z * l.z
    }
    pub fn d(&self, l: Vec3) -> Vec3 {
        self.x * l.x + self.y * l.y + self.z * l.z
    }
    /// Frame whose `x` runs along `x` and `z` is as close to `z_hint` as possible.
    pub fn from_xz(o: Vec3, x: Vec3, z_hint: Vec3) -> Self {
        let x = x.normalize_or(Vec3::X);
        let mut z = z_hint - x * z_hint.dot(x);
        if z.length_squared() < 1e-8 {
            z = x.any_orthonormal_vector();
        }
        let z = z.normalize();
        Self {
            o,
            x,
            y: z.cross(x),
            z,
        }
    }
    /// Rotate the frame about its own `z` axis by `a` radians.
    pub fn roll_z(&self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self {
            o: self.o,
            x: self.x * c + self.y * s,
            y: self.y * c - self.x * s,
            z: self.z,
        }
    }
}

/// Per-piece UV transform: rotate (radians) then offset (metres).
#[derive(Clone, Copy, Debug, Default)]
pub struct UvXf {
    pub offset: Vec2,
    pub rot: f32,
    /// Scale of the end-grain faces of beams (and of every face when 1).
    pub end_scale: f32,
    /// Trim-sheet mapping `[v0, v1, u per metre]`: box faces map their across extent onto the
    /// strip `v0..v1` and tile along the length in U (no rotation).
    pub trim: Option<[f32; 3]>,
}

impl UvXf {
    pub fn apply(&self, uv: Vec2) -> Vec2 {
        let (s, c) = self.rot.sin_cos();
        Vec2::new(uv.x * c - uv.y * s, uv.x * s + uv.y * c) + self.offset
    }
    pub fn random(rng: &mut Rng, offset_m: f32, rot_deg: f32, end_scale: f32) -> Self {
        Self {
            offset: Vec2::new(
                rng.sym(offset_m.max(0.0)) + offset_m,
                rng.sym(offset_m.max(0.0)) + offset_m,
            ),
            rot: rng.sym(rot_deg.to_radians()),
            end_scale,
            trim: None,
        }
    }
}

/// The kit's trim sheet when its material is available for this build.
#[derive(Clone, Debug)]
pub struct Trim {
    pub slot: usize,
    pub sheet: crate::kit::TrimSheet,
}

impl Trim {
    /// UV transform onto strip `tag` (random U offset so neighbours differ).
    pub fn uv(&self, tag: &str, rng: &mut Rng) -> Option<UvXf> {
        let st = self.sheet.strip(tag)?;
        Some(UvXf {
            offset: Vec2::new(rng.range(0.0, 1.0), 0.0),
            rot: 0.0,
            end_scale: 1.0,
            trim: Some([st.v[0], st.v[1], 1.0 / self.sheet.u_repeat_m]),
        })
    }
}

/// Slot and UVs of a beam piece: its trim strip when the trim sheet is available, else its own
/// material with a random grain offset/rotation.
pub fn beam_look(
    m: &KitMesh,
    trim: Option<&Trim>,
    b: &crate::kit::BeamPiece,
    rng: &mut Rng,
) -> (usize, UvXf) {
    if let (Some(t), Some(tag)) = (trim, &b.trim)
        && let Some(uv) = t.uv(tag, rng)
    {
        return (t.slot, uv);
    }
    (
        m.slot(&b.material, rng.u32()),
        UvXf::random(rng, b.uv_offset_m, b.uv_rotate_deg, b.end_grain_scale),
    )
}

/// A material slot: kit material name, tint variant and the resolved tint.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    pub material: String,
    pub variant: u32,
    pub tint: [f32; 3],
}

#[derive(Default, Clone)]
struct Buf {
    v: Vec<Vertex>,
    i: Vec<u32>,
}

/// Mesh under construction, one buffer per slot.
pub struct KitMesh {
    pub slots: Vec<Slot>,
    bufs: Vec<Buf>,
    index: HashMap<String, (usize, u32)>,
    /// Material properties per slot (fallback colour, roughness, emissive).
    mats: Vec<Material>,
    /// End-grain UV scale per kit material (`KitMaterial::end_grain_scale`, 1.0 when unset).
    end_grain: HashMap<String, f32>,
}

fn vtx(p: Vec3, n: Vec3, uv: Vec2) -> Vertex {
    Vertex {
        position: p.to_array(),
        normal: n.to_array(),
        uv: uv.to_array(),
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1: [0.0; 2],
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    }
}

impl KitMesh {
    pub fn new(kit: &Kit) -> Self {
        let mut slots = Vec::new();
        let mut mats = Vec::new();
        let mut index = HashMap::new();
        for (name, m) in &kit.materials {
            let n = m.variants.max(1);
            index.insert(name.clone(), (slots.len(), n));
            for k in 0..n {
                // Variants spread symmetrically around the tint, with a small warm/cool shift.
                let f = if n == 1 {
                    0.0
                } else {
                    k as f32 / (n - 1) as f32 * 2.0 - 1.0
                };
                let j = m.tint_jitter * f;
                let tint = [
                    m.tint[0] * (1.0 + j * 1.1),
                    m.tint[1] * (1.0 + j),
                    m.tint[2] * (1.0 + j * 0.85),
                ];
                slots.push(Slot {
                    material: name.clone(),
                    variant: k,
                    tint,
                });
                let base = [
                    m.color[0] * tint[0],
                    m.color[1] * tint[1],
                    m.color[2] * tint[2],
                    1.0,
                ];
                mats.push(Material {
                    base,
                    roughness: m.roughness,
                    metallic: m.metallic,
                    emissive: m.emissive,
                    cutoff: m.alpha_cutoff.unwrap_or(-1.0),
                    ..Material::default()
                });
            }
        }
        let bufs = vec![Buf::default(); slots.len()];
        let end_grain = kit
            .materials
            .iter()
            .map(|(n, m)| (n.clone(), m.end_grain_scale.unwrap_or(1.0)))
            .collect();
        Self {
            slots,
            bufs,
            index,
            mats,
            end_grain,
        }
    }

    /// End-face UV scale of lintels and sills cut from `material` (1.0 unless it declares grain).
    pub fn end_grain(&self, material: &str) -> f32 {
        self.end_grain.get(material).copied().unwrap_or(1.0)
    }

    /// Slot of `material`, tint variant chosen by `pick`.
    pub fn slot(&self, material: &str, pick: u32) -> usize {
        let (start, n) = self.index.get(material).copied().unwrap_or_else(|| {
            panic!("kit material `{material}` (validated kits name only known materials)")
        });
        start + (pick % n) as usize
    }

    pub fn triangles(&self) -> usize {
        self.bufs.iter().map(|b| b.i.len() / 3).sum()
    }

    /// Vertex counts per slot, for deforming what is added after this point.
    pub fn mark(&self) -> Vec<usize> {
        self.bufs.iter().map(|b| b.v.len()).collect()
    }

    /// Apply `f(position) -> new position` to every vertex added since `mark`.
    pub fn deform_since(&mut self, mark: &[usize], f: impl Fn(Vec3) -> Vec3) {
        for (b, &m) in self.bufs.iter_mut().zip(mark) {
            for v in &mut b.v[m..] {
                v.position = f(Vec3::from(v.position)).to_array();
            }
        }
    }

    /// Apply `f` to every vertex (whole-building lean).
    pub fn deform_all(&mut self, f: impl Fn(Vec3) -> Vec3) {
        let zero = vec![0; self.bufs.len()];
        self.deform_since(&zero, f);
    }

    /// Polygon (convex, any winding) with flat normal `n` (the winding is fixed to face `n`).
    pub fn poly(&mut self, slot: usize, pts: &[Vec3], uvs: &[Vec2], n: Vec3) {
        if pts.len() < 3 {
            return;
        }
        let b = &mut self.bufs[slot];
        let base = b.v.len() as u32;
        for (p, uv) in pts.iter().zip(uvs) {
            b.v.push(vtx(*p, n, *uv));
        }
        let geo = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        let flip = geo.dot(n) < 0.0;
        for k in 1..pts.len() as u32 - 1 {
            if flip {
                b.i.extend([base, base + k + 1, base + k]);
            } else {
                b.i.extend([base, base + k, base + k + 1]);
            }
        }
    }

    /// Quad with planar UVs from `uv_of(point)` and normal `n`.
    pub fn quad_uv(&mut self, slot: usize, pts: [Vec3; 4], n: Vec3, uv_of: impl Fn(Vec3) -> Vec2) {
        let uvs = pts.map(&uv_of);
        self.poly(slot, &pts, &uvs, n);
    }

    /// Indexed triangle soup with per-vertex normals (already world space).
    pub fn raw(&mut self, slot: usize, verts: &[(Vec3, Vec3, Vec2)], tris: &[[u32; 3]]) {
        let b = &mut self.bufs[slot];
        let base = b.v.len() as u32;
        for (p, n, uv) in verts {
            b.v.push(vtx(*p, *n, *uv));
        }
        for t in tris {
            b.i.extend([base + t[0], base + t[1], base + t[2]]);
        }
    }

    /// Box with chamfered edges in `f` (half extents `h`), long grain along local X. UVs: faces
    /// facing ±Y/±Z use (x, other); end faces (±X) use (y, z) × `uv.end_scale`.
    pub fn chamfer_box(&mut self, slot: usize, f: &Frame, h: Vec3, ch: f32, uv: UvXf) {
        let ch = ch.clamp(0.0, h.min_element() * 0.45);
        let hh = h.to_array();
        let uv_of = |l: Vec3, n: Vec3| -> Vec2 {
            let a = n.abs();
            if let Some([v0, v1, upm]) = uv.trim {
                // Across coordinate of the face, normalised to 0..1, onto the strip.
                let (along, across, half) = if a.x >= a.y && a.x >= a.z {
                    (l.y, l.z, hh[2])
                } else if a.y >= a.z {
                    (l.x, l.z, hh[2])
                } else {
                    (l.x, l.y, hh[1])
                };
                let t = ((across / half.max(1e-4)) * 0.5 + 0.5).clamp(0.0, 1.0);
                return Vec2::new(along * upm + uv.offset.x, v0 + (v1 - v0) * t);
            }
            let raw = if a.x >= a.y && a.x >= a.z {
                Vec2::new(l.y, l.z) * uv.end_scale.max(0.01)
            } else if a.y >= a.z {
                Vec2::new(l.x, l.z)
            } else {
                Vec2::new(l.x, l.y)
            };
            uv.apply(raw)
        };
        let emit = |m: &mut Self, ls: &[Vec3], ln: Vec3| {
            let ws: Vec<Vec3> = ls.iter().map(|l| f.p(*l)).collect();
            let uvs: Vec<Vec2> = ls.iter().map(|l| uv_of(*l, ln)).collect();
            m.poly(slot, &ws, &uvs, f.d(ln).normalize());
        };
        let axis = |a: usize, v: f32| {
            let mut e = Vec3::ZERO;
            e[a] = v;
            e
        };
        // Faces.
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            for s in [-1.0f32, 1.0] {
                let pt = |sb: f32, sc: f32| {
                    axis(a, s * hh[a]) + axis(b, sb * (hh[b] - ch)) + axis(c, sc * (hh[c] - ch))
                };
                emit(
                    self,
                    &[pt(-1.0, -1.0), pt(1.0, -1.0), pt(1.0, 1.0), pt(-1.0, 1.0)],
                    axis(a, s),
                );
            }
        }
        if ch <= 1e-5 {
            return;
        }
        // Edge bevels.
        for a in 0..3 {
            for b in (a + 1)..3 {
                let c = 3 - a - b;
                for sa in [-1.0f32, 1.0] {
                    for sb in [-1.0f32, 1.0] {
                        let p = |sc: f32, on_a: bool| {
                            let (da, db) = if on_a {
                                (hh[a], hh[b] - ch)
                            } else {
                                (hh[a] - ch, hh[b])
                            };
                            axis(a, sa * da) + axis(b, sb * db) + axis(c, sc * (hh[c] - ch))
                        };
                        let n = (axis(a, sa) + axis(b, sb)).normalize();
                        emit(
                            self,
                            &[p(-1.0, true), p(1.0, true), p(1.0, false), p(-1.0, false)],
                            n,
                        );
                    }
                }
            }
        }
        // Corner triangles.
        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let s = Vec3::new(sx, sy, sz);
                    let pts: Vec<Vec3> = (0..3)
                        .map(|a| {
                            let mut v = (h - Vec3::splat(ch)) * s;
                            v[a] = hh[a] * s[a];
                            v
                        })
                        .collect();
                    emit(self, &pts, s.normalize());
                }
            }
        }
    }

    /// Beam from `span[0]` to `span[1]`; `section = [width, depth]`, depth along `depth_dir`.
    pub fn beam(
        &mut self,
        slot: usize,
        span: [Vec3; 2],
        depth_dir: Vec3,
        section: [f32; 2],
        ch: f32,
        uv: UvXf,
    ) {
        let [a, b] = span;
        let len = a.distance(b);
        if len < 1e-4 {
            return;
        }
        let f = Frame::from_xz((a + b) * 0.5, b - a, depth_dir);
        self.chamfer_box(
            slot,
            &f,
            Vec3::new(len * 0.5, section[0] * 0.5, section[1] * 0.5),
            ch,
            uv,
        );
    }

    /// Rounded, displaced block (one stone) in `f`, half extents `h`. `n` = face subdivisions
    /// (1 = plain rounded box). Displacement is capped at a quarter of the smallest half extent.
    #[allow(clippy::too_many_arguments)]
    pub fn stone(
        &mut self,
        slot: usize,
        f: &Frame,
        h: Vec3,
        roundness: f32,
        disp: f32,
        seed: u32,
        n: u32,
        uv: UvXf,
    ) {
        let n = n.clamp(1, 6);
        let r = roundness.clamp(0.0, 1.0) * h.min_element();
        let disp = disp.min(h.min_element() * 0.25);
        let inner = (h - Vec3::splat(r)).max(Vec3::ZERO);
        let freq = 1.0 / (h.min_element() * 1.6).max(0.02);
        let place = |q: Vec3, face_n: Vec3| -> (Vec3, Vec3) {
            let c = q.clamp(-inner, inner);
            let d = q - c;
            let an = if d.length_squared() > 1e-10 {
                d.normalize()
            } else {
                face_n
            };
            let p = if r > 0.0 { c + an * r } else { q };
            // Displace along the analytic normal; edges move less so stones keep a crisp outline.
            let k = vnoise3(q * freq, seed) * 0.7 + vnoise3(q * freq * 2.3, seed ^ 0xa5a5) * 0.3;
            (p + an * (disp * k), an)
        };
        let hh = h.to_array();
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            for s in [-1.0f32, 1.0] {
                let mut fn_ = Vec3::ZERO;
                fn_[a] = s;
                let mut verts: Vec<(Vec3, Vec3, Vec2)> =
                    Vec::with_capacity(((n + 1) * (n + 1)) as usize);
                let mut border = Vec::with_capacity(verts.capacity());
                for j in 0..=n {
                    for i in 0..=n {
                        let mut q = Vec3::ZERO;
                        q[a] = s * hh[a];
                        q[b] = (i as f32 / n as f32 * 2.0 - 1.0) * hh[b];
                        q[c] = (j as f32 / n as f32 * 2.0 - 1.0) * hh[c];
                        let (p, an) = place(q, fn_);
                        let raw = Vec2::new(q[b], q[c]);
                        verts.push((p, an, uv.apply(raw)));
                        border.push(i == 0 || j == 0 || i == n || j == n);
                    }
                }
                let mut tris = Vec::with_capacity((n * n * 2) as usize);
                let row = n + 1;
                for j in 0..n {
                    for i in 0..n {
                        let v0 = j * row + i;
                        tris.push([v0, v0 + 1, v0 + row + 1]);
                        tris.push([v0, v0 + row + 1, v0 + row]);
                    }
                }
                // Orient outward and smooth interior normals from the displaced surface.
                let mut acc = vec![Vec3::ZERO; verts.len()];
                for t in &mut tris {
                    let [p0, p1, p2] = t.map(|k| verts[k as usize].0);
                    let mut nn = (p1 - p0).cross(p2 - p0);
                    if nn.dot(fn_) < 0.0 {
                        t.swap(1, 2);
                        nn = -nn;
                    }
                    for k in *t {
                        acc[k as usize] += nn;
                    }
                }
                let world: Vec<(Vec3, Vec3, Vec2)> = verts
                    .iter()
                    .enumerate()
                    .map(|(k, (p, an, uv))| {
                        let nl = if border[k] {
                            *an
                        } else {
                            acc[k].normalize_or(*an)
                        };
                        (f.p(*p), f.d(nl).normalize_or(f.z), *uv)
                    })
                    .collect();
                self.raw(slot, &world, &tris);
            }
        }
    }

    /// Recessed infill panel in the wall frame `f` (wall x right, y up, z out). `outline` is the
    /// member opening (convex, metres); the face sits at `z_face`, its edge rolls back into the
    /// members over `band` with noise `noise` (the broken daub edge) to `z_face - depth`.
    #[allow(clippy::too_many_arguments)]
    pub fn panel(
        &mut self,
        slot: usize,
        f: &Frame,
        outline: &[Vec2],
        z_face: f32,
        depth: f32,
        band: f32,
        noise: f32,
        bulge: f32,
        seed: u32,
        uv: UvXf,
    ) {
        if outline.len() < 3 {
            return;
        }
        // Subdivide the outline so the broken edge has detail.
        let mut ring: Vec<Vec2> = Vec::new();
        for k in 0..outline.len() {
            let (a, b) = (outline[k], outline[(k + 1) % outline.len()]);
            let segs = ((a.distance(b) / 0.1).ceil() as usize).max(1);
            for s in 0..segs {
                ring.push(a.lerp(b, s as f32 / segs as f32));
            }
        }
        let c = outline.iter().copied().sum::<Vec2>() / outline.len() as f32;
        let min_half = outline
            .iter()
            .map(|p| p.distance(c))
            .fold(f32::INFINITY, f32::min);
        let band = band.min(min_half * 0.45).max(0.0);
        let mut verts: Vec<(Vec3, Vec3, Vec2)> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let n_out = f.z;
        // Centre (pillowed).
        verts.push((f.p(Vec3::new(c.x, c.y, z_face + bulge)), n_out, uv.apply(c)));
        let m = ring.len() as u32;
        for p in &ring {
            let to_c = (c - *p).normalize_or(Vec2::ZERO);
            let k = vnoise3(Vec3::new(p.x * 7.0, p.y * 7.0, 0.5), seed) * 0.5 + 0.5;
            let inset = band * (0.35 + 0.65 * k) + noise * k;
            let ip = *p + to_c * inset.min(min_half * 0.6);
            let ib = (inset / band.max(1e-4)).min(1.0);
            // Inner ring (face) and outer ring (rolled back into the gap at the member).
            let nin = (n_out * 0.85 - f.x * to_c.x * 0.3 - f.y * to_c.y * 0.3).normalize();
            verts.push((f.p(Vec3::new(ip.x, ip.y, z_face)), nin, uv.apply(ip)));
            let back = z_face - depth * (0.6 + 0.4 * ib);
            let nb = (n_out * 0.4 - f.x * to_c.x - f.y * to_c.y).normalize_or(n_out);
            verts.push((f.p(Vec3::new(p.x, p.y, back)), nb, uv.apply(*p)));
        }
        for k in 0..m {
            let (i0, o0) = (1 + 2 * k, 2 + 2 * k);
            let k1 = (k + 1) % m;
            let (i1, o1) = (1 + 2 * k1, 2 + 2 * k1);
            tris.push([0, i0, i1]);
            tris.push([i0, o0, o1]);
            tris.push([i0, o1, i1]);
        }
        // Orient toward +z of the wall.
        for t in &mut tris {
            let [p0, p1, p2] = t.map(|k| verts[k as usize].0);
            if (p1 - p0).cross(p2 - p0).dot(n_out) < 0.0 {
                t.swap(1, 2);
            }
        }
        self.raw(slot, &verts, &tris);
    }

    /// Frustum between `a` and `b` (radii `r0`, `r1`), `segs` sides, optional caps; UVs: u around
    /// (metres of circumference at each end's own radius), v along the true slant length.
    #[allow(clippy::too_many_arguments)]
    pub fn cylinder(
        &mut self,
        slot: usize,
        a: Vec3,
        b: Vec3,
        r0: f32,
        r1: f32,
        segs: u32,
        caps: bool,
        uv: UvXf,
    ) {
        let len = a.distance(b);
        if len < 1e-5 {
            return;
        }
        let f = Frame::from_xz(a, b - a, (b - a).any_orthonormal_vector());
        let segs = segs.max(3);
        let slant = (r0 - r1).hypot(len);
        let slope = (r0 - r1) / len;
        let dt = std::f32::consts::TAU / segs as f32;
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        // Per-wedge metric UVs: width at `a` is `dt * r0`, width at `b` is `dt * r1`, height is
        // `slant`, so cones and tapered frustums keep exact 1.0 UV/m texel density without
        // degenerate apex triangles.
        let cone_top = r1 <= 1e-5;
        let cone_bot = r0 <= 1e-5;
        for k in 0..segs {
            let t0 = k as f32 * dt;
            let t1 = (k + 1) as f32 * dt;
            let tm = (k as f32 + 0.5) * dt;
            let d0 = f.y * t0.cos() + f.z * t0.sin();
            let d1 = f.y * t1.cos() + f.z * t1.sin();
            let dm = f.y * tm.cos() + f.z * tm.sin();
            let n0 = (d0 + f.x * slope).normalize();
            let n1 = (d1 + f.x * slope).normalize();
            let nm = (dm + f.x * slope).normalize();
            let um = tm * (r0 + r1) * 0.5;
            let base = verts.len() as u32;
            if cone_top {
                if cone_bot {
                    continue;
                }
                let half0 = 0.5 * dt * r0;
                verts.push((a + d0 * r0, n0, uv.apply(Vec2::new(um - half0, 0.0))));
                verts.push((a + d1 * r0, n1, uv.apply(Vec2::new(um + half0, 0.0))));
                verts.push((b, nm, uv.apply(Vec2::new(um, slant))));
                tris.push([base, base + 1, base + 2]);
            } else if cone_bot {
                let half1 = 0.5 * dt * r1;
                verts.push((a, nm, uv.apply(Vec2::new(um, 0.0))));
                verts.push((b + d0 * r1, n0, uv.apply(Vec2::new(um - half1, slant))));
                verts.push((b + d1 * r1, n1, uv.apply(Vec2::new(um + half1, slant))));
                tris.push([base, base + 2, base + 1]);
            } else {
                let half0 = 0.5 * dt * r0;
                let half1 = 0.5 * dt * r1;
                verts.push((a + d0 * r0, n0, uv.apply(Vec2::new(um - half0, 0.0))));
                verts.push((a + d1 * r0, n1, uv.apply(Vec2::new(um + half0, 0.0))));
                verts.push((b + d0 * r1, n0, uv.apply(Vec2::new(um - half1, slant))));
                verts.push((b + d1 * r1, n1, uv.apply(Vec2::new(um + half1, slant))));
                tris.push([base, base + 1, base + 2]);
                tris.push([base + 2, base + 1, base + 3]);
            }
        }
        let ctr = (a + b) * 0.5;
        for t in &mut tris {
            let [p0, p1, p2] = t.map(|k| verts[k as usize].0);
            let nn = (p1 - p0).cross(p2 - p0);
            let mid = (p0 + p1 + p2) / 3.0;
            let out = mid - ctr - f.x * (mid - ctr).dot(f.x);
            if nn.dot(out) < 0.0 {
                t.swap(1, 2);
            }
        }
        self.raw(slot, &verts, &tris);
        if caps {
            for (c, r, n) in [(a, r0, -f.x), (b, r1, f.x)] {
                if r <= 1e-5 {
                    continue;
                }
                let pts: Vec<Vec3> = (0..segs)
                    .map(|k| {
                        let t = k as f32 / segs as f32 * std::f32::consts::TAU;
                        c + (f.y * t.cos() + f.z * t.sin()) * r
                    })
                    .collect();
                let uvs: Vec<Vec2> = pts
                    .iter()
                    .map(|p| uv.apply(Vec2::new((*p - c).dot(f.y), (*p - c).dot(f.z))))
                    .collect();
                self.poly(slot, &pts, &uvs, n);
            }
        }
    }

    /// Hanging cloth (banner) in frame `f`: top edge along x from `-w/2..w/2` at y = 0, falling to
    /// y = -h, vertical folds displacing along z. Two-sided.
    #[allow(clippy::too_many_arguments)]
    pub fn cloth(
        &mut self,
        slot: usize,
        f: &Frame,
        w: f32,
        h: f32,
        folds: f32,
        depth: f32,
        seed: u32,
        pointed: bool,
    ) {
        let (nx, ny) = (16u32, 14u32);
        let pos = |i: u32, j: u32| {
            let u = i as f32 / nx as f32;
            let t = j as f32 / ny as f32;
            let x = (u - 0.5) * w;
            let mut y = -t * h;
            if pointed {
                // Swallow-tail hem: the middle is cut shorter.
                y += (1.0 - (2.0 * u - 1.0).abs()) * h * 0.18 * t * t;
            }
            let z = depth
                * (0.25 + 0.75 * t)
                * (std::f32::consts::TAU * folds * u + (seed % 7) as f32).sin()
                + depth * 0.4 * vnoise3(Vec3::new(x * 4.0, y * 4.0, 0.3), seed);
            Vec3::new(x, y, z)
        };
        self.mats[slot].wind_sway = WindSway::HangingCloth;
        for side in [1.0f32, -1.0] {
            let mut verts = Vec::new();
            let mut tris = Vec::new();
            for j in 0..=ny {
                for i in 0..=nx {
                    let p = pos(i, j);
                    let du = pos((i + 1).min(nx), j) - pos(i.saturating_sub(1), j);
                    let dv = pos(i, (j + 1).min(ny)) - pos(i, j.saturating_sub(1));
                    let n = dv.cross(du).normalize_or(Vec3::Z) * side;
                    verts.push((f.p(p + n * 0.003), f.d(n), Vec2::new(p.x, -p.y)));
                }
            }
            for j in 0..ny {
                for i in 0..nx {
                    let a = j * (nx + 1) + i;
                    let (b, c, d) = (a + 1, a + nx + 1, a + nx + 2);
                    tris.push([a, c, b]);
                    tris.push([b, c, d]);
                }
            }
            let fwd = f.z * side;
            for t in &mut tris {
                let [p0, p1, p2] = t.map(|k| verts[k as usize].0);
                if (p1 - p0).cross(p2 - p0).dot(fwd) < 0.0 {
                    t.swap(1, 2);
                }
            }
            let start = self.bufs[slot].v.len();
            self.raw(slot, &verts, &tris);
            for (k, v) in self.bufs[slot].v[start..].iter_mut().enumerate() {
                v.uv1 = [
                    (k as u32 / (nx + 1)) as f32 / ny as f32,
                    (k as u32 % (nx + 1)) as f32 / nx as f32,
                ];
            }
        }
    }

    /// Finish: tangents from UVs, bounds, and the per-part materials. Empty slots are dropped;
    /// the returned slots are parallel to `mesh.parts`.
    pub fn finish(self) -> (Mesh, Vec<Slot>) {
        let mut parts = Vec::new();
        let mut slots = Vec::new();
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for ((mut b, slot), mat) in self.bufs.into_iter().zip(self.slots).zip(self.mats) {
            if b.i.is_empty() {
                continue;
            }
            tangents(&mut b);
            for v in &b.v {
                lo = lo.min(Vec3::from(v.position));
                hi = hi.max(Vec3::from(v.position));
            }
            parts.push(Part {
                weather_masks: None,
                vertices: b.v,
                indices: b.i,
                material: mat,
            });
            slots.push(slot);
        }
        if parts.is_empty() {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        // Renderer convention (as the glTF loader): vertices live in the unit cube of `bounds`,
        // normals/tangents in that normalised space.
        let ext = (hi - lo).max(Vec3::splat(1e-6));
        for part in &mut parts {
            for v in &mut part.vertices {
                v.position = ((Vec3::from(v.position) - lo) / ext).to_array();
                v.normal = (Vec3::from(v.normal) * ext)
                    .normalize_or(Vec3::Y)
                    .to_array();
                let t = (Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]) / ext)
                    .normalize_or(Vec3::X);
                v.tangent = [t.x, t.y, t.z, v.tangent[3]];
            }
        }
        (
            Mesh {
                rig: None,
                parts,
                bounds: [lo.to_array(), hi.to_array()],
                ..Default::default()
            },
            slots,
        )
    }
}

/// Per-vertex tangents accumulated from the UV gradient of each triangle.
fn tangents(b: &mut Buf) {
    let mut t = vec![Vec3::ZERO; b.v.len()];
    let mut bt = vec![Vec3::ZERO; b.v.len()];
    for tri in b.i.as_chunks::<3>().0 {
        let [i0, i1, i2] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let (p0, p1, p2) = (
            Vec3::from(b.v[i0].position),
            Vec3::from(b.v[i1].position),
            Vec3::from(b.v[i2].position),
        );
        let (u0, u1, u2) = (
            Vec2::from(b.v[i0].uv),
            Vec2::from(b.v[i1].uv),
            Vec2::from(b.v[i2].uv),
        );
        let (e1, e2) = (p1 - p0, p2 - p0);
        let (d1, d2) = (u1 - u0, u2 - u0);
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let tt = (e1 * d2.y - e2 * d1.y) * r;
        let bb = (e2 * d1.x - e1 * d2.x) * r;
        for i in [i0, i1, i2] {
            t[i] += tt;
            bt[i] += bb;
        }
    }
    for (k, v) in b.v.iter_mut().enumerate() {
        let n = Vec3::from(v.normal);
        let mut tg = t[k] - n * n.dot(t[k]);
        if tg.length_squared() < 1e-12 {
            tg = n.any_orthonormal_vector();
        }
        let tg = tg.normalize();
        let w = if n.cross(tg).dot(bt[k]) < 0.0 {
            -1.0
        } else {
            1.0
        };
        v.tangent = [tg.x, tg.y, tg.z, w];
    }
}

