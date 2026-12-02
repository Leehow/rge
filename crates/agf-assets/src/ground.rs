//! Typed ground-cover contract. World building and map baking are separate concerns.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundDesc {
    /// Map texel size in metres.
    #[serde(default = "d_cell")]
    pub cell_m: f64,
    /// `[min_x, min_z, max_x, max_z]`; defaults to the first patch's rect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect_m: Option<[f64; 4]>,
    /// Externally baked maps (PNG, RGBA8, linear RGBA8 biome/road channels) replacing the engine bake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maps: Option<GroundMapFiles>,
    /// Scanned set per terrain slot (`grass`, `road`, `sand`, `forest`, `rock`); unnamed slots keep
    /// their default library role (`terrain:<slot>`, road = `terrain:road`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub layers: std::collections::BTreeMap<String, GroundLayerSource>,
    #[serde(default)]
    pub tint: GroundTintDesc,
    #[serde(default)]
    pub biomes: GroundBiomeDesc,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road: Option<GroundRoadDesc>,
    #[serde(default)]
    pub grass: GroundGrassDesc,
    /// Detail normal strength near the camera (0 = off) and its fade distance.
    #[serde(default = "d_detail")]
    pub detail_normal: f64,
    #[serde(default = "d_detail_fade")]
    pub detail_fade_m: f64,
    /// Stochastic hex tiling of the scanned ground layers.
    #[serde(default = "d_true")]
    pub hex_tiling: bool,
    #[serde(default = "d_seed")]
    pub seed: u64,
}

/// Where one terrain slot's scanned set comes from: a role of the PBR library, or a set id in
/// another `rge-pbr-library/0.1` directory (`library`: a path relative to the world file, or
/// `pack:<name>` for an installed pack's `pbr/`). `grade` = (saturation, linear rgb gain) applied
/// at load; none = the scan as captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundLayerSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<GroundGrade>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundGrade {
    pub saturation: f64,
    pub gain: [f64; 3],
}

/// Terrain slot names in renderer order.
pub const GROUND_SLOTS: [&str; 5] = ["grass", "road", "sand", "forest", "rock"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundMapFiles {
    pub biome: String,
    pub road: String,
}

/// Macro colour variation shared by soil and grass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundTintDesc {
    #[serde(default = "d_one")]
    pub strength: f64,
    /// Lightness patches: feature size and amplitude (0..1 of the map range).
    #[serde(default = "d_light_scale")]
    pub lightness_scale_m: f64,
    #[serde(default = "d_light_amp")]
    pub lightness: f64,
    /// Lush / dry patches: feature size and amplitude; hollows (concave ground) and ground near
    /// the water line read lusher, crests drier, by `curvature`.
    #[serde(default = "d_lush_scale")]
    pub lush_scale_m: f64,
    #[serde(default = "d_lush_amp")]
    pub lush: f64,
    #[serde(default = "d_one")]
    pub curvature: f64,
    /// Overall bias (-1 dry .. +1 lush).
    #[serde(default)]
    pub bias: f64,
}

/// Biome masks besides meadow (meadow is what is left).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundBiomeDesc {
    /// Forest-floor (litter) patches: coverage 0..1 of the noise field, feature size; hollows
    /// collect more litter by `forest_hollows`.
    #[serde(default)]
    pub forest_floor: f64,
    #[serde(default = "d_forest_scale")]
    pub forest_scale_m: f64,
    #[serde(default = "d_half")]
    pub forest_hollows: f64,
    /// Gravel / thin soil on slopes between these angles and on convex crests.
    #[serde(default = "d_gravel_slope")]
    pub gravel_slope_deg: [f64; 2],
    #[serde(default = "d_half")]
    pub gravel_crests: f64,
    /// Bare patches in the meadow (0 = closed sward) and their size.
    #[serde(default = "d_bare")]
    pub bare_patches: f64,
    #[serde(default = "d_bare_scale")]
    pub bare_scale_m: f64,
}

/// Roads written into the terrain layers (soft verge, ruts, grass crown).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundRoadDesc {
    /// Compound road ribbons are not drawn; their paths go into the map instead.
    #[serde(default = "d_true")]
    pub replace_ribbons: bool,
    /// Width of roads that carry none (world `roads[]` use their own).
    #[serde(default = "d_road_width")]
    pub width_m: f64,
    /// Soft edge half-band and the worn verge beyond it.
    #[serde(default = "d_soft")]
    pub soft_m: f64,
    #[serde(default = "d_verge")]
    pub verge_m: f64,
    #[serde(default = "d_rut_offset")]
    pub rut_offset: f64,
    #[serde(default = "d_rut_width")]
    pub rut_width: f64,
    #[serde(default = "d_rut_depth")]
    pub rut_depth_m: f64,
    #[serde(default = "d_crown")]
    pub crown_grass: f64,
    #[serde(default = "d_breakup")]
    pub edge_breakup: f64,
}

/// Dense instanced meadow grass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundGrassDesc {
    /// Clumps per square metre on full meadow (each clump is several blades).
    #[serde(default = "d_density")]
    pub density_per_m2: f64,
    #[serde(default = "d_radius")]
    pub radius_m: f64,
    #[serde(default = "d_fade")]
    pub fade_m: f64,
    #[serde(default = "d_height")]
    pub height_m: [f64; 2],
    /// Clumping: 0 = uniform, 1 = strong tussocks and gaps.
    #[serde(default = "d_half")]
    pub clumping: f64,
    /// Fraction of clumps that are flower clumps, gathered in drifts.
    #[serde(default = "d_flowers")]
    pub flowers: f64,
    /// Upper bound on instances (memory guard).
    #[serde(default = "d_max_inst")]
    pub max_instances: u32,
    /// Instances drawn per frame at most, nearest cells first (frame-time budget).
    #[serde(default = "d_draw_budget")]
    pub draw_budget: u32,
    /// Feature size of the tussock / gap noise (metres) and the size spread it drives: clump
    /// heights range over `size_variation` x (max / min).
    #[serde(default = "d_clump_scale")]
    pub clump_scale_m: f64,
    #[serde(default = "d_size_var")]
    pub size_variation: f64,
    /// Whole-clump lean range in degrees (random direction).
    #[serde(default = "d_lean")]
    pub lean_deg: [f64; 2],
    /// Short turf carpet drawn procedurally around the camera from the ground map (no instance
    /// buffer): covers the meadow so soil does not read between the tufts.
    #[serde(default)]
    pub turf: GroundTurfDesc,
    /// Sparse tall seed heads in drifts.
    #[serde(default)]
    pub seed_heads: GroundSeedDesc,
    /// Linear albedo of the blades (e.g. the mean of a baked meadow-card atlas); absent = measured
    /// on the meadow layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_albedo_linear: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundTurfDesc {
    /// Turf clumps per square metre (0 = off).
    #[serde(default = "d_turf_density")]
    pub density_per_m2: f64,
    #[serde(default = "d_turf_height")]
    pub height_m: [f64; 2],
    /// Drawn within this distance of the camera.
    #[serde(default = "d_turf_radius")]
    pub radius_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundSeedDesc {
    #[serde(default = "d_seed_density")]
    pub density_per_m2: f64,
    #[serde(default = "d_seed_height")]
    pub height_m: [f64; 2],
    /// Drift feature size (metres) and the share of the meadow the drifts cover.
    #[serde(default = "d_drift")]
    pub drift_scale_m: f64,
    #[serde(default = "d_drift_cover")]
    pub coverage: f64,
}
impl Default for GroundTurfDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}
impl Default for GroundSeedDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}
fn d_draw_budget() -> u32 {
    250_000
}
fn d_clump_scale() -> f64 {
    3.0
}
fn d_size_var() -> f64 {
    2.5
}
fn d_lean() -> [f64; 2] {
    [0.0, 22.0]
}
fn d_turf_density() -> f64 {
    0.0
}
fn d_turf_height() -> [f64; 2] {
    [0.05, 0.1]
}
fn d_turf_radius() -> f64 {
    16.0
}
fn d_seed_density() -> f64 {
    0.0
}
fn d_seed_height() -> [f64; 2] {
    [0.5, 0.85]
}
fn d_drift() -> f64 {
    6.0
}
fn d_drift_cover() -> f64 {
    0.3
}

fn d_cell() -> f64 {
    0.25
}
fn d_detail() -> f64 {
    0.6
}
fn d_detail_fade() -> f64 {
    9.0
}
fn d_true() -> bool {
    true
}
fn d_seed() -> u64 {
    7
}
fn d_one() -> f64 {
    1.0
}
fn d_half() -> f64 {
    0.5
}
fn d_light_scale() -> f64 {
    24.0
}
fn d_light_amp() -> f64 {
    0.5
}
fn d_lush_scale() -> f64 {
    16.0
}
fn d_lush_amp() -> f64 {
    0.6
}
fn d_forest_scale() -> f64 {
    14.0
}
fn d_gravel_slope() -> [f64; 2] {
    [22.0, 34.0]
}
fn d_bare() -> f64 {
    0.15
}
fn d_bare_scale() -> f64 {
    3.0
}
fn d_road_width() -> f64 {
    3.0
}
fn d_soft() -> f64 {
    0.35
}
fn d_verge() -> f64 {
    0.9
}
fn d_rut_offset() -> f64 {
    0.45
}
fn d_rut_width() -> f64 {
    0.16
}
fn d_rut_depth() -> f64 {
    0.06
}
fn d_crown() -> f64 {
    0.55
}
fn d_breakup() -> f64 {
    0.35
}
fn d_density() -> f64 {
    14.0
}
fn d_radius() -> f64 {
    45.0
}
fn d_fade() -> f64 {
    22.0
}
fn d_height() -> [f64; 2] {
    [0.22, 0.5]
}
fn d_flowers() -> f64 {
    0.03
}
fn d_max_inst() -> u32 {
    600_000
}

impl Default for GroundTintDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}
impl Default for GroundBiomeDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}
impl Default for GroundGrassDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}
impl Default for GroundRoadDesc {
    fn default() -> Self {
        serde_json::from_str("{}").unwrap()
    }
}

impl GroundDesc {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.cell_m >= 0.05 && self.cell_m <= 4.0,
            "ground.cell_m must be in 0.05..=4"
        );
        if let Some(r) = self.rect_m {
            ensure!(
                r[2] > r[0] && r[3] > r[1],
                "ground.rect_m must be [min_x, min_z, max_x, max_z]"
            );
        }
        let g = &self.grass;
        ensure!(
            g.density_per_m2 >= 0.0 && g.density_per_m2 <= 80.0,
            "ground.grass.density_per_m2 must be in 0..=80"
        );
        ensure!(
            g.height_m[0] > 0.0 && g.height_m[1] >= g.height_m[0],
            "ground.grass.height_m must be [lo, hi] > 0"
        );
        ensure!(
            g.fade_m > 0.0 && g.radius_m >= g.fade_m,
            "ground.grass needs 0 < fade_m <= radius_m"
        );
        ensure!(
            (0.0..=1.0).contains(&g.flowers) && (0.0..=1.0).contains(&g.clumping),
            "ground.grass flowers / clumping must be in 0..=1"
        );
        ensure!(
            g.size_variation >= 1.0 && g.clump_scale_m > 0.0,
            "ground.grass: size_variation >= 1, clump_scale_m > 0"
        );
        ensure!(
            g.turf.density_per_m2 >= 0.0 && g.turf.density_per_m2 <= 400.0 && g.turf.radius_m > 0.0,
            "ground.grass.turf: density 0..=400, radius > 0"
        );
        ensure!(
            g.turf.height_m[0] > 0.0 && g.turf.height_m[1] >= g.turf.height_m[0],
            "ground.grass.turf.height_m must be [lo, hi] > 0"
        );
        for (slot, src) in &self.layers {
            ensure!(
                GROUND_SLOTS.contains(&slot.as_str()),
                "ground.layers: unknown slot `{slot}` (known: {GROUND_SLOTS:?})"
            );
            ensure!(
                src.role.is_some() != (src.library.is_some() && src.set.is_some())
                    && (src.library.is_some() == src.set.is_some()),
                "ground.layers.{slot}: give either `role` or `library` + `set`"
            );
        }
        let b = &self.biomes;
        ensure!(
            b.gravel_slope_deg[1] > b.gravel_slope_deg[0],
            "ground.biomes.gravel_slope_deg must be [lo, hi]"
        );
        Ok(())
    }
}
