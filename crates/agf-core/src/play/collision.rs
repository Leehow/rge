//! Collision for the local demo controller (ADR-028, ADR-032): a static Rapier world built at
//! load time. Terrain is a heightfield, deep water a row of body-only barriers, buildings, walls
//! and rocks are triangle meshes from the placed models, tree trunks are cylinders. Rapier
//! (`rapier3d`, Apache-2.0) does the geometry; this module only decides what goes in and which
//! queries see it.
//!
//! Two collision groups: [`BODY`] (what the character collides with) and [`CAMERA`] (what stops
//! the orbit camera). Solid geometry is in both; water barriers are body-only. Foliage cards,
//! canopies, alpha-blended surfaces and impostors never become colliders; the client keeps the
//! canopy boxes as a camera-only rule of its own.
use glam::{Mat4, Vec2, Vec3};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude as rp;
use serde::{Deserialize, Serialize};

/// Ground the controller stands on: terrain height and the water plane.
pub trait Ground {
    /// Terrain height at (x, z).
    fn height(&self, x: f32, z: f32) -> f32;
    /// Water surface height, if the world has water.
    fn water_level(&self) -> Option<f32> {
        None
    }
}

/// A flat or functional heightfield for tests and simple worlds.
pub struct FnGround<F: Fn(f32, f32) -> f32>(pub F, pub Option<f32>);
impl<F: Fn(f32, f32) -> f32> Ground for FnGround<F> {
    fn height(&self, x: f32, z: f32) -> f32 {
        (self.0)(x, z)
    }
    fn water_level(&self) -> Option<f32> {
        self.1
    }
}

/// The character collides with colliders in this group.
pub const BODY: rp::Group = rp::Group::GROUP_1;
/// The camera is stopped by colliders in this group.
pub const CAMERA: rp::Group = rp::Group::GROUP_2;

/// What a collider stands for (reports and "why blocked" diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColliderKind {
    Terrain,
    Water,
    Trunk,
    Mesh,
    Box,
}
impl ColliderKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Terrain => "terrain",
            Self::Water => "water",
            Self::Trunk => "trunk",
            Self::Mesh => "mesh",
            Self::Box => "box",
        }
    }
}

/// A world-space hole `[[x0, z0], [x1, z1], [y0, y1]]`: mesh triangles entirely inside it are
/// dropped (e.g. a gate passage the model closes with a portcullis).
pub type Hole = [[f32; 2]; 3];

/// Glam to Rapier.
pub fn to_rapier(p: Vec3) -> rp::Vector {
    rp::Vector::new(p.x, p.y, p.z)
}
/// Rapier to glam.
pub fn to_glam(p: rp::Vector) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// Geometry as inserted, kept for the tactical navmesh bake (`tactical::nav`): the navmesh is
/// built from exactly what the body collides with.
#[derive(Clone, Debug)]
pub enum NavSource {
    Terrain { x0: f32, z0: f32, spacing: f32, nx: usize, nz: usize, heights: Vec<f32> },
    Mesh { verts: Vec<Vec3>, tris: Vec<[u32; 3]>, label: String },
    Box { lo: Vec3, hi: Vec3 },
    Trunk { base: Vec3, radius: f32, height: f32 },
    /// Body-only barrier over deep water (never a floor).
    Water { lo: Vec3, hi: Vec3 },
}
impl NavSource {
    /// World AABB.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        match self {
            Self::Terrain { x0, z0, spacing, nx, nz, heights } => {
                let (lo, hi) = heights.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), h| (a.min(*h), b.max(*h)));
                Some((Vec3::new(*x0, lo, *z0), Vec3::new(x0 + (*nx as f32 - 1.0) * spacing, hi, z0 + (*nz as f32 - 1.0) * spacing)))
            }
            Self::Mesh { verts, .. } => {
                let lo = verts.iter().copied().reduce(Vec3::min)?;
                let hi = verts.iter().copied().reduce(Vec3::max)?;
                Some((lo, hi))
            }
            Self::Box { lo, hi } | Self::Water { lo, hi } => Some((*lo, *hi)),
            Self::Trunk { base, radius, height } => Some((*base - Vec3::new(*radius, 0.0, *radius), *base + Vec3::new(*radius, *height, *radius))),
        }
    }
}

/// A pick-ray hit against the collision world.
#[derive(Clone, Debug, PartialEq)]
pub struct RayHit {
    pub point: Vec3,
    pub normal: Vec3,
    /// Distance along the ray (m).
    pub distance: f32,
    pub kind: ColliderKind,
    pub label: String,
    /// Scene shape that owns the collider, when the builder recorded one.
    pub owner: Option<usize>,
}

/// Static collision world (no dynamic bodies, no simulation step: queries only).
pub struct CollisionWorld {
    bodies: rp::RigidBodySet,
    colliders: rp::ColliderSet,
    broad: rp::BroadPhaseBvh,
    narrow: rp::NarrowPhase,
    params: rp::IntegrationParameters,
    /// (kind, label) per collider, indexed by the collider's `user_data`.
    labels: Vec<(ColliderKind, String)>,
    /// Owning scene shape per collider (indexed like `labels`).
    owners: Vec<Option<usize>>,
    /// Owner recorded for colliders inserted while it is set (see [`Self::set_owner`]).
    owner: Option<usize>,
    nav: Vec<NavSource>,
    triangles: usize,
    /// Meshes whose topology Rapier could not repair for internal-edge fixing (built plain).
    pub plain_meshes: usize,
}

impl Default for CollisionWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl CollisionWorld {
    pub fn new() -> Self {
        Self {
            bodies: rp::RigidBodySet::new(),
            colliders: rp::ColliderSet::new(),
            broad: rp::BroadPhaseBvh::new(),
            narrow: rp::NarrowPhase::new(),
            params: rp::IntegrationParameters::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            owner: None,
            nav: Vec::new(),
            triangles: 0,
            plain_meshes: 0,
        }
    }

    /// Terrain heightfield plus deep-water barriers over `region` (`[x0, z0, x1, z1]`), sampled
    /// every `spacing` metres. Water deeper than `wade_depth` blocks the body.
    pub fn from_ground(ground: &dyn Ground, region: [f32; 4], spacing: f32, wade_depth: f32) -> Self {
        let mut w = Self::new();
        w.add_terrain(ground, region, spacing);
        w.add_water(ground, region, spacing.max(0.5), wade_depth);
        w
    }

    pub fn collider_count(&self) -> usize {
        self.colliders.len()
    }
    pub fn triangle_count(&self) -> usize {
        self.triangles
    }
    /// Colliders per kind, for reports.
    pub fn kind_counts(&self) -> std::collections::BTreeMap<&'static str, usize> {
        let mut m = std::collections::BTreeMap::new();
        for (k, _) in &self.labels {
            *m.entry(k.name()).or_insert(0) += 1;
        }
        m
    }
    /// Kind and label of a collider.
    pub fn label(&self, h: rp::ColliderHandle) -> Option<&(ColliderKind, String)> {
        self.colliders.get(h).and_then(|c| self.labels.get(c.user_data as usize))
    }

    fn insert(&mut self, b: rp::ColliderBuilder, kind: ColliderKind, label: &str, groups: rp::Group) -> rp::ColliderHandle {
        let id = self.labels.len() as u128;
        self.labels.push((kind, label.to_owned()));
        self.owners.push(self.owner);
        let c = b.user_data(id).collision_groups(rp::InteractionGroups::new(groups, rp::Group::ALL, rp::InteractionTestMode::And)).build();
        let aabb = c.compute_aabb();
        let h = self.colliders.insert(c);
        self.broad.set_aabb(&self.params, h, aabb);
        h
    }

    /// Colliders inserted from now on belong to scene shape `owner` (`None`: no owner). Picking
    /// uses it to skip faded occluders.
    pub fn set_owner(&mut self, owner: Option<usize>) {
        self.owner = owner;
    }
    /// Owning scene shape of a collider.
    pub fn owner(&self, h: rp::ColliderHandle) -> Option<usize> {
        self.colliders.get(h).and_then(|c| self.owners.get(c.user_data as usize).copied().flatten())
    }
    /// Geometry as inserted, for the navmesh bake.
    pub fn nav_sources(&self) -> &[NavSource] {
        &self.nav
    }

    /// Heightfield sampled from `ground` over the region.
    pub fn add_terrain(&mut self, ground: &dyn Ground, region: [f32; 4], spacing: f32) {
        let [x0, z0, x1, z1] = region;
        let nx = (((x1 - x0) / spacing).ceil() as usize).max(1) + 1;
        let nz = (((z1 - z0) / spacing).ceil() as usize).max(1) + 1;
        let mut h = rp::Array2::<f32>::zeros(nz, nx);
        for i in 0..nz {
            for j in 0..nx {
                h[(i, j)] = ground.height(x0 + j as f32 * spacing, z0 + i as f32 * spacing);
            }
        }
        self.nav.push(NavSource::Terrain { x0, z0, spacing, nx, nz, heights: (0..nz).flat_map(|i| (0..nx).map(move |j| (i, j))).map(|(i, j)| h[(i, j)]).collect() });
        let (wx, wz) = ((nx - 1) as f32 * spacing, (nz - 1) as f32 * spacing);
        let b = rp::ColliderBuilder::heightfield(h, rp::Vector::new(wx, 1.0, wz)).translation(rp::Vector::new(x0 + wx * 0.5, 0.0, z0 + wz * 0.5));
        self.insert(b, ColliderKind::Terrain, "terrain", BODY | CAMERA);
    }

    /// Body-only barriers over water deeper than `wade_depth`: one box per run of deep cells
    /// along each row, from below the bed to 3 m above the surface. Returns the boxes added.
    pub fn add_water(&mut self, ground: &dyn Ground, region: [f32; 4], spacing: f32, wade_depth: f32) -> usize {
        let Some(wl) = ground.water_level() else { return 0 };
        let [x0, z0, x1, z1] = region;
        let nx = ((x1 - x0) / spacing).ceil() as usize;
        let nz = ((z1 - z0) / spacing).ceil() as usize;
        let mut n = 0;
        for i in 0..nz {
            let cz = z0 + (i as f32 + 0.5) * spacing;
            let mut start: Option<usize> = None;
            for j in 0..=nx {
                let deep = j < nx && wl - ground.height(x0 + (j as f32 + 0.5) * spacing, cz) > wade_depth;
                match (deep, start) {
                    (true, None) => start = Some(j),
                    (false, Some(j0)) => {
                        let (xa, xb) = (x0 + j0 as f32 * spacing, x0 + j as f32 * spacing);
                        let bed = (j0..j).map(|k| ground.height(x0 + (k as f32 + 0.5) * spacing, cz)).fold(f32::INFINITY, f32::min);
                        let (ya, yb) = (bed - 1.0, wl + 3.0);
                        let b = rp::ColliderBuilder::cuboid((xb - xa) * 0.5, (yb - ya) * 0.5, spacing * 0.5).translation(rp::Vector::new((xa + xb) * 0.5, (ya + yb) * 0.5, cz));
                        self.insert(b, ColliderKind::Water, "water", BODY);
                        self.nav.push(NavSource::Water { lo: Vec3::new(xa, ya, cz - spacing * 0.5), hi: Vec3::new(xb, yb, cz + spacing * 0.5) });
                        n += 1;
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        n
    }

    /// Axis-aligned box (world space).
    pub fn add_box(&mut self, lo: Vec3, hi: Vec3, label: &str) {
        let (c, e) = ((lo + hi) * 0.5, ((hi - lo) * 0.5).max(Vec3::splat(0.005)));
        self.insert(rp::ColliderBuilder::cuboid(e.x, e.y, e.z).translation(to_rapier(c)), ColliderKind::Box, label, BODY | CAMERA);
        self.nav.push(NavSource::Box { lo, hi });
    }

    /// Upright cylinder standing on `base` (a tree trunk).
    pub fn add_trunk(&mut self, base: Vec3, radius: f32, height: f32, label: &str) {
        let hh = (height * 0.5).max(0.05);
        self.insert(rp::ColliderBuilder::cylinder(hh, radius).translation(to_rapier(base + Vec3::Y * hh)), ColliderKind::Trunk, label, BODY | CAMERA);
        self.nav.push(NavSource::Trunk { base, radius, height: hh * 2.0 });
    }

    /// World-space triangles as one triangle mesh. Returns the triangles kept.
    pub fn add_triangles(&mut self, verts: Vec<Vec3>, tris: Vec<[u32; 3]>, label: &str) -> usize {
        if tris.is_empty() {
            return 0;
        }
        let n = tris.len();
        let vs: Vec<rp::Vector> = verts.iter().map(|p| to_rapier(*p)).collect();
        let nav = NavSource::Mesh { verts: verts.clone(), tris: tris.clone(), label: label.to_owned() };
        // Internal-edge fixing keeps the body from catching on the seams of flat floors; it needs
        // a repairable topology, so fall back to a plain mesh when the model's is not.
        let fixed = rp::ColliderBuilder::trimesh_with_flags(vs.clone(), tris.clone(), rp::TriMeshFlags::FIX_INTERNAL_EDGES | rp::TriMeshFlags::DELETE_DEGENERATE_TRIANGLES);
        let b = match fixed {
            Ok(b) => b,
            Err(_) => {
                self.plain_meshes += 1;
                match rp::ColliderBuilder::trimesh_with_flags(vs, tris, rp::TriMeshFlags::DELETE_DEGENERATE_TRIANGLES) {
                    Ok(b) => b,
                    Err(_) => return 0,
                }
            }
        };
        self.insert(b, ColliderKind::Mesh, label, BODY | CAMERA);
        self.nav.push(nav);
        self.triangles += n;
        n
    }

    /// A model drawn with the renderer's object transform (`model * T(min) * S(max - min)`;
    /// mesh positions are normalised to the unit box) as one triangle mesh. Alpha-blended
    /// surfaces (glass, smoke cards), foliage cards (grass, leaves, canopies) and impostor
    /// billboards are left out; triangles entirely inside a `hole` are dropped.
    pub fn add_mesh(&mut self, mesh: &crate::mesh::Mesh, model: Mat4, min: [f32; 3], max: [f32; 3], holes: &[Hole], label: &str) -> usize {
        let lo = Vec3::from(min);
        let m = model * Mat4::from_translation(lo) * Mat4::from_scale(Vec3::from(max) - lo);
        let mut verts: Vec<Vec3> = Vec::new();
        let mut tris = Vec::new();
        let in_hole = |p: Vec3| holes.iter().any(|h| p.x >= h[0][0] && p.x <= h[1][0] && p.z >= h[0][1] && p.z <= h[1][1] && p.y >= h[2][0] && p.y <= h[2][1]);
        for part in &mesh.parts {
            if part.material.blend || part.material.foliage || part.material.impostor != 0 {
                continue;
            }
            let base = verts.len() as u32;
            verts.extend(part.vertices.iter().map(|v| m.transform_point3(Vec3::from(v.position))));
            for t in part.indices.chunks_exact(3) {
                let tri = [base + t[0], base + t[1], base + t[2]];
                let p = tri.map(|k| verts[k as usize]);
                if !p.iter().all(|q| q.is_finite()) || (!holes.is_empty() && p.iter().all(|q| in_hole(*q))) {
                    continue;
                }
                tris.push(tri);
            }
        }
        self.add_triangles(verts, tris, label)
    }

    fn query(&self, groups: rp::Group) -> rp::QueryPipeline<'_> {
        let filter = rp::QueryFilter::new().groups(rp::InteractionGroups::new(rp::Group::ALL, groups, rp::InteractionTestMode::And));
        self.broad.as_query_pipeline(self.narrow.query_dispatcher(), &self.bodies, &self.colliders, filter)
    }
    /// Query pipeline over what the character collides with.
    pub fn body_query(&self) -> rp::QueryPipeline<'_> {
        self.query(BODY)
    }

    /// First hit of a sphere of radius `pad` swept along `a -> b` against camera blockers
    /// (fraction 0..1; 0 when it starts inside).
    pub fn raycast(&self, a: Vec3, b: Vec3, pad: f32) -> Option<f32> {
        let d = b - a;
        if d.length() < 1e-5 {
            return None;
        }
        let q = self.query(CAMERA);
        let ball = rp::Ball::new(pad.max(0.01));
        let opts = ShapeCastOptions { max_time_of_impact: 1.0, target_distance: 0.0, stop_at_penetration: true, compute_impact_geometry_on_penetration: false };
        q.cast_shape(&rp::Pose::from_translation(to_rapier(a)), to_rapier(d), &ball, opts).map(|(_, hit)| hit.time_of_impact.clamp(0.0, 1.0))
    }

    /// Highest body surface below `(x, top, z)` within `depth`, with what it is.
    pub fn floor_below(&self, x: f32, z: f32, top: f32, depth: f32) -> Option<(f32, ColliderKind)> {
        // A thin sphere instead of a ray: parry's heightfield ray traversal can miss a ray that
        // runs exactly down a grid vertex.
        const R: f32 = 0.01;
        let q = self.query(BODY);
        let opts = ShapeCastOptions { max_time_of_impact: depth, target_distance: 0.0, stop_at_penetration: true, compute_impact_geometry_on_penetration: false };
        let (h, hit) = q.cast_shape(&rp::Pose::from_translation(rp::Vector::new(x, top + R, z)), rp::Vector::new(0.0, -1.0, 0.0), &rp::Ball::new(R), opts)?;
        Some((top - hit.time_of_impact, self.label(h).map_or(ColliderKind::Mesh, |l| l.0)))
    }

    /// Hits of a pick ray (`origin`, unit `dir`, up to `max` m) against solid (camera-blocking)
    /// colliders, nearest first, at most `limit` of them: each next hit is searched just past
    /// the previous one, so a caller can skip faded occluders or walls and keep the first
    /// walkable floor. A thin sphere is cast instead of a ray (parry's heightfield ray traversal
    /// can miss a ray that runs exactly through a grid vertex).
    pub fn ray_hits(&self, origin: Vec3, dir: Vec3, max: f32, limit: usize) -> Vec<RayHit> {
        const R: f32 = 0.01;
        let dir = dir.normalize_or_zero();
        let mut out = Vec::new();
        if dir == Vec3::ZERO {
            return out;
        }
        let q = self.query(CAMERA);
        let ball = rp::Ball::new(R);
        let mut start = 0.0f32;
        while out.len() < limit && start < max {
            let from = origin + dir * start;
            let opts = ShapeCastOptions { max_time_of_impact: max - start, target_distance: 0.0, stop_at_penetration: false, compute_impact_geometry_on_penetration: true };
            let Some((h, hit)) = q.cast_shape(&rp::Pose::from_translation(to_rapier(from)), to_rapier(dir), &ball, opts) else { break };
            let d = start + hit.time_of_impact;
            let (kind, label) = self.label(h).cloned().unwrap_or((ColliderKind::Mesh, String::new()));
            out.push(RayHit { point: origin + dir * d, normal: to_glam(hit.normal1), distance: d, kind, label, owner: self.owner(h) });
            start = d + 0.05;
        }
        out
    }

    /// Body colliders overlapping `shape` placed at `at`, with their labels.
    pub fn overlaps(&self, shape: &dyn rp::Shape, at: Vec3) -> Vec<(ColliderKind, String)> {
        let q = self.query(BODY);
        q.intersect_shape(rp::Pose::from_translation(to_rapier(at)), shape).filter_map(|(h, _)| self.label(h).cloned()).collect()
    }
}

/// Data override for one object's collision proxy (`collision.overrides[]` in the play file).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyOverride {
    /// Object id (exact) or prefix ending in `*`.
    pub object: String,
    /// `mesh` (triangles, default), `box` (world AABB of the model), `none`.
    #[serde(default)]
    pub mode: Option<String>,
    /// World-space holes `[[x0, z0], [x1, z1], [y0, y1]]`: this object's mesh triangles
    /// entirely inside one are dropped (e.g. a gate passage closed in the model).
    #[serde(default)]
    pub holes: Vec<Hole>,
    /// Extra world-space boxes `[[x0, y0, z0], [x1, y1, z1]]`.
    #[serde(default)]
    pub boxes: Vec<[[f32; 3]; 2]>,
}
impl ProxyOverride {
    pub fn matches(&self, id: &str) -> bool {
        match self.object.strip_suffix('*') {
            Some(prefix) => id.starts_with(prefix),
            None => self.object == id,
        }
    }
}

/// World AABB of a shape drawn with the renderer's object transform.
pub fn world_aabb(model: Mat4, min: [f32; 3], max: [f32; 3]) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for k in 0..8 {
        let c = Vec3::new(
            if k & 1 == 0 { min[0] } else { max[0] },
            if k & 2 == 0 { min[1] } else { max[1] },
            if k & 4 == 0 { min[2] } else { max[2] },
        );
        let p = model.transform_point3(c);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

/// Terrain slope (degrees) at (x, z) by central differences over `h` metres.
pub fn slope_deg(g: &dyn Ground, x: f32, z: f32, h: f32) -> f32 {
    let dx = (g.height(x + h, z) - g.height(x - h, z)) / (2.0 * h);
    let dz = (g.height(x, z + h) - g.height(x, z - h)) / (2.0 * h);
    Vec2::new(dx, dz).length().atan().to_degrees()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mesh::{Material, Mesh, Part, Vertex};

    /// A mesh from unit-box quads `[x0, y0, z0, x1, y1, z1]` (axis-aligned boxes), all with
    /// `material`.
    pub(crate) fn box_part(boxes: &[[f32; 6]], material: Material) -> Part {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let vert = |p: [f32; 3]| Vertex { tangent: [0.0; 4], uv1: [0.0; 2], joints: [0; 4], weights: [0.0; 4], position: p, normal: [0.0, 1.0, 0.0], uv: [0.0; 2] };
        for b in boxes {
            let base = vertices.len() as u32;
            for k in 0..8 {
                vertices.push(vert([
                    if k & 1 == 0 { b[0] } else { b[3] },
                    if k & 2 == 0 { b[1] } else { b[4] },
                    if k & 4 == 0 { b[2] } else { b[5] },
                ]));
            }
            // Six faces, outward winding.
            for f in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                indices.extend([f[0], f[1], f[2], f[0], f[2], f[3]].map(|i| base + i));
            }
        }
        Part { weather_masks: None, vertices, indices, material }
    }
    pub(crate) fn mesh(parts: Vec<Part>) -> Mesh {
        Mesh { rig: None, parts, bounds: [[0.0; 3], [1.0; 3]], ..Default::default() }
    }

    #[test]
    fn heightfield_matches_the_ground_and_water_is_body_only() {
        let gr = FnGround(|x: f32, _| if x > 5.0 { -2.0 } else { 0.1 * x }, Some(0.0));
        let w = CollisionWorld::from_ground(&gr, [-10.0, -10.0, 10.0, 10.0], 0.25, 0.2);
        let (y, k) = w.floor_below(2.0, 0.0, 10.0, 20.0).unwrap();
        assert!((y - 0.2).abs() < 1e-3 && k == ColliderKind::Terrain, "{y} {k:?}");
        // Over deep water the body meets the barrier top; the camera sees through it.
        assert_eq!(w.floor_below(8.0, 0.0, 10.0, 20.0).unwrap().1, ColliderKind::Water);
        assert!(w.raycast(Vec3::new(4.0, 1.0, 0.0), Vec3::new(9.0, 1.0, 0.0), 0.1).is_none());
        assert!(w.kind_counts()["water"] > 0);
    }

    #[test]
    fn raycast_reports_first_hit_fraction() {
        let mut w = CollisionWorld::from_ground(&FnGround(|_, _| 0.0, None), [-20.0, -20.0, 20.0, 20.0], 0.5, 0.2);
        w.add_box(Vec3::new(5.0, 0.0, -1.0), Vec3::new(6.0, 5.0, 1.0), "box");
        let f = w.raycast(Vec3::new(0.0, 1.0, 0.0), Vec3::new(10.0, 1.0, 0.0), 0.1).unwrap();
        assert!((f * 10.0 - 4.9).abs() < 0.05, "{f}");
        assert!(w.raycast(Vec3::new(0.0, 6.0, 0.0), Vec3::new(10.0, 6.0, 0.0), 0.1).is_none());
    }

    #[test]
    fn holes_drop_mesh_triangles_and_foliage_is_skipped() {
        let wall = mesh(vec![box_part(&[[0.0, 0.0, 0.4, 1.0, 1.0, 0.6]], Material::default())]);
        let mut w = CollisionWorld::new();
        assert_eq!(w.add_mesh(&wall, Mat4::IDENTITY, [0.0; 3], [4.0, 3.0, 1.0], &[], "wall"), 12);
        let hole: Hole = [[-1.0, -1.0], [5.0, 2.0], [-1.0, 4.0]];
        assert_eq!(w.add_mesh(&wall, Mat4::IDENTITY, [0.0; 3], [4.0, 3.0, 1.0], &[hole], "wall"), 0);
        let leaves = mesh(vec![box_part(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]], Material { foliage: true, ..Default::default() })]);
        assert_eq!(w.add_mesh(&leaves, Mat4::IDENTITY, [0.0; 3], [1.0; 3], &[], "leaves"), 0);
    }
}
