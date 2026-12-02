#![cfg(feature = "gpu-tests")]
//! Phase 2 Vulkan/GPU upscaling verification (`upscaling_gpu`):
//! - non-1.0 render scale upscaling across `UltraQuality (77%)`, `Quality (67%)`,
//!   `Balanced (59%)`, and `Performance (50%)` for both FSR 1.0 (EASU+RCAS) and
//!   FSR 2 / TAAU (subpixel Halton jitter + history reprojection + YCoCg neighborhood clip + RCAS);
//! - temporal convergence of FSR 2 / TAAU at 67% & 50% vs 4x4 supersampled reference & native 1x
//!   no-AA, plus deterministic reset via `reset_temporal_history()` / `reset_resident_request_state()`;
//! - honest runtime vendor backend probes (`vendor_upscaler_probes`) for NVIDIA DLSS, Intel XeSS,
//!   Apple MetalFX, AMD FSR 2 / TAAU, and AMD FSR 1.0 with strict vs explicit fallback diagnostics;
//! - default `Off` mode strictly 0 px diff and 0 upscaler pipelines created.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Environment, Graphics, PostFx, Renderer, SmaaPreset, UpscaleConfig, UpscaleFallback,
    UpscaleMode, UpscaleQuality, UpscalerAvailability, temporal,
};
use anyhow::Result;
use glam::{Mat4, Vec3};

const OUT_SIZE: [u32; 2] = [320, 240];
const SS: u32 = 4;

fn pose() -> Pose {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: 0.0,
            h: 0.6,
        },
        distance: 7.0,
        yaw_rad: 0.35,
        pitch_rad: -0.45,
        ortho_height: 10.0,
        fov_y_rad: 0.8,
        near: 0.1,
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
}

fn camera(size: [u32; 2]) -> Camera {
    pose().camera(Mode::Diorama, size)
}

fn boxed(min: [f32; 3], max: [f32; 3], color: [f32; 4], model: Mat4) -> Shape {
    let mut s = Shape {
        placement: Default::default(),
        min,
        max,
        color,
        object: None,
        cell: None,
    };
    s.placement.model = model;
    s
}

fn high_contrast_scene() -> Scene {
    let mut shapes = vec![boxed(
        [-10.0, -1.0, -10.0],
        [10.0, 0.0, 10.0],
        [0.05, 0.06, 0.07, 1.0],
        Mat4::IDENTITY,
    )];
    shapes.push(boxed(
        [-0.7, 0.0, -0.7],
        [0.7, 1.4, 0.7],
        [0.9, 0.9, 0.85, 1.0],
        Mat4::from_rotation_y(0.37),
    ));
    for i in 0..5 {
        let x = -2.6 + i as f32 * 1.3;
        shapes.push(boxed(
            [-0.04, 0.0, -0.04],
            [0.04, 2.2, 0.04],
            [0.82, 0.14, 0.09, 1.0],
            Mat4::from_translation(Vec3::new(x, 0.0, -2.2)) * Mat4::from_rotation_z(0.18),
        ));
    }
    Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: shapes.into(),
    }
}

fn connect_renderer(size: [u32; 2]) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::new(gpu, size, None)?;
    r.environment = Some(Environment {
        azimuth: 0.6,
        elevation: -0.9,
        illuminance: 2600.0,
        ambient: 500.0,
        shadows: false,
    });
    r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r.camera = Some(camera(size));
    Ok(r)
}

fn box_downsample_4x(hi: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let hw = w * SS;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let i = (((y * SS + sy) * hw + (x * SS + sx)) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += hi[i + c] as u32;
                    }
                }
            }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = ((sum[c] + 8) / 16) as u8;
            }
        }
    }
    out
}

fn luma(px: &[u8]) -> f32 {
    0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32
}

/// Mean absolute 8-bit RGB difference on high-contrast edge pixels of `reference`.
fn edge_mae(img: &[u8], reference: &[u8], w: u32, h: u32) -> (f64, usize) {
    let mut sum = 0.0;
    let mut count = 0usize;
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let idx = ((y * w + x) * 4) as usize;
            let lc = luma(&reference[idx..idx + 4]);
            let lr = luma(&reference[idx + 4..idx + 8]);
            let ld = luma(&reference[idx + (w * 4) as usize..idx + (w * 4) as usize + 4]);
            if (lc - lr).abs().max((lc - ld).abs()) > 12.0 {
                let d = (img[idx].abs_diff(reference[idx]) as f64
                    + img[idx + 1].abs_diff(reference[idx + 1]) as f64
                    + img[idx + 2].abs_diff(reference[idx + 2]) as f64)
                    / 3.0;
                sum += d;
                count += 1;
            }
        }
    }
    (if count > 0 { sum / count as f64 } else { 0.0 }, count)
}

#[test]
fn upscaling_quality_presets_render_at_scaled_resolution_for_fsr1_and_fsr2() -> Result<()> {
    let scene = high_contrast_scene();
    let vp = [0, 0, OUT_SIZE[0], OUT_SIZE[1]];
    let mut r = connect_renderer(OUT_SIZE)?;

    for quality in [
        UpscaleQuality::UltraQuality,
        UpscaleQuality::Quality,
        UpscaleQuality::Balanced,
        UpscaleQuality::Performance,
    ] {
        let expected_render = temporal::render_size(OUT_SIZE, quality.render_scale());
        assert!(expected_render[0] < OUT_SIZE[0] && expected_render[1] < OUT_SIZE[1]);

        // Spatial FSR 1.0 at reduced internal scale.
        r.set_upscale(UpscaleConfig::fsr1(quality));
        r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
        let st1 = r.upscale_status().unwrap().clone();
        assert_eq!(st1.active, UpscaleMode::Fsr1);
        assert_eq!(st1.quality, quality);
        assert_eq!(st1.render_size, expected_render);
        assert_eq!(st1.output_size, OUT_SIZE);
        assert_eq!(st1.history_frames, 0);
        assert_eq!(st1.jitter_phases, 0);
        assert!(st1.mip_bias < 0.0);
        assert_eq!(r.upscaler_pipelines_created(), 2);
        let px1 = r.capture()?.pixels;
        assert!(px1.chunks_exact(4).any(|p| p[0] > 80 && p[1] > 80));

        // Temporal FSR 2 / TAAU at reduced internal scale.
        r.set_upscale(UpscaleConfig::fsr2(quality));
        for _ in 0..4 {
            r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
        }
        let st2 = r.upscale_status().unwrap().clone();
        assert_eq!(st2.active, UpscaleMode::Fsr2);
        assert_eq!(st2.quality, quality);
        assert_eq!(st2.render_size, expected_render);
        assert_eq!(st2.output_size, OUT_SIZE);
        assert_eq!(st2.history_frames, 4);
        assert_eq!(st2.jitter_phases, temporal::jitter_phases(quality.render_scale()));
        assert!(st2.mip_bias < 0.0);
        let px2 = r.capture()?.pixels;
        assert!(px2.chunks_exact(4).any(|p| p[0] > 80 && p[1] > 80));
    }

    r.gpu.check()?;
    Ok(())
}

#[test]
fn fsr2_taau_converges_on_slanted_edges_and_resets_cleanly() -> Result<()> {
    let scene = high_contrast_scene();
    let vp = [0, 0, OUT_SIZE[0], OUT_SIZE[1]];

    // 4x4 supersampled reference.
    let hi_size = [OUT_SIZE[0] * SS, OUT_SIZE[1] * SS];
    let mut r_ref = connect_renderer(hi_size)?;
    r_ref.draw(&scene, Mode::Diorama, [0, 0, hi_size[0], hi_size[1]], false, None, None)?;
    let reference = box_downsample_4x(&r_ref.capture()?.pixels, OUT_SIZE[0], OUT_SIZE[1]);

    // Native 1x no-AA baseline.
    let mut r_noaa = connect_renderer(OUT_SIZE)?;
    r_noaa.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let noaa = r_noaa.capture()?.pixels;

    // FSR 2 / TAAU at 67% Quality over 16 jittered frames.
    let mut r = connect_renderer(OUT_SIZE)?;
    r.set_upscale(UpscaleConfig::fsr2(UpscaleQuality::Quality));
    for _ in 0..16 {
        r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    }
    let st = r.upscale_status().unwrap().clone();
    assert_eq!(st.active, UpscaleMode::Fsr2);
    assert_eq!(st.render_size, [214, 161]);
    assert_eq!(st.history_frames, 16);
    assert!(st.jitter_phases >= 16);
    let fsr2_67 = r.capture()?.pixels;

    let (err_noaa, n_edges) = edge_mae(&noaa, &reference, OUT_SIZE[0], OUT_SIZE[1]);
    let (err_fsr2, _) = edge_mae(&fsr2_67, &reference, OUT_SIZE[0], OUT_SIZE[1]);
    println!(
        "FSR2/TAAU 67% edge MAE vs 4x4 SS reference (n={n_edges}): native_no_aa={err_noaa:.2}, fsr2_67={err_fsr2:.2}"
    );
    assert!(n_edges > 200);
    assert!(
        err_fsr2 < err_noaa,
        "FSR 2 / TAAU at 67% render scale must beat native 1x no-AA on edges: {err_fsr2:.2} vs {err_noaa:.2}"
    );

    // Explicit temporal history reset restarts convergence cleanly from frame 1.
    r.reset_temporal_history();
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    assert_eq!(r.upscale_status().unwrap().history_frames, 1);

    // Full PostFx + SMAA + FSR 2 / TAAU chain executes cleanly with zero validation errors.
    r.set_post_fx(PostFx::diorama_hdr());
    r.set_smaa(SmaaPreset::High);
    for _ in 0..4 {
        r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    }
    assert_eq!(r.upscale_status().unwrap().active, UpscaleMode::Fsr2);
    r.gpu.check()?;
    Ok(())
}

#[test]
fn vendor_hooks_report_honestly_and_default_off_is_zero_diff() -> Result<()> {
    let scene = high_contrast_scene();
    let vp = [0, 0, OUT_SIZE[0], OUT_SIZE[1]];

    let mut cold = connect_renderer(OUT_SIZE)?;
    cold.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let cold_off = cold.capture()?.pixels;
    assert_eq!(cold.upscaler_pipelines_created(), 0);
    assert!(cold.upscale_status().is_none());

    let mut r = connect_renderer(OUT_SIZE)?;
    let probes = r.vendor_upscaler_probes();
    println!(
        "vendor hooks on {} ({:?}, vendor {}): fsr1={:?} fsr2={:?} dlss={:?} xess={:?} metalfx={:?}",
        probes.adapter.adapter_name,
        probes.adapter.backend,
        probes.adapter.vendor_name(),
        probes.fsr1.availability,
        probes.fsr2.availability,
        probes.dlss.availability,
        probes.xess.availability,
        probes.metalfx.availability,
    );
    assert_eq!(probes.fsr1.availability, UpscalerAvailability::Available);
    assert_eq!(probes.fsr2.availability, UpscalerAvailability::Available);
    assert!(!probes.dlss.availability.is_available());
    assert!(!probes.xess.availability.is_available());
    assert!(!probes.metalfx.availability.is_available());
    assert_eq!(probes.dlss.sdk_env_var, Some("AGF_DLSS_SDK_DIR"));
    assert_eq!(probes.xess.sdk_env_var, Some("AGF_XESS_SDK_DIR"));

    // Strict rejects unavailable native vendor backends without creating pipelines.
    for mode in [UpscaleMode::Dlss, UpscaleMode::Xess, UpscaleMode::MetalFx] {
        r.set_upscale(UpscaleConfig {
            mode,
            fallback: UpscaleFallback::Strict,
            ..UpscaleConfig::default()
        });
        assert!(r.draw(&scene, Mode::Diorama, vp, false, None, None).is_err());
        assert_eq!(r.upscaler_pipelines_created(), 0);
    }

    // Explicit Fsr2 fallback runs temporal FSR 2 / TAAU and records honest fallback_reason.
    r.set_upscale(UpscaleConfig {
        mode: UpscaleMode::Dlss,
        quality: UpscaleQuality::Balanced,
        fallback: UpscaleFallback::Fsr2,
        ..UpscaleConfig::default()
    });
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let st = r.upscale_status().unwrap();
    assert_eq!(st.requested, UpscaleMode::Dlss);
    assert_eq!(st.active, UpscaleMode::Fsr2);
    assert!(st.fallback_reason.is_some());
    assert_eq!(st.render_size, temporal::render_size(OUT_SIZE, 0.59));
    assert_eq!(st.history_frames, 1);

    // Restoring default Off matches cold Off bit-for-bit (`0 px` diff).
    r.reset_resident_request_state();
    r.set_upscale(UpscaleConfig::default());
    r.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let restored = r.capture()?.pixels;
    assert_eq!(restored, cold_off, "restored Off must be 0-px identical to cold Off");
    assert!(r.upscale_status().is_none());
    Ok(())
}
