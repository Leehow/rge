//! Wildlife from the world file (`wildlife.flocks[]`): boid flocks drawn as instanced birds.
//!
//! The simulation is [`agf_core::flock`]; this module owns the three wing-pose meshes (shared,
//! so the renderer instances every bird of a pose in one draw) and writes the birds' transforms
//! into their shape slots on every `animate`.
use agf_assets::world::FlockDesc;
use agf_core::{
    Placement, Shape,
    flock::{Flock, FlockParams},
    mesh::{Material, Mesh, Part, Vertex},
};
use std::sync::{Arc, OnceLock};

/// One flock and the contiguous shape range its birds occupy.
#[derive(Clone)]
pub struct FlockView {
    pub id: String,
    pub flock: Flock,
    pub first_shape: usize,
}

fn vertex(p: [f32; 3], n: [f32; 3]) -> Vertex {
    Vertex { tangent: [1.0, 0.0, 0.0, 1.0], uv1: [0.0; 2], joints: [0; 4], weights: [1.0, 0.0, 0.0, 0.0], position: p, normal: n, uv: [0.0; 2] }
}

/// A unit-span bird (span along X, nose +Z) with the wings at `lift` (tip height / half span).
fn bird_mesh(lift: f32) -> Arc<Mesh> {
    let mut v = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let mut tri = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        let base = v.len() as u32;
        let (ab, ac) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let mut n = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
        n = n.map(|x| x / l);
        if n[1] < 0.0 {
            n = n.map(|x| -x);
        }
        v.extend([vertex(a, n), vertex(b, n), vertex(c, n)]);
        idx.extend([base, base + 1, base + 2]);
    };
    let tip_y = lift * 0.5;
    let elbow_y = lift * 0.25;
    for s in [-1.0f32, 1.0] {
        // Inner wing (root to elbow) and outer wing (elbow to swept tip).
        tri([0.0, 0.0, 0.12], [0.0, 0.0, -0.1], [s * 0.24, elbow_y, 0.04]);
        tri([s * 0.24, elbow_y, 0.04], [0.0, 0.0, -0.1], [s * 0.24, elbow_y, -0.06]);
        tri([s * 0.24, elbow_y, 0.04], [s * 0.24, elbow_y, -0.06], [s * 0.5, tip_y, -0.12]);
    }
    // Body and tail.
    tri([0.0, 0.02, 0.22], [-0.035, 0.0, -0.05], [0.035, 0.0, -0.05]);
    tri([-0.035, 0.0, -0.05], [0.035, 0.0, -0.05], [0.0, 0.0, -0.22]);
    let material = Material { base: [0.06, 0.06, 0.065, 1.0], roughness: 0.8, metallic: 0.0, double_sided: true, ..Material::default() };
    let mut parts = vec![Part { weather_masks: None, vertices: v, indices: idx, material }];
    // The renderer expects positions normalised to the bounds box.
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() })
}

/// Wings up, level, down (shared by every flock in the process).
pub fn bird_meshes() -> &'static [Arc<Mesh>; 3] {
    static M: OnceLock<[Arc<Mesh>; 3]> = OnceLock::new();
    M.get_or_init(|| [bird_mesh(0.55), bird_mesh(0.05), bird_mesh(-0.35)])
}

pub fn flock_params(d: &FlockDesc) -> FlockParams {
    FlockParams {
        count: d.count as usize,
        seed: d.seed,
        center: [d.center_m[0] as f32, d.center_m[1] as f32],
        radius: d.radius_m as f32,
        altitude: [d.altitude_m[0] as f32, d.altitude_m[1] as f32],
        speed: d.speed_mps as f32,
        span: d.span_m as f32,
    }
}

/// Shapes for a flock at its current state (one per bird, mesh = wing pose).
pub fn bird_shapes(f: &Flock, id: &str) -> Vec<Shape> {
    let meshes = bird_meshes();
    (0..f.birds.len())
        .map(|i| {
            let mesh = &meshes[f.pose(i)];
            let [min, max] = mesh.bounds;
            Shape {
                placement: Placement { mesh: Some(Arc::clone(mesh)), model: f.model(i), ..Default::default() },
                min,
                max,
                color: [1.0; 4],
                object: Some(format!("{id}#{i}")),
                cell: None,
            }
        })
        .collect()
}

/// Advance every flock to `t` and rewrite its birds' shapes in place.
pub fn animate(flocks: &mut [FlockView], shapes: &mut [Shape], t: f32) {
    let meshes = bird_meshes();
    for fv in flocks.iter_mut() {
        fv.flock.advance_to(t);
        for i in 0..fv.flock.birds.len() {
            if let Some(s) = shapes.get_mut(fv.first_shape + i) {
                s.placement.model = fv.flock.model(i);
                s.placement.mesh = Some(Arc::clone(&meshes[fv.flock.pose(i)]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birds_share_three_meshes_and_move() {
        let d: FlockDesc = serde_json::from_value(serde_json::json!({
            "id": "rooks", "count": 12, "center_m": [0, 0], "radius_m": 40, "altitude_m": [30, 40]
        }))
        .unwrap();
        let mut fv = FlockView { id: d.id.clone(), flock: Flock::new(flock_params(&d)), first_shape: 0 };
        let mut shapes = bird_shapes(&fv.flock, &fv.id);
        assert_eq!(shapes.len(), 12);
        let before = shapes[0].placement.model;
        animate(std::slice::from_mut(&mut fv), &mut shapes, 2.0);
        assert_ne!(before, shapes[0].placement.model);
        let mut ptrs: Vec<usize> = shapes.iter().map(|s| Arc::as_ptr(s.placement.mesh.as_ref().unwrap()) as usize).collect();
        ptrs.sort();
        ptrs.dedup();
        assert!(ptrs.len() <= 3, "instanced: at most one mesh per wing pose");
    }
}
