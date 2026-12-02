//! Rule-based deterministic scatter (`agf-world/0.1` `scatter[]`).
//!
//! A rule samples candidate points on an anchor (terrain, building walls / doors / eaves, road
//! edges), optionally expands each into a cluster, picks a variant per member, aligns it (back
//! against the wall, random yaw, or along the road), snaps it to the ground and keeps it only if
//! it passes the rule's constraints and does not overlap buildings, obstacles or earlier
//! instances. The output is an instance list (variant index + transform); the caller turns it
//! into instanced draws. Nothing here knows about any particular scene: buildings, roads and
//! obstacles come from the caller as plain geometry.
//!
//! Conventions: world X/Z metres, Y up. A building's or prop's yaw rotates local `+Z` to
//! `(sin yaw, cos yaw)` (glam `from_rotation_y`). Prop footprints are `[x, z]`, centred on the
//! origin, local `+Z` = front.
use crate::desc::{LayerDesc, ScatterAlign, ScatterAnchor, ScatterDesc};
use anyhow::{Result, ensure};
use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// Moved to the `agf-geom` leaf crate (WBC slice 1); re-exported so `scatter::` paths stay.
pub use agf_geom::{BuildingAnchor, Obstacle, Polyline};

/// A candidate mesh for a rule.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    pub footprint: [f32; 2],
    pub weight: f32,
}

/// Grey density map over `rect` (`[min_x, min_z, max_x, max_z]`); `values[row * width + col]`,
/// column 0 = `min_x`, row 0 = `min_z`, 255 = full density. Outside the rect the density is 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DensityMap {
    pub width: u32,
    pub height: u32,
    pub values: Vec<u8>,
    pub rect: [f32; 4],
}

impl DensityMap {
    pub fn sample(&self, x: f32, z: f32) -> f32 {
        let [x0, z0, x1, z1] = self.rect;
        if x < x0 || x > x1 || z < z0 || z > z1 || self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let u = ((x - x0) / (x1 - x0) * self.width as f32 - 0.5).clamp(0.0, self.width as f32 - 1.0);
        let v = ((z - z0) / (z1 - z0) * self.height as f32 - 0.5).clamp(0.0, self.height as f32 - 1.0);
        let (c0, r0) = (u.floor() as u32, v.floor() as u32);
        let (c1, r1) = ((c0 + 1).min(self.width - 1), (r0 + 1).min(self.height - 1));
        let (fu, fv) = (u - c0 as f32, v - r0 as f32);
        let px = |c: u32, r: u32| self.values[(r * self.width + c) as usize] as f32 / 255.0;
        let top = px(c0, r0) + (px(c1, r0) - px(c0, r0)) * fu;
        let bot = px(c0, r1) + (px(c1, r1) - px(c0, r1)) * fu;
        top + (bot - top) * fv
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub variant: usize,
    pub pos: [f32; 3],
    /// Unit quaternion (xyzw): yaw, plus slope tilt when the rule asks for it.
    pub rotation: [f32; 4],
    pub yaw: f32,
    pub scale: f32,
}

/// The world a rule scatters into.
pub struct ScatterWorld<'a> {
    pub height: &'a dyn Fn(f32, f32) -> f32,
    /// Area terrain anchors cover when the rule gives no `region_m`.
    pub bounds: [f32; 4],
    pub water_level: Option<f32>,
    pub layers: &'a [LayerDesc],
    pub buildings: &'a [BuildingAnchor],
    pub roads: &'a [Polyline],
    pub obstacles: &'a [Obstacle],
}

#[derive(Clone, Copy)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f()
    }
}

/// FNV-1a of the rule id: the default per-rule seed (stable across rule reordering).
pub fn rule_seed(rule: &ScatterDesc, world_seed: u64) -> u64 {
    let h = rule
        .id
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    rule.seed.unwrap_or(h) ^ world_seed.rotate_left(17)
}

/// A straight piece of an anchor line in world X/Z: points `origin + tangent * s` for
/// `s` in `0..len`, `normal` pointing away from the building / road.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AnchorSpan {
    pub origin: [f32; 2],
    pub tangent: [f32; 2],
    pub normal: [f32; 2],
    pub len: f32,
}

impl From<&Span> for AnchorSpan {
    fn from(s: &Span) -> Self {
        Self { origin: s.origin.into(), tangent: s.tangent.into(), normal: s.normal.into(), len: s.len }
    }
}

/// One straight piece of a line anchor.
#[derive(Clone, Copy)]
struct Span {
    origin: Vec2,
    tangent: Vec2,
    normal: Vec2,
    len: f32,
}

#[derive(Clone, Copy)]
struct Side {
    normal: Vec2,
    tangent: Vec2,
    half_len: f32,
    dist: f32,
}

#[derive(Clone, Copy)]
struct Rect {
    c: Vec2,
    ax: Vec2,
    az: Vec2,
    h: Vec2,
}

impl Rect {
    fn new(c: Vec2, yaw: f32, half: [f32; 2]) -> Self {
        let (s, co) = yaw.sin_cos();
        Self { c, ax: Vec2::new(co, -s), az: Vec2::new(s, co), h: Vec2::from(half) }
    }
    fn overlaps(&self, o: &Rect) -> bool {
        for axis in [self.ax, self.az, o.ax, o.az] {
            let proj = |r: &Rect| r.h.x * r.ax.dot(axis).abs() + r.h.y * r.az.dot(axis).abs();
            if (self.c - o.c).dot(axis).abs() > proj(self) + proj(o) {
                return false;
            }
        }
        true
    }
    fn radius(&self) -> f32 {
        self.h.length()
    }
}

fn seg_dist(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn road_dist(roads: &[Polyline], p: Vec2) -> f32 {
    roads
        .iter()
        .flat_map(|r| r.points.windows(2).map(move |w| seg_dist(p, w[0].into(), w[1].into()) - r.half_width))
        .fold(f32::INFINITY, f32::min)
}

/// Occupied ground rectangles across all rules run by one [`Scatterer`].
struct Grid {
    cell: f32,
    max_r: f32,
    cells: HashMap<(i32, i32), Vec<(Rect, usize)>>,
}

impl Grid {
    fn key(&self, p: Vec2) -> (i32, i32) {
        ((p.x / self.cell).floor() as i32, (p.y / self.cell).floor() as i32)
    }
    fn near(&self, p: Vec2, r: f32) -> impl Iterator<Item = &(Rect, usize)> {
        let reach = r + self.max_r;
        let (k0, k1) = (self.key(p - Vec2::splat(reach)), self.key(p + Vec2::splat(reach)));
        (k0.1..=k1.1)
            .flat_map(move |z| (k0.0..=k1.0).filter_map(move |x| self.cells.get(&(x, z))))
            .flatten()
    }
    fn insert(&mut self, r: Rect, rule: usize) {
        self.max_r = self.max_r.max(r.radius());
        let k = self.key(r.c);
        self.cells.entry(k).or_default().push((r, rule));
    }
}

/// Runs rules in order; later rules avoid what earlier rules placed.
pub struct Scatterer<'a> {
    world: ScatterWorld<'a>,
    occupied: Grid,
    rules_run: usize,
    /// Candidates the last [`Scatterer::run`] rejected, by reason (for tuning rules).
    pub rejected: std::collections::BTreeMap<&'static str, usize>,
}

/// Overlap tolerance (m) so props may touch.
const TOUCH: f32 = 0.02;

impl<'a> Scatterer<'a> {
    pub fn new(world: ScatterWorld<'a>) -> Self {
        Self {
            world,
            occupied: Grid { cell: 4.0, max_r: 0.0, cells: HashMap::new() },
            rules_run: 0,
            rejected: Default::default(),
        }
    }

    /// Seed occupied ground footprints from a cached earlier rule so incremental scatter rebuilds
    /// skip re-sampling unchanged rules while preserving identical overlap rejection.
    pub fn seed_occupied(&mut self, footprints: &[Obstacle]) {
        let rule_index = self.rules_run;
        self.rules_run += 1;
        for obs in footprints {
            let rect = Rect::new(obs.center.into(), obs.yaw, obs.half);
            self.occupied.insert(rect, rule_index);
        }
    }

    /// Compute the exact ground footprints that [`Scatterer::run`] recorded in `occupied` for
    /// `instances` of `rule`.
    pub fn footprints_for(rule: &ScatterDesc, variants: &[Variant], instances: &[Instance]) -> Vec<Obstacle> {
        if rule.anchor == ScatterAnchor::UnderEave {
            return Vec::new();
        }
        instances
            .iter()
            .filter_map(|inst| {
                let v = variants.get(inst.variant)?;
                let half = [
                    (v.footprint[0] * 0.5 * inst.scale - TOUCH).max(0.01),
                    (v.footprint[1] * 0.5 * inst.scale - TOUCH).max(0.01),
                ];
                Some(Obstacle { center: [inst.pos[0], inst.pos[2]], yaw: inst.yaw, half })
            })
            .collect()
    }

    fn building_rects(&self) -> Vec<Rect> {
        self.world
            .buildings
            .iter()
            .map(|b| Rect::new(b.center.into(), b.yaw, b.half))
            .collect()
    }

    /// Straight pieces of an anchor line (overlay systems such as decals sample these directly;
    /// `terrain` has none). `door_gap` is the opening left out of the door side.
    pub fn anchor_spans(&self, anchor: ScatterAnchor, door_gap: f32) -> Vec<AnchorSpan> {
        let spans = match anchor {
            ScatterAnchor::Terrain => Vec::new(),
            ScatterAnchor::RoadEdge => self.road_spans(),
            a => self.building_spans(a, door_gap, 2.2),
        };
        spans.iter().map(AnchorSpan::from).collect()
    }

    /// One span per building centred on its door and as wide as `width` (the door side's
    /// outward normal), for things that belong in the doorway itself.
    pub fn door_spans(&self, width: f32) -> Vec<AnchorSpan> {
        self.world
            .buildings
            .iter()
            .map(|b| {
                let (r, sides) = Self::sides(b);
                let s = sides[self.door_side(b, &r, &sides)];
                let w = width.min(s.half_len * 2.0);
                AnchorSpan::from(&Span {
                    origin: r.c + s.normal * s.dist - s.tangent * (w * 0.5),
                    tangent: s.tangent,
                    normal: s.normal,
                    len: w,
                })
            })
            .collect()
    }

    /// Sides of a building: +Z, +X, -Z, -X (outward normal, tangent, half length, distance).
    fn sides(b: &BuildingAnchor) -> (Rect, [Side; 4]) {
        let r = Rect::new(b.center.into(), b.yaw, b.half);
        (
            r,
            [
                Side { normal: r.az, tangent: -r.ax, half_len: r.h.x, dist: r.h.y },
                Side { normal: r.ax, tangent: r.az, half_len: r.h.y, dist: r.h.x },
                Side { normal: -r.az, tangent: r.ax, half_len: r.h.x, dist: r.h.y },
                Side { normal: -r.ax, tangent: -r.az, half_len: r.h.y, dist: r.h.x },
            ],
        )
    }

    fn door_side(&self, b: &BuildingAnchor, r: &Rect, sides: &[Side; 4]) -> usize {
        match b.door_dir {
            Some(d) => {
                let d = Vec2::from(d);
                (0..4).max_by(|&i, &j| sides[i].normal.dot(d).total_cmp(&sides[j].normal.dot(d))).unwrap()
            }
            None => (0..4)
                .min_by(|&i, &j| {
                    let m = |k: usize| road_dist(self.world.roads, r.c + sides[k].normal * sides[k].dist);
                    m(i).total_cmp(&m(j))
                })
                .unwrap(),
        }
    }

    /// Side spans of every building for `anchor`, each tagged with its building index.
    fn building_spans(&self, anchor: ScatterAnchor, door_gap: f32, door_reach: f32) -> Vec<Span> {
        let mut out = Vec::new();
        for b in self.world.buildings {
            let (r, sides) = Self::sides(b);
            let door = self.door_side(b, &r, &sides);
            for (k, &side) in sides.iter().enumerate() {
                let mid = r.c + side.normal * side.dist;
                let mut push = |s0: f32, s1: f32| {
                    if s1 - s0 > 0.05 {
                        out.push(Span {
                            origin: mid + side.tangent * s0,
                            tangent: side.tangent,
                            normal: side.normal,
                            len: s1 - s0,
                        });
                    }
                };
                let gap = (door_gap * 0.5).min(side.half_len);
                match anchor {
                    ScatterAnchor::BuildingDoor if k == door => {
                        push(-(gap + door_reach).min(side.half_len), -gap);
                        push(gap, (gap + door_reach).min(side.half_len));
                    }
                    ScatterAnchor::BuildingDoor => {}
                    _ if k == door => {
                        push(-side.half_len, -gap);
                        push(gap, side.half_len);
                    }
                    _ => push(-side.half_len, side.half_len),
                }
            }
        }
        out
    }

    fn road_spans(&self) -> Vec<Span> {
        let mut out = Vec::new();
        for r in self.world.roads {
            for w in r.points.windows(2) {
                let (a, b) = (Vec2::from(w[0]), Vec2::from(w[1]));
                let len = a.distance(b);
                if len < 1e-3 {
                    continue;
                }
                let t = (b - a) / len;
                for side in [1.0f32, -1.0] {
                    let n = Vec2::new(-t.y, t.x) * side;
                    out.push(Span { origin: a + n * r.half_width, tangent: t, normal: n, len });
                }
            }
        }
        out
    }

    fn layer_ok(&self, rule: &ScatterDesc, h: f32, slope_deg: f32) -> bool {
        if rule.on_layers.is_empty() {
            return true;
        }
        rule.on_layers.iter().any(|id| {
            self.world.layers.iter().find(|l| &l.id == id).is_some_and(|l| {
                let inside = |r: Option<[f64; 2]>, v: f32| r.is_none_or(|[a, b]| (a as f32..=b as f32).contains(&v));
                inside(l.rules.height_m, h) && inside(l.rules.slope_deg, slope_deg)
            })
        })
    }

    fn normal(&self, x: f32, z: f32) -> Vec3 {
        let e = 0.5;
        let h = self.world.height;
        Vec3::new(h(x - e, z) - h(x + e, z), 2.0 * e, h(x, z - e) - h(x, z + e)).normalize_or(Vec3::Y)
    }

    /// Run one rule. `variants` are the rule's candidate meshes; `density_map` its decoded map.
    pub fn run(&mut self, rule: &ScatterDesc, variants: &[Variant], density_map: Option<&DensityMap>, world_seed: u64) -> Result<Vec<Instance>> {
        ensure!(!variants.is_empty(), "scatter `{}`: no variants", rule.id);
        let rule_index = self.rules_run;
        self.rules_run += 1;
        self.rejected.clear();
        let reject = |why: &'static str, map: &mut std::collections::BTreeMap<&'static str, usize>| *map.entry(why).or_default() += 1;
        let mut rng = Rng(rule_seed(rule, world_seed));
        let total_w: f32 = variants.iter().map(|v| v.weight.max(0.0)).sum();
        ensure!(total_w > 0.0, "scatter `{}`: variant weights sum to zero", rule.id);
        let density = rule.density_per_m2() as f32;
        let band = rule.band_m.unwrap_or(0.0) as f32;
        let offset = rule.offset_m.unwrap_or(0.05) as f32;
        let align = rule.align_or_default();
        let yaw_jitter = rule
            .yaw_jitter_deg
            .map_or(
                match rule.anchor {
                    ScatterAnchor::Terrain => 0.0,
                    ScatterAnchor::RoadEdge => 3.0,
                    _ => 6.0,
                },
                |v| v as f32,
            )
            .to_radians();
        let spacing = rule.min_spacing() as f32;
        let [s_lo, s_hi] = rule.scale.map_or([1.0, 1.0], |[a, b]| [a as f32, b as f32]);
        let region = rule.region_m.map(|r| r.map(|v| v as f32));
        let line = !matches!(rule.anchor, ScatterAnchor::Terrain);
        let elevated = matches!(rule.anchor, ScatterAnchor::UnderEave);
        let spans = match rule.anchor {
            ScatterAnchor::Terrain => Vec::new(),
            ScatterAnchor::RoadEdge => self.road_spans(),
            a => self.building_spans(a, rule.door_gap_m.unwrap_or(1.8) as f32, 2.2),
        };
        // Candidate cluster centres: (point on anchor, span index or none, position along span).
        let mut centres: Vec<(Vec2, Option<(usize, f32)>)> = Vec::new();
        let stochastic = |rng: &mut Rng, x: f32| x.floor() as usize + usize::from(rng.f() < x.fract());
        if line {
            let total_len: f32 = spans.iter().map(|s| s.len).sum();
            if let Some(step) = rule.step_m {
                let step = step as f32;
                for (i, s) in spans.iter().enumerate() {
                    let n = (s.len / step).floor() as usize;
                    let pad = (s.len - n as f32 * step) * 0.5;
                    for k in 0..n {
                        let at = pad + (k as f32 + 0.5) * step;
                        centres.push((s.origin + s.tangent * at, Some((i, at))));
                    }
                }
            } else {
                let n = stochastic(&mut rng, density * total_len * (1.0 + band));
                for _ in 0..n {
                    let mut at = rng.f() * total_len;
                    let mut i = 0;
                    while i + 1 < spans.len() && at > spans[i].len {
                        at -= spans[i].len;
                        i += 1;
                    }
                    let s = spans[i];
                    centres.push((s.origin + s.tangent * at.min(s.len), Some((i, at.min(s.len)))));
                }
            }
        } else {
            let mut r = self.world.bounds;
            if let Some(g) = region {
                r = [r[0].max(g[0]), r[1].max(g[1]), r[2].min(g[2]), r[3].min(g[3])];
            }
            if r[2] > r[0] && r[3] > r[1] {
                let n = stochastic(&mut rng, density * (r[2] - r[0]) * (r[3] - r[1]));
                for _ in 0..n {
                    centres.push((Vec2::new(rng.range(r[0], r[2]), rng.range(r[1], r[3])), None));
                }
            }
        }

        let buildings = self.building_rects();
        let obstacles: Vec<Rect> = self.world.obstacles.iter().map(|o| Rect::new(o.center.into(), o.yaw, o.half)).collect();
        let mut out: Vec<Instance> = Vec::new();
        let mut own: Vec<Vec2> = Vec::new();
        let max = rule.max_instances.map_or(usize::MAX, |m| m as usize);
        let cluster = rule.cluster.clone();
        for (c, on_span) in centres {
            if out.len() >= max {
                break;
            }
            if let Some(map) = density_map
                && rng.f() >= map.sample(c.x, c.y)
            {
                continue;
            }
            let (count, radius, jitter) = cluster.as_ref().map_or((1, 0.0, 0.0), |c| (c.count, c.radius_m as f32, c.jitter as f32));
            let phase = rng.f() * std::f32::consts::TAU;
            for m in 0..count {
                // Member offset: along the line for line anchors, in a disc on terrain.
                let even = if count > 1 { (m as f32 / (count - 1) as f32) * 2.0 - 1.0 } else { 0.0 };
                let rnd = rng.range(-1.0, 1.0);
                let along = radius * (even * (1.0 - jitter) + rnd * jitter);
                let ang = phase + m as f32 / count as f32 * std::f32::consts::TAU + rng.range(-3.1, 3.1) * jitter;
                let rad = radius * if count > 1 { (1.0 - jitter) * 0.7 + jitter * rng.f().sqrt() } else { 0.0 };
                let mut pick = rng.f() * total_w;
                let variant = variants
                    .iter()
                    .position(|v| {
                        pick -= v.weight.max(0.0);
                        pick < 0.0
                    })
                    .unwrap_or(variants.len() - 1);
                let v = variants[variant];
                let scale = rng.range(s_lo, s_hi);
                let half = [v.footprint[0] * 0.5 * scale, v.footprint[1] * 0.5 * scale];
                let depth_extra = rng.f() * band;
                let flip = rng.f() < 0.5;
                let yaw_j = rng.range(-1.0, 1.0) * yaw_jitter;
                let rand_yaw = rng.f() * std::f32::consts::TAU;
                let (p, normal, tangent) = match on_span {
                    Some((i, at)) => {
                        let s = spans[i];
                        let at = (at + along).clamp(half[0].min(s.len * 0.5), (s.len - half[0]).max(s.len * 0.5));
                        let p = s.origin + s.tangent * at + s.normal * (offset + depth_extra + if elevated { 0.0 } else { half[1] });
                        (p, s.normal, s.tangent)
                    }
                    None => (c + Vec2::new(ang.cos(), ang.sin()) * rad, Vec2::Y, Vec2::X),
                };
                let yaw = match align {
                    ScatterAlign::WallOut => normal.x.atan2(normal.y),
                    ScatterAlign::RoadTangent => (-tangent.y).atan2(tangent.x) + if flip { std::f32::consts::PI } else { 0.0 },
                    ScatterAlign::RandomYaw => rand_yaw,
                } + yaw_j;
                let rect = Rect::new(p, yaw, [(half[0] - TOUCH).max(0.01), (half[1] - TOUCH).max(0.01)]);
                // Bounds / region.
                let b = self.world.bounds;
                if p.x < b[0] || p.x > b[2] || p.y < b[1] || p.y > b[3] {
                    continue;
                }
                if let Some(g) = region
                    && (p.x < g[0] || p.x > g[2] || p.y < g[1] || p.y > g[3])
                {
                    continue;
                }
                let h = (self.world.height)(p.x, p.y);
                let n = self.normal(p.x, p.y);
                let slope = n.y.clamp(-1.0, 1.0).acos().to_degrees();
                let k = &rule.constraints;
                if k.height_m.is_some_and(|[a, b2]| !(a as f32..=b2 as f32).contains(&h))
                    || k.slope_deg.is_some_and(|[a, b2]| !(a as f32..=b2 as f32).contains(&slope))
                    || !self.layer_ok(rule, h, slope)
                {
                    reject("height_slope_layer", &mut self.rejected);
                    continue;
                }
                if let Some(w) = self.world.water_level {
                    if h < w + 0.05 && !elevated {
                        reject("water", &mut self.rejected);
                        continue;
                    }
                    if let Some(d) = k.avoid_water_m {
                        let d = d as f32;
                        let wet = (0..8).any(|i| {
                            let a = i as f32 * std::f32::consts::FRAC_PI_4;
                            (self.world.height)(p.x + a.cos() * d, p.y + a.sin() * d) < w
                        });
                        if wet {
                            continue;
                        }
                    }
                }
                if let Some(d) = k.avoid_roads_m
                    && rule.anchor != ScatterAnchor::RoadEdge
                    && road_dist(self.world.roads, p) < d as f32 + half[0].min(half[1])
                {
                    continue;
                }
                if rule.anchor == ScatterAnchor::RoadEdge && road_dist(self.world.roads, p) < half[1] * 0.5 {
                    continue; // the edge of one road lies on another road
                }
                if spacing > 0.0 && own.iter().any(|q| q.distance_squared(p) < spacing * spacing) {
                    reject("spacing", &mut self.rejected);
                    continue;
                }
                if !elevated {
                    if buildings.iter().any(|r| r.overlaps(&rect)) {
                        reject("building", &mut self.rejected);
                        continue;
                    }
                    if !rule.overlap_obstacles && obstacles.iter().any(|r| r.overlaps(&rect)) {
                        reject("obstacle", &mut self.rejected);
                        continue;
                    }
                    if self.occupied.near(p, rect.radius()).any(|(r, _)| r.overlaps(&rect)) {
                        reject("occupied", &mut self.rejected);
                        continue;
                    }
                }
                let y = if elevated {
                    // Ground at the wall line below the hanging point.
                    (self.world.height)(p.x - normal.x * offset, p.y - normal.y * offset) + rule.mount_height_m.unwrap_or(2.3) as f32
                } else if rule.ground_snap {
                    // Lowest footprint corner so nothing floats on a slope.
                    let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].map(|(sx, sz)| {
                        let q = p + rect.ax * sx * half[0] + rect.az * sz * half[1];
                        (self.world.height)(q.x, q.y)
                    });
                    corners.into_iter().fold(h, f32::min)
                } else {
                    h
                };
                let mut q = Quat::from_rotation_y(yaw);
                if rule.tilt_to_slope && !elevated {
                    q = Quat::from_rotation_arc(Vec3::Y, n) * q;
                }
                if !elevated {
                    self.occupied.insert(rect, rule_index);
                }
                own.push(p);
                out.push(Instance { variant, pos: [p.x, y, p.y], rotation: q.normalize().to_array(), yaw, scale });
                if out.len() >= max {
                    break;
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desc::ScatterConstraints;

    fn rule(json: serde_json::Value) -> ScatterDesc {
        let mut v = serde_json::json!({"id": "r", "tags": ["x"], "density_per_100m2": 4.0});
        v.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    fn flat(_: f32, _: f32) -> f32 {
        1.0
    }

    fn world<'a>(buildings: &'a [BuildingAnchor], roads: &'a [Polyline]) -> ScatterWorld<'a> {
        ScatterWorld {
            height: &flat,
            bounds: [-50.0, -50.0, 50.0, 50.0],
            water_level: Some(0.0),
            layers: &[],
            buildings,
            roads,
            obstacles: &[],
        }
    }

    const V: [Variant; 2] = [Variant { footprint: [0.6, 0.5], weight: 1.0 }, Variant { footprint: [1.4, 0.4], weight: 2.0 }];

    fn house() -> BuildingAnchor {
        BuildingAnchor { id: "h".into(), center: [3.0, -2.0], yaw: 0.7, half: [3.0, 2.0], door_dir: None }
    }

    #[test]
    fn deterministic_and_seed_sensitive() -> Result<()> {
        let b = [house()];
        let r = rule(serde_json::json!({"anchor": "terrain", "cluster": {"count": 3, "radius_m": 2.0}}));
        let a = Scatterer::new(world(&b, &[])).run(&r, &V, None, 9)?;
        let a2 = Scatterer::new(world(&b, &[])).run(&r, &V, None, 9)?;
        let c = Scatterer::new(world(&b, &[])).run(&r, &V, None, 10)?;
        assert!(a.len() > 50, "{}", a.len());
        assert_eq!(a, a2);
        assert_ne!(a, c);
        Ok(())
    }

    #[test]
    fn spacing_and_no_overlap() -> Result<()> {
        let b = [house()];
        let r = rule(serde_json::json!({"min_spacing_m": 3.0, "density_per_100m2": 20.0}));
        let mut s = Scatterer::new(world(&b, &[]));
        let a = s.run(&r, &V, None, 1)?;
        assert!(a.len() > 100);
        for (i, p) in a.iter().enumerate() {
            for q in &a[i + 1..] {
                let d = Vec2::new(p.pos[0] - q.pos[0], p.pos[2] - q.pos[2]).length();
                assert!(d >= 3.0 - 1e-4, "spacing {d}");
            }
            // Never inside the house.
            let hr = Rect::new(b[0].center.into(), b[0].yaw, b[0].half);
            let v = V[p.variant];
            let pr = Rect::new(Vec2::new(p.pos[0], p.pos[2]), p.yaw, [v.footprint[0] * 0.5 - 0.03, v.footprint[1] * 0.5 - 0.03]);
            assert!(!hr.overlaps(&pr));
        }
        // A second rule avoids the first rule's footprints.
        let r2 = rule(serde_json::json!({"id": "r2", "density_per_100m2": 20.0}));
        let b2 = s.run(&r2, &V, None, 1)?;
        for p in &b2 {
            let pr = Rect::new(Vec2::new(p.pos[0], p.pos[2]), p.yaw, [V[p.variant].footprint[0] * 0.5 - 0.03, V[p.variant].footprint[1] * 0.5 - 0.03]);
            for q in &a {
                let qr = Rect::new(Vec2::new(q.pos[0], q.pos[2]), q.yaw, [V[q.variant].footprint[0] * 0.5 - 0.03, V[q.variant].footprint[1] * 0.5 - 0.03]);
                assert!(!pr.overlaps(&qr));
            }
        }
        Ok(())
    }

    #[test]
    fn wall_out_faces_away_and_touches_the_wall() -> Result<()> {
        let b = [house()];
        let roads = [Polyline { points: vec![[-20.0, 10.0], [20.0, 10.0]], half_width: 1.5 }];
        let r = rule(serde_json::json!({"anchor": "building_wall", "density_per_100m2": 60.0, "offset_m": 0.1}));
        let a = Scatterer::new(world(&b, &roads)).run(&r, &V, None, 3)?;
        assert!(a.len() > 5, "{}", a.len());
        let hr = Rect::new(b[0].center.into(), b[0].yaw, b[0].half);
        for p in &a {
            let pos = Vec2::new(p.pos[0], p.pos[2]);
            let fwd = Vec2::new(p.yaw.sin(), p.yaw.cos());
            let back = pos - fwd * (V[p.variant].footprint[1] * 0.5 * p.scale);
            // The back edge sits offset_m outside the wall, facing out.
            let local = Vec2::new((back - hr.c).dot(hr.ax), (back - hr.c).dot(hr.az));
            let out_dist = (local.x.abs() - hr.h.x).max(local.y.abs() - hr.h.y);
            assert!((out_dist - 0.1).abs() < 0.12, "back edge {out_dist} m from the wall");
            assert!((pos - hr.c).dot(fwd) > 0.0, "faces away from the building");
        }
        // Door anchor: only the side facing the road (the +Z side, at yaw 0.3, is nearest z=10).
        let b = [BuildingAnchor { yaw: 0.3, ..house() }];
        let hr = Rect::new(b[0].center.into(), b[0].yaw, b[0].half);
        let d = rule(serde_json::json!({"anchor": "building_door", "density_per_100m2": 200.0}));
        let a = Scatterer::new(world(&b, &roads)).run(&d, &V, None, 3)?;
        assert!(!a.is_empty());
        for p in &a {
            let fwd = Vec2::new(p.yaw.sin(), p.yaw.cos());
            assert!(fwd.dot(hr.az) > 0.95, "door items face the door side");
            let along = (Vec2::new(p.pos[0], p.pos[2]) - hr.c).dot(hr.ax).abs();
            assert!(along >= 0.89, "door opening stays free ({along})");
        }
        Ok(())
    }

    #[test]
    fn density_map_modulates_and_regular_step_fills_road_edges() -> Result<()> {
        let map = DensityMap { width: 2, height: 1, values: vec![255, 0], rect: [-50.0, -50.0, 50.0, 50.0] };
        let r = rule(serde_json::json!({"density_per_100m2": 2.0}));
        let full = Scatterer::new(world(&[], &[])).run(&r, &V, None, 5)?;
        let masked = Scatterer::new(world(&[], &[])).run(&r, &V, Some(&map), 5)?;
        assert!(masked.iter().all(|p| p.pos[0] < 25.0), "black half of the map stays empty");
        let ratio = masked.len() as f32 / full.len() as f32;
        assert!((0.3..0.62).contains(&ratio), "ratio {ratio}");
        let roads = [Polyline { points: vec![[-20.0, 0.0], [20.0, 0.0]], half_width: 2.0 }];
        let f = rule(serde_json::json!({"anchor": "road_edge", "step_m": 2.0, "offset_m": 0.3, "yaw_jitter_deg": 0.0}));
        let fence = [Variant { footprint: [2.0, 0.15], weight: 1.0 }];
        let a = Scatterer::new(world(&[], &roads)).run(&f, &fence, None, 5)?;
        assert_eq!(a.len(), 40);
        for p in &a {
            assert!((p.pos[2].abs() - (2.0 + 0.3 + 0.075)).abs() < 1e-3);
            assert!(p.yaw.cos().abs() > 0.99, "fence runs along the road");
        }
        let _ = ScatterConstraints::default();
        Ok(())
    }
}
