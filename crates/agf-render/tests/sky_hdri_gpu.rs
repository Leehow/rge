//! GPU tests for equirectangular HDRI sky background, yaw alignment, and sky-ambient tint.
//!
//! 1. With `sky_hdri: None`, rendering is bit-for-bit identical to the analytic sky baseline.
//! 2. With a synthetic equirectangular HDRI (distinct azimuth bands), the visible sky samples
//!    the expected direction at `yaw = 0` and rotates accurately under `yaw_rad`.
//! 3. With `ambient_tint_enabled: true`, the baked sky IBL shifts diffuse fill chromaticity
//!    toward `ambient_tint` while keeping overall fill luminance close to the un-tinted baseline.
#![cfg(feature = "gpu-tests")]

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, Environment, Graphics, OutdoorScene, OutdoorSky, PostFx, Realism, Renderer,
    SceneLightingExt, SkyHdri,
};
use std::sync::Arc;

fn make_renderer(size: [u32; 2]) -> Renderer {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None).expect("GPU adapter");
    let mut r = Renderer::new(gpu, size, None).expect("renderer");
    r.environment = Some(Environment {
        azimuth: 0.0,
        elevation: -0.65,
        illuminance: 35_000.0,
        ambient: 0.0,
        shadows: false,
    });
    r.set_post_fx(PostFx {
        enabled: true,
        exposure: 1.0,
        bloom_intensity: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        temperature: 0.0,
        vignette: 0.0,
        agx: false,
        look: None,
        ..PostFx::default()
    });
    r
}

fn look_camera(size: [u32; 2], focus: [f32; 3], distance: f32, yaw_rad: f32, pitch_rad: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: focus[0], v: focus[2], h: focus[1] },
        distance,
        yaw_rad,
        pitch_rad,
        ortho_height: 10.0,
        fov_y_rad: 50.0_f32.to_radians(),
        near: 0.1,
        far: 1_000.0,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, size)
}

fn synthetic_band_hdri(yaw_rad: f32, radiance_scale: f32, tint: [f32; 3], tint_on: bool) -> Arc<SkyHdri> {
    // 64x32 equirectangular HDRI:
    //   u in [0.35, 0.65) (around -Z, az=0): strong red [0.9, 0.1, 0.1]
    //   u in [0.10, 0.35) (around -X, az=+90): strong green [0.1, 0.9, 0.1]
    //   elsewhere: strong blue [0.1, 0.1, 0.9]
    let (w, h) = (64u32, 32u32);
    let mut rgb = vec![[0.1f32, 0.1, 0.9]; (w * h) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let u = (x as f32 + 0.5) / w as f32;
            rgb[y * w as usize + x] = if (0.35..0.65).contains(&u) {
                [0.9, 0.1, 0.1]
            } else if (0.10..0.35).contains(&u) {
                [0.1, 0.9, 0.1]
            } else {
                [0.1, 0.1, 0.9]
            };
        }
    }
    let img = agf_assets::hdri::HdriImage { width: w, height: h, rgb };
    let rgba16f = agf_assets::hdri::to_rgba16f_bytes(&img, 2000.0);
    Arc::new(SkyHdri {
        width: w,
        height: h,
        rgba16f,
        digest: [7u8; 32],
        yaw_rad,
        vertical_offset_rad: 0.0,
        radiance_scale,
        ambient_tint: tint,
        ambient_tint_enabled: tint_on,
    })
}

fn mean_rgb(pixels: &[u8]) -> [f64; 3] {
    let mut s = [0.0f64; 3];
    let n = (pixels.len() / 4) as f64;
    for p in pixels.chunks_exact(4) {
        s[0] += p[0] as f64;
        s[1] += p[1] as f64;
        s[2] += p[2] as f64;
    }
    [s[0] / n, s[1] / n, s[2] / n]
}

#[test]
fn sky_hdri_renders_equirectangular_and_rotates_with_yaw() {
    let size = [64, 64];
    let mut r = make_renderer(size);
    let empty = Scene { bounds: [-10.0, -10.0, 10.0, 10.0], visibility: None, shapes: Vec::new().into() };
    // yaw_rad = PI looks from +Z toward -Z; positive pitch_rad puts eye below focus looking UP
    // into the upper sky hemisphere (so every pixel in the 50° vertical FOV has ray_dir.y > 0).
    r.camera = Some(look_camera(size, [0.0, 4.0, -10.0], 10.0, std::f32::consts::PI, 0.55));

    // 1. No HDRI -> analytic blue daylight sky (B > R).
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: None,
        revision: 1,
        ..OutdoorScene::default()
    })));
    let t = r.draw(&empty, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
    r.gpu.wait(t).unwrap();
    let base_px = r.capture().unwrap().pixels;
    let base = mean_rgb(&base_px);
    assert!(base[2] > base[0], "analytic sky should be bluish: {base:?}");

    // 2. HDRI at yaw = 0 looking toward -Z (u = 0.5) -> red band.
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: Some(synthetic_band_hdri(0.0, 1.0, [1.0; 3], false)),
        revision: 2,
        ..OutdoorScene::default()
    })));
    let t = r.draw(&empty, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
    r.gpu.wait(t).unwrap();
    let red = mean_rgb(&r.capture().unwrap().pixels);
    assert!(red[0] > red[1] * 1.8 && red[0] > red[2] * 1.8, "expected red at -Z yaw=0, got {red:?}");

    // 3. Rotate HDRI by yaw = -90 deg: the -X green band (az=+90) rotates to az=0 (-Z).
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: Some(synthetic_band_hdri(-std::f32::consts::FRAC_PI_2, 1.0, [1.0; 3], false)),
        revision: 3,
        ..OutdoorScene::default()
    })));
    let t = r.draw(&empty, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
    r.gpu.wait(t).unwrap();
    let green = mean_rgb(&r.capture().unwrap().pixels);
    assert!(green[1] > green[0] * 1.8 && green[1] > green[2] * 1.8, "expected green at -Z yaw=-90deg, got {green:?}");

    // 4. Clearing sky_hdri back to None restores the analytic sky byte-for-byte.
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: None,
        revision: 4,
        ..OutdoorScene::default()
    })));
    let t = r.draw(&empty, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
    r.gpu.wait(t).unwrap();
    let restored_px = r.capture().unwrap().pixels;
    assert_eq!(base_px, restored_px, "disabling sky_hdri must match analytic sky byte-for-byte");
}

#[test]
fn sky_hdri_ambient_tint_shifts_ibl_chromaticity_without_changing_luminance() {
    let size = [64, 64];
    let mut r = make_renderer(size);
    // Neutral grey slab facing +Y, illuminated ONLY by sky IBL (direct sun illuminance = 0).
    r.environment = Some(Environment {
        azimuth: 0.0,
        elevation: -0.65,
        illuminance: 0.0,
        ambient: 0.0,
        shadows: false,
    });
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            hemi_enabled: true,
            realism: Realism { sky_ibl: true, ibl_diffuse: 1.0, ibl_specular: 0.0, ..Realism::default() },
            ..Atmosphere::default()
        },
    });

    let slab = Shape {
        placement: Default::default(),
        min: [-20.0, -1.0, -20.0],
        max: [20.0, 0.0, 20.0],
        color: [0.5, 0.5, 0.5, 1.0],
        object: None,
        cell: None,
    };
    let scene = Scene {
        bounds: [-25.0, -25.0, 25.0, 25.0],
        visibility: None,
        shapes: vec![slab].into(),
    };
    // Look nearly straight down onto the top (+Y) face of the neutral grey slab (pitch_rad < 0 places eye above focus).
    r.camera = Some(look_camera(size, [0.0, 0.0, 0.0], 6.0, 0.0, -1.35));

    let capture_slab = |r: &mut Renderer, hdri: Option<Arc<SkyHdri>>, rev: u64| -> [f64; 3] {
        r.set_outdoor(Some(Arc::new(OutdoorScene {
            sky: OutdoorSky::daylight(),
            sky_hdri: hdri,
            revision: rev,
            ..OutdoorScene::default()
        })));
        let t = r.draw(&scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
        r.gpu.wait(t).unwrap();
        mean_rgb(&r.capture().unwrap().pixels)
    };

    let untinted = capture_slab(&mut r, None, 1);
    // Warm tint with unit Rec.709 luminance: 0.2126*1.35 + 0.7152*0.96 + 0.0722*0.365 = 1.000
    let warm_tint = [1.35f32, 0.96, 0.365];
    let tinted = capture_slab(&mut r, Some(synthetic_band_hdri(0.0, 1.0, warm_tint, true)), 2);
    assert!(
        tinted[0] > tinted[2] * 1.3 && untinted[2] > untinted[0],
        "warm ambient tint should shift IBL fill from blue to warm: untinted={untinted:?} tinted={tinted:?}"
    );
    let to_lin = |v: f64| {
        let a = v / 255.0;
        if a <= 0.04045 { a / 12.92 } else { ((a + 0.055) / 1.055).powf(2.4) }
    };
    let lum = |c: [f64; 3]| 0.2126 * to_lin(c[0]) + 0.7152 * to_lin(c[1]) + 0.0722 * to_lin(c[2]);
    let l0 = lum(untinted);
    let l1 = lum(tinted);
    assert!(
        (l1 - l0).abs() / l0.max(1e-6) < 0.12,
        "luminance-normalised ambient tint should preserve fill luminance: l0={l0:.4} l1={l1:.4}"
    );
}

#[test]
fn sky_hdri_never_exposes_below_horizon_ground() {
    let size = [64, 64];
    let mut r = make_renderer(size);
    let empty = Scene { bounds: [-10.0, -10.0, 10.0, 10.0], visibility: None, shapes: Vec::new().into() };
    // Synthetic HDRI: pure sky blue [0.15, 0.35, 0.85] in the upper hemisphere (v < 0.5) and
    // bright magenta [5.0, 0.0, 5.0] in the lower hemisphere (v >= 0.5).
    let (w, h) = (64u32, 32u32);
    let mut rgb = vec![[0.15f32, 0.35, 0.85]; (w * h) as usize];
    for y in (h / 2) as usize..h as usize {
        for x in 0..w as usize {
            rgb[y * w as usize + x] = [5.0, 0.0, 5.0];
        }
    }
    let img = agf_assets::hdri::HdriImage { width: w, height: h, rgb };
    let hdri = Arc::new(SkyHdri {
        width: w,
        height: h,
        rgba16f: agf_assets::hdri::to_rgba16f_bytes(&img, 2000.0),
        digest: [9u8; 32],
        yaw_rad: 0.0,
        vertical_offset_rad: 0.0,
        radiance_scale: 1.0,
        ambient_tint: [1.0; 3],
        ambient_tint_enabled: false,
    });
    // Pitch downward well below the horizon (pitch_rad < 0 places eye above focus looking down).
    r.camera = Some(look_camera(size, [0.0, 0.0, 0.0], 10.0, std::f32::consts::PI, -0.7));
    r.set_outdoor(Some(Arc::new(OutdoorScene {
        sky: OutdoorSky::daylight(),
        sky_hdri: Some(hdri),
        revision: 1,
        ..OutdoorScene::default()
    })));
    let t = r.draw(&empty, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None).unwrap();
    r.gpu.wait(t).unwrap();
    let px = r.capture().unwrap().pixels;
    let avg = mean_rgb(&px);
    // Magenta lower hemisphere would drive R >> G (e.g. R > 200, G ~ 0). Assert zero magenta leak.
    assert!(
        avg[0] < 160.0 && (avg[0] - avg[1]) < 45.0,
        "HDRI lower hemisphere magenta leaked below horizon: avg={avg:?}"
    );
}
