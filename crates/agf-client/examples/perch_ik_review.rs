//! Asset-independent GPU review of the opt-in perch IK primitive.
//! Usage: cargo run -p agf-client --features review --example perch_ik_review -- OUT amax

use agf_core::{
    Mode, Placement, Scene, Shape,
    animation::{Node, Rig, Trs},
    camera::{Controls, Focus, Pose as CameraPose, Projection},
    two_bone_ik,
};
use agf_render::{Environment, Graphics, Renderer};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Quat, Vec3};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder};

const SIZE: [u32; 2] = [640, 480];
const TARGET: Vec3 = Vec3::new(0.7, 0.16, 0.0);

fn fixture() -> Rig {
    let nodes = [
        (Vec3::new(0.0, 1.65, 0.0), Quat::IDENTITY),
        (Vec3::new(-0.7, -0.6, 0.0), Quat::from_rotation_z(0.95)),
        (Vec3::NEG_Y, Quat::IDENTITY),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (t, r))| Node {
        name: i.to_string(),
        parent: i.checked_sub(1),
        local: Trs { t, r, s: Vec3::ONE }.matrix(),
        translation: t,
        rotation: r,
        scale: Vec3::ONE,
    })
    .collect();
    Rig {
        nodes,
        order: vec![0, 1, 2],
        skinned: false,
        bindings: vec![],
        clips: vec![],
        normalize: Mat4::IDENTITY,
        denormalize: Mat4::IDENTITY,
        driver: None,
        soft: None,
    }
}

fn block(model: Mat4, color: [f32; 4]) -> Shape {
    Shape {
        placement: Placement {
            model,
            ..Default::default()
        },
        min: [0.; 3],
        max: [1.; 3],
        color,
        object: None,
        cell: None,
    }
}

fn span(a: Vec3, b: Vec3, width: f32, color: [f32; 4]) -> Shape {
    let d = b - a;
    block(
        Mat4::from_translation(a)
            * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, d.normalize()))
            * Mat4::from_scale(Vec3::new(width, d.length(), width))
            * Mat4::from_translation(Vec3::new(-0.5, 0.0, -0.5)),
        color,
    )
}

fn frame(renderer: &mut Renderer, [root, knee, tip]: [Vec3; 3]) -> Result<RgbImage> {
    let marker = |center, size, color| {
        block(
            Mat4::from_translation(center - Vec3::splat(size * 0.5))
                * Mat4::from_scale(Vec3::splat(size)),
            color,
        )
    };
    let scene = Scene {
        bounds: [-2.0, -1.0, 2.0, 1.0],
        shapes: vec![
            block(
                Mat4::from_translation(Vec3::new(-1.6, -0.16, -0.45))
                    * Mat4::from_scale(Vec3::new(3.2, 0.16, 0.9)),
                [0.33, 0.37, 0.41, 1.0],
            ),
            span(root, knee, 0.13, [0.12, 0.65, 0.95, 1.0]),
            span(knee, tip, 0.11, [0.10, 0.41, 0.85, 1.0]),
            marker(root, 0.16, [0.16, 0.6, 0.8, 1.0]),
            marker(knee, 0.15, [0.16, 0.6, 0.8, 1.0]),
            marker(tip, 0.12, [0.98, 0.43, 0.1, 1.0]),
            marker(TARGET - 0.11 * Vec3::Y, 0.1, [0.14, 0.92, 0.30, 1.0]),
        ]
        .into(),
        ..Scene::empty()
    };
    let stamp = renderer.draw(
        &scene,
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        false,
        None,
        None,
    )?;
    renderer.gpu.wait(stamp)?;
    let cap = renderer.capture()?;
    ensure!(cap.size == SIZE, "unexpected capture size");
    Ok(RgbImage::from_fn(SIZE[0], SIZE[1], |x, y| {
        // Capture strips wgpu row padding before returning pixels.
        let i = ((y * cap.size[0] + x) * 4) as usize;
        Rgb([cap.pixels[i], cap.pixels[i + 1], cap.pixels[i + 2]])
    }))
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let out = args.next().context("expected output directory")?;
    let host = args.next().context("expected compute host label")?;
    let host = host.to_str().context("non-UTF8 compute host label")?;
    ensure!(
        matches!(host, "amax" | "leehowpc" | "local"),
        "unknown compute host label"
    );
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out)?;

    let rig = fixture();
    let pose = rig.rest_pose();
    let points = |pose: &agf_core::animation::Pose| -> [Vec3; 3] {
        let world = rig.world(pose);
        std::array::from_fn(|i| world[i].w_axis.truncate())
    };
    let off = points(&pose);
    let mut enabled = pose;
    ensure!(
        two_bone_ik::solve(
            &rig,
            &mut enabled,
            [0, 1, 2],
            TARGET,
            Some((-Vec3::X, 1.0)),
            1.0
        ),
        "IK rejected fixture"
    );
    let on = points(&enabled);
    let off_error = off[2].distance(TARGET);
    let on_error = on[2].distance(TARGET);
    ensure!(
        off_error > 0.1 && on_error < 2e-5,
        "fixture must visibly land on target"
    );

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).context("GPU unavailable")?;
    let adapter = gpu.adapter.get_info();
    let mut renderer = Renderer::new(gpu, SIZE, None)?;
    renderer.clear_rgba = [0.13, 0.16, 0.20, 1.0];
    renderer.environment = Some(Environment {
        azimuth: 0.72,
        elevation: -0.72,
        illuminance: 24_000.0,
        ambient: 90.0,
        shadows: false,
    });
    renderer.camera = Some(
        CameraPose {
            projection: Projection::Orthographic,
            focus: Focus {
                u: 0.0,
                v: 0.0,
                h: 0.8,
            },
            distance: 6.0,
            yaw_rad: 0.0,
            pitch_rad: -0.17,
            ortho_height: 2.6,
            fov_y_rad: 0.7,
            near: 0.1,
            far: 20.0,
            controls: Controls {
                min_distance: 0.1,
                max_distance: 10.0,
                min_ortho_height: 0.1,
                max_ortho_height: 10.0,
                min_pitch_rad: -1.4,
                max_pitch_rad: 1.4,
            },
        }
        .camera(Mode::Diorama, SIZE),
    );

    let off_jpg = frame(&mut renderer, off)?;
    let on_jpg = frame(&mut renderer, on)?;
    let changed = off_jpg
        .pixels()
        .zip(on_jpg.pixels())
        .filter(|(a, b)| a != b)
        .count();
    ensure!(changed > 0, "the GPU frames are identical");
    let mut sheet = RgbImage::new(2 * SIZE[0] + 8, SIZE[1]);
    image::imageops::replace(&mut sheet, &off_jpg, 0, 0);
    image::imageops::replace(&mut sheet, &on_jpg, i64::from(SIZE[0] + 8), 0);

    // Read the runtime source stamp so an incremental example build cannot reuse an old one.
    let commit = std::env::var("AGF_BUILD_COMMIT").unwrap_or_else(|_| "unknown".to_owned());
    let backend = format!("{:?}", adapter.backend).to_lowercase();
    ensure!(
        host != "amax" || backend == "vulkan",
        "amax evidence must use Vulkan"
    );
    let stamp = format!("{commit}-{host}-{backend}");
    for (label, image) in [
        ("off", off_jpg),
        ("on", on_jpg),
        ("off-left-on-right", sheet),
    ] {
        let path = out.join(format!("stance-{label}-{stamp}.jpg"));
        JpegEncoder::new_with_quality(std::fs::File::create(path)?, 88).encode_image(&image)?;
    }
    let metrics = serde_json::json!({
        "commit": commit, "host": host, "backend": backend, "adapter": adapter.name,
        "off_error": off_error, "on_error": on_error, "changed_pixels": changed, "size": SIZE,
    });
    std::fs::write(
        out.join("metrics.json"),
        serde_json::to_vec_pretty(&metrics)?,
    )?;
    println!("{metrics}");
    Ok(())
}
