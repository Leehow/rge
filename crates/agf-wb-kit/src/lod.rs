//! Cheap distance LODs for imported meshes by vertex clustering.
//!
//! Vertices of each part are bucketed into a uniform grid (cell size in metres) and split by
//! normal hemisphere so thin walls and both sides of cards do not fuse. Each bucket keeps one of
//! its own vertices (the one closest to the bucket mean), so UVs, normals and tangents stay those
//! of a real surface point; triangles that collapse are dropped. The mesh bounds are unchanged,
//! so a LOD can be swapped in at the same placement. This is not quadric simplification: UV
//! seams can smear at the coarsest levels, which is acceptable at the distances LODs are used.
//!
//! Skinned meshes (ADR-026): buckets are further split by each vertex's dominant joint, so a
//! cluster never merges vertices bound to different bones (a wing membrane does not fuse with
//! the body), and the kept representative carries its own joint indices and weights unchanged.
//! The rig is shared by every level.
use agf_geom::mesh::{Mesh, Part};
use glam::Vec3;
use std::collections::HashMap;

fn triangles(mesh: &Mesh) -> usize {
    mesh.parts.iter().map(|p| p.indices.len() / 3).sum()
}

/// Cluster `mesh` with a grid of `cell_m` metres.
pub fn cluster(mesh: &Mesh, cell_m: f32) -> Mesh {
    let lo = Vec3::from(mesh.bounds[0]);
    let extent = (Vec3::from(mesh.bounds[1]) - lo).max(Vec3::splat(1e-6));
    let cells = (extent / cell_m.max(1e-4)).ceil().max(Vec3::ONE);
    let parts = mesh
        .parts
        .iter()
        .map(|part| {
            let rigged = mesh.rig.is_some();
            let key = |p: [f32; 3], n: [f32; 3], joints: [u16; 4], weights: [f32; 4]| {
                let c = (Vec3::from(p) * cells).floor().min(cells - 1.0).max(Vec3::ZERO);
                // Split by the dominant normal axis and its sign (6 buckets).
                let n = Vec3::from(n) * extent.recip();
                let a = n.abs();
                let axis = if a.x >= a.y && a.x >= a.z { 0 } else if a.y >= a.z { 1 } else { 2 };
                let sign = (n[axis] < 0.0) as u32;
                let bone = if rigged {
                    let k = (0..4).max_by(|a, b| weights[*a].total_cmp(&weights[*b])).unwrap_or(0);
                    u32::from(joints[k])
                } else {
                    0
                };
                (c.x as u32, c.y as u32, c.z as u32, axis as u32 * 2 + sign, bone)
            };
            let mut ids: HashMap<(u32, u32, u32, u32, u32), usize> = HashMap::new();
            let mut sums: Vec<(Vec3, u32)> = Vec::new();
            let mut of = Vec::with_capacity(part.vertices.len());
            for v in &part.vertices {
                let k = key(v.position, v.normal, v.joints, v.weights);
                let next = sums.len();
                let id = *ids.entry(k).or_insert(next);
                if id == next {
                    sums.push((Vec3::ZERO, 0));
                }
                sums[id].0 += Vec3::from(v.position);
                sums[id].1 += 1;
                of.push(id);
            }
            // Representative: the member closest to the bucket mean.
            let mut best: Vec<(f32, usize)> = vec![(f32::INFINITY, 0); sums.len()];
            for (i, v) in part.vertices.iter().enumerate() {
                let id = of[i];
                let mean = sums[id].0 / sums[id].1 as f32;
                let d = ((Vec3::from(v.position) - mean) * extent).length_squared();
                if d < best[id].0 {
                    best[id] = (d, i);
                }
            }
            let vertices = best.iter().map(|(_, i)| part.vertices[*i]).collect();
            let mut indices = Vec::with_capacity(part.indices.len());
            for tri in part.indices.as_chunks::<3>().0 {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| of[i as usize] as u32);
                if a != b && b != c && a != c {
                    indices.extend_from_slice(&[a, b, c]);
                }
            }
            Part {
                weather_masks: part
                    .weather_masks
                    .as_ref()
                    .map(|masks| best.iter().map(|(_, i)| masks[*i]).collect()),
                vertices,
                indices,
                material: part.material.clone(),
            }
        })
        .filter(|p| !p.indices.is_empty())
        .collect::<Vec<_>>();
    Mesh {
        rig: mesh.rig.clone(),
        parts,
        bounds: mesh.bounds,
        casts_shadow: mesh.casts_shadow,
        shadow_lod: mesh.shadow_lod,
        asset_category: mesh.asset_category,
    }
}

/// Coarsen `mesh` until it has at most `max_triangles` triangles (cell size grows by 1.5x per
/// step, starting at 1/64 of the largest extent). `None` for already-small meshes.
pub fn simplify_to(mesh: &Mesh, max_triangles: usize) -> Option<Mesh> {
    if triangles(mesh) <= max_triangles {
        return None;
    }
    let size = (Vec3::from(mesh.bounds[1]) - Vec3::from(mesh.bounds[0])).max_element();
    let mut cell = size / 64.0;
    for _ in 0..24 {
        let m = cluster(mesh, cell);
        if triangles(&m) <= max_triangles || m.parts.is_empty() {
            return Some(m);
        }
        cell *= 1.5;
    }
    Some(cluster(mesh, cell))
}

/// LOD chain `[original, ~1/4, ~1/16]` by triangle count (each level at least 64 triangles);
/// small meshes stay a single level. Rigged meshes keep their rig on every level.
pub fn chain(mesh: Mesh) -> Vec<Mesh> {
    let full = triangles(&mesh);
    if full <= 256 {
        return vec![mesh];
    }
    let Some(mid) = simplify_to(&mesh, (full / 4).max(64)) else { return vec![mesh] };
    match simplify_to(&mid, (full / 16).max(64)) {
        Some(far) => vec![mesh, mid, far],
        None => vec![mesh, mid],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::mesh::{Material, Vertex};

    /// A UV sphere in the unit cube, `n` x `n` segments, bounds 2 m.
    fn sphere(n: u32) -> Mesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for i in 0..=n {
            let th = std::f32::consts::PI * i as f32 / n as f32;
            for j in 0..=n {
                let ph = std::f32::consts::TAU * j as f32 / n as f32;
                let d = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
                vertices.push(Vertex {
                    position: (d * 0.5 + 0.5).to_array(),
                    normal: d.to_array(),
                    uv: [j as f32 / n as f32, i as f32 / n as f32],
                    tangent: [1., 0., 0., 1.],
                    uv1: [0.; 2],
                    joints: [0; 4],
                    weights: [1., 0., 0., 0.],
                });
            }
        }
        for i in 0..n {
            for j in 0..n {
                let a = i * (n + 1) + j;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        Mesh {
            rig: None,
            parts: vec![Part { weather_masks: None, vertices, indices, material: Material::default() }],
            bounds: [[-1.; 3], [1.; 3]],
            ..Default::default()
        }
    }

    #[test]
    fn clustering_reduces_triangles_and_keeps_bounds_and_surface_points() {
        let m = sphere(96);
        let bounds = m.bounds;
        let lods = chain(sphere(96));
        assert_eq!(lods.len(), 3);
        let t: Vec<usize> = lods.iter().map(triangles).collect();
        assert!(t[1] <= t[0] / 4 && t[2] <= t[0] / 16 && t[2] >= 64, "{t:?}");
        for l in &lods {
            assert_eq!(l.bounds, bounds);
            // Kept vertices are original surface points: still on the sphere.
            for v in &l.parts[0].vertices {
                let r = (Vec3::from(v.position) - 0.5).length();
                assert!((r - 0.5).abs() < 1e-4);
            }
            for tri in l.parts[0].indices.as_chunks::<3>().0 {
                assert!(tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2]);
            }
        }
    }


    #[test]
    fn small_meshes_are_not_reduced() {
        assert_eq!(chain(sphere(8)).len(), 1);
    }
}
