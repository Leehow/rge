#![cfg(feature = "gpu-tests")]

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, CloudLayer, Environment, Graphics, OutdoorScene, Renderer, SceneLightingExt,
    SunShafts, Temporal, TemporalBackend, TerrainVertex, ValleyFog, VolumetricDebugView,
};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [128, 96];

fn camera() -> Camera {
    camera_with_far(100.0)
}

fn camera_with_far(far: f32) -> Camera {
    camera_with_size(SIZE, far)
}

fn camera_with_size_yaw(size: [u32; 2], far: f32, yaw_rad: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: -10.0,
            h: 10.0,
        },
        distance: 10.0,
        yaw_rad,
        pitch_rad: 0.0,
        ortho_height: 10.0,
        fov_y_rad: 0.5,
        near: 1.0,
        far,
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

fn camera_with_size(size: [u32; 2], far: f32) -> Camera {
    camera_with_size_yaw(size, far, std::f32::consts::PI)
}

/// Mean absolute 1-pixel horizontal neighbor difference in luminance over a rectangle:
/// sensitive to high-frequency single-frame speckle/jitter grain while smooth gradients stay tiny.
fn grain_metric(img: &[u8], size: [u32; 2], x0: u32, x1: u32, y0: u32, y1: u32) -> f32 {
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for y in y0..y1 {
        for x in (x0 + 1)..x1 {
            let a = pixel_rgb(img, size, x - 1, y);
            let b = pixel_rgb(img, size, x, y);
            let la = 0.2126 * f64::from(a[0]) + 0.7152 * f64::from(a[1]) + 0.0722 * f64::from(a[2]);
            let lb = 0.2126 * f64::from(b[0]) + 0.7152 * f64::from(b[1]) + 0.0722 * f64::from(b[2]);
            sum += (lb - la).abs();
            count += 1;
        }
    }
    (sum / count.max(1) as f64) as f32
}

fn black_box(min: [f32; 3], max: [f32; 3]) -> Shape {
    Shape {
        placement: Default::default(),
        min,
        max,
        color: [0.0, 0.0, 0.0, 1.0],
        object: None,
        cell: None,
    }
}

fn shot(r: &mut Renderer, cfg: SunShafts, shapes: Vec<Shape>) -> Result<Vec<u8>> {
    let mut atmosphere = Atmosphere::default();
    atmosphere.scattering.sun_shafts = cfg;
    shot_with_atmosphere(r, atmosphere, shapes)
}

fn shot_with_atmosphere(r: &mut Renderer, atmosphere: Atmosphere, shapes: Vec<Shape>) -> Result<Vec<u8>> {
    shot_sized(r, SIZE, atmosphere, shapes)
}

fn shot_sized(
    r: &mut Renderer,
    size: [u32; 2],
    atmosphere: Atmosphere,
    shapes: Vec<Shape>,
) -> Result<Vec<u8>> {
    r.set_lighting_ext(SceneLightingExt {
        atmosphere,
        lights: Vec::new(),
    });
    let scene = Scene {
        bounds: [-30.0, -100.0, 30.0, 10.0],
        visibility: None,
        shapes: shapes.into(),
    };
    r.draw(
        &scene,
        Mode::Diorama,
        [0, 0, size[0], size[1]],
        true,
        None,
        None,
    )?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn pixel_rgb(img: &[u8], size: [u32; 2], x: u32, y: u32) -> [u8; 3] {
    let o = ((y * size[0] + x) * 4) as usize;
    [img[o], img[o + 1], img[o + 2]]
}

fn centre_red(img: &[u8]) -> u8 {
    pixel_rgb(img, SIZE, SIZE[0] / 2, SIZE[1] / 2)[0]
}

fn maybe_save_evidence(name: &str, size: [u32; 2], rgba: &[u8]) -> Result<()> {
    let Ok(dir) = std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR") else {
        return Ok(());
    };
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let raw = std::path::PathBuf::from(trimmed);
    let root = if raw.is_absolute() {
        raw
    } else {
        agf_assets::tools_root().join(raw)
    };
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let img = image::RgbaImage::from_raw(size[0], size[1], rgba.to_vec())
        .ok_or_else(|| anyhow::anyhow!("invalid RGBA dimensions for {name}"))?;
    img.save(&path)?;
    Ok(())
}

#[test]
fn sun_shafts_respect_geometry_shadows_depth_and_disabled_path() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
        r.camera = Some(camera());
        r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        r.environment = Some(Environment {
            elevation: -std::f32::consts::FRAC_PI_2,
            illuminance: 48_000.0,
            ambient: 0.0,
            ..Default::default()
        });
        let cfg = SunShafts {
            enabled: true,
            extinction_per_m: 0.004,
            scale_height_m: 50.0,
            max_distance_m: 60.0,
            anisotropy: 0.0,
            albedo: 1.0,
            steps: 48,
            ..Default::default()
        };
        let cap = || black_box([-3.0, 17.0, -55.0], [3.0, 18.0, -8.0]);
        let screen = || black_box([-2.0, 8.0, -4.0], [2.0, 12.0, -3.0]);

        let base = shot(&mut r, SunShafts::default(), vec![cap()])?;
        let off = shot(
            &mut r,
            SunShafts {
                enabled: false,
                ..cfg
            },
            vec![cap()],
        )?;
        assert!(
            base == off,
            "{samples}×: an explicit off setting changed pixels"
        );

        let lit = centre_red(&shot(&mut r, cfg, vec![])?);
        let under_cap = centre_red(&shot(&mut r, cfg, vec![cap()])?);
        let at_screen = centre_red(&shot(&mut r, cfg, vec![screen()])?);
        assert!(
            lit > 20,
            "{samples}×: unoccluded scatter is missing ({lit})"
        );
        assert!(
            i16::from(under_cap) + 12 < i16::from(lit),
            "{samples}×: off-ray caster did not shade the fog ({under_cap} vs {lit})"
        );
        assert!(
            i16::from(at_screen) + 12 < i16::from(lit),
            "{samples}×: march was not clipped at the near face ({at_screen} vs {lit})"
        );
        eprintln!(
            "{samples}× centre red: unoccluded={lit}, under_cap={under_cap}, near_surface={at_screen}"
        );
    }
    Ok(())
}

#[test]
fn bevy_volumetric_fog_canopy_slats_produce_alternating_shafts_volume_bounds_and_debug_views() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let size = [256u32, 160u32];
    // Three overhead canopy slats with two sunlit gaps between them, casting crisp vertical
    // shafts through a world-space FogVolume AABB placed at z in [-26, -18], x in [-12, 4],
    // leaving the far-right region (px=248 -> x in [6.9, 10.0]) completely outside the volume.
    let slats = vec![
        black_box([-10.0, 17.0, -27.0], [-7.0, 18.0, -17.0]),
        black_box([-4.0, 17.0, -27.0], [-1.0, 18.0, -17.0]),
        black_box([2.0, 17.0, -27.0], [5.0, 18.0, -17.0]),
    ];
    let cfg = SunShafts {
        enabled: true,
        absorption: Some(0.15),
        scattering: Some(0.50),
        density_factor: 0.06,
        base_height_m: 0.0,
        scale_height_m: 80.0,
        max_distance_m: 70.0,
        anisotropy: 0.35,
        steps: 64,
        light_intensity: 1.5,
        fog_color: [1.0, 0.96, 0.90],
        light_tint: [1.0, 0.90, 0.72],
        jitter: 0.5,
        near_focus: 0.4,
        volume_bounds: Some([[-12.0, 0.0, -26.0], [4.0, 22.0, -18.0]]),
        ..Default::default()
    };

    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_samples(gpu, size, None, samples)?;
        r.camera = Some(camera_with_size(size, 100.0));
        r.clear_rgba = [0.02, 0.025, 0.035, 1.0];
        r.environment = Some(Environment {
            elevation: -std::f32::consts::FRAC_PI_2,
            illuminance: 48_000.0,
            ambient: 0.0,
            ..Default::default()
        });

        let mut off_atm = Atmosphere::default();
        off_atm.scattering.sun_shafts = SunShafts { enabled: false, ..cfg };
        let off = shot_sized(&mut r, size, off_atm, slats.clone())?;

        let mut on_atm = Atmosphere::default();
        on_atm.scattering.sun_shafts = cfg;
        let on = shot_sized(&mut r, size, on_atm, slats.clone())?;

        // Off-volume right edge (x = size[0] - 8, outside volume_bounds max x = 5.0) must stay untouched.
        let right_off = pixel_rgb(&off, size, size[0] - 8, size[1] / 2);
        let right_on = pixel_rgb(&on, size, size[0] - 8, size[1] / 2);
        assert_eq!(
            right_off, right_on,
            "{samples}×: FogVolume AABB leaked haze outside its bounds ({right_off:?} vs {right_on:?})"
        );

        // Scanline across y = mid: slats cast dark troughs, gaps create bright shafts!
        let mid_y = size[1] / 2;
        let mut row: Vec<u8> = (20..180).map(|x| pixel_rgb(&on, size, x, mid_y)[0]).collect();
        let min_r = *row.iter().min().unwrap();
        let max_r = *row.iter().max().unwrap();
        assert!(
            max_r > min_r.saturating_add(25),
            "{samples}×: expected alternating light/dark shafts across canopy slats, got min={min_r} max={max_r}"
        );
        // Verify at least 2 distinct bright-dark transitions (alternating shafts).
        let mid_thresh = ((u16::from(min_r) + u16::from(max_r)) / 2) as u8;
        let transitions = row.windows(2).filter(|w| (w[0] >= mid_thresh) != (w[1] >= mid_thresh)).count();
        assert!(
            transitions >= 3,
            "{samples}×: expected alternating light/dark bands (>=3 crossings of {mid_thresh}), got {transitions}"
        );

        // Debug view 1: per-step Visibility (gaps bright, shadowed slats dark).
        let mut vis_atm = Atmosphere::default();
        vis_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Visibility,
            ..cfg
        };
        let vis_img = shot_sized(&mut r, size, vis_atm, slats.clone())?;
        row = (20..180).map(|x| pixel_rgb(&vis_img, size, x, mid_y)[0]).collect();
        let vis_min = *row.iter().min().unwrap();
        let vis_max = *row.iter().max().unwrap();
        assert!(
            vis_max > vis_min.saturating_add(50),
            "{samples}×: visibility debug view lacks slat/gap contrast (min={vis_min}, max={vis_max})"
        );

        // Debug view 2: OcclusionMask (shadowed slats red > green, sunlit gaps green > red).
        let mut mask_atm = Atmosphere::default();
        mask_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::OcclusionMask,
            ..cfg
        };
        let mask_img = shot_sized(&mut r, size, mask_atm, slats.clone())?;
        let has_shadowed_red = (20..180).any(|x| {
            let [rr, gg, _] = pixel_rgb(&mask_img, size, x, mid_y);
            rr > gg.saturating_add(30)
        });
        let has_lit_green = (20..180).any(|x| {
            let [rr, gg, _] = pixel_rgb(&mask_img, size, x, mid_y);
            gg > rr.saturating_add(30)
        });
        assert!(
            has_shadowed_red && has_lit_green,
            "{samples}×: occlusion mask missing shadowed-red ({has_shadowed_red}) or lit-green ({has_lit_green})"
        );

        // Debug view 3 & 4: Cascade & Inscatter.
        let mut casc_atm = Atmosphere::default();
        casc_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Cascade,
            ..cfg
        };
        let casc_img = shot_sized(&mut r, size, casc_atm, slats.clone())?;
        assert!(pixel_rgb(&casc_img, size, 100, mid_y) != [0, 0, 0]);

        let mut insc_atm = Atmosphere::default();
        insc_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Inscatter,
            ..cfg
        };
        let insc_img = shot_sized(&mut r, size, insc_atm, slats.clone())?;
        assert_eq!(pixel_rgb(&insc_img, size, size[0] - 8, mid_y), [0, 0, 0]);

        if samples == 4 {
            maybe_save_evidence("canopy_off.png", size, &off)?;
            maybe_save_evidence("canopy_on.png", size, &on)?;
            maybe_save_evidence("canopy_debug_visibility.png", size, &vis_img)?;
            maybe_save_evidence("canopy_debug_occlusion_mask.png", size, &mask_img)?;
            maybe_save_evidence("canopy_debug_cascade.png", size, &casc_img)?;
            maybe_save_evidence("canopy_debug_inscatter.png", size, &insc_img)?;
        }
        eprintln!(
            "{samples}× canopy slats: on_red=[{min_r}..{max_r}] crossings={transitions}, vis=[{vis_min}..{vis_max}]"
        );
    }
    Ok(())
}

/// Count isolated high-frequency speckle pixels (where pixel luminance differs from its
/// 4-neighbor mean by > 8 sRGB units) plus mean 1-px neighbor delta.
fn speckle_count(img: &[u8], size: [u32; 2], x0: u32, x1: u32, y0: u32, y1: u32) -> u32 {
    let luma = |x: u32, y: u32| -> f64 {
        let p = pixel_rgb(img, size, x, y);
        0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])
    };
    let mut count = 0u32;
    for y in (y0 + 1)..(y1 - 1) {
        for x in (x0 + 1)..(x1 - 1) {
            let c = luma(x, y);
            let nb = 0.25 * (luma(x - 1, y) + luma(x + 1, y) + luma(x, y - 1) + luma(x, y + 1));
            if (c - nb).abs() > 8.0 {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn bevy_volumetric_fog_cloud_gaps_project_slanted_shafts_beyond_csm() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let size = [256u32, 160u32];
    // Legacy single-frame low-deck cloud setup that produced visible white grain in cell 8.
    let clouds_before = CloudLayer {
        enabled: true,
        bottom_m: 160.0,
        top_m: 280.0,
        coverage: 0.55,
        coverage_softness: 0.08,
        density: 0.08,
        weather_scale_m: 800.0,
        weather_cells: 6,
        shape_scale_m: 220.0,
        detail_scale_m: 60.0,
        wind_m_s: [0.0, 0.0],
        seed: 7,
        shadows: true,
        shadow_strength: 1.0,
        shadow_extent_m: 2000.0,
        replace_sky_clouds: true,
        ..Default::default()
    };
    // Clean single-frame cumulus cloud deck: default 80 km max_distance_m exceeds the 0 deg
    // horizon shell exit (~66.7 km for 220-360 m deck) so the cloud march is never truncated above
    // the horizon (eliminating the right-side bright horizontal discontinuity), while 256 steps
    // with detail_strength = 0.0 eliminates single-frame grazing-horizon cloud speckle.
    let clouds = CloudLayer {
        enabled: true,
        bottom_m: 220.0,
        top_m: 360.0,
        coverage: 0.55,
        coverage_softness: 0.14,
        density: 0.030,
        weather_scale_m: 1200.0,
        weather_cells: 6,
        shape_scale_m: 420.0,
        detail_scale_m: 90.0,
        detail_strength: 0.0,
        wind_m_s: [0.0, 0.0],
        seed: 7,
        march_steps: 256,
        march_scale: 0.5,
        max_distance_m: 80_000.0,
        temporal_blend: 1.0,
        shadows: true,
        shadow_strength: 1.0,
        shadow_extent_m: 2400.0,
        replace_sky_clouds: true,
        ..Default::default()
    };
    let cfg_before = SunShafts {
        enabled: true,
        half_res: false,
        absorption: Some(0.05),
        scattering: Some(0.35),
        density_factor: 0.008,
        base_height_m: 0.0,
        scale_height_m: 180.0,
        max_distance_m: 1200.0,
        anisotropy: 0.72,
        steps: 64,
        light_intensity: 2.0,
        fog_color: [1.0, 0.96, 0.90],
        light_tint: [1.0, 0.92, 0.78],
        jitter: 0.5,
        near_focus: 0.0,
        volume_bounds: Some([[-450.0, 0.0, -900.0], [60.0, 175.0, -200.0]]),
        ..Default::default()
    };
    let cfg = SunShafts {
        enabled: true,
        half_res: true,
        absorption: Some(0.05),
        scattering: Some(0.35),
        density_factor: 0.008,
        base_height_m: 0.0,
        scale_height_m: 260.0,
        max_distance_m: 1200.0,
        anisotropy: 0.72,
        steps: 32,
        light_intensity: 2.0,
        fog_color: [1.0, 0.96, 0.90],
        light_tint: [1.0, 0.92, 0.78],
        jitter: 1.0,
        near_focus: 0.0,
        // Distant left-valley FogVolume strictly beyond the 150 m CSM far split;
        // right margin (px = 250 -> x >= +78 at z <= -200) stays outside the volume.
        volume_bounds: Some([[-450.0, 0.0, -900.0], [60.0, 320.0, -200.0]]),
        ..Default::default()
    };
    let sun = Environment {
        azimuth: 0.55,
        elevation: -0.58,
        illuminance: 48_000.0,
        ambient: 0.0,
        shadows: true,
    };
    let tv = |pos: [f32; 3]| TerrainVertex {
        pos,
        normal: [0.0, 1.0, 0.0],
        weights: [1.0, 0.0, 0.0, 0.0],
        extra: [10.0, 1.0, 0.0, 0.0],
    };
    let outdoor = Arc::new(OutdoorScene {
        terrain_vertices: vec![
            tv([-600.0, 0.0, 100.0]),
            tv([600.0, 0.0, 100.0]),
            tv([600.0, 0.0, -1000.0]),
            tv([-600.0, 0.0, -1000.0]),
        ],
        terrain_indices: vec![0, 1, 2, 0, 2, 3],
        revision: 1,
        ..Default::default()
    });

    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_samples(gpu, size, None, samples)?;
        r.camera = Some(camera_with_size(size, 2500.0));
        r.clear_rgba = [0.02, 0.03, 0.05, 1.0];
        r.environment = Some(sun);
        r.set_outdoor(Some(outdoor.clone()));

        // Capture BEFORE cell 8 (temporal OFF, single frame, full-res unblurred + low cloud deck).
        r.set_clouds(clouds_before);
        let mut before_atm = Atmosphere::default();
        before_atm.scattering.sun_shafts = cfg_before;
        let before_img = shot_sized(&mut r, size, before_atm, vec![])?;
        let grain_before = grain_metric(&before_img, size, 16, 240, 8, 78);
        let speck_before = speckle_count(&before_img, size, 16, 240, 8, 78);

        // Capture AFTER cell 8 (temporal OFF, single frame, half-res IGN + bilateral + upsample).
        r.set_clouds(clouds);
        let mut on_atm = Atmosphere::default();
        on_atm.scattering.sun_shafts = cfg;
        let on = shot_sized(&mut r, size, on_atm, vec![])?;
        let grain_after = grain_metric(&on, size, 16, 240, 8, 78);
        let speck_after = speckle_count(&on, size, 16, 240, 8, 78);

        // Isolated volfog-only before/after at 16 steps with full IGN jitter (temporal OFF):
        // proves 3x3 bilateral + depth-aware upsample removes volfog march jitter on a single frame.
        let mut raw_atm = Atmosphere::default();
        raw_atm.scattering.sun_shafts = SunShafts {
            half_res: false,
            steps: 16,
            jitter: 1.0,
            debug_view: VolumetricDebugView::Inscatter,
            ..cfg
        };
        let raw_img = shot_sized(&mut r, size, raw_atm, vec![])?;
        let mut filt_atm = Atmosphere::default();
        filt_atm.scattering.sun_shafts = SunShafts {
            half_res: true,
            steps: 16,
            jitter: 1.0,
            debug_view: VolumetricDebugView::Inscatter,
            ..cfg
        };
        let filt_img = shot_sized(&mut r, size, filt_atm, vec![])?;
        let vol_grain_raw = grain_metric(&raw_img, size, 16, 160, 8, 74);
        let vol_grain_filt = grain_metric(&filt_img, size, 16, 160, 8, 74);

        if samples == 4 {
            maybe_save_evidence("cell8_before_fullres.png", size, &before_img)?;
            maybe_save_evidence("cell8_after_halfres_bilateral.png", size, &on)?;
            maybe_save_evidence("volfog_raw_16steps.png", size, &raw_img)?;
            maybe_save_evidence("volfog_bilateral_16steps.png", size, &filt_img)?;
        }
        assert!(
            speck_after < speck_before.max(1) && speck_after <= 12 && grain_after <= grain_before + 0.3,
            "{samples}×: expected grain/speckle reduction in cell 8 (before grain={grain_before:.2}/speck={speck_before}, after grain={grain_after:.2}/speck={speck_after})"
        );
        assert!(
            vol_grain_filt <= vol_grain_raw && vol_grain_filt < 2.0,
            "{samples}×: bilateral volfog grain too high (raw16={vol_grain_raw:.2}, filt16={vol_grain_filt:.2})"
        );
        // Right-side near-horizon cloud continuity check (x=180..250, y=66..78):
        // With truncated max_distance_m=6000, rows y=68..78 dropped into bare blue sky (B-R ~ +19.6);
        // untruncated cloud march keeps the deck continuous down to the horizon (B-R < 5.0).
        let max_right_blue_tint = (66u32..79)
            .map(|y| {
                let sum: f32 = (180u32..250)
                    .map(|x| {
                        let [r, _, b] = pixel_rgb(&on, size, x, y);
                        f32::from(b) - f32::from(r)
                    })
                    .sum();
                sum / 70.0
            })
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_right_blue_tint < 5.0,
            "{samples}×: right-side cloud march truncated above horizon (max B-R={max_right_blue_tint:.2})"
        );

        let mut vis_atm = Atmosphere::default();
        vis_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Visibility,
            ..cfg
        };
        let vis_img = shot_sized(&mut r, size, vis_atm, vec![])?;

        let mut casc_atm = Atmosphere::default();
        casc_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Cascade,
            ..cfg
        };
        let casc_img = shot_sized(&mut r, size, casc_atm, vec![])?;

        let mut insc_atm = Atmosphere::default();
        insc_atm.scattering.sun_shafts = SunShafts {
            debug_view: VolumetricDebugView::Inscatter,
            ..cfg
        };
        let insc_img = shot_sized(&mut r, size, insc_atm, vec![])?;

        let sample_y = 60;
        // Outside FogVolume on the right edge: zero inscatter leak.
        assert_eq!(
            pixel_rgb(&insc_img, size, size[0] - 6, sample_y),
            [0, 0, 0],
            "{samples}×: distant cloud FogVolume leaked inscatter outside its right bound"
        );
        // Inside distant FogVolume: Cascade debug view reports Cyan (index 4 = cloud-only beyond CSM).
        let [cr, cg, cb] = pixel_rgb(&casc_img, size, 64, sample_y);
        assert!(
            cg > cr.saturating_add(40) && cb > cr.saturating_add(40),
            "{samples}×: expected cyan cloud-only cascade indicator beyond CSM, got [{cr}, {cg}, {cb}]"
        );
        // Cloud gaps & cloud lobes must create real spatial visibility variation across the valley.
        let vis_vals: Vec<u8> = (16..160)
            .map(|x| pixel_rgb(&vis_img, size, x, sample_y)[0])
            .collect();
        let vis_min = *vis_vals.iter().min().unwrap();
        let vis_max = *vis_vals.iter().max().unwrap();
        assert!(
            vis_max > vis_min.saturating_add(15),
            "{samples}×: cloud-gap visibility lacks spatial contrast beyond CSM (min={vis_min}, max={vis_max})"
        );
        let insc_max = (16..160)
            .map(|x| pixel_rgb(&insc_img, size, x, sample_y)[0])
            .max()
            .unwrap();
        assert!(
            insc_max > 15,
            "{samples}×: distant cloud-gap inscatter is missing ({insc_max})"
        );

        // Temporal ON zero-ghosting check (1x MSAA, where WGSL TAA runs):
        // Render 2 frames at yaw=PI, then pan camera to yaw=PI+0.25 and verify zero shaft ghosting
        // compared against a fresh cold-start frame at yaw=PI+0.25.
        if samples == 1 {
            r.set_temporal(Temporal {
                enabled: true,
                backend: TemporalBackend::Wgsl,
                render_scale: 1.0,
                ..Default::default()
            });
            r.camera = Some(camera_with_size_yaw(size, 2500.0, std::f32::consts::PI));
            let _ = shot_sized(&mut r, size, on_atm, vec![])?;
            let _ = shot_sized(&mut r, size, on_atm, vec![])?;
            r.camera = Some(camera_with_size_yaw(size, 2500.0, std::f32::consts::PI + 0.25));
            let taa_moved = shot_sized(&mut r, size, on_atm, vec![])?;

            // Cold-start at the panned pose with temporal reset.
            r.set_temporal(Temporal::default());
            r.camera = Some(camera_with_size_yaw(size, 2500.0, std::f32::consts::PI + 0.25));
            let cold_moved = shot_sized(&mut r, size, on_atm, vec![])?;
            let mean_ghost_diff: f64 = taa_moved
                .chunks_exact(4)
                .zip(cold_moved.chunks_exact(4))
                .map(|(a, b)| {
                    (f64::from(a[0]) - f64::from(b[0])).abs()
                        + (f64::from(a[1]) - f64::from(b[1])).abs()
                        + (f64::from(a[2]) - f64::from(b[2])).abs()
                })
                .sum::<f64>()
                / (f64::from(size[0] * size[1]) * 3.0);
            assert!(
                mean_ghost_diff < 3.0,
                "temporal ON panned frame diverged from cold pose (ghosting? mean_abs={mean_ghost_diff:.2})"
            );
            maybe_save_evidence("cell8_temporal_on_moved.png", size, &taa_moved)?;
            maybe_save_evidence("cell8_cold_moved.png", size, &cold_moved)?;
            eprintln!("1× temporal ON camera pan mean_abs vs cold={mean_ghost_diff:.3}");
        }

        if samples == 4 {
            maybe_save_evidence("cloud_shafts_on.png", size, &on)?;
            maybe_save_evidence("cloud_debug_visibility.png", size, &vis_img)?;
            maybe_save_evidence("cloud_debug_cascade.png", size, &casc_img)?;
            maybe_save_evidence("cloud_debug_inscatter.png", size, &insc_img)?;
        }
        eprintln!(
            "{samples}× cloud shafts beyond CSM: vis=[{vis_min}..{vis_max}], insc_max={insc_max}, cascade=[{cr},{cg},{cb}], grain before={grain_before:.2}/speck={speck_before} after={grain_after:.2}/speck={speck_after}, right_horizon_max_b_r={max_right_blue_tint:.2}, vol16 raw={vol_grain_raw:.2} filt={vol_grain_filt:.2}"
        );
    }
    Ok(())
}

#[test]
fn volfog_gpu_perf_1080p_and_4k() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let clouds = CloudLayer {
        enabled: true,
        bottom_m: 550.0,
        top_m: 950.0,
        coverage: 0.55,
        coverage_softness: 0.08,
        density: 0.035,
        weather_scale_m: 1200.0,
        weather_cells: 6,
        shape_scale_m: 320.0,
        detail_scale_m: 90.0,
        wind_m_s: [0.0, 0.0],
        seed: 7,
        march_steps: 64,
        march_scale: 0.5,
        temporal_blend: 1.0,
        shadows: true,
        shadow_strength: 1.0,
        shadow_extent_m: 3000.0,
        replace_sky_clouds: true,
        ..Default::default()
    };
    let sun = Environment {
        azimuth: 0.55,
        elevation: -0.58,
        illuminance: 48_000.0,
        ambient: 0.0,
        shadows: true,
    };
    let tv = |pos: [f32; 3]| TerrainVertex {
        pos,
        normal: [0.0, 1.0, 0.0],
        weights: [1.0, 0.0, 0.0, 0.0],
        extra: [10.0, 1.0, 0.0, 0.0],
    };
    let outdoor = Arc::new(OutdoorScene {
        terrain_vertices: vec![
            tv([-600.0, 0.0, 100.0]),
            tv([600.0, 0.0, 100.0]),
            tv([600.0, 0.0, -1000.0]),
            tv([-600.0, 0.0, -1000.0]),
        ],
        terrain_indices: vec![0, 1, 2, 0, 2, 3],
        revision: 1,
        ..Default::default()
    });
    let scene = Scene {
        bounds: [-30.0, -100.0, 30.0, 10.0],
        visibility: None,
        shapes: vec![
            black_box([-10.0, 17.0, -27.0], [-7.0, 18.0, -17.0]),
            black_box([-4.0, 17.0, -27.0], [-1.0, 18.0, -17.0]),
        ]
        .into(),
    };

    let median = |mut v: Vec<f64>| -> f64 {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };

    let mut perf_lines = Vec::new();
    for (res_label, size) in [("1080p", [1920u32, 1080u32]), ("4K", [3840u32, 2160u32])] {
        let gpu = Graphics::connect_for_timing(&instance, None)?;
        let mut r = Renderer::with_samples(gpu, size, None, 1)?;
        assert!(
            r.enable_pass_profiler(),
            "GPU TIMESTAMP_QUERY profiler unavailable on this adapter"
        );
        r.camera = Some(camera_with_size(size, 2500.0));
        r.environment = Some(sun);
        r.set_outdoor(Some(outdoor.clone()));
        r.set_clouds(clouds);

        let mut half48_ms = 0.0;
        let mut full64_ms = 0.0;
        for (mode_label, half_res, steps) in [
            ("half_bilateral", true, 32u32),
            ("half_bilateral", true, 48u32),
            ("half_bilateral", true, 64u32),
            ("full_direct", false, 64u32),
        ] {
            let mut atm = Atmosphere::default();
            atm.scattering.sun_shafts = SunShafts {
                enabled: true,
                half_res,
                absorption: Some(0.05),
                scattering: Some(0.35),
                density_factor: 0.008,
                base_height_m: 0.0,
                scale_height_m: 260.0,
                max_distance_m: 1200.0,
                anisotropy: 0.72,
                steps,
                light_intensity: 2.0,
                jitter: 1.0,
                near_focus: 0.25,
                // Full-viewport volume so every pixel pays real march work (worst-case upper bound).
                volume_bounds: None,
                ..Default::default()
            };
            r.set_lighting_ext(SceneLightingExt {
                atmosphere: atm,
                lights: Vec::new(),
            });

            // 2 warmup + 5 measured frames.
            let mut march_ms = Vec::new();
            let mut bilat_ms = Vec::new();
            let mut up_ms = Vec::new();
            let mut total_ms = Vec::new();
            let mut frame_ms = Vec::new();
            for frame in 0..7 {
                r.draw(&scene, Mode::Diorama, [0, 0, size[0], size[1]], true, None, None)?;
                let prof = r.take_pass_profile()?;
                if frame < 2 {
                    continue;
                }
                let find = |name: &str| {
                    prof.iter()
                        .filter(|(k, _)| k == name)
                        .map(|(_, ms)| *ms)
                        .sum::<f64>()
                };
                if half_res {
                    let m = find("volfog march");
                    let b = find("volfog bilateral");
                    let u = find("volfog upsample");
                    march_ms.push(m);
                    bilat_ms.push(b);
                    up_ms.push(u);
                    total_ms.push(m + b + u);
                } else {
                    let s = find("sun shafts");
                    march_ms.push(s);
                    bilat_ms.push(0.0);
                    up_ms.push(0.0);
                    total_ms.push(s);
                }
                frame_ms.push(find("frame_span"));
            }
            let m_med = median(march_ms);
            let b_med = median(bilat_ms);
            let u_med = median(up_ms);
            let t_med = median(total_ms);
            let f_med = median(frame_ms);
            if half_res && steps == 48 {
                half48_ms = t_med;
            }
            if !half_res && steps == 64 {
                full64_ms = t_med;
            }
            let line = format!(
                "PERF {res_label} ({}x{}) mode={mode_label} steps={steps}: march={m_med:.3}ms bilateral={b_med:.3}ms upsample={u_med:.3}ms volfog_total={t_med:.3}ms frame_span={f_med:.3}ms",
                size[0], size[1]
            );
            eprintln!("{line}");
            perf_lines.push(line);
        }
        assert!(
            half48_ms > 0.0 && full64_ms > 0.0,
            "{res_label}: expected nonzero GPU timestamps (half48={half48_ms:.3}ms, full64={full64_ms:.3}ms)"
        );
        assert!(
            half48_ms < full64_ms,
            "{res_label}: expected half-res bilateral (48 steps, {half48_ms:.3}ms) to beat full-res direct (64 steps, {full64_ms:.3}ms)"
        );
    }
    if let Ok(dir) = std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR") {
        let base = std::path::PathBuf::from(&dir);
        let dir_path = if base.is_absolute() {
            base
        } else {
            agf_assets::tools_root().join(base)
        };
        std::fs::create_dir_all(&dir_path)?;
        std::fs::write(dir_path.join("volfog_perf.txt"), perf_lines.join("\n") + "\n")?;
    }
    Ok(())
}

#[test]
fn sun_shafts_screen_space_masks_silhouettes_and_offscreen_sun() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let cfg = SunShafts {
        enabled: true,
        screen_space: true,
        extinction_per_m: 0.004,
        scale_height_m: 100.0,
        max_distance_m: 60.0,
        anisotropy: 0.0,
        albedo: 1.0,
        ..Default::default()
    };
    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
        r.camera = Some(camera());
        r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        let sun = |azimuth, elevation| Environment {
            azimuth,
            elevation,
            illuminance: 48_000.0,
            ambient: 0.0,
            ..Default::default()
        };
        r.environment = Some(sun(0.0, -0.20));
        // At 10 m, the centre ray is at y=10; this only blocks taps toward the sun.
        let silhouette = black_box([-2.0, 10.3, -11.0], [2.0, 11.9, -10.0]);
        let near_face = black_box([-2.0, 8.0, -4.0], [2.0, 12.0, -3.0]);
        let lit = centre_red(&shot(&mut r, cfg, vec![])?);
        let masked = centre_red(&shot(&mut r, cfg, vec![silhouette.clone()])?);
        let near = centre_red(&shot(&mut r, cfg, vec![near_face])?);
        assert!(
            lit > 20 && i16::from(masked) + 8 < i16::from(lit),
            "{samples}× lit={lit}, masked={masked}"
        );
        assert!(
            i16::from(near) + 8 < i16::from(lit),
            "{samples}× lit={lit}, near={near}"
        );
        // Debug OcclusionMask on screen-space must mask the silhouette to 0 while leaving sun sky bright.
        let mask_cfg = SunShafts {
            debug_view: VolumetricDebugView::OcclusionMask,
            ..cfg
        };
        let mask_img = shot(&mut r, mask_cfg, vec![silhouette])?;
        if samples == 4 {
            maybe_save_evidence("screen_space_debug_mask.png", SIZE, &mask_img)?;
        }
        // Silhouette blocks upper-centre sky; bottom-centre open sky away from sun stays dim due to sun cone.
        let blocked_px = pixel_rgb(&mask_img, SIZE, SIZE[0] / 2, SIZE[1] / 2 - 12)[0];
        let far_sky_px = pixel_rgb(&mask_img, SIZE, 4, SIZE[1] - 4)[0];
        assert!(blocked_px == 0, "{samples}×: silhouette pixel not masked ({blocked_px})");
        assert!(far_sky_px < 40, "{samples}×: sky far from sun was not attenuated by sun cone ({far_sky_px})");

        r.environment = Some(sun(0.0, -0.55)); // Above the viewport, in front of the eye.
        let outside = centre_red(&shot(&mut r, cfg, vec![])?);
        assert!(
            outside > 0 && outside < lit,
            "{samples}× lit={lit}, outside={outside}"
        );
        r.environment = Some(sun(std::f32::consts::PI, -0.20));
        let behind = shot(&mut r, cfg, vec![])?;
        let disabled = shot(
            &mut r,
            SunShafts {
                enabled: false,
                ..cfg
            },
            vec![],
        )?;
        assert!(
            behind == disabled,
            "{samples}× behind-camera sun changed pixels"
        );
        eprintln!(
            "{samples}× screen-space centre red: lit={lit}, masked={masked}, near={near}, offscreen={outside}"
        );
    }
    Ok(())
}

#[test]
fn valley_fog_respects_the_start_and_reaches_distant_geometry_with_scattering() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    for samples in [1, 4] {
        let gpu = Graphics::connect(&instance, None)?;
        let mut renderer = Renderer::with_samples(gpu, SIZE, None, samples)?;
        renderer.camera = Some(camera_with_far(2_000.0));
        renderer.clear_rgba = [0.0, 0.0, 0.0, 1.0];
        renderer.environment = Some(Environment {
            elevation: -0.6,
            illuminance: 20_000.0,
            shadows: false,
            ambient: 0.0,
            ..Default::default()
        });
        let near = || vec![black_box([-40.0, -30.0, -11.0], [40.0, 40.0, -10.0])];
        let far = || vec![black_box([-200.0, -120.0, -401.0], [200.0, 120.0, -400.0])];
        let fog = ValleyFog {
            enabled: true,
            base_height_m: 20.0,
            scale_height_m: 24.0,
            extinction_per_m: 0.002,
            start_m: 180.0,
            anisotropy: 0.0,
        };
        for scattering in [false, true] {
            let mut atm = Atmosphere::default();
            atm.scattering.enabled = scattering;
            let baseline = shot_with_atmosphere(&mut renderer, atm, far())?;
            atm.valley_fog = ValleyFog { enabled: false, ..fog };
            assert!(baseline == shot_with_atmosphere(&mut renderer, atm, far())?);
            atm.valley_fog = ValleyFog { extinction_per_m: 0.0, ..fog };
            assert!(baseline == shot_with_atmosphere(&mut renderer, atm, far())?);
            let near_baseline = shot_with_atmosphere(&mut renderer, atm, near())?;
            atm.valley_fog = fog;
            let near_fog = shot_with_atmosphere(&mut renderer, atm, near())?;
            assert!(near_baseline == near_fog, "{samples}× scattering={scattering}: fog inside start");
            let low = centre_red(&shot_with_atmosphere(&mut renderer, atm, far())?);
            atm.valley_fog.base_height_m = -500.0;
            let high = centre_red(&shot_with_atmosphere(&mut renderer, atm, far())?);
            assert!(
                low > high.saturating_add(6) && low > centre_red(&baseline).saturating_add(6),
                "{samples}× scattering={scattering}: low={low} high={high} baseline={}",
                centre_red(&baseline)
            );
        }
    }
    Ok(())
}

#[cfg(feature = "shader-hot")]
#[test]
fn sun_shafts_hot_edit_matches_a_cold_start() -> Result<()> {
    use agf_render::shader_hot::{ShaderUnit, embedded_source};
    use std::{fs, path::PathBuf, time::SystemTime};

    struct ShaderOverlay(PathBuf);
    impl Drop for ShaderOverlay {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("sun_shafts.wgsl"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let original = embedded_source("sun_shafts.wgsl").expect("registered shader");
    let edited = original
        .replace(
            "let radiance = inscatter *",
            "let radiance = 0.1 * inscatter *",
        )
        .replace(
            "let radiance = scatter * frame.angular_weight",
            "let radiance = 0.1 * scatter * frame.angular_weight",
        )
        .replace(
            "vec4f(fog_light * (1.0 - t), t)",
            "vec4f(0.1 * fog_light * (1.0 - t), t)",
        );
    assert_ne!(original, edited);
    let cfg = SunShafts {
        enabled: true,
        extinction_per_m: 0.004,
        anisotropy: 0.0,
        ..Default::default()
    };
    for samples in [1, 4] {
        let path = std::env::temp_dir().join(format!(
            "agf-sun-shafts-{}-{samples}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&path)?;
        let overlay = ShaderOverlay(path);
        let make_renderer = || -> Result<Renderer> {
            let gpu = Graphics::connect(&instance, None)?;
            let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
            r.camera = Some(camera());
            r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
            r.environment = Some(Environment {
                elevation: -std::f32::consts::FRAC_PI_2,
                illuminance: 48_000.0,
                ambient: 0.0,
                ..Default::default()
            });
            Ok(r)
        };
        let mut hot = make_renderer()?;
        hot.set_shader_dir(&overlay.0);
        let screen_cfg = SunShafts {
            screen_space: true,
            ..cfg
        };
        let screen_sun = Environment {
            azimuth: 0.0,
            elevation: -0.20,
            ..hot.environment.unwrap()
        };
        let before = shot(&mut hot, cfg, Vec::new())?;
        let valley_atm = Atmosphere {
            valley_fog: ValleyFog { enabled: true, extinction_per_m: 0.004, ..Default::default() },
            ..Default::default()
        };
        let valley_before = shot_with_atmosphere(&mut hot, valley_atm, Vec::new())?;
        let world_sun = hot.environment;
        hot.environment = Some(screen_sun);
        let screen_before = shot(&mut hot, screen_cfg, Vec::new())?;
        fs::write(overlay.0.join("sun_shafts.wgsl"), &edited)?;
        let reload = hot.poll_shader_hot_reload();
        assert!(reload.failed_units.is_empty(), "{:?}", reload.failed_units);
        assert_eq!(reload.rebuilt_units, vec![ShaderUnit::SunShafts]);
        let screen_after = shot(&mut hot, screen_cfg, Vec::new())?;
        assert!(
            screen_before != screen_after,
            "{samples}×: edit did not affect screen-space pixels"
        );
        hot.environment = world_sun;
        let after = shot(&mut hot, cfg, Vec::new())?;
        assert!(before != after, "{samples}×: edit did not affect pixels");
        let valley_after = shot_with_atmosphere(&mut hot, valley_atm, Vec::new())?;
        assert!(valley_before != valley_after, "{samples}×: edit did not affect valley pixels");
        drop(hot);

        let mut cold = make_renderer()?;
        cold.set_shader_dir(&overlay.0);
        let cold_pixels = shot(&mut cold, cfg, Vec::new())?;
        assert!(
            after == cold_pixels,
            "{samples}×: hot and cold pixels differ"
        );
        let valley_cold = shot_with_atmosphere(&mut cold, valley_atm, Vec::new())?;
        assert!(valley_after == valley_cold, "{samples}×: valley hot and cold pixels differ");
        cold.environment = Some(screen_sun);
        let screen_cold = shot(&mut cold, screen_cfg, Vec::new())?;
        assert!(
            screen_after == screen_cold,
            "{samples}×: screen-space hot and cold pixels differ"
        );
    }
    Ok(())
}
