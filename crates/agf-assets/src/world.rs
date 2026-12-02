//! `agf-world/0.1`: declarative world description (terrain, layers, scatter, roads, cameras).
//!
//! Engine code never embeds scene content; a scene is one `*.world.json` file validated here.
//! World space: X/Z are metres, the terrain is centred on the origin, Y is up.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, path::{Path, PathBuf}, sync::LazyLock};

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema =
        serde_json::from_str(include_str!("../../../schemas/agf-world-v0.1.schema.json")).unwrap();
    jsonschema::options().build(&schema).expect("bundled world schema")
});

pub const WORLD_SCHEMA: &str = "agf-world/0.1";

/// One link in a world file's `extends` chain, ordered root/ancestor first and child/leaf last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldChainEntry {
    /// Directory containing this world file.
    pub dir: PathBuf,
    /// Effective world id at this step (its own `"id"` or inherited from its parent).
    pub world_id: String,
    /// Path to this world file on disk.
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldDesc {
    pub schema: String,
    pub id: String,
    pub terrain: agf_wb_terrain::TerrainDesc,
    #[serde(default)]
    pub layers: Vec<agf_wb_scatter::LayerDesc>,
    #[serde(default)]
    pub scatter: Vec<agf_wb_scatter::ScatterDesc>,
    #[serde(default)]
    pub roads: Vec<RoadDesc>,
    #[serde(default)]
    pub settlements: Vec<SettlementDesc>,
    #[serde(default)]
    pub sky: Option<SkyDesc>,
    /// Opt-in continuous 24h solar/lunar day-night cycle; absent = off (legacy static presets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_cycle: Option<DayCycleDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere: Option<AtmosphereDesc>,
    /// Authored terrain regions blended into the generated near field (see [`TerrainPatchDesc`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patches: Vec<TerrainPatchDesc>,
    #[serde(default)]
    pub cameras: Vec<CameraDesc>,
    /// Per-building generator style overrides, keyed by the placed building's object id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buildings: Vec<BuildingDesc>,
    /// Water look overrides applied on top of the time-of-day preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<WaterDesc>,
    /// Opt-in ambient wind; absent preserves the legacy vegetation path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wind: Option<WorldWindDesc>,
    /// Procedural pole flags or hanging banners, anchored in world space or to a named shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<WindFlagDesc>,
    /// Render-path data: temporal resolve/upscale and auto exposure (docs/08 §8.3c).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderDesc>,
    /// Surface weathering: grime, moss, wetness/puddles (docs/08 §8.3e). Absent = off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weathering: Option<crate::surface::WeatheringDesc>,
    /// Model weathering families JSON path relative to the world file (WEATHER, docs/08 §8.3w).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_families: Option<String>,
    /// Projected decals: atlas, placement rules on scatter anchors, explicit items (§8.3e).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decals: Option<crate::surface::DecalsDesc>,
    /// Growth-rule tree species and their LOD / impostor settings (docs/08 §8.3g).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trees: Option<TreesDesc>,
    /// Bounce light from camera-centred irradiance probe cascades (docs/08 §8.3h, ADR-021).
    /// Absent: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gi: Option<GiDesc>,
    /// World-scale forest: biome rules driving near trees, impostors and the terrain canopy
    /// (docs/08 §8.3n, ADR-036). Absent: no forest (existing worlds are unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forest: Option<crate::forest::ForestDesc>,
    /// Near-field ground cover: biome / road / tint masks for the scanned terrain layers and
    /// dense meadow grass placed from them (docs/08 §8.3q). Absent: per-vertex layer weights and
    /// the legacy grass (existing worlds are unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<crate::ground::GroundDesc>,
    /// Model libraries this world resolves module / prop ids in, in order, before the ones the
    /// environment names (`AGF_MODULE_LIBRARY`): a path relative to the world file, or
    /// `pack:<id>@<version>` from the project's asset lock (version optional when unambiguous).
    /// Missing libraries are reported and skipped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_libraries: Vec<String>,
    /// Pieces placed along polylines that follow the terrain: field walls, tumbled stones,
    /// broken fences, verge plants. Each expands into `props`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prop_lines: Vec<PropLineDesc>,
    /// Fortified compounds planned by `agf compound plan` (`rge-compound/0.1`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compounds: Vec<CompoundRef>,
    /// Terrain stamps applied to the near field and any patch (e.g. the far castle's crag).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relief: Vec<agf_wb_ground::ReliefDesc>,
    /// Open ground kept free of scattered and patch vegetation (a view corridor, a meadow):
    /// `[x, z, radius]` in metres.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clearings: Vec<[f64; 3]>,
    /// Module-library models placed on the ground (barrels, boulders, a framing tree…).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<PropDesc>,
    /// Grounding lint tolerances for placed library assets (defaults apply when absent; the
    /// lint runs on every world).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grounding: Option<GroundingDesc>,
    /// Windmills (stone tower + turning sails) placed on the ground.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windmills: Vec<WindmillDesc>,
    /// Animals simulated on the CPU and drawn instanced (first step: bird flocks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wildlife: Option<WildlifeDesc>,
    /// Volumetric cloud layer (ADR-025, docs/08 §8.3j); absent = no layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clouds: Option<crate::world_cinematic::CloudsDesc>,
    /// Placed models with optional keyframed paths, clips and surface overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actors: Vec<crate::world_cinematic::ActorDesc>,
    /// Keyframed camera paths for cinematic capture (`agf capture --path`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub camera_paths: Vec<crate::world_cinematic::CameraPathDesc>,
    /// Opt-in GPU compute grass scatter + indirect draw (default `None` / disabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_scatter: Option<GpuScatterDesc>,
    /// Continuous ambient particles; absent leaves existing worlds unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub particles: Option<agf_core::particles::WorldParticlesDesc>,
    /// Opt-in global four-season shading and ambient particles; absent is strictly OFF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season_fx: Option<SeasonDesc>,
    /// `extends` chain (root ancestor first, this world last) populated by [`load_world`].
    /// Empty when decoded directly from bytes via [`load_world_bytes`].
    #[serde(skip)]
    pub extends_chain: Vec<WorldChainEntry>,
}

impl WorldDesc {
    /// Returns `true` when opt-in GPU compute grass scatter is enabled for this world (either via
    /// `world.gpu_scatter.enabled` or on any `generator: "grass"` scatter rule).
    pub fn gpu_scatter_enabled(&self) -> bool {
        self.gpu_scatter.as_ref().is_some_and(|g| g.enabled)
            || self.scatter.iter().any(|r| {
                r.gpu_scatter
                    && matches!(
                        &r.source,
                        Some(ScatterSource::Generator { generator, .. }) if generator == "grass"
                    )
            })
    }

    /// Asset-policy lookup chain `(dir, world_id)` ordered root-to-leaf.
    ///
    /// Worlds loaded from disk via [`load_world`] walk their full `extends` chain; worlds decoded
    /// from raw bytes fall back to the single `(base_dir, &self.id)` entry.
    pub fn policy_chain(&self, base_dir: &Path) -> Vec<(PathBuf, String)> {
        if self.extends_chain.is_empty() {
            vec![(base_dir.to_path_buf(), self.id.clone())]
        } else {
            self.extends_chain
                .iter()
                .map(|e| {
                    let id = if e.world_id.is_empty() {
                        self.id.clone()
                    } else {
                        e.world_id.clone()
                    };
                    (e.dir.clone(), id)
                })
                .collect()
        }
    }
}

/// Opt-in global four-season shading & ambient particle configuration (`WorldDesc::season_fx`).
///
/// Absent (`None`) leaves worlds strictly default-OFF (`SeasonState::default()`, all uniform
/// fields `0.0`, 0 px diff, 100% world digest parity). Existing `trees.season` /
/// `trees.season_variants` remain independently supported for static species swaps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeasonDesc {
    /// Named cardinal season (`spring` | `summer` | `autumn` | `winter`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<agf_core::season::Season>,
    /// Continuous phase in `[0.0, 4.0)` (`0=Spring, 1=Summer, 2=Autumn, 3=Winter`); overrides `season`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f32>,
    /// Full 4-season cycle duration in seconds (`0` = static, no automatic advancement).
    #[serde(default)]
    pub cycle_length_s: f32,
    /// Optional explicit winter snow cover override `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow_cover: Option<f32>,
    /// Optional explicit autumn foliage shift override `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autumn_foliage: Option<f32>,
    /// Optional explicit spring bloom override `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring_bloom: Option<f32>,
    /// Optional explicit winter ice cover override `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ice_cover: Option<f32>,
    /// Optional altitude floor (m) for seasonal snow accumulation (default `-1000.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow_altitude_m: Option<f32>,
    /// Optional slope falloff sharpness multiplier for snow shedding (default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snow_slope_sharpness: Option<f32>,
    /// Optional seasonal foliage tint intensity multiplier (default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_tint_strength: Option<f32>,
    /// Synthesize built-in seasonal ambient particles (snowflakes, fallen leaves, spring petals).
    #[serde(default)]
    pub particles: bool,
}

impl Default for SeasonDesc {
    fn default() -> Self {
        Self {
            season: None,
            phase: None,
            cycle_length_s: 0.0,
            snow_cover: None,
            autumn_foliage: None,
            spring_bloom: None,
            ice_cover: None,
            snow_altitude_m: None,
            snow_slope_sharpness: None,
            leaf_tint_strength: None,
            particles: false,
        }
    }
}

impl SeasonDesc {
    /// Resolve this declarative descriptor into the GPU-ready [`agf_core::season::SeasonState`].
    pub fn resolve(&self) -> agf_core::season::SeasonState {
        let base_phase = self
            .phase
            .or_else(|| self.season.map(agf_core::season::Season::phase))
            .unwrap_or_else(|| agf_core::season::Season::Summer.phase());
        let mut s = agf_core::season::SeasonState::from_phase(base_phase);
        if let Some(v) = self.snow_cover {
            s.snow_cover = v.clamp(0.0, 1.0);
        }
        if let Some(v) = self.autumn_foliage {
            s.autumn_foliage = v.clamp(0.0, 1.0);
        }
        if let Some(v) = self.spring_bloom {
            s.spring_bloom = v.clamp(0.0, 1.0);
        }
        if let Some(v) = self.ice_cover {
            s.ice_cover = v.clamp(0.0, 1.0);
        }
        if let Some(v) = self.snow_altitude_m {
            s.snow_altitude_m = v;
        }
        if let Some(v) = self.snow_slope_sharpness {
            s.snow_slope_sharpness = v.clamp(0.1, 4.0);
        }
        if let Some(v) = self.leaf_tint_strength {
            s.leaf_tint_strength = v.clamp(0.0, 2.0);
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldWindDesc {
    #[serde(default)]
    pub dir_deg: f32,
    #[serde(default)]
    pub speed_m_s: f32,
    #[serde(default)]
    pub gust_strength: f32,
    #[serde(default = "d_wind_period")]
    pub gust_period_s: f32,
    #[serde(default)]
    pub turbulence: f32,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub altitude_gradient: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotors: Vec<agf_core::wind::WindRotor>,
}

fn d_wind_period() -> f32 {
    8.0
}

impl WorldWindDesc {
    pub fn field(&self) -> agf_core::wind::WindField {
        agf_core::wind::WindField {
            dir_deg: self.dir_deg,
            speed_m_s: self.speed_m_s,
            gust_strength: self.gust_strength,
            gust_period_s: self.gust_period_s,
            turbulence: self.turbulence,
            seed: self.seed,
            altitude_gradient: self.altitude_gradient,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindFlagDesc {
    pub id: String,
    pub at_m: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach_to: Option<String>,
    #[serde(default = "d_flag_kind")]
    pub kind: String,
    #[serde(default = "d_pole_h")]
    pub pole_height_m: f64,
    #[serde(default = "d_cloth_size")]
    pub cloth_size_m: [f64; 2],
    #[serde(default)]
    pub yaw_deg: f64,
    #[serde(default = "d_flag_color")]
    pub color_srgb: [f64; 3],
    #[serde(default, skip_serializing_if = "FlagMotion::is_shader")]
    pub motion: FlagMotion,
}

fn d_flag_kind() -> String {
    "pole".into()
}
fn d_pole_h() -> f64 {
    4.8
}
fn d_cloth_size() -> [f64; 2] {
    [3.2, 1.5]
}
fn d_flag_color() -> [f64; 3] {
    [0.54, 0.18, 0.16]
}

/// Shader wave by default; CPU cloth is opt-in for side-by-side comparison.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagMotion {
    #[default]
    Shader,
    Cloth,
}

impl FlagMotion {
    fn is_shader(&self) -> bool {
        *self == Self::Shader
    }
}

/// Opt-in GPU compute grass scatter configuration (default disabled).
///
/// Toggling `enabled`, changing `region_m`, or changing `max_instances` triggers a structural
/// world rebuild (`RebuildTier::TerrainCached`). Tuning pure density/scale/falloff/colour
/// parameters while enabled updates GPU compute uniforms directly (`RebuildTier::UniformOnly`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuScatterDesc {
    #[serde(default)]
    pub enabled: bool,
    /// Optional world-space scatter region `[min_x, min_z, max_x, max_z]` in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_m: Option<[f64; 4]>,
    /// Nominal grass tufts per square metre (default `12.0`).
    #[serde(default = "d_gpu_scatter_density")]
    pub density_per_m2: f64,
    /// Maximum grass visibility radius from the camera in metres (default `110.0`).
    #[serde(default = "d_gpu_scatter_radius")]
    pub radius_m: f64,
    /// Distance in metres where smooth far density/LOD falloff begins (default `45.0`).
    #[serde(default = "d_gpu_scatter_fade")]
    pub fade_m: f64,
    /// Tuft width/scale range `[min, max]` (default `[0.54, 0.90]`).
    #[serde(default = "d_gpu_scatter_scale")]
    pub scale: [f64; 2],
    /// Tuft height scale range `[min, max]` (default `[0.42, 0.85]`).
    #[serde(default = "d_gpu_scatter_height_scale")]
    pub height_scale: [f64; 2],
    /// Voronoi tussock clumping factor `0..=1` (default `0.62`).
    #[serde(default = "d_gpu_scatter_clumping")]
    pub clumping: f64,
    /// Wildflower probability `0..=1` (default `0.11`).
    #[serde(default = "d_gpu_scatter_flowers")]
    pub flowers: f64,
    /// Minimum terrain surface normal Y (`cos(max_slope)`, default `0.78`).
    #[serde(default = "d_gpu_scatter_min_normal_y")]
    pub min_normal_y: f64,
    /// Warmth/hue shift applied to blade `hue_var` in `-0.5..=0.5` (default `0.0`).
    #[serde(default)]
    pub hue_bias: f64,
    /// Integer deterministic seed (`0` derives from `terrain.seed`).
    #[serde(default)]
    pub seed: u32,
    /// Maximum GPU instance buffer capacity (default `524_288`).
    #[serde(default = "d_gpu_scatter_max_instances")]
    pub max_instances: u32,
}

impl Default for GpuScatterDesc {
    fn default() -> Self {
        Self {
            enabled: false,
            region_m: None,
            density_per_m2: d_gpu_scatter_density(),
            radius_m: d_gpu_scatter_radius(),
            fade_m: d_gpu_scatter_fade(),
            scale: d_gpu_scatter_scale(),
            height_scale: d_gpu_scatter_height_scale(),
            clumping: d_gpu_scatter_clumping(),
            flowers: d_gpu_scatter_flowers(),
            min_normal_y: d_gpu_scatter_min_normal_y(),
            hue_bias: 0.0,
            seed: 0,
            max_instances: d_gpu_scatter_max_instances(),
        }
    }
}

fn d_gpu_scatter_density() -> f64 {
    4.5
}
fn d_gpu_scatter_radius() -> f64 {
    85.0
}
fn d_gpu_scatter_fade() -> f64 {
    45.0
}
fn d_gpu_scatter_scale() -> [f64; 2] {
    [0.46, 0.76]
}
fn d_gpu_scatter_height_scale() -> [f64; 2] {
    [0.48, 0.76]
}
fn d_gpu_scatter_clumping() -> f64 {
    0.62
}
fn d_gpu_scatter_flowers() -> f64 {
    0.11
}
fn d_gpu_scatter_min_normal_y() -> f64 {
    // cos(34 deg), matching CPU `meadow-grass` slope_deg: [0, 34].
    0.8290376
}
fn d_gpu_scatter_max_instances() -> u32 {
    524_288
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindmillDesc {
    pub id: String,
    pub at_m: [f64; 2],
    #[serde(default)]
    pub yaw_deg: f64,
    #[serde(default = "d_one_f")]
    pub scale: f64,
    /// Sail speed in radians per second.
    #[serde(default = "d_mill_speed")]
    pub speed: f64,
    /// Module-library model id to place instead of the generator windmill (static sails).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}
fn d_one_f() -> f64 {
    1.0
}
fn d_mill_speed() -> f64 {
    0.5
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WildlifeDesc {
    #[serde(default)]
    pub flocks: Vec<FlockDesc>,
}

/// A boid flock circling an area. Altitudes are world Y in metres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlockDesc {
    pub id: String,
    pub count: u32,
    pub center_m: [f64; 2],
    pub radius_m: f64,
    pub altitude_m: [f64; 2],
    #[serde(default = "d_bird_speed")]
    pub speed_mps: f64,
    #[serde(default = "d_bird_span")]
    pub span_m: f64,
    #[serde(default = "d_bird_seed")]
    pub seed: u64,
}
fn d_bird_speed() -> f64 {
    9.0
}
fn d_bird_span() -> f64 {
    0.7
}
fn d_bird_seed() -> u64 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliffDressing {
    /// Module-library model ids, cycled by the seed.
    pub models: Vec<String>,
    #[serde(default = "d_cliff_spacing")]
    pub spacing_m: f64,
    /// Uniform scale range applied to each rock.
    #[serde(default = "d_cliff_scale")]
    pub scale: [f64; 2],
    /// Distance outside the curtain; `sink_m` is how far the rock's top sits below the ground
    /// line at that point (0 = flush, the face hangs down the cliff).
    #[serde(default = "d_cliff_offset")]
    pub offset_m: f64,
    #[serde(default = "d_cliff_sink")]
    pub sink_m: f64,
    /// Only curtain runs whose outward normal points at least this much toward the cliff side.
    #[serde(default = "d_cliff_facing")]
    pub min_facing: f64,
    #[serde(default)]
    pub seed: u64,
    /// Slope rule: rocks over every steep face of the compound's ground (not only under the
    /// curtain), so the crag reads as rock instead of stretched terrain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope: Option<SlopeDressing>,
}

/// Rocks on steep ground: a jittered grid over `region_m` (default: the compound's relief
/// bounds); cells whose ground slope is inside `slope_deg` get a rock `height_m` tall, its +Z
/// turned down the fall line (± `yaw_jitter_deg`), pushed `proud_m` out of the face and seated
/// at the lowest ground under it minus `sink_m`. Cells inside the outer ward (plus
/// `ward_margin_m`) or within `road_clear_m` of the road are skipped. With `face_toward_m`,
/// only faces whose fall line points toward that point by at least `min_facing` are dressed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlopeDressing {
    pub slope_deg: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_m: Option<[f64; 4]>,
    #[serde(default = "d_slope_spacing")]
    pub spacing_m: f64,
    pub height_m: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_toward_m: Option<[f64; 2]>,
    #[serde(default)]
    pub min_facing: f64,
    #[serde(default)]
    pub proud_m: f64,
    #[serde(default)]
    pub sink_m: f64,
    #[serde(default = "d_slope_ward_margin")]
    pub ward_margin_m: f64,
    #[serde(default = "d_slope_road_clear")]
    pub road_clear_m: f64,
    #[serde(default = "d_slope_yaw_jitter")]
    pub yaw_jitter_deg: f64,
    /// Lowest ground height a rock may stand on (keeps rocks out of the river bed).
    #[serde(default = "d_slope_min_ground")]
    pub min_ground_m: f64,
}
fn d_slope_spacing() -> f64 {
    6.0
}
fn d_slope_ward_margin() -> f64 {
    1.0
}
fn d_slope_road_clear() -> f64 {
    3.0
}
fn d_slope_yaw_jitter() -> f64 {
    25.0
}
fn d_slope_min_ground() -> f64 {
    -1.0e9
}
fn d_cliff_spacing() -> f64 {
    7.0
}
fn d_cliff_scale() -> [f64; 2] {
    [0.8, 1.3]
}
fn d_cliff_offset() -> f64 {
    2.0
}
fn d_cliff_sink() -> f64 {
    3.0
}
fn d_cliff_facing() -> f64 {
    0.2
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadSurface {
    /// PBR library role for the road material (e.g. `terrain:sand`).
    pub role: String,
    #[serde(default = "d_road_width")]
    pub width_m: f64,
    /// Post-and-rail fence beside the road from its start: `{role, side_m, length_m}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence: Option<RoadFence>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadFence {
    pub role: String,
    /// Offset from the road centre (negative = the other side).
    pub side_m: f64,
    pub length_m: f64,
}
fn d_road_width() -> f64 {
    3.2
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorridorDesc {
    pub width_m: f64,
    /// End of the corridor (x, z); default the camera target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_m: Option<[f64; 2]>,
    /// Extra end points (fans the corridor, e.g. to the gate and to the cliff foot).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_to_m: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FamilyDesc {
    /// Module name (key of `modules`) whose colour the family takes.
    pub anchor: String,
    /// Member module names; empty = every module.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default = "d_family_strength")]
    pub strength: f64,
    /// Largest allowed contrast stretch (std ratio) before a module is reported as an outlier.
    #[serde(default = "d_family_stretch")]
    pub max_stretch: f64,
    /// Also tint the compound's kit pieces to the anchor.
    #[serde(default)]
    pub kit: bool,
    /// Target base colour (display sRGB 0..1) of the family: the anchor is regraded onto it too
    /// (its contrast kept), so an anchor whose albedo fails the lint can still anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_srgb: Option<[f64; 3]>,
    /// Library family-mask names (`material_families` in the model manifest) whose texels
    /// define a module's statistics; empty = every texel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measure: Vec<String>,
    /// Library family-mask names whose texels are left untouched (e.g. slate roofs on a stone
    /// module, stone on a timber gate).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protect: Vec<String>,
    /// Kit tint gamut: the tinted kit mean keeps a CIE Lab chroma at most this and a hue
    /// inside `kit_hue_deg` (degrees, a..b wrapping), else the chroma is pulled to neutral.
    #[serde(default = "d_family_kit_chroma")]
    pub kit_max_chroma: f64,
    #[serde(default = "d_family_kit_hue")]
    pub kit_hue_deg: [f64; 2],
    /// Kit-texel classification hints (display sRGB) by name: kit texels nearest this
    /// family's hint (in Lab) define the kit mean the tint is computed from.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub kit_hints: std::collections::BTreeMap<String, [f64; 3]>,
    /// De-light before the regrade (0..1): removes large-scale baked light from generated
    /// albedo (the lint's `baked_shading_ev`), keeping local detail.
    #[serde(default)]
    pub delight: f64,
    /// Albedo lint band (median linear luminance of the family's texels, docs/09 §7.5 and
    /// examples/lighting/albedo-bands.json): each regraded module reports pass/fail against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo_band: Option<[f64; 2]>,
    /// Other placed models that join this family (world `windmills[]` / `props[]` ids).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub world_members: Vec<String>,
}
fn d_family_kit_chroma() -> f64 {
    14.0
}
fn d_family_kit_hue() -> [f64; 2] {
    [40.0, 105.0]
}
fn d_family_strength() -> f64 {
    0.85
}
fn d_family_stretch() -> f64 {
    2.0
}

/// Grounding lint tolerances: a placed asset's base may stand at most `float_tol_m` above the
/// lowest ground under its footprint and be buried at most `bury_max_m` below the highest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroundingDesc {
    #[serde(default = "d_float_tol")]
    pub float_tol_m: f64,
    #[serde(default = "d_bury_max")]
    pub bury_max_m: f64,
    /// Object id prefixes of assets meant to be embedded in the terrain (cliff-kit faces and
    /// buttresses sunk into a slope): their burial is reported but not limited; floating still is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub embedded: Vec<String>,
}
impl Default for GroundingDesc {
    fn default() -> Self {
        GroundingDesc { float_tol_m: d_float_tol(), bury_max_m: d_bury_max(), embedded: Vec::new() }
    }
}
fn d_float_tol() -> f64 {
    0.25
}
fn d_bury_max() -> f64 {
    6.0
}

/// A placed model or tree on the ground (`props[]`). Exactly one of `model` (module library or
/// world-relative glTF `./` / `../`), `tree` (`trees.species` id or preset), or `asset`
/// (project/pack imported tree id) is given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropDesc {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    pub at_m: [f64; 2],
    #[serde(default)]
    pub yaw_deg: f64,
    #[serde(default = "d_one_f")]
    pub scale: f64,
    /// Metres sunk into the ground (rocks, boulders).
    #[serde(default)]
    pub sink_m: f64,
    /// Absolute world height of the model's base (its bounds bottom). Set for pieces placed from
    /// a plan (`agf arch assemble`), which carry their own footing; otherwise the prop rests on
    /// the lowest ground under its footprint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_m: Option<f64>,
    /// Simple collision shapes in the prop's own frame (origin at the model's bounds centre in
    /// x/z and its bounds bottom in y, before yaw): `{"box": {min, max}}`, `{"cylinder":
    /// {center_xz, radius, y}}`, `{"cone": ...}`. Physics prefers them over the LOD0 triangles
    /// when present (architecture kit pieces carry them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hulls: Vec<serde_json::Value>,
    /// Tilt before yaw, degrees: `[pitch about the model's X, roll about its Z]` (model =
    /// T * Ry(yaw) * Rx(pitch) * Rz(roll) * S; positive pitch tips the top toward the model's +Z
    /// front). Rock kit pieces lean into a slope or follow the ground normal; default upright.
    #[serde(default, skip_serializing_if = "upright_prop")]
    pub tilt_deg: [f64; 2],
}

/// Pieces along a polyline (`prop_lines`): one every `spacing_m` (jittered), the model's +X
/// along the line (+ `yaw_offset_deg`, +- `yaw_jitter_deg`), offset sideways by +- `lateral_m`, scaled in
/// `scale`, sunk `sink_m`; `gap` is the chance a piece is left out (a broken wall or fence).
/// Models are selected from `models` by a seeded pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropLineDesc {
    pub id: String,
    pub models: Vec<String>,
    pub points_m: Vec<[f64; 2]>,
    pub spacing_m: f64,
    #[serde(default)]
    pub yaw_offset_deg: f64,
    #[serde(default)]
    pub yaw_jitter_deg: f64,
    #[serde(default)]
    pub lateral_m: f64,
    #[serde(default = "d_scale_one")]
    pub scale: [f64; 2],
    #[serde(default)]
    pub sink_m: f64,
    #[serde(default)]
    pub gap: f64,
    #[serde(default)]
    pub seed: u64,
}

fn d_scale_one() -> [f64; 2] {
    [1.0, 1.0]
}

fn upright_prop(tilt: &[f64; 2]) -> bool {
    *tilt == [0.0; 2]
}

impl PropLineDesc {
    /// The props this line places (ids `<line id>#<k>`).
    pub fn expand(&self) -> Vec<PropDesc> {
        let h = |k: u64, salt: u64| -> f64 {
            let mut x = k.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ self.seed;
            x ^= x >> 31;
            x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x ^= x >> 29;
            (x >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut out = Vec::new();
        if self.models.is_empty() || self.points_m.len() < 2 || !self.spacing_m.is_finite() || self.spacing_m <= 0.0 || self.gap >= 1.0 {
            return out;
        }
        let mut k = 0u64;
        let mut carry = 0.0;
        for seg in self.points_m.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dz * dz).sqrt();
            if !len.is_finite() || len < 1e-6 {
                continue;
            }
            let (ux, uz) = (dx / len, dz / len);
            let mut t = carry;
            while t < len {
                let j = (h(k, 1) - 0.5) * 0.3 * self.spacing_m;
                let tt = (t + j).clamp(0.0, len);
                let side = (h(k, 2) - 0.5) * 2.0 * self.lateral_m;
                let (x, z) = (a[0] + ux * tt - uz * side, a[1] + uz * tt + ux * side);
                if h(k, 3) >= self.gap {
                    // Model +X along the line (Mat4::from_rotation_y convention).
                    let yaw = (-uz).atan2(ux).to_degrees() + self.yaw_offset_deg + (h(k, 4) - 0.5) * 2.0 * self.yaw_jitter_deg;
                    let m = &self.models[(h(k, 5) * self.models.len() as f64) as usize % self.models.len()];
                    out.push(PropDesc {
                        id: format!("{}#{k}", self.id),
                        model: Some(m.clone()),
                        tree: None,
                        asset: None,
                        variant: None,
                        height_m: None,
                        at_m: [x, z],
                        yaw_deg: yaw,
                        scale: self.scale[0] + (self.scale[1] - self.scale[0]) * h(k, 6),
                        sink_m: self.sink_m,
                        y_m: None,
                        hulls: Vec::new(),
                        tilt_deg: [0.0, 0.0],
                    });
                }
                k += 1;
                t += self.spacing_m;
            }
            carry = t - len;
        }
        out
    }
}

/// A compound plan placed in the world (the plan file is relative to the world file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompoundRef {
    pub id: String,
    pub plan: String,
    /// Parts of the compound left out (`curtain`, `towers`, `buildings`, `palisade`,
    /// `timber_gate`, `cliff`, `road`, `road_fence`): its ground stamps stay, so an
    /// architecture plan (`agf arch assemble`) can stand on the same crag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip_parts: Vec<String>,
    /// Stone kit for curtains, towers and stone buildings (default `castle`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    /// Kit for service buildings (default `timber_village`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_kit: Option<String>,
    #[serde(default)]
    pub style: agf_wb_kit::building_style::BuildingStyle,
    /// Hero modules: plan `module` names (and `windmill` / `far` whole models) mapped to model ids
    /// in the module library (`AGF_MODULE_LIBRARY`, an `rge-model-library` directory such as an
    /// installed pack). A mapped building is placed as that model instead of the kit assembly;
    /// without the library the kit assembly stays and a diagnostic says so.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub modules: std::collections::BTreeMap<String, String>,
    /// Material families (`castle_stone`, …): one anchor module per family; the other modules'
    /// base colours are moved onto the anchor's Lab statistics and kit pieces are tinted to it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub families: std::collections::BTreeMap<String, FamilyDesc>,
    /// Place the whole compound as one model (by id) at the site instead of kit pieces (the far
    /// castle on its crag); the plan's terrain stamps still apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole_model: Option<String>,
    /// Per-settlement stone grade: a linear tint multiplied into every piece of the compound
    /// (cooler / greyer / darker than the kit's library colour), so a whole settlement reads as
    /// one stone and kit pieces sit closer to generated modules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stone_grade: Option<[f32; 3]>,
    /// Patch objects the compound replaces (hidden, and their trees cleared from its wards).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    /// Rock models dressed along the cliff-side curtain (interim rule until the rock placement
    /// rules land; data so it can switch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cliff_dressing: Option<CliffDressing>,
    /// Build the plan's palisade line as procedural sharpened logs with this PBR library role
    /// (a placeholder until a generated palisade module is mapped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palisade_role: Option<String>,
    /// Draw the plan road as a draped ribbon with a ground material role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road_surface: Option<RoadSurface>,
}

/// Tree species (P-8): each entry is `{"preset": name, ...overrides}` resolved by
/// [`crate::tree_growth::TreeParams::from_value`]. Scatter rules (`generator: "tree"`,
/// `params.species`) and patch tree slots name these ids (or a built-in preset directly).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreesDesc {
    #[serde(default)]
    pub species: std::collections::BTreeMap<String, Value>,
    /// Distinct seeds (skeletons) built per species.
    #[serde(default = "d_tree_variants")]
    pub variants: u32,
    #[serde(default)]
    pub lod: TreeLodDesc,
    /// World season (`summer`, `autumn`, ...): every species id named anywhere (forest biomes,
    /// scatter, patch slots, frame dressing) resolves through `season_variants[id][season]`
    /// when present, so a world switches season without editing its species lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub season_variants: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    /// Physically based foliage lighting (thin-sheet leaf transmission + canopy sky light).
    /// Absent or `enabled: false` keeps the legacy shading path (bit-for-bit unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foliage_lighting: Option<FoliageLightingDesc>,
}

/// World-level foliage lighting settings (`trees.foliage_lighting`). Default is disabled.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoliageLightingDesc {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_strength: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_distortion: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_power: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_wrap: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_extinction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transmission_tint: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_transmission_floor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_ao_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canopy_sky_up_bias: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canopy_sky_transmission: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canopy_ao_floor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canopy_shell_power: Option<f64>,
}

impl Default for TreesDesc {
    fn default() -> Self {
        Self {
            species: Default::default(),
            variants: d_tree_variants(),
            lod: Default::default(),
            season: None,
            season_variants: Default::default(),
            foliage_lighting: None,
        }
    }
}

impl TreesDesc {
    /// The species id `id` resolves to in this world's season.
    pub fn seasonal<'a>(&'a self, id: &'a str) -> &'a str {
        self.season
            .as_ref()
            .and_then(|s| self.season_variants.get(id).and_then(|m| m.get(s)))
            .map_or(id, |v| v.as_str())
    }
}
fn d_tree_variants() -> u32 {
    3
}

/// Distance LODs: `distances_m[i]` ends mesh LOD i (0 full, 1 reduced cards, 2 crown proxy);
/// beyond `distances_m[2]` the impostor draws until `cull_m`. The impostor cross-fades in over
/// `impostor.fade_m` before its start distance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeLodDesc {
    #[serde(default = "d_tree_distances")]
    pub distances_m: [f64; 3],
    #[serde(default = "d_tree_cull")]
    pub cull_m: f64,
    #[serde(default)]
    pub impostor: ImpostorDesc,
}
impl Default for TreeLodDesc {
    fn default() -> Self {
        Self { distances_m: d_tree_distances(), cull_m: d_tree_cull(), impostor: ImpostorDesc::default() }
    }
}
fn d_tree_distances() -> [f64; 3] {
    [18.0, 45.0, 80.0]
}
fn d_tree_cull() -> f64 {
    1500.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpostorDesc {
    /// Frames per axis of the hemi-octahedral atlas.
    #[serde(default = "d_imp_frames")]
    pub frames: u32,
    #[serde(default = "d_imp_px")]
    pub frame_px: u32,
    #[serde(default = "d_imp_fade")]
    pub fade_m: f64,
}
impl Default for ImpostorDesc {
    fn default() -> Self {
        Self { frames: d_imp_frames(), frame_px: d_imp_px(), fade_m: d_imp_fade() }
    }
}
fn d_imp_frames() -> u32 {
    8
}
fn d_imp_px() -> u32 {
    128
}
fn d_imp_fade() -> f64 {
    8.0
}

/// Irradiance probe cascades (P-3). Unset fields keep engine defaults (docs/08 §8.3h).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiDesc {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Camera-centred cascades, finest first (empty: 1 m / 4 m / 16 m at 32³).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cascades: Vec<GiCascadeDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rays_per_probe: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounces: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probes_per_frame: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voxels_per_probe: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_ray_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_bias: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_bias: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intensity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foliage_density_per_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_rebake_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular_occlusion: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_lights: Option<bool>,
}

fn default_true() -> bool {
    true
}

/// One cascade: probe spacing and probes per axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiCascadeDesc {
    pub spacing_m: f64,
    pub dims: [u32; 3],
}

/// Render-path settings carried by the world file. Absent fields keep engine defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenderDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temporal: Option<TemporalDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_exposure: Option<AutoExposureDesc>,
    /// Opt-in Filament AgX look (docs/08 §8.3l). Absent or disabled preserves the legacy look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<LookDesc>,
    /// Untextured clay/massing review mode: overrides all materials to one flat grey and skips
    /// material and texel-density lints (structure and silhouette review only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub massing: Option<MassingDesc>,
    /// SMAA 1x quality after tonemap (docs/08 §8.3r); absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smaa: Option<String>,
    /// Unified upscaler configuration (`off | fsr1 | fsr2 | dlss | xess | metalfx`,
    /// docs/08 §8.3s); absent or `mode: "off"` leaves the legacy native render path untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upscale: Option<UpscaleDesc>,
    /// Physically based contact-hardening soft shadows (PCSS), cascade blend, far heightfield
    /// terrain shadows, and screen-space contact shadow overrides. Absent or `enabled: false`
    /// keeps the legacy 3×3 PCF path bit-for-bit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<ShadowDesc>,
}

/// Data-driven shadow configuration (`render.shadows`). Every field is optional and defaults keep
/// legacy scenes bit-for-bit identical.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowDesc {
    /// Enable contact-hardening PCSS soft shadows (default `false`).
    #[serde(default)]
    pub enabled: bool,
    /// Apparent angular diameter in degrees, in (0, 10] (physical sun ≈ `0.533`).
    /// Use `enabled: false` for legacy shadows, not a zero diameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_angular_diameter_deg: Option<f64>,
    /// Maximum world-space blocker–receiver distance used to size the blocker search window (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_blocker_distance_m: Option<f64>,
    /// Minimum PCF filter radius in shadow-map texels (contact floor, default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_filter_texels: Option<f64>,
    /// Maximum PCF filter radius in shadow-map texels (default `28.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_filter_texels: Option<f64>,
    /// Fraction of each cascade range blended into the next cascade (`0.0..=0.35`, default `0.12`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cascade_blend: Option<f64>,
    /// Maximum outdoor distance covered by the 4 shadow cascades in metres (default `150.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_distance_m: Option<f64>,
    /// Raymarch the terrain heightfield (near field & far ring) for distant mountain shadows
    /// beyond the last shadow cascade (default `false`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_terrain_shadows: Option<bool>,
    /// Maximum raymarch length for far heightfield terrain shadows in metres (default `6000.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_terrain_max_distance_m: Option<f64>,
    /// Penumbra cone softness multiplier for far heightfield terrain shadows (default `1.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_terrain_softness: Option<f64>,
    /// Optional override for screen-space contact shadows (`Realism.contact_shadows`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_shadows: Option<bool>,
    /// Screen-space contact shadow ray length in metres (`Realism.contact_length_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_length_m: Option<f64>,
    /// Screen-space contact shadow occluder thickness in metres (`Realism.contact_thickness_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_thickness_m: Option<f64>,
    /// Maximum view distance for screen-space contact shadows in metres (`0` = unbounded legacy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_max_distance_m: Option<f64>,
    /// Cascade shadow-map size (contract only until S05).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<u32>,
    /// S05 cascade view distance (contract only; not an alias for `shadow_distance_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_distance_m: Option<f64>,
    /// S05 PCSS switch (contract only; not an alias for `enabled`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcss: Option<bool>,
}

/// `render.look`: start from a Filament look (`base`, `punchy`, `golden`) and override any of
/// its ASC CDL terms (applied in AgX's sigmoid space) and the saturation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookDesc {
    /// Explicit opt-in: older files may already contain dormant look data.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
}

/// Data-driven massing review settings (`render.massing`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MassingDesc {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Linear reflectance of the flat grey override (default `0.42`, ~sRGB `0.68`).
    #[serde(default = "default_massing_grey")]
    pub grey: f64,
    /// Matte roughness of the flat grey override (default `0.88`).
    #[serde(default = "default_massing_roughness")]
    pub roughness: f64,
}

pub const DEFAULT_MASSING_GREY: f64 = 0.42;
pub const DEFAULT_MASSING_ROUGHNESS: f64 = 0.88;

fn default_massing_grey() -> f64 {
    DEFAULT_MASSING_GREY
}

fn default_massing_roughness() -> f64 {
    DEFAULT_MASSING_ROUGHNESS
}

impl Default for MassingDesc {
    fn default() -> Self {
        Self {
            enabled: true,
            grey: DEFAULT_MASSING_GREY,
            roughness: DEFAULT_MASSING_ROUGHNESS,
        }
    }
}

/// Temporal stage request (`backend: "off"` disables it; unavailable backends fall back to
/// WGSL in the renderer and the fallback is reported).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemporalDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpness: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_blend: Option<f64>,
    /// Frames rendered before an offline capture so the history converges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warmup_frames: Option<u32>,
}

/// Unified upscaler request (`render.upscale`, docs/08 §8.3s).
/// Absent or `mode: "off"` keeps native rendering bit-for-bit identical and creates zero upscaler
/// pipelines.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpscaleDesc {
    /// Backend mode: `off | fsr1 | fsr2 | dlss | xess | metalfx` (default `"off"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Quality preset: `native | ultra_quality | quality | balanced | performance` (default `"quality"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Explicit internal render scale override per axis in `[0.5, 1.0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_scale: Option<f64>,
    /// RCAS sharpening strength in `[0.0, 1.0]` (`0.0` disables sharpening; default `0.5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharpness: Option<f64>,
    /// Unavailable-backend fallback policy: `strict | fsr2 | fsr1 | off` (default `"strict"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoExposureDesc {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_ev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_ev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_up: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_down: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instant: Option<bool>,
    /// Display-linear luminance the metered part of the histogram should land on (docs/08
    /// §8.3c); replaces `key` by the scene value the post chain maps to it. With
    /// `low_fraction`/`high_fraction` 0.45/0.55 this is the frame median.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_display: Option<f64>,
    /// Clamp the metered exposure to within this many EV of the incident exposure the light rig
    /// implies (grey card under the key at the lint's grey target; docs/08 §8.3l).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incident_window_ev: Option<f64>,
}

/// Style for one building placed by a patch or settlement (matched by object id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingDesc {
    pub id: String,
    #[serde(default)]
    pub style: agf_wb_kit::building_style::BuildingStyle,
    /// Building kit (`assets/kits/<kit>.kit.json`): the building is assembled from its pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    /// Shape overrides on top of the kit's defaults (footprint, floors, roof, towers, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<agf_wb_kit::kit::BuildingForm>,
}

/// Optional water material overrides (linear RGB colours; absorption per metre).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaterDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shallow_color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorption: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scatter_color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection_strength: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave_strength: Option<f32>,
}

// Moved to `agf-wb-terrain` (WBC slice 2); re-exported so `world::` paths stay unchanged.
pub use agf_wb_terrain::desc::{NoiseKind, RiverBankVegetationDesc, RiverDesc, RiverStonesDesc};

#[deprecated(note = "moved to agf_wb_terrain::Erosion; removed at WBC s6 or showcase S03, whichever comes first")]
pub type Erosion = agf_wb_terrain::Erosion;

#[deprecated(note = "moved to agf_wb_terrain::FarRing; removed at WBC s6 or showcase S03, whichever comes first")]
pub type FarRing = agf_wb_terrain::FarRing;

#[deprecated(note = "moved to agf_wb_terrain::FarRingHeightmap; removed at WBC s6 or showcase S03, whichever comes first")]
pub type FarRingHeightmap = agf_wb_terrain::FarRingHeightmap;

#[deprecated(note = "moved to agf_wb_terrain::NoiseLayer; removed at WBC s6 or showcase S03, whichever comes first")]
pub type NoiseLayer = agf_wb_terrain::NoiseLayer;

#[deprecated(note = "moved to agf_wb_terrain::TerrainDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TerrainDesc = agf_wb_terrain::TerrainDesc;

// Moved to `agf-wb-scatter` (WBC slice 4); re-exported at original paths (R5).
pub use agf_wb_scatter::{ScatterAlign, ScatterAnchor, ScatterSource};

#[deprecated(note = "moved to agf_wb_scatter::ClusterDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ClusterDesc = agf_wb_scatter::ClusterDesc;

#[deprecated(note = "moved to agf_wb_scatter::DensityMapDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type DensityMapDesc = agf_wb_scatter::DensityMapDesc;

#[deprecated(note = "moved to agf_wb_scatter::LayerDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type LayerDesc = agf_wb_scatter::LayerDesc;

#[deprecated(note = "moved to agf_wb_scatter::LayerMaterial; removed at WBC s6 or showcase S03, whichever comes first")]
pub type LayerMaterial = agf_wb_scatter::LayerMaterial;

#[deprecated(note = "moved to agf_wb_scatter::LayerNoise; removed at WBC s6 or showcase S03, whichever comes first")]
pub type LayerNoise = agf_wb_scatter::LayerNoise;

#[deprecated(note = "moved to agf_wb_scatter::LayerRules; removed at WBC s6 or showcase S03, whichever comes first")]
pub type LayerRules = agf_wb_scatter::LayerRules;

#[deprecated(note = "moved to agf_wb_scatter::ScatterConstraints; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ScatterConstraints = agf_wb_scatter::ScatterConstraints;

#[deprecated(note = "moved to agf_wb_scatter::ScatterDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ScatterDesc = agf_wb_scatter::ScatterDesc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadDesc {
    pub id: String,
    pub points: Vec<[f64; 2]>,
    pub width_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementDesc {
    pub id: String,
    pub along_road: String,
    pub count: u32,
    pub spacing_m: f64,
    pub assets: Vec<String>,
    #[serde(default)]
    pub clear_scatter: Vec<String>,
    /// Centre the run on the road point nearest to this XZ position (default: road midpoint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_m: Option<[f64; 2]>,
    /// Gap between the road edge and the building fronts (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setback_m: Option<f64>,
    #[serde(default)]
    pub seed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyDesc {
    pub preset: String,
    /// Sun elevation above the horizon (degrees), overriding the preset's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_elevation_deg: Option<f64>,
    /// Sun azimuth (degrees, 0 = toward -Z, 90 = toward -X; the engine's `Environment.azimuth`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_azimuth_deg: Option<f64>,
    /// Linear zenith / horizon colours of the analytic sky, overriding the preset's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zenith_color: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_color: Option<[f32; 3]>,
    /// Angular radius of a limb-darkened solar disc (degrees, real sun ≈ 0.27); absent keeps
    /// the preset's soft disc and corona.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_disc_deg: Option<f64>,
    /// Light rig (docs/08 §8.3c): the world sun solved from a key declared relative to a named
    /// camera or the main approach; overrides `sun_azimuth_deg` / `sun_elevation_deg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_rig: Option<crate::light_rig::WorldLightRigDesc>,
    /// Equirectangular HDRI sky background: replaces the visible sky background, aligns the
    /// analytic sun direction with the HDRI sun, and tints sky ambient with the upper-hemisphere
    /// mean chromaticity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdri: Option<SkyHdriDesc>,
}

/// Equirectangular HDRI sky background settings (`sky.hdri`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyHdriDesc {
    /// Named HDRI preset from `assets/hdri/manifest.json` (e.g.
    /// `kloofendal_48d_partly_cloudy_puresky`). Explicit fields below override the preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Path to a Radiance `.hdr` file (relative to the world file, `$AGF_HDRI_DIR`, or sibling
    /// `hdri/` of `$AGF_PACK_DIR`). Optional when `preset` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Manual yaw rotation around +Y (degrees, engine azimuth sign). When omitted and `align_sun`
    /// is true, yaw is solved so the HDRI sun aligns with the world's target sun azimuth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_deg: Option<f64>,
    /// Exposure offset in stops on the visible HDRI radiance (default `0.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_ev: Option<f64>,
    /// Optional target upper-hemisphere mean luminance in engine radiance units (nits / 10000);
    /// scales arbitrary-EV HDRIs into the engine's physical sky range before `exposure_ev`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_sky_luminance: Option<f64>,
    /// Align analytic sun direction with the sun peak detected in the HDRI (default `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_sun: Option<bool>,
    /// Apply the HDRI upper-hemisphere mean tint factor to sky ambient/IBL (default `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_tint: Option<bool>,
    /// Damping factor in `[0, 1]` pulling `sky_ambient_tint` toward neutral `[1, 1, 1]`
    /// (`1.0` = raw upper-hemisphere tint, `0.5` = halfway toward neutral, `0.0` = neutral).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_tint_strength: Option<f64>,
    /// Suppress volumetric clouds while the HDRI sky is active (default `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace_clouds: Option<bool>,
    /// Vertical pitch offset in degrees (default `0.0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_offset_deg: Option<f64>,
}

/// Opt-in continuous 24h solar/lunar day-night cycle (`day_cycle`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayCycleDesc {
    #[serde(default)]
    pub enabled: bool,
    /// Starting world clock hour in `[0, 24)` (default `12.0`).
    #[serde(default = "d_day_cycle_start_hour")]
    pub start_hour: f32,
    /// Simulation seconds per full 24h cycle (`0.0` = static at `start_hour`).
    #[serde(default)]
    pub day_length_s: f32,
    /// Lunar illumination phase in `[0, 1]` (`0.0` / `1.0` = new moon, `0.5` = full moon; default `0.5`).
    #[serde(default = "d_day_cycle_moon_phase")]
    pub moon_phase: f32,
    /// Procedural night starfield brightness multiplier in `[0, 4]` (default `1.0`).
    #[serde(default = "d_day_cycle_star_intensity")]
    pub star_intensity: f32,
    /// Azimuth offset in degrees added to the opposite-arc moon position (default `0.0`).
    #[serde(default)]
    pub moon_azimuth_offset_deg: f32,
}

fn d_day_cycle_start_hour() -> f32 {
    12.0
}
fn d_day_cycle_moon_phase() -> f32 {
    0.5
}
fn d_day_cycle_star_intensity() -> f32 {
    1.0
}

impl Default for DayCycleDesc {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hour: d_day_cycle_start_hour(),
            day_length_s: 0.0,
            moon_phase: d_day_cycle_moon_phase(),
            star_intensity: d_day_cycle_star_intensity(),
            moon_azimuth_offset_deg: 0.0,
        }
    }
}

/// Atmosphere settings that are data rather than a named preset.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtmosphereDesc {
    /// Shared low-lying fog for near and distant terrain, independent of planetary scattering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valley_fog: Option<ValleyFogDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aerial_perspective: Option<AerialPerspectiveDesc>,
    /// Linear radiance of the lower hemisphere for ambient / sky IBL (e.g. a sunlit cloud sea
    /// below the camera), overriding the preset's ground colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_color: Option<[f32; 3]>,
    /// Physically based sky and aerial perspective (docs/08 §8.3o): Rayleigh / Mie / ozone
    /// medium over a spherical planet, Earth defaults. When enabled it replaces
    /// `aerial_perspective`, the analytic sky gradient and the fog colours, and sets the sun's
    /// colour at the camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scattering: Option<ScatteringDesc>,
    /// Optional overrides on the realism-core AO settings (default off; VBAO + multi-bounce AO).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realism: Option<RealismDesc>,
}

/// `atmosphere.realism`: optional screen-space AO overrides on the time-of-day preset.
/// Absent fields keep the preset defaults (`vbao` and `ao_multibounce` default off).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RealismDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gtao: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gtao_radius_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gtao_intensity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gtao_max_distance_m: Option<f32>,
    /// Visibility-bitmask AO (Bevy v0.20.1 SSAO) + normal-aware spatial denoise (default off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vbao: Option<bool>,
    /// Assumed constant occluder thickness in metres for VBAO (default 0.25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vbao_thickness_m: Option<f32>,
    /// Jimenez 2016 multi-bounce diffuse AO colour compensation (requires VBAO; default off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao_multibounce: Option<bool>,
}

/// `atmosphere.valley_fog`. Omitted or disabled worlds do not run the effect.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValleyFogDesc {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_height_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_height_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extinction_per_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anisotropy: Option<f32>,
}

/// `atmosphere.scattering`. Every field is optional; absent fields take Hillaire 2020's Earth.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatteringDesc {
    #[serde(default)]
    pub enabled: bool,
    /// Local, shadowed sun scattering; off when omitted. Independent of sky LUTs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_shafts: Option<SunShaftsDesc>,
    /// Planet radius (km, Earth 6360) and atmosphere thickness (km, 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planet_radius_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub atmosphere_height_km: Option<f64>,
    /// World Y of the planet surface (altitude 0), metres (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sea_level_m: Option<f64>,
    /// Lambertian albedo of the ground below the atmosphere (default 0.3 grey).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_albedo: Option<[f32; 3]>,
    /// Rayleigh scattering per km at sea level (default 0.005802, 0.013558, 0.0331).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rayleigh_scattering_per_km: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rayleigh_scale_height_km: Option<f64>,
    /// Mie scattering / absorption per km at sea level (default 0.003996 / 0.000444).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mie_scattering_per_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mie_absorption_per_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mie_scale_height_km: Option<f64>,
    /// Cornette-Shanks asymmetry (default 0.8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mie_g: Option<f64>,
    /// Ozone absorption per km at the layer peak (default 0.00065, 0.001881, 0.000085), peak
    /// altitude (25 km) and full width (30 km) of the tent profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ozone_absorption_per_km: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ozone_center_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ozone_width_km: Option<f64>,
    /// Far end of the aerial-view volume (km, default 32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aerial_max_distance_km: Option<f64>,
    /// `ground` (default): the sun illuminance (light rig lux) is the direct sun at the camera;
    /// `space`: it is the sun above the atmosphere and the ground value follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_illuminance_at: Option<SunIlluminanceAt>,
    /// Upper bound on the solar-disc radiance, engine units (nits / 10000; default 2000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_disc_radiance_cap: Option<f64>,
    /// Exposure offset in stops (EV, -6..6, default 0) applied to the visible sky dome and
    /// aerial in-scattering without changing direct sun illuminance or baked sky IBL fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky_exposure_ev: Option<f64>,
}

/// An additional near-ground aerosol / volumetric fog layer (metres, linear single-scattering
/// albedo, or Bevy `VolumetricFog` / `FogVolume` parameters).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SunShaftsDesc {
    #[serde(default)]
    pub enabled: bool,
    /// Omit for world-space Bevy volumetric fog; `screen_space` selects GPU Gems 3 ch.13 radial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<SunShaftMethod>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extinction_per_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_height_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_height_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_distance_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anisotropy: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Bevy `FogVolume` absorption coefficient (overrides `(1 - albedo) * extinction_per_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absorption: Option<f32>,
    /// Bevy `FogVolume` scattering coefficient (overrides `albedo * extinction_per_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scattering: Option<f32>,
    /// Bevy `FogVolume` density multiplier (default 1.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_factor: Option<f32>,
    /// Bevy `FogVolume` linear fog color tint `[r, g, b]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_color: Option<[f32; 3]>,
    /// Bevy `FogVolume` linear directional-light tint `[r, g, b]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_tint: Option<[f32; 3]>,
    /// Bevy `FogVolume` directional-light intensity scale (default 1.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_intensity: Option<f32>,
    /// Bevy `VolumetricFog` linear ambient light color `[r, g, b]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_color: Option<[f32; 3]>,
    /// Bevy `VolumetricFog` ambient light intensity (default 0.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_intensity: Option<f32>,
    /// Interleaved-gradient-noise jitter strength in [0, 1] step fraction (default 1.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter: Option<f32>,
    /// World-space offset along the sun direction before CSM lookup (metres, default 0.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_depth_bias: Option<f32>,
    /// Near-cascade step concentration in [0, 1] (default 0.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near_focus: Option<f32>,
    /// Optional explicit world-space `FogVolume` AABB minimum corner `[x, y, z]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_min: Option<[f32; 3]>,
    /// Optional explicit world-space `FogVolume` AABB maximum corner `[x, y, z]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_max: Option<[f32; 3]>,
    /// Optional diagnostic visualization view (`none` by default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debug_view: Option<SunShaftDebugView>,
    /// Volumetric raymarch resolution (`half` with 3x3 bilateral + depth-aware upsample by default,
    /// or `full` for direct full-resolution march).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<SunShaftResolution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunShaftResolution {
    Half,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunShaftMethod {
    ScreenSpace,
    WorldSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunShaftDebugView {
    None,
    Visibility,
    OcclusionMask,
    Cascade,
    Inscatter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SunIlluminanceAt {
    Ground,
    Space,
}

/// Distance-based in-scattering/extinction (Rayleigh + Mie, exponential height falloff).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AerialPerspectiveDesc {
    #[serde(default)]
    pub enabled: bool,
    /// Multiplier on sea-level Rayleigh scattering (5.8, 13.5, 33.1) x 1e-6 per metre.
    #[serde(default = "d_one")]
    pub rayleigh_scale: f64,
    /// Mie (haze) extinction per kilometre at the reference height.
    #[serde(default = "d_mie_per_km")]
    pub mie_per_km: f64,
    #[serde(default = "d_rayleigh_h")]
    pub rayleigh_scale_height_m: f64,
    #[serde(default = "d_mie_h")]
    pub mie_scale_height_m: f64,
    /// Henyey-Greenstein asymmetry of the Mie glow around the sun.
    #[serde(default = "d_mie_g")]
    pub mie_g: f64,
    /// Strength of the sun-coloured Mie glow.
    #[serde(default = "d_one")]
    pub sun_glow: f64,
    /// No aerial perspective closer than this (m).
    #[serde(default)]
    pub start_m: f64,
    /// Height where the densities above apply; `None` = `terrain.water_level_m`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_height_m: Option<f64>,
}
fn d_one() -> f64 {
    1.0
}
fn d_mie_per_km() -> f64 {
    0.02
}
fn d_rayleigh_h() -> f64 {
    8000.0
}
fn d_mie_h() -> f64 {
    1200.0
}
fn d_mie_g() -> f64 {
    0.76
}

/// An authored terrain region whose heights come from a named source instead of the noise.
/// Inside `rect_m` (`[min_x, min_z, max_x, max_z]`) the source owns the ground (it may draw its
/// own terrain mesh there); outside, its heights fade into the generated terrain between
/// `blend_m[0]` and `blend_m[1]` metres from the rect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainPatchDesc {
    pub id: String,
    /// `builtin:<name>`: content compiled into the client (transitional; see docs/12).
    pub source: String,
    pub rect_m: [f64; 4],
    pub blend_m: [f64; 2],
    /// Extra relief added on top of the patch's own ground (everything the patch places follows).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relief: Vec<agf_wb_ground::ReliefDesc>,
    /// Tree slots the patch places (e.g. `summer`, `autumn`, `birch`, `conifer`) mapped to
    /// `trees.species` ids (or built-in presets). Empty: the patch keeps its legacy trees.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub trees: std::collections::BTreeMap<String, String>,
}

// Moved to `agf-wb-ground` (WBC slice 2); re-exported so `world::` paths stay unchanged.
pub use agf_wb_ground::{RampMode, apply_relief};

#[deprecated(note = "moved to agf_wb_ground::PlateauDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type PlateauDesc = agf_wb_ground::PlateauDesc;

#[deprecated(note = "moved to agf_wb_ground::RampDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type RampDesc = agf_wb_ground::RampDesc;

#[deprecated(note = "moved to agf_wb_ground::ReliefDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ReliefDesc = agf_wb_ground::ReliefDesc;

#[cfg(test)]
mod prop_line_tests {
    use super::*;

    #[test]
    fn prop_lines_follow_the_polyline_with_gaps() {
        let l: PropLineDesc = serde_json::from_value(serde_json::json!({"id": "w", "models": ["a", "b"], "points_m": [[0, 0], [10, 0], [10, 10]], "spacing_m": 1.0, "gap": 0.3, "seed": 3})).unwrap();
        let p = l.expand();
        assert!(p.len() > 8 && p.len() < 20, "{}", p.len());
        assert_eq!(p, l.expand(), "same seed gives the same pieces");
        for q in p {
            let k: u32 = q.id.strip_prefix("w#").unwrap().parse().unwrap();
            if k < 10 {
                assert_eq!(q.at_m[1], 0.0);
                assert_eq!(q.yaw_deg, 0.0);
            } else {
                assert_eq!(q.at_m[0], 10.0);
                assert_eq!(q.yaw_deg, -90.0);
            }
            assert!(q.at_m.iter().all(|x| (0.0..=10.0).contains(x)));
        }
        assert!(PropLineDesc { gap: 1.0, ..l }.expand().is_empty());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraDesc {
    pub name: String,
    /// `eye[1] == None` means "ground height at (x, z) + `eye_height_m`".
    pub eye: [Option<f64>; 3],
    pub target: [f64; 3],
    /// Vertical field of view; optional when `focal_length_mm` is given.
    #[serde(default)]
    pub fov_deg: f64,
    #[serde(default)]
    pub time_of_day: Option<f64>,
    /// Lens focal length (mm) on a `sensor_height_mm` gate; sets the vertical field of view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    /// Vertical sensor size (mm), default 24 (full-frame height).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor_height_mm: Option<f64>,
    /// Aperture f-number; present = physically based depth of field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture_f: Option<f64>,
    /// Focus distance (m); default = distance from eye to target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_distance_m: Option<f64>,
    /// Follow an actor (orbit / chase); `eye`/`target` become the fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig: Option<crate::world_cinematic::CameraRigDesc>,
    #[serde(default)]
    pub eye_height_m: Option<f64>,
    #[serde(default)]
    pub hero: bool,
    /// Per-shot exposure bias (EV) in the post chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure_bias_ev: Option<f64>,
    /// Per-shot 3D LUT (`.cube`), relative to the world file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut_strength: Option<f64>,
    /// Composition lint for this shot (docs/08 §8.3k).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<crate::composition::CompositionDesc>,
    /// Per-shot light rig (docs/08 §8.3c): the sun for this shot is solved from a key declared
    /// relative to this camera (hero stills); absent = the world sun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_rig: Option<crate::light_rig::LightRigDesc>,
    /// View corridor kept clear of scattered, patch and forest trees: from the eye toward `to_m`
    /// (default the target) for `width_m`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corridor: Option<CorridorDesc>,
    /// Frame dressing: assets placed relative to this camera's frustum (placed after corridors and
    /// clearings, so never cleared).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_dressing: Vec<FrameDressing>,
}

/// One frame-dressing asset: its base stands on the ground `distance_m` from the eye (measured
/// horizontally) on the vertical frame line `frame_x` (0 = left edge, 1 = right edge, outside
/// allowed), assuming the frame `aspect` (default 16:9). Exactly one of `model` (module
/// library id), `tree` (`trees.species` id or preset), or `asset` (imported tree id) selects the source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameDressing {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<usize>,
    pub frame_x: f64,
    pub distance_m: f64,
    /// Height the asset is scaled to (default: its own height times `scale`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_m: Option<f64>,
    #[serde(default = "d_one_f")]
    pub scale: f64,
    #[serde(default)]
    pub yaw_deg: f64,
    #[serde(default)]
    pub sink_m: f64,
    #[serde(default = "d_aspect")]
    pub aspect: f64,
}
fn d_aspect() -> f64 {
    16.0 / 9.0
}

impl FrameDressing {
    /// World XZ of the asset's base for a camera at `eye` looking at `target` with vertical
    /// field of view `fov_y_rad`.
    pub fn position(&self, eye: [f64; 2], target: [f64; 2], fov_y_rad: f64) -> [f64; 2] {
        let f = [target[0] - eye[0], target[1] - eye[1]];
        let l = (f[0] * f[0] + f[1] * f[1]).sqrt().max(1e-9);
        let f = [f[0] / l, f[1] / l];
        // Right of the view direction (x, z) with +Y up: (-f.z, f.x).
        let r = [-f[1], f[0]];
        let half_w = (fov_y_rad * 0.5).tan() * self.aspect;
        let a = ((self.frame_x - 0.5) * 2.0 * half_w).atan();
        let d = [f[0] * a.cos() + r[0] * a.sin(), f[1] * a.cos() + r[1] * a.sin()];
        [eye[0] + d[0] * self.distance_m, eye[1] + d[1] * self.distance_m]
    }
}

impl CameraDesc {
    /// Vertical field of view (radians): from the focal length on the sensor when given.
    pub fn fov_y_rad(&self) -> f64 {
        match self.focal_length_mm {
            Some(f) => fov_for_focal(f, self.sensor_height_mm.unwrap_or(DEFAULT_SENSOR_HEIGHT_MM)),
            None => self.fov_deg.to_radians(),
        }
    }
}

/// Full-frame sensor height (mm) assumed when a camera gives a focal length without a sensor.
pub const DEFAULT_SENSOR_HEIGHT_MM: f64 = 24.0;

/// Vertical field of view (radians) of a `focal_mm` lens on a `sensor_mm` tall gate.
pub fn fov_for_focal(focal_mm: f64, sensor_mm: f64) -> f64 {
    2.0 * (sensor_mm * 0.5 / focal_mm.max(1e-3)).atan()
}

/// Eye height used by cameras whose `eye[1]` is null and that give no `eye_height_m`.
pub const DEFAULT_EYE_HEIGHT_M: f64 = 1.7;

pub fn load_world(path: impl AsRef<Path>) -> Result<WorldDesc> {
    let path = path.as_ref();
    let (v, chain) = resolve_extends_with_chain(path, 0)?;
    let bytes = serde_json::to_vec(&v)?;
    let mut desc = load_world_bytes(&bytes).with_context(|| format!("world {}", path.display()))?;
    desc.extends_chain = chain;
    Ok(desc)
}

/// Read a world file and apply `extends` (a base world file, relative to this one): objects
/// merge key by key (this file wins), arrays and scalars replace; `append` concatenates its
/// arrays onto the merged ones (e.g. add actors or cameras to a base world). Relative data
/// paths in the result resolve against the extending file's directory.
pub fn resolve_extends(path: &Path, depth: u32) -> Result<Value> {
    resolve_extends_with_chain(path, depth).map(|(v, _)| v)
}

/// Same as [`resolve_extends`], also returning the world's `extends` chain ordered root-to-leaf.
pub fn resolve_extends_with_chain(path: &Path, depth: u32) -> Result<(Value, Vec<WorldChainEntry>)> {
    ensure!(depth < 8, "world `extends` chain is deeper than 8 (cycle?)");
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let mut v: Value = serde_json::from_slice(&bytes).with_context(|| format!("{} is not valid JSON", path.display()))?;
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let Some(obj) = v.as_object_mut() else {
        return Ok((
            v,
            vec![WorldChainEntry {
                dir,
                world_id: String::new(),
                path: path.to_path_buf(),
            }],
        ));
    };
    let base = obj.remove("extends");
    let append = obj.remove("append");
    let (mut merged, mut chain) = match base {
        Some(Value::String(rel)) => {
            let base_path = dir.join(&rel);
            let (mut b, chain) = resolve_extends_with_chain(&base_path, depth + 1)
                .with_context(|| format!("extends `{rel}`"))?;
            merge_json(&mut b, v);
            (b, chain)
        }
        Some(other) => bail!("`extends` must be a file path, got {other}"),
        None => (v, Vec::new()),
    };
    if let Some(Value::Object(add)) = append {
        let m = merged.as_object_mut().context("world is not an object")?;
        for (k, extra) in add {
            let Value::Array(extra) = extra else { bail!("append.{k} must be an array") };
            match m.entry(k.clone()).or_insert_with(|| Value::Array(Vec::new())) {
                Value::Array(a) => a.extend(extra),
                _ => bail!("append.{k}: the base value is not an array"),
            }
        }
    }
    let world_id = merged
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    chain.push(WorldChainEntry {
        dir,
        world_id,
        path: path.to_path_buf(),
    });
    Ok((merged, chain))
}

fn merge_json(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge_json(bv, v),
                    _ => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (b, o) => *b = o,
    }
}

pub fn load_world_bytes(bytes: &[u8]) -> Result<WorldDesc> {
    let v: Value = serde_json::from_slice(bytes).context("world is not valid JSON")?;
    let errors: Vec<String> = SCHEMA
        .iter_errors(&v)
        .take(5)
        .map(|e| format!("{} (at {})", e, e.instance_path()))
        .collect();
    if !errors.is_empty() {
        bail!("world schema mismatch: {}", errors.join("; "));
    }
    let w: WorldDesc = serde_json::from_value(v).context("decode world")?;
    validate_semantics(&w)?;
    Ok(w)
}

fn finite_range(name: &str, r: &Option<[f64; 2]>) -> Result<()> {
    if let Some([a, b]) = r {
        ensure!(a.is_finite() && b.is_finite(), "{name} must be finite");
        ensure!(a <= b, "{name} range is inverted: [{a}, {b}]");
    }
    Ok(())
}

fn unique<'a>(kind: &str, ids: impl Iterator<Item = &'a str>) -> Result<HashSet<&'a str>> {
    let mut set = HashSet::new();
    for id in ids {
        ensure!(set.insert(id), "duplicate {kind} id `{id}`");
    }
    Ok(set)
}

pub fn validate_semantics(w: &WorldDesc) -> Result<()> {
    if let Some(wind) = &w.wind {
        ensure!([wind.dir_deg, wind.speed_m_s, wind.gust_strength, wind.gust_period_s,
                 wind.turbulence, wind.altitude_gradient].into_iter().all(f32::is_finite),
                "wind values must be finite");
    }
    if let Some(dc) = &w.day_cycle {
        ensure!(
            [
                dc.start_hour,
                dc.day_length_s,
                dc.moon_phase,
                dc.star_intensity,
                dc.moon_azimuth_offset_deg,
            ]
            .into_iter()
            .all(f32::is_finite),
            "day_cycle values must be finite"
        );
        ensure!(
            (0.0..=24.0).contains(&dc.start_hour),
            "day_cycle.start_hour must be in [0, 24], got {}",
            dc.start_hour
        );
        ensure!(
            dc.day_length_s >= 0.0,
            "day_cycle.day_length_s must be >= 0, got {}",
            dc.day_length_s
        );
        ensure!(
            (0.0..=1.0).contains(&dc.moon_phase),
            "day_cycle.moon_phase must be in [0, 1], got {}",
            dc.moon_phase
        );
        ensure!(
            (0.0..=4.0).contains(&dc.star_intensity),
            "day_cycle.star_intensity must be in [0, 4], got {}",
            dc.star_intensity
        );
        ensure!(
            (-180.0..=180.0).contains(&dc.moon_azimuth_offset_deg),
            "day_cycle.moon_azimuth_offset_deg must be in [-180, 180], got {}",
            dc.moon_azimuth_offset_deg
        );
    }
    ensure!(w.schema == WORLD_SCHEMA, "unsupported world schema `{}`", w.schema);
    for f in w.wildlife.iter().flat_map(|wl| &wl.flocks) {
        ensure!(f.count <= 2000, "wildlife.flocks `{}`: count {} is above 2000", f.id, f.count);
        ensure!(f.altitude_m[0] <= f.altitude_m[1], "wildlife.flocks `{}`: altitude_m is inverted", f.id);
        ensure!(f.radius_m > 0.0 && f.speed_mps > 0.0 && f.span_m > 0.0, "wildlife.flocks `{}`: radius, speed and span must be positive", f.id);
    }
    for l in &w.prop_lines {
        ensure!(!l.models.is_empty() && l.points_m.len() >= 2 && l.spacing_m > 0.0, "prop_lines `{}`: needs models, >= 2 points and spacing_m > 0", l.id);
        ensure!((0.0..=1.0).contains(&l.gap), "prop_lines `{}`: gap must be in [0, 1]", l.id);
    }
    if let Some(f) = &w.forest {
        f.validate()?;
    }
    if let Some(g) = &w.gi {
        for (i, c) in g.cascades.iter().enumerate() {
            ensure!(c.spacing_m.is_finite() && c.spacing_m > 0.0, "gi.cascades[{i}].spacing_m must be positive");
            ensure!(c.dims.iter().all(|&d| (4..=64).contains(&d)), "gi.cascades[{i}].dims must be 4..=64");
        }
        ensure!(g.cascades.len() <= 3, "gi.cascades: at most 3");
    }
    if let Some(d) = &w.decals {
        d.validate()?;
    }
    if let Some(wt) = &w.weathering {
        wt.validate()?;
    }
    if let Some(sh) = w.render.as_ref().and_then(|r| r.shadows.as_ref()) {
        if let Some(deg) = sh.sun_angular_diameter_deg {
            ensure!(deg.is_finite() && deg > 0.0 && deg <= 10.0, "render.shadows.sun_angular_diameter_deg must be in (0, 10]");
        }
        if let Some(d) = sh.max_blocker_distance_m {
            ensure!(d.is_finite() && d > 0.0 && d <= 2000.0, "render.shadows.max_blocker_distance_m must be in (0, 2000]");
        }
        if let Some(lo) = sh.min_filter_texels {
            ensure!(lo.is_finite() && lo >= 0.0 && lo <= 64.0, "render.shadows.min_filter_texels must be in [0, 64]");
        }
        if let Some(hi) = sh.max_filter_texels {
            ensure!(hi.is_finite() && hi >= 0.5 && hi <= 64.0, "render.shadows.max_filter_texels must be in [0.5, 64]");
        }
        if let (Some(lo), Some(hi)) = (sh.min_filter_texels, sh.max_filter_texels) {
            ensure!(lo <= hi, "render.shadows.min_filter_texels must be <= max_filter_texels");
        }
        if let Some(b) = sh.cascade_blend {
            ensure!(b.is_finite() && (0.0..=0.35).contains(&b), "render.shadows.cascade_blend must be in [0, 0.35]");
        }
        if let Some(d) = sh.shadow_distance_m {
            ensure!(d.is_finite() && d >= 10.0 && d <= 2000.0, "render.shadows.shadow_distance_m must be in [10, 2000]");
        }
        if let Some(d) = sh.far_terrain_max_distance_m {
            ensure!(d.is_finite() && d > 0.0 && d <= 32000.0, "render.shadows.far_terrain_max_distance_m must be in (0, 32000]");
        }
        if let Some(s) = sh.far_terrain_softness {
            ensure!(s.is_finite() && s > 0.0 && s <= 20.0, "render.shadows.far_terrain_softness must be in (0, 20]");
        }
        if let Some(l) = sh.contact_length_m {
            ensure!(l.is_finite() && l >= 0.0 && l <= 20.0, "render.shadows.contact_length_m must be in [0, 20]");
        }
        if let Some(th) = sh.contact_thickness_m {
            ensure!(th.is_finite() && th > 0.0 && th <= 20.0, "render.shadows.contact_thickness_m must be in (0, 20]");
        }
        if let Some(md) = sh.contact_max_distance_m {
            ensure!(md.is_finite() && md >= 0.0 && md <= 2000.0, "render.shadows.contact_max_distance_m must be in [0, 2000]");
        }
    }
    if let Some(up) = w.render.as_ref().and_then(|r| r.upscale.as_ref()) {
        if let Some(mode) = up.mode.as_deref() {
            ensure!(
                matches!(mode, "off" | "fsr1" | "fsr2" | "dlss" | "xess" | "metalfx"),
                "render.upscale.mode must be one of off|fsr1|fsr2|dlss|xess|metalfx, got `{mode}`"
            );
        }
        if let Some(quality) = up.quality.as_deref() {
            ensure!(
                matches!(
                    quality,
                    "native" | "ultra_quality" | "quality" | "balanced" | "performance"
                ),
                "render.upscale.quality must be one of native|ultra_quality|quality|balanced|performance, got `{quality}`"
            );
        }
        if let Some(scale) = up.render_scale {
            ensure!(
                scale.is_finite() && (0.5..=1.0).contains(&scale),
                "render.upscale.render_scale must be in [0.5, 1.0]"
            );
        }
        if let Some(sharp) = up.sharpness {
            ensure!(
                sharp.is_finite() && (0.0..=1.0).contains(&sharp),
                "render.upscale.sharpness must be in [0.0, 1.0]"
            );
        }
        if let Some(fb) = up.fallback.as_deref() {
            ensure!(
                matches!(fb, "strict" | "fsr2" | "fsr1" | "off"),
                "render.upscale.fallback must be one of strict|fsr2|fsr1|off, got `{fb}`"
            );
        }
    }
    let t = &w.terrain;
    let pow2_plus_1 = |n: u32| (n - 1).is_power_of_two();
    ensure!(t.size_m.is_finite() && t.size_m > 0., "terrain.size_m must be positive and finite");
    ensure!(
        (65..=4097).contains(&t.resolution) && pow2_plus_1(t.resolution),
        "terrain.resolution must be 2^n+1 between 65 and 4097, got {}",
        t.resolution
    );
    ensure!(t.base_height_m.is_finite() && t.water_level_m.is_finite(), "terrain heights must be finite");
    if let Some(river) = &t.river {
        river.validate(t.size_m)?;
    }
    for (i, n) in t.noise.iter().enumerate() {
        ensure!(
            n.frequency_per_km.is_finite() && n.frequency_per_km > 0.,
            "terrain.noise[{i}].frequency_per_km must be positive"
        );
        ensure!(n.amplitude_m.is_finite(), "terrain.noise[{i}].amplitude_m must be finite");
        ensure!(n.lacunarity.is_finite() && n.lacunarity > 1., "terrain.noise[{i}].lacunarity must be > 1");
        ensure!(n.gain.is_finite() && n.gain > 0. && n.gain <= 1., "terrain.noise[{i}].gain must be in (0, 1]");
        ensure!((1..=16).contains(&n.octaves), "terrain.noise[{i}].octaves must be 1..=16");
    }
    let e = &t.erosion;
    for (name, x) in [
        ("inertia", e.inertia),
        ("capacity", e.capacity),
        ("deposition", e.deposition),
        ("erosion", e.erosion),
        ("evaporation", e.evaporation),
    ] {
        ensure!(x.is_finite() && x >= 0., "terrain.erosion.{name} must be finite and non-negative");
    }
    ensure!(e.inertia < 1., "terrain.erosion.inertia must be < 1");
    ensure!(e.capacity > 0., "terrain.erosion.capacity must be positive");
    ensure!((1..=8).contains(&e.radius), "terrain.erosion.radius must be 1..=8");
    ensure!(e.lifetime >= 1, "terrain.erosion.lifetime must be >= 1");
    if let Some(f) = &t.far_ring {
        ensure!(f.size_m.is_finite() && f.size_m > 0., "terrain.far_ring.size_m must be positive");
        ensure!(
            (65..=4097).contains(&f.resolution) && pow2_plus_1(f.resolution),
            "terrain.far_ring.resolution must be 2^n+1 between 65 and 4097"
        );
        ensure!(f.size_m > t.size_m, "terrain.far_ring.size_m must be larger than terrain.size_m");
        ensure!(f.blend_m.is_finite() && f.blend_m > 0., "terrain.far_ring.blend_m must be positive");
        if let Some(s) = f.stitch_m {
            ensure!(s.is_finite() && s >= 0. && s < t.size_m * 0.5, "terrain.far_ring.stitch_m must be in [0, size_m / 2)");
        }
        finite_range("terrain.far_ring.mountain_rise_m", &f.mountain_rise_m)?;
        if let Some(mf) = f.massif_frequency_per_km {
            ensure!(mf.is_finite() && mf > 0., "terrain.far_ring.massif_frequency_per_km must be positive");
        }
        if let Some(fl) = f.massif_floor {
            ensure!(fl.is_finite() && (0.0..=1.0).contains(&fl), "terrain.far_ring.massif_floor must be in [0, 1]");
        }
        for n in t.noise.iter().chain(&f.mountains) {
            ensure!(n.warp_km.is_finite() && n.warp_km >= 0., "noise warp_km must be non-negative");
            ensure!(n.power.is_finite() && n.power > 0. && n.power <= 8., "noise power must be in (0, 8]");
        }
        for (i, n) in f.mountains.iter().enumerate() {
            ensure!(
                n.frequency_per_km.is_finite() && n.frequency_per_km > 0. && n.amplitude_m.is_finite() && n.amplitude_m >= 0.,
                "terrain.far_ring.mountains[{i}] needs a positive frequency and non-negative amplitude"
            );
            ensure!((1..=16).contains(&n.octaves), "terrain.far_ring.mountains[{i}].octaves must be 1..=16");
        }
        if let Some(hm) = &f.heightmap {
            ensure!(!hm.path.trim().is_empty(), "terrain.far_ring.heightmap.path must be non-empty");
            finite_range("terrain.far_ring.heightmap.height_range_m", &Some(hm.height_range_m))?;
            finite_range("terrain.far_ring.heightmap.radial_rise_m", &hm.radial_rise_m)?;
        }
    }
    if let Some(h) = w.sky.as_ref().and_then(|s| s.hdri.as_ref()) {
        let has_preset = h.preset.as_deref().is_some_and(|s| !s.is_empty());
        let has_path = h.path.as_deref().is_some_and(|s| !s.is_empty());
        ensure!(has_preset || has_path, "sky.hdri requires `preset` or `path`");
        if let Some(preset) = h.preset.as_deref() {
            crate::hdri::resolve_hdri_preset(preset)?;
        }
        ensure!(
            h.ambient_tint_strength.is_none_or(|s| s.is_finite() && (0.0..=1.0).contains(&s)),
            "sky.hdri.ambient_tint_strength must be in [0, 1]"
        );
        ensure!(
            h.target_sky_luminance.is_none_or(|l| l.is_finite() && l > 0.0 && l <= 20.0),
            "sky.hdri.target_sky_luminance must be in (0, 20]"
        );
        ensure!(
            h.exposure_ev.is_none_or(|e| e.is_finite() && (-12.0..=12.0).contains(&e)),
            "sky.hdri.exposure_ev must be in [-12, 12]"
        );
        ensure!(
            h.vertical_offset_deg.is_none_or(|d| d.is_finite() && (-45.0..=45.0).contains(&d)),
            "sky.hdri.vertical_offset_deg must be in [-45, 45]"
        );
    }
    if let Some(fl) = w.trees.as_ref().and_then(|t| t.foliage_lighting.as_ref()) {
        for (name, v) in [
            ("transmission_strength", fl.transmission_strength),
            ("transmission_wrap", fl.transmission_wrap),
            ("thickness_extinction", fl.thickness_extinction),
            ("canopy_sky_transmission", fl.canopy_sky_transmission),
        ] {
            ensure!(
                v.is_none_or(|x| x.is_finite() && x >= 0.0),
                "trees.foliage_lighting.{name} must be finite and non-negative"
            );
        }
        for (name, v) in [
            ("transmission_distortion", fl.transmission_distortion),
            ("shadow_transmission_floor", fl.shadow_transmission_floor),
            ("screen_ao_weight", fl.screen_ao_weight),
            ("canopy_sky_up_bias", fl.canopy_sky_up_bias),
            ("canopy_ao_floor", fl.canopy_ao_floor),
        ] {
            ensure!(
                v.is_none_or(|x| x.is_finite() && (0.0..=1.0).contains(&x)),
                "trees.foliage_lighting.{name} must be in [0, 1]"
            );
        }
        ensure!(
            fl.transmission_power.is_none_or(|x| x.is_finite() && (0.25..=32.0).contains(&x)),
            "trees.foliage_lighting.transmission_power must be in [0.25, 32]"
        );
        ensure!(
            fl.canopy_shell_power.is_none_or(|x| x.is_finite() && (0.25..=8.0).contains(&x)),
            "trees.foliage_lighting.canopy_shell_power must be in [0.25, 8]"
        );
        if let Some(tint) = fl.transmission_tint {
            ensure!(
                tint.into_iter().all(|c| c.is_finite() && c >= 0.0),
                "trees.foliage_lighting.transmission_tint components must be finite and non-negative"
            );
        }
    }
    if let Some(a) = w.atmosphere.as_ref().and_then(|a| a.aerial_perspective.as_ref()) {
        for (name, v) in [
            ("rayleigh_scale", a.rayleigh_scale),
            ("mie_per_km", a.mie_per_km),
            ("sun_glow", a.sun_glow),
            ("start_m", a.start_m),
        ] {
            ensure!(v.is_finite() && v >= 0., "atmosphere.aerial_perspective.{name} must be finite and non-negative");
        }
        for (name, v) in [("rayleigh_scale_height_m", a.rayleigh_scale_height_m), ("mie_scale_height_m", a.mie_scale_height_m)] {
            ensure!(v.is_finite() && v > 0., "atmosphere.aerial_perspective.{name} must be positive");
        }
        ensure!(a.mie_g.is_finite() && a.mie_g.abs() < 1., "atmosphere.aerial_perspective.mie_g must be in (-1, 1)");
        ensure!(a.reference_height_m.is_none_or(f64::is_finite), "atmosphere.aerial_perspective.reference_height_m must be finite");
    }
    if let Some(fog) = w.atmosphere.as_ref().and_then(|a| a.valley_fog.as_ref()) {
        for (field, value, min, max) in [
            ("base_height_m", fog.base_height_m, -10_000.0, 10_000.0),
            ("scale_height_m", fog.scale_height_m, 1.0, 1_000.0),
            ("extinction_per_m", fog.extinction_per_m, 0.0, 0.01),
            ("start_m", fog.start_m, 0.0, 100_000.0),
            ("anisotropy", fog.anisotropy, 0.0, 0.85),
        ] {
            ensure!(
                value.is_none_or(|v| (min..=max).contains(&v)),
                "atmosphere.valley_fog.{field} must be in [{min}, {max}]"
            );
        }
    }
    if let Some(s) = w.atmosphere.as_ref().and_then(|a| a.scattering.as_ref()) {
        let pos = |name: &str, v: Option<f64>| -> Result<()> {
            ensure!(v.is_none_or(|v| v.is_finite() && v > 0.), "atmosphere.scattering.{name} must be positive");
            Ok(())
        };
        let non_neg = |name: &str, v: Option<f64>| -> Result<()> {
            ensure!(v.is_none_or(|v| v.is_finite() && v >= 0.), "atmosphere.scattering.{name} must be finite and non-negative");
            Ok(())
        };
        for (name, v) in [
            ("planet_radius_km", s.planet_radius_km),
            ("atmosphere_height_km", s.atmosphere_height_km),
            ("rayleigh_scale_height_km", s.rayleigh_scale_height_km),
            ("mie_scale_height_km", s.mie_scale_height_km),
            ("ozone_width_km", s.ozone_width_km),
            ("aerial_max_distance_km", s.aerial_max_distance_km),
            ("sun_disc_radiance_cap", s.sun_disc_radiance_cap),
        ] {
            pos(name, v)?;
        }
        for (name, v) in [
            ("mie_scattering_per_km", s.mie_scattering_per_km),
            ("mie_absorption_per_km", s.mie_absorption_per_km),
            ("ozone_center_km", s.ozone_center_km),
        ] {
            non_neg(name, v)?;
        }
        for (name, v) in [("rayleigh_scattering_per_km", s.rayleigh_scattering_per_km), ("ozone_absorption_per_km", s.ozone_absorption_per_km)] {
            ensure!(
                v.is_none_or(|c| c.iter().all(|x| x.is_finite() && *x >= 0.)),
                "atmosphere.scattering.{name} must be finite and non-negative"
            );
        }
        ensure!(s.mie_g.is_none_or(|g| g.is_finite() && g.abs() < 1.), "atmosphere.scattering.mie_g must be in (-1, 1)");
        ensure!(s.sea_level_m.is_none_or(f64::is_finite), "atmosphere.scattering.sea_level_m must be finite");
        ensure!(
            s.ground_albedo.is_none_or(|c| c.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x))),
            "atmosphere.scattering.ground_albedo must be in [0, 1]"
        );
        ensure!(
            s.sky_exposure_ev.is_none_or(|v| v.is_finite() && (-6.0..=6.0).contains(&v)),
            "atmosphere.scattering.sky_exposure_ev must be in [-6, 6]"
        );
        if let Some(sh) = &s.sun_shafts {
            ensure!(
                sh.volume_min.is_some() == sh.volume_max.is_some(),
                "atmosphere.scattering.sun_shafts.volume_min and volume_max must be given together"
            );
            if let (Some(lo), Some(hi)) = (sh.volume_min, sh.volume_max) {
                ensure!(
                    lo.iter().chain(&hi).all(|v| v.is_finite())
                        && lo[0] < hi[0]
                        && lo[1] < hi[1]
                        && lo[2] < hi[2],
                    "atmosphere.scattering.sun_shafts.volume_min must be strictly less than volume_max"
                );
            }
        }
    }
    if let Some(r) = w.atmosphere.as_ref().and_then(|a| a.realism.as_ref()) {
        for (name, v) in [
            ("gtao_radius_m", r.gtao_radius_m),
            ("gtao_max_distance_m", r.gtao_max_distance_m),
            ("vbao_thickness_m", r.vbao_thickness_m),
        ] {
            ensure!(
                v.is_none_or(|x| x.is_finite() && x > 0.0),
                "atmosphere.realism.{name} must be finite and positive"
            );
        }
        ensure!(
            r.gtao_intensity.is_none_or(|x| x.is_finite() && x >= 0.0),
            "atmosphere.realism.gtao_intensity must be finite and non-negative"
        );
    }
    for c in &w.cameras {
        let fov_ok = c.fov_deg > 0.0 && c.fov_deg < 180.0;
        let focal_ok = c.focal_length_mm.is_some_and(|f| f.is_finite() && f > 0.0);
        ensure!(fov_ok || focal_ok, "camera `{}` needs fov_deg or focal_length_mm", c.name);
        if let Some(a) = c.aperture_f {
            ensure!(a.is_finite() && a > 0.0, "camera `{}` aperture_f must be positive", c.name);
        }
        if let Some(f) = c.focus_distance_m {
            ensure!(f.is_finite() && f > 0.0, "camera `{}` focus_distance_m must be positive", c.name);
        }
        for fd in &c.frame_dressing {
            let sources = usize::from(fd.model.is_some()) + usize::from(fd.tree.is_some()) + usize::from(fd.asset.is_some());
            ensure!(sources == 1, "camera `{}` frame_dressing `{}` must set exactly one of model, tree, asset", c.name, fd.id);
            ensure!(fd.distance_m.is_finite() && fd.distance_m > 0.0, "camera `{}` frame_dressing `{}` distance_m must be positive", c.name, fd.id);
            ensure!(fd.aspect.is_finite() && fd.aspect > 0.0, "camera `{}` frame_dressing `{}` aspect must be positive", c.name, fd.id);
        }
    }
    for p in &w.props {
        let sources = usize::from(p.model.is_some()) + usize::from(p.tree.is_some()) + usize::from(p.asset.is_some());
        ensure!(sources == 1, "prop `{}` must set exactly one of model, tree, asset", p.id);
    }
    if let Some(ground) = &w.ground {
        ground.validate()?;
    }
    if let Some(c) = &w.clouds {
        c.validate()?;
    }
    let camera_names: Vec<&str> = w.cameras.iter().map(|c| c.name.as_str()).collect();
    crate::world_cinematic::validate(&w.actors, &w.camera_paths, &camera_names)?;
    unique("patch", w.patches.iter().map(|p| p.id.as_str()))?;
    for p in &w.patches {
        let [x0, z0, x1, z1] = p.rect_m;
        ensure!(
            p.rect_m.iter().all(|v| v.is_finite()) && x0 < x1 && z0 < z1,
            "patch `{}` rect_m must be finite with min < max",
            p.id
        );
        let half = t.size_m * 0.5;
        ensure!(x0 > -half && z0 > -half && x1 < half && z1 < half, "patch `{}` must lie inside the terrain", p.id);
        finite_range(&format!("patch `{}` blend_m", p.id), &Some(p.blend_m))?;
        ensure!(p.blend_m[0] >= 0., "patch `{}` blend_m must be non-negative", p.id);
        ensure!(p.source.starts_with("builtin:") && p.source.len() > 8, "patch `{}` source must be `builtin:<name>`", p.id);
        for r in &p.relief {
            ensure!(
                r.radii_m.iter().all(|v| v.is_finite() && *v > 0.)
                    && r.center_m.iter().chain(&r.edge).chain(&r.above_m).all(|v| v.is_finite())
                    && r.lift_m.is_finite()
                    && r.edge[0] < r.edge[1]
                    && r.above_m[0] < r.above_m[1],
                "patch `{}` relief `{}`: radii must be positive, edge and above_m increasing",
                p.id,
                r.id
            );
        }
    }

    let layer_ids = unique("layer", w.layers.iter().map(|l| l.id.as_str()))?;
    for l in &w.layers {
        finite_range(&format!("layer `{}` height_m", l.id), &l.rules.height_m)?;
        finite_range(&format!("layer `{}` slope_deg", l.id), &l.rules.slope_deg)?;
        if let Some(n) = &l.rules.noise {
            ensure!(n.frequency_per_km.is_finite() && n.frequency_per_km > 0., "layer `{}` noise frequency must be positive", l.id);
            if let Some(s) = n.strength {
                ensure!(s.is_finite() && (0.0..=1.0).contains(&s), "layer `{}` noise strength must be in [0, 1]", l.id);
            }
        }
        if let Some(b) = l.rules.blend_m {
            ensure!(b.is_finite() && b >= 0., "layer `{}` blend_m must be non-negative", l.id);
        }
        if let Some(sn) = l.rules.slope_noise_deg {
            ensure!(sn.is_finite() && (0.0..=45.0).contains(&sn), "layer `{}` slope_noise_deg must be in [0, 45]", l.id);
        }
        if let Some(ns) = l.rules.noise_scale_m {
            ensure!(ns.is_finite() && ns > 0.0, "layer `{}` noise_scale_m must be positive", l.id);
        }
        if let Some(es) = l.rules.edge_softness {
            ensure!(es.is_finite() && (0.02..=1.0).contains(&es), "layer `{}` edge_softness must be in [0.02, 1]", l.id);
        }
        if let Some(sb) = l.rules.slope_blend_deg {
            ensure!(sb.is_finite() && sb >= 0., "layer `{}` slope_blend_deg must be non-negative", l.id);
        }
        if let Some(ab) = l.rules.aspect_bias {
            ensure!(ab.is_finite() && (0.0..=2.0).contains(&ab), "layer `{}` aspect_bias must be in [0, 2]", l.id);
        }
        if let Some(cb) = l.rules.concavity_bias {
            ensure!(cb.is_finite() && (0.0..=2.0).contains(&cb), "layer `{}` concavity_bias must be in [0, 2]", l.id);
        }
        if let Some(m) = &l.material {
            for (name, c) in [("albedo", m.albedo), ("albedo_secondary", m.albedo_secondary)] {
                if let Some(rgb) = c {
                    ensure!(
                        rgb.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
                        "layer `{}` material.{name} channels must be in [0, 1]",
                        l.id
                    );
                }
            }
            if let Some(r) = m.roughness {
                ensure!(r.is_finite() && (0.05..=1.0).contains(&r), "layer `{}` material.roughness must be in [0.05, 1]", l.id);
            }
            if let Some(ns) = m.normal_strength {
                ensure!(ns.is_finite() && (0.0..=4.0).contains(&ns), "layer `{}` material.normal_strength must be in [0, 4]", l.id);
            }
            if let Some(ds) = m.detail_scale_m {
                ensure!(ds.is_finite() && ds > 0.0, "layer `{}` material.detail_scale_m must be positive", l.id);
            }
        }
    }
    validate_trees(w)?;
    let scatter_ids = unique("scatter", w.scatter.iter().map(|s| s.id.as_str()))?;
    for s in &w.scatter {
        ensure!(
            s.density_per_ha.is_some() != s.density_per_100m2.is_some(),
            "scatter `{}` needs exactly one of density_per_ha / density_per_100m2",
            s.id
        );
        ensure!(s.density_per_m2().is_finite() && s.density_per_m2() >= 0., "scatter `{}` density must be non-negative", s.id);
        ensure!(s.source.is_some() != !s.tags.is_empty(), "scatter `{}` needs exactly one of source / tags", s.id);
        for (name, v) in [
            ("min_spacing_m", s.min_spacing_m),
            ("offset_m", s.offset_m),
            ("band_m", s.band_m),
            ("mount_height_m", s.mount_height_m),
            ("door_gap_m", s.door_gap_m),
            ("yaw_jitter_deg", s.yaw_jitter_deg),
        ] {
            ensure!(v.is_none_or(|v| v.is_finite() && v >= 0.), "scatter `{}` {name} must be non-negative", s.id);
        }
        ensure!(s.step_m.is_none_or(|v| v.is_finite() && v > 0.), "scatter `{}` step_m must be positive", s.id);
        ensure!(
            s.step_m.is_none() || !matches!(s.anchor, agf_wb_scatter::ScatterAnchor::Terrain),
            "scatter `{}` step_m needs a line anchor (building_*, under_eave, road_edge)",
            s.id
        );
        if let Some(c) = &s.cluster {
            ensure!(c.count >= 1 && c.count <= 64, "scatter `{}` cluster.count must be 1..=64", s.id);
            ensure!(c.radius_m.is_finite() && c.radius_m >= 0. && (0.0..=1.0).contains(&c.jitter), "scatter `{}` cluster radius/jitter out of range", s.id);
        }
        for (name, r) in [("region_m", s.region_m), ("density_map.rect_m", s.density_map.as_ref().map(|d| d.rect_m))] {
            if let Some([x0, z0, x1, z1]) = r {
                ensure!([x0, z0, x1, z1].iter().all(|v| v.is_finite()) && x0 < x1 && z0 < z1, "scatter `{}` {name} must be finite with min < max", s.id);
            }
        }
        if let Some(d) = &s.density_map {
            ensure!(!d.path.contains("..") && d.path.ends_with(".png"), "scatter `{}` density_map.path must be a relative .png", s.id);
        }
        for l in &s.on_layers {
            ensure!(layer_ids.contains(l.as_str()), "scatter `{}` references unknown layer `{l}`", s.id);
        }
        finite_range(&format!("scatter `{}` height_m", s.id), &s.constraints.height_m)?;
        finite_range(&format!("scatter `{}` slope_deg", s.id), &s.constraints.slope_deg)?;
        finite_range(&format!("scatter `{}` scale", s.id), &s.scale)?;
        if let Some([lo, _]) = s.scale {
            ensure!(lo > 0., "scatter `{}` scale must be positive", s.id);
        }
        for (name, v) in [
            ("min_distance_m", s.constraints.min_distance_m),
            ("avoid_roads_m", s.constraints.avoid_roads_m),
            ("avoid_water_m", s.constraints.avoid_water_m),
        ] {
            if let Some(v) = v {
                ensure!(v.is_finite() && v >= 0., "scatter `{}` {name} must be non-negative", s.id);
            }
        }
        ensure!(
            s.lod_distances_m.iter().all(|d| d.is_finite() && *d > 0.)
                && s.lod_distances_m.windows(2).all(|p| p[0] < p[1]),
            "scatter `{}` lod_distances_m must be positive and strictly increasing",
            s.id
        );
    }
    let road_ids = unique("road", w.roads.iter().map(|r| r.id.as_str()))?;
    for r in &w.roads {
        ensure!(r.width_m.is_finite() && r.width_m > 0., "road `{}` width_m must be positive", r.id);
        ensure!(r.points.len() >= 2, "road `{}` needs at least 2 points", r.id);
        ensure!(r.points.iter().flatten().all(|v| v.is_finite()), "road `{}` has non-finite points", r.id);
    }
    unique("settlement", w.settlements.iter().map(|s| s.id.as_str()))?;
    for s in &w.settlements {
        ensure!(road_ids.contains(s.along_road.as_str()), "settlement `{}` references unknown road `{}`", s.id, s.along_road);
        ensure!(s.spacing_m.is_finite() && s.spacing_m > 0., "settlement `{}` spacing_m must be positive", s.id);
        for c in &s.clear_scatter {
            ensure!(scatter_ids.contains(c.as_str()), "settlement `{}` references unknown scatter `{c}`", s.id);
        }
    }
    unique("building", w.buildings.iter().map(|b| b.id.as_str()))?;
    for b in &w.buildings {
        ensure!(b.style.sanitized() == b.style, "building `{}` style has values outside the supported ranges", b.id);
        if let Some(f) = &b.form {
            agf_wb_kit::kit::validate_form(&format!("building `{}` form", b.id), f)?;
            ensure!(b.kit.is_some(), "building `{}` has a form but no kit", b.id);
        }
    }
    if let Some(wd) = &w.water {
        for c in [wd.shallow_color, wd.deep_color, wd.absorption, wd.scatter_color].into_iter().flatten() {
            ensure!(c.iter().all(|v| v.is_finite() && *v >= 0.), "water colours/absorption must be finite and non-negative");
        }
    }
    if let Some(gs) = &w.gpu_scatter {
        ensure!(gs.density_per_m2.is_finite() && gs.density_per_m2 >= 0., "gpu_scatter.density_per_m2 must be finite and non-negative");
        ensure!(gs.radius_m.is_finite() && gs.radius_m > 0., "gpu_scatter.radius_m must be positive");
        ensure!(gs.fade_m.is_finite() && gs.fade_m >= 0. && gs.fade_m <= gs.radius_m, "gpu_scatter.fade_m must be in 0..=radius_m");
        ensure!(gs.scale[0].is_finite() && gs.scale[1].is_finite() && gs.scale[0] > 0. && gs.scale[0] <= gs.scale[1], "gpu_scatter.scale must be a positive ascending range");
        ensure!(gs.height_scale[0].is_finite() && gs.height_scale[1].is_finite() && gs.height_scale[0] > 0. && gs.height_scale[0] <= gs.height_scale[1], "gpu_scatter.height_scale must be a positive ascending range");
        ensure!(gs.clumping.is_finite() && (0.0..=1.0).contains(&gs.clumping), "gpu_scatter.clumping must be in 0..=1");
        ensure!(gs.flowers.is_finite() && (0.0..=1.0).contains(&gs.flowers), "gpu_scatter.flowers must be in 0..=1");
        ensure!(gs.min_normal_y.is_finite() && (0.0..=1.0).contains(&gs.min_normal_y), "gpu_scatter.min_normal_y must be in 0..=1");
        ensure!(gs.hue_bias.is_finite() && (-0.5..=0.5).contains(&gs.hue_bias), "gpu_scatter.hue_bias must be in -0.5..=0.5");
        if let Some(r) = gs.region_m {
            ensure!(r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1], "gpu_scatter.region_m must have max > min");
        }
    }
    unique("camera", w.cameras.iter().map(|c| c.name.as_str()))?;
    for c in &w.cameras {
        ensure!(
            c.eye.iter().flatten().all(|v| v.is_finite()) && c.target.iter().all(|v| v.is_finite()),
            "camera `{}` has non-finite coordinates",
            c.name
        );
        ensure!(c.eye[0].is_some() && c.eye[2].is_some(), "camera `{}` eye x/z must be numbers", c.name);
        ensure!(
            c.focal_length_mm.is_some() || (c.fov_deg.is_finite() && c.fov_deg > 0. && c.fov_deg < 180.),
            "camera `{}` fov_deg out of range",
            c.name
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn world_with_sun_angular_diameter(degrees: f64) -> Value {
        let mut world: Value =
            serde_json::from_str(include_str!("../../../examples/worlds/minimal.world.json"))
                .unwrap();
        world["render"] = serde_json::json!({
            "shadows": {"enabled": true, "sun_angular_diameter_deg": degrees}
        });
        world
    }

    #[test]
    fn sun_angular_diameter_accepts_ten_degrees() {
        let world = world_with_sun_angular_diameter(10.0);
        let desc: WorldDesc = serde_json::from_value(world.clone()).unwrap();
        validate_semantics(&desc).unwrap();
        let loaded = load_world_bytes(&serde_json::to_vec(&world).unwrap()).unwrap();
        assert_eq!(loaded.render.unwrap().shadows.unwrap().sun_angular_diameter_deg, Some(10.0));
    }

    #[test]
    fn sun_angular_diameter_rejects_values_outside_contract() {
        for degrees in [0.0, 10.01] {
            let world = world_with_sun_angular_diameter(degrees);
            let desc: WorldDesc = serde_json::from_value(world.clone()).unwrap();
            let err = validate_semantics(&desc).unwrap_err().to_string();
            assert!(err.contains("sun_angular_diameter_deg must be in (0, 10]"), "{err}");
            let err = load_world_bytes(&serde_json::to_vec(&world).unwrap()).unwrap_err().to_string();
            assert!(err.contains("world schema mismatch") && err.contains("sun_angular_diameter_deg"), "{err}");
        }
    }

    #[test]
    fn upscale_schema_and_semantics_validation() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/worlds/minimal.world.json"))
                .unwrap();
        // Absent render.upscale stays None (default-off).
        let loaded_default = load_world_bytes(&serde_json::to_vec(&base).unwrap()).unwrap();
        assert!(loaded_default.render.as_ref().and_then(|r| r.upscale.as_ref()).is_none());

        // Every documented mode, quality preset, and fallback policy validates cleanly.
        for mode in ["off", "fsr1", "fsr2", "dlss", "xess", "metalfx"] {
            for quality in ["native", "ultra_quality", "quality", "balanced", "performance"] {
                let mut world = base.clone();
                world["render"] = serde_json::json!({
                    "upscale": {
                        "mode": mode,
                        "quality": quality,
                        "render_scale": 0.67,
                        "sharpness": 0.5,
                        "fallback": "strict"
                    }
                });
                let desc: WorldDesc = serde_json::from_value(world.clone()).unwrap();
                validate_semantics(&desc).unwrap();
                let loaded = load_world_bytes(&serde_json::to_vec(&world).unwrap()).unwrap();
                let up = loaded.render.unwrap().upscale.unwrap();
                assert_eq!(up.mode.as_deref(), Some(mode));
                assert_eq!(up.quality.as_deref(), Some(quality));
                assert_eq!(up.fallback.as_deref(), Some("strict"));
            }
        }
        for fb in ["strict", "fsr2", "fsr1", "off"] {
            let mut world = base.clone();
            world["render"] = serde_json::json!({"upscale": {"mode": "dlss", "fallback": fb}});
            let desc: WorldDesc = serde_json::from_value(world.clone()).unwrap();
            validate_semantics(&desc).unwrap();
            let loaded = load_world_bytes(&serde_json::to_vec(&world).unwrap()).unwrap();
            assert_eq!(loaded.render.unwrap().upscale.unwrap().fallback.as_deref(), Some(fb));
        }

        // Unknown mode, out-of-range render_scale / sharpness, and unknown fields are rejected.
        for bad in [
            serde_json::json!({"mode": "unknown"}),
            serde_json::json!({"mode": "fsr1", "quality": "extreme"}),
            serde_json::json!({"mode": "fsr1", "render_scale": 0.25}),
            serde_json::json!({"mode": "fsr1", "render_scale": 1.25}),
            serde_json::json!({"mode": "fsr1", "sharpness": -0.1}),
            serde_json::json!({"mode": "fsr1", "sharpness": 1.5}),
            serde_json::json!({"mode": "fsr1", "fallback": "silent"}),
            serde_json::json!({"mode": "fsr1", "bogus_key": true}),
        ] {
            let mut world = base.clone();
            world["render"] = serde_json::json!({"upscale": bad});
            assert!(
                load_world_bytes(&serde_json::to_vec(&world).unwrap()).is_err(),
                "expected invalid upscale config to fail: {bad}"
            );
        }
    }

    #[test]
    fn ambient_wind_is_optional_and_strictly_validated() {
        let path = root().join("examples/worlds/minimal.world.json");
        let mut desc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let load = |value: &Value| load_world_bytes(&serde_json::to_vec(value).unwrap());
        assert!(load(&desc).unwrap().wind.is_none());
        desc["wind"] = serde_json::json!({"dir_deg": -48.3, "speed_m_s": 5.0});
        assert_eq!(load(&desc).unwrap().wind.unwrap().gust_period_s, 8.0);
        desc["wind"]["speed_m_s"] = serde_json::json!(-1);
        assert!(load(&desc).is_err());
        desc["wind"] = serde_json::json!({"local_emitters": []});
        assert!(load(&desc).is_err());
    }

    #[test]
    fn ambient_wind_with_rotor_rejects_non_finite_fields() {
        let path = root().join("examples/worlds/minimal.world.json");
        let mut input: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        input["wind"] = serde_json::json!({
            "speed_m_s": 5.0,
            "rotors": [{"node": "mill", "rpm_per_m_s": 1.65}]
        });
        let mut desc = load_world_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let wind = desc.wind.as_mut().unwrap();
        assert_eq!(wind.rotors[0].node, "mill");
        wind.speed_m_s = f32::NAN;
        assert_eq!(
            validate_semantics(&desc).unwrap_err().to_string(),
            "wind values must be finite"
        );
    }

    #[test]
    fn examples_load() {
        let m = load_world(root().join("examples/worlds/minimal.world.json")).unwrap();
        assert_eq!(m.id, "minimal");
        assert_eq!(m.terrain.resolution, 65);
        let s = load_world(root().join("examples/worlds/snow-monastery.world.json")).unwrap();
        assert_eq!(s.terrain.size_m, 4000.);
        assert_eq!(s.terrain.resolution, 2049);
        assert!(s.cameras.iter().any(|c| c.hero));
        assert!(s.cameras.iter().any(|c| c.eye[1].is_none()));
        assert!(!s.scatter.is_empty() && !s.layers.is_empty());
        let r = load_world(root().join("examples/worlds/rivervale.world.json")).unwrap();
        assert!(r.atmosphere.unwrap().aerial_perspective.unwrap().enabled);
        assert!(!r.terrain.far_ring.unwrap().mountains.is_empty());
        assert_eq!(r.patches.len(), 1);
    }

    #[test]
    fn skyreach_showcase_parses_clouds_actors_optics_and_paths() {
        let w = load_world(root().join("examples/worlds/skyreach.world.json")).unwrap();
        let c = w.clouds.as_ref().unwrap();
        assert!(c.altitude_m[1] > c.altitude_m[0]);
        assert!(c.type_value().unwrap().is_some_and(|t| (0.0..=1.0).contains(&t)));
        assert_eq!(w.actors.len(), 1);
        assert!(w.actors[0].materials.contains_key("*"));
        let hero = w.cameras.iter().find(|c| c.name == "hero_dragon").unwrap();
        let f = hero.focal_length_mm.unwrap();
        assert!((hero.fov_y_rad() - fov_for_focal(f, DEFAULT_SENSOR_HEIGHT_MM)).abs() < 1e-12);
        // 85 mm on a 24 mm gate: 2 atan(12 / 85) = 16.07 degrees.
        assert!((fov_for_focal(85.0, 24.0).to_degrees() - 16.07).abs() < 0.01);
        assert!(hero.aperture_f.is_some());
        assert_eq!(w.camera_paths[0].camera, "deck_wide");
        assert!(w.sky.as_ref().unwrap().sun_elevation_deg.is_some());
        // Clouds are off by default: a world without a `clouds` section has no layer (rivervale
        // has had one since P-9 concept-match v1, 42df42a; snow-monastery and minimal have none).
        assert!(load_world(root().join("examples/worlds/snow-monastery.world.json")).unwrap().clouds.is_none());
        assert!(load_world(root().join("examples/worlds/minimal.world.json")).unwrap().clouds.is_none());
    }

    #[test]
    fn castle_dragon_extends_rivervale_with_clouds_dragon_and_rigs() {
        let w = load_world(root().join("examples/worlds/castle-dragon.world.json")).unwrap();
        let base = load_world(root().join("examples/worlds/rivervale.world.json")).unwrap();
        assert_eq!(w.id, "castle-dragon");
        let ids: Vec<&str> = w.extends_chain.iter().map(|e| e.world_id.as_str()).collect();
        assert_eq!(ids, vec!["rivervale", "castle-dragon"]);
        let demo = load_world(root().join("examples/worlds/castle-demo.world.json")).unwrap();
        let demo_ids: Vec<&str> = demo.extends_chain.iter().map(|e| e.world_id.as_str()).collect();
        assert_eq!(demo_ids, vec!["rivervale", "castle-dragon", "castle-demo"]);
        // Both castle-dragon and rivervale declare a cloud layer (rivervale copied castle-dragon's
        // clouds block in 42df42a); castle-dragon overrides the far-ring terrain and appends its
        // dragon actor and chase/orbit/track cameras.
        assert!(w.clouds.is_some());
        assert_ne!(w.terrain, base.terrain);
        assert_eq!(w.patches, base.patches);
        assert_eq!(w.cameras.len(), base.cameras.len() + 5);
        assert!(w.cameras.iter().any(|c| c.rig.as_ref().is_some_and(|r| r.kind == "orbit")));
        let dragon = &w.actors[0];
        let r = agf_core::routine::Routine::from_json(&std::fs::read(root().join("examples/worlds").join(dragon.routine.as_ref().unwrap())).unwrap()).unwrap();
        assert!((60.0..=95.0).contains(&r.period()), "loop {}", r.period());
        let perch: f32 = r.timeline().iter().filter(|s| s.0 == "perch").map(|s| s.2).sum();
        assert!(perch >= 15.0);
        // The loop reaches above the cloud deck top and returns to the roof.
        let top = w.clouds.as_ref().unwrap().altitude_m[1] as f32;
        let max_y = (0..900).map(|i| r.sample(i as f32 * 0.1).position.y).fold(f32::MIN, f32::max);
        assert!(max_y > top, "routine peaks at {max_y} m, deck top {top} m");
        // One low pass (10-25 m class) near the road for the downwash on the plants.
        let min_flight_y = (0..950)
            .map(|i| r.sample(i as f32 * 0.1))
            .filter(|p| p.state != "perch" && p.state != "land" && p.state != "takeoff")
            .map(|p| p.position.y)
            .fold(f32::MAX, f32::min);
        assert!(min_flight_y < 35.0, "no low pass: lowest flight point {min_flight_y} m");
    }

    #[test]
    fn castle_tactical_flightplan_stays_inside_its_envelope() {
        let w = load_world(root().join("examples/worlds/castle-dragon-flightplan.world.json")).unwrap();
        let base = load_world(root().join("examples/worlds/rivervale.world.json")).unwrap();
        assert_eq!(w.id, "castle-dragon-flightplan");
        // Both castle-dragon and rivervale declare a cloud layer (rivervale copied castle-dragon's
        // clouds block in 42df42a); castle-dragon overrides the far-ring terrain and appends its
        // dragon actor and chase/orbit/track cameras.
        assert!(w.clouds.is_some());
        assert_ne!(w.terrain, base.terrain);
        assert_eq!(w.patches, base.patches);
        assert_eq!(w.cameras.len(), base.cameras.len() + 5);
        assert!(w.cameras.iter().any(|c| c.rig.as_ref().is_some_and(|r| r.kind == "orbit")));
        let dragon = &w.actors[0];
        let r = agf_core::routine::Routine::from_json(&std::fs::read(root().join("examples/worlds").join(dragon.routine.as_ref().unwrap())).unwrap()).unwrap();
        // A showable loop (about two and a half minutes) flown inside the dragon's envelope.
        assert!((100.0..=160.0).contains(&r.period()), "loop {}", r.period());
        assert!(r.check().is_empty(), "{:?}", r.check());
        let perch: f32 = r.timeline().iter().filter(|s| s.0 == "perch").map(|s| s.2).sum();
        assert!(perch >= 12.0);
        // The loop reaches above the cloud deck top and returns to the roof.
        let top = w.clouds.as_ref().unwrap().altitude_m[1] as f32;
        let n = (r.period() * 10.0) as usize;
        let max_y = (0..n).map(|i| r.sample(i as f32 * 0.1).position.y).fold(f32::MIN, f32::max);
        assert!(max_y > top, "routine peaks at {max_y} m, deck top {top} m");
        // One low pass (10-25 m class) near the road for the downwash on the plants.
        let min_flight_y = (0..950)
            .map(|i| r.sample(i as f32 * 0.1))
            .filter(|p| p.state != "perch" && p.state != "land" && p.state != "takeoff")
            .map(|p| p.position.y)
            .fold(f32::MAX, f32::min);
        assert!(min_flight_y < 35.0, "no low pass: lowest flight point {min_flight_y} m");
    }

    #[test]
    fn river_is_optional_and_does_not_invalidate_base_terrain_cache() {
        let mut v = serde_json::json!({
            "schema": "agf-world/0.1", "id": "river-fixture",
            "terrain": {"size_m": 128, "resolution": 129, "seed": 42}
        });
        let parse = |value: &serde_json::Value| load_world_bytes(&serde_json::to_vec(value).unwrap());
        let base = parse(&v).unwrap();
        assert!(base.terrain.river.is_none());
        assert!(serde_json::to_value(&base.terrain).unwrap().get("river").is_none());
        v["terrain"]["river"] = serde_json::json!({
            "centerline_m": [[-20.0, 3.0], [20.0, 5.0]],
            "level_m": 4.0, "half_width_m": 3.0, "depth_m": 1.5, "bank_width_m": 2.5, "flow_mps": 1.5
        });
        let on = parse(&v).unwrap();
        assert_eq!(on.terrain, serde_json::from_value::<agf_wb_terrain::TerrainDesc>(serde_json::to_value(&on.terrain).unwrap()).unwrap());
        assert!(on.terrain.river.as_ref().unwrap().rapids.is_empty());
        assert!(on.terrain.river.as_ref().unwrap().bank_vegetation.is_none());
        assert!(on.terrain.river.as_ref().unwrap().stones.is_none());
        assert_eq!(crate::terrain_gen::terrain_key(&on.terrain), crate::terrain_gen::terrain_key(&base.terrain));
        v["terrain"]["river"]["stones"] = serde_json::json!({
            "bank_spacing_m": 3.0, "bank_height_m": [0.7, 1.5], "pebble_density_per_100m2": 28.0, "pebble_height_m": [0.14, 0.42]
        });
        assert!(parse(&v).unwrap().terrain.river.unwrap().stones.is_some());
        v["terrain"]["river"]["stones"]["bank_height_m"] = serde_json::json!([2.0, 1.0]);
        assert!(parse(&v).unwrap_err().to_string().contains("stones"));
        v["terrain"]["river"].as_object_mut().unwrap().remove("stones");
        v["terrain"]["river"]["bank_vegetation"] = serde_json::json!({
            "width_m": 2.0, "density_mul": 0.22, "height_mul": 0.28
        });
        assert!(parse(&v).unwrap().terrain.river.unwrap().bank_vegetation.is_some());
        v["terrain"]["river"]["bank_vegetation"]["width_m"] = 3.0.into();
        assert!(parse(&v).unwrap_err().to_string().contains("bank_vegetation"));
        v["terrain"]["river"].as_object_mut().unwrap().remove("bank_vegetation");
        v["terrain"]["river"]["centerline_m"][1] = serde_json::json!([-20.0, 3.0]);
        assert!(parse(&v).unwrap_err().to_string().contains("consecutive points"));
    }

    #[test]
    fn ambient_particle_world_schema_is_opt_in_and_rejects_triggers() {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../examples/worlds/minimal.world.json"
        )).unwrap();
        let read = |v: &Value| load_world_bytes(&serde_json::to_vec(v).unwrap());
        let old = read(&value).unwrap();
        assert!(old.particles.is_none());
        assert!(serde_json::to_value(old).unwrap().get("particles").is_none());
        value["particles"] = serde_json::json!({
            "files": ["../fx/showcase-smoke.particles.json"],
            "emitters": [{"id": "fixture", "effect": "chimney_smoke", "at": {"position": [0, 1, 2]}}]
        });
        assert_eq!(read(&value).unwrap().particles.unwrap().emitters.len(), 1);
        value["particles"]["emitters"][0]["on_actor_event"] = serde_json::json!({"kind": "landing"});
        assert!(read(&value).is_err());
    }

    #[test]
    fn extends_merges_objects_replaces_arrays_and_appends() {
        let dir = std::env::temp_dir().join(format!("agf-extends-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(root().join("examples/worlds/minimal.world.json"), dir.join("base.world.json")).unwrap();
        let base = load_world(dir.join("base.world.json")).unwrap();
        std::fs::write(
            dir.join("child.world.json"),
            serde_json::json!({
                "extends": "base.world.json",
                "id": "child",
                "terrain": {"water_level_m": -3.0},
                "append": {"cameras": [{"name": "extra", "eye": [0, 5, 0], "target": [0, 0, -1], "fov_deg": 50}]}
            })
            .to_string(),
        )
        .unwrap();
        let w = load_world(dir.join("child.world.json")).unwrap();
        assert_eq!(w.id, "child");
        assert_eq!(w.terrain.water_level_m, -3.0);
        assert_eq!(w.terrain.resolution, base.terrain.resolution);
        assert_eq!(w.cameras.len(), base.cameras.len() + 1);
        assert_eq!(w.cameras.last().unwrap().name, "extra");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn camera_needs_fov_or_focal_and_paths_need_known_cameras() {
        let mut v = minimal();
        v["cameras"] = serde_json::json!([{"name": "a", "eye": [0, 1, 0], "target": [0, 0, -1]}]);
        assert!(err_of(&v).contains("schema mismatch"));
        v["cameras"] = serde_json::json!([{"name": "a", "eye": [0, 1, 0], "target": [0, 0, -1], "focal_length_mm": 50}]);
        v["camera_paths"] = serde_json::json!([{"name": "p", "camera": "b", "keys": [
            {"t": 0, "eye": [0, 1, 0], "target": [0, 0, -1]}, {"t": 1, "eye": [1, 1, 0], "target": [0, 0, -1]}]}]);
        assert!(err_of(&v).contains("unknown camera"));
        v["camera_paths"][0]["camera"] = serde_json::json!("a");
        assert!(load_world_bytes(&serde_json::to_vec(&v).unwrap()).is_ok());
        v["clouds"] = serde_json::json!({"altitude_m": [2000, 1000]});
        assert!(err_of(&v).contains("altitude_m"));
    }

    #[test]
    fn sun_shafts_are_opt_in_and_validated() {
        let mut v = minimal();
        v["atmosphere"] = serde_json::json!({"scattering": {}});
        let read = |v: &serde_json::Value| load_world_bytes(&serde_json::to_vec(v).unwrap());
        let w = read(&v).unwrap();
        assert!(w.atmosphere.unwrap().scattering.unwrap().sun_shafts.is_none());
        v["atmosphere"]["scattering"]["sun_shafts"] = serde_json::json!({
            "enabled": true,
            "method": "screen_space",
            "extinction_per_m": 0.0015,
            "max_distance_m": 1500.0,
            "steps": 64,
            "absorption": 0.2,
            "scattering": 0.3,
            "density_factor": 0.01,
            "fog_color": [1.0, 0.96, 0.90],
            "light_tint": [1.0, 0.92, 0.80],
            "light_intensity": 0.8,
            "ambient_color": [0.4, 0.5, 0.7],
            "ambient_intensity": 0.05,
            "jitter": 0.8,
            "shadow_depth_bias": 0.05,
            "near_focus": 0.5,
            "volume_min": [-40.0, 0.0, 90.0],
            "volume_max": [10.0, 45.0, 145.0],
            "debug_view": "visibility",
            "resolution": "half"
        });
        let shafts = read(&v).unwrap().atmosphere.unwrap().scattering.unwrap().sun_shafts.unwrap();
        assert!(shafts.enabled);
        assert_eq!(shafts.method, Some(SunShaftMethod::ScreenSpace));
        assert_eq!(shafts.steps, Some(64));
        assert_eq!(shafts.absorption, Some(0.2));
        assert_eq!(shafts.scattering, Some(0.3));
        assert_eq!(shafts.debug_view, Some(SunShaftDebugView::Visibility));
        assert_eq!(shafts.resolution, Some(SunShaftResolution::Half));
        v["atmosphere"]["scattering"]["sun_shafts"]["steps"] = serde_json::json!(129);
        assert!(err_of(&v).contains("sun_shafts/steps"));
        v["atmosphere"]["scattering"]["sun_shafts"]["steps"] = serde_json::json!(48);
        v["atmosphere"]["scattering"]["sun_shafts"]["extinction_per_m"] = serde_json::json!(-0.01);
        assert!(err_of(&v).contains("sun_shafts/extinction_per_m"));
        v["atmosphere"]["scattering"]["sun_shafts"]["extinction_per_m"] = serde_json::json!(0.0015);
        v["atmosphere"]["scattering"]["sun_shafts"]["method"] = serde_json::json!("unknown");
        assert!(err_of(&v).contains("sun_shafts/method"));
        v["atmosphere"]["scattering"]["sun_shafts"]["method"] = serde_json::json!("world_space");
        v["atmosphere"]["scattering"]["sun_shafts"]["debug_view"] = serde_json::json!("bogus");
        assert!(err_of(&v).contains("sun_shafts/debug_view"));
        v["atmosphere"]["scattering"]["sun_shafts"]["debug_view"] = serde_json::json!("occlusion_mask");
        v["atmosphere"]["scattering"]["sun_shafts"]["volume_min"] = serde_json::json!([20.0, 0.0, 90.0]);
        assert!(err_of(&v).contains("volume_min"));
        v["atmosphere"]["scattering"]["sun_shafts"].as_object_mut().unwrap().remove("volume_max");
        assert!(err_of(&v).contains("volume_min"));
    }

    #[test]
    fn valley_fog_is_opt_in_and_validated_with_scattering() {
        let mut v = minimal();
        v["atmosphere"] = serde_json::json!({"scattering": {"enabled": true}});
        let read = |v: &serde_json::Value| load_world_bytes(&serde_json::to_vec(v).unwrap());
        assert!(read(&v).unwrap().atmosphere.unwrap().valley_fog.is_none());

        v["atmosphere"]["valley_fog"] = serde_json::json!({});
        assert!(!read(&v).unwrap().atmosphere.unwrap().valley_fog.unwrap().enabled);

        let valid = serde_json::json!({
            "enabled": true, "base_height_m": -12.0, "scale_height_m": 72.0,
            "extinction_per_m": 0.0008, "start_m": 180.0, "anisotropy": 0.5
        });
        v["atmosphere"]["valley_fog"] = valid.clone();
        let a = read(&v).unwrap().atmosphere.unwrap();
        assert!(a.scattering.unwrap().enabled);
        assert_eq!(a.valley_fog.unwrap().start_m, Some(180.0));

        for (field, bad) in [
            ("enabled", serde_json::json!(1)),
            ("base_height_m", serde_json::json!(-10_001)),
            ("scale_height_m", serde_json::json!(0)),
            ("extinction_per_m", serde_json::json!(-0.01)),
            ("start_m", serde_json::json!(-1)),
            ("anisotropy", serde_json::json!(1)),
            ("density", serde_json::json!(0.01)),
        ] {
            v["atmosphere"]["valley_fog"] = valid.clone();
            v["atmosphere"]["valley_fog"][field] = bad;
            assert!(err_of(&v).contains("valley_fog"), "accepted {field}");
        }
    }

    #[test]
    fn atmosphere_and_patch_errors_fail() {
        let mut v = minimal();
        v["atmosphere"] = serde_json::json!({"aerial_perspective": {"enabled": true, "mie_g": 1.5}});
        assert!(err_of(&v).contains("schema mismatch"));
        let mut v = minimal();
        v["patches"] = serde_json::json!([{"id": "p", "source": "builtin:x", "rect_m": [-10, -10, 500, 10], "blend_m": [0, 10]}]);
        assert!(err_of(&v).contains("inside the terrain"));
        let mut v = minimal();
        v["terrain"]["far_ring"] = serde_json::json!({"size_m": 100, "resolution": 65});
        assert!(err_of(&v).contains("larger than terrain.size_m"));
    }

    #[test]
    fn invalid_example_fails_with_message() {
        let e = load_world(root().join("examples/invalid/world-bad-resolution.world.json"))
            .unwrap_err();
        let msg = format!("{e:#}");
        assert!(msg.contains("resolution"), "{msg}");
    }

    #[test]
    fn gpu_scatter_defaults_off_and_validates() {
        let m = load_world(root().join("examples/worlds/minimal.world.json")).unwrap();
        assert!(m.gpu_scatter.is_none());
        assert!(!m.gpu_scatter_enabled());
        let r = load_world(root().join("examples/worlds/rivervale.world.json")).unwrap();
        assert!(!r.gpu_scatter_enabled());
        let opt_in_path = root().join("examples/worlds/rivervale-gpu-scatter.world.json");
        let opt_in = load_world(&opt_in_path).unwrap();
        assert!(opt_in.gpu_scatter_enabled());
        assert_eq!(opt_in.id, r.id);
        let (leaf, ancestors) = opt_in.extends_chain.split_last().unwrap();
        assert_eq!(ancestors, r.extends_chain.as_slice());
        assert_eq!(leaf.path, opt_in_path);
        assert_eq!(leaf.world_id, r.id);

        let mut v = minimal();
        v["gpu_scatter"] = serde_json::json!({
            "enabled": true,
            "density_per_m2": 14.0,
            "radius_m": 110.0,
            "fade_m": 45.0,
            "hue_bias": 0.1,
            "seed": 77
        });
        let w = load_world_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(w.gpu_scatter_enabled());
        assert_eq!(w.gpu_scatter.as_ref().unwrap().seed, 77);

        let mut bad = v.clone();
        bad["gpu_scatter"]["fade_m"] = serde_json::json!(200.0);
        assert!(err_of(&bad).contains("fade_m"));

        let mut bad_hue = v.clone();
        bad_hue["gpu_scatter"]["hue_bias"] = serde_json::json!(0.9);
        assert!(err_of(&bad_hue).contains("schema mismatch"));

        let mut rule_on = minimal();
        rule_on["scatter"] = serde_json::json!([{
            "id": "g",
            "source": {"generator": "grass", "params": {"species": "meadow"}},
            "density_per_100m2": 20,
            "gpu_scatter": true
        }]);
        let w_rule = load_world_bytes(&serde_json::to_vec(&rule_on).unwrap()).unwrap();
        assert!(w_rule.gpu_scatter_enabled());
    }

    #[test]
    fn gpu_scatter_rule_round_trips() {
        let mut input = minimal();
        input["scatter"] = serde_json::json!([{
            "id": "g",
            "source": {"generator": "grass", "params": {"species": "meadow"}},
            "density_per_100m2": 20,
            "gpu_scatter": true
        }]);
        let mut world = load_world_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(world.gpu_scatter.is_none());
        assert!(world.gpu_scatter_enabled());

        let rule = &world.scatter[0];
        let serialized = serde_json::to_value(rule).unwrap();
        assert_eq!(serialized["gpu_scatter"], Value::Bool(true));
        let decoded: agf_wb_scatter::ScatterDesc = serde_json::from_value(serialized).unwrap();
        assert_eq!(&decoded, rule);

        world.scatter[0] = decoded;
        assert!(world.gpu_scatter_enabled());
    }

    #[test]
    fn terrain_layer_material_fields_parse_and_validate() {
        let mut v = minimal();
        v["layers"] = serde_json::json!([
            {
                "id": "alpine-rock",
                "role": "terrain:rock",
                "rules": {
                    "height_m": [850, 5000],
                    "slope_deg": [28, 90],
                    "blend_m": 180,
                    "slope_blend_deg": 8,
                    "noise": {"frequency_per_km": 2.4, "threshold": 0.45, "strength": 0.7}
                },
                "material": {
                    "albedo": [0.15, 0.16, 0.17],
                    "albedo_secondary": [0.24, 0.21, 0.18],
                    "roughness": 0.88,
                    "normal_strength": 0.9,
                    "detail_scale_m": 120.0
                }
            },
            {
                "id": "montane-forest",
                "role": "terrain:forest",
                "rules": {"height_m": [10, 1200], "slope_deg": [0, 36], "blend_m": 120}
            }
        ]);
        let w = load_world_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        let rock = &w.layers[0];
        assert_eq!(rock.rules.slope_blend_deg, Some(8.0));
        assert_eq!(rock.rules.noise.as_ref().unwrap().strength, Some(0.7));
        let mat = rock.material.as_ref().unwrap();
        assert_eq!(mat.albedo, Some([0.15, 0.16, 0.17]));
        assert_eq!(mat.detail_scale_m, Some(120.0));

        let mut bad = v.clone();
        bad["layers"][0]["material"]["roughness"] = serde_json::json!(1.5);
        assert!(err_of(&bad).contains("roughness"));
        let mut bad = v.clone();
        bad["layers"][0]["material"]["albedo"] = serde_json::json!([-0.1, 0.2, 0.2]);
        assert!(err_of(&bad).contains("albedo"));
        let mut bad = v.clone();
        bad["layers"][0]["material"]["detail_scale_m"] = serde_json::json!(0.0);
        assert!(err_of(&bad).contains("detail_scale_m"));
        let mut bad = v;
        bad["layers"][0]["rules"]["slope_blend_deg"] = serde_json::json!(-2.0);
        assert!(err_of(&bad).contains("slope_blend_deg"));
    }

    fn minimal() -> Value {
        serde_json::from_slice(&std::fs::read(root().join("examples/worlds/minimal.world.json")).unwrap()).unwrap()
    }

    fn err_of(v: &Value) -> String {
        format!("{:#}", load_world_bytes(&serde_json::to_vec(v).unwrap()).unwrap_err())
    }

    #[test]
    fn dangling_references_fail() {
        let mut v = minimal();
        v["scatter"] = serde_json::json!([{ "id": "p", "source": {"asset": "a"}, "density_per_ha": 1, "on_layers": ["nope"] }]);
        assert!(err_of(&v).contains("unknown layer `nope`"));
        let mut v = minimal();
        v["roads"] = serde_json::json!([{ "id": "r", "points": [[0,0],[1,1]], "width_m": 3 }]);
        v["settlements"] = serde_json::json!([{ "id": "s", "along_road": "r", "count": 2, "spacing_m": 10, "assets": ["h"], "clear_scatter": ["ghost"] }]);
        assert!(err_of(&v).contains("unknown scatter `ghost`"));
        v["settlements"][0]["clear_scatter"] = serde_json::json!([]);
        v["settlements"][0]["along_road"] = serde_json::json!("missing");
        assert!(err_of(&v).contains("unknown road `missing`"));
    }

    #[test]
    fn scatter_rule_fields_and_building_styles_validate() {
        let ok = serde_json::json!({"id": "a", "tags": ["fence"], "anchor": "road_edge", "density_per_100m2": 2, "step_m": 2,
            "cluster": {"count": 2, "radius_m": 1}, "align": "road_tangent", "density_map": {"path": "m.png", "rect_m": [0, 0, 10, 10]}});
        let mut v = minimal();
        v["scatter"] = serde_json::json!([ok.clone()]);
        v["buildings"] = serde_json::json!([{"id": "h", "style": {"sag_m": 0.1, "moss": 0.5, "seed": 3}}]);
        v["water"] = serde_json::json!({"deep_color": [0.01, 0.03, 0.06], "reflection_strength": 0.9});
        let w = load_world_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert_eq!(w.scatter[0].align_or_default(), agf_wb_scatter::ScatterAlign::RoadTangent);
        assert!((w.scatter[0].density_per_m2() - 0.02).abs() < 1e-12);
        assert_eq!(w.buildings[0].style.seed, 3);
        for (patch, want) in [
            (serde_json::json!({"source": {"asset": "x"}}), "schema mismatch"),
            (serde_json::json!({"density_per_ha": 1}), "schema mismatch"),
            (serde_json::json!({"anchor": "terrain"}), "line anchor"),
            (serde_json::json!({"anchor": "rooftop"}), "schema mismatch"),
        ] {
            let mut r = ok.clone();
            r.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
            let mut v = minimal();
            v["scatter"] = serde_json::json!([r]);
            assert!(err_of(&v).contains(want), "{patch}: {}", err_of(&v));
        }
        let mut v = minimal();
        v["buildings"] = serde_json::json!([{"id": "h", "style": {"moss": 2}}]);
        assert!(err_of(&v).contains("schema mismatch"));
    }

    #[test]
    fn surface_weathering_and_decals_parse_and_validate() {
        let mut v = minimal();
        v["weathering"] = serde_json::json!({
            "grime": {"strength": 0.6, "height_m": 1.2, "color": [0.5, 0.45, 0.4], "receivers": ["models"]},
            "moss": {"strength": 0.4, "max_slope_deg": 40},
            "wetness": {"amount": 0.3, "puddle_coverage": 0.2, "puddle_receivers": ["terrain"]}
        });
        v["decals"] = serde_json::json!({
            "rules": [
                {"id": "damp", "anchor": "building_wall", "atlas": ["damp_band"], "size_m": [2.4, 0.9, 0.8], "step_m": 2.0,
                 "blend": "multiply", "tint": [0.8, 0.75, 0.7], "opacity": [0.6, 0.9], "receivers": ["models"]},
                {"id": "mud", "anchor": "road_edge", "atlas": ["mud"], "size_m": [2, 1, 0.6], "density_per_100m2": 4}
            ],
            "items": [{"atlas": "mud", "position": [1.0, null, 2.0], "size_m": [1, 1, 0.5], "normal": [0, 1, 0]}]
        });
        let w = load_world_bytes(serde_json::to_string(&v).unwrap().as_bytes()).unwrap();
        let g = w.weathering.as_ref().unwrap().grime.as_ref().unwrap();
        assert_eq!(g.strength, 0.6);
        assert_eq!(g.receivers.as_deref(), Some(&[crate::surface::Receiver::Models][..]));
        let d = w.decals.as_ref().unwrap();
        assert_eq!(d.rules.len(), 2);
        assert_eq!(d.rules[0].anchor, agf_wb_scatter::ScatterAnchor::BuildingWall);
        assert_eq!(d.rules[0].look.blend, Some(crate::surface::DecalBlendDesc::Multiply));
        assert_eq!(d.rules[0].look.opacity, Some([0.6, 0.9]));
        assert_eq!(d.items[0].position, [Some(1.0), None, Some(2.0)]);
        // Round trip keeps the data.
        let back: crate::surface::DecalsDesc = serde_json::from_value(serde_json::to_value(d).unwrap()).unwrap();
        assert_eq!(&back, d);

        let mut bad = v.clone();
        bad["decals"]["rules"][0]["density_per_100m2"] = serde_json::json!(2);
        assert!(err_of(&bad).contains("schema mismatch"), "density and step together");
        let mut bad = v.clone();
        bad["decals"]["rules"][0]["colour"] = serde_json::json!([1, 0, 0]);
        assert!(err_of(&bad).contains("schema mismatch"), "unknown decal field");
        let mut bad = v.clone();
        bad["weathering"]["grime"]["strength"] = serde_json::json!(2);
        assert!(err_of(&bad).contains("schema mismatch"));
        let mut bad = v.clone();
        bad["decals"]["rules"][1]["id"] = serde_json::json!("damp");
        assert!(err_of(&bad).contains("duplicate rule id"));
        let mut bad = v;
        bad["decals"]["rules"][1]["opacity"] = serde_json::json!([0.9, 0.2]);
        assert!(err_of(&bad).contains("ordered"));
    }

    #[test]
    fn semantic_errors_fail() {
        let mut v = minimal();
        v["terrain"]["resolution"] = serde_json::json!(100);
        assert!(err_of(&v).contains("2^n+1"));
        let mut v = minimal();
        v["layers"] = serde_json::json!([{"id":"a","role":"terrain:grass"},{"id":"a","role":"terrain:rock"}]);
        assert!(err_of(&v).contains("duplicate layer id"));
        let mut v = minimal();
        v["layers"] = serde_json::json!([{"id":"a","role":"terrain:grass","rules":{"height_m":[10,0]}}]);
        assert!(err_of(&v).contains("inverted"));
        let mut v = minimal();
        v["unknown"] = serde_json::json!(1);
        assert!(err_of(&v).contains("schema mismatch"));
    }

    #[test]
    fn sky_hdri_validates_and_rejects_unknown_fields() {
        let mut v = minimal();
        v["sky"] = serde_json::json!({
            "preset": "day",
            "hdri": {
                "path": "kloofendal_38d_partly_cloudy_puresky_8k.hdr",
                "exposure_ev": 0.25,
                "target_sky_luminance": 0.55,
                "align_sun": true,
                "ambient_tint": true,
                "ambient_tint_strength": 0.5,
                "replace_clouds": true
            }
        });
        let w = load_world_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        let h = w.sky.as_ref().unwrap().hdri.as_ref().unwrap();
        assert_eq!(h.path.as_deref(), Some("kloofendal_38d_partly_cloudy_puresky_8k.hdr"));
        assert_eq!(h.target_sky_luminance, Some(0.55));
        assert_eq!(h.ambient_tint_strength, Some(0.5));
        // Preset-only form (used by SHOWCASE default).
        let mut vp = minimal();
        vp["sky"] = serde_json::json!({
            "preset": "day",
            "hdri": { "preset": "kloofendal_48d_partly_cloudy_puresky" }
        });
        let wp = load_world_bytes(&serde_json::to_vec(&vp).unwrap()).unwrap();
        assert_eq!(
            wp.sky.as_ref().unwrap().hdri.as_ref().unwrap().preset.as_deref(),
            Some("kloofendal_48d_partly_cloudy_puresky")
        );
        // Empty hdri object without path or preset must fail (schema anyOf).
        let mut ve = minimal();
        ve["sky"] = serde_json::json!({ "preset": "day", "hdri": {} });
        let e_empty = err_of(&ve);
        assert!(e_empty.contains("schema mismatch") || e_empty.contains("preset"), "{e_empty}");
        // Out-of-range ambient_tint_strength must fail (schema maximum: 1).
        let mut vs = vp.clone();
        vs["sky"]["hdri"]["ambient_tint_strength"] = serde_json::json!(1.5);
        let e_str = err_of(&vs);
        assert!(e_str.contains("schema mismatch") || e_str.contains("ambient_tint_strength"), "{e_str}");
        // Unknown / unused preset name must fail semantic validation.
        let mut vu = minimal();
        vu["sky"] = serde_json::json!({ "preset": "day", "hdri": { "preset": "sunflowers_puresky" } });
        let e_unk = err_of(&vu);
        assert!(e_unk.contains("unknown sky.hdri.preset"), "{e_unk}");
        v["sky"]["hdri"]["bogus"] = serde_json::json!(1);
        assert!(err_of(&v).contains("schema mismatch"));
    }

    #[test]
    fn frame_dressing_corridor_and_tree_props_parse_and_position() {
        let mut v = minimal();
        v["cameras"] = serde_json::json!([{
            "name": "shot",
            "eye": [0, 10, 20],
            "target": [0, 10, 0],
            "focal_length_mm": 50,
            "corridor": { "width_m": 12.0, "also_to_m": [[5.0, -5.0]] },
            "frame_dressing": [
                { "id": "left-oak", "tree": "oak", "frame_x": 0.0, "distance_m": 10.0, "height_m": 12.0, "variant": 0 },
                { "id": "right-fir", "asset": "fir_tree_01", "frame_x": 1.0, "distance_m": 10.0 }
            ]
        }]);
        v["props"] = serde_json::json!([
            { "id": "oak-prop", "tree": "oak", "at_m": [1.0, 2.0], "height_m": 11.0 },
            { "id": "fir-prop", "asset": "fir_tree_01", "at_m": [3.0, 4.0], "variant": 0 }
        ]);
        let w = load_world_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        let cam = &w.cameras[0];
        let left = cam.frame_dressing[0].position([0.0, 20.0], [0.0, 0.0], cam.fov_y_rad());
        let right = cam.frame_dressing[1].position([0.0, 20.0], [0.0, 0.0], cam.fov_y_rad());
        assert!(left[0] < -2.0 && right[0] > 2.0, "left={left:?} right={right:?}");
        assert!((left[0] + right[0]).abs() < 1e-6 && (left[1] - right[1]).abs() < 1e-6);

        let mut bad = minimal();
        bad["props"] = serde_json::json!([{ "id": "both", "model": "m", "tree": "oak", "at_m": [0.0, 0.0] }]);
        assert!(load_world_bytes(&serde_json::to_vec(&bad).unwrap()).is_err());
        let invalid: WorldDesc = serde_json::from_value(bad).unwrap();
        assert!(validate_semantics(&invalid).unwrap_err().to_string().contains("exactly one"));
        let mut bad2 = minimal();
        bad2["cameras"] = serde_json::json!([{
            "name": "s", "eye": [0, 1, 0], "target": [0, 0, -1], "fov_deg": 40,
            "frame_dressing": [{ "id": "none", "frame_x": 0.1, "distance_m": 5.0 }]
        }]);
        assert!(load_world_bytes(&serde_json::to_vec(&bad2).unwrap()).is_err());
        let invalid: WorldDesc = serde_json::from_value(bad2).unwrap();
        assert!(validate_semantics(&invalid).unwrap_err().to_string().contains("exactly one"));
    }
}

/// Species resolve, LOD distances increase, and every tree reference names a known species.
fn validate_trees(w: &WorldDesc) -> Result<()> {
    let known = |id: &str| {
        w.trees.as_ref().is_some_and(|t| t.species.contains_key(id)) || crate::tree_growth::TreeParams::preset(id).is_some()
    };
    if let Some(t) = &w.trees {
        for (id, v) in &t.species {
            crate::tree_growth::TreeParams::from_value(v).with_context(|| format!("trees.species `{id}`"))?;
        }
        ensure!((1..=8).contains(&t.variants), "trees.variants must be 1..=8");
        let d = t.lod.distances_m;
        ensure!(
            d.iter().all(|v| v.is_finite() && *v > 0.) && d[0] < d[1] && d[1] < d[2] && d[2] < t.lod.cull_m,
            "trees.lod.distances_m must be positive, increasing and below cull_m"
        );
        let i = &t.lod.impostor;
        ensure!((2..=16).contains(&i.frames) && (16..=512).contains(&i.frame_px), "trees.lod.impostor frames 2..=16, frame_px 16..=512");
        ensure!(i.fade_m.is_finite() && i.fade_m >= 0. && i.fade_m < d[2] - d[1], "trees.lod.impostor.fade_m must be within the LOD2 band");
    }
    for p in &w.patches {
        for (slot, id) in &p.trees {
            ensure!(known(id), "patch `{}` tree slot `{slot}` names unknown species `{id}`", p.id);
        }
    }
    for s in &w.scatter {
        if let Some(ScatterSource::Generator { generator, params }) = &s.source
            && generator == "tree"
            && let Some(Value::String(id)) = params.get("species")
            && id != "conifer"
        {
            ensure!(known(id), "scatter `{}` names unknown tree species `{id}`", s.id);
        }
    }
    for p in &w.props {
        if let Some(id) = &p.tree {
            ensure!(known(id), "prop `{}` names unknown tree species `{id}`", p.id);
        }
    }
    for c in &w.cameras {
        for fd in &c.frame_dressing {
            if let Some(id) = &fd.tree {
                ensure!(known(id), "camera `{}` frame_dressing `{}` names unknown tree species `{id}`", c.name, fd.id);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod day_cycle_tests {
    use super::*;

    fn minimal_world_json(extra: &str) -> String {
        format!(
            r#"{{
                "schema": "agf-world/0.1",
                "id": "day-cycle-test",
                "terrain": {{ "size_m": 256, "resolution": 65, "seed": 1 }}{extra}
            }}"#
        )
    }

    #[test]
    fn day_cycle_desc_parses_validates_and_defaults_off() {
        let base = load_world_bytes(minimal_world_json("").as_bytes()).unwrap();
        assert!(base.day_cycle.is_none());

        let valid = load_world_bytes(
            minimal_world_json(
                r#", "sky": {"preset": "night", "hdri": null, "light_rig": null},
                   "day_cycle": {
                     "enabled": true,
                     "start_hour": 22.5,
                     "day_length_s": 360.0,
                     "moon_phase": 0.55,
                     "star_intensity": 1.25,
                     "moon_azimuth_offset_deg": -15.0
                   }"#,
            )
            .as_bytes(),
        )
        .unwrap();
        let dc = valid.day_cycle.expect("day_cycle parsed");
        assert!(dc.enabled);
        assert_eq!(dc.start_hour, 22.5);
        assert_eq!(dc.day_length_s, 360.0);
        assert_eq!(dc.moon_phase, 0.55);
        assert_eq!(dc.star_intensity, 1.25);
        assert_eq!(dc.moon_azimuth_offset_deg, -15.0);

        // Partial day_cycle fills sensible defaults.
        let partial = load_world_bytes(
            minimal_world_json(r#", "day_cycle": {"enabled": false}"#).as_bytes(),
        )
        .unwrap();
        assert_eq!(partial.day_cycle, Some(DayCycleDesc::default()));

        // Invalid ranges are rejected by schema/semantic validation.
        for bad in [
            r#", "day_cycle": {"start_hour": 25.0}"#,
            r#", "day_cycle": {"day_length_s": -10.0}"#,
            r#", "day_cycle": {"moon_phase": 1.5}"#,
            r#", "day_cycle": {"star_intensity": 5.0}"#,
            r#", "day_cycle": {"moon_azimuth_offset_deg": 200.0}"#,
        ] {
            assert!(
                load_world_bytes(minimal_world_json(bad).as_bytes()).is_err(),
                "expected invalid day_cycle to fail: {bad}"
            );
        }
    }
}
