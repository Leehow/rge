//! Pure CPU terrain generation and shaping stage crate (WBC slice 2,
//! docs/research/wbc-stage-keys.md §3).
//!
//! No file IO, no environment reads and no process-global caches (enforced by `clippy.toml` +
//! `forbid(unsafe_code)`).
#![forbid(unsafe_code)]

pub mod desc;
pub mod stage;
pub mod terrain_gen;
pub mod water;

pub use agf_wb_ground::{CragDesc, SaddleDesc, crag_lift, gradient_noise};
pub use desc::{Erosion, FarRing, FarRingHeightmap, NoiseKind, NoiseLayer, TerrainDesc};
pub use terrain_gen::{
    FarRingDem, GENERATOR_VERSION, default_stitch_m, generate_far_ring, generate_far_ring_with_dem,
    generate_far_ring_with_threads, generate_heightfield, seam_error, stitch_near_to_ring,
    terrain_key,
};
pub use stage::{
    TerrainBaseInput, TerrainHeightfields, TerrainShapedInput, TerrainShapedOutput,
    blend_patch_into_near, run_terrain_base, run_terrain_shaped, shape_terrain,
    shape_terrain_heightfields, shape_terrain_heightfields_with_river,
    shape_terrain_heightfields_with_river_and_dem, shape_terrain_heightfields_with_river_and_ring,
    stamp_heightfield,
};
pub use water::{
    WaterGridMesh, WaterGridVertex, build_world_water_grid, build_world_water_grid_into,
    water_grid, water_grid_into,
};

#[cfg(test)]
mod tests {
    use super::*;
    use agf_wb_ground::{BuiltinPatchKind, GroundPatch, ReliefDesc};

    fn sample_terrain_desc() -> TerrainDesc {
        TerrainDesc {
            size_m: 256.0,
            resolution: 65,
            seed: 42,
            base_height_m: 12.0,
            noise: vec![
                NoiseLayer {
                    kind: NoiseKind::Fbm,
                    frequency_per_km: 5.0,
                    amplitude_m: 18.0,
                    octaves: 4,
                    lacunarity: 2.0,
                    gain: 0.5,
                    warp_km: 0.05,
                    power: 1.0,
                },
                NoiseLayer {
                    kind: NoiseKind::Ridged,
                    frequency_per_km: 9.0,
                    amplitude_m: 14.0,
                    octaves: 3,
                    lacunarity: 2.0,
                    gain: 0.5,
                    warp_km: 0.0,
                    power: 1.0,
                },
            ],
            erosion: Erosion { droplets: 2000, ..Erosion::default() },
            water_level_m: 8.0,
            river: None,
            far_ring: Some(FarRing {
                size_m: 1024.0,
                resolution: 65,
                blend_m: 120.0,
                stitch_m: None,
                mountains: vec![NoiseLayer {
                    kind: NoiseKind::Ridged,
                    frequency_per_km: 1.2,
                    amplitude_m: 180.0,
                    octaves: 4,
                    lacunarity: 2.0,
                    gain: 0.5,
                    warp_km: 0.0,
                    power: 1.2,
                }],
                mountain_rise_m: Some([128.0, 420.0]),
                massif_frequency_per_km: Some(0.5),
                massif_floor: Some(0.3),
                erosion: Some(Erosion { droplets: 500, ..Erosion::default() }),
                heightmap: None,
            }),
        }
    }

    fn output_bits(out: &TerrainShapedOutput) -> Vec<u32> {
        let mut bits = Vec::new();
        bits.push(out.near.resolution);
        bits.push(out.near.size_m.to_bits());
        bits.extend(out.near.heights.iter().map(|v| v.to_bits()));
        if let Some(r) = &out.ring {
            bits.push(r.resolution);
            bits.push(r.size_m.to_bits());
            bits.extend(r.heights.iter().map(|v| v.to_bits()));
        }
        bits.push(out.seam_m.map_or(0, f32::to_bits));
        bits.push(out.water.vertices.len() as u32);
        for v in &out.water.vertices {
            bits.extend(v.pos.map(f32::to_bits));
            bits.push(v.depth.to_bits());
            bits.push(v.shore_dist.to_bits());
            bits.extend(v.flow.map(f32::to_bits));
            bits.push(v.lily_mask.to_bits());
        }
        bits.extend_from_slice(&out.water.indices);
        bits
    }

    /// D6: the same Input computed once on each of two threads gives byte-identical outputs.
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let base_in = TerrainBaseInput { terrain: sample_terrain_desc() };
        let base_json = serde_json::to_string(&base_in).unwrap();
        let base_rt: TerrainBaseInput = serde_json::from_str(&base_json).unwrap();
        assert_eq!(base_in, base_rt);

        let (base_a, base_b) = std::thread::scope(|s| {
            let t1 = s.spawn(|| run_terrain_base(&base_in));
            let t2 = s.spawn(|| run_terrain_base(&base_rt));
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert_eq!(base_a.content_hash(), base_b.content_hash());
        assert_eq!(
            base_a.heights.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            base_b.heights.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );

        let relief: ReliefDesc = serde_json::from_value(serde_json::json!({
            "id": "hill",
            "center_m": [24.0, -18.0],
            "radii_m": [20.0, 12.0],
            "lift_m": 15.0
        }))
        .unwrap();
        let shaped_in = TerrainShapedInput {
            near_base: base_a,
            terrain: base_in.terrain.clone(),
            extra_relief: vec![relief.clone()],
            patch: Some(GroundPatch {
                kind: BuiltinPatchKind::RivervaleVillage,
                rect: BuiltinPatchKind::RivervaleVillage.mesh_rect(),
                blend: [2.0, 16.0],
                relief: vec![relief],
            }),
        };
        let shaped_json = serde_json::to_string(&shaped_in).unwrap();
        let shaped_rt: TerrainShapedInput = serde_json::from_str(&shaped_json).unwrap();
        assert_eq!(shaped_in, shaped_rt);

        let (out_a, out_b) = std::thread::scope(|s| {
            let t1 = s.spawn(|| run_terrain_shaped(&shaped_in));
            let t2 = s.spawn(|| run_terrain_shaped(&shaped_rt));
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert_eq!(output_bits(&out_a), output_bits(&out_b));
        assert!(out_a.ring.is_some());
        assert!(!out_a.water.indices.is_empty());
    }

    #[test]
    fn build_world_water_grid_into_matches_dto_and_reserves_exact_capacity() {
        let terrain = sample_terrain_desc();
        let near_base = generate_heightfield(&terrain);
        let patch = GroundPatch {
            kind: BuiltinPatchKind::RivervaleVillage,
            rect: BuiltinPatchKind::RivervaleVillage.mesh_rect(),
            blend: [2.0, 16.0],
            relief: Vec::new(),
        };
        let shaped_full = shape_terrain(near_base.clone(), &terrain, &[], Some(&patch));
        let shaped_hf = shape_terrain_heightfields(near_base, &terrain, &[], Some(&patch));

        assert_eq!(shaped_full.near, shaped_hf.near);
        assert_eq!(shaped_full.ring, shaped_hf.ring);
        assert_eq!(shaped_full.seam_m, shaped_hf.seam_m);
        assert_eq!(shaped_full.seam_warning, shaped_hf.seam_warning);

        let exclude = [patch.rect];
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        let (near_v, near_i) = build_world_water_grid_into(
            terrain.water_level_m as f32,
            &shaped_hf.near,
            shaped_hf.ring.as_ref(),
            &exclude,
            &mut verts,
            &mut indices,
            |pos, depth, shore_dist, flow, lily_mask| WaterGridVertex {
                pos,
                depth,
                shore_dist,
                flow,
                lily_mask,
            },
        );
        let near_only = build_world_water_grid(
            terrain.water_level_m as f32,
            &shaped_hf.near,
            None,
            &exclude,
        );
        assert_eq!((near_v, near_i), (near_only.vertices.len(), near_only.indices.len()));
        assert_eq!(verts.capacity(), verts.len());
        assert_eq!(verts.len(), shaped_full.water.vertices.len());
        assert_eq!(indices, shaped_full.water.indices);
        for (a, b) in verts.iter().zip(&shaped_full.water.vertices) {
            assert_eq!(a.pos.map(f32::to_bits), b.pos.map(f32::to_bits));
            assert_eq!(a.depth.to_bits(), b.depth.to_bits());
            assert_eq!(a.shore_dist.to_bits(), b.shore_dist.to_bits());
            assert_eq!(a.flow.map(f32::to_bits), b.flow.map(f32::to_bits));
            assert_eq!(a.lily_mask.to_bits(), b.lily_mask.to_bits());
        }
    }

    #[test]
    fn water_grid_into_skips_indices_on_dry_terrain() {
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        water_grid_into(
            0.0,
            [-32.0, -32.0],
            8.0,
            8,
            |_, _| 10.0,
            &[],
            &mut verts,
            &mut indices,
            |pos, depth, shore_dist, flow, lily_mask| WaterGridVertex {
                pos,
                depth,
                shore_dist,
                flow,
                lily_mask,
            },
        );
        assert_eq!(verts.len(), 81);
        assert!(indices.is_empty());
        assert_eq!(indices.capacity(), 0);
    }
}
