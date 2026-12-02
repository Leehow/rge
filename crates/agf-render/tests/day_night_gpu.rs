#![cfg(feature = "gpu-tests")]
//! GPU oracle for the 24h Day/Night Cycle (`OutdoorSky` night shader, stars, Moon phase, moonlit
//! ground, Hillaire atmosphere coexistence, and strict default-OFF 0-px parity).

use agf_core::{
    Camera, Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::{Material, Mesh, Part, Vertex},
};
use agf_render::{
    Atmosphere, AtmosphereScattering, Environment, Graphics, OutdoorScene, OutdoorSky, PostFx,
    Realism, Renderer, SceneLightingExt,
};
use anyhow::Result;
use glam::Mat4;
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

/// Camera looking slightly upward toward `-Z` (`yaw_rad = PI`) so the upper half frames the
/// starry night sky + Moon disc (`moon_dir = [0.0, 0.30, -0.954]`) and the lower third frames
/// a neutral lit ground slab.
fn sky_and_ground_camera() -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: -18.0,
            h: 4.5,
        },
        distance: 22.0,
        yaw_rad: std::f32::consts::PI,
        pitch_rad: 0.06,
        ortho_height: 10.0,
        fov_y_rad: 0.72,
        near: 0.25,
        far: 400.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 200.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn ground_scene() -> Scene {
    let v = |p: [f32; 3]| Vertex {
        position: p,
        normal: [0.0, 1.0, 0.0],
        uv: [0.0, 0.0],
        tangent: [1.0, 0.0, 0.0, 1.0],
        uv1: [0.0, 0.0],
        joints: [0; 4],
        weights: [1.0, 0.0, 0.0, 0.0],
    };
    let mesh = Arc::new(Mesh {
        parts: vec![Part {
            weather_masks: None,
            vertices: vec![
                v([0.0, 0.0, 0.0]),
                v([1.0, 0.0, 0.0]),
                v([1.0, 0.0, 1.0]),
                v([0.0, 0.0, 1.0]),
            ],
            indices: vec![0, 2, 1, 0, 3, 2],
            material: Material {
                base: [0.45, 0.45, 0.45, 1.0],
                roughness: 0.85,
                metallic: 0.0,
                ..Default::default()
            },
        }],
        bounds: [[0.0, 0.0, 0.0], [1.0, 0.01, 1.0]],
        rig: None,
        ..Default::default()
    });
    Scene {
        visibility: None,
        bounds: [-100.0, -100.0, 100.0, 100.0],
        shapes: Arc::from(vec![Shape {
            placement: Placement {
                mesh: Some(mesh),
                model: Mat4::from_translation(glam::vec3(-40.0, 0.0, -50.0))
                    * Mat4::from_scale(glam::vec3(80.0, 1.0, 70.0)),
                ..Default::default()
            },
            min: [0.0, 0.0, 0.0],
            max: [1.0, 0.01, 1.0],
            color: [1.0; 4],
            object: Some("ground".into()),
            cell: None,
        }]),
    }
}

fn render_frame(
    r: &mut Renderer,
    scene: &Scene,
    sky: OutdoorSky,
    env: Environment,
    atm: Atmosphere,
    post_fx: PostFx,
) -> Result<Vec<u8>> {
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky,
        ..OutdoorScene::default()
    })));
    r.environment = Some(env);
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: atm,
    });
    r.set_post_fx(post_fx);
    r.camera = Some(sky_and_ground_camera());
    r.time_seconds = 1.5;
    let ticket = r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.wait(ticket)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn region_mean_rgb(px: &[u8], x0: u32, y0: u32, x1: u32, y1: u32) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    let mut n = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * SIZE[0] + x) * 4) as usize;
            sum[0] += px[i] as f64 / 255.0;
            sum[1] += px[i + 1] as f64 / 255.0;
            sum[2] += px[i + 2] as f64 / 255.0;
            n += 1;
        }
    }
    let denom = n.max(1) as f64;
    [(sum[0] / denom) as f32, (sum[1] / denom) as f32, (sum[2] / denom) as f32]
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[test]
fn day_night_default_off_is_zero_diff_across_legacy_presets() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    let scene = ground_scene();
    let env = Environment {
        azimuth: 0.72,
        elevation: -0.66,
        illuminance: 26_000.0,
        ambient: 60.0,
        shadows: true,
    };
    let atm = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.30, 0.40, 0.56],
        ground_color: [0.16, 0.14, 0.10],
        sun_color: [1.0, 0.93, 0.82],
        realism: Realism::all(),
        ..Default::default()
    };
    let post = PostFx {
        enabled: true,
        exposure: 1.25,
        agx: true,
        ..Default::default()
    };

    for preset in [
        OutdoorSky::daylight(),
        OutdoorSky::golden_hour(),
        OutdoorSky::misty_dawn(),
    ] {
        assert!(preset.is_night_default());
        let a = render_frame(&mut r, &scene, preset, env, atm, post)?;
        // Setting unused night fields while night_factor stays 0.0 must still emit zero night
        // uniforms and match bit-for-bit (0 px diff).
        let mut with_dormant_night = preset;
        with_dormant_night.night_factor = 0.0;
        with_dormant_night.star_intensity = 2.0;
        with_dormant_night.moon_intensity = 2.0;
        with_dormant_night.moon_phase = 0.25;
        let b = render_frame(&mut r, &scene, with_dormant_night, env, atm, post)?;
        assert_eq!(a, b, "night_factor == 0.0 must be 0-px identical to default preset");
    }
    Ok(())
}

#[test]
fn night_sky_renders_stars_moon_phase_cool_ground_and_hillaire_coexistence() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    let scene = ground_scene();

    // Place Moon squarely in the upper-center sky of sky_and_ground_camera (looking toward -Z).
    let moon_dir = glam::Vec3::new(0.0, 0.24, -0.971).normalize().to_array();
    let cam = sky_and_ground_camera();
    let moon_proj = cam.project([
        cam.eye[0] + moon_dir[0] * 150.0,
        cam.eye[1] + moon_dir[1] * 150.0,
        cam.eye[2] + moon_dir[2] * 150.0,
    ]);
    let mx = (moon_proj[0].round() as i32).clamp(16, SIZE[0] as i32 - 17) as u32;
    let my = (moon_proj[1].round() as i32).clamp(16, SIZE[1] as i32 - 17) as u32;
    let moon_env = Environment {
        azimuth: 0.0,
        elevation: -0.37,
        illuminance: 2_600.0,
        ambient: 14.0,
        shadows: true,
    };
    let night_atm = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.024, 0.044, 0.105],
        ground_color: [0.012, 0.016, 0.028],
        fog_color: [0.022, 0.038, 0.082],
        fog_density: 0.002,
        sun_color: [0.54, 0.70, 1.0],
        realism: Realism::all(),
        ..Default::default()
    };
    let night_post = PostFx {
        enabled: true,
        exposure: 1.05,
        bloom_threshold: 0.95,
        bloom_intensity: 0.24,
        agx: true,
        ..Default::default()
    };

    // 1. Full moon + bright 3-tier starfield (cloud_coverage = 0 for deterministic unobstructed check).
    let full_moon_sky = OutdoorSky {
        cloud_coverage: 0.0,
        mountain_height: 0.0,
        night_factor: 1.0,
        star_intensity: 1.6,
        moon_intensity: 1.2,
        moon_disc_deg: 2.2,
        moon_dir,
        moon_phase: 0.5,
        ..OutdoorSky::night()
    };
    let px_full = render_frame(&mut r, &scene, full_moon_sky, moon_env, night_atm, night_post)?;

    // 2. Same night sky with stars OFF to prove localized 3D starfield pixels brighten the sky.
    let no_stars_sky = OutdoorSky {
        star_intensity: 0.0,
        ..full_moon_sky
    };
    let px_no_stars = render_frame(&mut r, &scene, no_stars_sky, moon_env, night_atm, night_post)?;

    // 3. New moon (`moon_phase = 0.0`) vs full moon (`moon_phase = 0.5`).
    let new_moon_sky = OutdoorSky {
        moon_phase: 0.0,
        ..full_moon_sky
    };
    let px_new_moon = render_frame(&mut r, &scene, new_moon_sky, moon_env, night_atm, night_post)?;

    // 4. Hillaire atmospheric scattering ON + night_factor = 1.0 still renders dark starry sky + Moon.
    let mut hillaire_atm = night_atm;
    hillaire_atm.scattering = AtmosphereScattering {
        enabled: true,
        ..Default::default()
    };
    let px_hillaire_night =
        render_frame(&mut r, &scene, full_moon_sky, moon_env, hillaire_atm, night_post)?;

    // 5. Daytime sunlit reference for ground comparison.
    let day_env = Environment {
        azimuth: 0.4,
        elevation: -0.75,
        illuminance: 26_000.0,
        ambient: 60.0,
        shadows: true,
    };
    let day_atm = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.30, 0.40, 0.56],
        ground_color: [0.16, 0.14, 0.10],
        sun_color: [1.0, 0.94, 0.84],
        realism: Realism::all(),
        ..Default::default()
    };
    let day_post = PostFx {
        enabled: true,
        exposure: 1.25,
        agx: true,
        ..Default::default()
    };
    let px_day = render_frame(
        &mut r,
        &scene,
        OutdoorSky {
            cloud_coverage: 0.0,
            mountain_height: 0.0,
            ..OutdoorSky::daylight()
        },
        day_env,
        day_atm,
        day_post,
    )?;

    // Verify overall upper sky (left/right away from moon) is deep dark indigo-navy (B > R, low luma).
    let sky_left = region_mean_rgb(&px_full, 12, 12, 110, 90);
    assert!(
        luma(sky_left) < 0.25,
        "night sky should stay dark indigo, got rgb={sky_left:?}"
    );
    assert!(
        sky_left[2] > sky_left[0],
        "night sky should be indigo/blue-shifted (B > R), got rgb={sky_left:?}"
    );

    // Verify 3D starfield produces distinct pinpoint bright pixels above the starless sky.
    let mut star_bright_px = 0u32;
    let mut max_star_delta = 0.0f32;
    for y in 4..110 {
        for x in 4..SIZE[0] - 4 {
            // Exclude central moon disc box so we measure pure stars.
            if (135..185).contains(&x) && (35..95).contains(&y) {
                continue;
            }
            let i = ((y * SIZE[0] + x) * 4) as usize;
            let l_on = luma([
                px_full[i] as f32 / 255.0,
                px_full[i + 1] as f32 / 255.0,
                px_full[i + 2] as f32 / 255.0,
            ]);
            let l_off = luma([
                px_no_stars[i] as f32 / 255.0,
                px_no_stars[i + 1] as f32 / 255.0,
                px_no_stars[i + 2] as f32 / 255.0,
            ]);
            let d = l_on - l_off;
            if d > max_star_delta {
                max_star_delta = d;
            }
            if d > 0.06 {
                star_bright_px += 1;
            }
        }
    }
    assert!(
        star_bright_px >= 6 && max_star_delta > 0.12,
        "expected visible 3D starfield pixels: count={star_bright_px}, max_delta={max_star_delta:.3}"
    );

    // Verify Moon disc center shines brightly AND full moon > new moon (measured on exact Moon disc).
    let full_moon_disc = region_mean_rgb(&px_full, mx - 4, my - 4, mx + 5, my + 5);
    let new_moon_disc = region_mean_rgb(&px_new_moon, mx - 4, my - 4, mx + 5, my + 5);
    let hillaire_moon_disc = region_mean_rgb(&px_hillaire_night, mx - 4, my - 4, mx + 5, my + 5);
    let full_moon_luma = luma(full_moon_disc);
    let new_moon_luma = luma(new_moon_disc);
    let hillaire_moon_luma = luma(hillaire_moon_disc);
    assert!(
        full_moon_luma > 0.55,
        "full moon disc at ({mx},{my}) should shine brightly, mean rgb={full_moon_disc:?} (luma={full_moon_luma:.3})"
    );
    assert!(
        full_moon_luma > new_moon_luma + 0.35,
        "full moon ({full_moon_luma:.3}) must be much brighter than new moon ({new_moon_luma:.3})"
    );

    // Verify Hillaire scattering + night_factor=1.0 stays dark starry night with bright Moon.
    let hillaire_sky_left = region_mean_rgb(&px_hillaire_night, 12, 12, 110, 90);
    assert!(
        luma(hillaire_sky_left) < 0.28 && hillaire_moon_luma > 0.50,
        "Hillaire + night_factor=1.0 must keep dark night sky ({hillaire_sky_left:?}) and bright Moon ({hillaire_moon_luma:.3})"
    );

    // Verify ground slab is lit by cool silver-blue moonlight (darker & bluer than daytime).
    let ground_night = region_mean_rgb(&px_full, 60, 195, 260, 232);
    let ground_day = region_mean_rgb(&px_day, 60, 195, 260, 232);
    assert!(
        luma(ground_night) > 0.02 && luma(ground_night) < luma(ground_day) * 0.65,
        "moonlit ground ({ground_night:?}) should be visible yet distinctly darker than daytime ({ground_day:?})"
    );
    assert!(
        ground_night[2] > ground_night[0],
        "moonlit ground should carry cool blue moonlight tint (B > R), got {ground_night:?}"
    );
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn day_night_shader_hot_reload_matches_cold_bytes_and_renders_identically() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    let scene = ground_scene();

    let night_sky = OutdoorSky {
        moon_dir: glam::Vec3::new(0.0, 0.36, -0.933).normalize().to_array(),
        ..OutdoorSky::night()
    };
    let env = Environment {
        azimuth: 0.0,
        elevation: -0.37,
        illuminance: 2_600.0,
        ambient: 14.0,
        shadows: true,
    };
    let atm = Atmosphere {
        hemi_enabled: true,
        sky_color: [0.024, 0.044, 0.105],
        ground_color: [0.012, 0.016, 0.028],
        sun_color: [0.54, 0.70, 1.0],
        realism: Realism::all(),
        ..Default::default()
    };
    let post = PostFx {
        enabled: true,
        exposure: 1.05,
        agx: true,
        ..Default::default()
    };

    let cold_px = render_frame(&mut r, &scene, night_sky, env, atm, post)?;
    r.set_shader_dir(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"));
    let report = r.reload_shaders(true);
    assert!(
        report.failed_units.is_empty(),
        "hot-reloading outdoor.wgsl must succeed cleanly: {report:?}"
    );
    let hot_px = render_frame(&mut r, &scene, night_sky, env, atm, post)?;
    assert_eq!(
        cold_px, hot_px,
        "hot-reloaded outdoor.wgsl night frame must be 0-px identical to cold build"
    );
    Ok(())
}
