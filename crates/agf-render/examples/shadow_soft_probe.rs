//! Dedicated 480p acceptance probe for SHADOW-SOFT:
//! (a) Tall tower/pillar casting a shadow onto flat ground (before legacy 3x3 PCF vs after PCSS
//!     0.533 deg and 1.5 deg), measuring penumbra width at root and tip (pixels) and GPU frame span;
//! (c) Distant alpine mountain range + cascade seam check (>150 m far heightfield shadows).
//!
//! Usage:
//!   cargo run --release -p agf-render --example shadow_soft_probe -- --out <dir>

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, Environment, Graphics, OutdoorScene, OutdoorSky, PostFx, Realism, Renderer,
    SceneLightingExt, SoftShadows, Temporal, TerrainFarRing, TerrainHeightfield, TerrainLod,
    TerrainSnowRule, TerrainSurfaceRule,
};
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

const SIZE: [u32; 2] = [854, 480];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32, fov_deg: f32, far: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: fov_deg.to_radians(),
        near: 0.25,
        far,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 20000.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.55,
            max_pitch_rad: 1.55,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn boxed(min: [f32; 3], max: [f32; 3], color: [f32; 4]) -> Shape {
    Shape {
        placement: Default::default(),
        min,
        max,
        color,
        object: None,
        cell: None,
    }
}

fn save_jpg(pixels: &[u8], path: &Path) -> Result<()> {
    let rgba = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.to_vec())
        .context("capture buffer size mismatch")?;
    let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
    let mut f = std::io::BufWriter::new(fs::File::create(path)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 88).encode_image(&rgb)?;
    Ok(())
}

fn luma_at(pixels: &[u8], x: u32, y: u32) -> f32 {
    let i = ((y * SIZE[0] + x) * 4) as usize;
    0.2126 * pixels[i] as f32 + 0.7152 * pixels[i + 1] as f32 + 0.0722 * pixels[i + 2] as f32
}

fn pixel_of(cam: &Camera, p: [f32; 3]) -> [u32; 2] {
    let m = glam::Mat4::from_cols_array(&cam.matrix());
    let c = m.project_point3(glam::Vec3::from(p));
    let x = ((c.x * 0.5 + 0.5) * SIZE[0] as f32).clamp(0.0, (SIZE[0] - 1) as f32) as u32;
    let y = ((0.5 - c.y * 0.5) * SIZE[1] as f32).clamp(0.0, (SIZE[1] - 1) as f32) as u32;
    [x, y]
}

/// Measure 10%->90% luma penumbra transition width (in pixels) from `x_from` (shadow interior)
/// toward `x_to` (sunlit ground) along row `y`.
fn measure_penumbra_px(pixels: &[u8], y: u32, x_from: u32, x_to: u32) -> f64 {
    let steps = x_from.abs_diff(x_to) as usize;
    if steps < 2 {
        return 0.0;
    }
    let dir: i32 = if x_to >= x_from { 1 } else { -1 };
    let sample = |k: usize| -> f32 {
        let x = (x_from as i32 + dir * k as i32) as u32;
        luma_at(pixels, x, y)
    };
    let mut min_l = f32::INFINITY;
    let mut max_l = f32::NEG_INFINITY;
    for k in 0..=steps {
        let l = sample(k);
        min_l = min_l.min(l);
        max_l = max_l.max(l);
    }
    let span = (max_l - min_l).max(1.0);
    let t10 = min_l + 0.10 * span;
    let t90 = min_l + 0.90 * span;
    let mut k10 = None;
    let mut k90 = None;
    for k in 0..steps {
        let a = sample(k);
        let b = sample(k + 1);
        if k10.is_none() && b >= t10 && b > a {
            let frac = ((t10 - a) / (b - a)).clamp(0.0, 1.0);
            k10 = Some(k as f64 + frac as f64);
        }
        if k10.is_some() && b >= t90 && b > a {
            let frac = ((t90 - a) / (b - a)).clamp(0.0, 1.0);
            k90 = Some(k as f64 + frac as f64);
            break;
        }
    }
    match (k10, k90) {
        (Some(a), Some(b)) => (b - a).max(0.0),
        _ => 0.0,
    }
}

fn draw_converged(r: &mut Renderer, scene: &Scene, frames: usize) -> Result<Vec<u8>> {
    r.reset_temporal_history();
    for i in 0..frames {
        r.time_seconds = i as f32 / 60.0;
        let t = r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
    }
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn bench_frame_ms(r: &mut Renderer, scene: &Scene, frames: usize) -> Result<f64> {
    anyhow::ensure!(r.enable_pass_profiler(), "GPU timestamp queries unavailable");
    r.reset_temporal_history();
    const WARMUP: usize = 24;
    let mut samples = Vec::with_capacity(frames);
    for i in 0..(WARMUP + frames) {
        r.time_seconds = i as f32 / 60.0;
        let t = r.draw(scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
        if i >= WARMUP {
            let (_, span) = r.take_pass_profile()?
                .into_iter().find(|(label, _)| label == "frame_span")
                .context("GPU frame span missing")?;
            samples.push(span);
        }
    }
    samples.sort_by(f64::total_cmp);
    Ok((samples[(frames - 1) / 2] + samples[frames / 2]) * 0.5)
}

fn main() -> Result<()> {
    let mut out_dir = PathBuf::from("runs/shadow-soft-probe");
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--out" && i + 1 < args.len() {
            out_dir = PathBuf::from(&args[i + 1]);
            i += 2;
        } else {
            i += 1;
        }
    }
    fs::create_dir_all(&out_dir)?;

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None)?;
    let adapter_info = gpu.adapter.get_info();
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    r.set_temporal(Temporal::wgsl(1.0));
    r.set_post_fx(PostFx {
        enabled: true,
        exposure: 1.15,
        bloom_threshold: 2.0,
        bloom_intensity: 0.05,
        contrast: 1.04,
        saturation: 1.0,
        temperature: 0.0,
        vignette: 0.0,
        agx: true,
        look: None,
    });

    // =========================================================================
    // (a) Dedicated tall tower/pillar casting onto flat ground (root -> tip)
    // =========================================================================
    // 28 m tall stone spire/tower with crenellated cap at origin, sun at 30 deg elevation
    // from -Z -> casts a ~48.5 m shadow stretching along +Z across a clean pale ground slab.
    let pillar_scene = Scene {
        bounds: [-45.0, -25.0, 45.0, 65.0],
        visibility: None,
        shapes: vec![
            // Flat lit ground plane
            boxed([-45.0, -0.5, -25.0], [45.0, 0.0, 65.0], [0.76, 0.75, 0.72, 1.0]),
            // Tall tower shaft (2.4 m wide, 28 m tall)
            boxed([-1.2, 0.0, -1.2], [1.2, 28.0, 1.2], [0.46, 0.44, 0.41, 1.0]),
            // Plinth at base (gives sharp contact step)
            boxed([-1.7, 0.0, -1.7], [1.7, 1.4, 1.7], [0.42, 0.40, 0.38, 1.0]),
            // Battlement merlons on top so the tip silhouette softens visibly
            boxed([-1.4, 28.0, -1.4], [-0.5, 29.6, 1.4], [0.44, 0.42, 0.39, 1.0]),
            boxed([0.5, 28.0, -1.4], [1.4, 29.6, 1.4], [0.44, 0.42, 0.39, 1.0]),
        ]
        .into(),
    };
    let pillar_env = Environment {
        azimuth: 0.0,
        elevation: -(30.0_f32.to_radians()),
        illuminance: 26_000.0,
        ambient: 110.0,
        shadows: true,
    };
    r.environment = Some(pillar_env);
    r.clear_rgba = [0.42, 0.56, 0.76, 1.0];
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.28, 0.38, 0.56],
            ground_color: [0.16, 0.14, 0.12],
            env_spec_strength: 0.25,
            sun_color: [1.0, 0.94, 0.84],
            realism: Realism {
                gtao: true,
                contact_shadows: true,
                contact_length_m: 0.6,
                contact_thickness_m: 0.35,
                contact_max_distance_m: 50.0,
                ..Realism::default()
            },
            ..Default::default()
        },
    });

    // Overview shot framing the full 29.6 m tower (base to merlons) AND its full 51 m shadow.
    let pillar_cam = camera([0.0, 10.0, 22.0], 82.0, std::f32::consts::PI - 0.68, -0.52, 50.0, 300.0);
    // Dedicated top-down measurement camera framing plinth (z=0) through crenellated tip (z=51).
    let meas_cam = camera([0.0, 0.0, 25.0], 72.0, std::f32::consts::PI, -1.52, 44.0, 300.0);

    let pcss_053 = SoftShadows {
        enabled: true,
        sun_angular_diameter_deg: 0.533,
        max_blocker_distance_m: 80.0,
        min_filter_texels: 1.0,
        max_filter_texels: 28.0,
        cascade_blend: 0.18,
        ..SoftShadows::default()
    };
    let pcss_150 = SoftShadows {
        sun_angular_diameter_deg: 1.5,
        ..pcss_053
    };

    // Overview captures
    r.camera = Some(pillar_cam);
    r.set_soft_shadows(SoftShadows::default());
    let pillar_legacy = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&pillar_legacy, &out_dir.join("pillar_legacy_480p.jpg"))?;

    r.set_soft_shadows(pcss_053);
    let pillar_pcss = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&pillar_pcss, &out_dir.join("pillar_pcss_053_480p.jpg"))?;

    r.set_soft_shadows(pcss_150);
    let pillar_pcss_150 = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&pillar_pcss_150, &out_dir.join("pillar_pcss_150_480p.jpg"))?;

    // Close-up of tower shadow edge at root (z = 2..10) and tip (z = 36..52)
    let root_cam = camera([0.8, 0.5, 4.0], 11.0, std::f32::consts::PI - 0.45, -0.62, 36.0, 200.0);
    r.camera = Some(root_cam);
    r.set_soft_shadows(pcss_053);
    let root_pcss = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&root_pcss, &out_dir.join("pillar_root_pcss_480p.jpg"))?;

    let tip_cam = camera([0.8, 0.5, 44.0], 11.0, std::f32::consts::PI - 0.45, -0.62, 36.0, 200.0);
    r.camera = Some(tip_cam);
    r.set_soft_shadows(SoftShadows::default());
    let tip_legacy = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&tip_legacy, &out_dir.join("pillar_tip_legacy_480p.jpg"))?;

    r.set_soft_shadows(pcss_053);
    let tip_pcss = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&tip_pcss, &out_dir.join("pillar_tip_pcss_480p.jpg"))?;

    // Top-down measurement captures (equal screen scale at root and tip!)
    r.camera = Some(meas_cam);
    r.set_soft_shadows(SoftShadows::default());
    let meas_legacy = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&meas_legacy, &out_dir.join("pillar_topdown_legacy_480p.jpg"))?;

    r.set_soft_shadows(pcss_053);
    let meas_pcss = draw_converged(&mut r, &pillar_scene, 24)?;
    save_jpg(&meas_pcss, &out_dir.join("pillar_topdown_pcss_053_480p.jpg"))?;

    let root_c = pixel_of(&meas_cam, [0.0, 0.0, 3.0]);
    let root_r = pixel_of(&meas_cam, [6.0, 0.0, 3.0]);
    let mid_c = pixel_of(&meas_cam, [0.0, 0.0, 22.0]);
    let mid_r = pixel_of(&meas_cam, [6.0, 0.0, 22.0]);
    let tip_c = pixel_of(&meas_cam, [0.0, 0.0, 44.0]);
    let tip_r = pixel_of(&meas_cam, [6.0, 0.0, 44.0]);

    let legacy_root_px = measure_penumbra_px(&meas_legacy, root_c[1], root_c[0], root_r[0]);
    let legacy_mid_px = measure_penumbra_px(&meas_legacy, mid_c[1], mid_c[0], mid_r[0]);
    let legacy_tip_px = measure_penumbra_px(&meas_legacy, tip_c[1], tip_c[0], tip_r[0]);

    let pcss_root_px = measure_penumbra_px(&meas_pcss, root_c[1], root_c[0], root_r[0]);
    let pcss_mid_px = measure_penumbra_px(&meas_pcss, mid_c[1], mid_c[0], mid_r[0]);
    let pcss_tip_px = measure_penumbra_px(&meas_pcss, tip_c[1], tip_c[0], tip_r[0]);

    // Timing benchmarks on pillar overview camera
    r.camera = Some(pillar_cam);
    r.environment = Some(Environment { shadows: false, ..pillar_env });
    r.set_soft_shadows(SoftShadows::default());
    let pillar_noshadow_ms = bench_frame_ms(&mut r, &pillar_scene, 60)?;

    r.environment = Some(pillar_env);
    r.set_soft_shadows(SoftShadows::default());
    let pillar_legacy_ms = bench_frame_ms(&mut r, &pillar_scene, 60)?;

    r.set_soft_shadows(pcss_053);
    let pillar_pcss_ms = bench_frame_ms(&mut r, &pillar_scene, 60)?;

    // =========================================================================
    // (c) Distant alpine mountains + cascade seam check (>150 m far heightfield)
    // =========================================================================
    let res = 513u32;
    let near_size = 2048.0f32;
    let mut near_h = vec![0.0f32; (res * res) as usize];
    // Helper shared by near field and far ring so the two heightfields meet seamlessly with zero sky gap.
    let near_height_fn = |x: f32, z: f32| -> f32 {
        let gentle = 6.0 * (x * 0.008).sin() * (z * 0.008).cos();
        let ridge1 = 140.0 * (-((z + 420.0 + 90.0 * (x * 0.004).sin()) / 110.0).powi(2)).exp()
            * (0.65 + 0.35 * (x * 0.011).cos());
        let ridge2 = 220.0 * (-((z + 820.0 - 110.0 * (x * 0.003).cos()) / 140.0).powi(2)).exp()
            * (0.55 + 0.45 * (x * 0.009 + 1.2).sin());
        let flat_mask = ((x.abs() - 40.0) / 80.0).clamp(0.0, 1.0)
            .max(((z + 60.0).abs() - 120.0) / 100.0).clamp(0.0, 1.0);
        // Taper ridges smoothly to base elevation near the 1024 m edge so far_ring stitches cleanly.
        let edge_fade = 1.0 - ((x.abs().max(z.abs()) - 840.0) / 160.0).clamp(0.0, 1.0);
        4.0 + (gentle + ridge1 + ridge2) * flat_mask * edge_fade
    };
    for iz in 0..res {
        let z = -near_size * 0.5 + (iz as f32 / (res - 1) as f32) * near_size;
        for ix in 0..res {
            let x = -near_size * 0.5 + (ix as f32 / (res - 1) as f32) * near_size;
            near_h[(iz * res + ix) as usize] = near_height_fn(x, z);
        }
    }
    let far_size = 16384.0f32;
    let mut far_h = vec![0.0f32; (res * res) as usize];
    for iz in 0..res {
        let z = -far_size * 0.5 + (iz as f32 / (res - 1) as f32) * far_size;
        for ix in 0..res {
            let x = -far_size * 0.5 + (ix as f32 / (res - 1) as f32) * far_size;
            let box_d = x.abs().max(z.abs());
            let rise = ((box_d - 1024.0) / 1600.0).clamp(0.0, 1.0);
            let rise = rise * rise * (3.0 - 2.0 * rise);
            let r1 = (1.0 - (x * 0.00055 + z * 0.00032).sin().abs()).powi(2);
            let r2 = (1.0 - (x * 0.0011 - z * 0.00085 + 1.3).sin().abs()).powi(2);
            let h = rise * (1150.0 * r1 + 480.0 * r2);
            far_h[(iz * res + ix) as usize] = 4.0 + h;
        }
    }
    let hf = TerrainHeightfield {
        size_m: near_size,
        resolution: res,
        origin: [-near_size * 0.5, -near_size * 0.5],
        heights: Arc::new(near_h),
        river_wetness: None,
        mesh_hole: None,
        far_ring: Some(TerrainFarRing {
            size_m: far_size,
            resolution: res,
            heights: Arc::new(far_h),
        }),
        surface: TerrainSurfaceRule {
            snow: Some(TerrainSnowRule {
                height_m: 580.0,
                blend_m: 140.0,
                normal_y: [0.58, 0.80],
                albedo: [0.85, 0.88, 0.93],
                noise_m: 70.0,
            }),
            ..TerrainSurfaceRule::default()
        },
        lod: TerrainLod::default(),
        canopy: None,
    };
    let mut outdoor = OutdoorScene::default();
    outdoor.sky = OutdoorSky::daylight();
    outdoor.sky.aerial_fog_density = 0.00018;
    outdoor.sky.aerial_fog_start = 400.0;
    outdoor.heightfield = Some(Arc::new(hf));
    r.set_outdoor(Some(Arc::new(outdoor)));

    // Row of towers spanning cascade splits (z = -15, -35, -70, -115, -145 m) to inspect cascade seams.
    let mut mtn_shapes = Vec::new();
    for &z in &[-15.0f32, -35.0, -70.0, -115.0, -145.0] {
        mtn_shapes.push(boxed([-14.0, 0.0, z - 2.0], [-10.0, 26.0, z + 2.0], [0.52, 0.50, 0.46, 1.0]));
    }
    let mtn_scene = Scene {
        bounds: [-1024.0, -1024.0, 1024.0, 1024.0],
        visibility: None,
        shapes: mtn_shapes.into(),
    };
    // Low side-front sun (elevation 20 deg, azimuth 55 deg) casts dramatic mountain shadows across valleys.
    let mtn_env = Environment {
        azimuth: 55.0_f32.to_radians(),
        elevation: -(20.0_f32.to_radians()),
        illuminance: 28_000.0,
        ambient: 70.0,
        shadows: true,
    };
    r.environment = Some(mtn_env);
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.26, 0.36, 0.54],
            ground_color: [0.14, 0.12, 0.10],
            env_spec_strength: 0.35,
            sun_color: [1.0, 0.92, 0.80],
            realism: Realism::all(),
            ..Default::default()
        },
    });
    // yaw = PI places camera on +Z side (z ~ +45, y ~ 103) looking north (-Z) over the cascade
    // towers (z = -15..-145 m) toward the distant ridges (z = -420, -820 m) and alpine far ring.
    let mtn_cam = camera([0.0, 40.0, -400.0], 450.0, std::f32::consts::PI, -0.14, 42.0, 16000.0);
    r.camera = Some(mtn_cam);

    r.set_soft_shadows(SoftShadows::default());
    let mtn_legacy = draw_converged(&mut r, &mtn_scene, 24)?;
    save_jpg(&mtn_legacy, &out_dir.join("mountain_legacy_480p.jpg"))?;
    let mtn_legacy_ms = bench_frame_ms(&mut r, &mtn_scene, 60)?;

    let mtn_soft_cfg = SoftShadows {
        enabled: true,
        sun_angular_diameter_deg: 0.533,
        max_blocker_distance_m: 60.0,
        min_filter_texels: 1.0,
        max_filter_texels: 24.0,
        cascade_blend: 0.18,
        shadow_distance_m: 150.0,
        far_terrain_shadows: true,
        far_terrain_max_distance_m: 6000.0,
        far_terrain_softness: 1.0,
    };
    r.set_soft_shadows(mtn_soft_cfg);
    let mtn_soft = draw_converged(&mut r, &mtn_scene, 24)?;
    save_jpg(&mtn_soft, &out_dir.join("mountain_soft_far_480p.jpg"))?;
    let mtn_soft_ms = bench_frame_ms(&mut r, &mtn_scene, 60)?;

    r.environment = Some(Environment { shadows: false, ..mtn_env });
    r.set_soft_shadows(SoftShadows::default());
    let mtn_noshadow_ms = bench_frame_ms(&mut r, &mtn_scene, 60)?;

    let metrics = json!({
        "size": SIZE,
        "adapter": adapter_info.name,
        "backend": format!("{:?}", adapter_info.backend),
        "frame_timing": {
            "metric": "GPU timestamp span from first profiled pass to last (p50 ms/frame)",
            "warmup_frames": 24,
            "sample_frames": 60
        },
        "pillar_penumbra_px_10_to_90": {
            "legacy_root_px": (legacy_root_px * 100.0).round() / 100.0,
            "legacy_mid_px": (legacy_mid_px * 100.0).round() / 100.0,
            "legacy_tip_px": (legacy_tip_px * 100.0).round() / 100.0,
            "pcss_053_root_px": (pcss_root_px * 100.0).round() / 100.0,
            "pcss_053_mid_px": (pcss_mid_px * 100.0).round() / 100.0,
            "pcss_053_tip_px": (pcss_tip_px * 100.0).round() / 100.0,
        },
        "pillar_frame_ms": {
            "no_shadows_ms": (pillar_noshadow_ms * 1000.0).round() / 1000.0,
            "legacy_pcf_ms": (pillar_legacy_ms * 1000.0).round() / 1000.0,
            "pcss_053_ms": (pillar_pcss_ms * 1000.0).round() / 1000.0,
            "legacy_shadow_marginal_ms": ((pillar_legacy_ms - pillar_noshadow_ms) * 1000.0).round() / 1000.0,
            "pcss_shadow_marginal_ms": ((pillar_pcss_ms - pillar_noshadow_ms) * 1000.0).round() / 1000.0,
        },
        "mountain_frame_ms": {
            "no_shadows_ms": (mtn_noshadow_ms * 1000.0).round() / 1000.0,
            "legacy_pcf_ms": (mtn_legacy_ms * 1000.0).round() / 1000.0,
            "pcss_plus_far_ms": (mtn_soft_ms * 1000.0).round() / 1000.0,
            "pcss_plus_far_delta_ms": ((mtn_soft_ms - mtn_legacy_ms) * 1000.0).round() / 1000.0,
        },
    });
    fs::write(out_dir.join("metrics.json"), serde_json::to_string_pretty(&metrics)?)?;
    println!("{}", serde_json::to_string_pretty(&metrics)?);
    Ok(())
}
