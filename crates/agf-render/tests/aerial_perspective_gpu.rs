#![cfg(feature = "gpu-tests")]
//! Aerial perspective oracle: the same bright/dark box pair seen at 40 m and at 4 km (scaled so
//! both subtend the same angles). Enabled, the distant pair loses contrast and shifts towards
//! blue while the near pair is unchanged; disabled (with non-default parameters), the frame is
//! byte-identical to the default atmosphere.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{AerialPerspective, Atmosphere, Environment, Graphics, Renderer, SceneLightingExt};
use anyhow::Result;

const SIZE: [u32; 2] = [320, 240];
const EYE_Y: f32 = 10.0;

/// Eye at (0, EYE_Y, 0) looking along -Z.
fn camera() -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 0.0,
            v: -10.0,
            h: EYE_Y,
        },
        distance: 10.0,
        yaw_rad: std::f32::consts::PI,
        pitch_rad: 0.0,
        ortho_height: 10.0,
        fov_y_rad: 0.5,
        near: 1.0,
        far: 10_000.0,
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

const WHITE: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
const DARK: [f32; 4] = [0.06, 0.05, 0.04, 1.0];

/// Bright box left, dark box right; `k` scales distance and size, `dy` = +1 above / -1 below
/// the horizon so the pairs do not occlude each other.
fn pair(k: f32, dy: f32) -> [Shape; 2] {
    let (y0, y1) = if dy > 0.0 { (1.0, 4.0) } else { (-4.0, -1.0) };
    let y = |v: f32| EYE_Y + v * k;
    let (z0, z1) = (-41.0 * k, -39.0 * k);
    [
        boxed([-4.0 * k, y(y0), z0], [-1.0 * k, y(y1), z1], WHITE),
        boxed([1.0 * k, y(y0), z0], [4.0 * k, y(y1), z1], DARK),
    ]
}

/// Front-face centre of each box of a pair.
fn centres(k: f32, dy: f32) -> [[f32; 3]; 2] {
    let y = EYE_Y + dy * 2.5 * k;
    [[-2.5 * k, y, -39.0 * k], [2.5 * k, y, -39.0 * k]]
}

fn render(r: &mut Renderer, atmosphere: Atmosphere) -> Result<Vec<u8>> {
    let [a, b] = pair(1.0, 1.0);
    let [c, d] = pair(100.0, -1.0);
    let scene = Scene {
        bounds: [-500.0, -4200.0, 500.0, 10.0],
        visibility: None,
        shapes: vec![a, b, c, d].into(),
    };
    r.set_lighting_ext(SceneLightingExt {
        lights: Vec::new(),
        atmosphere,
    });
    r.camera = Some(camera());
    r.draw(&scene, Mode::Diorama, [0, 0, SIZE[0], SIZE[1]], false, None, None)?;
    r.gpu.check()?;
    Ok(r.capture()?.pixels)
}

fn pixel(px: &[u8], world: [f32; 3]) -> [i32; 3] {
    let [x, y] = camera().project(world);
    let i = ((y as usize) * SIZE[0] as usize + x as usize) * 4;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

fn luma(c: [i32; 3]) -> i32 {
    c[0] + c[1] + c[2]
}

#[test]
fn aerial_perspective_hazes_distance_and_is_a_no_op_when_disabled() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.environment = Some(Environment {
        azimuth: 0.4,
        elevation: -0.7,
        illuminance: 20_000.0,
        ambient: 400.0,
        shadows: false,
    });
    let haze = AerialPerspective {
        enabled: true,
        rayleigh_per_m: AerialPerspective::SEA_LEVEL_RAYLEIGH.map(|v| v * 4.0),
        mie_per_m: 4.0e-5,
        reference_height_m: EYE_Y,
        rayleigh_color: [0.30, 0.42, 0.62],
        mie_color: [0.45, 0.47, 0.50],
        ..Default::default()
    };

    let base = render(&mut r, Atmosphere::default())?;
    let off = render(
        &mut r,
        Atmosphere {
            aerial: AerialPerspective {
                enabled: false,
                ..haze
            },
            ..Default::default()
        },
    )?;
    assert!(base == off, "disabled aerial perspective changed the frame");

    let on = render(
        &mut r,
        Atmosphere {
            aerial: haze,
            ..Default::default()
        },
    )?;
    let [nw, nd] = centres(1.0, 1.0).map(|p| pixel(&base, p));
    let [fw, fd] = centres(100.0, -1.0).map(|p| pixel(&base, p));
    let [nw_on, nd_on] = centres(1.0, 1.0).map(|p| pixel(&on, p));
    let [fw_on, fd_on] = centres(100.0, -1.0).map(|p| pixel(&on, p));
    eprintln!("off: near {nw:?} {nd:?} far {fw:?} {fd:?}; on: near {nw_on:?} {nd_on:?} far {fw_on:?} {fd_on:?}");

    // Without haze both pairs look the same (same faces, same lighting).
    assert!((luma(nw) - luma(fw)).abs() <= 6 && (luma(nd) - luma(fd)).abs() <= 6);
    // Near pair: 40 m of (4x Rayleigh) air barely registers; 4 km changes it many times more.
    for (a, b) in [(nw, nw_on), (nd, nd_on)] {
        assert!((0..3).all(|i| (a[i] - b[i]).abs() <= 6), "near pair changed: {a:?} -> {b:?}");
    }
    assert!(luma(fd_on) - luma(fd) > 10 * (luma(nd_on) - luma(nd)).max(1));
    // Far pair: contrast drops, and the dark box turns blue (blue rises more than red).
    let (c_near, c_far) = (luma(nw_on) - luma(nd_on), luma(fw_on) - luma(fd_on));
    assert!(c_far < c_near * 3 / 4, "contrast near {c_near} vs far {c_far}");
    let blue_shift = (fd_on[2] - fd[2]) - (fd_on[0] - fd[0]);
    assert!(blue_shift >= 8, "far dark box {fd:?} -> {fd_on:?}");
    assert!(fd_on[2] > fd_on[0] + 8, "far dark box should read blue: {fd_on:?}");
    Ok(())
}
