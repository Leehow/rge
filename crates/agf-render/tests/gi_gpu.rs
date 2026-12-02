#![cfg(feature = "gpu-tests")]
//! Irradiance probe cascades (ADR-021) oracles: a red wall bleeds red onto the white floor next to
//! it only with GI on; a thin wall between a sunlit and a closed room does not leak light into
//! the closed one; the bake is deterministic; GI off (or turned off again) is bit-for-bit the
//! old shading.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, Environment, GiCascade, GiSettings, Graphics, OutdoorScene, Realism, Renderer,
    SceneLightingExt,
};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

fn camera(focus: [f32; 3], distance: f32, yaw: f32, pitch: f32) -> Camera {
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
        fov_y_rad: 0.9,
        near: 0.05,
        far: 100.0,
        controls: Controls {
            min_distance: 0.1,
            max_distance: 100.0,
            min_ortho_height: 1.0,
            max_ortho_height: 100.0,
            min_pitch_rad: -1.5,
            max_pitch_rad: 1.5,
        },
    }
    .camera(Mode::Diorama, SIZE)
}

fn boxed(min: [f32; 3], max: [f32; 3], color: [f32; 3]) -> Shape {
    Shape {
        placement: Default::default(),
        min,
        max,
        color: [color[0], color[1], color[2], 1.0],
        object: None,
        cell: None,
    }
}

fn renderer() -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            hemi_enabled: true,
            sky_color: [0.16, 0.2, 0.28],
            ground_color: [0.05, 0.05, 0.05],
            ..Default::default()
        },
    });
    Ok(r)
}

/// Two camera-centred cascades: 0.5 m (16 m wide) and 2 m.
fn gi() -> GiSettings {
    GiSettings {
        enabled: true,
        cascades: vec![
            GiCascade {
                spacing_m: 0.5,
                dims: [32, 32, 32],
            },
            GiCascade {
                spacing_m: 2.0,
                dims: [16, 16, 16],
            },
        ],
        voxels_per_probe: 4,
        ..Default::default()
    }
}

fn render(r: &mut Renderer, scene: &Scene, cam: Camera, settings: GiSettings) -> Result<Vec<u8>> {
    r.set_gi(settings);
    r.camera = Some(cam);
    let vp = [0, 0, SIZE[0], SIZE[1]];
    if let Some(b) = r.gi_converge(scene, Mode::Diorama, vp, 64)? {
        assert!(b.converged, "bake did not converge in {} frames", b.frames);
    }
    r.draw(scene, Mode::Diorama, vp, false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

/// Mean 8-bit colour of a 5x5 block around the projection of `world`.
fn sample(px: &[u8], cam: &Camera, world: [f32; 3]) -> [f32; 3] {
    let [x, y] = cam.project(world);
    let mut acc = [0.0f32; 3];
    for dy in -2..=2 {
        for dx in -2..=2 {
            let (sx, sy) = ((x as i32 + dx) as usize, (y as i32 + dy) as usize);
            let i = (sy * SIZE[0] as usize + sx) * 4;
            for c in 0..3 {
                acc[c] += px[i + c] as f32 / 25.0;
            }
        }
    }
    acc
}

/// Linear luminance of an sRGB-encoded 8-bit colour.
fn lin(c: [f32; 3]) -> f32 {
    let l = |v: f32| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
}

/// White floor, red wall standing on it facing +x, sun from +x.
fn cornell() -> Scene {
    Scene {
        bounds: [-4.0, -4.0, 4.0, 4.0],
        visibility: None,
        shapes: vec![
            boxed([-4.0, -0.2, -4.0], [4.0, 0.0, 4.0], [0.8, 0.8, 0.8]),
            boxed([-0.2, 0.0, -2.0], [0.0, 2.5, 2.0], [0.85, 0.06, 0.05]),
        ]
        .into(),
    }
}

#[test]
fn red_wall_bleeds_onto_the_white_floor_only_with_gi() -> Result<()> {
    let mut r = renderer()?;
    r.environment = Some(Environment {
        azimuth: -std::f32::consts::FRAC_PI_2,
        elevation: -0.7,
        illuminance: 20000.0,
        ambient: 0.0,
        shadows: true,
    });
    let scene = cornell();
    let cam = camera([1.2, 0.0, 0.0], 4.5, -std::f32::consts::FRAC_PI_2, -0.5);
    let off = render(&mut r, &scene, cam, GiSettings::default())?;
    let on = render(&mut r, &scene, cam, gi())?;
    let stats = r.gi_stats().expect("GI active").clone();
    let near = [0.35, 0.0, 0.0];
    let far = [2.6, 0.0, 1.6];
    let ratio = |c: [f32; 3]| c[0] / c[1].max(1.0);
    let (n0, n1) = (sample(&off, &cam, near), sample(&on, &cam, near));
    let (f0, f1) = (sample(&off, &cam, far), sample(&on, &cam, far));
    eprintln!(
        "probes {} voxels {:?} | near off {n0:?} on {n1:?} | far off {f0:?} on {f1:?}",
        stats.probes,
        stats.voxel_boxes.iter().map(|b| b.dims).collect::<Vec<_>>()
    );
    let near_gain = ratio(n1) - ratio(n0);
    let far_gain = ratio(f1) - ratio(f0);
    assert!(
        near_gain > 0.06,
        "floor next to the red wall must turn red: R/G gain {near_gain:.3}"
    );
    assert!(
        near_gain > 2.0 * far_gain.max(0.0),
        "bleed must fall off with distance: near {near_gain:.3} far {far_gain:.3}"
    );
    Ok(())
}

/// Sunlit open room (x > 0) and a closed room (x < 0) sharing a 0.1 m wall centred on x = 0,
/// i.e. on a probe plane of every cascade (the worst case for a trilinear lookup: the probes in
/// the wall see both rooms).
fn two_rooms() -> Scene {
    let wall = [0.75, 0.75, 0.75];
    Scene {
        bounds: [-5.0, -3.0, 5.0, 3.0],
        visibility: None,
        shapes: vec![
            boxed([-4.5, -0.2, -2.5], [4.5, 0.0, 2.5], [0.8, 0.8, 0.8]),
            boxed([-0.05, 0.0, -2.2], [0.05, 2.6, 2.2], wall),
            boxed([-4.2, 2.5, -2.2], [0.05, 2.7, 2.2], wall),
            boxed([-4.4, 0.0, -2.2], [-4.2, 2.7, 2.2], wall),
            boxed([-4.4, 0.0, -2.4], [0.05, 2.7, -2.2], wall),
            boxed([-4.4, 0.0, 2.2], [0.05, 2.7, 2.4], wall),
        ]
        .into(),
    }
}

#[test]
fn thin_wall_does_not_leak_light_into_the_closed_room() -> Result<()> {
    let mut r = renderer()?;
    r.environment = Some(Environment {
        azimuth: -std::f32::consts::FRAC_PI_2,
        elevation: -1.25,
        illuminance: 30000.0,
        ambient: 0.0,
        shadows: true,
    });
    let scene = two_rooms();
    let settings = gi();
    // Inside the closed room, looking at the floor along the shared wall.
    let inside = camera([-1.0, 0.0, 0.0], 2.2, std::f32::consts::FRAC_PI_2, -0.75);
    let off = render(&mut r, &scene, inside, GiSettings::default())?;
    let on = render(&mut r, &scene, inside, settings.clone())?;
    let near = [-0.3, 0.0, 0.0];
    let far = [-1.8, 0.0, 0.0];
    let (n0, n1) = (sample(&off, &inside, near), sample(&on, &inside, near));
    let (f0, f1) = (sample(&off, &inside, far), sample(&on, &inside, far));
    // The open room for scale.
    let outside = camera([2.2, 0.0, 0.0], 3.0, -std::f32::consts::FRAC_PI_2, -0.7);
    let lit = render(&mut r, &scene, outside, settings)?;
    let a = sample(&lit, &outside, [1.2, 0.0, 0.0]);
    eprintln!("closed room near off {n0:?} on {n1:?} | far off {f0:?} on {f1:?} | open room {a:?}");
    let (near, far, open) = (lin(n1), lin(f1), lin(a));
    eprintln!(
        "linear: closed near {near:.4} far {far:.4} open {open:.4} (off {:.4})",
        lin(n0)
    );
    assert!(
        near < 0.5 * lin(n0),
        "GI must darken the closed room (no sky inside)"
    );
    // Leak tolerance: what the wall lets through stays below 2 % of the lit room.
    assert!(
        near - far <= 0.02 * open,
        "light leaks through the wall: near {near} far {far} open {open}"
    );
    assert!(open > 10.0 * near, "open room must stay much brighter");
    Ok(())
}

#[test]
fn gi_bake_is_deterministic_and_off_is_bit_identical() -> Result<()> {
    let scene = cornell();
    let cam = camera([1.2, 0.0, 0.0], 4.5, -std::f32::consts::FRAC_PI_2, -0.5);
    let env = Environment {
        azimuth: -std::f32::consts::FRAC_PI_2,
        elevation: -0.7,
        illuminance: 20000.0,
        ambient: 300.0,
        shadows: true,
    };
    let mut a = renderer()?;
    a.environment = Some(env);
    let base = render(&mut a, &scene, cam, GiSettings::default())?;
    // Default settings with non-default parameters but disabled: unchanged.
    let disabled = GiSettings {
        enabled: false,
        intensity: 3.0,
        ..gi()
    };
    assert!(
        render(&mut a, &scene, cam, disabled)? == base,
        "disabled GI changed pixels"
    );
    let on_a = render(&mut a, &scene, cam, gi())?;
    assert!(on_a != base, "GI on must change the image");
    // Turned off again: placeholders restored, bit-identical.
    assert!(
        render(&mut a, &scene, cam, GiSettings::default())? == base,
        "GI off after on differs"
    );
    // A fresh renderer bakes the same volume.
    let mut b = renderer()?;
    b.environment = Some(env);
    let on_b = render(&mut b, &scene, cam, gi())?;
    assert!(on_a == on_b, "bake is not deterministic");
    // The ablation bit falls back to the sky term exactly.
    b.profile_skip = 256;
    b.draw(
        &scene,
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        false,
        None,
        None,
    )?;
    assert!(
        b.capture()?.pixels == base,
        "ablation bit 256 must give the no-GI image"
    );
    Ok(())
}

#[test]
fn open_ground_under_the_sky_matches_the_sky_irradiance() -> Result<()> {
    // Sky IBL only (no sun, no constant ambient): a probe volume over open, unoccluded ground
    // must reproduce the sky SH9 lighting it replaces (energy check of the trace + L1 path).
    let mut r = renderer()?;
    r.environment = Some(Environment {
        azimuth: 0.7,
        elevation: -0.8,
        illuminance: 0.0,
        ambient: 0.0,
        shadows: false,
    });
    r.set_outdoor(Some(Arc::new(OutdoorScene::default())));
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere: Atmosphere {
            ground_color: [0.2, 0.2, 0.2],
            realism: Realism {
                sky_ibl: true,
                ..Realism::default()
            },
            ..Default::default()
        },
    });
    let scene = Scene {
        bounds: [-30.0, -30.0, 30.0, 30.0],
        visibility: None,
        shapes: vec![boxed(
            [-30.0, -4.0, -30.0], // solid ground: a floating plate would leave sky below it
            [30.0, 0.0, 30.0],
            [0.5, 0.5, 0.5],
        )]
        .into(),
    };
    let cam = camera([0.0, 0.0, 0.0], 5.0, 0.4, -0.8);
    let off = render(&mut r, &scene, cam, GiSettings::default())?;
    let on = render(&mut r, &scene, cam, gi())?;
    let (a, b) = (
        lin(sample(&off, &cam, [0.0; 3])),
        lin(sample(&on, &cam, [0.0; 3])),
    );
    eprintln!("open ground: sky SH9 {a:.4}, probes {b:.4}");
    // The ground the probes see below the horizon and the floor's own bounce add a little.
    assert!(
        b > 0.85 * a && b < 1.3 * a,
        "probe irradiance {b} vs sky {a}"
    );
    Ok(())
}
