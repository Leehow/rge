//! Build-time wind nodes and the optional small CPU flag comparison.
use agf_assets::world::{FlagMotion, WindFlagDesc, WorldWindDesc};
use agf_core::{
    Placement, Shape,
    mesh::{Material, Mesh, Part, Vertex, WindSway, normalize_positions},
    wind::{WindField, WindRotor},
};
use glam::{Mat4, Vec3};
use std::sync::Arc;

fn mesh_local_metres(bounds: [[f32; 3]; 2], position_01: [f32; 3]) -> glam::Vec3 {
    let lo = glam::Vec3::from(bounds[0]);
    let ext = (glam::Vec3::from(bounds[1]) - lo).max(glam::Vec3::splat(1e-8));
    lo + glam::Vec3::from(position_01) * ext
}

/// Sail-plane pivot in the mesh's reconstructed local metres.
///
/// `ground_mesh` recentres X/Z and drops the base to y = 0 by shifting bounds only.
/// An authored builder pivot such as `[0, 12, -3.8]` is therefore no longer the sail
/// plane. The sails are the thin Z spike of the high-radius vertices; the hub is their
/// centroid. A weak spike keeps `authored` (the split then fails in the open, instead
/// of spinning a random slab).
fn rotor_pivot_in_mesh(mesh: &agf_core::mesh::Mesh, authored: [f32; 3]) -> [f32; 3] {
    let mut pts = Vec::new();
    for part in &mesh.parts {
        for v in &part.vertices {
            pts.push(mesh_local_metres(mesh.bounds, v.position));
        }
    }
    if pts.len() < 24 {
        return authored;
    }
    let (mut zmin, mut zmax) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in &pts {
        zmin = zmin.min(p.z);
        zmax = zmax.max(p.z);
    }
    let span = (zmax - zmin).max(1e-4);
    let bins = 64usize;
    let mut hist = [0u32; 64];
    for p in &pts {
        let i = (((p.z - zmin) / span) * (bins as f32 - 0.001)) as usize;
        hist[i.min(bins - 1)] += 1;
    }
    let mut best_i = 0usize;
    let mut best = 0u32;
    for i in 0..bins {
        let c = i.checked_sub(1).map_or(0, |j| hist[j])
            + hist[i]
            + hist.get(i + 1).copied().unwrap_or(0);
        if c > best {
            best = c;
            best_i = i;
        }
    }
    if best < 24 || best * 12 < pts.len() as u32 {
        return authored;
    }
    let plane_z = zmin + (best_i as f32 + 0.5) * span / bins as f32;
    let near: Vec<glam::Vec3> = pts
        .iter()
        .copied()
        .filter(|p| (p.z - plane_z).abs() <= 0.25)
        .collect();
    if near.len() < 8 {
        return authored;
    }
    let c0 = near.iter().copied().fold(glam::Vec3::ZERO, |a, p| a + p) / near.len() as f32;
    let mut radii: Vec<f32> = near
        .iter()
        .map(|p| (p.x - c0.x).hypot(p.y - c0.y))
        .collect();
    radii.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let med = radii[radii.len() / 2];
    let outer: Vec<glam::Vec3> = near
        .iter()
        .copied()
        .filter(|p| (p.x - c0.x).hypot(p.y - c0.y) >= med * 0.5)
        .collect();
    let use_pts = if outer.len() >= 8 { &outer } else { &near };
    let hub = use_pts.iter().copied().fold(glam::Vec3::ZERO, |a, p| a + p) / use_pts.len() as f32;
    let mut zz: Vec<f32> = use_pts.iter().map(|p| p.z).collect();
    zz.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    [hub.x, hub.y, zz[zz.len() / 2]]
}

/// Split a normalized mesh into `(static_body, rotating_rotor)` by classifying triangles whose
/// vertices all lie within `z_tol` metres of `pivot[2]` in model-local space. Both halves keep
/// the exact original `mesh.bounds` so normalized positions, normals and tangents stay bit-exact.
fn split_mesh_by_local_z_plane(
    mesh: &agf_core::mesh::Mesh,
    pivot: [f32; 3],
    z_tol: f32,
) -> Option<(Arc<agf_core::mesh::Mesh>, Arc<agf_core::mesh::Mesh>)> {
    use agf_core::mesh::{Mesh, Part};
    if mesh.rig.is_some()
        || !z_tol.is_finite()
        || z_tol <= 0.0
        || mesh.parts.iter().any(|p| {
            p.indices.len() % 3 != 0 || p.indices.iter().any(|&i| i as usize >= p.vertices.len())
        })
    {
        return None;
    }
    let [lo, hi] = mesh.bounds;
    let dz = hi[2] - lo[2];
    let safe_z = if dz > 1e-8 { dz } else { 1.0 };
    let mut body_parts = Vec::new();
    let mut rotor_parts = Vec::new();
    for part in &mesh.parts {
        let mut b_idx = Vec::new();
        let mut r_idx = Vec::new();
        for tri in part.indices.chunks_exact(3) {
            let in_slab = tri.iter().all(|&vi| {
                part.vertices.get(vi as usize).is_some_and(|v| {
                    let local_z = lo[2] + v.position[2] * safe_z;
                    (local_z - pivot[2]).abs() <= z_tol
                })
            });
            if in_slab {
                r_idx.extend_from_slice(tri);
            } else {
                b_idx.extend_from_slice(tri);
            }
        }
        let compact = |indices: Vec<u32>| -> Option<Part> {
            if indices.is_empty() {
                return None;
            }
            let mut remap = vec![u32::MAX; part.vertices.len()];
            let mut verts = Vec::new();
            let mut weather_masks = part.weather_masks.as_ref().map(|_| Vec::new());
            let mut out_idx = Vec::with_capacity(indices.len());
            for vi in indices {
                let slot = &mut remap[vi as usize];
                if *slot == u32::MAX {
                    *slot = verts.len() as u32;
                    verts.push(part.vertices[vi as usize]);
                    if let (Some(input), Some(output)) = (&part.weather_masks, &mut weather_masks) {
                        output.push(input[vi as usize]);
                    }
                }
                out_idx.push(*slot);
            }
            Some(Part {
                weather_masks,
                vertices: verts,
                indices: out_idx,
                material: part.material.clone(),
            })
        };
        if let Some(p) = compact(b_idx) {
            body_parts.push(p);
        }
        if let Some(p) = compact(r_idx) {
            rotor_parts.push(p);
        }
    }
    if body_parts.is_empty() || rotor_parts.is_empty() {
        return None;
    }
    Some((
        Arc::new(Mesh {
            rig: None,
            parts: body_parts,
            bounds: mesh.bounds,
            ..Default::default()
        }),
        Arc::new(Mesh {
            rig: None,
            parts: rotor_parts,
            bounds: mesh.bounds,
            ..Default::default()
        }),
    ))
}

#[derive(Clone)]
pub(crate) struct AnimatedRotor {
    index: usize,
    object: String,
    base: Mat4,
    rotor: WindRotor,
}

impl AnimatedRotor {
    pub(crate) fn animate(&self, shapes: &mut [Shape], wind: &WindField, time: f64) {
        let Some(shape) = shapes
            .get_mut(self.index)
            .filter(|s| s.object.as_deref() == Some(self.object.as_str()))
        else {
            return;
        };
        let pivot = Vec3::from(self.rotor.pivot);
        let angle = self
            .rotor
            .angle_at(wind, self.base.transform_point3(pivot), time);
        shape.placement.model = if angle == 0.0 {
            self.base
        } else {
            self.base
                * Mat4::from_translation(pivot)
                * self.rotor.rotation_matrix(angle)
                * Mat4::from_translation(-pivot)
        };
    }
}

fn install_rotor(
    shapes: &mut Vec<Shape>,
    mut rotor: WindRotor,
) -> anyhow::Result<(usize, AnimatedRotor)> {
    use anyhow::{Context, ensure};
    let idx = shapes
        .iter()
        .position(|s| s.object.as_deref() == Some(rotor.node.as_str()))
        .context("placed node not found")?;
    let base = shapes[idx].placement.model;
    let mesh = shapes[idx]
        .placement
        .mesh
        .as_ref()
        .context("placed node has no mesh")?;
    ensure!(mesh.rig.is_none(), "rotor requires a rigid mesh");
    let (index, object) = if let Some(tol) = rotor.split_plane_z_tol_m {
        let object = format!("{}.rotor", rotor.node);
        ensure!(
            !shapes
                .iter()
                .any(|s| s.object.as_deref() == Some(object.as_str())),
            "rotor node already exists"
        );
        let detected = rotor_pivot_in_mesh(mesh, rotor.pivot);
        let (pivot, (body, sails)) = [detected, rotor.pivot]
            .into_iter()
            .find_map(|pivot| {
                split_mesh_by_local_z_plane(mesh, pivot, tol).map(|pair| (pivot, pair))
            })
            .context("sail slab did not partition mesh")?;
        rotor.pivot = pivot;
        shapes[idx].placement.mesh = Some(body);
        let mut node = shapes[idx].clone();
        node.object = Some(object.clone());
        node.placement.mesh = Some(sails);
        node.placement.pick_transform = None;
        let index = shapes.len();
        shapes.push(node);
        (index, object)
    } else {
        (idx, rotor.node.clone())
    };
    Ok((
        idx,
        AnimatedRotor {
            index,
            object,
            base,
            rotor,
        },
    ))
}

pub(crate) fn install(
    world: &mut crate::outdoor_world::RivervaleWorld,
    wind: Option<&WorldWindDesc>,
    flags: &[WindFlagDesc],
    diagnostics: &mut Vec<String>,
) {
    let rotors = wind.map_or(&[][..], |w| w.rotors.as_slice());
    if rotors.is_empty() && flags.is_empty() {
        return;
    }
    let mut shapes = world.scene.shapes.to_vec();
    let tail = shapes.split_off(world.scatter_start.min(shapes.len()));
    for rotor in rotors {
        match install_rotor(&mut shapes, rotor.clone()) {
            Ok((body, node)) => {
                if node.index != body {
                    // The old whole-mesh LOD chain would put the stationary sails back.
                    let body_mesh = shapes[body].placement.mesh.as_ref().unwrap();
                    for lod in world
                        .building_lods
                        .iter_mut()
                        .filter(|lod| lod.shape == body)
                    {
                        lod.lods = vec![Arc::clone(body_mesh)];
                    }
                }
                // Authored drive overrides a generator sail's constant-speed animation.
                world
                    .windmills
                    .retain(|mill| mill.shape_index != node.index);
                world.wind_rotors.push(node);
            }
            Err(e) => diagnostics.push(format!("wind.rotors `{}`: {e}", rotor.node)),
        }
    }
    for flag in flags {
        match add_flag(&mut shapes, flag) {
            Ok(Some(sim)) => world.cloth_flags.push(sim),
            Ok(None) => {}
            Err(e) => diagnostics.push(format!("flags `{}`: {e}", flag.id)),
        }
    }
    world.scatter_start = shapes.len();
    shapes.extend(tail);
    world.scene.shapes = Arc::from(shapes);
}

fn pole_shape(id: &str, anchor: Vec3, pole_h: f32) -> Shape {
    let segs = 10u32;
    let (r0, r1, y0, y1) = (0.085f32, 0.05f32, -0.5f32, pole_h);
    let mut pv = Vec::new();
    let mut pi = Vec::new();
    for i in 0..=segs {
        let a = std::f32::consts::TAU * i as f32 / segs as f32;
        let (ca, sa) = (a.cos(), a.sin());
        let n = [ca, 0.0, sa];
        let t = [-sa, 0.0, ca, 1.0];
        pv.push(Vertex {
            position: [r0 * ca, y0, r0 * sa],
            normal: n,
            uv: [i as f32 / segs as f32, 0.0],
            uv1: [0.0; 2],
            tangent: t,
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        });
        pv.push(Vertex {
            position: [r1 * ca, y1, r1 * sa],
            normal: n,
            uv: [i as f32 / segs as f32, pole_h],
            uv1: [0.0; 2],
            tangent: t,
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        });
    }
    for i in 0..segs {
        let b = i * 2;
        pi.extend([b, b + 2, b + 1, b + 1, b + 2, b + 3]);
    }
    let pole_mat = Material {
        base: [0.11, 0.065, 0.035, 1.0],
        roughness: 0.84,
        metallic: 0.0,
        ..Default::default()
    };
    let mut pole_parts = vec![Part {
        weather_masks: None,
        vertices: pv,
        indices: pi,
        material: pole_mat,
    }];
    let pole_bounds = normalize_positions(&mut pole_parts);
    let pole_mesh = Arc::new(Mesh {
        rig: None,
        parts: pole_parts,
        bounds: pole_bounds,
        ..Default::default()
    });
    Shape {
        placement: Placement {
            mesh: Some(pole_mesh),
            model: glam::Mat4::from_translation(anchor),
            ..Default::default()
        },
        min: pole_bounds[0],
        max: pole_bounds[1],
        color: [1.0; 4],
        object: Some(format!("{}.pole", id)),
        cell: None,
    }
}

const NX: usize = 20;
const NY: usize = 10;
const STRIDE: usize = NX + 1;

fn add_flag(shapes: &mut Vec<Shape>, desc: &WindFlagDesc) -> anyhow::Result<Option<ClothFlag>> {
    use anyhow::{Context, ensure};
    let size = desc.cloth_size_m.map(|m| m as f32);
    let pole_h = desc.pole_height_m as f32;
    let pole = match desc.kind.as_str() {
        "pole" => true,
        "banner" => false,
        _ => anyhow::bail!("expected pole or banner"),
    };
    ensure!(
        size.iter().all(|v| v.is_finite() && *v > 0.0),
        "invalid cloth size"
    );
    ensure!(
        !pole || (pole_h.is_finite() && pole_h > 0.0),
        "invalid pole height"
    );
    ensure!(!desc.id.is_empty(), "empty node id");
    let pole_id = format!("{}.pole", desc.id);
    ensure!(
        !shapes
            .iter()
            .any(|s| s.object.as_deref() == Some(desc.id.as_str())
                || (pole && s.object.as_deref() == Some(pole_id.as_str()))),
        "duplicate node id"
    );

    let offset = Vec3::from(desc.at_m.map(|v| v as f32));
    let anchor = if let Some(id) = &desc.attach_to {
        let s = shapes
            .iter()
            .find(|s| s.object.as_deref() == Some(id.as_str()))
            .context("anchor node not found")?;
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for i in 0..8 {
            let p = Vec3::from(std::array::from_fn(|k| {
                if i & (1 << k) == 0 {
                    s.min[k]
                } else {
                    s.max[k]
                }
            }));
            let world = s.placement.model.transform_point3(p);
            lo = lo.min(world);
            hi = hi.max(world);
        }
        offset + Vec3::new((lo.x + hi.x) * 0.5, hi.y, (lo.z + hi.z) * 0.5)
    } else {
        offset
    };
    let yaw = (desc.yaw_deg as f32).to_radians();
    ensure!(
        anchor.is_finite() && yaw.is_finite(),
        "invalid flag transform"
    );
    let base = Mat4::from_translation(anchor) * Mat4::from_rotation_y(yaw);
    let rest: Vec<Vec3> = (0..=(NY * STRIDE + NX))
        .map(|i| {
            let u = (i % STRIDE) as f32 / NX as f32;
            let v = (i / STRIDE) as f32 / NY as f32;
            if pole {
                let notch = (1.0 - (2.0 * v - 1.0).abs()) * 0.077 * u * u;
                Vec3::new(
                    (u - notch) * size[0],
                    pole_h - 0.10 - size[1] * (v * (1.0 - 0.12 * u) + 0.22 * u * u),
                    0.0,
                )
            } else {
                Vec3::new((u - 0.5) * size[0], -v * size[1], 0.0)
            }
        })
        .collect();
    let material = Material {
        base: {
            let c = desc
                .color_srgb
                .map(|v| (v.clamp(0.0, 1.0) as f32).powf(2.2));
            [c[0], c[1], c[2], 1.0]
        },
        roughness: 0.88,
        double_sided: true,
        wind_sway: match (desc.motion, pole) {
            (FlagMotion::Cloth, _) => WindSway::None,
            (_, true) => WindSway::FlagCloth,
            (_, false) => WindSway::HangingCloth,
        },
        ..Default::default()
    };
    if pole {
        shapes.push(pole_shape(&desc.id, anchor, pole_h));
    }
    let mesh = Arc::new(flag_mesh(&rest, pole, &material));
    let [min, max] = mesh.bounds;
    let index = shapes.len();
    shapes.push(Shape {
        placement: Placement {
            mesh: Some(Arc::clone(&mesh)),
            model: base,
            ..Default::default()
        },
        min,
        max,
        color: [1.0; 4],
        cell: None,
        object: Some(desc.id.clone()),
    });
    Ok((desc.motion == FlagMotion::Cloth)
        .then(|| ClothFlag::new(index, base, pole, rest, material, mesh)))
}

fn flag_mesh(positions: &[Vec3], pole: bool, material: &Material) -> Mesh {
    let vertices = positions
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let (x, y) = (i % STRIDE, i / STRIDE);
            let u = x as f32 / NX as f32;
            let v = y as f32 / NY as f32;
            let dx = positions[y * STRIDE + (x + 1).min(NX)]
                - positions[y * STRIDE + x.saturating_sub(1)];
            let dy = positions[(y + 1).min(NY) * STRIDE + x]
                - positions[y.saturating_sub(1) * STRIDE + x];
            let t = dx.normalize_or(Vec3::X);
            Vertex {
                position: p.to_array(),
                normal: dx.cross(dy).normalize_or(Vec3::NEG_Z).to_array(),
                tangent: [t.x, t.y, t.z, 1.0],
                uv: [u, v],
                uv1: if pole { [u, v] } else { [v, u] },
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
            }
        })
        .collect();
    let mut indices = Vec::with_capacity(NX * NY * 6);
    for y in 0..NY {
        for x in 0..NX {
            let a = (y * STRIDE + x) as u32;
            let c = a + STRIDE as u32;
            indices.extend([a, a + 1, c, a + 1, c + 1, c]);
        }
    }
    let mut parts = vec![Part {
        weather_masks: None,
        vertices,
        indices,
        material: material.clone(),
    }];
    let bounds = normalize_positions(&mut parts);
    Mesh {
        rig: None,
        parts,
        bounds,
        ..Default::default()
    }
}

#[derive(Clone)]
pub(crate) struct ClothFlag {
    index: usize,
    base: Mat4,
    pole: bool,
    rest: Vec<Vec3>,
    edges: Vec<(usize, usize, f32)>,
    material: Material,
    rest_mesh: Arc<Mesh>,
}

impl ClothFlag {
    fn new(
        index: usize,
        base: Mat4,
        pole: bool,
        rest: Vec<Vec3>,
        material: Material,
        rest_mesh: Arc<Mesh>,
    ) -> Self {
        let mut edges = Vec::new();
        for y in 0..=NY {
            for x in 0..=NX {
                let a = y * STRIDE + x;
                for (b_x, b_y) in [(x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                    if b_x <= NX && b_y <= NY {
                        let b = b_y * STRIDE + b_x;
                        edges.push((a, b, rest[a].distance(rest[b])));
                    }
                }
            }
        }
        Self {
            index,
            base,
            pole,
            rest,
            edges,
            material,
            rest_mesh,
        }
    }

    fn pinned(&self, i: usize) -> bool {
        if self.pole {
            i % STRIDE == 0
        } else {
            i < STRIDE
        }
    }

    const STEPS_PER_SECOND: u32 = 120;

    fn evaluate(&self, wind: &WindField, t: f64) -> Vec<Vec3> {
        // Zero initial velocity at t - 1 s; sample the absolute wind time at each
        // step endpoint through t, including negative times near the timeline start.
        let mut points = self.rest.clone();
        let mut prev = self.rest.clone();
        let inverse = self.base.inverse();
        for remaining in (0..Self::STEPS_PER_SECOND).rev() {
            let sample_t = t - f64::from(remaining) / f64::from(Self::STEPS_PER_SECOND);
            self.step(&mut points, &mut prev, inverse, wind, sample_t);
        }
        points
    }

    fn step(
        &self,
        points: &mut [Vec3],
        prev: &mut [Vec3],
        inverse: Mat4,
        wind: &WindField,
        t: f64,
    ) {
        let dt = 1.0 / Self::STEPS_PER_SECOND as f32;
        for i in 0..points.len() {
            if self.pinned(i) {
                continue;
            }
            let p = points[i];
            let w = wind.sample(self.base.transform_point3(p), t).velocity;
            let w = inverse.transform_vector3(w);
            let ambient = Vec3::new(
                w.x,
                w.y - 1.5,
                w.z + w.length() * 0.12 * (t as f32 * 2.0).sin(),
            );
            points[i] += (p - prev[i]) * 0.98 + ambient * (dt * dt);
            prev[i] = p;
        }
        for _ in 0..4 {
            for &(a, b, length) in &self.edges {
                let d = points[b] - points[a];
                let correction = d * (1.0 - length / d.length().max(1e-6));
                match (self.pinned(a), self.pinned(b)) {
                    (true, true) => {}
                    (true, false) => points[b] -= correction,
                    (false, true) => points[a] += correction,
                    (false, false) => {
                        points[a] += correction * 0.5;
                        points[b] -= correction * 0.5;
                    }
                }
            }
        }
    }

    pub(crate) fn animate(&self, shapes: &mut [Shape], wind: &WindField, t: f32) {
        let Some(s) = shapes.get_mut(self.index) else {
            return;
        };
        let mesh = if wind.is_calm() || !t.is_finite() {
            Arc::clone(&self.rest_mesh)
        } else {
            let points = self.evaluate(wind, f64::from(t));
            Arc::new(flag_mesh(&points, self.pole, &self.material))
        };
        [s.min, s.max] = mesh.bounds;
        s.placement.mesh = Some(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_rotor() -> WindRotor {
        serde_json::from_value(serde_json::json!({
            "node": "mill", "pivot": [0.5, 1.5, 2.0], "split_plane_z_tol_m": 0.1,
            "rpm_per_m_s": 1.65, "cut_in_m_s": 1.0, "max_rpm": 12.0
        }))
        .unwrap()
    }

    #[test]
    fn wind_rotor_node_seeks_without_replacing_mesh() {
        let base = Mat4::from_translation(Vec3::new(12.0, 8.0, -1.0))
            * Mat4::from_rotation_y(0.4)
            * Mat4::from_scale(Vec3::splat(2.0));
        let v = |position| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0; 2],
            uv1: [0.0; 2],
            tangent: [1.0, 0.0, 0.0, 1.0],
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        let bounds = [[0.0; 3], [2.0; 3]];
        let mesh = Mesh {
            rig: None,
            bounds,
            parts: vec![Part {
                weather_masks: Some((0..6).map(|r| [r, 0, 0, 0]).collect()),
                vertices: vec![
                    v([0.0, 0.0, 0.0]),
                    v([1.0, 0.0, 0.0]),
                    v([0.0, 1.0, 0.0]),
                    v([0.0, 0.0, 1.0]),
                    v([1.0, 0.0, 1.0]),
                    v([0.0, 1.0, 1.0]),
                ],
                indices: vec![0, 1, 2, 3, 4, 5],
                material: Material::default(),
            }],
            ..Default::default()
        };
        let mut shapes = vec![Shape {
            placement: Placement {
                mesh: Some(Arc::new(mesh)),
                model: base,
                ..Default::default()
            },
            min: bounds[0],
            max: bounds[1],
            color: [1.0; 4],
            cell: None,
            object: Some("mill".into()),
        }];
        let (body, rotor) = install_rotor(&mut shapes, load_rotor()).unwrap();
        assert_eq!(body, 0);
        assert_eq!(shapes[1].object.as_deref(), Some("mill.rotor"));
        let body_mesh = shapes[0].placement.mesh.clone().unwrap();
        let sail_mesh = shapes[1].placement.mesh.clone().unwrap();
        assert_eq!(body_mesh.parts[0].indices.len(), 3);
        assert_eq!(sail_mesh.parts[0].indices.len(), 3);
        assert_eq!(body_mesh.parts[0].weather_masks.as_deref(), Some(&[[0, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0]][..]));
        assert_eq!(sail_mesh.parts[0].weather_masks.as_deref(), Some(&[[3, 0, 0, 0], [4, 0, 0, 0], [5, 0, 0, 0]][..]));
        assert!(
            body_mesh.parts[0]
                .vertices
                .iter()
                .all(|v| v.position[2] == 0.0)
        );
        assert!(
            sail_mesh.parts[0]
                .vertices
                .iter()
                .all(|v| v.position[2] == 1.0)
        );

        let wind = WindField {
            speed_m_s: 5.0,
            ..WindField::calm()
        };
        let p = Vec3::from(rotor.rotor.pivot);
        let expected = base
            * Mat4::from_translation(p)
            * Mat4::from_rotation_z(158.4_f32.to_radians())
            * Mat4::from_translation(-p);
        rotor.animate(&mut shapes, &wind, 4.0);
        let direct = shapes[1].placement.model;
        assert!(direct.abs_diff_eq(expected, 1e-5));
        assert!(
            direct
                .transform_point3(p)
                .abs_diff_eq(base.transform_point3(p), 1e-5)
        );
        let gust = WindField {
            gust_strength: 0.35,
            ..wind
        };
        rotor.animate(&mut shapes, &gust, 4.0);
        let direct_gust = shapes[1].placement.model;
        for t in [1.0, 9.0, 0.0, -2.0, 3.97, 4.0] {
            rotor.animate(&mut shapes, &gust, t);
        }
        assert_eq!(shapes[1].placement.model, direct_gust);
        assert_eq!(shapes[0].placement.model, base);
        assert!(Arc::ptr_eq(
            shapes[0].placement.mesh.as_ref().unwrap(),
            &body_mesh
        ));
        assert!(Arc::ptr_eq(
            shapes[1].placement.mesh.as_ref().unwrap(),
            &sail_mesh
        ));
        assert_eq!([shapes[1].min, shapes[1].max], bounds);
        rotor.animate(&mut shapes, &WindField::calm(), 4.0);
        assert_eq!(shapes[1].placement.model, base);
        shapes.swap(0, 1);
        rotor.animate(&mut shapes, &wind, 4.0);
        assert!(shapes.iter().all(|s| s.placement.model == base));
    }

    #[test]
    fn wind_flag_toggle_preserves_rest_and_pins_the_hoist() {
        let mut desc: WindFlagDesc = serde_json::from_value(serde_json::json!({
            "id": "flag", "at_m": [1.0, 2.0, 3.0]
        }))
        .unwrap();
        let mut shader = Vec::new();
        assert!(add_flag(&mut shader, &desc).unwrap().is_none());
        let shader_mesh = shader[1].placement.mesh.as_ref().unwrap();
        assert_eq!(shader_mesh.parts[0].material.wind_sway, WindSway::FlagCloth);
        for v in shader_mesh.parts[0].vertices.iter().step_by(STRIDE) {
            assert_eq!(v.uv1[0], 0.0);
            assert_eq!(v.position[0], 0.0);
        }

        let mut cloth = Vec::new();
        desc.motion = FlagMotion::Cloth;
        let sim = add_flag(&mut cloth, &desc).unwrap().unwrap();
        let rest_mesh = cloth[1].placement.mesh.clone().unwrap();
        assert_eq!(rest_mesh.parts[0].material.wind_sway, WindSway::None);
        assert_eq!(rest_mesh.bounds, shader_mesh.bounds);
        assert!(
            rest_mesh.parts[0]
                .vertices
                .iter()
                .zip(&shader_mesh.parts[0].vertices)
                .all(|(a, b)| a.position == b.position)
        );
        let wind = WindField {
            dir_deg: 90.0,
            speed_m_s: 5.0,
            ..WindField::calm()
        };
        sim.animate(&mut cloth, &wind, 0.25);
        let points = sim.evaluate(&wind, 0.25);
        assert!(points.iter().all(|p| p.is_finite()));
        assert!(points[NX].distance(sim.rest[NX]) > 0.01);
        for (i, p) in points.iter().enumerate() {
            if sim.pinned(i) {
                assert_eq!(*p, sim.rest[i]);
            }
        }
        assert!(!Arc::ptr_eq(
            cloth[1].placement.mesh.as_ref().unwrap(),
            &rest_mesh
        ));
        sim.animate(&mut cloth, &WindField::calm(), 0.5);
        assert!(Arc::ptr_eq(
            cloth[1].placement.mesh.as_ref().unwrap(),
            &rest_mesh
        ));
        assert_eq!(
            cloth[1].placement.mesh.as_ref().unwrap().bounds,
            rest_mesh.bounds
        );
    }

    #[test]
    fn wind_cloth_resident_seek_matches_cold_world_exactly() -> anyhow::Result<()> {
        use crate::outdoor_world::{RivervaleWorld, TimeOfDay};

        let desc = serde_json::from_value(serde_json::json!({
            "schema": "agf-world/0.1",
            "id": "cloth-seek",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 17, "base_height_m": 15,
                        "noise": [], "water_level_m": 5},
            "flags": [
                {"id": "pole", "at_m": [1.0, 2.0, 3.0], "motion": "cloth"},
                {"id": "banner", "at_m": [4.0, 5.0, 6.0], "kind": "banner", "motion": "cloth"}
            ]
        }))?;
        let cold_world = || -> anyhow::Result<RivervaleWorld> {
            let mut diagnostics = Vec::new();
            let look = crate::world_builder::resolve_world_look(
                &desc,
                std::path::Path::new("."),
                TimeOfDay::Daylight,
                &mut diagnostics,
            )?;
            let wind = WindField {
                dir_deg: 76.0,
                speed_m_s: 5.0,
                gust_strength: 0.6,
                turbulence: 0.4,
                seed: 17,
                ..WindField::calm()
            };
            let mut world = RivervaleWorld::bare(
                agf_render::OutdoorScene {
                    wind: Some(wind),
                    ..Default::default()
                },
                [-8.0, -8.0, 8.0, 8.0],
                TimeOfDay::Daylight,
                look,
            );
            install(&mut world, None, &desc.flags, &mut diagnostics);
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
            assert_eq!(world.cloth_flags.len(), 2);
            Ok(world)
        };

        let t2 = 4.375;
        let mut cold = cold_world()?;
        let rest = Arc::clone(&cold.scene.shapes);
        cold.animate(t2);
        // Use the same world animation call as the resident renderer, without GPU readback.
        for t1 in [4.0, 9.0, 0.0, t2] {
            let mut resident = cold_world()?;
            resident.animate(t1);
            resident.animate(t2);
            for flag in &resident.cloth_flags {
                let actual = &resident.scene.shapes[flag.index];
                let direct = &cold.scene.shapes[flag.index];
                let mesh = |s: &Shape| Arc::clone(s.placement.mesh.as_ref().unwrap());
                assert_eq!(
                    [actual.min, actual.max],
                    [direct.min, direct.max],
                    "t1={t1}"
                );
                assert_eq!(
                    crate::cache_check::diff_mesh("seek", &mesh(actual), &mesh(direct)),
                    None,
                    "t1={t1}, flag={:?}",
                    actual.object,
                );
                assert_ne!(
                    crate::cache_check::diff_mesh("rest", &mesh(direct), &mesh(&rest[flag.index])),
                    None,
                    "direct seek must deform the flag rather than return the rest pose",
                );
            }
        }
        Ok(())
    }
}
