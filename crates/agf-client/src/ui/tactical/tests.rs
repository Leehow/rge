//! CPU unit tests, scripted-input replay tests, DPI layout checks, and CJK font-coverage tests.
use super::{
    TacticalFrameReport, TacticalUi,
    bindings::KeyBindingsConfig,
    bridge::{
        DefaultVerb, DemoNavStub, GroundHoverInfo, RecordedNavCall, TacticalNavBridge,
        TacticalNavSnapshot, TurnMode, UiSoundEvent,
    },
    cursor::{TacticalCursorKind, resolve as resolve_cursor},
    i18n::{BUNDLED_CJK_FONT_BYTES, Locale, StringTable, find_missing_glyphs},
    tactical_frame,
};
use crate::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use serde_json::json;

struct Harness {
    ctx: egui::Context,
    ui: TacticalUi,
    nav: DemoNavStub,
    time: f64,
    size: [u32; 2],
    scale: f32,
}

impl Harness {
    fn new(locale: Locale) -> Self {
        let strings = StringTable::default();
        let bindings = KeyBindingsConfig::default();
        let ui = TacticalUi::new(strings.clone(), bindings, locale);
        let nav = DemoNavStub::castle_approach(&strings, locale);
        Self {
            ctx: crate::ui_context(),
            ui,
            nav,
            time: 0.0,
            size: [1280, 720],
            scale: 1.0,
        }
    }

    fn step(&mut self, dt: f64, mut events: Vec<Event>, modifiers: Modifiers) -> TacticalFrameReport {
        self.time += dt;
        let logical = Vec2::new(
            self.size[0] as f32 / self.scale,
            self.size[1] as f32 / self.scale,
        );
        events.insert(0, Event::ModifiersChanged(modifiers));
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, logical)),
            time: Some(self.time),
            predicted_dt: dt.max(1.0 / 60.0) as f32,
            events,
            focused: true,
            ..Default::default()
        };
        let (mut out, report) = tactical_frame(
            &self.ctx,
            raw,
            &mut self.ui,
            &mut self.nav,
            self.size,
            self.scale,
        );
        out.textures_delta.clear();
        report
    }

    /// Run two idle frames so newly created `egui::Area` layers settle their layout rects.
    fn settle(&mut self) -> TacticalFrameReport {
        let _ = self.step(0.016, vec![], Modifiers::NONE);
        self.step(0.016, vec![], Modifiers::NONE)
    }

    fn click(&mut self, pos: Pos2, button: PointerButton, modifiers: Modifiers) -> TacticalFrameReport {
        self.step(
            0.016,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                },
            ],
            modifiers,
        );
        self.step(
            0.016,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers,
                },
            ],
            modifiers,
        )
    }

    fn press_key(&mut self, key: Key, modifiers: Modifiers) -> TacticalFrameReport {
        self.step(
            0.016,
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            modifiers,
        )
    }
}

#[test]
fn font_coverage_covers_all_zh_cn_and_en_us_strings() {
    let strings = StringTable::default();
    let bindings = KeyBindingsConfig::default();

    // 1. Collect every string from zh-CN, en-US, and bindings labels
    let mut texts: Vec<&str> = strings.all_entries().map(|(_, _, v)| v).collect();
    for k in &bindings.bindings.party_select {
        texts.push(k.as_str());
    }
    for k in &bindings.bindings.hotbar_slots {
        texts.push(k.as_str());
    }
    texts.extend([
        bindings.bindings.walk_run_toggle.as_str(),
        bindings.bindings.highlight_interactables.as_str(),
        bindings.bindings.controls_card_toggle.as_str(),
        bindings.bindings.cancel.as_str(),
        bindings.bindings.end_turn.as_str(),
        bindings.bindings.camera_pan.as_str(),
        bindings.bindings.camera_rotate.as_str(),
        bindings.bindings.camera_recenter.as_str(),
        bindings.bindings.focus_free_text.as_str(),
        "×",
        "LMB",
        "RMB",
    ]);

    // 2. Verify every single character has a real non-.notdef glyph in bundled CJK TTF
    let missing = find_missing_glyphs(&[BUNDLED_CJK_FONT_BYTES], texts.iter().copied())
        .expect("parse bundled CJK TTF cmap");
    assert!(
        missing.is_empty(),
        "Missing glyphs in assets/fonts/DroidSansFallbackFull.ttf: {missing:?}"
    );

    // 3. Also verify egui's exact loaded font stack shapes every string with positive width
    let ctx = crate::ui_context();
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        let painter = ui.painter();
        for text in &texts {
            if text.trim().is_empty() {
                continue;
            }
            let galley = painter.layout_no_wrap(
                (*text).to_owned(),
                super::theme::body_font(),
                super::theme::INK_PRIMARY,
            );
            assert!(
                galley.size().x > 0.0 && galley.size().y > 0.0,
                "egui produced zero-sized galley for string: {text}"
            );
            assert!(
                !galley.text().contains('\u{FFFD}'),
                "replacement char found in shaped string: {text}"
            );
        }
    });
    out.textures_delta.clear();
}

#[test]
fn string_table_locales_have_complete_key_parity() {
    let strings = StringTable::default();
    let zh: std::collections::BTreeSet<&str> = strings
        .locale_keys(Locale::ZhCn)
        .map(|(k, _)| k)
        .collect();
    let en: std::collections::BTreeSet<&str> = strings
        .locale_keys(Locale::EnUs)
        .map(|(k, _)| k)
        .collect();
    assert!(!zh.is_empty(), "zh-CN table must not be empty");
    assert_eq!(zh, en, "zh-CN and en-US must define the exact same keys");
}

#[test]
fn hotbar_enters_targeting_and_cancels_on_esc_and_right_click() {
    let mut h = Harness::new(Locale::ZhCn);
    let rep = h.settle();
    let swing_pos = rep
        .hotbar_slot_centers
        .iter()
        .find(|(id, _)| id == "attack_swing")
        .expect("attack_swing slot present")
        .1;

    // Click hotbar action -> enters targeting
    h.click(swing_pos, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(
        h.nav.snapshot().targeting.as_ref().map(|t| t.action_id.as_str()),
        Some("attack_swing"),
        "clicking attack_swing at {swing_pos:?} should enter targeting"
    );

    // Esc cancels targeting
    h.press_key(Key::Escape, Modifiers::NONE);
    assert!(h.nav.snapshot().targeting.is_none());
    assert!(h.nav.calls.contains(&RecordedNavCall::CancelTargeting));

    // Hotkey Z re-enters targeting, then right-click on world cancels it
    h.press_key(Key::Z, Modifiers::NONE);
    assert_eq!(
        h.nav.snapshot().targeting.as_ref().map(|t| t.action_id.as_str()),
        Some("attack_swing")
    );
    h.click(Pos2::new(620.0, 320.0), PointerButton::Secondary, Modifiers::NONE);
    assert!(h.nav.snapshot().targeting.is_none());
}

#[test]
fn party_portraits_hotkeys_and_shift_multiselect() {
    let mut h = Harness::new(Locale::ZhCn);
    h.step(0.016, vec![], Modifiers::NONE);
    assert_eq!(h.nav.snapshot().selected_actor_ids, vec!["hero_vanguard"]);

    // Press 2 -> selects scout
    h.press_key(Key::Num2, Modifiers::NONE);
    assert_eq!(h.nav.snapshot().selected_actor_ids, vec!["hero_scout"]);

    // Press Shift+3 -> adds scholar to selection
    h.press_key(Key::Num3, Modifiers::SHIFT);
    assert_eq!(
        h.nav.snapshot().selected_actor_ids,
        vec!["hero_scout", "hero_scholar"]
    );
    assert!(
        h.nav
            .sounds
            .iter()
            .any(|s| s.event == UiSoundEvent::SELECT)
    );
}

#[test]
fn tooltip_appears_only_after_0_3s_hover_dwell() {
    let mut h = Harness::new(Locale::ZhCn);
    h.ui.show_controls_card = false;
    h.nav.state.hovered_target = Some(DemoNavStub::sample_wyvern_hover(
        &h.ui.strings,
        Locale::ZhCn,
    ));
    let target_pos = Pos2::new(640.0, 300.0);

    // t = 0.016: hover begins -> NOT visible yet
    let r0 = h.step(0.016, vec![Event::PointerMoved(target_pos)], Modifiers::NONE);
    assert!(!r0.tooltip_visible, "tooltip must not appear immediately");

    // t = 0.256 (+0.24 s): still under 0.3 s -> NOT visible
    let r1 = h.step(0.24, vec![Event::PointerMoved(target_pos)], Modifiers::NONE);
    assert!(!r1.tooltip_visible, "tooltip must wait full 0.3 s");

    // t = 0.356 (+0.34 s): >= 0.3 s -> VISIBLE with target title
    let r2 = h.step(0.10, vec![Event::PointerMoved(target_pos)], Modifiers::NONE);
    assert!(r2.tooltip_visible, "tooltip must appear after 0.3 s dwell");
    assert_eq!(r2.tooltip_title.as_deref(), Some("岩脊飞龙"));

    // Leaving target clears tooltip immediately
    h.nav.state.hovered_target = None;
    let r3 = h.step(0.016, vec![Event::PointerMoved(target_pos)], Modifiers::NONE);
    assert!(!r3.tooltip_visible);
}

#[test]
fn all_seven_tactical_cursor_modes_resolve_correctly() {
    let strings = StringTable::default();
    let mut snap = DemoNavStub::castle_approach(&strings, Locale::ZhCn).state;
    let run_thr = 6.0;

    // 1. Move (Run) beyond threshold
    snap.walk_mode = false;
    snap.hovered_target = None;
    snap.ground_hover = Some(GroundHoverInfo {
        world_pos: [10.0, 0.0, 0.0],
        distance_m: 9.2,
        reachable: true,
        exceeds_turn_budget: false,
    });
    assert!(matches!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::MoveRun { .. }
    ));

    // 2. Move (Walk) when walk toggle is active
    snap.walk_mode = true;
    assert!(matches!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::MoveWalk { .. }
    ));

    // 3. Not-Allowed on unreachable ground
    snap.ground_hover.as_mut().unwrap().reachable = false;
    assert_eq!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::NotAllowed
    );

    // 4. Talk
    snap.hovered_target = Some(DemoNavStub::sample_elder_hover(&strings, Locale::ZhCn));
    assert_eq!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::Talk
    );

    // 5. Attack
    snap.hovered_target = Some(DemoNavStub::sample_wyvern_hover(&strings, Locale::ZhCn));
    assert_eq!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::Attack
    );

    // 6. Interact
    snap.hovered_target = Some(DemoNavStub::sample_gate_hover(&strings, Locale::ZhCn));
    assert_eq!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::Interact
    );

    // 7. Targeting
    snap.targeting = Some(super::bridge::TargetingState {
        action_id: "jump".into(),
        action_name: "跃击跳跃".into(),
        target_kind: super::bridge::ActionTargetKind::GroundPoint,
        range_m: 6.0,
        area: None,
        cursor_valid: true,
        distance_m: Some(4.5),
        invalid_reason: None,
    });
    assert!(matches!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::Targeting { valid: true, .. }
    ));

    // Blocked verb on hovered target -> NotAllowed when not targeting
    snap.targeting = None;
    snap.hovered_target.as_mut().unwrap().default_verb = DefaultVerb::Blocked;
    assert_eq!(
        resolve_cursor(&snap, false, run_thr),
        TacticalCursorKind::NotAllowed
    );
}

#[test]
fn right_click_context_menu_lists_and_invokes_target_actions() {
    let mut h = Harness::new(Locale::ZhCn);
    h.ui.show_controls_card = false;
    h.nav.state.hovered_target = Some(DemoNavStub::sample_gate_hover(&h.ui.strings, Locale::ZhCn));
    let gate_pos = Pos2::new(580.0, 320.0);

    // Right-click opens context menu
    let _ = h.settle();
    let rep = h.click(gate_pos, PointerButton::Secondary, Modifiers::NONE);
    assert!(rep.context_menu_open);

    // Two frames let the newly opened Area record its bounding rect and item centers
    let _ = h.step(0.016, vec![Event::PointerMoved(gate_pos)], Modifiers::NONE);
    let rep2 = h.step(0.016, vec![Event::PointerMoved(gate_pos)], Modifiers::NONE);
    let interact_pos = rep2
        .context_item_centers
        .iter()
        .find(|(id, _)| id == "interact")
        .expect("gate context menu contains interact")
        .1;

    // Click interact item -> invokes NAV context action and closes menu
    let rep3 = h.click(interact_pos, PointerButton::Primary, Modifiers::NONE);
    assert!(
        !rep3.context_menu_open,
        "clicking interact at {interact_pos:?} should close context menu"
    );
    assert!(h.nav.calls.contains(&RecordedNavCall::ContextAction {
        target_id: "castle_gate".into(),
        action_id: "interact".into(),
    }));
}

#[test]
fn controls_card_initial_toggle_and_hold_to_highlight_api() {
    let mut h = Harness::new(Locale::ZhCn);
    // Shown automatically at start from bindings.json
    let r0 = h.step(0.016, vec![], Modifiers::NONE);
    assert!(r0.controls_card_open);
    assert!(!r0.highlight_active);

    // F1 hides controls card; F1 again re-opens it
    let r1 = h.press_key(Key::F1, Modifiers::NONE);
    assert!(!r1.controls_card_open);
    let r2 = h.press_key(Key::F1, Modifiers::NONE);
    assert!(r2.controls_card_open);

    // Hold Alt calls NAV highlight API(true); releasing calls (false)
    let r3 = h.step(0.016, vec![], Modifiers::ALT);
    assert!(r3.highlight_active);
    let r4 = h.step(0.016, vec![], Modifiers::NONE);
    assert!(!r4.highlight_active);
    assert!(
        h.nav
            .calls
            .contains(&RecordedNavCall::SetHighlightInteractables(true))
    );
    assert!(
        h.nav
            .calls
            .contains(&RecordedNavCall::SetHighlightInteractables(false))
    );
}

#[test]
fn turn_based_end_turn_button_and_hotkey_trigger_backend_hook() {
    let mut h = Harness::new(Locale::ZhCn);
    assert_eq!(h.nav.snapshot().turn.mode, TurnMode::TurnBased);
    assert_eq!(h.nav.snapshot().turn.round, 2);

    let r0 = h.settle();
    let end_btn = r0.end_turn_center.expect("End Turn button visible in turn mode");
    h.click(end_btn, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(
        h.nav.snapshot().turn.round,
        3,
        "clicking End Turn at {end_btn:?} should advance round"
    );
    assert!(h.nav.calls.contains(&RecordedNavCall::EndTurn));
    assert!(
        h.nav
            .sounds
            .iter()
            .any(|s| s.event == UiSoundEvent::TURN_END)
    );
}

#[test]
fn free_text_input_sends_verbatim_and_suppresses_tactical_hotkeys() {
    let mut h = Harness::new(Locale::ZhCn);
    let r0 = h.settle();
    let input_pos = r0.free_text_input_center.expect("free text input visible");

    // Click free-text input to focus it
    let r_focus = h.click(input_pos, PointerButton::Primary, Modifiers::NONE);
    assert!(
        r_focus.free_text_focused,
        "clicking free-text input at {input_pos:?} should focus it"
    );

    // Type a raw TRPG sentence containing numbers & hotkey letters ("2", "r", "z") + Chinese
    let verbatim = "2号斥候先别动，我拿着火把悄悄绕到城门右侧检查门闩！";
    h.step(
        0.016,
        vec![
            Event::Text(verbatim.to_owned()),
            Event::Key {
                key: Key::Num2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    // Party selection must NOT have switched while typing in free-text input
    assert_eq!(h.nav.snapshot().selected_actor_ids, vec!["hero_vanguard"]);

    // Press Enter to submit verbatim
    h.press_key(Key::Enter, Modifiers::NONE);
    assert!(
        h.nav
            .calls
            .contains(&RecordedNavCall::FreeTextVerbatim(verbatim.to_owned())),
        "free text must be sent completely verbatim"
    );
}

#[test]
fn hover_sound_hooks_are_emitted_and_debounced_per_widget() {
    let mut h = Harness::new(Locale::ZhCn);
    let r0 = h.settle();
    let slot_pos = r0.hotbar_slot_centers[0].1;

    // Hover same slot for 3 consecutive frames -> only 1 ui:hover sound emitted
    for _ in 0..3 {
        h.step(0.016, vec![Event::PointerMoved(slot_pos)], Modifiers::NONE);
    }
    let hover_count = h
        .nav
        .sounds
        .iter()
        .filter(|s| s.event == UiSoundEvent::HOVER)
        .count();
    assert_eq!(
        hover_count, 1,
        "hover sound must debounce across frames (slot_pos={slot_pos:?}, sounds={:?})",
        h.nav.sounds
    );
}

#[test]
fn dpi_scaling_at_1440p_preserves_legible_scale_and_valid_widget_bounds() {
    let mut h = Harness::new(Locale::ZhCn);
    h.size = [2560, 1440];
    h.scale = 1.5;
    let r = h.settle();
    assert!((h.ctx.pixels_per_point() - 1.5).abs() < 0.01);
    let logical_w = 2560.0 / 1.5;
    let logical_h = 1440.0 / 1.5;
    for (id, p) in &r.portrait_centers {
        assert!(
            p.x > 0.0 && p.x < logical_w && p.y > 0.0 && p.y < logical_h,
            "portrait {id} center {p:?} outside {logical_w}x{logical_h}"
        );
    }
    for (id, p) in &r.hotbar_slot_centers {
        assert!(
            p.x > 0.0 && p.x < logical_w && p.y > 0.0 && p.y < logical_h,
            "hotbar slot {id} center {p:?} outside {logical_w}x{logical_h}"
        );
    }
}

#[test]
fn agf_view_snapshot_parses_additive_interaction_fields() {
    let view = json!({
        "scene_id": "castle-approach",
        "party": ["hero"],
        "entities": [
            {
                "id": "v-hero",
                "object_id": "hero",
                "prefab": "actor.vanguard",
                "label": "林岚",
                "state": "idle",
                "status_bars": [
                    {"id": "hp", "label": "生命", "current": 30.0, "max": 40.0, "color_rgba": [200, 60, 60, 255]}
                ]
            }
        ],
        "actors": [
            {
                "id": "hero",
                "actions": [
                    {
                        "id": "swing",
                        "name": "挥剑",
                        "icon": "pack:icon/sword_swing",
                        "range_m": 2.0,
                        "target": "single",
                        "cost": {"label": "1 行动点", "available": true}
                    }
                ]
            }
        ],
        "turn": {
            "mode": "turn_based",
            "round": 4,
            "active_actor": "hero",
            "active_actor_name": "林岚",
            "movement_budget": {"used_m": 1.5, "max_m": 9.0},
            "can_end_turn": true
        },
        "ui": {
            "input_enabled": true,
            "status_text": "等待指令",
            "log": [{"message_id": "m1", "text": "城门缓缓开启。"}]
        }
    });
    let mut snap = TacticalNavSnapshot::default();
    snap.apply_agf_view(&view);
    assert_eq!(snap.party.len(), 1);
    assert_eq!(snap.party[0].name, "林岚");
    assert_eq!(snap.actions.len(), 1);
    assert_eq!(snap.actions[0].id, "swing");
    assert_eq!(snap.turn.mode, TurnMode::TurnBased);
    assert_eq!(snap.turn.round, 4);
    assert_eq!(snap.narrative_log.len(), 1);
}

#[test]
fn nav_adapter_drives_real_agf_core_tactical_sim() {
    use super::nav_adapter::TacticalSimBridge;
    use agf_core::{
        play::{
            collision::{CollisionWorld, FnGround},
            controller::{ControllerParams, World},
            input::InputMap,
        },
        tactical::{
            commands::DemoBackend,
            nav::{NavMesh, NavParams},
            sim::{TacticalConfig, TacticalSim},
        },
    };
    use glam::Vec3;
    use std::sync::Arc;

    // Load NAV's real castle-tactical facts & input map
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/play");
    let play_json: serde_json::Value = serde_json::from_slice(
        &std::fs::read(base.join("castle-tactical.tactical.json")).unwrap(),
    )
    .unwrap();
    let facts: agf_core::tactical::data::TacticalFacts =
        serde_json::from_value(play_json["facts"].clone()).unwrap();
    let map = InputMap::from_json(&std::fs::read(base.join("castle-tactical.input.json")).unwrap())
        .unwrap();

    let region = [-10.0, -10.0, 10.0, 10.0];
    let g: FnGround<fn(f32, f32) -> f32> = FnGround(|_, _| 0.0, None);
    let cw = CollisionWorld::from_ground(&g, region, 0.5, 0.2);
    let nav = Arc::new(
        NavMesh::bake(
            &cw,
            &NavParams {
                region,
                tile_cells: 64,
                ..Default::default()
            },
            Vec::new(),
            None,
        )
        .expect("bake flat navmesh"),
    );
    let backend = Box::new(DemoBackend::new(facts, 1));
    let mut sim = TacticalSim::new(
        TacticalConfig::default(),
        ControllerParams::default(),
        map,
        backend,
        nav,
        &[
            ("hero".into(), Vec3::new(0.0, 0.0, 0.0), 0.0),
            ("companion".into(), Vec3::new(2.0, 0.0, 0.0), 0.0),
        ],
        false,
    );

    let world = World {
        ground: &g,
        collision: &cw,
        bounds: None,
    };
    let surface = |_: Vec3| "terrain".to_owned();

    let strings = StringTable::default();
    let bindings = KeyBindingsConfig::default();
    let mut ui = TacticalUi::new(strings.clone(), bindings, Locale::ZhCn);
    let ctx = crate::ui_context();

    let mut bridge = TacticalSimBridge::new(&mut sim, &strings, Locale::ZhCn);
    // Verify NAV's `str:` keys resolve cleanly to Chinese
    assert_eq!(bridge.snapshot().party.len(), 2);
    assert_eq!(bridge.snapshot().party[0].name, "先锋战士");
    assert_eq!(bridge.snapshot().party[1].name, "同袍斥候");
    assert!(!bridge.snapshot().actions.is_empty());

    // Scripted key `2` through TacticalUi -> pushes UiRequest::Select to real TacticalSim
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))),
        time: Some(0.016),
        events: vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::Key {
                key: Key::Num2,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ],
        focused: true,
        ..Default::default()
    };
    let (mut out, _) = tactical_frame(&ctx, raw, &mut ui, &mut bridge, [1280, 720], 1.0);
    out.textures_delta.clear();

    // Step real NAV simulation & resync snapshot -> selection switched to companion!
    bridge.sim.step(&world, &surface);
    bridge.sync_from_sim(&strings, Locale::ZhCn);
    assert_eq!(bridge.snapshot().selected_actor_ids, vec!["companion"]);
    assert!(
        !bridge.sim.bus.pending().is_empty(),
        "real NAV EventBus received UI sound/selection events"
    );
}
