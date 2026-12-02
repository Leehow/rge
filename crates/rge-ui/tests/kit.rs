//! UI kit: every example screen expands, lays out and passes the design review in every pack;
//! strict mode catches hand-rolled styling.

use rge_ui::UiEngine;
use rge_ui::kit;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ui-kit")
}

fn load(doc: Value, pack: Option<&str>) -> UiEngine {
    let theme = pack.map(|p| json!({ "kit": p }));
    UiEngine::from_values(doc, theme, examples()).expect("kit document loads")
}

/// Load an example screen (`.ui.json` or `.ui.luau`) under a forced kit pack.
fn load_file(file: &str, pack: &str) -> UiEngine {
    let path = examples().join(file);
    let theme = Some(json!({ "kit": pack }));
    if file.ends_with(".luau") {
        let lua = kit::luau::UiLua::new(&examples()).unwrap();
        let raw = lua.run_screen(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        UiEngine::from_values_with(raw, theme, examples(), Some(lua)).expect("luau screen loads")
    } else {
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        UiEngine::from_values(raw, theme, examples()).expect("kit document loads")
    }
}

#[test]
fn example_screens_pass_review_in_every_pack() {
    for file in ["lord-council.ui.luau", "main-menu.ui.json", "settings.ui.json", "tactical-hud.ui.json", "dialogue.ui.json"] {
        for pack in kit::PACKS {
            let mut e = load_file(file, pack);
            for size in [[1280., 720.], [1920., 1080.]] {
                let (diags, score) = e.review(size, 1.0);
                let bad: Vec<_> = diags.iter().filter(|d| d.severity != "info").collect();
                assert!(
                    score.pass && score.score >= 90,
                    "{file} / {pack} / {size:?}: score {} {:#?}",
                    score.score,
                    bad
                );
            }
        }
    }
}

#[test]
fn every_component_expands() {
    let lua = kit::luau::UiLua::new(&examples()).unwrap();
    let archetypes = lua.archetypes().unwrap();
    let mut children = Vec::new();
    for name in lua.names().unwrap() {
        if archetypes.contains(&name) {
            continue;
        }
        children.push(json!({ "use": name, "text": "示例", "title": "标题", "label": "标签",
            "items": [["键", "值"]], "value": 1, "slots": [ { "icon": "✦" } ] }));
    }
    let doc = json!({ "schema_version": "rge-ui/0.2", "theme": "kit:clean-light",
        "root": { "use": "Stack", "children": children } });
    let mut e = load(doc, None);
    let _ = e.frame([1280., 720.], 1.0, Default::default());
}

#[test]
fn archetypes_expand_with_empty_slots() {
    for name in kit::luau::UiLua::new(&examples()).unwrap().archetypes().unwrap() {
        let doc = json!({ "schema_version": "rge-ui/0.2", "theme": "kit:parchment", "root": { "use": name } });
        let mut e = load(doc, None);
        let _ = e.frame([1280., 720.], 1.0, Default::default());
    }
}

#[test]
fn strict_mode_flags_raw_values() {
    let doc = json!({
        "schema_version": "rge-ui/0.2",
        "theme": "kit:parchment",
        "root": { "id": "root", "kind": "column", "children": [
            { "id": "box", "kind": "column", "style": { "background": "#ffeecc", "padding": 7, "font_size": 15, "colr": "$text.primary" } },
            { "id": "ok", "kind": "column", "style": { "padding": "$space.3", "gap": "$space.2" } },
            { "id": "card", "use": "Card", "title": "x", "style": { "background": "$surface.raised" } }
        ]}
    });
    let mut e = load(doc, None);
    let (diags, score) = e.review([1280., 720.], 1.0);
    let codes: Vec<_> = diags.iter().map(|d| (d.code, d.node_id.as_str())).collect();
    for want in [("RAW_COLOR", "box"), ("OFF_SCALE_SPACE", "box"), ("OFF_SCALE_TEXT", "box"), ("UNKNOWN_STYLE_KEY", "box"), ("STYLE_ON_COMPONENT", "card")] {
        assert!(codes.contains(&want), "missing {want:?} in {codes:?}");
    }
    assert!(!codes.iter().any(|(_, n)| *n == "ok"), "token values must pass: {codes:?}");
    assert!(!score.pass);
}

#[test]
fn token_numbers_resolve() {
    let doc = json!({
        "theme": "kit:clean-light",
        "root": { "id": "root", "kind": "column", "style": { "padding": "$space.4", "gap": "$space.2" }, "children": [
            { "id": "t", "kind": "text", "text": "hi", "style": { "font_size": "$text.lg" } }
        ]}
    });
    let e = load(doc, None);
    let root = &e.doc.root;
    assert_eq!(root.style.gap, Some(8.));
    let t = root.find("t").unwrap();
    assert_eq!(t.style.font_size, Some(16.));
    assert_eq!(t.style.line_height, Some(24.));
    // Plain text node in a kit theme gets the kit text class by default.
    assert_eq!(t.class.as_deref(), Some("k-text"));
}

#[test]
fn legacy_documents_are_untouched() {
    let doc = json!({ "schema_version": "rge-ui/0.1", "root": { "id": "root", "kind": "text", "text": "x" } });
    let e = UiEngine::from_values(doc, None, PathBuf::from(".")).unwrap();
    assert!(e.kit_source.is_none());
    assert!(e.doc.root.class.is_none());
}

// ── v2 ───────────────────────────────────────────────────────────────────────

fn codes(doc: Value) -> Vec<String> {
    let mut e = load(doc, None);
    let (diags, _) = e.review([1280., 720.], 1.0);
    diags.iter().map(|d| d.code.to_string()).collect()
}

fn doc(root: Value) -> Value {
    json!({ "schema_version": "rge-ui/0.2", "theme": "kit:clean-light", "root": root })
}

#[test]
fn brief_mood_picks_pack_and_density() {
    for (mood, pack) in [("中世纪 羊皮纸", "parchment"), ("赛博 战术", "hud-sci"), ("哥特 暗黑", "ink-dark"), ("随便", "clean-light")] {
        let d = json!({ "schema_version": "rge-ui/0.2", "brief": { "mood": mood, "density": "compact" },
            "root": { "use": "Panel", "title": "标题" } });
        let e = load(d, None);
        assert_eq!(e.theme.tokens.get("kit.pack").and_then(Value::as_str), Some(pack), "{mood}");
    }
    assert_eq!(kit::pack_from_vibe("Dark fantasy kingdom"), "ink-dark");
}

#[test]
fn brief_checks_primary_and_priorities() {
    let root = json!({ "use": "Stack", "children": [
        { "use": "Panel", "id": "main", "title": "政令", "children": [
            { "use": "Button", "text": "颁布法令", "variant": "primary" } ] },
        { "use": "Panel", "id": "low", "title": "次要", "children": [
            { "use": "Button", "text": "甲", "variant": "primary" }, { "use": "Button", "text": "乙", "variant": "danger" } ] }
    ]});
    let mut good = doc(root.clone());
    good["brief"] = json!({ "primary": "颁布法令", "p1": ["main"] });
    let c = codes(good);
    assert!(!c.iter().any(|x| x == "PRIMARY_MISMATCH" || x == "P1_HIDDEN"), "{c:?}");
    let mut bad = doc(root);
    bad["brief"] = json!({ "primary": "派遣信使", "p1": ["nope"], "p3": ["low"] });
    let c = codes(bad);
    for want in ["PRIMARY_MISMATCH", "P1_HIDDEN", "P3_LOUD"] {
        assert!(c.iter().any(|x| x == want), "missing {want}: {c:?}");
    }
    assert!(codes(doc(json!({ "use": "Panel", "title": "标题" }))).iter().any(|x| x == "BRIEF_MISSING"));
}

#[test]
fn anti_ai_copy_checks() {
    let c = codes(doc(json!({ "use": "Stack", "children": [
        { "use": "Text", "text": "🔥 热门" },
        { "use": "Text", "text": "Lorem ipsum" },
        { "use": "Text", "text": "一站式赋能你的王国" }
    ]})));
    for want in ["EMOJI_IN_TEXT", "PLACEHOLDER_TEXT", "AI_COPY"] {
        assert!(c.iter().any(|x| x == want), "missing {want}: {c:?}");
    }
    let c = codes(doc(json!({ "use": "Text", "text": "西南海湾镇账目与实报不符" })));
    assert!(!c.iter().any(|x| x == "EMOJI_IN_TEXT" || x == "PLACEHOLDER_TEXT" || x == "AI_COPY"), "{c:?}");
}

#[test]
fn card_wall_and_card_in_card() {
    let items: Vec<Value> = (0..5).map(|i| json!({ "use": "ListItem", "title": format!("文书 {i}") })).collect();
    let c = codes(doc(json!({ "use": "List", "children": items.clone() })));
    assert!(c.iter().any(|x| x == "CARD_WALL"), "{c:?}");
    let c = codes(doc(json!({ "use": "List", "variant": "rows", "children": items })));
    assert!(!c.iter().any(|x| x == "CARD_WALL"), "{c:?}");
    let c = codes(doc(json!({ "use": "Card", "children": [ { "use": "Card", "children": ["内"] } ] })));
    assert!(c.iter().any(|x| x == "CARD_IN_CARD"), "{c:?}");
}

#[test]
fn icons_render_as_vector_paths_and_fall_back_to_glyphs() {
    let d = doc(json!({ "use": "Stack", "children": [
        { "use": "Icon", "id": "a", "name": "coin" },
        { "use": "Icon", "id": "b", "name": "✦" },
        { "use": "Button", "id": "c", "text": "颁布", "icon": "seal" }
    ]}));
    let mut e = load(d, None);
    let _ = e.frame([800., 600.], 1.0, Default::default());
    let tree = e.last_layout.as_ref().unwrap();
    assert!(!tree.get("a").unwrap().layers.is_empty(), "coin is a vector icon");
    assert_eq!(tree.get("b").unwrap().display_text.as_deref(), Some("✦"));
    assert!(!tree.get("c.icon").unwrap().layers.is_empty());
}

#[test]
fn kit_theme_drives_tooltip_and_bbcode_tokens() {
    let e = load(doc(json!({ "use": "Text", "text": "x" })), None);
    for k in ["tooltip_bg", "tooltip_border", "tooltip_text", "bb_gold", "bb_red", "bb_green", "bb_muted"] {
        assert!(e.theme.tokens.contains_key(k), "{k}");
    }
}

#[test]
fn review_gives_concrete_fixes() {
    let items: Vec<Value> = (0..5).map(|i| json!({ "use": "ListItem", "title": format!("文书 {i}") })).collect();
    let mut e = load(doc(json!({ "use": "List", "id": "inbox", "children": items })), None);
    let (_, score) = e.review([1280., 720.], 1.0);
    assert!(score.fixes.iter().any(|f| f.contains("`inbox`") && f.contains("rows")), "{:?}", score.fixes);
}

#[test]
fn luau_screen_tracks_sources_and_sandbox_holds() {
    // The Luau screen and the component module it requires are both watched for hot reload.
    let e = UiEngine::load_files(&examples().join("lord-council.ui.luau"), None).unwrap();
    let names: Vec<String> =
        e.source_files.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
    assert!(names.iter().any(|n| n == "lord-council.ui.luau"), "{names:?}");
    assert!(names.iter().any(|n| n == "court.luau"), "{names:?}");

    let dir = std::env::temp_dir().join(format!("rge-ui-luau-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |src: &str| {
        let p = dir.join("t.ui.luau");
        std::fs::write(&p, src).unwrap();
        kit::luau::UiLua::new(&dir).unwrap().run_screen(&p)
    };
    assert!(run("return { root = { kind = 'text', text = tostring(os) } }").unwrap()["root"]["text"] == "nil");
    assert!(run("local x = require('../escape') return {}").is_err());
    assert!(run("while true do end").unwrap_err().to_string().contains("budget"));
    // A project component composes kit components and expands like a built-in.
    let doc = run(
        "local kit = require('@kit')\n\
         kit.define('Pill', function(node, p) return kit.Badge({ text = p.str('text'), tone = 'success' }) end)\n\
         return kit.doc({ root = kit.Pill({ text = 'ok' }) })",
    )
    .unwrap();
    assert_eq!(doc["root"]["use"], "Pill");
}

#[test]
fn local_json_components_do_not_trigger_unknown_kit_error() {
    let tactical_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ui-showcase/tactical.ui.json");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&tactical_path).unwrap()).unwrap();
    assert!(!kit::wants_kit(&raw), "legacy tactical.ui.json with local components must not trigger kit");
    let _engine = UiEngine::load_files(&tactical_path, None).expect("legacy tactical.ui.json loads cleanly");

    // Kit document using both a built-in kit component and a local doc.components template:
    let mixed = json!({
        "schema_version": "rge-ui/0.1",
        "theme": "kit:parchment",
        "components": {
            "LocalSlot": {
                "id": "slot_tpl",
                "kind": "text",
                "text": "Slot: {{label}}"
            }
        },
        "root": {
            "id": "root",
            "use": "Stack",
            "children": [
                { "use": "Badge", "text": "OK" },
                { "id": "s1", "use": "LocalSlot", "props": { "label": "Sword" } }
            ]
        }
    });
    assert!(kit::wants_kit(&mixed));
    let _mixed_engine = UiEngine::from_values(mixed, None, examples()).expect("mixed kit + local component loads");

    // Genuine unknown kit component (not in doc.components) must still fail cleanly:
    let bad = json!({
        "schema_version": "rge-ui/0.1",
        "theme": "kit:parchment",
        "root": { "use": "DefinitelyNotAComponent" }
    });
    assert!(UiEngine::from_values(bad, None, examples()).is_err());
}
