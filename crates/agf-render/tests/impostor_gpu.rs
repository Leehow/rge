#![cfg(feature = "gpu-tests")]
//! P-8 tree impostors: the hemi-octahedral impostor baked from a growth tree's LOD0 must cover
//! the same silhouette as the LOD0 mesh when both are drawn by the renderer from several view
//! angles (IoU of 4x4-block coverage masks), and must not draw anything outside the tree's
//! bounding sphere.

use agf_assets::{
    tree_gen::leaf_card,
    tree_growth::{GrowthMaterials, TreeParams, build},
};
use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Material, Mesh},
};
use agf_render::{Environment, Graphics, Renderer};
use agf_wb_impostor::{ImpostorSettings, bake, impostor_mesh};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [256, 256];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: focus[0], v: focus[2], h: focus[1] },
        distance,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: 0.5,
        near: 0.5,
        far: 400.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 300.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn shape(mesh: Arc<Mesh>, yaw: f32) -> Shape {
    let [min, max] = mesh.bounds;
    Shape {
        placement: Placement { mesh: Some(mesh), model: glam::Mat4::from_rotation_y(yaw), ..Default::default() },
        min,
        max,
        color: [1.0; 4],
        object: None,
        cell: None,
    }
}

fn render(r: &mut Renderer, shapes: Vec<Shape>, cam: Camera) -> Result<Vec<u8>> {
    r.camera = Some(cam);
    let scene = Scene { bounds: [-20.0, -20.0, 20.0, 20.0], visibility: None, shapes: shapes.into() };
    r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

/// 4x4-block silhouette mask: a block is covered when at least 4 of its 16 pixels differ from
/// the empty background.
fn mask(px: &[u8], bg: &[u8]) -> Vec<bool> {
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let mut out = Vec::new();
    for by in 0..h / 4 {
        for bx in 0..w / 4 {
            let mut n = 0;
            for y in by * 4..by * 4 + 4 {
                for x in bx * 4..bx * 4 + 4 {
                    let i = (y * w + x) * 4;
                    let d: i32 = (0..3).map(|c| (px[i + c] as i32 - bg[i + c] as i32).abs()).sum();
                    n += i32::from(d > 24);
                }
            }
            out.push(n >= 4);
        }
    }
    out
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let inter = a.iter().zip(b).filter(|(x, y)| **x && **y).count() as f32;
    let union = a.iter().zip(b).filter(|(x, y)| **x || **y).count() as f32;
    inter / union.max(1.0)
}

#[test]
fn vbao_foliage_pipeline_matrix_draws_model_and_impostor() -> Result<()> {
    check_vbao_foliage_pipeline_matrix(false)
}

#[test]
fn stable_vbao_foliage_light_combination() -> Result<()> {
    check_vbao_foliage_pipeline_matrix(true)
}

fn check_vbao_foliage_pipeline_matrix(foliage_lighting: bool) -> Result<()> {
    use agf_render::{Atmosphere, FoliageLighting, FoliageOptions, Realism, SceneLightingExt};

    let mats = GrowthMaterials {
        bark: Material::default(),
        bark_tile_m: 1.0,
        card: Arc::new(leaf_card(None, 64, 14, 3, [70, 120, 40])),
        card_normal: None,
    };
    let tree = Arc::new(build(&TreeParams::preset("oak").unwrap(), 7, 0, &mats).mesh);
    let atlas = bake(
        &tree,
        &ImpostorSettings {
            frames: 4,
            frame_px: 64,
        },
    );
    let imp = Arc::new(impostor_mesh(&atlas, tree.bounds)?);
    let h = tree.bounds[1][1] - tree.bounds[0][1];
    let cam = camera([0.0, h * 0.5, 0.0], h * 2.5, 0.3, -0.15);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    for stable_foliage in [false, true] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_foliage_coverage(
            gpu,
            SIZE,
            None,
            4,
            FoliageOptions {
                stable_foliage,
                coverage_mips: false,
            },
        )?;
        r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        r.environment = Some(Environment {
            azimuth: 0.6,
            elevation: -0.9,
            illuminance: 12000.0,
            ambient: 900.0,
            shadows: false,
        });
        for vbao in [false, true] {
            r.set_lighting_ext(SceneLightingExt {
                lights: Vec::new(),
                atmosphere: Atmosphere {
                    realism: Realism {
                        gtao: true,
                        vbao,
                        ao_multibounce: vbao,
                        ..Default::default()
                    },
                    foliage_lighting: FoliageLighting {
                        enabled: foliage_lighting,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            });
            let thread = std::thread::current();
            let creations = |pipeline| agf_core::timing::records().iter()
                .filter(|span| Some(span.thread.as_str()) == thread.name() && span.name == pipeline)
                .count();
            let pipelines = ["textured mesh foliage pipeline", "tree impostor foliage pipeline"];
            let before = pipelines.map(creations);
            let bg = render(&mut r, Vec::new(), cam)?;
            assert_eq!(before, pipelines.map(creations), "empty draw must remain lazy");
            // Draw separately so one material path cannot hide a broken pipeline in the other.
            for (kind, mesh) in [("model", &tree), ("impostor", &imp)] {
                let mut object = shape(Arc::clone(mesh), 0.8);
                object.color[3] = 0.5;
                let pixels = render(&mut r, vec![object], cam)?;
                let covered = mask(&pixels, &bg).into_iter().filter(|v| *v).count();
                eprintln!(
                    "{kind}: stable_foliage={stable_foliage}, vbao={vbao}, covered blocks={covered}"
                );
                assert!(
                    covered > 0,
                    "{kind} must be visible (stable_foliage={stable_foliage}, vbao={vbao})"
                );
            }
            assert_eq!(
                pipelines.map(creations),
                before.map(|count| count + usize::from(foliage_lighting)),
                "each VBAO selection must create its own foliage pipeline only on draw",
            );
        }
    }
    Ok(())
}

#[test]
fn impostor_silhouette_matches_lod0_from_several_angles() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment { azimuth: 0.6, elevation: -0.9, illuminance: 12000.0, ambient: 900.0, shadows: false });

    let mats = GrowthMaterials {
        bark: Material { base: [0.35, 0.28, 0.22, 1.0], metallic: 0.0, roughness: 0.9, ..Default::default() },
        bark_tile_m: 1.0,
        card: Arc::new(leaf_card(None, 128, 14, 3, [70, 120, 40])),
        card_normal: None,
    };
    let mut ious = Vec::new();
    for preset in ["oak", "pine"] {
        let p = TreeParams::preset(preset).unwrap();
        let lod0 = Arc::new(build(&p, 7, 0, &mats).mesh);
        let atlas = bake(&lod0, &ImpostorSettings { frames: 8, frame_px: 96 });
        let imp = Arc::new(impostor_mesh(&atlas, lod0.bounds)?);
        let h = lod0.bounds[1][1] - lod0.bounds[0][1];
        let focus = [0.0, h * 0.5, 0.0];
        // Distance where the tree is ~200 px tall (the impostor's working range is smaller).
        let dist = h / (2.0 * 0.25f32.tan()) * 1.25;
        for (yaw, pitch) in [(0.3f32, -0.05f32), (1.9, -0.25), (3.4, -0.5), (4.9, -0.12), (2.6, -0.9)] {
            let cam = camera(focus, dist, yaw, pitch);
            let bg = render(&mut r, Vec::new(), cam)?;
            // The instance is also rotated so the impostor's frame choice is exercised in object space.
            let a = mask(&render(&mut r, vec![shape(Arc::clone(&lod0), 0.8)], cam)?, &bg);
            let b = mask(&render(&mut r, vec![shape(Arc::clone(&imp), 0.8)], cam)?, &bg);
            let covered = a.iter().filter(|v| **v).count();
            assert!(covered > 300, "{preset}: LOD0 must be visible ({covered} blocks)");
            let v = iou(&a, &b);
            eprintln!("{preset} yaw {yaw} pitch {pitch}: IoU {v:.3} (LOD0 blocks {covered}, impostor {})", b.iter().filter(|v| **v).count());
            ious.push(v);
            assert!(v >= 0.75, "{preset} yaw {yaw} pitch {pitch}: impostor silhouette IoU {v:.3} < 0.75");
        }
    }
    let mean = ious.iter().sum::<f32>() / ious.len() as f32;
    assert!(mean >= 0.82, "mean IoU {mean:.3}");
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
#[ignore = "requires a real GPU and compiles both impostor specializations"]
fn forest_impostor_wind_specialization_matches_cold_start() -> Result<()> {
    use agf_core::wind::WindField;
    use agf_render::{ForestInstance, ForestLayer, ForestTile, OutdoorScene, shader_hot};

    struct ShaderDir(std::path::PathBuf);
    impl Drop for ShaderDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let shaders = ShaderDir(std::env::temp_dir().join(format!(
        "agf-impostor-wind-{}-{unique}",
        std::process::id()
    )));
    std::fs::create_dir(&shaders.0)?;

    let mats = GrowthMaterials {
        bark: Material { base: [0.35, 0.28, 0.22, 1.0], ..Default::default() },
        bark_tile_m: 1.0,
        card: Arc::new(leaf_card(None, 64, 14, 3, [70, 120, 40])),
        card_normal: None,
    };
    let lod0 = build(&TreeParams::preset("oak").unwrap(), 7, 0, &mats).mesh;
    let atlas = bake(&lod0, &ImpostorSettings { frames: 4, frame_px: 64 });
    let imp = Arc::new(impostor_mesh(&atlas, lod0.bounds)?);
    let forest = Arc::new(ForestLayer::new(vec![imp], [70.0, 80.0], true));
    forest.set_tiles(vec![Arc::new(ForestTile {
        key: [0, 0],
        bounds: lod0.bounds,
        instances: vec![ForestInstance {
            mesh: 0,
            model: glam::Mat4::IDENTITY,
            tint: [1.0; 3],
        }],
    })]);
    let focus = [0.0, lod0.bounds[1][1] * 0.5, 0.0];
    let cam = camera(focus, 18.0, 0.3, -0.20);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let create = || -> Result<Renderer> {
        let mut r = Renderer::with_samples(Graphics::connect(&instance, None)?, SIZE, None, 1)?;
        r.environment = Some(Environment {
            azimuth: 0.6,
            elevation: -0.9,
            illuminance: 12000.0,
            ambient: 900.0,
            shadows: true,
        });
        r.time_seconds = 1.125;
        r.set_shader_dir(&shaders.0);
        Ok(r)
    };
    let capture = |r: &mut Renderer, wind| -> Result<Vec<u8>> {
        r.set_outdoor(Some(Arc::new(OutdoorScene {
            forest: Some(Arc::clone(&forest)),
            wind,
            ..Default::default()
        })));
        let pixels = render(r, vec![], cam)?;
        assert_eq!(r.forest_stats().unwrap().instances_drawn, 1);
        Ok(pixels)
    };
    let wind = Some(WindField { speed_m_s: 10.0, dir_deg: 25.0, ..WindField::default() });
    let mut hot = create()?;
    let legacy = capture(&mut hot, None)?;
    let original_ambient = capture(&mut hot, wind)?;
    assert!(legacy != original_ambient, "ambient wind must move the streamed tree");

    let source = shader_hot::embedded_source("impostor.wgsl").unwrap();
    let default = "override IMPOSTOR_AMBIENT_WIND: bool = false;";
    let gain = "field.steady_speed * 0.024, 0.30";
    assert!(source.contains(default) && source.contains(gain));
    // Change both the ambient bend and the shader's fallback. The renderer must pass
    // the specialization explicitly, so neither edit may affect the legacy capture.
    let edited = source.replace(default, "override IMPOSTOR_AMBIENT_WIND: bool = true;")
        .replace(gain, "field.steady_speed * 0.080, 0.90");
    std::fs::write(shaders.0.join("impostor.wgsl"), edited)?;
    let reload = hot.reload_shaders(true);
    assert!(reload.ok() && reload.any_rebuilt(), "{reload:?}");
    let hot_ambient = capture(&mut hot, wind)?;
    assert!(hot_ambient != original_ambient, "the ambient edit must reach the draw pipeline");
    assert!(legacy == capture(&mut hot, Some(WindField::calm()))?);
    assert!(legacy == capture(&mut hot, None)?);
    drop(hot);

    let mut cold = create()?;
    assert!(legacy == capture(&mut cold, None)?);
    assert!(hot_ambient == capture(&mut cold, wind)?);
    Ok(())
}


#[cfg(feature = "shader-hot")]
#[test]
fn foliage_coverage_hot_model_and_impostor_match_cold() -> Result<()> {
    use agf_render::shader_hot::ShaderUnit;
    struct Overlay(std::path::PathBuf);
    impl Drop for Overlay {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = Overlay(std::env::temp_dir().join(format!("agf-foliage-hot-{}", std::process::id())));
    std::fs::create_dir(&dir.0)?;
    let setup = || -> Result<Renderer> {
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_foliage_coverage(
            gpu, SIZE, None, 4,
            agf_render::FoliageOptions { stable_foliage: true, coverage_mips: true },
        )?;
        r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        r.environment = Some(Environment {
            azimuth: 0.6, elevation: -0.9, illuminance: 12000.0, ambient: 900.0, shadows: false,
        });
        r.set_shader_dir(&dir.0);
        Ok(r)
    };
    let mats = GrowthMaterials {
        bark: Material::default(),
        bark_tile_m: 1.0,
        card: Arc::new(leaf_card(None, 64, 14, 3, [70, 120, 40])),
        card_normal: None,
    };
    let tree = Arc::new(build(&TreeParams::preset("oak").unwrap(), 7, 0, &mats).mesh);
    let atlas = bake(&tree, &ImpostorSettings { frames: 4, frame_px: 64 });
    let imp = Arc::new(impostor_mesh(&atlas, tree.bounds)?);
    let h = tree.bounds[1][1] - tree.bounds[0][1];
    let cam = camera([0.0, h * 0.5, 0.0], h * 2.5, 0.3, -0.15);
    let draw = |r: &mut Renderer| {
        let mut a = shape(Arc::clone(&tree), 0.8);
        let mut b = shape(Arc::clone(&imp), 0.8);
        a.color[3] = 0.5;
        b.color[3] = 0.5;
        render(r, vec![a, b], cam)
    };
    let mut hot = setup()?;
    let mut previous = draw(&mut hot)?;
    for (file, unit, token) in [
        ("model.wgsl", ShaderUnit::Models, "rgb*visibility_at(in.world)"),
        ("impostor.wgsl", ShaderUnit::Impostor, "rgb*visibility_at(surf)"),
    ] {
        let source = agf_render::shader_hot::embedded_source(file).unwrap();
        assert_eq!(source.matches(token).count(), 1);
        std::fs::write(dir.0.join(file), source.replacen(token, &format!("{token}*vec3f(1.,0.3,0.3)"), 1))?;
        let reload = hot.reload_shaders(true);
        assert!(reload.rebuilt_units.contains(&unit), "{:?}", reload.failed_units);
        let edited = draw(&mut hot)?;
        assert_ne!(edited, previous, "{unit:?} edit must affect the transition");
        previous = edited;
    }
    drop(hot);
    assert_eq!(previous, draw(&mut setup()?)?, "hot edits must match the startup shader overlay");
    Ok(())
}

#[test]
fn foliage_coverage_gpu_mask_partition_sweeps_tint_alpha() -> Result<()> {
    // Execute the exact functions called by the two production fragments. 8x is tested
    // as mask arithmetic on GPU, not as a renderer mode (the renderer accepts 1x and 4x).
    fn helper<'a>(shader: &'a str, name: &str) -> &'a str {
        let start = shader.find(&format!("fn {name}(")).expect("production mask helper");
        let end = shader[start..].find("\n}").expect("mask helper closing brace");
        &shader[start..start + end + 2]
    }
    let grid = helper(include_str!("../src/model.wgsl"), "grid_lod_mask");
    let impostor = helper(include_str!("../src/impostor.wgsl"), "impostor_lod_mask");
    const STEPS: u32 = 1024;
    let source = format!("{grid}\n{impostor}\nconst STEPS = {STEPS}u;\n{}", r#"
@group(0) @binding(0) var<storage,read_write> masks:array<vec4u>;
@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id:vec3u) {
 if id.x>STEPS {return;}
 let samples=array(1u,4u,8u)[id.y];
 let t=f32(id.x)/f32(STEPS);
 let index=id.y*(STEPS+1u)+id.x;
 masks[index]=vec4u(grid_lod_mask(1.-t,1.,samples),impostor_lod_mask(t,1.,samples),
                    grid_lod_mask(1.-t,0.37,samples),impostor_lod_mask(t,0.71,samples));
}
"#);
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let d = &gpu.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("foliage mask sweep"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("foliage mask sweep"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let size = u64::from(3 * (STEPS + 1) * 16);
    let output = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: output.as_entire_binding() }],
    });
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((STEPS + 1).div_ceil(64), 3, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, size);
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |result| result.expect("map mask readback"));
    gpu.wait(submission)?;
    gpu.check()?;
    let mapped = slice.get_mapped_range()?;
    let masks: &[[u32; 4]] = bytemuck::cast_slice(&mapped);
    for (row, samples) in masks.chunks_exact((STEPS + 1) as usize).zip([1, 4, 8]) {
        for (i, &[grid, impostor, cut_grid, cut_impostor]) in row.iter().enumerate() {
            let i = i as u32;
            assert_eq!(grid & impostor, 0, "{samples}x at tint {i}/{STEPS}");
            assert_eq!(grid | impostor, (1 << samples) - 1, "{samples}x at tint {i}/{STEPS}");
            assert_eq!(grid.count_ones() + impostor.count_ones(), samples);
            // Independent integer oracle: nearest slot, with exact ties owned by impostor.
            assert_eq!(impostor.count_ones(), (2 * i * samples + STEPS) / (2 * STEPS));
            assert_eq!(cut_grid & !grid, 0);
            assert_eq!(cut_impostor & !impostor, 0);
            assert_eq!(cut_grid & cut_impostor, 0);
        }
    }
    drop(mapped);
    check_lit_impostor_mask_partition()
}

// Exercise the actual lazy draw, not just the mask helper compiled into compute above.
fn check_lit_impostor_mask_partition() -> Result<()> {
    use agf_assets::impostor::ImpostorAtlas;
    use agf_core::mesh::Image;
    use agf_render::{Atmosphere, FoliageLighting, FoliageOptions, SceneLightingExt};

    let make_image = |texel: [u8; 4]| Arc::new(Image {
        width: 8, height: 8, rgba: texel.repeat(64),
    });
    let mesh = Arc::new(impostor_mesh(
        &ImpostorAtlas {
            settings: ImpostorSettings { frames: 2, frame_px: 4 },
            center: [0.5; 3],
            radius: 0.5,
            albedo: make_image([90, 125, 55, 255]),
            normal_depth: make_image([128, 128, 255, 128]),
        },
        [[0.; 3], [1.; 3]],
    )?);
    let cam = camera([0.5; 3], 3.0, 0.3, -0.15);
    let center = ((SIZE[1] / 2 * SIZE[0] + SIZE[0] / 2) * 4) as usize;
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_foliage_coverage(
            gpu, SIZE, None, samples, FoliageOptions { stable_foliage: true, coverage_mips: false },
        )?;
        r.clear_rgba = [0., 0., 0., 1.];
        r.environment = Some(Environment {
            azimuth: 0.6, elevation: -0.9, illuminance: 12000.0, ambient: 900.0, shadows: false,
        });
        r.lighting_probe_scale = 0.125;
        r.foliage_coverage_probe = Some(true);
        let mut capture = |enabled, alpha| {
            r.set_lighting_ext(SceneLightingExt {
                lights: Vec::new(),
                atmosphere: Atmosphere {
                    foliage_lighting: FoliageLighting { enabled, ..Default::default() },
                    ..Default::default()
                },
            });
            let mut quad = shape(Arc::clone(&mesh), 0.);
            quad.color[3] = alpha;
            render(&mut r, vec![quad], cam)
        };
        let mut resolved = Vec::new();
        for alpha in [0., 0.125, 0.5, 0.875, 1.] {
            let plain = capture(false, alpha)?;
            let lit = capture(true, alpha)?;
            assert!(plain == lit, "{samples}x, alpha {alpha}: lighting must not change resolved coverage");
            resolved.push(lit[center]);
        }
        let [zero, first, half, last, full] = resolved.as_slice() else { unreachable!() };
        assert!(full > zero, "{samples}x: the probe must see the billboard");
        if samples == 1 {
            assert_eq!([first, half, last], [zero, full, full], "1x tie goes to impostor");
        } else {
            assert!(zero < first && first < half && half < last, "4x needs distinct resolved coverage: {resolved:?}");
            assert_eq!(last, full, "4x rightmost tie owns all four slots");
        }
    }
    Ok(())
}
