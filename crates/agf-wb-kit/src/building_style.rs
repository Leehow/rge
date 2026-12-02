//! Pure data-driven building irregularity options (`BuildingStyle`, WBC kit slice).
use serde::{Deserialize, Serialize};

/// Weathering / irregularity options. `Default` is the pristine current look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildingStyle {
    /// Mid-span droop of the ridge, roof slabs and eave rolls in metres (parabolic, ends fixed).
    pub sag_m: f32,
    /// Whole-building lean from the foundation, in degrees (direction picked from `seed`).
    pub lean_deg: f32,
    /// Random position / section / tilt jitter of the half-timber studs, braces and corbels (m).
    pub timber_jitter_m: f32,
    /// Multiplier on the number of vertical studs (below 1 removes some, above 1 adds some).
    pub timber_count_scale: f32,
    /// Extra upper-storey overhang in metres (Tudor house only; cottage ignores it).
    pub overhang_m: f32,
    /// Extra thatch thickness in metres (thatched cottage only). Switches the thatch slabs to
    /// stacked, rounded layers cut into strips.
    pub thatch_thickness_m: f32,
    /// Ragged eave line / bumpiness of the thatch in metres (thatched cottage only).
    pub thatch_edge_noise: f32,
    /// Moss coverage 0..=1: green-brown patch parts on the upward-facing roof slabs.
    pub moss: f32,
    /// Extra edge bevel added to every box part (m, clamped per part).
    pub bevel_m: f32,
    /// Per-building plaster brightness / warmth jitter 0..=0.25: one tint per building, drawn
    /// from `seed` (multiplies the plaster's base colour factor).
    pub plaster_tint_jitter: f32,
    /// Per-wall plaster variation 0..=0.25: every plaster part picks one of four tinted variants
    /// of the building's plaster (low-frequency patchwork across walls and storeys).
    pub plaster_wall_variation: f32,
    /// Seed of the deterministic variation.
    pub seed: u32,
}

impl Default for BuildingStyle {
    fn default() -> Self {
        Self {
            sag_m: 0.0,
            lean_deg: 0.0,
            timber_jitter_m: 0.0,
            timber_count_scale: 1.0,
            overhang_m: 0.0,
            thatch_thickness_m: 0.0,
            thatch_edge_noise: 0.0,
            moss: 0.0,
            bevel_m: 0.0,
            plaster_tint_jitter: 0.0,
            plaster_wall_variation: 0.0,
            seed: 0,
        }
    }
}

fn fin(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

impl BuildingStyle {
    /// Copy with every value clamped to its supported range (non-finite becomes default).
    pub fn sanitized(&self) -> Self {
        Self {
            sag_m: fin(self.sag_m, 0.0, 0.6, 0.0),
            lean_deg: fin(self.lean_deg, 0.0, 8.0, 0.0),
            timber_jitter_m: fin(self.timber_jitter_m, 0.0, 0.12, 0.0),
            timber_count_scale: fin(self.timber_count_scale, 0.25, 2.5, 1.0),
            overhang_m: fin(self.overhang_m, 0.0, 0.6, 0.0),
            thatch_thickness_m: fin(self.thatch_thickness_m, 0.0, 0.5, 0.0),
            thatch_edge_noise: fin(self.thatch_edge_noise, 0.0, 0.5, 0.0),
            moss: fin(self.moss, 0.0, 1.0, 0.0),
            bevel_m: fin(self.bevel_m, 0.0, 0.08, 0.0),
            plaster_tint_jitter: fin(self.plaster_tint_jitter, 0.0, 0.25, 0.0),
            plaster_wall_variation: fin(self.plaster_wall_variation, 0.0, 0.25, 0.0),
            seed: self.seed,
        }
    }

    /// True when the (sanitized) style changes nothing.
    pub fn is_identity(&self) -> bool {
        let s = self.sanitized();
        s.sag_m == 0.0
            && s.lean_deg == 0.0
            && s.timber_jitter_m == 0.0
            && s.timber_count_scale == 1.0
            && s.overhang_m == 0.0
            && s.thatch_thickness_m == 0.0
            && s.thatch_edge_noise == 0.0
            && s.moss == 0.0
            && s.bevel_m == 0.0
            && s.plaster_tint_jitter == 0.0
            && s.plaster_wall_variation == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_defaults_fill_missing_fields() {
        let s: BuildingStyle = serde_json::from_str(r#"{"sag_m":0.1}"#).unwrap();
        assert_eq!(s.sag_m, 0.1);
        assert_eq!(s.timber_count_scale, 1.0);
        let none: BuildingStyle = serde_json::from_str("{}").unwrap();
        assert!(none.is_identity());
    }
}
