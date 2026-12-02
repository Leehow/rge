//! Pure CPU impostor bake stage crate (WBC slice 5, docs/research/wbc-stage-keys.md §3).
//!
//! No file IO, no environment reads and no process-global state (enforced by `clippy.toml` +
//! `forbid(unsafe_code)`). Depends only on `agf-geom` in the workspace. `agf-assets` re-exports
//! the bake API and keeps the disk cache.
#![forbid(unsafe_code)]

mod raster;
pub mod stage;

pub use raster::{
    BAKE_VERSION, ImpostorAtlas, ImpostorSettings, TopView, bake, bake_key, decode_atlas,
    encode_atlas, frame_basis, frame_dir, hemi_oct_decode, hemi_oct_encode, hue_jitter,
    impostor_mesh, top_view,
};
pub use stage::{ImpostorBakeInput, ImpostorBakeOutput, run_impostor_bake};

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::mesh::{Image, Material, Mesh, Part, Vertex};
    use std::sync::Arc;

    fn triangle() -> Mesh {
        let vertex = |position: [f32; 3], uv: [f32; 2]| Vertex {
            tangent: [1., 0., 0., 1.],
            position,
            normal: [0., 1., 0.],
            uv,
            uv1: [1.0, 70.0],
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        };
        Mesh {
            rig: None,
            bounds: [[-1.0, 0.0, -1.0], [1.0, 4.0, 1.0]],
            parts: vec![Part {
                weather_masks: None,
                vertices: vec![
                    vertex([0.2, 0.05, 0.45], [0.0, 0.0]),
                    vertex([0.8, 0.08, 0.55], [1.0, 0.0]),
                    vertex([0.5, 0.92, 0.4], [0.5, 1.0]),
                ],
                indices: vec![0, 1, 2],
                material: Material {
                    texture: Some(Arc::new(Image {
                        width: 2,
                        height: 2,
                        rgba: vec![
                            40, 120, 50, 255, 46, 130, 54, 255, 30, 90, 40, 255, 36, 100, 44, 220,
                        ],
                    })),
                    base: [0.75, 0.85, 0.65, 1.0],
                    cutoff: 0.2,
                    double_sided: true,
                    foliage: true,
                    ..Default::default()
                },
            }],
            ..Default::default()
        }
    }

    fn bits(out: &ImpostorBakeOutput) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(out.key.as_bytes());
        bytes.extend(out.atlas.center.iter().flat_map(|v| v.to_le_bytes()));
        bytes.extend(out.atlas.radius.to_le_bytes());
        bytes.extend(out.atlas.settings.frames.to_le_bytes());
        bytes.extend(out.atlas.settings.frame_px.to_le_bytes());
        bytes.extend(&out.atlas.albedo.rgba);
        bytes.extend(&out.atlas.normal_depth.rgba);
        bytes
    }

    /// D6: the same input computed once on each of two threads is bit-identical, including
    /// after a serde round-trip (no closures, no hidden cache).
    #[test]
    fn same_input_on_two_threads_is_bit_identical() {
        let input = ImpostorBakeInput {
            mesh: triangle(),
            settings: ImpostorSettings { frames: 2, frame_px: 8 },
        };
        let json = serde_json::to_string(&input).unwrap();
        let roundtrip: ImpostorBakeInput = serde_json::from_str(&json).unwrap();
        let (a, b) = std::thread::scope(|scope| {
            let t1 = scope.spawn(|| run_impostor_bake(&input));
            let t2 = scope.spawn(|| run_impostor_bake(&roundtrip));
            (t1.join().unwrap(), t2.join().unwrap())
        });
        assert!(a.atlas.albedo.rgba.iter().any(|&c| c > 0));
        assert_eq!(bits(&a), bits(&b));
        let mesh = impostor_mesh(&a.atlas, input.mesh.bounds).unwrap();
        assert_eq!(mesh.bounds, input.mesh.bounds);
        assert_eq!(mesh.parts[0].material.impostor, 2);
    }
}
