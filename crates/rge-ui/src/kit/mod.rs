//! RGE UI Kit — opinionated defaults so that UIs written from a vague prompt look decent.
//!
//! Layers (see docs/handoff/ui/UI_DESIGN_v1.md):
//! - `theme`: built-in packs + seeds → OKLCH ramps → semantic colour roles + scales.
//! - `classes`: every visual decision of the kit as theme classes (`k-btn--primary`, …).
//! - `luau`: the component library and screen archetypes are **Luau** (`crates/rge-ui/luau/kit.luau`),
//!   run in a sandboxed VM at load / hot-reload; screens may be `.ui.luau` scripts and projects add
//!   components with `kit.define`. Rust keeps the primitives: layout, paint, theme, icons, lint.
//! - `lint`: strict-mode and design rules (`rge-ui/0.2`).
//!
//! Everything here runs once at load / hot-reload and emits ordinary `UiNode`s, so the
//! renderer and the retained-UI work (PERF_DESIGN_v2 §3.8) are unaffected.

pub mod classes;
pub mod color;
pub mod icons;
pub mod lint;
pub mod luau;
pub mod theme;

pub use theme::{PACKS, ThemeSpec, generate};

use crate::schema::Theme;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const STRICT_SCHEMA_VERSION: &str = "rge-ui/0.2";

/// Replace `$token` strings that name numeric tokens (`$space.3`, `$radius.lg`, `$size.sm`) by
/// their values; a `font_size: "$text.X"` also fills `line_height` from `text.X.line`.
fn resolve_numbers(tokens: &BTreeMap<String, Value>, v: &mut Value) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(fs)) = m.get("font_size").cloned()
                && let Some(key) = fs.strip_prefix('$')
                && !m.contains_key("line_height")
                && let Some(lh) = tokens.get(&format!("{key}.line"))
            {
                m.insert("line_height".into(), lh.clone());
            }
            for child in m.values_mut() {
                resolve_numbers(tokens, child);
            }
        }
        Value::Array(a) => {
            for x in a {
                resolve_numbers(tokens, x);
            }
        }
        Value::String(s) => {
            if let Some(key) = s.strip_prefix('$')
                && let Some(t) = tokens.get(key)
                && !t.is_string()
            {
                *v = t.clone();
            }
        }
        _ => {}
    }
}

/// Swap Luau icon primitives for vector icon boxes (or text glyphs).
fn finalize_icons(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("kind").and_then(Value::as_str) == Some("icon") {
                *v = icons::primitive(m);
                return;
            }
            if let Some(Value::Array(ch)) = m.get_mut("children") {
                for c in ch {
                    finalize_icons(c);
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                finalize_icons(x);
            }
        }
        _ => {}
    }
}

pub fn wants_kit(doc: &Value) -> bool {
    let local_components = doc.get("components").and_then(Value::as_object);
    doc.get("schema_version").and_then(Value::as_str) == Some(STRICT_SCHEMA_VERSION)
        || doc.get("theme").and_then(Value::as_str).is_some_and(|t| t.starts_with("kit:"))
        || doc.get("kit").is_some()
        || doc.get("brief").is_some()
        || doc.get("modules").is_some()
        || contains_kit_use(doc.get("root").unwrap_or(&Value::Null), local_components)
}

fn contains_kit_use(v: &Value, local_components: Option<&serde_json::Map<String, Value>>) -> bool {
    match v {
        Value::Object(m) => {
            if let Some(name) = m.get("use").and_then(Value::as_str)
                && !local_components.is_some_and(|c| c.contains_key(name))
            {
                return true;
            }
            m.values().any(|child| contains_kit_use(child, local_components))
        }
        Value::Array(a) => a.iter().any(|child| contains_kit_use(child, local_components)),
        _ => false,
    }
}

/// Parse a `kit:<pack>[?k=v&…]` theme reference into a spec.
/// Supported keys: `mode`, `density`, `radius`, `contrast`, and `<ramp>=<#hex>` seeds.
pub fn parse_kit_ref(s: &str) -> Option<ThemeSpec> {
    let rest = s.strip_prefix("kit:")?;
    let (base, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut spec = ThemeSpec {
        base: Some(base.to_string()),
        ..Default::default()
    };
    for kv in query.split('&').filter(|x| !x.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "mode" => spec.mode = Some(v.into()),
            "density" => spec.density = Some(v.into()),
            "radius" => spec.radius = Some(v.into()),
            "contrast" => spec.contrast = Some(v.into()),
            seed => {
                spec.seeds.insert(seed.into(), v.replace("%23", "#"));
            }
        }
    }
    Some(spec)
}

/// Build the final theme: generated kit theme (if any) overlaid with the theme file's own content.
fn brief_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// Deterministic mood → pack table (Chinese and English keywords). First matching row wins.
pub const VIBE_TABLE: &[(&str, &[&str])] = &[
    ("hud-sci", &["科幻", "赛博", "未来", "太空", "战术", "机甲", "全息", "sci", "cyber", "hud", "space", "tactical", "futur", "neon"]),
    ("ink-dark", &["暗黑", "哥特", "黑暗", "夜", "恐怖", "克苏鲁", "墨", "dark", "gothic", "horror", "night", "noir", "grim"]),
    ("parchment", &["羊皮", "中世纪", "古风", "古典", "领主", "王国", "史诗", "奇幻", "城堡", "文书", "卷轴", "parchment", "medieval", "fantasy", "kingdom", "lord", "manuscript", "scroll"]),
    ("clean-light", &["简洁", "现代", "清爽", "工具", "编辑器", "设置", "clean", "modern", "minimal", "tool", "editor", "settings"]),
];

pub fn pack_from_vibe(mood: &str) -> &'static str {
    let m = mood.to_lowercase();
    VIBE_TABLE
        .iter()
        .find(|(_, words)| words.iter().any(|w| m.contains(w)))
        .map(|(p, _)| *p)
        .unwrap_or("clean-light")
}

pub fn resolve_theme(doc: &Value, file_theme: Option<Value>) -> Result<Option<Theme>> {
    let doc_spec: Option<ThemeSpec> = match doc.get("kit") {
        Some(k) => Some(serde_json::from_value(k.clone()).context("parse document `kit` theme spec")?),
        None => doc.get("theme").and_then(Value::as_str).and_then(parse_kit_ref),
    };
    let file_spec: Option<ThemeSpec> = match file_theme.as_ref().and_then(|t| t.get("kit")) {
        Some(Value::String(s)) => parse_kit_ref(&format!("kit:{}", s.trim_start_matches("kit:"))),
        Some(k) => Some(serde_json::from_value(k.clone()).context("parse theme file `kit` spec")?),
        None => None,
    };
    let mut spec = file_spec.or(doc_spec);
    // v2 brief: no explicit theme → pick a pack from the mood words; density flows through.
    if let Some(brief) = doc.get("brief") {
        if spec.is_none() && file_theme.is_none() {
            spec = Some(ThemeSpec {
                base: Some(pack_from_vibe(&brief_text(brief.get("mood"))).into()),
                ..Default::default()
            });
        }
        if let Some(sp) = spec.as_mut()
            && sp.density.is_none()
            && let Some(d) = brief.get("density").and_then(Value::as_str)
        {
            sp.density = Some(d.to_string());
        }
    }
    match (spec, file_theme) {
        (None, None) => Ok(None),
        (None, Some(ft)) => Ok(Some(serde_json::from_value(ft).context("parse UI theme")?)),
        (Some(spec), file) => {
            let mut base = generate(&spec)?;
            if let Some(ft) = file {
                let overlay: Theme = serde_json::from_value(ft).context("parse UI theme overlay")?;
                overlay_theme(&mut base, overlay);
            }
            Ok(Some(base))
        }
    }
}

fn overlay_theme(base: &mut Theme, o: Theme) {
    if !o.name.is_empty() {
        base.name = o.name;
    }
    base.fonts.extend(o.fonts);
    if o.default_font.is_some() {
        base.default_font = o.default_font;
    }
    base.tokens.extend(o.tokens);
    base.images.extend(o.images);
    base.shaders.extend(o.shaders);
    for (k, v) in o.classes {
        base.classes.entry(k).or_default().merge_from(&v);
    }
    base.class_states.extend(o.class_states);
    base.class_layers.extend(o.class_layers);
    base.class_foreground_layers.extend(o.class_foreground_layers);
    base.components.extend(o.components);
    base.font_stacks.extend(o.font_stacks);
}

/// Expand all kit sugar in a raw document value (before it is deserialised into `UiDocument`).
pub fn preprocess(doc: &mut Value, theme: &Theme, lua: &luau::UiLua) -> Result<()> {
    // Project component modules (`"modules": ["./components"]`) may `kit.define` new components.
    if let Some(Value::Array(mods)) = doc.get("modules") {
        let mods: Vec<String> = mods.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        lua.require_modules(&mods)?;
    }
    let kit_theme = theme.tokens.contains_key("kit.pack");
    let ornate = matches!(theme.tokens.get("kit.pack").and_then(Value::as_str), Some("parchment") | Some("ink-dark"));
    *doc = lua.expand_document(doc, ornate, kit_theme).context("expand UI kit components (Luau)")?;
    if let Some(root) = doc.get_mut("root") {
        finalize_icons(root);
        resolve_numbers(&theme.tokens, root);
    }
    if let Value::Object(m) = doc {
        m.remove("kit");
        m.remove("brief");
        m.remove("modules");
        if let Some(Value::String(t)) = m.get("theme")
            && t.starts_with("kit:")
        {
            m.remove("theme");
        }
        if m.get("schema_version").and_then(Value::as_str) == Some(STRICT_SCHEMA_VERSION) {
            m.insert("schema_version".into(), Value::String(crate::schema::UI_SCHEMA_VERSION.into()));
        }
    }
    Ok(())
}

pub fn resolve_font_stacks(theme: &mut Theme, available: &dyn Fn(&str) -> bool) {
    if theme.font_stacks.is_empty() {
        return;
    }
    let mut resolved: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (alias, stack) in &theme.font_stacks {
        resolved.insert(alias.clone(), stack.iter().find(|f| available(f)).cloned());
    }
    let map = |f: &mut Option<String>| {
        if let Some(name) = f.as_ref()
            && let Some(r) = resolved.get(name)
        {
            *f = r.clone();
        }
    };
    map(&mut theme.default_font);
    for patch in theme.classes.values_mut() {
        map(&mut patch.font_family);
    }
    for st in theme.class_states.values_mut() {
        for p in [&mut st.hover, &mut st.active, &mut st.focus, &mut st.disabled].into_iter().flatten() {
            map(&mut p.font_family);
        }
    }
}

/// A component catalogue for agents (`agf ui kit-catalog`): names + archetypes + packs.
pub fn catalog() -> Value {
    let (components, archetypes) = luau::UiLua::new(Path::new("."))
        .and_then(|l| Ok((l.names()?, l.archetypes()?)))
        .unwrap_or_default();
    serde_json::json!({
        "packs": PACKS,
        "components": components,
        "archetypes": archetypes,
        "icons": icons::ICONS,
        "space": theme::SPACE_STEPS.iter().map(|(k, v)| (k.to_string(), *v)).collect::<BTreeMap<_, _>>(),
        "text": theme::TEXT_STEPS.iter().map(|(k, s, _)| (k.to_string(), *s)).collect::<BTreeMap<_, _>>(),
    })
}

