//! Terrain description types (moved from `agf-assets::world`, WBC slice 2).
pub use agf_wb_river::{RiverBankVegetationDesc, RiverDesc, RiverStonesDesc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainDesc {
    pub size_m: f64,
    pub resolution: u32,
    pub seed: u64,
    #[serde(default)]
    pub base_height_m: f64,
    #[serde(default)]
    pub noise: Vec<NoiseLayer>,
    #[serde(default)]
    pub erosion: Erosion,
    #[serde(default)]
    pub water_level_m: f64,
    /// Absent leaves terrain and legacy water unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river: Option<RiverDesc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far_ring: Option<FarRing>,
}

/// Coarse terrain around the near field (horizon geometry). Generated from the same noise as the
/// near field, blended into the near field's edge heights over `blend_m`, plus `mountains` (noise
/// mapped to `[0, amplitude]`) that grow from zero at `mountain_rise_m[0]` to full amplitude at
/// `mountain_rise_m[1]` (radial distance from the world centre).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarRing {
    pub size_m: f64,
    pub resolution: u32,
    /// Band (m) outside the near field over which the ring moves from the near field's edge
    /// heights to its own function.
    #[serde(default = "d_ring_blend")]
    pub blend_m: f64,
    /// Band (m) inside the near field that is stitched to the ring's interpolation so the two
    /// fields meet without a step. `None` = two ring cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stitch_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mountains: Vec<NoiseLayer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mountain_rise_m: Option<[f64; 2]>,
    /// Low-frequency massif envelope (cycles/km) grouping peaks into ranges separated by broad
    /// valleys (`None` = uniform across the ring). Ported from ag/d6-atmosphere (PR #12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub massif_frequency_per_km: Option<f64>,
    /// Minimum envelope factor in `[0, 1]` when the massif envelope is on (default 0.25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub massif_floor: Option<f64>,
    /// Droplet hydraulic erosion of the far ring outside the near field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erosion: Option<Erosion>,
    /// Optional external 16-bit/8-bit greyscale PNG DEM or eroded heightfield (relative to the
    /// world file, typically in git-ignored `.assets/`). Absent keeps procedural noise only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heightmap: Option<FarRingHeightmap>,
}

/// External DEM / eroded heightfield image for `terrain.far_ring`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarRingHeightmap {
    /// Relative path from the world file to a 16-bit or 8-bit greyscale PNG.
    pub path: String,
    /// Elevation range `[min_m, max_m]` mapped from normalised `[0, 1]` pixel values.
    pub height_range_m: [f64; 2],
    /// Radial rise band `[start_m, end_m]` over which DEM relief rises from 0 to full amplitude
    /// outside the near field (defaults to `far_ring.mountain_rise_m` or `[near_half, size/4]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radial_rise_m: Option<[f64; 2]>,
    /// When true, adds the near-field procedural `noise_height` underneath the DEM relief.
    #[serde(default)]
    pub blend_base_noise: bool,
}

fn d_ring_blend() -> f64 {
    1500.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoiseKind {
    Fbm,
    Ridged,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoiseLayer {
    pub kind: NoiseKind,
    pub frequency_per_km: f64,
    pub amplitude_m: f64,
    #[serde(default = "d_octaves")]
    pub octaves: u32,
    #[serde(default = "d_lacunarity")]
    pub lacunarity: f64,
    #[serde(default = "d_gain")]
    pub gain: f64,
    /// Domain-warp displacement in km (`0` = off, bit-identical; omitted from the cache key).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub warp_km: f64,
    /// Contrast exponent on far-ring mountain layers (`1` = linear, bit-identical).
    #[serde(default = "d_one", skip_serializing_if = "is_one")]
    pub power: f64,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}
fn d_one() -> f64 {
    1.0
}
fn d_octaves() -> u32 {
    5
}
fn d_lacunarity() -> f64 {
    2.0
}
fn d_gain() -> f64 {
    0.5
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Erosion {
    #[serde(default)]
    pub droplets: u32,
    #[serde(default = "d_inertia")]
    pub inertia: f64,
    #[serde(default = "d_capacity")]
    pub capacity: f64,
    #[serde(default = "d_deposition")]
    pub deposition: f64,
    #[serde(default = "d_erosion")]
    pub erosion: f64,
    #[serde(default = "d_evaporation")]
    pub evaporation: f64,
    #[serde(default = "d_radius")]
    pub radius: u32,
    #[serde(default = "d_lifetime")]
    pub lifetime: u32,
}

fn d_inertia() -> f64 {
    0.05
}
fn d_capacity() -> f64 {
    4.0
}
fn d_deposition() -> f64 {
    0.3
}
fn d_erosion() -> f64 {
    0.3
}
fn d_evaporation() -> f64 {
    0.01
}
fn d_radius() -> u32 {
    3
}
fn d_lifetime() -> u32 {
    30
}

impl Default for Erosion {
    fn default() -> Self {
        Self {
            droplets: 0,
            inertia: d_inertia(),
            capacity: d_capacity(),
            deposition: d_deposition(),
            erosion: d_erosion(),
            evaporation: d_evaporation(),
            radius: d_radius(),
            lifetime: d_lifetime(),
        }
    }
}
