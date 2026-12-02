//! Navmesh tile generation with `rerecast` (pure-Rust port of Recast, MIT OR Apache-2.0;
//! ADR-036). One tile is the standard Recast pipeline over the triangles that touch the tile
//! plus its border: rasterize, filter, compact, erode by the agent radius, watershed regions,
//! contours, convex polygons and the detail (height) mesh. Polygon vertices come back in global
//! voxel coordinates so neighbouring tiles agree bit-for-bit on their shared border.
use super::NavParams;
use glam::Vec3;
use rerecast::{AreaType, BuildContoursFlags, DetailNavmesh, HeightfieldBuilder, TriMesh};
use serde::{Deserialize, Serialize};

/// Voxel grid shared by every tile: world origin (min x, min y, min z) and cell sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: Vec3,
    pub cs: f32,
    pub ch: f32,
    pub ymax: f32,
}
impl Grid {
    /// World position of a global voxel coordinate (exact same float for the same integers).
    pub fn world(&self, v: [i32; 3]) -> Vec3 {
        Vec3::new(self.origin.x + v[0] as f32 * self.cs, self.origin.y + v[1] as f32 * self.ch, self.origin.z + v[2] as f32 * self.cs)
    }
}

/// One built tile. Vertices are global voxel coordinates; `detail` holds per polygon the
/// height-mesh vertices (world) and triangles (local indices, as Recast emits them).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TileMesh {
    pub tx: i32,
    pub tz: i32,
    pub verts: Vec<[i32; 3]>,
    pub polys: Vec<Vec<u32>>,
    pub areas: Vec<u8>,
    pub detail: Vec<(Vec<[f32; 3]>, Vec<[u8; 3]>)>,
}

/// Triangles feeding one tile, with a per-triangle "may be walked on" flag (water barriers and
/// other body-only blockers are never walkable).
#[derive(Default)]
pub struct TileInput {
    pub verts: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
    pub walk: Vec<bool>,
}
impl TileInput {
    pub fn push(&mut self, t: [Vec3; 3], walk: bool) {
        let b = self.verts.len() as u32;
        self.verts.extend_from_slice(&t);
        self.tris.push([b, b + 1, b + 2]);
        self.walk.push(walk);
    }
}

fn err<E: std::fmt::Debug>(what: &'static str) -> impl FnOnce(E) -> anyhow::Error {
    move |e| anyhow::anyhow!("rerecast {what}: {e:?}")
}

/// Build tile (tx, tz) from its input triangles.
pub fn build_tile(p: &NavParams, g: &Grid, tx: i32, tz: i32, input: &TileInput) -> anyhow::Result<TileMesh> {
    let mut out = TileMesh { tx, tz, ..Default::default() };
    if input.tris.is_empty() {
        return Ok(out);
    }
    let (cs, ch) = (g.cs, g.ch);
    let ts = p.tile_cells as i32;
    let walkable_radius = ((p.agent_radius_m + p.erosion_margin_m) / cs).ceil() as u16;
    let walkable_height = (p.agent_height_m / ch).ceil() as u16;
    let walkable_climb = (p.max_climb_m / ch).floor() as u16;
    let border = walkable_radius + 3;
    let b = border as i32;
    let (ix0, iz0) = (tx * ts, tz * ts);
    let min = glam33::Vec3::new(g.origin.x + (ix0 - b) as f32 * cs, g.origin.y, g.origin.z + (iz0 - b) as f32 * cs);
    let max = glam33::Vec3::new(g.origin.x + (ix0 + ts + b) as f32 * cs, g.ymax, g.origin.z + (iz0 + ts + b) as f32 * cs);
    let aabb = rerecast::Aabb3d { min, max };
    let slope_cos = p.max_slope_deg.to_radians().cos();
    let mut tm = TriMesh::default();
    tm.vertices = input.verts.iter().map(|v| glam33::Vec3A::new(v.x, v.y, v.z)).collect();
    tm.indices = input.tris.iter().map(|t| glam33::UVec3::new(t[0], t[1], t[2])).collect();
    tm.area_types = input
        .tris
        .iter()
        .zip(&input.walk)
        .map(|(t, w)| {
            let [a, b, c] = t.map(|k| input.verts[k as usize]);
            let n = (b - a).cross(c - a).normalize_or_zero();
            // Imported meshes mix windings: a floor is a floor whichever way it faces.
            if *w && n.y.abs() > slope_cos { AreaType::DEFAULT_WALKABLE } else { AreaType::NOT_WALKABLE }
        })
        .collect();
    let mut hf = HeightfieldBuilder { aabb, cell_size: cs, cell_height: ch }.build().map_err(err("heightfield"))?;
    hf.rasterize_triangles(&tm, walkable_climb).map_err(err("rasterize"))?;
    hf.filter_low_hanging_walkable_obstacles(walkable_climb);
    hf.filter_ledge_spans(walkable_height, walkable_climb);
    hf.filter_walkable_low_height_spans(walkable_height);
    let mut chf = hf.into_compact(walkable_height, walkable_climb).map_err(err("compact"))?;
    chf.erode_walkable_area(walkable_radius);
    chf.build_distance_field();
    let min_area = p.min_region_cells * p.min_region_cells;
    let merge_area = p.merge_region_cells.saturating_mul(p.merge_region_cells);
    chf.build_regions(border, min_area, merge_area).map_err(err("regions"))?;
    let max_edge = (p.max_edge_len_m / cs) as u16;
    let contours = chf.build_contours(p.max_edge_error_cells, max_edge, BuildContoursFlags::default());
    let poly = contours.into_polygon_mesh(p.max_verts_per_poly).map_err(err("polygons"))?;
    if poly.polygon_count() == 0 {
        return Ok(out);
    }
    let detail_dist = if p.detail_sample_cells < 0.9 { 0.0 } else { cs * p.detail_sample_cells };
    let detail = DetailNavmesh::new(&poly, &chf, detail_dist, ch * p.detail_max_error_cells).ok();
    // Global voxel offset of this mesh's vertex space.
    let ox = ((poly.aabb.min.x - g.origin.x) / cs).round() as i32;
    let oy = ((poly.aabb.min.y - g.origin.y) / ch).round() as i32;
    let oz = ((poly.aabb.min.z - g.origin.z) / cs).round() as i32;
    out.verts = poly.vertices.iter().map(|v| [ox + v.x as i32, oy + v.y as i32, oz + v.z as i32]).collect();
    for (k, idx) in poly.polygons().enumerate() {
        let idx: Vec<u32> = idx.map(u32::from).collect();
        if idx.len() < 3 {
            continue;
        }
        out.polys.push(idx);
        out.areas.push(poly.areas.get(k).map_or(255, |a| a.0));
        let d = detail.as_ref().and_then(|d| {
            let m = d.meshes.get(k)?;
            let vs = d.vertices[m.base_vertex_index as usize..][..m.vertex_count as usize].iter().map(|v| [v.x, v.y, v.z]).collect();
            let ts = d.triangles[m.base_triangle_index as usize..][..m.triangle_count as usize].to_vec();
            Some((vs, ts))
        });
        out.detail.push(d.unwrap_or_default());
    }
    Ok(out)
}

/// FNV-1a over little-endian words: a stable content hash for the tile cache (not
/// cryptographic; collisions only cost a wrong cached tile, and the inputs are local files).
#[derive(Clone, Copy)]
pub struct Fnv(pub u64);
impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}
impl Fnv {
    pub fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 ^= *x as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
}
