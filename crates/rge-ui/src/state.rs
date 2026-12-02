use crate::layout::{ComputedNode, LayoutTree};
use crate::schema::{HitShape, NodeKind, Overflow, PointerEvents, Rect};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// CPU RGBA8 alpha mask source for irregular hit-testing.
#[derive(Clone, Debug)]
pub struct AlphaMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl AlphaMask {
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        let alpha = rgba.chunks_exact(4).map(|px| px[3]).collect();
        Self {
            width,
            height,
            alpha,
        }
    }
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0
            || self.height == 0
            || !(0. ..=1.).contains(&u)
            || !(0. ..=1.).contains(&v)
        {
            return 0.;
        }
        let x = ((u * self.width as f32).floor() as u32).min(self.width - 1);
        let y = ((v * self.height as f32).floor() as u32).min(self.height - 1);
        self.alpha[(y * self.width + x) as usize] as f32 / 255.
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NodeAnim {
    pub translate: [f32; 2],
    pub scale: f32,
    pub hover_t: f32,
    pub active_t: f32,
    pub appear_t: f32,
}

impl Default for NodeAnim {
    fn default() -> Self {
        Self {
            translate: [0., 0.],
            scale: 1.,
            hover_t: 0.,
            active_t: 0.,
            appear_t: 1.,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct InputCursor {
    /// Character index (0..=chars.count())
    pub cursor: usize,
    /// Optional anchor char index when text is selected.
    pub anchor: Option<usize>,
}

impl InputCursor {
    pub fn selection_range(&self, len: usize) -> Option<(usize, usize)> {
        let a = self.anchor?.min(len);
        let c = self.cursor.min(len);
        if a == c {
            None
        } else if a < c {
            Some((a, c))
        } else {
            Some((c, a))
        }
    }
}

#[derive(Clone, Debug)]
pub struct ToastItem {
    pub text: String,
    pub age: f32,
    pub duration: f32,
}

#[derive(Clone, Debug, Default)]
pub struct UiRuntimeState {
    pub hovered: Option<String>,
    pub active: Option<String>,
    pub focused: Option<String>,
    pub pointer: [f32; 2],
    pub time_secs: f32,
    pub scroll_offsets: BTreeMap<String, [f32; 2]>,
    pub scroll_velocities: BTreeMap<String, [f32; 2]>,
    pub input_values: BTreeMap<String, String>,
    pub input_cursors: BTreeMap<String, InputCursor>,
    pub ime_preedit: Option<String>,
    pub visibility_overrides: BTreeMap<String, bool>,
    pub anims: BTreeMap<String, NodeAnim>,
    pub data: BTreeMap<String, serde_json::Value>,
    // M3 Godot-grade controls, tooltips, tweens & viewport drag
    pub slider_values: BTreeMap<String, f32>,
    pub dragging_slider: Option<String>,
    pub switch_values: BTreeMap<String, bool>,
    pub switch_anim: BTreeMap<String, f32>,
    pub active_tabs: BTreeMap<String, String>,
    pub progress_anim: BTreeMap<String, f32>,
    pub progress_trail: BTreeMap<String, f32>,
    pub hover_node_id: Option<String>,
    pub hover_duration: f32,
    pub viewport_drag: Option<(String, [f32; 2], [f32; 2], bool)>,
    pub toasts: Vec<ToastItem>,
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0., 1.);
    1.0 - u * u * u
}

pub fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

impl UiRuntimeState {
    pub fn anim_of(&self, id: &str) -> NodeAnim {
        self.anims.get(id).copied().unwrap_or_default()
    }

    pub fn push_toast(&mut self, text: impl Into<String>, duration: f32) {
        self.toasts.push(ToastItem {
            text: text.into(),
            age: 0.0,
            duration: duration.max(0.8),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn is_animating(&self) -> bool {
        !self.toasts.is_empty()
            || self.dragging_slider.is_some()
            || self.viewport_drag.is_some()
            || (self.hover_node_id.is_some() && self.hover_duration < 0.45)
            || self
                .scroll_velocities
                .values()
                .any(|v| v[0].abs() > 0.5 || v[1].abs() > 0.5)
            || self.anims.values().any(|a| {
                (a.appear_t - 1.0).abs() > 0.01
                    || (a.hover_t > 0.01 && a.hover_t < 0.99)
                    || (a.active_t > 0.01 && a.active_t < 0.99)
            })
            || self.switch_anim.iter().any(|(id, &t)| {
                let target = if self.switch_values.get(id).copied().unwrap_or(false) {
                    1.0
                } else {
                    0.0
                };
                (t - target).abs() > 0.01
            })
            || self.progress_anim.iter().any(|(id, &v)| {
                let tr = self.progress_trail.get(id).copied().unwrap_or(v);
                (tr - v).abs() > 0.005
            })
    }

    pub fn tick(&mut self, dt_secs: f32, layout: &LayoutTree) {
        let dt = dt_secs.clamp(0., 0.1);
        self.time_secs += dt;

        // Tooltip hover timer
        if self.hovered != self.hover_node_id {
            self.hover_node_id = self.hovered.clone();
            self.hover_duration = 0.0;
        } else if self.hover_node_id.is_some() {
            self.hover_duration = (self.hover_duration + dt).min(2.0);
        }

        // Toasts lifecycle
        for toast in &mut self.toasts {
            toast.age += dt;
        }
        self.toasts.retain(|t| t.age < t.duration);

        // Momentum scrolling with exponential damping
        let mut active_scrolls = Vec::new();
        for (id, vel) in &mut self.scroll_velocities {
            if vel[0].abs() > 0.5 || vel[1].abs() > 0.5 {
                active_scrolls.push((id.clone(), *vel));
                let decay = (-14.0 * dt).exp();
                vel[0] *= decay;
                vel[1] *= decay;
                if vel[0].abs() <= 0.5 {
                    vel[0] = 0.;
                }
                if vel[1].abs() <= 0.5 {
                    vel[1] = 0.;
                }
            }
        }
        for (id, vel) in active_scrolls {
            if let Some(node) = layout.get(&id) {
                let max_y = (node.content_height - node.layout_rect.h).max(0.);
                let entry = self.scroll_offsets.entry(id).or_insert([0., 0.]);
                entry[1] = (entry[1] - vel[1] * dt).clamp(0., max_y);
            }
        }

        // Smooth node hover/active/appear transitions + Godot-style control tweens
        for node in &layout.nodes {
            let target_hover = if self.hovered.as_deref() == Some(node.id.as_str()) {
                1.0
            } else {
                0.0
            };
            let target_active = if self.active.as_deref() == Some(node.id.as_str()) {
                1.0
            } else {
                0.0
            };
            let duration = (node.style.transition_ms / 1000.).max(0.001);
            let step = (dt / duration).clamp(0., 1.);
            let anim = self.anims.entry(node.id.clone()).or_default();
            anim.hover_t += (target_hover - anim.hover_t) * step;
            anim.active_t += (target_active - anim.active_t) * step;
            if anim.appear_t < 1.0 {
                anim.appear_t = (anim.appear_t + step).min(1.0);
            }
            if node.kind == NodeKind::Button && !node.disabled {
                let target_scale = 1.0 + ease_out_cubic(anim.hover_t) * 0.025 - anim.active_t * 0.035;
                anim.scale += (target_scale - anim.scale) * step.max(0.28);
            } else if node.style.z_index >= 20 {
                // Springy Godot ease_out_back pop-in for floating drawers and modals
                let ease = ease_out_back(anim.appear_t);
                anim.scale = 0.94 + 0.06 * ease;
            } else {
                anim.scale = 1.0;
            }

            if node.kind == NodeKind::Switch {
                let target = if node.checked_value { 1.0 } else { 0.0 };
                let entry = self.switch_anim.entry(node.id.clone()).or_insert(target);
                *entry += (target - *entry) * (dt * 14.0).clamp(0., 1.);
                if (*entry - target).abs() < 0.004 {
                    *entry = target;
                }
            }
            if node.kind == NodeKind::ProgressBar {
                let target = node.progress_value.unwrap_or(0.0).clamp(0., 1.);
                let cur = self.progress_anim.entry(node.id.clone()).or_insert(target);
                *cur += (target - *cur) * (dt * 12.0).clamp(0., 1.);
                let cur_val = *cur;
                let trail = self.progress_trail.entry(node.id.clone()).or_insert(target);
                if cur_val > *trail {
                    // Healing: trail catches up immediately with bar
                    *trail = cur_val;
                } else {
                    // Damage: glowing trail smoothly drains behind the main bar!
                    *trail += (cur_val - *trail) * (dt * 3.2).clamp(0., 1.);
                }
            }
        }
    }

    pub fn toggle_visibility(&mut self, id: &str, default_visible: bool) -> bool {
        let current = self
            .visibility_overrides
            .get(id)
            .copied()
            .unwrap_or(default_visible);
        let next = !current;
        self.visibility_overrides.insert(id.to_owned(), next);
        if next {
            let anim = self.anims.entry(id.to_owned()).or_default();
            anim.appear_t = 0.0;
        }
        next
    }

    pub fn set_visible(&mut self, id: &str, visible: bool) {
        let was = self.visibility_overrides.get(id).copied().unwrap_or(false);
        self.visibility_overrides.insert(id.to_owned(), visible);
        if visible && !was {
            let anim = self.anims.entry(id.to_owned()).or_default();
            anim.appear_t = 0.0;
        }
    }

    pub fn selected_text(&self, id: &str) -> Option<String> {
        let text = self.input_values.get(id)?;
        let chars: Vec<char> = text.chars().collect();
        let cur = self.input_cursors.get(id)?;
        let (a, b) = cur.selection_range(chars.len())?;
        Some(chars[a..b].iter().collect())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    PointerMove { pos: [f32; 2] },
    PointerDown { pos: [f32; 2] },
    PointerUp { pos: [f32; 2] },
    Wheel { pos: [f32; 2], delta: [f32; 2] },
    TextInput { text: String },
    Backspace,
    DeleteForward,
    MoveCursor { delta: i32, select: bool },
    MoveHome { select: bool },
    MoveEnd { select: bool },
    SelectAll,
    Paste { text: String },
    Cut,
    Enter { shift: bool },
    Escape,
    ImePreedit(Option<String>),
    ImeCommit(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiAction {
    Click {
        id: String,
        action: Option<String>,
    },
    Toggle {
        id: String,
        target: String,
        visible: bool,
    },
    InputChanged {
        id: String,
        text: String,
    },
    InputSubmit {
        id: String,
        action: Option<String>,
        text: String,
    },
    ClipboardCopy {
        text: String,
    },
    ValueChanged {
        id: String,
        action: Option<String>,
        value: f32,
    },
    CheckedChanged {
        id: String,
        action: Option<String>,
        checked: bool,
    },
    TabChanged {
        id: String,
        tab_id: String,
        target: Option<String>,
    },
    ViewportClick {
        id: String,
        local_pos: [f32; 2],
    },
    ViewportHover {
        id: String,
        local_pos: [f32; 2],
    },
    ViewportDrag {
        id: String,
        delta: [f32; 2],
    },
    ViewportZoom {
        id: String,
        delta_y: f32,
    },
}

/// Returns ordered list of node indices in paint order (respecting z_index among siblings).
pub fn paint_order(layout: &LayoutTree) -> Vec<usize> {
    let mut order = Vec::with_capacity(layout.nodes.len());
    fn visit(idx: usize, layout: &LayoutTree, order: &mut Vec<usize>) {
        let node = &layout.nodes[idx];
        if !node.visible {
            return;
        }
        order.push(idx);
        let mut children = node.children.clone();
        children.sort_by_key(|&c| layout.nodes[c].style.z_index);
        for c in children {
            visit(c, layout, order);
        }
    }
    visit(layout.root, layout, &mut order);
    order
}

pub fn hit_test<'a>(
    layout: &'a LayoutTree,
    point: [f32; 2],
    masks: &BTreeMap<String, AlphaMask>,
) -> Option<&'a ComputedNode> {
    let order = paint_order(layout);
    for &idx in order.iter().rev() {
        let node = &layout.nodes[idx];
        if !node.visible || node.style.pointer_events == PointerEvents::None {
            continue;
        }
        if !node.clip_rect.contains(point) {
            continue;
        }
        let hit_eligible = node.interactive
            || node.kind == NodeKind::Viewport
            || node.style.overflow == Overflow::Scroll
            || node.style.background.is_some_and(|c| c.a > 0.05)
            || node.image.is_some();
        if !hit_eligible || !point_hits_node(node, point, masks) {
            continue;
        }
        if !node.interactive && node.kind != NodeKind::Viewport && node.tooltip.is_none() {
            let mut cur = node.parent_id.as_deref();
            while let Some(pid) = cur {
                if let Some(parent) = layout.get(pid) {
                    if (parent.interactive || parent.tooltip.is_some()) && parent.visible {
                        return Some(parent);
                    }
                    cur = parent.parent_id.as_deref();
                } else {
                    break;
                }
            }
        }
        return Some(node);
    }
    None
}

pub fn point_hits_node(
    node: &ComputedNode,
    point: [f32; 2],
    masks: &BTreeMap<String, AlphaMask>,
) -> bool {
    let r = node.layout_rect;
    match &node.style.hit_shape {
        HitShape::None => false,
        HitShape::Rect => r.contains(point),
        HitShape::Rounded => {
            if !r.contains(point) {
                return false;
            }
            let rad = node.style.radius.max_val().min(r.w * 0.5).min(r.h * 0.5);
            if rad <= 0.5 {
                return true;
            }
            let cx = (point[0] - (r.x + r.w * 0.5)).abs() - (r.w * 0.5 - rad);
            let cy = (point[1] - (r.y + r.h * 0.5)).abs() - (r.h * 0.5 - rad);
            if cx <= 0. || cy <= 0. {
                true
            } else {
                cx * cx + cy * cy <= rad * rad
            }
        }
        HitShape::Circle => {
            let [cx, cy] = r.center();
            let rad = r.w.min(r.h) * 0.5;
            let dx = point[0] - cx;
            let dy = point[1] - cy;
            dx * dx + dy * dy <= rad * rad
        }
        HitShape::AlphaMask { image, threshold } => {
            let vr = node.visual_rect;
            if !vr.contains(point) || vr.w <= 0. || vr.h <= 0. {
                return false;
            }
            let u = (point[0] - vr.x) / vr.w;
            let v = (point[1] - vr.y) / vr.h;
            masks
                .get(image)
                .map(|m| m.sample(u, v) >= *threshold)
                .unwrap_or_else(|| r.contains(point))
        }
    }
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn replace_selection_or_insert(val: &mut String, cur: &mut InputCursor, insert: &str) {
    let len = val.chars().count();
    cur.cursor = cur.cursor.min(len);
    if let Some((a, b)) = cur.selection_range(len) {
        let ba = char_to_byte(val, a);
        let bb = char_to_byte(val, b);
        val.replace_range(ba..bb, insert);
        cur.cursor = a + insert.chars().count();
        cur.anchor = None;
    } else {
        let bi = char_to_byte(val, cur.cursor);
        val.insert_str(bi, insert);
        cur.cursor += insert.chars().count();
    }
}

pub fn route_event(
    event: UiEvent,
    layout: &LayoutTree,
    doc: &crate::schema::UiDocument,
    state: &mut UiRuntimeState,
    masks: &BTreeMap<String, AlphaMask>,
) -> Vec<UiAction> {
    let mut actions = Vec::new();
    match event {
        UiEvent::PointerMove { pos } => {
            state.pointer = pos;
            if let Some(slider_id) = state.dragging_slider.clone()
                && let Some(node) = layout.get(&slider_id)
            {
                let v = slider_value_from_pos(node, pos[0]);
                state.slider_values.insert(slider_id.clone(), v);
                actions.push(UiAction::ValueChanged {
                    id: slider_id,
                    action: node.action.clone(),
                    value: v,
                });
                return actions;
            }
            if let Some((vp_id, origin, last, dragged)) = state.viewport_drag.as_mut() {
                let delta = [pos[0] - last[0], pos[1] - last[1]];
                *last = pos;
                let dist = ((pos[0] - origin[0]).powi(2) + (pos[1] - origin[1]).powi(2)).sqrt();
                if dist > 4.0 {
                    *dragged = true;
                }
                if *dragged && (delta[0].abs() > 0.01 || delta[1].abs() > 0.01) {
                    actions.push(UiAction::ViewportDrag {
                        id: vp_id.clone(),
                        delta,
                    });
                }
                return actions;
            }
            if let Some(hit) = hit_test(layout, pos, masks) {
                state.hovered = Some(hit.id.clone());
                if hit.kind == NodeKind::Viewport {
                    actions.push(UiAction::ViewportHover {
                        id: hit.id.clone(),
                        local_pos: [pos[0] - hit.layout_rect.x, pos[1] - hit.layout_rect.y],
                    });
                }
            } else {
                state.hovered = None;
            }
        }
        UiEvent::PointerDown { pos } => {
            state.pointer = pos;
            state.hover_duration = 0.0;
            if let Some(hit) = hit_test(layout, pos, masks) {
                state.hovered = Some(hit.id.clone());
                if hit.kind == NodeKind::Viewport {
                    state.focused = None;
                    state.ime_preedit = None;
                    state.viewport_drag = Some((hit.id.clone(), pos, pos, false));
                } else if hit.interactive {
                    state.active = Some(hit.id.clone());
                    if hit.kind == NodeKind::Slider {
                        state.focused = None;
                        state.ime_preedit = None;
                        state.dragging_slider = Some(hit.id.clone());
                        let v = slider_value_from_pos(hit, pos[0]);
                        state.slider_values.insert(hit.id.clone(), v);
                        actions.push(UiAction::ValueChanged {
                            id: hit.id.clone(),
                            action: hit.action.clone(),
                            value: v,
                        });
                    } else if hit.kind == NodeKind::Input {
                        state.focused = Some(hit.id.clone());
                        let len = state
                            .input_values
                            .get(&hit.id)
                            .map(|s| s.chars().count())
                            .unwrap_or(0);
                        let cur = state.input_cursors.entry(hit.id.clone()).or_default();
                        cur.cursor = len;
                        cur.anchor = None;
                    } else {
                        state.focused = None;
                        state.ime_preedit = None;
                    }
                } else {
                    state.focused = None;
                    state.ime_preedit = None;
                }
            } else {
                state.focused = None;
                state.ime_preedit = None;
            }
        }
        UiEvent::PointerUp { pos } => {
            state.pointer = pos;
            let pressed = state.active.take();
            if state.dragging_slider.take().is_some() {
                return actions;
            }
            if let Some((vp_id, _, _, dragged)) = state.viewport_drag.take() {
                if !dragged
                    && let Some(hit) = layout.get(&vp_id)
                {
                    actions.push(UiAction::ViewportClick {
                        id: vp_id,
                        local_pos: [pos[0] - hit.layout_rect.x, pos[1] - hit.layout_rect.y],
                    });
                }
                return actions;
            }
            if let Some(hit) = hit_test(layout, pos, masks) {
                if hit.kind == NodeKind::Viewport {
                    actions.push(UiAction::ViewportClick {
                        id: hit.id.clone(),
                        local_pos: [pos[0] - hit.layout_rect.x, pos[1] - hit.layout_rect.y],
                    });
                } else if pressed.as_deref() == Some(hit.id.as_str()) && hit.interactive {
                    if hit.kind == NodeKind::Switch {
                        let next = !hit.checked_value;
                        state.switch_values.insert(hit.id.clone(), next);
                        actions.push(UiAction::CheckedChanged {
                            id: hit.id.clone(),
                            action: hit.action.clone(),
                            checked: next,
                        });
                    } else if hit.kind == NodeKind::TabBar && !hit.tabs.is_empty() {
                        let tab_w = (hit.layout_rect.w / hit.tabs.len() as f32).max(1.);
                        let idx = (((pos[0] - hit.layout_rect.x) / tab_w).floor() as isize)
                            .clamp(0, hit.tabs.len() as isize - 1)
                            as usize;
                        let chosen = &hit.tabs[idx];
                        state.active_tabs.insert(hit.id.clone(), chosen.id.clone());
                        for tab in &hit.tabs {
                            if let Some(target) = &tab.target {
                                state.set_visible(target, tab.id == chosen.id);
                            }
                        }
                        actions.push(UiAction::TabChanged {
                            id: hit.id.clone(),
                            tab_id: chosen.id.clone(),
                            target: chosen.target.clone(),
                        });
                    } else {
                        if let Some(target) = &hit.toggle_target {
                            let def_vis = doc
                                .root
                                .find(target)
                                .and_then(|n| n.visible)
                                .unwrap_or(true);
                            let visible = state.toggle_visibility(target, def_vis);
                            actions.push(UiAction::Toggle {
                                id: hit.id.clone(),
                                target: target.clone(),
                                visible,
                            });
                        }
                        actions.push(UiAction::Click {
                            id: hit.id.clone(),
                            action: hit.action.clone(),
                        });
                    }
                }
            }
        }
        UiEvent::Wheel { pos, delta } => {
            let order = paint_order(layout);
            for &idx in order.iter().rev() {
                let node = &layout.nodes[idx];
                if !node.visible || !node.layout_rect.contains(pos) {
                    continue;
                }
                if node.style.overflow == Overflow::Scroll {
                    let max_scroll_y = (node.content_height - node.layout_rect.h).max(0.);
                    let entry = state.scroll_offsets.entry(node.id.clone()).or_insert([0., 0.]);
                    entry[1] = (entry[1] - delta[1]).clamp(0., max_scroll_y);
                    // Add smooth momentum impulse
                    let vel = state
                        .scroll_velocities
                        .entry(node.id.clone())
                        .or_insert([0., 0.]);
                    vel[1] = (vel[1] * 0.5 + delta[1] * 6.0).clamp(-1800., 1800.);
                    break;
                }
                if node.kind == NodeKind::Viewport {
                    actions.push(UiAction::ViewportZoom {
                        id: node.id.clone(),
                        delta_y: delta[1],
                    });
                    break;
                }
            }
        }
        UiEvent::TextInput { text } | UiEvent::Paste { text } => {
            if let Some(fid) = state.focused.clone() {
                let val = state.input_values.entry(fid.clone()).or_default();
                let cur = state.input_cursors.entry(fid.clone()).or_default();
                replace_selection_or_insert(val, cur, &text);
                actions.push(UiAction::InputChanged {
                    id: fid,
                    text: val.clone(),
                });
            }
        }
        UiEvent::Backspace => {
            if let Some(fid) = state.focused.clone() {
                let val = state.input_values.entry(fid.clone()).or_default();
                let cur = state.input_cursors.entry(fid.clone()).or_default();
                let len = val.chars().count();
                cur.cursor = cur.cursor.min(len);
                if let Some((a, b)) = cur.selection_range(len) {
                    let ba = char_to_byte(val, a);
                    let bb = char_to_byte(val, b);
                    val.replace_range(ba..bb, "");
                    cur.cursor = a;
                    cur.anchor = None;
                } else if cur.cursor > 0 {
                    let prev = cur.cursor - 1;
                    let ba = char_to_byte(val, prev);
                    let bb = char_to_byte(val, cur.cursor);
                    val.replace_range(ba..bb, "");
                    cur.cursor = prev;
                }
                actions.push(UiAction::InputChanged {
                    id: fid,
                    text: val.clone(),
                });
            }
        }
        UiEvent::DeleteForward => {
            if let Some(fid) = state.focused.clone() {
                let val = state.input_values.entry(fid.clone()).or_default();
                let cur = state.input_cursors.entry(fid.clone()).or_default();
                let len = val.chars().count();
                cur.cursor = cur.cursor.min(len);
                if let Some((a, b)) = cur.selection_range(len) {
                    let ba = char_to_byte(val, a);
                    let bb = char_to_byte(val, b);
                    val.replace_range(ba..bb, "");
                    cur.cursor = a;
                    cur.anchor = None;
                } else if cur.cursor < len {
                    let ba = char_to_byte(val, cur.cursor);
                    let bb = char_to_byte(val, cur.cursor + 1);
                    val.replace_range(ba..bb, "");
                }
                actions.push(UiAction::InputChanged {
                    id: fid,
                    text: val.clone(),
                });
            }
        }
        UiEvent::MoveCursor { delta, select } => {
            if let Some(fid) = state.focused.clone() {
                let len = state
                    .input_values
                    .get(&fid)
                    .map(|s| s.chars().count())
                    .unwrap_or(0);
                let cur = state.input_cursors.entry(fid).or_default();
                cur.cursor = cur.cursor.min(len);
                if select {
                    if cur.anchor.is_none() {
                        cur.anchor = Some(cur.cursor);
                    }
                } else {
                    cur.anchor = None;
                }
                cur.cursor = (cur.cursor as i64 + i64::from(delta)).clamp(0, len as i64) as usize;
            }
        }
        UiEvent::MoveHome { select } => {
            if let Some(fid) = state.focused.clone() {
                let cur = state.input_cursors.entry(fid).or_default();
                if select {
                    if cur.anchor.is_none() {
                        cur.anchor = Some(cur.cursor);
                    }
                } else {
                    cur.anchor = None;
                }
                cur.cursor = 0;
            }
        }
        UiEvent::MoveEnd { select } => {
            if let Some(fid) = state.focused.clone() {
                let len = state
                    .input_values
                    .get(&fid)
                    .map(|s| s.chars().count())
                    .unwrap_or(0);
                let cur = state.input_cursors.entry(fid).or_default();
                if select {
                    if cur.anchor.is_none() {
                        cur.anchor = Some(cur.cursor);
                    }
                } else {
                    cur.anchor = None;
                }
                cur.cursor = len;
            }
        }
        UiEvent::SelectAll => {
            if let Some(fid) = state.focused.clone() {
                let len = state
                    .input_values
                    .get(&fid)
                    .map(|s| s.chars().count())
                    .unwrap_or(0);
                let cur = state.input_cursors.entry(fid).or_default();
                cur.anchor = Some(0);
                cur.cursor = len;
            }
        }
        UiEvent::Cut => {
            if let Some(fid) = state.focused.clone()
                && let Some(selected) = state.selected_text(&fid)
            {
                let val = state.input_values.entry(fid.clone()).or_default();
                let cur = state.input_cursors.entry(fid.clone()).or_default();
                replace_selection_or_insert(val, cur, "");
                actions.push(UiAction::ClipboardCopy { text: selected });
                actions.push(UiAction::InputChanged {
                    id: fid,
                    text: val.clone(),
                });
            }
        }
        UiEvent::Enter { shift } => {
            if let Some(fid) = state.focused.clone() {
                let multiline = layout.get(&fid).is_some_and(|n| n.multiline);
                if shift && multiline {
                    let val = state.input_values.entry(fid.clone()).or_default();
                    let cur = state.input_cursors.entry(fid.clone()).or_default();
                    replace_selection_or_insert(val, cur, "\n");
                    actions.push(UiAction::InputChanged {
                        id: fid,
                        text: val.clone(),
                    });
                } else {
                    let val = state.input_values.get(&fid).cloned().unwrap_or_default();
                    let action = layout.get(&fid).and_then(|n| n.action.clone());
                    actions.push(UiAction::InputSubmit {
                        id: fid,
                        action,
                        text: val,
                    });
                }
            }
        }
        UiEvent::Escape => {
            if state.focused.is_some() {
                state.focused = None;
                state.ime_preedit = None;
            } else {
                // Close any topmost visible modal (z_index >= 40) on Escape
                for node in layout.nodes.iter().rev() {
                    if node.visible && node.style.z_index >= 40 {
                        state.visibility_overrides.insert(node.id.clone(), false);
                        actions.push(UiAction::Toggle {
                            id: "escape".into(),
                            target: node.id.clone(),
                            visible: false,
                        });
                        break;
                    }
                }
            }
        }
        UiEvent::ImePreedit(preedit) => {
            state.ime_preedit = preedit.filter(|s| !s.is_empty());
        }
        UiEvent::ImeCommit(text) => {
            state.ime_preedit = None;
            if let Some(fid) = state.focused.clone() {
                let val = state.input_values.entry(fid.clone()).or_default();
                let cur = state.input_cursors.entry(fid.clone()).or_default();
                replace_selection_or_insert(val, cur, &text);
                actions.push(UiAction::InputChanged {
                    id: fid,
                    text: val.clone(),
                });
            }
        }
    }
    actions
}

fn slider_value_from_pos(node: &ComputedNode, x: f32) -> f32 {
    let pad = 8.0_f32.min(node.layout_rect.w * 0.15);
    let track_x = node.layout_rect.x + pad;
    let track_w = (node.layout_rect.w - pad * 2.0).max(1.0);
    let t = ((x - track_x) / track_w).clamp(0.0, 1.0);
    let raw = node.slider_min + t * (node.slider_max - node.slider_min);
    if node.slider_step > 0.0 {
        let stepped = ((raw - node.slider_min) / node.slider_step).round() * node.slider_step
            + node.slider_min;
        stepped.clamp(node.slider_min, node.slider_max)
    } else {
        raw.clamp(node.slider_min, node.slider_max)
    }
}

/// Returns the focused input's cursor rect in logical pixels for OS IME placement.
pub fn ime_cursor_rect(layout: &LayoutTree, state: &UiRuntimeState) -> Option<Rect> {
    let fid = state.focused.as_deref()?;
    let node = layout.get(fid)?;
    if node.kind != NodeKind::Input {
        return None;
    }
    Some(Rect::new(
        node.layout_rect.x + node.style.padding.left,
        node.layout_rect.y + node.style.padding.top,
        node.layout_rect.w.max(1.),
        node.layout_rect.h.max(1.),
    ))
}
