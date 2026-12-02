#![cfg(feature = "gpu-tests")]
//! Volumetric cloud layer oracles (ADR-025, docs/08 §8.3j):
//! - a disabled layer (any parameters) leaves the frame byte-identical;
//! - seen from above, the covered fraction of the view grows with `coverage` and lands near it;
//! - the layer renders with the camera above it (cloud sea below) and below it (overcast above);
//! - with a static camera the temporal accumulation converges (frame-to-frame change decays).

use agf_core::{
    Camera, Mode, Scene,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{CloudLayer, Environment, Graphics, OutdoorScene, Renderer};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [256, 192];

fn camera(eye_h: f32, pitch: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: 0.0, v: 0.0, h: eye_h },
        distance: 1.0,
        yaw_rad: 0.3,
        pitch_rad: pitch,
        ortho_height: 10.0,
        fov_y_rad: 0.9,
        near: 0.5,
        far: 50_000.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.57,
            max_pitch_rad: 1.57,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn renderer() -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 1)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment { azimuth: 0.6, elevation: -0.9, illuminance: 20_000.0, ambient: 300.0, shadows: false });
    r.set_outdoor(Some(Arc::new(OutdoorScene::default())));
    r.time_seconds = 1.0;
    Ok(r)
}

/// Small-featured test layer so a few-kilometre view sees many coverage features.
fn layer(coverage: f32) -> CloudLayer {
    CloudLayer {
        enabled: true,
        bottom_m: 1000.0,
        top_m: 1600.0,
        coverage,
        density: 0.06,
        weather_scale_m: 4000.0,
        weather_cells: 8,
        shape_scale_m: 1500.0,
        detail_scale_m: 300.0,
        march_steps: 96,
        wind_m_s: [0.0, 0.0],
        shadows: false,
        ..Default::default()
    }
}

fn frame(r: &mut Renderer, cam: Camera, frames: usize) -> Result<Vec<u8>> {
    r.camera = Some(cam);
    for _ in 0..frames {
        r.draw(&Scene::empty(), Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    }
    r.gpu.check()?;
    let c = r.capture()?;
    if let Ok(dir) = std::env::var("AGF_CLOUD_DUMP") {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        c.save(&std::path::Path::new(&dir).join(format!("clouds_{n}.png")))?;
    }
    Ok(c.pixels)
}

fn luma(px: &[u8], i: usize) -> f32 {
    0.2126 * px[i * 4] as f32 + 0.7152 * px[i * 4 + 1] as f32 + 0.0722 * px[i * 4 + 2] as f32
}

/// Fraction of pixels whose luminance changed by more than `thr` (8-bit) versus `base`.
fn changed(base: &[u8], img: &[u8], thr: f32) -> f32 {
    let n = base.len() / 4;
    (0..n).filter(|&i| (luma(img, i) - luma(base, i)).abs() > thr).count() as f32 / n as f32
}

fn mean_abs(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).abs()).sum::<f32>() / a.len() as f32
}

#[test]
fn disabled_layer_is_byte_identical() -> Result<()> {
    let mut r = renderer()?;
    let cam = camera(3000.0, -0.6);
    let base = frame(&mut r, cam, 1)?;
    r.set_clouds(CloudLayer { enabled: false, ..layer(0.9) });
    let off = frame(&mut r, cam, 1)?;
    assert!(base == off, "disabled cloud layer changed the frame");
    // Zero coverage is inactive too.
    r.set_clouds(CloudLayer { coverage: 0.0, ..layer(0.9) });
    assert!(frame(&mut r, cam, 1)? == base, "zero-coverage layer changed the frame");
    Ok(())
}

#[test]
fn coverage_from_above_tracks_the_data_value() -> Result<()> {
    let mut r = renderer()?;
    let cam = camera(3500.0, -1.45);
    let clear = frame(&mut r, cam, 1)?;
    let mut fractions = Vec::new();
    for c in [0.25f32, 0.5, 0.85] {
        r.set_clouds(layer(c));
        let img = frame(&mut r, cam, 24)?;
        let f = changed(&clear, &img, 12.0);
        fractions.push(f);
        assert!((f - c).abs() < 0.25, "coverage {c}: covered fraction {f}");
    }
    assert!(fractions[0] < fractions[1] && fractions[1] < fractions[2], "{fractions:?}");
    Ok(())
}

#[test]
fn renders_with_camera_above_and_below_the_layer() -> Result<()> {
    let mut r = renderer()?;
    for (h, pitch, what) in [(3000.0, -0.5, "above (cloud sea)"), (300.0, 0.6, "below (overcast)")] {
        let cam = camera(h, pitch);
        r.set_clouds(CloudLayer::default());
        let clear = frame(&mut r, cam, 1)?;
        r.set_clouds(layer(0.7));
        let img = frame(&mut r, cam, 16)?;
        let f = changed(&clear, &img, 10.0);
        assert!(f > 0.2, "{what}: only {f} of the view shows clouds");
        assert!(img.chunks(4).all(|p| p[0] < 255 || p[1] < 255 || p[2] < 255) || f < 1.0, "{what}: saturated");
    }
    Ok(())
}

#[test]
fn static_camera_accumulation_converges() -> Result<()> {
    let mut r = renderer()?;
    r.set_clouds(layer(0.6));
    let cam = camera(3000.0, -0.5);
    let f1 = frame(&mut r, cam, 1)?;
    let f2 = frame(&mut r, cam, 1)?;
    let early = mean_abs(&f1, &f2);
    let a = frame(&mut r, cam, 40)?;
    let b = frame(&mut r, cam, 1)?;
    let late = mean_abs(&a, &b);
    assert!(late < early * 0.5 + 0.05, "no convergence: early {early}, late {late}");
    assert!(late < 0.6, "converged frames still flicker: {late}");
    Ok(())
}

/// Mean absolute luminance difference between vertically adjacent pixels divided by the same
/// between horizontally adjacent ones. Horizontal stripes (a row-periodic seam) push it up;
/// isotropic cloud texture keeps it near 1.
fn row_col_ratio(px: &[u8]) -> f32 {
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let (mut rows, mut cols) = (0.0f32, 0.0f32);
    for y in 1..h {
        for x in 1..w {
            let c = luma(px, y * w + x);
            rows += (c - luma(px, (y - 1) * w + x)).abs();
            cols += (c - luma(px, y * w + x - 1)).abs();
        }
    }
    rows / cols.max(1e-3)
}

/// Regression gate for the r3 scanline stripes (step-count seams along screen rows): a converged
/// cloud frame from above and an overcast frame from below have no row-periodic energy beyond
/// what the (horizontally stretched) layer geometry gives.
#[test]
fn no_row_periodic_stripes() -> Result<()> {
    let mut r = renderer()?;
    for (h, pitch, what) in [(3000.0, -0.35, "above"), (300.0, 0.9, "below")] {
        r.set_clouds(layer(0.85));
        r.reset_temporal_history();
        let img = frame(&mut r, camera(h, pitch), 32)?;
        let ratio = row_col_ratio(&img);
        assert!(ratio < 1.6, "{what}: row/column difference ratio {ratio} (horizontal stripes)");
        // Second-difference test along columns: alternating rows would show here.
        let (w, hh) = (SIZE[0] as usize, SIZE[1] as usize);
        let (mut second, mut first) = (0.0f32, 0.0f32);
        for y in 2..hh {
            for x in 0..w {
                let (a, b, c) = (luma(&img, (y - 2) * w + x), luma(&img, (y - 1) * w + x), luma(&img, y * w + x));
                second += (a - 2.0 * b + c).abs();
                first += (c - b).abs();
            }
        }
        assert!(second < first * 1.6, "{what}: row second difference {second} vs first {first}");
    }
    Ok(())
}
