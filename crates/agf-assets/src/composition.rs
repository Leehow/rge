//! Shot composition lint (camera data `composition`, docs/08 §8.3k, ADR-029).
//!
//! A camera may state how its frame is composed: how much of the frame the foreground frame,
//! the midground subject and the background take, how much of the subject's silhouette reads
//! against the sky, where the horizon sits, which frame edges a near occluder covers, which
//! anchor may break the top edge, how long a bare wall-to-ground line may run and how far apart
//! the layers' values must be. [`evaluate`] measures all of it on a per-pixel class + depth
//! frame (from the renderer's id/depth pass, or from the CPU proxy used by the camera search)
//! and reports every number with pass/fail. Nothing here knows about a scene or the GPU.
use serde::{Deserialize, Serialize};

/// Per-pixel class of a composition frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum PixelClass {
    Sky = 0,
    Terrain = 1,
    /// The shot's subject (named objects / compound).
    Subject = 2,
    /// The anchor allowed to break the top edge (e.g. a windmill).
    Anchor = 3,
    /// Trees, shrubs, grass: the natural frame and wall-base breakers.
    Foliage = 4,
    Water = 5,
    Other = 6,
}

/// A classified frame. `depth` is view distance in metres (`f32::INFINITY` for sky);
/// `luminance` (linear, optional) comes from the final image when a renderer provides it.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub class: Vec<PixelClass>,
    pub depth: Vec<f32>,
    pub luminance: Option<Vec<f32>>,
    /// Horizon (eye-level) line as a fraction of the height from the top; computed from the
    /// camera, not the pixels.
    pub horizon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompositionDesc {
    /// Object ids (prefix match: `id` also matches `id#k` and `id/part`) that form the subject.
    #[serde(default)]
    pub subject: Vec<String>,
    /// Object ids of the anchor that may break the top edge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchor: Vec<String>,
    /// Pixels nearer than this are the foreground layer.
    #[serde(default = "d_fg")]
    pub foreground_max_m: f64,
    /// Pixels farther than this (and the sky) are the background layer.
    #[serde(default = "d_bg")]
    pub background_min_m: f64,
    /// Screen share `[min, max]` per layer (fractions of the frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_share: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midground_share: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_share: Option<[f64; 2]>,
    /// Subject (+anchor) screen share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_share: Option<[f64; 2]>,
    /// Fraction of the subject's upper silhouette edge that borders sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_sky_edge: Option<[f64; 2]>,
    /// Horizon line position, fraction of the height from the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon: Option<[f64; 2]>,
    /// At least `min_edges` frame edges carry a foreground occluder over `min_cover` of a strip
    /// `strip` (fraction of the frame) wide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_edges: Option<FrameEdges>,
    /// The subject (other than the anchor) must not touch the top edge; the anchor may.
    #[serde(default)]
    pub top_edge_anchor_only: bool,
    /// Longest bare wall-to-ground line (subject directly over terrain), in pixels of a
    /// 1280-wide frame (scaled to the frame width).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bare_wall_base_max_px: Option<f64>,
    /// Minimum mean-luminance difference between neighbouring layers (relative, |a-b|/max).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_separation_min: Option<f64>,
    /// Reference-image elements for likeness checks: object ids (prefix match) and the box
    /// they occupy on the reference, normalised `[x0, y0, x1, y1]` (origin top-left). Measured
    /// as IoU of the visible projection's box and the fraction left unoccluded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ElementDesc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementDesc {
    pub name: String,
    pub ids: Vec<String>,
    #[serde(rename = "box")]
    pub box_: [f64; 4],
}
fn d_fg() -> f64 {
    30.0
}
fn d_bg() -> f64 {
    350.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameEdges {
    #[serde(default = "d_edges")]
    pub min_edges: u32,
    #[serde(default = "d_cover")]
    pub min_cover: f64,
    #[serde(default = "d_strip")]
    pub strip: f64,
    /// Edges that count (`left`, `right`, `bottom`, `top`); default all but `top`.
    #[serde(default = "d_which")]
    pub edges: Vec<String>,
}
fn d_edges() -> u32 {
    1
}
fn d_cover() -> f64 {
    0.3
}
fn d_strip() -> f64 {
    0.06
}
fn d_which() -> Vec<String> {
    vec!["left".into(), "right".into(), "bottom".into()]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub value: f64,
    pub limit: String,
    pub pass: bool,
    /// Normalised distance outside the allowed range (0 when it passes); the search ranks by it.
    pub penalty: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measures {
    pub foreground_share: f64,
    pub midground_share: f64,
    pub background_share: f64,
    pub sky_share: f64,
    pub subject_share: f64,
    pub anchor_share: f64,
    pub subject_sky_edge: f64,
    pub horizon: f64,
    /// Foreground cover per edge: left, right, bottom, top.
    pub edge_cover: [f64; 4],
    pub subject_touches_top_px: u32,
    pub anchor_breaks_top: bool,
    pub bare_wall_base_px: f64,
    /// Mean luminance of foreground / midground / background (when luminance is present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_luminance: Option<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub pass: bool,
    /// Sum of penalties (0 = every stated constraint holds).
    pub penalty: f64,
    pub measures: Measures,
    pub checks: Vec<Check>,
    /// Constraints that could not be evaluated (e.g. value separation without luminance).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_evaluated: Vec<String>,
}

/// Does object `id` belong to one of `names` (exact, `name#k`, `name/part`, `name:part`, or
/// `name.part`: world props such as placed rock-kit pieces, whose ids cannot hold `#` or `/`)?
pub fn matches(names: &[String], id: &str) -> bool {
    names.iter().any(|n| {
        id == n || id.strip_prefix(n.as_str()).is_some_and(|r| r.starts_with('#') || r.starts_with('/') || r.starts_with(':') || r.starts_with('.'))
    })
}

pub fn measure(f: &Frame, desc: &CompositionDesc) -> Measures {
    let (w, h) = (f.width as usize, f.height as usize);
    let n = (w * h).max(1) as f64;
    let (mut fg, mut mid, mut bg, mut sky, mut subj, mut anch) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut lum_sum, mut lum_n) = ([0.0f64; 3], [0usize; 3]);
    for i in 0..w * h {
        let c = f.class[i];
        let d = f.depth[i] as f64;
        let layer = if c == PixelClass::Sky || d >= desc.background_min_m {
            2
        } else if d < desc.foreground_max_m {
            0
        } else {
            1
        };
        match layer {
            0 => fg += 1,
            1 => mid += 1,
            _ => bg += 1,
        }
        if let Some(l) = &f.luminance {
            lum_sum[layer] += l[i] as f64;
            lum_n[layer] += 1;
        }
        match c {
            PixelClass::Sky => sky += 1,
            PixelClass::Subject => subj += 1,
            PixelClass::Anchor => anch += 1,
            _ => {}
        }
    }
    // Upper silhouette edge of the subject: subject pixels whose upper neighbour is not subject.
    let (mut edge, mut edge_sky) = (0usize, 0usize);
    let is_subject = |c: PixelClass| matches!(c, PixelClass::Subject | PixelClass::Anchor);
    for y in 1..h {
        for x in 0..w {
            let c = f.class[y * w + x];
            let up = f.class[(y - 1) * w + x];
            if is_subject(c) && !is_subject(up) {
                edge += 1;
                if up == PixelClass::Sky {
                    edge_sky += 1;
                }
            }
        }
    }
    // Foreground cover of the edge strips.
    let strip_frac = desc.frame_edges.as_ref().map_or(0.06, |e| e.strip);
    let sw = ((w as f64 * strip_frac).round() as usize).max(1);
    let sh = ((h as f64 * strip_frac).round() as usize).max(1);
    // Frame occluders are things standing in front of the lens (foliage, rocks, props), not the
    // ground or water plane.
    let near = |i: usize| {
        matches!(f.class[i], PixelClass::Foliage | PixelClass::Other | PixelClass::Anchor) && (f.depth[i] as f64) < desc.foreground_max_m
    };
    let cover = |xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
        let (mut k, mut t) = (0usize, 0usize);
        for y in ys {
            for x in xs.clone() {
                t += 1;
                if near(y * w + x) {
                    k += 1;
                }
            }
        }
        k as f64 / t.max(1) as f64
    };
    let edge_cover = [cover(0..sw, 0..h), cover(w - sw..w, 0..h), cover(0..w, h - sh..h), cover(0..w, 0..sh)];
    let subject_touches_top_px = (0..w).filter(|&x| f.class[x] == PixelClass::Subject).count() as u32;
    let anchor_breaks_top = (0..w).any(|x| f.class[x] == PixelClass::Anchor);
    // Bare wall base: columns where a subject pixel sits directly on terrain; longest run of
    // neighbouring columns whose transitions are within 3 px vertically.
    let mut trans: Vec<Option<usize>> = vec![None; w];
    for (x, t) in trans.iter_mut().enumerate() {
        for y in (0..h - 1).rev() {
            if f.class[y * w + x] == PixelClass::Subject && f.class[(y + 1) * w + x] == PixelClass::Terrain {
                *t = Some(y);
                break;
            }
        }
    }
    let (mut best, mut run, mut last): (usize, usize, Option<usize>) = (0, 0, None);
    for t in &trans {
        match (t, last) {
            (Some(y), Some(ly)) if y.abs_diff(ly) <= 3 => run += 1,
            (Some(_), _) => run = 1,
            (None, _) => run = 0,
        }
        last = *t;
        best = best.max(run);
    }
    let layer_luminance = f.luminance.as_ref().map(|_| {
        [0, 1, 2].map(|k| if lum_n[k] > 0 { lum_sum[k] / lum_n[k] as f64 } else { 0.0 })
    });
    Measures {
        foreground_share: fg as f64 / n,
        midground_share: mid as f64 / n,
        background_share: bg as f64 / n,
        sky_share: sky as f64 / n,
        subject_share: (subj + anch) as f64 / n,
        anchor_share: anch as f64 / n,
        subject_sky_edge: if edge > 0 { edge_sky as f64 / edge as f64 } else { 0.0 },
        horizon: f.horizon,
        edge_cover,
        subject_touches_top_px,
        anchor_breaks_top,
        bare_wall_base_px: best as f64 * 1280.0 / w.max(1) as f64,
        layer_luminance,
    }
}

fn range_check(name: &str, v: f64, r: [f64; 2]) -> Check {
    let span = (r[1] - r[0]).abs().max(0.05);
    let penalty = if v < r[0] { (r[0] - v) / span } else if v > r[1] { (v - r[1]) / span } else { 0.0 };
    Check { name: name.into(), value: round4(v), limit: format!("[{}, {}]", r[0], r[1]), pass: penalty == 0.0, penalty: round4(penalty) }
}

fn round4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

/// Measure and check every stated constraint.
pub fn evaluate(f: &Frame, desc: &CompositionDesc) -> Report {
    let m = measure(f, desc);
    let mut checks = Vec::new();
    let mut not_evaluated = Vec::new();
    for (name, v, r) in [
        ("foreground_share", m.foreground_share, desc.foreground_share),
        ("midground_share", m.midground_share, desc.midground_share),
        ("background_share", m.background_share, desc.background_share),
        ("subject_share", m.subject_share, desc.subject_share),
        ("subject_sky_edge", m.subject_sky_edge, desc.subject_sky_edge),
        ("horizon", m.horizon, desc.horizon),
    ] {
        if let Some(r) = r {
            checks.push(range_check(name, v, r));
        }
    }
    if let Some(e) = &desc.frame_edges {
        let idx = |s: &str| match s {
            "left" => Some(0),
            "right" => Some(1),
            "bottom" => Some(2),
            "top" => Some(3),
            _ => None,
        };
        let covered: Vec<&String> = e.edges.iter().filter(|s| idx(s).is_some_and(|i| m.edge_cover[i] >= e.min_cover)).collect();
        let best = e.edges.iter().filter_map(|s| idx(s)).map(|i| m.edge_cover[i]).fold(0.0, f64::max);
        let n = covered.len() as u32;
        let pass = n >= e.min_edges;
        checks.push(Check {
            name: "frame_edges".into(),
            value: n as f64,
            limit: format!(">= {} of {:?} with cover >= {}", e.min_edges, e.edges, e.min_cover),
            pass,
            penalty: if pass { 0.0 } else { round4((e.min_edges - n) as f64 * 0.5 + (e.min_cover - best).max(0.0) / e.min_cover) },
        });
    }
    if desc.top_edge_anchor_only {
        let v = m.subject_touches_top_px as f64 / f.width.max(1) as f64;
        checks.push(Check {
            name: "top_edge_anchor_only".into(),
            value: m.subject_touches_top_px as f64,
            limit: "0 subject pixels on the top row (the anchor may break it)".into(),
            pass: m.subject_touches_top_px == 0,
            penalty: round4(v * 4.0),
        });
    }
    if let Some(max) = desc.bare_wall_base_max_px {
        let pass = m.bare_wall_base_px <= max;
        checks.push(Check {
            name: "bare_wall_base".into(),
            value: round4(m.bare_wall_base_px),
            limit: format!("<= {max} px (1280-wide)"),
            pass,
            penalty: if pass { 0.0 } else { round4((m.bare_wall_base_px - max) / max.max(1.0)) },
        });
    }
    if let Some(min) = desc.value_separation_min {
        match m.layer_luminance {
            Some([a, b, c]) => {
                let sep = |x: f64, y: f64| (x - y).abs() / x.max(y).max(1e-6);
                let v = sep(a, b).min(sep(b, c));
                let pass = v >= min;
                checks.push(Check {
                    name: "value_separation".into(),
                    value: round4(v),
                    limit: format!(">= {min} (|a-b|/max, fg-mid and mid-bg)"),
                    pass,
                    penalty: if pass { 0.0 } else { round4((min - v) / min.max(1e-6)) },
                });
            }
            None => not_evaluated.push("value_separation (no luminance in this frame)".into()),
        }
    }
    let penalty = round4(checks.iter().map(|c| c.penalty).sum());
    Report { pass: checks.iter().all(|c| c.pass), penalty, measures: m, checks, not_evaluated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PixelClass::*;

    /// 40x20 synthetic frame: sky on top, a castle block in the middle, terrain below,
    /// a foliage frame on the left edge and the bottom.
    fn frame() -> Frame {
        let (w, h) = (40usize, 20usize);
        let mut class = vec![Sky; w * h];
        let mut depth = vec![f32::INFINITY; w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if y >= 12 {
                    class[i] = Terrain;
                    depth[i] = 120.0;
                }
                if (6..12).contains(&y) && (14..26).contains(&x) {
                    class[i] = Subject;
                    depth[i] = 150.0;
                }
                if x < 4 || y >= 17 {
                    class[i] = Foliage;
                    depth[i] = 8.0;
                }
            }
        }
        // The anchor breaks the top edge on the right.
        for y in 0..12 {
            for x in 33..36 {
                class[y * w + x] = Anchor;
                depth[y * w + x] = 60.0;
            }
        }
        Frame { width: w as u32, height: h as u32, class, depth, luminance: None, horizon: 0.55 }
    }

    fn desc() -> CompositionDesc {
        serde_json::from_value(serde_json::json!({
            "subject": ["castle"], "anchor": ["windmill"],
            "foreground_share": [0.1, 0.4], "midground_share": [0.2, 0.6], "background_share": [0.2, 0.7],
            "subject_sky_edge": [0.6, 1.0], "horizon": [0.45, 0.65],
            "frame_edges": {"min_edges": 2, "min_cover": 0.5},
            "top_edge_anchor_only": true, "bare_wall_base_max_px": 200.0, "value_separation_min": 0.1
        }))
        .unwrap()
    }

    #[test]
    fn measures_the_synthetic_frame() {
        let m = measure(&frame(), &desc());
        // Foliage: 4 columns x 20 rows + 36 columns x 3 rows = 188 of 800.
        assert!((m.foreground_share - 188.0 / 800.0).abs() < 1e-9);
        assert!((m.subject_sky_edge - 1.0).abs() < 1e-9, "castle and windmill tops border sky");
        assert_eq!(m.edge_cover[0], 1.0);
        assert!(m.anchor_breaks_top);
        assert_eq!(m.subject_touches_top_px, 0);
        // The castle's base (12 columns) sits straight on terrain: 12 px of 40 -> 384 px at 1280.
        assert!((m.bare_wall_base_px - 384.0).abs() < 1e-9);
    }

    #[test]
    fn checks_pass_fail_and_penalise() {
        let r = evaluate(&frame(), &desc());
        let get = |n: &str| r.checks.iter().find(|c| c.name == n).unwrap().clone();
        assert!(get("frame_edges").pass, "left and bottom are covered");
        assert!(get("top_edge_anchor_only").pass);
        assert!(!get("bare_wall_base").pass && get("bare_wall_base").penalty > 0.0);
        assert!(r.not_evaluated.iter().any(|s| s.starts_with("value_separation")));
        // A shrub in front of the wall base breaks the line.
        let mut f = frame();
        for x in 17..21 {
            for y in 10..13 {
                f.class[y * 40 + x] = Foliage;
                f.depth[y * 40 + x] = 20.0;
            }
        }
        let r2 = evaluate(&f, &desc());
        assert!(r2.measures.bare_wall_base_px < r.measures.bare_wall_base_px);
        // The subject touching the top edge fails the anchor rule.
        let mut f = frame();
        f.class[20] = Subject;
        assert!(!evaluate(&f, &desc()).checks.iter().find(|c| c.name == "top_edge_anchor_only").unwrap().pass);
    }

    #[test]
    fn value_separation_uses_luminance() {
        let mut f = frame();
        f.luminance = Some(f.depth.iter().map(|d| if *d < 30.0 { 0.05 } else if d.is_finite() { 0.3 } else { 0.9 }).collect());
        let r = evaluate(&f, &desc());
        let c = r.checks.iter().find(|c| c.name == "value_separation").unwrap();
        assert!(c.pass, "{c:?}");
    }

    #[test]
    fn subject_names_match_instances() {
        let names = vec!["castle".to_string()];
        assert!(matches(&names, "castle"));
        assert!(matches(&names, "castle#3"));
        assert!(matches(&names, "castle/keep"));
        assert!(!matches(&names, "castlegate"));
        assert!(matches(&names, "castle.f003"));
    }
}
