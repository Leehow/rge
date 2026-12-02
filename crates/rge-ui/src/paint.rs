use crate::layout::{ComputedNode, LayoutTree};
use crate::schema::{
    BlendMode, Color, ColorSpec, FilterSpec, ImageFit, NineSliceSpec, NodeKind, Overflow,
    PaintLayer, Radius, Rect, TextAlign, Theme,
};
use crate::state::UiRuntimeState;
use crate::text::{PositionedGlyph, RichPalette, TextEngine};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugOverlay {
    pub layout: bool,
    pub overflow: bool,
    pub nine_slice: bool,
    pub hit: bool,
}

impl DebugOverlay {
    pub fn parse(spec: &str) -> Self {
        let mut out = Self::default();
        for part in spec.split(',').map(str::trim) {
            match part {
                "all" => {
                    out.layout = true;
                    out.overflow = true;
                    out.nine_slice = true;
                    out.hit = true;
                }
                "layout" => out.layout = true,
                "overflow" => out.overflow = true,
                "9slice" | "nine_slice" => out.nine_slice = true,
                "hit" => out.hit = true,
                _ => {}
            }
        }
        out
    }
    pub fn any(self) -> bool {
        self.layout || self.overflow || self.nine_slice || self.hit
    }
}

#[derive(Clone, Debug)]
pub enum DrawCommand {
    PushClip {
        rect: Rect,
        radius: Radius,
    },
    PopClip,
    Shadow {
        rect: Rect,
        radius: Radius,
        color: Color,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
    },
    BackdropBlur {
        rect: Rect,
        radius: Radius,
        blur: f32,
    },
    Quad {
        rect: Rect,
        radius: Radius,
        color: Color,
        gradient_to: Option<Color>,
        gradient_angle_deg: f32,
        border_width: f32,
        border_color: Color,
    },
    Arc {
        rect: Rect,
        start_deg: f32,
        sweep_deg: f32,
        thickness: f32,
        color_from: Color,
        color_to: Color,
        rounded_caps: bool,
    },
    Line {
        p0: [f32; 2],
        p1: [f32; 2],
        thickness: f32,
        color_from: Color,
        color_to: Color,
    },
    Image {
        rect: Rect,
        image_id: String,
        src_rect: Option<[f32; 4]>,
        mask_image: Option<String>,
        radius: Radius,
        tint: Color,
        nine_slice: Option<NineSliceSpec>,
        fit: ImageFit,
        blend: BlendMode,
        filter: FilterSpec,
    },
    CustomShader {
        rect: Rect,
        radius: Radius,
        shader_id: String,
        image_id: Option<String>,
        time: f32,
        pointer_norm: [f32; 2],
        state_flags: u32,
        params: [f32; 4],
    },
    Text {
        /// Origin in logical pixels where glyphs are placed (glyph x/y are in physical pixels).
        origin: [f32; 2],
        scale: f32,
        glyphs: Vec<PositionedGlyph>,
        shadow_color: Option<Color>,
        shadow_offset: [f32; 2],
    },
    Viewport {
        id: String,
        rect: Rect,
        radius: Radius,
        scene_key: String,
    },
}

#[derive(Clone, Debug)]
pub struct DisplayList {
    pub viewport: [f32; 2],
    pub scale_factor: f32,
    pub commands: Vec<DrawCommand>,
    pub text_truncated_nodes: BTreeMap<String, bool>,
}

pub fn build_display_list(
    layout: &LayoutTree,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    debug: DebugOverlay,
) -> DisplayList {
    let mut commands = Vec::with_capacity(layout.nodes.len() * 2);
    let mut text_truncated_nodes = BTreeMap::new();

    #[allow(clippy::too_many_arguments)]
    fn emit_layer(
        layer: &PaintLayer,
        node: &ComputedNode,
        theme: &Theme,
        runtime: &UiRuntimeState,
        opacity: f32,
        commands: &mut Vec<DrawCommand>,
    ) {
        let t = &theme.tokens;
        match layer {
            PaintLayer::Shadow(s) => {
                let rect = node.visual_rect;
                commands.push(DrawCommand::Shadow {
                    rect,
                    radius: node.style.radius,
                    color: s.color.resolve(t).mul_alpha(opacity),
                    offset: s.offset,
                    blur: s.blur,
                    spread: s.spread,
                });
            }
            PaintLayer::Quad {
                background,
                gradient,
                border_width,
                border_color,
                radius,
                outset,
            } => {
                let rect = outset
                    .as_ref()
                    .map(|e| node.layout_rect.expand(e.resolve()))
                    .unwrap_or(node.visual_rect);
                let rad = radius
                    .as_ref()
                    .map(|r| r.resolve())
                    .unwrap_or(node.style.radius);
                let (color, grad_to, angle) = if let Some(g) = gradient {
                    (
                        g.from.resolve(t).mul_alpha(opacity),
                        Some(g.to.resolve(t).mul_alpha(opacity)),
                        g.angle_deg,
                    )
                } else {
                    (
                        background
                            .as_ref()
                            .map(|c| c.resolve(t).mul_alpha(opacity))
                            .unwrap_or(Color::TRANSPARENT),
                        None,
                        90.,
                    )
                };
                commands.push(DrawCommand::Quad {
                    rect,
                    radius: rad,
                    color,
                    gradient_to: grad_to,
                    gradient_angle_deg: angle,
                    border_width: *border_width,
                    border_color: border_color
                        .as_ref()
                        .map(|c| c.resolve(t).mul_alpha(opacity))
                        .unwrap_or(Color::TRANSPARENT),
                });
            }
            PaintLayer::Image {
                image,
                src_rect,
                mask_image,
                tint,
                nine_slice,
                fit,
                blend,
                filter,
                radius,
                outset,
                size,
                align,
                offset,
            } => {
                let base_rect = outset
                    .as_ref()
                    .map(|e| node.layout_rect.expand(e.resolve()))
                    .unwrap_or(node.visual_rect);
                let rect = if let Some([w, h]) = *size {
                    let [ax, ay] = align.unwrap_or([0.5, 0.5]);
                    let [ox, oy] = offset.unwrap_or([0.0, 0.0]);
                    Rect::new(
                        base_rect.x + (base_rect.w - w) * ax + ox,
                        base_rect.y + (base_rect.h - h) * ay + oy,
                        w,
                        h,
                    )
                } else if let Some([ox, oy]) = *offset {
                    Rect::new(base_rect.x + ox, base_rect.y + oy, base_rect.w, base_rect.h)
                } else {
                    base_rect
                };
                let asset = theme.images.get(image);
                let resolved_src = src_rect.or_else(|| asset.and_then(|a| a.src_rect));
                let resolved_slice = nine_slice.or_else(|| asset.and_then(|a| a.nine_slice));
                let resolved_tint = tint
                    .as_ref()
                    .map(|c| c.resolve(t))
                    .unwrap_or(Color::WHITE)
                    .mul_alpha(opacity);
                let combined_filter = FilterSpec {
                    grayscale: (filter.grayscale + node.style.filter.grayscale).clamp(0., 1.),
                    brightness: filter.brightness * node.style.filter.brightness,
                    contrast: filter.contrast * node.style.filter.contrast,
                };
                commands.push(DrawCommand::Image {
                    rect,
                    image_id: image.clone(),
                    src_rect: resolved_src,
                    mask_image: mask_image.clone(),
                    radius: radius
                        .as_ref()
                        .map(|r| r.resolve())
                        .unwrap_or(node.style.radius),
                    tint: resolved_tint,
                    nine_slice: resolved_slice,
                    fit: *fit,
                    blend: *blend,
                    filter: combined_filter,
                });
            }
            PaintLayer::CustomShader {
                shader,
                image,
                params,
                radius,
                outset,
            } => {
                let rect = outset
                    .as_ref()
                    .map(|e| node.layout_rect.expand(e.resolve()))
                    .unwrap_or(node.visual_rect);
                let px = if rect.w > 0. {
                    ((runtime.pointer[0] - rect.x) / rect.w).clamp(0., 1.)
                } else {
                    0.5
                };
                let py = if rect.h > 0. {
                    ((runtime.pointer[1] - rect.y) / rect.h).clamp(0., 1.)
                } else {
                    0.5
                };
                let flags = u32::from(node.hovered)
                    | (u32::from(node.active) << 1)
                    | (u32::from(node.focused) << 2)
                    | (u32::from(node.disabled) << 3);
                commands.push(DrawCommand::CustomShader {
                    rect,
                    radius: radius
                        .as_ref()
                        .map(|r| r.resolve())
                        .unwrap_or(node.style.radius),
                    shader_id: shader.clone(),
                    image_id: image.clone(),
                    time: runtime.time_secs,
                    pointer_norm: [px, py],
                    state_flags: flags,
                    params: *params,
                });
            }
            PaintLayer::Arc {
                start_deg,
                sweep_deg,
                thickness,
                color,
                gradient_to,
                rounded_caps,
                outset,
            } => {
                let rect = outset
                    .as_ref()
                    .map(|e| node.layout_rect.expand(e.resolve()))
                    .unwrap_or(node.visual_rect);
                let sweep = node
                    .progress_value
                    .map(|p| p * 360.)
                    .unwrap_or(*sweep_deg);
                let c0 = color.resolve(t).mul_alpha(opacity);
                let c1 = gradient_to
                    .as_ref()
                    .map(|c| c.resolve(t).mul_alpha(opacity))
                    .unwrap_or(c0);
                commands.push(DrawCommand::Arc {
                    rect,
                    start_deg: *start_deg,
                    sweep_deg: sweep,
                    thickness: *thickness,
                    color_from: c0,
                    color_to: c1,
                    rounded_caps: *rounded_caps,
                });
            }
            PaintLayer::Path {
                points,
                thickness,
                color,
                gradient_to,
            } => {
                let r = node.visual_rect;
                let c0 = color.resolve(t).mul_alpha(opacity);
                let c1 = gradient_to
                    .as_ref()
                    .map(|c| c.resolve(t).mul_alpha(opacity))
                    .unwrap_or(c0);
                let segs = points.len().saturating_sub(1);
                for (i, pair) in points.windows(2).enumerate() {
                    let t0 = if segs > 0 { i as f32 / segs as f32 } else { 0. };
                    let t1 = if segs > 0 {
                        (i + 1) as f32 / segs as f32
                    } else {
                        1.
                    };
                    commands.push(DrawCommand::Line {
                        p0: [r.x + pair[0][0] * r.w, r.y + pair[0][1] * r.h],
                        p1: [r.x + pair[1][0] * r.w, r.y + pair[1][1] * r.h],
                        thickness: *thickness,
                        color_from: c0.lerp(c1, t0),
                        color_to: c0.lerp(c1, t1),
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        idx: usize,
        inherited_opacity: f32,
        layout: &LayoutTree,
        theme: &Theme,
        runtime: &UiRuntimeState,
        text_engine: &mut TextEngine,
        commands: &mut Vec<DrawCommand>,
        truncated: &mut BTreeMap<String, bool>,
    ) {
        let node = &layout.nodes[idx];
        if !node.visible {
            return;
        }
        let anim = runtime.anim_of(&node.id);
        let appear = if node.style.z_index >= 20 {
            anim.appear_t
        } else {
            1.0
        };
        let anim_alpha = match node.style.anim {
            crate::schema::AnimPreset::Pulse => {
                0.86 + 0.14 * (runtime.time_secs * 3.2).sin().abs()
            }
            crate::schema::AnimPreset::Glow => {
                0.92 + 0.08 * (runtime.time_secs * 2.4).sin()
            }
            _ => 1.0,
        };
        let opacity = (inherited_opacity * node.style.opacity * appear * anim_alpha).clamp(0., 1.);
        if opacity <= 0.001 {
            return;
        }

        // 1. Implicit shadow
        if let Some((color, offset, blur, spread)) = node.style.shadow {
            commands.push(DrawCommand::Shadow {
                rect: node.visual_rect,
                radius: node.style.radius,
                color: color.mul_alpha(opacity),
                offset,
                blur,
                spread,
            });
        }

        // 1b. Frosted glass BackdropBlur behind node background
        if node.style.backdrop_blur > 0.5 && !node.visual_rect.is_empty() {
            commands.push(DrawCommand::BackdropBlur {
                rect: node.visual_rect,
                radius: node.style.radius,
                blur: node.style.backdrop_blur,
            });
        }

        // 2. Viewport node
        if node.kind == NodeKind::Viewport {
            commands.push(DrawCommand::Viewport {
                id: node.id.clone(),
                rect: node.visual_rect,
                radius: node.style.radius,
                scene_key: node
                    .viewport_scene
                    .clone()
                    .unwrap_or_else(|| "main".into()),
            });
        }

        // 3. Implicit surface Quad (background / gradient / border)
        if !matches!(
            node.kind,
            NodeKind::Slider | NodeKind::Switch | NodeKind::ProgressBar | NodeKind::TabBar
        ) && (node.style.background.is_some()
            || node.style.gradient.is_some()
            || node.style.border_width > 0.)
        {
            let (base_col, grad_to, angle) = if let Some((from, to, deg)) = node.style.gradient {
                (from.mul_alpha(opacity), Some(to.mul_alpha(opacity)), deg)
            } else {
                (
                    node.style
                        .background
                        .unwrap_or(Color::TRANSPARENT)
                        .mul_alpha(opacity),
                    None,
                    90.,
                )
            };
            // Apply brightness filter for hover/active auto-derivation on quads
            let brighten = |c: Color| {
                let b = node.style.filter.brightness;
                if (b - 1.).abs() < 1e-3 {
                    c
                } else {
                    Color::rgba(
                        (c.r * b).clamp(0., 1.),
                        (c.g * b).clamp(0., 1.),
                        (c.b * b).clamp(0., 1.),
                        c.a,
                    )
                }
            };
            commands.push(DrawCommand::Quad {
                rect: node.visual_rect,
                radius: node.style.radius,
                color: brighten(base_col),
                gradient_to: grad_to.map(brighten),
                gradient_angle_deg: angle,
                border_width: node.style.border_width,
                border_color: brighten(node.style.border_color.mul_alpha(opacity)),
            });
        }

        // 4. Implicit Image (with NineSlice / Mask / Filter / Blend)
        if let Some(image_id) = &node.image {
            let asset = theme.images.get(image_id);
            let src_rect = node.src_rect.or_else(|| asset.and_then(|a| a.src_rect));
            let nine_slice = node
                .style
                .nine_slice
                .or_else(|| asset.and_then(|a| a.nine_slice));
            commands.push(DrawCommand::Image {
                rect: node.visual_rect,
                image_id: image_id.clone(),
                src_rect,
                mask_image: node.style.mask_image.clone(),
                radius: node.style.radius,
                tint: node.style.tint.mul_alpha(opacity),
                nine_slice,
                fit: node.style.fit,
                blend: node.style.blend,
                filter: node.style.filter,
            });
        }

        // 5. Implicit Custom Shader
        if let Some(shader_id) = &node.style.shader {
            let r = node.visual_rect;
            let px = if r.w > 0. {
                ((runtime.pointer[0] - r.x) / r.w).clamp(0., 1.)
            } else {
                0.5
            };
            let py = if r.h > 0. {
                ((runtime.pointer[1] - r.y) / r.h).clamp(0., 1.)
            } else {
                0.5
            };
            let flags = u32::from(node.hovered)
                | (u32::from(node.active) << 1)
                | (u32::from(node.focused) << 2)
                | (u32::from(node.disabled) << 3);
            commands.push(DrawCommand::CustomShader {
                rect: r,
                radius: node.style.radius,
                shader_id: shader_id.clone(),
                image_id: node.image.clone(),
                time: runtime.time_secs,
                pointer_norm: [px, py],
                state_flags: flags,
                params: node.style.shader_params,
            });
        }

        // 6. Explicit background PaintLayers
        for layer in &node.layers {
            emit_layer(layer, node, theme, runtime, opacity, commands);
        }

        // 7. Clip children/content if Hidden or Scroll
        let pushed_clip = matches!(node.style.overflow, Overflow::Hidden | Overflow::Scroll);
        if pushed_clip {
            commands.push(DrawCommand::PushClip {
                rect: node.layout_rect,
                radius: node.style.radius,
            });
        }

        // 8. Built-in Godot-style interactive controls (Slider, Switch, ProgressBar, TabBar)
        match node.kind {
            NodeKind::Slider => {
                emit_slider(node, theme, runtime, opacity, commands);
            }
            NodeKind::Switch => {
                emit_switch(node, theme, runtime, opacity, commands);
            }
            NodeKind::ProgressBar => {
                emit_progress_bar(node, layout, theme, runtime, text_engine, opacity, commands);
            }
            NodeKind::TabBar => {
                emit_tab_bar(node, layout, theme, opacity, text_engine, commands);
            }
            _ => {}
        }

        // 8b. Text / RichText content (for Text, RichText, Input, or leaf Button)
        if let Some(text) = &node.display_text
            && !text.is_empty()
            && (node.children.is_empty()
                || matches!(node.kind, NodeKind::Text | NodeKind::RichText | NodeKind::Input))
            && !matches!(node.kind, NodeKind::ProgressBar | NodeKind::TabBar | NodeKind::Slider | NodeKind::Switch)
        {
            let pad = node.style.padding;
            let inner_w = (node.layout_rect.w - pad.left - pad.right).max(1.);
            let inner_h = (node.layout_rect.h - pad.top - pad.bottom).max(1.);
            let mut text_color = node.style.color.mul_alpha(opacity);
            if node.is_placeholder {
                text_color = text_color.mul_alpha(0.45);
            }
            let align = if node.kind == NodeKind::Button && node.style.text_align == TextAlign::Left
            {
                TextAlign::Center
            } else {
                node.style.text_align
            };
            let shaped = if node.kind == NodeKind::RichText {
                text_engine.shape_rich_themed(
                    text,
                    RichPalette::from_theme(theme),
                    node.style.font_family.as_deref(),
                    node.style.font_size,
                    node.style.font_weight,
                    node.style.line_height,
                    align,
                    text_color,
                    [inner_w, inner_h],
                    layout.scale_factor,
                )
            } else {
                text_engine.shape(
                    text,
                    node.style.font_family.as_deref(),
                    node.style.font_size,
                    node.style.font_weight,
                    node.style.line_height,
                    align,
                    text_color,
                    [inner_w, inner_h],
                    layout.scale_factor,
                )
            };
            truncated.insert(node.id.clone(), shaped.truncated);
            let y_offset = if matches!(node.kind, NodeKind::Button | NodeKind::Input) {
                ((inner_h - shaped.content_size_logical[1]) * 0.5).max(0.)
            } else {
                0.
            };
            let origin = [
                node.layout_rect.x + pad.left,
                node.layout_rect.y + pad.top + y_offset,
            ];
            // Render selection highlight quad underneath focused Input text
            if node.kind == NodeKind::Input && node.focused && !node.is_placeholder {
                let raw = runtime
                    .input_values
                    .get(&node.id)
                    .map(String::as_str)
                    .unwrap_or("");
                let char_len = raw.chars().count();
                if let Some(cur) = runtime.input_cursors.get(&node.id)
                    && let Some((a, b)) = cur.selection_range(char_len)
                {
                    let prefix_a: String = raw.chars().take(a).collect();
                    let prefix_b: String = raw.chars().take(b).collect();
                    let xa = if prefix_a.is_empty() {
                        0.
                    } else {
                        text_engine.measure(
                            &prefix_a,
                            node.style.font_family.as_deref(),
                            node.style.font_size,
                            node.style.font_weight,
                            node.style.line_height,
                            None,
                            layout.scale_factor,
                        )[0]
                    };
                    let xb = text_engine.measure(
                        &prefix_b,
                        node.style.font_family.as_deref(),
                        node.style.font_size,
                        node.style.font_weight,
                        node.style.line_height,
                        None,
                        layout.scale_factor,
                    )[0];
                    commands.push(DrawCommand::Quad {
                        rect: Rect::new(
                            origin[0] + xa,
                            origin[1],
                            (xb - xa).max(2.),
                            (node.style.font_size * 1.25).min(inner_h),
                        ),
                        radius: Radius::all(2.),
                        color: Color::rgba(0.82, 0.65, 0.30, 0.38),
                        gradient_to: None,
                        gradient_angle_deg: 90.,
                        border_width: 0.,
                        border_color: Color::TRANSPARENT,
                    });
                }
            }
            if !shaped.glyphs.is_empty() {
                commands.push(DrawCommand::Text {
                    origin,
                    scale: layout.scale_factor,
                    glyphs: shaped.glyphs,
                    shadow_color: node
                        .style
                        .text_shadow_color
                        .map(|c| c.mul_alpha(opacity)),
                    shadow_offset: node.style.text_shadow_offset,
                });
            }
            if node.kind == NodeKind::Input && node.focused {
                let raw = runtime
                    .input_values
                    .get(&node.id)
                    .map(String::as_str)
                    .unwrap_or("");
                let char_len = raw.chars().count();
                let cursor_idx = runtime
                    .input_cursors
                    .get(&node.id)
                    .map(|c| c.cursor.min(char_len))
                    .unwrap_or(char_len);
                let before_caret: String = raw.chars().take(cursor_idx).collect();
                let caret_offset = if node.is_placeholder || before_caret.is_empty() {
                    0.
                } else {
                    text_engine.measure(
                        &before_caret,
                        node.style.font_family.as_deref(),
                        node.style.font_size,
                        node.style.font_weight,
                        node.style.line_height,
                        None,
                        layout.scale_factor,
                    )[0]
                };
                // Draw subtle gold underline under active IME preedit composition
                if let Some(preedit) = &runtime.ime_preedit
                    && !preedit.is_empty()
                {
                    let pre_w = text_engine.measure(
                        preedit,
                        node.style.font_family.as_deref(),
                        node.style.font_size,
                        node.style.font_weight,
                        node.style.line_height,
                        None,
                        layout.scale_factor,
                    )[0];
                    commands.push(DrawCommand::Quad {
                        rect: Rect::new(
                            origin[0] + caret_offset,
                            origin[1] + (node.style.font_size * 1.18).min(inner_h),
                            pre_w.max(4.),
                            1.5,
                        ),
                        radius: Radius::ZERO,
                        color: Color::rgba(0.93, 0.78, 0.45, 0.9),
                        gradient_to: None,
                        gradient_angle_deg: 90.,
                        border_width: 0.,
                        border_color: Color::TRANSPARENT,
                    });
                }
                commands.push(DrawCommand::Quad {
                    rect: Rect::new(
                        origin[0] + caret_offset + 1.,
                        origin[1] + 1.,
                        1.5,
                        (node.style.font_size * 1.15).min(inner_h),
                    ),
                    radius: Radius::ZERO,
                    color: node.style.color.mul_alpha(opacity),
                    gradient_to: None,
                    gradient_angle_deg: 90.,
                    border_width: 0.,
                    border_color: Color::TRANSPARENT,
                });
            }
        } else if node.kind == NodeKind::Input && node.focused {
            let pad = node.style.padding;
            let inner_h = (node.layout_rect.h - pad.top - pad.bottom).max(1.);
            commands.push(DrawCommand::Quad {
                rect: Rect::new(
                    node.layout_rect.x + pad.left,
                    node.layout_rect.y + pad.top + ((inner_h - node.style.font_size) * 0.5).max(0.),
                    1.5,
                    node.style.font_size.min(inner_h),
                ),
                radius: Radius::ZERO,
                color: node.style.color.mul_alpha(opacity),
                gradient_to: None,
                gradient_angle_deg: 90.,
                border_width: 0.,
                border_color: Color::TRANSPARENT,
            });
        }

        // 9. Children sorted by z_index
        let mut children = node.children.clone();
        children.sort_by_key(|&c| layout.nodes[c].style.z_index);
        for c in children {
            walk(
                c,
                opacity,
                layout,
                theme,
                runtime,
                text_engine,
                commands,
                truncated,
            );
        }

        if pushed_clip {
            // Auto-draw sleek translucent scrollbar thumb when Scroll container overflows
            if node.style.overflow == Overflow::Scroll
                && node.content_height > node.layout_rect.h + 2.
            {
                let track_h = (node.layout_rect.h - 8.).max(8.);
                let thumb_h = ((node.layout_rect.h / node.content_height) * track_h).clamp(24., track_h);
                let max_scroll = (node.content_height - node.layout_rect.h).max(1.);
                let ratio = (node.scroll_offset[1] / max_scroll).clamp(0., 1.);
                let thumb_y = node.layout_rect.y + 4. + ratio * (track_h - thumb_h);
                commands.push(DrawCommand::Quad {
                    rect: Rect::new(node.layout_rect.right() - 6., thumb_y, 4., thumb_h),
                    radius: Radius::all(2.),
                    color: Color::rgba(0.85, 0.78, 0.65, 0.38 * opacity),
                    gradient_to: None,
                    gradient_angle_deg: 90.,
                    border_width: 0.,
                    border_color: Color::TRANSPARENT,
                });
            }
            commands.push(DrawCommand::PopClip);
        }

        // 10. Foreground layers (ornate overlays, badges, shine above children)
        for layer in &node.foreground_layers {
            emit_layer(layer, node, theme, runtime, opacity, commands);
        }
    }

    walk(
        layout.root,
        1.0,
        layout,
        theme,
        runtime,
        text_engine,
        &mut commands,
        &mut text_truncated_nodes,
    );

    // Floating Toasts & Hover Tooltips above all panels
    emit_toasts(layout, theme, runtime, text_engine, &mut commands);
    emit_tooltip(layout, theme, runtime, text_engine, &mut commands);

    if debug.any() {
        emit_debug_overlays(layout, theme, &text_truncated_nodes, debug, &mut commands);
    }

    DisplayList {
        viewport: layout.viewport,
        scale_factor: layout.scale_factor,
        commands,
        text_truncated_nodes,
    }
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0., 1.);
    Color::rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

fn emit_skin_image(
    image_id: &str,
    rect: Rect,
    radius: Radius,
    fit: ImageFit,
    theme: &Theme,
    opacity: f32,
    commands: &mut Vec<DrawCommand>,
) {
    let asset = theme.images.get(image_id);
    commands.push(DrawCommand::Image {
        rect,
        image_id: image_id.to_owned(),
        src_rect: asset.and_then(|a| a.src_rect),
        mask_image: None,
        radius,
        tint: Color::WHITE.mul_alpha(opacity),
        nine_slice: asset.and_then(|a| a.nine_slice),
        fit,
        blend: BlendMode::Normal,
        filter: FilterSpec::default(),
    });
}

fn theme_token_color(theme: &Theme, key: &str, fallback: Color) -> Color {
    if theme.tokens.contains_key(key) {
        let c = ColorSpec::Str(format!("${key}")).resolve(&theme.tokens);
        if c.a > 0.001 {
            return c;
        }
    }
    fallback
}

fn emit_slider(
    node: &ComputedNode,
    theme: &Theme,
    runtime: &UiRuntimeState,
    opacity: f32,
    commands: &mut Vec<DrawCommand>,
) {
    let r = node.layout_rect;
    let pad = 10.0_f32.min(r.w * 0.15);
    let track_x = r.x + pad;
    let track_w = (r.w - pad * 2.0).max(4.0);
    let track_h = 7.0_f32.min(r.h * 0.45).max(4.5);
    let track_y = r.y + (r.h - track_h) * 0.5;
    let denom = (node.slider_max - node.slider_min).max(0.0001);
    let t = ((node.slider_value - node.slider_min) / denom).clamp(0., 1.);
    let accent = node.style.accent_color.mul_alpha(opacity);
    let track = node.style.track_color.mul_alpha(opacity);
    let track_rect = Rect::new(track_x, track_y, track_w, track_h);
    let border_col = if node.style.border_color.a > 0.01 {
        node.style.border_color.mul_alpha(opacity)
    } else {
        Color::rgba(1., 1., 1., 0.12 * opacity)
    };

    // Track background
    if let Some(img_id) = &node.style.track_image {
        emit_skin_image(img_id, track_rect, Radius::all(track_h * 0.5), ImageFit::Stretch, theme, opacity, commands);
    } else {
        commands.push(DrawCommand::Quad {
            rect: track_rect,
            radius: Radius::all(track_h * 0.5),
            color: track,
            gradient_to: None,
            gradient_angle_deg: 0.,
            border_width: node.style.border_width.max(1.0),
            border_color: border_col,
        });
    }
    // Filled track
    let fill_w = (track_w * t).max(track_h * 0.6);
    if t > 0.001 {
        let fill_rect = Rect::new(track_x, track_y, fill_w.min(track_w), track_h);
        if let Some(img_id) = &node.style.fill_image {
            emit_skin_image(img_id, fill_rect, Radius::all(track_h * 0.5), ImageFit::Stretch, theme, opacity, commands);
        } else {
            commands.push(DrawCommand::Quad {
                rect: fill_rect,
                radius: Radius::all(track_h * 0.5),
                color: accent,
                gradient_to: Some(Color::rgba(
                    (accent.r * 1.22).min(1.),
                    (accent.g * 1.15).min(1.),
                    (accent.b * 1.08).min(1.),
                    accent.a,
                )),
                gradient_angle_deg: 0.,
                border_width: 0.,
                border_color: Color::TRANSPARENT,
            });
        }
    }
    // Interactive Thumb
    let dragging = runtime.dragging_slider.as_deref() == Some(node.id.as_str());
    let anim = runtime.anim_of(&node.id);
    let thumb_d = if node.style.thumb_image.is_some() {
        22.0 + anim.hover_t * 2.5 + if dragging { 2.0 } else { 0.0 }
    } else {
        16.0 + anim.hover_t * 2.5 + if dragging { 2.0 } else { 0.0 }
    };
    let thumb_cx = track_x + track_w * t;
    let thumb_cy = r.y + r.h * 0.5;
    let thumb_rect = Rect::new(
        thumb_cx - thumb_d * 0.5,
        thumb_cy - thumb_d * 0.5,
        thumb_d,
        thumb_d,
    );
    commands.push(DrawCommand::Shadow {
        rect: thumb_rect,
        radius: Radius::all(thumb_d * 0.5),
        color: Color::rgba(0., 0., 0., 0.45 * opacity),
        offset: [0., 2.],
        blur: 6.,
        spread: 0.,
    });
    if let Some(img_id) = &node.style.thumb_image {
        emit_skin_image(img_id, thumb_rect, Radius::ZERO, ImageFit::Contain, theme, opacity, commands);
    } else {
        let thumb_col = node
            .style
            .thumb_color
            .unwrap_or(Color::rgba(0.98, 0.95, 0.88, 1.))
            .mul_alpha(opacity);
        commands.push(DrawCommand::Quad {
            rect: thumb_rect,
            radius: Radius::all(thumb_d * 0.5),
            color: thumb_col,
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: 2.0,
            border_color: accent,
        });
    }
}

fn emit_switch(
    node: &ComputedNode,
    theme: &Theme,
    runtime: &UiRuntimeState,
    opacity: f32,
    commands: &mut Vec<DrawCommand>,
) {
    let r = node.layout_rect;
    let h = r.h.min(26.0).max(18.0);
    let w = r.w.min(h * 2.15).max(h * 1.75);
    let pill = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - h) * 0.5, w, h);
    let t = runtime
        .switch_anim
        .get(&node.id)
        .copied()
        .unwrap_or(if node.checked_value { 1.0 } else { 0.0 });
    let track_col = lerp_color(node.style.track_color, node.style.accent_color, t).mul_alpha(opacity);
    let border_col = if node.style.border_color.a > 0.01 {
        node.style.border_color.mul_alpha(opacity)
    } else {
        Color::rgba(1., 1., 1., (0.14 + 0.18 * t) * opacity)
    };
    if let Some(img_id) = &node.style.track_image {
        emit_skin_image(img_id, pill, Radius::all(h * 0.5), ImageFit::Stretch, theme, opacity, commands);
    } else {
        commands.push(DrawCommand::Quad {
            rect: pill,
            radius: Radius::all(h * 0.5),
            color: track_col,
            gradient_to: Some(Color::rgba(
                (track_col.r * 0.82).clamp(0., 1.),
                (track_col.g * 0.80).clamp(0., 1.),
                (track_col.b * 0.78).clamp(0., 1.),
                track_col.a,
            )),
            gradient_angle_deg: 90.,
            border_width: node.style.border_width.max(1.2),
            border_color: border_col,
        });
    }
    let pad = 2.5;
    let knob_d = (h - pad * 2.0).max(8.0);
    let knob_x = pill.x + pad + (pill.w - knob_d - pad * 2.0) * crate::state::ease_out_cubic(t);
    let knob_rect = Rect::new(knob_x, pill.y + pad, knob_d, knob_d);
    commands.push(DrawCommand::Shadow {
        rect: knob_rect,
        radius: Radius::all(knob_d * 0.5),
        color: Color::rgba(0., 0., 0., 0.45 * opacity),
        offset: [0., 1.5],
        blur: 4.,
        spread: 0.,
    });
    if let Some(img_id) = &node.style.thumb_image {
        let img_rect = knob_rect.expand(crate::schema::Edges::all(2.0));
        emit_skin_image(img_id, img_rect, Radius::ZERO, ImageFit::Contain, theme, opacity, commands);
    } else {
        let knob_col = node
            .style
            .thumb_color
            .unwrap_or(Color::rgba(0.98, 0.96, 0.91, 1.))
            .mul_alpha(opacity);
        commands.push(DrawCommand::Quad {
            rect: knob_rect,
            radius: Radius::all(knob_d * 0.5),
            color: knob_col,
            gradient_to: Some(Color::rgba(
                (knob_col.r * 0.88).clamp(0., 1.),
                (knob_col.g * 0.85).clamp(0., 1.),
                (knob_col.b * 0.80).clamp(0., 1.),
                knob_col.a,
            )),
            gradient_angle_deg: 90.,
            border_width: if node.style.border_color.a > 0.01 { 1.0 } else { 0. },
            border_color: border_col,
        });
    }
}

fn emit_progress_bar(
    node: &ComputedNode,
    layout: &LayoutTree,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    opacity: f32,
    commands: &mut Vec<DrawCommand>,
) {
    let r = node.layout_rect;
    let rad = if node.style.radius.max_val() > 0.1 {
        node.style.radius
    } else {
        Radius::all(r.h * 0.5)
    };
    let target = node.progress_value.unwrap_or(0.0).clamp(0., 1.);
    let val = runtime.progress_anim.get(&node.id).copied().unwrap_or(target);
    let trail = runtime.progress_trail.get(&node.id).copied().unwrap_or(val);

    // Track
    if let Some(img_id) = &node.style.track_image {
        emit_skin_image(img_id, r, rad, ImageFit::Stretch, theme, opacity, commands);
    } else {
        commands.push(DrawCommand::Quad {
            rect: r,
            radius: rad,
            color: node.style.track_color.mul_alpha(opacity),
            gradient_to: None,
            gradient_angle_deg: 0.,
            border_width: node.style.border_width.max(1.0),
            border_color: if node.style.border_color.a > 0.01 {
                node.style.border_color.mul_alpha(opacity)
            } else {
                Color::rgba(1., 1., 1., 0.1 * opacity)
            },
        });
    }
    let inset = if node.style.border_width >= 1.2 { 1.5 } else { 0.0 };
    let inner = Rect::new(
        r.x + inset,
        r.y + inset,
        (r.w - inset * 2.0).max(1.0),
        (r.h - inset * 2.0).max(1.0),
    );
    let inner_rad = Radius(rad.0.map(|v| (v - inset).max(0.)));
    // Delayed RPG damage drain trail
    if trail > val + 0.005 {
        commands.push(DrawCommand::Quad {
            rect: Rect::new(inner.x, inner.y, (inner.w * trail).clamp(0., inner.w), inner.h),
            radius: inner_rad,
            color: node.style.trail_color.mul_alpha(opacity),
            gradient_to: None,
            gradient_angle_deg: 0.,
            border_width: 0.,
            border_color: Color::TRANSPARENT,
        });
    }
    // Active Fill
    if val > 0.002 {
        let fill_rect = Rect::new(inner.x, inner.y, (inner.w * val).clamp(0., inner.w), inner.h);
        if let Some(img_id) = &node.style.fill_image {
            emit_skin_image(img_id, fill_rect, inner_rad, ImageFit::Stretch, theme, opacity, commands);
        } else {
            let fill_from = node.style.accent_color.mul_alpha(opacity);
            let fill_to = node
                .style
                .gradient
                .map(|(_, to, _)| to.mul_alpha(opacity))
                .unwrap_or(Color::rgba(
                    (fill_from.r * 1.25).min(1.),
                    (fill_from.g * 1.18).min(1.),
                    (fill_from.b * 1.08).min(1.),
                    fill_from.a,
                ));
            commands.push(DrawCommand::Quad {
                rect: fill_rect,
                radius: inner_rad,
                color: fill_from,
                gradient_to: Some(fill_to),
                gradient_angle_deg: 0.,
                border_width: 0.,
                border_color: Color::TRANSPARENT,
            });
        }
    }
    // Optional centered label text
    if let Some(txt) = &node.display_text
        && !txt.is_empty()
        && r.h >= 14.0
    {
        let shaped = text_engine.shape(
            txt,
            node.style.font_family.as_deref(),
            node.style.font_size.min(r.h * 0.72),
            600,
            r.h,
            TextAlign::Center,
            node.style.color.mul_alpha(opacity),
            [r.w, r.h],
            layout.scale_factor,
        );
        if !shaped.glyphs.is_empty() {
            commands.push(DrawCommand::Text {
                origin: [r.x, r.y + ((r.h - shaped.content_size_logical[1]) * 0.5).max(0.)],
                scale: layout.scale_factor,
                glyphs: shaped.glyphs,
                shadow_color: node
                    .style
                    .text_shadow_color
                    .or(Some(Color::rgba(0., 0., 0., 0.7)))
                    .map(|c| c.mul_alpha(opacity)),
                shadow_offset: node.style.text_shadow_offset,
            });
        }
    }
}

fn emit_tab_bar(
    node: &ComputedNode,
    layout: &LayoutTree,
    theme: &Theme,
    opacity: f32,
    text_engine: &mut TextEngine,
    commands: &mut Vec<DrawCommand>,
) {
    if node.tabs.is_empty() {
        return;
    }
    let r = node.layout_rect;
    let count = node.tabs.len() as f32;
    let tab_w = (r.w / count).max(1.);
    let accent = node.style.accent_color.mul_alpha(opacity);
    let active_id = node.active_tab.as_deref();
    let strip_rad = if node.style.radius.max_val() > 0.1 {
        node.style.radius
    } else {
        Radius::all(8.)
    };
    let border_col = if node.style.border_color.a > 0.01 {
        node.style.border_color.mul_alpha(opacity)
    } else {
        Color::rgba(0.82, 0.68, 0.36, 0.28 * opacity)
    };

    // Base strip background
    if let Some(img_id) = &node.style.track_image {
        emit_skin_image(img_id, r, strip_rad, ImageFit::Stretch, theme, opacity, commands);
    } else {
        commands.push(DrawCommand::Quad {
            rect: r,
            radius: strip_rad,
            color: node.style.track_color.mul_alpha(opacity),
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: node.style.border_width.max(1.0),
            border_color: border_col,
        });
    }

    // Light ink gets crisp shadow-free rendering unless explicitly requested
    let is_dark_text = node.style.color.luminance() < 0.25;
    let text_shadow = node
        .style
        .text_shadow_color
        .or_else(|| if is_dark_text { None } else { Some(Color::rgba(0., 0., 0., 0.5)) })
        .filter(|c| c.a > 0.001)
        .map(|c| c.mul_alpha(opacity));

    for (i, tab) in node.tabs.iter().enumerate() {
        let tx = r.x + i as f32 * tab_w;
        let tab_rect = Rect::new(tx + 2., r.y + 2., (tab_w - 4.).max(2.), (r.h - 4.).max(2.));
        let is_active = active_id == Some(tab.id.as_str());
        if is_active {
            if let Some(img_id) = &node.style.fill_image {
                emit_skin_image(img_id, tab_rect, Radius::all(5.), ImageFit::Stretch, theme, opacity, commands);
            } else {
                let active_fill = if let Some(fill) = node.style.thumb_color {
                    fill.mul_alpha(opacity)
                } else if is_dark_text {
                    Color::rgba(0.96, 0.91, 0.80, 0.92 * opacity)
                } else {
                    Color::rgba(accent.r, accent.g, accent.b, 0.20 * opacity)
                };
                commands.push(DrawCommand::Quad {
                    rect: tab_rect,
                    radius: Radius::all(5.),
                    color: active_fill,
                    gradient_to: None,
                    gradient_angle_deg: 90.,
                    border_width: 1.0,
                    border_color: Color::rgba(accent.r, accent.g, accent.b, 0.65 * opacity),
                });
            }
            // Golden/crimson bottom indicator bar
            commands.push(DrawCommand::Quad {
                rect: Rect::new(
                    tab_rect.x + tab_rect.w * 0.18,
                    tab_rect.bottom() - 2.5,
                    tab_rect.w * 0.64,
                    2.5,
                ),
                radius: Radius::all(1.5),
                color: accent,
                gradient_to: None,
                gradient_angle_deg: 0.,
                border_width: 0.,
                border_color: Color::TRANSPARENT,
            });
        }
        let col = if is_active {
            node.style.color.mul_alpha(opacity)
        } else {
            node.style.color.mul_alpha(0.68 * opacity)
        };
        let shaped = text_engine.shape(
            &tab.label,
            node.style.font_family.as_deref(),
            node.style.font_size.min(13.5),
            if is_active { 700 } else { 500 },
            node.style.line_height.min(18.),
            TextAlign::Center,
            col,
            [tab_rect.w, tab_rect.h],
            layout.scale_factor,
        );
        if !shaped.glyphs.is_empty() {
            commands.push(DrawCommand::Text {
                origin: [
                    tab_rect.x,
                    tab_rect.y + ((tab_rect.h - shaped.content_size_logical[1]) * 0.5).max(0.),
                ],
                scale: layout.scale_factor,
                glyphs: shaped.glyphs,
                shadow_color: text_shadow,
                shadow_offset: node.style.text_shadow_offset,
            });
        }
    }
}

fn emit_tooltip(
    layout: &LayoutTree,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    commands: &mut Vec<DrawCommand>,
) {
    if runtime.hover_duration < 0.32 {
        return;
    }
    let Some(hid) = runtime.hovered.as_deref() else {
        return;
    };
    let Some(node) = layout.get(hid) else {
        return;
    };
    let Some(tip) = node.tooltip.as_deref().filter(|s| !s.is_empty()) else {
        return;
    };
    let alpha = ((runtime.hover_duration - 0.32) / 0.14).clamp(0., 1.);
    let max_w = 270.0_f32;
    let pad = 11.0_f32;
    let [tw, th] = text_engine.measure_rich(tip, theme.default_font.as_deref(), 12.5, 400, 18.0, Some(max_w), layout.scale_factor);
    let box_w = (tw + pad * 2.0).clamp(96., max_w + pad * 2.0);
    let box_h = th + pad * 2.0;

    // Position near pointer (prefer above-right, clamped inside viewport)
    let mut x = runtime.pointer[0] + 14.0;
    let mut y = runtime.pointer[1] - box_h - 14.0;
    if x + box_w > layout.viewport[0] - 10.0 {
        x = (runtime.pointer[0] - box_w - 14.0).max(10.0);
    }
    if y < 10.0 {
        y = (runtime.pointer[1] + 20.0).min((layout.viewport[1] - box_h - 10.0).max(10.0));
    }
    let rect = Rect::new(x, y, box_w, box_h);
    let rad = Radius::all(8.0);

    let bg = theme_token_color(theme, "tooltip_bg", Color::rgba(0.08, 0.07, 0.06, 0.92));
    let bg_to = theme_token_color(theme, "tooltip_bg_to", Color::rgba(0.13, 0.11, 0.09, 0.94));
    let border = theme_token_color(theme, "tooltip_border", Color::rgba(0.83, 0.69, 0.32, 0.65));
    let fg = theme_token_color(theme, "tooltip_text", Color::rgba(0.95, 0.92, 0.85, 1.0));
    let is_light_bg = bg.luminance() > 0.35;
    let palette = if is_light_bg {
        RichPalette::from_theme(theme)
    } else {
        RichPalette::default()
    };

    commands.push(DrawCommand::Shadow {
        rect,
        radius: rad,
        color: Color::rgba(0., 0., 0., 0.50 * alpha),
        offset: [0., 6.],
        blur: 18.,
        spread: 0.,
    });
    if let Some(tip_img) = theme.tokens.get("tooltip_image").and_then(|v| v.as_str()) {
        emit_skin_image(tip_img, rect.expand(crate::schema::Edges::all(4.0)), Radius::ZERO, ImageFit::Stretch, theme, alpha, commands);
    } else {
        commands.push(DrawCommand::BackdropBlur {
            rect,
            radius: rad,
            blur: 10.0 * alpha,
        });
        commands.push(DrawCommand::Quad {
            rect,
            radius: rad,
            color: bg.mul_alpha(alpha),
            gradient_to: Some(bg_to.mul_alpha(alpha)),
            gradient_angle_deg: 180.,
            border_width: 1.2,
            border_color: border.mul_alpha(alpha),
        });
    }
    let shaped = text_engine.shape_rich_themed(
        tip,
        palette,
        theme.default_font.as_deref(),
        12.5,
        400,
        18.0,
        TextAlign::Left,
        fg.mul_alpha(alpha),
        [box_w - pad * 2.0, box_h - pad * 2.0],
        layout.scale_factor,
    );
    if !shaped.glyphs.is_empty() {
        commands.push(DrawCommand::Text {
            origin: [rect.x + pad, rect.y + pad],
            scale: layout.scale_factor,
            glyphs: shaped.glyphs,
            shadow_color: if is_light_bg {
                None
            } else {
                Some(Color::rgba(0., 0., 0., 0.65 * alpha))
            },
            shadow_offset: [0., 1.],
        });
    }
}

fn emit_toasts(
    layout: &LayoutTree,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    commands: &mut Vec<DrawCommand>,
) {
    if runtime.toasts.is_empty() {
        return;
    }
    let bg = theme_token_color(theme, "tooltip_bg", Color::rgba(0.09, 0.08, 0.07, 0.92));
    let border = theme_token_color(theme, "tooltip_border", Color::rgba(0.85, 0.70, 0.34, 0.65));
    let fg = theme_token_color(theme, "tooltip_text", Color::rgba(0.96, 0.93, 0.86, 1.0));
    let palette = if bg.luminance() > 0.35 {
        RichPalette::from_theme(theme)
    } else {
        RichPalette::default()
    };

    // Stack toasts cleanly above bottom dock center so they never cover initiative cards
    let mut y_bottom = (layout.viewport[1] - 114.0).max(160.0);
    for toast in runtime.toasts.iter().rev() {
        let fade_in = (toast.age / 0.18).clamp(0., 1.);
        let fade_out = ((toast.duration - toast.age) / 0.35).clamp(0., 1.);
        let alpha = fade_in.min(fade_out);
        if alpha <= 0.01 {
            continue;
        }
        let rise = (1.0 - crate::state::ease_out_cubic(fade_in)) * 10.0;
        let [tw, th] = text_engine.measure_rich(&toast.text, theme.default_font.as_deref(), 13.0, 500, 18.0, Some(380.), layout.scale_factor);
        let bw = (tw + 30.0).clamp(120., 408.);
        let bh = th + 14.0;
        let rect = Rect::new((layout.viewport[0] - bw) * 0.5, y_bottom - bh + rise, bw, bh);
        let rad = Radius::all(999.);
        commands.push(DrawCommand::Shadow {
            rect,
            radius: rad,
            color: Color::rgba(0., 0., 0., 0.45 * alpha),
            offset: [0., 4.],
            blur: 14.,
            spread: 0.,
        });
        commands.push(DrawCommand::Quad {
            rect,
            radius: rad,
            color: bg.mul_alpha(alpha),
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: 1.2,
            border_color: border.mul_alpha(alpha),
        });
        let shaped = text_engine.shape_rich_themed(
            &toast.text,
            palette,
            theme.default_font.as_deref(),
            13.0,
            500,
            18.0,
            TextAlign::Center,
            fg.mul_alpha(alpha),
            [bw - 24., bh - 10.],
            layout.scale_factor,
        );
        if !shaped.glyphs.is_empty() {
            commands.push(DrawCommand::Text {
                origin: [rect.x + 12., rect.y + (bh - shaped.content_size_logical[1]) * 0.5],
                scale: layout.scale_factor,
                glyphs: shaped.glyphs,
                shadow_color: None,
                shadow_offset: [0., 0.],
            });
        }
        y_bottom -= bh + 8.0;
    }
}

fn emit_debug_overlays(
    layout: &LayoutTree,
    theme: &Theme,
    truncated: &BTreeMap<String, bool>,
    debug: DebugOverlay,
    commands: &mut Vec<DrawCommand>,
) {
    let cyan = Color::rgba(0.15, 0.85, 0.95, 0.75);
    let amber = Color::rgba(1.0, 0.72, 0.15, 0.8);
    let red = Color::rgba(1.0, 0.22, 0.22, 0.92);
    let red_fill = Color::rgba(1.0, 0.18, 0.18, 0.18);
    let magenta = Color::rgba(0.95, 0.25, 0.85, 0.85);
    let green = Color::rgba(0.25, 0.92, 0.45, 0.85);

    for node in &layout.nodes {
        if !node.visible || node.layout_rect.is_empty() {
            continue;
        }
        if debug.layout {
            commands.push(DrawCommand::Quad {
                rect: node.layout_rect,
                radius: Radius::ZERO,
                color: Color::TRANSPARENT,
                gradient_to: None,
                gradient_angle_deg: 90.,
                border_width: 1.,
                border_color: cyan,
            });
            if node.visual_rect != node.layout_rect {
                commands.push(DrawCommand::Quad {
                    rect: node.visual_rect,
                    radius: Radius::ZERO,
                    color: Color::TRANSPARENT,
                    gradient_to: None,
                    gradient_angle_deg: 90.,
                    border_width: 1.,
                    border_color: amber,
                });
            }
        }
        if debug.hit && node.interactive {
            commands.push(DrawCommand::Quad {
                rect: node.layout_rect,
                radius: node.style.radius,
                color: Color::TRANSPARENT,
                gradient_to: None,
                gradient_angle_deg: 90.,
                border_width: 1.5,
                border_color: green,
            });
        }
        if debug.overflow
            && (node.clipped
                || node.child_overflow
                || truncated.get(&node.id).copied().unwrap_or(false))
        {
            commands.push(DrawCommand::Quad {
                rect: node.layout_rect,
                radius: Radius::ZERO,
                color: red_fill,
                gradient_to: None,
                gradient_angle_deg: 90.,
                border_width: 2.,
                border_color: red,
            });
        }
        if debug.nine_slice {
            let slice = node.style.nine_slice.or_else(|| {
                node.image
                    .as_deref()
                    .and_then(|id| theme.images.get(id))
                    .and_then(|a| a.nine_slice)
            });
            if let Some(ns) = slice {
                let r = node.visual_rect;
                let s = ns.scale.max(0.01);
                let l = (ns.left * s).min(r.w * 0.5);
                let ri = (ns.right * s).min(r.w * 0.5);
                let t = (ns.top * s).min(r.h * 0.5);
                let b = (ns.bottom * s).min(r.h * 0.5);
                for line in [
                    Rect::new(r.x + l, r.y, 1.5, r.h),
                    Rect::new(r.right() - ri, r.y, 1.5, r.h),
                    Rect::new(r.x, r.y + t, r.w, 1.5),
                    Rect::new(r.x, r.bottom() - b, r.w, 1.5),
                ] {
                    commands.push(DrawCommand::Quad {
                        rect: line,
                        radius: Radius::ZERO,
                        color: magenta,
                        gradient_to: None,
                        gradient_angle_deg: 90.,
                        border_width: 0.,
                        border_color: Color::TRANSPARENT,
                    });
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct InspectorMetrics {
    pub fps: f32,
    pub ui_ms: f32,
    pub gpu_ms: f32,
    pub frame_history_ms: Vec<f32>,
    pub backend_name: String,
    pub perf_summary: Option<String>,
}

/// Godot-style built-in Remote SceneTree + Live Inspector + Frame-Time Sparkline (`F3`).
pub fn emit_inspector_hud(
    layout: &LayoutTree,
    theme: &Theme,
    runtime: &UiRuntimeState,
    text_engine: &mut TextEngine,
    metrics: &InspectorMetrics,
    display: &mut DisplayList,
) {
    let w = 296.0_f32;
    let h = (layout.viewport[1] - 240.0).clamp(240., 440.);
    let rect = Rect::new(20.0, 84.0, w, h);
    let rad = Radius::all(10.0);

    // Highlight hovered node with Godot-style bright selection outline
    if let Some(hid) = runtime.hovered.as_deref()
        && let Some(hnode) = layout.get(hid)
        && hnode.kind != NodeKind::Viewport
    {
        display.commands.push(DrawCommand::Quad {
            rect: hnode.layout_rect,
            radius: hnode.style.radius,
            color: Color::rgba(0.25, 0.72, 1.0, 0.10),
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: 1.5,
            border_color: Color::rgba(0.35, 0.80, 1.0, 0.90),
        });
    }

    // Panel chrome
    display.commands.push(DrawCommand::Shadow {
        rect,
        radius: rad,
        color: Color::rgba(0., 0., 0., 0.55),
        offset: [0., 8.],
        blur: 22.,
        spread: 0.,
    });
    display.commands.push(DrawCommand::BackdropBlur {
        rect,
        radius: rad,
        blur: 14.0,
    });
    display.commands.push(DrawCommand::Quad {
        rect,
        radius: rad,
        color: Color::rgba(0.07, 0.08, 0.10, 0.90),
        gradient_to: Some(Color::rgba(0.05, 0.06, 0.08, 0.94)),
        gradient_angle_deg: 180.,
        border_width: 1.0,
        border_color: Color::rgba(0.38, 0.74, 0.98, 0.55),
    });

    let mut y = rect.y + 12.0;
    let mut push_rich = |text: &str, x: f32, y: f32, box_w: f32, size: f32, lh: f32, cmds: &mut Vec<DrawCommand>| -> f32 {
        let shaped = text_engine.shape_rich(
            text,
            None,
            size,
            400,
            lh,
            TextAlign::Left,
            Color::rgba(0.92, 0.94, 0.96, 1.0),
            [box_w, 200.],
            layout.scale_factor,
        );
        let used_h = shaped.content_size_logical[1];
        if !shaped.glyphs.is_empty() {
            cmds.push(DrawCommand::Text {
                origin: [x, y],
                scale: layout.scale_factor,
                glyphs: shaped.glyphs,
                shadow_color: None,
                shadow_offset: [0., 0.],
            });
        }
        used_h
    };

    // Header
    y += push_rich(
        &format!(
            "[b][color=#7cc8ff]RGE 实时检查器[/color][/b]  [muted]F3 关闭 · {}[/muted]",
            theme.name
        ),
        rect.x + 12.,
        y,
        w - 24.,
        13.0,
        18.0,
        &mut display.commands,
    ) + 6.0;

    // Performance KPIs
    let vis_nodes = layout.nodes.iter().filter(|n| n.visible).count();
    let total_ms = metrics.ui_ms + metrics.gpu_ms;
    let perf_color = if total_ms < 4.0 {
        "#6ad494"
    } else if total_ms < 12.0 {
        "#f0cf78"
    } else {
        "#ea6e63"
    };
    let extra_perf = metrics
        .perf_summary
        .as_deref()
        .map(|s| format!("\n[muted]{s}[/muted]"))
        .unwrap_or_default();
    y += push_rich(
        &format!(
            "[color={perf_color}][b]{:.0} FPS[/b][/color]  UI [b]{:.2}ms[/b] · GPU [b]{:.2}ms[/b]\n[muted]节点 {} / {} · 绘制命令 {} · {}[/muted]{extra_perf}",
            metrics.fps,
            metrics.ui_ms,
            metrics.gpu_ms,
            vis_nodes,
            layout.nodes.len(),
            display.commands.len(),
            metrics.backend_name
        ),
        rect.x + 12.,
        y,
        w - 24.,
        11.5,
        16.5,
        &mut display.commands,
    ) + 6.0;

    // 60-frame Frame-Time Sparkline Graph using analytical GPU vector Line!
    let graph = Rect::new(rect.x + 12., y, w - 24., 42.0);
    display.commands.push(DrawCommand::Quad {
        rect: graph,
        radius: Radius::all(6.),
        color: Color::rgba(0.03, 0.04, 0.06, 0.85),
        gradient_to: None,
        gradient_angle_deg: 90.,
        border_width: 1.0,
        border_color: Color::rgba(1., 1., 1., 0.08),
    });
    // 16.6ms 60FPS reference line (at 25% from top on 20ms scale)
    let ref_y = graph.y + graph.h * (1.0 - (16.67 / 20.0));
    display.commands.push(DrawCommand::Line {
        p0: [graph.x + 2., ref_y],
        p1: [graph.right() - 2., ref_y],
        thickness: 1.0,
        color_from: Color::rgba(0.95, 0.78, 0.35, 0.28),
        color_to: Color::rgba(0.95, 0.78, 0.35, 0.28),
    });
    if metrics.frame_history_ms.len() >= 2 {
        let n = metrics.frame_history_ms.len();
        let dx = (graph.w - 6.) / (n - 1).max(1) as f32;
        for i in 0..(n - 1) {
            let v0 = (metrics.frame_history_ms[i] / 20.0).clamp(0.02, 1.0);
            let v1 = (metrics.frame_history_ms[i + 1] / 20.0).clamp(0.02, 1.0);
            let p0 = [graph.x + 3. + i as f32 * dx, graph.bottom() - 3. - v0 * (graph.h - 6.)];
            let p1 = [
                graph.x + 3. + (i + 1) as f32 * dx,
                graph.bottom() - 3. - v1 * (graph.h - 6.),
            ];
            display.commands.push(DrawCommand::Line {
                p0,
                p1,
                thickness: 1.8,
                color_from: Color::rgba(0.32, 0.82, 0.98, 0.95),
                color_to: Color::rgba(0.42, 0.92, 0.68, 0.95),
            });
        }
    }
    y += graph.h + 10.0;

    // Hovered Node Property Inspector
    y += push_rich(
        "[b][gold]悬停节点检查器[/gold][/b]",
        rect.x + 12.,
        y,
        w - 24.,
        11.5,
        16.0,
        &mut display.commands,
    ) + 3.0;
    let inspect_str = if let Some(hid) = runtime.hovered.as_deref()
        && let Some(n) = layout.get(hid)
    {
        format!(
            "ID: [b]{}[/b]  [muted]{:?}[/muted]\n位置: ({:.0}, {:.0})  尺寸: {:.0}×{:.0}\n交互: {}  缩放: {:.2}  Z: {}",
            n.id,
            n.kind,
            n.layout_rect.x,
            n.layout_rect.y,
            n.layout_rect.w,
            n.layout_rect.h,
            if n.interactive { "可交互" } else { "被动" },
            n.style.scale,
            n.style.z_index
        )
    } else {
        "[muted]将鼠标悬停到任意 UI 控件上即可实时查看其布局盒与属性[/muted]".into()
    };
    y += push_rich(
        &inspect_str,
        rect.x + 12.,
        y,
        w - 24.,
        11.0,
        16.0,
        &mut display.commands,
    ) + 8.0;

    // SceneTree Hierarchy Preview (like Godot's Scene dock)
    y += push_rich(
        "[b][gold]场景节点树 (SceneTree)[/gold][/b]",
        rect.x + 12.,
        y,
        w - 24.,
        11.5,
        16.0,
        &mut display.commands,
    ) + 3.0;

    let max_y = rect.bottom() - 16.0;
    for node in &layout.nodes {
        if !node.visible || node.depth > 3 {
            continue;
        }
        if y + 15.0 > max_y {
            break;
        }
        let indent = "  ".repeat(node.depth);
        let is_hov = runtime.hovered.as_deref() == Some(node.id.as_str());
        let line = if is_hov {
            format!("{indent}[color=#7cc8ff][b]▸ {}[/b] ({:?})[/color]", node.id, node.kind)
        } else {
            format!("{indent}[muted]•[/muted] {} [muted]({:?})[/muted]", node.id, node.kind)
        };
        y += push_rich(
            &line,
            rect.x + 12.,
            y,
            w - 24.,
            10.5,
            14.5,
            &mut display.commands,
        );
    }
}
