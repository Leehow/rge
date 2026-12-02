//! One source for exposure and grade (docs/08 §8.3c): the offline gate (`agf scene-gate`) and
//! the play window take the auto exposure and the per-camera grade (exposure bias + LUT) from
//! the same world data through these functions, so a hero still and the same camera in play
//! cannot drift apart.
use crate::scene_gate::GateCamera;
use agf_assets::world::AutoExposureDesc;
use agf_render::{AutoExposure, Grade, Lut3d, PostFx};
use anyhow::Result;
use std::{collections::HashMap, path::PathBuf, sync::Arc};

/// The AgX look of `render.look`: a Filament preset (`base`, `punchy`, `golden`) with the given
/// terms overridden.
pub fn agx_look(desc: &agf_assets::world::LookDesc) -> Result<agf_render::AgxLook> {
    use agf_render::AgxLook;
    let mut l = match desc.preset.as_deref().unwrap_or("base") {
        "base" | "none" => AgxLook::BASE,
        "punchy" => AgxLook::PUNCHY,
        "golden" => AgxLook::GOLDEN,
        other => anyhow::bail!("render.look.preset: unknown `{other}` (base, punchy, golden)"),
    };
    let f3 = |v: [f64; 3]| v.map(|x| x as f32);
    if let Some(v) = desc.slope {
        l.slope = f3(v);
    }
    if let Some(v) = desc.offset {
        l.offset = f3(v);
    }
    if let Some(v) = desc.power {
        l.power = f3(v);
    }
    if let Some(v) = desc.saturation {
        l.saturation = v as f32;
    }
    anyhow::ensure!(
        l.slope.into_iter().chain(l.offset).chain(l.power).chain([l.saturation]).all(f32::is_finite),
        "render.look: parameters must fit finite f32"
    );
    anyhow::ensure!(
        l.power.into_iter().all(|v| v > 0.0) && l.saturation >= 0.0,
        "render.look: power must be positive and saturation nonnegative"
    );
    Ok(l)
}

/// Effective values, not the authoring preset; shared by gate and comparison export.
pub(crate) fn agx_look_json(fx: &PostFx) -> Option<serde_json::Value> {
    fx.agx_look().map(|look| serde_json::json!({
        "slope": look.slope, "offset": look.offset,
        "power": look.power, "saturation": look.saturation
    }))
}

/// SMAA 1x quality from `render.smaa`. Absent is off.
pub fn smaa_preset(value: Option<&str>) -> Result<agf_render::SmaaPreset> {
    agf_render::SmaaPreset::parse(value.unwrap_or("off"))
}

/// Unified upscaler config from `render.upscale`. Absent is off.
pub fn upscale_config(
    desc: Option<&agf_assets::world::UpscaleDesc>,
) -> Result<agf_render::UpscaleConfig> {
    let mut cfg = agf_render::UpscaleConfig::default();
    if let Some(u) = desc {
        if let Some(mode) = u.mode.as_deref() {
            cfg.mode = agf_render::UpscaleMode::parse(mode)?;
        }
        if let Some(quality) = u.quality.as_deref() {
            cfg.quality = agf_render::UpscaleQuality::parse(quality)?;
        }
        if let Some(scale) = u.render_scale {
            cfg.render_scale = Some(scale as f32);
        }
        if let Some(sharp) = u.sharpness {
            cfg.sharpness = sharp as f32;
        }
        if let Some(fb) = u.fallback.as_deref() {
            cfg.fallback = agf_render::UpscaleFallback::parse(fb)?;
        }
    }
    Ok(cfg)
}

/// Auto exposure from the world's `render.auto_exposure` (defaults when absent: off).
pub fn auto_exposure(desc: Option<&AutoExposureDesc>) -> AutoExposure {
    let mut auto = AutoExposure::default();
    if let Some(e) = desc {
        auto.enabled = e.enabled;
        let set = |dst: &mut f32, v: Option<f64>| {
            if let Some(v) = v {
                *dst = v as f32;
            }
        };
        set(&mut auto.key, e.key);
        set(&mut auto.min_ev, e.min_ev);
        set(&mut auto.max_ev, e.max_ev);
        set(&mut auto.speed_up, e.speed_up);
        set(&mut auto.speed_down, e.speed_down);
        set(&mut auto.low_fraction, e.low_fraction);
        set(&mut auto.high_fraction, e.high_fraction);
        if let Some(i) = e.instant {
            auto.instant = i;
        }
    }
    auto
}

/// Incident-meter reference (docs/08 §8.3l): the tonemapper-input value of an 18 % grey card
/// facing the key, before auto exposure, for key illuminance `lux` and key-to-fill `kf`
/// ((key + fill) / fill): `0.18 / pi * E_key * kf / (kf - 1) * post exposure`.
pub fn incident_grey(lux: f32, kf: f32, fx: &PostFx) -> f32 {
    let e_key = lux / 10_000.0;
    0.18 / std::f32::consts::PI * e_key * kf / (kf - 1.0).max(0.1) * fx.exposure.max(1e-3)
}

/// The exposure for one view: with `target_display` the key is the scene value this view's
/// post chain (`fx` + the view's LUT) shows at the target. With `incident_window_ev` and an
/// incident reference (`incident_grey`), the factor is clamped to within that many EV of the
/// incident exposure (grey card under the key = `grey_target`), so a view full of sky or of
/// dark forest is not pushed far off the light the rig declares.
pub fn exposure_for_view(
    base: AutoExposure,
    desc: Option<&AutoExposureDesc>,
    fx: &PostFx,
    lut: Option<(&Lut3d, f32)>,
    incident: Option<(f32, f32)>,
) -> AutoExposure {
    let mut a = match desc.and_then(|e| e.target_display) {
        Some(t) if base.enabled => base.with_display_target(t as f32, fx, lut),
        _ => base,
    };
    if let (Some(w), Some((grey, target))) = (desc.and_then(|e| e.incident_window_ev), incident)
        && a.enabled
        && grey > 0.0
    {
        let ev = (target / grey).log2();
        a.min_ev = a.min_ev.max(ev - w as f32);
        a.max_ev = a.max_ev.min(ev + w as f32).max(a.min_ev);
    }
    a
}

/// LUT cache shared across views.
#[derive(Default)]
pub struct Luts(HashMap<PathBuf, Arc<Lut3d>>);

impl Luts {
    pub fn get(&mut self, path: &PathBuf) -> Result<Arc<Lut3d>> {
        if let Some(l) = self.0.get(path) {
            return Ok(Arc::clone(l));
        }
        let l = Arc::new(Lut3d::load(path)?);
        self.0.insert(path.clone(), Arc::clone(&l));
        Ok(l)
    }
}

/// The grade of a camera (`None` = the player view: no bias, no LUT). `apply` false gives the
/// neutral grade (`--grade off` A/B).
pub fn grade_for(cam: Option<&GateCamera>, apply: bool, luts: &mut Luts) -> Result<Grade> {
    let Some(cam) = cam.filter(|_| apply) else {
        return Ok(Grade { exposure_bias_ev: 0.0, lut: None, lut_strength: cam.map_or(1.0, |c| c.lut_strength) });
    };
    Ok(Grade {
        exposure_bias_ev: cam.exposure_bias_ev,
        lut: match &cam.lut {
            Some(p) => Some(luts.get(p)?),
            None => None,
        },
        lut_strength: cam.lut_strength,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_target_sets_the_key_only_when_enabled() {
        let desc: AutoExposureDesc = serde_json::from_value(serde_json::json!({
            "enabled": true, "target_display": 0.115, "low_fraction": 0.45, "high_fraction": 0.55
        }))
        .unwrap();
        let fx = PostFx { enabled: true, exposure: 1.25, contrast: 1.08, saturation: 1.08, agx: true, ..PostFx::default() };
        let a = exposure_for_view(auto_exposure(Some(&desc)), Some(&desc), &fx, None, None);
        assert!(a.enabled && (a.low_fraction, a.high_fraction) == (0.45, 0.55));
        let shown = agf_render::tone::display_grey(a.key, &fx, None);
        assert!((shown / 0.115 - 1.0).abs() < 0.01, "{shown}");
        let off = AutoExposureDesc { enabled: false, ..desc.clone() };
        let b = exposure_for_view(auto_exposure(Some(&off)), Some(&off), &fx, None, None);
        assert_eq!(b.key, AutoExposure::default().key);
    }

    #[test]
    fn incident_window_clamps_the_factor_around_the_incident_exposure() {
        let desc: AutoExposureDesc = serde_json::from_value(serde_json::json!({
            "enabled": true, "target_display": 0.115, "incident_window_ev": 0.5, "min_ev": -3, "max_ev": 3
        }))
        .unwrap();
        let fx = PostFx { enabled: true, exposure: 1.25, contrast: 1.08, saturation: 1.08, agx: true, ..PostFx::default() };
        let grey = incident_grey(48_000.0, 7.0, &fx);
        let a = exposure_for_view(auto_exposure(Some(&desc)), Some(&desc), &fx, None, Some((grey, 0.18)));
        let ev = (0.18f32 / grey).log2();
        assert!((a.min_ev - (ev - 0.5)).abs() < 1e-5 && (a.max_ev - (ev + 0.5)).abs() < 1e-5, "{a:?} {ev}");
        // Grey card under the key lands on the target at the incident factor.
        assert!((grey * 2f32.powf(ev) - 0.18).abs() < 1e-5);
    }
}
