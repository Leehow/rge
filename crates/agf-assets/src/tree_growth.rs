//! Growth-rule trees (P-8): species presets as data, attractor-driven skeletons, pipe-model
//! radii, scanned-atlas foliage clusters and a LOD chain ending in a crown-mesh proxy.
//!
//! Two growth modes share everything after the skeleton:
//! - `colonize` — space colonisation (Runions et al. 2007): attraction points fill a crown
//!   envelope given by data (shape preset or an explicit radius profile, plus seeded lobes);
//!   nodes grow toward the attractors in their influence radius, blended with the previous
//!   direction (apical dominance), gravitropism (+Y up / −Y droop) and phototropism toward the
//!   open side (local +X; placement turns +X to the open side). Attractors within the kill
//!   distance of a node are consumed.
//! - `whorled` — an excurrent L-system for conifers: a single leader with whorls of laterals
//!   whose length follows the envelope, drooping by gravitropism and turning up at the tip, with
//!   paired secondary shoots.
//!
//! Radii follow the pipe model `r_parent^n = Σ r_child^n` from a tip radius (optionally scaled so
//! the trunk matches `trunk_radius_m`; uniform scaling keeps the relation). Every output is a
//! pure function of `(params, seed)`.
//!
//! Vertex data conventions (all meshes are normalised engine meshes, see `tree_gen`):
//! - `uv1.x`: canopy self-occlusion (foliage) or 1 (bark).
//! - `uv1.y`: packed integer `trunk<<18 | branch<<12 | leaf<<6 | hue` (6 bits each). `trunk`,
//!   `branch` and `leaf` are the wind hierarchy weights in 0..=63 for the later wind batch;
//!   `hue` (1..=63, 0 = none) is the per-cluster colour jitter read by the foliage shader.
use crate::tree_gen::{Rng, normalise_parts};
use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
use anyhow::{Context, Result, bail, ensure};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{f32::consts::TAU, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrowthMode {
    Colonize,
    Whorled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrownShape {
    Ellipsoid,
    Dome,
    Cone,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardLayout {
    /// Leaf-cluster cards on terminal twigs (broadleaves).
    Cluster,
    /// Needle sprig cards laid along thin shoots (conifers).
    Sprig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaletteEntry {
    /// Linear multiplier on the scanned atlas colour.
    pub color: [f32; 3],
    #[serde(default = "one")]
    pub weight: f32,
}
fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FoliageParams {
    pub layout: CardLayout,
    /// PBR library role of the scanned atlas (`leaf:summer`, `leaf:autumn`, `leaf:needles`).
    pub atlas: String,
    /// Atlas grid (cols, rows) for leaf atlases; ignored for sprig rects.
    pub atlas_grid: [u32; 2],
    /// Sprig sub-rects `[u0, v0, u1, v1]` (base at `u0`); empty = whole texture.
    pub atlas_rects: Vec<[f32; 4]>,
    /// Leaves stamped per composited cluster card.
    pub leaves_per_card: u32,
    /// Card edge length at LOD0 (m).
    pub cluster_m: f32,
    /// Card height / width.
    pub elongation: f32,
    pub clusters_per_tip: u32,
    /// Probability that an interior twig node (radius below `twig_radius_m`) also carries a card.
    pub twig_fill: f32,
    pub twig_radius_m: f32,
    /// Card orientation noise (0 = aligned to the twig and the crown normal).
    pub orient_noise: f32,
    /// 0 = cards point along the twig, 1 = cards hang straight down (weeping).
    pub hang: f32,
    /// 0 = card face normal, 1 = crown-ellipsoid normal (soft canopy shading).
    pub normal_bend: f32,
    pub palette: Vec<PaletteEntry>,
    /// Chance a cluster keeps its limb's palette entry (patchy colour by branch).
    pub palette_coherence: f32,
    /// Per-cluster brightness/warmth jitter amplitude in 0..=1 (shader `hue` code).
    pub hue_jitter: f32,
    /// LOD1 keeps 1 / ratio of the cards, scaled by sqrt(ratio) (same leaf area, capped at 3.2x).
    pub lod1_ratio: f32,
}
impl Default for FoliageParams {
    fn default() -> Self {
        Self {
            layout: CardLayout::Cluster,
            atlas: "leaf:summer".into(),
            atlas_grid: [3, 2],
            atlas_rects: Vec::new(),
            leaves_per_card: 14,
            cluster_m: 0.5,
            elongation: 1.0,
            clusters_per_tip: 2,
            twig_fill: 0.25,
            twig_radius_m: 0.02,
            orient_noise: 0.35,
            hang: 0.0,
            normal_bend: 0.7,
            palette: vec![PaletteEntry { color: [0.55, 0.64, 0.42], weight: 1.0 }],
            palette_coherence: 0.7,
            hue_jitter: 0.5,
            lod1_ratio: 6.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BarkParams {
    /// PBR library role of the scanned bark.
    pub role: String,
    /// Linear multiplier on the bark albedo (birch is pale).
    pub tint: [f32; 3],
    /// Multiplier on the set's world size (bigger = coarser bark).
    pub tile_scale: f32,
}
impl Default for BarkParams {
    fn default() -> Self {
        Self { role: "mat:rough_bark".into(), tint: [1.0; 3], tile_scale: 1.0 }
    }
}

/// One species preset. All lengths in metres; fractions are of `height_m`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TreeParams {
    pub growth: GrowthMode,
    pub height_m: f32,
    /// Crown base (clear bole) as a fraction of the height.
    pub crown_base: f32,
    /// Crown half-width as a fraction of the height.
    pub crown_radius: f32,
    pub crown_shape: CrownShape,
    /// Explicit envelope `[t, r]` pairs (t: 0 at the crown base .. 1 at the top, r: fraction of
    /// `crown_radius`); overrides `crown_shape` when non-empty.
    pub crown_profile: Vec<[f32; 2]>,
    /// Lobe amplitude of the envelope (0 = smooth).
    pub crown_irregularity: f32,
    pub attractors: u32,
    /// Influence radius as a fraction of the height.
    pub influence: f32,
    /// Kill distance as a fraction of the height.
    pub kill: f32,
    pub segment_m: f32,
    pub iterations: u32,
    /// 0..1: direction persistence and suppression of lateral buds.
    pub apical_dominance: f32,
    /// + grows up, − droops.
    pub gravitropism: f32,
    /// Lean toward the open side (local +X).
    pub phototropism: f32,
    pub trunk_wander: f32,
    pub pipe_exponent: f32,
    pub tip_radius_m: f32,
    /// When > 0, radii are scaled so the trunk base has this radius.
    pub trunk_radius_m: f32,
    pub root_flare: f32,
    pub roots: u32,
    /// Hanging shoots added at the tips (fraction of height; willow).
    pub pendulous: f32,
    pub whorl_branches: [u32; 2],
    pub whorl_spacing: f32,
    pub branch_angle_deg: f32,
    pub foliage: FoliageParams,
    pub bark: BarkParams,
}
impl Default for TreeParams {
    fn default() -> Self {
        Self {
            growth: GrowthMode::Colonize,
            height_m: 9.0,
            crown_base: 0.35,
            crown_radius: 0.4,
            crown_shape: CrownShape::Dome,
            crown_profile: Vec::new(),
            crown_irregularity: 0.25,
            attractors: 1800,
            influence: 0.16,
            kill: 0.035,
            segment_m: 0.3,
            iterations: 80,
            apical_dominance: 0.5,
            gravitropism: 0.08,
            phototropism: 0.15,
            trunk_wander: 0.05,
            pipe_exponent: 2.4,
            tip_radius_m: 0.008,
            trunk_radius_m: 0.0,
            root_flare: 0.5,
            roots: 5,
            pendulous: 0.0,
            whorl_branches: [5, 7],
            whorl_spacing: 0.055,
            branch_angle_deg: -10.0,
            foliage: FoliageParams::default(),
            bark: BarkParams::default(),
        }
    }
}

/// Names of the built-in presets.
pub const PRESETS: [&str; 5] = ["oak", "birch", "pine", "willow", "autumn_broadleaf"];

impl TreeParams {
    /// A built-in species preset.
    pub fn preset(name: &str) -> Option<TreeParams> {
        let d = TreeParams::default();
        let p = match name {
            "oak" => TreeParams {
                height_m: 9.0,
                crown_base: 0.26,
                crown_radius: 0.5,
                crown_shape: CrownShape::Dome,
                crown_irregularity: 0.45,
                attractors: 4200,
                kill: 0.026,
                influence: 0.13,
                segment_m: 0.26,
                apical_dominance: 0.25,
                gravitropism: 0.02,
                trunk_radius_m: 0.3,
                root_flare: 0.7,
                foliage: FoliageParams {
                    atlas: "leaf:summer".into(),
                    atlas_grid: [3, 2],
                    cluster_m: 0.5,
                    clusters_per_tip: 3,
                    twig_fill: 0.45,
                    twig_radius_m: 0.03,
                    palette: vec![
                        PaletteEntry { color: [0.50, 0.60, 0.40], weight: 3.0 },
                        PaletteEntry { color: [0.46, 0.55, 0.34], weight: 2.0 },
                        PaletteEntry { color: [0.58, 0.64, 0.40], weight: 1.0 },
                    ],
                    ..Default::default()
                },
                ..d
            },
            "birch" => TreeParams {
                height_m: 11.0,
                crown_base: 0.4,
                crown_radius: 0.23,
                crown_shape: CrownShape::Column,
                crown_irregularity: 0.3,
                attractors: 3200,
                influence: 0.12,
                kill: 0.022,
                segment_m: 0.24,
                apical_dominance: 0.75,
                gravitropism: -0.04,
                trunk_radius_m: 0.15,
                root_flare: 0.3,
                foliage: FoliageParams {
                    atlas: "leaf:summer".into(),
                    atlas_grid: [3, 2],
                    cluster_m: 0.38,
                    hang: 0.35,
                    clusters_per_tip: 3,
                    twig_fill: 0.5,
                    twig_radius_m: 0.025,
                    palette: vec![
                        PaletteEntry { color: [0.58, 0.68, 0.44], weight: 2.0 },
                        PaletteEntry { color: [0.64, 0.70, 0.42], weight: 1.0 },
                    ],
                    ..Default::default()
                },
                bark: BarkParams { tint: [1.9, 1.85, 1.75], tile_scale: 0.6, ..Default::default() },
                ..d
            },
            "pine" => TreeParams {
                growth: GrowthMode::Whorled,
                height_m: 14.0,
                crown_base: 0.18,
                crown_radius: 0.24,
                crown_shape: CrownShape::Cone,
                crown_irregularity: 0.15,
                segment_m: 0.35,
                apical_dominance: 0.95,
                gravitropism: -0.35,
                trunk_radius_m: 0.26,
                root_flare: 0.4,
                whorl_branches: [5, 8],
                whorl_spacing: 0.05,
                branch_angle_deg: -8.0,
                foliage: FoliageParams {
                    layout: CardLayout::Sprig,
                    atlas: "leaf:needles".into(),
                    atlas_rects: vec![[0.05, 0.05, 0.72, 0.27], [0.06, 0.30, 0.90, 0.60], [0.03, 0.64, 0.94, 0.95]],
                    cluster_m: 0.75,
                    elongation: 0.6,
                    clusters_per_tip: 2,
                    twig_radius_m: 0.045,
                    normal_bend: 0.6,
                    palette: vec![
                        PaletteEntry { color: [0.44, 0.56, 0.40], weight: 2.0 },
                        PaletteEntry { color: [0.38, 0.50, 0.36], weight: 1.0 },
                    ],
                    hue_jitter: 0.3,
                    lod1_ratio: 6.0,
                    ..Default::default()
                },
                ..d
            },
            "willow" => TreeParams {
                height_m: 9.5,
                crown_base: 0.32,
                crown_radius: 0.48,
                crown_shape: CrownShape::Ellipsoid,
                attractors: 2400,
                apical_dominance: 0.3,
                gravitropism: -0.05,
                trunk_radius_m: 0.32,
                tip_radius_m: 0.004,
                pendulous: 0.32,
                foliage: FoliageParams {
                    atlas: "leaf:summer".into(),
                    cluster_m: 0.42,
                    elongation: 2.2,
                    hang: 0.9,
                    twig_fill: 0.95,
                    twig_radius_m: 0.012,
                    clusters_per_tip: 1,
                    // Long hanging strands: grow less per LOD1 card or they overshoot the crown.
                    lod1_ratio: 3.0,
                    palette: vec![
                        PaletteEntry { color: [0.60, 0.68, 0.40], weight: 2.0 },
                        PaletteEntry { color: [0.66, 0.70, 0.42], weight: 1.0 },
                    ],
                    ..Default::default()
                },
                ..d
            },
            "autumn_broadleaf" => TreeParams {
                height_m: 8.5,
                crown_base: 0.3,
                crown_radius: 0.4,
                crown_shape: CrownShape::Ellipsoid,
                crown_irregularity: 0.4,
                attractors: 3800,
                kill: 0.026,
                influence: 0.13,
                segment_m: 0.25,
                apical_dominance: 0.4,
                trunk_radius_m: 0.25,
                foliage: FoliageParams {
                    atlas: "leaf:autumn".into(),
                    atlas_grid: [3, 3],
                    cluster_m: 0.46,
                    clusters_per_tip: 3,
                    twig_fill: 0.45,
                    twig_radius_m: 0.03,
                    // One maple atlas, three hues by data: crimson, burnt orange, amber.
                    palette: vec![
                        PaletteEntry { color: [0.95, 0.36, 0.22], weight: 2.0 },
                        PaletteEntry { color: [1.0, 0.55, 0.28], weight: 3.0 },
                        PaletteEntry { color: [0.98, 0.78, 0.40], weight: 1.5 },
                    ],
                    palette_coherence: 0.8,
                    ..Default::default()
                },
                ..d
            },
            _ => return None,
        };
        Some(p)
    }

    /// Resolve a species entry: `{"preset": name, ...overrides}` (overrides deep-merged onto the
    /// preset; unknown fields are rejected).
    pub fn from_value(v: &Value) -> Result<TreeParams> {
        let obj = v.as_object().context("tree species must be an object")?;
        let mut base = match obj.get("preset") {
            Some(Value::String(name)) => serde_json::to_value(
                TreeParams::preset(name).with_context(|| format!("unknown tree preset `{name}` (known: {})", PRESETS.join(", ")))?,
            )?,
            Some(_) => bail!("`preset` must be a string"),
            None => serde_json::to_value(TreeParams::default())?,
        };
        let mut over = v.clone();
        over.as_object_mut().unwrap().remove("preset");
        merge(&mut base, &over);
        let p: TreeParams = serde_json::from_value(base).context("tree species parameters")?;
        p.validate()?;
        Ok(p)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.height_m > 0.5 && self.height_m < 80.0, "height_m out of range");
        ensure!((0.0..0.95).contains(&self.crown_base), "crown_base must be in [0, 0.95)");
        ensure!(self.crown_radius > 0.01, "crown_radius must be positive");
        ensure!(self.segment_m > 0.02, "segment_m too small");
        ensure!(self.pipe_exponent >= 1.0 && self.pipe_exponent <= 4.0, "pipe_exponent must be in [1, 4]");
        ensure!(self.tip_radius_m > 0.0, "tip_radius_m must be positive");
        ensure!(self.foliage.cluster_m > 0.02, "foliage.cluster_m too small");
        ensure!(!self.foliage.palette.is_empty(), "foliage.palette must not be empty");
        ensure!(self.foliage.lod1_ratio >= 1.0, "foliage.lod1_ratio must be >= 1");
        ensure!(self.whorl_branches[0] >= 1 && self.whorl_branches[0] <= self.whorl_branches[1], "whorl_branches range");
        Ok(())
    }

    /// Envelope radius fraction (of `crown_radius`) at crown height `t` in 0..1.
    pub fn envelope(&self, t: f32) -> f32 {
        if !(0.0..=1.0).contains(&t) {
            return 0.0;
        }
        if !self.crown_profile.is_empty() {
            let p = &self.crown_profile;
            if t <= p[0][0] {
                return p[0][1];
            }
            for w in p.windows(2) {
                if t <= w[1][0] {
                    let f = (t - w[0][0]) / (w[1][0] - w[0][0]).max(1e-6);
                    return w[0][1] + (w[1][1] - w[0][1]) * f;
                }
            }
            return p[p.len() - 1][1];
        }
        match self.crown_shape {
            CrownShape::Ellipsoid => (1.0 - (2.0 * t - 1.0).powi(2)).max(0.0).sqrt(),
            CrownShape::Dome => {
                let c = 0.38;
                let s = if t < c { c + 0.08 } else { 1.0 - c };
                (1.0 - ((t - c) / s).powi(2)).max(0.0).sqrt()
            }
            CrownShape::Cone => (1.0 - t).powf(1.05) * (t / 0.06).min(1.0),
            CrownShape::Column => (std::f32::consts::PI * t).sin().max(0.0).sqrt() * (1.0 - 0.25 * t),
        }
    }
}

fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge(slot, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, o) => *b = o.clone(),
    }
}

// ---------------------------------------------------------------------------------------------
// Skeleton
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Node {
    pub pos: Vec3,
    pub parent: Option<u32>,
    pub radius: f32,
    /// Branch order: 0 trunk/leader, 1 limbs, ...
    pub order: u8,
    /// Index of the order-1 ancestor (limb) or self for the trunk.
    pub limb: u32,
}

#[derive(Clone, Debug)]
pub struct Skeleton {
    pub nodes: Vec<Node>,
    pub children: Vec<Vec<u32>>,
    /// Crown ellipsoid (centre, radii) used for canopy normals and occlusion.
    pub crown_center: Vec3,
    pub crown_radii: Vec3,
    /// Pipe-model exponent actually used (solved from `trunk_radius_m` when given).
    pub pipe_exponent: f32,
}

fn rand_unit(rng: &mut Rng) -> Vec3 {
    loop {
        let v = Vec3::new(rng.range(-1., 1.), rng.range(-1., 1.), rng.range(-1., 1.));
        let l = v.length_squared();
        if l > 1e-4 && l <= 1.0 {
            return v / l.sqrt();
        }
    }
}

/// Seeded lobe factor of the envelope at azimuth `a`, crown height `t`.
fn lobes(phase: &[f32; 4], a: f32, t: f32) -> f32 {
    0.5 * (3.0 * a + phase[0]).sin() * (2.3 * t * std::f32::consts::PI + phase[1]).sin()
        + 0.5 * (5.0 * a + phase[2]).sin() * (3.7 * t + phase[3]).cos()
}

struct Grow {
    pos: Vec<Vec3>,
    parent: Vec<Option<u32>>,
    dir: Vec<Vec3>,
    kids: Vec<u8>,
}
impl Grow {
    fn push(&mut self, p: Vec3, parent: Option<u32>, dir: Vec3) -> u32 {
        self.pos.push(p);
        self.parent.push(parent);
        self.dir.push(dir);
        self.kids.push(0);
        if let Some(q) = parent {
            self.kids[q as usize] = self.kids[q as usize].saturating_add(1);
        }
        self.pos.len() as u32 - 1
    }
}

const MAX_NODES: usize = 9000;

fn colonize(p: &TreeParams, rng: &mut Rng) -> Grow {
    let h = p.height_m;
    let y0 = p.crown_base * h;
    let rad = p.crown_radius * h;
    let phase = [rng.range(0., TAU), rng.range(0., TAU), rng.range(0., TAU), rng.range(0., TAU)];
    // Crown shifts toward the open side with phototropism.
    let shift = Vec3::X * p.phototropism * rad * 0.35;
    // Attractors.
    let mut attr: Vec<Vec3> = Vec::with_capacity(p.attractors as usize);
    let mut guard = 0;
    while attr.len() < p.attractors as usize && guard < p.attractors as usize * 40 {
        guard += 1;
        let y = rng.range(y0, h);
        let t = (y - y0) / (h - y0).max(1e-3);
        let a = rng.range(0., TAU);
        let r = rng.range(0., 1.).sqrt() * rad;
        let env = rad * p.envelope(t) * (1.0 + p.crown_irregularity * lobes(&phase, a, t));
        if r <= env {
            attr.push(Vec3::new(a.cos() * r, y, a.sin() * r) + shift * t);
        }
    }
    let mut g = Grow { pos: Vec::new(), parent: Vec::new(), dir: Vec::new(), kids: Vec::new() };
    // Trunk up to the crown base (plus one segment into the crown).
    let lean = Vec3::new(rng.range(-0.04, 0.04) + p.phototropism * 0.04, 1.0, rng.range(-0.04, 0.04)).normalize();
    let mut cur = g.push(Vec3::ZERO, None, Vec3::Y);
    let mut dir = lean;
    while g.pos[cur as usize].y < y0 + p.segment_m {
        dir = (dir + rand_unit(rng) * p.trunk_wander + lean * 0.3).normalize();
        let np = g.pos[cur as usize] + dir * p.segment_m;
        cur = g.push(np, Some(cur), dir);
    }
    let di = p.influence * h;
    let dk = p.kill * h;
    let cell = di.max(0.05);
    let key = |v: Vec3| ((v.x / cell).floor() as i32, (v.y / cell).floor() as i32, (v.z / cell).floor() as i32);
    // Closest node per attractor (incremental: only new nodes are tested each iteration).
    let mut closest: Vec<(u32, f32)> = vec![(u32::MAX, f32::INFINITY); attr.len()];
    let mut alive: Vec<bool> = vec![true; attr.len()];
    let mut fresh: Vec<u32> = (0..g.pos.len() as u32).collect();
    let trop = Vec3::new(p.phototropism, p.gravitropism, 0.0) * 0.35;
    for _ in 0..p.iterations {
        if fresh.is_empty() || g.pos.len() >= MAX_NODES {
            break;
        }
        let mut grid: std::collections::HashMap<(i32, i32, i32), Vec<u32>> = std::collections::HashMap::new();
        for &n in &fresh {
            grid.entry(key(g.pos[n as usize])).or_default().push(n);
        }
        for (ai, a) in attr.iter().enumerate() {
            if !alive[ai] {
                continue;
            }
            let (kx, ky, kz) = key(*a);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                            for &n in list {
                                let d = g.pos[n as usize].distance(*a);
                                if d < closest[ai].1 {
                                    closest[ai] = (n, d);
                                }
                            }
                        }
                    }
                }
            }
            if closest[ai].1 < dk {
                alive[ai] = false;
            }
        }
        // Accumulate pulls.
        let mut pull: std::collections::BTreeMap<u32, Vec3> = std::collections::BTreeMap::new();
        for (ai, a) in attr.iter().enumerate() {
            if alive[ai] && closest[ai].1 < di {
                let n = closest[ai].0;
                *pull.entry(n).or_insert(Vec3::ZERO) += (*a - g.pos[n as usize]).normalize_or_zero();
            }
        }
        fresh.clear();
        for (n, s) in pull {
            let ni = n as usize;
            let kids = g.kids[ni];
            if kids >= 3 {
                continue;
            }
            // Apical dominance: nodes that already have a child sprout laterals less often.
            if kids >= 1 && rng.range(0., 1.) < p.apical_dominance * 0.8 {
                continue;
            }
            let d = (s.normalize_or(g.dir[ni]) + g.dir[ni] * p.apical_dominance * 0.8 + trop + rand_unit(rng) * 0.08)
                .normalize_or(Vec3::Y);
            let np = g.pos[ni] + d * p.segment_m;
            // Skip a sprout that would duplicate an existing child.
            let dup = (0..g.pos.len()).rev().take(64).any(|c| g.parent[c] == Some(n) && g.pos[c].distance(np) < p.segment_m * 0.4);
            if dup {
                continue;
            }
            let id = g.push(np, Some(n), d);
            fresh.push(id);
            if g.pos.len() >= MAX_NODES {
                break;
            }
        }
    }
    if p.pendulous > 0.0 {
        pendulous_shoots(p, &mut g, rng);
    }
    g
}

/// Willow-like hanging shoots: from each tip (above the crown base) a chain curving downward.
fn pendulous_shoots(p: &TreeParams, g: &mut Grow, rng: &mut Rng) {
    let h = p.height_m;
    let tips: Vec<u32> = (0..g.pos.len() as u32).filter(|&i| g.kids[i as usize] == 0 && g.pos[i as usize].y > p.crown_base * h).collect();
    for t in tips {
        if g.pos.len() >= MAX_NODES {
            break;
        }
        let len = p.pendulous * h * rng.range(0.55, 1.0);
        let steps = ((len / p.segment_m).ceil() as usize).clamp(2, 10);
        let seg = len / steps as f32;
        let mut cur = t;
        let mut d = g.dir[t as usize];
        for _ in 0..steps {
            d = (d + Vec3::NEG_Y * 0.9 + rand_unit(rng) * 0.1).normalize();
            let np = g.pos[cur as usize] + d * seg;
            if np.y < 0.4 {
                break;
            }
            cur = g.push(np, Some(cur), d);
        }
    }
}

fn whorled(p: &TreeParams, rng: &mut Rng) -> Grow {
    let h = p.height_m;
    let mut g = Grow { pos: Vec::new(), parent: Vec::new(), dir: Vec::new(), kids: Vec::new() };
    let lean = Vec3::new(rng.range(-0.02, 0.02) + p.phototropism * 0.02, 1.0, rng.range(-0.02, 0.02)).normalize();
    let steps = (h / p.segment_m).ceil() as usize;
    let mut leader = vec![g.push(Vec3::ZERO, None, Vec3::Y)];
    for i in 1..=steps {
        let np = lean * (h * i as f32 / steps as f32) + rand_unit(rng) * p.trunk_wander * 0.05 * (1.0 - p.apical_dominance);
        let id = g.push(np, Some(*leader.last().unwrap()), lean);
        leader.push(id);
    }
    let first = p.crown_base * h;
    let rad = p.crown_radius * h;
    let mut y = first;
    let up_angle = p.branch_angle_deg.to_radians();
    while y < h * 0.96 {
        let t = (y - first) / (h - first);
        let n = rng.range(p.whorl_branches[0] as f32, p.whorl_branches[1] as f32 + 0.99) as usize;
        let phase = rng.range(0., TAU);
        let k = ((y / h) * steps as f32).round() as usize;
        let base = leader[k.min(leader.len() - 1)];
        for b in 0..n {
            let az = phase + b as f32 / n as f32 * TAU + rng.range(-0.35, 0.35);
            let out = Vec3::new(az.cos(), 0.0, az.sin());
            let len = (rad * p.envelope(t) * rng.range(0.8, 1.1)).max(0.25);
            let segs = ((len / p.segment_m).ceil() as usize).clamp(2, 12);
            let seg = len / segs as f32;
            let mut d = (out * up_angle.cos() + Vec3::Y * up_angle.sin()).normalize();
            let mut cur = base;
            for s in 0..segs {
                let f = s as f32 / segs as f32;
                // Gravitropism droops the mid-branch; the tip turns up (negative geotropism of the shoot).
                let bend = Vec3::Y * (p.gravitropism * (1.0 - t) * (1.0 - f) * 0.5 + 0.12 * f * f);
                d = (d + bend + rand_unit(rng) * 0.05).normalize();
                let np = g.pos[cur as usize] + d * seg;
                cur = g.push(np, Some(cur), d);
                // Paired secondary shoots every other segment.
                if s % 2 == 1 && s + 1 < segs {
                    let side = d.cross(Vec3::Y).normalize_or(Vec3::X);
                    for sgn in [-1.0f32, 1.0] {
                        let sl = (len - seg * s as f32) * rng.range(0.28, 0.42);
                        let sd = (d * 0.6 + side * sgn * 0.8 + Vec3::NEG_Y * 0.1).normalize();
                        let sub = ((sl / p.segment_m).ceil() as usize).clamp(1, 4);
                        let mut c2 = cur;
                        for _ in 0..sub {
                            let np2 = g.pos[c2 as usize] + sd * (sl / sub as f32);
                            c2 = g.push(np2, Some(c2), sd);
                        }
                    }
                }
            }
        }
        y += p.whorl_spacing * h * rng.range(0.85, 1.15) * (1.0 - 0.35 * t);
    }
    g
}

/// Grow the skeleton for `(params, seed)`.
pub fn skeleton(p: &TreeParams, seed: u64) -> Skeleton {
    let mut rng = Rng::new(seed);
    let g = match p.growth {
        GrowthMode::Colonize => colonize(p, &mut rng),
        GrowthMode::Whorled => whorled(p, &mut rng),
    };
    let n = g.pos.len();
    let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (i, par) in g.parent.iter().enumerate() {
        if let Some(q) = par {
            children[*q as usize].push(i as u32);
        }
    }
    // Tip counts (children always follow parents, so a reverse sweep is topological).
    let mut tips = vec![0u32; n];
    for i in (0..n).rev() {
        tips[i] = if children[i].is_empty() { 1 } else { children[i].iter().map(|c| tips[*c as usize]).sum() };
    }
    // Pipe-model radii. With a target trunk radius the exponent is solved so that
    // `tip * tips^(1/e) = trunk` (clamped to a plausible 1.6..3; a residual uniform scale keeps
    // the relation exact), so twigs keep their real tip radius.
    let e = if p.trunk_radius_m > 0.0 && tips[0] > 1 {
        ((tips[0] as f32).ln() / (p.trunk_radius_m / p.tip_radius_m).max(1.01).ln()).clamp(1.6, 3.0)
    } else {
        p.pipe_exponent
    };
    let mut radius = vec![0f32; n];
    for i in (0..n).rev() {
        radius[i] = if children[i].is_empty() {
            p.tip_radius_m
        } else {
            children[i].iter().map(|c| radius[*c as usize].powf(e)).sum::<f32>().powf(1.0 / e)
        };
    }
    if p.trunk_radius_m > 0.0 && radius[0] > 0.0 {
        let s = p.trunk_radius_m / radius[0];
        radius.iter_mut().for_each(|r| *r *= s);
    }
    // Orders: the child with the most tips continues the parent's axis.
    let mut order = vec![0u8; n];
    let mut limb = vec![0u32; n];
    for i in 0..n {
        let Some(par) = g.parent[i] else { continue };
        let pi = par as usize;
        let main = children[pi].iter().copied().max_by_key(|c| (tips[*c as usize], u32::MAX - *c)).unwrap();
        order[i] = if main == i as u32 { order[pi] } else { order[pi].saturating_add(1) };
        limb[i] = if order[i] == 0 { 0 } else if order[i] == 1 && order[pi] == 0 { i as u32 } else { limb[pi] };
    }
    // Two passes of chain smoothing (junctions, root and tips stay put).
    let mut pos = g.pos.clone();
    for _ in 0..2 {
        let prev = pos.clone();
        for i in 1..n {
            if children[i].len() == 1
                && let Some(par) = g.parent[i]
            {
                let c = children[i][0] as usize;
                pos[i] = prev[i] * 0.5 + (prev[par as usize] + prev[c]) * 0.25;
            }
        }
    }
    // Crown ellipsoid from the thin-branch nodes.
    let thin: Vec<Vec3> = (0..n).filter(|&i| order[i] >= 1 && radius[i] < p.foliage.twig_radius_m * 2.0).map(|i| pos[i]).collect();
    let pts = if thin.is_empty() { pos.clone() } else { thin };
    let (lo, hi) = pts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), v| (a.min(*v), b.max(*v)));
    let crown_center = (lo + hi) * 0.5;
    let crown_radii = ((hi - lo) * 0.5).max(Vec3::splat(0.3));
    let nodes = (0..n)
        .map(|i| Node { pos: pos[i], parent: g.parent[i], radius: radius[i], order: order[i], limb: limb[i] })
        .collect();
    Skeleton { nodes, children, crown_center, crown_radii, pipe_exponent: e }
}

// ---------------------------------------------------------------------------------------------
// Meshes
// ---------------------------------------------------------------------------------------------

/// Pack the wind hierarchy weights (0..1) and the hue code (0..=63) into `uv1.y`.
pub fn pack_uv1y(trunk: f32, branch: f32, leaf: f32, hue: u32) -> f32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 63.0).round() as u32;
    ((q(trunk) << 18) | (q(branch) << 12) | (q(leaf) << 6) | hue.min(63)) as f32
}

/// Inverse of [`pack_uv1y`]: `(trunk, branch, leaf, hue)`.
pub fn unpack_uv1y(v: f32) -> (f32, f32, f32, u32) {
    let b = v.max(0.0) as u32;
    let f = |s: u32| ((b >> s) & 63) as f32 / 63.0;
    (f(18), f(12), f(6), b & 63)
}

/// Materials a growth tree is dressed with.
#[derive(Clone)]
pub struct GrowthMaterials {
    pub bark: Material,
    pub bark_tile_m: f32,
    /// Leaf / sprig card texture and its normal map.
    pub card: Arc<Image>,
    pub card_normal: Option<Arc<Image>>,
}

/// Per-LOD geometry knobs.
#[derive(Clone, Copy, Debug)]
pub struct LodSpec {
    /// Branch tubes whose base radius is below this are dropped.
    pub min_tube_radius: f32,
    /// Target edge length around a tube (sides = circumference / edge).
    pub tube_edge_m: f32,
    pub max_sides: u32,
    /// Keep every n-th chain point (ends always kept).
    pub point_stride: usize,
}
pub const LOD_SPECS: [LodSpec; 3] = [
    LodSpec { min_tube_radius: 0.007, tube_edge_m: 0.05, max_sides: 12, point_stride: 1 },
    LodSpec { min_tube_radius: 0.022, tube_edge_m: 0.12, max_sides: 7, point_stride: 2 },
    LodSpec { min_tube_radius: 0.06, tube_edge_m: 0.3, max_sides: 5, point_stride: 3 },
];
/// Number of mesh LODs (0 full, 1 reduced cards, 2 crown proxy); the impostor follows.
pub const MESH_LODS: usize = 3;

/// Counts recorded while building (tests and the cost table).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TreeStats {
    pub nodes: usize,
    pub tips: usize,
    pub cards: usize,
    pub bark_triangles: usize,
    pub leaf_triangles: usize,
}

struct Buf {
    v: Vec<Vertex>,
    i: Vec<u32>,
}
impl Buf {
    fn new() -> Self {
        Self { v: Vec::new(), i: Vec::new() }
    }
    fn vert(&mut self, p: Vec3, n: Vec3, uv: Vec2, t: Vec3, uv1: [f32; 2]) -> u32 {
        self.v.push(Vertex {
            position: p.to_array(),
            normal: n.to_array(),
            uv: uv.to_array(),
            tangent: t.extend(1.0).to_array(),
            uv1,
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        });
        self.v.len() as u32 - 1
    }
}

/// Chains for tube sweeping: each starts at a junction (parent position) and follows the
/// continuation child to a tip.
fn chains(sk: &Skeleton) -> Vec<Vec<u32>> {
    let n = sk.nodes.len();
    let mut out = Vec::new();
    let mut starts: Vec<u32> = vec![0];
    let main_child = |i: usize| -> Option<u32> {
        sk.children[i].iter().copied().find(|c| sk.nodes[*c as usize].order == sk.nodes[i].order)
    };
    while let Some(s) = starts.pop() {
        let mut chain = Vec::new();
        if let Some(par) = sk.nodes[s as usize].parent {
            chain.push(par);
        }
        let mut cur = s as usize;
        loop {
            chain.push(cur as u32);
            for c in &sk.children[cur] {
                if Some(*c) != main_child(cur) {
                    starts.push(*c);
                }
            }
            match main_child(cur) {
                Some(c) => cur = c as usize,
                None => break,
            }
        }
        if chain.len() >= 2 {
            out.push(chain);
        }
        debug_assert!(out.len() <= n);
    }
    out
}

fn bark(sk: &Skeleton, p: &TreeParams, lod: &LodSpec, tile_m: f32) -> Buf {
    let mut b = Buf::new();
    let h = p.height_m;
    for chain in chains(sk) {
        // Chains are `[junction, own nodes...]`; the trunk chain starts at the root instead.
        let first = chain[1] as usize;
        let is_trunk = chain[0] == 0 && sk.nodes[first].order == 0;
        let base_r = sk.nodes[first].radius;
        if base_r < lod.min_tube_radius && !is_trunk {
            continue;
        }
        // Point list (stride decimation, ends kept); the trunk base gets extra rings for the flare.
        let mut idx: Vec<usize> = chain.iter().map(|c| *c as usize).collect();
        if lod.point_stride > 1 && idx.len() > 3 {
            let last = *idx.last().unwrap();
            let mut keep: Vec<usize> = idx.iter().copied().step_by(lod.point_stride).collect();
            if *keep.last().unwrap() != last {
                keep.push(last);
            }
            idx = keep;
        }
        let mut pts: Vec<(Vec3, f32)> = Vec::new();
        for (k, &i) in idx.iter().enumerate() {
            let node = &sk.nodes[i];
            // Junction blending: the child tube starts on the parent's axis with a collar that
            // flares into the parent; radius is the child's own.
            let r = if k == 0 && !is_trunk { sk.nodes[idx[1]].radius * 1.25 } else { node.radius };
            pts.push((node.pos, r));
        }
        if is_trunk && pts.len() >= 2 {
            // Subdivide the first trunk segment and sink the base 0.3 m for the root flare.
            let (a, ra) = pts[0];
            let (c, rc) = pts[1];
            let mut extra = vec![(a - Vec3::Y * 0.3, ra)];
            for s in 0..4 {
                let f = s as f32 / 4.0;
                extra.push((a.lerp(c, f), ra + (rc - ra) * f));
            }
            extra.extend_from_slice(&pts[1..]);
            pts = extra;
        }
        let circ = TAU * base_r;
        let sides = ((circ / lod.tube_edge_m).ceil() as u32).clamp(3, lod.max_sides);
        let repeats = (circ / tile_m).round().max(1.0);
        let flare_h = (sk.nodes[0].radius * 3.0).max(0.3);
        let mut frame_x = (pts[1].0 - pts[0].0).normalize_or(Vec3::Y).any_orthonormal_vector();
        let mut v_coord = 0.0;
        let mut rows = Vec::new();
        let limb_root = sk.nodes[idx[idx.len().min(2) - 1]].pos;
        for k in 0..pts.len() {
            let d = if k + 1 < pts.len() { pts[k + 1].0 - pts[k].0 } else { pts[k].0 - pts[k - 1].0 }.normalize_or(Vec3::Y);
            frame_x = (frame_x - d * frame_x.dot(d)).normalize_or(d.any_orthonormal_vector());
            let frame_y = d.cross(frame_x);
            let (c, r) = pts[k];
            if k > 0 {
                // Constant texel density: advance v at the local circumference's rate.
                let seg = (c - pts[k - 1].0).length();
                let rr = 0.5 * (r + pts[k - 1].1);
                v_coord += seg * repeats / (TAU * rr.max(1e-3));
            }
            let start = b.v.len() as u32;
            let trunk_w = (c.y / h).clamp(0.0, 1.0).powi(2);
            let branch_w = if is_trunk { 0.0 } else { ((c - limb_root).length() / (p.crown_radius * h).max(0.5)).clamp(0.0, 1.0) };
            let wind = pack_uv1y(trunk_w, branch_w, 0.0, 0);
            for s in 0..=sides {
                let a = s as f32 / sides as f32 * TAU;
                let nrm = frame_x * a.cos() + frame_y * a.sin();
                let mut rr = r;
                if is_trunk && c.y < flare_h {
                    let fall = (-(c.y.max(0.0)) / (0.35 * flare_h)).exp();
                    let buttress = (0.5 * p.roots.max(1) as f32 * a).cos().abs().powi(3);
                    rr *= 1.0 + p.root_flare * fall * (0.55 + 0.45 * buttress);
                }
                let uv = Vec2::new(s as f32 / sides as f32 * repeats, v_coord);
                let tangent = d.cross(nrm).normalize_or(frame_x);
                b.vert(c + nrm * rr, nrm, uv, tangent, [1.0, wind]);
            }
            rows.push(start);
        }
        for k in 0..pts.len() - 1 {
            for s in 0..sides {
                let a = rows[k] + s;
                let c = rows[k + 1] + s;
                b.i.extend_from_slice(&[a, c, a + 1, a + 1, c, c + 1]);
            }
        }
    }
    b
}

/// One foliage card before LOD selection.
#[derive(Clone, Copy)]
struct Card {
    base: Vec3,
    up: Vec3,
    side: Vec3,
    face: Vec3,
    size: f32,
    palette: usize,
    hue: u32,
    rect: [f32; 4],
    keep_lod1: bool,
}

fn pick_palette(p: &FoliageParams, x: f32) -> usize {
    let total: f32 = p.palette.iter().map(|e| e.weight.max(0.0)).sum::<f32>().max(1e-6);
    let mut acc = 0.0;
    for (i, e) in p.palette.iter().enumerate() {
        acc += e.weight.max(0.0) / total;
        if x < acc {
            return i;
        }
    }
    p.palette.len() - 1
}

fn hash01(a: u64) -> f32 {
    let mut r = Rng::new(a);
    r.range(0.0, 1.0)
}

fn foliage_cards(sk: &Skeleton, p: &TreeParams, seed: u64) -> Vec<Card> {
    let f = &p.foliage;
    let mut rng = Rng::new(seed.wrapping_mul(0x51_7cc1).wrapping_add(17));
    let rects: Vec<[f32; 4]> = if f.atlas_rects.is_empty() { vec![[0., 0., 1., 1.]] } else { f.atlas_rects.clone() };
    let mut cards = Vec::new();
    let n = sk.nodes.len();
    let ratio = f.lod1_ratio.max(1.0);
    for i in 1..n {
        let node = &sk.nodes[i];
        if node.order == 0 {
            continue;
        }
        let Some(par) = node.parent else { continue };
        let parent = sk.nodes[par as usize].pos;
        let dir = (node.pos - parent).normalize_or(Vec3::Y);
        let tip = sk.children[i].is_empty();
        let count = match f.layout {
            CardLayout::Cluster => {
                if tip {
                    f.clusters_per_tip
                } else if node.radius < f.twig_radius_m && rng.range(0., 1.) < f.twig_fill {
                    1
                } else {
                    0
                }
            }
            CardLayout::Sprig => u32::from(node.radius < f.twig_radius_m) * if tip { f.clusters_per_tip.max(1) } else { 1 },
        };
        let limb_color = pick_palette(f, hash01(seed ^ (u64::from(node.limb) * 0x9e37)));
        for _ in 0..count {
            let size = f.cluster_m * rng.range(0.8, 1.2);
            let outward = ((node.pos - sk.crown_center) / sk.crown_radii).normalize_or(Vec3::Y);
            let (base, up) = match f.layout {
                CardLayout::Cluster => {
                    let up = (dir * (1.0 - f.hang) + Vec3::NEG_Y * f.hang + Vec3::Y * 0.15 * (1.0 - f.hang) + rand_unit(&mut rng) * f.orient_noise)
                        .normalize_or(Vec3::Y);
                    (node.pos + rand_unit(&mut rng) * size * 0.12, up)
                }
                CardLayout::Sprig => (parent, (dir + rand_unit(&mut rng) * f.orient_noise * 0.3).normalize_or(dir)),
            };
            // Face: perpendicular to `up`, toward the crown outside, rolled by noise.
            let mut face = outward - up * outward.dot(up);
            if face.length_squared() < 1e-4 {
                face = up.any_orthonormal_vector();
            }
            let face = face.normalize();
            let roll = rng.range(-1.0, 1.0) * f.orient_noise * std::f32::consts::FRAC_PI_2;
            let (s, c) = roll.sin_cos();
            let side0 = up.cross(face);
            let face = (face * c + side0 * s).normalize();
            let side = up.cross(face).normalize();
            let palette = if rng.range(0., 1.) < f.palette_coherence { limb_color } else { pick_palette(f, rng.range(0., 1.)) };
            let hue = (32.0 + rng.range(-1.0, 1.0) * 31.0 * f.hue_jitter.clamp(0.0, 1.0)).round().clamp(1.0, 63.0) as u32;
            let rect = rects[(rng.next() % rects.len() as u64) as usize];
            let keep_lod1 = rng.range(0., 1.) < 1.0 / ratio;
            cards.push(Card { base, up, side, face, size, palette, hue, rect, keep_lod1 });
        }
    }
    cards
}

/// Emit cards into per-palette buffers. `scale` grows cards (LOD1 area conservation).
fn emit_cards(cards: &[Card], sk: &Skeleton, p: &TreeParams, scale: f32, palette_n: usize, crossed: bool) -> Vec<Buf> {
    let f = &p.foliage;
    let h = p.height_m;
    let mut bufs: Vec<Buf> = (0..palette_n).map(|_| Buf::new()).collect();
    let ao_at = |q: Vec3| {
        let r = ((q - sk.crown_center) / sk.crown_radii).length().min(1.2);
        let below = ((sk.crown_center.y - q.y) / sk.crown_radii.y).clamp(0.0, 1.0);
        (0.3 + 0.7 * (r / 1.05).min(1.0).powf(1.5)) * (1.0 - 0.3 * below)
    };
    for c in cards {
        let size = c.size * scale;
        let rolls: &[f32] = if crossed && f.layout == CardLayout::Sprig { &[0.62, -0.62] } else { &[0.0] };
        for &roll in rolls {
            let (side, face) = if roll == 0.0 {
                (c.side, c.face)
            } else {
                let q = glam::Quat::from_axis_angle(c.up, roll);
                (q * c.side, q * c.face)
            };
            let b = &mut bufs[c.palette];
            let (w, l) = match f.layout {
                CardLayout::Cluster => (size, size * f.elongation),
                CardLayout::Sprig => (size * f.elongation, size),
            };
            // Cluster: stem at the bottom centre (v = 1). Sprig: base at u0, along +u.
            let corners: [(Vec3, Vec2); 4] = match f.layout {
                CardLayout::Cluster => {
                    let o = c.base - c.up * l * 0.08;
                    [
                        (o - side * w * 0.5, Vec2::new(0., 1.)),
                        (o + side * w * 0.5, Vec2::new(1., 1.)),
                        (o + side * w * 0.5 + c.up * l, Vec2::new(1., 0.)),
                        (o - side * w * 0.5 + c.up * l, Vec2::new(0., 0.)),
                    ]
                }
                CardLayout::Sprig => {
                    let r = c.rect;
                    [
                        (c.base - side * w * 0.5, Vec2::new(r[0], r[3])),
                        (c.base + c.up * l - side * w * 0.5, Vec2::new(r[2], r[3])),
                        (c.base + c.up * l + side * w * 0.5, Vec2::new(r[2], r[1])),
                        (c.base + side * w * 0.5, Vec2::new(r[0], r[1])),
                    ]
                }
            };
            let start = b.v.len() as u32;
            for (k, (q, uv)) in corners.iter().enumerate() {
                let sphere = ((*q - sk.crown_center) / sk.crown_radii).normalize_or(Vec3::Y);
                let n = (face * (1.0 - f.normal_bend) + sphere * f.normal_bend + Vec3::Y * 0.12).normalize_or(Vec3::Y);
                let tip = match f.layout {
                    CardLayout::Cluster => if k >= 2 { 1.0 } else { 0.3 },
                    CardLayout::Sprig => if k == 1 || k == 2 { 1.0 } else { 0.3 },
                };
                let trunk_w = (q.y / h).clamp(0.0, 1.0).powi(2);
                let branch_w = ((*q - sk.crown_center).length() / sk.crown_radii.max_element()).clamp(0.0, 1.0);
                let tangent = match f.layout {
                    CardLayout::Cluster => side,
                    CardLayout::Sprig => c.up,
                };
                b.vert(*q, n, *uv, tangent, [ao_at(*q), pack_uv1y(trunk_w, branch_w, tip, c.hue)]);
            }
            b.i.extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
        }
    }
    bufs
}

fn leaf_materials(p: &TreeParams, mats: &GrowthMaterials) -> Vec<Material> {
    p.foliage
        .palette
        .iter()
        .map(|e| {
            let mut m = crate::tree_gen::leaf_material(Arc::clone(&mats.card), e.color);
            if let Some(n) = &mats.card_normal {
                m.maps[0] = Some(Arc::clone(n));
            }
            m
        })
        .collect()
}

fn bark_material(p: &TreeParams, mats: &GrowthMaterials) -> Material {
    let mut m = mats.bark.clone();
    for k in 0..3 {
        m.base[k] *= p.bark.tint[k];
    }
    m.wind_sway = agf_core::mesh::WindSway::WeightedTree;
    m
}

/// Unit icosphere (level 1: 42 vertices, 80 triangles).
fn icosphere() -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let t = (1.0 + 5f32.sqrt()) / 2.0;
    let mut v: Vec<Vec3> = [
        [-1., t, 0.], [1., t, 0.], [-1., -t, 0.], [1., -t, 0.], [0., -1., t], [0., 1., t],
        [0., -1., -t], [0., 1., -t], [t, 0., -1.], [t, 0., 1.], [-t, 0., -1.], [-t, 0., 1.],
    ]
    .iter()
    .map(|a| Vec3::from(*a).normalize())
    .collect();
    let f: Vec<[u32; 3]> = vec![
        [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
        [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
    ];
    let mut mid = std::collections::HashMap::new();
    let mut out = Vec::new();
    for tri in f {
        let mut m = [0u32; 3];
        for e in 0..3 {
            let (a, b) = (tri[e].min(tri[(e + 1) % 3]), tri[e].max(tri[(e + 1) % 3]));
            m[e] = *mid.entry((a, b)).or_insert_with(|| {
                v.push(((v[a as usize] + v[b as usize]) * 0.5).normalize());
                v.len() as u32 - 1
            });
        }
        out.extend_from_slice(&[[tri[0], m[0], m[2]], [tri[1], m[1], m[0]], [tri[2], m[2], m[1]], [m[0], m[1], m[2]]]);
    }
    (v, out)
}

/// Crown-mesh proxy: the foliage cards clustered (k-means, deterministic farthest-point seeds)
/// into lobes, each a low-poly ellipsoid shell textured with the cluster card (alpha-cut, so the
/// silhouette stays ragged) and lit with ellipsoid normals.
fn crown_proxy(cards: &[Card], p: &TreeParams, palette_n: usize) -> (Vec<Buf>, usize) {
    let pts: Vec<Vec3> = cards.iter().map(|c| c.base + c.up * c.size * 0.5).collect();
    let mut bufs: Vec<Buf> = (0..palette_n).map(|_| Buf::new()).collect();
    if pts.is_empty() {
        return (bufs, 0);
    }
    let k = (pts.len() / 200).clamp(4, 8).min(pts.len());
    let mut centers = vec![pts[0]];
    while centers.len() < k {
        let far = pts
            .iter()
            .max_by(|a, b| {
                let da = centers.iter().map(|c| c.distance_squared(**a)).fold(f32::MAX, f32::min);
                let db = centers.iter().map(|c| c.distance_squared(**b)).fold(f32::MAX, f32::min);
                da.total_cmp(&db)
            })
            .unwrap();
        centers.push(*far);
    }
    let mut assign = vec![0usize; pts.len()];
    for _ in 0..8 {
        for (i, q) in pts.iter().enumerate() {
            assign[i] = (0..k).min_by(|a, b| centers[*a].distance_squared(*q).total_cmp(&centers[*b].distance_squared(*q))).unwrap();
        }
        let mut sum = vec![(Vec3::ZERO, 0usize); k];
        for (i, q) in pts.iter().enumerate() {
            sum[assign[i]].0 += *q;
            sum[assign[i]].1 += 1;
        }
        for c in 0..k {
            if sum[c].1 > 0 {
                centers[c] = sum[c].0 / sum[c].1 as f32;
            }
        }
    }
    let (sv, sf) = icosphere();
    let h = p.height_m;
    let mut lobes = 0;
    for c in 0..k {
        let members: Vec<usize> = (0..pts.len()).filter(|i| assign[*i] == c).collect();
        if members.len() < 3 {
            continue;
        }
        lobes += 1;
        let mut var = Vec3::ZERO;
        for &i in &members {
            let d = pts[i] - centers[c];
            var += d * d;
        }
        let radii = (Vec3::from((var / members.len() as f32).max(Vec3::ZERO).to_array().map(f32::sqrt)) * 1.9 + Vec3::splat(p.foliage.cluster_m * 0.5)).max(Vec3::splat(0.35));
        let mut votes = vec![0usize; palette_n];
        for &i in &members {
            votes[cards[i].palette] += 1;
        }
        let pal = (0..palette_n).max_by_key(|i| votes[*i]).unwrap_or(0);
        let b = &mut bufs[pal];
        // Each face gets its own planar card mapping (random roll and offset, one card per
        // ~1.3 cluster sizes), so the shell reads as scattered leaf clusters, not bands.
        let scale = 1.0 / (p.foliage.cluster_m * 1.3);
        let mut frng = Rng::new(c as u64 * 7919 + lobes as u64);
        let ao_of = |q: Vec3| {
            let below = ((centers[c].y - q.y) / radii.y).clamp(0.0, 1.0);
            0.75 - 0.3 * below
        };
        // The cutout card covers only part of each face: an inner shell under the upper half
        // (where the crown is seen from above and from the side) fills the holes; the lower half
        // stays single to save overdraw.
        for (t, shell) in sf.iter().map(|t| (t, 1.0f32)).chain(sf.iter().filter(|t| t.iter().map(|i| sv[*i as usize].y).sum::<f32>() > -0.3).map(|t| (t, 0.72f32))) {
            let vs = [sv[t[0] as usize], sv[t[1] as usize], sv[t[2] as usize]];
            let qs = vs.map(|v| centers[c] + v * radii * shell);
            let fn_ = (qs[1] - qs[0]).cross(qs[2] - qs[0]).normalize_or(Vec3::Y);
            let ax = fn_.any_orthonormal_vector();
            let roll = frng.range(0.0, TAU);
            let (sn, cs) = roll.sin_cos();
            let ua = ax * cs + fn_.cross(ax) * sn;
            let va = fn_.cross(ua);
            let off = Vec2::new(frng.range(0.0, 1.0), frng.range(0.0, 1.0));
            let start = b.v.len() as u32;
            for k in 0..3 {
                let q = qs[k];
                let n = (vs[k] / radii).normalize();
                let uv = Vec2::new(q.dot(ua), q.dot(va)) * scale + off;
                b.vert(q, n, uv, ua, [ao_of(q), pack_uv1y((q.y / h).clamp(0.0, 1.0).powi(2), 0.6, 0.5, 32)]);
            }
            b.i.extend_from_slice(&[start, start + 1, start + 2]);
        }
    }
    (bufs, lobes)
}

/// One built tree LOD plus its counts.
pub struct BuiltTree {
    pub mesh: Mesh,
    pub stats: TreeStats,
}

/// Build mesh LOD `lod` (0 full, 1 reduced cards, 2 crown proxy) of `(params, seed)`.
pub fn build(p: &TreeParams, seed: u64, lod: usize, mats: &GrowthMaterials) -> BuiltTree {
    let sk = skeleton(p, seed);
    build_from(&sk, p, seed, lod, mats)
}

/// [`build`] from a precomputed skeleton (LODs of one variant share it).
pub fn build_from(sk: &Skeleton, p: &TreeParams, seed: u64, lod: usize, mats: &GrowthMaterials) -> BuiltTree {
    let lod = lod.min(MESH_LODS - 1);
    let spec = &LOD_SPECS[lod];
    let tile = (mats.bark_tile_m * p.bark.tile_scale).max(0.05);
    let bark_buf = bark(sk, p, spec, tile);
    let cards = foliage_cards(sk, p, seed);
    let palette_n = p.foliage.palette.len();
    let (leaf_bufs, card_count) = match lod {
        0 => (emit_cards(&cards, sk, p, 1.0, palette_n, true), cards.len()),
        1 => {
            let kept: Vec<Card> = cards.iter().copied().filter(|c| c.keep_lod1).collect();
            let n = kept.len();
            (emit_cards(&kept, sk, p, p.foliage.lod1_ratio.sqrt().min(3.2), palette_n, false), n)
        }
        _ => crown_proxy(&cards, p, palette_n),
    };
    let mut parts = Vec::new();
    let bark_tris = bark_buf.i.len() / 3;
    if !bark_buf.i.is_empty() {
        parts.push(Part { weather_masks: None, vertices: bark_buf.v, indices: bark_buf.i, material: bark_material(p, mats) });
    }
    let mut leaf_tris = 0;
    for (buf, mat) in leaf_bufs.into_iter().zip(leaf_materials(p, mats)) {
        if buf.i.is_empty() {
            continue;
        }
        leaf_tris += buf.i.len() / 3;
        parts.push(Part { weather_masks: None, vertices: buf.v, indices: buf.i, material: mat });
    }
    let stats = TreeStats {
        nodes: sk.nodes.len(),
        tips: sk.children.iter().filter(|c| c.is_empty()).count(),
        cards: card_count,
        bark_triangles: bark_tris,
        leaf_triangles: leaf_tris,
    };
    BuiltTree { mesh: normalise_parts(parts), stats }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mats() -> GrowthMaterials {
        GrowthMaterials {
            bark: Material::default(),
            bark_tile_m: 1.0,
            card: Arc::new(crate::tree_gen::leaf_card(None, 64, 8, 1, [60, 110, 40])),
            card_normal: None,
        }
    }

    #[test]
    fn presets_resolve_and_overrides_merge() {
        for name in PRESETS {
            TreeParams::preset(name).unwrap().validate().unwrap();
        }
        let v = serde_json::json!({"preset": "oak", "height_m": 12.0, "foliage": {"cluster_m": 0.4}});
        let p = TreeParams::from_value(&v).unwrap();
        assert_eq!(p.height_m, 12.0);
        assert_eq!(p.foliage.cluster_m, 0.4);
        assert_eq!(p.foliage.atlas, "leaf:summer", "untouched nested fields keep the preset");
        assert!(TreeParams::from_value(&serde_json::json!({"preset": "oak", "nope": 1})).is_err());
        assert!(TreeParams::from_value(&serde_json::json!({"preset": "baobab"})).is_err());
    }

    #[test]
    fn skeletons_are_deterministic_per_seed() {
        for name in PRESETS {
            let p = TreeParams::preset(name).unwrap();
            let a = skeleton(&p, 11);
            let b = skeleton(&p, 11);
            let c = skeleton(&p, 12);
            assert_eq!(a.nodes.len(), b.nodes.len(), "{name}");
            for (x, y) in a.nodes.iter().zip(&b.nodes) {
                assert_eq!(x.pos, y.pos);
                assert_eq!(x.radius, y.radius);
            }
            assert!(a.nodes.len() > 150, "{name}: {} nodes", a.nodes.len());
            assert!(a.nodes.len() != c.nodes.len() || a.nodes[a.nodes.len() / 2].pos != c.nodes[c.nodes.len() / 2].pos, "{name}: seed has no effect");
            // Height is near the preset's.
            let top = a.nodes.iter().map(|n| n.pos.y).fold(0.0f32, f32::max);
            assert!(top > p.height_m * 0.75 && top < p.height_m * 1.2, "{name}: top {top} vs {}", p.height_m);
        }
    }

    #[test]
    fn radii_follow_the_pipe_model() {
        for name in PRESETS {
            let p = TreeParams::preset(name).unwrap();
            let sk = skeleton(&p, 5);
            let e = sk.pipe_exponent;
            assert!((1.0..=4.0).contains(&e));
            let mut checked = 0;
            for (i, kids) in sk.children.iter().enumerate() {
                if kids.is_empty() {
                    continue;
                }
                let sum: f32 = kids.iter().map(|c| sk.nodes[*c as usize].radius.powf(e)).sum();
                let lhs = sk.nodes[i].radius.powf(e);
                assert!((lhs - sum).abs() <= lhs * 1e-3, "{name}: node {i} r^n {lhs} vs Σ {sum}");
                // Radii never grow toward the tips.
                for c in kids {
                    assert!(sk.nodes[*c as usize].radius <= sk.nodes[i].radius * 1.0001);
                }
                checked += 1;
            }
            assert!(checked > 100);
            if p.trunk_radius_m > 0.0 {
                assert!((sk.nodes[0].radius - p.trunk_radius_m).abs() < 1e-4);
            }
            // Branching trees: the trunk is much thicker than the tips.
            assert!(sk.nodes[0].radius > 5.0 * sk.nodes.last().unwrap().radius.min(p.tip_radius_m * 2.0));
        }
    }

    #[test]
    fn card_counts_drop_per_lod_and_cover_the_crown() {
        let m = mats();
        for name in PRESETS {
            let p = TreeParams::preset(name).unwrap();
            let sk = skeleton(&p, 3);
            let l: Vec<BuiltTree> = (0..MESH_LODS).map(|k| build_from(&sk, &p, 3, k, &m)).collect();
            let (c0, c1, c2) = (l[0].stats.cards, l[1].stats.cards, l[2].stats.cards);
            assert!(c0 >= 600, "{name}: LOD0 has {c0} cards");
            let expect = c0 as f32 / p.foliage.lod1_ratio;
            assert!((c1 as f32) > expect * 0.7 && (c1 as f32) < expect * 1.3, "{name}: LOD1 {c1} vs ~{expect}");
            assert!((4..=8).contains(&c2), "{name}: crown proxy lobes {c2}");
            let tris = |b: &BuiltTree| b.stats.bark_triangles + b.stats.leaf_triangles;
            assert!(tris(&l[1]) * 2 < tris(&l[0]) && tris(&l[2]) < tris(&l[1]), "{name}: {} {} {}", tris(&l[0]), tris(&l[1]), tris(&l[2]));
            // Same bounds height within 15 % (LODs swap in place; LOD1 cards are larger).
            let hgt = |b: &BuiltTree| b.mesh.bounds[1][1] - b.mesh.bounds[0][1];
            assert!((hgt(&l[1]) - hgt(&l[0])).abs() < hgt(&l[0]) * 0.15, "{name}: LOD1 height {} vs {}", hgt(&l[1]), hgt(&l[0]));
            for b in &l {
                for part in &b.mesh.parts {
                    for v in &part.vertices {
                        assert!(v.position.iter().all(|c| (-1e-4..=1.0001).contains(c)));
                    }
                }
            }
            // One leaf part per palette entry (data-driven tint), plus bark.
            assert_eq!(l[0].mesh.parts.iter().filter(|q| q.material.foliage).count(), p.foliage.palette.len(), "{name}");
        }
    }

    #[test]
    fn uv1_packing_round_trips_and_leaves_carry_wind_and_hue() {
        let v = pack_uv1y(0.5, 1.0, 0.25, 40);
        let (t, b, l, h) = unpack_uv1y(v);
        assert!((t - 32.0 / 63.0).abs() < 1e-6 && b == 1.0 && (l - 16.0 / 63.0).abs() < 1e-6 && h == 40);
        let p = TreeParams::preset("autumn_broadleaf").unwrap();
        let t = build(&p, 9, 0, &mats());
        let leaf = t.mesh.parts.iter().find(|q| q.material.foliage).unwrap();
        assert!(leaf.vertices.iter().all(|v| (1..=63).contains(&unpack_uv1y(v.uv1[1]).3)));
        assert!(leaf.vertices.iter().any(|v| unpack_uv1y(v.uv1[1]).2 > 0.9));
        let bark = &t.mesh.parts[0];
        assert!(!bark.material.foliage);
        assert!(bark.vertices.iter().all(|v| unpack_uv1y(v.uv1[1]).3 == 0 && unpack_uv1y(v.uv1[1]).2 == 0.0));
    }

    #[test]
    fn root_flare_widens_the_trunk_base() {
        let p = TreeParams::preset("oak").unwrap();
        let t = build(&p, 2, 0, &mats());
        let [lo, hi] = t.mesh.bounds;
        let ext = Vec3::from(hi) - Vec3::from(lo);
        let bark = &t.mesh.parts[0];
        let width_at = |y0: f32, y1: f32| {
            bark.vertices
                .iter()
                .map(|v| Vec3::from(v.position) * ext + Vec3::from(lo))
                .filter(|q| q.y > y0 && q.y < y1 && q.x.abs() < 1.5 && q.z.abs() < 1.5)
                .map(|q| Vec2::new(q.x, q.z).length())
                .fold(0.0f32, f32::max)
        };
        let base = width_at(-0.05, 0.1);
        let bole = width_at(1.2, 1.5);
        assert!(base > bole * 1.3, "flare {base} vs bole {bole}");
    }
}
#[cfg(test)]
mod debug_stats {
    use super::*;
    #[test]
    #[ignore]
    fn print_stats() {
        let m = GrowthMaterials { bark: Material::default(), bark_tile_m: 1.0, card: Arc::new(crate::tree_gen::leaf_card(None, 64, 8, 1, [60, 110, 40])), card_normal: None };
        for name in PRESETS {
            let p = TreeParams::preset(name).unwrap();
            let t0 = std::time::Instant::now();
            let sk = skeleton(&p, 3);
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            for l in 0..3 {
                let b = build_from(&sk, &p, 3, l, &m);
                let [lo, hi] = b.mesh.bounds;
                println!("{name} lod{l}: {:?} skel {ms:.0} ms root r {:.3} bounds {:?}", b.stats, sk.nodes[0].radius, [hi[0]-lo[0], hi[1]-lo[1], hi[2]-lo[2]]);
            }
        }
    }
}
