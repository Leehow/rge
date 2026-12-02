//! Verbatim TRPG free-text input & authoritative narrative log dock.
//! Per `AGENTS.md` and `agf-interaction/0.1` §0, free-text input stays available at all times
//! and is sent verbatim without menu substitution or keyword parsing.
pub use agf_core::tactical::free_text::{
    FreeTextSink, FreeTextSubmission, JsonlFreeTextSink, MemoryFreeTextSink, read_jsonl_log,
};
use super::{
    bridge::{TacticalNavBridge, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Pos2, Rect, Vec2};

#[derive(Clone, Debug, Default)]
pub struct FreeTextDock {
    pub draft: String,
    pub composing: bool,
    pub expanded: bool,
    pub pending_focus: bool,
}

pub struct FreeTextOutcome {
    pub rect: Rect,
    pub has_focus: bool,
    pub hovered_widget_id: Option<String>,
    pub input_center: Option<Pos2>,
    pub send_button_center: Option<Pos2>,
}

impl FreeTextDock {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        nav: &mut dyn TacticalNavBridge,
        strings: &StringTable,
        locale: Locale,
        screen_rect: Rect,
    ) -> FreeTextOutcome {
        let snap = nav.snapshot();
        let input_enabled = snap.input_enabled;
        let log_entries = snap.narrative_log.clone();
        let status_text = snap.status_text.clone();

        let dock_w = 310.0f32.min((screen_rect.width() * 0.28).max(240.0));
        let dock_h = if self.expanded { 226.0 } else { 160.0 };
        let anchor = Pos2::new(16.0, (screen_rect.bottom() - dock_h - 14.0).max(16.0));

        let mut has_focus = false;
        let mut hovered_widget_id = None;
        let mut input_center = None;
        let mut send_button_center = None;
        let mut submit_text: Option<String> = None;

        let input_id = egui::Id::unique("tactical_free_text_input");

        let area = egui::Area::new(egui::Id::unique("tactical_free_text_dock"))
            .order(egui::Order::Middle)
            .constrain(false)
            .fade_in(false)
            .fixed_pos(anchor)
            .show(ctx, |ui| {
                theme::hud_panel_frame().show(ui, |ui| {
                    ui.set_width(dock_w - 20.0);
                    ui.set_max_width(dock_w - 20.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(strings.get(locale, "free_text.title"))
                                .font(theme::label_font())
                                .color(theme::INK_GOLD),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let toggle_lbl = strings.get(
                                locale,
                                if self.expanded {
                                    "free_text.collapse"
                                } else {
                                    "free_text.expand"
                                },
                            );
                            let btn = ui.button(
                                egui::RichText::new(toggle_lbl)
                                    .font(theme::badge_font())
                                    .color(theme::INK_SECONDARY),
                            );
                            if btn.hovered() {
                                hovered_widget_id = Some("free_text:expand".into());
                            }
                            if btn.clicked() {
                                self.expanded = !self.expanded;
                            }
                        });
                    });

                    // Authoritative narrative log scroll region
                    let log_h = if self.expanded { 130.0 } else { 64.0 };
                    egui::ScrollArea::vertical()
                        .id_salt("tactical_narrative_scroll")
                        .max_height(log_h)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for entry in &log_entries {
                                let col = if entry.is_draft {
                                    theme::INK_GOLD
                                } else {
                                    theme::INK_PRIMARY
                                };
                                ui.label(
                                    egui::RichText::new(&entry.text)
                                        .font(theme::label_font())
                                        .color(col),
                                );
                            }
                            if let Some(st) = &status_text {
                                ui.label(
                                    egui::RichText::new(st)
                                        .font(theme::badge_font())
                                        .color(theme::INK_SECONDARY),
                                );
                            }
                        });

                    ui.add_space(4.0);

                    // IME composition tracking (exact same safety invariant as live_hall.rs)
                    let focused = ui.memory(|m| m.has_focus(input_id));
                    let mut ime_frame = false;
                    if focused {
                        ui.input(|i| {
                            for ev in &i.events {
                                match ev {
                                    egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                                        self.composing = !text.is_empty();
                                        ime_frame = true;
                                    }
                                    egui::Event::Ime(egui::ImeEvent::Commit(_)) => {
                                        self.composing = false;
                                        ime_frame = true;
                                    }
                                    _ => {}
                                }
                            }
                        });
                    } else {
                        self.composing = false;
                    }

                    let enter_pressed = focused
                        && !ime_frame
                        && !self.composing
                        && ui.input_mut(|i| {
                            !i.modifiers.any()
                                && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                        });

                    ui.horizontal(|ui| {
                        let edit_w = (dock_w - 94.0).max(150.0);
                        let edit = ui.add_enabled(
                            input_enabled,
                            egui::TextEdit::singleline(&mut self.draft)
                                .id(input_id)
                                .desired_width(edit_w)
                                .char_limit(16384)
                                .hint_text(strings.get(locale, "free_text.placeholder"))
                                .font(theme::label_font()),
                        );
                        if self.pending_focus {
                            edit.request_focus();
                            self.pending_focus = false;
                        }
                        input_center = Some(edit.rect.center());
                        has_focus = edit.has_focus();

                        let can_send = input_enabled && !self.draft.is_empty() && !self.composing;
                        let send_btn = ui.add_enabled(
                            can_send,
                            egui::Button::new(
                                egui::RichText::new(strings.get(locale, "free_text.send"))
                                    .font(theme::label_font())
                                    .color(if can_send {
                                        theme::INK_GOLD
                                    } else {
                                        theme::INK_MUTED
                                    }),
                            )
                            .min_size(Vec2::new(56.0, 26.0)),
                        );
                        send_button_center = Some(send_btn.rect.center());
                        if send_btn.hovered() {
                            hovered_widget_id = Some("free_text:send".into());
                        }
                        if (send_btn.clicked() || enter_pressed) && can_send {
                            // Preserve exact verbatim string entered by the player.
                            submit_text = Some(self.draft.clone());
                        }
                    });

                    ui.label(
                        egui::RichText::new(if input_enabled {
                            strings.get(locale, "free_text.verbatim_hint")
                        } else {
                            strings.get(locale, "free_text.disabled")
                        })
                        .font(theme::badge_font())
                        .color(theme::INK_MUTED),
                    );
                });
            });

        if let Some(verbatim) = submit_text {
            nav.submit_free_text(&verbatim);
            nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CONFIRM, "free_text:send"));
            self.draft.clear();
        }

        FreeTextOutcome {
            rect: area.response.rect,
            has_focus,
            hovered_widget_id,
            input_center,
            send_button_center,
        }
    }
}
