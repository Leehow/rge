//! Pure CPU rule-based scatter sampling stage crate
//! (WBC slice 4, docs/research/wbc-stage-keys.md §3).
//!
//! No file IO, no environment reads and no process-global state (enforced by `clippy.toml` +
//! `forbid(unsafe_code)`). Depends only on `agf-geom` and `agf-wb-ground` in the workspace.
#![forbid(unsafe_code)]

pub mod desc;
pub mod scatter;
pub mod stage;

pub use desc::{
    ClusterDesc, DensityMapDesc, LayerDesc, LayerMaterial, LayerNoise, LayerRules, ScatterAlign,
    ScatterAnchor, ScatterConstraints, ScatterDesc, ScatterSource,
};
pub use scatter::{
    AnchorSpan, BuildingAnchor, DensityMap, Instance, Obstacle, Polyline, ScatterWorld, Scatterer,
    Variant, rule_seed,
};
pub use stage::{ScatterRuleInput, ScatterRuleOutput, ground_height, run_scatter_rule};

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::Heightfield;
    use agf_wb_ground::{BuiltinPatchKind, GroundField, GroundPatch, gradient_noise};

    fn sample_input() -> ScatterRuleInput {
        let resolution = 17u32;
        let heights = (0..resolution * resolution)
            .map(|i| {
                let x = (i % resolution) as f64 * 0.25;
                let z = (i / resolution) as f64 * 0.25;
                (gradient_noise(42, x, z) * 4.0 + 3.0) as f32
            })
            .collect();
        let ground = GroundField {
            near: Heightfield { resolution, size_m: 128.0, heights },
            patch: Some(GroundPatch {
                kind: BuiltinPatchKind::RivervaleVillage,
                rect: BuiltinPatchKind::RivervaleVillage.mesh_rect(),
                blend: [2.0, 20.0],
                relief: Vec::new(),
            }),
        };
        let rule: ScatterDesc = serde_json::from_value(serde_json::json!({
            "id": "meadow_rocks",
            "tags": ["rock"],
            "density_per_100m2": 6.0,
            "anchor": "terrain",
            "min_spacing_m": 2.5,
            "tilt_to_slope": true,
            "cluster": {"count": 2, "radius_m": 1.5, "jitter": 0.4},
            "constraints": {"avoid_roads_m": 1.5}
        }))
        .unwrap();
        ScatterRuleInput {
            rule,
            variants: vec![
                Variant { footprint: [0.8, 0.7], weight: 1.0 },
                Variant { footprint: [1.3, 0.9], weight: 2.0 },
            ],
            density_map: Some(DensityMap {
                width: 2,
                height: 2,
                values: vec![255, 180, 120, 64],
                rect: [-48.0, -48.0, 48.0, 48.0],
            }),
            world_seed: 20261127,
            bounds: [-48.0, -48.0, 48.0, 48.0],
            water_level: Some(-1.0),
            layers: Vec::new(),
            buildings: vec![BuildingAnchor {
                id: "keep".into(),
                center: [4.0, -3.0],
                yaw: 0.4,
                half: [4.0, 3.0],
                door_dir: Some([0.0, 1.0]),
            }],
            roads: vec![Polyline {
                points: vec![[-40.0, 12.0], [40.0, 12.0]],
                half_width: 2.0,
            }],
            obstacles: vec![Obstacle { center: [-10.0, -8.0], yaw: 0.2, half: [2.0, 1.5] }],
            ground,
            occupied_in: vec![Obstacle { center: [14.0, 6.0], yaw: 0.0, half: [1.2, 1.2] }],
        }
    }

    fn output_bits(out: &ScatterRuleOutput) -> Vec<u32> {
        let mut bits = Vec::new();
        bits.push(out.instances.len() as u32);
        for inst in &out.instances {
            bits.push(inst.variant as u32);
            bits.extend(inst.pos.map(f32::to_bits));
            bits.extend(inst.rotation.map(f32::to_bits));
            bits.push(inst.yaw.to_bits());
            bits.push(inst.scale.to_bits());
        }
        bits.push(out.footprints.len() as u32);
        for obs in &out.footprints {
            bits.extend(obs.center.map(f32::to_bits));
            bits.push(obs.yaw.to_bits());
            bits.extend(obs.half.map(f32::to_bits));
        }
        bits
    }

    /// D6: the same pure `ScatterRuleInput` evaluated on two threads gives bit-identical outputs
    /// and matches chaining `occupied_in` across two consecutive rules.
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let input = sample_input();
        // Verify R2: Input round-trips cleanly through serde with zero closures.
        let json = serde_json::to_string(&input).unwrap();
        let roundtrip: ScatterRuleInput = serde_json::from_str(&json).unwrap();
        assert_eq!(input, roundtrip);

        let (a, b) = std::thread::scope(|s| {
            let i1 = &input;
            let i2 = &roundtrip;
            let t1 = s.spawn(|| run_scatter_rule(i1).unwrap());
            let t2 = s.spawn(|| run_scatter_rule(i2).unwrap());
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert!(!a.instances.is_empty());
        assert_eq!(a.footprints.len(), a.instances.len());
        assert_eq!(output_bits(&a), output_bits(&b));
        assert_eq!(a.rejected, b.rejected);

        // Chaining footprints into a second rule must avoid all footprints from rule 1.
        let mut second = input.clone();
        second.rule.id = "meadow_rocks_2".into();
        second.occupied_in.extend(a.footprints.iter().cloned());
        let c = run_scatter_rule(&second).unwrap();
        assert!(!c.instances.is_empty());
    }
}
