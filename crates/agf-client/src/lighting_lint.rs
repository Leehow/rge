//! Lighting calibration and lint (`agf scene-gate --calibrate on`, docs/08 §8.3c, thresholds in
//! docs/09 §7.5 and `examples/lighting/daylight.lint.json`).
//!
//! An 18 % grey ball, a white ball and a chrome ball are placed in front of the subject of the
//! shot, on the view ray to the camera target, short of the first surface. The frame is drawn
//! twice with the balls: once through the post chain's calibration probe (scene-referred linear
//! after every exposure factor, i.e. the tonemapper input; no tonemap, grade, bloom or vignette)
//! for the measurements, once normally for the reviewer's `<shot>-calib.jpg`.
//!
//! Measured per shot: grey-ball lit side (normals within ~45 degrees of the sun) and shadow side
//! (normals facing away from the sun), key-to-fill `(key + fill) / fill = lit / shadow`, the key
//! colour temperature from the white ball's lit-minus-shadow colour and the fill colour
//! temperature from its shadow side. The frame checks (median, p5, black share) are taken on the
//! shot's own graded frame before the balls are added.
use crate::outdoor_world::RivervaleWorld;
use crate::scene_gate::GateCamera;
use agf_core::{
    Mode, Scene, Shape,
    mesh::{Material, Mesh, Part, Vertex},
};
use agf_render::Renderer;
use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

/// Lint thresholds (data in agf-assets; the maintained table is docs/09 §7.5).
pub use agf_assets::light_rig::LightingLint as LintConfig;

pub const DAYLIGHT_LINT: &str = include_str!("../../../examples/lighting/daylight.lint.json");

pub fn daylight() -> LintConfig {
    serde_json::from_str(DAYLIGHT_LINT).expect("examples/lighting/daylight.lint.json")
}

pub fn load(path: &Path) -> Result<LintConfig> {
    serde_json::from_slice(&std::fs::read(path).with_context(|| format!("read {}", path.display()))?)
        .with_context(|| format!("parse {}", path.display()))
}

fn srgb8_to_linear(c: u8) -> f32 {
    agf_render::tone::decode_srgb(c as f32 / 255.0)
}

fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Cold limestone grade. One copy of `limestone_grade` in `outdoor.wgsl` and
/// `model.wgsl`: same constants. The gate measures this copy. Red courses are
/// not painted brown here; that stripe is what 021 failed. Bed warp, bed
/// breakup and concavity darkening happen after this and are not measured.
pub fn limestone_grade(raw: [f32; 3]) -> [f32; 3] {
    let l = lum(raw);
    let tone = (0.325 + (l - 0.10) * 0.25).clamp(0.31, 0.34);
    [tone * 0.96, tone * 0.98, tone * 1.02]
}

/// Mean linear luminance of the graded rock albedo. Fails outside `range`,
/// and fails when `rgba` has no texel. Crack darkening and lighting are excluded.
pub fn rock_albedo_check(rgba: &[u8], range: [f32; 2]) -> Value {
    let note = "graded rock-slot albedo, linear, before crack darkening and lighting";
    let texels = rgba.len() / 4;
    if texels == 0 || rgba.len() % 4 != 0 {
        return json!({
            "status": "fail",
            "name": "rock_mean_luminance",
            "limit": range,
            "pass": false,
            "reason": "empty rock albedo",
            "note": note,
        });
    }
    let mut sum = 0.0f64;
    for px in rgba.chunks_exact(4) {
        let raw = [srgb8_to_linear(px[0]), srgb8_to_linear(px[1]), srgb8_to_linear(px[2])];
        sum += f64::from(lum(limestone_grade(raw)));
    }
    let mean = (sum / texels as f64) as f32;
    let pass = mean >= range[0] && mean <= range[1];
    json!({
        "status": if pass { "pass" } else { "fail" },
        "name": "rock_mean_luminance",
        "value": mean,
        "limit": range,
        "pass": pass,
        "note": note,
    })
}

/// Display-linear statistics of a captured frame (RGBA8 sRGB rows of `stride` bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    pub median: f32,
    pub p5: f32,
    pub black_share: f32,
}

pub fn frame_stats(pixels: &[u8], size: [u32; 2], stride: u32, black_level: f32) -> FrameStats {
    let mut v = Vec::with_capacity((size[0] * size[1]) as usize);
    for y in 0..size[1] as usize {
        let row = &pixels[y * stride as usize..];
        for x in 0..size[0] as usize {
            let p = &row[x * 4..x * 4 + 3];
            v.push(lum([srgb8_to_linear(p[0]), srgb8_to_linear(p[1]), srgb8_to_linear(p[2])]));
        }
    }
    let black = v.iter().filter(|&&l| l < black_level).count() as f32 / v.len().max(1) as f32;
    v.sort_by(f32::total_cmp);
    let at = |q: f32| v.get(((v.len() as f32 - 1.0) * q).round() as usize).copied().unwrap_or(0.0);
    FrameStats { median: at(0.5), p5: at(0.05), black_share: black }
}

/// Check a frame against the lint (rows of `{name, value, limit, pass}`).
pub fn frame_checks(s: &FrameStats, cfg: &LintConfig) -> Vec<Value> {
    vec![
        json!({"name": "frame_median", "value": s.median, "limit": cfg.frame_median, "pass": s.median >= cfg.frame_median[0] && s.median <= cfg.frame_median[1]}),
        json!({"name": "frame_p5", "value": s.p5, "limit": format!(">= {}", cfg.frame_p5_min), "pass": s.p5 >= cfg.frame_p5_min}),
        json!({"name": "black_share", "value": s.black_share, "limit": format!("<= {} below {}", cfg.black_share_max, cfg.black_level), "pass": s.black_share <= cfg.black_share_max}),
    ]
}

/// Grey-ball measurements (tonemapper-input linear) and the derived checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BallReading {
    pub lit: f32,
    pub shadow: f32,
    pub lit_px: usize,
    pub shadow_px: usize,
}

pub fn ball_checks(r: &BallReading, band: [f32; 2], cfg: &LintConfig) -> Vec<Value> {
    let ev = (r.lit / cfg.grey_target).log2();
    let ratio = r.lit / r.shadow.max(1e-6);
    vec![
        json!({"name": "grey_exposure_ev", "value": ev, "limit": format!("|ev| <= {:.2} about {}", cfg.grey_tolerance_ev, cfg.grey_target), "pass": ev.abs() <= cfg.grey_tolerance_ev}),
        json!({"name": "key_to_fill", "value": ratio, "limit": band, "pass": ratio >= band[0] && ratio <= band[1]}),
        json!({"name": "shadow_floor", "value": r.shadow, "limit": format!(">= {}", cfg.shadow_floor), "pass": r.shadow >= cfg.shadow_floor}),
    ]
}

/// UV sphere of radius 1 (normalised into the renderer's unit box; bounds -1..1).
fn sphere(material: Material) -> Arc<Mesh> {
    let n = 48u32;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=n {
        let th = std::f32::consts::PI * i as f32 / n as f32;
        for j in 0..=n {
            let ph = std::f32::consts::TAU * j as f32 / n as f32;
            let d = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
            vertices.push(Vertex {
                position: d.to_array(),
                normal: d.to_array(),
                uv: [j as f32 / n as f32, i as f32 / n as f32],
                tangent: [1., 0., 0., 1.],
                uv1: [0.; 2],
                joints: [0; 4],
                weights: [1., 0., 0., 0.],
            });
        }
    }
    for i in 0..n {
        for j in 0..n {
            let a = i * (n + 1) + j;
            let b = a + n + 1;
            indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    let mut parts = vec![Part { weather_masks: None, vertices, indices, material }];
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() })
}

fn ball(mesh: &Arc<Mesh>, centre: Vec3, r: f32, id: &str) -> Shape {
    let [min, max] = mesh.bounds;
    Shape {
        placement: agf_core::Placement {
            mesh: Some(Arc::clone(mesh)),
            model: Mat4::from_translation(centre) * Mat4::from_scale(Vec3::splat(r)),
            ..Default::default()
        },
        min,
        max,
        color: [1.0; 4],
        object: Some(id.to_owned()),
        cell: None,
    }
}

pub const GREY_ALBEDO: f32 = 0.18;
pub const WHITE_ALBEDO: f32 = 0.9;
/// Calibration probe scale: the 8-bit capture holds tonemapper-input values up to 4.
const PROBE_SCALE: f32 = 0.25;

/// Ball placement for a shot: on the eye -> target ray, short of the first surface, sized to
/// ~7 % of the frame height each; grey in the middle, white to its left, chrome to its right.
pub fn placement(cam: &GateCamera, centre_depth: f32) -> (Vec3, f32, Vec3) {
    let eye = Vec3::from(cam.eye);
    let to = Vec3::from(cam.target) - eye;
    let fwd = to.normalize_or(Vec3::NEG_Z);
    let along = to.length().min(centre_depth.max(1.0));
    // Radius from the distance, then pull the ball in front of the surface by two radii.
    let r_at = |d: f32| (d * (cam.fov_y_rad * 0.5).tan() * 0.07).max(0.05);
    let d = (along - 3.0 * r_at(along)).max(along * 0.5);
    let r = r_at(d);
    let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
    (eye + fwd * d, r, right)
}

/// Measure the grey ball in the probe capture: lit side = normals within ~45 degrees of the
/// sun, shadow side = normals facing away (n.l < -0.25); only pixels whose prepass depth is the
/// ball's own surface (not hidden by foliage or a wall) count.
#[allow(clippy::too_many_arguments)]
fn read_ball(
    pixels: &[u8],
    stride: u32,
    size: [u32; 2],
    depth: Option<&(Vec<f32>, [u32; 2])>,
    inv_vp: Mat4,
    eye: Vec3,
    fwd: Vec3,
    centre: Vec3,
    r: f32,
    sun: Vec3,
) -> ([f32; 3], [f32; 3], BallReading) {
    let (mut lit, mut sh) = ([0.0f64; 3], [0.0f64; 3]);
    let (mut nl, mut ns) = (0usize, 0usize);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let ndc = [(x as f32 + 0.5) / size[0] as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / size[1] as f32 * 2.0];
            let dir = (inv_vp.project_point3(Vec3::new(ndc[0], ndc[1], 1.0)) - eye).normalize();
            // Ray-sphere hit.
            let oc = eye - centre;
            let b = oc.dot(dir);
            let disc = b * b - (oc.length_squared() - r * r);
            if disc <= 0.0 {
                continue;
            }
            let t = -b - disc.sqrt();
            if t <= 0.0 {
                continue;
            }
            let p = eye + dir * t;
            let n = (p - centre) / r;
            // Ignore the rim (grazing, MSAA-blended with the background).
            if n.dot(-dir) < 0.35 {
                continue;
            }
            if let Some((d, ds)) = depth {
                let (dx, dy) = ((x * ds[0] / size[0]).min(ds[0] - 1), (y * ds[1] / size[1]).min(ds[1] - 1));
                let view_d = t * dir.dot(fwd);
                let z = d[(dy * ds[0] + dx) as usize];
                if (z - view_d).abs() > r * 0.15 + 0.02 {
                    continue;
                }
            }
            let o = (y * stride + x * 4) as usize;
            let c = [0, 1, 2].map(|k| (srgb8_to_linear(pixels[o + k]) / PROBE_SCALE) as f64);
            let ndl = n.dot(sun);
            if ndl > 0.7 {
                for k in 0..3 {
                    lit[k] += c[k];
                }
                nl += 1;
            } else if ndl < -0.25 {
                for k in 0..3 {
                    sh[k] += c[k];
                }
                ns += 1;
            }
        }
    }
    let avg = |s: [f64; 3], n: usize| s.map(|v| (v / n.max(1) as f64) as f32);
    let (l, s) = (avg(lit, nl), avg(sh, ns));
    (l, s, BallReading { lit: lum(l), shadow: lum(s), lit_px: nl, shadow_px: ns })
}

/// Calibrate one shot (call right after the shot's capture and composition lint). `frame` is
/// the shot's own graded frame statistics.
#[allow(clippy::too_many_arguments)]
pub fn calibrate(
    renderer: &mut Renderer,
    world: &RivervaleWorld,
    cam: &GateCamera,
    clip: (f32, f32),
    size: [u32; 2],
    out: &Path,
    cfg: &LintConfig,
    frame: Option<FrameStats>,
) -> Result<Value> {
    let viewport = [0, 0, size[0], size[1]];
    let eye = Vec3::from(cam.eye);
    let fwd = (Vec3::from(cam.target) - eye).normalize_or(Vec3::NEG_Z);
    // First surface on the centre ray (the shot's own prepass).
    let ticket = renderer.draw(&world.scene, Mode::Diorama, viewport, false, None, None)?;
    renderer.gpu.wait(ticket)?;
    let centre_depth = renderer
        .read_prepass_depth(clip.0, clip.1)?
        .map(|(d, s)| d[(s[1] / 2 * s[0] + s[0] / 2) as usize])
        .filter(|d| d.is_finite())
        .unwrap_or(f32::INFINITY);
    let (c, r, right) = placement(cam, centre_depth);
    let grey = sphere(Material { base: [GREY_ALBEDO, GREY_ALBEDO, GREY_ALBEDO, 1.0], metallic: 0.0, roughness: 0.9, ..Default::default() });
    let white = sphere(Material { base: [WHITE_ALBEDO, WHITE_ALBEDO, WHITE_ALBEDO, 1.0], metallic: 0.0, roughness: 0.9, ..Default::default() });
    let chrome = sphere(Material { base: [0.95, 0.95, 0.95, 1.0], metallic: 1.0, roughness: 0.05, ..Default::default() });
    let spacing = 2.6 * r;
    let mut shapes = world.scene.shapes.to_vec();
    shapes.push(ball(&grey, c, r, "calib-grey"));
    shapes.push(ball(&white, c - right * spacing, r, "calib-white"));
    shapes.push(ball(&chrome, c + right * spacing, r, "calib-chrome"));
    let scene = Scene { visibility: None, bounds: world.scene.bounds, shapes: Arc::from(shapes) };

    // Probe pass (tonemapper-input linear).
    renderer.lighting_probe_scale = PROBE_SCALE;
    let drawn = renderer.draw(&scene, Mode::Diorama, viewport, false, None, None);
    renderer.lighting_probe_scale = 0.0;
    renderer.gpu.wait(drawn?)?;
    let probe = renderer.capture()?;
    let depth = renderer.read_prepass_depth(clip.0, clip.1)?;
    let env = world.environment;
    // Unit vector toward the sun (the shaders' `lighting.sun.xyz`).
    let sun = env.sun_dir();
    let inv = crate::shot_proxy::view_proj(cam, probe.size, clip.0, clip.1).inverse();
    let (_, _, g) = read_ball(&probe.pixels, probe.stride, probe.size, depth.as_ref(), inv, eye, fwd, c, r, sun);
    let (wl, ws, w) = read_ball(&probe.pixels, probe.stride, probe.size, depth.as_ref(), inv, eye, fwd, c - right * spacing, r, sun);
    // Graded frame with the balls for the reviewer.
    let ticket = renderer.draw(&scene, Mode::Diorama, viewport, false, None, None)?;
    renderer.gpu.wait(ticket)?;
    let img = out.join(format!("{}-calib.jpg", cam.name));
    crate::scene_gate::save_jpeg(renderer, &img)?;
    probe.save(&out.join(format!("{}-calib-probe.png", cam.name)))?;

    let band = cam
        .light_rig
        .as_ref()
        .and_then(|r| r.key_to_fill)
        .map(|b| [b[0] as f32, b[1] as f32])
        .unwrap_or(cfg.key_to_fill);
    let key_rgb: [f64; 3] = std::array::from_fn(|k| (wl[k] - ws[k]).max(0.0) as f64);
    let mut checks = Vec::new();
    let measured = g.lit_px >= 20 && g.shadow_px >= 20;
    let in_shadow = measured && g.lit / g.shadow.max(1e-6) < 1.5;
    // No lit side in view: the key is behind the subject (back light) for this camera. That is a
    // lighting-design failure for a hero/player view, not a missing measurement.
    let status = if g.lit_px < 20 && g.shadow_px >= 20 {
        checks.push(json!({"name": "key_visible", "value": g.lit_px, "limit": ">= 20 lit grey-ball pixels in view (key in front of / beside the subject)", "pass": false}));
        "key_behind_subject"
    } else if !measured {
        "not_measured"
    } else if in_shadow {
        "ball_in_cast_shadow"
    } else {
        "measured"
    };
    if status == "measured" {
        checks.extend(ball_checks(&g, band, cfg));
    }
    if let Some(f) = &frame {
        checks.extend(frame_checks(f, cfg));
    }
    let pass = status == "measured" && checks.iter().all(|c| c["pass"] == true);
    // Sun transmittance through the cloud layer at the balls and at the camera target (CPU
    // density, same field as the GPU layer): tells a cloud-shadowed subject from a weak key.
    let cloud_t = |p: Vec3| crate::world_builder::cloud_sun_visibility(&world.clouds, p, sun, renderer.time_seconds);
    Ok(json!({
        "status": status,
        "path": "post_probe_linear (tonemapper input) + grey/white/chrome balls",
        "ball": {"centre": c.to_array(), "radius_m": r, "grey_albedo": GREY_ALBEDO, "white_albedo": WHITE_ALBEDO},
        "grey": {"lit": g.lit, "shadow": g.shadow, "lit_px": g.lit_px, "shadow_px": g.shadow_px,
                 "key_to_fill": g.lit / g.shadow.max(1e-6),
                 "exposure_ev_vs_target": (g.lit / cfg.grey_target).log2()},
        "white": {"lit_rgb": wl, "shadow_rgb": ws, "lit_px": w.lit_px, "shadow_px": w.shadow_px,
                  "key_cct_k": agf_assets::light_rig::linear_rgb_to_cct(key_rgb).map(|k| k.round()),
                  "fill_cct_k": agf_assets::light_rig::linear_rgb_to_cct(ws.map(f64::from)).map(|k| k.round())},
        "cloud_sun_visibility": {"balls": cloud_t(c), "target": cloud_t(Vec3::from(cam.target)), "field_offset_m": world.clouds.field_offset_m},
        "frame": frame.map(|f| json!({"median": f.median, "p5": f.p5, "black_share": f.black_share})),
        "key_to_fill_band": band,
        "checks": checks,
        "pass": pass,
        "image": img.file_name().map(|f| f.to_string_lossy().into_owned()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_lint_data_parses_and_is_sane() {
        let c = daylight();
        assert!(c.frame_median[0] < c.frame_median[1]);
        assert!(c.key_to_fill[0] >= 1.0 && c.key_to_fill[0] < c.key_to_fill[1]);
        assert!(c.shadow_floor < c.grey_target / c.key_to_fill[1]);
        assert!(c.frame_p5_min > c.black_level);
        assert_eq!(c.rock_mean_luminance, [0.25, 0.40]);
    }

    #[test]
    fn limestone_grade_stays_mid_grey_and_the_old_grade_does_not() {
        // A course texel: linear lum 0.10, red excess 0.11, not a soil joint.
        let course = [0.1866, 0.0766, 0.0766];
        let graded = lum(limestone_grade(course));
        assert!((graded - 0.318).abs() < 0.002, "{graded}");
        assert!(graded >= 0.25 && graded <= 0.40);
        // A redder course used to become the soil colour and read as a rust stripe.
        let red_course = limestone_grade([0.22, 0.06, 0.05]);
        let stone_ratio = 0.98 / 0.96;
        assert!((red_course[1] / red_course[0] - stone_ratio).abs() < 0.001, "{red_course:?}");
        // The grade 019 shipped: tone = clamp(0.62 + (lum - 0.45) * 0.48, 0.34, 0.90)
        // times the cold tint. At lum 0.10 that is about 0.438 and fails the band.
        let old_tone = (0.62_f32 + (0.10 - 0.45) * 0.48).clamp(0.34, 0.90);
        let old_lum = old_tone * (0.2126 * 0.94 + 0.7152 * 0.97 + 0.0722 * 1.04);
        assert!(old_lum > 0.40, "{old_lum}");
        let encode = |c: f32| -> u8 {
            let e = if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
            (e * 255.0).round() as u8
        };
        let px = [encode(course[0]), encode(course[1]), encode(course[2]), 255];
        let row = rock_albedo_check(&px, [0.25, 0.40]);
        assert_eq!(row["pass"], true, "{row}");
        let empty = rock_albedo_check(&[], [0.25, 0.40]);
        assert_eq!(empty["pass"], false, "{empty}");
        assert_eq!(empty["name"], "rock_mean_luminance");
    }

    #[test]
    fn frame_stats_measures_median_p5_and_black() {
        // 100 px: 30 pure black, 70 at sRGB 128 (linear ~0.216).
        let mut px = vec![0u8; 400];
        for p in px.chunks_exact_mut(4).skip(30) {
            p.copy_from_slice(&[128, 128, 128, 255]);
        }
        let s = frame_stats(&px, [10, 10], 40, 0.0005);
        assert!((s.median - 0.2158).abs() < 1e-3, "{s:?}");
        assert_eq!(s.p5, 0.0);
        assert!((s.black_share - 0.3).abs() < 1e-6);
        let cfg = daylight();
        let rows = frame_checks(&s, &cfg);
        assert!(rows.iter().all(|r| r["pass"] == false), "{rows:?}");
    }

    #[test]
    fn ball_checks_follow_the_declared_band() {
        let cfg = daylight();
        let ok = BallReading { lit: 0.18, shadow: 0.18 / 7.0, lit_px: 100, shadow_px: 100 };
        assert!(ball_checks(&ok, [6.0, 8.0], &cfg).iter().all(|r| r["pass"] == true));
        // v1-like: lit a stop and a half low, fill five times too weak.
        let dark = BallReading { lit: 0.06, shadow: 0.06 / 36.0, lit_px: 100, shadow_px: 100 };
        let rows = ball_checks(&dark, [6.0, 8.0], &cfg);
        assert!(rows.iter().all(|r| r["pass"] == false), "{rows:?}");
    }

    #[test]
    fn balls_sit_in_front_of_the_first_surface() {
        let cam = GateCamera {
            name: "t",
            time: crate::outdoor_world::TimeOfDay::Daylight,
            hour: None,
            eye: [0.0, 2.0, 0.0],
            target: [0.0, 2.0, -100.0],
            fov_y_rad: 1.0,
            hero: true,
            exposure_bias_ev: 0.0,
            lut: None,
            lut_strength: 1.0,
            composition: None,
            dof: None,
            rig: None,
            light_rig: None,
        };
        let (c, r, right) = placement(&cam, 40.0);
        assert!(-c.z + r * 2.0 < 40.0, "{c} r {r}");
        assert!(r > 0.5 && r < 3.0);
        assert!((right - Vec3::X).length() < 1e-5);
        let (c, _, _) = placement(&cam, f32::INFINITY);
        assert!(-c.z < 100.0 && -c.z > 50.0);
    }
}
