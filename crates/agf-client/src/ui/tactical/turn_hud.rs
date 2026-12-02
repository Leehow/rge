//! Backend-driven turn-based UI hooks: turn banner, turn-order strip, movement budget readout,
//! and End-Turn button. The engine displays these; the backend owns all turn rules.
use super::{
    bindings::KeyBindingsConfig,
    bridge::{TacticalNavBridge, TurnMode, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

pub struct TurnHudOutcome {
    pub rect: Rect,
    pub hovered_widget_id: Option<String>,
    pub end_turn_center: Option<Pos2>,
}

pub fn show(
    ctx: &egui::Context,
    nav: &mut dyn TacticalNavBridge,
    strings: &StringTable,
    locale: Locale,
    bindings: &KeyBindingsConfig,
    screen_rect: Rect,
) -> TurnHudOutcome {
    let turn = nav.snapshot().turn.clone();
    let input_enabled = nav.snapshot().input_enabled;

    let mut hovered_widget_id = None;
    let mut end_turn_center = None;
    let mut end_turn_clicked = false;

    let est_w = if turn.mode == TurnMode::TurnBased {
        540.0f32.min((screen_rect.width() - 520.0).max(320.0))
    } else {
        260.0
    };
    let left_edge = 256.0f32;
    let right_edge = (screen_rect.right() - 360.0).max(left_edge + est_w);
    let anchor = Pos2::new(
        left_edge + ((right_edge - left_edge - est_w) * 0.5).max(0.0),
        14.0,
    );

    let area = egui::Area::new(egui::Id::unique("tactical_turn_hud"))
        .order(egui::Order::Middle)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            theme::banner_frame().show(ui, |ui| {
                match turn.mode {
                    TurnMode::Realtime => {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(strings.get(locale, "app.mode_tactical"))
                                    .font(theme::title_font())
                                    .color(theme::INK_GOLD),
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(strings.get(locale, "app.mode_realtime"))
                                    .font(theme::label_font())
                                    .color(theme::INK_EMERALD),
                            );
                        });
                    }
                    TurnMode::TurnBased => {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                let round_s = turn.round.max(1).to_string();
                                ui.label(
                                    egui::RichText::new(strings.fmt(
                                        locale,
                                        "turn.banner_round",
                                        &[("round", &round_s)],
                                    ))
                                    .font(theme::banner_font())
                                    .color(theme::INK_GOLD),
                                );
                                if let Some(actor) = &turn.active_actor_name {
                                    ui.separator();
                                    ui.label(
                                        egui::RichText::new(strings.fmt(
                                            locale,
                                            "turn.banner_active",
                                            &[("actor", actor)],
                                        ))
                                        .font(theme::body_font())
                                        .color(theme::INK_PRIMARY),
                                    );
                                }
                                ui.add_space(10.0);

                                // Movement budget readout
                                if let Some(budget) = turn.movement_budget {
                                    let rem = format!("{:.1}", budget.remaining_m());
                                    let max = format!("{:.1}", budget.max_m);
                                    let txt = strings.fmt(
                                        locale,
                                        "turn.movement_budget",
                                        &[("remaining", &rem), ("max", &max)],
                                    );
                                    let (bar_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(152.0, 22.0),
                                        egui::Sense::hover(),
                                    );
                                    let p = ui.painter();
                                    p.rect_filled(
                                        bar_rect,
                                        CornerRadius::same(4),
                                        Color32::from_rgb(14, 18, 22),
                                    );
                                    let fill_rect = Rect::from_min_size(
                                        bar_rect.min,
                                        Vec2::new(bar_rect.width() * budget.ratio(), bar_rect.height()),
                                    );
                                    p.rect_filled(
                                        fill_rect,
                                        CornerRadius::same(4),
                                        theme::ACCENT_EMERALD,
                                    );
                                    p.rect_stroke(
                                        bar_rect,
                                        CornerRadius::same(4),
                                        Stroke::new(1.0, theme::BORDER_SUBTLE),
                                        egui::StrokeKind::Inside,
                                    );
                                    p.text(
                                        bar_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        txt,
                                        theme::badge_font(),
                                        theme::INK_PRIMARY,
                                    );
                                }

                                ui.add_space(6.0);
                                let can_end = input_enabled && turn.can_end_turn && !turn.waiting_backend;
                                let btn_label = if turn.waiting_backend {
                                    strings.get(locale, "turn.waiting_backend").to_owned()
                                } else {
                                    format!(
                                        "{} [{}]",
                                        strings.get(locale, "turn.end_turn"),
                                        bindings.bindings.end_turn
                                    )
                                };
                                let btn = ui.add_enabled(
                                    can_end,
                                    egui::Button::new(
                                        egui::RichText::new(btn_label)
                                            .font(theme::label_font())
                                            .color(if can_end {
                                                theme::INK_GOLD
                                            } else {
                                                theme::INK_MUTED
                                            }),
                                    )
                                    .fill(Color32::from_rgb(46, 36, 22))
                                    .stroke(Stroke::new(
                                        1.4,
                                        if can_end {
                                            theme::BORDER_GOLD
                                        } else {
                                            theme::BORDER_SUBTLE
                                        },
                                    )),
                                );
                                end_turn_center = Some(btn.rect.center());
                                if btn.hovered() {
                                    hovered_widget_id = Some("turn:end_turn".into());
                                }
                                if btn.clicked() {
                                    end_turn_clicked = true;
                                }
                            });

                            // Compact turn order strip if supplied by backend
                            if !turn.turn_order.is_empty() {
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    for entry in &turn.turn_order {
                                        let chip_fill = if entry.is_active {
                                            Color32::from_rgba_premultiplied(54, 44, 24, 240)
                                        } else if entry.is_party {
                                            Color32::from_rgba_premultiplied(24, 34, 42, 220)
                                        } else {
                                            Color32::from_rgba_premultiplied(46, 24, 24, 220)
                                        };
                                        let chip_stroke = if entry.is_active {
                                            Stroke::new(1.3, theme::BORDER_GOLD)
                                        } else if entry.is_party {
                                            Stroke::new(0.9, theme::ACCENT_CERULEAN)
                                        } else {
                                            Stroke::new(0.9, theme::ACCENT_CRIMSON)
                                        };
                                        egui::Frame::new()
                                            .fill(chip_fill)
                                            .stroke(chip_stroke)
                                            .corner_radius(CornerRadius::same(4))
                                            .inner_margin(egui::Margin::symmetric(7, 2))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    egui::RichText::new(&entry.name)
                                                        .font(theme::badge_font())
                                                        .color(if entry.is_active {
                                                            theme::INK_GOLD
                                                        } else {
                                                            theme::INK_PRIMARY
                                                        }),
                                                );
                                            });
                                    }
                                });
                            }
                        });
                    }
                }
            });
        });

    if end_turn_clicked {
        nav.request_end_turn();
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::TURN_END, "turn:end_turn"));
    }

    TurnHudOutcome {
        rect: area.response.rect,
        hovered_widget_id,
        end_turn_center,
    }
}
