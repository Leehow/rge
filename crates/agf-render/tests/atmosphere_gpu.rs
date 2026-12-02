#![cfg(feature = "gpu-tests")]
//! Physically based atmosphere (docs/08 §8.3o): the GPU transmittance LUT against the CPU mirror
//! at the zenith and the horizon (which the CPU tests pin to closed-form references), the sun the
//! renderer derives, the aerial-view volume hazing a distant box pair, and the off switch being
//! byte-identical.

use agf_core::{
    Camera, Mode, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::{
    Atmosphere, AtmosphereScattering, Environment, Graphics, Renderer, SceneLightingExt, TRANSMITTANCE_SIZE,
};
use anyhow::Result;

const SIZE: [u32; 2] = [320, 240];
const EYE_Y: f32 = 10.0;

fn camera() -> Camera {
    Pose {
        projection: Projection::Perspective,
        focus: Focus { u: 0.0, v: -10.0, h: EYE_Y },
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
    Shape { placement: Default::default(), min, max, color, object: None, cell: None }
}

const WHITE: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
const DARK: [f32; 4] = [0.06, 0.05, 0.04, 1.0];

fn pair(k: f32, dy: f32) -> [Shape; 2] {
    let (y0, y1) = if dy > 0.0 { (1.0, 4.0) } else { (-4.0, -1.0) };
    let y = |v: f32| EYE_Y + v * k;
    let (z0, z1) = (-41.0 * k, -39.0 * k);
    [
        boxed([-4.0 * k, y(y0), z0], [-1.0 * k, y(y1), z1], WHITE),
        boxed([1.0 * k, y(y0), z0], [4.0 * k, y(y1), z1], DARK),
    ]
}

fn centres(k: f32, dy: f32) -> [[f32; 3]; 2] {
    let y = EYE_Y + dy * 2.5 * k;
    [[-2.5 * k, y, -39.0 * k], [2.5 * k, y, -39.0 * k]]
}

fn render(r: &mut Renderer, atmosphere: Atmosphere) -> Result<Vec<u8>> {
    let [a, b] = pair(1.0, 1.0);
    let [c, d] = pair(100.0, -1.0);
    let scene = Scene { bounds: [-500.0, -4200.0, 500.0, 10.0], visibility: None, shapes: vec![a, b, c, d].into() };
    r.set_lighting_ext(SceneLightingExt { lights: Vec::new(), atmosphere });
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

/// Inverse of Bruneton's transmittance-LUT mapping (atmosphere.wgsl `transmittance_uv_to_r_mu`).
fn uv_to_altitude_mu(p: &AtmosphereScattering, u: f64, v: f64) -> (f64, f64) {
    let rb = p.bottom_radius_m as f64;
    let rt = p.top_radius_m as f64;
    let h = (rt * rt - rb * rb).sqrt();
    let rho = h * v;
    let r = (rho * rho + rb * rb).sqrt();
    let d = (rt - r) + u * (rho + h - (rt - r));
    let mu = if d > 0.0 { ((h * h - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0) } else { 1.0 };
    (r - rb, mu)
}

#[test]
fn atmosphere_luts_sun_and_aerial_perspective() -> Result<()> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut r = Renderer::with_samples(gpu, SIZE, None, 4)?;
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    let env = Environment { azimuth: 0.4, elevation: -0.7, illuminance: 20_000.0, ambient: 400.0, shadows: false };
    r.environment = Some(env);
    let earth = AtmosphereScattering::earth(true);

    // Off (with non-default medium values) is byte-identical to the default atmosphere.
    let base = render(&mut r, Atmosphere::default())?;
    let mut off_medium = AtmosphereScattering::earth(false);
    off_medium.mie_scattering *= 10.0;
    let off = render(&mut r, Atmosphere { scattering: off_medium, ..Default::default() })?;
    assert!(base == off, "disabled scattering changed the frame");
    assert!(r.atmosphere_sun().is_none());

    let on = render(&mut r, Atmosphere { scattering: earth, ..Default::default() })?;

    // 1. Transmittance LUT (GPU, 40 samples, half floats) against the CPU mirror, bottom row
    //    (camera ~2 m above sea level): zenith column and horizon column.
    let lut = r.read_atmosphere_transmittance()?;
    let [w, h] = TRANSMITTANCE_SIZE;
    assert_eq!(lut.len(), (w * h) as usize);
    let check = |x: u32, rel_depth: f64| {
        let (alt, mu) = uv_to_altitude_mu(&earth, (x as f64 + 0.5) / w as f64, 0.5 / h as f64);
        let cpu = earth.transmittance(alt, mu);
        let gpu = lut[x as usize];
        let depths: Vec<(f64, f64)> = (0..3).map(|c| (-(gpu[c] as f64).max(1e-30).ln(), -cpu[c].max(1e-30).ln())).collect();
        for (c, (dg, dc)) in depths.iter().enumerate() {
            eprintln!("texel {x} alt {alt:.2} mu {mu:.5} ch {c}: gpu T {:.6} cpu T {:.6} (depth {dg:.4} vs {dc:.4})", gpu[c], cpu[c]);
        }
        for (c, (dg, dc)) in depths.iter().enumerate() {
            assert!((dg - dc).abs() <= rel_depth * dc + 2e-3, "texel {x} channel {c}: depth {dg} vs {dc}");
        }
    };
    check(0, 0.01); // zenith: within 1 % in optical depth
    check(w - 1, 0.05); // just above the horizon: within 5 % (40-sample march over ~1100 km)

    // 2. The sun the renderer derived is the CPU mirror's (same function), warm and dimmed.
    let sun = r.atmosphere_sun().expect("atmosphere on");
    let cpu_sun = earth.sun(env.sun_dir(), env.illuminance, EYE_Y);
    assert_eq!(sun, cpu_sun);
    assert!(sun.color[0] > sun.color[2] && (sun.ground_engine - 2.0).abs() < 1e-4, "{sun:?}");

    // 3. Aerial-view volume: the 4 km pair loses contrast and turns blue, the 40 m pair keeps it.
    let [nw, nd] = centres(1.0, 1.0).map(|p| pixel(&on, p));
    let [fw, fd] = centres(100.0, -1.0).map(|p| pixel(&on, p));
    let [fd_base] = [pixel(&base, centres(100.0, -1.0)[1])];
    eprintln!("on: near {nw:?} {nd:?} far {fw:?} {fd:?}; base far dark {fd_base:?}");
    let (c_near, c_far) = (luma(nw) - luma(nd), luma(fw) - luma(fd));
    assert!(c_far * 10 < c_near * 9, "contrast near {c_near} vs far {c_far}");
    assert!(fd[2] > fd[0] + 4, "far dark box should read blue: {fd:?}");
    assert!(luma(fd) > luma(nd) + 8, "far dark box should be lifted by in-scattering: near {nd:?} far {fd:?}");
    Ok(())
}
