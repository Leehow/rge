#![cfg(feature = "gpu-tests")]
//! Temporal stage (ADR-019) oracles on a 1x (no MSAA) renderer so aliasing is visible:
//! - a static scene resolved by WGSL TAA converges to within a small error of a 4x4
//!   supersampled reference, and its edges are much closer to that reference than no-AA;
//! - TAAU at 67 % render scale also beats native no-AA on the edges;
//! - a box that moved away leaves no ghost after the history settles (no per-object motion
//!   vectors: the neighbourhood clip must remove it);
//! - auto exposure brings a bright and a dark exposure of the same scene to similar luminance;
//! - an identity LUT is a no-op, and disabled settings are bit-identical to the defaults.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    AutoExposure, Environment, Grade, Graphics, Lut3d, PostFx, Renderer, Temporal,
    TemporalBackend,
};
use anyhow::Result;
use glam::{Mat4, Vec3};
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];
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

/// Dark ground, rotated bright boxes and thin posts: slanted high-contrast edges everywhere.
fn scene(offset_x: f32) -> Scene {
    let white = [0.9, 0.9, 0.85, 1.0];
    let red = [0.8, 0.12, 0.08, 1.0];
    let mut shapes = vec![boxed(
        [-10.0, -1.0, -10.0],
        [10.0, 0.0, 10.0],
        [0.05, 0.06, 0.07, 1.0],
        Mat4::IDENTITY,
    )];
    shapes.push(boxed(
        [-0.7, 0.0, -0.7],
        [0.7, 1.4, 0.7],
        white,
        Mat4::from_translation(Vec3::new(offset_x, 0.0, 0.0)) * Mat4::from_rotation_y(0.37),
    ));
    for i in 0..5 {
        let x = -2.6 + i as f32 * 1.3;
        shapes.push(boxed(
            [-0.04, 0.0, -0.04],
            [0.04, 2.2, 0.04],
            red,
            Mat4::from_translation(Vec3::new(x, 0.0, -2.2)) * Mat4::from_rotation_z(0.18),
        ));
    }
    Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: shapes.into(),
    }
}

fn renderer(size: [u32; 2]) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, size, None, 1)?;
    r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.6,
        elevation: -0.9,
        illuminance: 2600.0,
        ambient: 500.0,
        shadows: false,
    });
    Ok(r)
}

fn frame(r: &mut Renderer, scene: &Scene, cam: Camera) -> Result<Vec<u8>> {
    r.camera = Some(cam);
    let s = r.size;
    r.draw(scene, Mode::Diorama, [0, 0, s[0], s[1]], false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

/// Box-filter an RGBA8 image by `k` in each axis (sRGB values averaged in linear light).
fn downsample(px: &[u8], size: [u32; 2], k: u32) -> Vec<f32> {
    let to_lin = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (w, h) = (size[0] / k, size[1] / k);
    let mut out = vec![0.0; (w * h * 3) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut sum = 0.0;
                for dy in 0..k {
                    for dx in 0..k {
                        let i = (((y * k + dy) * size[0] + x * k + dx) * 4 + c) as usize;
                        sum += to_lin(px[i]);
                    }
                }
                let v: f32 = sum / (k * k) as f32;
                let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                out[((y * w + x) * 3 + c as u32) as usize] = s * 255.0;
            }
        }
    }
    out
}

fn as_f32(px: &[u8]) -> Vec<f32> {
    px.chunks_exact(4)
        .flat_map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
        .collect()
}

/// Pixels whose reference neighbourhood has contrast (the edges aliasing shows up on).
fn edge_mask(reference: &[f32]) -> Vec<bool> {
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let l = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        reference[i] * 0.3 + reference[i + 1] * 0.59 + reference[i + 2] * 0.11
    };
    let mut mask = vec![false; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let c = l(x, y);
            let g = (l(x + 1, y) - c).abs().max((l(x, y + 1) - c).abs()).max((l(x - 1, y) - c).abs());
            mask[y * w + x] = g > 12.0;
        }
    }
    mask
}

/// Mean absolute difference (8-bit units) over all pixels and over masked pixels.
fn errors(a: &[f32], b: &[f32], mask: &[bool]) -> (f32, f32) {
    let mut all = 0.0;
    let mut edge = 0.0;
    let mut n_edge = 0;
    for (i, m) in mask.iter().enumerate() {
        let d = (0..3).map(|c| (a[i * 3 + c] - b[i * 3 + c]).abs()).sum::<f32>() / 3.0;
        all += d;
        if *m {
            edge += d;
            n_edge += 1;
        }
    }
    (all / mask.len() as f32, edge / n_edge.max(1) as f32)
}

fn reference() -> Result<Vec<f32>> {
    let big = [SIZE[0] * SS, SIZE[1] * SS];
    let mut r = renderer(big)?;
    let px = frame(&mut r, &scene(0.0), camera(big))?;
    Ok(downsample(&px, big, SS))
}

fn converge(r: &mut Renderer, frames: usize) -> Result<Vec<u8>> {
    let mut last = Vec::new();
    for _ in 0..frames {
        last = frame(r, &scene(0.0), camera(SIZE))?;
    }
    Ok(last)
}

#[test]
fn taa_static_scene_converges_to_supersampled_reference() -> Result<()> {
    let reference = reference()?;
    let mask = edge_mask(&reference);
    assert!(mask.iter().filter(|m| **m).count() > 1500, "scene must have edges");

    let mut r = renderer(SIZE)?;
    let no_aa = as_f32(&frame(&mut r, &scene(0.0), camera(SIZE))?);
    r.set_temporal(Temporal {
        sharpness: 0.0,
        ..Temporal::wgsl(1.0)
    });
    let taa = as_f32(&converge(&mut r, 40)?);
    let status = r.temporal_status().cloned().expect("temporal status");
    assert_eq!(status.backend, TemporalBackend::Wgsl);
    assert_eq!(status.render_size, SIZE);
    assert!(status.history_frames >= 39);

    let (no_all, no_edge) = errors(&no_aa, &reference, &mask);
    let (taa_all, taa_edge) = errors(&taa, &reference, &mask);
    eprintln!("no-AA: all {no_all:.2} edge {no_edge:.2}; TAA: all {taa_all:.2} edge {taa_edge:.2}");
    assert!(taa_all < 2.0, "TAA must converge near the supersampled reference: {taa_all}");
    assert!(
        taa_edge < 0.5 * no_edge,
        "TAA edges must be smoother than no-AA: {taa_edge} vs {no_edge}"
    );
    Ok(())
}

#[test]
fn taau_at_67_percent_beats_native_no_aa_on_edges() -> Result<()> {
    let reference = reference()?;
    let mask = edge_mask(&reference);
    let mut r = renderer(SIZE)?;
    let no_aa = as_f32(&frame(&mut r, &scene(0.0), camera(SIZE))?);
    r.set_temporal(Temporal {
        sharpness: 0.0,
        ..Temporal::wgsl(0.67)
    });
    let taau = as_f32(&converge(&mut r, 64)?);
    assert_eq!(r.render_size(), [214, 161]);
    let status = r.temporal_status().cloned().expect("temporal status");
    assert!(status.mip_bias < -0.5 && status.jitter_phases > 8);
    let (_, no_edge) = errors(&no_aa, &reference, &mask);
    let (taau_all, taau_edge) = errors(&taau, &reference, &mask);
    eprintln!("no-AA edge {no_edge:.2}; TAAU 67%: all {taau_all:.2} edge {taau_edge:.2}");
    assert!(taau_all < 3.5, "TAAU must stay close to the reference: {taau_all}");
    assert!(taau_edge < no_edge, "TAAU 67 % edges {taau_edge} vs native no-AA {no_edge}");
    Ok(())
}

#[test]
fn moving_object_leaves_no_persistent_ghost() -> Result<()> {
    let mut r = renderer(SIZE)?;
    r.set_temporal(Temporal::wgsl(1.0));
    // Converge with the box at x = 0, then slide it 1.6 m to the right over 8 frames and hold.
    converge(&mut r, 24)?;
    for i in 1..=8 {
        frame(&mut r, &scene(0.2 * i as f32), camera(SIZE))?;
    }
    let mut held = Vec::new();
    for _ in 0..8 {
        held = frame(&mut r, &scene(1.6), camera(SIZE))?;
    }
    // Oracle: the converged final scene with a fresh history.
    r.reset_temporal_history();
    let mut clean = Vec::new();
    for _ in 0..24 {
        clean = frame(&mut r, &scene(1.6), camera(SIZE))?;
    }
    // Compare where the box used to be (its old footprint, away from its new edges).
    let cam = camera(SIZE);
    let [x0, y0] = cam.project([-0.55, 0.7, 0.0]);
    let [x1, y1] = cam.project([0.35, 0.7, 0.0]);
    let (lo, hi) = (x0.min(x1) as usize, x0.max(x1) as usize);
    let y = ((y0 + y1) * 0.5) as usize;
    let mut worst = 0i32;
    for yy in y - 6..y + 6 {
        for x in lo..hi {
            let i = (yy * SIZE[0] as usize + x) * 4;
            for c in 0..3 {
                worst = worst.max((held[i + c] as i32 - clean[i + c] as i32).abs());
            }
        }
    }
    assert!(hi > lo + 10, "old footprint must cover pixels");
    assert!(worst <= 6, "ghost of the moved box persists: max diff {worst}");
    Ok(())
}

fn mean_luma(px: &[u8]) -> f32 {
    px.chunks_exact(4)
        .map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32)
        .sum::<f32>()
        / (px.len() / 4) as f32
}

#[test]
fn auto_exposure_converges_bright_and_dark_scenes_to_similar_luminance() -> Result<()> {
    let mut r = renderer(SIZE)?;
    // Black clear colour: it does not scale with the light, and black is excluded from the
    // exposure measurement.
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.set_post_fx(PostFx {
        enabled: true,
        vignette: 0.0,
        ..PostFx::default()
    });
    let lit = |r: &mut Renderer, k: f32| {
        r.environment = Some(Environment {
            azimuth: 0.6,
            elevation: -0.9,
            illuminance: 2600.0 * k,
            ambient: 500.0 * k,
            shadows: false,
        });
    };
    let cam = camera(SIZE);
    lit(&mut r, 8.0);
    let bright_fixed = mean_luma(&frame(&mut r, &scene(0.0), cam)?);
    lit(&mut r, 0.125);
    let dark_fixed = mean_luma(&frame(&mut r, &scene(0.0), cam)?);
    assert!(bright_fixed > dark_fixed * 3.0, "{bright_fixed} vs {dark_fixed}");

    r.set_auto_exposure(AutoExposure {
        enabled: true,
        instant: true,
        min_ev: -8.0,
        max_ev: 8.0,
        ..AutoExposure::default()
    });
    lit(&mut r, 8.0);
    let bright = mean_luma(&frame(&mut r, &scene(0.0), cam)?);
    let [k_bright, _] = r.read_exposure()?;
    lit(&mut r, 0.125);
    let dark = mean_luma(&frame(&mut r, &scene(0.0), cam)?);
    let [k_dark, _] = r.read_exposure()?;
    eprintln!("fixed {bright_fixed:.1}/{dark_fixed:.1}; auto {bright:.1}/{dark:.1}; k {k_bright} {k_dark}");
    assert!((bright - dark).abs() < 0.12 * bright.max(dark), "{bright} vs {dark}");
    let ratio = k_dark / k_bright;
    assert!((ratio - 64.0).abs() < 64.0 * 0.15, "exposure ratio {ratio} (light ratio 64)");

    // Smoothed mode adapts gradually: one 1/60 s step moves part of the way; the 6 EV drop at
    // `speed_down` 1.5 EV/s (linear, then exponential within 1.5 EV: Bevy's curve) is within
    // 10 % after 6 s. (Before the Bevy port the step was purely exponential and 3 s was enough.)
    r.set_auto_exposure(AutoExposure {
        enabled: true,
        instant: false,
        min_ev: -8.0,
        max_ev: 8.0,
        ..AutoExposure::default()
    });
    lit(&mut r, 8.0);
    r.time_seconds = 10.0;
    frame(&mut r, &scene(0.0), cam)?;
    let [k1, _] = r.read_exposure()?;
    // One 1/60 s step at 1.5 EV/s moves 0.025 EV (2^-0.025 = 0.983).
    assert!(k1 < k_dark * 0.99 && k1 > k_bright * 1.5, "one step must be partial: {k1}");
    for i in 1..=360 {
        r.time_seconds = 10.0 + i as f32 / 60.0;
        frame(&mut r, &scene(0.0), cam)?;
    }
    let [k2, _] = r.read_exposure()?;
    assert!((k2 / k_bright - 1.0).abs() < 0.1, "after 6 s: {k2} vs {k_bright}");
    Ok(())
}

#[test]
fn identity_lut_is_a_no_op_and_disabled_settings_are_bit_identical() -> Result<()> {
    let mut r = renderer(SIZE)?;
    r.set_post_fx(PostFx::diorama_hdr());
    let cam = camera(SIZE);
    let plain = frame(&mut r, &scene(0.0), cam)?;
    // Disabled temporal/auto exposure with non-default parameters, zero bias, no LUT.
    r.set_temporal(Temporal {
        enabled: false,
        render_scale: 0.5,
        backend: TemporalBackend::MetalFx,
        ..Temporal::default()
    });
    r.set_auto_exposure(AutoExposure {
        enabled: false,
        key: 0.5,
        ..AutoExposure::default()
    });
    r.set_grade(Grade::default());
    assert_eq!(frame(&mut r, &scene(0.0), cam)?, plain, "disabled settings must not change pixels");
    assert!(r.temporal_status().is_none());

    r.set_grade(Grade {
        lut: Some(Arc::new(Lut3d::identity(17))),
        ..Grade::default()
    });
    let lut = frame(&mut r, &scene(0.0), cam)?;
    let worst = plain
        .iter()
        .zip(&lut)
        .map(|(a, b)| (*a as i32 - *b as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(worst <= 1, "identity LUT changed a pixel by {worst}");

    // A real grade does change the frame (the LUT path is live).
    let dusk = Lut3d::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/luts/dusk_alley.cube"),
    )?;
    r.set_grade(Grade {
        lut: Some(Arc::new(dusk)),
        exposure_bias_ev: -0.5,
        ..Grade::default()
    });
    let graded = frame(&mut r, &scene(0.0), cam)?;
    assert!(mean_luma(&graded) < mean_luma(&plain) * 0.85);
    Ok(())
}

#[test]
fn unavailable_backend_falls_back_to_wgsl_and_reports_it() -> Result<()> {
    let mut r = renderer(SIZE)?;
    r.set_temporal(Temporal {
        backend: TemporalBackend::MetalFx,
        ..Temporal::wgsl(0.5)
    });
    frame(&mut r, &scene(0.0), camera(SIZE))?;
    let s = r.temporal_status().cloned().expect("status");
    assert_eq!(s.requested, TemporalBackend::MetalFx);
    assert_eq!(s.backend, TemporalBackend::Wgsl);
    assert!(s.fallback_reason.is_some());
    assert_eq!(s.render_size, [160, 120]);
    assert_eq!(s.output_size, SIZE);
    // Back to native: targets return to output size.
    r.set_temporal(Temporal::default());
    frame(&mut r, &scene(0.0), camera(SIZE))?;
    assert_eq!(r.render_size(), SIZE);
    Ok(())
}
