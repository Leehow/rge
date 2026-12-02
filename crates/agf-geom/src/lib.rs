//! Pure geometry data shared by the world-build stages (WBC slice 1, docs/research/wbc-stage-keys.md).
//!
//! Everything here was moved unchanged from `agf-core` (`mesh`, `animation`) and `agf-assets`
//! (`terrain_gen::Heightfield`, `scatter::{BuildingAnchor, Obstacle, Polyline}`); the old paths
//! re-export these items. The crate does no file IO, reads no environment and keeps no
//! process-global state (enforced by `clippy.toml` + `forbid(unsafe_code)`), so every output is a
//! function of its inputs only.
#![forbid(unsafe_code)]

pub mod animation;
mod footprint;
mod heightfield;
pub mod mesh;
pub mod season;
pub mod weather;

pub use footprint::{BuildingAnchor, Obstacle, Polyline};
pub use heightfield::Heightfield;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_parts() -> Vec<mesh::Part> {
        let vertex = |p: [f32; 3], n: [f32; 3]| mesh::Vertex {
            tangent: [1., 0., 0., 1.],
            position: p,
            normal: n,
            uv: [p[0], p[2]],
            uv1: [0.; 2],
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        };
        vec![mesh::Part {
            weather_masks: None,
            vertices: vec![
                vertex([-3.5, 0.25, 7.0], [0., 1., 0.]),
                vertex([4.0, 9.75, -2.5], [0.3, 0.9, 0.1]),
                vertex([0.125, -1.0, 1.0], [0., 0., 1.]),
            ],
            indices: vec![0, 1, 2],
            material: mesh::Material::default(),
        }]
    }

    fn heightfield() -> Heightfield {
        let resolution = 33u32;
        let heights = (0..resolution * resolution)
            .map(|i| ((i % resolution) as f32 * 0.37).sin() * 4. + (i / resolution) as f32 * 0.11)
            .collect();
        Heightfield { resolution, size_m: 64., heights }
    }

    /// Bit pattern of everything the leaf computations produce for one fixed input.
    fn outputs() -> Vec<u32> {
        let mut parts = sample_parts();
        let bounds = mesh::normalize_positions(&mut parts);
        let mut bits: Vec<u32> = bounds.iter().flatten().map(|v| v.to_bits()).collect();
        for v in &parts[0].vertices {
            bits.extend(v.position.iter().chain(&v.normal).map(|x| x.to_bits()));
        }
        let h = heightfield();
        for (x, z) in [(-40., 3.), (0.5, -0.25), (17.3, 29.9)] {
            bits.push(h.height_at(x, z).to_bits());
            bits.extend(h.normal_at(x, z).map(f32::to_bits));
            bits.push(h.slope_deg_at(x, z).to_bits());
        }
        bits.extend(h.content_hash().bytes().map(u32::from));
        bits
    }

    /// D6: the same input computed once on each of two threads gives byte-identical outputs.
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(outputs);
            let b = s.spawn(outputs);
            (a.join().unwrap(), b.join().unwrap())
        });
        assert!(!a.is_empty());
        assert_eq!(a, b);
    }
}
