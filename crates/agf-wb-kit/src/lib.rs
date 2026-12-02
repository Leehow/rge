//! Pure CPU modular kit building assembly stage crate (WBC kit slice,
//! docs/research/wbc-stage-keys.md §3).
//!
//! Depends only on `agf-geom` inside the workspace. No file IO, no environment reads and no
//! process-global caches (enforced by `clippy.toml` + `forbid(unsafe_code)`).
#![forbid(unsafe_code)]

pub mod building_style;
pub mod kit;
pub mod kit_build;
pub mod kit_frame;
pub mod kit_gallery;
pub mod kit_masonry;
pub mod kit_mesh;
pub mod kit_openings;
pub mod kit_roof;
pub mod kit_texel;
pub mod lod;
pub mod stage;

pub use building_style::BuildingStyle;
pub use stage::{
    KitBuildingInput, KitBuildingOutput, KitGlowOutput, KitSpillLight, run_kit_building,
    split_parts,
};

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::mesh::Mesh;
    use std::collections::BTreeSet;

    fn sample_kit() -> kit::Kit {
        let v = serde_json::json!({
            "schema": "rge-kit/0.1",
            "id": "unit_timber",
            "description": "In-memory timber kit for pure stage tests",
            "materials": {
                "timber": { "role": "mat:dark_timber", "color": [0.085, 0.058, 0.038], "roughness": 0.8, "variants": 2, "tint_jitter": 0.15, "end_grain_scale": 0.4 },
                "plaster": { "role": "mat:tudor_plaster", "color": [0.6, 0.54, 0.44], "roughness": 0.92, "variants": 2, "tint_jitter": 0.08 },
                "stone": { "role": "mat:fieldstone_wall", "color": [0.32, 0.3, 0.27], "roughness": 0.9, "variants": 2, "tint_jitter": 0.15 },
                "mortar": { "role": "mat:fieldstone_wall", "color": [0.2, 0.19, 0.17], "roughness": 0.95 },
                "slate": { "role": "mat:slate_roof", "color": [0.16, 0.16, 0.18], "roughness": 0.7, "variants": 2, "tint_jitter": 0.15 },
                "glass": { "color": [0.03, 0.035, 0.04], "roughness": 0.06 },
                "iron": { "color": [0.045, 0.042, 0.04], "roughness": 0.55, "metallic": 0.85 },
                "room_lit": { "color": [0.45, 0.3, 0.16], "roughness": 0.9, "emissive": [2.6, 1.45, 0.55] },
                "room_dark": { "color": [0.035, 0.028, 0.022], "roughness": 0.95 }
            },
            "pieces": {
                "post": { "type": "beam", "material": "timber", "section_m": [0.22, 0.22], "chamfer_m": 0.02, "uv_offset_m": 1.5, "uv_rotate_deg": 3.0, "end_grain_scale": 0.3 },
                "rail": { "type": "beam", "material": "timber", "section_m": [0.18, 0.22], "chamfer_m": 0.02, "uv_offset_m": 1.5, "uv_rotate_deg": 3.0, "end_grain_scale": 0.3 },
                "stud": { "type": "beam", "material": "timber", "section_m": [0.14, 0.22], "chamfer_m": 0.018, "uv_offset_m": 1.5, "uv_rotate_deg": 3.0, "end_grain_scale": 0.3 },
                "brace": { "type": "brace", "material": "timber", "section_m": [0.15, 0.22], "chamfer_m": 0.018, "uv_offset_m": 1.5, "uv_rotate_deg": 3.0, "end_grain_scale": 0.3 },
                "barge": { "type": "beam", "material": "timber", "section_m": [0.24, 0.06], "chamfer_m": 0.012, "uv_offset_m": 2.0, "uv_rotate_deg": 2.0, "end_grain_scale": 0.3 },
                "infill": { "type": "infill_panel", "material": "plaster", "thickness_m": 0.1, "recess_m": 0.05, "edge_noise_m": 0.02, "edge_band_m": 0.07, "bulge_m": 0.012 },
                "plinth": {
                    "type": "plinth_course", "material": "stone", "mortar_material": "mortar",
                    "course_height_m": [0.2, 0.3], "stone_length_m": [0.28, 0.65], "depth_m": 0.34,
                    "mortar_width_m": 0.03, "mortar_depth_m": 0.04, "roundness": 0.4,
                    "displacement_m": 0.02, "proud_jitter_m": 0.025, "rotate_jitter_deg": 3.0, "uv_offset_m": 1.0
                },
                "slate_tiles": {
                    "type": "roof_tiles", "material": "slate", "tile_size_m": [0.3, 0.46],
                    "thickness_m": 0.026, "overlap": 0.42, "jitter_m": 0.014, "jitter_deg": 2.5,
                    "ridge_radius_m": 0.11, "deck_material": "timber"
                },
                "door": {
                    "type": "opening", "kind": "door", "size_m": [1.0, 1.9],
                    "frame_material": "timber", "frame_section_m": [0.08, 0.1], "inset_m": 0.08,
                    "leaf": { "material": "timber", "planks": 4, "plank_gap_m": 0.008, "thickness_m": 0.05, "ledges": 2, "hardware_material": "iron" }
                },
                "window": {
                    "type": "opening", "kind": "window", "size_m": [0.76, 0.84], "sill_height_m": 0.95,
                    "frame_material": "timber", "frame_section_m": [0.06, 0.08], "inset_m": 0.1,
                    "mullions": 1, "transoms": 0, "came_spacing_m": 0.1, "glass_material": "glass",
                    "sill_material": "timber", "sill_m": [0.06, 0.07],
                    "interior": {
                        "lit_material": "room_lit", "dark_material": "room_dark",
                        "depth_m": 0.8, "lit_fraction": 1.0, "lit_below_sun_deg": 22.0,
                        "spill": { "color": [1.0, 0.62, 0.28], "intensity": 7.0, "range_m": 6.5, "per_building": 2 }
                    }
                }
            },
            "assembly": {
                "wall": "timber_frame", "post": "post", "rail": "rail", "stud": "stud",
                "brace": "brace", "infill": "infill", "plinth": "plinth", "roof": "slate_tiles",
                "barge": "barge", "door": "door", "window": "window"
            },
            "framing": {
                "post_spacing_m": 1.4, "rail_levels": [0.42], "studs_per_bay": 1,
                "brace_patterns": ["rising", "none", "falling", "knee"], "gable_stud_spacing_m": 0.8
            },
            "defaults": {
                "footprint_m": [5.2, 4.4], "floors": 2, "storey_height_m": 2.4,
                "plinth_height_m": 0.55, "foundation_depth_m": 1.0, "roof": "gable",
                "roof_pitch_deg": 48.0, "eave_overhang_m": 0.35, "verge_overhang_m": 0.35,
                "jetty": false, "window_spacing_m": 2.2, "chimney": false
            },
            "lod": { "switch_m": [45.0, 120.0] }
        });
        let k: kit::Kit = serde_json::from_value(v).expect("decode unit kit");
        kit::validate(&k).expect("validate unit kit");
        k
    }

    fn mesh_bits(bits: &mut Vec<u32>, m: &Mesh) {
        for corner in &m.bounds {
            bits.extend(corner.map(f32::to_bits));
        }
        bits.push(m.parts.len() as u32);
        for p in &m.parts {
            bits.push(p.vertices.len() as u32);
            for v in &p.vertices {
                bits.extend(v.position.map(f32::to_bits));
                bits.extend(v.normal.map(f32::to_bits));
                bits.extend(v.uv.map(f32::to_bits));
                bits.extend(v.tangent.map(f32::to_bits));
            }
            bits.push(p.indices.len() as u32);
            bits.extend_from_slice(&p.indices);
            bits.extend(p.material.base.map(f32::to_bits));
            bits.extend(p.material.emissive.map(f32::to_bits));
            bits.push(p.material.roughness.to_bits());
            bits.push(p.material.metallic.to_bits());
        }
    }

    fn output_bits(out: &KitBuildingOutput) -> Vec<u32> {
        let mut bits = Vec::new();
        bits.extend(out.switch_m.map(f32::to_bits));
        bits.extend(out.footprint.map(f32::to_bits));
        bits.push(out.lods.len() as u32);
        for (m, slots) in &out.lods {
            mesh_bits(&mut bits, m);
            bits.push(slots.len() as u32);
            for s in slots {
                bits.extend(s.material.bytes().map(u32::from));
                bits.push(s.variant);
                bits.extend(s.tint.map(f32::to_bits));
            }
        }
        if let Some(g) = &out.glow {
            bits.push(1);
            mesh_bits(&mut bits, &g.lit);
            mesh_bits(&mut bits, &g.dark);
            bits.push(g.lit_below_sun_deg.to_bits());
            bits.push(g.lights.len() as u32);
            for l in &g.lights {
                bits.extend(l.pos.map(f32::to_bits));
                bits.push(l.range.to_bits());
                bits.extend(l.color.map(f32::to_bits));
                bits.push(l.intensity.to_bits());
                bits.push(l.flicker_hz.to_bits());
                bits.push(l.flicker_amp.to_bits());
                bits.push(l.seed);
            }
        } else {
            bits.push(0);
        }
        bits.push(out.report.triangles as u32);
        for (k, v) in &out.report.pieces {
            bits.extend(k.bytes().map(u32::from));
            bits.push(*v as u32);
        }
        bits
    }

    /// D6: the same Input computed once on each of two threads gives byte-identical outputs.
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let k = sample_kit();
        let available: BTreeSet<String> = k.materials.keys().cloned().collect();
        let input = KitBuildingInput {
            kit: k,
            form: kit::BuildingForm {
                floors: Some(2),
                footprint_m: Some([5.4, 4.6]),
                ..Default::default()
            },
            style: BuildingStyle {
                sag_m: 0.08,
                lean_deg: 1.0,
                timber_jitter_m: 0.03,
                seed: 17,
                ..Default::default()
            },
            available: Some(available),
            skip_texel_lint: true,
            massing: false,
        };
        let json = serde_json::to_string(&input).unwrap();
        let roundtrip: KitBuildingInput = serde_json::from_str(&json).unwrap();
        assert_eq!(input, roundtrip);

        let (a, b) = std::thread::scope(|s| {
            let t1 = s.spawn(|| run_kit_building(&input).unwrap());
            let t2 = s.spawn(|| run_kit_building(&roundtrip).unwrap());
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert!(a.lods.len() >= 2);
        assert!(a.glow.is_some(), "expected lit window glow output");
        assert!(!a.glow.as_ref().unwrap().lights.is_empty(), "expected spill lights");
        assert_eq!(output_bits(&a), output_bits(&b));
    }
}
