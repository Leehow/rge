#![cfg(feature = "gpu-tests")]
//! GPU verification tests for contact-hardening soft shadows (PCSS), far terrain heightfield
//! shadows, short-range contact shadow cutoff, and shader-hot parity.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, Environment, Graphics, OutdoorScene, Realism, Renderer, SceneLightingExt,
    SoftShadows, Temporal, TerrainHeightfield, TerrainLod, TerrainSurfaceRule,
};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [384, 256];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32, far: f32) -> Camera {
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
        fov_y_rad: 0.72,
        near: 0.2,
        far,
        controls: Controls {
            min_distance: 0.5,
            max_distance: 2000.0,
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

fn renderer(samples: u32) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    Renderer::with_samples(gpu, SIZE, None, samples)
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

/// Measure 15%->85% luma transition width (in screen pixels) across a shadow edge from `x_from`
/// (shadow interior) toward `x_to` (sunlit ground) along row `y`.
fn edge_width_px(pixels: &[u8], y: u32, x_from: u32, x_to: u32) -> f32 {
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
    let t10 = min_l + 0.15 * span;
    let t90 = min_l + 0.85 * span;
    let mut k10 = None;
    let mut k90 = None;
    for k in 0..steps {
        let a = sample(k);
        let b = sample(k + 1);
        if k10.is_none() && b >= t10 && b > a {
            k10 = Some(k as f32 + ((t10 - a) / (b - a)).clamp(0.0, 1.0));
        }
        if k10.is_some() && b >= t90 && b > a {
            k90 = Some(k as f32 + ((t90 - a) / (b - a)).clamp(0.0, 1.0));
            break;
        }
    }
    match (k10, k90) {
        (Some(a), Some(b)) => (b - a).max(0.0),
        _ => 0.0,
    }
}

fn pillar_scene() -> Scene {
    // Flat bright ground + a tall 18 m slender tower standing at origin.
    Scene {
        bounds: [-32.0, -32.0, 32.0, 32.0],
        visibility: None,
        shapes: vec![
            boxed([-32.0, -0.5, -32.0], [32.0, 0.0, 32.0], [0.82, 0.82, 0.82, 1.0]),
            boxed([-0.8, 0.0, -0.8], [0.8, 18.0, 0.8], [0.45, 0.44, 0.42, 1.0]),
        ]
        .into(),
    }
}

#[test]
fn soft_shadows_off_is_bit_identical_and_pcss_contact_hardens() -> Result<()> {
    let mut r = renderer(1)?;
    r.clear_rgba = [0.05, 0.06, 0.08, 1.0];
    // Sun toward -Z (azimuth 0), elevation 35 deg -> shadow stretches along +Z (~25.7 m long).
    r.environment = Some(Environment {
        azimuth: 0.0,
        elevation: -(35.0_f32.to_radians()),
        illuminance: 24_000.0,
        ambient: 60.0,
        shadows: true,
    });
    let scene = pillar_scene();
    // Top-down angled camera framing the full shadow from z = 0 (root) to z = 25 (tip).
    let cam = camera([0.0, 0.0, 12.0], 26.0, 0.0, -1.25, 200.0);
    r.camera = Some(cam);
    r.set_temporal(Temporal::wgsl(1.0));

    let draw_converged = |r: &mut Renderer, soft: SoftShadows| -> Result<Vec<u8>> {
        r.set_soft_shadows(soft);
        r.reset_temporal_history();
        for i in 0..16 {
            r.time_seconds = i as f32 / 60.0;
            let t = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
            r.gpu.wait(t)?;
        }
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };

    let off0 = draw_converged(&mut r, SoftShadows::default())?;
    let on = draw_converged(
        &mut r,
        SoftShadows {
            enabled: true,
            sun_angular_diameter_deg: 2.0,
            max_blocker_distance_m: 60.0,
            min_filter_texels: 1.0,
            max_filter_texels: 28.0,
            ..SoftShadows::default()
        },
    )?;
    let off1 = draw_converged(&mut r, SoftShadows::default())?;

    assert_eq!(off0, off1, "disabling soft shadows must restore legacy pixels bit-for-bit");
    assert_ne!(off0, on, "enabling PCSS must visibly change the shadow");

    // Measure shadow edge width along +X near the pillar root (z = 2.0) vs near the tip (z = 21.0).
    let root_c = pixel_of(&cam, [0.0, 0.0, 2.0]);
    let root_r = pixel_of(&cam, [5.0, 0.0, 2.0]);
    let tip_c = pixel_of(&cam, [0.0, 0.0, 21.0]);
    let tip_r = pixel_of(&cam, [5.0, 0.0, 21.0]);

    let root_w = edge_width_px(&on, root_c[1], root_c[0], root_r[0]);
    let tip_w = edge_width_px(&on, tip_c[1], tip_c[0], tip_r[0]);
    assert!(
        tip_w > root_w + 2.0 && tip_w > root_w * 1.6,
        "PCSS penumbra must widen from root to tip: root={root_w:.2} px, tip={tip_w:.2} px"
    );
    Ok(())
}

#[test]
fn pcss_keeps_thin_central_blocker_with_a_wide_search() -> Result<()> {
    let mut r = renderer(1)?;
    // 0.10 m across vs. a ~0.9 m blocker search. The box is above the receiver
    // and offset from the camera focus, so the measured dark pixel is not the box.
    let scene = Scene {
        bounds: [-32.0, -32.0, 32.0, 32.0],
        visibility: None,
        shapes: vec![
            boxed([-32.0, -0.5, -32.0], [32.0, 0.0, 32.0], [0.82, 0.82, 0.82, 1.0]),
            boxed([-0.055, 1.98, -0.05], [0.055, 2.02, 0.05], [0.45, 0.44, 0.42, 1.0]),
        ]
        .into(),
    };
    let angle = 35_f32.to_radians();
    let z = 2.0 / angle.tan();
    let cam = camera([0.0, 0.0, z], 3.0, 0.0, -1.35, 160.0);
    r.camera = Some(cam);
    r.set_soft_shadows(SoftShadows {
        enabled: true,
        max_blocker_distance_m: 200.0,
        ..SoftShadows::default()
    });
    let sun = Environment {
        azimuth: 0.0,
        elevation: -angle,
        illuminance: 24_000.0,
        ambient: 60.0,
        shadows: true,
    };
    let mut draw = |shadows| -> Result<Vec<u8>> {
        r.environment = Some(Environment { shadows, ..sun });
        let t = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };
    let lit = draw(false)?;
    let shadowed = draw(true)?;
    let [x, y] = pixel_of(&cam, [0.0, 0.0, z]);
    let drop = luma_at(&lit, x, y) - luma_at(&shadowed, x, y);
    assert!(drop > 12.0, "thin blocker on the centre ray vanished: luma drop={drop:.1}");
    let [x, y] = pixel_of(&cam, [0.3, 0.0, z]);
    let off_axis_drop = (luma_at(&lit, x, y) - luma_at(&shadowed, x, y)).abs();
    assert!(off_axis_drop < 3.0, "receiver outside the contact shadow darkened: {off_axis_drop:.1}");
    Ok(())
}

#[test]
fn far_heightfield_shadows_darken_distant_mountain_valley() -> Result<()> {
    let mut r = renderer(1)?;
    r.clear_rgba = [0.2, 0.3, 0.5, 1.0];
    // Sun toward -Z (azimuth 0) at 22 deg elevation: a tall E-W ridge at z = -350 m casts a long
    // shadow south onto the valley around z = -220 m (both well beyond SHADOW_DISTANCE = 150 m).
    r.environment = Some(Environment {
        azimuth: 0.0,
        elevation: -(22.0_f32.to_radians()),
        illuminance: 28_000.0,
        ambient: 80.0,
        shadows: true,
    });
    let res = 129u32;
    let size_m = 1024.0f32;
    let mut heights = vec![0.0f32; (res * res) as usize];
    for iz in 0..res {
        let z = -size_m * 0.5 + (iz as f32 / (res - 1) as f32) * size_m;
        // Gaussian mountain ridge centred at z = -340 m, height 95 m.
        let dz = (z + 340.0) / 38.0;
        let h = 95.0 * (-dz * dz).exp();
        for ix in 0..res {
            heights[(iz * res + ix) as usize] = h;
        }
    }
    let hf = TerrainHeightfield {
        size_m,
        resolution: res,
        origin: [-size_m * 0.5, -size_m * 0.5],
        heights: Arc::new(heights),
        river_wetness: None,
        mesh_hole: None,
        far_ring: None,
        surface: TerrainSurfaceRule::default(),
        lod: TerrainLod::default(),
        canopy: None,
    };
    let mut outdoor = OutdoorScene::default();
    outdoor.heightfield = Some(Arc::new(hf));
    r.set_outdoor(Some(Arc::new(outdoor)));

    let scene = Scene {
        bounds: [-512.0, -512.0, 512.0, 512.0],
        visibility: None,
        shapes: Vec::new().into(),
    };
    // Camera at z = +14, y = 77 (yaw = PI puts camera on +Z side looking north -Z) over the
    // valley (z = -240, distance 254 m > 150 m) and the ridge behind it (z = -340, distance 354 m).
    let cam = camera([0.0, 20.0, -240.0], 260.0, std::f32::consts::PI, -0.22, 2000.0);
    r.camera = Some(cam);

    let draw_once = |r: &mut Renderer, far_on: bool| -> Result<Vec<u8>> {
        r.set_soft_shadows(SoftShadows {
            far_terrain_shadows: far_on,
            far_terrain_max_distance_m: 600.0,
            ..SoftShadows::default()
        });
        let t = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };

    let off = draw_once(&mut r, false)?;
    let on = draw_once(&mut r, true)?;
    let off2 = draw_once(&mut r, false)?;
    assert_eq!(off, off2, "turning far terrain shadows off must restore exact legacy pixels");

    let valley_px = pixel_of(&cam, [0.0, 0.5, -240.0]);
    let ridge_px = pixel_of(&cam, [0.0, 95.0, -340.0]);
    let v_off = luma_at(&off, valley_px[0], valley_px[1]);
    let v_on = luma_at(&on, valley_px[0], valley_px[1]);
    let r_off = luma_at(&off, ridge_px[0], ridge_px[1]);
    let r_on = luma_at(&on, ridge_px[0], ridge_px[1]);
    assert!(
        v_on + 18.0 < v_off,
        "far heightfield shadows must darken the valley behind the ridge (>150 m): off={v_off:.1}, on={v_on:.1}"
    );
    assert!(
        (r_on - r_off).abs() <= 6.0,
        "sunlit mountain ridge crest must remain lit: off={r_off:.1}, on={r_on:.1}"
    );
    #[cfg(feature = "shader-hot")]
    {
        r.set_soft_shadows(SoftShadows {
            far_terrain_shadows: true,
            far_terrain_max_distance_m: 600.0,
            ..SoftShadows::default()
        });
        let report = r.reload_shaders(true);
        assert!(report.ok(), "far-terrain shader hot-reload failed: {:?}", report.failed_units);
        let t = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
        r.gpu.check()?;
        let hot = r.capture()?.pixels;
        assert_eq!(on, hot, "hot-reloaded far-terrain shadow shader must match cold start");
    }
    Ok(())
}

#[test]
fn contact_shadows_respect_max_distance_cutoff() -> Result<()> {
    let mut r = renderer(4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: std::f32::consts::PI,
        elevation: -0.5,
        illuminance: 30_000.0,
        ambient: 50.0,
        shadows: false,
    });
    let scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            boxed([-8.0, -0.5, -8.0], [8.0, 0.0, 8.0], [0.8, 0.8, 0.8, 1.0]),
            boxed([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5], [0.6, 0.6, 0.6, 1.0]),
        ]
        .into(),
    };
    let cam = camera([0.0, 0.3, 0.0], 10.0, 0.0, -0.55, 200.0);
    r.camera = Some(cam);

    let render_cs = |r: &mut Renderer, max_d: f32| -> Result<Vec<u8>> {
        r.set_lighting_ext(SceneLightingExt {
            lights: Vec::new(),
            atmosphere: Atmosphere {
                realism: Realism {
                    contact_shadows: true,
                    contact_max_distance_m: max_d,
                    ..Realism::default()
                },
                ..Default::default()
            },
        });
        let t = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
        r.gpu.wait(t)?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };

    let unbounded = render_cs(&mut r, 0.0)?;
    let cut_short = render_cs(&mut r, 4.0)?; // box is ~10 m away -> contact shadows faded out
    let px = pixel_of(&cam, [0.0, 0.0, -0.62]);
    let l_unb = luma_at(&unbounded, px[0], px[1]);
    let l_cut = luma_at(&cut_short, px[0], px[1]);
    assert!(
        l_cut > l_unb + 25.0,
        "contact_max_distance_m=4 m must fade out contact shadows at 10 m: unbounded={l_unb:.1}, cut={l_cut:.1}"
    );
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn shader_hot_lighting_wgsl_matches_cold_start() -> Result<()> {
    let mut r = renderer(1)?;
    r.clear_rgba = [0.05, 0.06, 0.08, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.0,
        elevation: -(35.0_f32.to_radians()),
        illuminance: 24_000.0,
        ambient: 60.0,
        shadows: true,
    });
    let scene = pillar_scene();
    let cam = camera([0.0, 0.0, 12.0], 26.0, 0.0, -1.25, 200.0);
    r.camera = Some(cam);
    r.set_soft_shadows(SoftShadows {
        enabled: true,
        sun_angular_diameter_deg: 0.533,
        ..SoftShadows::default()
    });
    let t0 = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.wait(t0)?;
    let cold = r.capture()?.pixels;

    let report = r.reload_shaders(true);
    assert!(report.ok(), "shader hot-reload failed: {:?}", report.failed_units);
    let t1 = r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.wait(t1)?;
    let hot = r.capture()?.pixels;
    assert_eq!(cold, hot, "hot-reloaded lighting.wgsl must match cold-start pixels bit-for-bit");
    Ok(())
}
