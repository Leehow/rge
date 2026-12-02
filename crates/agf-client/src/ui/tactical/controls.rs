//! Data-driven Controls Card (shown at start and toggled by bound key) +
//! Hold-to-Highlight interactable labels overlay (calling NAV's highlight API).
use super::{
    bindings::KeyBindingsConfig,
    bridge::{TacticalNavBridge, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

pub struct ControlsOutcome {
    pub toolbar_rect: Rect,
    pub card_rect: Option<Rect>,
    pub hovered_widget_id: Option<String>,
    pub toggle_button_center: Option<Pos2>,
    pub locale_button_center: Option<Pos2>,
    pub close_card_center: Option<Pos2>,
}

/// Top-right utility strip (Controls toggle + Locale toggle) and collapsible Controls Card.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    show_card: &mut bool,
    locale: &mut Locale,
    nav: &mut dyn TacticalNavBridge,
    strings: &StringTable,
    bindings: &KeyBindingsConfig,
    screen_rect: Rect,
) -> ControlsOutcome {
    let mut hovered_widget_id = None;
    let mut toggle_button_center = None;
    let mut locale_button_center = None;
    let mut close_card_center = None;
    let mut toggled_card = false;
    let mut toggled_locale = false;

    // Compact top-right utility bar: [中文 / EN] [操作指南 F1]
    let toolbar_w = 216.0f32;
    let toolbar_pos = Pos2::new((screen_rect.right() - toolbar_w - 16.0).max(16.0), 16.0);
    let toolbar_area = egui::Area::new(egui::Id::unique("tactical_top_right_tools"))
        .order(egui::Order::Middle)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(toolbar_pos)
        .show(ctx, |ui| {
            theme::hud_panel_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let loc_label = match *locale {
                        Locale::ZhCn => format!(
                            "{} / {}",
                            strings.get(*locale, "locale.zh_cn"),
                            strings.get(*locale, "locale.en_us")
                        ),
                        Locale::EnUs => format!(
                            "{} / {}",
                            strings.get(*locale, "locale.en_us"),
                            strings.get(*locale, "locale.zh_cn")
                        ),
                    };
                    let loc_btn = ui.button(
                        egui::RichText::new(loc_label)
                            .font(theme::label_font())
                            .color(theme::INK_PRIMARY),
                    );
                    locale_button_center = Some(loc_btn.rect.center());
                    if loc_btn.hovered() {
                        hovered_widget_id = Some("controls:locale".into());
                    }
                    if loc_btn.clicked() {
                        toggled_locale = true;
                    }

                    let ctrl_text = format!(
                        "{} [{}]",
                        strings.get(*locale, "controls.open_button"),
                        bindings.bindings.controls_card_toggle
                    );
                    let ctrl_btn = ui.button(
                        egui::RichText::new(ctrl_text)
                            .font(theme::label_font())
                            .color(if *show_card {
                                theme::INK_GOLD
                            } else {
                                theme::INK_PRIMARY
                            }),
                    );
                    toggle_button_center = Some(ctrl_btn.rect.center());
                    if ctrl_btn.hovered() {
                        hovered_widget_id = Some("controls:toggle".into());
                    }
                    if ctrl_btn.clicked() {
                        toggled_card = true;
                    }
                });
            });
        });

    if toggled_locale {
        *locale = locale.toggle();
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CLICK, "controls:locale"));
    }
    if toggled_card {
        *show_card = !*show_card;
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CLICK, "controls:toggle"));
    }

    // Data-driven Controls Card (top-right below toolbar)
    let mut card_rect = None;
    let mut hide_card_clicked = false;
    if *show_card {
        let card_w = 332.0f32.min((screen_rect.width() - 32.0).max(260.0));
        let card_pos = Pos2::new(
            (screen_rect.right() - card_w - 16.0).max(16.0),
            toolbar_area.response.rect.bottom() + 10.0,
        );
        let resp = egui::Area::new(egui::Id::unique("tactical_controls_card"))
            .order(egui::Order::Foreground)
            .constrain(false)
            .fade_in(false)
            .fixed_pos(card_pos)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width(card_w - 28.0);
                    ui.set_max_width(card_w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(strings.get(*locale, "controls.title"))
                                .font(theme::title_font())
                                .color(theme::INK_GOLD),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let close_btn = ui.button(
                                egui::RichText::new(strings.get(*locale, "controls.close"))
                                    .font(theme::badge_font())
                                    .color(theme::INK_PRIMARY),
                            );
                            close_card_center = Some(close_btn.rect.center());
                            if close_btn.hovered() {
                                hovered_widget_id = Some("controls:close".into());
                            }
                            if close_btn.clicked() {
                                hide_card_clicked = true;
                            }
                        });
                    });
                    ui.label(
                        egui::RichText::new(strings.fmt(
                            *locale,
                            "controls.subtitle",
                            &[("toggle_key", &bindings.bindings.controls_card_toggle)],
                        ))
                        .font(theme::badge_font())
                        .color(theme::INK_SECONDARY),
                    );
                    ui.add_space(4.0);
                    ui.separator();

                    let party_keys = bindings.bindings.party_select.join(" / ");
                    let b = &bindings.bindings;

                    section_header(ui, strings.get(*locale, "controls.group_party"));
                    binding_row(ui, "LMB", strings.get(*locale, "controls.bind_select_click"));
                    binding_row(
                        ui,
                        &party_keys,
                        strings.get(*locale, "controls.bind_party_hotkeys"),
                    );

                    ui.add_space(4.0);
                    section_header(ui, strings.get(*locale, "controls.group_move"));
                    binding_row(ui, "LMB", strings.get(*locale, "controls.bind_move_click"));
                    binding_row(
                        ui,
                        &b.walk_run_toggle,
                        strings.get(*locale, "controls.bind_walk_toggle"),
                    );
                    binding_row(
                        ui,
                        &b.camera_pan,
                        strings.get(*locale, "controls.bind_camera_pan"),
                    );
                    binding_row(
                        ui,
                        &b.camera_rotate,
                        strings.get(*locale, "controls.bind_camera_rotate"),
                    );
                    binding_row(
                        ui,
                        &b.camera_recenter,
                        strings.get(*locale, "controls.bind_camera_recenter"),
                    );

                    ui.add_space(4.0);
                    section_header(ui, strings.get(*locale, "controls.group_action"));
                    binding_row(ui, "RMB", strings.get(*locale, "controls.bind_context_menu"));
                    binding_row(
                        ui,
                        &b.cancel,
                        strings.get(*locale, "controls.bind_cancel"),
                    );
                    binding_row(
                        ui,
                        &b.highlight_interactables,
                        strings.get(*locale, "controls.bind_highlight"),
                    );
                    binding_row(
                        ui,
                        &b.end_turn,
                        strings.get(*locale, "controls.bind_end_turn"),
                    );

                    ui.add_space(4.0);
                    section_header(ui, strings.get(*locale, "controls.group_ui"));
                    binding_row(
                        ui,
                        &b.controls_card_toggle,
                        strings.get(*locale, "controls.bind_controls_card"),
                    );
                    binding_row(
                        ui,
                        &b.focus_free_text,
                        strings.get(*locale, "controls.bind_free_text"),
                    );
                });
            });
        card_rect = Some(resp.response.rect);
    }

    if hide_card_clicked {
        *show_card = false;
        nav.emit_sound(UiSoundEvent::new(UiSoundEvent::CANCEL, "controls:close"));
    }

    ControlsOutcome {
        toolbar_rect: toolbar_area.response.rect,
        card_rect,
        hovered_widget_id,
        toggle_button_center,
        locale_button_center,
        close_card_center,
    }
}

/// Paint screen-space nameplates for every interactable in view when hold-to-highlight is active.
pub fn show_highlight_overlay(
    ctx: &egui::Context,
    nav: &dyn TacticalNavBridge,
    strings: &StringTable,
    locale: Locale,
    screen_rect: Rect,
) {
    let snap = nav.snapshot();
    if !snap.highlight_interactables {
        return;
    }

    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::unique("tactical_highlight_labels"),
    ));

    // Subtle status banner near top indicating highlight mode is held
    let count_str = snap.interactables_in_view.len().to_string();
    let banner_txt = strings.fmt(locale, "highlight.active_badge", &[("count", &count_str)]);
    let banner_galley = painter.layout_no_wrap(banner_txt, theme::label_font(), theme::INK_CYAN);
    let bpad = Vec2::new(12.0, 5.0);
    let bsize = banner_galley.size() + bpad * 2.0;
    let brect = Rect::from_center_size(
        Pos2::new(screen_rect.center().x, screen_rect.top() + 92.0),
        bsize,
    );
    painter.rect_filled(brect, CornerRadius::same(6), theme::BG_BADGE);
    painter.rect_stroke(
        brect,
        CornerRadius::same(6),
        Stroke::new(1.3, theme::BORDER_CYAN),
        egui::StrokeKind::Inside,
    );
    painter.galley(brect.min + bpad, banner_galley, theme::INK_CYAN);

    for item in &snap.interactables_in_view {
        let p = Pos2::new(item.screen_pos[0], item.screen_pos[1]);
        if !screen_rect.contains(p) {
            continue;
        }
        let label = format!("{} · {}", item.name, item.verb_hint);
        let galley = painter.layout_no_wrap(label, theme::label_font(), theme::INK_PRIMARY);
        let pad = Vec2::new(9.0, 4.0);
        let size = galley.size() + pad * 2.0;
        let rect = Rect::from_center_size(Pos2::new(p.x, p.y - 18.0), size);
        painter.rect_filled(
            rect,
            CornerRadius::same(5),
            Color32::from_rgba_premultiplied(12, 22, 28, 232),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.4, theme::BORDER_CYAN),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + pad, galley, theme::INK_PRIMARY);
        painter.line_segment(
            [Pos2::new(p.x, rect.bottom()), p],
            Stroke::new(1.4, theme::BORDER_CYAN),
        );
        painter.circle_filled(p, 3.5, theme::INK_CYAN);
    }
}

fn section_header(ui: &mut egui::Ui, title: &str) {
    ui.label(
        egui::RichText::new(title)
            .font(theme::label_font())
            .color(theme::INK_GOLD),
    );
}

fn binding_row(ui: &mut egui::Ui, key: &str, desc: &str) {
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(theme::BG_BADGE)
            .stroke(Stroke::new(1.0, theme::BORDER_BRASS))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(key)
                        .font(theme::badge_font())
                        .color(theme::INK_GOLD),
                );
            });
        ui.label(
            egui::RichText::new(desc)
                .font(theme::label_font())
                .color(theme::INK_PRIMARY),
        );
    });
}
