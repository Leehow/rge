//! Procedural broadleaf trees: a branching skeleton grown toward attraction points inside a crown
//! envelope (a light space-colonisation variant), swept into tapered bark tubes, and clothed with
//! alpha-tested leaf-cluster cards. Cards are composited from a scanned leaf atlas when one is
//! available, otherwise drawn procedurally. Every output is deterministic for a given spec.
//!
//! Meshes are emitted directly as [`agf_core::mesh::Mesh`] in the engine's normalised layout
//! (positions in the unit cube of `bounds`), so they need no GLB round trip.
use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
use glam::{Quat, Vec2, Vec3};
use std::sync::Arc;

/// Deterministic splitmix PRNG (shared with the other foliage generators).
#[derive(Clone)]
pub(crate) struct Rng(u64);
impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15)
    }
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }
    fn unit(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.range(-1., 1.), self.range(-1., 1.), self.range(-1., 1.));
            let l = v.length_squared();
            if l > 1e-4 && l <= 1.0 {
                return v / l.sqrt();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TreeKind {
    /// Broad, spreading crown on a short heavy trunk.
    Oak,
    /// Tall slender trunk with a narrow, open crown.
    Birch,
    /// Straight single trunk with whorled tiers of drooping branches dressed in needle-sprig
    /// cards (pine / spruce silhouette).
    Conifer,
}

#[derive(Clone, Copy, Debug)]
pub struct TreeSpec {
    pub kind: TreeKind,
    pub seed: u64,
    /// Total height in metres.
    pub height: f32,
}

/// Level of detail: 0 = hero (full skeleton, dense small cards), 1 = mid/far (main limbs only,
/// fewer larger cards, fewer tube sides).
#[derive(Clone, Copy, Debug)]
pub struct Lod {
    pub tube_sides: u32,
    pub max_depth: u32,
    pub cards: u32,
    pub card_scale: f32,
}
pub const LODS: [Lod; 2] = [
    Lod {
        tube_sides: 7,
        max_depth: 3,
        cards: 820,
        card_scale: 0.6,
    },
    Lod {
        tube_sides: 5,
        max_depth: 2,
        cards: 150,
        card_scale: 1.65,
    },
];

struct Branch {
    points: Vec<Vec3>,
    radii: Vec<f32>,
    depth: u32,
}

struct Crown {
    center: Vec3,
    radii: Vec3,
}
impl Crown {
    fn sample(&self, rng: &mut Rng, shell: f32) -> Vec3 {
        let d = rng.unit() * rng.range(shell, 1.0).cbrt();
        self.center + d * self.radii
    }
}

fn crown_for(spec: &TreeSpec) -> (Crown, f32, f32) {
    let h = spec.height;
    match spec.kind {
        TreeKind::Oak => (
            Crown {
                center: Vec3::new(0., h * 0.62, 0.),
                radii: Vec3::new(h * 0.42, h * 0.36, h * 0.42),
            },
            h * 0.36,       // trunk length before the first fork
            h * 0.035 + 0.1, // trunk base radius
        ),
        TreeKind::Birch | TreeKind::Conifer => (
            Crown {
                center: Vec3::new(0., h * 0.66, 0.),
                radii: Vec3::new(h * 0.2, h * 0.32, h * 0.2),
            },
            h * 0.55,
            h * 0.018 + 0.06,
        ),
    }
}

/// Grow a polyline from `start` toward `target`, bending with gravitropism and noise.
fn grow(rng: &mut Rng, start: Vec3, dir0: Vec3, target: Vec3, segs: usize, r0: f32, r1: f32, depth: u32, up: f32) -> Branch {
    let mut points = vec![start];
    let mut radii = vec![r0];
    let mut p = start;
    let mut dir = dir0.normalize_or(Vec3::Y);
    let total = (target - start).length().max(0.2);
    let step = total / segs as f32;
    for i in 1..=segs {
        let to = (target - p).normalize_or(dir);
        dir = (dir * 0.45 + to * 0.55 + Vec3::Y * up + rng.unit() * 0.18).normalize_or(dir);
        p += dir * step;
        points.push(p);
        radii.push(r0 + (r1 - r0) * i as f32 / segs as f32);
    }
    Branch {
        points,
        radii,
        depth,
    }
}

fn skeleton(spec: &TreeSpec, lod: &Lod, rng: &mut Rng) -> (Vec<Branch>, Crown) {
    let (crown, trunk_len, trunk_r) = crown_for(spec);
    let mut branches = Vec::new();
    let lean = Vec3::new(rng.range(-0.08, 0.08), 1.0, rng.range(-0.08, 0.08));
    let fork = Vec3::new(lean.x * trunk_len, trunk_len, lean.z * trunk_len);
    let trunk_top = match spec.kind {
        TreeKind::Oak => fork,
        TreeKind::Birch | TreeKind::Conifer => crown.center + Vec3::Y * crown.radii.y * 0.85,
    };
    let trunk = grow(rng, Vec3::ZERO, lean, trunk_top, 6, trunk_r, trunk_r * 0.55, 0, 0.0);
    branches.push(trunk);

    let limbs = match spec.kind {
        TreeKind::Oak => rng.range(4.0, 6.0) as usize,
        TreeKind::Birch | TreeKind::Conifer => rng.range(7.0, 10.0) as usize,
    };
    for l in 0..limbs {
        // Limbs start along the upper trunk (birch) or at the fork (oak).
        let start = match spec.kind {
            TreeKind::Oak => fork,
            TreeKind::Birch | TreeKind::Conifer => {
                let t = 0.45 + 0.55 * (l as f32 + rng.f()) / limbs as f32;
                trunk_top * t
            }
        };
        let azimuth = (l as f32 + rng.range(-0.3, 0.3)) / limbs as f32 * std::f32::consts::TAU;
        let out = Vec3::new(azimuth.cos(), 0.0, azimuth.sin());
        let target = crown.center + out * crown.radii.x * rng.range(0.55, 0.95)
            + Vec3::Y * crown.radii.y * rng.range(-0.1, 0.6);
        let r0 = match spec.kind {
            TreeKind::Oak => trunk_r * rng.range(0.42, 0.55),
            TreeKind::Birch | TreeKind::Conifer => trunk_r * rng.range(0.22, 0.3),
        };
        let limb = grow(rng, start, out + Vec3::Y * 0.9, target, 5, r0, r0 * 0.35, 1, 0.08);
        if lod.max_depth >= 2 {
            // Secondary branches toward random crown points near the limb end.
            let n = rng.range(3.0, 5.0) as usize;
            for b in 0..n {
                let k = 2 + (b * (limb.points.len() - 3)) / n.max(1);
                let s = limb.points[k];
                let rb = limb.radii[k] * 0.55;
                let tgt = crown.sample(rng, 0.35);
                let tgt = s + (tgt - s).clamp_length_max(crown.radii.x * 0.7);
                let br = grow(rng, s, tgt - s, tgt, 4, rb, rb * 0.3, 2, 0.05);
                if lod.max_depth >= 3 {
                    for t in 0..2 {
                        let kk = 1 + t + (rng.next() % 2) as usize;
                        let s2 = br.points[kk.min(br.points.len() - 1)];
                        let tgt2 = s2 + rng.unit() * crown.radii.x * 0.28 + Vec3::Y * 0.4;
                        let r2 = br.radii[kk.min(br.radii.len() - 1)] * 0.5;
                        branches.push(grow(rng, s2, tgt2 - s2, tgt2, 2, r2, r2 * 0.4, 3, 0.1));
                    }
                }
                branches.push(br);
            }
        }
        branches.push(limb);
    }
    (branches, crown)
}

struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}
impl Builder {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
    fn vertex(&mut self, position: Vec3, normal: Vec3, uv: Vec2, tangent: Vec3) -> u32 {
        self.vertex_ao(position, normal, uv, tangent, 1.0)
    }
    /// `ao` is stored in `uv1.x`; the foliage shader reads it as canopy self-occlusion.
    fn vertex_ao(&mut self, position: Vec3, normal: Vec3, uv: Vec2, tangent: Vec3, ao: f32) -> u32 {
        self.vertices.push(Vertex {
            position: position.to_array(),
            normal: normal.to_array(),
            uv: uv.to_array(),
            tangent: tangent.extend(1.0).to_array(),
            uv1: [ao, 0.],
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        });
        self.vertices.len() as u32 - 1
    }
}

/// Sweep each branch polyline into a tapered tube. UVs are metres / `bark_tile_m`.
fn tubes(branches: &[Branch], sides: u32, bark_tile_m: f32) -> Builder {
    let mut b = Builder::new();
    for br in branches {
        let n = br.points.len();
        let mut along = 0.0;
        let mut frame_x = {
            let d = (br.points[1] - br.points[0]).normalize_or(Vec3::Y);
            d.any_orthonormal_vector()
        };
        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let d = if i + 1 < n {
                br.points[i + 1] - br.points[i]
            } else {
                br.points[i] - br.points[i - 1]
            }
            .normalize_or(Vec3::Y);
            // Parallel-transport the ring frame to avoid twisting.
            frame_x = (frame_x - d * frame_x.dot(d)).normalize_or(d.any_orthonormal_vector());
            let frame_y = d.cross(frame_x);
            if i > 0 {
                along += (br.points[i] - br.points[i - 1]).length();
            }
            let r = br.radii[i];
            let circumference = std::f32::consts::TAU * r;
            let start = b.vertices.len() as u32;
            for s in 0..=sides {
                let a = s as f32 / sides as f32 * std::f32::consts::TAU;
                let nrm = frame_x * a.cos() + frame_y * a.sin();
                let uv = Vec2::new(
                    s as f32 / sides as f32 * (circumference / bark_tile_m).max(0.25).round().max(1.0),
                    along / bark_tile_m,
                );
                let tangent = d.cross(nrm).normalize_or(frame_x);
                b.vertex(br.points[i] + nrm * r, nrm, uv, tangent);
            }
            rows.push(start);
        }
        for i in 0..n - 1 {
            for s in 0..sides {
                let a = rows[i] + s;
                let c = rows[i + 1] + s;
                b.indices.extend_from_slice(&[a, c, a + 1, a + 1, c, c + 1]);
            }
        }
    }
    b
}

/// Leaf-cluster cards. Two thirds sit on secondary/twig branch points with the card's stem
/// edge on the branch and its up axis along the branch (bent outward and toward the light), so
/// the foliage follows the skeleton; the rest fill the crown shell with outward-facing cards.
fn cards(branches: &[Branch], crown: &Crown, lod: &Lod, spec: &TreeSpec, rng: &mut Rng) -> Builder {
    let mut anchors: Vec<(Vec3, Vec3)> = branches
        .iter()
        .filter(|b| b.depth >= 2 || (b.depth == 1 && lod.max_depth < 2))
        .flat_map(|b| {
            b.points.windows(2).map(|w| (w[1], (w[1] - w[0]).normalize_or(Vec3::Y)))
        })
        .collect();
    let want = lod.cards as usize;
    let mut b = Builder::new();
    let base_size = spec.height
        * match spec.kind {
            TreeKind::Oak => 0.13,
            TreeKind::Birch | TreeKind::Conifer => 0.11,
        };
    for i in 0..want {
        let size = base_size * lod.card_scale * rng.range(0.75, 1.25);
        let on_branch = i % 3 != 2 && !anchors.is_empty();
        let (center, q) = if on_branch {
            let k = (rng.next() % anchors.len() as u64) as usize;
            let (p, dir) = anchors[k];
            let outward = ((p - crown.center) / crown.radii).normalize_or(Vec3::Y);
            // Card up axis: along the branch, bent outward and a little toward the sky.
            let up = (dir * 0.7 + outward * 0.45 + Vec3::Y * 0.25 + rng.unit() * 0.35).normalize_or(Vec3::Y);
            // Twist about the up axis; the face leans outward so the crown reads from outside.
            let side = up.cross(outward + rng.unit() * 0.6).normalize_or(up.any_orthonormal_vector());
            let face = side.cross(up).normalize_or(Vec3::Z);
            let q = Quat::from_mat3(&glam::Mat3::from_cols(side, up, face));
            let jitter = rng.unit() * size * 0.15;
            (p + up * size * 0.45 + jitter, q)
        } else {
            let center = crown.sample(rng, 0.55);
            if anchors.is_empty() {
                anchors.push((center, Vec3::Y));
            }
            let outward = ((center - crown.center) / crown.radii).normalize_or(Vec3::Y);
            let facing = (outward * 0.6 + rng.unit() * 0.8).normalize_or(Vec3::Y);
            (center, Quat::from_rotation_arc(Vec3::Z, facing) * Quat::from_rotation_z(rng.range(0.0, std::f32::consts::TAU)))
        };
        let ax = q * Vec3::X * size * 0.5;
        let ay = q * Vec3::Y * size * 0.5;
        let face = q * Vec3::Z;
        // Canopy normal points from the crown centre so the cluster shades as one volume.
        let outward = ((center - crown.center) / crown.radii).normalize_or(Vec3::Y);
        let canopy_n = (outward * 0.75 + face * 0.25 + Vec3::Y * 0.2).normalize_or(Vec3::Y);
        let tangent = ax.normalize_or(Vec3::X);
        // Canopy occlusion: inner and lower cards are darker (approximates leaf self-shadowing).
        let ao_at = |p: Vec3| {
            let r = ((p - crown.center) / crown.radii).length().min(1.2);
            let below = ((crown.center.y - p.y) / crown.radii.y).clamp(0.0, 1.0);
            (0.28 + 0.72 * (r / 1.05).min(1.0).powf(1.6)) * (1.0 - 0.35 * below)
        };
        let i0 = b.vertex_ao(center - ax - ay, canopy_n, Vec2::new(0., 1.), tangent, ao_at(center - ax - ay));
        let i1 = b.vertex_ao(center + ax - ay, canopy_n, Vec2::new(1., 1.), tangent, ao_at(center + ax - ay));
        let i2 = b.vertex_ao(center + ax + ay, canopy_n, Vec2::new(1., 0.), tangent, ao_at(center + ax + ay));
        let i3 = b.vertex_ao(center - ax + ay, canopy_n, Vec2::new(0., 0.), tangent, ao_at(center - ax + ay));
        b.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
    }
    b
}

/// Materials a tree is built with.
#[derive(Clone)]
pub struct TreeMaterials {
    pub bark: Material,
    pub bark_tile_m: f32,
    pub leaves: Material,
    /// Texture sub-rects `[u0, v0, u1, v1]` cards may use (a sprig atlas; the sprig's base at
    /// `u0`, tip at `u1`). Empty = the whole texture.
    pub card_rects: Vec<[f32; 4]>,
}

/// Build one tree LOD as a normalised engine mesh.
pub fn build_tree(spec: &TreeSpec, lod_index: usize, mats: &TreeMaterials) -> Mesh {
    if spec.kind == TreeKind::Conifer {
        return build_conifer(spec, lod_index.min(2), mats);
    }
    let lod = &LODS[lod_index.min(LODS.len() - 1)];
    // The skeleton depends only on the seed so LODs share silhouette and placement.
    let mut rng = Rng::new(spec.seed);
    let (all, crown) = skeleton(spec, &LODS[0], &mut rng);
    let branches: Vec<Branch> = all.into_iter().filter(|b| b.depth <= lod.max_depth).collect();
    let bark = tubes(&branches, lod.tube_sides, mats.bark_tile_m);
    let mut card_rng = Rng::new(spec.seed.wrapping_mul(31).wrapping_add(lod_index as u64));
    let leaves = cards(&branches, &crown, lod, spec, &mut card_rng);
    normalise(vec![
        Part {
            weather_masks: None,
            vertices: bark.vertices,
            indices: bark.indices,
            material: mats.bark.clone(),
        },
        Part {
            weather_masks: None,
            vertices: leaves.vertices,
            indices: leaves.indices,
            material: mats.leaves.clone(),
        },
    ])
}

/// Number of LODs [`build_tree`] distinguishes for conifers (0 = hero, 2 = distant).
pub const CONIFER_LODS: usize = 3;

/// Conifer: straight trunk, whorls of drooping branches shrinking toward the top (cone), and
/// needle-sprig cards laid along every branch (crossed pairs near, single large cards far).
fn build_conifer(spec: &TreeSpec, lod: usize, mats: &TreeMaterials) -> Mesh {
    let mut rng = Rng::new(spec.seed);
    let h = spec.height;
    let trunk_r = h * 0.02 + 0.07;
    let lean = Vec3::new(rng.range(-0.03, 0.03), 1.0, rng.range(-0.03, 0.03));
    let top = lean * h;
    // Straight trunk (no wander: conifers keep a single upright leader).
    let trunk = Branch {
        points: (0..=8).map(|i| top * (i as f32 / 8.0)).collect(),
        radii: (0..=8).map(|i| trunk_r + (0.025 - trunk_r) * (i as f32 / 8.0).powf(0.8)).collect(),
        depth: 0,
    };
    let mut branches = vec![trunk];
    let first = h * rng.range(0.16, 0.24);
    let tier = h / rng.range(17.0, 21.0);
    let reach = h * rng.range(0.22, 0.27);
    let mut y = first;
    let mut whorl = 0;
    // (branch index, length) for card placement.
    let mut limbs: Vec<(usize, f32, f32)> = Vec::new();
    while y < h * 0.95 {
        let t = (y - first) / (h - first);
        let n = rng.range(6.0, 8.99) as usize;
        let keep = lod < 2 || whorl % 2 == 0;
        let phase = rng.range(0.0, std::f32::consts::TAU);
        for b in 0..n {
            let az = phase + b as f32 / n as f32 * std::f32::consts::TAU + rng.range(-0.35, 0.35);
            let out = Vec3::new(az.cos(), 0.0, az.sin());
            let len = (reach * (1.0 - t).powf(0.9) + 0.25) * rng.range(0.8, 1.1);
            let rise = (0.32 * t - 0.18) * len + rng.range(-0.05, 0.05) * len;
            let droop = (0.42 * (1.0 - t) + 0.08) * len;
            let start = top * (y / h);
            let segs = 5;
            let mut points = Vec::with_capacity(segs + 1);
            let mut radii = Vec::with_capacity(segs + 1);
            let r0 = trunk_r * (1.0 - y / h).max(0.15) * 0.42;
            for i in 0..=segs {
                let s = i as f32 / segs as f32;
                let wobble = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.5, 0.5), rng.range(-1.0, 1.0)) * 0.03 * len * s;
                points.push(start + out * (s * len) + Vec3::Y * (rise * s - droop * s * s) + wobble);
                radii.push(r0 * (1.0 - 0.85 * s));
            }
            if keep {
                branches.push(Branch { points, radii, depth: 1 });
                limbs.push((branches.len() - 1, len, t));
            }
        }
        y += tier * rng.range(0.85, 1.15) * (1.0 - 0.35 * t);
        whorl += 1;
    }
    let sides = [6, 4, 3][lod];
    let tube_branches: Vec<Branch> = branches
        .iter()
        .enumerate()
        .filter(|(i, _)| *i == 0 || lod < 2)
        .map(|(_, b)| Branch { points: b.points.clone(), radii: b.radii.clone(), depth: b.depth })
        .collect();
    let bark = tubes(&tube_branches, sides, mats.bark_tile_m);

    // Cards.
    let mut cards = Builder::new();
    let mut crng = Rng::new(spec.seed.wrapping_mul(131).wrapping_add(lod as u64));
    let rects: Vec<[f32; 4]> = if mats.card_rects.is_empty() { vec![[0., 0., 1., 1.]] } else { mats.card_rects.clone() };
    let (per_branch, crossed, scale) = [(4usize, true, 1.0f32), (3, false, 1.3), (2, false, 1.8)][lod];
    let axis_xz = |p: Vec3| Vec3::new(p.x - top.x * p.y / h, 0.0, p.z - top.z * p.y / h);
    let card = |b: &mut Builder, rng: &mut Rng, base: Vec3, dir: Vec3, len: f32, roll: f32| {
        let along = dir.normalize_or(Vec3::X);
        let side0 = along.cross(Vec3::Y).normalize_or(Vec3::Z);
        let q = Quat::from_axis_angle(along, roll);
        let side = q * side0;
        let width = len * 0.62;
        let face = along.cross(side).normalize_or(Vec3::Y);
        let face = if face.y < 0.0 { -face } else { face };
        let rect = rects[(rng.next() % rects.len() as u64) as usize];
        let radial = axis_xz(base + along * len * 0.5);
        let canopy_n = (radial.normalize_or(Vec3::X) * 0.55 + face * 0.35 + Vec3::Y * 0.35).normalize_or(Vec3::Y);
        let ao_at = |p: Vec3| {
            let rr = axis_xz(p).length() / (reach * (1.0 - (p.y / h).clamp(0.0, 1.0)) + 0.3);
            let low = 1.0 - (p.y / h).clamp(0.0, 1.0);
            ((0.35 + 0.65 * rr.clamp(0.0, 1.0).powf(1.3)) * (1.0 - 0.3 * low)).clamp(0.2, 1.0)
        };
        let tangent = along;
        let p = [base - side * width * 0.5, base + along * len - side * width * 0.5, base + along * len + side * width * 0.5, base + side * width * 0.5];
        let uv = [Vec2::new(rect[0], rect[3]), Vec2::new(rect[2], rect[3]), Vec2::new(rect[2], rect[1]), Vec2::new(rect[0], rect[1])];
        let i: Vec<u32> = (0..4).map(|k| b.vertex_ao(p[k], canopy_n, uv[k], tangent, ao_at(p[k]))).collect();
        b.indices.extend_from_slice(&[i[0], i[1], i[2], i[0], i[2], i[3]]);
    };
    for &(bi, len, t) in &limbs {
        let br = &branches[bi];
        for k in 0..per_branch {
            let s0 = (k as f32 + crng.range(0.0, 0.35)) / per_branch as f32 * 0.8;
            let idx = ((s0 * (br.points.len() - 1) as f32) as usize).min(br.points.len() - 2);
            let base = br.points[idx];
            let dir = br.points[(idx + 2).min(br.points.len() - 1)] - base;
            let clen = (len * (1.05 - s0 * 0.6) / per_branch as f32 * 1.6 * scale).clamp(0.3, 2.2 * scale) * crng.range(0.85, 1.15);
            let clen = clen.max(0.45 * (1.0 - t) + 0.3);
            if crossed {
                let (ra, rb) = (0.62 + crng.range(-0.2, 0.2), -0.62 + crng.range(-0.2, 0.2));
                card(&mut cards, &mut crng, base, dir, clen, ra);
                card(&mut cards, &mut crng, base, dir, clen, rb);
            } else {
                let r = crng.range(-0.35, 0.35);
                card(&mut cards, &mut crng, base, dir, clen, r);
            }
        }
    }
    // Crown tip: a small cone of sprigs angled up around the leader.
    for k in 0..5 {
        let az = k as f32 / 5.0 * std::f32::consts::TAU + crng.range(-0.3, 0.3);
        let base = top * crng.range(0.9, 0.95);
        let dir = Vec3::new(az.cos(), 0.9, az.sin());
        card(&mut cards, &mut crng, base, dir, h * 0.07 * scale.min(1.4), 0.0);
    }
    normalise(vec![
        Part { weather_masks: None, vertices: bark.vertices, indices: bark.indices, material: mats.bark.clone() },
        Part { weather_masks: None, vertices: cards.vertices, indices: cards.indices, material: mats.leaves.clone() },
    ])
}

/// A procedural needle sprig card (used when no scanned needle atlas is available): a stem from
/// the left edge to the right with dense short needles; the sprig base is at `u = 0`.
pub fn needle_card(width: u32, height: u32, seed: u64, rgb: [u8; 3]) -> Image {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let mut rng = Rng::new(seed);
    let (w, h) = (width as f32, height as f32);
    let stem = |x: f32| h * 0.5 + (x / w - 0.5) * h * 0.08;
    let mut dot = |x: f32, y: f32, c: [u8; 3]| {
        let (xi, yi) = (x as i32, y as i32);
        if xi >= 0 && yi >= 0 && xi < width as i32 && yi < height as i32 {
            let o = ((yi as u32 * width + xi as u32) * 4) as usize;
            rgba[o..o + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    };
    for i in 0..(width * 12) {
        let x = (i as f32 / 12.0).min(w - 1.0);
        let len = h * 0.42 * (1.0 - 0.6 * (x / w).powf(2.0)) * rng.range(0.6, 1.0);
        let side = if i % 2 == 0 { 1.0 } else { -1.0 };
        let ang = rng.range(0.5, 1.0);
        let shade = rng.range(0.7, 1.1);
        let c = rgb.map(|v| (v as f32 * shade).min(255.0) as u8);
        let steps = len as i32;
        for k in 0..steps {
            let f = k as f32;
            dot(x + f * (1.0 - ang) * 0.9, stem(x) + side * f * ang, c);
        }
    }
    for x in 0..width {
        dot(x as f32, stem(x as f32), [74, 56, 38]);
    }
    Image { width, height, rgba }
}

/// Convert metre-space parts into the engine's unit-cube mesh layout.
pub(crate) fn normalise_parts(parts: Vec<Part>) -> Mesh {
    normalise(parts)
}

fn normalise(mut parts: Vec<Part>) -> Mesh {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for p in &parts {
        for v in &p.vertices {
            lo = lo.min(Vec3::from(v.position));
            hi = hi.max(Vec3::from(v.position));
        }
    }
    let extent = hi - lo;
    let safe = Vec3::select(extent.cmpgt(Vec3::splat(1e-6)), extent, Vec3::ONE);
    for p in &mut parts {
        for v in &mut p.vertices {
            v.position = ((Vec3::from(v.position) - lo) / safe).to_array();
            v.normal = (Vec3::from(v.normal) * safe).normalize_or_zero().to_array();
            let t = glam::Vec4::from(v.tangent);
            v.tangent = (t.truncate() / safe).normalize_or_zero().extend(t.w).to_array();
        }
    }
    Mesh {
        rig: None,
        parts,
        bounds: [lo.to_array(), hi.to_array()],
        ..Default::default()
    }
}

/// A leaf atlas: equally sized cells, each holding one leaf with its stem at the bottom centre.
pub struct LeafAtlas<'a> {
    pub image: &'a Image,
    pub cols: u32,
    pub rows: u32,
    /// The atlas's tangent-space normal map (OpenGL convention), composited with the leaves.
    pub normal: Option<&'a Image>,
}

/// Bilinear RGBA sample at pixel coordinates (clamped).
pub(crate) fn sample_bilinear(img: &Image, x: f32, y: f32) -> [f32; 4] {
    bilinear(img, x, y)
}

fn bilinear(img: &Image, x: f32, y: f32) -> [f32; 4] {
    let x = x.clamp(0.0, img.width as f32 - 1.001);
    let y = y.clamp(0.0, img.height as f32 - 1.001);
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: u32, yy: u32| {
        let i = ((yy * img.width + xx) * 4) as usize;
        [img.rgba[i] as f32, img.rgba[i + 1] as f32, img.rgba[i + 2] as f32, img.rgba[i + 3] as f32]
    };
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    std::array::from_fn(|k| {
        let top = a[k] + (b[k] - a[k]) * fx;
        let bot = c[k] + (d[k] - c[k]) * fx;
        top + (bot - top) * fy
    })
}

/// Composite a leaf-cluster card: a forked twig with `leaves` leaves stamped along it. Colour is
/// kept in sRGB bytes; alpha is the leaf mask. With no atlas, leaves are drawn as lobed ellipses.
pub fn leaf_card(atlas: Option<&LeafAtlas>, size: u32, leaves: u32, seed: u64, fallback_rgb: [u8; 3]) -> Image {
    leaf_card_maps(atlas, size, leaves, seed, fallback_rgb).0
}

/// [`leaf_card`] plus the matching tangent-space normal map: each stamped leaf carries the
/// atlas normal, turned with the leaf; texels without a leaf stay flat.
pub fn leaf_card_maps(atlas: Option<&LeafAtlas>, size: u32, leaves: u32, seed: u64, fallback_rgb: [u8; 3]) -> (Image, Image) {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let mut nrm: Vec<u8> = [128u8, 128, 255, 255].repeat((size * size) as usize);
    let mut rng = Rng::new(seed);
    let s = size as f32;
    // Twig: main stem plus three forks, drawn first so leaves overlap it.
    let mut twig_points: Vec<(Vec2, Vec2)> = vec![(Vec2::new(0.5, 0.98), Vec2::new(0.5, 0.25))];
    for k in 0..3 {
        let t = 0.35 + 0.18 * k as f32;
        let side = if k % 2 == 0 { 1.0 } else { -1.0 };
        twig_points.push((Vec2::new(0.5, 1.0 - t), Vec2::new(0.5 + side * 0.32, 0.72 - t)));
    }
    for (a, b) in &twig_points {
        let steps = (s * 1.2) as u32;
        for i in 0..=steps {
            let p = a.lerp(*b, i as f32 / steps as f32) * s;
            let r = (s * 0.006).max(1.0);
            for dy in -(r as i32)..=(r as i32) {
                for dx in -(r as i32)..=(r as i32) {
                    let (x, y) = (p.x as i32 + dx, p.y as i32 + dy);
                    if x >= 0 && y >= 0 && x < size as i32 && y < size as i32 {
                        let o = ((y as u32 * size + x as u32) * 4) as usize;
                        rgba[o..o + 4].copy_from_slice(&[74, 56, 38, 255]);
                    }
                }
            }
        }
    }
    for _ in 0..leaves {
        let (a, b) = twig_points[(rng.next() % twig_points.len() as u64) as usize];
        let attach = a.lerp(b, rng.range(0.15, 1.0)) * s;
        let ang = rng.range(-2.2, 2.2) + std::f32::consts::PI; // leaf grows away from the twig
        let leaf_len = s * rng.range(0.26, 0.4);
        let (sin, cos) = ang.sin_cos();
        let shade = rng.range(0.78, 1.08);
        let cell = atlas.map(|at| (rng.next() % (at.cols * at.rows) as u64) as u32);
        let half = leaf_len * 0.75;
        let (x0, x1) = ((attach.x - half).max(0.) as u32, ((attach.x + half) as u32).min(size - 1));
        let (y0, y1) = ((attach.y - half).max(0.) as u32, ((attach.y + half) as u32).min(size - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                // Local leaf space: v from stem (0) to tip (1), u across (-0.5..0.5).
                let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - attach;
                let along = -(d.x * sin - d.y * cos) / leaf_len; // rotated -Y axis
                let across = (d.x * cos + d.y * sin) / leaf_len;
                if !(0.0..=1.0).contains(&along) || across.abs() > 0.5 {
                    continue;
                }
                let mut leaf_normal = None;
                let src = match (atlas, cell) {
                    (Some(at), Some(c)) => {
                        let cw = at.image.width as f32 / at.cols as f32;
                        let ch = at.image.height as f32 / at.rows as f32;
                        let (cx, cy) = ((c % at.cols) as f32 * cw, (c / at.cols) as f32 * ch);
                        let (sx, sy) = (cx + (0.5 + across) * cw, cy + (1.0 - along) * ch);
                        if let Some(nm) = at.normal {
                            let fx = nm.width as f32 / at.image.width as f32;
                            let fy = nm.height as f32 / at.image.height as f32;
                            leaf_normal = Some(bilinear(nm, sx * fx, sy * fy));
                        }
                        bilinear(at.image, sx, sy)
                    }
                    _ => {
                        let width = 0.42 * (std::f32::consts::PI * along).sin().powf(0.8)
                            * (1.0 + 0.12 * (along * 28.0).sin());
                        let inside = across.abs() < width * 0.5;
                        let vein = 1.0 - 0.18 * (-(across.abs() * 60.0)).exp();
                        [
                            fallback_rgb[0] as f32 * vein,
                            fallback_rgb[1] as f32 * vein,
                            fallback_rgb[2] as f32 * vein,
                            if inside { 255.0 } else { 0.0 },
                        ]
                    }
                };
                let alpha = src[3] / 255.0;
                if alpha < 0.02 {
                    continue;
                }
                let o = ((y * size + x) * 4) as usize;
                for k in 0..3 {
                    let v = (src[k] * shade).min(255.0);
                    rgba[o + k] = (v * alpha + rgba[o + k] as f32 * (1.0 - alpha)) as u8;
                }
                rgba[o + 3] = rgba[o + 3].max((alpha * 255.0) as u8);
                if let Some(t) = leaf_normal {
                    // The leaf is stamped turned by `ang` from the atlas's stem-down layout.
                    let (sn, cs) = (ang - std::f32::consts::PI).sin_cos();
                    let v = Vec2::new(t[0] / 127.5 - 1.0, t[1] / 127.5 - 1.0);
                    let r = Vec2::new(v.x * cs + v.y * sn, -v.x * sn + v.y * cs);
                    let enc = [r.x, r.y].map(|c| ((c + 1.0) * 127.5).clamp(0.0, 255.0));
                    for (k, e) in enc.into_iter().enumerate() {
                        nrm[o + k] = (e * alpha + nrm[o + k] as f32 * (1.0 - alpha)) as u8;
                    }
                    nrm[o + 2] = (t[2] * alpha + nrm[o + 2] as f32 * (1.0 - alpha)) as u8;
                }
            }
        }
    }
    // Bleed colour into transparent texels so filtered edges do not fringe dark.
    let mut out = rgba.clone();
    for _ in 0..4 {
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let o = ((y * size + x) * 4) as usize;
                if rgba[o + 3] > 0 {
                    continue;
                }
                for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                    let n = (((y as i32 + dy) as u32 * size + (x as i32 + dx) as u32) * 4) as usize;
                    let c = [out[n], out[n + 1], out[n + 2]];
                    if rgba[n + 3] > 0 || c != [0, 0, 0] {
                        out[o..o + 3].copy_from_slice(&c);
                        break;
                    }
                }
            }
        }
    }
    (
        Image {
            width: size,
            height: size,
            rgba: out,
        },
        Image {
            width: size,
            height: size,
            rgba: nrm,
        },
    )
}

/// [`leaf_material`] with the card's normal map.
pub fn leaf_material_with_normal(card: Arc<Image>, normal: Arc<Image>, tint: [f32; 3]) -> Material {
    let mut m = leaf_material(card, tint);
    m.maps[0] = Some(normal);
    m
}

/// Convenience: an `Arc`ed leaf material for cards.
pub fn leaf_material(card: Arc<Image>, tint: [f32; 3]) -> Material {
    Material {
        texture: Some(card),
        base: [tint[0], tint[1], tint[2], 1.0],
        cutoff: 0.45,
        double_sided: true,
        foliage: true,
        metallic: 0.0,
        roughness: 0.72,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mats() -> TreeMaterials {
        TreeMaterials {
            bark: Material::default(),
            bark_tile_m: 1.0,
            leaves: leaf_material(Arc::new(leaf_card(None, 64, 8, 1, [60, 110, 40])), [1.0; 3]),
            card_rects: Vec::new(),
        }
    }

    #[test]
    fn trees_are_deterministic_normalised_and_lods_shrink() {
        let spec = TreeSpec {
            kind: TreeKind::Oak,
            seed: 7,
            height: 11.0,
        };
        let a = build_tree(&spec, 0, &mats());
        let b = build_tree(&spec, 0, &mats());
        let far = build_tree(&spec, 1, &mats());
        assert_eq!(a.parts[0].vertices.len(), b.parts[0].vertices.len());
        assert_eq!(a.parts[1].vertices[17].position, b.parts[1].vertices[17].position);
        let tris = |m: &Mesh| m.parts.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        assert!(tris(&far) * 2 < tris(&a), "LOD1 {} vs LOD0 {}", tris(&far), tris(&a));
        for p in &a.parts {
            for v in &p.vertices {
                assert!(v.position.iter().all(|c| (-1e-4..=1.0001).contains(c)));
            }
        }
        let h = a.bounds[1][1] - a.bounds[0][1];
        assert!((8.0..14.0).contains(&h), "height {h}");
        assert!(a.parts[1].material.foliage && a.parts[1].material.double_sided);
    }

    #[test]
    fn conifer_is_conical_deterministic_and_lods_shrink() {
        let spec = TreeSpec { kind: TreeKind::Conifer, seed: 3, height: 14.0 };
        let m = mats();
        let lods: Vec<Mesh> = (0..CONIFER_LODS).map(|l| build_tree(&spec, l, &m)).collect();
        let again = build_tree(&spec, 0, &m);
        assert_eq!(lods[0].parts[1].vertices.len(), again.parts[1].vertices.len());
        assert_eq!(lods[0].parts[1].vertices[40].position, again.parts[1].vertices[40].position);
        let tris = |m: &Mesh| m.parts.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        assert!(tris(&lods[1]) < tris(&lods[0]) && tris(&lods[2]) * 2 < tris(&lods[1]), "{} {} {}", tris(&lods[0]), tris(&lods[1]), tris(&lods[2]));
        let [lo, hi] = lods[0].bounds;
        let height = hi[1] - lo[1];
        let width = (hi[0] - lo[0]).max(hi[2] - lo[2]);
        assert!((13.0..16.0).contains(&height), "height {height}");
        assert!(width < height * 0.7, "narrow cone: {width} vs {height}");
        // Cone: card spread near the top is much smaller than near the bottom.
        let ext = lods[0].bounds;
        let spread = |y0: f32, y1: f32| {
            lods[0].parts[1]
                .vertices
                .iter()
                .map(|v| Vec3::from(v.position) * (Vec3::from(ext[1]) - Vec3::from(ext[0])) + Vec3::from(ext[0]))
                .filter(|p| p.y > y0 && p.y < y1)
                .map(|p| Vec2::new(p.x, p.z).length())
                .fold(0.0f32, f32::max)
        };
        assert!(spread(10.5, 13.0) < spread(3.0, 6.0) * 0.6);
    }

    #[test]
    fn needle_card_has_stem_and_needles() {
        let c = needle_card(128, 48, 2, [40, 70, 35]);
        let covered = c.rgba.chunks(4).filter(|p| p[3] > 0).count() as f32 / (128.0 * 48.0);
        assert!((0.1..0.9).contains(&covered), "{covered}");
    }

    #[test]
    fn leaf_card_has_cutout_alpha_and_coverage() {
        let card = leaf_card(None, 128, 16, 3, [70, 120, 40]);
        let alphas: Vec<u8> = card.rgba.chunks(4).map(|p| p[3]).collect();
        let covered = alphas.iter().filter(|a| **a > 128).count() as f32 / alphas.len() as f32;
        assert!((0.15..0.9).contains(&covered), "coverage {covered}");
        assert!(alphas.iter().any(|a| *a == 0));
    }
}
