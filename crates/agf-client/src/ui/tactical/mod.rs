//! Tactical point-and-click player UI (`tactical_click` / tactical interaction).
//!
//! Renders on top of the full 3D viewport through the existing `agf-client` `egui` path,
//! consuming NAV state and routing player intent through `TacticalNavBridge`.
#[cfg(feature = "script")]
pub(crate) mod action_menu_policy;
pub mod bindings;
pub mod bridge;
pub mod capture_sheet;
pub mod context_menu;
pub mod controls;
pub mod cursor;
pub mod free_text;
#[cfg(feature = "script")]
pub(crate) mod ground_cursor_policy;
pub mod hotbar;
pub mod i18n;
pub mod nav_adapter;
pub mod portraits;
pub mod theme;
pub mod tooltip;
pub mod turn_hud;

#[cfg(test)]
mod tests;

use bindings::KeyBindingsConfig;
use bridge::{TacticalNavBridge, TurnMode, UiSoundEvent};
use context_menu::ContextMenuState;
use cursor::TacticalCursorKind;
use free_text::FreeTextDock;
use i18n::{Locale, StringTable};
use portraits::PortraitCache;
use tooltip::{TooltipCandidate, TooltipTracker};

use crate::egui::{self, PointerButton, Pos2, Rect, Vec2};

/// Per-frame layout & state report (used by scripted replay tests and capture sheets).
#[derive(Clone, Debug)]
pub struct TacticalFrameReport {
    pub cursor: TacticalCursorKind,
    pub pointer_over_hud: bool,
    pub(crate) hud_rects: Vec<Rect>,
    pub tooltip_visible: bool,
    pub tooltip_title: Option<String>,
    pub context_menu_open: bool,
    pub context_menu_closed: bool,
    pub ui_consumed_world_click: bool,
    pub controls_card_open: bool,
    pub highlight_active: bool,
    pub free_text_focused: bool,
    pub portrait_centers: Vec<(String, Pos2)>,
    pub hotbar_slot_centers: Vec<(String, Pos2)>,
    pub walk_toggle_center: Option<Pos2>,
    pub end_turn_center: Option<Pos2>,
    pub context_item_centers: Vec<(String, Pos2)>,
    pub controls_toggle_center: Option<Pos2>,
    pub controls_close_center: Option<Pos2>,
    pub locale_button_center: Option<Pos2>,
    pub free_text_input_center: Option<Pos2>,
    pub free_text_send_center: Option<Pos2>,
}

/// Top-level stateful tactical UI overlay controller.
pub struct TacticalUi {
    pub strings: StringTable,
    pub locale: Locale,
    pub bindings: KeyBindingsConfig,
    pub portraits: PortraitCache,
    pub tooltip: TooltipTracker,
    pub context_menu: Option<ContextMenuState>,
    pub free_text: FreeTextDock,
    pub show_controls_card: bool,
    pub show_custom_cursor: bool,
    last_hovered_widget: Option<String>,
    #[cfg(feature = "script")]
    pub(crate) ground_cursor_policy: Option<ground_cursor_policy::GroundCursorPolicy>,
}

impl Default for TacticalUi {
    fn default() -> Self {
        Self::new(StringTable::default(), KeyBindingsConfig::default(), Locale::ZhCn)
    }
}

impl TacticalUi {
    pub fn new(strings: StringTable, bindings: KeyBindingsConfig, locale: Locale) -> Self {
        let show_controls_card = bindings.show_controls_on_start;
        Self {
            strings,
            locale,
            bindings,
            portraits: PortraitCache::default(),
            tooltip: TooltipTracker::default(),
            context_menu: None,
            free_text: FreeTextDock::default(),
            show_controls_card,
            show_custom_cursor: true,
            last_hovered_widget: None,
            #[cfg(feature = "script")]
            ground_cursor_policy: None,
        }
    }

    /// Run one tactical UI frame inside an active `egui::Context` (`ctx.run_ui(...)`).
    pub fn show(&mut self, ui: &mut egui::Ui, nav: &mut dyn TacticalNavBridge) -> TacticalFrameReport {
        let ctx = ui.ctx().clone();
        theme::apply_tactical_style(ui);
        let screen_rect = ui.available_rect_before_wrap();
        let now_secs = ctx.input(|i| i.time);
        let (hover_pos, pointer_pos) = ctx.input(|i| {
            let hover = i.pointer.hover_pos();
            (hover, hover.or_else(|| i.pointer.latest_pos()))
        });

        // 1. Update hold-to-highlight immediately (same-frame latency) and paint labels over world
        let free_text_id = egui::Id::unique("tactical_free_text_input");
        let free_text_was_focused = ctx.memory(|m| m.has_focus(free_text_id));
        let highlight_held = !free_text_was_focused
            && ctx.input(|i| {
                bindings::trigger_held(i, &self.bindings.bindings.highlight_interactables)
            });
        nav.set_highlight_interactables(highlight_held);
        controls::show_highlight_overlay(&ctx, nav, &self.strings, self.locale, screen_rect);

        // 2. Render docked HUD panels
        let turn_out = turn_hud::show(
            &ctx,
            nav,
            &self.strings,
            self.locale,
            &self.bindings,
            screen_rect,
        );
        let portrait_out = portraits::show(
            &ctx,
            nav,
            &mut self.portraits,
            &self.strings,
            self.locale,
            &self.bindings,
            16.0,
        );
        let hotbar_out = hotbar::show(
            &ctx,
            nav,
            &self.strings,
            self.locale,
            &self.bindings,
            screen_rect,
        );
        let free_text_out = self.free_text.show(
            &ctx,
            nav,
            &self.strings,
            self.locale,
            screen_rect,
        );
        let controls_out = controls::show(
            &ctx,
            &mut self.show_controls_card,
            &mut self.locale,
            nav,
            &self.strings,
            &self.bindings,
            screen_rect,
        );
        let ctx_menu_out = context_menu::show(
            &ctx,
            &mut self.context_menu,
            nav,
            &self.strings,
            self.locale,
            screen_rect,
        );

        // Collect all HUD rects for pointer hit-testing
        let mut hud_rects = vec![
            turn_out.rect,
            portrait_out.rect,
            hotbar_out.rect,
            free_text_out.rect,
            controls_out.toolbar_rect,
        ];
        if let Some(r) = controls_out.card_rect {
            hud_rects.push(r);
        }
        if let Some(r) = ctx_menu_out.rect {
            hud_rects.push(r);
        }
        let pointer_over_hud = pointer_pos.is_some_and(|p| hud_rects.iter().any(|r| r.contains(p)));

        // 3. Emit debounced UI hover sound events to NAV/audio event bus
        let hovered_widget = ctx_menu_out
            .hovered_widget_id
            .or(controls_out.hovered_widget_id)
            .or(hotbar_out.hovered_widget_id)
            .or(portrait_out.hovered_widget_id)
            .or(turn_out.hovered_widget_id)
            .or(free_text_out.hovered_widget_id);
        if hovered_widget != self.last_hovered_widget {
            if let Some(widget_id) = &hovered_widget {
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::HOVER, widget_id.clone()));
            }
            self.last_hovered_widget = hovered_widget;
        }

        // 4. Keyboard shortcuts (suppressed while typing in TRPG free-text box)
        self.handle_keyboard(&ctx, nav, free_text_out.has_focus);

        // 5. World pointer actions (targeting confirm/cancel & right-click context menu)
        let ui_consumed_world_click = if !ctx_menu_out.closed {
            self.handle_world_pointer(&ctx, nav, &hud_rects)
        } else {
            false
        };

        // 6. Tooltip candidate resolution & 0.3s dwell timer
        let current_target = !pointer_over_hud
            && self.context_menu.is_none()
            && nav.snapshot().hovered_target.is_some()
            && hover_pos.is_some_and(|pos| nav.hover_is_current(pos));
        let world_tooltip = if current_target {
            nav.snapshot().hovered_target.as_ref().map(|target| {
                TooltipCandidate::from_hovered_target(
                    target,
                    pointer_pos.unwrap_or(screen_rect.center()),
                    &self.strings,
                    self.locale,
                )
            })
        } else {
            None
        };
        let candidate = hotbar_out
            .tooltip
            .or(portrait_out.tooltip)
            .or(world_tooltip);
        self.tooltip.update(candidate, now_secs);
        let tooltip_rect = self.tooltip.show(
            &ctx,
            now_secs,
            self.bindings.tooltip_delay_secs,
            screen_rect,
        );

        // 7. Tactical cursor resolution & foreground vector cursor overlay
        let snap = nav.snapshot();
        let suppress_cursor = pointer_over_hud
            || self.context_menu.is_some()
            || (snap.targeting.is_none() && snap.hovered_target.is_some() && !current_target);
        let threshold = self.bindings.run_distance_threshold_m;
        let cursor_kind = cursor::resolve(snap, suppress_cursor, threshold);
        #[cfg(feature = "script")]
        let cursor_kind = if let Some(policy) = &self.ground_cursor_policy {
            cursor::resolve_with_ground_style(snap, suppress_cursor, threshold, |distance| {
                let pos = hover_pos?;
                if !nav.hover_is_current(pos) {
                    return None;
                }
                policy.choose_walk(&snap.selected_actor_ids, snap.walk_mode, distance, threshold)
            })
        } else {
            cursor_kind
        };
        if self.show_custom_cursor
            && let Some(pos) = pointer_pos
        {
            cursor::paint(&ctx, cursor_kind, pos, &self.strings, self.locale);
        } else {
            ctx.set_cursor_icon(cursor_kind.os_icon());
        }

        TacticalFrameReport {
            cursor: cursor_kind,
            pointer_over_hud,
            hud_rects,
            tooltip_visible: tooltip_rect.is_some(),
            tooltip_title: tooltip_rect
                .and_then(|_| self.tooltip.active_title().map(str::to_owned)),
            context_menu_open: self.context_menu.is_some(),
            context_menu_closed: ctx_menu_out.closed,
            ui_consumed_world_click,
            controls_card_open: self.show_controls_card,
            highlight_active: nav.snapshot().highlight_interactables,
            free_text_focused: free_text_out.has_focus,
            portrait_centers: portrait_out.portrait_centers,
            hotbar_slot_centers: hotbar_out.slot_centers,
            walk_toggle_center: hotbar_out.walk_toggle_center,
            end_turn_center: turn_out.end_turn_center,
            context_item_centers: ctx_menu_out.item_centers,
            controls_toggle_center: controls_out.toggle_button_center,
            controls_close_center: controls_out.close_card_center,
            locale_button_center: controls_out.locale_button_center,
            free_text_input_center: free_text_out.input_center,
            free_text_send_center: free_text_out.send_button_center,
        }
    }

    fn handle_keyboard(
        &mut self,
        ctx: &egui::Context,
        nav: &mut dyn TacticalNavBridge,
        free_text_focused: bool,
    ) {
        let cancel_pressed =
            ctx.input(|i| bindings::trigger_pressed(i, &self.bindings.bindings.cancel));
        if cancel_pressed {
            if nav.snapshot().targeting.is_some() {
                nav.cancel_targeting();
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "key:cancel_targeting"));
                return;
            }
            if self.context_menu.is_some() {
                self.context_menu = None;
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "key:cancel_menu"));
                return;
            }
            if self.show_controls_card && !free_text_focused {
                self.show_controls_card = false;
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "key:close_controls"));
                return;
            }
            if !free_text_focused {
                nav.cancel_targeting();
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "key:cancel_intent"));
                return;
            }
        }

        // Toggle controls card (F1 by default) works even if world focused
        let controls_toggle = ctx.input(|i| {
            bindings::trigger_pressed(i, &self.bindings.bindings.controls_card_toggle)
        });
        if controls_toggle {
            self.show_controls_card = !self.show_controls_card;
            nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CLICK, "key:controls_card"));
        }

        if free_text_focused {
            return;
        }

        // Party hotkeys 1..N (Shift adds to selection)
        let shift = ctx.input(|i| i.modifiers.shift);
        let party_ids: Vec<String> = nav
            .snapshot()
            .party
            .iter()
            .map(|p| p.actor_id.clone())
            .collect();
        for (idx, actor_id) in party_ids.iter().enumerate() {
            if let Some(key_name) = self.bindings.party_key(idx)
                && ctx.input(|i| bindings::trigger_pressed(i, key_name))
            {
                nav.select_party_member(actor_id, shift);
                nav.emit_sound(UiSoundEvent::new(
                    UiSoundEvent::SELECT,
                    format!("key:party_{}", idx + 1),
                ));
                break;
            }
        }

        // Hotbar slot hotkeys (Z, X, C, ...)
        let actions = nav.snapshot().actions.clone();
        for (idx, act) in actions.iter().enumerate() {
            if let Some(key_name) = self.bindings.hotbar_key(idx)
                && ctx.input(|i| bindings::trigger_pressed(i, key_name))
            {
                if nav.snapshot().input_enabled && act.cost.available {
                    nav.enter_targeting(&act.id);
                    nav.emit_sound(UiSoundEvent::new(
                        UiSoundEvent::CLICK,
                        format!("key:hotbar_{}", act.id),
                    ));
                } else {
                    nav.emit_sound(UiSoundEvent::new(
                        UiSoundEvent::ERROR,
                        format!("key:hotbar_{}", act.id),
                    ));
                }
                break;
            }
        }

        // Walk / Run toggle (R by default)
        if ctx.input(|i| bindings::trigger_pressed(i, &self.bindings.bindings.walk_run_toggle)) {
            let next = !nav.snapshot().walk_mode;
            nav.set_walk_mode(next);
            nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CLICK, "key:walk_toggle"));
        }

        // End turn hotkey (Space by default, only in turn-based mode)
        if nav.snapshot().turn.mode == TurnMode::TurnBased
            && nav.snapshot().turn.can_end_turn
            && nav.snapshot().input_enabled
            && ctx.input(|i| bindings::trigger_pressed(i, &self.bindings.bindings.end_turn))
        {
            nav.request_end_turn();
            nav.emit_sound(UiSoundEvent::new(UiSoundEvent::TURN_END, "key:end_turn"));
        }

        // Focus free-text input hotkey (Enter when not already focused)
        if ctx.input(|i| bindings::trigger_pressed(i, &self.bindings.bindings.focus_free_text)) {
            self.free_text.pending_focus = true;
        }
    }

    fn handle_world_pointer(
        &mut self,
        ctx: &egui::Context,
        nav: &mut dyn TacticalNavBridge,
        hud_rects: &[Rect],
    ) -> bool {
        let world_click = |button| {
            ctx.input(|i| {
                if !i.pointer.button_clicked(button) {
                    return None;
                }
                i.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton { pos, button: b, pressed: false, .. }
                        if *b == button => Some(*pos),
                    _ => None,
                }).filter(|pos| !hud_rects.iter().any(|rect| rect.contains(*pos)))
            })
        };

        if let Some(anchor) = world_click(PointerButton::Secondary) {
            if nav.snapshot().targeting.is_some() {
                nav.cancel_targeting();
                nav.emit_sound(UiSoundEvent::new(
                    UiSoundEvent::CANCEL,
                    "world:rmb_cancel_targeting",
                ));
                return true;
            }
            if let Some(target) = nav.snapshot().hovered_target.as_ref()
                && nav.hover_is_current(anchor)
            {
                self.context_menu = Some(ContextMenuState::from_target(target, anchor));
                let sound = UiSoundEvent::new(
                    UiSoundEvent::MENU_OPEN,
                    format!("world:context_menu:{}", target.object_id),
                );
                nav.emit_sound(sound);
                return true;
            } else if self.context_menu.is_some() {
                self.context_menu = None;
                nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "world:rmb_close_menu"));
                return true;
            }
            return false;
        }

        if world_click(PointerButton::Primary).is_some() && nav.snapshot().targeting.is_some() {
            if nav
                .snapshot()
                .targeting
                .as_ref()
                .is_some_and(|t| t.cursor_valid)
            {
                nav.confirm_targeting();
                nav.emit_sound(UiSoundEvent::new(
                    UiSoundEvent::CONFIRM,
                    "world:confirm_targeting",
                ));
            } else {
                nav.emit_sound(UiSoundEvent::new(
                    UiSoundEvent::ERROR,
                    "world:invalid_target",
                ));
            }
            return true;
        }
        false
    }
}

/// Run a full tactical UI frame through `egui::Context::run_ui` using the same input/render
/// pathway for both native windows and offscreen captures (`Renderer::draw`).
pub fn tactical_frame(
    ctx: &egui::Context,
    mut input: egui::RawInput,
    ui_state: &mut TacticalUi,
    nav: &mut dyn TacticalNavBridge,
    physical: [u32; 2],
    scale: f32,
) -> (egui::FullOutput, TacticalFrameReport) {
    let scale = scale.max(0.5);
    // Offscreen input is already in logical points, just like egui_winit input. Set the
    // scale on the viewport rather than changing zoom (which rewrites the first frame's rect).
    input
        .viewports
        .entry(input.viewport_id)
        .or_default()
        .native_pixels_per_point = Some(scale);
    let logical = Vec2::new(physical[0] as f32 / scale, physical[1] as f32 / scale);
    if input.screen_rect.is_none() {
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, logical));
    }
    let mut report = None;
    let output = ctx.run_ui(input, |ui| {
        report = Some(ui_state.show(ui, nav));
    });
    (
        output,
        report.expect("tactical_frame always runs TacticalUi::show"),
    )
}
