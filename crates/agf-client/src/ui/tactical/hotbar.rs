//! Selected character's action hotbar: backend-driven actions, icons, cost/availability badges,
//! run/walk toggle, targeting-mode banner, and Esc/right-click cancellation.
use super::{
    bindings::KeyBindingsConfig,
    bridge::{ActionArea, TacticalActionSpec, TacticalNavBridge, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
    tooltip::{TooltipCandidate, TooltipContent},
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

pub struct HotbarOutcome {
    pub rect: Rect,
    pub hovered_widget_id: Option<String>,
    pub tooltip: Option<TooltipCandidate>,
    pub slot_centers: Vec<(String, Pos2)>,
    pub walk_toggle_center: Option<Pos2>,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    nav: &mut dyn TacticalNavBridge,
    strings: &StringTable,
    locale: Locale,
    bindings: &KeyBindingsConfig,
    screen_rect: Rect,
) -> HotbarOutcome {
    let snap = nav.snapshot().clone();
    let mut hovered_widget_id = None;
    let mut tooltip = None;
    let mut slot_centers = Vec::new();
    let mut walk_toggle_center = None;

    let mut enter_action: Option<String> = None;
    let mut unavailable_action: Option<String> = None;
    let mut cancel_targeting = false;
    let mut toggle_walk = false;

    let slot_w = 88.0f32;
    let slot_h = 82.0f32;
    let total_slots = snap.actions.len().max(1);
    let est_width = (76.0 + total_slots as f32 * (slot_w + 8.0) + 38.0)
        .min((screen_rect.width() - 356.0).max(320.0));
    let bar_h = if snap.targeting.is_some() {
        138.0
    } else {
        106.0
    };
    let left_clearance = 338.0f32;
    let avail_right = (screen_rect.right() - 16.0).max(left_clearance + est_width);
    let centered_x = left_clearance + ((avail_right - left_clearance - est_width) * 0.5).max(0.0);
    let anchor = Pos2::new(
        centered_x.max(left_clearance),
        (screen_rect.bottom() - bar_h - 14.0).max(16.0),
    );

    let area_resp = egui::Area::new(egui::Id::unique("tactical_hotbar"))
        .order(egui::Order::Middle)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            ui.set_max_width(est_width + 40.0);
            ui.vertical(|ui| {
                // Active targeting strip above the hotbar
                if let Some(targeting) = &snap.targeting {
                    egui::Frame::new()
                        .fill(Color32::from_rgba_premultiplied(36, 30, 18, 242))
                        .stroke(Stroke::new(1.5, theme::BORDER_GOLD))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(12, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(strings.fmt(
                                        locale,
                                        "hotbar.targeting_banner",
                                        &[("action", &targeting.action_name)],
                                    ))
                                    .font(theme::label_font())
                                    .color(theme::INK_GOLD),
                                );
                                ui.add_space(8.0);
                                let cancel_btn = ui.button(
                                    egui::RichText::new(strings.get(locale, "hotbar.targeting_cancel"))
                                        .font(theme::badge_font())
                                        .color(theme::INK_PRIMARY),
                                );
                                if cancel_btn.hovered() {
                                    hovered_widget_id = Some("hotbar:cancel_targeting".into());
                                }
                                if cancel_btn.clicked() {
                                    cancel_targeting = true;
                                }
                            });
                        });
                    ui.add_space(4.0);
                }

                // Main hotbar panel
                theme::hud_panel_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Leftmost Run / Walk mode toggle button (Contract §10.3)
                        let mode_size = Vec2::new(76.0, slot_h);
                        let (mode_rect, mode_resp) =
                            ui.allocate_exact_size(mode_size, egui::Sense::click());
                        walk_toggle_center = Some(mode_rect.center());
                        let is_walk = snap.walk_mode;
                        let mode_fill = if mode_resp.hovered() {
                            theme::BG_SLOT_HOVER
                        } else if is_walk {
                            Color32::from_rgba_premultiplied(28, 42, 46, 245)
                        } else {
                            theme::BG_SLOT
                        };
                        let mode_stroke = if is_walk {
                            Stroke::new(1.6, theme::BORDER_CYAN)
                        } else if mode_resp.hovered() {
                            Stroke::new(1.4, theme::BORDER_GOLD)
                        } else {
                            Stroke::new(1.0, theme::BORDER_SUBTLE)
                        };
                        let painter = ui.painter();
                        painter.rect_filled(mode_rect, CornerRadius::same(6), mode_fill);
                        painter.rect_stroke(
                            mode_rect,
                            CornerRadius::same(6),
                            mode_stroke,
                            egui::StrokeKind::Inside,
                        );
                        let icon_rect = Rect::from_center_size(
                            Pos2::new(mode_rect.center().x, mode_rect.top() + 26.0),
                            Vec2::new(34.0, 34.0),
                        );
                        theme::paint_action_icon(
                            painter,
                            icon_rect,
                            if is_walk { "walk" } else { "run" },
                            if is_walk {
                                theme::INK_CYAN
                            } else {
                                theme::INK_EMERALD
                            },
                        );
                        let mode_label = strings.get(
                            locale,
                            if is_walk {
                                "hotbar.move_mode_walk"
                            } else {
                                "hotbar.move_mode_run"
                            },
                        );
                        painter.text(
                            Pos2::new(mode_rect.center().x, mode_rect.bottom() - 25.0),
                            egui::Align2::CENTER_CENTER,
                            mode_label,
                            theme::label_font(),
                            theme::INK_PRIMARY,
                        );
                        painter.text(
                            Pos2::new(mode_rect.center().x, mode_rect.bottom() - 9.0),
                            egui::Align2::CENTER_CENTER,
                            &bindings.bindings.walk_run_toggle,
                            theme::badge_font(),
                            theme::INK_GOLD,
                        );
                        if mode_resp.hovered() {
                            hovered_widget_id = Some("hotbar:walk_toggle".into());
                            let thr = format!("{:.0}", bindings.run_distance_threshold_m);
                            tooltip = Some(TooltipCandidate {
                                key: "hotbar:walk_toggle".into(),
                                anchor_pos: mode_resp
                                    .hover_pos()
                                    .unwrap_or(mode_rect.center_top()),
                                content: TooltipContent {
                                    title: mode_label.to_owned(),
                                    subtitle: Some(strings.fmt(
                                        locale,
                                        "hotbar.move_mode_hint",
                                        &[("threshold", &thr)],
                                    )),
                                    status_badge: None,
                                    facts: Vec::new(),
                                },
                            });
                        }
                        if mode_resp.clicked() {
                            toggle_walk = true;
                        }

                        ui.separator();

                        if snap.selected_actor_ids.is_empty() {
                            ui.label(
                                egui::RichText::new(strings.get(locale, "hotbar.no_selection"))
                                    .font(theme::body_font())
                                    .color(theme::INK_MUTED),
                            );
                        } else if snap.actions.is_empty() {
                            ui.label(
                                egui::RichText::new(strings.get(locale, "hotbar.no_actions"))
                                    .font(theme::body_font())
                                    .color(theme::INK_MUTED),
                            );
                        } else {
                            for (idx, act) in snap.actions.iter().enumerate() {
                                let active_target = snap
                                    .targeting
                                    .as_ref()
                                    .is_some_and(|t| t.action_id == act.id);
                                let key_label = bindings.hotbar_key(idx).unwrap_or("");
                                let (slot_rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(slot_w, slot_h),
                                    egui::Sense::click(),
                                );
                                slot_centers.push((act.id.clone(), slot_rect.center()));
                                paint_action_slot(
                                    ui.painter(),
                                    slot_rect,
                                    act,
                                    key_label,
                                    active_target,
                                    resp.hovered(),
                                    snap.input_enabled,
                                );
                                if resp.hovered() {
                                    hovered_widget_id = Some(format!("hotbar:{}", act.id));
                                    tooltip = Some(build_action_tooltip(
                                        act,
                                        resp.hover_pos().unwrap_or(slot_rect.center_top()),
                                        strings,
                                        locale,
                                    ));
                                }
                                if resp.clicked() {
                                    if snap.input_enabled && act.cost.available {
                                        if active_target {
                                            cancel_targeting = true;
                                        } else {
                                            enter_action = Some(act.id.clone());
                                        }
                                    } else {
                                        unavailable_action = Some(act.id.clone());
                                    }
                                }
                            }
                        }
                    });
                });
            });
        });

    if toggle_walk {
        nav.set_walk_mode(!snap.walk_mode);
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CLICK, "hotbar:walk_toggle"));
    }
    if cancel_targeting {
        nav.cancel_targeting();
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::CANCEL,
            "hotbar:cancel_targeting",
        ));
    }
    if let Some(action_id) = enter_action {
        nav.enter_targeting(&action_id);
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::CLICK,
            format!("hotbar:{action_id}"),
        ));
    }
    if let Some(action_id) = unavailable_action {
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::ERROR,
            format!("hotbar:{action_id}"),
        ));
    }

    HotbarOutcome {
        rect: area_resp.response.rect,
        hovered_widget_id,
        tooltip,
        slot_centers,
        walk_toggle_center,
    }
}

fn paint_action_slot(
    painter: &egui::Painter,
    rect: Rect,
    act: &TacticalActionSpec,
    hotkey: &str,
    is_targeting: bool,
    hovered: bool,
    input_enabled: bool,
) {
    let available = input_enabled && act.cost.available;
    let fill = if is_targeting {
        Color32::from_rgba_premultiplied(56, 46, 24, 250)
    } else if !available {
        theme::BG_SLOT_DISABLED
    } else if hovered {
        theme::BG_SLOT_HOVER
    } else {
        theme::BG_SLOT
    };
    let stroke = if is_targeting {
        Stroke::new(2.2, theme::BORDER_GOLD)
    } else if !available {
        Stroke::new(1.0, Color32::from_rgb(56, 58, 64))
    } else if hovered {
        Stroke::new(1.6, theme::BORDER_GOLD)
    } else {
        Stroke::new(1.0, theme::BORDER_SUBTLE)
    };

    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.rect_stroke(rect, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);

    // Hotkey corner tag
    if !hotkey.is_empty() {
        let tag = Rect::from_min_size(Pos2::new(rect.left() + 3.0, rect.top() + 3.0), Vec2::new(18.0, 16.0));
        painter.rect_filled(tag, CornerRadius::same(3), theme::BG_BADGE);
        painter.text(
            tag.center(),
            egui::Align2::CENTER_CENTER,
            hotkey,
            theme::badge_font(),
            if available {
                theme::INK_GOLD
            } else {
                theme::INK_MUTED
            },
        );
    }

    // Action vector icon
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 25.0),
        Vec2::new(32.0, 32.0),
    );
    let icon_tint = if is_targeting {
        theme::INK_GOLD
    } else if available {
        theme::INK_PRIMARY
    } else {
        theme::INK_MUTED
    };
    theme::paint_action_icon(painter, icon_rect, &act.icon, icon_tint);

    // Action name
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 28.0),
        egui::Align2::CENTER_CENTER,
        &act.name,
        theme::label_font(),
        if available {
            theme::INK_PRIMARY
        } else {
            theme::INK_MUTED
        },
    );

    // Cost pill strip at bottom
    let cost_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 4.0, rect.bottom() - 18.0),
        Pos2::new(rect.right() - 4.0, rect.bottom() - 3.0),
    );
    painter.rect_filled(cost_rect, CornerRadius::same(3), theme::BG_BADGE);
    painter.text(
        cost_rect.center(),
        egui::Align2::CENTER_CENTER,
        &act.cost.label,
        theme::badge_font(),
        if available {
            theme::INK_GOLD
        } else {
            theme::INK_DANGER
        },
    );
}

fn build_action_tooltip(
    act: &TacticalActionSpec,
    anchor_pos: Pos2,
    strings: &StringTable,
    locale: Locale,
) -> TooltipCandidate {
    let mut facts = Vec::new();
    if act.range_m > 0.0 {
        let m = format!("{:.1}", act.range_m);
        facts.push((
            strings.get(locale, "hotbar.title").to_owned(),
            strings.fmt(locale, "hotbar.range_m", &[("meters", &m)]),
        ));
    }
    if let Some(area) = act.area {
        let desc = match area {
            ActionArea::Circle { radius_m } => {
                let r = format!("{radius_m:.1}");
                strings.fmt(locale, "hotbar.area_circle", &[("radius", &r)])
            }
            ActionArea::Cone {
                angle_deg,
                length_m,
            } => {
                let a = format!("{angle_deg:.0}");
                let l = format!("{length_m:.1}");
                strings.fmt(locale, "hotbar.area_cone", &[("angle", &a), ("length", &l)])
            }
        };
        facts.push((String::new(), desc));
    }
    let status = if act.cost.available {
        (
            format!(
                "{} · {}",
                strings.get(locale, "hotbar.available"),
                act.cost.label
            ),
            theme::INK_EMERALD,
        )
    } else {
        let reason = act
            .cost
            .disabled_reason
            .as_deref()
            .unwrap_or_else(|| strings.get(locale, "hotbar.unavailable"));
        (
            format!("{} · {reason}", strings.get(locale, "hotbar.unavailable")),
            theme::INK_DANGER,
        )
    };
    TooltipCandidate {
        key: format!("hotbar:{}", act.id),
        anchor_pos,
        content: TooltipContent {
            title: act.name.clone(),
            subtitle: None,
            status_badge: Some(status),
            facts,
        },
    }
}
