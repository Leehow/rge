//! Pure ground, relief, crag and builtin patch evaluation shared by world-build stages
//! (WBC slice 2, docs/research/wbc-stage-keys.md §3).
//!
//! No file IO, no environment reads and no process-global state (enforced by `clippy.toml` +
//! `forbid(unsafe_code)`).
#![forbid(unsafe_code)]

pub mod crag;
pub mod noise;
pub mod patch;
pub mod relief;
pub mod rivervale;

pub use crag::{CragDesc, SaddleDesc, crag_lift};
pub use noise::{gradient_noise, smoothstep_f32, smoothstep_f64, splitmix};
pub use patch::{BuiltinPatchKind, GroundField, GroundPatch, PATCH_EXACT_CELLS, PATCH_SINK_M};
pub use relief::{PlateauDesc, RampDesc, RampMode, ReliefDesc, apply_relief};

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::Heightfield;

    fn sample_field() -> GroundField {
        let resolution = 17u32;
        let heights = (0..resolution * resolution)
            .map(|i| {
                let x = (i % resolution) as f64 * 0.25;
                let z = (i / resolution) as f64 * 0.25;
                (gradient_noise(42, x, z) * 6.0 + 4.0) as f32
            })
            .collect();
        let relief: ReliefDesc = serde_json::from_value(serde_json::json!({
            "id": "spur",
            "center_m": [20.0, -10.0],
            "radii_m": [16.0, 9.0],
            "lift_m": 12.0,
            "crag": {
                "ridge_deg": 25.0,
                "cliff_side": 1.0,
                "cliff_band_m": 4.0,
                "slope_band_m": 18.0,
                "plan_irregularity": 0.15,
                "crag_roughness_m": 1.5,
                "outcrop_m": 0.8,
                "seed": 7
            }
        }))
        .unwrap();
        GroundField {
            near: Heightfield { resolution, size_m: 256.0, heights },
            patch: Some(GroundPatch {
                kind: BuiltinPatchKind::RivervaleVillage,
                rect: BuiltinPatchKind::RivervaleVillage.mesh_rect(),
                blend: [2.0, 20.0],
                relief: vec![relief],
            }),
        }
    }

    fn evaluate(field: &GroundField) -> Vec<u32> {
        let mut bits = Vec::new();
        for &(x, z) in &[(-95.0, 12.5), (-15.5, 11.0), (20.0, -10.0), (34.5, -18.0), (90.0, -85.0)] {
            bits.push(field.height(x, z).to_bits());
            bits.push(rivervale::height_at(x, z).to_bits());
            bits.push(rivervale::road_weight(x, z).to_bits());
            bits.extend(rivervale::normal_at(x, z).map(f32::to_bits));
        }
        bits
    }

    /// D6: the same Input computed once on each of two threads gives byte-identical outputs.
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let field = sample_field();
        // Verify GroundField round-trips through serde (R2: pure data input).
        let json = serde_json::to_string(&field).unwrap();
        let roundtrip: GroundField = serde_json::from_str(&json).unwrap();
        assert_eq!(field, roundtrip);

        let (a, b) = std::thread::scope(|s| {
            let f1 = &field;
            let f2 = &roundtrip;
            let t1 = s.spawn(|| evaluate(f1));
            let t2 = s.spawn(|| evaluate(f2));
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert!(!a.is_empty());
        assert_eq!(a, b);
    }
}
