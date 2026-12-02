//! Right-click target context menu listing backend-filtered valid actions for that target.
use super::{
    bridge::{ContextActionItem, HoveredTargetInfo, TacticalNavBridge, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub target_id: String,
    pub target_name: String,
    pub target_subtitle: Option<String>,
    pub anchor_pos: Pos2,
    pub actions: Vec<ContextActionItem>,
}

impl ContextMenuState {
    pub fn from_target(target: &HoveredTargetInfo, anchor_pos: Pos2) -> Self {
        Self {
            target_id: target.object_id.clone(),
            target_name: target.name.clone(),
            target_subtitle: target.subtitle.clone(),
            anchor_pos,
            actions: target.valid_actions.clone(),
        }
    }
}

pub struct ContextMenuOutcome {
    pub rect: Option<Rect>,
    pub hovered_widget_id: Option<String>,
    pub item_centers: Vec<(String, Pos2)>,
    pub closed: bool,
}

pub fn show(
    ctx: &egui::Context,
    menu: &mut Option<ContextMenuState>,
    nav: &mut dyn TacticalNavBridge,
    strings: &StringTable,
    locale: Locale,
    screen_rect: Rect,
) -> ContextMenuOutcome {
    let Some(state) = menu.clone() else {
        return ContextMenuOutcome {
            rect: None,
            hovered_widget_id: None,
            item_centers: Vec::new(),
            closed: false,
        };
    };

    let est_w = 228.0f32;
    let est_h = 62.0 + state.actions.len().max(1) as f32 * 36.0;
    let mut pos = state.anchor_pos + Vec2::new(6.0, 6.0);
    if pos.x + est_w > screen_rect.right() - 10.0 {
        pos.x = (state.anchor_pos.x - est_w - 6.0).max(screen_rect.left() + 10.0);
    }
    if pos.y + est_h > screen_rect.bottom() - 10.0 {
        pos.y = (screen_rect.bottom() - est_h - 10.0).max(screen_rect.top() + 10.0);
    }

    let mut hovered_widget_id = None;
    let mut item_centers = Vec::new();
    let mut invoked: Option<(String, String)> = None;
    let mut errored: Option<String> = None;
    let mut close_now = false;

    let area = egui::Area::new(egui::Id::unique("tactical_context_menu"))
        .order(egui::Order::Foreground)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            theme::context_menu_frame().show(ui, |ui| {
                ui.set_width(214.0);
                ui.set_max_width(214.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&state.target_name)
                            .font(theme::title_font())
                            .color(theme::INK_GOLD),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close_btn = ui.button(
                            egui::RichText::new("×")
                                .font(theme::body_font())
                                .color(theme::INK_SECONDARY),
                        );
                        if close_btn.clicked() {
                            close_now = true;
                        }
                    });
                });
                if let Some(sub) = &state.target_subtitle {
                    ui.label(
                        egui::RichText::new(sub)
                            .font(theme::badge_font())
                            .color(theme::INK_SECONDARY),
                    );
                }
                ui.separator();

                if state.actions.is_empty() {
                    ui.label(
                        egui::RichText::new(strings.get(locale, "context.no_actions"))
                            .font(theme::label_font())
                            .color(theme::INK_MUTED),
                    );
                } else {
                    for item in &state.actions {
                        let (row_rect, resp) =
                            ui.allocate_exact_size(Vec2::new(210.0, 32.0), egui::Sense::click());
                        item_centers.push((item.id.clone(), row_rect.center()));

                        let fill = if !item.available {
                            theme::BG_SLOT_DISABLED
                        } else if resp.hovered() {
                            theme::BG_SLOT_HOVER
                        } else {
                            theme::BG_SLOT
                        };
                        let stroke = if resp.hovered() && item.available {
                            Stroke::new(1.3, theme::BORDER_GOLD)
                        } else {
                            Stroke::new(0.8, theme::BORDER_SUBTLE)
                        };
                        let painter = ui.painter();
                        painter.rect_filled(row_rect, CornerRadius::same(5), fill);
                        painter.rect_stroke(
                            row_rect,
                            CornerRadius::same(5),
                            stroke,
                            egui::StrokeKind::Inside,
                        );

                        let icon_rect = Rect::from_center_size(
                            Pos2::new(row_rect.left() + 18.0, row_rect.center().y),
                            Vec2::new(20.0, 20.0),
                        );
                        let tint = if item.available {
                            theme::INK_GOLD
                        } else {
                            theme::INK_MUTED
                        };
                        theme::paint_action_icon(painter, icon_rect, &item.icon, tint);

                        painter.text(
                            Pos2::new(row_rect.left() + 36.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &item.label,
                            theme::body_font(),
                            if item.available {
                                theme::INK_PRIMARY
                            } else {
                                theme::INK_MUTED
                            },
                        );

                        if let Some(cost) = &item.cost_label {
                            painter.text(
                                Pos2::new(row_rect.right() - 8.0, row_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                cost,
                                theme::badge_font(),
                                if item.available {
                                    theme::INK_SECONDARY
                                } else {
                                    theme::INK_DANGER
                                },
                            );
                        }

                        if resp.hovered() {
                            hovered_widget_id = Some(format!("ctx:{}:{}", state.target_id, item.id));
                        }
                        if resp.clicked() {
                            if item.available {
                                invoked = Some((state.target_id.clone(), item.id.clone()));
                                close_now = true;
                            } else {
                                errored = Some(item.id.clone());
                            }
                        }
                        ui.add_space(3.0);
                    }
                }
            });
        });

    let rect = area.response.rect;
    // Close if user clicks outside the context menu
    let clicked_outside = ctx.input(|i| {
        i.pointer.primary_clicked()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !rect.contains(p))
    });
    if clicked_outside {
        close_now = true;
    }

    if let Some((target_id, action_id)) = invoked {
        nav.invoke_context_action(&target_id, &action_id);
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::CLICK,
            format!("ctx:{target_id}:{action_id}"),
        ));
    } else if let Some(action_id) = errored {
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::ERROR,
            format!("ctx:{}:{action_id}", state.target_id),
        ));
    } else if close_now {
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "context_menu"));
    }

    if close_now {
        *menu = None;
    }

    ContextMenuOutcome {
        rect: Some(rect),
        hovered_widget_id,
        item_centers,
        closed: close_now,
    }
}

/// Optional helper color for verb accents if needed by callers.
#[allow(dead_code)]
pub fn verb_accent(available: bool) -> Color32 {
    if available {
        theme::INK_GOLD
    } else {
        theme::INK_MUTED
    }
}
