//! Theme generation: built-in packs + seeds → semantic colour roles, scales and the kit's style classes.
//!
//! Output is an ordinary [`Theme`] (tokens / classes / class_states / class_layers), so the renderer,
//! layout and the retained-UI work in PERF_DESIGN_v2 §3.8 do not need to know the kit exists.

use super::color::{self, Oklch};
use crate::schema::{Color, PaintLayer, StateStyles, StylePatch, Theme};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Theme generator input. Every field is optional; missing fields come from the pack.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeSpec {
    /// Pack name: `parchment`, `ink-dark`, `clean-light`, `hud-sci`.
    #[serde(default)]
    pub base: Option<String>,
    /// `light` | `dark`.
    #[serde(default)]
    pub mode: Option<String>,
    /// Seed colours by ramp name: `neutral`, `accent`, `danger`, `warning`, `success`, `info`.
    #[serde(default)]
    pub seeds: BTreeMap<String, String>,
    /// `compact` | `comfortable` | `spacious`.
    #[serde(default)]
    pub density: Option<String>,
    /// `sharp` | `soft` | `round`.
    #[serde(default)]
    pub radius: Option<String>,
    /// `standard` | `high`.
    #[serde(default)]
    pub contrast: Option<String>,
}

pub const PACKS: &[&str] = &["parchment", "ink-dark", "clean-light", "hud-sci"];

#[derive(Clone, Debug)]
struct Pack {
    name: &'static str,
    dark: bool,
    neutral: &'static str,
    accent: &'static str,
    danger: &'static str,
    warning: &'static str,
    success: &'static str,
    info: &'static str,
    neutral_hue_drift: f32,
    radius: &'static str,
    display_stack: &'static [&'static str],
    body_stack: &'static [&'static str],
    display_weight: u16,
    /// Top bar / bottom bar use an inverted (dark) chrome, like a leather/walnut frame.
    dark_chrome: bool,
    /// Draw inner rule + corner ornaments on framed panels.
    ornate: bool,
    /// Gradient sheen on surfaces (paper / metal), 0 = flat.
    sheen: f32,
}

const SERIF_STACK: &[&str] = &[
    "Noto Serif SC",
    "Noto Serif CJK SC",
    "Source Han Serif SC",
    "Songti SC",
    "STSong",
    "SimSun",
];
const SANS_STACK: &[&str] = &[
    "Noto Sans SC",
    "Noto Sans CJK SC",
    "Source Han Sans SC",
    "PingFang SC",
    "Microsoft YaHei",
    "Hiragino Sans GB",
];

fn pack(name: &str) -> Result<Pack> {
    Ok(match name {
        "parchment" => Pack {
            name: "parchment",
            dark: false,
            neutral: "#b59a68",
            accent: "#9e2b20",
            danger: "#8c1d2c",
            warning: "#a87212",
            success: "#58692c",
            info: "#2f4d70",
            neutral_hue_drift: 10.,
            radius: "sharp",
            display_stack: SERIF_STACK,
            body_stack: SERIF_STACK,
            display_weight: 700,
            dark_chrome: true,
            ornate: true,
            sheen: 0.035,
        },
        "ink-dark" => Pack {
            name: "ink-dark",
            dark: true,
            neutral: "#6e665c",
            accent: "#c9a24a",
            danger: "#c4473a",
            warning: "#d0952c",
            success: "#7d9a4e",
            info: "#5d8fbf",
            neutral_hue_drift: 6.,
            radius: "sharp",
            display_stack: SERIF_STACK,
            body_stack: SANS_STACK,
            display_weight: 700,
            dark_chrome: false,
            ornate: true,
            sheen: 0.02,
        },
        "clean-light" => Pack {
            name: "clean-light",
            dark: false,
            neutral: "#64748b",
            accent: "#3456d1",
            danger: "#d0393b",
            warning: "#c27c0e",
            success: "#2f8a4c",
            info: "#2a7fb8",
            neutral_hue_drift: 0.,
            radius: "soft",
            display_stack: SANS_STACK,
            body_stack: SANS_STACK,
            display_weight: 600,
            dark_chrome: false,
            ornate: false,
            sheen: 0.,
        },
        "hud-sci" => Pack {
            name: "hud-sci",
            dark: true,
            neutral: "#4b6474",
            accent: "#22c7d8",
            danger: "#ef4f5f",
            warning: "#f0a830",
            success: "#3fcf8e",
            info: "#5aa7ff",
            neutral_hue_drift: 0.,
            radius: "sharp",
            display_stack: SANS_STACK,
            body_stack: SANS_STACK,
            display_weight: 700,
            dark_chrome: false,
            ornate: false,
            sheen: 0.025,
        },
        other => bail!(
            "unknown kit theme pack `{other}` (available: {})",
            PACKS.join(", ")
        ),
    })
}

/// Spacing scale: name → multiples of 4 px.
pub const SPACE_STEPS: &[(&str, f32)] = &[
    ("0", 0.),
    ("0.5", 2.),
    ("1", 4.),
    ("1.5", 6.),
    ("2", 8.),
    ("3", 12.),
    ("4", 16.),
    ("5", 20.),
    ("6", 24.),
    ("8", 32.),
    ("10", 40.),
    ("12", 48.),
    ("16", 64.),
];

/// Type scale: name → (font size, line height).
pub const TEXT_STEPS: &[(&str, f32, f32)] = &[
    ("xs", 12., 17.),
    ("sm", 13., 19.),
    ("base", 14., 21.),
    ("lg", 16., 24.),
    ("xl", 19., 27.),
    ("2xl", 23., 31.),
    ("3xl", 29., 37.),
];

fn radius_scale(style: &str) -> [(&'static str, f32); 6] {
    match style {
        "round" => [("none", 0.), ("sm", 6.), ("md", 10.), ("lg", 14.), ("xl", 20.), ("full", 999.)],
        "soft" => [("none", 0.), ("sm", 4.), ("md", 6.), ("lg", 8.), ("xl", 12.), ("full", 999.)],
        _ => [("none", 0.), ("sm", 2.), ("md", 3.), ("lg", 4.), ("xl", 6.), ("full", 999.)],
    }
}

/// Computed design values used to build classes (all logical px).
#[derive(Clone, Debug)]
pub struct Scales {
    pub space: BTreeMap<String, f32>,
    pub text: BTreeMap<String, (f32, f32)>,
    pub radius: BTreeMap<String, f32>,
    pub size: BTreeMap<String, f32>,
    pub density: f32,
}

impl Scales {
    fn new(density: &str, radius: &str) -> Self {
        let d = match density {
            "compact" => 0.75,
            "spacious" => 1.25,
            _ => 1.0,
        };
        let space = SPACE_STEPS
            .iter()
            .map(|(k, v)| ((*k).to_string(), (v * d).round()))
            .collect();
        let text = TEXT_STEPS
            .iter()
            .map(|(k, s, l)| ((*k).to_string(), (*s, *l)))
            .collect();
        let radius = radius_scale(radius)
            .iter()
            .map(|(k, v)| ((*k).to_string(), *v))
            .collect();
        let size = [("sm", 28.), ("md", 34.), ("lg", 40.)]
            .iter()
            .map(|(k, v)| ((*k).to_string(), (v * (0.85 + 0.15 * d)).round()))
            .collect();
        Self {
            space,
            text,
            radius,
            size,
            density: d,
        }
    }
    pub fn sp(&self, k: &str) -> f32 {
        self.space.get(k).copied().unwrap_or(0.)
    }
    pub fn fs(&self, k: &str) -> f32 {
        self.text.get(k).map(|v| v.0).unwrap_or(14.)
    }
    pub fn lh(&self, k: &str) -> f32 {
        self.text.get(k).map(|v| v.1).unwrap_or(21.)
    }
    pub fn r(&self, k: &str) -> f32 {
        self.radius.get(k).copied().unwrap_or(0.)
    }
    pub fn size(&self, k: &str) -> f32 {
        self.size.get(k).copied().unwrap_or(34.)
    }
}

/// Generate a complete kit theme.
pub fn generate(spec: &ThemeSpec) -> Result<Theme> {
    let p = pack(spec.base.as_deref().unwrap_or("clean-light"))?;
    let dark = match spec.mode.as_deref() {
        Some("dark") => true,
        Some("light") => false,
        _ => p.dark,
    };
    let seed = |k: &str, d: &str| -> Result<Color> {
        let s = spec.seeds.get(k).map(String::as_str).unwrap_or(d);
        Color::parse(s).with_context(|| format!("invalid seed colour for `{k}`"))
    };
    let neutral = seed("neutral", p.neutral)?;
    let ramps: Vec<(&str, [Color; 12])> = vec![
        ("neutral", color::ramp(neutral, dark, p.neutral_hue_drift)),
        ("accent", color::ramp(seed("accent", p.accent)?, dark, 0.)),
        ("danger", color::ramp(seed("danger", p.danger)?, dark, 0.)),
        ("warning", color::ramp(seed("warning", p.warning)?, dark, 0.)),
        ("success", color::ramp(seed("success", p.success)?, dark, 0.)),
        ("info", color::ramp(seed("info", p.info)?, dark, 0.)),
    ];
    let high = spec.contrast.as_deref() == Some("high");
    let scales = Scales::new(
        spec.density.as_deref().unwrap_or("comfortable"),
        spec.radius.as_deref().unwrap_or(p.radius),
    );

    let mut tokens: BTreeMap<String, Value> = BTreeMap::new();
    for (name, r) in &ramps {
        for (i, c) in r.iter().enumerate() {
            tokens.insert(format!("{name}.{}", i + 1), Value::String(color::hex(*c)));
        }
    }
    let roles = roles(&p, &ramps, dark, high);
    for (k, c) in &roles {
        tokens.insert(k.clone(), Value::String(color::hex(*c)));
    }
    // Legacy engine tokens (built-in tooltip + BBCode colours) follow the kit roles, so hover tips
    // and rich text match the theme instead of the engine's hard-coded dark/gold defaults.
    for (legacy, role) in [
        ("tooltip_bg", "surface.overlay"),
        ("tooltip_bg_to", "surface.overlay"),
        ("tooltip_border", "border.default"),
        ("tooltip_text", "text.primary"),
        ("bb_gold", "warning.text"),
        ("bb_red", "danger.text"),
        ("bb_green", "success.text"),
        ("bb_muted", "text.muted"),
    ] {
        if let Some(c) = roles.get(role) {
            tokens.insert(legacy.into(), Value::String(color::hex(*c)));
        }
    }
    for (k, v) in &scales.space {
        tokens.insert(format!("space.{k}"), json!(v));
    }
    for (k, (s, l)) in &scales.text {
        tokens.insert(format!("text.{k}"), json!(s));
        tokens.insert(format!("text.{k}.line"), json!(l));
    }
    for (k, v) in &scales.radius {
        tokens.insert(format!("radius.{k}"), json!(v));
    }
    for (k, v) in &scales.size {
        tokens.insert(format!("size.{k}"), json!(v));
    }
    for i in 0..=4 {
        tokens.insert(format!("elev.{i}"), elevation(i, &roles, dark));
    }
    tokens.insert("motion.fast".into(), json!(90));
    tokens.insert("motion.base".into(), json!(160));
    tokens.insert("motion.slow".into(), json!(260));
    tokens.insert("kit.pack".into(), json!(p.name));
    tokens.insert("kit.mode".into(), json!(if dark { "dark" } else { "light" }));

    let mut theme = Theme {
        name: format!("kit:{}{}", p.name, if dark != p.dark { if dark { "/dark" } else { "/light" } } else { "" }),
        default_font: Some(FONT_BODY.into()),
        tokens,
        ..Theme::default()
    };
    theme.font_stacks.insert(
        FONT_DISPLAY.into(),
        p.display_stack.iter().map(|s| (*s).to_string()).collect(),
    );
    theme.font_stacks.insert(
        FONT_BODY.into(),
        p.body_stack.iter().map(|s| (*s).to_string()).collect(),
    );
    super::classes::install(&mut theme, &ClassCtx {
        scales: &scales,
        roles: &roles,
        dark,
        dark_chrome: p.dark_chrome,
        ornate: p.ornate,
        sheen: p.sheen,
        display_weight: p.display_weight,
        medium_weight: if p.body_stack == SERIF_STACK { 400 } else { 500 },
    })?;
    Ok(theme)
}

pub const FONT_DISPLAY: &str = "kit-display";
pub const FONT_BODY: &str = "kit-body";

pub struct ClassCtx<'a> {
    pub scales: &'a Scales,
    pub roles: &'a BTreeMap<String, Color>,
    pub dark: bool,
    pub dark_chrome: bool,
    pub ornate: bool,
    pub sheen: f32,
    pub display_weight: u16,
    /// 500 where the body face has a medium cut (sans packs); serif CJK faces usually ship only
    /// 400/700, and asking for 500 silently falls back to another family.
    pub medium_weight: u16,
}

impl ClassCtx<'_> {
    pub fn c(&self, role: &str) -> Color {
        self.roles.get(role).copied().unwrap_or(Color::TRANSPARENT)
    }
}

fn elevation(level: u8, roles: &BTreeMap<String, Color>, dark: bool) -> Value {
    let base = roles.get("shadow").copied().unwrap_or(Color::BLACK);
    let (y, blur, a) = match level {
        0 => (0., 0., 0.),
        1 => (1., 3., 0.18),
        2 => (2., 8., 0.20),
        3 => (6., 18., 0.24),
        _ => (12., 32., 0.30),
    };
    let a = if dark { (a * 2.0_f32).min(0.6) } else { a };
    json!({ "color": color::hex(base.with_alpha(a)), "offset": [0., y], "blur": blur, "spread": 0. })
}

fn roles(p: &Pack, ramps: &[(&str, [Color; 12])], dark: bool, high: bool) -> BTreeMap<String, Color> {
    let r = |name: &str| ramps.iter().find(|(n, _)| *n == name).map(|(_, r)| *r).unwrap();
    let n = r("neutral");
    let a = r("accent");
    let mut m: BTreeMap<String, Color> = BTreeMap::new();
    let mut put = |k: &str, c: Color| {
        m.insert(k.to_string(), c);
    };

    // Surfaces (index = step - 1)
    let (canvas, base, raised, sunken, overlay) = if dark {
        (n[0], n[1], n[2], n[0], n[3])
    } else {
        (n[3], n[1], n[0], n[2], n[0])
    };
    put("surface.canvas", canvas);
    put("surface.base", base);
    put("surface.raised", raised);
    put("surface.sunken", sunken);
    put("surface.overlay", overlay);
    put("surface.hover", if dark { n[3] } else { n[2] });
    put("surface.selected", if dark { a[2] } else { a[1] });

    put("border.subtle", n[4]);
    put("border.default", n[6]);
    put("border.strong", n[7]);

    // Text, verified against every surface.
    let surfaces = [canvas, base, raised, sunken, overlay];
    let min_primary = if high { 10. } else { 7. };
    let min_secondary = if high { 7. } else { 4.5 };
    let min_muted = if high { 4.5 } else { 3.2 };
    let fit = |mut c: Color, min: f32| {
        for s in surfaces {
            c = color::ensure_contrast(c, s, min);
        }
        c
    };
    let text_primary = fit(n[11], min_primary);
    let text_secondary = fit(color::mix(n[10], n[11], 0.25), min_secondary);
    let text_muted = fit(color::mix(n[9], n[10], 0.5), min_muted);
    put("text.primary", text_primary);
    put("text.secondary", text_secondary);
    put("text.muted", text_muted);
    put("text.disabled", n[7]);

    // Solid fills: on-colour must reach 4.5.
    let light_ink = if dark { n[11] } else { n[0] };
    let dark_ink = if dark { n[0] } else { n[11] };
    let white = Color::parse("#fffaf2").unwrap();
    let ink = Color::parse("#14110d").unwrap();
    for name in ["accent", "danger", "warning", "success", "info"] {
        let ramp = r(name);
        let mut solid = ramp[8];
        let mut on = color::on_color(solid, if dark { white } else { light_ink.lerp(white, 0.6) }, ink);
        if color::contrast(on, solid) < 4.5 {
            // Darken / lighten the solid until text fits.
            let mut o = color::to_oklch(solid);
            let towards_dark = color::contrast(white, solid) >= color::contrast(ink, solid);
            for _ in 0..40 {
                o.l += if towards_dark { -0.01 } else { 0.01 };
                solid = color::from_oklch(Oklch { ..o });
                on = color::on_color(solid, white, ink);
                if color::contrast(on, solid) >= 4.5 {
                    break;
                }
            }
        }
        let hover = color::from_oklch({
            let mut o = color::to_oklch(solid);
            o.l += if dark { 0.05 } else { -0.05 };
            o
        });
        put(&format!("{name}.subtle"), if dark { ramp[2] } else { ramp[1] });
        put(&format!("{name}.default"), if dark { ramp[3] } else { ramp[2] });
        put(&format!("{name}.border"), ramp[6]);
        put(&format!("{name}.solid"), solid);
        put(&format!("{name}.solid_hover"), hover);
        put(&format!("{name}.text"), fit(ramp[10], min_secondary));
        put(&format!("text.on_{name}"), on);
    }
    let _ = dark_ink;

    put("focus.ring", a[7]);
    put("highlight", a[8].with_alpha(0.35));
    put("scrim", Color::rgba(0.04, 0.03, 0.02, 0.5));
    put("shadow", if dark { Color::BLACK } else { n[11].lerp(Color::BLACK, 0.4) });

    // Chrome (top bar, bottom bar, frames).
    if p.dark_chrome && !dark {
        let walnut = color::from_oklch({
            let mut o = color::to_oklch(n[11]);
            o.l = 0.24;
            o.c = (o.c * 1.2).min(0.04);
            o
        });
        let walnut_hi = color::from_oklch({
            let mut o = color::to_oklch(walnut);
            o.l += 0.06;
            o
        });
        put("chrome.bg", walnut);
        put("chrome.raised", walnut_hi);
        put("chrome.border", color::mix(walnut_hi, a[8], 0.25));
        put("chrome.text", n[1]);
        put("chrome.muted", color::ensure_contrast(n[6], walnut, 4.0));
        put("chrome.accent", color::ensure_contrast(r("warning")[6], walnut, 4.5));
    } else {
        let bg = if dark { n[1] } else { n[0] };
        put("chrome.bg", bg);
        put("chrome.raised", if dark { n[2] } else { n[1] });
        put("chrome.border", n[5]);
        put("chrome.text", text_primary);
        put("chrome.muted", text_muted);
        put("chrome.accent", fit(a[10], min_secondary));
    }
    m
}

/// Make sure `PaintLayer`/`StylePatch` JSON built in code is valid — used by classes.rs.
pub fn patch(v: Value) -> StylePatch {
    serde_json::from_value(v).expect("kit class JSON must match StylePatch")
}
pub fn states(v: Value) -> StateStyles {
    serde_json::from_value(v).expect("kit state JSON must match StateStyles")
}
pub fn layers(v: Value) -> Vec<PaintLayer> {
    serde_json::from_value(v).expect("kit layer JSON must match PaintLayer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_packs_meet_contrast() {
        for name in PACKS {
            for mode in ["light", "dark"] {
                let spec = ThemeSpec {
                    base: Some((*name).into()),
                    mode: Some(mode.into()),
                    ..Default::default()
                };
                let t = generate(&spec).unwrap();
                let col = |k: &str| Color::parse(t.tokens[k].as_str().unwrap()).unwrap();
                for s in ["surface.canvas", "surface.base", "surface.raised", "surface.sunken", "surface.overlay"] {
                    assert!(col("text.primary").contrast_ratio(col(s)) >= 7.0, "{name}/{mode} primary on {s}");
                    assert!(col("text.secondary").contrast_ratio(col(s)) >= 4.5, "{name}/{mode} secondary on {s}");
                    assert!(col("text.muted").contrast_ratio(col(s)) >= 3.0, "{name}/{mode} muted on {s}");
                }
                for r in ["accent", "danger", "success", "warning", "info"] {
                    let on = col(&format!("text.on_{r}"));
                    let solid = col(&format!("{r}.solid"));
                    assert!(on.contrast_ratio(solid) >= 4.4, "{name}/{mode} on_{r}");
                }
                assert!(col("chrome.text").contrast_ratio(col("chrome.bg")) >= 4.5, "{name}/{mode} chrome");
            }
        }
    }

    #[test]
    fn generation_is_deterministic() {
        let spec = ThemeSpec { base: Some("parchment".into()), ..Default::default() };
        let a = serde_json::to_string(&generate(&spec).unwrap()).unwrap();
        let b = serde_json::to_string(&generate(&spec).unwrap()).unwrap();
        assert_eq!(a, b);
    }
}
