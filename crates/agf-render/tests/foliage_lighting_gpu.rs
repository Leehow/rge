#![cfg(feature = "gpu-tests")]
//! GPU oracle for foliage transmission and canopy sky light:
//! 1. Feature OFF (even with non-default params) is byte-identical (0 px diff) to default Atmosphere.
//! 2. Opaque non-foliage geometry is byte-identical with foliage_lighting ON vs OFF.
//! 3. Side-backlit thin outer leaf card (`uv1.x = 0.98`) transmits warm yellow-green light and
//!    separates clearly from a dense interior leaf card (`uv1.x = 0.45`).
//! 4. Downward-tilted outer canopy rim card (`normal.y < 0`, `uv1.x = 0.96`) under sky IBL + GTAO
//!    receives overhead sky light instead of being crushed to near black.

use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Material, Mesh, Part, Vertex},
};
use agf_render::{
    Atmosphere, Environment, FoliageLighting, Graphics, OutdoorScene, OutdoorSky, Realism,
    Renderer, SceneLightingExt,
};
use anyhow::Result;
use glam::Mat4;
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

fn camera() -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: 0.0, v: 0.0, h: 4.0 },
        distance: 14.0,
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        ortho_height: 10.0,
        fov_y_rad: 0.6,
        near: 0.5,
        far: 200.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn leaf_card(normal: [f32; 3], uv1_x: f32) -> Arc<Mesh> {
    let v = |p: [f32; 3], uv: [f32; 2]| Vertex {
        position: p,
        normal,
        uv,
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1: [uv1_x, 0.0],
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    };
    let vertices = vec![
        v([0.0, 0.0, 0.5], [0.0, 1.0]),
        v([1.0, 0.0, 0.5], [1.0, 1.0]),
        v([1.0, 1.0, 0.5], [1.0, 0.0]),
        v([0.0, 1.0, 0.5], [0.0, 0.0]),
    ];
    let material = Material {
        base: [0.058, 0.087, 0.023, 1.0], // median oak leaf linear albedo
        roughness: 0.85,
        metallic: 0.0,
        cutoff: 0.5,
        double_sided: true,
        foliage: true,
        ..Material::default()
    };
    Arc::new(Mesh {
        parts: vec![Part {
            weather_masks: None,
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            material,
        }],
        bounds: [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
        rig: None,
        ..Default::default()
    })
}

fn card_shape(center: [f32; 3], size: f32, mesh: Arc<Mesh>) -> Shape {
    let half = size * 0.5;
    Shape {
        placement: Placement {
            model: Mat4::from_translation([center[0] - half, center[1] - half, center[2] - 0.5].into())
                * Mat4::from_scale([size, size, 1.0].into()),
            mesh: Some(mesh),
            ..Default::default()
        },
        min: [0.0, 0.0, 0.0],
        max: [1.0, 1.0, 1.0],
        color: [1.0; 4],
        object: None,
        cell: None,
    }
}

fn build_scene() -> Scene {
    // Three leaf cards facing camera (+Z), plus one opaque reference box on the right.
    // Sun will come from side-back (-X, +Y, -Z) so dot(-v, l) is small (~0.06..0.2) and dot(-n, l) > 0.
    let thin_rim = card_shape([-3.2, 4.0, 0.0], 2.0, leaf_card([0.0, 0.1, 0.995], 0.98));
    let thick_core = card_shape([-0.6, 4.0, 0.0], 2.0, leaf_card([0.0, 0.1, 0.995], 0.45));
    let down_rim = card_shape([2.0, 4.0, 0.0], 2.0, leaf_card([0.0, -0.78, 0.625], 0.96));
    let opaque_ref = Shape {
        placement: Default::default(),
        min: [3.6, 3.0, -0.5],
        max: [5.4, 5.0, 0.5],
        color: [0.4, 0.4, 0.4, 1.0],
        object: None,
        cell: None,
    };
    Scene {
        bounds: [-16.0, -16.0, 16.0, 16.0],
        visibility: None,
        shapes: vec![thin_rim, thick_core, down_rim, opaque_ref].into(),
    }
}

fn render(r: &mut Renderer, scene: &Scene, atmosphere: Atmosphere) -> Result<Vec<u8>> {
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere,
    });
    r.camera = Some(camera());
    r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn pixel(px: &[u8], world: [f32; 3]) -> [i32; 3] {
    let [x, y] = camera().project(world);
    let i = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

fn luma(c: [i32; 3]) -> i32 {
    c[0] + c[1] + c[2]
}

#[test]
fn foliage_lighting_off_is_bit_identical_and_on_adds_transmission_and_skylight() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    // Outdoor sky so sky IBL bakes a bright blue upper hemisphere over a dark lower hemisphere.
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky {
            zenith_color: [0.16, 0.36, 0.85],
            horizon_color: [0.65, 0.78, 0.92],
            sun_color: [1.0, 0.94, 0.84],
            sun_intensity: 10.0,
            ..OutdoorSky::default()
        },
        ..OutdoorScene::default()
    })));
    // Side-backlit sun (similar geometry to light 1014 on left oak: behind/side of cards).
    r.environment = Some(Environment {
        azimuth: 1.45,
        elevation: -0.58,
        illuminance: 48_000.0,
        ambient: 40.0,
        shadows: true,
    });

    let scene = build_scene();
    let base_atmo = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.30, 0.42, 0.65],
        ground_color: [0.08, 0.06, 0.05],
        realism: Realism::all(),
        ..Default::default()
    };

    // 1. Disabled with non-default parameters must be 100% byte-identical to default off.
    let base = render(&mut r, &scene, base_atmo)?;
    let off = render(
        &mut r,
        &scene,
        Atmosphere {
            foliage_lighting: FoliageLighting {
                enabled: false,
                transmission_strength: 6.0,
                canopy_sky_up_bias: 0.9,
                ..Default::default()
            },
            ..base_atmo
        },
    )?;
    assert!(base == off, "disabled foliage_lighting must not alter any pixel");

    // 2. Enabled: thin backlit rim glows warm yellow-green, separates from thick core, downward rim
    //    receives overhead sky light, and the opaque box is unchanged.
    let on = render(
        &mut r,
        &scene,
        Atmosphere {
            foliage_lighting: FoliageLighting {
                enabled: true,
                ..Default::default()
            },
            ..base_atmo
        },
    )?;

    let p_thin_off = pixel(&base, [-3.2, 4.0, 0.0]);
    let p_core_off = pixel(&base, [-0.6, 4.0, 0.0]);
    let p_down_off = pixel(&base, [2.0, 4.0, 0.0]);
    let p_opaq_off = pixel(&base, [4.5, 4.0, 0.5]);

    let p_thin_on = pixel(&on, [-3.2, 4.0, 0.0]);
    let p_core_on = pixel(&on, [-0.6, 4.0, 0.0]);
    let p_down_on = pixel(&on, [2.0, 4.0, 0.0]);
    let p_opaq_on = pixel(&on, [4.5, 4.0, 0.5]);

    eprintln!(
        "OFF: thin={p_thin_off:?} core={p_core_off:?} down={p_down_off:?} opaq={p_opaq_off:?}\n\
         ON:  thin={p_thin_on:?} core={p_core_on:?} down={p_down_on:?} opaq={p_opaq_on:?}"
    );

    assert_eq!(p_opaq_off, p_opaq_on, "opaque non-foliage surface must be unchanged");
    assert!(
        luma(p_thin_on) > luma(p_thin_off) + 30,
        "backlit thin rim leaf should lift significantly: off={p_thin_off:?} on={p_thin_on:?}"
    );
    assert!(
        luma(p_thin_on) > luma(p_core_on) + 25,
        "thin outer leaf must stay clearly brighter than dense interior core: thin={p_thin_on:?} core={p_core_on:?}"
    );
    assert!(
        p_thin_on[1] > p_thin_on[2] + 20 && p_thin_on[0] > p_thin_on[2] + 15,
        "transmitted leaf light should read warm yellow-green (R,G >> B): {p_thin_on:?}"
    );

    // 3. Sky-only test (sun illuminance = 0): downward-tilted outer rim card must receive overhead
    //    sky light when foliage_lighting is ON, well above OFF and above dense core.
    r.environment = Some(Environment {
        azimuth: 1.45,
        elevation: -0.58,
        illuminance: 0.0,
        ambient: 20.0,
        shadows: false,
    });
    let sky_off = render(&mut r, &scene, base_atmo)?;
    let sky_on = render(
        &mut r,
        &scene,
        Atmosphere {
            foliage_lighting: FoliageLighting {
                enabled: true,
                ..Default::default()
            },
            ..base_atmo
        },
    )?;
    let sd_off = pixel(&sky_off, [2.0, 4.0, 0.0]);
    let sd_on = pixel(&sky_on, [2.0, 4.0, 0.0]);
    let sc_on = pixel(&sky_on, [-0.6, 4.0, 0.0]);
    eprintln!("SKY-ONLY: down_off={sd_off:?} down_on={sd_on:?} core_on={sc_on:?}");
    assert!(
        luma(sd_on) > luma(sd_off) + 12,
        "downward-tilted rim card must receive overhead sky light: off={sd_off:?} on={sd_on:?}"
    );
    assert!(
        luma(sd_on) > luma(sc_on),
        "outer rim card should receive more sky light than dense interior core: rim={sd_on:?} core={sc_on:?}"
    );
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn foliage_lighting_hot_wgsl_edit_matches_cold_renderer_pixels() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "agf-foliage-shader-hot-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for &file in agf_render::shader_hot::ALL_SHADER_FILES {
        let p = src_dir.join(file);
        if p.is_file() {
            std::fs::copy(&p, dir.join(file))?;
        }
    }

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu_hot = Graphics::connect(&instance, None)?;
    let mut r_hot = Renderer::with_samples(gpu_hot, SIZE, None, 1)?;
    r_hot.set_shader_dir(&dir);
    r_hot.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r_hot.environment = Some(Environment {
        azimuth: 1.45,
        elevation: -0.58,
        illuminance: 48_000.0,
        ambient: 40.0,
        shadows: true,
    });

    let scene = build_scene();
    let atmo = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.30, 0.42, 0.65],
        ground_color: [0.08, 0.06, 0.05],
        foliage_lighting: FoliageLighting {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let before_edit = render(&mut r_hot, &scene, atmo)?;

    // Edit the ON path, not the legacy transmission function, and hot-reload.
    let lighting_path = dir.join("lighting_foliage.wgsl");
    let orig = std::fs::read_to_string(&lighting_path)?;
    let edited = orig.replace(
        "let wrap = back_nl * f1.x;",
        "let wrap = back_nl * f1.x * 3.0;",
    );
    assert_ne!(orig, edited);
    std::fs::write(&lighting_path, &edited)?;

    let rep = r_hot.poll_shader_hot_reload();
    assert!(rep.ok(), "hot reload failed: {:?}", rep.failed_units);
    assert!(rep.rebuilt_units.contains(&agf_render::shader_hot::ShaderUnit::Models));
    let after_hot = render(&mut r_hot, &scene, atmo)?;
    assert!(before_edit != after_hot, "lighting_foliage.wgsl hot edit must affect rendered pixels");

    // Fresh renderer started directly from the edited shader dir (cold start with same WGSL).
    let gpu_cold = Graphics::connect(&instance, None)?;
    let mut r_cold = Renderer::with_samples(gpu_cold, SIZE, None, 1)?;
    r_cold.set_shader_dir(&dir);
    r_cold.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r_cold.environment = r_hot.environment;
    let cold = render(&mut r_cold, &scene, atmo)?;
    assert!(after_hot == cold, "hot-edited lighting_foliage.wgsl pixels must match cold start");

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn foliage_lighting_hot_dedicated_pipelines_match_cold_pixels() -> Result<()> {
    dedicated_pipelines_match_cold_pixels(1, false)
}

#[cfg(feature = "shader-hot")]
#[test]
fn foliage_lighting_hot_stable_dedicated_pipelines_match_cold_pixels() -> Result<()> {
    dedicated_pipelines_match_cold_pixels(4, true)
}

#[cfg(feature = "shader-hot")]
fn dedicated_pipelines_match_cold_pixels(samples: u32, stable_foliage: bool) -> Result<()> {
    use agf_assets::impostor::{ImpostorAtlas, ImpostorSettings, impostor_mesh};
    use agf_core::{mesh::Image, timing};
    use agf_render::{
        TerrainVertex,
        shader_hot::{ShaderUnit, embedded_source},
    };

    // A tiny opaque atlas is enough to exercise the actual billboard pipeline without external
    // assets or depending on which baked tree angle happens to be visible.
    let atlas_image = |rgba: [u8; 4]| {
        Arc::new(Image {
            width: 8,
            height: 8,
            rgba: rgba.repeat(64),
        })
    };
    let billboard = impostor_mesh(
        &ImpostorAtlas {
            settings: ImpostorSettings {
                frames: 2,
                frame_px: 4,
            },
            center: [0.5; 3],
            radius: 0.5,
            albedo: atlas_image([90, 125, 55, 255]),
            normal_depth: atlas_image([128, 128, 255, 128]),
        },
        [[0.0; 3], [1.0; 3]],
    )?;
    let mut scene = build_scene();
    let mut shapes = scene.shapes.to_vec();
    shapes.push(card_shape([0.0, 6.2, 0.0], 2.0, Arc::new(billboard)));
    scene.shapes = shapes.into();
    let outdoor = Arc::new(OutdoorScene {
        terrain_vertices: [[-12.0, -12.0], [-12.0, 12.0], [12.0, -12.0], [12.0, 12.0]]
            .map(|[x, z]| TerrainVertex {
                pos: [x, 1.0, z],
                normal: [0.0, 1.0, 0.0],
                weights: [1.0, 0.0, 0.0, 0.0],
                extra: [2.0, 1.0, 0.0, 0.5],
            })
            .to_vec(),
        terrain_indices: vec![0, 1, 2, 2, 1, 3],
        ..Default::default()
    });
    let atmo = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.30, 0.42, 0.65],
        ground_color: [0.08, 0.06, 0.05],
        foliage_lighting: FoliageLighting {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "agf-foliage-lazy-{}-{samples}-{stable_foliage}-{nonce}",
        std::process::id(),
    ));
    std::fs::create_dir(&dir)?;
    struct RemoveOverlay(std::path::PathBuf);
    impl Drop for RemoveOverlay {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = RemoveOverlay(dir.clone());
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let new_renderer = || -> Result<Renderer> {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_foliage_coverage(
            gpu,
            SIZE,
            None,
            samples,
            agf_render::FoliageOptions {
                stable_foliage,
                coverage_mips: false,
            },
        )?;
        r.set_shader_dir(&dir);
        r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
        r.environment = Some(Environment {
            azimuth: 1.45,
            elevation: -0.58,
            illuminance: 48_000.0,
            ambient: 40.0,
            shadows: false,
        });
        r.set_outdoor(Some(Arc::clone(&outdoor)));
        Ok(r)
    };

    // Edit a visible result outside the specialization anchors; both the default
    // and dedicated shaders are assembled from the same watched files.
    let cases = [
        (
            ShaderUnit::Models,
            "model.wgsl",
            "textured mesh foliage pipeline",
            "rgb*visibility_at(in.world)",
            "(rgb * 0.25 + vec3f(0.35, 0.0, 0.38))*visibility_at(in.world)",
        ),
        (
            ShaderUnit::Impostor,
            "impostor.wgsl",
            "tree impostor foliage pipeline",
            "rgb*visibility_at(surf)",
            "(rgb * 0.25 + vec3f(0.35, 0.0, 0.38))*visibility_at(surf)",
        ),
        (
            ShaderUnit::Outdoor,
            "outdoor.wgsl",
            "outdoor terrain foliage pipeline",
            "return terrain_shade(in, vec2f(0.62, 0.86), vec2f(0.64, 0.89));",
            "let lit = terrain_shade(in, vec2f(0.62, 0.86), vec2f(0.64, 0.89)); return vec4f(lit.rgb * 0.25 + vec3f(0.35, 0.0, 0.38), lit.a);",
        ),
    ];
    let thread = std::thread::current();
    let thread_name = thread.name().expect("named test thread");
    for (unit, file, pipeline, old, new) in cases {
        let count_creations = || {
            timing::records()
                .iter()
                .filter(|span| span.thread == thread_name && span.name == pipeline)
                .count()
        };
        let original = embedded_source(file).expect("registered WGSL");
        assert_eq!(original.matches(old).count(), 1, "{file}: probe edit anchor");
        let edited = original.replacen(old, new, 1);
        let path = dir.join(file);

        let start = count_creations();
        let mut hot = new_renderer()?;
        let adapter = hot.gpu.adapter.get_info();
        let before = render(&mut hot, &scene, atmo)?;
        assert_eq!(before.len(), (SIZE[0] * SIZE[1] * 4) as usize);
        let generation = hot.pipeline_generation;
        assert_eq!(
            count_creations(),
            start + 1,
            "{file}: prewarm dedicated pipeline"
        );
        std::fs::write(&path, edited)?;

        let rep = hot.poll_shader_hot_reload();
        assert!(rep.ok(), "{file}: {:?}", rep.failed_units);
        assert_eq!(rep.changed_files, [file]);
        assert_eq!(
            rep.rebuilt_units,
            [unit],
            "{file}: only the edited unit should rebuild"
        );
        assert_eq!(rep.pipeline_generation, generation + 1);
        assert_eq!(
            count_creations(),
            start + 1,
            "{file}: replacement must remain lazy"
        );
        let after_hot = render(&mut hot, &scene, atmo)?;
        hot.gpu.check()?;
        assert_eq!(
            count_creations(),
            start + 2,
            "{file}: draw must create a new dedicated pipeline"
        );
        assert_eq!(after_hot.len(), before.len());
        let changed = before
            .chunks_exact(4)
            .zip(after_hot.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            changed > 0,
            "{file}: the dedicated shader edit must change visible pixels"
        );
        drop(hot);

        let mut cold = new_renderer()?;
        assert_eq!(
            cold.gpu.adapter.get_info(),
            adapter,
            "{file}: same GPU and backend"
        );
        let after_cold = render(&mut cold, &scene, atmo)?;
        cold.gpu.check()?;
        assert_eq!(
            count_creations(),
            start + 3,
            "{file}: cold draw creates its own dedicated pipeline"
        );
        assert!(
            after_hot == after_cold,
            "{file}: hot and cold RGBA must match exactly"
        );
        drop(cold);
        std::fs::remove_file(path)?;
        eprintln!(
            "{file}: {:?} on {}, dedicated pipeline rebuilt; {changed} pixels changed, hot/cold 0 px",
            adapter.backend, adapter.name
        );
    }
    Ok(())
}
