use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Relative density and height of meadow clumps on the dry shoulder of both banks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverBankVegetationDesc {
    pub width_m: f32,
    pub density_mul: f32,
    pub height_mul: f32,
}

fn d_river_bank_spacing() -> f32 {
    3.2
}
fn d_river_bank_height() -> [f32; 2] {
    [0.65, 1.55]
}
fn d_river_pebble_density() -> f32 {
    28.0
}
fn d_river_pebble_height() -> [f32; 2] {
    [0.14, 0.42]
}
fn d_river_stone_seed() -> u64 {
    106
}

/// Optional instanced bank boulder ring and shallow bed/shore cobble-pebble scatter driven by the
/// river spline itself. Omit to place no automatic stones.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverStonesDesc {
    #[serde(default = "d_river_bank_spacing")]
    pub bank_spacing_m: f32,
    #[serde(default = "d_river_bank_height")]
    pub bank_height_m: [f32; 2],
    #[serde(default = "d_river_pebble_density")]
    pub pebble_density_per_100m2: f32,
    #[serde(default = "d_river_pebble_height")]
    pub pebble_height_m: [f32; 2],
    #[serde(default = "d_river_stone_seed")]
    pub seed: u64,
}

/// A fixed-level river reach, from upstream to downstream in world XZ metres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverDesc {
    pub centerline_m: Vec<[f32; 2]>,
    pub level_m: f32,
    pub half_width_m: f32,
    pub depth_m: f32,
    pub bank_width_m: f32,
    pub flow_mps: f32,
    /// Opt in to directional surface streaks, stone wakes and narrow bank foam.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flow_cues: bool,
    /// Omit to preserve the normal dry-bank meadow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bank_vegetation: Option<RiverBankVegetationDesc>,
    /// Omit to place no automatic bank boulders or bed/shore cobbles and pebbles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stones: Option<RiverStonesDesc>,
    /// Rock contact / rapid zones, `[x, z, radius_m]`. The rock meshes themselves are props.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rapids: Vec<[f32; 3]>,
}

impl RiverDesc {
    pub fn validate(&self, terrain_size_m: f64) -> Result<()> {
        let half = terrain_size_m as f32 * 0.5;
        ensure!(
            (2..=64).contains(&self.centerline_m.len()),
            "terrain.river: expected 2..=64 centerline points"
        );
        ensure!(
            [
                self.half_width_m,
                self.depth_m,
                self.bank_width_m,
                self.flow_mps
            ]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.0)
                && self.level_m.is_finite()
                && self.half_width_m + self.bank_width_m < half,
            "terrain.river: invalid level, width, depth, bank or speed"
        );
        ensure!(
            self.centerline_m.iter().flatten().all(|v| v.abs() < half)
                && self
                    .centerline_m
                    .windows(2)
                    .all(|p| { (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1]) >= 0.1 }),
            "terrain.river: centerline points must be inside the near field and consecutive points at least 0.1 m apart"
        );
        ensure!(
            self.rapids.len() <= 64
                && self.rapids.iter().all(|p| {
                    p[0].abs() < half
                        && p[1].abs() < half
                        && p[2].is_finite()
                        && p[2] > 0.0
                        && p[2] <= half
                }),
            "terrain.river: invalid rapid position or radius"
        );
        if let Some(b) = self.bank_vegetation {
            ensure!(
                b.width_m.is_finite()
                    && b.width_m > 0.0
                    && b.width_m <= self.bank_width_m
                    && (0.0..=1.0).contains(&b.density_mul)
                    && (0.0..=1.0).contains(&b.height_mul),
                "terrain.river.bank_vegetation: width must be in (0, bank_width_m] and multipliers in [0, 1]"
            );
        }
        if let Some(s) = self.stones {
            ensure!(
                s.bank_spacing_m.is_finite()
                    && s.bank_spacing_m > 0.2
                    && s.pebble_density_per_100m2.is_finite()
                    && (0.0..=400.0).contains(&s.pebble_density_per_100m2)
                    && s.bank_height_m.iter().all(|v| v.is_finite() && *v > 0.0)
                    && s.bank_height_m[0] <= s.bank_height_m[1]
                    && s.pebble_height_m.iter().all(|v| v.is_finite() && *v > 0.0)
                    && s.pebble_height_m[0] <= s.pebble_height_m[1],
                "terrain.river.stones: invalid spacing, density or height bounds"
            );
        }
        Ok(())
    }
}
