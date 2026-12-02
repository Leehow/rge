//! Built-in line icons, drawn on a 24×24 grid as stroke polylines.
//!
//! These are hand-authored coordinates (engine code, not a bundled asset pack). They render through
//! the existing `path` paint layer → `DrawCommand::Line` (capsule SDF, round caps), so they batch with
//! other vector primitives and need no textures.

use serde_json::{Value, json};
use std::f32::consts::TAU;

type Stroke = Vec<[f32; 2]>;

fn circle(cx: f32, cy: f32, r: f32) -> Stroke {
    let n = if r > 5. { 24 } else { 14 };
    (0..=n)
        .map(|i| {
            let a = i as f32 / n as f32 * TAU;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

fn dot(x: f32, y: f32) -> Stroke {
    vec![[x, y], [x + 0.05, y]]
}

fn poly(pts: &[(f32, f32)]) -> Stroke {
    pts.iter().map(|(x, y)| [*x, *y]).collect()
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Stroke {
    poly(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)])
}

fn star() -> Stroke {
    (0..=10)
        .map(|i| {
            let a = -TAU / 4. + i as f32 * TAU / 10.;
            let r = if i % 2 == 0 { 9.5 } else { 4.2 };
            [12. + r * a.cos(), 12.6 + r * a.sin()]
        })
        .collect()
}

/// Names of all built-in icons.
pub const ICONS: &[&str] = &[
    "coin", "grain", "paper", "people", "crown", "seal", "scroll", "mail", "calendar", "clock", "sun", "sword",
    "shield", "flag", "map", "road", "eye", "scale", "quill", "bell", "warning", "info", "check", "close", "plus",
    "minus", "chevron-right", "chevron-left", "chevron-down", "chevron-up", "arrow-right", "search", "settings",
    "house", "castle", "star", "heart", "bolt", "play", "forward", "book", "layers", "user", "anchor", "chart",
    "d20", "inbox", "send", "more", "menu", "tree",
];

pub fn strokes(name: &str) -> Option<Vec<Stroke>> {
    let s = match name {
        "coin" => vec![circle(12., 12., 9.), rect(9.5, 9.5, 14.5, 14.5)],
        "grain" => vec![
            poly(&[(12., 21.), (12., 4.)]),
            poly(&[(8., 6.), (12., 9.), (16., 6.)]),
            poly(&[(7.5, 10.), (12., 13.), (16.5, 10.)]),
            poly(&[(7.5, 14.), (12., 17.), (16.5, 14.)]),
        ],
        "paper" => vec![
            poly(&[(6., 3.), (14.5, 3.), (18., 6.5), (18., 21.), (6., 21.), (6., 3.)]),
            poly(&[(14.5, 3.), (14.5, 6.5), (18., 6.5)]),
            poly(&[(9., 11.), (15., 11.)]),
            poly(&[(9., 15.), (15., 15.)]),
        ],
        "people" => vec![
            circle(9., 8., 3.5),
            poly(&[(2.5, 20.), (3.2, 16.8), (5.8, 14.6), (9., 14.), (12.2, 14.6), (14.8, 16.8), (15.5, 20.)]),
            circle(17., 8.5, 2.6),
            poly(&[(16.5, 13.8), (19., 14.6), (20.8, 16.8), (21.5, 20.)]),
        ],
        "crown" => vec![
            poly(&[(4., 17.), (3., 7.), (8.5, 11.5), (12., 5.), (15.5, 11.5), (21., 7.), (20., 17.), (4., 17.)]),
            poly(&[(5., 20.5), (19., 20.5)]),
        ],
        "seal" => vec![
            circle(12., 5.5, 2.8),
            poly(&[(10., 8.), (9.5, 12.5)]),
            poly(&[(14., 8.), (14.5, 12.5)]),
            rect(5., 12.5, 19., 16.5),
            poly(&[(4., 20.5), (20., 20.5)]),
        ],
        "scroll" => vec![
            poly(&[(8., 4.), (19., 4.), (19., 17.)]),
            poly(&[(8., 4.), (8., 20.), (17., 20.)]),
            poly(&[(17., 20.), (18.5, 19.5), (19.2, 18.)]),
            poly(&[(5., 4.), (8., 4.)]),
            poly(&[(5., 4.), (5., 7.), (8., 7.)]),
            poly(&[(11., 9.), (16., 9.)]),
            poly(&[(11., 13.), (16., 13.)]),
        ],
        "mail" => vec![rect(3., 6., 21., 18.), poly(&[(3., 6.5), (12., 13.), (21., 6.5)])],
        "calendar" => vec![
            rect(4., 5.5, 20., 20.),
            poly(&[(4., 10.), (20., 10.)]),
            poly(&[(8., 3.), (8., 7.)]),
            poly(&[(16., 3.), (16., 7.)]),
            dot(8.5, 14.),
            dot(12., 14.),
            dot(15.5, 14.),
        ],
        "clock" => vec![circle(12., 12., 9.), poly(&[(12., 6.5), (12., 12.), (15.5, 14.5)])],
        "sun" => {
            let mut v = vec![circle(12., 12., 4.)];
            for i in 0..8 {
                let a = i as f32 * TAU / 8.;
                v.push(vec![[12. + 7. * a.cos(), 12. + 7. * a.sin()], [12. + 9.5 * a.cos(), 12. + 9.5 * a.sin()]]);
            }
            v
        }
        "sword" => vec![
            poly(&[(14.5, 17.5), (3., 6.), (3., 3.), (6., 3.), (17.5, 14.5)]),
            poly(&[(13., 19.), (19., 13.)]),
            poly(&[(16., 16.), (20., 20.)]),
            poly(&[(19., 21.), (21., 19.)]),
        ],
        "shield" => vec![poly(&[
            (12., 3.), (19.5, 5.8), (19.5, 11.), (18.3, 15.2), (15.5, 18.6), (12., 21.), (8.5, 18.6), (5.7, 15.2),
            (4.5, 11.), (4.5, 5.8), (12., 3.),
        ])],
        "flag" => vec![poly(&[(5., 21.), (5., 3.5)]), poly(&[(5., 4.), (18., 4.), (15., 8.), (18., 12.), (5., 12.)])],
        "map" => vec![
            poly(&[(3., 6.), (9., 4.), (15., 6.), (21., 4.), (21., 18.), (15., 20.), (9., 18.), (3., 20.), (3., 6.)]),
            poly(&[(9., 4.), (9., 18.)]),
            poly(&[(15., 6.), (15., 20.)]),
        ],
        "road" => vec![
            poly(&[(5., 21.), (9.5, 3.)]),
            poly(&[(19., 21.), (14.5, 3.)]),
            poly(&[(12., 5.), (12., 7.5)]),
            poly(&[(12., 10.5), (12., 13.)]),
            poly(&[(12., 16.), (12., 19.)]),
        ],
        "eye" => vec![
            poly(&[
                (2., 12.), (5., 8.), (8.8, 5.7), (12., 5.), (15.2, 5.7), (19., 8.), (22., 12.), (19., 16.),
                (15.2, 18.3), (12., 19.), (8.8, 18.3), (5., 16.), (2., 12.),
            ]),
            circle(12., 12., 3.),
        ],
        "scale" => vec![
            poly(&[(12., 3.5), (12., 20.)]),
            poly(&[(7.5, 20.5), (16.5, 20.5)]),
            poly(&[(4.5, 7.), (19.5, 7.)]),
            poly(&[(4.5, 7.), (2., 13.5), (7., 13.5), (4.5, 7.)]),
            poly(&[(19.5, 7.), (17., 13.5), (22., 13.5), (19.5, 7.)]),
        ],
        "quill" => vec![
            poly(&[(20., 3.5), (14., 4.5), (8.5, 9.5), (5.5, 15.5), (4., 20.5)]),
            poly(&[(20., 3.5), (18.5, 9.), (13.5, 14.), (8., 16.5), (4., 20.5)]),
            poly(&[(4., 20.5), (12., 12.)]),
        ],
        "bell" => vec![
            poly(&[
                (6., 16.5), (6., 11.), (7., 7.5), (9.3, 5.), (12., 4.), (14.7, 5.), (17., 7.5), (18., 11.), (18., 16.5),
                (20., 18.), (4., 18.), (6., 16.5),
            ]),
            poly(&[(10., 21.), (14., 21.)]),
        ],
        "warning" => vec![
            poly(&[(12., 3.), (22., 20.), (2., 20.), (12., 3.)]),
            poly(&[(12., 9.), (12., 14.)]),
            dot(12., 17.),
        ],
        "info" => vec![circle(12., 12., 9.), poly(&[(12., 11.), (12., 16.5)]), dot(12., 7.8)],
        "check" => vec![poly(&[(5., 12.5), (10., 17.5), (19., 7.)])],
        "close" => vec![poly(&[(6., 6.), (18., 18.)]), poly(&[(18., 6.), (6., 18.)])],
        "plus" => vec![poly(&[(12., 5.), (12., 19.)]), poly(&[(5., 12.), (19., 12.)])],
        "minus" => vec![poly(&[(5., 12.), (19., 12.)])],
        "chevron-right" => vec![poly(&[(9., 5.), (16., 12.), (9., 19.)])],
        "chevron-left" => vec![poly(&[(15., 5.), (8., 12.), (15., 19.)])],
        "chevron-down" => vec![poly(&[(5., 9.), (12., 16.), (19., 9.)])],
        "chevron-up" => vec![poly(&[(5., 15.), (12., 8.), (19., 15.)])],
        "arrow-right" => vec![poly(&[(4., 12.), (20., 12.)]), poly(&[(14., 6.), (20., 12.), (14., 18.)])],
        "search" => vec![circle(10.5, 10.5, 6.5), poly(&[(15.5, 15.5), (21., 21.)])],
        "settings" => vec![
            poly(&[(3., 6.), (7., 6.)]),
            poly(&[(11., 6.), (21., 6.)]),
            circle(9., 6., 2.),
            poly(&[(3., 12.), (13., 12.)]),
            poly(&[(17., 12.), (21., 12.)]),
            circle(15., 12., 2.),
            poly(&[(3., 18.), (5., 18.)]),
            poly(&[(9., 18.), (21., 18.)]),
            circle(7., 18., 2.),
        ],
        "house" => vec![
            poly(&[(3., 11.), (12., 3.5), (21., 11.)]),
            poly(&[(5.5, 9.), (5.5, 20.5), (18.5, 20.5), (18.5, 9.)]),
            poly(&[(10., 20.5), (10., 14.5), (14., 14.5), (14., 20.5)]),
        ],
        "castle" => vec![
            poly(&[
                (4., 21.), (4., 6.), (7., 6.), (7., 9.), (10., 9.), (10., 6.), (14., 6.), (14., 9.), (17., 9.), (17., 6.),
                (20., 6.), (20., 21.), (4., 21.),
            ]),
            poly(&[(10., 21.), (10., 16.), (11., 14.8), (12., 14.5), (13., 14.8), (14., 16.), (14., 21.)]),
        ],
        "star" => vec![star()],
        "heart" => vec![poly(&[
            (12., 20.), (4.5, 13.), (3., 10.), (3.3, 7.3), (5., 5.3), (7.5, 4.5), (10., 5.2), (12., 7.5), (14., 5.2),
            (16.5, 4.5), (19., 5.3), (20.7, 7.3), (21., 10.), (19.5, 13.), (12., 20.),
        ])],
        "bolt" => vec![poly(&[(13., 2.5), (4.5, 13.5), (11.5, 13.5), (10.5, 21.5), (19.5, 10.5), (12.5, 10.5), (13., 2.5)])],
        "play" => vec![poly(&[(7., 4.), (19., 12.), (7., 20.), (7., 4.)])],
        "forward" => vec![
            poly(&[(4., 5.), (12., 12.), (4., 19.), (4., 5.)]),
            poly(&[(12., 5.), (20., 12.), (12., 19.), (12., 5.)]),
        ],
        "book" => vec![
            poly(&[(12., 6.5), (12., 20.5)]),
            poly(&[(12., 6.5), (8.5, 4.5), (3., 4.5), (3., 18.), (8.5, 18.), (12., 20.5)]),
            poly(&[(12., 6.5), (15.5, 4.5), (21., 4.5), (21., 18.), (15.5, 18.), (12., 20.5)]),
        ],
        "layers" => vec![
            poly(&[(12., 3.), (22., 8.), (12., 13.), (2., 8.), (12., 3.)]),
            poly(&[(2., 12.), (12., 17.), (22., 12.)]),
            poly(&[(2., 16.), (12., 21.), (22., 16.)]),
        ],
        "user" => vec![
            circle(12., 8., 4.),
            poly(&[(4., 21.), (5., 17.5), (8., 15.), (12., 14.5), (16., 15.), (19., 17.5), (20., 21.)]),
        ],
        "anchor" => vec![
            circle(12., 5., 2.),
            poly(&[(12., 7.), (12., 21.)]),
            poly(&[(8., 10.), (16., 10.)]),
            poly(&[(4., 13.), (5., 17.), (8., 20.), (12., 21.), (16., 20.), (19., 17.), (20., 13.)]),
        ],
        "chart" => vec![
            poly(&[(3.5, 20.5), (20.5, 20.5)]),
            poly(&[(7., 20.5), (7., 14.)]),
            poly(&[(12., 20.5), (12., 7.)]),
            poly(&[(17., 20.5), (17., 11.)]),
        ],
        "d20" => vec![
            poly(&[(12., 2.), (20.7, 7.), (20.7, 17.), (12., 22.), (3.3, 17.), (3.3, 7.), (12., 2.)]),
            poly(&[(12., 7.5), (16.8, 15.5), (7.2, 15.5), (12., 7.5)]),
            poly(&[(12., 2.), (12., 7.5)]),
            poly(&[(20.7, 17.), (16.8, 15.5)]),
            poly(&[(3.3, 17.), (7.2, 15.5)]),
        ],
        "inbox" => vec![
            poly(&[(3., 13.), (3., 19.), (21., 19.), (21., 13.), (16., 13.), (14.5, 16.), (9.5, 16.), (8., 13.), (3., 13.)]),
            poly(&[(3., 13.), (6., 5.), (18., 5.), (21., 13.)]),
        ],
        "send" => vec![
            poly(&[(21.5, 2.5), (11., 13.)]),
            poly(&[(21.5, 2.5), (15., 21.5), (11., 13.), (2.5, 9.), (21.5, 2.5)]),
        ],
        "more" => vec![dot(6., 12.), dot(12., 12.), dot(18., 12.)],
        "menu" => vec![poly(&[(4., 6.), (20., 6.)]), poly(&[(4., 12.), (20., 12.)]), poly(&[(4., 18.), (20., 18.)])],
        "tree" => vec![
            poly(&[(12., 21.5), (12., 15.)]),
            poly(&[(12., 2.5), (18.5, 10.), (15., 10.), (20., 15.), (4., 15.), (9., 10.), (5.5, 10.), (12., 2.5)]),
        ],
        _ => return None,
    };
    Some(s)
}

pub fn is_icon(name: &str) -> bool {
    ICONS.contains(&name)
}

/// Paint layers for `name` at `size` px with stroke colour `color` (a `$role` token).
pub fn layers(name: &str, size: f32, color: &str) -> Option<Value> {
    let strokes = strokes(name)?;
    // 24-grid icons use a 1.75 px stroke at 24 px; keep it ≥ 1.25 px at small sizes.
    let thickness = (size / 24. * 1.75).max(1.25);
    let ls: Vec<Value> = strokes
        .into_iter()
        .map(|s| {
            let pts: Vec<[f32; 2]> = s.into_iter().map(|[x, y]| [x / 24., y / 24.]).collect();
            json!({ "kind": "path", "points": pts, "thickness": thickness, "color": color })
        })
        .collect();
    Some(Value::Array(ls))
}

/// A sized box node that draws icon `name`.
pub fn node(id: &str, name: &str, size: f32, color: &str) -> Option<Value> {
    let ls = layers(name, size, color)?;
    Some(json!({
        "id": id,
        "kind": "box",
        "class": "k-icon-box",
        "style": { "width": size, "height": size, "flex_shrink": 0.0, "pointer_events": "none" },
        "layers": ls
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_icon_has_strokes_inside_grid() {
        for name in ICONS {
            let s = strokes(name).unwrap_or_else(|| panic!("{name} missing"));
            assert!(!s.is_empty());
            for st in &s {
                assert!(st.len() >= 2, "{name}");
                for [x, y] in st {
                    assert!((0.0..=24.0).contains(x) && (0.0..=24.0).contains(y), "{name} out of grid");
                }
            }
        }
    }
}

/// Colour role matching a kit text tone class (used for icon strokes next to text).
pub fn role_for(text_class: &str) -> &'static str {
    for (cls, role) in [
        ("k-text--on-accent", "$text.on_accent"),
        ("k-text--on-chrome", "$chrome.text"),
        ("k-text--chrome-accent", "$chrome.accent"),
        ("k-text--chrome-muted", "$chrome.muted"),
        ("k-text--accent", "$accent.text"),
        ("k-text--danger", "$danger.text"),
        ("k-text--warning", "$warning.text"),
        ("k-text--success", "$success.text"),
        ("k-text--info", "$info.text"),
        ("k-text--secondary", "$text.secondary"),
        ("k-text--muted", "$text.muted"),
    ] {
        if text_class.split_whitespace().any(|c| c == cls) {
            return role;
        }
    }
    "$text.primary"
}

/// Turn a Luau `{ kind = "icon", icon, icon_size, icon_class }` primitive into a vector icon box,
/// or a text glyph when the name is not a built-in icon (keeps `"◆"`-style glyphs working).
pub fn primitive(m: &serde_json::Map<String, Value>) -> Value {
    let id = m.get("id").and_then(Value::as_str).unwrap_or("");
    let name = m.get("icon").and_then(Value::as_str).unwrap_or("◆");
    let size = m.get("icon_size").and_then(Value::as_f64).unwrap_or(16.) as f32;
    let class = m.get("icon_class").and_then(Value::as_str).unwrap_or("");
    let mut out = node(id, name, size, role_for(class)).unwrap_or_else(|| {
        json!({ "id": id, "kind": "text", "class": format!("k-icon {class}").trim().to_string(), "text": name })
    });
    for k in ["tooltip", "visible", "bind_visible"] {
        if let Some(v) = m.get(k) {
            out[k] = v.clone();
        }
    }
    out
}
