//! Pure `terrain-base` and `terrain-shaped` stage computations
//! (moved from `agf-client::world_builder`, WBC slice 2).
use crate::{
    desc::TerrainDesc,
    terrain_gen::{
        FarRingDem, default_stitch_m, generate_far_ring_with_dem, generate_heightfield, seam_error,
        stitch_near_to_ring,
    },
    water::{WaterGridMesh, build_world_water_grid},
};
use agf_geom::Heightfield;
use agf_wb_ground::{GroundPatch, PATCH_EXACT_CELLS, PATCH_SINK_M, ReliefDesc, smoothstep_f32};
use agf_wb_river::RiverChannel;
use serde::{Deserialize, Serialize};

/// Add `relief` to a generated heightfield (bounded per stamp).
pub fn stamp_heightfield(hf: &mut Heightfield, relief: &[ReliefDesc]) {
    let res = hf.resolution as usize;
    let (half, cell) = (hf.size_m * 0.5, hf.cell_m());
    // Lifts and crags first, then plateaus, ramps last (they grade the ground the others made).
    for r in (0..3u8).flat_map(|ph| relief.iter().filter(move |r| r.phase() == ph)) {
        let b = r.bounds();
        let to_i = |v: f64| (((v as f32 + half) / cell).round().max(0.0) as usize).min(res - 1);
        let (x0, x1) = (to_i(b[0]), to_i(b[2]));
        let (z0, z1) = (to_i(b[1]), to_i(b[3]));
        for z in z0..=z1 {
            for x in x0..=x1 {
                let i = z * res + x;
                let (wx, wz) = ((-half + x as f32 * cell) as f64, (-half + z as f32 * cell) as f64);
                hf.heights[i] += r.lift_at(wx, wz, hf.heights[i] as f64) as f32;
            }
        }
    }
}

/// Blend an authored patch's exact heights into the near heightfield, sinking inside its mesh rect
/// beyond `PATCH_EXACT_CELLS` so the hidden heightfield never shadows the authored mesh.
pub fn blend_patch_into_near(near: &mut Heightfield, patch: &GroundPatch) {
    let res = near.resolution as usize;
    let (half, cell) = (near.size_m * 0.5, near.cell_m());
    let exact = cell * PATCH_EXACT_CELLS;
    for z in 0..res {
        for x in 0..res {
            let (wx, wz) = (-half + x as f32 * cell, -half + z as f32 * cell);
            let w = 1.0 - smoothstep_f32(patch.blend[0], patch.blend[1], patch.outside_distance(wx, wz));
            if w <= 0.0 {
                continue;
            }
            let ph = patch.height(wx, wz);
            let sink = if patch.inside_distance(wx, wz) > exact { PATCH_SINK_M } else { 0.0 };
            let i = z * res + x;
            near.heights[i] += (ph - sink - near.heights[i]) * w;
        }
    }
}

/// Pure serializable input for the `terrain-base` block (near-field noise + droplet erosion).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainBaseInput {
    pub terrain: TerrainDesc,
}

/// Compute the unshaped near-field heightfield from `TerrainBaseInput`.
pub fn run_terrain_base(input: &TerrainBaseInput) -> Heightfield {
    generate_heightfield(&input.terrain)
}

/// Pure serializable input for the `terrain-shaped` block (relief stamps, patch blend, far ring,
/// seam stitch, optional river grading/wetness, and near+far water grids).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainShapedInput {
    pub near_base: Heightfield,
    pub terrain: TerrainDesc,
    pub extra_relief: Vec<ReliefDesc>,
    pub patch: Option<GroundPatch>,
}

/// Shaped near-field and optional far-ring heightfields before water grid generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainHeightfields {
    pub near: Heightfield,
    pub ring: Option<Heightfield>,
    pub seam_m: Option<f32>,
    pub seam_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river_wetness: Option<Vec<u8>>,
}

/// Output of the `terrain-shaped` stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainShapedOutput {
    pub near: Heightfield,
    pub ring: Option<Heightfield>,
    pub seam_m: Option<f32>,
    pub seam_warning: Option<String>,
    pub water: WaterGridMesh,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub river_wetness: Option<Vec<u8>>,
}

/// Shape `near` in place (consuming it without an extra clone): stamp relief, blend patch,
/// generate + stitch the far ring, and grade the river if present, without building an
/// intermediate `WaterGridMesh`.
pub fn shape_terrain_heightfields(
    near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
) -> TerrainHeightfields {
    let river = terrain.river.as_ref().map(RiverChannel::new);
    shape_terrain_heightfields_with_river(near, terrain, extra_relief, patch, river.as_ref())
}

/// Variant of [`shape_terrain_heightfields`] for callers that reuse a channel for both shaping
/// and surface assembly.
pub fn shape_terrain_heightfields_with_river(
    near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
    river: Option<&RiverChannel>,
) -> TerrainHeightfields {
    shape_terrain_heightfields_with_river_and_dem(near, terrain, extra_relief, patch, river, None)
}

/// Variant of [`shape_terrain_heightfields_with_river`] accepting an optional pre-decoded
/// external far-ring DEM raster so IO stays in `agf-assets` / `agf-client`.
pub fn shape_terrain_heightfields_with_river_and_dem(
    near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
    river: Option<&RiverChannel>,
    dem: Option<&FarRingDem>,
) -> TerrainHeightfields {
    shape_terrain_heightfields_with_river_and_ring(
        near,
        terrain,
        extra_relief,
        patch,
        river,
        &|desc, near_hf| generate_far_ring_with_dem(desc, near_hf, dem),
    )
}

/// Variant of [`shape_terrain_heightfields_with_river`] accepting an explicit far-ring generator
/// (for serial-vs-parallel row scheduling parity tests and external DEM injection).
pub fn shape_terrain_heightfields_with_river_and_ring(
    mut near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
    river: Option<&RiverChannel>,
    make_ring: &dyn Fn(&TerrainDesc, &Heightfield) -> Option<Heightfield>,
) -> TerrainHeightfields {
    stamp_heightfield(&mut near, extra_relief);
    if let Some(p) = patch {
        blend_patch_into_near(&mut near, p);
    }
    let ring = make_ring(terrain, &near);
    let mut seam_m = None;
    let mut seam_warning = None;
    if let (Some(r), Some(rd)) = (&ring, &terrain.far_ring) {
        stitch_near_to_ring(&mut near, r, default_stitch_m(rd) as f32);
        let err = seam_error(&near, r, near.cell_m() * 0.5);
        seam_m = Some(err);
        let ratio = rd.size_m / terrain.size_m;
        let cells = (rd.resolution - 1) as f64 / ratio;
        if (cells - cells.round()).abs() > 1e-6 {
            seam_warning = Some(format!(
                "far ring texels do not land on the near field's edge (ring/near size ratio {ratio:.3} does not divide {} cells); seam error {err:.3} m",
                rd.resolution - 1
            ));
        }
    }
    let river_wetness = river.map(|r| r.grade_field(&mut near));
    TerrainHeightfields { near, ring, seam_m, seam_warning, river_wetness }
}

/// Shape `near` in place (consuming it without an extra clone): stamp relief, blend patch,
/// generate + stitch far ring, grade the river if present, and build near/far water grids.
pub fn shape_terrain(
    near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
) -> TerrainShapedOutput {
    let river = terrain.river.as_ref().map(RiverChannel::new);
    shape_terrain_with_river(near, terrain, extra_relief, patch, river.as_ref())
}

/// Variant for callers that reuse a channel for both shaping and surface assembly.
pub fn shape_terrain_with_river(
    near: Heightfield,
    terrain: &TerrainDesc,
    extra_relief: &[ReliefDesc],
    patch: Option<&GroundPatch>,
    river: Option<&RiverChannel>,
) -> TerrainShapedOutput {
    let shaped = shape_terrain_heightfields_with_river(near, terrain, extra_relief, patch, river);
    let exclude_patch: Vec<[f32; 4]> = patch.iter().map(|p| p.rect).collect();
    let water = build_world_water_grid(
        terrain.water_level_m as f32,
        &shaped.near,
        shaped.ring.as_ref(),
        &exclude_patch,
    );
    TerrainShapedOutput {
        near: shaped.near,
        ring: shaped.ring,
        seam_m: shaped.seam_m,
        seam_warning: shaped.seam_warning,
        water,
        river_wetness: shaped.river_wetness,
    }
}

/// Pure data entry point for the `terrain-shaped` block.
pub fn run_terrain_shaped(input: &TerrainShapedInput) -> TerrainShapedOutput {
    shape_terrain(input.near_base.clone(), &input.terrain, &input.extra_relief, input.patch.as_ref())
}
