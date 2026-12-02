//! Navigation for tactical click-to-move (interaction contract §4, §10.4, §10.8; ADR-036).
//!
//! - **Generator:** `rerecast` 1.0 (pure-Rust Recast port, MIT OR Apache-2.0), no C++ toolchain.
//! - **Pathfinder:** `landmass` 0.9 (MIT OR Apache-2.0): A* over polygons plus a funnel
//!   (string-pulled corners), islands, off-mesh "animation links" for stairs, doors and gates.
//!
//! The navmesh is baked from the same geometry the character collides with
//! ([`CollisionWorld::nav_sources`]), in square tiles of `tile_cells` voxels. Each tile is cached
//! on disk by a content hash of its input triangles and the bake parameters, so editing one
//! building rebuilds only the tiles it touches. Tiles become landmass islands; their shared
//! border edges are made identical (T-junction vertices inserted, heights unified) so landmass
//! stitches them.
pub mod build;
pub mod hints;
pub mod hover;
pub mod lint;
mod seam;

use crate::play::collision::{CollisionWorld, NavSource};
use build::{Fnv, Grid, TileInput, TileMesh};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Bake parameters (data: `nav` block of the tactical file). Defaults match the demo hero's
/// controller (radius 0.32 m, height 1.8 m, step 0.4 m, slope 45°).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct NavParams {
    pub agent_radius_m: f32,
    /// Extra erosion beyond the radius: contour simplification may cut a corner by up to
    /// `max_edge_error_cells`, and a funnel-pulled path grazes those corners.
    pub erosion_margin_m: f32,
    pub agent_height_m: f32,
    pub max_climb_m: f32,
    pub max_slope_deg: f32,
    pub cell_size_m: f32,
    pub cell_height_m: f32,
    pub tile_cells: u16,
    pub min_region_cells: u16,
    pub merge_region_cells: u16,
    pub max_edge_error_cells: f32,
    pub max_edge_len_m: f32,
    pub detail_sample_cells: f32,
    pub detail_max_error_cells: f32,
    pub max_verts_per_poly: u16,
    /// Bake region `[x0, z0, x1, z1]` (world m).
    pub region: [f32; 4],
    /// How far from the navmesh (horizontally) a query point may be snapped (m).
    pub snap_m: f32,
    /// Bake threads (0 = available parallelism).
    pub threads: usize,
}
impl Default for NavParams {
    fn default() -> Self {
        Self {
            agent_radius_m: 0.32,
            erosion_margin_m: 0.12,
            agent_height_m: 1.8,
            max_climb_m: 0.4,
            max_slope_deg: 45.0,
            // Dyadic sizes: world coordinates and the convexity cross products landmass checks
            // in f32 stay exact (5/32 m and 3/64 m).
            cell_size_m: 0.156_25,
            cell_height_m: 0.046_875,
            tile_cells: 128,
            min_region_cells: 6,
            merge_region_cells: 20,
            max_edge_error_cells: 1.3,
            max_edge_len_m: 8.0,
            detail_sample_cells: 6.0,
            detail_max_error_cells: 1.0,
            max_verts_per_poly: 6,
            region: [-80.0, -80.0, 80.0, 80.0],
            snap_m: 1.5,
            threads: 0,
        }
    }
}
impl NavParams {
    fn hash_into(&self, h: &mut Fnv) {
        h.bytes(b"agf-nav-tile/1");
        for v in [self.agent_radius_m, self.erosion_margin_m, self.agent_height_m, self.max_climb_m, self.max_slope_deg, self.cell_size_m, self.cell_height_m, self.max_edge_error_cells, self.max_edge_len_m, self.detail_sample_cells, self.detail_max_error_cells] {
            h.f32(v);
        }
        for v in [self.tile_cells, self.min_region_cells, self.merge_region_cells, self.max_verts_per_poly] {
            h.u64(v as u64);
        }
    }
}

/// Engine Y-up coordinates for landmass (whose standard frame is Z-up): landmass
/// `(X, Y, Z) = (x, -z, y)`, a proper rotation, so winding seen from above is preserved.
pub struct YUp;
impl landmass::CoordinateSystem for YUp {
    type Coordinate = landmass::Vec3;
    type SampleDistance = landmass::PointSampleDistance3d;
    const FLIP_POLYGONS: bool = false;
    fn to_landmass(v: &Self::Coordinate) -> landmass::Vec3 {
        landmass::Vec3::new(v.x, -v.z, v.y)
    }
    fn from_landmass(v: &landmass::Vec3) -> Self::Coordinate {
        landmass::Vec3::new(v.x, v.z, -v.y)
    }
}
fn lm(v: Vec3) -> landmass::Vec3 {
    landmass::Vec3::new(v.x, v.y, v.z)
}
fn gl(v: landmass::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// An off-mesh link (stair, door, gate, jump) the pathfinder may take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavLink {
    pub id: String,
    /// `stair`, `door`, `gate`, `join`, `jump`.
    pub kind: String,
    pub a: Vec3,
    pub b: Vec3,
    pub width_m: f32,
    /// Can be closed at runtime (doors, gates).
    pub toggle: bool,
    pub open: bool,
}

/// Bake statistics for reports.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct NavStats {
    pub tiles: usize,
    pub tiles_nonempty: usize,
    pub tiles_from_cache: usize,
    pub tiles_built: usize,
    pub polygons: usize,
    pub input_triangles: usize,
    pub seam_vertices_inserted: usize,
    pub seam_heights_unified: usize,
    pub height_mesh_fallbacks: usize,
    /// Tiles whose polygons failed landmass's convexity check and were fan-triangulated.
    pub tiles_triangulated: Vec<String>,
    /// Tiles that could not be validated at all (left out; reported).
    pub tiles_rejected: Vec<String>,
    pub links: usize,
    pub links_rejected: Vec<String>,
    pub bake_ms: f64,
    /// Content hash over all tiles (identifies the navmesh in reports).
    pub hash: String,
}

/// A path: corners from start to end, with the off-mesh link (if any) entered on each segment.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct NavPath {
    pub points: Vec<Vec3>,
    /// Per segment (`points[i] -> points[i+1]`): the link id taken, if it is a link.
    pub links: Vec<Option<String>>,
    /// The end is the requested point (false: the nearest reachable point instead).
    pub reached: bool,
    pub length_m: f32,
}
impl NavPath {
    pub fn from_points(points: Vec<Vec3>, reached: bool) -> Self {
        let links = vec![None; points.len().saturating_sub(1)];
        let length_m = points.windows(2).map(|w| w[0].distance(w[1])).sum();
        Self { points, links, reached, length_m }
    }
    pub fn end(&self) -> Option<Vec3> {
        self.points.last().copied()
    }
    /// Point at arc length `s` (clamped).
    pub fn at(&self, s: f32) -> Vec3 {
        let mut left = s.max(0.0);
        for w in self.points.windows(2) {
            let l = w[0].distance(w[1]);
            if left <= l {
                return w[0].lerp(w[1], if l > 1e-6 { left / l } else { 0.0 });
            }
            left -= l;
        }
        self.points.last().copied().unwrap_or_default()
    }
    /// Arc length of the point on the path closest to `p` (horizontal distance).
    pub fn project(&self, p: Vec3) -> (f32, f32) {
        let mut best = (0.0, f32::INFINITY);
        let mut s0 = 0.0;
        for w in self.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let ab = glam::Vec2::new(b.x - a.x, b.z - a.z);
            let ap = glam::Vec2::new(p.x - a.x, p.z - a.z);
            let l2 = ab.length_squared();
            let t = if l2 > 1e-9 { (ap.dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (ap - ab * t).length();
            let l = a.distance(b);
            if d < best.1 {
                best = (s0 + t * l, d);
            }
            s0 += l;
        }
        best
    }
    /// Cut the path at arc length `s` (movement budget): the reachable part.
    pub fn truncated(&self, s: f32) -> NavPath {
        if s >= self.length_m {
            return self.clone();
        }
        let mut pts = vec![];
        let mut links = vec![];
        let mut left = s.max(0.0);
        for (i, w) in self.points.windows(2).enumerate() {
            pts.push(w[0]);
            let l = w[0].distance(w[1]);
            if left <= l {
                pts.push(w[0].lerp(w[1], if l > 1e-6 { left / l } else { 0.0 }));
                links.push(self.links.get(i).cloned().flatten());
                break;
            }
            links.push(self.links.get(i).cloned().flatten());
            left -= l;
        }
        NavPath { length_m: s, points: pts, links, reached: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathError {
    /// The start is not on (or near) the navmesh.
    StartOffMesh,
    /// Neither the target nor any point near it is reachable.
    Unreachable,
}

/// The baked navmesh with its pathfinder. `Sync`: hover queries run on a worker thread.
pub struct NavMesh {
    pub params: NavParams,
    pub grid: Grid,
    arch: landmass::Archipelago<YUp>,
    pub tiles: Vec<TileMesh>,
    pub links: Vec<NavLink>,
    link_ids: Vec<(landmass::AnimationLinkId, usize)>,
    pub stats: NavStats,
}

fn tile_hash(p: &NavParams, g: &Grid, tx: i32, tz: i32, input: &TileInput) -> u64 {
    let mut h = Fnv::default();
    p.hash_into(&mut h);
    h.u64(tx as u64);
    h.u64(tz as u64);
    for v in [g.origin.x, g.origin.y, g.origin.z, g.ymax] {
        h.f32(v);
    }
    for (t, w) in input.tris.iter().zip(&input.walk) {
        for k in t {
            let v = input.verts[*k as usize];
            h.f32(v.x);
            h.f32(v.y);
            h.f32(v.z);
        }
        h.bytes(&[*w as u8]);
    }
    h.0
}

fn box_tris(lo: Vec3, hi: Vec3, mut f: impl FnMut([Vec3; 3])) {
    let c = |i: u32| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
    // Outward-facing quads (CCW seen from outside).
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    for q in quads {
        f([c(q[0]), c(q[1]), c(q[2])]);
        f([c(q[0]), c(q[2]), c(q[3])]);
    }
}

fn cylinder_tris(base: Vec3, r: f32, h: f32, mut f: impl FnMut([Vec3; 3])) {
    let n = 12;
    let p = |k: usize, y: f32| {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        base + Vec3::new(a.cos() * r, y, a.sin() * r)
    };
    for k in 0..n {
        let (a0, a1, b0, b1) = (p(k, 0.0), p(k + 1, 0.0), p(k, h), p(k + 1, h));
        f([a0, b1, a1]);
        f([a0, b0, b1]);
        f([base + Vec3::Y * h, b1, b0]);
    }
}

/// Bucket the collision geometry into tile inputs.
fn gather(sources: &[NavSource], g: &Grid, p: &NavParams, ntx: i32, ntz: i32) -> (Vec<TileInput>, usize) {
    let ts = p.tile_cells as f32 * g.cs;
    let border = (((p.agent_radius_m + p.erosion_margin_m) / g.cs).ceil() + 3.0) * g.cs + g.cs;
    let mut tiles: Vec<TileInput> = (0..ntx * ntz).map(|_| TileInput::default()).collect();
    let mut total = 0usize;
    let range = |lo: f32, hi: f32, o: f32, n: i32| {
        let a = (((lo - border - o) / ts).floor() as i32).max(0);
        let b = (((hi + border - o) / ts).floor() as i32).min(n - 1);
        a..=b
    };
    let mut put = |t: [Vec3; 3], walk: bool, tiles: &mut Vec<TileInput>| {
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        if hi.y < g.origin.y || lo.y > g.ymax {
            return;
        }
        total += 1;
        for tz in range(lo.z, hi.z, g.origin.z, ntz) {
            for tx in range(lo.x, hi.x, g.origin.x, ntx) {
                tiles[(tz * ntx + tx) as usize].push(t, walk);
            }
        }
    };
    let [rx0, rz0, rx1, rz1] = p.region;
    for s in sources {
        match s {
            NavSource::Terrain { x0, z0, spacing, nx, nz, heights } => {
                let at = |i: usize, j: usize| Vec3::new(x0 + j as f32 * spacing, heights[i * nx + j], z0 + i as f32 * spacing);
                for i in 0..nz.saturating_sub(1) {
                    let z = z0 + i as f32 * spacing;
                    if z + spacing < rz0 - border || z > rz1 + border {
                        continue;
                    }
                    for j in 0..nx.saturating_sub(1) {
                        let x = x0 + j as f32 * spacing;
                        if x + spacing < rx0 - border || x > rx1 + border {
                            continue;
                        }
                        let (a, b, c, d) = (at(i, j), at(i, j + 1), at(i + 1, j), at(i + 1, j + 1));
                        put([a, c, b], true, &mut tiles);
                        put([b, c, d], true, &mut tiles);
                    }
                }
            }
            NavSource::Mesh { verts, tris, .. } => {
                for t in tris {
                    let tri = t.map(|k| verts[k as usize]);
                    let lo = tri[0].min(tri[1]).min(tri[2]);
                    let hi = tri[0].max(tri[1]).max(tri[2]);
                    if hi.x < rx0 - border || lo.x > rx1 + border || hi.z < rz0 - border || lo.z > rz1 + border {
                        continue;
                    }
                    put(tri, true, &mut tiles);
                }
            }
            NavSource::Box { lo, hi } => box_tris(*lo, *hi, |t| put(t, true, &mut tiles)),
            NavSource::Trunk { base, radius, height } => cylinder_tris(*base, *radius, *height, |t| put(t, false, &mut tiles)),
            // Deep water: blocks, and its top is never a floor.
            NavSource::Water { lo, hi } => box_tris(*lo, *hi, |t| put(t, false, &mut tiles)),
        }
    }
    (tiles, total)
}

impl NavMesh {
    /// Bake (or load from `cache_dir`) the navmesh over `params.region` from the collision
    /// world's geometry, then add `links` (stairs, doors, gates from `rge-arch-nav/0.1`).
    pub fn bake(collision: &CollisionWorld, params: &NavParams, links: Vec<NavLink>, cache_dir: Option<&Path>) -> anyhow::Result<Self> {
        let t0 = std::time::Instant::now();
        let p = params.clone();
        anyhow::ensure!(p.cell_size_m > 0.01 && p.cell_height_m > 0.005 && p.tile_cells >= 16, "nav: cell sizes / tile size too small");
        let sources = collision.nav_sources();
        let [x0, z0, x1, z1] = p.region;
        // Vertical extent from the geometry inside the region.
        let (mut ylo, mut yhi) = (f32::INFINITY, f32::NEG_INFINITY);
        for s in sources {
            if let Some((lo, hi)) = s.bounds() {
                if hi.x < x0 || lo.x > x1 || hi.z < z0 || lo.z > z1 {
                    continue;
                }
                ylo = ylo.min(lo.y);
                yhi = yhi.max(hi.y);
            }
        }
        anyhow::ensure!(ylo.is_finite(), "nav: no geometry in region {:?}", p.region);
        let grid = Grid { origin: Vec3::new(x0.floor(), (ylo - 1.0).floor(), z0.floor()), cs: p.cell_size_m, ch: p.cell_height_m, ymax: yhi + p.agent_height_m + 1.0 };
        let ts = p.tile_cells as f32 * grid.cs;
        let ntx = ((x1 - x0) / ts).ceil().max(1.0) as i32;
        let ntz = ((z1 - z0) / ts).ceil().max(1.0) as i32;
        let (inputs, input_triangles) = gather(sources, &grid, &p, ntx, ntz);
        // Per tile: cache hit or build (parallel over a few threads).
        let jobs: Vec<(i32, i32, u64)> = (0..ntz).flat_map(|tz| (0..ntx).map(move |tx| (tx, tz))).map(|(tx, tz)| (tx, tz, tile_hash(&p, &grid, tx, tz, &inputs[(tz * ntx + tx) as usize]))).collect();
        let cache_file = |h: u64| cache_dir.map(|d| d.join(format!("{h:016x}.navtile.json")));
        let threads = if p.threads > 0 { p.threads } else { std::thread::available_parallelism().map_or(4, |n| n.get()) }.clamp(1, 16);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<std::sync::Mutex<Option<(TileMesh, bool)>>> = jobs.iter().map(|_| std::sync::Mutex::new(None)).collect();
        let first_err: std::sync::Mutex<Option<anyhow::Error>> = std::sync::Mutex::new(None);
        std::thread::scope(|sc| {
            for _ in 0..threads {
                sc.spawn(|| {
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(tx, tz, h)) = jobs.get(k) else { break };
                        let input = &inputs[(tz * ntx + tx) as usize];
                        let cached = cache_file(h).and_then(|f| std::fs::read(&f).ok()).and_then(|b| serde_json::from_slice::<TileMesh>(&b).ok()).filter(|t| t.tx == tx && t.tz == tz);
                        let r = match cached {
                            Some(t) => Ok((t, true)),
                            None => build::build_tile(&p, &grid, tx, tz, input).map(|t| (t, false)),
                        };
                        match r {
                            Ok((t, hit)) => {
                                if !hit && let Some(f) = cache_file(h) {
                                    let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
                                    let tmp = f.with_extension(format!("tmp{}", k));
                                    if serde_json::to_vec(&t).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_some() {
                                        let _ = std::fs::rename(&tmp, &f);
                                    }
                                }
                                *results[k].lock().unwrap() = Some((t, hit));
                            }
                            Err(e) => {
                                first_err.lock().unwrap().get_or_insert(e.context(format!("tile ({tx}, {tz})")));
                            }
                        }
                    }
                });
            }
        });
        if let Some(e) = first_err.into_inner().unwrap() {
            return Err(e);
        }
        let mut tiles = Vec::with_capacity(jobs.len());
        let mut stats = NavStats { tiles: jobs.len(), input_triangles, ..Default::default() };
        let mut all = Fnv::default();
        for (r, (_, _, h)) in results.into_iter().zip(&jobs) {
            let (t, hit) = r.into_inner().unwrap().expect("every tile job ran");
            if hit {
                stats.tiles_from_cache += 1;
            } else {
                stats.tiles_built += 1;
            }
            all.u64(*h);
            tiles.push(t);
        }
        stats.hash = format!("{:016x}", all.0);
        let mut nav = Self::assemble(p, grid, tiles, links, stats)?;
        nav.stats.bake_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(nav)
    }

    /// Seam the tiles, validate them as landmass islands and add the links.
    pub fn assemble(p: NavParams, grid: Grid, mut tiles: Vec<TileMesh>, links: Vec<NavLink>, mut stats: NavStats) -> anyhow::Result<Self> {
        let climb = (p.max_climb_m / grid.ch).floor() as i32;
        let (ins, uni) = seam::stitch(&mut tiles, p.tile_cells as i32, climb);
        stats.seam_vertices_inserted = ins;
        stats.seam_heights_unified = uni;
        let mut opts = <landmass::ArchipelagoOptions<YUp> as landmass::FromAgentRadius>::from_agent_radius(p.agent_radius_m);
        opts.point_sample_distance = landmass::PointSampleDistance3d {
            horizontal_distance: p.snap_m,
            distance_above: 1.0,
            distance_below: 1.6,
            vertical_preference_ratio: 2.0,
            animation_link_max_vertical_distance: 0.6,
        };
        let mut arch = landmass::Archipelago::<YUp>::new(opts);
        for t in &tiles {
            if t.polys.is_empty() {
                continue;
            }
            stats.tiles_nonempty += 1;
            stats.polygons += t.polys.len();
            let mesh = tile_mesh(&grid, t, true);
            let valid = match mesh.validate() {
                Ok(v) => v,
                Err(_) => {
                    stats.height_mesh_fallbacks += 1;
                    match tile_mesh(&grid, t, false).validate() {
                        Ok(v) => v,
                        Err(e) => {
                            // Last resort: fan-triangulate the polygons (same boundary edges).
                            let tri = triangulated(t);
                            match tile_mesh(&grid, &tri, false).validate() {
                                Ok(v) => {
                                    stats.tiles_triangulated.push(format!("({}, {}): {e:?}", t.tx, t.tz));
                                    v
                                }
                                Err(e2) => {
                                    stats.tiles_rejected.push(format!("({}, {}): {e:?} / {e2:?}", t.tx, t.tz));
                                    continue;
                                }
                            }
                        }
                    }
                }
            };
            arch.add_island(landmass::Island::new(landmass::Transform { translation: landmass::Vec3::ZERO, rotation: 0.0 }, Arc::new(valid)));
        }
        arch.update(0.0);
        let mut nav = Self { params: p, grid, arch, tiles, links: Vec::new(), link_ids: Vec::new(), stats };
        // Snap every link end first: adding a link marks the navigation data dirty until the
        // next update, and sampling needs clean data.
        let snapped: Vec<(NavLink, Option<(Vec3, Vec3)>)> = links.into_iter().map(|l| {
            let w = l.width_m.max(1.0);
            let ends = nav.sample(l.a, w).zip(nav.sample(l.b, w));
            (l, ends)
        }).collect();
        for (l, ends) in snapped {
            nav.add_link(l, ends);
        }
        nav.arch.update(0.0);
        nav.stats.links = nav.link_ids.len();
        Ok(nav)
    }

    fn add_link(&mut self, l: NavLink, ends: Option<(Vec3, Vec3)>) {
        let d = Vec3::new(l.b.x - l.a.x, 0.0, l.b.z - l.a.z);
        let side = if d.length() > 1e-3 { Vec3::new(-d.z, 0.0, d.x).normalize() } else { Vec3::X };
        let half = side * (l.width_m * 0.5).max(0.2);
        // The ends must sit on the navmesh (snapped within the link's width).
        let Some((a, b)) = ends else {
            self.stats.links_rejected.push(format!("{} ({}): an end is off the navmesh", l.id, l.kind));
            return;
        };
        let idx = self.links.len();
        let link = landmass::AnimationLink::<YUp> { start_edge: (lm(a - half), lm(a + half)), end_edge: (lm(b - half), lm(b + half)), kind: 1000 + idx, cost: a.distance(b).max(0.1), bidirectional: true };
        let id = self.arch.add_animation_link(link);
        self.link_ids.push((id, idx));
        self.links.push(l);
    }

    /// Open or close a toggle link (door, gate) by id.
    pub fn set_link_open(&mut self, id: &str, open: bool) -> bool {
        match self.links.iter_mut().find(|l| l.id == id && l.toggle) {
            Some(l) => {
                l.open = open;
                true
            }
            None => false,
        }
    }

    fn permitted(&self) -> landmass::PermittedAnimationLinks {
        let open: HashSet<usize> = self.links.iter().enumerate().filter(|(_, l)| l.open || !l.toggle).map(|(i, _)| 1000 + i).collect();
        landmass::PermittedAnimationLinks::Kinds(Arc::new(open))
    }

    /// Nearest navmesh point to `p` within `horizontal` metres (and about a storey vertically).
    pub fn sample(&self, p: Vec3, horizontal: f32) -> Option<Vec3> {
        let d = landmass::PointSampleDistance3d { horizontal_distance: horizontal.max(0.01), distance_above: 1.0, distance_below: 1.6, vertical_preference_ratio: 2.0, animation_link_max_vertical_distance: 0.6 };
        self.arch.sample_point(lm(p), &d).ok().map(|s| gl(s.point()))
    }

    /// Path from `from` to `to`. An unreachable or off-mesh target falls back to the nearest
    /// reachable point around it (rings out to `fallback_m`); `reached` tells which.
    pub fn find_path(&self, from: Vec3, to: Vec3, fallback_m: f32) -> Result<NavPath, PathError> {
        let sd = |h: f32| landmass::PointSampleDistance3d { horizontal_distance: h, distance_above: 1.0, distance_below: 1.6, vertical_preference_ratio: 2.0, animation_link_max_vertical_distance: 0.6 };
        let start = self.arch.sample_point(lm(from), &sd(self.params.snap_m)).map_err(|_| PathError::StartOffMesh)?;
        let costs = HashMap::new();
        let try_to = |p: Vec3, h: f32| -> Option<NavPath> {
            let end = self.arch.sample_point(lm(p), &sd(h)).ok()?;
            let steps = self.arch.find_path(&start, &end, &costs, self.permitted()).ok()?;
            Some(self.to_path(steps))
        };
        if let Some(mut p) = try_to(to, 0.35) {
            p.reached = true;
            return Ok(p);
        }
        // Nearest reachable point: rings of growing radius around the target.
        let mut r = 0.5;
        while r <= fallback_m.max(0.5) {
            let n = ((r * std::f32::consts::TAU / 0.75).ceil() as usize).clamp(8, 48);
            let mut best: Option<(f32, NavPath)> = None;
            for k in 0..n {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                let q = to + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
                if let Some(p) = try_to(q, 0.35) {
                    let e = p.end().unwrap_or(q);
                    let d = Vec3::new(e.x - to.x, 0.0, e.z - to.z).length();
                    if best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((d, p));
                    }
                }
            }
            if let Some((_, mut p)) = best {
                p.reached = false;
                return Ok(p);
            }
            r += 0.75;
        }
        Err(PathError::Unreachable)
    }

    fn to_path(&self, steps: Vec<landmass::PathStep<YUp>>) -> NavPath {
        let mut points: Vec<Vec3> = Vec::new();
        let mut links: Vec<Option<String>> = Vec::new();
        for s in steps {
            match s {
                landmass::PathStep::Waypoint(p) => {
                    let p = gl(p);
                    if points.last().is_none_or(|q| q.distance(p) > 1e-4) {
                        if !points.is_empty() {
                            links.push(None);
                        }
                        points.push(p);
                    }
                }
                landmass::PathStep::AnimationLink { start_point, end_point, link_id } => {
                    let (a, b) = (gl(start_point), gl(end_point));
                    if points.last().is_none_or(|q| q.distance(a) > 1e-4) {
                        if !points.is_empty() {
                            links.push(None);
                        }
                        points.push(a);
                    }
                    let id = self.link_ids.iter().find(|(l, _)| *l == link_id).map(|(_, i)| self.links[*i].id.clone());
                    links.push(id);
                    points.push(b);
                }
            }
        }
        let length_m = points.windows(2).map(|w| w[0].distance(w[1])).sum();
        NavPath { points, links, reached: true, length_m }
    }

    /// Walkable triangles (world space) for debug drawing and lints.
    pub fn triangles(&self) -> Vec<[Vec3; 3]> {
        let mut out = Vec::new();
        for t in &self.tiles {
            for p in &t.polys {
                let v: Vec<Vec3> = p.iter().map(|k| self.grid.world(t.verts[*k as usize])).collect();
                for i in 1..v.len() - 1 {
                    out.push([v[0], v[i], v[i + 1]]);
                }
            }
        }
        out
    }

    /// Polygon count per tile (for reports).
    pub fn tile_polys(&self) -> BTreeMap<(i32, i32), usize> {
        self.tiles.iter().map(|t| ((t.tx, t.tz), t.polys.len())).collect()
    }
}

/// Fan triangulation of a tile's polygons from each polygon's most convex corner, skipping
/// zero-area triangles (integer coordinates, exact).
fn triangulated(t: &TileMesh) -> TileMesh {
    let mut out = TileMesh { tx: t.tx, tz: t.tz, verts: t.verts.clone(), ..Default::default() };
    let cross = |a: [i32; 3], b: [i32; 3], c: [i32; 3]| (b[0] - a[0]) as i64 * (c[2] - a[2]) as i64 - (b[2] - a[2]) as i64 * (c[0] - a[0]) as i64;
    for p in &t.polys {
        let n = p.len();
        for i in 1..n - 1 {
            let (a, b, c) = (p[0], p[i], p[i + 1]);
            if cross(t.verts[a as usize], t.verts[b as usize], t.verts[c as usize]) != 0 {
                out.polys.push(vec![a, b, c]);
                out.areas.push(255);
                out.detail.push(Default::default());
            }
        }
    }
    out
}

/// One tile as a landmass mesh (optionally with Recast's detail mesh as its height mesh).
fn tile_mesh(g: &Grid, t: &TileMesh, with_height: bool) -> landmass::NavigationMesh<YUp> {
    let vertices: Vec<landmass::Vec3> = t.verts.iter().map(|v| lm(g.world(*v))).collect();
    // Landmass wants CCW in its (x, -z) plane.
    let area = |poly: &[u32]| {
        let mut s = 0.0f64;
        for i in 0..poly.len() {
            let a = vertices[poly[i] as usize];
            let b = vertices[poly[(i + 1) % poly.len()] as usize];
            s += (a.x as f64) * (-(b.z as f64)) - (b.x as f64) * (-(a.z as f64));
        }
        s
    };
    let polygons: Vec<Vec<usize>> = t
        .polys
        .iter()
        .map(|p| {
            let mut v: Vec<usize> = p.iter().map(|k| *k as usize).collect();
            if area(p) < 0.0 {
                v.reverse();
            }
            v
        })
        .collect();
    let height_mesh = with_height.then(|| {
        let mut hm = landmass::HeightNavigationMesh::<YUp> { polygons: Vec::new(), vertices: Vec::new(), triangles: Vec::new() };
        for (vs, ts) in &t.detail {
            let base_v = hm.vertices.len() as u32;
            let base_t = hm.triangles.len() as u32;
            hm.vertices.extend(vs.iter().map(|v| landmass::Vec3::new(v[0], v[1], v[2])));
            for tri in ts {
                let [a, b, c] = tri.map(|k| vs[k as usize]);
                // CCW in landmass (x, -z): cross of (b-a, c-a) in that plane must be positive.
                let cross = (b[0] - a[0]) * (-(c[2] - a[2])) - (c[0] - a[0]) * (-(b[2] - a[2]));
                hm.triangles.push(if cross < 0.0 { [tri[0], tri[2], tri[1]] } else { *tri });
            }
            hm.polygons.push(landmass::HeightPolygon { base_vertex_index: base_v, vertex_count: vs.len() as u32, base_triangle_index: base_t, triangle_count: ts.len() as u32 });
        }
        hm
    });
    let height_mesh = height_mesh.filter(|h| h.polygons.len() == polygons.len() && h.polygons.iter().all(|p| p.triangle_count > 0));
    landmass::NavigationMesh { vertices, polygon_type_indices: vec![0; polygons.len()], polygons, height_mesh }
}

/// Smooth a corner path for presentation and locomotion: each interior corner becomes a
/// circular arc of up to `radius_m` (never more than 45 % of either neighbouring segment),
/// kept only where every arc sample still lies on the navmesh. Link segments stay straight.
pub fn smooth(nav: &NavMesh, path: &NavPath, radius_m: f32) -> NavPath {
    let pts = &path.points;
    if pts.len() < 3 || radius_m <= 0.0 {
        return drape(nav, path, 0.5);
    }
    let mut out = vec![pts[0]];
    let mut links = Vec::new();
    for i in 1..pts.len() - 1 {
        let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
        let near_link = path.links.get(i - 1).cloned().flatten().is_some() || path.links.get(i).cloned().flatten().is_some();
        let (l0, l1) = (a.distance(b), b.distance(c));
        let r = radius_m.min(l0 * 0.45).min(l1 * 0.45);
        let mut arc = Vec::new();
        if !near_link && r > 0.05 {
            let p0 = b + (a - b).normalize_or_zero() * r;
            let p1 = b + (c - b).normalize_or_zero() * r;
            let n = 6;
            for k in 0..=n {
                let u = k as f32 / n as f32;
                // Quadratic Bezier through the corner: tangent to both segments.
                let q = p0 * (1.0 - u) * (1.0 - u) + b * 2.0 * u * (1.0 - u) + p1 * u * u;
                match nav.sample(q, 0.12) {
                    // On the mesh itself, not merely near it (the arc cuts toward the corner).
                    Some(s) if glam::Vec2::new(s.x - q.x, s.z - q.z).length() < 0.03 => arc.push(Vec3::new(q.x, s.y, q.z)),
                    _ => {
                        arc.clear();
                        break;
                    }
                }
            }
        }
        if arc.is_empty() {
            links.push(path.links.get(i - 1).cloned().flatten());
            out.push(b);
        } else {
            links.push(path.links.get(i - 1).cloned().flatten());
            out.push(arc[0]);
            for q in &arc[1..] {
                links.push(None);
                out.push(*q);
            }
        }
    }
    links.push(path.links.last().cloned().flatten());
    out.push(*pts.last().unwrap());
    let length_m = out.windows(2).map(|w| w[0].distance(w[1])).sum();
    drape(nav, &NavPath { points: out, links, reached: path.reached, length_m }, 0.5)
}

/// Re-sample a path every `step` metres (walked segments) with heights from the navmesh, so a
/// straight corner-to-corner segment follows the ground over crests and through dips instead
/// of cutting under or over it. Each sample is searched from the previous sample's height
/// (continuity picks the right storey). Link segments are kept as they are.
pub fn drape(nav: &NavMesh, path: &NavPath, step: f32) -> NavPath {
    if path.points.len() < 2 {
        return path.clone();
    }
    let mut pts = vec![path.points[0]];
    let mut links = Vec::new();
    for (i, w) in path.points.windows(2).enumerate() {
        let link = path.links.get(i).cloned().flatten();
        if link.is_some() {
            pts.push(w[1]);
            links.push(link);
            continue;
        }
        let horiz = glam::Vec2::new(w[1].x - w[0].x, w[1].z - w[0].z).length();
        let n = ((horiz / step).ceil() as usize).max(1);
        for k in 1..=n {
            let u = k as f32 / n as f32;
            let mut q = w[0].lerp(w[1], u);
            if k < n {
                let prev_y = pts.last().unwrap().y;
                if let Some(s) = nav.sample(Vec3::new(q.x, prev_y, q.z), 0.05) {
                    q.y = s.y;
                }
            }
            pts.push(q);
            links.push(None);
        }
    }
    let length_m = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    NavPath { points: pts, links, reached: path.reached, length_m }
}

/// Where cached tiles go: `$AGF_NAV_CACHE`, else `$AGF_ASSET_CACHE/nav`, else the system temp
/// dir.
pub fn default_cache_dir() -> PathBuf {
    if let Ok(d) = std::env::var("AGF_NAV_CACHE") {
        return PathBuf::from(d);
    }
    if let Ok(d) = std::env::var("AGF_ASSET_CACHE") {
        return PathBuf::from(d).join("nav");
    }
    std::env::temp_dir().join("agf-nav-cache")
}

/// Distinct tiles touched by a set of points (for reports).
pub fn tiles_of(nav: &NavMesh, pts: &[Vec3]) -> BTreeSet<(i32, i32)> {
    let ts = nav.params.tile_cells as f32 * nav.grid.cs;
    pts.iter().map(|p| (((p.x - nav.grid.origin.x) / ts).floor() as i32, ((p.z - nav.grid.origin.z) / ts).floor() as i32)).collect()
}
