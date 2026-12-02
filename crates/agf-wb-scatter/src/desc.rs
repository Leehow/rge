//! Pure serializable scatter and ground-layer descriptors (`agf-world/0.1`, WBC slice 4).
//!
//! Owned by `agf-wb-scatter` and re-exported at `agf_assets::world::*` so existing callers and
//! protected files stay unchanged (docs/research/wbc-stage-keys.md R5).
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerDesc {
    pub id: String,
    pub role: String,
    #[serde(default)]
    pub rules: LayerRules,
    /// Optional material appearance overrides for data-driven terrain layers (far-terrain shading).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<LayerMaterial>,
}

/// Optional material appearance parameters for a terrain layer (linear RGB albedos, roughness,
/// procedural multi-scale normal detail strength and macro feature scale).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerMaterial {
    /// Primary linear RGB albedo in `[0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo: Option<[f32; 3]>,
    /// Secondary linear RGB albedo in `[0, 1]` for macro variation / strata / stand tone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub albedo_secondary: Option<[f32; 3]>,
    /// Base PBR roughness in `[0.05, 1.0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    /// Multi-scale normal detail strength (`0` = flat geometric normal, default per role).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_strength: Option<f32>,
    /// Characteristic macro feature scale in metres (`> 0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_scale_m: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerRules {
    pub height_m: Option<[f64; 2]>,
    pub slope_deg: Option<[f64; 2]>,
    pub noise: Option<LayerNoise>,
    pub blend_m: Option<f64>,
    /// World-space slope-threshold noise amplitude in degrees (default 0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_noise_deg: Option<f64>,
    /// Primary world-space wavelength of slope breakup noise in metres (default 6.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_scale_m: Option<f64>,
    /// Height-blend transition window width for layered terrain splatting (default 0.18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_softness: Option<f64>,
    /// Soft slope transition width in degrees (falls back to `blend_m` / role default when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_blend_deg: Option<f64>,
    /// Optional sun/shaded-aspect snow-line shift strength in `[0, 2]` (default 0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_bias: Option<f64>,
    /// Optional baked heightfield concavity/gully & macro relief modulation strength in `[0, 2]` (default 0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concavity_bias: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerNoise {
    pub frequency_per_km: f64,
    pub threshold: f64,
    /// Boundary breakup amplitude in `[0, 1]` (defaults to role-specific value when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ScatterSource {
    Generator {
        generator: String,
        #[serde(default)]
        params: serde_json::Map<String, Value>,
    },
    Asset {
        asset: String,
    },
}

/// Where a scatter rule samples candidate positions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScatterAnchor {
    /// Uniform over the terrain (or `region_m`).
    #[default]
    Terrain,
    /// Along the outside of building walls (door opening excluded).
    BuildingWall,
    /// Flanking the door on the building's front side.
    BuildingDoor,
    /// Hung on the walls at `mount_height_m` above the ground (no ground footprint).
    UnderEave,
    /// Along both edges of every road.
    RoadEdge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScatterAlign {
    /// Local `+Z` points away from the wall / road (back against it).
    WallOut,
    RandomYaw,
    /// Local `+X` along the anchor line.
    RoadTangent,
}

/// Grey PNG (white = full density) mapped onto `rect_m` (`[min_x, min_z, max_x, max_z]`); image
/// column 0 is `min_x`, row 0 is `min_z`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DensityMapDesc {
    /// Relative to the world file.
    pub path: String,
    pub rect_m: [f64; 4],
}

/// Each sampled point spawns `count` members within `radius_m` (along the anchor line for line
/// anchors, in a disc on terrain); `jitter` 0 = evenly spaced, 1 = fully random.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterDesc {
    pub count: u32,
    pub radius_m: f64,
    #[serde(default = "d_half")]
    pub jitter: f64,
}
fn d_half() -> f64 {
    0.5
}
fn d_true() -> bool {
    true
}
fn is_false_bool(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterDesc {
    pub id: String,
    /// One generator/asset; or leave out and pick props from the library by `tags`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ScatterSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Attempted cluster centres per hectare (`density_per_100m2` is the same per 100 m²). Line
    /// anchors count `length x (1 m + band_m)` as their area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_per_ha: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_per_100m2: Option<f64>,
    #[serde(default)]
    pub anchor: ScatterAnchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_map: Option<DensityMapDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<ClusterDesc>,
    /// Default: `wall_out` for building anchors, `road_tangent` on roads, `random_yaw` on terrain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<ScatterAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw_jitter_deg: Option<f64>,
    /// Minimum centre distance between instances of this rule (`constraints.min_distance_m` is
    /// the older spelling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_spacing_m: Option<f64>,
    #[serde(default = "d_true")]
    pub ground_snap: bool,
    #[serde(default)]
    pub tilt_to_slope: bool,
    /// Allow overlapping the patch's authored obstacles (trees, rocks) — for ground dressing such
    /// as cliff rocks that may interpenetrate them. Buildings and other rules' props still block.
    #[serde(default)]
    pub overlap_obstacles: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Restrict sampling to `[min_x, min_z, max_x, max_z]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_m: Option<[f64; 4]>,
    /// Gap between the wall / road edge and the back of the prop (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_m: Option<f64>,
    /// Extra random distance out from the wall / road edge (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_m: Option<f64>,
    /// Line anchors: place at a regular step instead of randomly (fences).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_m: Option<f64>,
    /// `under_eave`: height of the prop origin above the ground at the wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_height_m: Option<f64>,
    /// Door opening width left free on the door side (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_gap_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<u32>,
    #[serde(default)]
    pub on_layers: Vec<String>,
    #[serde(default)]
    pub constraints: ScatterConstraints,
    pub scale: Option<[f64; 2]>,
    #[serde(default)]
    pub lod_distances_m: Vec<f64>,
    /// Opt-in flag routing this grass scatter rule to GPU compute scatter (default `false`).
    #[serde(default, skip_serializing_if = "is_false_bool")]
    pub gpu_scatter: bool,
}

impl ScatterDesc {
    /// Attempted cluster centres per square metre.
    pub fn density_per_m2(&self) -> f64 {
        self.density_per_100m2
            .map(|d| d / 100.0)
            .or(self.density_per_ha.map(|d| d / 10_000.0))
            .unwrap_or(0.0)
    }

    pub fn align_or_default(&self) -> ScatterAlign {
        self.align.unwrap_or(match self.anchor {
            ScatterAnchor::Terrain => ScatterAlign::RandomYaw,
            ScatterAnchor::RoadEdge => ScatterAlign::RoadTangent,
            _ => ScatterAlign::WallOut,
        })
    }

    pub fn min_spacing(&self) -> f64 {
        self.min_spacing_m
            .or(self.constraints.min_distance_m)
            .unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterConstraints {
    pub height_m: Option<[f64; 2]>,
    pub slope_deg: Option<[f64; 2]>,
    pub min_distance_m: Option<f64>,
    pub avoid_roads_m: Option<f64>,
    pub avoid_water_m: Option<f64>,
}
