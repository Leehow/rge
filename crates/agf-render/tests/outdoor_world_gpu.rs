#![cfg(feature = "gpu-tests")]

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    visibility::VisibilityGrid,
};
use agf_render::{
    Environment, Graphics, GrassInstance, OutdoorScene, OutdoorSky, OutdoorWater, PostFx, Renderer,
    TerrainVertex, WaterVertex,
};
use anyhow::Result;
use rge_ui::{Color, DebugOverlay, Theme, UiDocument, UiEngine};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

fn outdoor_camera(
    size: [u32; 2],
    focus: [f32; 3],
    distance: f32,
    yaw_rad: f32,
    pitch_rad: f32,
) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad,
        pitch_rad,
        ortho_height: 16.0,
        fov_y_rad: 0.82,
        near: 0.2,
        far: 240.0,
        controls: Controls {
            min_distance: 1.0,
            max_distance: 120.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, size)
}

fn terrain_height(x: f32, z: f32) -> f32 {
    // Deep scenic pond basin centered at (0, 2) with radius ~7.5m, surrounded by rolling hills
    let dx = x;
    let dz = z - 2.0;
    let r2 = dx * dx + dz * dz;
    let pond_mask = (-r2 / 34.0).exp();
    let hills = 1.25
        + 1.45 * (x * 0.14).sin() * (z * 0.12).cos()
        + 0.85 * ((x + z) * 0.09).cos()
        + 0.015 * (z - 8.0).max(0.0).powi(2).min(400.0)
        + 0.012 * (x.abs() - 10.0).max(0.0).powi(2).min(400.0);
    hills * (1.0 - pond_mask) - 2.4 * pond_mask
}

fn build_valley_outdoor_scene(grass_count: usize) -> OutdoorScene {
    let grid = 48usize;
    let half = 24.0f32;
    let step = (2.0 * half) / grid as f32;
    let water_level = 0.0f32;

    let mut terrain_vertices = Vec::with_capacity((grid + 1) * (grid + 1));
    let mut terrain_indices = Vec::with_capacity(grid * grid * 6);

    for iz in 0..=grid {
        for ix in 0..=grid {
            let x = -half + ix as f32 * step;
            let z = -half + iz as f32 * step;
            let y = terrain_height(x, z);

            let eps = 0.25;
            let hx = terrain_height(x + eps, z) - terrain_height(x - eps, z);
            let hz = terrain_height(x, z + eps) - terrain_height(x, z - eps);
            let n = glam::Vec3::new(-hx, 2.0 * eps, -hz).normalize();

            // Biome weights: [grass, road_cobble, sand_shore, forest_litter]
            let road_dist = (z + 8.0 - 2.0 * (x * 0.18).sin()).abs();
            let road_w = (1.0 - (road_dist / 2.2).clamp(0.0, 1.0)).powi(2);
            let sand_w = (1.0 - ((y - water_level).abs() / 0.85).clamp(0.0, 1.0)).powi(2);
            let forest_w = ((x - 10.0) / 8.0).clamp(0.0, 1.0);
            let grass_w = (1.0 - (road_w + sand_w + forest_w).min(0.95)).max(0.05);

            let wetness = (1.0 - ((y - water_level) / 0.55).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let macro_var = ((x * 0.23).sin() * (z * 0.19).cos() * 0.5 + 0.5).clamp(0.0, 1.0);

            terrain_vertices.push(TerrainVertex {
                pos: [x, y, z],
                normal: n.to_array(),
                weights: [grass_w, road_w, sand_w, forest_w],
                extra: [y - water_level, 0.92, wetness, macro_var],
            });
        }
    }

    let stride = (grid + 1) as u32;
    for iz in 0..grid as u32 {
        for ix in 0..grid as u32 {
            let i0 = iz * stride + ix;
            let i1 = i0 + 1;
            let i2 = i0 + stride;
            let i3 = i2 + 1;
            terrain_indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
        }
    }

    // Water surface over the central pond basin
    let wgrid = 28usize;
    let whalf = 12.0f32;
    let wstep = (2.0 * whalf) / wgrid as f32;
    let mut water_vertices = Vec::with_capacity((wgrid + 1) * (wgrid + 1));
    let mut water_indices = Vec::with_capacity(wgrid * wgrid * 6);

    for iz in 0..=wgrid {
        for ix in 0..=wgrid {
            let x = -whalf + ix as f32 * wstep;
            let z = 2.0 - whalf + iz as f32 * wstep;
            let ty = terrain_height(x, z);
            let depth = (water_level - ty).max(0.0);
            let shore_dist = (depth * 2.5).min(6.0);
            let lily_mask = if x < -1.0 && depth > 0.15 { 0.85 } else { 0.1 };
            water_vertices.push(WaterVertex {
                pos: [x, water_level, z],
                depth,
                shore_dist,
                flow: [0.35, 0.15],
                lily_mask,
            });
        }
    }

    let wstride = (wgrid + 1) as u32;
    for iz in 0..wgrid as u32 {
        for ix in 0..wgrid as u32 {
            let i0 = iz * wstride + ix;
            let i1 = i0 + 1;
            let i2 = i0 + wstride;
            let i3 = i2 + 1;
            if water_vertices[i0 as usize].depth > 0.0
                || water_vertices[i1 as usize].depth > 0.0
                || water_vertices[i2 as usize].depth > 0.0
                || water_vertices[i3 as usize].depth > 0.0
            {
                water_indices.extend_from_slice(&[i0, i2, i1, i1, i2, i3]);
            }
        }
    }

    // Deterministic grass/reed/barley/wildflower scatter on dry meadow & shore banks
    let mut grass = Vec::with_capacity(grass_count);
    let mut state = 0x1234_5678u32;
    let mut next_f = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0
    };
    let mut attempts = 0usize;
    while grass.len() < grass_count && attempts < grass_count * 6 {
        attempts += 1;
        let x = (next_f() * 2.0 - 1.0) * 18.0;
        let z = (next_f() * 2.0 - 1.0) * 18.0;
        let y = terrain_height(x, z);
        if y < water_level + 0.12 {
            continue;
        }
        let kind = if y < water_level + 0.45 {
            1.0 // lakeside reed
        } else {
            let r = next_f();
            if r < 0.65 {
                0.0 // meadow grass
            } else if r < 0.85 {
                2.0 // golden barley
            } else {
                3.0 // wildflower
            }
        };
        let scale = 0.55 + next_f() * 0.55;
        let yaw = next_f() * std::f32::consts::TAU;
        let hue_var = next_f();
        let height_scale = 0.75 + next_f() * 0.65;
        grass.push(GrassInstance {
            pos_scale: [x, y, z, scale],
            yaw_kind_var: [yaw, kind, hue_var, height_scale],
        });
    }

    OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: None,
        water: OutdoorWater::default(),
        river_water: None,
        wind_strength: 0.65,
        wind_dir: [0.85, 0.52],
        wind: None,
        terrain_vertices,
        terrain_indices,
        water_vertices,
        water_indices,
        water_near_counts: None,
        grass,
        terrain_layers: None,
        heightfield: None,
        forest: None,
        gpu_grass: None,
        revision: 1,
    }
}

fn mean_rgb_region(pixels: &[u8], size: [u32; 2], y0: u32, y1: u32) -> [f64; 3] {
    let mut sum = [0.0f64; 3];
    let mut count = 0u64;
    for y in y0..y1.min(size[1]) {
        for x in 0..size[0] {
            let idx = ((y * size[0] + x) * 4) as usize;
            sum[0] += f64::from(pixels[idx]);
            sum[1] += f64::from(pixels[idx + 1]);
            sum[2] += f64::from(pixels[idx + 2]);
            count += 1;
        }
    }
    let denom = count.max(1) as f64;
    [sum[0] / denom, sum[1] / denom, sum[2] / denom]
}

fn changed_pixel_count_region(
    a: &[u8],
    b: &[u8],
    size: [u32; 2],
    y0: u32,
    y1: u32,
    threshold: u8,
) -> usize {
    let mut changed = 0usize;
    for y in y0..y1.min(size[1]) {
        for x in 0..size[0] {
            let idx = ((y * size[0] + x) * 4) as usize;
            if a[idx].abs_diff(b[idx]) > threshold
                || a[idx + 1].abs_diff(b[idx + 1]) > threshold
                || a[idx + 2].abs_diff(b[idx + 2]) > threshold
            {
                changed += 1;
            }
        }
    }
    changed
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
fn outdoor_sky_terrain_water_and_grass_render_at_4x_msaa_with_hdr_and_animate_deterministically()
-> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [320, 200];
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.45,
        elevation: -0.52,
        illuminance: 22000.0,
        ambient: 120.0,
        shadows: true,
    });
    r.set_post_fx(PostFx::diorama_hdr());

    let scene = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        visibility: None,
        shapes: vec![Shape {
            placement: Default::default(),
            min: [-1.5, 0.0, -10.5],
            max: [1.5, 3.2, -7.5],
            color: [0.76, 0.72, 0.65, 1.0],
            object: None,
            cell: None,
        }]
        .into(),
    };
    let vp = [0, 0, size[0], size[1]];

    // Baseline WITHOUT outdoor mode so we can confirm set_outdoor(None) restores it bit-for-bit
    let cam_vista = outdoor_camera(size, [0.0, 1.5, 4.0], 20.0, 0.0, -0.18);
    r.camera = Some(cam_vista);
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let baseline_no_outdoor = r.capture()?.pixels;

    // 1. Enable full outdoor valley (sky + rolling terrain + pond + 2,000 grass tufts)
    let outdoor = Arc::new(build_valley_outdoor_scene(2_000));
    r.set_outdoor(Some(Arc::clone(&outdoor)));
    assert!(r.outdoor().is_some());

    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let vista_t0 = r.capture()?.pixels;

    // Top band must be genuine daylight blue sky (B > R and well above black clear color)
    let top_sky = mean_rgb_region(&vista_t0, size, 0, 42);
    let bottom_ground = mean_rgb_region(&vista_t0, size, 130, 195);
    assert!(
        top_sky[2] > 110.0 && top_sky[2] > top_sky[0] + 20.0,
        "top sky pixels must be daylight blue sky, got RGB={top_sky:?}"
    );
    assert!(
        (top_sky[2] - bottom_ground[2]).abs() > 25.0 || (top_sky[1] - bottom_ground[1]).abs() > 20.0,
        "top sky ({top_sky:?}) must differ clearly from bottom terrain/water ({bottom_ground:?})"
    );

    if let Ok(dir) = std::env::var("OUTDOOR_PREVIEW_DIR") {
        let dir = PathBuf::from(dir);
        let hi_size = [960, 540];
        let mut hr = Renderer::with_samples(
            Graphics::connect(&instance, None)?,
            hi_size,
            None,
            4,
        )?;
        hr.environment = Some(Environment {
            azimuth: 2.55,
            elevation: -0.34,
            illuminance: 24000.0,
            ambient: 110.0,
            shadows: true,
        });
        hr.set_post_fx(PostFx::diorama_hdr());
        let hi_outdoor = Arc::new(build_valley_outdoor_scene(18_000));
        hr.set_outdoor(Some(Arc::clone(&hi_outdoor)));
        hr.camera = Some(outdoor_camera(hi_size, [0.0, 1.4, 3.0], 19.0, 0.08, -0.22));
        hr.time_seconds = 1.2;
        hr.draw(&scene, Mode::Diorama, [0, 0, hi_size[0], hi_size[1]], false, None, None)?;
        hr.capture()?.save(&dir.join("outdoor_daylight.png"))?;

        let mut gh = (*hi_outdoor).clone();
        gh.sky = OutdoorSky::golden_hour();
        gh.revision = 99;
        hr.set_outdoor(Some(Arc::new(gh)));
        hr.environment = Some(Environment {
            azimuth: 2.75,
            elevation: -0.20,
            illuminance: 22000.0,
            ambient: 95.0,
            shadows: true,
        });
        hr.draw(&scene, Mode::Diorama, [0, 0, hi_size[0], hi_size[1]], false, None, None)?;
        hr.capture()?.save(&dir.join("outdoor_golden_hour.png"))?;
    }

    // Golden hour preset must noticeably warm the sky relative to daylight
    let mut golden = (*outdoor).clone();
    golden.sky = OutdoorSky::golden_hour();
    golden.revision = 2;
    r.set_outdoor(Some(Arc::new(golden)));
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let vista_golden = r.capture()?.pixels;
    let golden_sky = mean_rgb_region(&vista_golden, size, 10, 70);
    let daylight_sky = mean_rgb_region(&vista_t0, size, 10, 70);
    assert!(
        golden_sky[0] > daylight_sky[0] + 15.0,
        "golden_hour sky should be warmer/redder than daylight: golden={golden_sky:?} daylight={daylight_sky:?}"
    );

    // 2. Water pond view: verify reflections/glints & deterministic wave animation (t=0.0 vs t=1.5)
    r.set_outdoor(Some(Arc::clone(&outdoor)));
    let cam_water = outdoor_camera(size, [0.0, 0.0, 2.0], 11.5, 0.1, -0.45);
    r.camera = Some(cam_water);
    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let water_t0 = r.capture()?.pixels;

    r.time_seconds = 1.5;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let water_t15 = r.capture()?.pixels;

    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let water_t0_repeat = r.capture()?.pixels;

    assert_eq!(
        water_t0, water_t0_repeat,
        "water frame at t=0.0 must be bit-for-bit deterministic on re-render"
    );
    let water_changed = changed_pixel_count_region(&water_t0, &water_t15, size, 60, 175, 2);
    assert!(
        water_changed > 200,
        "water waves/sparkles/foam must animate cleanly between t=0.0 and t=1.5 (changed={water_changed})"
    );
    // Water surface must reflect sky brightness (not dark void)
    let water_mid = mean_rgb_region(&water_t0, size, 75, 145);
    assert!(
        water_mid[1] > 40.0 && water_mid[2] > 55.0,
        "water pixels should reflect bright sky/glints, got RGB={water_mid:?}"
    );

    // 3. Close-up meadow grass view: verify wind sway animation (t=0.0 vs t=1.2) and bit-for-bit determinism
    let mut grass_only = (*outdoor).clone();
    grass_only.water_vertices.clear();
    grass_only.water_indices.clear();
    grass_only.sky.cloud_speed = 0.0; // isolate grass sway from cloud drift!
    grass_only.wind_strength = 1.1;
    grass_only.revision = 3;
    r.set_outdoor(Some(Arc::new(grass_only)));

    let cam_grass = outdoor_camera(size, [8.0, 1.2, -6.0], 6.5, 0.25, -0.42);
    r.camera = Some(cam_grass);
    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let grass_t0 = r.capture()?.pixels;

    r.time_seconds = 1.2;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let grass_t12 = r.capture()?.pixels;

    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let grass_t0_repeat = r.capture()?.pixels;

    assert_eq!(
        grass_t0, grass_t0_repeat,
        "grass sway frame at t=0.0 must be bit-for-bit identical on re-render"
    );
    let grass_changed = changed_pixel_count(&grass_t0, &grass_t12, 3);
    assert!(
        grass_changed > 80,
        "wind-swaying grass instances must animate cleanly between t=0.0 and t=1.2 (changed={grass_changed})"
    );

    // 4. Turning set_outdoor(None) must restore original non-outdoor rendering bit-for-bit
    r.set_outdoor(None);
    assert!(r.outdoor().is_none());
    r.camera = Some(cam_vista);
    r.time_seconds = 0.0;
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let restored = r.capture()?.pixels;
    assert_eq!(
        restored, baseline_no_outdoor,
        "set_outdoor(None) must restore non-outdoor rendering cleanly and bit-for-bit"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn outdoor_draw_rge_ui_invalidates_cache_on_outdoor_and_time_changes() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 160];
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.5,
        elevation: -0.55,
        illuminance: 20000.0,
        ambient: 110.0,
        shadows: true,
    });
    r.set_post_fx(PostFx::diorama_hdr());
    r.camera = Some(outdoor_camera(size, [0.0, 0.6, 2.0], 14.0, 0.0, -0.32));

    let scene = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        visibility: None,
        shapes: Vec::new().into(),
    };

    let mut theme: Theme = serde_json::from_value(serde_json::json!({
        "name": "outdoor-ui-test",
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

    // Frame 0: no outdoor scene -> dark empty scene
    let f0 = render_ui(&mut r)?;

    // Frame 1: attach outdoor scene -> must immediately invalidate SceneSdrKey
    let outdoor = Arc::new(build_valley_outdoor_scene(1_200));
    r.set_outdoor(Some(outdoor));
    r.time_seconds = 0.0;
    let f1 = render_ui(&mut r)?;
    assert!(
        changed_pixel_count(&f0, &f1, 15) > 5_000,
        "draw_rge_ui must invalidate scene cache when set_outdoor(Some) is called"
    );

    // Frame 2: advance time_seconds -> must re-render animated outdoor water/clouds/grass!
    r.time_seconds = 2.0;
    let f2 = render_ui(&mut r)?;
    let anim_diff = changed_pixel_count(&f1, &f2, 2);
    assert!(
        anim_diff > 150,
        "draw_rge_ui must animate active outdoor scene as time_seconds ticks (diff={anim_diff})"
    );

    // Frame 3: disable outdoor scene -> must immediately invalidate cache back to f0
    r.set_outdoor(None);
    let f3 = render_ui(&mut r)?;
    assert_eq!(
        f3, f0,
        "draw_rge_ui must restore cached non-outdoor scene when set_outdoor(None) is called"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn outdoor_supports_30k_instanced_grass_and_obeys_fog_of_war() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 160];
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.environment = Some(Environment {
        azimuth: 0.6,
        elevation: -0.6,
        illuminance: 20000.0,
        ambient: 100.0,
        shadows: true,
    });
    r.set_post_fx(PostFx::diorama_hdr());
    r.camera = Some(outdoor_camera(size, [0.0, 1.0, 0.0], 18.0, 0.0, -0.55));

    // 30,000 grass instances in 1 single instanced draw call
    let outdoor = Arc::new(build_valley_outdoor_scene(30_000));
    assert!(
        outdoor.grass.len() >= 25_000,
        "expected dense grass field, got {}",
        outdoor.grass.len()
    );
    r.set_outdoor(Some(outdoor));

    // Fog-of-war grid where the entire terrain is unexplored (level 0)
    let fog = Arc::new(VisibilityGrid {
        size: [4, 4],
        origin: [-24.0, -24.0],
        cell_size: 12.0,
        cells: vec![0u8; 16],
    });
    let scene_hidden = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        visibility: Some(fog),
        shapes: Vec::new().into(),
    };
    let vp = [0, 0, size[0], size[1]];
    r.draw(&scene_hidden, Mode::Diorama, vp, false, None, None)?;
    let hidden_pixels = r.capture()?.pixels;

    // Lower terrain/water region should be dark (masked by fog-of-war)
    let ground_hidden = mean_rgb_region(&hidden_pixels, size, 90, 155);
    assert!(
        ground_hidden[0] < 8.0 && ground_hidden[1] < 8.0 && ground_hidden[2] < 8.0,
        "unexplored fog-of-war outdoor terrain/water/grass must remain dark: {ground_hidden:?}"
    );

    // Same 30k grass outdoor scene with no fog-of-war renders brightly with zero GPU errors
    let scene_open = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        visibility: None,
        shapes: Vec::new().into(),
    };
    r.draw(&scene_open, Mode::Diorama, vp, false, None, None)?;
    let open_pixels = r.capture()?.pixels;
    let ground_open = mean_rgb_region(&open_pixels, size, 90, 155);
    assert!(
        ground_open[1] > 45.0,
        "visible 30k grass outdoor valley should render richly lit green terrain/grass: {ground_open:?}"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn outdoor_terrain_casts_and_receives_directional_shadows() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let size = [256, 192];
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.set_post_fx(PostFx::diorama_hdr());

    // Flat valley floor with a steep ridge on the left (x = -4..0, y = 5.5) that casts a clear shadow onto x = +2..+6
    let grid = 32usize;
    let half = 16.0f32;
    let step = (2.0 * half) / grid as f32;
    let height_at = |x: f32, z: f32| -> f32 {
        let ridge = (-((x + 3.5) / 1.4).powi(2) - (z / 5.0).powi(2)).exp();
        ridge * 6.5
    };
    let mut terrain_vertices = Vec::with_capacity((grid + 1) * (grid + 1));
    let mut terrain_indices = Vec::with_capacity(grid * grid * 6);
    for iz in 0..=grid {
        for ix in 0..=grid {
            let x = -half + ix as f32 * step;
            let z = -half + iz as f32 * step;
            let y = height_at(x, z);
            let eps = 0.2;
            let hx = height_at(x + eps, z) - height_at(x - eps, z);
            let hz = height_at(x, z + eps) - height_at(x, z - eps);
            let n = glam::Vec3::new(-hx, 2.0 * eps, -hz).normalize();
            terrain_vertices.push(TerrainVertex {
                pos: [x, y, z],
                normal: n.to_array(),
                weights: [1.0, 0.0, 0.0, 0.0],
                extra: [y + 2.0, 1.0, 0.0, 0.5],
            });
        }
    }
    let stride = (grid + 1) as u32;
    for iz in 0..grid as u32 {
        for ix in 0..grid as u32 {
            let i0 = iz * stride + ix;
            terrain_indices.extend_from_slice(&[i0, i0 + stride, i0 + 1, i0 + 1, i0 + stride, i0 + stride + 1]);
        }
    }

    let outdoor = Arc::new(OutdoorScene {
        sky: OutdoorSky::misty_dawn(),
        sky_hdri: None,
        water: OutdoorWater::default(),
        river_water: None,
        wind_strength: 0.2,
        wind_dir: [1.0, 0.0],
        wind: None,
        terrain_vertices,
        terrain_indices,
        water_vertices: Vec::new(),
        water_indices: Vec::new(),
        water_near_counts: None,
        grass: Vec::new(),
        terrain_layers: None,
        heightfield: None,
        forest: None,
        gpu_grass: None,
        revision: 1,
    });
    r.set_outdoor(Some(outdoor));

    let scene = Scene {
        bounds: [-16.0, -16.0, 16.0, 16.0],
        visibility: None,
        shapes: Vec::new().into(),
    };
    let cam = outdoor_camera(size, [2.0, 0.0, 0.0], 14.0, 0.0, -0.78);
    r.camera = Some(cam);
    let vp = [0, 0, size[0], size[1]];

    // Sun coming from -X (azimuth = +PI/2 -> sun.x = -cos(el) < 0) casts the ridge's shadow onto +X valley floor
    r.environment = Some(Environment {
        azimuth: std::f32::consts::FRAC_PI_2,
        elevation: -0.48,
        illuminance: 26000.0,
        ambient: 60.0,
        shadows: false,
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let no_shadow = r.capture()?.pixels;

    r.environment = Some(Environment {
        azimuth: std::f32::consts::FRAC_PI_2,
        elevation: -0.48,
        illuminance: 26000.0,
        ambient: 60.0,
        shadows: true,
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let with_shadow = r.capture()?.pixels;

    let [sx, sy] = cam.project([2.0, 0.0, 0.0]).map(|v| v as u32);
    let i = ((sy.min(size[1] - 1) * size[0] + sx.min(size[0] - 1)) * 4) as usize;
    let lit_g = no_shadow[i + 1];
    let sh_g = with_shadow[i + 1];
    assert!(
        lit_g > sh_g.saturating_add(20),
        "terrain ridge must cast a real directional shadow onto valley floor: unshadowed_g={lit_g} shadowed_g={sh_g}"
    );

    r.gpu.check()?;
    Ok(())
}

#[test]
fn ambient_wind_changes_grass_and_calm_restores_legacy_pixels() -> Result<()> {
    use agf_core::wind::WindField;
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let size = [240, 144];
    let mut r = Renderer::with_samples(Graphics::connect(&instance, None)?, size, None, 1)?;
    let mut outdoor = build_valley_outdoor_scene(1500);
    // Exclude water from the oracle; the three captures share the same frame time and camera.
    outdoor.water_vertices.clear();
    outdoor.water_indices.clear();
    let scene = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        shapes: Vec::new().into(),
        visibility: None,
    };
    r.camera = Some(outdoor_camera(size, [0.0, 1.0, 3.0], 14.0, 0.0, -0.24));
    r.time_seconds = 1.125;
    let mut capture = |wind| -> Result<Vec<u8>> {
        let mut candidate = outdoor.clone();
        candidate.wind = wind;
        r.set_outdoor(Some(Arc::new(candidate)));
        r.draw(&scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
        Ok(r.capture()?.pixels)
    };
    let legacy = capture(None)?;
    let wind = WindField {
        speed_m_s: 6.0, dir_deg: 35.0, gust_strength: 0.3, seed: 9,
        ..WindField::default()
    };
    let right = capture(Some(wind))?;
    let left = capture(Some(WindField { dir_deg: 215.0, ..wind }))?;
    assert!(changed_pixel_count(&legacy, &right, 4) > 60);
    assert!(changed_pixel_count(&right, &left, 4) > 60);
    assert_eq!(legacy, capture(Some(WindField::calm()))?);
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn ambient_wind_shader_edit_matches_cold_start() -> Result<()> {
    use agf_core::wind::WindField;
    use agf_render::shader_hot::{ShaderSourceStore, ShaderUnit};

    struct ShaderDir(PathBuf);
    impl Drop for ShaderDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let shaders = ShaderDir(std::env::temp_dir().join(format!("agf-wind-{}-{unique}", std::process::id())));
    std::fs::create_dir(&shaders.0)?;
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let size = [240, 144];
    let mut outdoor = build_valley_outdoor_scene(1500);
    outdoor.water_vertices.clear();
    outdoor.water_indices.clear();
    outdoor.wind = Some(WindField { speed_m_s: 5.0, ..WindField::default() });
    let outdoor = Arc::new(outdoor);
    let scene = Scene {
        bounds: [-24.0, -24.0, 24.0, 24.0],
        shapes: Vec::new().into(),
        visibility: None,
    };
    let create = || -> Result<Renderer> {
        let mut r = Renderer::with_samples(Graphics::connect(&instance, None)?, size, None, 1)?;
        r.camera = Some(outdoor_camera(size, [0.0, 1.0, 3.0], 14.0, 0.0, -0.24));
        r.time_seconds = 1.125;
        r.set_outdoor(Some(Arc::clone(&outdoor)));
        r.set_shader_dir(&shaders.0);
        Ok(r)
    };
    let pixels = |r: &mut Renderer| -> Result<Vec<u8>> {
        r.draw(&scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
        Ok(r.capture()?.pixels)
    };
    let mut hot = create()?;
    let before = pixels(&mut hot)?;
    let source = agf_render::shader_hot::embedded_source("outdoor.wgsl").unwrap();
    let edited = source.replace("0.11 + flutter * 0.05", "0.28 + flutter * 0.05");
    assert_ne!(edited, source);
    std::fs::write(shaders.0.join("outdoor.wgsl"), edited)?;
    assert!(ShaderSourceStore::new(&shaders.0).compose_and_validate(ShaderUnit::Outdoor).is_ok());
    let reload = hot.reload_shaders(true);
    assert!(reload.ok() && reload.any_rebuilt(), "{reload:?}");
    let after = pixels(&mut hot)?;
    assert!(changed_pixel_count(&before, &after, 4) > 60);
    drop(hot);
    assert_eq!(after, pixels(&mut create()?)?);
    Ok(())
}
