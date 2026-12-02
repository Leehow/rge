//! The kit's style classes. Every visual decision of the default UI lives here, expressed only
//! in colour roles (`$surface.raised`) and scale values, so a theme swap restyles everything.
//!
//! Only batch-friendly primitives are used (SDF quads, borders, analytic shadows, paths, glyphs):
//! no custom WGSL, no images, no backdrop blur — see PERF_DESIGN_v2 §3.8.

use super::theme::{ClassCtx, FONT_BODY, FONT_DISPLAY, layers, patch, states};
use crate::schema::{Color, Theme};
use anyhow::Result;
use serde_json::{Value, json};

fn hex(c: Color) -> String {
    super::color::hex(c)
}

/// Lighten/darken a colour in OKLCH lightness (for sheen gradients).
fn shade(c: Color, dl: f32) -> Color {
    let mut o = super::color::to_oklch(c);
    o.l = (o.l + dl).clamp(0., 1.);
    let mut out = super::color::from_oklch(o);
    out.a = c.a;
    out
}

pub fn install(theme: &mut Theme, x: &ClassCtx) -> Result<()> {
    let s = x.scales;
    let mut add = |name: &str, v: Value| {
        theme.classes.insert(name.to_string(), patch(v));
    };

    let surface_grad = |role: &str| -> Value {
        if x.sheen > 0. {
            let c = x.c(role);
            json!({ "from": hex(shade(c, x.sheen)), "to": hex(shade(c, -x.sheen * 0.6)), "angle_deg": 90. })
        } else {
            Value::Null
        }
    };

    // ── Base text ────────────────────────────────────────────────────────────
    add("k-root", json!({
        "background": "$surface.canvas", "color": "$text.primary",
        "font_family": FONT_BODY, "font_size": s.fs("base"), "line_height": s.lh("base")
    }));
    add("k-text", json!({
        "color": "$text.primary", "font_family": FONT_BODY,
        "font_size": s.fs("base"), "line_height": s.lh("base")
    }));
    for (tone, role) in [
        ("secondary", "$text.secondary"),
        ("muted", "$text.muted"),
        ("accent", "$accent.text"),
        ("danger", "$danger.text"),
        ("success", "$success.text"),
        ("warning", "$warning.text"),
        ("info", "$info.text"),
        ("on-chrome", "$chrome.text"),
        ("chrome-muted", "$chrome.muted"),
        ("chrome-accent", "$chrome.accent"),
        ("on-accent", "$text.on_accent"),
    ] {
        add(&format!("k-text--{tone}"), json!({ "color": role }));
    }
    for size in ["xs", "sm", "base", "lg", "xl", "2xl", "3xl"] {
        add(&format!("k-text--{size}"), json!({ "font_size": s.fs(size), "line_height": s.lh(size) }));
    }
    add("k-text--center", json!({ "text_align": "center" }));
    add("k-text--right", json!({ "text_align": "right" }));
    add("k-strong", json!({ "font_weight": 700 }));
    add("k-medium", json!({ "font_weight": x.medium_weight }));
    let dw = x.display_weight;
    add("k-h1", json!({ "font_family": FONT_DISPLAY, "font_weight": dw, "font_size": s.fs("2xl"), "line_height": s.lh("2xl"), "color": "$text.primary" }));
    add("k-h2", json!({ "font_family": FONT_DISPLAY, "font_weight": dw, "font_size": s.fs("xl"), "line_height": s.lh("xl"), "color": "$text.primary" }));
    add("k-h3", json!({ "font_family": FONT_DISPLAY, "font_weight": dw.min(700), "font_size": s.fs("lg"), "line_height": s.lh("lg"), "color": "$text.primary" }));
    add("k-h4", json!({ "font_family": FONT_DISPLAY, "font_weight": 700, "font_size": s.fs("base"), "line_height": s.lh("base"), "color": "$text.primary" }));
    add("k-overline", json!({ "font_size": s.fs("xs"), "line_height": s.lh("xs"), "font_weight": x.medium_weight, "color": "$accent.text" }));
    add("k-label", json!({ "font_size": s.fs("sm"), "line_height": s.lh("sm"), "font_weight": x.medium_weight, "color": "$text.secondary" }));
    add("k-caption", json!({ "font_size": s.fs("xs"), "line_height": s.lh("xs"), "color": "$text.muted" }));
    add("k-numeric", json!({ "font_weight": 700 }));

    // ── Layout ───────────────────────────────────────────────────────────────
    add("k-fill", json!({ "flex_grow": 1., "flex_shrink": 1., "min_width": 0., "min_height": 0. }));
    add("k-full", json!({ "width": "100%" }));

    // ── Surfaces ─────────────────────────────────────────────────────────────
    let mut panel = json!({
        "background": "$surface.base", "border_width": 1., "border_color": "$border.subtle",
        "radius": s.r("lg"), "padding": s.sp("4"), "gap": s.sp("3"),
        "shadow": elev(x, 1)
    });
    let g = surface_grad("surface.base");
    if !g.is_null() {
        panel["gradient"] = g;
    }
    add("k-panel", panel);
    add("k-panel--plain", json!({ "shadow": elev(x, 0), "border_width": 0. }));
    add("k-panel--framed", json!({ "border_color": "$border.default", "shadow": elev(x, 2) }));
    add("k-panel-header", json!({
        "align_items": "center", "justify_content": "space_between", "gap": s.sp("2"), "flex_shrink": 0.
    }));
    add("k-panel-body", json!({ "gap": s.sp("3"), "flex_grow": 1., "min_height": 0. }));
    add("k-panel-body--scroll", json!({ "overflow": "scroll", "flex_shrink": 1. }));
    add("k-panel-footer", json!({ "gap": s.sp("2"), "align_items": "center", "flex_shrink": 0. }));

    let mut card = json!({
        "background": "$surface.raised", "border_width": 1., "border_color": "$border.subtle",
        "radius": s.r("md"), "padding": [s.sp("3"), s.sp("3")], "gap": s.sp("1"), "flex_shrink": 0.
    });
    let g = surface_grad("surface.raised");
    if !g.is_null() {
        card["gradient"] = g;
    }
    add("k-card", card);
    add("k-card--interactive", json!({ "transition_ms": 120. }));
    add("k-card--selected", json!({ "background": "$surface.selected", "gradient": { "from": "$surface.selected", "to": "$surface.selected", "angle_deg": 90. }, "border_color": "$accent.border" }));
    add("k-card--flat", json!({ "background": "$surface.sunken", "gradient": { "from": "$surface.sunken", "to": "$surface.sunken", "angle_deg": 90. }, "border_color": "$border.subtle" }));
    add("k-inset", json!({
        "background": "$surface.sunken", "border_width": 1., "border_color": "$border.subtle",
        "radius": s.r("md"), "padding": s.sp("3"), "gap": s.sp("2")
    }));
    add("k-section", json!({ "gap": s.sp("2"), "flex_shrink": 0. }));
    add("k-overlay", json!({
        "background": "$surface.overlay", "border_width": 1., "border_color": "$border.default",
        "radius": s.r("lg"), "padding": [s.sp("3"), s.sp("4")], "gap": s.sp("1.5"),
        "shadow": elev(x, 3)
    }));
    add("k-scrim", json!({ "background": "$scrim" }));
    add("k-divider", json!({ "height": 1., "background": "$border.subtle", "flex_shrink": 0., "width": "100%" }));
    add("k-divider--strong", json!({ "background": "$border.default" }));
    add("k-divider-v", json!({ "width": 1., "height": s.size("sm") - 8., "background": "$border.subtle", "flex_shrink": 0. }));
    add("k-divider-v--chrome", json!({ "background": "$chrome.border" }));
    add("k-ornament", json!({ "width": 7., "height": 7., "flex_shrink": 0. }));
    add("k-rule-line", json!({ "height": 1., "flex_grow": 1., "background": "$border.default" }));

    // ── Buttons ──────────────────────────────────────────────────────────────
    add("k-btn", json!({
        "height": s.size("md"), "padding": [0., s.sp("3")], "radius": s.r("md"),
        "font_family": FONT_BODY, "font_size": s.fs("sm"), "line_height": s.lh("sm"), "font_weight": x.medium_weight,
        "gap": s.sp("1.5"), "border_width": 1., "align_items": "center", "justify_content": "center",
        "flex_shrink": 0., "transition_ms": 120.
    }));
    let solid_btn = |role: &str| -> Value {
        let c = x.c(&format!("{role}.solid"));
        let mut v = json!({
            "background": format!("${role}.solid"), "border_color": format!("${role}.solid"),
            "color": format!("$text.on_{role}")
        });
        if x.sheen > 0. {
            v["gradient"] = json!({ "from": hex(shade(c, x.sheen * 1.6)), "to": hex(shade(c, -x.sheen)), "angle_deg": 90. });
            v["border_color"] = json!(hex(shade(c, -0.08)));
        }
        v
    };
    add("k-btn--primary", solid_btn("accent"));
    add("k-btn--danger", solid_btn("danger"));
    add("k-btn--secondary", json!({ "background": "$surface.raised", "border_color": "$border.default", "color": "$text.primary" }));
    add("k-btn--outline", json!({ "background": "#00000000", "border_color": "$accent.border", "color": "$accent.text" }));
    add("k-btn--ghost", json!({ "background": "#00000000", "border_color": "#00000000", "color": "$text.secondary" }));
    add("k-btn--chrome", json!({ "background": "$chrome.raised", "border_color": "$chrome.border", "color": "$chrome.text" }));
    add("k-btn--chrome-ghost", json!({ "background": "#00000000", "border_color": "#00000000", "color": "$chrome.text" }));
    add("k-btn--sm", json!({ "height": s.size("sm"), "padding": [0., s.sp("2")], "font_size": s.fs("xs"), "line_height": s.lh("xs"), "radius": s.r("sm") }));
    add("k-btn--lg", json!({ "height": s.size("lg"), "padding": [0., s.sp("4")], "font_size": s.fs("base"), "line_height": s.lh("base") }));
    add("k-btn--block", json!({ "width": "100%" }));
    add("k-btn--icon", json!({ "padding": 0. }));
    add("k-btn--icon-sm", json!({ "width": s.size("sm") }));
    add("k-btn--icon-md", json!({ "width": s.size("md") }));
    add("k-btn--icon-lg", json!({ "width": s.size("lg") }));

    // Chips (toggle-like small buttons: tabs on bars, layer toggles)
    add("k-chip", json!({
        "height": s.size("sm"), "padding": [0., s.sp("2")], "radius": s.r("md"),
        "font_size": s.fs("xs"), "line_height": s.lh("xs"), "font_weight": x.medium_weight, "border_width": 1.,
        "background": "#00000000", "border_color": "$border.default", "color": "$text.secondary",
        "flex_shrink": 0., "transition_ms": 120.
    }));
    add("k-chip--chrome", json!({ "border_color": "$chrome.border", "color": "$chrome.text" }));
    add("k-chip--active", json!({ "background": "$accent.solid", "border_color": "$accent.solid", "color": "$text.on_accent" }));

    // ── Form controls ────────────────────────────────────────────────────────
    add("k-input", json!({
        "height": s.size("md"), "padding": [0., s.sp("3")], "radius": s.r("md"),
        "background": "$surface.raised", "border_width": 1., "border_color": "$border.default",
        "color": "$text.primary", "font_size": s.fs("sm"), "line_height": s.lh("sm"), "font_family": FONT_BODY
    }));
    add("k-select", json!({
        "height": s.size("md"), "padding": [0., s.sp("3")], "radius": s.r("md"),
        "background": "$surface.raised", "border_width": 1., "border_color": "$border.default",
        "color": "$text.primary", "font_size": s.fs("sm"), "line_height": s.lh("sm"), "font_weight": 400,
        "justify_content": "space_between", "align_items": "center", "gap": s.sp("2"), "flex_shrink": 0.
    }));
    add("k-select--sm", json!({ "height": s.size("sm"), "font_size": s.fs("xs") }));
    add("k-slider", json!({
        "width": 0., "height": 24., "flex_grow": 1., "flex_shrink": 1., "min_width": 80.,
        "accent_color": "$accent.solid", "track_color": "$border.subtle", "border_color": "$border.default",
        "thumb_color": "$surface.raised", "trail_color": "$accent.solid"
    }));
    add("k-switch", json!({
        "width": 44., "height": 24., "flex_shrink": 0.,
        "accent_color": "$accent.solid", "track_color": "$border.default", "border_color": "$border.default",
        "thumb_color": "$surface.raised"
    }));
    add("k-tabs", json!({
        "height": s.size("md"), "radius": s.r("md"), "font_size": s.fs("sm"), "font_weight": x.medium_weight,
        "font_family": FONT_BODY,
        "track_color": "$surface.sunken", "border_color": "$border.subtle", "border_width": 1.,
        "accent_color": "$accent.solid", "thumb_color": "$surface.raised", "color": "$text.primary",
        "flex_shrink": 0.
    }));
    add("k-progress", json!({
        "height": 6., "radius": s.r("full"), "width": "100%",
        "accent_color": "$accent.solid", "track_color": "$surface.sunken", "border_color": "$border.subtle",
        "flex_shrink": 0.
    }));
    for tone in ["danger", "success", "warning", "info"] {
        add(&format!("k-progress--{tone}"), json!({ "accent_color": format!("${tone}.solid") }));
    }
    add("k-field", json!({ "gap": s.sp("1.5"), "flex_shrink": 0. }));
    add("k-field-row", json!({ "gap": s.sp("2"), "align_items": "center", "flex_shrink": 0. }));
    add("k-value-box", json!({
        "height": s.size("sm"), "min_width": 56., "padding": [0., s.sp("2")], "radius": s.r("md"),
        "background": "$surface.raised", "border_width": 1., "border_color": "$border.default",
        "align_items": "center", "justify_content": "center", "flex_shrink": 0.
    }));

    // ── Display ──────────────────────────────────────────────────────────────
    add("k-badge", json!({
        "height": 20., "padding": [0., s.sp("2")], "radius": s.r("sm"), "border_width": 1.,
        "font_size": s.fs("xs"), "line_height": s.lh("xs"), "font_weight": x.medium_weight,
        "background": "$surface.sunken", "border_color": "$border.subtle", "color": "$text.secondary",
        "align_items": "center", "justify_content": "center", "flex_shrink": 0.
    }));
    for tone in ["accent", "danger", "success", "warning", "info"] {
        add(&format!("k-badge--{tone}"), json!({
            "background": format!("${tone}.subtle"), "border_color": format!("${tone}.border"), "color": format!("${tone}.text")
        }));
        add(&format!("k-badge--solid-{tone}"), json!({
            "background": format!("${tone}.solid"), "border_color": format!("${tone}.solid"), "color": format!("$text.on_{tone}")
        }));
    }
    add("k-dot", json!({ "width": 8., "height": 8., "radius": 4., "flex_shrink": 0., "background": "$border.strong" }));
    for tone in ["accent", "danger", "success", "warning", "info"] {
        add(&format!("k-dot--{tone}"), json!({ "background": format!("${tone}.solid") }));
    }
    add("k-stat", json!({ "gap": s.sp("0.5"), "flex_shrink": 0. }));
    add("k-stat-value", json!({
        "font_family": FONT_DISPLAY, "font_size": s.fs("xl"), "line_height": s.lh("xl"), "font_weight": 700, "color": "$text.primary"
    }));
    add("k-kv", json!({ "gap": s.sp("4"), "flex_wrap": true, "row_gap": s.sp("2"), "flex_shrink": 0. }));
    add("k-kv-item", json!({ "gap": 0., "flex_shrink": 0. }));
    add("k-avatar", json!({
        "width": 36., "height": 36., "radius": 18., "background": "$accent.subtle", "border_width": 1., "border_color": "$accent.border",
        "align_items": "center", "justify_content": "center", "flex_shrink": 0.
    }));
    add("k-icon", json!({ "font_size": s.fs("sm"), "line_height": s.lh("sm"), "color": "$text.secondary", "flex_shrink": 0. }));
    add("k-empty", json!({ "padding": s.sp("6"), "gap": s.sp("2"), "align_items": "center", "justify_content": "center", "flex_grow": 1. }));

    // ── Lists ────────────────────────────────────────────────────────────────
    add("k-list", json!({ "gap": s.sp("2"), "flex_shrink": 0. }));
    add("k-scroll", json!({ "flex_grow": 1., "flex_shrink": 1., "min_height": 0., "overflow": "scroll", "gap": s.sp("2") }));
    let mut item = json!({
        "background": "$surface.raised", "border_width": 1., "border_color": "$border.subtle",
        "radius": s.r("md"), "padding": [s.sp("2"), s.sp("3")], "gap": s.sp("3"),
        "align_items": "start", "flex_shrink": 0., "width": "100%", "transition_ms": 120.
    });
    let g = surface_grad("surface.raised");
    if !g.is_null() {
        item["gradient"] = g;
    }
    add("k-list-item", item);
    add("k-list-item--selected", json!({ "background": "$surface.selected", "gradient": { "from": "$surface.selected", "to": "$surface.selected", "angle_deg": 90. }, "border_color": "$accent.border" }));
    add("k-list-item--plain", json!({ "background": "#00000000", "gradient": { "from": "#00000000", "to": "#00000000", "angle_deg": 90. }, "border_color": "#00000000", "radius": 0. }));
    add("k-list-item-body", json!({ "gap": s.sp("0.5"), "flex_grow": 1., "flex_shrink": 1., "min_width": 0. }));
    add("k-list-item-lead", json!({ "padding": [s.sp("1.5"), 0., 0., 0.], "flex_shrink": 0. }));
    add("k-list-item--urgent", json!({ "border_color": "$danger.border" }));
    // Dense lists: divider-separated rows instead of a wall of cards.
    add("k-list--rows", json!({ "gap": 0. }));
    add("k-list-row", json!({
        "padding": [s.sp("2"), s.sp("2"), s.sp("2"), 0.], "gap": s.sp("2"), "align_items": "start",
        "flex_shrink": 0., "width": "100%", "radius": s.r("sm"), "transition_ms": 120.
    }));
    add("k-rail", json!({ "width": 3., "align_self": "stretch", "radius": 1.5, "flex_shrink": 0., "background": "#00000000" }));
    for tone in ["danger", "warning", "accent", "info"] {
        add(&format!("k-rail--{tone}"), json!({ "background": format!("${tone}.solid") }));
    }
    add("k-icon-box", json!({ "flex_shrink": 0. }));
    add("k-list-item-icon", json!({ "padding": [2., 0., 0., 0.], "flex_shrink": 0. }));

    // ── Alerts (CK3/Victoria-style stack over the map) ──────────────────────
    add("k-alerts", json!({ "gap": s.sp("1.5"), "align_items": "end", "flex_shrink": 0. }));
    add("k-alert", json!({
        "height": s.size("sm") + 4., "padding": [0., s.sp("3"), 0., s.sp("2")], "gap": s.sp("1.5"),
        "align_items": "center", "radius": s.r("full"), "border_width": 1., "border_color": "$border.default",
        "background": "$surface.overlay", "shadow": elev(x, 2), "flex_shrink": 0., "transition_ms": 120.
    }));
    for tone in ["danger", "warning", "info", "success", "accent"] {
        add(&format!("k-alert--{tone}"), json!({ "border_color": format!("${tone}.border") }));
    }
    add("k-alert-count", json!({
        "min_width": 18., "height": 18., "padding": [0., s.sp("1")], "radius": 9., "align_items": "center",
        "justify_content": "center", "background": "$danger.solid", "flex_shrink": 0.
    }));

    // ── Breakdown (where a number comes from) ───────────────────────────────
    add("k-breakdown", json!({ "gap": s.sp("1"), "flex_shrink": 0., "width": "100%" }));
    add("k-breakdown-row", json!({ "justify_content": "space_between", "align_items": "center", "gap": s.sp("3"), "width": "100%", "flex_shrink": 0. }));

    // ── App chrome ───────────────────────────────────────────────────────────
    add("k-topbar", json!({
        "height": 48., "padding": [0., s.sp("4")], "gap": s.sp("4"), "align_items": "center",
        "background": "$chrome.bg", "flex_shrink": 0., "width": "100%"
    }));
    add("k-topbar-title", json!({
        "font_family": FONT_DISPLAY, "font_weight": x.display_weight, "font_size": s.fs("lg"), "line_height": s.lh("lg"),
        "color": "$chrome.accent", "flex_shrink": 0.
    }));
    add("k-resource", json!({ "gap": s.sp("1"), "align_items": "center", "flex_shrink": 0. }));
    add("k-resource-label", json!({ "font_size": s.fs("xs"), "line_height": s.lh("xs"), "color": "$chrome.muted" }));
    add("k-resource-value", json!({ "font_size": s.fs("sm"), "line_height": s.lh("sm"), "font_weight": 700, "color": "$chrome.text" }));
    add("k-bottombar", json!({
        "height": 44., "padding": [0., s.sp("4")], "gap": s.sp("2"), "align_items": "center",
        "background": "$chrome.bg", "flex_shrink": 0., "width": "100%"
    }));
    add("k-toolbar", json!({ "gap": s.sp("1.5"), "align_items": "center", "flex_shrink": 0. }));
    add("k-viewport-frame", json!({
        "radius": s.r("lg"), "border_width": 1., "border_color": "$chrome.border", "overflow": "hidden",
        "flex_grow": 1., "min_width": 0., "min_height": 0.
    }));

    // ── States ───────────────────────────────────────────────────────────────
    let hov = |v: Value| states(json!({ "hover": v }));
    let st = &mut theme.class_states;
    let primary_hover = {
        let c = x.c("accent.solid_hover");
        if x.sheen > 0. {
            json!({ "gradient": { "from": hex(shade(c, x.sheen * 1.6)), "to": hex(shade(c, -x.sheen)), "angle_deg": 90. }, "background": "$accent.solid_hover" })
        } else {
            json!({ "background": "$accent.solid_hover", "border_color": "$accent.solid_hover" })
        }
    };
    st.insert("k-btn--primary".into(), hov(primary_hover));
    st.insert("k-btn--danger".into(), hov(json!({ "background": "$danger.solid_hover", "gradient": { "from": "$danger.solid_hover", "to": "$danger.solid_hover", "angle_deg": 90. } })));
    st.insert("k-btn--secondary".into(), hov(json!({ "background": "$surface.hover", "border_color": "$border.strong" })));
    st.insert("k-btn--outline".into(), hov(json!({ "background": "$accent.subtle" })));
    st.insert("k-btn--ghost".into(), hov(json!({ "background": "$surface.hover", "color": "$text.primary" })));
    st.insert("k-btn--chrome".into(), hov(json!({ "border_color": "$chrome.accent" })));
    st.insert("k-btn--chrome-ghost".into(), hov(json!({ "background": "$chrome.raised" })));
    st.insert("k-chip".into(), hov(json!({ "border_color": "$border.strong", "color": "$text.primary" })));
    st.insert("k-chip--chrome".into(), hov(json!({ "border_color": "$chrome.accent", "color": "$chrome.text" })));
    st.insert("k-card--interactive".into(), hov(json!({ "border_color": "$border.strong" })));
    st.insert("k-list-item".into(), hov(json!({ "border_color": "$border.default" })));
    st.insert("k-list-row".into(), hov(json!({ "background": "$surface.hover" })));
    st.insert("k-alert".into(), hov(json!({ "background": "$surface.hover", "border_color": "$border.strong" })));
    st.insert("k-input".into(), states(json!({ "focus": { "border_color": "$accent.solid" }, "hover": { "border_color": "$border.strong" } })));
    st.insert("k-select".into(), hov(json!({ "border_color": "$border.strong" })));

    // ── Ornament layers (ornate packs only) ──────────────────────────────────
    if x.ornate {
        // Inner rule a few px inside framed panels and overlays (book-plate look).
        theme.class_foreground_layers.insert(
            "k-panel--framed".into(),
            layers(json!([{ "kind": "quad", "border_width": 1., "border_color": "$border.subtle",
                "radius": (s.r("lg") - 2.).max(0.), "outset": [-4., -4., -4., -4.] }])),
        );
        theme.class_foreground_layers.insert(
            "k-overlay".into(),
            layers(json!([{ "kind": "quad", "border_width": 1., "border_color": "$border.subtle",
                "radius": (s.r("lg") - 2.).max(0.), "outset": [-3., -3., -3., -3.] }])),
        );
    }
    theme.class_layers.insert(
        "k-ornament".into(),
        layers(json!([{ "kind": "path", "points": [[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5], [0.5, 0.0]],
            "thickness": 1.2, "color": "$border.strong" }])),
    );
    let _ = x.dark;
    Ok(())
}

fn elev(x: &ClassCtx, level: u8) -> Value {
    let base = x.c("shadow");
    let (y, blur, a) = match level {
        0 => (0., 0., 0.),
        1 => (1., 3., 0.14),
        2 => (2., 8., 0.18),
        3 => (6., 18., 0.24),
        _ => (12., 32., 0.30),
    };
    let a = if x.dark { (a * 2.2_f32).min(0.6) } else { a };
    json!({ "color": hex(base.with_alpha(a)), "offset": [0., y], "blur": blur, "spread": 0. })
}
