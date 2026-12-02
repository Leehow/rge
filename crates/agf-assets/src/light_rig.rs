//! Light rig as data (docs/08 §8.3c "Light rig"): the key light is declared relative to a view
//! (a hero camera, or the main approach a player walks), and a solver turns it into the world
//! sun azimuth / elevation in the engine convention. Pure maths, no GPU.
//!
//! Engine convention (`agf_render::Environment`, `sky.sun_azimuth_deg`): the unit vector toward
//! the sun is `(-sin az * cos el, sin el, -cos az * cos el)`, so azimuth 0 = toward -Z and
//! 90 = toward -X.
//!
//! Rig convention (photographic): `key_azimuth_deg` is the angle of the key around the subject
//! seen from above, measured from the camera's back (0 = flat front light from behind the
//! camera, +90 = side light from camera-left, -90 = from camera-right, 180 = back light).
use serde::{Deserialize, Serialize};

/// Key-light placement relative to a view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightRigDesc {
    /// Key direction around the subject (degrees, + = camera-left, 0 = from behind the camera).
    #[serde(default = "default_key_azimuth")]
    pub key_azimuth_deg: f64,
    /// Key elevation above the horizon (degrees).
    #[serde(default = "default_key_elevation")]
    pub key_elevation_deg: f64,
    /// Key colour temperature (K); absent keeps the time-of-day preset's sun colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_cct_k: Option<f64>,
    /// Key (direct sun) illuminance in lux at normal incidence; absent keeps the preset's. The
    /// engine's radiance scale is lux / 10000 (Daylight preset 26000). With the sky fill fixed
    /// by the sky model, this is the knob the key-to-fill band is met with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_illuminance_lux: Option<f64>,
    /// Keep the subject in direct sun: the cloud field is shifted along the wind (as if the
    /// clouds had drifted on) until the sun ray at the subject and around it clears the layer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subject_in_sun: bool,
    /// Radius (m) around the subject that must be in sun with `subject_in_sun` (default 25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_radius_m: Option<f64>,
    /// Declared key-to-fill band ((key + fill) / fill on the grey ball, neutral vertical
    /// surface) checked by the lighting lint; absent uses the lint's daylight default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_to_fill: Option<[f64; 2]>,
}

fn default_key_azimuth() -> f64 {
    45.0
}
fn default_key_elevation() -> f64 {
    37.0
}

impl Default for LightRigDesc {
    fn default() -> Self {
        Self { key_azimuth_deg: default_key_azimuth(), key_elevation_deg: default_key_elevation(), key_cct_k: None, key_illuminance_lux: None, subject_in_sun: false, subject_radius_m: None, key_to_fill: None }
    }
}

/// World-level rig (`sky.light_rig`): the world sun is solved against one view, either a named
/// camera of the world file (hero/player view) or the main approach of a playable world (a
/// player walking `approach[0] -> approach[1]`, e.g. the road to the gate, looking along it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldLightRigDesc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// `[[x, z], [x, z]]` world metres: approach start and end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach: Option<[[f64; 2]; 2]>,
    #[serde(flatten)]
    pub rig: LightRigDesc,
}

/// Lighting lint thresholds (`examples/lighting/daylight.lint.json`; the maintained table is
/// docs/09 §7.5). Checked by `agf scene-gate --calibrate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightingLint {
    #[serde(default, rename = "_note", skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Grey-ball lit side at the tonemapper input (scene-referred after exposure).
    pub grey_target: f32,
    /// Allowed |log2(lit / grey_target)| (EV).
    pub grey_tolerance_ev: f32,
    /// Default key-to-fill band when the shot's light rig declares none.
    pub key_to_fill: [f32; 2],
    /// Grey-ball shadow side must stay above this (tonemapper input).
    pub shadow_floor: f32,
    /// Graded frame, display-linear luminance.
    pub frame_median: [f32; 2],
    pub frame_p5_min: f32,
    /// Share of pixels below `black_level` (display-linear).
    pub black_share_max: f32,
    pub black_level: f32,
    /// Graded opt-in bedrock rock-slot albedo, linear luminance, before crack
    /// darkening and lighting. `agf scene-gate` writes `rock_albedo` from this
    /// band whenever bedrock is on. A mean outside the band fails the check.
    pub rock_mean_luminance: [f32; 2],
}

/// Solved sun in the engine convention.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolvedSun {
    pub azimuth_deg: f64,
    pub elevation_deg: f64,
}

impl SolvedSun {
    /// Unit vector toward the sun.
    pub fn toward(&self) -> [f64; 3] {
        let (a, e) = (self.azimuth_deg.to_radians(), self.elevation_deg.to_radians());
        [-a.sin() * e.cos(), e.sin(), -a.cos() * e.cos()]
    }
}

fn horizontal(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    let (x, z) = (to[0] - from[0], to[1] - from[1]);
    let l = (x * x + z * z).sqrt();
    (l > 1e-6).then(|| [x / l, z / l])
}

/// Sun for a view looking from `eye` toward `target` (xz used; a vertical view has no answer).
pub fn solve(eye_xz: [f64; 2], target_xz: [f64; 2], rig: &LightRigDesc) -> Option<SolvedSun> {
    let f = horizontal(eye_xz, target_xz)?;
    // Camera-left for a forward (x, z) in the right-handed, y-up world: (f.z, -f.x).
    let left = [f[1], -f[0]];
    let a = rig.key_azimuth_deg.to_radians();
    let l = [a.cos() * -f[0] + a.sin() * left[0], a.cos() * -f[1] + a.sin() * left[1]];
    let az = (-l[0]).atan2(-l[1]).to_degrees().rem_euclid(360.0);
    Some(SolvedSun { azimuth_deg: az, elevation_deg: rig.key_elevation_deg.clamp(-89.0, 89.0) })
}

/// Inverse of [`solve`]: where a given sun sits in rig terms for this view
/// (`(key_azimuth_deg, key_elevation_deg)`, azimuth in (-180, 180]).
pub fn describe(eye_xz: [f64; 2], target_xz: [f64; 2], sun: SolvedSun) -> Option<(f64, f64)> {
    let f = horizontal(eye_xz, target_xz)?;
    let left = [f[1], -f[0]];
    let t = sun.toward();
    let (back, side) = (-(t[0] * f[0] + t[2] * f[1]), t[0] * left[0] + t[2] * left[1]);
    Some((side.atan2(back).to_degrees(), sun.elevation_deg))
}

/// Linear-sRGB colour of a black body at `kelvin` (Kim et al. 2002 Planckian locus fit,
/// 1667-25000 K), normalised to luminance 1.
pub fn cct_to_linear_rgb(kelvin: f64) -> [f32; 3] {
    let t = kelvin.clamp(1667.0, 25000.0);
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.2661239e9 / t3 - 0.2343589e6 / t2 + 0.8776956e3 / t + 0.179910
    } else {
        -3.0258469e9 / t3 + 2.1070379e6 / t2 + 0.2226347e3 / t + 0.240390
    };
    let y = if t <= 2222.0 {
        -1.1063814 * x * x * x - 1.34811020 * x * x + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x * x * x - 1.37418593 * x * x + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x * x * x - 5.87338670 * x * x + 3.75112997 * x - 0.37001483
    };
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    let r = 3.2404542 * cx - 1.5371385 - 0.4985314 * cz;
    let g = -0.9692660 * cx + 1.8760108 + 0.0415560 * cz;
    let b = 0.0556434 * cx - 0.2040259 + 1.0572252 * cz;
    let rgb = [r.max(0.0), g.max(0.0), b.max(0.0)];
    let lum = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    rgb.map(|c| (c / lum.max(1e-9)) as f32)
}

/// Correlated colour temperature (K) of a linear-sRGB colour (McCamy 1992 via CIE xy).
pub fn linear_rgb_to_cct(rgb: [f64; 3]) -> Option<f64> {
    let [r, g, b] = rgb;
    let xx = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let yy = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let zz = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;
    let s = xx + yy + zz;
    if s <= 1e-9 {
        return None;
    }
    let (x, y) = (xx / s, yy / s);
    let n = (x - 0.3320) / (0.1858 - y);
    Some(449.0 * n * n * n + 3525.0 * n * n + 6823.3 * n + 5520.33)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(a: f64, e: f64) -> LightRigDesc {
        LightRigDesc { key_azimuth_deg: a, key_elevation_deg: e, ..Default::default() }
    }

    #[test]
    fn front_light_puts_the_sun_behind_the_camera() {
        // Looking toward -Z: a flat front light comes from +Z, i.e. sun azimuth 180.
        let s = solve([0.0, 0.0], [0.0, -10.0], &rig(0.0, 40.0)).unwrap();
        assert!((s.azimuth_deg - 180.0).abs() < 1e-9, "{s:?}");
        let t = s.toward();
        assert!(t[2] > 0.7 && t[1] > 0.6);
    }

    #[test]
    fn camera_left_is_left_on_screen() {
        // Looking toward -Z, screen-left is -X: a side key from camera-left sits at -X,
        // azimuth 90 (toward -X).
        let s = solve([0.0, 0.0], [0.0, -10.0], &rig(90.0, 30.0)).unwrap();
        assert!((s.azimuth_deg - 90.0).abs() < 1e-9, "{s:?}");
        let s = solve([0.0, 0.0], [0.0, -10.0], &rig(-90.0, 30.0)).unwrap();
        assert!((s.azimuth_deg - 270.0).abs() < 1e-9, "{s:?}");
    }

    #[test]
    fn solve_and_describe_round_trip_for_any_view() {
        for (eye, target) in [([50.0, 42.0], [32.0, -14.0]), ([3.0, -7.0], [-40.0, 2.0]), ([0.0, 0.0], [1.0, 1.0])] {
            for a in [-150.0, -45.0, 0.0, 30.0, 45.0, 120.0] {
                let s = solve(eye, target, &rig(a, 37.0)).unwrap();
                let (ra, re) = describe(eye, target, s).unwrap();
                assert!((ra - a).abs() < 1e-9 && (re - 37.0).abs() < 1e-12, "{a} -> {ra}");
            }
        }
        assert!(solve([1.0, 1.0], [1.0, 1.0], &LightRigDesc::default()).is_none());
    }

    #[test]
    fn hero_castle_v1_sun_was_a_back_light() {
        // concept-match v1: sky.sun_azimuth_deg 80 against the hero_castle camera.
        let (a, _) = describe([50.0, 42.0], [32.0, -14.0], SolvedSun { azimuth_deg: 80.0, elevation_deg: 34.0 }).unwrap();
        assert!(a > 100.0, "v1 key at {a} deg: behind the subject");
        let s = solve([50.0, 42.0], [32.0, -14.0], &LightRigDesc::default()).unwrap();
        assert!((s.azimuth_deg - 152.8).abs() < 0.5, "{s:?}");
    }

    #[test]
    fn colour_temperature_round_trips_and_warm_is_red() {
        for k in [3000.0, 4500.0, 5500.0, 6500.0, 9000.0] {
            let c = cct_to_linear_rgb(k);
            let back = linear_rgb_to_cct(c.map(f64::from)).unwrap();
            assert!((back - k).abs() / k < 0.03, "{k} -> {back}");
        }
        let warm = cct_to_linear_rgb(4800.0);
        assert!(warm[0] > warm[1] && warm[1] > warm[2]);
        let d65 = cct_to_linear_rgb(6504.0);
        assert!(d65.iter().all(|c| (c - 1.0).abs() < 0.05), "{d65:?}");
    }

    #[test]
    fn world_rig_parses_with_flattened_key() {
        let w: WorldLightRigDesc =
            serde_json::from_str(r#"{"camera": "hero_castle", "key_azimuth_deg": 45, "key_cct_k": 5200}"#).unwrap();
        assert_eq!(w.camera.as_deref(), Some("hero_castle"));
        assert_eq!(w.rig.key_elevation_deg, 37.0);
        assert_eq!(w.rig.key_cct_k, Some(5200.0));
    }
}
