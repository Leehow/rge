//! Surface weathering and projected decals as world data (`agf-world/0.1` `weathering`,
//! `decals`; docs/08 §8.3e, schema docs in docs/12 §6.3).
//!
//! * [`WeatheringDesc`]: world-space grime (height above an object's base, prepass cavity,
//!   occlusion), moss on up-facing surfaces and wetness/puddles. Absent = off.
//! * [`DecalAtlasDesc`] (`packs/d1-surface-decals/decals/atlas.json`, `rge-decal-atlas/0.1`): named atlas
//!   entries built from hash-locked PBR sets (`assets/pbr`) plus a mask (the set's own opacity
//!   or a deterministic procedural mask). [`build_atlas`] decodes them into equal-size layers.
//! * [`DecalsDesc`]: placement rules on the scatter anchors (building walls / doors / eaves,
//!   road edges, terrain) and an explicit list. [`place_decals`] is deterministic: every rule
//!   draws from its own generator seeded by the rule id hash, the optional rule seed and the
//!   world seed, so adding or reordering rules does not move other rules' decals.
//!
//! Nothing here knows about a particular scene: anchors come from the caller's scatter world.
use crate::pbr_library;
use agf_wb_scatter::{AnchorSpan, ScatterAnchor, Scatterer};
use agf_core::mesh::Image;
use anyhow::{Context, Result, bail, ensure};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const ATLAS_SCHEMA: &str = "rge-decal-atlas/0.1";
/// Receiver bits (match `agf_render::RECEIVE_*`).
pub const RECEIVE_TERRAIN: u32 = 1;
pub const RECEIVE_MODELS: u32 = 2;

// ------------------------------------------------------------------------------------------
// World-file data
// ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    Terrain,
    Models,
}

pub fn receiver_bits(r: &[Receiver]) -> u32 {
    r.iter().fold(0, |b, r| {
        b | match r {
            Receiver::Terrain => RECEIVE_TERRAIN,
            Receiver::Models => RECEIVE_MODELS,
        }
    })
}

/// `weathering`: all parts optional; absent parts stay off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeatheringDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grime: Option<GrimeDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moss: Option<MossDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wetness: Option<WetnessDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallax: Option<ParallaxDesc>,
    /// Integration growth for models (ADR-030): north-face moss, rain streaks, large-scale
    /// albedo variation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub growth: Option<GrowthDesc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrowthDesc {
    /// 0..1: north-facing (-Z) steep faces grow moss like up-facing ones (uses `moss`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub north: Option<f64>,
    /// 0..1 darkening of vertical rain streaks on steep model faces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaks: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_scale_m: Option<f64>,
    /// 0..1 amplitude of large-scale albedo variation on models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation_scale_m: Option<f64>,
}

/// Bounded, distance-faded parallax occlusion mapping for height-mapped scanned ground layers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParallaxDesc {
    /// Relief depth in metres (0 = off; typical cobblestone 0.03–0.06).
    pub scale_m: f64,
    /// `[start_m, end_m]` view distance over which relief fades smoothly to zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_m: Option<[f64; 2]>,
    /// Maximum linear search steps (clamped to 2..=16; default 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrimeDesc {
    pub strength: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    /// Linear multiply colour at full grime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desaturate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cavity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_scale_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receivers: Option<Vec<Receiver>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MossDesc {
    pub strength: f64,
    /// Steepest surface (degrees from horizontal) that starts growing moss.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_slope_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_scale_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<f64>,
    /// Angular width (degrees) over which moss ramps from zero at `max_slope_deg` to full on
    /// gentler slopes; absent keeps the legacy `mix(min_up, 1.0, 0.45)` ramp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_blend_deg: Option<f64>,
    /// World-space slope-threshold noise amplitude in degrees (default 0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_noise_deg: Option<f64>,
    /// Coverage transition feather width (default 0.18; wider = softer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_softness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receivers: Option<Vec<Receiver>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WetnessDesc {
    #[serde(default)]
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puddle_coverage: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puddle_scale_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puddle_max_slope_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receivers: Option<Vec<Receiver>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puddle_receivers: Option<Vec<Receiver>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecalBlendDesc {
    #[default]
    Alpha,
    Multiply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    /// Box stands on the anchor line, projects horizontally into the wall.
    Wall,
    /// Box lies on the ground, projects straight down.
    Ground,
}

/// Appearance shared by rules and explicit decals (all optional; see [`DecalLook::resolve`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DecalLook {
    /// Linear tint multiplied into the atlas colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<[f64; 3]>,
    /// Per-decal brightness jitter of the tint (0..1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint_jitter: Option<f64>,
    /// Opacity range `[min, max]` (or a fixed value as `[v, v]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<DecalBlendDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_fade_deg: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_fade_m: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wetness: Option<f64>,
    /// Side fade as a fraction of the width (default 0.1; 0 = hard edges).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_fade: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receivers: Option<Vec<Receiver>>,
}

/// A placement rule (`decals.rules[]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecalRuleDesc {
    pub id: String,
    pub anchor: ScatterAnchor,
    /// Atlas entry ids; each decal picks one uniformly.
    pub atlas: Vec<String>,
    /// Box size `[width, height, depth]` (wall) or `[width, length, depth]` (ground), metres.
    pub size_m: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<Projection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_per_100m2: Option<f64>,
    /// Fixed spacing along line anchors (instead of a density).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_m: Option<f64>,
    /// Uniform size scale range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[f64; 2]>,
    /// Box centre distance out from the anchor line (metres).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_m: Option<f64>,
    /// Wall boxes: bottom edge above the ground (under_eave: top edge relative to the eave).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_height_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_width_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw_jitter_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_spacing_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_m: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(flatten)]
    pub look: DecalLook,
}

/// An explicitly placed decal (`decals.items[]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecalItemDesc {
    pub atlas: String,
    /// World position; `null` height snaps to the ground.
    pub position: [Option<f64>; 3],
    /// Projection axis pointing out of the receiving surface (default straight up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    /// Spin about the normal (degrees).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<f64>,
    pub size_m: [f64; 3],
    #[serde(flatten)]
    pub look: DecalLook,
}

/// `decals`: the atlas (path relative to the world file; defaults to `AGF_DECAL_ATLAS` or the
/// installed project pack `packs/d1-surface-decals/decals/atlas.json`), rules and explicit items.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecalsDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atlas: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<DecalRuleDesc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<DecalItemDesc>,
}

impl DecalsDesc {
    pub fn validate(&self) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        for r in &self.rules {
            ensure!(
                ids.insert(r.id.as_str()),
                "decals: duplicate rule id `{}`",
                r.id
            );
            ensure!(
                !r.atlas.is_empty(),
                "decals.rules `{}`: atlas list is empty",
                r.id
            );
            ensure!(
                r.size_m.iter().all(|v| v.is_finite() && *v > 0.0),
                "decals.rules `{}`: size_m must be positive",
                r.id
            );
            ensure!(
                r.density_per_100m2.is_some() != r.step_m.is_some(),
                "decals.rules `{}`: give exactly one of density_per_100m2 and step_m",
                r.id
            );
            ensure!(
                r.step_m.is_none() || r.anchor != ScatterAnchor::Terrain,
                "decals.rules `{}`: step_m needs a line anchor",
                r.id
            );
            r.look.validate(&format!("decals.rules `{}`", r.id))?;
        }
        for (i, it) in self.items.iter().enumerate() {
            ensure!(
                it.size_m.iter().all(|v| v.is_finite() && *v > 0.0),
                "decals.items[{i}]: size_m must be positive"
            );
            ensure!(
                it.position[0].is_some() && it.position[2].is_some(),
                "decals.items[{i}]: x and z are required"
            );
            it.look.validate(&format!("decals.items[{i}]"))?;
        }
        Ok(())
    }
}

impl DecalLook {
    fn validate(&self, at: &str) -> Result<()> {
        for (name, r) in [
            ("opacity", self.opacity),
            ("angle_fade_deg", self.angle_fade_deg),
            ("distance_fade_m", self.distance_fade_m),
        ] {
            if let Some([a, b]) = r {
                ensure!(
                    a.is_finite() && b.is_finite() && a <= b,
                    "{at}: {name} must be an ordered finite range"
                );
            }
        }
        Ok(())
    }
}

impl WeatheringDesc {
    pub fn validate(&self) -> Result<()> {
        let unit = |name: &str, v: Option<f64>| -> Result<()> {
            if let Some(v) = v {
                ensure!(
                    v.is_finite() && (0.0..=1.0).contains(&v),
                    "weathering.{name} must be in [0, 1]"
                );
            }
            Ok(())
        };
        if let Some(g) = &self.grime {
            unit("grime.strength", Some(g.strength))?;
            unit("grime.desaturate", g.desaturate)?;
            unit("grime.noise", g.noise)?;
        }
        if let Some(m) = &self.moss {
            unit("moss.strength", Some(m.strength))?;
            unit("moss.coverage", m.coverage)?;
            if let Some(sb) = m.slope_blend_deg {
                ensure!(
                    sb.is_finite() && (0.0..=90.0).contains(&sb),
                    "weathering.moss.slope_blend_deg must be in [0, 90]"
                );
            }
            if let Some(sn) = m.slope_noise_deg {
                ensure!(
                    sn.is_finite() && (0.0..=45.0).contains(&sn),
                    "weathering.moss.slope_noise_deg must be in [0, 45]"
                );
            }
            if let Some(es) = m.edge_softness {
                ensure!(
                    es.is_finite() && (0.01..=1.0).contains(&es),
                    "weathering.moss.edge_softness must be in [0.01, 1]"
                );
            }
        }
        if let Some(w) = &self.wetness {
            unit("wetness.amount", Some(w.amount))?;
            unit("wetness.puddle_coverage", w.puddle_coverage)?;
        }
        if let Some(p) = &self.parallax {
            ensure!(
                p.scale_m.is_finite() && (0.0..=0.25).contains(&p.scale_m),
                "weathering.parallax.scale_m must be in [0, 0.25]"
            );
            if let Some([a, b]) = p.fade_m {
                ensure!(
                    a.is_finite() && b.is_finite() && a >= 0.0 && b > a,
                    "weathering.parallax.fade_m must satisfy 0 <= start < end"
                );
            }
            if let Some(s) = p.steps {
                ensure!(
                    (2..=16).contains(&s),
                    "weathering.parallax.steps must be in [2, 16]"
                );
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------
// Atlas
// ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecalAtlasDesc {
    pub schema: String,
    /// Edge of every layer in texels.
    pub layer_size: u32,
    pub entries: BTreeMap<String, AtlasEntryDesc>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtlasEntryDesc {
    /// PBR library set id (`assets/pbr/manifest.json`) for colour, normal and roughness.
    #[serde(default)]
    pub pbr: Option<String>,
    /// Flat sRGB colour (0..1) when no set is given.
    #[serde(default)]
    pub color: Option<[f64; 3]>,
    pub mask: MaskDesc,
    /// Roughness replacing the set's (0..1).
    #[serde(default)]
    pub roughness: Option<f64>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum MaskDesc {
    /// `"opacity"`: the set's opacity map; `"full"`: opaque.
    Named(String),
    Procedural(ProceduralMask),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProceduralMask {
    pub kind: MaskKind,
    /// Fraction of the layer covered (blotch) or band height fraction (band).
    pub coverage: f64,
    #[serde(default = "default_softness")]
    pub softness: f64,
    /// Noise cells across the layer.
    #[serde(default = "default_frequency")]
    pub frequency: f64,
    #[serde(default)]
    pub seed: u32,
}
fn default_softness() -> f64 {
    0.12
}
fn default_frequency() -> f64 {
    5.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaskKind {
    /// Irregular splat that fades to zero before the box edge (mud, wear, grime).
    Blotch,
    /// Rising band from the bottom edge with a noisy top and a faint tide line (damp, water marks).
    Band,
}

/// Decoded atlas: `ids[i]` is layer `i`. `albedo` = sRGB colour + linear alpha; `aux` = normal
/// XY (RG), roughness (B), roughness weight (A).
#[derive(Debug, Clone)]
pub struct AtlasImages {
    pub ids: Vec<String>,
    pub albedo: Vec<Arc<Image>>,
    pub aux: Vec<Arc<Image>>,
}

/// Sole decal-atlas resolver: explicit world path, `AGF_DECAL_ATLAS` environment override, or
/// the installed project decal pack (`packs/d1-surface-decals/decals/atlas.json`). Also returns
/// the selected pack's PBR directory when the project pack atlas is present.
pub fn resolve_atlas_path(
    base_dir: &Path,
    world_atlas: Option<&str>,
    asset_root: &Path,
) -> (PathBuf, Option<PathBuf>) {
    if let Some(path) = world_atlas {
        return (base_dir.join(path), None);
    }
    resolve_default_atlas(
        asset_root,
        std::env::var_os("AGF_DECAL_ATLAS").as_deref(),
    )
}

fn resolve_default_atlas(
    asset_root: &Path,
    override_path: Option<&OsStr>,
) -> (PathBuf, Option<PathBuf>) {
    if let Some(path) = override_path {
        return (PathBuf::from(path), None);
    }
    let pack = asset_root.join("packs/d1-surface-decals");
    let atlas = pack.join("decals/atlas.json");
    let pack_pbr = atlas.is_file().then(|| pack.join("pbr"));
    (atlas, pack_pbr)
}

pub fn load_atlas_desc(path: &Path) -> Result<DecalAtlasDesc> {
    let raw =
        std::fs::read(path).with_context(|| format!("read decal atlas {}", path.display()))?;
    let d: DecalAtlasDesc = serde_json::from_slice(&raw).context("parse decal atlas")?;
    ensure!(
        d.schema == ATLAS_SCHEMA,
        "unsupported decal atlas schema `{}`",
        d.schema
    );
    ensure!(
        (16..=2048).contains(&d.layer_size) && d.layer_size.is_power_of_two(),
        "decal atlas layer_size must be a power of two in 16..=2048"
    );
    ensure!(!d.entries.is_empty(), "decal atlas has no entries");
    for (id, e) in &d.entries {
        ensure!(
            e.pbr.is_some() != e.color.is_some(),
            "decal atlas `{id}`: give exactly one of pbr and color"
        );
        if let MaskDesc::Named(n) = &e.mask {
            ensure!(
                n == "opacity" || n == "full",
                "decal atlas `{id}`: mask must be opacity, full or a procedural mask"
            );
        }
    }
    Ok(d)
}

fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xff_ffff) as f32 / 16_777_216.0
}

/// Periodic value noise (period `p` cells) so masks tile horizontally.
fn vnoise(x: f32, y: f32, p: i32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let s = |v: f32| v * v * (3.0 - 2.0 * v);
    let w = |i: i32| i.rem_euclid(p.max(1));
    let h = |i: i32, j: i32| hash2(w(i), j, seed);
    let a = h(xi, yi) + (h(xi + 1, yi) - h(xi, yi)) * s(fx);
    let b = h(xi, yi + 1) + (h(xi + 1, yi + 1) - h(xi, yi + 1)) * s(fx);
    a + (b - a) * s(fy)
}

fn fbm(x: f32, y: f32, period: i32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut f, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..4 {
        sum += amp * vnoise(x * f, y * f, period * f as i32, seed.wrapping_add(o * 977));
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Procedural mask value at layer UV (`u` left→right, `v` top→bottom), deterministic.
pub fn mask_value(m: &ProceduralMask, u: f32, v: f32) -> f32 {
    let freq = m.frequency.max(1.0) as f32;
    let period = freq.round() as i32;
    let n = fbm(u * freq, v * freq, period, m.seed);
    let soft = (m.softness as f32).max(0.005);
    let cov = (m.coverage as f32).clamp(0.0, 1.0);
    match m.kind {
        MaskKind::Blotch => {
            let (du, dv) = (u - 0.5, v - 0.5);
            let r = (du * du + dv * dv).sqrt() * 2.0;
            let shape = (1.0 - smoothstep(0.15, 1.0, r)) * 0.55 + n * 0.45;
            let edge = 1.0 - smoothstep(0.82, 1.0, du.abs().max(dv.abs()) * 2.0);
            let t = 1.0 - cov * 0.9;
            smoothstep(t - soft, t + soft, shape) * edge
        }
        MaskKind::Band => {
            let h = 1.0 - v;
            // Multi-frequency vertical modulation so the rising-damp edge creeps unevenly
            // instead of reading as a uniform horizontal band.
            let p_lo = (period / 2).max(1);
            let wave_lo = vnoise(u * (p_lo as f32), 0.3, p_lo, m.seed ^ 0x3c3c);
            let wave_hi = fbm(u * freq, 0.5, period, m.seed ^ 0x5a5a);
            let top = cov * (0.35 + 0.65 * wave_lo + 0.50 * wave_hi);
            let body = 1.0 - smoothstep(top - soft * 1.4, top + soft * 0.4, h);
            let tide = (-((h - top) / 0.04).powi(2)).exp() * 0.22;
            let mottle = 0.55 + 0.45 * n;
            ((body * mottle) + tide).clamp(0.0, 1.0)
        }
    }
}

/// Decode every atlas entry into `layer_size` layers (PBR sets are hash-verified on load).
pub fn build_atlas(desc: &DecalAtlasDesc) -> Result<AtlasImages> {
    build_atlas_with_pack(desc, None)
}

/// Resolve pack-declared sets from their separate manifest; sets absent from that manifest
/// still use the base PBR library (e.g. the shared shore scan). An invalid pack set is an
/// error, not a reason to silently substitute a base set.
pub fn build_atlas_with_pack(
    desc: &DecalAtlasDesc,
    pack_pbr: Option<&Path>,
) -> Result<AtlasImages> {
    build_atlas_from_libraries(desc, pack_pbr, pbr_library::library_dir().as_deref())
}

fn build_atlas_from_libraries(
    desc: &DecalAtlasDesc,
    pack_pbr: Option<&Path>,
    base_pbr: Option<&Path>,
) -> Result<AtlasImages> {
    let size = desc.layer_size;
    let needs_pbr = desc.entries.values().any(|e| e.pbr.is_some());
    let pack_manifest = pack_pbr
        .filter(|_| needs_pbr && base_pbr.is_some())
        .map(|dir| {
            pbr_library::read_manifest(&dir.join("manifest.decals.json")).map(|(m, _)| (dir, m))
        })
        .transpose()?;
    let needs_base = desc
        .entries
        .values()
        .filter_map(|e| e.pbr.as_ref())
        .any(|id| {
            !pack_manifest
                .as_ref()
                .is_some_and(|(_, m)| m.sets.contains_key(id))
        });
    let base_manifest = base_pbr
        .filter(|_| needs_base)
        .map(|dir| pbr_library::load_manifest(dir).map(|m| (dir, m)))
        .transpose()?;
    let mut out = AtlasImages {
        ids: Vec::new(),
        albedo: Vec::new(),
        aux: Vec::new(),
    };
    for (id, e) in &desc.entries {
        let n = (size * size) as usize;
        let mut albedo = vec![255u8; n * 4];
        let mut aux = vec![0u8; n * 4];
        for i in 0..n {
            aux[i * 4..i * 4 + 4].copy_from_slice(&[128, 128, 255, 0]);
        }
        if let Some(set_id) = &e.pbr {
            let Some((dir, m)) = pack_manifest
                .as_ref()
                .filter(|(_, m)| m.sets.contains_key(set_id))
                .or(base_manifest.as_ref())
            else {
                bail!(
                    "decal atlas `{id}` needs PBR set `{set_id}` but the PBR library is disabled"
                );
            };
            let set = pbr_library::load_set(dir, m, set_id, size)
                .with_context(|| format!("decal atlas `{id}`"))?;
            albedo.copy_from_slice(&set.albedo.rgba);
            let has_rough = m
                .sets
                .get(set_id)
                .is_some_and(|s| s.files.contains_key("arm") || s.files.contains_key("roughness"));
            for i in 0..n {
                aux[i * 4] = set.normal.rgba[i * 4];
                aux[i * 4 + 1] = set.normal.rgba[i * 4 + 1];
                aux[i * 4 + 2] = set.arm.rgba[i * 4 + 1];
                aux[i * 4 + 3] = if has_rough { 255 } else { 0 };
            }
            if set.opacity.is_none() {
                for i in 0..n {
                    albedo[i * 4 + 3] = 255;
                }
            }
        } else if let Some(c) = e.color {
            let c = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            for i in 0..n {
                albedo[i * 4..i * 4 + 3].copy_from_slice(&c);
            }
        }
        match &e.mask {
            MaskDesc::Named(name) if name == "opacity" => {
                ensure!(
                    e.pbr.is_some(),
                    "decal atlas `{id}`: mask `opacity` needs a PBR set"
                );
            }
            MaskDesc::Named(_) => {
                for i in 0..n {
                    albedo[i * 4 + 3] = 255;
                }
            }
            MaskDesc::Procedural(p) => {
                for y in 0..size {
                    for x in 0..size {
                        let a = mask_value(
                            p,
                            (x as f32 + 0.5) / size as f32,
                            (y as f32 + 0.5) / size as f32,
                        );
                        albedo[((y * size + x) * 4 + 3) as usize] = (a * 255.0).round() as u8;
                    }
                }
            }
        }
        if let Some(r) = e.roughness {
            let r = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            for i in 0..n {
                aux[i * 4 + 2] = r;
                aux[i * 4 + 3] = 255;
            }
        }
        out.ids.push(id.clone());
        out.albedo.push(Arc::new(Image {
            width: size,
            height: size,
            rgba: albedo,
        }));
        out.aux.push(Arc::new(Image {
            width: size,
            height: size,
            rgba: aux,
        }));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------
// Placement
// ------------------------------------------------------------------------------------------

/// A placed box decal (maps 1:1 onto `agf_render::Decal`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedDecal {
    pub center: [f32; 3],
    /// X = image u, Y = image up, Z = projection axis out of the surface.
    pub axes: [[f32; 3]; 3],
    pub half_size: [f32; 3],
    pub layer: u32,
    pub tint: [f32; 3],
    pub opacity: f32,
    pub blend: DecalBlendDesc,
    pub angle_fade_deg: [f32; 2],
    pub distance_fade_m: [f32; 2],
    pub roughness_weight: f32,
    pub normal_weight: f32,
    pub wetness: f32,
    pub edge_fade: f32,
    pub receivers: u32,
    pub road_only: bool,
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

/// Seed of a rule: FNV-1a of its id, xor the optional rule seed and the rotated world seed.
pub fn decal_rule_seed(rule: &DecalRuleDesc, world_seed: u64) -> u64 {
    let h = rule.id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    h ^ rule.seed.unwrap_or(0).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ world_seed.rotate_left(29)
}

fn default_projection(anchor: ScatterAnchor) -> Projection {
    match anchor {
        ScatterAnchor::BuildingWall | ScatterAnchor::UnderEave => Projection::Wall,
        _ => Projection::Ground,
    }
}

/// Orthonormal frame for a wall box facing `n` (horizontal): X = right as seen from outside.
fn wall_axes(n: Vec3) -> [Vec3; 3] {
    let x = (-n).cross(Vec3::Y).normalize_or(Vec3::X);
    [x, Vec3::Y, n]
}

/// Frame for a box projecting along `z`, spun `spin` radians about it.
fn frame_about(z: Vec3, spin: f32) -> [Vec3; 3] {
    let z = z.normalize_or(Vec3::Y);
    let x0 = if z.y.abs() > 0.95 {
        Vec3::X - z * z.x
    } else {
        (-z).cross(Vec3::Y)
    }
    .normalize_or(Vec3::X);
    let x = Quat::from_axis_angle(z, spin) * x0;
    [x, z.cross(x), z]
}

struct Look {
    tint: [f32; 3],
    tint_jitter: f32,
    opacity: [f32; 2],
    blend: DecalBlendDesc,
    angle: [f32; 2],
    dist: [f32; 2],
    rough: f32,
    normal: f32,
    wet: f32,
    edge: f32,
    receivers: u32,
}

impl DecalLook {
    /// Look with defaults; ground boxes default to terrain receivers, wall boxes to models.
    fn resolve(&self, projection: Projection) -> Look {
        let r2 = |v: Option<[f64; 2]>, d: [f32; 2]| v.map_or(d, |[a, b]| [a as f32, b as f32]);
        Look {
            tint: self.tint.map_or([1.0; 3], |t| t.map(|v| v as f32)),
            tint_jitter: self.tint_jitter.unwrap_or(0.0) as f32,
            opacity: r2(self.opacity, [1.0, 1.0]),
            blend: self.blend.unwrap_or_default(),
            angle: r2(self.angle_fade_deg, [55.0, 80.0]),
            dist: r2(self.distance_fade_m, [60.0, 90.0]),
            rough: self.roughness_weight.unwrap_or(1.0) as f32,
            normal: self.normal_weight.unwrap_or(0.5) as f32,
            wet: self.wetness.unwrap_or(0.0) as f32,
            edge: self.edge_fade.unwrap_or(0.1) as f32,
            receivers: self.receivers.as_deref().map_or(
                match projection {
                    Projection::Wall => RECEIVE_MODELS,
                    Projection::Ground => RECEIVE_TERRAIN,
                },
                receiver_bits,
            ),
        }
    }
}

fn make(
    look: &Look,
    rng: &mut Rng,
    layer: u32,
    center: Vec3,
    axes: [Vec3; 3],
    size: [f32; 3],
    road_only: bool,
) -> PlacedDecal {
    let j = 1.0 + rng.range(-1.0, 1.0) * look.tint_jitter;
    PlacedDecal {
        center: center.to_array(),
        axes: axes.map(|a| a.to_array()),
        half_size: size.map(|v| v * 0.5),
        layer,
        tint: look.tint.map(|t| (t * j).max(0.0)),
        opacity: rng.range(look.opacity[0], look.opacity[1]).clamp(0.0, 1.0),
        blend: look.blend,
        angle_fade_deg: look.angle,
        distance_fade_m: look.dist,
        roughness_weight: look.rough,
        normal_weight: look.normal,
        wetness: look.wet,
        edge_fade: look.edge,
        receivers: look.receivers,
        road_only,
    }
}

/// Per-rule result counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RuleStats {
    pub placed: usize,
    pub rejected_water: usize,
    pub rejected_spacing: usize,
}

/// What decal placement reads from the world.
pub struct DecalWorld<'a> {
    pub height: &'a dyn Fn(f32, f32) -> f32,
    pub bounds: [f32; 4],
    pub water_level: Option<f32>,
    /// Supplies the anchor lines (building walls, doors, eaves, road edges).
    pub anchors: &'a Scatterer<'a>,
}

/// Place every rule and explicit item. Unknown atlas ids are errors (data bug, not silently
/// dropped). Returns decals in rule order then item order.
pub fn place_decals(
    desc: &DecalsDesc,
    atlas_ids: &[String],
    world: &DecalWorld<'_>,
    world_seed: u64,
) -> Result<(Vec<PlacedDecal>, BTreeMap<String, RuleStats>)> {
    desc.validate()?;
    let layer_of = |id: &str| -> Result<u32> {
        atlas_ids
            .iter()
            .position(|a| a == id)
            .map(|i| i as u32)
            .with_context(|| {
                format!(
                    "decals: unknown atlas entry `{id}` (atlas has {})",
                    atlas_ids.join(", ")
                )
            })
    };
    let mut out = Vec::new();
    let mut stats = BTreeMap::new();
    for rule in &desc.rules {
        let layers: Vec<u32> = rule
            .atlas
            .iter()
            .map(|a| layer_of(a))
            .collect::<Result<_>>()?;
        let projection = rule.projection.unwrap_or(default_projection(rule.anchor));
        let look = rule.look.resolve(projection);
        let mut rng = Rng(decal_rule_seed(rule, world_seed));
        let mut st = RuleStats::default();
        let [s_lo, s_hi] = rule.scale.map_or([1.0, 1.0], |[a, b]| [a as f32, b as f32]);
        let size = rule.size_m.map(|v| v as f32);
        let offset = rule.offset_m.unwrap_or(0.0) as f32;
        let yaw_jitter = (rule.yaw_jitter_deg.unwrap_or(0.0) as f32).to_radians();
        let spacing = rule.min_spacing_m.unwrap_or(0.0) as f32;
        let max = rule.max_instances.map_or(usize::MAX, |m| m as usize);
        let region = rule.region_m.map(|r| r.map(|v| v as f32));
        let density = rule.density_per_100m2.unwrap_or(0.0) as f32 / 100.0;
        let stochastic =
            |rng: &mut Rng, x: f32| x.floor() as usize + usize::from(rng.f() < x.fract());
        // Candidate points: (x, z, outward normal, tangent).
        let mut cands: Vec<([f32; 2], [f32; 2], [f32; 2])> = Vec::new();
        if rule.anchor == ScatterAnchor::Terrain {
            let mut r = world.bounds;
            if let Some(g) = region {
                r = [
                    r[0].max(g[0]),
                    r[1].max(g[1]),
                    r[2].min(g[2]),
                    r[3].min(g[3]),
                ];
            }
            if r[2] > r[0] && r[3] > r[1] {
                let n = stochastic(&mut rng, density * (r[2] - r[0]) * (r[3] - r[1]));
                for _ in 0..n {
                    let a = rng.f() * std::f32::consts::TAU;
                    cands.push((
                        [rng.range(r[0], r[2]), rng.range(r[1], r[3])],
                        [a.sin(), a.cos()],
                        [a.cos(), -a.sin()],
                    ));
                }
            }
        } else {
            let spans: Vec<AnchorSpan> = match rule.anchor {
                ScatterAnchor::BuildingDoor => world
                    .anchors
                    .door_spans(rule.door_width_m.unwrap_or(1.6) as f32),
                a => world
                    .anchors
                    .anchor_spans(a, rule.door_width_m.unwrap_or(1.8) as f32),
            };
            let at = |s: &AnchorSpan, d: f32| {
                [
                    s.origin[0] + s.tangent[0] * d,
                    s.origin[1] + s.tangent[1] * d,
                ]
            };
            if let Some(step) = rule.step_m {
                let step = step as f32;
                for s in &spans {
                    // Round, not floor: a wall piece between a corner and the door gap that is
                    // shorter than one step still gets a decal once it reaches half a step.
                    let n =
                        (s.len / step)
                            .round()
                            .max(if rule.anchor == ScatterAnchor::BuildingDoor {
                                1.0
                            } else {
                                0.0
                            }) as usize;
                    // Evenly over the piece (spacing = len / n, close to step).
                    let gap = s.len / n.max(1) as f32;
                    for k in 0..n {
                        let d = ((k as f32 + 0.5) * gap).clamp(0.0, s.len);
                        cands.push((at(s, d), s.normal, s.tangent));
                    }
                }
            } else {
                let total: f32 = spans.iter().map(|s| s.len).sum();
                let n = stochastic(&mut rng, density * total);
                for _ in 0..n {
                    let mut d = rng.f() * total;
                    let mut i = 0;
                    while i + 1 < spans.len() && d > spans[i].len {
                        d -= spans[i].len;
                        i += 1;
                    }
                    if let Some(s) = spans.get(i) {
                        cands.push((at(s, d.min(s.len)), s.normal, s.tangent));
                    }
                }
            }
        }
        let mut own: Vec<[f32; 2]> = Vec::new();
        for (p, n2, t2) in cands {
            if own.len() >= max {
                break;
            }
            // Fixed draw order per candidate keeps later candidates stable when one is rejected.
            let layer = layers[(rng.f() * layers.len() as f32) as usize % layers.len()];
            let scale = rng.range(s_lo, s_hi);
            let yaw = rng.range(-1.0, 1.0) * yaw_jitter;
            let spin = rng.f() * std::f32::consts::TAU;
            let sz = size.map(|v| v * scale);
            let n = Quat::from_rotation_y(yaw) * Vec3::new(n2[0], 0.0, n2[1]);
            let px = p[0] + n2[0] * offset;
            let pz = p[1] + n2[1] * offset;
            if let Some(g) = region
                && (px < g[0] || px > g[2] || pz < g[1] || pz > g[3])
            {
                continue;
            }
            let ground = (world.height)(p[0], p[1]);
            if projection == Projection::Ground
                && let Some(w) = world.water_level
                && ground < w + 0.02
            {
                st.rejected_water += 1;
                continue;
            }
            if spacing > 0.0
                && own
                    .iter()
                    .any(|q| (q[0] - px).powi(2) + (q[1] - pz).powi(2) < spacing * spacing)
            {
                st.rejected_spacing += 1;
                continue;
            }
            let (center, axes) = match projection {
                Projection::Wall => {
                    let y = if rule.anchor == ScatterAnchor::UnderEave {
                        ground
                            + rule.mount_height_m.unwrap_or(2.3) as f32
                            + rule.lift_m.unwrap_or(0.0) as f32
                            - sz[1] * 0.5
                    } else {
                        ground + rule.lift_m.unwrap_or(-0.1) as f32 + sz[1] * 0.5
                    };
                    (Vec3::new(px, y, pz), wall_axes(n))
                }
                Projection::Ground => {
                    let spin = if rule.anchor == ScatterAnchor::Terrain {
                        spin
                    } else {
                        0.0
                    };
                    let axes = if rule.anchor != ScatterAnchor::Terrain {
                        // Image u along the anchor line, image up away from it.
                        let t = Quat::from_rotation_y(yaw) * Vec3::new(t2[0], 0.0, t2[1]);
                        // Right-handed: y = z × x.
                        [t, Vec3::Y.cross(t), Vec3::Y]
                    } else {
                        frame_about(Vec3::Y, spin)
                    };
                    (Vec3::new(px, (world.height)(px, pz), pz), axes)
                }
            };
            own.push([px, pz]);
            let road_only = rule.anchor == ScatterAnchor::RoadEdge;
            out.push(make(&look, &mut rng, layer, center, axes, sz, road_only));
            st.placed += 1;
        }
        stats.insert(rule.id.clone(), st);
    }
    for it in &desc.items {
        let layer = layer_of(&it.atlas)?;
        let n = it.normal.map_or(Vec3::Y, |v| {
            Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
        });
        let projection = if n.y.abs() > 0.7 {
            Projection::Ground
        } else {
            Projection::Wall
        };
        let look = it.look.resolve(projection);
        let x = it.position[0].unwrap_or(0.0) as f32;
        let z = it.position[2].unwrap_or(0.0) as f32;
        let y = it.position[1].map_or_else(|| (world.height)(x, z), |v| v as f32);
        let axes = frame_about(n, (it.rotation_deg.unwrap_or(0.0) as f32).to_radians());
        let mut rng = Rng(world_seed ^ (out.len() as u64).wrapping_mul(0x2545_f491_4f6c_dd1d));
        out.push(make(
            &look,
            &mut rng,
            layer,
            Vec3::new(x, y, z),
            axes,
            it.size_m.map(|v| v as f32),
            false,
        ));
    }
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::{BuildingAnchor, Polyline};
    use agf_wb_scatter::ScatterWorld;

    fn flat(_: f32, _: f32) -> f32 {
        1.0
    }

    fn decals(json: serde_json::Value) -> DecalsDesc {
        serde_json::from_value(json).unwrap()
    }

    fn run_full(desc: &DecalsDesc, seed: u64) -> (Vec<PlacedDecal>, BTreeMap<String, RuleStats>) {
        let buildings = [BuildingAnchor {
            id: "h".into(),
            center: [0.0, 0.0],
            yaw: 0.4,
            half: [4.0, 3.0],
            door_dir: Some([0.0, 1.0]),
        }];
        let roads = [Polyline {
            points: vec![[-30.0, 12.0], [30.0, 12.0]],
            half_width: 2.0,
        }];
        let sw = ScatterWorld {
            height: &flat,
            bounds: [-40.0, -40.0, 40.0, 40.0],
            water_level: Some(0.0),
            layers: &[],
            buildings: &buildings,
            roads: &roads,
            obstacles: &[],
        };
        let sc = Scatterer::new(sw);
        let world = DecalWorld {
            height: &flat,
            bounds: [-40.0, -40.0, 40.0, 40.0],
            water_level: Some(0.0),
            anchors: &sc,
        };
        let ids = ["damp", "drip", "mud"].map(String::from);
        place_decals(desc, &ids, &world, seed).unwrap()
    }

    fn run(desc: &DecalsDesc, seed: u64) -> Vec<PlacedDecal> {
        run_full(desc, seed).0
    }

    /// Decals of each rule (output is in rule order; counts from the stats).
    fn by_rule(
        desc: &DecalsDesc,
        out: &[PlacedDecal],
        stats: &BTreeMap<String, RuleStats>,
    ) -> BTreeMap<String, Vec<PlacedDecal>> {
        let mut at = 0;
        let mut m = BTreeMap::new();
        for r in &desc.rules {
            let n = stats[&r.id].placed;
            m.insert(r.id.clone(), out[at..at + n].to_vec());
            at += n;
        }
        m
    }

    fn sample() -> DecalsDesc {
        decals(serde_json::json!({
            "rules": [
                {"id": "damp", "anchor": "building_wall", "atlas": ["damp"], "size_m": [2.0, 0.8, 0.8], "step_m": 1.8, "blend": "multiply"},
                {"id": "drips", "anchor": "under_eave", "atlas": ["drip"], "size_m": [1.0, 1.4, 0.8], "density_per_100m2": 40.0, "mount_height_m": 3.0},
                {"id": "mud", "anchor": "road_edge", "atlas": ["mud"], "size_m": [2.0, 1.2, 0.6], "density_per_100m2": 10.0, "min_spacing_m": 1.5},
                {"id": "wear", "anchor": "building_door", "atlas": ["mud"], "size_m": [1.8, 1.4, 0.6], "step_m": 1.0},
                {"id": "splat", "anchor": "terrain", "atlas": ["mud", "damp"], "size_m": [1.0, 1.0, 0.5], "density_per_100m2": 0.5, "region_m": [-20, -20, 20, 20]}
            ],
            "items": [{"atlas": "drip", "position": [5.0, null, 5.0], "size_m": [1.0, 1.0, 0.4]}]
        }))
    }

    #[test]
    fn placement_is_deterministic_and_seed_dependent() {
        let d = sample();
        let (a, sa) = run_full(&d, 7);
        assert_eq!(
            a,
            run(&d, 7),
            "same data + seed must place identical decals"
        );
        assert!(
            a.len() > 20,
            "expected decals on every anchor, got {}",
            a.len()
        );
        assert!(
            sa.values().all(|s| s.placed > 0),
            "every rule places something: {sa:?}"
        );
        assert_ne!(a, run(&d, 8), "world seed must change stochastic rules");
        // Rule seeds are per rule: removing one rule leaves every other rule's decals unchanged.
        let mut fewer = d.clone();
        fewer.rules.remove(1);
        let (f, sf) = run_full(&fewer, 7);
        let full = by_rule(&d, &a, &sa);
        for (id, v) in by_rule(&fewer, &f, &sf) {
            assert_eq!(
                v, full[&id],
                "rule `{id}` moved when another rule was removed"
            );
        }
        // A rule seed changes only that rule.
        let mut reseeded = d.clone();
        reseeded.rules[2].seed = Some(99);
        let (r, sr) = run_full(&reseeded, 7);
        let re = by_rule(&reseeded, &r, &sr);
        assert_ne!(re["mud"], full["mud"]);
        assert_eq!(re["drips"], full["drips"]);
    }

    #[test]
    fn anchors_give_the_expected_frames() {
        let a = run(&sample(), 3);
        // Wall decals: horizontal projection axis, bottom edge just below the ground (lift -0.1).
        let wall: Vec<_> = a
            .iter()
            .filter(|p| p.layer == 0 && p.axes[2][1].abs() < 1e-5)
            .collect();
        assert!(
            wall.len() >= 8,
            "a 8 m x 6 m house with 1.8 m steps has >= 8 wall decals"
        );
        for p in &wall {
            assert!((p.center[1] - (1.0 - 0.1 + 0.4)).abs() < 1e-5);
            assert_eq!(p.blend, DecalBlendDesc::Multiply);
            assert_eq!(p.receivers, RECEIVE_MODELS);
            let x = Vec3::from(p.axes[0]);
            let y = Vec3::from(p.axes[1]);
            let z = Vec3::from(p.axes[2]);
            assert!((x.cross(y) - z).length() < 1e-4, "right-handed frame");
        }
        // Eave drips hang from 3 m: box top at ground + 3.
        for p in a.iter().filter(|p| p.layer == 1 && p.half_size[1] == 0.7) {
            assert!((p.center[1] + p.half_size[1] - 4.0).abs() < 1e-4);
        }
        // Ground decals project straight down onto terrain receivers.
        let ground: Vec<_> = a.iter().filter(|p| p.layer == 2).collect();
        assert!(!ground.is_empty());
        for p in ground {
            assert!((p.axes[2][1] - 1.0).abs() < 1e-5);
            assert_eq!(p.receivers, RECEIVE_TERRAIN);
        }
        // The explicit item snaps to the ground.
        let item = a.last().unwrap();
        assert_eq!(item.center, [5.0, 1.0, 5.0]);
    }

    #[test]
    fn unknown_atlas_ids_and_bad_rules_are_errors() {
        let bad = decals(
            serde_json::json!({"rules": [{"id": "x", "anchor": "terrain", "atlas": ["nope"], "size_m": [1, 1, 1], "density_per_100m2": 1.0}]}),
        );
        let buildings: [BuildingAnchor; 0] = [];
        let sw = ScatterWorld {
            height: &flat,
            bounds: [-1.0, -1.0, 1.0, 1.0],
            water_level: None,
            layers: &[],
            buildings: &buildings,
            roads: &[],
            obstacles: &[],
        };
        let sc = Scatterer::new(sw);
        let world = DecalWorld {
            height: &flat,
            bounds: [-1.0, -1.0, 1.0, 1.0],
            water_level: None,
            anchors: &sc,
        };
        assert!(
            place_decals(&bad, &["a".into()], &world, 0)
                .unwrap_err()
                .to_string()
                .contains("unknown atlas entry")
        );
        let both = decals(
            serde_json::json!({"rules": [{"id": "x", "anchor": "building_wall", "atlas": ["a"], "size_m": [1, 1, 1], "density_per_100m2": 1.0, "step_m": 2.0}]}),
        );
        assert!(both.validate().is_err());
        let step_on_terrain = decals(
            serde_json::json!({"rules": [{"id": "x", "anchor": "terrain", "atlas": ["a"], "size_m": [1, 1, 1], "step_m": 2.0}]}),
        );
        assert!(step_on_terrain.validate().is_err());
    }

    #[test]
    fn procedural_masks_are_deterministic_bounded_and_fade_at_the_box_edge() {
        let blotch = ProceduralMask {
            kind: MaskKind::Blotch,
            coverage: 0.6,
            softness: 0.1,
            frequency: 4.0,
            seed: 3,
        };
        let band = ProceduralMask {
            kind: MaskKind::Band,
            coverage: 0.4,
            softness: 0.08,
            frequency: 6.0,
            seed: 9,
        };
        for m in [&blotch, &band] {
            for i in 0..=20 {
                for j in 0..=20 {
                    let v = mask_value(m, i as f32 / 20.0, j as f32 / 20.0);
                    assert!((0.0..=1.0).contains(&v));
                    assert_eq!(v, mask_value(m, i as f32 / 20.0, j as f32 / 20.0));
                }
            }
        }
        assert_eq!(
            mask_value(&blotch, 0.0, 0.5),
            0.0,
            "blotch is zero at the box edge"
        );
        assert!(
            mask_value(&blotch, 0.5, 0.5) > 0.5,
            "blotch is solid in the middle"
        );
        assert!(
            mask_value(&band, 0.5, 0.98) > 0.6,
            "band is solid at the bottom"
        );
        assert!(
            mask_value(&band, 0.5, 0.05) < 0.05,
            "band is clear at the top"
        );
        // Band tiles horizontally (periodic noise).
        assert!((mask_value(&band, 0.0, 0.7) - mask_value(&band, 1.0, 0.7)).abs() < 1e-4);
    }

    #[test]
    fn default_atlas_prefers_explicit_then_override_then_project_pack_without_legacy_fallback() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project-assets");
        let base = tmp.path().join("worlds");
        let override_atlas = tmp.path().join("override/atlas.json");
        let pack = root.join("packs/d1-surface-decals");
        let packed = pack.join("decals/atlas.json");
        // Without the installed project pack, resolve_default_atlas points at the expected pack
        // path with no pack PBR dir rather than falling back to legacy tools_root/assets/decals.
        assert_eq!(
            resolve_default_atlas(&root, None),
            (packed.clone(), None)
        );
        assert_eq!(
            resolve_atlas_path(&base, Some("custom/atlas.json"), &root),
            (base.join("custom/atlas.json"), None)
        );
        assert_eq!(
            resolve_default_atlas(&root, Some(override_atlas.as_os_str())),
            (override_atlas.clone(), None)
        );

        std::fs::create_dir_all(packed.parent().unwrap())?;
        std::fs::write(&packed, b"pack")?;
        assert_eq!(
            resolve_default_atlas(&root, None),
            (packed, Some(pack.join("pbr")))
        );
        assert_eq!(
            resolve_default_atlas(&root, Some(override_atlas.as_os_str())),
            (override_atlas, None)
        );
        Ok(())
    }

    #[test]
    fn packed_atlas_uses_hash_checked_pack_and_base_sets() -> Result<()> {
        use sha2::{Digest, Sha256};

        let tmp = tempfile::tempdir()?;
        let pack = tmp.path().join("pack/pbr");
        let base = tmp.path().join("base/pbr");
        let write_set = |dir: &Path, id: &str, color| -> Result<serde_json::Value> {
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                16,
                16,
                image::Rgba(color),
            ))
            .write_to(&mut png, image::ImageFormat::Png)?;
            let bytes = png.into_inner();
            let set = dir.join(id);
            std::fs::create_dir_all(&set)?;
            std::fs::write(set.join("albedo.png"), &bytes)?;
            Ok(serde_json::json!({
                "source": "fixture", "source_url": "https://example.invalid",
                "license": "CC0-1.0", "world_size_m": 1, "roles": [],
                "files": {"albedo": {"path": "albedo.png", "sha256": format!("{:x}", Sha256::digest(bytes))}}
            }))
        };
        let packed_set = write_set(&pack, "stain", [200, 0, 0, 255])?;
        let shadowed_set = write_set(&base, "stain", [0, 200, 0, 255])?;
        let shore_set = write_set(&base, "shore", [0, 0, 200, 255])?;
        for (path, sets) in [
            (
                pack.join("manifest.decals.json"),
                serde_json::json!({"stain": packed_set}),
            ),
            (
                base.join("manifest.json"),
                serde_json::json!({"stain": shadowed_set, "shore": shore_set}),
            ),
        ] {
            std::fs::write(
                path,
                serde_json::json!({"schema": "rge-pbr-library/0.1", "sets": sets}).to_string(),
            )?;
        }
        let desc: DecalAtlasDesc = serde_json::from_value(serde_json::json!({
            "schema": ATLAS_SCHEMA, "layer_size": 16, "entries": {
                "a": {"pbr": "stain", "mask": "full"}, "b": {"pbr": "shore", "mask": "full"}
            }
        }))?;
        let images = build_atlas_from_libraries(&desc, Some(&pack), Some(&base))?;
        assert_eq!(images.ids, ["a", "b"]);
        assert_eq!(&images.albedo[0].rgba[..4], &[200, 0, 0, 255]);
        assert_eq!(&images.albedo[1].rgba[..4], &[0, 0, 200, 255]);
        let legacy = build_atlas_from_libraries(&desc, None, Some(&base))?;
        assert_eq!(&legacy.albedo[0].rgba[..4], &[0, 200, 0, 255]);
        assert!(build_atlas_from_libraries(&desc, Some(&pack), None).is_err());

        std::fs::write(pack.join("stain/albedo.png"), b"tampered")?;
        let err = build_atlas_from_libraries(&desc, Some(&pack), Some(&base)).unwrap_err();
        assert!(format!("{err:#}").contains("ASSET_HASH_MISMATCH"));
        Ok(())
    }

    #[test]
    fn installed_atlas_parses_and_builds_when_present() -> Result<()> {
        // The atlas ships in a decal pack (ADR-024); without it there is nothing to check.
        let root =
            crate::project_assets::default_asset_root(&crate::tools_root().join("examples/worlds"));
        let (path, pack_pbr) = resolve_atlas_path(&root, None, &root);
        if !path.is_file() {
            return Ok(());
        }
        let desc = load_atlas_desc(&path)?;
        let Some(dir) = pbr_library::library_dir() else {
            return Ok(());
        };
        if !dir.join("manifest.json").is_file() {
            return Ok(());
        }
        let atlas = build_atlas_with_pack(&desc, pack_pbr.as_deref())?;
        assert_eq!(atlas.ids.len(), desc.entries.len());
        for ((id, a), x) in atlas.ids.iter().zip(&atlas.albedo).zip(&atlas.aux) {
            eprintln!("atlas layer {id}");
            assert_eq!((a.width, a.height), (desc.layer_size, desc.layer_size));
            assert_eq!(a.rgba.len(), x.rgba.len());
            // Every layer has transparent and opaque texels (a real mask, not a full quad).
            let alpha: Vec<u8> = a.rgba.chunks(4).map(|p| p[3]).collect();
            let (lo, hi) = (
                alpha.iter().min().copied().unwrap(),
                alpha.iter().max().copied().unwrap(),
            );
            assert!(lo < 16 && hi > 128, "layer alpha range {lo}..{hi}");
        }
        Ok(())
    }

    #[test]
    fn parallax_desc_parses_and_validates_bounds() {
        let ok: WeatheringDesc = serde_json::from_value(serde_json::json!({
            "parallax": {"scale_m": 0.045, "fade_m": [10.0, 24.0], "steps": 6}
        }))
        .unwrap();
        assert!(ok.validate().is_ok());

        for bad_json in [
            serde_json::json!({"parallax": {"scale_m": -0.01}}),
            serde_json::json!({"parallax": {"scale_m": 0.5}}),
            serde_json::json!({"parallax": {"scale_m": 0.04, "fade_m": [20.0, 10.0]}}),
            serde_json::json!({"parallax": {"scale_m": 0.04, "steps": 1}}),
            serde_json::json!({"parallax": {"scale_m": 0.04, "steps": 32}}),
        ] {
            let bad: WeatheringDesc = serde_json::from_value(bad_json).unwrap();
            assert!(bad.validate().is_err());
        }
    }
}
