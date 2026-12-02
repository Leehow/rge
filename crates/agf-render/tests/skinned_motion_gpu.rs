#![cfg(feature = "gpu-tests")]
//! P-10 skinned motion vectors (ADR-026): a two-bone strip whose right half follows an animated
//! joint; the motion target must be non-zero on the moving half and zero (but written) on the
//! static half, and zero everywhere when the time does not change.
use agf_core::{
    Mode, Placement, Scene, Shape,
    animation::{Clip, Curve, Interpolation, Playback, Property},
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Material, Mesh, Part, Vertex},
};
use agf_render::{Graphics, Renderer};
use glam::{Vec3, Vec4};
use std::sync::Arc;

const SIZE: [u32; 2] = [256, 256];

fn strip() -> Mesh {
    let mut rig = agf_core::synthetic_rig::from_joints(&[(None, Vec3::ZERO), (Some(0), Vec3::new(0.5, 0.5, 0.5))]);
    rig.clips.push(Clip {
        name: "lift".into(),
        duration: 1.0,
        curves: vec![Curve {
            node: 1,
            property: Property::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![Vec4::new(0.5, 0.5, 0.5, 0.0), Vec4::new(0.5, 0.9, 0.5, 0.0)],
        }],
    });
    let v = |x: f32, y: f32, joint: u16| Vertex {
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1: [0.0; 2],
        joints: [joint, 0, 0, 0],
        weights: [1.0, 0.0, 0.0, 0.0],
        position: [x, y, 0.5],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0; 2],
    };
    // Palette entry 0 is the identity; bindings start at 1 (root = 1, animated = 2).
    let vertices = vec![v(0.0, 0.2, 1), v(0.45, 0.2, 1), v(0.45, 0.6, 1), v(0.0, 0.6, 1), v(0.55, 0.2, 2), v(1.0, 0.2, 2), v(1.0, 0.6, 2), v(0.55, 0.6, 2)];
    let indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
    let material = Material { metallic: 0.0, double_sided: true, ..Default::default() };
    Mesh { rig: Some(rig), parts: vec![Part { weather_masks: None, vertices, indices, material }], bounds: [[0.0; 3], [1.0; 3]], ..Default::default() }
}

#[test]
fn skinned_motion_vectors_move_with_the_bone_and_stay_zero_on_static_parts() -> anyhow::Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(gpu) = Graphics::connect(&instance, None) else {
        eprintln!("GPU unavailable: skipped");
        return Ok(());
    };
    let mut r = Renderer::new(gpu, SIZE, None)?;
    r.motion_vectors = true;
    let mesh = Arc::new(strip());
    let scene = Scene {
        bounds: [-5.0, -5.0, 5.0, 5.0],
        visibility: None,
        shapes: Arc::from([Shape {
            placement: Placement { mesh: Some(mesh.clone()), playback: Some(Playback { clip: 0, speed: 1.0, looping: false, start: 0.0 }), ..Default::default() },
            min: [0.0; 3],
            max: [1.0; 3],
            color: [1.0; 4],
            object: None,
            cell: None,
        }]),
    };
    let cam = Pose {
        projection: Projection::Perspective,
        focus: Focus { u: 0.5, v: 0.5, h: 0.5 },
        distance: 2.0,
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        ortho_height: 2.0,
        fov_y_rad: 0.9,
        near: 0.1,
        far: 50.0,
        controls: Controls { min_distance: 0.1, max_distance: 50.0, min_ortho_height: 0.5, max_ortho_height: 50.0, min_pitch_rad: -1.5, max_pitch_rad: 1.5 },
    }
    .camera(Mode::Diorama, SIZE);
    let mut frame = |t: f32| -> anyhow::Result<([u32; 2], Vec<[f32; 4]>)> {
        r.time_seconds = t;
        r.camera = Some(cam);
        let sub = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(sub)?;
        r.capture_motion()?.ok_or_else(|| anyhow::anyhow!("motion target not written"))
    };
    let at = |m: &([u32; 2], Vec<[f32; 4]>), p: Vec3| {
        let px = cam.project(p.to_array());
        m.1[(px[1] as u32 * m.0[0] + px[0] as u32) as usize]
    };
    frame(0.2)?;
    let m = frame(0.5)?;
    let still = at(&m, Vec3::new(0.2, 0.4, 0.5));
    // The animated half rose by 0.12 between the frames; sample where it is now.
    let moving = at(&m, Vec3::new(0.8, 0.4 + 0.12, 0.5));
    eprintln!("static {still:?} moving {moving:?}");
    assert_eq!(still[2], 1.0, "static skinned part must be written");
    assert!(still[0].abs() < 1e-4 && still[1].abs() < 1e-4, "static part moved: {still:?}");
    assert_eq!(moving[2], 1.0);
    // Upward motion is negative v (uv y grows downward), about 0.12 m over a ~1.8 m view.
    assert!(moving[1] < -0.02 && moving[0].abs() < 0.01, "moving part: {moving:?}");
    // Background is unwritten.
    assert_eq!(m.1[0][2], 0.0);
    // Redrawing the same time gives no motion anywhere.
    let same = frame(0.5)?;
    let moving = at(&same, Vec3::new(0.8, 0.52, 0.5));
    assert!(moving[1].abs() < 1e-4, "same-time redraw must not move: {moving:?}");
    Ok(())
}
