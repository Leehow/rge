//! Engine frame vs Cycles reference (`agf blender reference-render`, docs/12 §9.4).
//!
//! Both images are compared in the same two domains:
//!
//! - **scene-linear after exposure** (tonemapper input): the engine's calibration-probe frame and
//!   the Cycles radiance times the engine's own exposure chain (auto factor × 2^bias × post
//!   exposure). Same units, because the export sets the Cycles sun to the engine's direct-sun
//!   radiance (`lux / 10000`) and Cycles' Lambert is `albedo / π` like the engine's.
//! - **display** through one CPU tone path (`agf_render::tone::display`: white balance, AgX,
//!   saturation, contrast, per-shot LUT; no bloom or vignette on either side).
//!
//! Masks come from the Cycles geometry passes (identical geometry on both sides): sky = no hit,
//! subject = the composition's subject box minus sky, sun-facing = `n·l > 0.2`.
use crate::blender_export::FloatImage;
use agf_render::{Lut3d, PostFx, tone};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn lum(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Value at quantile `q` (nearest rank on the sorted copy); `NaN` for an empty set.
pub fn quantile(v: &[f32], q: f32) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    let mut s: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return f32::NAN;
    }
    s.sort_by(f32::total_cmp);
    s[((s.len() as f32 - 1.0) * q).round() as usize]
}

fn saturation(c: [f32; 3]) -> f32 {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    if mx <= 1e-6 { 0.0 } else { (mx - mn) / mx }
}

fn r4(v: f32) -> Value {
    if v.is_finite() { json!((v as f64 * 10000.0).round() / 10000.0) } else { Value::Null }
}

/// The display chain of the shot, rebuilt from `view.json`.
pub struct DisplayChain {
    pub fx: PostFx,
    pub lut: Option<(Lut3d, f32)>,
    pub lut_note: String,
}

impl DisplayChain {
    pub fn from_view(view: &Value, repo_root: &Path) -> Result<Self> {
        let p = &view["exposure"]["post_fx"];
        let f = |k: &str, d: f32| p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32);
        let fx = PostFx {
            enabled: p.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            exposure: f("exposure", 1.0),
            bloom_threshold: f("bloom_threshold", 1.0),
            bloom_intensity: f("bloom_intensity", 0.0),
            contrast: f("contrast", 1.0),
            saturation: f("saturation", 1.0),
            temperature: f("temperature", 0.0),
            vignette: f("vignette", 0.0),
            agx: p.get("agx").and_then(Value::as_bool).unwrap_or(true),
            look: p
                .get("look")
                .filter(|value| !value.is_null())
                .map(|value| {
                    let desc = serde_json::from_value(value.clone())
                        .context("view.json: invalid exposure.post_fx.look")?;
                    crate::shot_look::agx_look(&desc)
                })
                .transpose()?,
        };
        let strength = view["exposure"]["lut_strength"].as_f64().unwrap_or(0.0) as f32;
        let (lut, lut_note) = match view["exposure"]["lut"].as_str().filter(|_| strength > 0.0) {
            Some(path) => {
                let p = PathBuf::from(path);
                let p = if p.is_absolute() { p } else { repo_root.join(p) };
                match Lut3d::load(&p) {
                    Ok(l) => (Some((l, strength)), format!("{} at {strength}", p.display())),
                    Err(e) => (None, format!("LUT not loaded ({e:#}); compared without it")),
                }
            }
            None => (None, "no LUT".to_owned()),
        };
        Ok(Self { fx, lut, lut_note })
    }

    /// Display-encoded RGB for a tonemapper-input value (which already includes the post
    /// exposure, like the probe frame).
    pub fn display(&self, lin: [f32; 3]) -> [f32; 3] {
        let e = self.fx.exposure.max(1e-6);
        if !self.fx.enabled {
            return lin.map(|c| tone::encode_srgb(c.max(0.0) / (1.0 + c.max(0.0))));
        }
        tone::display(lin.map(|c| c / e), &self.fx, self.lut.as_ref().map(|(l, s)| (l, *s)))
    }
}

/// Per-image statistics of the luminance table.
#[derive(Debug, Clone)]
pub struct ImageStats {
    pub frame_median: f32,
    pub frame_p5: f32,
    pub subject_median: f32,
    pub subject_p95_p25: f32,
    pub sky_median: f32,
    pub sky_highlight_p99: f32,
    pub sky_saturation: f32,
    pub linear_frame_median: f32,
    pub linear_subject_median: f32,
}

impl ImageStats {
    fn json(&self) -> Value {
        json!({
            "frame_median": r4(self.frame_median), "frame_p5": r4(self.frame_p5),
            "subject_median": r4(self.subject_median), "subject_p95_over_p25": r4(self.subject_p95_p25),
            "sky_median": r4(self.sky_median), "sky_highlight_p99": r4(self.sky_highlight_p99),
            "sky_saturation_median": r4(self.sky_saturation),
            "linear_frame_median": r4(self.linear_frame_median), "linear_subject_median": r4(self.linear_subject_median),
        })
    }
}

pub struct Masks {
    pub sky: Vec<bool>,
    pub subject: Vec<bool>,
    pub cos: Vec<f32>,
}

/// Luminance statistics of one frame. `disp` = display-encoded RGB, `lin` = tonemapper input.
pub fn stats(disp: &[[f32; 3]], lin: &[[f32; 3]], m: &Masks) -> ImageStats {
    let dl: Vec<f32> = disp.iter().map(|c| lum(c.map(tone::decode_srgb))).collect();
    let ll: Vec<f32> = lin.iter().map(|&c| lum(c)).collect();
    let pick = |v: &[f32], mask: &dyn Fn(usize) -> bool| -> Vec<f32> { (0..v.len()).filter(|&i| mask(i)).map(|i| v[i]).collect() };
    let subject = pick(&dl, &|i| m.subject[i]);
    let sky = pick(&dl, &|i| m.sky[i]);
    let sky_sat: Vec<f32> = (0..disp.len()).filter(|&i| m.sky[i]).map(|i| saturation(disp[i])).collect();
    ImageStats {
        frame_median: quantile(&dl, 0.5),
        frame_p5: quantile(&dl, 0.05),
        subject_median: quantile(&subject, 0.5),
        subject_p95_p25: quantile(&subject, 0.95) / quantile(&subject, 0.25).max(1e-6),
        sky_median: quantile(&sky, 0.5),
        sky_highlight_p99: quantile(&sky, 0.99),
        sky_saturation: quantile(&sky_sat, 0.5),
        linear_frame_median: quantile(&ll, 0.5),
        linear_subject_median: quantile(&pick(&ll, &|i| m.subject[i]), 0.5),
    }
}

/// Sun-shadow masks over sun-facing non-sky pixels: engine from the shadow-on / shadow-off
/// probe ratio, Cycles from the sun-only direct-diffuse pass normalised by `n·l` (its scale
/// taken from the 99th percentile of the unshadowed pixels, so no unit assumption).
pub fn shadow_masks(
    eng: &[[f32; 3]],
    eng_noshadow: &[[f32; 3]],
    sun_direct: &[[f32; 3]],
    m: &Masks,
) -> (Vec<Option<bool>>, Vec<Option<bool>>, Value) {
    let n = eng.len();
    let valid = |i: usize| !m.sky[i] && m.cos[i] > 0.2;
    let ratios: Vec<f32> = (0..n).filter(|&i| valid(i)).map(|i| lum(sun_direct[i]) / m.cos[i]).collect();
    let k = quantile(&ratios, 0.99).max(1e-9);
    let mut e = vec![None; n];
    let mut c = vec![None; n];
    let (mut both, mut either, mut ne, mut nc, mut nv) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for i in 0..n {
        if !valid(i) {
            continue;
        }
        nv += 1;
        let es = lum(eng[i]) / lum(eng_noshadow[i]).max(1e-6) < 0.6;
        let cs = lum(sun_direct[i]) / (k * m.cos[i]) < 0.5;
        e[i] = Some(es);
        c[i] = Some(cs);
        ne += es as usize;
        nc += cs as usize;
        both += (es && cs) as usize;
        either += (es || cs) as usize;
    }
    let frac = |x: usize| r4(x as f32 / nv.max(1) as f32);
    let summary = json!({
        "domain": "non-sky pixels with n.l > 0.2 (Cycles normals)",
        "pixels": nv,
        "engine_shadow_fraction": frac(ne),
        "cycles_shadow_fraction": frac(nc),
        "iou": r4(both as f32 / either.max(1) as f32),
        "engine_only_fraction": frac(ne - both),
        "cycles_only_fraction": frac(nc - both),
        "engine_rule": "probe(shadows on) / probe(shadow maps off) < 0.6",
        "cycles_rule": "sun-only DiffDir / (k * n.l) < 0.5, k = p99 over the same pixels",
    });
    (e, c, summary)
}

fn rgb8(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// Diverging EV colour: blue = engine darker than Cycles, red = engine brighter, white = equal
/// (±`range` EV saturates).
pub fn ev_colour(ev: f32, range: f32) -> [u8; 3] {
    let t = (ev / range).clamp(-1.0, 1.0);
    let c = if t >= 0.0 { [1.0, 1.0 - t * 0.85, 1.0 - t] } else { [1.0 + t, 1.0 + t * 0.85, 1.0] };
    rgb8(c.map(|v| tone::encode_srgb(v * 0.92)))
}

fn save_rgb(path: &Path, w: u32, h: u32, px: Vec<u8>) -> Result<()> {
    image::RgbImage::from_raw(w, h, px).context("image size")?.save(path).with_context(|| format!("write {}", path.display()))
}

/// Compare an engine export dir (`view.json`, engine frames) with a Cycles job output dir.
pub fn compare(engine_dir: &Path, cycles_dir: &Path, out: &Path, repo_root: &Path) -> Result<Value> {
    std::fs::create_dir_all(out)?;
    let view: Value = serde_json::from_slice(&std::fs::read(engine_dir.join("view.json"))?).context("view.json")?;
    let report: Value = serde_json::from_slice(&std::fs::read(cycles_dir.join("report.json"))?).context("Cycles report.json")?;
    let eng = FloatImage::read_pfm(&engine_dir.join("engine_linear.pfm"))?;
    let eng_ns = FloatImage::read_pfm(&engine_dir.join("engine_linear_noshadow.pfm"))?;
    let rad = FloatImage::read_pfm(&cycles_dir.join("cycles_radiance.pfm"))?;
    let depth = FloatImage::read_pfm(&cycles_dir.join("depth.pfm"))?;
    let normal = FloatImage::read_pfm(&cycles_dir.join("normal.pfm"))?;
    let sun_direct = FloatImage::read_pfm(&cycles_dir.join("sun_direct.pfm"))?;
    let (w, h) = (eng.width, eng.height);
    for (name, img) in [("cycles radiance", &rad), ("depth", &depth), ("normal", &normal), ("sun_direct", &sun_direct), ("engine noshadow", &eng_ns)] {
        ensure!(img.width == w && img.height == h, "{name} is {}x{}, engine frame is {w}x{h}", img.width, img.height);
    }
    let chain = DisplayChain::from_view(&view, repo_root)?;
    let e = &view["exposure"];
    let total = e["scene_factor"].as_f64().unwrap_or(1.0) as f32 * e["post_exposure"].as_f64().unwrap_or(1.0) as f32;
    let far = view["camera"]["clip_m"][1].as_f64().unwrap_or(1e5) as f32;
    let sun = Vec3::from_slice(&serde_json::from_value::<Vec<f32>>(view["sun"]["toward"].clone())?).normalize();
    let n = (w * h) as usize;
    let px = |img: &FloatImage| -> Vec<[f32; 3]> { img.rgb.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect() };
    let eng_lin = px(&eng);
    let eng_ns_lin = px(&eng_ns);
    let cyc_lin: Vec<[f32; 3]> = px(&rad).into_iter().map(|c| c.map(|v| v.max(0.0) * total)).collect();
    let sun_d = px(&sun_direct);
    // Subject box: the composition element named like the subject (castle), else the subject box.
    let comp = &view["composition"];
    let subject_box = comp["elements"]
        .as_array()
        .and_then(|els| {
            let subj = comp["subject"].as_array().and_then(|s| s.first()).and_then(Value::as_str).unwrap_or("");
            els.iter().find(|e| e["ids"].as_array().is_some_and(|ids| ids.iter().any(|i| i.as_str() == Some(subj)))).or_else(|| els.first())
        })
        .and_then(|e| serde_json::from_value::<[f32; 4]>(e["box"].clone()).ok())
        .unwrap_or([1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0]);
    let mut masks = Masks { sky: vec![false; n], subject: vec![false; n], cos: vec![0.0; n] };
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let d = depth.rgb[i * 3];
            let sky = !d.is_finite() || d <= 0.0 || d >= far.max(1e4);
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            let in_box = u >= subject_box[0] && u <= subject_box[2] && v >= subject_box[1] && v <= subject_box[3];
            masks.sky[i] = sky;
            masks.subject[i] = in_box && !sky;
            let nv = Vec3::from_slice(&normal.rgb[i * 3..i * 3 + 3]);
            masks.cos[i] = if nv.length_squared() > 0.25 { nv.normalize().dot(sun) } else { 0.0 };
        }
    }
    let eng_disp: Vec<[f32; 3]> = eng_lin.iter().map(|&c| chain.display(c)).collect();
    let cyc_disp: Vec<[f32; 3]> = cyc_lin.iter().map(|&c| chain.display(c)).collect();
    let se = stats(&eng_disp, &eng_lin, &masks);
    let sc = stats(&cyc_disp, &cyc_lin, &masks);
    let (sh_e, sh_c, shadow) = shadow_masks(&eng_lin, &eng_ns_lin, &sun_d, &masks);

    // Per-pixel EV difference (scene-linear luminance), engine relative to Cycles.
    let ev: Vec<f32> = (0..n).map(|i| ((lum(eng_lin[i]) + 1e-4) / (lum(cyc_lin[i]) + 1e-4)).log2()).collect();
    let region = |mask: &dyn Fn(usize) -> bool| -> Value {
        let v: Vec<f32> = (0..n).filter(|&i| mask(i)).map(|i| ev[i]).collect();
        let abs: Vec<f32> = v.iter().map(|x| x.abs()).collect();
        json!({"pixels": v.len(), "median_ev": r4(quantile(&v, 0.5)), "median_abs_ev": r4(quantile(&abs, 0.5)), "p90_abs_ev": r4(quantile(&abs, 0.9))})
    };
    let diff = json!({
        "definition": "log2(engine / Cycles) of scene-linear luminance after the engine's exposure chain; + = engine brighter",
        "frame": region(&|_| true),
        "subject": region(&|i| masks.subject[i]),
        "sky": region(&|i| masks.sky[i]),
        "sunlit_ground_and_walls": region(&|i| !masks.sky[i] && sh_c[i] == Some(false)),
        "cycles_sun_shadow": region(&|i| sh_c[i] == Some(true)),
    });

    let ratio = |a: f32, b: f32| r4(if b.abs() > 1e-9 { a / b } else { f32::NAN });
    let kf_e = view.pointer("/engine_calibration/grey/key_to_fill").and_then(Value::as_f64).map(|v| v as f32);
    let kf_c = report.pointer("/balls/grey/key_to_fill").and_then(Value::as_f64).map(|v| v as f32);
    let rows = [
        ("frame_median", se.frame_median, sc.frame_median),
        ("frame_p5", se.frame_p5, sc.frame_p5),
        ("subject_median", se.subject_median, sc.subject_median),
        ("subject_p95_over_p25", se.subject_p95_p25, sc.subject_p95_p25),
        ("sky_median", se.sky_median, sc.sky_median),
        ("sky_highlight_p99", se.sky_highlight_p99, sc.sky_highlight_p99),
        ("sky_saturation_median", se.sky_saturation, sc.sky_saturation),
        ("linear_frame_median", se.linear_frame_median, sc.linear_frame_median),
        ("linear_subject_median", se.linear_subject_median, sc.linear_subject_median),
        ("key_to_fill_grey_ball", kf_e.unwrap_or(f32::NAN), kf_c.unwrap_or(f32::NAN)),
    ];
    let table: Vec<Value> = rows
        .iter()
        .map(|(name, e, c)| json!({"metric": name, "engine": r4(*e), "cycles": r4(*c), "engine_over_cycles": ratio(*e, *c)}))
        .collect();

    // Images: Cycles display, side by side (engine tone path | Cycles), EV map, shadow masks.
    let to8 = |d: &[[f32; 3]]| -> Vec<u8> { d.iter().flat_map(|c| rgb8(*c)).collect() };
    save_rgb(&out.join("cycles_display.png"), w, h, to8(&cyc_disp))?;
    save_rgb(&out.join("engine_display_tonepath.png"), w, h, to8(&eng_disp))?;
    let mut sbs = vec![0u8; (w * 2 * h * 3) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = y * w as usize + x;
            let (a, b) = (rgb8(eng_disp[i]), rgb8(cyc_disp[i]));
            let row = y * (w as usize * 2);
            sbs[(row + x) * 3..(row + x) * 3 + 3].copy_from_slice(&a);
            sbs[(row + w as usize + x) * 3..(row + w as usize + x) * 3 + 3].copy_from_slice(&b);
        }
    }
    save_rgb(&out.join("side_by_side.png"), w * 2, h, sbs)?;
    save_rgb(&out.join("diff_ev.png"), w, h, ev.iter().flat_map(|&v| ev_colour(v, 2.0)).collect())?;
    let shadow_px: Vec<u8> = (0..n)
        .flat_map(|i| match (sh_e[i], sh_c[i]) {
            (Some(true), Some(true)) => [40, 40, 40],
            (Some(true), Some(false)) => [220, 60, 40],
            (Some(false), Some(true)) => [40, 110, 230],
            (Some(false), Some(false)) => [235, 235, 225],
            _ => {
                let g = (lum(cyc_disp[i].map(tone::decode_srgb)).sqrt() * 120.0) as u8;
                [g, g, g]
            }
        })
        .collect();
    save_rgb(&out.join("shadow_masks.png"), w, h, shadow_px)?;

    let result = json!({
        "schema": "agf-blender-compare/0.1",
        "shot": view["shot"],
        "size": [w, h],
        "domains": {
            "display": "display-linear luminance (Rec.709) after one CPU tone path for both (agf_render::tone::display; no bloom, no vignette)",
            "linear": "tonemapper input: engine probe frame vs Cycles radiance x engine exposure chain",
            "exposure_chain_applied_to_cycles": total,
            "lut": chain.lut_note,
        },
        "masks": {
            "sky_pixels": masks.sky.iter().filter(|&&s| s).count(),
            "subject_box": subject_box,
            "subject_pixels": masks.subject.iter().filter(|&&s| s).count(),
            "source": "Cycles depth/normal passes (same geometry on both sides)",
        },
        "luminance_table": table,
        "engine": se.json(),
        "cycles": sc.json(),
        "key_to_fill": {
            "engine": kf_e, "cycles": kf_c,
            "definition": "(key + fill) / fill = grey-ball lit side (n.l > 0.7) / shadow side (n.l < -0.25), tonemapper-input linear",
        },
        "shadow_shape": shadow,
        "difference": diff,
        "images": {
            "side_by_side": "side_by_side.png (left engine, right Cycles; same tone path)",
            "diff_ev": "diff_ev.png (blue = engine darker, red = engine brighter, saturates at 2 EV)",
            "shadow_masks": "shadow_masks.png (dark = both in shadow, red = engine only, blue = Cycles only, light = both lit, grey = not sun-facing / sky)",
            "cycles_display": "cycles_display.png",
            "engine_display_tonepath": "engine_display_tonepath.png",
        },
        "not_compared": view["export"]["not_exported"],
    });
    std::fs::write(out.join("luminance_table.json"), serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s07_blender_display_uses_exported_agx_look() -> Result<()> {
        let fx = PostFx {
            enabled: true,
            exposure: 1.0,
            agx: true,
            look: Some(agf_render::AgxLook::GOLDEN),
            ..PostFx::default()
        };
        let colour = [0.18, 0.42, 0.1];
        let view = json!({"exposure": {"post_fx": {"agx": true,
            "look": crate::shot_look::agx_look_json(&fx)}}});
        let chain = DisplayChain::from_view(&view, Path::new("."))?;
        assert_eq!(chain.display(colour), tone::display(colour, &fx, None));
        let legacy = DisplayChain::from_view(&json!({"exposure": {}}), Path::new("."))?;
        assert_eq!(legacy.fx.look, None);
        assert_ne!(legacy.display(colour), chain.display(colour));
        Ok(())
    }

    #[test]
    fn quantile_nearest_rank() {
        let v = [5.0, 1.0, 3.0, 2.0, 4.0];
        assert_eq!(quantile(&v, 0.5), 3.0);
        assert_eq!(quantile(&v, 0.0), 1.0);
        assert_eq!(quantile(&v, 1.0), 5.0);
        assert!(quantile(&[], 0.5).is_nan());
    }

    #[test]
    fn ev_colour_is_white_at_zero_and_diverges() {
        let z = ev_colour(0.0, 2.0);
        assert!(z.iter().all(|&c| c > 230));
        let hot = ev_colour(2.0, 2.0);
        let cold = ev_colour(-2.0, 2.0);
        assert!(hot[0] > hot[2] && cold[2] > cold[0]);
    }

    #[test]
    fn shadow_masks_agree_on_a_synthetic_frame() {
        // Four sun-facing pixels; pixel 1 is shadowed in both renderers, pixel 3 only in Cycles.
        let masks = Masks { sky: vec![false; 4], subject: vec![true; 4], cos: vec![1.0; 4] };
        let lit = [1.0f32; 3];
        let dark = [0.2f32; 3];
        let eng = vec![lit, dark, lit, lit];
        let eng_ns = vec![lit; 4];
        let sun = vec![lit, [0.0; 3], lit, [0.1; 3]];
        let (e, c, s) = shadow_masks(&eng, &eng_ns, &sun, &masks);
        assert_eq!(e, vec![Some(false), Some(true), Some(false), Some(false)]);
        assert_eq!(c, vec![Some(false), Some(true), Some(false), Some(true)]);
        assert_eq!(s["iou"], json!(0.5));
    }
}
