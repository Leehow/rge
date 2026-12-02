//! OKLab / OKLCH colour math, 12-step ramps and contrast helpers for the UI kit theme generator.
//!
//! Pure functions, no dependencies. sRGB values are gamma-encoded 0..=1.

use crate::schema::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f32,
    pub c: f32,
    /// Hue in degrees 0..360.
    pub h: f32,
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn to_oklch(c: Color) -> Oklch {
    let r = srgb_to_linear(c.r);
    let g = srgb_to_linear(c.g);
    let b = srgb_to_linear(c.b);
    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l_, m_, s_) = (l.cbrt(), m.cbrt(), s.cbrt());
    let ok_l = 0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_;
    let ok_a = 1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_;
    let ok_b = 0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_;
    let c = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let mut h = ok_b.atan2(ok_a).to_degrees();
    if h < 0. {
        h += 360.;
    }
    Oklch { l: ok_l, c, h }
}

/// Returns linear-ish unclamped sRGB (gamma encoded) so callers can test gamut.
fn oklch_to_srgb_unclamped(o: Oklch) -> [f32; 3] {
    let hr = o.h.to_radians();
    let a = o.c * hr.cos();
    let b = o.c * hr.sin();
    let l_ = o.l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = o.l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = o.l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l, m, s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s;
    let g = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s;
    let bb = -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s;
    [r, g, bb]
}

fn in_gamut(lin: [f32; 3]) -> bool {
    lin.iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v))
}

/// Convert to sRGB, reducing chroma until the colour fits the gamut (keeps lightness and hue).
pub fn from_oklch(o: Oklch) -> Color {
    let mut o = Oklch {
        l: o.l.clamp(0., 1.),
        c: o.c.max(0.),
        h: o.h,
    };
    let mut lin = oklch_to_srgb_unclamped(o);
    let mut guard = 0;
    while !in_gamut(lin) && guard < 40 {
        o.c *= 0.92;
        lin = oklch_to_srgb_unclamped(o);
        guard += 1;
    }
    Color::rgba(
        linear_to_srgb(lin[0].clamp(0., 1.)),
        linear_to_srgb(lin[1].clamp(0., 1.)),
        linear_to_srgb(lin[2].clamp(0., 1.)),
        1.,
    )
}

pub fn hex(c: Color) -> String {
    let q = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    if c.a >= 0.999 {
        format!("#{:02x}{:02x}{:02x}", q(c.r), q(c.g), q(c.b))
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", q(c.r), q(c.g), q(c.b), q(c.a))
    }
}

/// WCAG 2.x contrast ratio (1..21).
pub fn contrast(fg: Color, bg: Color) -> f32 {
    fg.contrast_ratio(bg)
}

/// Lightness targets for the 12 steps (Radix usage convention):
/// 1-2 app/subtle backgrounds, 3-5 component backgrounds (normal/hover/active),
/// 6-8 borders, 9-10 solid fills, 11-12 text.
const LIGHT_L: [f32; 12] = [
    0.985, 0.965, 0.935, 0.905, 0.875, 0.835, 0.775, 0.700, 0.0, 0.0, 0.470, 0.255,
];
const DARK_L: [f32; 12] = [
    0.165, 0.195, 0.235, 0.265, 0.295, 0.335, 0.395, 0.475, 0.0, 0.0, 0.820, 0.945,
];
/// Relative chroma per step (scaled by the seed chroma).
const LIGHT_C: [f32; 12] = [
    0.12, 0.22, 0.38, 0.50, 0.60, 0.68, 0.78, 0.92, 1.0, 1.0, 0.95, 0.55,
];
const DARK_C: [f32; 12] = [
    0.25, 0.32, 0.45, 0.55, 0.62, 0.70, 0.78, 0.90, 1.0, 1.0, 0.80, 0.30,
];

/// Generate a 12-step ramp around `seed` (step 9 is the seed itself, step 10 its hover).
/// `hue_drift` rotates the hue of the light end vs. the dark end (degrees), which keeps
/// paper-like neutrals warm in highlights and deep ink in shadows.
pub fn ramp(seed: Color, dark: bool, hue_drift: f32) -> [Color; 12] {
    let s = to_oklch(seed);
    let (ls, cs) = if dark { (DARK_L, DARK_C) } else { (LIGHT_L, LIGHT_C) };
    let mut out = [Color::BLACK; 12];
    for i in 0..12 {
        let t = i as f32 / 11.;
        let h = s.h + hue_drift * (0.5 - t);
        let (l, c) = match i {
            8 => {
                let l = if dark { s.l.clamp(0.52, 0.80) } else { s.l.clamp(0.36, 0.72) };
                (l, s.c)
            }
            9 => {
                let base = if dark { s.l.clamp(0.52, 0.80) } else { s.l.clamp(0.36, 0.72) };
                let l = if dark { base + 0.05 } else { base - 0.05 };
                (l, s.c * 1.02)
            }
            _ => (ls[i], s.c * cs[i]),
        };
        out[i] = from_oklch(Oklch { l, c, h });
    }
    out
}

/// Push `fg` lighter/darker (in OKLCH lightness) until it reaches `min` contrast against `bg`.
pub fn ensure_contrast(fg: Color, bg: Color, min: f32) -> Color {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let bg_l = to_oklch(bg).l;
    let mut o = to_oklch(fg);
    let dir = if bg_l > 0.6 { -1. } else { 1. };
    for _ in 0..60 {
        o.l = (o.l + dir * 0.012).clamp(0., 1.);
        let c = from_oklch(o);
        if contrast(c, bg) >= min {
            return Color { a: fg.a, ..c };
        }
    }
    let c = from_oklch(o);
    Color { a: fg.a, ..c }
}

/// Pick white-ish or near-black text for a solid fill.
pub fn on_color(fill: Color, light: Color, dark: Color) -> Color {
    if contrast(light, fill) >= contrast(dark, fill) {
        light
    } else {
        dark
    }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    a.lerp(b, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_round_trip() {
        for s in ["#9c2a1f", "#e9dcc0", "#3b5bdb", "#101010", "#ffffff"] {
            let c = Color::parse(s).unwrap();
            let back = from_oklch(to_oklch(c));
            assert!((c.r - back.r).abs() < 0.01, "{s}");
            assert!((c.g - back.g).abs() < 0.01, "{s}");
            assert!((c.b - back.b).abs() < 0.01, "{s}");
        }
    }

    #[test]
    fn ramp_is_monotonic() {
        let r = ramp(Color::parse("#3b5bdb").unwrap(), false, 0.);
        for i in 0..7 {
            assert!(r[i].luminance() >= r[i + 1].luminance(), "step {i}");
        }
        assert!(r[10].luminance() > r[11].luminance());
        let d = ramp(Color::parse("#3b5bdb").unwrap(), true, 0.);
        for i in 0..7 {
            assert!(d[i].luminance() <= d[i + 1].luminance(), "dark step {i}");
        }
    }

    #[test]
    fn contrast_is_enforced() {
        let bg = Color::parse("#f3ead6").unwrap();
        let fg = Color::parse("#b0a080").unwrap();
        let fixed = ensure_contrast(fg, bg, 4.5);
        assert!(contrast(fixed, bg) >= 4.5);
    }
}
