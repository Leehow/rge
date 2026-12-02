#![cfg(feature = "gpu-tests")]

use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Image, Material, Mesh, Part, Vertex},
    visibility::VisibilityGrid,
};
use agf_render::{
    Atmosphere, Environment, Graphics, PointLight, PostFx, Renderer, SceneLightingExt, VfxEffect,
};
use anyhow::Result;
use rge_ui::{Color, DebugOverlay, Theme, UiDocument, UiEngine};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

fn make_box(min: [f32; 3], max: [f32; 3], color: [f32; 4]) -> Shape {
    Shape {
        placement: Default::default(),
        min,
        max,
        color,
        object: None,
        cell: None,
    }
}

fn diorama_camera(size: [u32; 2], focus: [f32; 3], distance: f32, pitch_rad: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad: 0.0,
        pitch_rad,
        ortho_height: 8.0,
        fov_y_rad: 0.78,
        near: 0.1,
        far: 80.0,
        controls: Controls {
            min_distance: 1.0,
            max_distance: 50.0,
            min_ortho_height: 1.0,
            max_ortho_height: 50.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, size)
}

fn pixel_at(pixels: &[u8], size: [u32; 2], x: u32, y: u32) -> [u8; 4] {
    let i = ((y.min(size[1] - 1) * size[0] + x.min(size[0] - 1)) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn mean_luma(pixels: &[u8]) -> f64 {
    let mut sum = 0.0f64;
    let count = (pixels.len() / 4).max(1) as f64;
    for px in pixels.as_chunks::<4>().0 {
        sum += 0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
    }
    sum / count
}

fn changed_pixel_count(a: &[u8], b: &[u8], threshold: u8) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(pa, pb)| {
            pa[0].abs_diff(pb[0]) > threshold
                || pa[1].abs_diff(pb[1]) > threshold
                || pa[2].abs_diff(pb[2]) > threshold
        })
        .count()
}

#[test]
fn point_light_illuminates_target_wall_and_obeys_fog_of_war_zero_leakage() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 192];
    let mut r = Renderer::new(gpu, size, None)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        illuminance: 0.0,
        ambient: 35.0,
        shadows: false,
        ..Default::default()
    });
    let cam = diorama_camera(size, [0.0, 0.5, 0.0], 9.0, -0.58);
    r.camera = Some(cam);

    // 4x4 visibility grid over [-4, 4] x [-4, 4] (cell_size = 2.0):
    // Left two columns (x < 0) are visible (2); right two columns (x >= 0) are unexplored (0).
    let mut cells = vec![0u8; 16];
    for row in 0..4 {
        cells[row * 4] = 2;
        cells[row * 4 + 1] = 2;
    }
    let grid = Arc::new(VisibilityGrid {
        size: [4, 4],
        origin: [-4.0, -4.0],
        cell_size: 2.0,
        cells,
    });

    let scene = Scene {
        bounds: [-4.0, -4.0, 4.0, 4.0],
        visibility: Some(grid),
        shapes: vec![
            // Stone floor
            make_box([-4.0, -0.2, -4.0], [4.0, 0.0, 4.0], [0.75, 0.75, 0.78, 1.0]),
            // Target back wall facing -Z (camera is at -Z looking toward +Z)
            make_box([-3.8, 0.0, 1.2], [3.8, 2.2, 1.7], [0.82, 0.80, 0.76, 1.0]),
        ]
        .into(),
    };
    let vp = [0, 0, size[0], size[1]];

    // 1. Baseline: no dynamic lights
    r.set_lighting_ext(SceneLightingExt::default());
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let baseline = r.capture()?.pixels;

    let [wx, wy] = cam.project([-1.8, 0.8, 1.2]).map(|v| v as u32);
    let [hx, hy] = cam.project([1.8, 0.8, 1.2]).map(|v| v as u32);
    let base_wall = pixel_at(&baseline, size, wx, wy);
    let hidden_wall = pixel_at(&baseline, size, hx, hy);
    assert_eq!(hidden_wall[0..3], [0, 0, 0], "unexplored wall must be pure black");

    // 2. Visible warm orange point light near visible wall
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![PointLight::omni(
            [-1.8, 0.9, 0.2],
            7.0,
            [1.0, 0.55, 0.18],
            16.0,
        )],
        atmosphere: Atmosphere::default(),
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let lit = r.capture()?.pixels;
    let lit_wall = pixel_at(&lit, size, wx, wy);
    assert!(
        lit_wall[0] > base_wall[0].saturating_add(55) && lit_wall[0] > lit_wall[2].saturating_add(25),
        "visible point light must warmly illuminate target wall: base={base_wall:?} lit={lit_wall:?}"
    );
    assert_eq!(
        pixel_at(&lit, size, hx, hy)[0..3],
        [0, 0, 0],
        "unexplored wall must remain pure black even under strong nearby visible light"
    );

    // 3. CRITICAL FOG-OF-WAR ZERO-LEAKAGE:
    // Place an ultra-bright point light just inside the unexplored cell (x = 0.35, level == 0)
    // with range 10.0. It must produce ZERO pixel change anywhere in the entire frame!
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![PointLight::omni(
            [0.35, 0.9, 0.2],
            10.0,
            [1.0, 0.8, 0.3],
            60.0,
        )],
        atmosphere: Atmosphere::default(),
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let hidden_light = r.capture()?.pixels;
    assert_eq!(
        hidden_light, baseline,
        "point light inside unexplored fog cell must NEVER leak onto visible geometry"
    );

    // 4. Spotlight cone test: aiming toward the visible wall illuminates it; aiming away does not
    let mut spot = PointLight::omni([-1.8, 0.9, 0.0], 8.0, [0.4, 0.8, 1.0], 20.0);
    spot.spot_dir = [0.0, 0.0, 1.0];
    spot.spot_cos_outer = 0.75;
    spot.spot_cos_inner = 0.92;
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![spot],
        atmosphere: Atmosphere::default(),
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let spot_toward = pixel_at(&r.capture()?.pixels, size, wx, wy);

    spot.spot_dir = [0.0, 0.0, -1.0];
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![spot],
        atmosphere: Atmosphere::default(),
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let spot_away = pixel_at(&r.capture()?.pixels, size, wx, wy);
    assert!(
        spot_toward[2] > spot_away[2].saturating_add(45),
        "spotlight must illuminate inside cone and not behind: toward={spot_toward:?} away={spot_away:?}"
    );

    // 5. Atmosphere (hemisphere + fog) lifts visible geometry while keeping unexplored strictly black
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![],
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.35, 0.45, 0.65],
            ground_color: [0.18, 0.14, 0.10],
            env_spec_strength: 0.4,
            fog_color: [0.08, 0.12, 0.20],
            fog_density: 0.08,
            fog_height_falloff: 0.3,
            fog_start: 2.0,
            ..Default::default()
        },
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let atmo = r.capture()?.pixels;
    let atmo_wall = pixel_at(&atmo, size, wx, wy);
    assert!(
        atmo_wall[2] > base_wall[2].saturating_add(20),
        "hemisphere+fog atmosphere should lift visible wall: base={base_wall:?} atmo={atmo_wall:?}"
    );
    assert_eq!(
        pixel_at(&atmo, size, hx, hy)[0..3],
        [0, 0, 0],
        "atmosphere fog must NEVER leak into unexplored fog-of-war cells"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn diorama_hdr_bloom_and_aces_produce_glowing_halo_and_support_msaa_resize() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 256];
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        illuminance: 0.0,
        ambient: 0.0,
        shadows: false,
        ..Default::default()
    });
    r.camera = Some(Camera::fit([-4.0, -4.0, 4.0, 4.0], size, Mode::Map));

    // Tiny intense HDR emissive square at the center of a pitch-black frame
    let white = Arc::new(Image {
        width: 1,
        height: 1,
        rgba: vec![255, 255, 255, 255],
    });
    let verts = [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, 0.0]]
        .map(|position| Vertex {
            position,
            normal: [0.0, 1.0, 0.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            uv: [0.5, 0.5],
            uv1: [0.5, 0.5],
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        })
        .to_vec();
    let emissive_mesh = Arc::new(Mesh {
        rig: None,
        bounds: [[0.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        parts: vec![Part {
            weather_masks: None,
            vertices: verts,
            indices: vec![0, 1, 2, 0, 2, 3],
            material: Material {
                texture: Some(white),
                base: [0.0, 0.0, 0.0, 1.0],
                emissive: [12.0, 5.5, 1.2],
                double_sided: true,
                ..Default::default()
            },
        }],
        ..Default::default()
    });
    let scene = Scene {
        bounds: [-4.0, -4.0, 4.0, 4.0],
        visibility: None,
        shapes: vec![Shape {
            placement: Placement {
                mesh: Some(emissive_mesh),
                ..Default::default()
            },
            min: [-0.35, 0.0, -0.35],
            max: [0.35, 0.0, 0.35],
            color: [1.0; 4],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let vp = [0, 0, size[0], size[1]];

    // Without PostFx (classic Reinhard)
    r.set_post_fx(PostFx::default());
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let no_bloom = r.capture()?.pixels;

    // With PostFx diorama_hdr (4-level Dual-Kawase Bloom + ACES Filmic)
    let mut hdr = PostFx::diorama_hdr();
    hdr.bloom_intensity = 0.85;
    hdr.bloom_threshold = 0.8;
    hdr.vignette = 0.0;
    r.set_post_fx(hdr);
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let with_bloom = r.capture()?.pixels;

    // Sample a halo ring ~20 pixels outside the ~22px-wide emissive square (center is 128, 128)
    let halo_offsets = [(20i32, 0i32), (-20, 0), (0, 20), (0, -20), (16, 16), (-16, -16)];
    let avg_r = |px: &[u8]| -> f64 {
        halo_offsets
            .iter()
            .map(|(dx, dy)| f64::from(pixel_at(px, size, (128 + dx) as u32, (128 + dy) as u32)[0]))
            .sum::<f64>()
            / halo_offsets.len() as f64
    };
    let halo_before = avg_r(&no_bloom);
    let halo_after = avg_r(&with_bloom);
    assert!(
        halo_before < 2.0 && halo_after > 25.0,
        "Dual-Kawase HDR Bloom must create glowing halo outside bright source: before={halo_before:.1} after={halo_after:.1}"
    );

    // Resize while PostFx is active to confirm Bloom pyramid rebuilds cleanly with 0 GPU errors
    r.resize([193, 129])?;
    r.camera = Some(Camera::fit([-4.0, -4.0, 4.0, 4.0], [193, 129], Mode::Map));
    r.draw(&scene, Mode::Diorama, [0, 0, 193, 129], false, None, None)?;
    let resized = r.capture()?;
    assert_eq!(resized.size, [193, 129]);
    r.gpu.check()?;
    Ok(())
}

#[test]
fn brazier_flame_arcane_fireball_and_coc_gunshot_render_deterministically() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [320, 200];
    let mut r = Renderer::new(gpu, size, None)?;
    r.clear_rgba = [0.008, 0.012, 0.02, 1.0];
    r.environment = Some(Environment {
        illuminance: 0.0,
        ambient: 28.0,
        shadows: false,
        ..Default::default()
    });
    r.set_post_fx(PostFx::diorama_hdr());
    let cam = diorama_camera(size, [0.0, 0.6, 0.0], 9.5, -0.52);
    r.camera = Some(cam);
    let vp = [0, 0, size[0], size[1]];

    let hall = Scene {
        bounds: [-5.0, -5.0, 5.0, 5.0],
        visibility: None,
        shapes: vec![
            // Dungeon floor
            make_box([-5.0, -0.2, -5.0], [5.0, 0.0, 5.0], [0.52, 0.50, 0.48, 1.0]),
            // Stone target pillar on the right
            make_box([2.7, 0.0, -0.6], [3.5, 2.4, 0.6], [0.60, 0.58, 0.55, 1.0]),
            // Stone pillar in background
            make_box([-0.5, 0.0, 2.2], [0.5, 2.6, 3.0], [0.56, 0.55, 0.54, 1.0]),
        ]
        .into(),
    };

    // Baseline dark hall (no VFX)
    r.set_vfx(vec![]);
    r.time_seconds = 0.0;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let dark_hall = r.capture()?.pixels;
    let dark_luma = mean_luma(&dark_hall);

    // === 1. BrazierFlame: looping fire + sparks + smoke + auto dynamic flickering light + O(1) seek ===
    r.set_vfx(vec![VfxEffect::BrazierFlame {
        pos: [0.0, 0.25, 0.0],
        scale: 1.0,
        seed: 42,
    }]);
    assert_eq!(r.collect_vfx_lights(0.0).len(), 1);
    r.time_seconds = 0.2;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let brazier_a = r.capture()?.pixels;
    r.time_seconds = 0.75;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let brazier_b = r.capture()?.pixels;
    r.time_seconds = 0.2;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let brazier_a_seek = r.capture()?.pixels;

    assert!(
        mean_luma(&brazier_a) > dark_luma + 3.0,
        "brazier flame + dynamic torchlight must brighten dark hall: dark={dark_luma:.2} lit={:.2}",
        mean_luma(&brazier_a)
    );
    assert!(
        changed_pixel_count(&brazier_a, &brazier_b, 3) > 80,
        "brazier flame must animate over time"
    );
    assert_eq!(
        brazier_a, brazier_a_seek,
        "brazier flame seek(t) must be 100% deterministic bit-for-bit"
    );

    // === 2. ArcaneFireball: Phase 1 (Cast Circle), Phase 2 (Mid-Flight), Phase 3 (Impact Explosion) ===
    let fireball = VfxEffect::ArcaneFireball {
        origin: [-2.4, 0.85, 0.0],
        target: [2.4, 0.65, 0.0],
        start_sec: 1.0,
        flight_dur: 0.6,
        seed: 77,
    };
    r.set_vfx(vec![fireball]);
    assert!(r.collect_vfx_lights(0.5).is_empty(), "spell inactive before start_sec");

    // Phase 1: Magic circle under caster (t = 1.15)
    assert!(!r.collect_vfx_lights(1.15).is_empty());
    r.time_seconds = 1.15;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let fb_cast = r.capture()?.pixels;

    // Phase 2: Mid-flight meteor + comet ribbons + moving light (t = 1.55)
    assert!(!r.collect_vfx_lights(1.55).is_empty());
    r.time_seconds = 1.55;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let fb_flight = r.capture()?.pixels;

    // Phase 3: Impact shockwave + 120ms flash + 160 sparks + plumes (impact at 1.85 -> t = 1.92)
    assert!(
        r.collect_vfx_lights(1.92).len() >= 2,
        "impact should emit flash + afterglow lights"
    );
    r.time_seconds = 1.92;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let fb_impact = r.capture()?.pixels;

    // Seek back to cast timestamp -> must match bit-for-bit
    r.time_seconds = 1.15;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let fb_cast_seek = r.capture()?.pixels;

    assert!(
        changed_pixel_count(&dark_hall, &fb_cast, 6) > 150,
        "fireball Phase 1 cast circle must be clearly visible"
    );
    assert!(
        changed_pixel_count(&fb_cast, &fb_flight, 8) > 200,
        "fireball Phase 2 mid-flight must differ dramatically from cast phase"
    );
    assert!(
        changed_pixel_count(&fb_flight, &fb_impact, 8) > 400
            && mean_luma(&fb_impact) > dark_luma + 8.0,
        "fireball Phase 3 impact explosion + flash must blaze brightly"
    );
    assert_eq!(fb_cast, fb_cast_seek, "fireball seek(t) must be bit-for-bit deterministic");

    // === 3. CocGunshot: Starburst Muzzle Flash + 70ms Room Light + Tracer + Ricochet Sparks + Gunsmoke ===
    let gunshot = VfxEffect::CocGunshot {
        origin: [-2.2, 1.0, 0.0],
        target: [2.6, 1.0, 0.0],
        start_sec: 2.0,
        seed: 1925,
    };
    r.set_vfx(vec![gunshot]);
    let flash_lights = r.collect_vfx_lights(2.022);
    assert!(
        flash_lights.iter().any(|l| l.intensity > 8.0),
        "gunshot must emit piercing warm-white muzzle flash point light at t+22ms"
    );
    assert!(
        r.collect_vfx_lights(2.35).is_empty(),
        "gunshot flash lights must extinguish after impact"
    );

    // Muzzle flash + golden tracer + room-illuminating point flash (t = 2.022)
    r.time_seconds = 2.022;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let gun_flash = r.capture()?.pixels;

    // Ricochet sparks + billowing gunsmoke (t = 2.28)
    r.time_seconds = 2.28;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let gun_sparks_smoke = r.capture()?.pixels;

    // Lingering blue-gray gunsmoke (t = 2.95)
    r.time_seconds = 2.95;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let gun_smoke_late = r.capture()?.pixels;

    // Deterministic seek back to muzzle flash
    r.time_seconds = 2.022;
    r.draw(&hall, Mode::Diorama, vp, false, None, None)?;
    let gun_flash_seek = r.capture()?.pixels;

    assert!(
        mean_luma(&gun_flash) > dark_luma + 10.0,
        "CoC muzzle flash must illuminate dark stone hall: dark={dark_luma:.2} flash={:.2}",
        mean_luma(&gun_flash)
    );
    assert!(
        changed_pixel_count(&dark_hall, &gun_sparks_smoke, 4) > 80,
        "CoC ricochet sparks and gunsmoke must remain visible after muzzle flash fades"
    );
    assert!(
        changed_pixel_count(&gun_flash, &gun_sparks_smoke, 8) > 300
            && changed_pixel_count(&gun_sparks_smoke, &gun_smoke_late, 3) > 50,
        "CoC gunshot timestamps must evolve cleanly from flash -> sparks/smoke -> drifting smoke"
    );
    assert_eq!(
        gun_flash, gun_flash_seek,
        "CoC gunshot seek(t) must be bit-for-bit deterministic"
    );

    // === 4. Fog-of-war zero-leakage for VFX (particles + auto-emitted PointLight!) ===
    let mut fog_cells = vec![0u8; 16];
    for row in 0..4 {
        fog_cells[row * 4] = 2;
        fog_cells[row * 4 + 1] = 2;
    }
    let fog_scene = Scene {
        bounds: hall.bounds,
        visibility: Some(Arc::new(VisibilityGrid {
            size: [4, 4],
            origin: [-4.0, -4.0],
            cell_size: 2.0,
            cells: fog_cells,
        })),
        shapes: hall.shapes.clone(),
    };
    r.set_post_fx(PostFx::default());
    r.set_vfx(vec![]);
    r.time_seconds = 0.5;
    r.draw(&fog_scene, Mode::Diorama, vp, false, None, None)?;
    let fog_baseline = r.capture()?.pixels;

    // Place a blazing BrazierFlame + Fireball explosion INSIDE the unexplored right half (x > 0)
    r.set_vfx(vec![VfxEffect::BrazierFlame {
        pos: [1.2, 0.3, 0.0],
        scale: 1.5,
        seed: 99,
    }]);
    r.draw(&fog_scene, Mode::Diorama, vp, false, None, None)?;
    let fog_hidden_vfx = r.capture()?.pixels;
    assert_eq!(
        fog_hidden_vfx, fog_baseline,
        "VFX particles and auto-emitted lights inside unexplored fog must NEVER leak pixels"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn draw_rge_ui_invalidates_scene_cache_when_lights_post_fx_or_vfx_change() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 160];
    let mut r = Renderer::new(gpu, size, None)?;
    r.environment = Some(Environment {
        illuminance: 0.0,
        ambient: 30.0,
        shadows: false,
        ..Default::default()
    });
    r.camera = Some(diorama_camera(size, [0.0, 0.4, 0.0], 7.0, -0.55));

    let scene = Scene {
        bounds: [-4.0, -4.0, 4.0, 4.0],
        visibility: None,
        shapes: vec![make_box(
            [-3.0, -0.2, -3.0],
            [3.0, 0.0, 3.0],
            [0.65, 0.65, 0.65, 1.0],
        )]
        .into(),
    };

    let mut theme: Theme = serde_json::from_value(serde_json::json!({
        "name": "vfx-ui-test",
        "tokens": {}
    }))?;
    theme.images.clear();
    let doc: UiDocument = serde_json::from_value(serde_json::json!({
        "schema_version": "rge-ui/0.1",
        "root": {
            "id": "vp",
            "kind": "viewport",
            "viewport_scene": "main",
            "style": { "width": "100%", "height": "100%" }
        }
    }))?;
    let mut ui = UiEngine::new(doc, theme, PathBuf::from("."))?;
    let (display, _) = ui.frame([size[0] as f32, size[1] as f32], 1.0, DebugOverlay::default());

    let render_ui = |r: &mut Renderer| -> Result<Vec<u8>> {
        let sub = r.draw_rge_ui(
            Some((&scene, Mode::Diorama)),
            &display,
            &ui.theme,
            &ui.base_dir,
            &ui.text,
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            &HashMap::new(),
            None,
            false,
        )?;
        r.gpu.wait(sub)?;
        Ok(r.capture()?.pixels)
    };

    let f0 = render_ui(&mut r)?;

    // Adding a dynamic light must invalidate scene_sdr_key immediately
    r.set_lighting_ext(SceneLightingExt {
        lights: vec![PointLight::omni([0.0, 0.8, 0.0], 7.0, [1.0, 0.5, 0.2], 12.0)],
        atmosphere: Atmosphere::default(),
    });
    let f1 = render_ui(&mut r)?;
    assert!(
        changed_pixel_count(&f0, &f1, 10) > 200,
        "draw_rge_ui must invalidate scene cache when dynamic lights change"
    );

    // Enabling PostFx HDR must invalidate scene_sdr_key immediately
    r.set_post_fx(PostFx::diorama_hdr());
    let f2 = render_ui(&mut r)?;
    assert!(
        changed_pixel_count(&f1, &f2, 3) > 100,
        "draw_rge_ui must invalidate scene cache when PostFx changes"
    );

    // Adding a live BrazierFlame + advancing time_seconds must animate without force_reload_assets
    r.set_vfx(vec![VfxEffect::BrazierFlame {
        pos: [0.0, 0.1, 0.0],
        scale: 1.0,
        seed: 7,
    }]);
    r.time_seconds = 0.1;
    let f3 = render_ui(&mut r)?;
    r.time_seconds = 0.6;
    let f4 = render_ui(&mut r)?;
    assert!(
        changed_pixel_count(&f3, &f4, 3) > 50,
        "draw_rge_ui must re-render active VFX as time_seconds ticks"
    );

    r.gpu.check()?;
    Ok(())
}
