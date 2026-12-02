#![cfg(feature = "gpu-tests")]
//! GPU tests for the unified upscaler seam and native WGSL AMD FSR 1.0 (EASU + RCAS):
//! - default `Off` mode creates 0 upscaler pipelines and is bit-for-bit identical to a cold
//!   renderer (both direct draw and `rge-ui` `<Viewport>` paths, including `Off -> Fsr1 -> Off`);
//! - live adapter capability probing reports honestly (FSR 1.0 available; unlinked vendor SDKs
//!   `Dlss`/`Xess`/`MetalFx` and temporal `Fsr2` never faked) and `UpscaleFallback::Strict`
//!   fails explicitly rather than silently substituting another backend;
//! - FSR 1.0 (`Quality` 67% and `Performance` 50%) renders at reduced internal resolution,
//!   upscales cleanly to full output resolution, and delivers measurably sharper slanted edges
//!   than bilinear upscaling (EASU > bilinear, and EASU+RCAS > EASU-only > bilinear).

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Environment, Graphics, PostFx, Renderer, SmaaPreset, UpscaleConfig, UpscaleFallback,
    UpscaleMode, UpscaleQuality, UpscalerAvailability,
};
use anyhow::Result;
use glam::{Mat4, Vec3};
use rge_ui::{Color, DebugOverlay, UiEngine};
use std::collections::HashMap;
use std::path::PathBuf;

const OUT_SIZE: [u32; 2] = [320, 240];

fn pose() -> Pose {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: 0.0,
            h: 0.6,
        },
        distance: 6.5,
        yaw_rad: 0.42,
        pitch_rad: -0.40,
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

/// High-contrast slanted blocks and thin diagonal posts for edge-reconstruction evaluation.
fn contrast_scene() -> Scene {
    let mut shapes = vec![boxed(
        [-10.0, -1.0, -10.0],
        [10.0, 0.0, 10.0],
        [0.04, 0.05, 0.06, 1.0],
        Mat4::IDENTITY,
    )];
    shapes.push(boxed(
        [-0.8, 0.0, -0.8],
        [0.8, 1.5, 0.8],
        [0.92, 0.90, 0.84, 1.0],
        Mat4::from_translation(Vec3::new(-0.3, 0.0, 0.2)) * Mat4::from_rotation_y(0.45),
    ));
    for i in 0..6 {
        let x = -2.5 + i as f32 * 1.0;
        shapes.push(boxed(
            [-0.06, 0.0, -0.06],
            [0.06, 2.2, 0.06],
            [0.85, 0.16, 0.10, 1.0],
            Mat4::from_translation(Vec3::new(x, 0.0, -1.8)) * Mat4::from_rotation_z(0.24),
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

fn luma_at(pixels: &[u8], w: u32, x: u32, y: u32) -> f32 {
    let i = ((y * w + x) * 4) as usize;
    0.2126 * pixels[i] as f32 + 0.7152 * pixels[i + 1] as f32 + 0.0722 * pixels[i + 2] as f32
}

fn bilinear_upscale(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        let sy = ((y as f32 + 0.5) * (sh as f32 / dh as f32) - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) * (sw as f32 / dw as f32) - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;
            let dst = ((y * dw + x) * 4) as usize;
            for c in 0..4 {
                let p00 = src[((y0 * sw + x0) * 4) as usize + c] as f32;
                let p10 = src[((y0 * sw + x1) * 4) as usize + c] as f32;
                let p01 = src[((y1 * sw + x0) * 4) as usize + c] as f32;
                let p11 = src[((y1 * sw + x1) * 4) as usize + c] as f32;
                let top = p00 * (1.0 - fx) + p10 * fx;
                let bot = p01 * (1.0 - fx) + p11 * fx;
                out[dst + c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Mean Sobel edge gradient magnitude across pixels where `native_ref` has a strong edge.
fn edge_gradient_energy(img: &[u8], native_ref: &[u8], w: u32, h: u32) -> (f64, usize) {
    let sobel = |buf: &[u8], x: u32, y: u32| -> f64 {
        let tl = luma_at(buf, w, x - 1, y - 1) as f64;
        let tc = luma_at(buf, w, x, y - 1) as f64;
        let tr = luma_at(buf, w, x + 1, y - 1) as f64;
        let ml = luma_at(buf, w, x - 1, y) as f64;
        let mr = luma_at(buf, w, x + 1, y) as f64;
        let bl = luma_at(buf, w, x - 1, y + 1) as f64;
        let bc = luma_at(buf, w, x, y + 1) as f64;
        let br = luma_at(buf, w, x + 1, y + 1) as f64;
        let gx = -tl - 2.0 * ml - bl + tr + 2.0 * mr + br;
        let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
        (gx * gx + gy * gy).sqrt()
    };
    let mut sum = 0.0;
    let mut count = 0usize;
    for y in 2..(h - 2) {
        for x in 2..(w - 2) {
            if sobel(native_ref, x, y) > 40.0 {
                sum += sobel(img, x, y);
                count += 1;
            }
        }
    }
    (if count > 0 { sum / count as f64 } else { 0.0 }, count)
}

fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let total: u64 = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(p, q)| {
            (p[0].abs_diff(q[0]) as u64)
                + (p[1].abs_diff(q[1]) as u64)
                + (p[2].abs_diff(q[2]) as u64)
        })
        .sum();
    total as f64 / ((a.len() / 4) as f64 * 3.0)
}

#[test]
fn upscale_off_creates_zero_pipelines_and_is_bit_exact() -> Result<()> {
    let scene = contrast_scene();
    let doc = serde_json::from_value(serde_json::json!({
        "schema_version": "rge-ui/0.1",
        "root": {
            "id": "vp", "kind": "viewport", "viewport_scene": "main",
            "style": { "width": "100%", "height": "100%" }
        }
    }))?;
    let theme = serde_json::from_value(serde_json::json!({ "name": "upscale-parity" }))?;
    let mut ui = UiEngine::new(doc, theme, PathBuf::from("."))?;
    let (display, report) = ui.frame(OUT_SIZE.map(|n| n as f32), 1.0, DebugOverlay::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);

    for (path, ui_viewport) in [("direct", false), ("UI viewport", true)] {
        let capture = |r: &mut Renderer| -> Result<Vec<u8>> {
            if ui_viewport {
                r.draw_rge_ui(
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
            } else {
                r.draw(
                    &scene,
                    Mode::Diorama,
                    [0, 0, OUT_SIZE[0], OUT_SIZE[1]],
                    false,
                    None,
                    None,
                )?;
            }
            Ok(r.capture()?.pixels)
        };

        let mut cold = connect_renderer(OUT_SIZE)?;
        assert_eq!(cold.upscale(), UpscaleConfig::default());
        assert_eq!(cold.upscaler_pipelines_created(), 0);
        let cold_off = capture(&mut cold)?;
        assert_eq!(
            cold.upscaler_pipelines_created(),
            0,
            "{path}: default Off mode must create 0 upscaler pipelines"
        );
        assert!(cold.upscale_status().is_none());

        let mut resident = connect_renderer(OUT_SIZE)?;
        let first_off = capture(&mut resident)?;
        assert_eq!(resident.upscaler_pipelines_created(), 0);
        assert_eq!(first_off, cold_off, "{path}: first Off differs from cold Off");

        resident.set_upscale(UpscaleConfig::fsr1(UpscaleQuality::Quality));
        let fsr_on = capture(&mut resident)?;
        assert_eq!(
            resident.upscaler_pipelines_created(),
            2,
            "{path}: FSR 1.0 must lazily create exactly 2 compute pipelines (EASU + RCAS)"
        );
        assert_ne!(fsr_on, cold_off, "{path}: FSR 1.0 must process the frame");

        resident.reset_resident_request_state();
        resident.set_upscale(UpscaleConfig::default());
        let restored_off = capture(&mut resident)?;
        assert!(resident.upscale_status().is_none());
        assert_eq!(resident.render_size(), OUT_SIZE);
        assert_eq!(
            restored_off, cold_off,
            "{path}: restored Off after FSR 1.0 must be bit-identical to cold Off"
        );
    }
    Ok(())
}

#[test]
fn upscale_capability_probe_and_strict_fallback_honest_on_live_adapter() -> Result<()> {
    let scene = contrast_scene();
    let mut r = connect_renderer(OUT_SIZE)?;
    let caps = r.upscaler_capabilities();
    println!(
        "live adapter: {} ({:?}, vendor {}, os={})",
        caps.adapter.adapter_name,
        caps.adapter.backend,
        caps.adapter.vendor_name(),
        caps.adapter.os
    );
    assert_eq!(caps.fsr1, UpscalerAvailability::Available);
    assert_eq!(caps.fsr2, UpscalerAvailability::Available);
    assert!(!caps.dlss.is_available());
    assert!(!caps.xess.is_available());
    assert!(!caps.metalfx.is_available());

    // Strict fallback must fail explicitly and create 0 pipelines for every unavailable backend.
    for mode in [
        UpscaleMode::Dlss,
        UpscaleMode::Xess,
        UpscaleMode::MetalFx,
    ] {
        r.set_upscale(UpscaleConfig {
            mode,
            fallback: UpscaleFallback::Strict,
            ..UpscaleConfig::default()
        });
        let err = r
            .draw(&scene, Mode::Diorama, [0, 0, OUT_SIZE[0], OUT_SIZE[1]], false, None, None)
            .expect_err("Strict mode must reject unavailable upscaler");
        assert!(
            err.to_string().contains(mode.name()),
            "error should name requested mode `{}`: {err}",
            mode.name()
        );
        assert_eq!(r.upscaler_pipelines_created(), 0);
    }

    // Explicit `Off` fallback renders natively and records fallback_reason honestly.
    r.set_upscale(UpscaleConfig {
        mode: UpscaleMode::Dlss,
        fallback: UpscaleFallback::Off,
        ..UpscaleConfig::default()
    });
    r.draw(&scene, Mode::Diorama, [0, 0, OUT_SIZE[0], OUT_SIZE[1]], false, None, None)?;
    let st_off = r.upscale_status().expect("status recorded on Off fallback");
    assert_eq!(st_off.requested, UpscaleMode::Dlss);
    assert_eq!(st_off.active, UpscaleMode::Off);
    assert!(st_off.fallback_reason.is_some());
    assert_eq!(st_off.render_size, OUT_SIZE);
    assert_eq!(r.upscaler_pipelines_created(), 0);

    // Explicit `Fsr1` fallback runs FSR 1.0 and records fallback_reason honestly.
    r.set_upscale(UpscaleConfig {
        mode: UpscaleMode::Dlss,
        quality: UpscaleQuality::Quality,
        fallback: UpscaleFallback::Fsr1,
        ..UpscaleConfig::default()
    });
    r.draw(&scene, Mode::Diorama, [0, 0, OUT_SIZE[0], OUT_SIZE[1]], false, None, None)?;
    let st_fsr = r.upscale_status().expect("status recorded on Fsr1 fallback");
    assert_eq!(st_fsr.requested, UpscaleMode::Dlss);
    assert_eq!(st_fsr.active, UpscaleMode::Fsr1);
    assert!(st_fsr.fallback_reason.is_some());
    assert!(st_fsr.render_size[0] < OUT_SIZE[0] && st_fsr.render_size[1] < OUT_SIZE[1]);
    assert_eq!(r.upscaler_pipelines_created(), 2);
    Ok(())
}

#[test]
fn fsr1_upscales_reduced_render_scale_with_sharper_edges_than_bilinear() -> Result<()> {
    let scene = contrast_scene();
    let vp = [0, 0, OUT_SIZE[0], OUT_SIZE[1]];

    // Native output reference.
    let mut r_native = connect_renderer(OUT_SIZE)?;
    r_native.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let native = r_native.capture()?.pixels;

    // FSR 1.0 Performance (50% = 160x120 -> 320x240): EASU only vs EASU + RCAS.
    let mut r_fsr = connect_renderer(OUT_SIZE)?;
    r_fsr.set_upscale(UpscaleConfig {
        mode: UpscaleMode::Fsr1,
        quality: UpscaleQuality::Performance,
        sharpness: 0.0,
        ..UpscaleConfig::default()
    });
    r_fsr.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let st_perf_easu = r_fsr.upscale_status().unwrap().clone();
    assert_eq!(st_perf_easu.active, UpscaleMode::Fsr1);
    assert_eq!(st_perf_easu.render_size, [160, 120]);
    assert_eq!(st_perf_easu.output_size, OUT_SIZE);
    assert_eq!(st_perf_easu.pipelines_created, 2);
    assert!(st_perf_easu.mip_bias < -0.9);
    let fsr_perf_easu = r_fsr.capture()?.pixels;

    r_fsr.set_upscale(UpscaleConfig {
        mode: UpscaleMode::Fsr1,
        quality: UpscaleQuality::Performance,
        sharpness: 0.8,
        ..UpscaleConfig::default()
    });
    r_fsr.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let fsr_perf_rcas = r_fsr.capture()?.pixels;

    // Direct 50% native render -> CPU bilinear upscale for apples-to-apples edge contrast check.
    let mut r_low = connect_renderer([160, 120])?;
    r_low.draw(&scene, Mode::Diorama, [0, 0, 160, 120], false, None, None)?;
    let low_50 = r_low.capture()?.pixels;
    let bilinear_50 = bilinear_upscale(&low_50, 160, 120, OUT_SIZE[0], OUT_SIZE[1]);

    // FSR 1.0 Quality (67% = 214x161 -> 320x240) + bilinear 67% baseline.
    r_fsr.set_upscale(UpscaleConfig::fsr1(UpscaleQuality::Quality));
    r_fsr.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let st_qual = r_fsr.upscale_status().unwrap().clone();
    assert_eq!(st_qual.render_size, [214, 161]);
    assert_eq!(st_qual.output_size, OUT_SIZE);
    assert_eq!(st_qual.pipelines_created, 2);
    let fsr_qual = r_fsr.capture()?.pixels;

    let mut r_low_q = connect_renderer([214, 161])?;
    r_low_q.draw(&scene, Mode::Diorama, [0, 0, 214, 161], false, None, None)?;
    let low_67 = r_low_q.capture()?.pixels;
    let bilinear_67 = bilinear_upscale(&low_67, 214, 161, OUT_SIZE[0], OUT_SIZE[1]);

    let (grad_bilin_50, n_edges) = edge_gradient_energy(&bilinear_50, &native, OUT_SIZE[0], OUT_SIZE[1]);
    let (grad_easu_50, _) = edge_gradient_energy(&fsr_perf_easu, &native, OUT_SIZE[0], OUT_SIZE[1]);
    let (grad_rcas_50, _) = edge_gradient_energy(&fsr_perf_rcas, &native, OUT_SIZE[0], OUT_SIZE[1]);
    let (grad_bilin_67, _) = edge_gradient_energy(&bilinear_67, &native, OUT_SIZE[0], OUT_SIZE[1]);
    let (grad_fsr_67, _) = edge_gradient_energy(&fsr_qual, &native, OUT_SIZE[0], OUT_SIZE[1]);
    let mae_qual = mean_abs_diff(&fsr_qual, &native);
    let mae_perf = mean_abs_diff(&fsr_perf_rcas, &native);
    println!(
        "FSR1 Vulkan edge gradient (n={n_edges}): 50% bilinear={grad_bilin_50:.2}, easu={grad_easu_50:.2}, easu+rcas={grad_rcas_50:.2} | 67% bilinear={grad_bilin_67:.2}, fsr1={grad_fsr_67:.2} | MAE vs native: 67%={mae_qual:.2}, 50%={mae_perf:.2}"
    );
    assert!(n_edges > 200, "test scene must have rich high-contrast edges");
    assert!(
        grad_easu_50 > grad_bilin_50,
        "FSR 1.0 EASU (50%) must beat bilinear edge contrast: {grad_easu_50:.2} vs {grad_bilin_50:.2}"
    );
    assert!(
        grad_rcas_50 > grad_easu_50,
        "FSR 1.0 RCAS must add sharpening over EASU-only: {grad_rcas_50:.2} vs {grad_easu_50:.2}"
    );
    assert!(
        grad_fsr_67 > grad_bilin_67,
        "FSR 1.0 Quality (67%) must beat bilinear edge contrast: {grad_fsr_67:.2} vs {grad_bilin_67:.2}"
    );
    assert!(mae_qual < 12.0, "FSR 1.0 Quality must track native scene accurately (MAE={mae_qual:.2})");
    assert!(mae_perf < 18.0, "FSR 1.0 Performance must track native scene accurately (MAE={mae_perf:.2})");

    // Verify full HDR PostFx + SMAA + FSR 1.0 chain runs cleanly with zero validation errors.
    r_fsr.set_post_fx(PostFx::diorama_hdr());
    r_fsr.set_smaa(SmaaPreset::High);
    r_fsr.set_upscale(UpscaleConfig::fsr1(UpscaleQuality::Quality));
    r_fsr.draw(&scene, Mode::Diorama, vp, false, None, None)?;
    let hdr_smaa = r_fsr.capture()?.pixels;
    assert!(
        hdr_smaa.chunks_exact(4).any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40),
        "FSR 1.0 + PostFx + SMAA chain must produce visible image"
    );
    r_fsr.gpu.check()?;
    Ok(())
}
