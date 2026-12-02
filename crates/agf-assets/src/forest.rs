//! World-scale forest (P-14, docs/08 §8.3n): one rule evaluation drives all three distance tiers.
//!
//! A world's `forest` section names biomes (species mix, altitude / slope / moisture windows,
//! spacing) plus a large-scale coverage noise with ragged edges and clearings, and exclusion
//! zones (roads with field bands, water with a meadow corridor, authored patches and explicit
//! rects, each with a hard clear distance and a noisy ramp). [`ForestField::evaluate`] turns that
//! into one value per ground point: forest density in `[0, 1]`, the biome mixture and a stand
//! tone. The field is baked once per terrain grid ([`ForestField::bake`]) into an RGBA8 mask
//! that the terrain shader reads for the far canopy, and the near / impostor tiers place trees
//! from the same mask ([`tile_trees`]), so every tier agrees on where the forest is.
//!
//! Tree placement is a jittered grid in world cells with a deterministic per-cell hash, thinned by
//! density and by a neighbour rule that only looks at other cells' pure candidates: a tile's trees
//! depend only on the tile key and the inputs, never on which other tiles were generated.
//! Nothing here knows a scene: roads, rects and heights come from the caller.
use agf_geom::Polyline;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most biomes a forest may define (the mask stores the mixture in three channels).
pub const MAX_BIOMES: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForestDesc {
    /// Seed mixed with the terrain seed (default: the terrain seed alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    pub biomes: Vec<BiomeDesc>,
    #[serde(default)]
    pub coverage: CoverageDesc,
    #[serde(default)]
    pub exclude: ExcludeDesc,
    #[serde(default)]
    pub tiers: TiersDesc,
    #[serde(default)]
    pub canopy: CanopyDesc,
}

/// One forest type. Its weight at a point is the product of its altitude, slope and moisture
/// windows (soft edges) and `density`; several biomes mix by weight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeDesc {
    pub id: String,
    /// Tree species id (world `trees.species` or a preset) -> pick weight.
    pub species: BTreeMap<String, f64>,
    /// Species that take over toward the forest edge (density below `edge_below`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edge_species: BTreeMap<String, f64>,
    #[serde(default = "d_edge_below")]
    pub edge_below: f64,
    /// Altitude window `[lo, hi]` (m); soft over `height_blend_m` on both sides, with a noisy line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<[f64; 2]>,
    #[serde(default = "d_height_blend")]
    pub height_blend_m: f64,
    /// Slope (deg): full weight up to `[0]`, none from `[1]`. Default `[28, 40]`.
    #[serde(default = "d_slope")]
    pub slope_deg: [f64; 2],
    /// Moisture window `[lo, hi]` in `[0, 1]` (1 = at the water), soft over 0.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moisture: Option<[f64; 2]>,
    #[serde(default = "d_one")]
    pub density: f64,
    /// Mean distance between trees in a full-density core (m).
    #[serde(default = "d_spacing")]
    pub spacing_m: f64,
    #[serde(default = "d_scale")]
    pub scale: [f64; 2],
}

/// Large-scale coverage: forest where `fbm(p) + edge noise` exceeds `threshold`, minus clearings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CoverageDesc {
    pub frequency_per_km: f64,
    pub octaves: u32,
    /// Lower = more forest. Fbm values are roughly in `[0.2, 0.8]`.
    pub threshold: f64,
    pub softness: f64,
    /// Ragged edges: higher-frequency noise added before the threshold.
    pub edge_frequency_per_km: f64,
    pub edge_strength: f64,
    /// Small meadows inside the forest.
    pub clearing_frequency_per_km: f64,
    pub clearing_threshold: f64,
    pub clearing_softness: f64,
    /// Stand tone (`mask.a`) frequency: neighbouring stands differ in brightness / hue.
    pub tone_frequency_per_km: f64,
}
impl Default for CoverageDesc {
    fn default() -> Self {
        Self {
            frequency_per_km: 0.9,
            octaves: 4,
            threshold: 0.42,
            softness: 0.06,
            edge_frequency_per_km: 9.0,
            edge_strength: 0.16,
            clearing_frequency_per_km: 5.0,
            clearing_threshold: 0.74,
            clearing_softness: 0.05,
            tone_frequency_per_km: 3.0,
        }
    }
}

/// Exclusion zones: each has a hard clear distance (no trees, no canopy) and a ramp over which
/// density recovers; ramp ends are jittered by `ragged_m` so edges are not straight offsets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExcludeDesc {
    pub roads_m: f64,
    /// Open fields along roads (ramp beyond `roads_m`).
    pub fields_m: f64,
    pub water_m: f64,
    /// Meadow corridor along shores and rivers (ramp beyond `water_m`).
    pub meadow_m: f64,
    /// Authored patches (`patches[].rect_m`): clear margin and ramp outside the rect.
    pub patch_margin_m: f64,
    pub patch_ramp_m: f64,
    /// Extra rects `[min_x, min_z, max_x, max_z]` kept clear, with `rect_ramp_m`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rects: Vec<[f64; 4]>,
    pub rect_ramp_m: f64,
    pub ragged_m: f64,
    /// Distance over which moisture falls from 1 at the water to ~0.
    pub moisture_range_m: f64,
}
impl Default for ExcludeDesc {
    fn default() -> Self {
        Self {
            roads_m: 5.0,
            fields_m: 30.0,
            water_m: 6.0,
            meadow_m: 35.0,
            patch_margin_m: 10.0,
            patch_ramp_m: 70.0,
            rects: Vec::new(),
            rect_ramp_m: 20.0,
            ragged_m: 12.0,
            moisture_range_m: 250.0,
        }
    }
}

/// Distance tiers (m from the camera): full trees (near tiles, mesh LOD chain), instanced
/// impostors to `impostor_m` (dithered out over the last `fade_m`), terrain canopy beyond.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TiersDesc {
    pub tile_m: f64,
    pub near_m: f64,
    pub impostor_m: f64,
    pub fade_m: f64,
    /// Impostor tier trees cast into the shadow cascades.
    pub impostor_shadows: bool,
}
impl Default for TiersDesc {
    fn default() -> Self {
        Self { tile_m: 64.0, near_m: 90.0, impostor_m: 650.0, fade_m: 180.0, impostor_shadows: true }
    }
}

/// Far tier: a canopy layer on the terrain (baked top-down tiles from the biome's trees, a raised
/// shell, parallax).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CanopyDesc {
    /// Shell height over full-density forest; `None` = 0.8 x the tallest biome tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    /// Baked canopy tile side (m) and texel size (m).
    pub tile_m: f64,
    pub texel_m: f64,
    /// Parallax depth as a fraction of the crown layer depth (0 = off).
    pub parallax: f64,
}
impl Default for CanopyDesc {
    fn default() -> Self {
        Self { height_m: None, tile_m: 48.0, texel_m: 0.125, parallax: 1.0 }
    }
}

fn d_one() -> f64 {
    1.0
}
fn d_edge_below() -> f64 {
    0.5
}
fn d_height_blend() -> f64 {
    40.0
}
fn d_slope() -> [f64; 2] {
    [28.0, 40.0]
}
fn d_spacing() -> f64 {
    6.0
}
fn d_scale() -> [f64; 2] {
    [0.85, 1.15]
}

impl ForestDesc {
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.biomes.is_empty(), "forest.biomes must not be empty");
        ensure!(self.biomes.len() <= MAX_BIOMES, "forest.biomes: at most {MAX_BIOMES}");
        for b in &self.biomes {
            ensure!(!b.species.is_empty(), "forest biome `{}`: species must not be empty", b.id);
            ensure!(
                b.species.values().chain(b.edge_species.values()).all(|w| w.is_finite() && *w >= 0.0),
                "forest biome `{}`: species weights must be finite and non-negative",
                b.id
            );
            ensure!(b.spacing_m.is_finite() && b.spacing_m >= 1.0, "forest biome `{}`: spacing_m must be >= 1", b.id);
            ensure!(b.scale[0] > 0.0 && b.scale[0] <= b.scale[1], "forest biome `{}`: scale must be 0 < lo <= hi", b.id);
            ensure!(b.slope_deg[0] < b.slope_deg[1], "forest biome `{}`: slope_deg must be increasing", b.id);
            if let Some([a, c]) = b.height_m {
                ensure!(a < c, "forest biome `{}`: height_m must be increasing", b.id);
            }
            ensure!(b.density.is_finite() && b.density >= 0.0, "forest biome `{}`: density must be >= 0", b.id);
        }
        let t = &self.tiers;
        ensure!(t.tile_m >= 16.0, "forest.tiers.tile_m must be >= 16");
        ensure!(0.0 <= t.near_m && t.near_m < t.impostor_m, "forest.tiers: need 0 <= near_m < impostor_m");
        ensure!(t.fade_m >= 0.0 && t.fade_m < t.impostor_m - t.near_m, "forest.tiers.fade_m must fit between near_m and impostor_m");
        let c = &self.canopy;
        ensure!(c.tile_m >= 4.0 && c.texel_m > 0.01 && c.tile_m / c.texel_m <= 2048.0, "forest.canopy: tile_m >= 4 and tile_m / texel_m <= 2048");
        ensure!(self.coverage.octaves >= 1 && self.coverage.octaves <= 8, "forest.coverage.octaves must be 1..=8");
        Ok(())
    }

    /// Smallest core spacing over all biomes (the placement grid cell).
    pub fn min_spacing(&self) -> f32 {
        self.biomes.iter().map(|b| b.spacing_m as f32).fold(f32::INFINITY, f32::min)
    }
}

// ---------------------------------------------------------------------------------------------
// Noise (CPU, deterministic, f32)
// ---------------------------------------------------------------------------------------------

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn hash2(seed: u32, ix: i32, iz: i32) -> u32 {
    hash_u32(seed ^ hash_u32((ix as u32).wrapping_mul(0x9e37_79b9) ^ hash_u32(iz as u32 ^ 0x85eb_ca6b)))
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn value_noise(seed: u32, x: f32, z: f32) -> f32 {
    let (fx, fz) = (x.floor(), z.floor());
    let (ix, iz) = (fx as i32, fz as i32);
    let (tx, tz) = (x - fx, z - fz);
    let q = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (ux, uz) = (q(tx), q(tz));
    let v = |dx: i32, dz: i32| unit(hash2(seed, ix + dx, iz + dz));
    let a = v(0, 0) + (v(1, 0) - v(0, 0)) * ux;
    let b = v(0, 1) + (v(1, 1) - v(0, 1)) * ux;
    a + (b - a) * uz
}

/// Fbm in `[0, 1]` (mean ~0.5), rotated per octave.
fn fbm(seed: u32, x: f32, z: f32, octaves: u32) -> f32 {
    let (mut px, mut pz) = (x, z);
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    for o in 0..octaves {
        sum += value_noise(seed.wrapping_add(o.wrapping_mul(0x632b_e5ab)), px, pz) * amp;
        norm += amp;
        amp *= 0.5;
        let (rx, rz) = (0.8 * px - 0.6 * pz, 0.6 * px + 0.8 * pz);
        px = rx * 2.03 + 17.1;
        pz = rz * 2.03 - 9.7;
    }
    sum / norm
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Soft window: 1 inside `[lo, hi]`, 0 beyond `blend` outside it.
fn window(v: f32, lo: f32, hi: f32, blend: f32) -> f32 {
    smoothstep(lo - blend, lo, v) * (1.0 - smoothstep(hi, hi + blend, v))
}

fn seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (abx, abz) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * abx + (p[1] - a[1]) * abz) / (abx * abx + abz * abz).max(1e-9)).clamp(0.0, 1.0);
    ((p[0] - a[0] - abx * t).powi(2) + (p[1] - a[1] - abz * t).powi(2)).sqrt()
}

/// Distance from `p` to the edge of the nearest road surface (0 on a road).
pub fn road_distance(roads: &[Polyline], p: [f32; 2]) -> f32 {
    roads
        .iter()
        .flat_map(|r| r.points.windows(2).map(move |w| (seg_dist(p, w[0], w[1]) - r.half_width).max(0.0)))
        .fold(f32::INFINITY, f32::min)
}

fn rect_distance(r: [f32; 4], p: [f32; 2]) -> f32 {
    let dx = (r[0] - p[0]).max(p[0] - r[2]).max(0.0);
    let dz = (r[1] - p[1]).max(p[1] - r[3]).max(0.0);
    (dx * dx + dz * dz).sqrt()
}

// ---------------------------------------------------------------------------------------------
// Field
// ---------------------------------------------------------------------------------------------

/// An XZ rect kept clear of forest: none within `margin_m` outside it, full density after `ramp_m`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClearRect {
    pub rect: [f32; 4],
    pub margin_m: f32,
    pub ramp_m: f32,
}

/// The forest rules bound to one world's roads, clear rects and water level.
pub struct ForestField<'a> {
    pub desc: &'a ForestDesc,
    pub seed: u32,
    pub water_level: f32,
    pub roads: &'a [Polyline],
    pub clear: Vec<ClearRect>,
}

/// One evaluated point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForestSample {
    pub density: f32,
    /// Biome mixture (sums to 1 where any biome applies).
    pub biomes: [f32; MAX_BIOMES],
    /// Stand tone in `[0, 1]`.
    pub tone: f32,
}

impl<'a> ForestField<'a> {
    /// `patch_rects` are the authored patches; `world_seed` is the terrain seed.
    pub fn new(desc: &'a ForestDesc, world_seed: u64, water_level: f32, roads: &'a [Polyline], patch_rects: &[[f32; 4]]) -> Self {
        let e = &desc.exclude;
        let mut clear: Vec<ClearRect> =
            patch_rects.iter().map(|r| ClearRect { rect: *r, margin_m: e.patch_margin_m as f32, ramp_m: e.patch_ramp_m as f32 }).collect();
        clear.extend(e.rects.iter().map(|r| ClearRect { rect: r.map(|v| v as f32), margin_m: 0.0, ramp_m: e.rect_ramp_m as f32 }));
        let s = desc.seed.unwrap_or(0) ^ world_seed.rotate_left(29) ^ 0xF0_4E57;
        Self { desc, seed: (s ^ (s >> 32)) as u32, water_level, roads, clear }
    }

    fn noise_seed(&self, k: u32) -> u32 {
        hash_u32(self.seed ^ k.wrapping_mul(0x27d4_eb2f))
    }

    /// Jitter (m) applied to exclusion distances so clearing edges are ragged.
    fn ragged(&self, x: f32, z: f32) -> f32 {
        let r = self.desc.exclude.ragged_m as f32;
        if r <= 0.0 {
            return 0.0;
        }
        (fbm(self.noise_seed(7), x / 40.0, z / 40.0, 3) - 0.5) * 2.0 * r
    }

    /// Product of the exclusion ramps at `(x, z)` given its distance to water (0 inside a hard
    /// clear distance).
    pub fn exclusion(&self, x: f32, z: f32, water_dist: f32) -> f32 {
        let e = &self.desc.exclude;
        let jit = self.ragged(x, z);
        let ramp = |d: f32, clear: f32, len: f32| -> f32 {
            if d < clear {
                0.0
            } else if len <= 0.0 {
                1.0
            } else {
                smoothstep(clear, clear + len, d + jit)
            }
        };
        let mut f = 1.0;
        if !self.roads.is_empty() {
            f *= ramp(road_distance(self.roads, [x, z]), e.roads_m as f32, e.fields_m as f32);
        }
        if water_dist.is_finite() {
            f *= ramp(water_dist, e.water_m as f32, e.meadow_m as f32);
        }
        for c in &self.clear {
            if f <= 0.0 {
                break;
            }
            f *= ramp(rect_distance(c.rect, [x, z]), c.margin_m, c.ramp_m);
        }
        f
    }

    /// Hard exclusions at a tree position: under water, on a road (within `roads_m`), within a
    /// clear rect's margin.
    pub fn hard_excluded(&self, x: f32, z: f32, ground: f32) -> bool {
        let e = &self.desc.exclude;
        ground < self.water_level + 0.3
            || (!self.roads.is_empty() && road_distance(self.roads, [x, z]) < e.roads_m as f32)
            || self.clear.iter().any(|c| rect_distance(c.rect, [x, z]) < c.margin_m || inside(c.rect, x, z))
    }

    /// Coverage noise (forest masses, ragged edges, clearings) in `[0, 1]`.
    pub fn coverage(&self, x: f32, z: f32) -> f32 {
        let c = &self.desc.coverage;
        let (xk, zk) = (x / 1000.0, z / 1000.0);
        let f = c.frequency_per_km as f32;
        let base = fbm(self.noise_seed(1), xk * f, zk * f, c.octaves);
        let ef = c.edge_frequency_per_km as f32;
        let edge = (fbm(self.noise_seed(2), xk * ef, zk * ef, 3) - 0.5) * c.edge_strength as f32;
        let th = c.threshold as f32;
        let s = c.softness as f32;
        let mut v = smoothstep(th - s, th + s, base + edge);
        if c.clearing_frequency_per_km > 0.0 {
            let cf = c.clearing_frequency_per_km as f32;
            let cl = fbm(self.noise_seed(3), xk * cf, zk * cf, 3);
            let ct = c.clearing_threshold as f32;
            let cs = c.clearing_softness as f32;
            v *= 1.0 - smoothstep(ct - cs, ct + cs, cl);
        }
        v
    }

    pub fn tone(&self, x: f32, z: f32) -> f32 {
        let f = self.desc.coverage.tone_frequency_per_km as f32 / 1000.0;
        smoothstep(0.25, 0.75, fbm(self.noise_seed(4), x * f, z * f, 3))
    }

    /// Moisture in `[0, 1]`: 1 at the water, falling over `moisture_range_m`, with noise.
    pub fn moisture(&self, x: f32, z: f32, water_dist: f32) -> f32 {
        let r = self.desc.exclude.moisture_range_m as f32;
        let near = if water_dist.is_finite() { (-water_dist / r.max(1.0)).exp() } else { 0.0 };
        (near + (fbm(self.noise_seed(5), x / 600.0, z / 600.0, 3) - 0.5) * 0.5).clamp(0.0, 1.0)
    }

    /// Biome weights (each in `[0, density]`) at a point.
    pub fn biome_weights(&self, x: f32, z: f32, height: f32, slope_deg: f32, moisture: f32) -> [f32; MAX_BIOMES] {
        let mut w = [0.0; MAX_BIOMES];
        for (i, b) in self.desc.biomes.iter().enumerate() {
            let mut v = b.density as f32;
            if let Some([lo, hi]) = b.height_m {
                let bl = b.height_blend_m as f32;
                // A noisy line so altitude limits (treeline) are not contour lines.
                let jit = (fbm(self.noise_seed(10 + i as u32), x / 180.0, z / 180.0, 3) - 0.5) * 1.6 * bl;
                v *= window(height + jit, lo as f32, hi as f32, bl.max(1.0));
            }
            v *= 1.0 - smoothstep(b.slope_deg[0] as f32, b.slope_deg[1] as f32, slope_deg);
            if let Some([lo, hi]) = b.moisture {
                v *= window(moisture, lo as f32, hi as f32, 0.1);
            }
            w[i] = v.max(0.0);
        }
        w
    }

    /// Full evaluation at a point with known ground height, slope and distance to water.
    pub fn evaluate(&self, x: f32, z: f32, height: f32, slope_deg: f32, water_dist: f32) -> ForestSample {
        let tone = self.tone(x, z);
        if height < self.water_level {
            return ForestSample { density: 0.0, biomes: [1.0, 0.0, 0.0], tone };
        }
        let excl = self.exclusion(x, z, water_dist);
        let w = self.biome_weights(x, z, height, slope_deg, self.moisture(x, z, water_dist));
        let total: f32 = w.iter().sum();
        let biomes = if total > 1e-5 { w.map(|v| v / total) } else { [1.0, 0.0, 0.0] };
        let density = if excl <= 0.0 || total <= 0.0 { 0.0 } else { (total.min(1.0) * excl * self.coverage(x, z)).clamp(0.0, 1.0) };
        ForestSample { density, biomes, tone }
    }

    /// Bake the field over a square height grid (`heights` row-major, +X along a row) into a
    /// mask with one texel per height sample.
    pub fn bake(&self, origin: [f32; 2], size_m: f32, resolution: u32, heights: &[f32]) -> ForestMask {
        let res = resolution as usize;
        assert_eq!(heights.len(), res * res, "forest bake: height grid size");
        let cell = size_m / (resolution - 1) as f32;
        let water = water_distance(heights, res, cell, self.water_level);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let rows_per = res.div_ceil(threads);
        let mut texels = vec![[0u8; 4]; res * res];
        std::thread::scope(|s| {
            for (chunk_i, chunk) in texels.chunks_mut(rows_per * res).enumerate() {
                let water = &water;
                s.spawn(move || {
                    for (k, t) in chunk.iter_mut().enumerate() {
                        let i = chunk_i * rows_per * res + k;
                        let (ix, iz) = (i % res, i / res);
                        let h = heights[i];
                        let at = |dx: i64, dz: i64| {
                            let x = (ix as i64 + dx).clamp(0, res as i64 - 1) as usize;
                            let z = (iz as i64 + dz).clamp(0, res as i64 - 1) as usize;
                            heights[z * res + x]
                        };
                        let gx = (at(1, 0) - at(-1, 0)) / (2.0 * cell);
                        let gz = (at(0, 1) - at(0, -1)) / (2.0 * cell);
                        let slope = (gx * gx + gz * gz).sqrt().atan().to_degrees();
                        let (x, z) = (origin[0] + ix as f32 * cell, origin[1] + iz as f32 * cell);
                        let s = self.evaluate(x, z, h, slope, water[i]);
                        *t = pack(s);
                    }
                });
            }
        });
        ForestMask { origin, size_m, resolution, texels }
    }
}

fn inside(r: [f32; 4], x: f32, z: f32) -> bool {
    x >= r[0] && x <= r[2] && z >= r[1] && z <= r[3]
}

fn pack(s: ForestSample) -> [u8; 4] {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [q(s.density), q(s.biomes[1]), q(s.biomes[2]), q(s.tone)]
}

/// Euclidean-ish distance (m) from each grid sample to the nearest sample below `level`
/// (two-pass 3-4 chamfer); infinity everywhere when no sample is under water.
pub fn water_distance(heights: &[f32], res: usize, cell: f32, level: f32) -> Vec<f32> {
    let mut d: Vec<f32> = heights.iter().map(|&h| if h < level { 0.0 } else { f32::INFINITY }).collect();
    if d.iter().all(|v| v.is_infinite()) {
        return d;
    }
    let (a, b) = (cell, cell * std::f32::consts::SQRT_2);
    for z in 0..res {
        for x in 0..res {
            let i = z * res + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + a);
            }
            if z > 0 {
                v = v.min(d[i - res] + a);
                if x > 0 {
                    v = v.min(d[i - res - 1] + b);
                }
                if x + 1 < res {
                    v = v.min(d[i - res + 1] + b);
                }
            }
            d[i] = v;
        }
    }
    for z in (0..res).rev() {
        for x in (0..res).rev() {
            let i = z * res + x;
            let mut v = d[i];
            if x + 1 < res {
                v = v.min(d[i + 1] + a);
            }
            if z + 1 < res {
                v = v.min(d[i + res] + a);
                if x + 1 < res {
                    v = v.min(d[i + res + 1] + b);
                }
                if x > 0 {
                    v = v.min(d[i + res - 1] + b);
                }
            }
            d[i] = v;
        }
    }
    d
}

/// Baked field over a square grid: RGBA8 = density, biome 1 weight, biome 2 weight, tone
/// (biome 0 = the rest). Uploaded as the terrain's canopy mask and sampled for tree placement.
#[derive(Debug, Clone, PartialEq)]
pub struct ForestMask {
    pub origin: [f32; 2],
    pub size_m: f32,
    pub resolution: u32,
    pub texels: Vec<[u8; 4]>,
}

impl ForestMask {
    pub fn contains(&self, x: f32, z: f32) -> bool {
        inside([self.origin[0], self.origin[1], self.origin[0] + self.size_m, self.origin[1] + self.size_m], x, z)
    }

    /// Bilinear sample (same texel convention as the terrain heights: texel `i` at
    /// `origin + i * cell`); `None` outside the grid.
    pub fn sample(&self, x: f32, z: f32) -> Option<[f32; 4]> {
        if !self.contains(x, z) {
            return None;
        }
        let n = self.resolution as usize;
        let span = (self.resolution - 1) as f32;
        let gx = ((x - self.origin[0]) / self.size_m * span).clamp(0.0, span);
        let gz = ((z - self.origin[1]) / self.size_m * span).clamp(0.0, span);
        let (x0, z0) = ((gx as usize).min(n - 2), (gz as usize).min(n - 2));
        let (u, v) = (gx - x0 as f32, gz - z0 as f32);
        let t = |x: usize, z: usize| self.texels[z * n + x].map(|c| c as f32 / 255.0);
        let (a, b, c, d) = (t(x0, z0), t(x0 + 1, z0), t(x0, z0 + 1), t(x0 + 1, z0 + 1));
        Some(std::array::from_fn(|k| {
            let top = a[k] + (b[k] - a[k]) * u;
            let bot = c[k] + (d[k] - c[k]) * u;
            top + (bot - top) * v
        }))
    }

    /// Mean density over the whole grid (reports).
    pub fn mean_density(&self) -> f32 {
        self.texels.iter().map(|t| t[0] as f32 / 255.0).sum::<f32>() / self.texels.len().max(1) as f32
    }
}

// ---------------------------------------------------------------------------------------------
// Tree placement
// ---------------------------------------------------------------------------------------------

/// One species of a biome: its drawable groups (one per variant) and pick weight.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeciesPick {
    pub groups: Vec<u32>,
    pub weight: f32,
}

/// A biome's resolved species tables.
#[derive(Debug, Clone, PartialEq)]
pub struct BiomePicks {
    pub spacing_m: f32,
    pub scale: [f32; 2],
    pub edge_below: f32,
    pub trees: Vec<SpeciesPick>,
    pub edge: Vec<SpeciesPick>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForestTree {
    pub group: u32,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
    /// Stand tone (from the mask) and per-tree jitter, both in `[0, 1]` (see [`tree_tint`]).
    pub tone: f32,
    pub jitter: f32,
}

/// Instance tint shared by the placed trees and the canopy bake, so both tiers have the same
/// colour distribution. Stands differ by `tone`, trees by `jitter`.
pub fn tree_tint(jitter: f32, tone: f32) -> [f32; 3] {
    let b = 0.9 + 0.2 * tone;
    let warm = (tone - 0.5) * 0.08;
    [(0.86 + jitter * 0.2) * b * (1.0 + warm), (0.9 + jitter * 0.16) * b, (0.86 + jitter * 0.14) * b * (1.0 - warm)]
}

/// Tile key containing world point `(x, z)`.
pub fn tile_of(tile_m: f32, x: f32, z: f32) -> [i32; 2] {
    [(x / tile_m).floor() as i32, (z / tile_m).floor() as i32]
}

/// Inputs to tree placement: the field (exact exclusions), the baked mask(s) as a sampler, the
/// ground height, and the per-biome species tables.
pub struct Placement<'a> {
    pub field: &'a ForestField<'a>,
    pub picks: &'a [BiomePicks],
    pub mask: &'a dyn Fn(f32, f32) -> Option<[f32; 4]>,
    pub ground: &'a dyn Fn(f32, f32) -> f32,
}

struct Candidate {
    x: f32,
    z: f32,
    priority: u32,
    biome: usize,
    keep: bool,
    m: [f32; 4],
}

impl Placement<'_> {
    fn cell_m(&self) -> f32 {
        self.field.desc.min_spacing() * 0.8
    }

    /// The pure candidate of grid cell `(gx, gz)` (independent of any tile).
    fn candidate(&self, gx: i32, gz: i32) -> Option<Candidate> {
        let cell = self.cell_m();
        let h = hash2(self.field.seed ^ 0x7A3E_11C5, gx, gz);
        let r = |k: u32| unit(hash_u32(h ^ k.wrapping_mul(0x9e37_79b9)));
        let x = (gx as f32 + 0.1 + 0.8 * r(1)) * cell;
        let z = (gz as f32 + 0.1 + 0.8 * r(2)) * cell;
        let m = (self.mask)(x, z)?;
        if m[0] <= 0.0 {
            return None;
        }
        let w = [(1.0 - m[1] - m[2]).max(0.0), m[1], m[2]];
        let mut pick = r(3) * w.iter().sum::<f32>();
        let n = self.picks.len().min(MAX_BIOMES);
        let biome = (0..n).find(|&i| {
            pick -= w[i];
            pick < 0.0
        })?;
        let sp = self.picks[biome].spacing_m;
        let keep = r(4) < m[0] * (cell / sp).powi(2);
        Some(Candidate { x, z, priority: h, biome, keep, m })
    }

    /// Trees of tile `key` (side `tile_m`), deterministic per key.
    pub fn tile_trees(&self, key: [i32; 2]) -> Vec<ForestTree> {
        let tile_m = self.field.desc.tiers.tile_m as f32;
        let cell = self.cell_m();
        let (x0, z0) = (key[0] as f32 * tile_m, key[1] as f32 * tile_m);
        let g0 = [(x0 / cell).floor() as i32, (z0 / cell).floor() as i32];
        let g1 = [((x0 + tile_m) / cell).ceil() as i32, ((z0 + tile_m) / cell).ceil() as i32];
        let mut out = Vec::new();
        for gz in g0[1]..g1[1] {
            for gx in g0[0]..g1[0] {
                let Some(c) = self.candidate(gx, gz) else { continue };
                if !c.keep || c.x < x0 || c.x >= x0 + tile_m || c.z < z0 || c.z >= z0 + tile_m {
                    continue;
                }
                // Neighbour rule: a kept candidate within 0.55 x spacing with a higher priority wins.
                let min_d = self.picks[c.biome].spacing_m * 0.55;
                let reach = (min_d / cell).ceil() as i32;
                let blocked = (-reach..=reach).any(|dz| {
                    (-reach..=reach).any(|dx| {
                        (dx, dz) != (0, 0)
                            && self.candidate(gx + dx, gz + dz).is_some_and(|o| {
                                o.keep && o.priority > c.priority && (o.x - c.x).powi(2) + (o.z - c.z).powi(2) < min_d * min_d
                            })
                    })
                });
                if blocked {
                    continue;
                }
                let ground = (self.ground)(c.x, c.z);
                if self.field.hard_excluded(c.x, c.z, ground) {
                    continue;
                }
                let h = c.priority;
                let r = |k: u32| unit(hash_u32(h ^ k.wrapping_mul(0x85eb_ca6b)));
                let bp = &self.picks[c.biome];
                let edge = !bp.edge.is_empty() && c.m[0] < bp.edge_below && r(5) < 1.0 - c.m[0] / bp.edge_below.max(1e-3);
                let table = if edge { &bp.edge } else { &bp.trees };
                let total: f32 = table.iter().map(|s| s.weight.max(0.0)).sum();
                if total <= 0.0 {
                    continue;
                }
                let mut pick = r(6) * total;
                let sp = table.iter().find(|s| {
                    pick -= s.weight.max(0.0);
                    pick < 0.0
                });
                let Some(sp) = sp.or(table.last()) else { continue };
                if sp.groups.is_empty() {
                    continue;
                }
                let group = sp.groups[((r(7) * sp.groups.len() as f32) as usize).min(sp.groups.len() - 1)];
                // Edge trees and thin stands run a little smaller.
                let s = bp.scale[0] + (bp.scale[1] - bp.scale[0]) * r(8);
                let scale = s * (0.85 + 0.15 * c.m[0].clamp(0.0, 1.0));
                out.push(ForestTree { group, pos: [c.x, ground, c.z], yaw: r(9) * std::f32::consts::TAU, scale, tone: c.m[3], jitter: r(10) });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc() -> ForestDesc {
        serde_json::from_value(serde_json::json!({
            "biomes": [
                {"id": "valley", "species": {"oak": 2.0, "maple": 1.0}, "edge_species": {"birch": 1.0}, "height_m": [0.5, 60], "spacing_m": 6},
                {"id": "high", "species": {"pine": 1.0}, "height_m": [60, 140], "spacing_m": 5}
            ]
        }))
        .unwrap()
    }

    /// Valley sloping up along +X: 0 m at x = -200 to 160 m at x = 600; water below 0.
    fn height(x: f32, _z: f32) -> f32 {
        (x + 200.0) * 0.2 - 4.0
    }

    fn grid(origin: [f32; 2], size: f32, res: u32) -> Vec<f32> {
        let cell = size / (res - 1) as f32;
        (0..res * res).map(|i| height(origin[0] + (i % res) as f32 * cell, origin[1] + (i / res) as f32 * cell)).collect()
    }

    fn picks() -> Vec<BiomePicks> {
        vec![
            BiomePicks {
                spacing_m: 6.0,
                scale: [0.9, 1.1],
                edge_below: 0.5,
                trees: vec![SpeciesPick { groups: vec![0, 1], weight: 2.0 }, SpeciesPick { groups: vec![2], weight: 1.0 }],
                edge: vec![SpeciesPick { groups: vec![3], weight: 1.0 }],
            },
            BiomePicks { spacing_m: 5.0, scale: [0.9, 1.1], edge_below: 0.5, trees: vec![SpeciesPick { groups: vec![4, 5], weight: 1.0 }], edge: vec![] },
        ]
    }

    fn roads() -> Vec<Polyline> {
        vec![Polyline { points: vec![[-300.0, 40.0], [700.0, 60.0]], half_width: 2.5 }]
    }

    const PATCH: [f32; 4] = [100.0, -150.0, 220.0, -40.0];

    #[test]
    fn json_defaults_and_validation() {
        let d = desc();
        d.validate().unwrap();
        assert_eq!(d.tiers, TiersDesc::default());
        let mut bad = d.clone();
        bad.biomes[0].species.clear();
        assert!(bad.validate().is_err());
        let mut bad = d.clone();
        bad.tiers.near_m = 900.0;
        assert!(bad.validate().is_err());
        let rt: ForestDesc = serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
        assert_eq!(rt, d);
    }

    #[test]
    fn exclusions_and_water_are_bare_in_the_mask() {
        let d = desc();
        let roads = roads();
        let f = ForestField::new(&d, 7, 0.0, &roads, &[PATCH]);
        let (o, size, res) = ([-256.0, -256.0], 768.0, 385);
        let mask = f.bake(o, size, res, &grid(o, size, res));
        assert!(mask.mean_density() > 0.15, "some forest: {}", mask.mean_density());
        let cell = size / (res - 1) as f32;
        for (i, t) in mask.texels.iter().enumerate() {
            let (x, z) = (o[0] + (i as u32 % res) as f32 * cell, o[1] + (i as u32 / res) as f32 * cell);
            if t[0] == 0 {
                continue;
            }
            assert!(height(x, z) >= 0.0, "forest on water at {x},{z}");
            assert!(road_distance(&roads, [x, z]) >= 5.0, "forest on the road band at {x},{z}");
            assert!(rect_distance(PATCH, [x, z]) >= 10.0 && !inside(PATCH, x, z), "forest inside the patch margin at {x},{z}");
        }
        // Above the conifer window (x > ~600 -> 160 m) nothing grows; the treeline is noisy.
        assert!(f.evaluate(590.0, 0.0, 200.0, 5.0, f32::INFINITY).density == 0.0);
        // High ground is the conifer biome.
        let s = f.evaluate(0.0, 300.0, 110.0, 5.0, f32::INFINITY);
        assert!(s.biomes[1] > 0.9, "{s:?}");
    }

    fn placement<'a>(f: &'a ForestField<'a>, mask: &'a ForestMask, picks: &'a [BiomePicks]) -> (impl Fn(f32, f32) -> Option<[f32; 4]> + 'a, fn(f32, f32) -> f32) {
        let _ = picks;
        let _ = f;
        (move |x, z| mask.sample(x, z), height)
    }

    #[test]
    fn tiles_are_deterministic_and_respect_exclusions() {
        let d = desc();
        let roads = roads();
        let f = ForestField::new(&d, 7, 0.0, &roads, &[PATCH]);
        let (o, size, res) = ([-512.0, -512.0], 1024.0, 513);
        let mask = f.bake(o, size, res, &grid(o, size, res));
        let picks = picks();
        let (m, g) = placement(&f, &mask, &picks);
        let p = Placement { field: &f, picks: &picks, mask: &m, ground: &g };
        let mut all = Vec::new();
        for kz in -6..6 {
            for kx in -6..6 {
                let a = p.tile_trees([kx, kz]);
                assert_eq!(a, p.tile_trees([kx, kz]), "same tile, same trees");
                for t in &a {
                    let [x, y, z] = t.pos;
                    assert_eq!(tile_of(64.0, x, z), [kx, kz]);
                    assert!(y >= 0.3, "tree on water");
                    assert!(road_distance(&roads, [x, z]) >= 5.0, "tree on a road");
                    assert!(rect_distance(PATCH, [x, z]) >= 10.0 && !inside(PATCH, x, z), "tree in the patch margin");
                    assert!(mask.sample(x, z).unwrap()[0] > 0.0);
                }
                all.extend(a);
            }
        }
        assert!(all.len() > 2000, "{} trees", all.len());
        // Neighbour rule holds across tile borders.
        let mut by_cell: std::collections::HashMap<(i32, i32), Vec<[f32; 3]>> = Default::default();
        for t in &all {
            by_cell.entry(((t.pos[0] / 10.0).floor() as i32, (t.pos[2] / 10.0).floor() as i32)).or_default().push(t.pos);
        }
        for t in &all {
            let k = ((t.pos[0] / 10.0).floor() as i32, (t.pos[2] / 10.0).floor() as i32);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    for q in by_cell.get(&(k.0 + dx, k.1 + dz)).into_iter().flatten() {
                        let d = ((q[0] - t.pos[0]).powi(2) + (q[2] - t.pos[2]).powi(2)).sqrt();
                        assert!(d == 0.0 || d >= 5.0 * 0.55 - 1e-3, "trees {d} m apart");
                    }
                }
            }
        }
        // Both biomes and the edge species appear.
        for g in [0, 2, 3, 4] {
            assert!(all.iter().any(|t| t.group == g), "group {g} never placed");
        }
    }

    #[test]
    fn tree_density_follows_the_mask() {
        // Tiers agree: trees per area track the mask density the canopy uses.
        let d = desc();
        let f = ForestField::new(&d, 11, 0.0, &[], &[]);
        let (o, size, res) = ([-512.0, -512.0], 1024.0, 513);
        let mask = f.bake(o, size, res, &grid(o, size, res));
        let picks = picks();
        let (m, g) = placement(&f, &mask, &picks);
        let p = Placement { field: &f, picks: &picks, mask: &m, ground: &g };
        let (mut dense, mut dense_n, mut sparse, mut sparse_n) = (0usize, 0usize, 0usize, 0usize);
        for kz in -7..7 {
            for kx in -7..7 {
                let c = [(kx as f32 + 0.5) * 64.0, (kz as f32 + 0.5) * 64.0];
                let md = (0..16).map(|i| mask.sample(c[0] - 28.0 + (i % 4) as f32 * 18.0, c[1] - 28.0 + (i / 4) as f32 * 18.0).unwrap()[0]).sum::<f32>() / 16.0;
                let n = p.tile_trees([kx, kz]).len();
                if md > 0.8 {
                    dense += n;
                    dense_n += 1;
                } else if md < 0.05 {
                    sparse += n;
                    sparse_n += 1;
                }
            }
        }
        assert!(dense_n > 3 && sparse_n > 3, "{dense_n} dense, {sparse_n} sparse tiles");
        let (a, b) = (dense as f32 / dense_n as f32, sparse as f32 / sparse_n as f32);
        assert!(a > 40.0 && b < a * 0.1, "dense tiles {a} trees, sparse {b}");
    }

    #[test]
    fn coarse_and_fine_masks_agree() {
        // The far ring's coarse mask and the near field's fine mask come from the same rules.
        let d = desc();
        let f = ForestField::new(&d, 3, 0.0, &[], &[]);
        let fine = f.bake([-256.0, -256.0], 512.0, 513, &grid([-256.0, -256.0], 512.0, 513));
        let coarse = f.bake([-1024.0, -1024.0], 2048.0, 129, &grid([-1024.0, -1024.0], 2048.0, 129));
        // Compare at coarse texel centres inside the fine grid, averaged over the coarse cell.
        let mut err = 0.0;
        let mut n = 0;
        for iz in 0..129 {
            for ix in 0..129 {
                let (x, z) = (-1024.0 + ix as f32 * 16.0, -1024.0 + iz as f32 * 16.0);
                if !(x > -240.0 && x < 240.0 && z > -240.0 && z < 240.0) {
                    continue;
                }
                let c = coarse.sample(x, z).unwrap()[0];
                let mut acc = 0.0;
                for k in 0..16 {
                    acc += fine.sample(x - 6.0 + (k % 4) as f32 * 4.0, z - 6.0 + (k / 4) as f32 * 4.0).unwrap()[0];
                }
                err += (c - acc / 16.0).abs();
                n += 1;
            }
        }
        let mean = err / n as f32;
        assert!(mean < 0.12, "mean coarse/fine density difference {mean}");
    }

    #[test]
    fn water_distance_is_close_to_euclidean() {
        let res = 65;
        let mut h = vec![1.0; res * res];
        h[32 * res + 32] = -1.0;
        let d = water_distance(&h, res, 2.0, 0.0);
        for (i, v) in d.iter().enumerate() {
            let (x, z) = ((i % res) as f32 - 32.0, (i / res) as f32 - 32.0);
            let e = (x * x + z * z).sqrt() * 2.0;
            assert!((v - e).abs() <= e * 0.09 + 1e-3, "{v} vs {e}");
        }
        assert!(water_distance(&[1.0; 4], 2, 1.0, 0.0).iter().all(|v| v.is_infinite()));
    }
}
