#![cfg(feature = "gpu-tests")]
//! Water screen-space reflection and refraction oracles (docs/08 §8.3b item 5): a red box behind
//! a flat water plane shows up in the water below it only with SSR; a red bed is visible through
//! shallow water and fades with depth only with refraction; with both off the frame is unchanged.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    visibility::VisibilityGrid,
};
use agf_render::{Environment, Graphics, OutdoorScene, OutdoorWater, Renderer, WaterVertex};
use anyhow::Result;
use std::sync::Arc;

const SIZE: [u32; 2] = [320, 240];

fn camera(focus: [f32; 3], distance: f32, pitch: f32) -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus[0],
            v: focus[2],
            h: focus[1],
        },
        distance,
        yaw_rad: 0.0,
        pitch_rad: pitch,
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

/// Flat 40 m water quad at y = 0 (calm: no waves, so the oracle does not depend on time).
fn water_scene(water: OutdoorWater) -> Arc<OutdoorScene> {
    let v = |x: f32, z: f32| WaterVertex {
        pos: [x, 0.0, z],
        depth: 2.0,
        shore_dist: 10.0,
        flow: [0.0, 0.0],
        lily_mask: 0.0,
    };
    Arc::new(OutdoorScene {
        water: OutdoorWater {
            wave_strength: 0.0,
            ..water
        },
        water_vertices: vec![v(-20.0, -20.0), v(20.0, -20.0), v(20.0, 20.0), v(-20.0, 20.0)],
        water_indices: vec![0, 1, 2, 0, 2, 3],
        ..OutdoorScene::default()
    })
}

fn renderer(illuminance: f32, samples: u32) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, samples)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.6,
        elevation: -0.9,
        illuminance,
        ambient: 600.0,
        shadows: false,
    });
    Ok(r)
}

fn render(r: &mut Renderer, scene: &Scene, water: OutdoorWater, cam: Camera) -> Result<Vec<u8>> {
    r.set_outdoor(Some(water_scene(water)));
    r.camera = Some(cam);
    r.draw(
        scene,
        Mode::Diorama,
        [0, 0, SIZE[0], SIZE[1]],
        false,
        None,
        None,
    )?;
    r.gpu.check()?;
    let capture = r.capture()?;
    if let Ok(dir) = std::env::var("AGF_WATER_DUMP") {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        capture.save(&std::path::Path::new(&dir).join(format!(
            "water_{n}_ssr{}_refr{}.png",
            u8::from(water.ssr),
            u8::from(water.refraction)
        )))?;
    }
    Ok(capture.pixels)
}

/// Mean RGB of the 5x5 pixels around the projection of `world`.
fn patch(px: &[u8], cam: &Camera, world: [f32; 3]) -> [f32; 3] {
    let [x, y] = cam.project(world);
    let (x, y) = (x as i32, y as i32);
    assert!(
        x >= 2 && y >= 2 && x < SIZE[0] as i32 - 2 && y < SIZE[1] as i32 - 2,
        "{world:?} projects off screen"
    );
    let mut acc = [0.0f32; 3];
    for dy in -2..=2 {
        for dx in -2..=2 {
            let i = (((y + dy) as usize) * SIZE[0] as usize + (x + dx) as usize) * 4;
            for c in 0..3 {
                acc[c] += px[i + c] as f32 / 25.0;
            }
        }
    }
    acc
}

#[test]
fn ssr_reflects_box_into_water_below_it() -> Result<()> {
    ssr_oracle(4)
}

/// Single-sample targets take the copy path (no MSAA resolve into the scene copy).
#[test]
fn ssr_reflects_box_without_msaa() -> Result<()> {
    ssr_oracle(1)
}

fn ssr_oracle(samples: u32) -> Result<()> {
    let mut r = renderer(30000.0, samples)?;
    // A red box standing in the water 4..5 m in front of a low camera on the -Z side.
    let scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![boxed([-1.5, -0.5, 4.0], [1.5, 2.5, 5.0], [0.9, 0.05, 0.05, 1.0])].into(),
    };
    let cam = camera([0.0, 0.3, 1.0], 7.0, -0.25);
    // Mirror image of the box's middle in the water plane: the water pixel seeing its reflection.
    let mirror = [0.0, -1.0, 4.0];
    let base = OutdoorWater {
        reflection_strength: 1.0,
        ..OutdoorWater::default()
    };

    let off = render(&mut r, &scene, base, cam)?;
    let on = render(
        &mut r,
        &scene,
        OutdoorWater {
            ssr: true,
            ..base
        },
        cam,
    )?;
    let (p0, p1) = (patch(&off, &cam, mirror), patch(&on, &cam, mirror));
    let box_px = patch(&on, &cam, [0.0, 1.0, 4.0]);
    assert!(box_px[0] > box_px[1] + 40.0, "the box itself is red: {box_px:?}");
    let redness = |c: [f32; 3]| c[0] - 0.5 * (c[1] + c[2]);
    assert!(
        redness(p1) > redness(p0) + 12.0,
        "SSR must reflect the red box into the water below it: on {p1:?} off {p0:?}"
    );
    // Water to the side of the box reflects only sky either way.
    let side = [3.0, 0.0, 2.0];
    let (s0, s1) = (patch(&off, &cam, side), patch(&on, &cam, side));
    assert!(
        (redness(s1) - redness(s0)).abs() < 6.0,
        "SSR must not add red where the reflection ray misses the box: on {s1:?} off {s0:?}"
    );

    // Turning it off again restores the default frame bit for bit (the split world pass and the
    // scene copy are only used while a water screen effect is on).
    let again = render(&mut r, &scene, base, cam)?;
    assert_eq!(again, off, "disabling water SSR must restore the default render");
    Ok(())
}

#[test]
fn refraction_shows_bed_through_shallow_water_and_absorbs_with_depth() -> Result<()> {
    // A dimmer sun keeps the lit bed out of tone-mapping saturation (so redness is measurable).
    let mut r = renderer(6000.0, 4)?;
    // A red bed (the procedural water colour is never red): 0.15 m below the surface for x < 0,
    // 3 m below for x > 0.
    let red = [0.85, 0.08, 0.06, 1.0];
    let scene = Scene {
        bounds: [-10.0, -10.0, 10.0, 10.0],
        visibility: None,
        shapes: vec![
            boxed([-12.0, -1.0, -12.0], [0.0, -0.15, 12.0], red),
            boxed([0.0, -4.0, -12.0], [12.0, -3.0, 12.0], red),
        ]
        .into(),
    };
    let cam = camera([0.0, 0.0, 0.0], 9.0, -1.0);
    let water = OutdoorWater {
        reflection_strength: 0.3,
        absorption: [0.35, 0.35, 0.35],
        scatter_color: [0.01, 0.03, 0.05],
        ..OutdoorWater::default()
    };
    let shallow = [-2.5, 0.0, 0.0];
    let deep = [2.5, 0.0, 0.0];

    let off = render(&mut r, &scene, water, cam)?;
    let on = render(
        &mut r,
        &scene,
        OutdoorWater {
            refraction: true,
            ..water
        },
        cam,
    )?;
    let (sh0, sh1) = (patch(&off, &cam, shallow), patch(&on, &cam, shallow));
    let (dp1,) = (patch(&on, &cam, deep),);
    let redness = |c: [f32; 3]| c[0] - 0.5 * (c[1] + c[2]);
    assert!(
        redness(sh1) > redness(sh0) + 30.0,
        "refraction must show the red bed through shallow water: on {sh1:?} off {sh0:?}"
    );
    // Shallow water also carries the (white) sunlit caustics, so compare the bed's own channel.
    assert!(
        sh1[0] > dp1[0] + 50.0,
        "the bed must fade with water depth (Beer-Lambert): shallow {sh1:?} deep {dp1:?}"
    );
    assert!(
        redness(dp1) > 0.0,
        "a 3 m bed under 0.35/m absorption still shows some red: {dp1:?}"
    );
    let again = render(&mut r, &scene, water, cam)?;
    assert_eq!(again, off, "disabling refraction must restore the default render");
    Ok(())
}

/// Multi-quad displaced water grid (1.25 m cells, matching Rivervale's village water grid) for
/// exercising shared-edge 4x MSAA rasterization, 3 cm shore feathering, and fog-of-war.
fn displaced_water_grid(water: OutdoorWater) -> Arc<OutdoorScene> {
    const GRID: u32 = 16;
    let step = 20.0 / GRID as f32;
    let side = GRID + 1;
    let mut verts = Vec::with_capacity((side * side) as usize);
    let mut indices = Vec::with_capacity((GRID * GRID * 6) as usize);
    for iz in 0..=GRID {
        let z = -10.0 + iz as f32 * step;
        for ix in 0..=GRID {
            let x = -10.0 + ix as f32 * step;
            verts.push(WaterVertex {
                pos: [x, 0.0, z],
                depth: if x < 0.0 { 0.015 } else { 2.5 },
                shore_dist: 4.0,
                flow: [0.05, 0.35],
                lily_mask: 0.0,
            });
        }
    }
    for iz in 0..GRID {
        for ix in 0..GRID {
            let i00 = iz * side + ix;
            let i10 = i00 + 1;
            let i01 = i00 + side;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }
    Arc::new(OutdoorScene {
        water,
        water_vertices: verts,
        water_indices: indices,
        ..OutdoorScene::default()
    })
}

#[test]
fn refraction_opaque_shore_fog_of_war_and_msaa_determinism() -> Result<()> {
    let red = [0.85, 0.08, 0.06, 1.0];
    let cam = camera([0.0, 0.0, 0.0], 9.0, -1.0);
    let water = OutdoorWater {
        wave_strength: 0.15,
        wave_speed: 0.95,
        reflection_strength: 0.3,
        ssr: true,
        refraction: true,
        absorption: [0.90, 0.42, 0.28],
        scatter_color: [0.016, 0.036, 0.062],
        ..OutdoorWater::default()
    };
    let outdoor = displaced_water_grid(water);

    let capture_once = |scene: &Scene| -> Result<Vec<u8>> {
        let mut r = renderer(6000.0, 4)?;
        r.time_seconds = 4.0;
        r.set_outdoor(Some(Arc::clone(&outdoor)));
        r.camera = Some(cam);
        r.draw(
            scene,
            Mode::Diorama,
            [0, 0, SIZE[0], SIZE[1]],
            false,
            None,
            None,
        )?;
        r.gpu.check()?;
        Ok(r.capture()?.pixels)
    };

    // Repeated fresh 4x MSAA renders of opaque-core refracting water (deep bed everywhere so
    // `blend_a == 1.0` routes all shared water-triangle edges through `water_opaque_pipe`) must
    // be bit-identical across runs.
    let deep_scene = Scene {
        bounds: [-12.0, -12.0, 12.0, 12.0],
        visibility: None,
        shapes: vec![boxed([-12.0, -4.0, -12.0], [12.0, -2.5, 12.0], red)].into(),
    };
    let first_deep = capture_once(&deep_scene)?;
    for run in 1..4 {
        let next = capture_once(&deep_scene)?;
        assert_eq!(
            next, first_deep,
            "4x MSAA opaque-core refracting water must be bit-deterministic across render {run}"
        );
    }

    // Exercise the feather-edge split (`water_edge_pipe`, `blend_a < 1.0`) along a 1.5 cm shallow
    // shore and under unexplored / shrouded fog-of-war cells.
    let make_shore_scene = |visibility: Option<Arc<VisibilityGrid>>| Scene {
        bounds: [-12.0, -12.0, 12.0, 12.0],
        visibility,
        shapes: vec![
            // 1.5 cm bed exercises the 3 cm shore feather (`blend_a < 1.0`) on `water_edge_pipe`.
            boxed([-12.0, -1.0, -12.0], [0.0, -0.015, 12.0], red),
            boxed([0.0, -4.0, -12.0], [12.0, -2.5, 12.0], red),
        ]
        .into(),
    };
    let shore_visible = capture_once(&make_shore_scene(None))?;
    let shallow = [-2.5, 0.0, 0.0];
    let deep = [2.5, 0.0, 0.0];
    let shore_px = patch(&shore_visible, &cam, shallow);
    let deep_px = patch(&shore_visible, &cam, deep);
    let redness = |c: [f32; 3]| c[0] - 0.5 * (c[1] + c[2]);
    assert!(
        redness(shore_px) > 30.0,
        "3 cm shore feather on water_edge_pipe must preserve warm bed blend: {shore_px:?}"
    );
    assert!(
        shore_px[0] > deep_px[0] + 40.0,
        "refraction must fade with depth: shore {shore_px:?} deep {deep_px:?}"
    );

    // Unexplored fog-of-war (`vis == 0.0`) must mask refracting water completely to black.
    let hidden = capture_once(&make_shore_scene(Some(Arc::new(VisibilityGrid {
        size: [2, 2],
        origin: [-12.0, -12.0],
        cell_size: 12.0,
        cells: vec![0u8; 4],
    }))))?;
    for (label, pos) in [("shallow", shallow), ("deep", deep)] {
        let px = patch(&hidden, &cam, pos);
        assert!(
            px[0] < 2.0 && px[1] < 2.0 && px[2] < 2.0,
            "unexplored fog-of-war refracting water ({label}) must stay black: {px:?}"
        );
    }

    // Shrouded fog-of-war (`vis == 0.25`) must dim refracting water relative to visible water.
    let shrouded = capture_once(&make_shore_scene(Some(Arc::new(VisibilityGrid {
        size: [2, 2],
        origin: [-12.0, -12.0],
        cell_size: 12.0,
        cells: vec![1u8; 4],
    }))))?;
    let shrouded_shore = patch(&shrouded, &cam, shallow);
    assert!(
        shrouded_shore[0] > 2.0 && shrouded_shore[0] < shore_px[0] * 0.75,
        "shrouded fog-of-war refracting water must dim relative to visible: shrouded {shrouded_shore:?} visible {shore_px:?}"
    );
    Ok(())
}
