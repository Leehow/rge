use crate::schema::{
    Align, Dim, Justify, NodeKind, Overflow, PositionMode, Rect, ResolvedStyle, Theme, UiDocument,
    UiNode,
};
use crate::state::UiRuntimeState;
use crate::text::TextEngine;
use std::collections::BTreeMap;
use taffy::prelude::*;

#[derive(Clone, Debug)]
pub struct ComputedNode {
    pub id: String,
    pub parent_id: Option<String>,
    pub depth: usize,
    pub kind: NodeKind,
    pub visible: bool,
    pub disabled: bool,
    pub interactive: bool,
    pub hovered: bool,
    pub active: bool,
    pub focused: bool,
    pub style: ResolvedStyle,
    /// Layout box in logical pixels relative to window top-left.
    pub layout_rect: Rect,
    /// Visual box after applying visual_outset, translate, and scale.
    pub visual_rect: Rect,
    /// Effective clip rectangle inherited from clipping ancestors.
    pub clip_rect: Rect,
    pub clipped: bool,
    pub child_overflow: bool,
    pub content_height: f32,
    pub scroll_offset: [f32; 2],
    pub children: Vec<usize>,
    /// Text resolved for rendering (for Input nodes, includes live value + IME preedit).
    pub display_text: Option<String>,
    pub is_placeholder: bool,
    pub multiline: bool,
    pub tooltip: Option<String>,
    pub progress_value: Option<f32>,
    pub slider_value: f32,
    pub slider_min: f32,
    pub slider_max: f32,
    pub slider_step: f32,
    pub checked_value: bool,
    pub tabs: Vec<crate::schema::TabItem>,
    pub active_tab: Option<String>,
    pub image: Option<String>,
    pub src_rect: Option<[f32; 4]>,
    pub action: Option<String>,
    pub toggle_target: Option<String>,
    pub viewport_scene: Option<String>,
    pub layers: Vec<crate::schema::PaintLayer>,
    pub foreground_layers: Vec<crate::schema::PaintLayer>,
}

#[derive(Clone, Debug)]
pub struct LayoutTree {
    pub viewport: [f32; 2],
    pub scale_factor: f32,
    pub nodes: Vec<ComputedNode>,
    pub by_id: BTreeMap<String, usize>,
    pub root: usize,
}

impl LayoutTree {
    pub fn get(&self, id: &str) -> Option<&ComputedNode> {
        self.by_id.get(id).map(|&i| &self.nodes[i])
    }
}

struct MeasureCtx {
    text: String,
    rich: bool,
    font_family: Option<String>,
    font_size: f32,
    font_weight: u16,
    line_height: f32,
}

pub fn compute_layout(
    doc: &UiDocument,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    viewport: [f32; 2],
    scale_factor: f32,
    world_anchors: &BTreeMap<String, [f32; 2]>,
) -> LayoutTree {
    let mut taffy: TaffyTree<MeasureCtx> = TaffyTree::new();
    let mut nodes: Vec<ComputedNode> = Vec::new();
    let mut taffy_ids: Vec<Option<NodeId>> = Vec::new();
    let mut by_id = BTreeMap::new();

    #[allow(clippy::too_many_arguments)]
    fn build(
        node: &UiNode,
        parent_idx: Option<usize>,
        parent_kind: Option<NodeKind>,
        depth: usize,
        theme: &Theme,
        runtime: &UiRuntimeState,
        taffy: &mut TaffyTree<MeasureCtx>,
        nodes: &mut Vec<ComputedNode>,
        taffy_ids: &mut Vec<Option<NodeId>>,
        by_id: &mut BTreeMap<String, usize>,
    ) -> usize {
        let bound_visible = node
            .bind_visible
            .as_deref()
            .and_then(|k| runtime.data.get(k))
            .and_then(|v| v.as_bool());
        let visible = runtime
            .visibility_overrides
            .get(&node.id)
            .copied()
            .or(bound_visible)
            .unwrap_or_else(|| node.visible.unwrap_or(true));
        let disabled = node.disabled;
        let hovered = runtime.hovered.as_deref() == Some(node.id.as_str());
        let active = runtime.active.as_deref() == Some(node.id.as_str());
        let focused = runtime.focused.as_deref() == Some(node.id.as_str());
        let mut style = ResolvedStyle::resolve(node, theme, hovered, active, focused, disabled);
        if let Some(bw_key) = node.bind_width.as_deref()
            && let Some(val) = runtime.data.get(bw_key)
        {
            if let Some(s) = val.as_str() {
                style.width = crate::schema::DimSpec::Str(s.to_owned()).resolve();
            } else if let Some(n) = val.as_f64() {
                style.width = Dim::Px(n as f32);
            }
        }
        let progress_value = node
            .bind_progress
            .as_deref()
            .and_then(|k| runtime.data.get(k))
            .and_then(|v| v.as_f64())
            .map(|n| (n as f32).clamp(0., 1.))
            .or_else(|| node.value.filter(|_| node.kind == NodeKind::ProgressBar).map(|v| v.clamp(0., 1.)));
        let slider_min = node.min.unwrap_or(0.0);
        let slider_max = node.max.unwrap_or(1.0).max(slider_min + 0.0001);
        let slider_step = node.step.unwrap_or(0.0).max(0.0);
        let slider_value = runtime
            .slider_values
            .get(&node.id)
            .copied()
            .or_else(|| {
                node.bind_value
                    .as_deref()
                    .and_then(|k| runtime.data.get(k))
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
            })
            .or(node.value)
            .unwrap_or(slider_min)
            .clamp(slider_min, slider_max);
        let checked_value = runtime
            .switch_values
            .get(&node.id)
            .copied()
            .or_else(|| {
                node.bind_checked
                    .as_deref()
                    .and_then(|k| runtime.data.get(k))
                    .and_then(|v| v.as_bool())
            })
            .or(node.checked)
            .unwrap_or(false);
        let active_tab = runtime
            .active_tabs
            .get(&node.id)
            .cloned()
            .or_else(|| node.active_tab.clone())
            .or_else(|| node.tabs.first().map(|t| t.id.clone()));
        let interactive = !disabled
            && style.pointer_events == crate::schema::PointerEvents::Auto
            && (matches!(
                node.kind,
                NodeKind::Button
                    | NodeKind::Input
                    | NodeKind::Slider
                    | NodeKind::Switch
                    | NodeKind::TabBar
            ) || node.action.is_some()
                || node.toggle_target.is_some());

        let bound_text = node
            .bind_text
            .as_deref()
            .and_then(|k| runtime.data.get(k))
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            });
        let (display_text, is_placeholder) = if node.kind == NodeKind::Input {
            let live = runtime
                .input_values
                .get(&node.id)
                .cloned()
                .or(bound_text)
                .or_else(|| node.text.clone())
                .unwrap_or_default();
            let combined = if focused && let Some(preedit) = &runtime.ime_preedit {
                format!("{live}{preedit}")
            } else {
                live
            };
            if combined.is_empty() {
                (node.placeholder.clone(), true)
            } else {
                (Some(combined), false)
            }
        } else {
            (bound_text.or_else(|| node.text.clone()), false)
        };

        let idx = nodes.len();
        by_id.insert(node.id.clone(), idx);
        let scroll_offset = runtime
            .scroll_offsets
            .get(&node.id)
            .copied()
            .unwrap_or([0., 0.]);
        let mut layers = Vec::new();
        let mut foreground_layers = node.foreground_layers.clone();
        for cls in node.class_names() {
            if let Some(cl) = theme.class_layers.get(cls) {
                layers.extend(cl.iter().cloned());
            }
            if let Some(cfl) = theme.class_foreground_layers.get(cls) {
                foreground_layers.extend(cfl.iter().cloned());
            }
        }
        layers.extend(node.layers.iter().cloned());

        nodes.push(ComputedNode {
            id: node.id.clone(),
            parent_id: parent_idx.map(|p| nodes[p].id.clone()),
            depth,
            kind: node.kind,
            visible,
            disabled,
            interactive,
            hovered,
            active,
            focused,
            style: style.clone(),
            layout_rect: Rect::ZERO,
            visual_rect: Rect::ZERO,
            clip_rect: Rect::ZERO,
            clipped: false,
            child_overflow: false,
            content_height: 0.,
            scroll_offset,
            children: Vec::new(),
            display_text: display_text.clone(),
            is_placeholder,
            multiline: node.multiline,
            tooltip: node.tooltip.clone(),
            progress_value,
            slider_value,
            slider_min,
            slider_max,
            slider_step,
            checked_value,
            tabs: node.tabs.clone(),
            active_tab,
            image: style.image.clone().or_else(|| node.image.clone()),
            src_rect: node.src_rect,
            action: node.action.clone(),
            toggle_target: node.toggle_target.clone(),
            viewport_scene: node.viewport_scene.clone(),
            layers,
            foreground_layers,
        });
        taffy_ids.push(None);

        let mut child_indices = Vec::new();
        let mut child_taffy = Vec::new();
        for child in &node.children {
            let c_idx = build(
                child,
                Some(idx),
                Some(node.kind),
                depth + 1,
                theme,
                runtime,
                taffy,
                nodes,
                taffy_ids,
                by_id,
            );
            child_indices.push(c_idx);
            if let Some(tid) = taffy_ids[c_idx] {
                child_taffy.push(tid);
            }
        }
        nodes[idx].children = child_indices;

        let t_style = to_taffy_style(node.kind, parent_kind, &style, visible);
        let tid = if visible
            && child_taffy.is_empty()
            && let Some(text) = display_text.filter(|_| {
                matches!(
                    node.kind,
                    NodeKind::Text | NodeKind::RichText | NodeKind::Button | NodeKind::Input
                )
            }) {
            taffy
                .new_leaf_with_context(
                    t_style,
                    MeasureCtx {
                        text,
                        rich: node.kind == NodeKind::RichText,
                        font_family: style.font_family.clone(),
                        font_size: style.font_size,
                        font_weight: style.font_weight,
                        line_height: style.line_height,
                    },
                )
                .unwrap()
        } else {
            taffy.new_with_children(t_style, &child_taffy).unwrap()
        };
        taffy_ids[idx] = Some(tid);
        idx
    }

    let root_idx = build(
        &doc.root,
        None,
        None,
        0,
        theme,
        runtime,
        &mut taffy,
        &mut nodes,
        &mut taffy_ids,
        &mut by_id,
    );

    if let Some(root_tid) = taffy_ids[root_idx] {
        let available = Size {
            width: AvailableSpace::Definite(viewport[0]),
            height: AvailableSpace::Definite(viewport[1]),
        };
        let _ = taffy.compute_layout_with_measure(
            root_tid,
            available,
            |known_dimensions, available_space, _node_id, node_context, _style| {
                let Some(ctx) = node_context else {
                    return Size::ZERO;
                };
                let max_w = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let [w, h] = if ctx.rich {
                    text_engine.measure_rich(
                        &ctx.text,
                        ctx.font_family.as_deref(),
                        ctx.font_size,
                        ctx.font_weight,
                        ctx.line_height,
                        max_w,
                        scale_factor,
                    )
                } else {
                    text_engine.measure(
                        &ctx.text,
                        ctx.font_family.as_deref(),
                        ctx.font_size,
                        ctx.font_weight,
                        ctx.line_height,
                        max_w,
                        scale_factor,
                    )
                };
                Size {
                    width: known_dimensions.width.unwrap_or(w),
                    height: known_dimensions.height.unwrap_or(h),
                }
            },
        );
    }

    let root_clip = Rect::new(0., 0., viewport[0], viewport[1]);

    #[allow(clippy::too_many_arguments)]
    fn resolve_rects(
        idx: usize,
        origin: [f32; 2],
        inherited_clip: Rect,
        taffy: &TaffyTree<MeasureCtx>,
        taffy_ids: &[Option<NodeId>],
        nodes: &mut [ComputedNode],
        doc_root: &UiNode,
        viewport: [f32; 2],
        runtime: &UiRuntimeState,
        world_anchors: &BTreeMap<String, [f32; 2]>,
    ) {
        if !nodes[idx].visible {
            return;
        }
        let mut rect = if let Some(tid) = taffy_ids[idx]
            && let Ok(lay) = taffy.layout(tid)
        {
            Rect::new(
                origin[0] + lay.location.x,
                origin[1] + lay.location.y,
                lay.size.width,
                lay.size.height,
            )
        } else {
            Rect::ZERO
        };

        // WorldAnchor places node centered above its anchor point in screen space.
        if nodes[idx].kind == NodeKind::WorldAnchor {
            let anchor = world_anchors.get(&nodes[idx].id).copied().or_else(|| {
                doc_root
                    .find(&nodes[idx].id)
                    .and_then(|n| n.world_anchor)
                    .map(|[u, v]| [u * viewport[0], v * viewport[1]])
            });
            if let Some([ax, ay]) = anchor {
                rect.x = ax - rect.w * 0.5;
                rect.y = ay - rect.h;
            }
        }

        // Apply animated translation & scale for visual_rect
        let anim = runtime.anim_of(&nodes[idx].id);
        let tx = nodes[idx].style.translate[0] + anim.translate[0];
        let ty = nodes[idx].style.translate[1] + anim.translate[1];
        let scale = (nodes[idx].style.scale * anim.scale).max(0.01);
        let mut visual = rect.expand(nodes[idx].style.visual_outset);
        if (scale - 1.).abs() > 1e-4 {
            let [cx, cy] = visual.center();
            visual.w *= scale;
            visual.h *= scale;
            visual.x = cx - visual.w * 0.5;
            visual.y = cy - visual.h * 0.5;
        }
        visual.x += tx;
        visual.y += ty;
        rect.x += tx;
        rect.y += ty;

        nodes[idx].layout_rect = rect;
        nodes[idx].visual_rect = visual;
        nodes[idx].clip_rect = inherited_clip;
        nodes[idx].clipped = !rect.is_empty()
            && (rect.x < inherited_clip.x - 0.5
                || rect.y < inherited_clip.y - 0.5
                || rect.right() > inherited_clip.right() + 0.5
                || rect.bottom() > inherited_clip.bottom() + 0.5);

        let next_clip = match nodes[idx].style.overflow {
            Overflow::Hidden | Overflow::Scroll => inherited_clip.intersect(rect),
            Overflow::Visible => inherited_clip,
        };
        let scroll = nodes[idx].scroll_offset;
        let child_origin = [rect.x - scroll[0], rect.y - scroll[1]];
        let children = nodes[idx].children.clone();
        let mut max_child_bottom = rect.y;
        let mut max_child_right = rect.x;
        for c in &children {
            resolve_rects(
                *c,
                child_origin,
                next_clip,
                taffy,
                taffy_ids,
                nodes,
                doc_root,
                viewport,
                runtime,
                world_anchors,
            );
            if nodes[*c].visible {
                max_child_bottom = max_child_bottom.max(nodes[*c].layout_rect.bottom() + scroll[1]);
                max_child_right = max_child_right.max(nodes[*c].layout_rect.right() + scroll[0]);
            }
        }
        nodes[idx].content_height = (max_child_bottom - rect.y).max(rect.h);
        if nodes[idx].style.overflow != Overflow::Scroll && !children.is_empty() {
            nodes[idx].child_overflow = max_child_bottom > rect.bottom() + 1.5
                || max_child_right > rect.right() + 1.5;
        }
    }

    resolve_rects(
        root_idx,
        [0., 0.],
        root_clip,
        &taffy,
        &taffy_ids,
        &mut nodes,
        &doc.root,
        viewport,
        runtime,
        world_anchors,
    );

    LayoutTree {
        viewport,
        scale_factor,
        nodes,
        by_id,
        root: root_idx,
    }
}

fn to_dim(d: Dim) -> Dimension {
    match d {
        Dim::Auto => Dimension::auto(),
        Dim::Px(v) => Dimension::length(v),
        Dim::Percent(p) => Dimension::percent(p),
    }
}

fn to_lpa(d: Dim) -> LengthPercentageAuto {
    match d {
        Dim::Auto => LengthPercentageAuto::auto(),
        Dim::Px(v) => LengthPercentageAuto::length(v),
        Dim::Percent(p) => LengthPercentageAuto::percent(p),
    }
}

fn to_taffy_style(
    kind: NodeKind,
    parent_kind: Option<NodeKind>,
    s: &ResolvedStyle,
    visible: bool,
) -> taffy::Style {
    let mut out = taffy::Style::default();
    if !visible {
        out.display = Display::None;
        return out;
    }
    out.display = match kind {
        NodeKind::Stack | NodeKind::Grid => Display::Grid,
        _ => Display::Flex,
    };
    if kind == NodeKind::Grid {
        out.grid_template_columns = (0..s.columns.max(1)).map(|_| fr(1.0_f32)).collect();
    }
    out.flex_direction = match kind {
        NodeKind::Row | NodeKind::Button | NodeKind::TabBar => FlexDirection::Row,
        _ => FlexDirection::Column,
    };
    if parent_kind == Some(NodeKind::Stack) && s.position == PositionMode::Relative {
        out.grid_row = Line {
            start: GridPlacement::from_line_index(1),
            end: GridPlacement::Auto,
        };
        out.grid_column = Line {
            start: GridPlacement::from_line_index(1),
            end: GridPlacement::Auto,
        };
    }
    out.position = match s.position {
        PositionMode::Relative if kind != NodeKind::WorldAnchor => Position::Relative,
        _ => Position::Absolute,
    };
    out.inset = taffy::Rect {
        left: to_lpa(s.left),
        right: to_lpa(s.right),
        top: to_lpa(s.top),
        bottom: to_lpa(s.bottom),
    };
    let default_w = match kind {
        NodeKind::Switch => Dim::Px(46.),
        NodeKind::Slider | NodeKind::ProgressBar | NodeKind::TabBar => Dim::Percent(1.0),
        _ => Dim::Auto,
    };
    let default_h = match kind {
        NodeKind::Switch => Dim::Px(24.),
        NodeKind::Slider => Dim::Px(24.),
        NodeKind::ProgressBar => Dim::Px(12.),
        NodeKind::TabBar => Dim::Px(34.),
        _ => Dim::Auto,
    };
    out.size = Size {
        width: to_dim(if s.width == Dim::Auto { default_w } else { s.width }),
        height: to_dim(if s.height == Dim::Auto { default_h } else { s.height }),
    };
    let auto_min_zero = s.flex_grow > 0.0
        || kind == NodeKind::Scroll
        || matches!(s.overflow, Overflow::Scroll | Overflow::Hidden);
    out.min_size = Size {
        width: to_dim(if s.min_width == Dim::Auto && auto_min_zero {
            Dim::Px(0.)
        } else {
            s.min_width
        }),
        height: to_dim(if s.min_height == Dim::Auto && auto_min_zero {
            Dim::Px(0.)
        } else {
            s.min_height
        }),
    };
    out.max_size = Size {
        width: to_dim(s.max_width),
        height: to_dim(s.max_height),
    };
    out.flex_grow = s.flex_grow;
    out.flex_shrink = if parent_kind == Some(NodeKind::Scroll)
        || matches!(
            kind,
            NodeKind::TabBar | NodeKind::Slider | NodeKind::Switch | NodeKind::ProgressBar
        ) {
        0.0
    } else {
        s.flex_shrink
    };
    out.flex_wrap = if s.flex_wrap {
        FlexWrap::Wrap
    } else {
        FlexWrap::NoWrap
    };
    out.gap = Size {
        width: LengthPercentage::length(s.col_gap),
        height: LengthPercentage::length(s.row_gap),
    };
    out.padding = taffy::Rect {
        top: LengthPercentage::length(s.padding.top),
        right: LengthPercentage::length(s.padding.right),
        bottom: LengthPercentage::length(s.padding.bottom),
        left: LengthPercentage::length(s.padding.left),
    };
    out.margin = taffy::Rect {
        top: LengthPercentageAuto::length(s.margin.top),
        right: LengthPercentageAuto::length(s.margin.right),
        bottom: LengthPercentageAuto::length(s.margin.bottom),
        left: LengthPercentageAuto::length(s.margin.left),
    };
    out.align_items = Some(match s.align_items {
        Align::Stretch => AlignItems::Stretch,
        Align::Start => AlignItems::FlexStart,
        Align::Center => AlignItems::Center,
        Align::End => AlignItems::FlexEnd,
    });
    out.align_self = s.align_self.map(|a| match a {
        Align::Stretch => AlignItems::Stretch,
        Align::Start => AlignItems::FlexStart,
        Align::Center => AlignItems::Center,
        Align::End => AlignItems::FlexEnd,
    });
    out.justify_content = Some(match s.justify_content {
        Justify::Start => JustifyContent::FlexStart,
        Justify::Center => JustifyContent::Center,
        Justify::End => JustifyContent::FlexEnd,
        Justify::SpaceBetween => JustifyContent::SpaceBetween,
        Justify::SpaceAround => JustifyContent::SpaceAround,
        Justify::SpaceEvenly => JustifyContent::SpaceEvenly,
    });
    out.overflow = match s.overflow {
        Overflow::Visible => taffy::Point {
            x: taffy::Overflow::Visible,
            y: taffy::Overflow::Visible,
        },
        Overflow::Hidden => taffy::Point {
            x: taffy::Overflow::Hidden,
            y: taffy::Overflow::Hidden,
        },
        Overflow::Scroll => taffy::Point {
            x: taffy::Overflow::Scroll,
            y: taffy::Overflow::Scroll,
        },
    };
    out
}
