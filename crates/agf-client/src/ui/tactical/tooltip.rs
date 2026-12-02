//! Hover tooltips with strict 0.3 s dwell timer (`agf-interaction/0.1` §3).
//! Displays target/action name and backend-provided short facts, clamped inside the viewport.
use super::{
    bridge::HoveredTargetInfo,
    i18n::{Locale, StringTable},
    theme,
};
use crate::egui::{self, Color32, Pos2, Rect, Vec2};

pub const DEFAULT_TOOLTIP_DELAY_SECS: f64 = 0.3;

#[derive(Clone, Debug, PartialEq)]
pub struct TooltipContent {
    pub title: String,
    pub subtitle: Option<String>,
    pub status_badge: Option<(String, Color32)>,
    pub facts: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TooltipCandidate {
    pub key: String,
    pub anchor_pos: Pos2,
    pub content: TooltipContent,
}

impl TooltipCandidate {
    pub fn from_hovered_target(
        target: &HoveredTargetInfo,
        anchor_pos: Pos2,
        strings: &StringTable,
        locale: Locale,
    ) -> Self {
        let status_badge = if !target.reachable {
            Some((
                strings.get(locale, "tooltip.unreachable").to_owned(),
                theme::INK_DANGER,
            ))
        } else if let Some(d) = target.distance_m {
            let m = format!("{d:.1}");
            Some((
                strings.fmt(locale, "tooltip.distance", &[("meters", &m)]),
                theme::INK_CYAN,
            ))
        } else {
            None
        };
        let facts = target
            .facts
            .iter()
            .map(|f| (f.label.clone(), f.value.clone()))
            .collect();
        Self {
            key: format!("world:{}", target.object_id),
            anchor_pos,
            content: TooltipContent {
                title: target.name.clone(),
                subtitle: target.subtitle.clone(),
                status_badge,
                facts,
            },
        }
    }
}

/// Tracks hover dwell time so tooltips only appear after `delay_secs` (default 0.3 s).
#[derive(Clone, Debug, Default)]
pub struct TooltipTracker {
    current_key: Option<String>,
    hovered_since: f64,
    anchor_pos: Pos2,
    active_content: Option<TooltipContent>,
}

impl TooltipTracker {
    pub fn update(&mut self, candidate: Option<TooltipCandidate>, now_secs: f64) {
        match candidate {
            Some(cand) => {
                if self.current_key.as_deref() != Some(cand.key.as_str()) {
                    self.current_key = Some(cand.key);
                    self.hovered_since = now_secs;
                }
                self.anchor_pos = cand.anchor_pos;
                self.active_content = Some(cand.content);
            }
            None => {
                self.current_key = None;
                self.active_content = None;
            }
        }
    }

    pub fn dwell_secs(&self, now_secs: f64) -> f64 {
        if self.current_key.is_some() {
            (now_secs - self.hovered_since).max(0.0)
        } else {
            0.0
        }
    }

    pub fn is_visible(&self, now_secs: f64, delay_secs: f64) -> bool {
        self.active_content.is_some() && (now_secs - self.hovered_since) + 1e-6 >= delay_secs
    }

    pub fn active_title(&self) -> Option<&str> {
        self.active_content.as_ref().map(|c| c.title.as_str())
    }

    pub fn show(
        &self,
        ctx: &egui::Context,
        now_secs: f64,
        delay_secs: f64,
        screen_rect: Rect,
    ) -> Option<Rect> {
        if !self.is_visible(now_secs, delay_secs) {
            return None;
        }
        let content = self.active_content.as_ref()?;
        let est_w = 276.0f32;
        let est_h = 74.0 + content.facts.len() as f32 * 22.0;
        let mut pos = self.anchor_pos + Vec2::new(20.0, 18.0);
        if pos.x + est_w > screen_rect.right() - 12.0 {
            pos.x = (self.anchor_pos.x - est_w - 18.0).max(screen_rect.left() + 12.0);
        }
        if pos.y + est_h > screen_rect.bottom() - 12.0 {
            pos.y = (self.anchor_pos.y - est_h - 16.0).max(screen_rect.top() + 12.0);
        }

        let resp = egui::Area::new(egui::Id::unique("tactical_hover_tooltip"))
            .order(egui::Order::Tooltip)
            .constrain(false)
            .fade_in(false)
            .interactable(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                theme::tooltip_frame().show(ui, |ui| {
                    ui.set_max_width(268.0);
                    ui.label(
                        egui::RichText::new(&content.title)
                            .font(theme::title_font())
                            .color(theme::INK_GOLD),
                    );
                    if let Some(sub) = &content.subtitle {
                        ui.label(
                            egui::RichText::new(sub)
                                .font(theme::label_font())
                                .color(theme::INK_SECONDARY),
                        );
                    }
                    if let Some((badge, col)) = &content.status_badge {
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(badge)
                                .font(theme::badge_font())
                                .color(*col),
                        );
                    }
                    if !content.facts.is_empty() {
                        ui.add_space(3.0);
                        ui.separator();
                        for (label, value) in &content.facts {
                            ui.horizontal_wrapped(|ui| {
                                if !label.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!("{label}："))
                                            .font(theme::label_font())
                                            .color(theme::INK_SECONDARY),
                                    );
                                }
                                ui.label(
                                    egui::RichText::new(value)
                                        .font(theme::label_font())
                                        .color(theme::INK_PRIMARY),
                                );
                            });
                        }
                    }
                });
            });
        Some(resp.response.rect)
    }
}
