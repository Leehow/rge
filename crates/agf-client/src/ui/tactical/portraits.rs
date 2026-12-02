//! Party portrait bar: offscreen-rendered actor portraits, backend status bars,
//! hotkeys 1..N, and selection / active-turn highlights.
use super::{
    bindings::KeyBindingsConfig,
    bridge::{PartyMemberInfo, PortraitImage, TacticalNavBridge, UiSoundEvent},
    i18n::{Locale, StringTable},
    theme,
    tooltip::{TooltipCandidate, TooltipContent},
};
use crate::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, TextureHandle, Vec2};
use agf_core::{
    Mode, Scene,
    camera::{Controls, Focus, Pose, Projection},
};
use agf_render::Renderer;
use anyhow::Result;
use std::collections::BTreeMap;

/// Holds uploaded `egui` textures for offscreen-rendered party portraits.
#[derive(Default)]
pub struct PortraitCache {
    textures: BTreeMap<String, TextureHandle>,
}

impl PortraitCache {
    pub fn upload(&mut self, ctx: &egui::Context, actor_id: &str, img: PortraitImage) {
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [img.width as usize, img.height as usize],
            &img.rgba,
        );
        let handle = ctx.load_texture(
            format!("tactical-portrait-{actor_id}"),
            color,
            egui::TextureOptions::LINEAR,
        );
        self.textures.insert(actor_id.to_owned(), handle);
    }

    pub fn get(&self, actor_id: &str) -> Option<&TextureHandle> {
        self.textures.get(actor_id)
    }

    pub fn len(&self) -> usize {
        self.textures.len()
    }

    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }
}

/// Offscreen GPU portrait renderer hook using the exact `agf-render::Renderer` pipeline.
/// Frames the upper torso/head of an actor scene and returns RGBA8 pixels ready for `PortraitCache`.
pub fn render_actor_portrait_offscreen(
    renderer: &mut Renderer,
    actor_scene: &Scene,
    focus_point: [f32; 3],
    distance: f32,
    yaw_rad: f32,
    clear_rgba: [f64; 4],
) -> Result<PortraitImage> {
    let pose = Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: focus_point[0],
            v: focus_point[2],
            h: focus_point[1],
        },
        distance: distance.max(0.6),
        yaw_rad,
        pitch_rad: -0.14,
        ortho_height: 2.0,
        fov_y_rad: 0.52,
        near: 0.05,
        far: 40.0,
        controls: Controls {
            min_distance: 0.4,
            max_distance: 15.0,
            min_ortho_height: 0.5,
            max_ortho_height: 15.0,
            min_pitch_rad: -1.4,
            max_pitch_rad: 0.5,
        },
    };
    let size = renderer.size;
    renderer.clear_rgba = clear_rgba;
    renderer.camera = Some(pose.camera(Mode::Diorama, size));
    let ticket = renderer.draw(actor_scene, Mode::Diorama, [0, 0, size[0], size[1]], false, None, None)?;
    renderer.gpu.wait(ticket)?;
    let cap = renderer.capture()?;
    Ok(PortraitImage {
        width: cap.size[0],
        height: cap.size[1],
        rgba: cap.pixels,
    })
}

pub struct PortraitBarOutcome {
    pub rect: Rect,
    pub hovered_widget_id: Option<String>,
    pub tooltip: Option<TooltipCandidate>,
    pub portrait_centers: Vec<(String, Pos2)>,
}

/// Draw the party portrait bar docked on the left edge.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    nav: &mut dyn TacticalNavBridge,
    cache: &mut PortraitCache,
    strings: &StringTable,
    locale: Locale,
    bindings: &KeyBindingsConfig,
    top_offset: f32,
) -> PortraitBarOutcome {
    // Pull any newly rendered portraits from NAV / renderer hook.
    let actor_ids: Vec<String> = nav
        .snapshot()
        .party
        .iter()
        .map(|m| m.actor_id.clone())
        .collect();
    for id in &actor_ids {
        if cache.get(id).is_none()
            && let Some(img) = nav.take_portrait(id)
        {
            cache.upload(ctx, id, img);
        }
    }

    let party: Vec<PartyMemberInfo> = nav.snapshot().party.clone();
    let selected_ids: Vec<String> = nav.snapshot().selected_actor_ids.clone();

    let mut hovered_widget_id = None;
    let mut tooltip = None;
    let mut portrait_centers = Vec::new();
    let mut click_action: Option<(String, bool, bool)> = None; // (actor_id, shift, double_click)

    let area_resp = egui::Area::new(egui::Id::unique("tactical_party_bar"))
        .order(egui::Order::Middle)
        .constrain(false)
        .fade_in(false)
        .fixed_pos(Pos2::new(16.0, top_offset))
        .show(ctx, |ui| {
            theme::hud_panel_frame().show(ui, |ui| {
                ui.set_width(222.0);
                ui.set_max_width(222.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(strings.get(locale, "party.title"))
                            .font(theme::title_font())
                            .color(theme::INK_GOLD),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let count_str = selected_ids.len().to_string();
                        ui.label(
                            egui::RichText::new(strings.fmt(
                                locale,
                                "party.selected_count",
                                &[("count", &count_str)],
                            ))
                            .font(theme::badge_font())
                            .color(theme::INK_SECONDARY),
                        );
                    });
                });
                ui.add_space(4.0);

                for (idx, member) in party.iter().enumerate() {
                    let is_primary = selected_ids.first() == Some(&member.actor_id);
                    let is_selected = selected_ids.contains(&member.actor_id);
                    let hotkey = bindings
                        .party_key(idx)
                        .map(str::to_owned)
                        .unwrap_or_else(|| (idx + 1).to_string());

                    let card_size = Vec2::new(220.0, 74.0);
                    let (rect, resp) = ui.allocate_exact_size(card_size, egui::Sense::click());
                    portrait_centers.push((member.actor_id.clone(), rect.center()));

                    let fill = if is_primary {
                        Color32::from_rgba_premultiplied(44, 38, 28, 245)
                    } else if is_selected {
                        Color32::from_rgba_premultiplied(34, 36, 44, 240)
                    } else if resp.hovered() {
                        theme::BG_SLOT_HOVER
                    } else {
                        theme::BG_SLOT
                    };
                    let stroke = if is_primary {
                        Stroke::new(2.2, theme::BORDER_GOLD)
                    } else if is_selected {
                        Stroke::new(1.5, theme::BORDER_BRASS)
                    } else if resp.hovered() {
                        Stroke::new(1.4, theme::BORDER_GOLD)
                    } else {
                        Stroke::new(1.0, theme::BORDER_SUBTLE)
                    };

                    let painter = ui.painter();
                    painter.rect_filled(rect, CornerRadius::same(7), fill);
                    painter.rect_stroke(rect, CornerRadius::same(7), stroke, egui::StrokeKind::Inside);

                    // Left portrait box (56x56)
                    let thumb = Rect::from_min_size(
                        Pos2::new(rect.left() + 8.0, rect.top() + 9.0),
                        Vec2::new(56.0, 56.0),
                    );
                    painter.rect_filled(
                        thumb,
                        CornerRadius::same(5),
                        Color32::from_rgb(18, 22, 28),
                    );
                    if let Some(tex) = cache.get(&member.actor_id) {
                        painter.image(
                            tex.id(),
                            thumb,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        // Clean framed crest fallback when GPU portrait has not been pushed yet
                        let initial = member
                            .name
                            .chars()
                            .next()
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "?".into());
                        painter.circle_filled(
                            thumb.center(),
                            19.0,
                            Color32::from_rgb(42, 48, 60),
                        );
                        painter.text(
                            thumb.center(),
                            egui::Align2::CENTER_CENTER,
                            initial,
                            theme::title_font(),
                            theme::INK_GOLD,
                        );
                    }
                    painter.rect_stroke(
                        thumb,
                        CornerRadius::same(5),
                        Stroke::new(
                            1.2,
                            if is_primary {
                                theme::BORDER_GOLD
                            } else {
                                theme::BORDER_BRASS
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );

                    // Hotkey pill 1..N at top-left of portrait
                    let key_rect = Rect::from_min_size(
                        Pos2::new(thumb.left() - 2.0, thumb.top() - 2.0),
                        Vec2::new(19.0, 18.0),
                    );
                    painter.rect_filled(key_rect, CornerRadius::same(4), theme::BG_BADGE);
                    painter.rect_stroke(
                        key_rect,
                        CornerRadius::same(4),
                        Stroke::new(1.0, theme::BORDER_BRASS),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        key_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &hotkey,
                        theme::badge_font(),
                        theme::INK_GOLD,
                    );

                    // Active-turn emerald/gold pip at bottom-right of portrait
                    if member.is_active_turn {
                        let pip = Pos2::new(thumb.right() - 5.0, thumb.bottom() - 5.0);
                        painter.circle_filled(pip, 5.5, theme::ACCENT_EMERALD);
                        painter.circle_stroke(pip, 5.5, Stroke::new(1.2, theme::BG_BADGE));
                    }

                    // Name + status bars on right side
                    let info_left = thumb.right() + 10.0;
                    let info_w = (rect.right() - 10.0 - info_left).max(60.0);
                    painter.text(
                        Pos2::new(info_left, rect.top() + 10.0),
                        egui::Align2::LEFT_TOP,
                        &member.name,
                        theme::body_font(),
                        if is_primary {
                            theme::INK_GOLD
                        } else {
                            theme::INK_PRIMARY
                        },
                    );

                    let mut bar_y = rect.top() + 31.0;
                    for bar in member.status_bars.iter().take(2) {
                        let ratio = if bar.max > 0.001 {
                            (bar.current / bar.max).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let bar_rect = Rect::from_min_size(
                            Pos2::new(info_left, bar_y),
                            Vec2::new(info_w, 14.0),
                        );
                        painter.rect_filled(
                            bar_rect,
                            CornerRadius::same(3),
                            Color32::from_rgb(15, 18, 24),
                        );
                        let fill_rect = Rect::from_min_size(
                            bar_rect.min,
                            Vec2::new(bar_rect.width() * ratio, bar_rect.height()),
                        );
                        let c = Color32::from_rgba_unmultiplied(
                            bar.color_rgba[0],
                            bar.color_rgba[1],
                            bar.color_rgba[2],
                            bar.color_rgba[3],
                        );
                        painter.rect_filled(fill_rect, CornerRadius::same(3), c);
                        painter.rect_stroke(
                            bar_rect,
                            CornerRadius::same(3),
                            Stroke::new(0.8, theme::BORDER_SUBTLE),
                            egui::StrokeKind::Inside,
                        );
                        let label = format!(
                            "{} {:.0}/{:.0}",
                            bar.label,
                            bar.current.round(),
                            bar.max.round()
                        );
                        painter.text(
                            Pos2::new(bar_rect.left() + 5.0, bar_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            theme::badge_font(),
                            theme::INK_PRIMARY,
                        );
                        bar_y += 18.0;
                    }

                    if resp.hovered() {
                        hovered_widget_id = Some(format!("portrait:{}", member.actor_id));
                        let mut facts = Vec::new();
                        for bar in &member.status_bars {
                            facts.push((
                                bar.label.clone(),
                                format!("{:.0} / {:.0}", bar.current.round(), bar.max.round()),
                            ));
                        }
                        let hint = strings.fmt(locale, "party.hotkey_hint", &[("key", &hotkey)]);
                        tooltip = Some(TooltipCandidate {
                            key: format!("portrait:{}", member.actor_id),
                            anchor_pos: resp.hover_pos().unwrap_or(rect.right_center()),
                            content: TooltipContent {
                                title: member.name.clone(),
                                subtitle: member
                                    .is_active_turn
                                    .then(|| strings.get(locale, "party.active_turn").to_owned())
                                    .or_else(|| member.subtitle.clone()),
                                status_badge: Some((hint, theme::INK_GOLD)),
                                facts,
                            },
                        });
                    }

                    if resp.double_clicked() {
                        click_action = Some((member.actor_id.clone(), false, true));
                    } else if resp.clicked() {
                        let shift = ctx.input(|i| i.modifiers.shift);
                        click_action = Some((member.actor_id.clone(), shift, false));
                    }

                    ui.add_space(5.0);
                }
            });
        });

    if let Some((actor_id, shift, focus)) = click_action {
        nav.select_party_member(&actor_id, shift);
        if focus {
            nav.focus_camera_on(&actor_id);
        }
        nav.emit_sound(UiSoundEvent::new(
            UiSoundEvent::SELECT,
            format!("portrait:{actor_id}"),
        ));
    }

    PortraitBarOutcome {
        rect: area_resp.response.rect,
        hovered_widget_id,
        tooltip,
        portrait_centers,
    }
}
