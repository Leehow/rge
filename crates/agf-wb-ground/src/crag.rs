//! Crag stamp descriptions and lift evaluation (moved from `agf-assets::terrain_gen`, WBC slice 2).
use crate::noise::{gradient_noise, smoothstep_f64 as smoothstep};

/// A crag stamp (`relief[].crag`, requested by compound plans): an elongated rock spur whose
/// core is a superellipse of half-length `radii_m[0]` along `ridge_deg` and half-width
/// `radii_m[1]` across it, lifted by `lift_m`. One side across the ridge (`cliff_side`, +1 is
/// the left of the ridge direction) falls off within `cliff_band_m` (a cliff), the other over
/// `slope_band_m`, as do both ends. An optional saddle lowers the ridge near one end for the
/// approach; `outcrop_m` adds ridged rock noise on the rim so walls and towers grow out of rock.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CragDesc {
    pub ridge_deg: f64,
    #[serde(default = "d_cliff_side")]
    pub cliff_side: f64,
    #[serde(default = "d_cliff_band")]
    pub cliff_band_m: f64,
    #[serde(default = "d_slope_band")]
    pub slope_band_m: f64,
    /// Optional cliff band for the opposite flank so both flanks drop as cliffs (spur crag).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flank_cliff_band_m: Option<f64>,
    /// Optional cliff band for the front nose (`u < 0`) so the spur prow is cliffed while `+u`
    /// connects back along a neck to higher ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_cliff_band_m: Option<f64>,
    /// Multi-octave angular+spatial warp of the crag outline (`0.0` = regular superellipse;
    /// `0.15..0.35` = irregular natural rock plan).
    #[serde(default)]
    pub plan_irregularity: f64,
    /// Ridged fracture relief across the crag faces and shoulders (m).
    #[serde(default)]
    pub crag_roughness_m: f64,
    /// Linear height tilt along the ridge axis (`+u` higher, `-u` lower) as a fraction of `lift`.
    #[serde(default)]
    pub ridge_tilt: f64,
    /// Crown of the top (fraction of the lift lost toward the core's rim).
    #[serde(default = "d_crown")]
    pub crown: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saddle: Option<SaddleDesc>,
    #[serde(default)]
    pub outcrop_m: f64,
    #[serde(default)]
    pub seed: u64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaddleDesc {
    /// Position along the ridge in units of the half-length (-1..1, beyond 1 is past the end).
    pub along: f64,
    pub depth_m: f64,
    pub width_m: f64,
}

fn d_cliff_side() -> f64 {
    1.0
}
fn d_cliff_band() -> f64 {
    4.0
}
fn d_slope_band() -> f64 {
    22.0
}
fn d_crown() -> f64 {
    0.12
}

/// Lift of a crag centred at `center` with core half extents `radii` and height `lift`.
pub fn crag_lift(c: &CragDesc, center: [f64; 2], radii: [f64; 2], lift: f64, x: f64, z: f64) -> f64 {
    let a = c.ridge_deg.to_radians();
    let (dx, dz) = (x - center[0], z - center[1]);
    let u = dx * a.cos() + dz * a.sin();
    let v = -dx * a.sin() + dz * a.cos();
    let (hu, hv) = (radii[0].max(1e-3), radii[1].max(1e-3));
    // Superellipse radius (p = 4: flat-sided spur with rounded ends).
    let mut r = ((u / hu).abs().powi(4) + (v / hv).abs().powi(4)).powf(0.25);
    if c.plan_irregularity > 0.0 {
        let ang = v.atan2(u);
        let w1 = gradient_noise(c.seed ^ 0xA11C, ang.cos() * 1.9 + 3.1, ang.sin() * 1.9 - 1.7);
        let w2 = gradient_noise(c.seed ^ 0xB22D, x * 0.032, z * 0.032);
        let w3 = gradient_noise(c.seed ^ 0xC33E, x * 0.078, z * 0.078);
        let warp = (0.50 * w1 + 0.35 * w2 + 0.15 * w3) * c.plan_irregularity;
        r = (r * (1.0 + warp)).max(0.0);
    }
    // Approximate metres outside the core along the nearer axis.
    let out = (r - 1.0).max(0.0) * if (u / hu).abs() > (v / hv).abs() { hu } else { hv };
    let band = if c.flank_cliff_band_m.is_some() || c.front_cliff_band_m.is_some() {
        let nu = u / hu;
        let nv = v / hv;
        let front_w = smoothstep(0.0, 0.7, -nu);
        let back_w = smoothstep(0.0, 0.7, nu);
        let cside_w = smoothstep(0.0, 0.6, nv * c.cliff_side);
        let oside_w = smoothstep(0.0, 0.6, -nv * c.cliff_side);
        let front_b = c.front_cliff_band_m.unwrap_or(c.slope_band_m);
        let flank_b = c.flank_cliff_band_m.unwrap_or(c.slope_band_m);
        let w_sum = (front_w + back_w + cside_w + oside_w).max(1e-6);
        ((front_w * front_b + back_w * c.slope_band_m + cside_w * c.cliff_band_m + oside_w * flank_b) / w_sum).max(0.1)
    } else {
        let cliff = v * c.cliff_side > 0.0 && (v / hv).abs() >= (u / hu).abs() * 0.8;
        if cliff { c.cliff_band_m } else { c.slope_band_m }.max(0.1)
    };
    let fall = 1.0 - smoothstep(0.0, band, out);
    let crown = 1.0 - c.crown * r.min(1.0).powi(2);
    let tilt = if c.ridge_tilt.abs() > 1e-9 {
        (1.0 + c.ridge_tilt * (u / hu).clamp(-1.1, 1.1)).max(0.15)
    } else {
        1.0
    };
    let mut h = lift * fall * crown * tilt;
    if let Some(s) = &c.saddle {
        let du = (u - s.along * hu) / s.width_m.max(0.1);
        h -= s.depth_m * (-du * du).exp() * fall;
    }
    if c.outcrop_m > 0.0 {
        // Ridged noise strongest on the rim band (core edge to a little outside).
        let rim = smoothstep(0.6, 0.95, r) * (1.0 - smoothstep(1.02, 1.0 + (band / hu.min(hv)).min(0.35), r));
        let n = 1.0 - gradient_noise(c.seed ^ 0xC2A6, x * 0.11, z * 0.11).abs();
        let n2 = 1.0 - gradient_noise(c.seed ^ 0x51DE, x * 0.31, z * 0.31).abs();
        h += c.outcrop_m * rim * (0.7 * n * n + 0.3 * n2 * n2 - 0.35);
    }
    if c.crag_roughness_m > 0.0 {
        // Fractured rock ribs and strata across the steep faces and outer rim (none far away).
        let face = smoothstep(0.55, 0.92, r) * (1.0 - smoothstep(band * 0.75, band * 1.15, out));
        let r1 = 1.0 - gradient_noise(c.seed ^ 0xF101, x * 0.065, z * 0.065).abs();
        let r2 = 1.0 - gradient_noise(c.seed ^ 0xF202, x * 0.17, z * 0.17).abs();
        let strata = ((h * 0.35).sin() * 0.5 + 0.5) * 0.45;
        h += c.crag_roughness_m * face * (0.55 * r1 * r1 + 0.30 * r2 * r2 + strata - 0.50);
    }
    h
}

#[cfg(test)]
mod crag_tests {
    use super::*;

    fn crag() -> CragDesc {
        CragDesc {
            ridge_deg: 30.0,
            cliff_side: 1.0,
            cliff_band_m: 3.0,
            slope_band_m: 20.0,
            flank_cliff_band_m: None,
            front_cliff_band_m: None,
            plan_irregularity: 0.0,
            crag_roughness_m: 0.0,
            ridge_tilt: 0.0,
            crown: 0.1,
            saddle: None,
            outcrop_m: 0.0,
            seed: 1,
        }
    }

    #[test]
    fn crag_is_elongated_with_one_cliff_side() {
        let c = crag();
        let a = 30f64.to_radians();
        let along = |t: f64| [t * a.cos(), t * a.sin()];
        let across = |t: f64| [-t * a.sin(), t * a.cos()];
        let h = |p: [f64; 2]| crag_lift(&c, [0.0, 0.0], [30.0, 12.0], 10.0, p[0], p[1]);
        assert!(h(along(25.0)) > 8.0, "still high along the ridge");
        assert!(h(across(25.0)) < 0.5, "cliff side drops within its band");
        assert!(h(across(-22.0)) > 3.0, "slope side falls gently");
        // Cliff: steeper than the slope side just outside the core.
        let cliff_grad = h(across(12.5)) - h(across(15.0));
        let slope_grad = h(across(-12.5)) - h(across(-15.0));
        assert!(cliff_grad > slope_grad * 3.0, "{cliff_grad} vs {slope_grad}");
    }

    #[test]
    fn spur_crag_cliffs_front_and_both_flanks_and_tilts_upward() {
        let mut c = crag();
        c.ridge_deg = 0.0;
        c.cliff_band_m = 6.0;
        c.flank_cliff_band_m = Some(6.0);
        c.front_cliff_band_m = Some(6.0);
        c.slope_band_m = 30.0;
        c.ridge_tilt = 0.30;
        c.plan_irregularity = 0.18;
        c.crag_roughness_m = 2.0;
        let h = |x: f64, z: f64| crag_lift(&c, [0.0, 0.0], [25.0, 18.0], 45.0, x, z);
        // Summit (+u) is significantly higher than prow (-u).
        assert!(h(18.0, 0.0) > h(-18.0, 0.0) + 12.0, "back {} vs front {}", h(18.0, 0.0), h(-18.0, 0.0));
        // Both flanks and front drop steeply within 15 m outside core, while back neck extends further.
        assert!(h(0.0, 32.0) < 3.0);
        assert!(h(0.0, -32.0) < 3.0);
        assert!(h(-39.0, 0.0) < 3.0);
        assert!(h(38.0, 0.0) > 10.0, "back neck connects to higher ground: {}", h(38.0, 0.0));
    }

    #[test]
    fn saddle_lowers_the_ridge_end() {
        let mut c = crag();
        let a = 30f64.to_radians();
        c.saddle = Some(SaddleDesc { along: 0.9, depth_m: 4.0, width_m: 6.0 });
        let p = [27.0 * a.cos(), 27.0 * a.sin()];
        let with = crag_lift(&c, [0.0, 0.0], [30.0, 12.0], 10.0, p[0], p[1]);
        c.saddle = None;
        let without = crag_lift(&c, [0.0, 0.0], [30.0, 12.0], 10.0, p[0], p[1]);
        assert!(without - with > 3.0);
    }
}
