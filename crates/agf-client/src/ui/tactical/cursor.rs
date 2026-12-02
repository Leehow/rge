//! Tactical cursors: move (run / walk), talk, attack, interact, not-allowed, and targeting.
//! Updates both the platform cursor icon and a crisp foreground vector cursor overlay
//! (so offscreen replay captures show the exact cursor state at the pointer position).
use super::{
    bridge::{ActionArea, DefaultVerb, TacticalNavSnapshot},
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TacticalCursorKind {
    Default,
    MoveRun {
        distance_m: Option<f32>,
    },
    MoveWalk {
        distance_m: Option<f32>,
    },
    Talk,
    Attack,
    Interact,
    NotAllowed,
    Targeting {
        valid: bool,
        distance_m: Option<f32>,
        area: Option<ActionArea>,
    },
}

impl TacticalCursorKind {
    pub fn os_icon(self) -> egui::CursorIcon {
        match self {
            Self::Default => egui::CursorIcon::Default,
            Self::MoveRun { .. } | Self::MoveWalk { .. } => egui::CursorIcon::PointingHand,
            Self::Talk | Self::Interact => egui::CursorIcon::PointingHand,
            Self::Attack | Self::Targeting { valid: true, .. } => egui::CursorIcon::Crosshair,
            Self::NotAllowed | Self::Targeting { valid: false, .. } => {
                egui::CursorIcon::NotAllowed
            }
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::MoveRun { .. } => "move_run",
            Self::MoveWalk { .. } => "move_walk",
            Self::Talk => "talk",
            Self::Attack => "attack",
            Self::Interact => "interact",
            Self::NotAllowed => "not_allowed",
            Self::Targeting { .. } => "targeting",
        }
    }
}

/// Resolve the active cursor state from NAV's hovered target, ground hover, and targeting state.
pub fn resolve(
    snap: &TacticalNavSnapshot,
    pointer_over_hud: bool,
    run_threshold_m: f32,
) -> TacticalCursorKind {
    resolve_with_ground_style(snap, pointer_over_hud, run_threshold_m, |_| None)
}

pub(super) fn resolve_with_ground_style(
    snap: &TacticalNavSnapshot,
    pointer_over_hud: bool,
    run_threshold_m: f32,
    choose_walk: impl FnOnce(f32) -> Option<bool>,
) -> TacticalCursorKind {
    if pointer_over_hud {
        return TacticalCursorKind::Default;
    }
    if let Some(t) = &snap.targeting {
        return TacticalCursorKind::Targeting {
            valid: t.cursor_valid,
            distance_m: t.distance_m,
            area: t.area,
        };
    }
    if let Some(h) = &snap.hovered_target {
        if !h.reachable && !matches!(h.default_verb, DefaultVerb::Examine) {
            return TacticalCursorKind::NotAllowed;
        }
        return match h.default_verb {
            DefaultVerb::Attack => TacticalCursorKind::Attack,
            DefaultVerb::Talk => TacticalCursorKind::Talk,
            DefaultVerb::Interact | DefaultVerb::Examine => TacticalCursorKind::Interact,
            DefaultVerb::Blocked => TacticalCursorKind::NotAllowed,
            DefaultVerb::Move => {
                let d = h.distance_m;
                if snap.walk_mode || d.is_some_and(|v| v <= run_threshold_m) {
                    TacticalCursorKind::MoveWalk { distance_m: d }
                } else {
                    TacticalCursorKind::MoveRun { distance_m: d }
                }
            }
        };
    }
    if let Some(g) = &snap.ground_hover {
        if !g.reachable {
            return TacticalCursorKind::NotAllowed;
        }
        let walk = choose_walk(g.distance_m)
            .unwrap_or_else(|| snap.walk_mode || g.distance_m <= run_threshold_m);
        if walk {
            return TacticalCursorKind::MoveWalk {
                distance_m: Some(g.distance_m),
            };
        }
        return TacticalCursorKind::MoveRun {
            distance_m: Some(g.distance_m),
        };
    }
    TacticalCursorKind::Default
}

/// Paint the tactical cursor glyph and compact label at `pos` on the top foreground layer.
pub fn paint(
    ctx: &egui::Context,
    kind: TacticalCursorKind,
    pos: Pos2,
    strings: &StringTable,
    locale: Locale,
) {
    ctx.set_cursor_icon(kind.os_icon());
    if matches!(kind, TacticalCursorKind::Default) {
        return;
    }

    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("tactical_cursor_layer"),
    ));

    let badge_text: String;
    let accent: Color32;

    match kind {
        TacticalCursorKind::Default => return,
        TacticalCursorKind::MoveRun { distance_m } => {
            accent = theme::INK_EMERALD;
            let m = format!("{:.1}", distance_m.unwrap_or(0.0));
            badge_text = strings.fmt(locale, "cursor.move_run", &[("meters", &m)]);
            paint_pointer_ring(&painter, pos, accent, false);
            theme::paint_action_icon(
                &painter,
                Rect::from_center_size(pos + Vec2::new(15.0, -13.0), Vec2::new(18.0, 18.0)),
                "run",
                accent,
            );
        }
        TacticalCursorKind::MoveWalk { distance_m } => {
            accent = theme::INK_CYAN;
            let m = format!("{:.1}", distance_m.unwrap_or(0.0));
            badge_text = strings.fmt(locale, "cursor.move_walk", &[("meters", &m)]);
            paint_pointer_ring(&painter, pos, accent, false);
            theme::paint_action_icon(
                &painter,
                Rect::from_center_size(pos + Vec2::new(15.0, -13.0), Vec2::new(18.0, 18.0)),
                "walk",
                accent,
            );
        }
        TacticalCursorKind::Talk => {
            accent = theme::INK_GOLD;
            badge_text = strings.get(locale, "cursor.talk").to_owned();
            paint_badge_cursor(&painter, pos, "talk", accent);
        }
        TacticalCursorKind::Attack => {
            accent = theme::INK_DANGER;
            badge_text = strings.get(locale, "cursor.attack").to_owned();
            paint_badge_cursor(&painter, pos, "sword_swing", accent);
        }
        TacticalCursorKind::Interact => {
            accent = theme::INK_GOLD;
            badge_text = strings.get(locale, "cursor.interact").to_owned();
            paint_badge_cursor(&painter, pos, "interact", accent);
        }
        TacticalCursorKind::NotAllowed => {
            accent = theme::INK_DANGER;
            badge_text = strings.get(locale, "cursor.not_allowed").to_owned();
            painter.circle_filled(pos, 13.0, Color32::from_rgba_premultiplied(24, 12, 12, 215));
            painter.circle_stroke(pos, 11.5, Stroke::new(2.2, accent));
            painter.line_segment(
                [pos + Vec2::new(-7.5, -7.5), pos + Vec2::new(7.5, 7.5)],
                Stroke::new(2.4, accent),
            );
        }
        TacticalCursorKind::Targeting {
            valid,
            distance_m,
            area,
        } => {
            accent = if valid {
                theme::BORDER_GOLD
            } else {
                theme::INK_DANGER
            };
            let m = format!("{:.1}", distance_m.unwrap_or(0.0));
            badge_text = if valid {
                strings.fmt(locale, "cursor.targeting", &[("meters", &m)])
            } else {
                strings.get(locale, "tooltip.out_of_range").to_owned()
            };
            // Precision tactical targeting reticle + optional subtle area ring
            let outer_r = if area.is_some() { 24.0 } else { 18.0 };
            painter.circle_stroke(pos, outer_r, Stroke::new(2.0, accent));
            painter.circle_stroke(pos, 6.0, Stroke::new(1.6, theme::INK_PRIMARY));
            painter.circle_filled(pos, 2.2, accent);
            let ticks = [
                (Vec2::new(0.0, -outer_r - 6.0), Vec2::new(0.0, -10.0)),
                (Vec2::new(0.0, 10.0), Vec2::new(0.0, outer_r + 6.0)),
                (Vec2::new(-outer_r - 6.0, 0.0), Vec2::new(-10.0, 0.0)),
                (Vec2::new(10.0, 0.0), Vec2::new(outer_r + 6.0, 0.0)),
            ];
            for (a, b) in ticks {
                painter.line_segment([pos + a, pos + b], Stroke::new(2.0, accent));
            }
        }
    }

    // Compact pill badge below cursor
    let galley = painter.layout_no_wrap(badge_text, theme::badge_font(), accent);
    let pad = Vec2::new(8.0, 3.0);
    let pill_size = galley.size() + pad * 2.0;
    let pill_rect = Rect::from_min_size(
        Pos2::new(pos.x - pill_size.x * 0.5, pos.y + 24.0),
        pill_size,
    );
    painter.rect_filled(pill_rect, CornerRadius::same(4), theme::BG_BADGE);
    painter.rect_stroke(
        pill_rect,
        CornerRadius::same(4),
        Stroke::new(1.1, accent),
        egui::StrokeKind::Inside,
    );
    painter.galley(pill_rect.min + pad, galley, accent);
}

fn paint_pointer_ring(painter: &egui::Painter, pos: Pos2, accent: Color32, filled: bool) {
    if filled {
        painter.circle_filled(pos, 10.0, Color32::from_rgba_premultiplied(18, 22, 28, 200));
    }
    painter.circle_stroke(pos, 9.0, Stroke::new(2.0, accent));
    painter.circle_filled(pos, 2.5, accent);
}

fn paint_badge_cursor(painter: &egui::Painter, pos: Pos2, icon: &str, accent: Color32) {
    painter.circle_filled(pos, 14.0, Color32::from_rgba_premultiplied(16, 19, 24, 225));
    painter.circle_stroke(pos, 14.0, Stroke::new(1.8, accent));
    theme::paint_action_icon(
        painter,
        Rect::from_center_size(pos, Vec2::new(22.0, 22.0)),
        icon,
        accent,
    );
}
