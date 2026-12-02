#![cfg(feature = "gpu-tests")]
use agf_core::{Camera, Mode, Scene, Shape};
use agf_render::{Graphics, Renderer};
use anyhow::Result;

#[test]
fn depth_order_and_instancing_match_reference() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut renderer = Renderer::new(gpu, [257, 193], None)?;
    assert!(renderer.capture().is_err());
    let size = renderer.size;
    let raised = Shape {
        placement: Default::default(),
        min: [2., 0.5, 2.],
        max: [6., 1.2, 6.],
        color: [1., 0., 0., 1.],
        object: Some("raised".into()),
        cell: None,
    };
    let ground = Shape {
        placement: Default::default(),
        min: [0., -0.5, 0.],
        max: [8., 0., 8.],
        color: [0., 0., 1., 1.],
        object: None,
        cell: Some([0, 0]),
    };
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 8., 8.],
        shapes: vec![raised, ground].into(),
    };
    for (mode, expected) in [
        (Mode::Map, [0, 0, 255, 255]),
        (Mode::Diorama, [188, 0, 0, 255]),
    ] {
        let [x, y] = Camera::fit(scene.bounds, size, mode)
            .project([4., 1.2, 4.])
            .map(|v| v as usize);
        let offset = (y * size[0] as usize + x) * 4;
        let viewport = [0, 0, size[0], size[1]];
        renderer.draw(&scene, mode, viewport, true, None, None)?;
        let reference = renderer.capture()?.pixels;
        for (&a, b) in reference[offset..offset + 4].iter().zip(expected) {
            assert!(a.abs_diff(b) <= 1, "{mode:?} observed {a}, expected {b}");
        }
        renderer.draw(&scene, mode, viewport, false, None, None)?;
        assert_eq!(renderer.capture()?.pixels, reference);
    }
    let last = renderer.submitted_frame().unwrap();
    assert_eq!(renderer.capture_frame(last)?.frame, last);
    renderer.resize([258, 193])?;
    assert!(renderer.capture_frame(last).is_err());
    assert!(renderer.capture().is_err());
    Ok(())
}

#[test]
fn sampled_rgba_texture_changes_pixels_and_mask_preserves_background() -> Result<()> {
    use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
    use std::sync::Arc;
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut renderer = Renderer::new(gpu, [129, 129], None)?;
    let vertices = [
        ([0., 0., 0.], [0., 0.]),
        ([0., 0., 1.], [0., 1.]),
        ([1., 0., 1.], [1., 1.]),
        ([1., 0., 0.], [1., 0.]),
    ]
    .map(|(position, uv)| Vertex {
        tangent: [1., 0., 0., 1.],
        uv1: [0.; 2],
        joints: [0; 4],
        weights: [1., 0., 0., 0.],
        position,
        normal: [0., 1., 0.],
        uv,
    });
    let image = Arc::new(Image {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 0, 0, 255, 0, 255],
    });
    let mesh = Mesh {
        rig: None,
        bounds: [[0.; 3], [1.; 3]],
        parts: vec![Part {
            weather_masks: None,
            vertices: vertices.to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
            material: Material {
                texture: Some(image),
                cutoff: 0.5,
                unlit: true,
                double_sided: true,
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let ground = Shape {
        placement: Default::default(),
        min: [0.; 3],
        max: [1., 0., 1.],
        color: [0., 0., 1., 1.],
        object: None,
        cell: None,
    };
    let mut overlay = ground.clone();
    overlay.color = [1.; 4];
    overlay.placement.mesh = Some(Arc::new(mesh));
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 1., 1.],
        shapes: vec![ground, overlay].into(),
    };
    renderer.draw(&scene, Mode::Map, [0, 0, 129, 129], true, None, None)?;
    let capture = renderer.capture()?;
    if let Some(path) = std::env::var_os("AGF_SAMPLER_ORACLE_CAPTURE") {
        capture.save(std::path::Path::new(&path))?;
    }
    let cam = Camera::fit(scene.bounds, [129, 129], Mode::Map);
    // Check one filtering model against the entire ramp. Vulkan permits
    // fixed-point subtexel coordinates: the measured Adreno reports eight
    // fractional bits. Truncating a 0.00356 texel fraction before sRGB
    // encoding gives red 0 at x=93, while continuous interpolation gives 12.
    // Both original sample positions and the per-channel tolerance are retained.
    let samples = [
        0.25, 0.40, 0.52, 0.55, 0.58, 0.62, 0.66, 0.70, 0.72, 0.74, 0.75, 0.77, 0.80, 0.83,
    ];
    let srgb = |v: f32| {
        ((if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }) * 255.)
            .round() as u8
    };
    let matches_ramp = |quantized: bool| {
        samples.iter().all(|&u| {
            let [x, y] = cam.project([u, 0., 0.5]).map(|p| p as usize);
            let actual_u = (x as f32 + 0.5 - 64.5) * 1.12 / 129. + 0.5;
            let texel = 2. * actual_u - 0.5;
            let coord = if quantized {
                (texel * 256.).floor() / 256.
            } else {
                texel
            };
            let green = (1. - (coord - 1.).abs()).clamp(0., 1.);
            let expected = if green < 0.5 {
                [0, 0, 255, 255]
            } else {
                [srgb(1. - green), srgb(green), 0, 255]
            };
            let i = 4 * (x + y * 129);
            capture.pixels[i..i + 4]
                .iter()
                .zip(expected)
                .all(|(observed, target)| observed.abs_diff(target) <= 5)
        })
    };
    assert!(
        matches_ramp(false) || matches_ramp(true),
        "RGBA ramp did not match continuous or eight-bit fixed-point interpolation; set AGF_SAMPLER_ORACLE_CAPTURE to retain the image"
    );
    let mesh = scene.shapes[1].placement.mesh.as_ref().unwrap();
    let old = renderer.mesh_handle(mesh)?;
    assert_eq!(renderer.mesh_part_count(old)?, 1);
    let empty = Scene {
        visibility: None,
        bounds: scene.bounds,
        shapes: Vec::new().into(),
    };
    renderer.draw(&empty, Mode::Map, [0, 0, 129, 129], true, None, None)?;
    assert!(renderer.mesh_part_count(old).is_err());
    renderer.draw(&scene, Mode::Map, [0, 0, 129, 129], true, None, None)?;
    let current = renderer.mesh_handle(mesh)?;
    assert_ne!(current, old);
    assert!(renderer.mesh_part_count(old).is_err());
    assert_eq!(renderer.mesh_part_count(current)?, 1);
    assert_eq!(renderer.capture()?.pixels, capture.pixels);
    let second = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut other = Renderer::new(second, [129, 129], None)?;
    other.draw(&scene, Mode::Map, [0, 0, 129, 129], true, None, None)?;
    assert!(
        other
            .mesh_part_count(old)
            .unwrap_err()
            .to_string()
            .contains("epoch")
    );
    Ok(())
}

#[test]
fn msaa_resolves_coverage_and_culling_matches_reference() -> Result<()> {
    use glam::{Mat4, Vec3};
    let shape = Shape {
        placement: agf_core::Placement {
            model: Mat4::from_rotation_y(0.43),
            ..Default::default()
        },
        min: [-0.39, 0., -0.23],
        max: [0.39, 0., 0.23],
        color: [1.; 4],
        object: None,
        cell: None,
    };
    let mut outside = shape.clone();
    outside.placement.model = Mat4::from_translation(Vec3::splat(2000.));
    let board = Scene {
        visibility: None,
        shapes: vec![shape, outside].into(),
        bounds: [-1., -1., 1., 1.],
    };
    let mut counts = Vec::new();
    for samples in [1, 4] {
        let gpu = Graphics::connect(
            &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
            None,
        )?;
        let mut r = Renderer::with_samples(gpu, [129, 129], None, samples)?;
        r.clear_rgba = [0., 0., 0., 1.];
        r.draw(&board, Mode::Map, [0, 0, 129, 129], true, None, None)?;
        let reference = r.capture()?.pixels;
        r.draw(&board, Mode::Map, [0, 0, 129, 129], false, None, None)?;
        assert_eq!(r.culled, 1);
        assert_eq!(r.capture()?.pixels, reference);
        counts.push(
            reference
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] > 0 && p[0] < 255)
                .count(),
        );
    }
    assert_eq!(counts[0], 0);
    assert!(counts[1] > 10);
    Ok(())
}

#[test]
fn shader_replacement_preserves_prior_gpu_frame_on_error() -> Result<()> {
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut r = Renderer::new(gpu, [65, 65], None)?;
    let scene = Scene {
        visibility: None,
        bounds: [0., 0., 1., 1.],
        shapes: vec![Shape {
            placement: Default::default(),
            min: [0.; 3],
            max: [1., 0., 1.],
            color: [1., 0., 0., 1.],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let capture = |r: &mut Renderer| -> Result<Vec<u8>> {
        r.draw(&scene, Mode::Map, [0, 0, 65, 65], true, None, None)?;
        Ok(r.capture()?.pixels)
    };
    let first = capture(&mut r)?;
    let src = include_str!("../src/scene.wgsl");
    let bad = src.replace("@binding(0)", "@binding(2)");
    assert!(
        r.replace_scene_shader(&bad)
            .unwrap_err()
            .to_string()
            .contains("SHADER_VALIDATION_FAILED")
    );
    assert_eq!(r.pipeline_generation, 1);
    assert_eq!(r.gpu.error_count(), 0);
    assert_eq!(capture(&mut r)?, first);
    let swapped = src.replace("in.color.rgb*visibility_at", "in.color.bgr*visibility_at");
    assert_ne!(
        src, swapped,
        "valid shader replacement must change its output"
    );
    r.replace_scene_shader(&swapped)?;
    let next = capture(&mut r)?;
    assert_eq!(r.pipeline_generation, 2);
    let center = (32 * 65 + 32) * 4;
    assert_eq!(&first[center..center + 4], &[255, 0, 0, 255]);
    assert_eq!(&next[center..center + 4], &[0, 0, 255, 255]);
    Ok(())
}

#[test]
fn directional_shadow_moves_to_opposite_side_when_sun_turns() -> Result<()> {
    use agf_render::Environment;
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut r = Renderer::new(gpu, [257, 257], None)?;
    let cube = |min, max| Shape {
        placement: Default::default(),
        min,
        max,
        color: [1.; 4],
        cell: None,
        object: None,
    };
    let scene = Scene {
        visibility: None,
        bounds: [-2., -2., 2., 2.],
        shapes: vec![
            cube([-2., -0.1, -2.], [2., 0., 2.]),
            cube([-0.25, 0., -0.25], [0.25, 1., 0.25]),
        ]
        .into(),
    };
    let camera = Camera::fit(scene.bounds, r.size, Mode::Map);
    r.camera = Some(camera);
    for sign in [1., -1.] {
        r.environment = Some(Environment {
            azimuth: sign * std::f32::consts::FRAC_PI_2,
            elevation: -std::f32::consts::FRAC_PI_4,
            illuminance: 20000.,
            ambient: 50.,
            shadows: true,
        });
        r.draw(&scene, Mode::Diorama, [0, 0, 257, 257], false, None, None)?;
        let image = r.capture()?;
        let at = |x| {
            let pos = camera.project([x, 0., 0.]);
            image.pixels[(pos[1] as usize * 257 + pos[0] as usize) * 4]
        };
        let (shadow, lit) = (at(sign * 0.75), at(-sign * 0.75));
        assert!(lit > shadow + 35, "sign={sign} lit={lit} shadow={shadow}");
    }
    Ok(())
}

#[test]
fn pbr_data_channels_and_emission_have_independent_pixel_expectations() -> Result<()> {
    use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
    use std::sync::Arc;
    let image = |rgba: Vec<u8>| {
        Arc::new(Image {
            width: (rgba.len() / 4) as u32,
            height: 1,
            rgba,
        })
    };
    let create = |material: Material| {
        let vertices = [[0., 0., 0.], [0., 0., 1.], [1., 0., 1.], [1., 0., 0.]]
            .map(|position| Vertex {
                position,
                normal: [0., 1., 0.],
                tangent: [1., 0., 0., 1.],
                uv: [0.25, 0.5],
                uv1: [0.75, 0.5],
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
            })
            .to_vec();
        Scene {
            visibility: None,
            bounds: [0., 0., 1., 1.],
            shapes: vec![Shape {
                placement: agf_core::Placement {
                    mesh: Some(Arc::new(Mesh {
                        rig: None,
                        bounds: [[0.; 3], [1., 0., 1.]],
                        parts: vec![Part {
                            weather_masks: None,
                            material,
                            vertices,
                            indices: vec![0, 1, 2, 0, 2, 3],
                        }],
                        ..Default::default()
                    })),
                    ..Default::default()
                },
                min: [0.; 3],
                max: [1., 0., 1.],
                color: [1.; 4],
                cell: None,
                object: None,
            }]
            .into(),
        }
    };
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut r = Renderer::new(gpu, [65, 65], None)?;
    r.camera = Some(Camera::fit([0., 0., 1., 1.], [65, 65], Mode::Map));
    r.environment = Some(agf_render::Environment {
        ambient: 1000.,
        illuminance: 0.,
        shadows: false,
        ..Default::default()
    });
    let emission = image(vec![255, 0, 0, 255, 0, 160, 0, 255]);
    let scene = create(Material {
        maps: [
            None,
            Some(image(vec![5, 240, 128, 255])),
            Some(image(vec![64, 190, 121, 255])),
            Some(emission),
        ],
        base: [0.6, 0.3, 0.2, 1.],
        emissive: [0.5; 3],
        uv_sets: [0, 0, 0, 0, 1],
        nearest: true,
        ..Default::default()
    });
    r.draw(&scene, Mode::Diorama, [0, 0, 65, 65], true, None, None)?;
    let pixels = r.capture()?.pixels;
    let i = (32 * 65 + 32) * 4;
    let decode = |v: f64| {
        if v < 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    for (k, base) in [0.6, 0.3, 0.2].into_iter().enumerate() {
        let linear = base * (1. - 128. / 255.) * (64. / 255.)
            + if k == 1 {
                0.5 * decode(160. / 255.)
            } else {
                0.
            };
        let mapped = linear / (1. + linear);
        let expected = ((1.055 * mapped.powf(1. / 2.4) - 0.055) * 255.).round() as u8;
        assert!(
            pixels[i + k].abs_diff(expected) <= 2,
            "channel {k}, expected {expected}, actual {}",
            pixels[i + k]
        );
    }
    r.environment = Some(agf_render::Environment {
        ambient: 0.,
        illuminance: 15000.,
        elevation: -std::f32::consts::FRAC_PI_2,
        shadows: false,
        ..Default::default()
    });
    let mut probes = Vec::new();
    for normal in [None, Some(image(vec![255, 128, 128, 255]))] {
        let s = create(Material {
            maps: [normal, None, None, None],
            metallic: 0.,
            ..Default::default()
        });
        r.draw(&s, Mode::Diorama, [0, 0, 65, 65], true, None, None)?;
        probes.push(r.capture()?.pixels[i]);
    }
    assert!(
        probes[0] > 140 && probes[1] < 25,
        "normal map samples {probes:?}"
    );
    Ok(())
}

#[test]
fn integer_visibility_grid_at_world_coordinates_precedes_display_conversion() -> Result<()> {
    use agf_core::visibility::VisibilityGrid;
    use std::sync::Arc;
    let gpu = Graphics::connect(
        &agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle()),
        None,
    )?;
    let mut r = Renderer::new(gpu, [300, 180], None)?;
    let grid = VisibilityGrid {
        size: [3, 1],
        origin: [1., 1.],
        cell_size: 2.,
        cells: vec![2, 1, 0],
    };
    assert!(!grid.visible_segment([2., 2.], [6., 2.]));
    let across_hidden = VisibilityGrid {
        size: [3, 1],
        origin: [1., 1.],
        cell_size: 2.,
        cells: vec![2, 0, 2],
    };
    assert!(!across_hidden.visible_segment([2., 2.], [6., 2.]));
    let mut scene = Scene {
        bounds: [0., 0., 8., 4.],
        visibility: Some(Arc::new(grid)),
        shapes: vec![Shape {
            placement: Default::default(),
            min: [0., -0.1, 0.],
            max: [8., 0., 4.],
            color: [1.; 4],
            cell: None,
            object: None,
        }]
        .into(),
    };
    for mode in [Mode::Map, Mode::Diorama] {
        r.draw(&scene, mode, [0, 0, 300, 180], true, None, None)?;
        let image = r.capture()?;
        for (u, map, three) in [(2., 255, 188), (4., 137, 124), (6., 0, 0), (0.5, 0, 0)] {
            let [x, y] = Camera::fit(scene.bounds, r.size, mode)
                .project([u, 0., 2.])
                .map(|p| p as usize);
            let i = (y * 300 + x) * 4;
            let expected = if mode == Mode::Map { map } else { three };
            assert!(
                image.pixels[i..i + 3]
                    .iter()
                    .all(|v| v.abs_diff(expected) <= 2),
                "{mode:?} {u} {:?}",
                &image.pixels[i..i + 4]
            );
        }
    }
    scene.visibility = None;
    r.draw(&scene, Mode::Map, [0, 0, 300, 180], true, None, None)?;
    let image = r.capture()?;
    let [x, y] = Camera::fit(scene.bounds, r.size, Mode::Map)
        .project([6., 0., 2.])
        .map(|p| p as usize);
    assert_eq!(&image.pixels[(y * 300 + x) * 4..][..4], &[255; 4]);
    Ok(())
}

#[test]
fn controlled_device_loss_reports_reason_and_rejects_capture() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut renderer = Renderer::new(gpu, [17, 17], None)?;
    let submitted = renderer.draw(&Scene::empty(), Mode::Map, [0, 0, 17, 17], true, None, None)?;
    renderer.gpu.wait(submitted)?;
    let old = renderer.submitted_frame().unwrap();
    renderer.gpu.device.destroy();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while renderer.gpu.check().is_ok() {
        let _ = renderer.gpu.device.poll(wgpu::PollType::Poll);
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "no device loss callback"
        );
        std::thread::yield_now();
    }
    let msg = renderer.gpu.check().unwrap_err().to_string();
    assert!(msg.contains("GPU_DEVICE_LOST") && msg.contains("Destroyed"));
    assert!(renderer.capture_frame(old).is_err());
    let mut replacement = Renderer::new(Graphics::connect(&instance, None)?, [17, 17], None)?;
    replacement.draw(&Scene::empty(), Mode::Map, [0, 0, 17, 17], true, None, None)?;
    assert_ne!(old.device_epoch, replacement.device_epoch);
    assert!(replacement.capture_frame(old).is_err());
    assert_eq!(replacement.capture()?.size, [17, 17]);
    Ok(())
}

#[test]
fn shader_reads_all_host_buffer_fields_and_array_strides() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    agf_render::verify_buffer_layout(&Graphics::connect(&instance, None)?)
}

#[test]
fn player_ui_blends_in_gamma_after_world_display_conversion() -> Result<()> {
    use egui::{Color32, RawInput, Rect, pos2, vec2};

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = Renderer::new(Graphics::connect(&instance, None)?, [65, 33], None)?;
    renderer.clear_rgba = [0., 0., 1., 1.];
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(pos2(0., 0.), vec2(65., 33.));
    for (mode, blue) in [(Mode::Map, 255u8), (Mode::Diorama, 188u8)] {
        let ui = ctx.run_ui(
            RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let painter = ui.painter();
                painter.rect_filled(
                    Rect::from_min_max(pos2(4., 4.), pos2(22., 25.)),
                    0.,
                    Color32::from_gray(128),
                );
                painter.rect_filled(
                    Rect::from_min_max(pos2(25., 4.), pos2(44., 25.)),
                    0.,
                    Color32::from_rgba_premultiplied(128, 0, 0, 128),
                );
            },
        );
        renderer.draw(
            &Scene::empty(),
            mode,
            [0, 0, 65, 33],
            false,
            Some((&ctx, ui)),
            None,
        )?;
        let capture = renderer.capture()?;
        for (x, expected) in [
            (12, [128, 128, 128, 255]),
            (34, [128, 0, blue / 2, 255]),
            (53, [0, 0, blue, 255]),
        ] {
            let offset = (15 * 65 + x) * 4;
            let actual = &capture.pixels[offset..offset + 4];
            assert!(
                actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                "{mode:?} UI/display at x={x}: {actual:?} vs {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn linear_atlas_frame_keeps_neighbor_colors_out_and_preserves_interior_samples() -> Result<()> {
    use agf_core::{Placement, mesh::Image};
    use std::sync::Arc;
    let atlas = Arc::new(Image {
        width: 4,
        height: 1,
        rgba: vec![
            255, 0, 0, 255, 0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255,
        ],
    });
    let mesh = agf_assets::model::sprite(atlas, [1, 0, 2, 1], false)?;
    let bounds = [0., 0., 1., 1.];
    let scene = Scene {
        bounds,
        visibility: None,
        shapes: vec![Shape {
            placement: Placement {
                mesh: Some(Arc::new(mesh)),
                ..Default::default()
            },
            min: [0., 0., 0.],
            max: [1., 0., 1.],
            color: [1.; 4],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let size = [257, 129];
    let camera = Camera::fit(bounds, size, Mode::Map);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut r = Renderer::new(Graphics::connect(&instance, None)?, size, None)?;
    for reference in [true, false] {
        r.draw(
            &scene,
            Mode::Map,
            [0, 0, size[0], size[1]],
            reference,
            None,
            None,
        )?;
        let pixels = r.capture()?.pixels;
        for (u, expected) in [
            (0.04, [0, 0, 255]),
            (0.5, [0, 188, 188]),
            (0.96, [0, 255, 0]),
        ] {
            let [x, y] = camera.project([u, 0., 0.5]);
            let at = (y as usize * size[0] as usize + x as usize) * 4;
            let rgb = &pixels[at..at + 3];
            assert!(
                rgb.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
                "atlas at {u}, reference={reference}: {rgb:?} vs {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn transparent_mesh_order_and_backface_rules_match_known_pixels() -> Result<()> {
    use agf_core::{Placement, mesh::Image};
    use std::sync::Arc;

    let white = Arc::new(Image {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    });
    let plane = |y, color: [f32; 4], flip: bool, two_sided: bool| -> Result<Shape> {
        let mut mesh = agf_assets::model::sprite(white.clone(), [0, 0, 1, 1], true)?;
        let part = &mut mesh.parts[0];
        part.material.base = color;
        part.material.blend = color[3] < 1.;
        part.material.double_sided = two_sided;
        if flip {
            for tri in part.indices.as_chunks_mut::<3>().0 {
                tri.swap(1, 2);
            }
        }
        Ok(Shape {
            placement: Placement {
                mesh: Some(Arc::new(mesh)),
                ..Default::default()
            },
            min: [0., y, 0.],
            max: [1., y, 1.],
            color: [1.; 4],
            object: None,
            cell: None,
        })
    };
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut r = Renderer::new(Graphics::connect(&instance, None)?, [65, 65], None)?;
    let bounds = [0., 0., 1., 1.];
    r.camera = Some(Camera::fit(bounds, [65, 65], Mode::Map));
    r.clear_rgba = [0., 0., 0., 1.];
    let red = [1., 0., 0., 0.5];
    let blue = [0., 0., 1., 0.5];
    let green = [0., 1., 0., 1.];
    for (name, planes, expected) in [
        (
            "two translucent layers",
            vec![
                plane(0.8, red, false, false)?,
                plane(0.1, blue, false, false)?,
            ],
            [156u8, 0, 124],
        ),
        (
            "reversed source order",
            vec![
                plane(0.1, blue, false, false)?,
                plane(0.8, red, false, false)?,
            ],
            [156, 0, 124],
        ),
        (
            "opaque occlusion",
            vec![
                plane(0.8, green, false, false)?,
                plane(0.1, red, false, false)?,
            ],
            [0, 188, 0],
        ),
        (
            "single-sided back",
            vec![plane(0.3, green, true, false)?],
            [0, 0, 0],
        ),
        (
            "double-sided back",
            vec![plane(0.3, green, true, true)?],
            [0, 188, 0],
        ),
    ] {
        let scene = Scene {
            bounds,
            visibility: None,
            shapes: planes.into(),
        };
        for reference in [true, false] {
            r.draw(&scene, Mode::Diorama, [0, 0, 65, 65], reference, None, None)?;
            let pixels = r.capture()?.pixels;
            let rgb = &pixels[(32 * 65 + 32) * 4..(32 * 65 + 32) * 4 + 3];
            assert!(
                rgb.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                "{name} reference={reference}: {rgb:?} vs {expected:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn rejected_texture_upload_preserves_submitted_frame_and_resident_meshes() -> Result<()> {
    use agf_core::{Placement, mesh::Image};
    use std::sync::Arc;
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = Renderer::new(Graphics::connect(&instance, None)?, [33, 33], None)?;
    let max = renderer.gpu.device.limits().max_texture_dimension_2d;
    let mesh = |width, bytes| -> Result<_> {
        let source = Arc::new(Image {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        });
        let mut mesh = agf_assets::model::sprite(source, [0, 0, 1, 1], true)?;
        mesh.parts[0].material.texture = Some(Arc::new(Image {
            width,
            height: 1,
            rgba: bytes,
        }));
        Ok(Arc::new(mesh))
    };
    let shape = |m| Shape {
        placement: Placement {
            mesh: Some(m),
            ..Default::default()
        },
        min: [0.; 3],
        max: [1., 0., 1.],
        color: [1.; 4],
        object: None,
        cell: None,
    };
    let bounds = [0., 0., 1., 1.];
    let valid = mesh(1, vec![0, 255, 0, 255])?;
    let old = Scene {
        bounds,
        visibility: None,
        shapes: vec![shape(valid.clone())].into(),
    };
    renderer.draw(&old, Mode::Map, [0, 0, 33, 33], true, None, None)?;
    let stamp = renderer.submitted_frame().unwrap();
    let image = renderer.capture_frame(stamp)?.pixels;
    let handle = renderer.mesh_handle(&valid)?;
    let counts = renderer.resource_counts();
    let replacement = mesh(1, vec![255, 0, 0, 255])?;
    for (broken, error) in [
        (mesh(max + 1, vec![])?, "ASSET_GPU_LIMIT"),
        (mesh(1, vec![1])?, "ASSET_GPU_DATA"),
    ] {
        let candidate = Scene {
            bounds,
            visibility: None,
            shapes: vec![shape(replacement.clone()), shape(broken)].into(),
        };
        let err = renderer
            .draw(&candidate, Mode::Map, [0, 0, 33, 33], true, None, None)
            .unwrap_err();
        assert!(err.to_string().contains(error), "{err:#}");
        assert_eq!(renderer.resource_counts(), counts);
        assert_eq!(renderer.mesh_part_count(handle)?, 1);
        assert!(renderer.mesh_handle(&replacement).is_err());
        assert_eq!(renderer.submitted_frame(), Some(stamp));
        assert_eq!(renderer.capture_frame(stamp)?.pixels, image);
    }
    let healed = Scene {
        bounds,
        visibility: None,
        shapes: vec![shape(replacement)].into(),
    };
    renderer.draw(&healed, Mode::Map, [0, 0, 33, 33], true, None, None)?;
    assert_ne!(renderer.capture()?.pixels, image);
    assert!(renderer.mesh_part_count(handle).is_err());
    assert_eq!(renderer.gpu.error_count(), 0);
    Ok(())
}

#[test]
fn stretched_model_lights_like_geometry_with_independently_baked_normals() -> Result<()> {
    use agf_core::{Placement, mesh::Image};
    use std::sync::Arc;

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = Renderer::new(Graphics::connect(&instance, None)?, [129, 65], None)?;
    let bounds = [0., 0., 2., 1.];
    renderer.camera = Some(Camera::fit(bounds, [129, 65], Mode::Map));
    renderer.environment = Some(agf_render::Environment {
        azimuth: 0.,
        elevation: -std::f32::consts::FRAC_PI_2,
        illuminance: 10000.,
        ambient: 0.,
        shadows: false,
    });
    let mut sample = |normal: [f32; 3], bake: bool| -> Result<u8> {
        let white = Arc::new(Image {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        });
        let mut mesh = agf_assets::model::sprite(white, [0, 0, 1, 1], true)?;
        let part = &mut mesh.parts[0];
        part.material.unlit = false;
        part.material.blend = false;
        part.material.metallic = 0.;
        for vertex in &mut part.vertices {
            vertex.normal = normal;
            if bake {
                vertex.position[0] *= 2.;
            }
        }
        let shape = Shape {
            placement: Placement {
                mesh: Some(Arc::new(mesh)),
                ..Default::default()
            },
            min: [0.; 3],
            max: [if bake { 1. } else { 2. }, 1., 1.],
            color: [1.; 4],
            object: None,
            cell: None,
        };
        let scene = Scene {
            bounds,
            visibility: None,
            shapes: vec![shape].into(),
        };
        renderer.draw(&scene, Mode::Diorama, [0, 0, 129, 65], false, None, None)?;
        Ok(renderer.capture()?.pixels[4 * (32 * 129 + 64)])
    };
    let unit = std::f32::consts::FRAC_1_SQRT_2;
    let stretched = sample([unit, unit, 0.], false)?;
    // Scaling X by two divides the X component of a normal by two.
    let n = 1. / 5f32.sqrt();
    let baked = sample([n, 2. * n, 0.], true)?;
    let forward = sample([2. * n, n, 0.], true)?;
    assert!(
        stretched.abs_diff(baked) <= 1,
        "stretched={stretched}, baked={baked}"
    );
    assert!(
        i32::from(baked) - i32::from(forward) > 15,
        "baked={baked}, forward transform={forward}"
    );
    Ok(())
}
