//! Original visual design ("Obsidian & Brass Compass") for `tactical-ui`.
//! High-contrast dark obsidian-slate panels, burnished brass borders, warm ivory ink,
//! DPI-readable typography at 1440p+, and crisp geometric vector icons.
use crate::egui::{self, Color32, CornerRadius, FontId, Margin, Pos2, Rect, Stroke, Vec2};

pub const BG_PANEL: Color32 = Color32::from_rgba_premultiplied(16, 19, 24, 232);
pub const BG_CARD: Color32 = Color32::from_rgba_premultiplied(23, 27, 34, 240);
pub const BG_SLOT: Color32 = Color32::from_rgba_premultiplied(30, 35, 44, 245);
pub const BG_SLOT_HOVER: Color32 = Color32::from_rgba_premultiplied(44, 51, 63, 250);
pub const BG_SLOT_DISABLED: Color32 = Color32::from_rgba_premultiplied(22, 24, 29, 210);
pub const BG_BADGE: Color32 = Color32::from_rgba_premultiplied(12, 14, 18, 225);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(76, 82, 92);
pub const BORDER_BRASS: Color32 = Color32::from_rgb(164, 134, 86);
pub const BORDER_GOLD: Color32 = Color32::from_rgb(236, 192, 102);
pub const BORDER_CYAN: Color32 = Color32::from_rgb(106, 206, 224);

pub const INK_PRIMARY: Color32 = Color32::from_rgb(242, 238, 228);
pub const INK_SECONDARY: Color32 = Color32::from_rgb(178, 184, 196);
pub const INK_MUTED: Color32 = Color32::from_rgb(126, 132, 144);
pub const INK_GOLD: Color32 = Color32::from_rgb(242, 204, 120);
pub const INK_EMERALD: Color32 = Color32::from_rgb(96, 208, 146);
pub const INK_DANGER: Color32 = Color32::from_rgb(232, 92, 84);
pub const INK_CYAN: Color32 = Color32::from_rgb(128, 220, 236);

pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(66, 174, 118);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(228, 168, 68);
pub const ACCENT_CRIMSON: Color32 = Color32::from_rgb(198, 66, 66);
pub const ACCENT_CERULEAN: Color32 = Color32::from_rgb(66, 148, 196);

/// Logical typography sizes designed for crisp legibility at 1080p and 1440p (1.0x–1.5x DPI).
pub const FONT_BODY_PT: f32 = 14.5;
pub const FONT_LABEL_PT: f32 = 13.0;
pub const FONT_BADGE_PT: f32 = 12.0;
pub const FONT_TITLE_PT: f32 = 16.5;
pub const FONT_BANNER_PT: f32 = 18.0;

pub fn body_font() -> FontId {
    FontId::proportional(FONT_BODY_PT)
}

pub fn label_font() -> FontId {
    FontId::proportional(FONT_LABEL_PT)
}

pub fn badge_font() -> FontId {
    FontId::proportional(FONT_BADGE_PT)
}

pub fn title_font() -> FontId {
    FontId::proportional(FONT_TITLE_PT)
}

pub fn banner_font() -> FontId {
    FontId::proportional(FONT_BANNER_PT)
}

pub fn apply_tactical_style(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 6.0);
    style.visuals.override_text_color = Some(INK_PRIMARY);
    style.visuals.panel_fill = BG_PANEL;
    style.visuals.window_fill = BG_CARD;
    style.visuals.window_stroke = Stroke::new(1.2, BORDER_BRASS);
    style.visuals.widgets.noninteractive.bg_fill = BG_CARD;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, INK_PRIMARY);
    style.visuals.widgets.inactive.bg_fill = BG_SLOT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, INK_PRIMARY);
    style.visuals.widgets.hovered.bg_fill = BG_SLOT_HOVER;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.5, BORDER_GOLD);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.2, INK_PRIMARY);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(56, 48, 34);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.8, BORDER_GOLD);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.5, INK_GOLD);
    style.visuals.selection.bg_fill = Color32::from_rgba_premultiplied(164, 134, 86, 110);
    style.visuals.selection.stroke = Stroke::new(1.2, BORDER_GOLD);
}

pub fn hud_panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.2, BORDER_BRASS))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.4, BORDER_BRASS))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 12))
}

pub fn tooltip_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_premultiplied(14, 17, 22, 246))
        .stroke(Stroke::new(1.4, BORDER_GOLD))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(12, 10))
}

pub fn context_menu_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_premultiplied(18, 22, 29, 248))
        .stroke(Stroke::new(1.5, BORDER_BRASS))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 8))
}

pub fn banner_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_premultiplied(18, 21, 28, 238))
        .stroke(Stroke::new(1.5, BORDER_GOLD))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(16, 8))
}

/// Paint a crisp geometric icon inside `rect` for a given action icon ID (`pack:icon/...`).
pub fn paint_action_icon(painter: &egui::Painter, rect: Rect, icon_id: &str, tint: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.42;
    let stroke = Stroke::new((r * 0.16).clamp(1.6, 2.6), tint);
    let thin = Stroke::new((r * 0.11).clamp(1.2, 2.0), tint);
    let key = icon_id.rsplit('/').next().unwrap_or(icon_id);

    match key {
        "sword_swing" | "attack" => {
            // Diagonal blade + crossguard + pommel
            let tip = Pos2::new(c.x + r * 0.85, c.y - r * 0.85);
            let hilt = Pos2::new(c.x - r * 0.72, c.y + r * 0.72);
            painter.line_segment([hilt, tip], stroke);
            let g_mid = Pos2::new(c.x - r * 0.32, c.y + r * 0.32);
            painter.line_segment(
                [
                    Pos2::new(g_mid.x - r * 0.32, g_mid.y - r * 0.32),
                    Pos2::new(g_mid.x + r * 0.32, g_mid.y + r * 0.32),
                ],
                stroke,
            );
            // Motion arc
            let pts: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = -1.6 + (i as f32 / 8.0) * 1.4;
                    Pos2::new(c.x + a.cos() * r * 0.92, c.y + a.sin() * r * 0.92)
                })
                .collect();
            painter.add(egui::Shape::line(pts, thin));
        }
        "jump" => {
            // Parabolic arc + landing chevron
            let pts: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0;
                    let x = c.x + (t - 0.5) * r * 1.7;
                    let y = c.y + r * 0.55 - (4.0 * t * (1.0 - t)) * r * 1.15;
                    Pos2::new(x, y)
                })
                .collect();
            painter.add(egui::Shape::line(pts, stroke));
            let end = Pos2::new(c.x + r * 0.85, c.y + r * 0.55);
            painter.circle_stroke(end, r * 0.22, thin);
            painter.line_segment(
                [
                    Pos2::new(end.x - r * 0.32, end.y - r * 0.25),
                    end,
                ],
                thin,
            );
        }
        "arc_sweep" => {
            // 60-degree tactical cone wedge
            let apex = Pos2::new(c.x - r * 0.75, c.y + r * 0.65);
            let a0 = -1.05f32;
            let a1 = -0.15f32;
            let p0 = Pos2::new(apex.x + a0.cos() * r * 1.55, apex.y + a0.sin() * r * 1.55);
            let p1 = Pos2::new(apex.x + a1.cos() * r * 1.55, apex.y + a1.sin() * r * 1.55);
            painter.line_segment([apex, p0], stroke);
            painter.line_segment([apex, p1], stroke);
            let arc: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = a0 + (a1 - a0) * (i as f32 / 8.0);
                    Pos2::new(apex.x + a.cos() * r * 1.55, apex.y + a.sin() * r * 1.55)
                })
                .collect();
            painter.add(egui::Shape::line(arc, stroke));
        }
        "frost_ring" | "circle" => {
            // Concentric tactical AoE ring + crystalline axes
            painter.circle_stroke(c, r * 0.82, stroke);
            painter.circle_stroke(c, r * 0.36, thin);
            for i in 0..4 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let dx = a.cos() * r * 0.82;
                let dy = a.sin() * r * 0.82;
                painter.line_segment(
                    [Pos2::new(c.x - dx, c.y - dy), Pos2::new(c.x + dx, c.y + dy)],
                    thin,
                );
            }
        }
        "interact" => {
            // Diamond latch / gear node
            let pts = vec![
                Pos2::new(c.x, c.y - r * 0.85),
                Pos2::new(c.x + r * 0.85, c.y),
                Pos2::new(c.x, c.y + r * 0.85),
                Pos2::new(c.x - r * 0.85, c.y),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.circle_filled(c, r * 0.24, tint);
        }
        "examine" => {
            // Eye / inspection lens
            let top: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    let x = c.x + (t - 0.5) * r * 1.8;
                    let y = c.y - (4.0 * t * (1.0 - t)) * r * 0.65;
                    Pos2::new(x, y)
                })
                .collect();
            let bot: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    let x = c.x + (t - 0.5) * r * 1.8;
                    let y = c.y + (4.0 * t * (1.0 - t)) * r * 0.65;
                    Pos2::new(x, y)
                })
                .collect();
            painter.add(egui::Shape::line(top, stroke));
            painter.add(egui::Shape::line(bot, stroke));
            painter.circle_stroke(c, r * 0.30, stroke);
            painter.circle_filled(c, r * 0.12, tint);
        }
        "talk" => {
            // Speech plaque + pointer tail
            let bubble = Rect::from_center_size(
                Pos2::new(c.x, c.y - r * 0.15),
                Vec2::new(r * 1.65, r * 1.15),
            );
            painter.rect_stroke(bubble, CornerRadius::same(4), stroke, egui::StrokeKind::Middle);
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.25, bubble.bottom()),
                    Pos2::new(c.x - r * 0.55, c.y + r * 0.82),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.55, c.y + r * 0.82),
                    Pos2::new(c.x + r * 0.1, bubble.bottom()),
                ],
                stroke,
            );
        }
        "walk" | "run" => {
            // Single chevron (walk) or double chevrons (run)
            let count = if key == "run" { 2 } else { 1 };
            for i in 0..count {
                let ox = (i as f32 - (count as f32 - 1.0) * 0.5) * r * 0.65;
                let pts = vec![
                    Pos2::new(c.x + ox - r * 0.25, c.y - r * 0.55),
                    Pos2::new(c.x + ox + r * 0.35, c.y),
                    Pos2::new(c.x + ox - r * 0.25, c.y + r * 0.55),
                ];
                painter.add(egui::Shape::line(pts, stroke));
            }
        }
        _ => {
            // Compass star fallback
            painter.circle_stroke(c, r * 0.72, stroke);
            painter.circle_filled(c, r * 0.22, tint);
        }
    }
}
