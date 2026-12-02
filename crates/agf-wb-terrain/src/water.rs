//! Pure CPU world water grid mesh generation (moved from `agf-client::world_builder`, WBC slice 2).
use agf_geom::Heightfield;
use serde::{Deserialize, Serialize};

/// Plain serializable water surface vertex matching `agf_render::WaterVertex` field-for-field.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterGridVertex {
    pub pos: [f32; 3],
    pub depth: f32,
    pub shore_dist: f32,
    pub flow: [f32; 2],
    pub lily_mask: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WaterGridMesh {
    pub vertices: Vec<WaterGridVertex>,
    pub indices: Vec<u32>,
}

/// Water grid at `level` over `[x0, z0] + n * cell`, emitting caller-chosen vertices directly
/// into `verts` and triangle indices into `indices` without intermediate vertex buffers.
/// Keeps cells with any corner below the surface and skips cells inside `exclude` rects.
#[allow(clippy::too_many_arguments)]
pub fn water_grid_into<V>(
    level: f32,
    origin: [f32; 2],
    cell: f32,
    n: u32,
    ground: impl Fn(f32, f32) -> f32,
    exclude: &[[f32; 4]],
    verts: &mut Vec<V>,
    indices: &mut Vec<u32>,
    mut make_vertex: impl FnMut([f32; 3], f32, f32, [f32; 2], f32) -> V,
) {
    let side = n + 1;
    let side_usize = side as usize;
    let vert_count = side_usize.saturating_mul(side_usize);
    let base = verts.len() as u32;
    verts.reserve(vert_count);
    let mut wet = Vec::with_capacity(vert_count);
    let mut wet_verts = 0usize;
    for iz in 0..side {
        let z = origin[1] + iz as f32 * cell;
        for ix in 0..side {
            let x = origin[0] + ix as f32 * cell;
            let h = ground(x, z);
            let depth = (level - h).max(0.0);
            let is_wet = h < level + 0.3;
            wet.push(is_wet);
            wet_verts += usize::from(is_wet);
            verts.push(make_vertex(
                [x, level, z],
                depth,
                (depth * 4.0).min(40.0),
                [0.03, 0.05],
                0.0,
            ));
        }
    }
    if wet_verts == 0 || n == 0 {
        return;
    }
    let max_cells = (n as usize).saturating_mul(n as usize);
    indices.reserve(wet_verts.min(max_cells).saturating_mul(6));
    let has_exclude = !exclude.is_empty();
    for iz in 0..n {
        let row = (iz * side) as usize;
        let row0 = &wet[row..row + side_usize];
        let row1 = &wet[row + side_usize..row + 2 * side_usize];
        let cz = origin[1] + (iz as f32 + 0.5) * cell;
        let base_row = base + iz * side;
        for ix in 0..n {
            let i = ix as usize;
            if !(row0[i] || row0[i + 1] || row1[i] || row1[i + 1]) {
                continue;
            }
            if has_exclude {
                let cx = origin[0] + (ix as f32 + 0.5) * cell;
                if exclude.iter().any(|r| cx > r[0] && cx < r[2] && cz > r[1] && cz < r[3]) {
                    continue;
                }
            }
            let i00 = base_row + ix;
            let i10 = i00 + 1;
            let i01 = i00 + side;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }
}

/// Water grid at `level` over `[x0, z0] + n * cell`, keeping cells with any corner below the
/// surface and skipping cells inside `exclude` rects.
#[allow(clippy::too_many_arguments)]
pub fn water_grid(
    level: f32,
    origin: [f32; 2],
    cell: f32,
    n: u32,
    ground: impl Fn(f32, f32) -> f32,
    exclude: &[[f32; 4]],
    verts: &mut Vec<WaterGridVertex>,
    indices: &mut Vec<u32>,
) {
    water_grid_into(
        level,
        origin,
        cell,
        n,
        ground,
        exclude,
        verts,
        indices,
        |pos, depth, shore_dist, flow, lily_mask| WaterGridVertex {
            pos,
            depth,
            shore_dist,
            flow,
            lily_mask,
        },
    );
}

/// Build the near-field and far-ring water grids directly into caller-owned vertex and index
/// buffers, reserving the exact combined vertex count up front.
///
/// Returns `(near_verts_end, near_indices_end)`: the buffer lengths immediately after appending
/// the near-field water grid and before appending any far-ring water grid.
pub fn build_world_water_grid_into<V>(
    water_level: f32,
    near: &Heightfield,
    ring: Option<&Heightfield>,
    exclude_patch: &[[f32; 4]],
    verts: &mut Vec<V>,
    indices: &mut Vec<u32>,
    mut make_vertex: impl FnMut([f32; 3], f32, f32, [f32; 2], f32) -> V,
) -> (usize, usize) {
    let half = near.size_m * 0.5;
    let near_cell = (near.cell_m() * 4.0).max(4.0);
    let n_near = (near.size_m / near_cell).floor() as u32;
    let near_side = n_near as usize + 1;
    let near_verts = near_side.saturating_mul(near_side);
    let far_spec = ring.map(|r| {
        let cell = r.cell_m() * 2.0;
        let n = (r.size_m / cell).floor() as u32;
        let side = n as usize + 1;
        (r, cell, n, side.saturating_mul(side))
    });
    let total_verts = near_verts.saturating_add(far_spec.map_or(0, |(_, _, _, c)| c));
    verts.reserve_exact(total_verts);
    water_grid_into(
        water_level,
        [-half, -half],
        near_cell,
        n_near,
        |x, z| near.height_at(x, z),
        exclude_patch,
        verts,
        indices,
        &mut make_vertex,
    );
    let near_counts = (verts.len(), indices.len());
    if let Some((r, cell, n, _)) = far_spec {
        let rh = r.size_m * 0.5;
        water_grid_into(
            water_level,
            [-rh, -rh],
            cell,
            n,
            |x, z| r.height_at(x, z),
            &[[-half, -half, half, half]],
            verts,
            indices,
            &mut make_vertex,
        );
    }
    near_counts
}

/// Build the near-field and far-ring water grids for a shaped world.
pub fn build_world_water_grid(
    water_level: f32,
    near: &Heightfield,
    ring: Option<&Heightfield>,
    exclude_patch: &[[f32; 4]],
) -> WaterGridMesh {
    let mut out = WaterGridMesh::default();
    build_world_water_grid_into(
        water_level,
        near,
        ring,
        exclude_patch,
        &mut out.vertices,
        &mut out.indices,
        |pos, depth, shore_dist, flow, lily_mask| WaterGridVertex {
            pos,
            depth,
            shore_dist,
            flow,
            lily_mask,
        },
    );
    out
}
