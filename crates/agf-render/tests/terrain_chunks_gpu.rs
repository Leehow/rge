#![cfg(feature = "gpu-tests")]
//! Chunked (CDLOD) heightfield terrain + far ring, rendered offscreen.
//!
//! Synthetic data only: a 4 km near field (analytic hills + one ridge) and a 24 km far ring
//! whose outer part rises into mountains. Both fields sample the same analytic function, so the
//! seam between them is consistent like generator output would be.

use agf_core::{
    Camera, Mode, Scene,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Environment, Graphics, OutdoorScene, OutdoorSky, PostFx, Renderer, SoftShadows,
    TERRAIN_SKIP_FAR_SHADOW, TerrainFarRing, TerrainHeightfield,
};
use anyhow::Result;
use std::{path::PathBuf, sync::Arc};

const NEAR_SIZE: f32 = 4000.0;
const NEAR_RES: u32 = 2049;
const RING_SIZE: f32 = 24_000.0;
const RING_RES: u32 = 1025;
/// Camera planes used for a 30 km view (see docs/08-renderer.md §8.3a on depth precision).
const NEAR_PLANE: f32 = 1.0;
const FAR_PLANE: f32 = 30_000.0;

fn height(x: f32, z: f32) -> f32 {
    let hills = 18.0
        + 22.0 * (x * 0.0042).sin() * (z * 0.0031).cos()
        + 9.0 * ((x + z) * 0.011).sin()
        + 3.0 * (x * 0.037).sin() * (z * 0.029).sin();
    let ridge_d = (x * 0.8 - z * 0.6 - 700.0) / 260.0;
    let ridge = 140.0 * (-ridge_d * ridge_d).exp() * (0.75 + 0.25 * (z * 0.004).sin());
    let r = (x * x + z * z).sqrt();
    let t = ((r - 3200.0) / 5200.0).clamp(0.0, 1.0);
    let rise = t * t * (3.0 - 2.0 * t);
    let massif = 0.6 + 0.4 * (x * 0.00093).sin() * (z * 0.00121).cos();
    let crags = 1.0 - ((x * 0.0021 + 1.3).sin() * (z * 0.0017).cos()).abs();
    hills + ridge + rise * (1100.0 * massif + 500.0 * crags)
}

fn sample(origin: [f32; 2], size: f32, res: u32) -> Arc<Vec<f32>> {
    let step = size / (res - 1) as f32;
    let mut out = Vec::with_capacity((res * res) as usize);
    for iz in 0..res {
        for ix in 0..res {
            out.push(height(
                origin[0] + ix as f32 * step,
                origin[1] + iz as f32 * step,
            ));
        }
    }
    Arc::new(out)
}

fn heightfield(with_ring: bool) -> Arc<TerrainHeightfield> {
    let origin = [-NEAR_SIZE * 0.5, -NEAR_SIZE * 0.5];
    let mut hf = TerrainHeightfield::new(
        NEAR_SIZE,
        NEAR_RES,
        origin,
        sample(origin, NEAR_SIZE, NEAR_RES),
    );
    if with_ring {
        let ro = [-RING_SIZE * 0.5, -RING_SIZE * 0.5];
        hf.far_ring = Some(TerrainFarRing {
            size_m: RING_SIZE,
            resolution: RING_RES,
            heights: sample(ro, RING_SIZE, RING_RES),
        });
        assert_eq!(hf.far_ring_origin(), Some(ro));
    }
    Arc::new(hf)
}

fn outdoor(hf: Option<Arc<TerrainHeightfield>>, revision: u64) -> Arc<OutdoorScene> {
    let mut sky = OutdoorSky::daylight();
    // Thin air so 10+ km geometry stays legible; no painted mountain ring to confuse the diff.
    sky.aerial_fog_density = 0.000_06;
    sky.aerial_fog_start = 300.0;
    sky.mountain_height = 0.0;
    Arc::new(OutdoorScene {
        sky,
        heightfield: hf,
        revision,
        ..OutdoorScene::default()
    })
}

/// Perspective camera at `eye` looking along yaw/pitch (yaw 0 = -Z... see Pose::camera).
fn look(size: [u32; 2], eye: [f32; 3], yaw: f32, pitch: f32) -> (Camera, [f32; 3]) {
    let d = 10.0;
    let (s, c) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let view = [s * cp, sp, c * cp];
    let focus = [
        eye[0] + view[0] * d,
        eye[1] + view[1] * d,
        eye[2] + view[2] * d,
    ];
    let cam = Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance: d,
        yaw_rad: yaw,
        pitch_rad: pitch,
        ortho_height: 16.0,
        fov_y_rad: 0.85,
        near: NEAR_PLANE,
        far: FAR_PLANE,
        controls: Controls {
            min_distance: 1.0,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, size);
    let e = cam.eye;
    assert!((e[0] - eye[0]).abs() < 0.01 && (e[2] - eye[2]).abs() < 0.01);
    (cam, view)
}

/// Screen row of the eye-level horizon straight ahead.
fn horizon_row(cam: &Camera, eye: [f32; 3], view: [f32; 3]) -> f32 {
    let l = (view[0] * view[0] + view[2] * view[2]).sqrt();
    let p = [
        eye[0] + view[0] / l * 20_000.0,
        eye[1],
        eye[2] + view[2] / l * 20_000.0,
    ];
    cam.project(p)[1]
}

fn renderer(size: [u32; 2]) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.clear_rgba = [1.0, 0.0, 1.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 2.3,
        elevation: -0.55,
        illuminance: 24_000.0,
        ambient: 110.0,
        shadows: true,
    });
    r.set_post_fx(PostFx::diorama_hdr());
    Ok(r)
}

fn render(r: &mut Renderer, cam: Camera, size: [u32; 2]) -> Result<Vec<u8>> {
    let scene = Scene {
        bounds: [-50.0, -50.0, 50.0, 50.0],
        visibility: None,
        shapes: Vec::new().into(),
    };
    r.camera = Some(cam);
    r.time_seconds = 0.0;
    r.draw(
        &scene,
        Mode::Diorama,
        [0, 0, size[0], size[1]],
        false,
        None,
        None,
    )?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn px(img: &[u8], size: [u32; 2], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * size[0] + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

fn differs(a: [u8; 3], b: [u8; 3], t: u8) -> bool {
    (0..3).any(|c| a[c].abs_diff(b[c]) > t)
}

/// Pixels in rows `y0..y1` that are sky (equal to the sky-only render), clear colour, or black.
fn holes(img: &[u8], sky: &[u8], size: [u32; 2], y0: u32, y1: u32) -> (usize, usize, usize) {
    let (mut skyish, mut clear, mut black) = (0, 0, 0);
    for y in y0..y1.min(size[1]) {
        for x in 0..size[0] {
            let p = px(img, size, x, y);
            if !differs(p, px(sky, size, x, y), 2) {
                skyish += 1;
            }
            if p == [255, 0, 255] {
                clear += 1;
            }
            if p.iter().all(|&c| c < 3) {
                black += 1;
            }
        }
    }
    (skyish, clear, black)
}

fn out_dir() -> PathBuf {
    let dir = std::env::var_os("TERRAIN_CHUNKS_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("agf-terrain-chunks"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn save(img: &[u8], size: [u32; 2], path: &std::path::Path) -> Result<()> {
    image::RgbaImage::from_raw(size[0], size[1], img.to_vec())
        .expect("capture size")
        .save(path)?;
    println!("saved {}", path.display());
    Ok(())
}

#[test]
fn coarse_far_ring_casts_outside_but_not_inside_near_field_hole() -> Result<()> {
    let size = [128, 128];
    let mut r = renderer(size)?;
    // Sun from +X: a 20 m caster can shadow a receiver ~29 m to its left.
    r.environment = Some(Environment {
        azimuth: -std::f32::consts::FRAC_PI_2,
        elevation: -0.6,
        illuminance: 24_000.0,
        ambient: 110.0,
        shadows: true,
    });
    // 32 m far texels => 1024 m leaf patches cross the inner edge at +/-992 m.
    // A high, flat ring makes the bug visible even with no other casters in the scene.
    let mut hf = TerrainHeightfield::new(2048.0, 257, [-1024.0; 2], Arc::new(vec![0.0; 257 * 257]));
    hf.far_ring = Some(TerrainFarRing {
        size_m: 32_768.0,
        resolution: 1025,
        heights: Arc::new(vec![20.0; 1025 * 1025]),
    });
    r.set_outdoor(Some(outdoor(Some(Arc::new(hf)), 1)));
    let (inside, _) = look(size, [0.0, 28.0, 0.0], 0.0, -1.4);
    let (seam, _) = look(size, [982.0, 28.0, 0.0], 0.0, -1.4);
    let legacy = render(&mut r, inside, size)?;
    r.set_soft_shadows(SoftShadows {
        enabled: true,
        ..SoftShadows::default()
    });
    let fixed = render(&mut r, inside, size)?;
    let seam_shadow = render(&mut r, seam, size)?;
    r.terrain_profile_skip = TERRAIN_SKIP_FAR_SHADOW;
    let no_far_shadow = render(&mut r, inside, size)?;
    let seam_lit = render(&mut r, seam, size)?;
    r.terrain_profile_skip = 0;

    let changed = |a: &[u8], b: &[u8]| {
        a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count()
    };
    let legacy_changed = changed(&legacy, &fixed);
    let inside_changed = changed(&fixed, &no_far_shadow);
    let luminance_sum = |img: &[u8]| {
        px(img, size, size[0] / 2, size[1] / 2)
            .into_iter()
            .map(u32::from)
            .sum::<u32>()
    };
    let seam_shadow_rgb = luminance_sum(&seam_shadow);
    let seam_lit_rgb = luminance_sum(&seam_lit);
    println!(
        "far-ring CSM: legacy vs clipped {legacy_changed} px; clipped vs no far caster inside {inside_changed} px; seam center RGB sums {seam_shadow_rgb} (shadow) vs {seam_lit_rgb} (lit)"
    );
    assert_eq!(inside_changed, 0, "hidden far-ring geometry cast a shadow");
    assert!(
        seam_lit_rgb > seam_shadow_rgb + 30,
        "dropping the entire crossing patch would remove the valid shadow at the seam"
    );

    #[cfg(feature = "shader-hot")]
    check_far_ring_shadow_hot_reload(&mut r, inside, size, &fixed)?;

    r.set_soft_shadows(SoftShadows::default());
    assert_eq!(
        render(&mut r, inside, size)?,
        legacy,
        "turning soft shadows off must restore the legacy far-ring caster pixels"
    );
    r.terrain_profile_skip = TERRAIN_SKIP_FAR_SHADOW;
    let legacy_no_far_shadow = render(&mut r, inside, size)?;
    let legacy_darker = legacy
        .chunks_exact(4)
        .zip(legacy_no_far_shadow.chunks_exact(4))
        .filter(|(with, without)| u16::from(with[0]) + 10 < u16::from(without[0]))
        .count();
    println!("far-ring CSM legacy: {legacy_darker} darker pixels from the uncut caster");
    assert!(
        legacy_darker > 100,
        "the default path must keep the legacy uncut far-ring caster"
    );
    Ok(())
}

#[cfg(feature = "shader-hot")]
fn check_far_ring_shadow_hot_reload(
    r: &mut Renderer,
    camera: Camera,
    size: [u32; 2],
    cold: &[u8],
) -> Result<()> {
    use agf_render::shader_hot::{ShaderUnit, embedded_source};
    use std::{fs, time::SystemTime};

    struct ShaderDir(PathBuf);
    impl Drop for ShaderDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("agf-csm-hole-{}-{nonce}", std::process::id()));
    fs::create_dir(&path)?;
    let dir = ShaderDir(path);
    r.set_shader_dir(&dir.0);
    let file = dir.0.join("terrain_chunks.wgsl");
    let source = embedded_source("terrain_chunks.wgsl").unwrap();
    let uncut = source.replacen("if chunk_inside_hole(in.xz) {", "if false {", 1);
    assert_ne!(source, uncut, "the edit must disable the shadow hole test");
    let mut reload = |src: &str| -> Result<Vec<u8>> {
        fs::write(&file, src)?;
        let report = r.reload_shaders(true);
        assert!(
            report.ok(),
            "shader reload failed: {:?}",
            report.failed_units
        );
        assert!(report.rebuilt_units.contains(&ShaderUnit::Outdoor));
        render(r, camera, size)
    };
    let phantom = reload(&uncut)?;
    let darker = phantom
        .chunks_exact(4)
        .zip(cold.chunks_exact(4))
        .filter(|(old, new)| old[0] as u16 + 10 < new[0] as u16)
        .count();
    println!("far-ring CSM negative control: {darker} darker pixels with discard disabled");
    assert!(darker > 100, "the uncut shader must reproduce the phantom");
    let hot = reload(source)?;
    assert_eq!(hot, cold, "restored hot pipeline must match cold pixels");
    Ok(())
}

#[test]
fn chunked_terrain_with_far_ring_renders_without_holes_and_bounded_nodes() -> Result<()> {
    let size = [960, 540];
    let mut r = renderer(size)?;
    let dir = out_dir();
    let with_ring = outdoor(Some(heightfield(true)), 1);
    let near_only = outdoor(
        Some(
            with_ring
                .heightfield
                .as_ref()
                .map(|h| {
                    let mut n = (**h).clone();
                    n.far_ring = None;
                    Arc::new(n)
                })
                .unwrap(),
        ),
        2,
    );
    let sky_only = outdoor(None, 3);

    // View A: on a hill inside the near field, looking outward (+X) just below the horizon.
    let eye_a = [900.0, height(900.0, -300.0) + 45.0, -300.0];
    let (cam_a, view_a) = look(size, eye_a, std::f32::consts::FRAC_PI_2, -0.06);
    // View B: aerial, 1.4 km up over the field edge looking across the field.
    let eye_b = [-1900.0, height(-1900.0, -2300.0) + 1400.0, -2300.0];
    let (cam_b, view_b) = look(size, eye_b, 0.75, -0.42);

    let mut results = Vec::new();
    for (name, cam, eye, view) in [
        ("ground_outward", cam_a, eye_a, view_a),
        ("aerial", cam_b, eye_b, view_b),
    ] {
        r.set_outdoor(Some(Arc::clone(&with_ring)));
        let img = render(&mut r, cam, size)?;
        let stats = r
            .terrain_chunk_stats()
            .expect("chunk stats with a heightfield");
        save(&img, size, &dir.join(format!("terrain_{name}.png")))?;
        r.set_outdoor(Some(Arc::clone(&sky_only)));
        let sky = render(&mut r, cam, size)?;
        r.set_outdoor(Some(Arc::clone(&near_only)));
        let near_img = render(&mut r, cam, size)?;
        save(
            &near_img,
            size,
            &dir.join(format!("terrain_{name}_no_ring.png")),
        )?;
        let horizon = horizon_row(&cam, eye, view);
        println!("{name}: stats {stats:?} horizon row {horizon:.1}");
        results.push((name, img, sky, near_img, stats, horizon));
    }

    for (name, img, sky, near_img, stats, horizon) in &results {
        // Node budget: 4 km near field + 24 km ring stays well bounded.
        assert!(
            stats.near > 0 && stats.far > 0,
            "{name}: both fields drawn {stats:?}"
        );
        assert!(
            stats.main_total() < 2000,
            "{name}: too many chunks {stats:?}"
        );
        assert!(
            stats.shadow.iter().any(|&n| n > 0),
            "{name}: terrain casts into cascades {stats:?}"
        );
        assert!(
            stats.shadow.iter().all(|&n| n < 2000),
            "{name}: shadow chunk budget {stats:?}"
        );

        // Everything well below the horizon must be terrain: no sky, clear colour, or black (NaN).
        let y0 = (*horizon as u32 + 40).min(size[1]);
        let (skyish, clear, black) = holes(img, sky, size, y0, size[1]);
        let total = ((size[1] - y0) * size[0]) as usize;
        println!(
            "{name}: below-horizon rows {y0}.. sky={skyish} clear={clear} black={black} of {total}"
        );
        assert!(total > 10_000, "{name}: test camera must see ground");
        assert_eq!(clear, 0, "{name}: clear colour leaked through terrain");
        assert!(black * 1000 < total, "{name}: black/NaN pixels {black}");
        assert!(
            skyish * 1000 < total,
            "{name}: sky visible through terrain holes {skyish}"
        );
        // Terrain differs from sky (it is lit geometry, not background).
        let _ = near_img;
    }

    // Far-ring mountains must rise above the near horizon in the outward view.
    let (_, img, _, near_img, _, horizon) = &results[0];
    let top = (*horizon as u32).saturating_sub(4);
    let mut above = 0usize;
    for y in 0..top {
        for x in 0..size[0] {
            if differs(px(img, size, x, y), px(near_img, size, x, y), 10) {
                above += 1;
            }
        }
    }
    let area = (top * size[0]) as usize;
    println!("far mountains above horizon: {above} of {area} px");
    assert!(
        above * 20 > area,
        "far-ring mountains must appear above the horizon ({above}/{area})"
    );
    Ok(())
}

#[test]
fn far_terrain_material_splits_layers_and_adds_detail_without_breaking_disabled_path() -> Result<()> {
    let size = [640, 360];
    let mut r = renderer(size)?;
    let eye = [900.0, height(900.0, -300.0) + 45.0, -300.0];
    let (cam, view) = look(size, eye, std::f32::consts::FRAC_PI_2, -0.06);
    let horizon = horizon_row(&cam, eye, view);

    let base_hf = heightfield(true);
    let disabled_hf = {
        let mut h = (*base_hf).clone();
        h.surface.far_material.enabled = false;
        h.surface.far_material.normal_detail = 2.0;
        Arc::new(h)
    };
    let enabled_hf = {
        let mut h = (*base_hf).clone();
        h.surface.far_material.enabled = true;
        h.surface.far_material.fade_distance_m = [400.0, 1200.0];
        h.surface.far_material.grass.height_m = [-50.0, 650.0];
        h.surface.far_material.forest.height_m = [40.0, 850.0];
        h.surface.far_material.rock.height_m = [700.0, 4000.0];
        h.surface.far_material.rock.slope_deg = [24.0, 90.0];
        h.surface.far_material.rock.concavity_bias = 0.85;
        h.surface.far_material.grass.concavity_bias = 0.70;
        h.surface.far_material.snow.height_m = [900.0, 4000.0];
        h.surface.far_material.snow.aspect_bias = 0.75;
        h.surface.far_material.snow.concavity_bias = 0.90;
        Arc::new(h)
    };

    r.set_outdoor(Some(outdoor(Some(Arc::clone(&base_hf)), 10)));
    let img_base = render(&mut r, cam, size)?;
    r.set_outdoor(Some(outdoor(Some(disabled_hf), 11)));
    let img_off = render(&mut r, cam, size)?;
    assert_eq!(
        img_base, img_off,
        "disabled far_material must stay byte-identical to default"
    );

    r.set_outdoor(Some(outdoor(Some(enabled_hf), 12)));
    let img_on = render(&mut r, cam, size)?;
    r.set_outdoor(Some(outdoor(None, 13)));
    let img_sky = render(&mut r, cam, size)?;

    // Measure far-mountain pixels above horizon: non-black, distinct from disabled, rich local detail.
    let top = (horizon as u32).saturating_sub(2);
    let (mut mtn_px, mut changed, mut black) = (0usize, 0usize, 0usize);
    let mut grad_sum_on = 0.0f64;
    let mut grad_sum_base = 0.0f64;
    let luma = |p: [u8; 3]| 0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64;
    for y in 1..top {
        for x in 1..size[0] - 1 {
            let p_on = px(&img_on, size, x, y);
            let p_sky = px(&img_sky, size, x, y);
            if !differs(p_on, p_sky, 6) {
                continue;
            }
            mtn_px += 1;
            if p_on.iter().all(|&c| c < 3) {
                black += 1;
            }
            let p_b = px(&img_base, size, x, y);
            if differs(p_on, p_b, 4) {
                changed += 1;
            }
            let r_on = px(&img_on, size, x + 1, y);
            let d_on = px(&img_on, size, x, y + 1);
            let r_b = px(&img_base, size, x + 1, y);
            let d_b = px(&img_base, size, x, y + 1);
            grad_sum_on += (luma(p_on) - luma(r_on)).abs() + (luma(p_on) - luma(d_on)).abs();
            grad_sum_base += (luma(p_b) - luma(r_b)).abs() + (luma(p_b) - luma(d_b)).abs();
        }
    }
    let detail_on = grad_sum_on / mtn_px.max(1) as f64;
    let detail_base = grad_sum_base / mtn_px.max(1) as f64;
    println!(
        "far_material oracle: mtn_px={mtn_px} changed={changed} black={black} local_grad base={detail_base:.2} on={detail_on:.2}"
    );
    assert!(mtn_px > 4000, "far mountains must be visible ({mtn_px})");
    assert_eq!(black, 0, "no NaN/black pixels on far mountains");
    assert!(
        changed * 2 > mtn_px,
        "far_material should visibly alter far mountain shading ({changed}/{mtn_px})"
    );
    assert!(
        detail_on > detail_base * 1.15,
        "far_material normal/layer detail should enrich far-mountain contrast ({detail_on:.2} vs {detail_base:.2})"
    );
    Ok(())
}

/// Release-mode throughput at 2560x1440 4x MSAA (ignored by default; run with --ignored).
#[test]
#[ignore]
fn chunked_terrain_frame_time_2560x1440() -> Result<()> {
    let size = [2560, 1440];
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect_for_timing(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, size, None, 4)?;
    r.environment = Some(Environment {
        azimuth: 2.3,
        elevation: -0.55,
        illuminance: 24_000.0,
        ambient: 110.0,
        shadows: true,
    });
    r.set_post_fx(PostFx::diorama_hdr());
    r.set_outdoor(Some(outdoor(Some(heightfield(true)), 1)));
    let scene = Scene {
        bounds: [-50.0, -50.0, 50.0, 50.0],
        visibility: None,
        shapes: Vec::new().into(),
    };
    let eye_a = [900.0, height(900.0, -300.0) + 45.0, -300.0];
    let eye_b = [-1900.0, height(-1900.0, -2300.0) + 1400.0, -2300.0];
    for (name, eye, yaw, pitch) in [
        ("ground_outward", eye_a, std::f32::consts::FRAC_PI_2, -0.06),
        ("aerial", eye_b, 0.75, -0.42),
    ] {
        let (cam, _) = look(size, eye, yaw, pitch);
        r.camera = Some(cam);
        let draw = |r: &mut Renderer, i: usize| {
            r.time_seconds = i as f32 / 60.0;
            r.draw(
                &scene,
                Mode::Diorama,
                [0, 0, size[0], size[1]],
                false,
                None,
                None,
            )
        };
        for i in 0..8 {
            draw(&mut r, i)?;
        }
        let warm = draw(&mut r, 8)?;
        r.gpu.wait(warm)?;
        let mut best = f64::INFINITY;
        let mut samples = Vec::new();
        let mut ablated = Vec::new();
        for round in 0..10 {
            // Odd rounds skip sky+terrain (profile_skip bit 2) to estimate its marginal cost.
            r.profile_skip = if round % 2 == 1 { 2 } else { 0 };
            let frames = 30;
            let start = std::time::Instant::now();
            let mut last = None;
            for i in 0..frames {
                last = Some(draw(&mut r, 9 + round * frames + i)?);
            }
            if let Some(t) = last {
                r.gpu.wait(t)?;
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            if r.profile_skip != 0 {
                ablated.push(ms);
                continue;
            }
            best = best.min(ms);
            samples.push(ms);
        }
        r.profile_skip = 0;
        samples.sort_by(f64::total_cmp);
        ablated.sort_by(f64::total_cmp);
        let stats = r.terrain_chunk_stats().unwrap();
        println!(
            "{name}: frame_ms median {:.2} best {:.2} | without sky+terrain median {:.2} best {:.2} | chunks near {} far {} shadow {:?} draws {}",
            samples[2],
            best,
            ablated[2],
            ablated[0],
            stats.near,
            stats.far,
            stats.shadow,
            stats.draw_calls
        );
    }
    Ok(())
}

#[test]
fn bedrock_and_vbao_multibounce_draw_near_and_far_terrain() -> Result<()> {
    use agf_core::mesh::Image;
    use agf_render::{
        Atmosphere, Realism, SceneLightingExt, TERRAIN_SKIP_FAR, TERRAIN_SKIP_NEAR, TerrainLayers,
    };

    let size = [160, 120];
    let mut r = renderer(size)?;
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            realism: Realism {
                vbao: true,
                ao_multibounce: true,
                ..Realism::default()
            },
            ..Atmosphere::default()
        },
    });

    let mut hf = TerrainHeightfield::new(128.0, 129, [-64.0; 2], Arc::new(vec![0.0; 129 * 129]));
    hf.far_ring = Some(TerrainFarRing {
        size_m: 512.0,
        resolution: 129,
        heights: Arc::new(vec![0.0; 129 * 129]),
    });
    let solid = |rgba: [u8; 4]| {
        Arc::new(Image {
            width: 4,
            height: 4,
            rgba: rgba.repeat(16),
        })
    };
    let mut scene = outdoor(Some(Arc::new(hf)), 1);
    Arc::make_mut(&mut scene).terrain_layers = Some(Arc::new(TerrainLayers {
        albedo: vec![solid([145, 114, 78, 255]); 5],
        normal: vec![solid([128, 128, 255, 255]); 5],
        arm: vec![solid([255, 220, 0, 128]); 5],
        world_size_m: [4.0; 5],
        bedrock: true,
        bedrock_keep: [0.0; 4],
    }));
    r.set_outdoor(Some(scene));

    // Look down across the +X seam. Both fields fill substantial parts of one frame.
    let (cam, _) = look(size, [64.0, 36.0, 0.0], 0.0, -1.4);
    let both = render(&mut r, cam, size)?;
    let stats = r.terrain_chunk_stats().expect("chunk stats");
    assert!(
        stats.near > 0 && stats.far > 0 && stats.cut > 0,
        "seam fixture: {stats:?}"
    );

    // Change only main-pass color draws. Camera, AO prepass and terrain resources stay fixed.
    r.terrain_profile_skip = TERRAIN_SKIP_FAR;
    let near = render(&mut r, cam, size)?;
    r.terrain_profile_skip = TERRAIN_SKIP_NEAR;
    let far = render(&mut r, cam, size)?;
    r.terrain_profile_skip = TERRAIN_SKIP_NEAR | TERRAIN_SKIP_FAR;
    let sky = render(&mut r, cam, size)?;

    let visible = |field: &[u8], other: &[u8]| {
        let mut count = 0;
        for y in 0..size[1] {
            for x in 0..size[0] {
                let full = px(&both, size, x, y);
                let background = px(&sky, size, x, y);
                if differs(full, background, 8)
                    && !differs(full, px(field, size, x, y), 2)
                    && !differs(background, px(other, size, x, y), 2)
                {
                    count += 1;
                }
            }
        }
        count
    };
    let near_pixels = visible(&near, &far);
    let far_pixels = visible(&far, &near);
    println!("bedrock + VBAO multibounce: {near_pixels} near pixels, {far_pixels} far pixels");
    assert!(
        near_pixels > 256,
        "near terrain missing: {near_pixels} pixels"
    );
    assert!(far_pixels > 256, "far terrain missing: {far_pixels} pixels");
    Ok(())
}

#[test]
fn terrain_blend_height_and_slope_noise_modify_transition_band() -> Result<()> {
    use agf_core::mesh::Image;
    use agf_render::{TerrainLayers, TerrainSurfaceRule};

    let size = [256, 192];
    let mut r = renderer(size)?;

    // Build a smooth synthetic knoll (128 m wide) whose flank sweeps continuously from 0° to ~58°
    // so the 35°..55° cliff transition band fills the centre of the frame.
    let res = 129u32;
    let span = 128.0f32;
    let origin = [-span * 0.5, -span * 0.5];
    let step = span / (res - 1) as f32;
    let mut heights = Vec::with_capacity((res * res) as usize);
    for iz in 0..res {
        for ix in 0..res {
            let x = origin[0] + ix as f32 * step;
            let z = origin[1] + iz as f32 * step;
            let d = (x * x + z * z).sqrt();
            // Smooth dome: peak ~28 m, flank slopes peak around ~50°.
            let h = 28.0 * (-((d / 26.0) * (d / 26.0))).exp();
            heights.push(h);
        }
    }
    let heights = Arc::new(heights);

    // Distinct synthetic PBR layers: bright green grass vs cool grey rock, with a striped
    // height map in rock.arm.a (low crevice stripes vs high ridge stripes) to verify height-lerp.
    let tex_n = 64u32;
    let solid = |rgba: [u8; 4]| {
        Arc::new(Image {
            width: tex_n,
            height: tex_n,
            rgba: rgba.repeat((tex_n * tex_n) as usize),
        })
    };
    let mut rock_arm_crevice_vs_ridge = Vec::with_capacity((tex_n * tex_n * 4) as usize);
    for y in 0..tex_n {
        for x in 0..tex_n {
            // Half the rock tile is a deep crevice (h=30), half is a proud stone ridge (h=235).
            let h_val = if ((x / 16) + (y / 16)) % 2 == 0 { 235u8 } else { 30u8 };
            rock_arm_crevice_vs_ridge.extend_from_slice(&[200, 210, 0, h_val]);
        }
    }
    let rock_arm = Arc::new(Image {
        width: tex_n,
        height: tex_n,
        rgba: rock_arm_crevice_vs_ridge,
    });
    let flat_n = solid([128, 128, 255, 255]);
    let grass_arm = solid([210, 220, 0, 140]);
    let layers = Arc::new(TerrainLayers {
        albedo: vec![
            solid([45, 130, 35, 255]),   // grass
            solid([140, 120, 95, 255]),  // road
            solid([160, 145, 115, 255]), // sand
            solid([70, 95, 45, 255]),    // forest
            solid([135, 135, 140, 255]), // rock
        ],
        normal: vec![
            Arc::clone(&flat_n),
            Arc::clone(&flat_n),
            Arc::clone(&flat_n),
            Arc::clone(&flat_n),
            Arc::clone(&flat_n),
        ],
        arm: vec![
            Arc::clone(&grass_arm),
            Arc::clone(&grass_arm),
            Arc::clone(&grass_arm),
            Arc::clone(&grass_arm),
            rock_arm,
        ],
        world_size_m: [4.0, 4.0, 4.0, 4.0, 4.0],
        bedrock: false,
        bedrock_keep: [0.0; 4],
    });

    let make_scene = |rule: TerrainSurfaceRule, rev: u64| {
        let mut hf = TerrainHeightfield::new(span, res, origin, Arc::clone(&heights));
        hf.surface = rule;
        let mut sky = OutdoorSky::daylight();
        sky.mountain_height = 0.0;
        Arc::new(OutdoorScene {
            sky,
            terrain_layers: Some(Arc::clone(&layers)),
            heightfield: Some(Arc::new(hf)),
            revision: rev,
            ..OutdoorScene::default()
        })
    };

    let (cam, _) = look(size, [0.0, 34.0, 62.0], std::f32::consts::PI, -0.35);

    // 1. Legacy defaults (0 px contract): exact default TerrainSurfaceRule.
    let legacy_rule = TerrainSurfaceRule {
        rock_normal_y: [55.0f32.to_radians().cos(), 35.0f32.to_radians().cos()],
        ..TerrainSurfaceRule::default()
    };
    r.set_outdoor(Some(make_scene(legacy_rule.clone(), 1)));
    let img_legacy = render(&mut r, cam, size)?;

    // 2. Soft height-blended + noisy transition (0118c values).
    let blended_rule = TerrainSurfaceRule {
        rock_normal_y: [59.0f32.to_radians().cos(), 35.0f32.to_radians().cos()],
        rock_slope_noise_deg: 10.0,
        rock_noise_scale_m: 6.5,
        edge_softness: 0.55,
        height_blend: true,
        ..TerrainSurfaceRule::default()
    };
    r.set_outdoor(Some(make_scene(blended_rule, 2)));
    let img_blended = render(&mut r, cam, size)?;

    let changed = img_legacy
        .chunks_exact(4)
        .zip(img_blended.chunks_exact(4))
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 2 || a[1].abs_diff(b[1]) > 2 || a[2].abs_diff(b[2]) > 2)
        .count();
    assert!(
        changed > 400,
        "height-blend + slope noise must visibly alter the transition band (changed={changed} px)"
    );
    // Switching back on the same renderer must select the original pipeline,
    // not retain the enhanced specialization from the prior scene.
    r.set_outdoor(Some(make_scene(legacy_rule, 3)));
    let img_restored = render(&mut r, cam, size)?;
    assert_eq!(img_legacy.len(), img_restored.len());
    assert_eq!(
        img_legacy.iter().zip(&img_restored).filter(|(a, b)| a != b).count(),
        0,
        "switching back to default terrain must reproduce the original RGBA bytes",
    );
    Ok(())
}
