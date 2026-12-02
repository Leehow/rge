//! Design lint for kit documents and a deterministic review score.
//!
//! Two passes:
//! - `lint_source`: the raw `.ui.json` (before expansion) — scale/colour discipline, unknown keys,
//!   escape-hatch usage, primary-button budget. Severity is `error` in strict mode (`rge-ui/0.2`).
//! - `lint_layout`: the laid-out tree — hierarchy, accent coverage, hit targets, alignment.

use crate::inspect::{InspectReport, UiDiagnostic};
use crate::layout::LayoutTree;
use crate::schema::{Color, NodeKind, StylePatch, Theme};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// " (did you mean `X`?)" for typos.
pub fn suggest(name: &str, options: &[&str]) -> String {
    let lower = name.to_lowercase();
    let best = options
        .iter()
        .map(|o| (levenshtein(&lower, &o.to_lowercase()), *o))
        .min_by_key(|(d, _)| *d);
    match best {
        Some((d, o)) if d <= 3 => format!(" (did you mean `{o}`?)"),
        _ => format!(" (available: {})", options.join(", ")),
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn diag(code: &'static str, severity: &'static str, node: &str, msg: String) -> UiDiagnostic {
    UiDiagnostic {
        code,
        severity,
        node_id: node.to_string(),
        message: msg,
    }
}

const COLOR_KEYS: &[&str] = &[
    "background", "color", "border_color", "accent_color", "track_color", "trail_color", "thumb_color",
    "tint", "text_shadow_color",
];
const SPACE_KEYS: &[&str] = &["padding", "margin", "gap", "row_gap", "col_gap"];
const SIZING_KEYS: &[&str] = &[
    "width", "height", "min_width", "min_height", "max_width", "max_height", "flex_grow", "flex_shrink",
    "position", "left", "right", "top", "bottom", "align_self", "z_index",
];

fn style_keys() -> BTreeSet<String> {
    match serde_json::to_value(StylePatch::default()) {
        Ok(Value::Object(m)) => m.keys().cloned().collect(),
        _ => BTreeSet::new(),
    }
}

fn scale_values(theme: &Theme, prefix: &str) -> Vec<(String, f64)> {
    theme
        .tokens
        .iter()
        .filter(|(k, _)| k.starts_with(prefix) && !k.ends_with(".line"))
        .filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f)))
        .collect()
}

fn nearest(vals: &[(String, f64)], x: f64) -> Option<&(String, f64)> {
    vals.iter().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
}

/// Lint the raw document (before kit expansion).
pub fn lint_source(doc: &Value, theme: &Theme) -> Vec<UiDiagnostic> {
    let strict = doc.get("schema_version").and_then(Value::as_str) == Some(super::STRICT_SCHEMA_VERSION);
    let sev = if strict { "error" } else { "warning" };
    let known = style_keys();
    let space = scale_values(theme, "space.");
    let text = scale_values(theme, "text.");
    let radius = scale_values(theme, "radius.");
    let mut out = Vec::new();
    let mut fonts: BTreeSet<String> = BTreeSet::new();
    if let Some(root) = doc.get("root") {
        walk(root, &mut |node, parent_use| {
            let id = node.get("id").and_then(Value::as_str).unwrap_or("?").to_string();
            let is_kit = node.contains_key("use");
            if let Some(Value::Object(style)) = node.get("style") {
                for (k, v) in style {
                    if !known.contains(k) {
                        out.push(diag("UNKNOWN_STYLE_KEY", "error", &id, format!(
                            "style key `{k}` does not exist and is ignored{}", suggest(k, &known.iter().map(String::as_str).collect::<Vec<_>>()))));
                        continue;
                    }
                    if k == "font_family"
                        && let Some(f) = v.as_str()
                    {
                        fonts.insert(f.to_string());
                    }
                    if is_kit && !SIZING_KEYS.contains(&k.as_str()) {
                        out.push(diag("STYLE_ON_COMPONENT", "warning", &id, format!(
                            "`style.{k}` on a kit component overrides the theme; use `variant`/`size`/`tone`, or move it to `style_unsafe` with a `reason`")));
                        continue;
                    }
                    check_value(k, v, &id, sev, &space, &text, &radius, &mut out);
                }
            }
            if let Some(u) = node.get("style_unsafe") {
                let reason = u.get("reason").and_then(Value::as_str).unwrap_or("");
                if reason.trim().is_empty() {
                    out.push(diag("UNSAFE_STYLE", "warning", &id, "`style_unsafe` needs a `reason`".into()));
                } else {
                    out.push(diag("UNSAFE_STYLE", "info", &id, format!("escape hatch used: {reason}")));
                }
            }
            if !is_kit
                && strict
                && matches!(node.get("kind").and_then(Value::as_str), Some("box") | Some("row") | Some("column") | None)
                && node.get("style").and_then(|s| s.get("background")).is_some()
            {
                out.push(diag("HAND_ROLLED_SURFACE", "warning", &id,
                    "plain box with its own background: use Panel / Card / Inset so surfaces stay consistent".into()));
            }
            let _ = parent_use;
        }, None);
        // Primary budget per container.
        primary_budget(root, &mut out);
        copy_checks(root, &mut out);
        card_checks(root, false, &mut out);
        resource_icons(root, &mut out);
        brief_source(doc, root, strict, &mut out);
    }
    if fonts.len() > 2 {
        out.push(diag("FONT_FAMILY_BUDGET", "warning", "root", format!(
            "{} font families used ({}); keep to the theme's display + body", fonts.len(), fonts.into_iter().collect::<Vec<_>>().join(", "))));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn check_value(
    k: &str,
    v: &Value,
    id: &str,
    sev: &'static str,
    space: &[(String, f64)],
    text: &[(String, f64)],
    radius: &[(String, f64)],
    out: &mut Vec<UiDiagnostic>,
) {
    let raw_color = |s: &Value| matches!(s, Value::String(x) if !x.starts_with('$')) || s.is_array();
    if COLOR_KEYS.contains(&k) && raw_color(v) {
        out.push(diag("RAW_COLOR", sev, id, format!("`{k}: {v}` is a raw colour; use a role such as `$surface.raised`, `$text.muted`, `$accent.solid`")));
    }
    if k == "gradient" || k == "shadow" {
        for sub in ["from", "to", "color"] {
            if let Some(c) = v.get(sub)
                && raw_color(c)
            {
                out.push(diag("RAW_COLOR", sev, id, format!("`{k}.{sub}` is a raw colour; use a role token")));
            }
        }
        if k == "shadow" && v.is_object() {
            out.push(diag("RAW_SHADOW", "warning", id, "hand-made shadow: use `$elev.1`…`$elev.4`".into()));
        }
    }
    let nums: Vec<f64> = match v {
        Value::Number(n) => n.as_f64().into_iter().collect(),
        Value::Array(a) => a.iter().filter_map(Value::as_f64).collect(),
        _ => Vec::new(),
    };
    if SPACE_KEYS.contains(&k) {
        for x in &nums {
            if !space.iter().any(|(_, s)| (s - x).abs() < 0.01) {
                let hint = nearest(space, *x).map(|(n, _)| format!(" — use `${n}`")).unwrap_or_default();
                out.push(diag("OFF_SCALE_SPACE", sev, id, format!("`{k}` value {x} is not on the spacing scale{hint}")));
                break;
            }
        }
    }
    if k == "font_size" {
        for x in &nums {
            if !text.iter().any(|(_, s)| (s - x).abs() < 0.01) {
                let hint = nearest(text, *x).map(|(n, _)| format!(" — use `${n}`")).unwrap_or_default();
                out.push(diag("OFF_SCALE_TEXT", sev, id, format!("font size {x} is not on the type scale{hint}")));
            }
        }
    }
    if k == "radius" {
        for x in &nums {
            if !radius.iter().any(|(_, s)| (s - x).abs() < 0.01) {
                let hint = nearest(radius, *x).map(|(n, _)| format!(" — use `${n}`")).unwrap_or_default();
                out.push(diag("OFF_SCALE_RADIUS", sev, id, format!("radius {x} is not on the radius scale{hint}")));
                break;
            }
        }
    }
}

type Visit<'a> = dyn FnMut(&Map<String, Value>, Option<&str>) + 'a;

fn walk(v: &Value, f: &mut Visit<'_>, parent_use: Option<&str>) {
    match v {
        Value::Object(m) => {
            f(m, parent_use);
            let me = m.get("use").and_then(Value::as_str);
            for (k, child) in m {
                if k == "style" || k == "style_unsafe" || k == "states" || k == "layers" {
                    continue;
                }
                if child.is_object() || child.is_array() {
                    walk(child, f, me.or(parent_use));
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                walk(x, f, parent_use);
            }
        }
        _ => {}
    }
}

fn primary_budget(v: &Value, out: &mut Vec<UiDiagnostic>) {
    fn count_primary(v: &Value, top: bool) -> usize {
        match v {
            Value::Object(m) => {
                let container = matches!(
                    m.get("use").and_then(Value::as_str),
                    Some("Panel" | "Toolbar" | "Dialog" | "TopBar" | "InfoCard" | "Popover" | "Card" | "Section")
                );
                if container && !top {
                    return 0;
                }
                let me = usize::from(
                    m.get("use").and_then(Value::as_str) == Some("Button")
                        && m.get("variant").and_then(Value::as_str) == Some("primary"),
                );
                me + m
                    .iter()
                    .filter(|(k, _)| *k != "style")
                    .map(|(_, c)| count_primary(c, false))
                    .sum::<usize>()
            }
            Value::Array(a) => a.iter().map(|x| count_primary(x, false)).sum(),
            _ => 0,
        }
    }
    let mut check = |m: &Map<String, Value>, _p: Option<&str>| {
        if matches!(
            m.get("use").and_then(Value::as_str),
            Some("Panel" | "Toolbar" | "Dialog" | "TopBar" | "InfoCard" | "Popover" | "Section")
        ) {
            let n = count_primary(&Value::Object(m.clone()), true);
            if n > 1 {
                out.push(diag("PRIMARY_BUDGET", "warning",
                    m.get("id").and_then(Value::as_str).unwrap_or("?"),
                    format!("{n} primary buttons in one region; keep one, make the rest `secondary`/`outline`/`ghost`")));
            }
        }
    };
    walk(v, &mut check, None);
}

// ── v2: anti-"AI look" copy checks ───────────────────────────────────────────

const PLACEHOLDER_WORDS: &[&str] = &[
    "lorem", "ipsum", "xxx", "todo", "placeholder", "acme", "john doe", "jane doe", "测试文本", "示例文本",
    "占位", "张三", "李四", "王五", "某某",
];
const AI_COPY_WORDS: &[&str] = &[
    "赋能", "一站式", "极致体验", "无缝", "之旅", "释放潜能", "全新升级", "elevate", "seamless", "unleash",
    "next-gen", "supercharge", "revolutionary", "game-changing",
];
/// Keys whose string values are player-visible copy.
const COPY_KEYS: &[&str] = &[
    "text", "title", "subtitle", "label", "overline", "meta", "caption", "help", "placeholder", "value", "value_text",
    "total_label", "tooltip",
];

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0xFE0F | 0x2700..=0x27BF)
}

fn copy_checks(root: &Value, out: &mut Vec<UiDiagnostic>) {
    fn visit(v: &Value, id: &str, key: Option<&str>, out: &mut Vec<UiDiagnostic>, seen: &mut BTreeSet<(&'static str, String)>) {
        match v {
            Value::Object(m) => {
                let my = m.get("id").and_then(Value::as_str).unwrap_or(id).to_string();
                for (k, c) in m {
                    if matches!(k.as_str(), "style" | "style_unsafe" | "states" | "layers" | "class" | "id" | "use" | "action" | "icon" | "brief") || k.starts_with("bind_") {
                        continue;
                    }
                    visit(c, &my, Some(k.as_str()), out, seen);
                }
            }
            Value::Array(a) => {
                for x in a {
                    visit(x, id, key, out, seen);
                }
            }
            Value::String(t) if key.is_some_and(|k| COPY_KEYS.contains(&k) || k == "items" || k == "resources" || k == "children") => {
                let lower = t.to_lowercase();
                let mut push = |code: &'static str, msg: String| {
                    if seen.insert((code, id.to_string())) {
                        out.push(diag(code, "warning", id, msg));
                    }
                };
                if t.chars().any(is_emoji) {
                    push("EMOJI_IN_TEXT", format!("`{t}` contains emoji; use a built-in icon (`\"icon\": \"warning\"`) instead"));
                }
                if let Some(w) = PLACEHOLDER_WORDS.iter().find(|w| lower.contains(*w)) {
                    push("PLACEHOLDER_TEXT", format!("`{t}` reads as placeholder copy (`{w}`); write sample data that fits the game"));
                }
                if let Some(w) = AI_COPY_WORDS.iter().find(|w| lower.contains(*w)) {
                    push("AI_COPY", format!("`{t}` uses marketing filler (`{w}`); say plainly what the control does"));
                }
            }
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    visit(root, "root", None, out, &mut seen);
}

fn use_of(v: &Value) -> Option<&str> {
    v.get("use").and_then(Value::as_str)
}

/// CARD_IN_CARD and CARD_WALL.
fn card_checks(v: &Value, in_card: bool, out: &mut Vec<UiDiagnostic>) {
    match v {
        Value::Object(m) => {
            let me = use_of(v);
            let is_card = me == Some("Card");
            if is_card && in_card {
                out.push(diag("CARD_IN_CARD", "warning", m.get("id").and_then(Value::as_str).unwrap_or("?"),
                    "card inside a card; use an Inset, a Divider or plain rows for the inner group".into()));
            }
            if let Some(Value::Array(ch)) = m.get("children") {
                let cards = ch.iter().filter(|c| use_of(c) == Some("Card")).count();
                let rows_list = me == Some("List") && m.get("variant").and_then(Value::as_str) == Some("rows");
                let items = if rows_list { 0 } else { ch.iter().filter(|c| use_of(c) == Some("ListItem")).count() };
                if cards >= 5 || items >= 5 {
                    out.push(diag("CARD_WALL", "warning", m.get("id").and_then(Value::as_str).unwrap_or("?"), format!(
                        "{} same-weight cards in a row; dense lists read better as `\"use\": \"List\", \"variant\": \"rows\"` with `priority` on the items",
                        cards.max(items))));
                }
            }
            for (k, c) in m {
                if k == "style" || k == "layers" {
                    continue;
                }
                card_checks(c, in_card || is_card, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                card_checks(x, in_card, out);
            }
        }
        _ => {}
    }
}

fn resource_icons(root: &Value, out: &mut Vec<UiDiagnostic>) {
    let mut f = |m: &Map<String, Value>, _p: Option<&str>| {
        let items = match m.get("use").and_then(Value::as_str) {
            Some("ResourceBar") => m.get("items"),
            Some("TopBar") => m.get("resources"),
            _ => None,
        };
        if let Some(Value::Array(items)) = items {
            let missing = items.iter().filter(|i| i.get("icon").is_none()).count();
            if missing > 0 {
                out.push(diag("ICONLESS_RESOURCES", "info", m.get("id").and_then(Value::as_str).unwrap_or("?"), format!(
                    "{missing} resource(s) without `icon`; players scan icons + numbers, e.g. `\"icon\": \"coin\"`")));
            }
        }
    };
    walk(root, &mut f, None);
}

// ── v2: brief checks ─────────────────────────────────────────────────────────

fn brief_ids(brief: &Value, key: &str) -> Vec<String> {
    match brief.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn brief_source(doc: &Value, root: &Value, strict: bool, out: &mut Vec<UiDiagnostic>) {
    let Some(brief) = doc.get("brief") else {
        if strict {
            out.push(diag("BRIEF_MISSING", "info", "root",
                "no `brief`: add `{ \"job\": …, \"primary\": …, \"mood\": …, \"p1\": [ids] }` so theme choice and review know what matters".into()));
        }
        return;
    };
    if let Some(primary) = brief.get("primary").and_then(Value::as_str) {
        let mut labels = Vec::new();
        let mut f = |m: &Map<String, Value>, _p: Option<&str>| {
            if m.get("use").and_then(Value::as_str) == Some("Button") && m.get("variant").and_then(Value::as_str) == Some("primary") {
                labels.push(m.get("text").or(m.get("label")).and_then(Value::as_str).unwrap_or("").to_string());
            }
        };
        walk(root, &mut f, None);
        let hit = labels.iter().any(|l| l.contains(primary) || primary.contains(l.as_str()) && !l.is_empty());
        if !hit {
            out.push(diag("PRIMARY_MISMATCH", "warning", "root", if labels.is_empty() {
                format!("brief says the main action is `{primary}` but no `variant: \"primary\"` button exists; make that button primary")
            } else {
                format!("brief says the main action is `{primary}`, but the primary button(s) say {labels:?}; make `{primary}` the one primary")
            }));
        }
    }
}

/// Layout-level brief checks: P1 visible on the first screen, P3 not loud.
pub fn lint_brief(doc: &Value, tree: &LayoutTree, theme: &Theme, viewport: [f32; 2]) -> Vec<UiDiagnostic> {
    let mut out = Vec::new();
    let Some(brief) = doc.get("brief") else { return out };
    for id in brief_ids(brief, "p1") {
        match tree.get(&id) {
            None => out.push(diag("P1_HIDDEN", "warning", &id, format!("brief p1 `{id}` is not on screen (no node with that id)"))),
            Some(n) => {
                let r = n.layout_rect;
                let area = r.w.max(0.) * r.h.max(0.);
                if !n.visible || area < 1. || r.y >= viewport[1] || r.x >= viewport[0] || r.y + r.h <= 0. {
                    out.push(diag("P1_HIDDEN", "warning", &id, format!("brief p1 `{id}` is hidden or off the first screen")));
                }
            }
        }
    }
    let tok = |k: &str| theme.tokens.get(k).and_then(Value::as_str).and_then(|s| Color::parse(s).ok());
    let solids: Vec<Color> = ["accent.solid", "danger.solid"].iter().filter_map(|k| tok(k)).collect();
    let close = |a: Color, b: Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() < 0.06;
    for id in brief_ids(brief, "p3") {
        let Some(&start) = tree.by_id.get(&id) else { continue };
        let mut stack = vec![start];
        // One solid fill is a selection marker (active tab/chip); two or more is shouting.
        let mut solid_count = 0;
        while let Some(i) = stack.pop() {
            let n = &tree.nodes[i];
            if n.visible
                && let Some(bg) = n.style.background
                && bg.a > 0.5
                && solids.iter().any(|s| close(*s, bg))
            {
                solid_count += 1;
            }
            stack.extend(n.children.iter().copied());
        }
        if solid_count >= 2 {
            out.push(diag("P3_LOUD", "warning", &id, format!("brief p3 `{id}` uses a solid accent fill; low-priority areas should stay neutral (`variant: \"ghost\"`/`outline`)")));
        }
    }
    out
}

/// Lint the laid-out tree.
pub fn lint_layout(tree: &LayoutTree, theme: &Theme, viewport: [f32; 2]) -> Vec<UiDiagnostic> {
    let mut out = Vec::new();
    let tok = |k: &str| theme.tokens.get(k).and_then(Value::as_str).and_then(|s| Color::parse(s).ok());
    let accents: Vec<Color> = ["accent.solid", "danger.solid"].iter().filter_map(|k| tok(k)).collect();
    let close = |a: Color, b: Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() < 0.06;

    let mut sizes: BTreeMap<i32, usize> = BTreeMap::new();
    let mut accent_area = 0.0_f32;
    for n in tree.nodes.iter().filter(|n| n.visible) {
        let r = n.layout_rect;
        if n.display_text.as_deref().is_some_and(|t| !t.trim().is_empty())
            && matches!(n.kind, NodeKind::Text | NodeKind::RichText | NodeKind::Button)
        {
            *sizes.entry(n.style.font_size.round() as i32).or_default() += 1;
        }
        if let Some(bg) = n.style.background
            && bg.a > 0.5
            && accents.iter().any(|a| close(*a, bg))
        {
            accent_area += r.w.max(0.) * r.h.max(0.);
        }
        if n.interactive
            && n.kind != NodeKind::Input
            && (r.w < 24. || r.h < 24.)
            && r.w > 0.
            && r.h > 0.
        {
            out.push(diag("HIT_TARGET_SMALL", "warning", &n.id, format!("interactive area {:.0}×{:.0} is below 24×24", r.w, r.h)));
        }
    }
    let icons = tree
        .nodes
        .iter()
        .filter(|n| {
            n.visible
                && !n.layers.is_empty()
                && n.layers.iter().all(|l| matches!(l, crate::schema::PaintLayer::Path { .. }))
                && n.layout_rect.y < viewport[1]
                && n.layout_rect.x < viewport[0]
        })
        .count();
    if icons > 40 {
        out.push(diag("ICON_BUDGET", "warning", "root", format!(
            "{icons} vector icons on the first screen; keep ≤ 40 (each is several line draws until PERF-006 batches them)")));
    }
    let screen = (viewport[0] * viewport[1]).max(1.);
    if accent_area / screen > 0.08 {
        out.push(diag("ACCENT_OVERUSE", "warning", "root", format!(
            "accent/danger fills cover {:.0}% of the screen; keep strong colour for the one main action and alerts", 100. * accent_area / screen)));
    }
    if sizes.len() > 6 {
        out.push(diag("TEXT_SIZE_BUDGET", "warning", "root", format!("{} different font sizes on screen; stay within the type scale's few steps", sizes.len())));
    }
    if let (Some(max), Some(body)) = (sizes.keys().max(), mode(&sizes))
        && (*max as f32) < body as f32 * 1.2
        && tree.nodes.len() > 12
    {
        out.push(diag("FLAT_HIERARCHY", "warning", "root", format!(
            "largest text {max}px is barely bigger than body {body}px; add Heading levels")));
    }
    // Ragged edges: siblings in a column whose left edges differ by 1–4 px.
    for n in &tree.nodes {
        if !n.visible || n.children.len() < 2 || n.kind == NodeKind::Stack {
            continue;
        }
        let xs: Vec<f32> = n
            .children
            .iter()
            .map(|&c| &tree.nodes[c])
            .filter(|c| c.visible && c.style.position == crate::schema::PositionMode::Relative)
            .map(|c| c.layout_rect.x)
            .collect();
        if xs.len() >= 2 {
            let lo = xs.iter().cloned().fold(f32::MAX, f32::min);
            let hi = xs.iter().cloned().fold(f32::MIN, f32::max);
            let column_like = n.style.align_items != crate::schema::Align::Center
                && !matches!(n.kind, NodeKind::Row | NodeKind::Button | NodeKind::Grid | NodeKind::TabBar);
            if column_like && hi - lo > 0.5 && hi - lo < 4.5 {
                out.push(diag("MISALIGNED_EDGES", "warning", &n.id, format!("children's left edges differ by {:.1}px", hi - lo)));
            }
        }
    }
    out
}

fn mode(m: &BTreeMap<i32, usize>) -> Option<i32> {
    m.iter().max_by_key(|(_, c)| **c).map(|(k, _)| *k)
}

#[derive(Clone, Debug, Serialize)]
pub struct ReviewScore {
    pub score: i32,
    pub pass: bool,
    pub threshold: i32,
    pub errors: usize,
    pub warnings: usize,
    pub top_fixes: Vec<UiDiagnostic>,
    /// The same top issues as concrete edits: element + property + value (13Labs rule).
    pub fixes: Vec<String>,
    pub by_code: BTreeMap<String, usize>,
}

/// A concrete "element + property + value" edit for a diagnostic.
pub fn fix_for(d: &UiDiagnostic) -> String {
    let id = &d.node_id;
    let after = |s: &str, pat: &str| s.split(pat).nth(1).map(|x| x.split('`').next().unwrap_or("").to_string());
    match d.code {
        "RAW_COLOR" => format!("`{id}`: replace the colour with a role, e.g. `\"$surface.raised\"` / `\"$text.muted\"` / `\"$accent.solid\"`"),
        "OFF_SCALE_SPACE" | "OFF_SCALE_TEXT" | "OFF_SCALE_RADIUS" => match after(&d.message, "use `") {
            Some(tok) => format!("`{id}`: set the value to `\"{tok}\"`"),
            None => format!("`{id}`: snap the value to the scale"),
        },
        "STYLE_ON_COMPONENT" => format!("`{id}`: delete `style` and pick `variant`/`size`/`tone` instead"),
        "HAND_ROLLED_SURFACE" => format!("`{id}`: change to `\"use\": \"Panel\"` (or `Card`/`Inset`) and drop `style.background`"),
        "PRIMARY_BUDGET" => format!("`{id}`: keep one `variant: \"primary\"`; set the others to `\"secondary\"` or `\"outline\"`"),
        "PRIMARY_MISMATCH" => "set `variant: \"primary\"` on the button for the brief's main action; others `secondary`".into(),
        "CARD_WALL" => format!("`{id}`: set `\"variant\": \"rows\"` on the List and give urgent items `\"priority\": \"urgent\"`, old ones `\"read\"`"),
        "CARD_IN_CARD" => format!("`{id}`: change the inner `Card` to `Inset` or plain rows"),
        "EMOJI_IN_TEXT" => format!("`{id}`: remove the emoji and add `\"icon\": \"<name>\"` (see icon list)"),
        "PLACEHOLDER_TEXT" => format!("`{id}`: replace with in-world sample data (place, person, amount, date)"),
        "AI_COPY" => format!("`{id}`: rewrite as a plain verb + object, e.g. `颁布政令`"),
        "ICONLESS_RESOURCES" => format!("`{id}`: add `\"icon\"` to each resource item (coin, grain, paper, people…)"),
        "P1_HIDDEN" => format!("`{id}`: move it into a side column or the top bar so it is visible without scrolling"),
        "P3_LOUD" => format!("`{id}`: set its buttons to `variant: \"ghost\"`/`\"outline\"`"),
        "ACCENT_OVERUSE" => "turn large accent fills into `outline`/`ghost`; keep solid accent for the one main action".into(),
        "FLAT_HIERARCHY" => "add `\"use\": \"Heading\", \"level\": 2` to section titles".into(),
        "TEXT_SIZE_BUDGET" => "remove custom font sizes; use Text `size` steps only".into(),
        "HIT_TARGET_SMALL" => format!("`{id}`: use `size: \"md\"` or larger (≥ 24 px)"),
        "ICON_BUDGET" => "drop decorative icons; keep icons on resources, alerts and primary actions".into(),
        "UNKNOWN_STYLE_KEY" => format!("`{id}`: {}", d.message),
        _ => format!("`{id}`: {}", d.message),
    }
}

/// Deterministic score: start at 100; each code costs per occurrence, capped per code.
pub fn score(diags: &[UiDiagnostic]) -> ReviewScore {
    let mut by_code: BTreeMap<String, (usize, &'static str)> = BTreeMap::new();
    for d in diags {
        let e = by_code.entry(d.code.to_string()).or_insert((0, d.severity));
        e.0 += 1;
        if d.severity == "error" {
            e.1 = "error";
        }
    }
    let mut s = 100_i32;
    for (code, (count, sev)) in &by_code {
        let (each, cap) = match *sev {
            "error" => (10, 30),
            "warning" => (4, 16),
            _ => (1, 4),
        };
        // Low-signal geometry checks weigh less.
        let (each, cap) = if code == "INTERACTIVE_OVERLAP" || code == "MISALIGNED_EDGES" { (2, 8) } else { (each, cap) };
        s -= ((*count as i32) * each).min(cap);
    }
    let errors = diags.iter().filter(|d| d.severity == "error").count();
    let warnings = diags.iter().filter(|d| d.severity == "warning").count();
    let mut top: Vec<UiDiagnostic> = diags.iter().filter(|d| d.severity != "info").cloned().collect();
    // Errors first, then the codes that cost the most points.
    let cost = |c: &str| by_code.get(c).map(|(n, _)| *n).unwrap_or(0);
    top.sort_by_key(|d| (d.severity != "error", std::cmp::Reverse(cost(d.code)), d.code));
    top.truncate(8);
    let fixes = top.iter().map(fix_for).collect();
    let threshold = 75;
    ReviewScore {
        score: s.max(0),
        pass: s >= threshold && errors == 0,
        threshold,
        errors,
        warnings,
        top_fixes: top,
        fixes,
        by_code: by_code.into_iter().map(|(k, (c, _))| (k, c)).collect(),
    }
}

/// Convenience: everything for one render.
pub fn review(raw_doc: &Value, theme: &Theme, tree: &LayoutTree, report: &InspectReport) -> (Vec<UiDiagnostic>, ReviewScore) {
    let mut all = lint_source(raw_doc, theme);
    all.extend(lint_layout(tree, theme, report.viewport));
    all.extend(lint_brief(raw_doc, tree, theme, report.viewport));
    all.extend(report.diagnostics.iter().cloned());
    let s = score(&all);
    (all, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_finds_typos() {
        assert!(suggest("Buton", &["Button", "Badge"]).contains("Button"));
    }
}
