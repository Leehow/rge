//! Coding-Agent Visual & Semantic Bridge (Playwright-MCP style Snapshot + Refs,
//! Set-of-Mark GPU Overlay, and Real-Framebuffer Visual-to-Code Telemetry Probe).

use crate::inspect::{InspectReport, UiDiagnostic};
use crate::layout::{ComputedNode, LayoutTree};
use crate::paint::{DisplayList, DrawCommand};
use crate::schema::{Color, NodeKind, Radius, Rect, TextAlign, Theme, UiDocument};
use crate::state::{UiRuntimeState, paint_order};
use crate::text::TextEngine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldObjectProjection {
    pub object_id: String,
    pub label: Option<String>,
    pub screen_logical: [f32; 2],
    pub world_uv: Option<[f32; 2]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RefEntry {
    pub ref_id: String,
    pub node_id: String,
    pub kind: String,
    pub interactive: bool,
    pub rect: Rect,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SemanticSnapshot {
    pub viewport: [f32; 2],
    pub theme: String,
    /// Playwright-MCP-style compact hierarchical text tree with deterministic `[ref=eN]`.
    pub yaml: String,
    pub refs: BTreeMap<String, String>,
    pub by_node: BTreeMap<String, String>,
    pub entries: Vec<RefEntry>,
    pub world_objects: Vec<WorldObjectProjection>,
    pub diagnostics: Vec<UiDiagnostic>,
}

/// Build a compact Playwright-MCP-style accessibility/layout snapshot with deterministic `[ref=eN]` IDs
/// and optional `[ref=wN]` world entity projections, annotating source `.ui.json`/`.theme.json` bindings.
pub fn semantic_snapshot(
    tree: &LayoutTree,
    doc: &UiDocument,
    theme: &Theme,
    state: &UiRuntimeState,
    report: &InspectReport,
    world_objects: Vec<WorldObjectProjection>,
) -> SemanticSnapshot {
    let mut refs = BTreeMap::new();
    let mut by_node = BTreeMap::new();
    let mut entries = Vec::new();
    let mut yaml = String::new();
    let mut counter: usize = 0;

    #[allow(clippy::too_many_arguments)]
    fn visit(
        idx: usize,
        indent: usize,
        tree: &LayoutTree,
        doc: &UiDocument,
        state: &UiRuntimeState,
        world_objects: &[WorldObjectProjection],
        counter: &mut usize,
        refs: &mut BTreeMap<String, String>,
        by_node: &mut BTreeMap<String, String>,
        entries: &mut Vec<RefEntry>,
        yaml: &mut String,
    ) {
        let node = &tree.nodes[idx];
        if !node.visible {
            return;
        }
        let ref_id = format!("e{}", *counter);
        *counter += 1;
        refs.insert(ref_id.clone(), node.id.clone());
        by_node.insert(node.id.clone(), ref_id.clone());

        let src_node = doc.root.find(&node.id);
        let kind_str = format!("{:?}", node.kind).to_lowercase();
        let pad = "  ".repeat(indent);
        let r = node.layout_rect;
        let mut line = format!(
            "{pad}- {kind_str} #{} [ref={ref_id}] ({:.0},{:.0} {:.0}x{:.0})",
            node.id, r.x, r.y, r.w, r.h
        );
        if let Some(cls) = src_node.and_then(|n| n.class.as_deref()) {
            line.push_str(&format!(" class={cls}"));
        }
        if let Some(txt) = &node.display_text
            && !txt.is_empty()
        {
            let short: String = txt.chars().take(48).collect();
            let clean = short.replace('\n', " ");
            line.push_str(&format!(" \"{clean}\""));
        }
        match node.kind {
            NodeKind::Slider => {
                line.push_str(&format!(
                    " val={:.2} [{:.2}..{:.2}]",
                    node.slider_value, node.slider_min, node.slider_max
                ));
            }
            NodeKind::Switch => {
                line.push_str(&format!(" checked={}", node.checked_value));
            }
            NodeKind::ProgressBar => {
                line.push_str(&format!(" progress={:.2}", node.progress_value.unwrap_or(0.)));
            }
            NodeKind::TabBar => {
                let labels: Vec<String> = node
                    .tabs
                    .iter()
                    .map(|t| {
                        if node.active_tab.as_deref() == Some(t.id.as_str()) {
                            format!("*{}({})", t.label, t.id)
                        } else {
                            format!("{}({})", t.label, t.id)
                        }
                    })
                    .collect();
                line.push_str(&format!(" tabs=[{}]", labels.join(",")));
            }
            _ => {}
        }
        if let Some(src) = src_node {
            let mut binds = Vec::new();
            if let Some(b) = &src.bind_text {
                binds.push(format!("text:{b}"));
            }
            if let Some(b) = &src.bind_progress {
                binds.push(format!("progress:{b}"));
            }
            if let Some(b) = &src.bind_visible {
                binds.push(format!("visible:{b}"));
            }
            if let Some(b) = &src.bind_value {
                binds.push(format!("val:{b}"));
            }
            if let Some(b) = &src.bind_checked {
                binds.push(format!("checked:{b}"));
            }
            if !binds.is_empty() {
                line.push_str(&format!(" bind=[{}]", binds.join(",")));
            }
        }
        if let Some(act) = &node.action {
            line.push_str(&format!(" action={act}"));
        }
        if let Some(tgt) = &node.toggle_target {
            line.push_str(&format!(" toggle={tgt}"));
        }
        if node.disabled {
            line.push_str(" disabled");
        }
        if state.hovered.as_deref() == Some(node.id.as_str()) {
            line.push_str(" hovered");
        }
        if state.focused.as_deref() == Some(node.id.as_str()) {
            line.push_str(" focused");
        }
        if node.style.backdrop_blur > 0.5 {
            line.push_str(&format!(" blur={:.0}", node.style.backdrop_blur));
        }
        yaml.push_str(&line);
        yaml.push('\n');

        // Emit world entity short refs (`w0, w1, ...`) directly under the Viewport node
        if node.kind == NodeKind::Viewport && !world_objects.is_empty() {
            let wpad = "  ".repeat(indent + 1);
            for (wi, obj) in world_objects.iter().enumerate() {
                let wref = format!("w{wi}");
                let lbl = obj
                    .label
                    .as_deref()
                    .map(|l| format!(" \"{l}\""))
                    .unwrap_or_default();
                let uv = obj
                    .world_uv
                    .map(|[u, v]| format!(" uv=({u:.1},{v:.1})"))
                    .unwrap_or_default();
                yaml.push_str(&format!(
                    "{wpad}- entity #{}{lbl} [ref={wref}] screen=({:.0},{:.0}){uv}\n",
                    obj.object_id, obj.screen_logical[0], obj.screen_logical[1]
                ));
            }
        }

        entries.push(RefEntry {
            ref_id,
            node_id: node.id.clone(),
            kind: kind_str,
            interactive: node.interactive,
            rect: r,
            text: node.display_text.clone(),
        });

        for &ch in &node.children {
            visit(
                ch,
                indent + 1,
                tree,
                doc,
                state,
                world_objects,
                counter,
                refs,
                by_node,
                entries,
                yaml,
            );
        }
    }

    visit(
        tree.root,
        0,
        tree,
        doc,
        state,
        &world_objects,
        &mut counter,
        &mut refs,
        &mut by_node,
        &mut entries,
        &mut yaml,
    );

    SemanticSnapshot {
        viewport: tree.viewport,
        theme: theme.name.clone(),
        yaml,
        refs,
        by_node,
        entries,
        world_objects,
        diagnostics: report.diagnostics.clone(),
    }
}

/// Draw Set-of-Mark (`SoM`) numbered ref badges directly over interactive & key nodes on GPU
/// so multimodal Coding Agents never guess pixel coordinates.
pub fn emit_som_overlay(
    tree: &LayoutTree,
    snapshot: &SemanticSnapshot,
    text_engine: &mut TextEngine,
    display: &mut DisplayList,
) {
    let order = paint_order(tree);
    for &idx in &order {
        let node = &tree.nodes[idx];
        if !node.visible || node.layout_rect.is_empty() || node.kind == NodeKind::Viewport {
            continue;
        }
        let mark = node.interactive
            || matches!(
                node.kind,
                NodeKind::ProgressBar | NodeKind::WorldAnchor | NodeKind::Scroll
            );
        if !mark {
            continue;
        }
        let Some(ref_id) = snapshot.by_node.get(&node.id) else {
            continue;
        };
        let r = node.layout_rect;
        let border_col = if node.interactive {
            Color::rgba(0.98, 0.78, 0.24, 0.92)
        } else {
            Color::rgba(0.32, 0.80, 0.98, 0.85)
        };
        display.commands.push(DrawCommand::Quad {
            rect: r,
            radius: node.style.radius,
            color: Color::TRANSPARENT,
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: 1.5,
            border_color: border_col,
        });

        let badge_w = (ref_id.len() as f32 * 7.2 + 8.0).max(24.0);
        let badge_h = 16.0;
        let bx = r.x.clamp(2.0, (tree.viewport[0] - badge_w - 2.0).max(2.0));
        let by = (r.y - 2.0).clamp(2.0, (tree.viewport[1] - badge_h - 2.0).max(2.0));
        let badge = Rect::new(bx, by, badge_w, badge_h);
        display.commands.push(DrawCommand::Quad {
            rect: badge,
            radius: Radius::all(4.0),
            color: Color::rgba(0.06, 0.06, 0.08, 0.94),
            gradient_to: None,
            gradient_angle_deg: 90.,
            border_width: 1.0,
            border_color: border_col,
        });
        let shaped = text_engine.shape(
            ref_id,
            None,
            10.5,
            700,
            14.0,
            TextAlign::Center,
            Color::rgba(1.0, 0.93, 0.65, 1.0),
            [badge_w, badge_h],
            tree.scale_factor,
        );
        if !shaped.glyphs.is_empty() {
            display.commands.push(DrawCommand::Text {
                origin: [bx, by + 1.0],
                scale: tree.scale_factor,
                glyphs: shaped.glyphs,
                shadow_color: None,
                shadow_offset: [0., 0.],
            });
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaletteSwatch {
    pub hex: String,
    pub coverage_pct: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextContrastSample {
    pub ref_id: String,
    pub node_id: String,
    pub text_preview: String,
    pub bg_hex: String,
    pub fg_hex: String,
    pub contrast_ratio: f32,
    pub wcag_aa_pass: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisualIssue {
    pub code: String,
    pub severity: String,
    pub ref_id: Option<String>,
    pub node_id: Option<String>,
    pub message: String,
    pub suggestion: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuadrantDensity {
    pub top_left_pct: f32,
    pub top_right_pct: f32,
    pub bottom_left_pct: f32,
    pub bottom_right_pct: f32,
    pub center_clear_pct: f32,
    pub balance_score: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisualProbeReport {
    pub physical_size: [u32; 2],
    pub logical_size: [f32; 2],
    pub mean_luminance: f32,
    pub dynamic_range: f32,
    pub ui_coverage_pct: f32,
    pub quadrants: QuadrantDensity,
    pub rendered_palette: Vec<PaletteSwatch>,
    pub text_readability: Vec<TextContrastSample>,
    pub overall_score: f32,
    pub visual_issues: Vec<VisualIssue>,
}

/// Translate the ACTUAL GPU-rendered framebuffer RGBA pixels + computed layout into
/// machine-readable Visual-to-Code telemetry so Coding Agents can audit real contrast,
/// palette fidelity, visual balance, HUD crowding, and alignment in code!
pub fn visual_probe(
    rgba: &[u8],
    phys_size: [u32; 2],
    scale: f32,
    tree: &LayoutTree,
    snapshot: &SemanticSnapshot,
) -> VisualProbeReport {
    let [pw, ph] = phys_size;
    let total_px = (pw as usize) * (ph as usize);
    let mut lum_hist = [0u32; 256];
    let mut color_buckets: BTreeMap<(u8, u8, u8), u32> = BTreeMap::new();
    let mut lum_sum = 0.0_f64;
    let mut sampled_count = 0u32;

    // Stride-4 sampling over physical framebuffer for sub-millisecond telemetry
    let step = if total_px > 400_000 { 4 } else { 2 };
    for y in (0..ph).step_by(step) {
        for x in (0..pw).step_by(step) {
            let idx = ((y * pw + x) * 4) as usize;
            if idx + 3 >= rgba.len() {
                continue;
            }
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let lum = rel_luminance_u8(r, g, b);
            lum_sum += lum as f64;
            lum_hist[(lum * 255.0).round().clamp(0., 255.) as usize] += 1;
            // Quantize to 16-level per-channel color cube for dominant rendered palette
            let key = ((r / 24) * 24, (g / 24) * 24, (b / 24) * 24);
            *color_buckets.entry(key).or_insert(0) += 1;
            sampled_count += 1;
        }
    }
    let sampled_f = sampled_count.max(1) as f32;
    let mean_luminance = (lum_sum / sampled_f as f64) as f32;
    let p05 = percentile_hist(&lum_hist, sampled_count, 0.05);
    let p95 = percentile_hist(&lum_hist, sampled_count, 0.95);
    let dynamic_range = (p95 - p05).max(0.0);

    let mut swatches: Vec<((u8, u8, u8), u32)> = color_buckets.into_iter().collect();
    swatches.sort_by(|a, b| b.1.cmp(&a.1));
    let rendered_palette: Vec<PaletteSwatch> = swatches
        .into_iter()
        .take(8)
        .map(|((r, g, b), cnt)| PaletteSwatch {
            hex: format!("#{r:02x}{g:02x}{b:02x}"),
            coverage_pct: ((cnt as f32 / sampled_f) * 1000.0).round() / 10.0,
        })
        .collect();

    // Compute UI coverage & quadrant density on a 64x36 logical occupancy grid
    let gw = 64usize;
    let gh = 36usize;
    let mut occ = vec![false; gw * gh];
    let vw = tree.viewport[0].max(1.0);
    let vh = tree.viewport[1].max(1.0);
    for node in &tree.nodes {
        if !node.visible || node.layout_rect.is_empty() {
            continue;
        }
        if matches!(node.kind, NodeKind::Viewport | NodeKind::Stack) && node.style.background.is_none() && node.style.gradient.is_none() {
            continue;
        }
        let has_paint = node.style.background.is_some_and(|c| c.a > 0.1)
            || node.style.gradient.is_some()
            || node.image.is_some()
            || node.style.backdrop_blur > 0.5
            || matches!(
                node.kind,
                NodeKind::Button | NodeKind::Input | NodeKind::Slider | NodeKind::Switch | NodeKind::TabBar
            );
        if !has_paint {
            continue;
        }
        // Skip fullscreen modal scrims when measuring normal HUD chrome density
        if node.layout_rect.w >= vw * 0.95 && node.layout_rect.h >= vh * 0.95 {
            continue;
        }
        let r = node.layout_rect;
        let x0 = ((r.x / vw) * gw as f32).floor().clamp(0., gw as f32) as usize;
        let x1 = ((r.right() / vw) * gw as f32).ceil().clamp(0., gw as f32) as usize;
        let y0 = ((r.y / vh) * gh as f32).floor().clamp(0., gh as f32) as usize;
        let y1 = ((r.bottom() / vh) * gh as f32).ceil().clamp(0., gh as f32) as usize;
        for gy in y0..y1 {
            for gx in x0..x1 {
                occ[gy * gw + gx] = true;
            }
        }
    }
    let mut q_counts = [0u32; 4]; // TL, TR, BL, BR
    let mut center_occ = 0u32;
    let mut center_tot = 0u32;
    let mut total_occ = 0u32;
    for gy in 0..gh {
        for gx in 0..gw {
            let filled = occ[gy * gw + gx];
            if filled {
                total_occ += 1;
                let q = usize::from(gy >= gh / 2) * 2 + usize::from(gx >= gw / 2);
                q_counts[q] += 1;
            }
            if gx >= gw / 4 && gx < (gw * 3) / 4 && gy >= gh / 4 && gy < (gh * 3) / 4 {
                center_tot += 1;
                if filled {
                    center_occ += 1;
                }
            }
        }
    }
    let q_tot = ((gw * gh) / 4) as f32;
    let ui_coverage_pct = ((total_occ as f32 / (gw * gh) as f32) * 1000.0).round() / 10.0;
    let tl = ((q_counts[0] as f32 / q_tot) * 1000.0).round() / 10.0;
    let tr = ((q_counts[1] as f32 / q_tot) * 1000.0).round() / 10.0;
    let bl = ((q_counts[2] as f32 / q_tot) * 1000.0).round() / 10.0;
    let br = ((q_counts[3] as f32 / q_tot) * 1000.0).round() / 10.0;
    let center_clear_pct =
        (((1.0 - center_occ as f32 / center_tot.max(1) as f32) * 1000.0).round() / 10.0).clamp(0., 100.);
    let lr_imbalance = ((tl + bl) - (tr + br)).abs() * 0.5;
    let balance_score = (100.0 - lr_imbalance * 0.8).clamp(0., 100.).round();

    // Sample REAL framebuffer contrast behind every visible text node!
    let mut text_readability = Vec::new();
    let mut visual_issues = Vec::new();
    for node in &tree.nodes {
        if !node.visible || node.layout_rect.is_empty() {
            continue;
        }
        let ref_id = snapshot.by_node.get(&node.id).cloned().unwrap_or_default();

        // Off-screen check (ignore children intentionally scrolled out of view inside a Scroll container)
        let inside_scroll = {
            let mut cur = node.parent_id.as_deref();
            let mut found = false;
            while let Some(pid) = cur {
                if let Some(p) = tree.get(pid) {
                    if p.kind == NodeKind::Scroll || p.style.overflow == crate::schema::Overflow::Scroll {
                        found = true;
                        break;
                    }
                    cur = p.parent_id.as_deref();
                } else {
                    break;
                }
            }
            found
        };
        let r = node.layout_rect;
        if !inside_scroll && (r.right() > vw + 2.0 || r.bottom() > vh + 2.0 || r.x < -2.0 || r.y < -2.0) {
            visual_issues.push(VisualIssue {
                code: "OUTSIDE_VIEWPORT".into(),
                severity: "error".into(),
                ref_id: Some(ref_id.clone()),
                node_id: Some(node.id.clone()),
                message: format!(
                    "节点 #{} 越出视口 ({:.0},{:.0} {:.0}x{:.0})",
                    node.id, r.x, r.y, r.w, r.h
                ),
                suggestion: "调整 position/inset 或改用百分比尺寸约束在视口内".into(),
            });
        }

        // Small touch target audit
        if node.interactive && (r.w < 28.0 || r.h < 22.0) && !matches!(node.kind, NodeKind::Slider | NodeKind::Switch) {
            visual_issues.push(VisualIssue {
                code: "SMALL_HIT_TARGET".into(),
                severity: "warning".into(),
                ref_id: Some(ref_id.clone()),
                node_id: Some(node.id.clone()),
                message: format!("可交互控件 #{} 命中区偏小 ({:.0}x{:.0})", node.id, r.w, r.h),
                suggestion: "建议增大 padding 或 min_height 至 >= 28px 以提升跟手度".into(),
            });
        }

        if let Some(txt) = &node.display_text
            && !txt.is_empty()
            && matches!(node.kind, NodeKind::Text | NodeKind::RichText | NodeKind::Button)
            && !node.disabled
        {
            if let Some((bg_rgb, fg_rgb, ratio)) = sample_real_text_contrast(node, rgba, phys_size, scale) {
                let large = node.style.font_size >= 18.0;
                let threshold = if large { 3.0 } else { 4.2 };
                let pass = ratio >= threshold;
                let preview: String = txt.chars().take(24).collect();
                let bg_hex = format!("#{:02x}{:02x}{:02x}", bg_rgb[0], bg_rgb[1], bg_rgb[2]);
                let fg_hex = format!("#{:02x}{:02x}{:02x}", fg_rgb[0], fg_rgb[1], fg_rgb[2]);
                if !pass {
                    visual_issues.push(VisualIssue {
                        code: "LOW_REAL_CONTRAST".into(),
                        severity: "warning".into(),
                        ref_id: Some(ref_id.clone()),
                        node_id: Some(node.id.clone()),
                        message: format!(
                            "文本 #{} (\"{}\") 实测画面对比度 {:.2}:1 低于 {:.1}:1 (背景 {bg_hex} / 前景 {fg_hex})",
                            node.id, preview, ratio, threshold
                        ),
                        suggestion: "提高文字亮度或加深底层面板背景不透明度/毛玻璃暗色层".into(),
                    });
                }
                text_readability.push(TextContrastSample {
                    ref_id,
                    node_id: node.id.clone(),
                    text_preview: preview,
                    bg_hex,
                    fg_hex,
                    contrast_ratio: (ratio * 100.0).round() / 100.0,
                    wcag_aa_pass: pass,
                });
            }
        }
    }

    // Carry layout diagnostics into visual issues
    for d in &snapshot.diagnostics {
        visual_issues.push(VisualIssue {
            code: d.code.to_string(),
            severity: d.severity.to_string(),
            ref_id: snapshot.by_node.get(&d.node_id).cloned(),
            node_id: Some(d.node_id.clone()),
            message: d.message.clone(),
            suggestion: "检查该节点尺寸、换行或同级元素间距".into(),
        });
    }

    let err_penalty = visual_issues.iter().filter(|i| i.severity == "error").count() as f32 * 14.0;
    let warn_penalty = visual_issues.iter().filter(|i| i.severity != "error").count() as f32 * 4.0;
    let overall_score = (100.0 - err_penalty - warn_penalty).clamp(0., 100.).round();

    VisualProbeReport {
        physical_size: phys_size,
        logical_size: tree.viewport,
        mean_luminance: (mean_luminance * 1000.0).round() / 1000.0,
        dynamic_range: (dynamic_range * 1000.0).round() / 1000.0,
        ui_coverage_pct,
        quadrants: QuadrantDensity {
            top_left_pct: tl,
            top_right_pct: tr,
            bottom_left_pct: bl,
            bottom_right_pct: br,
            center_clear_pct,
            balance_score,
        },
        rendered_palette,
        text_readability,
        overall_score,
        visual_issues,
    }
}

fn sample_real_text_contrast(
    node: &ComputedNode,
    rgba: &[u8],
    [pw, ph]: [u32; 2],
    scale: f32,
) -> Option<([u8; 3], [u8; 3], f32)> {
    let r = node.layout_rect;
    let x0 = (r.x * scale).round().clamp(0., pw as f32) as u32;
    let y0 = (r.y * scale).round().clamp(0., ph as f32) as u32;
    let x1 = (r.right() * scale).round().clamp(0., pw as f32) as u32;
    let y1 = (r.bottom() * scale).round().clamp(0., ph as f32) as u32;
    if x1 <= x0 + 2 || y1 <= y0 + 2 {
        return None;
    }
    // Sample perimeter + interior pixels to estimate the real rendered background color
    // behind the text (handles gradients, 3D scenes, and frosted glass accurately).
    let mut border_lums: Vec<(f32, [u8; 3])> = Vec::new();
    let step_x = ((x1 - x0) / 10).max(1);
    let step_y = ((y1 - y0) / 6).max(1);
    for x in (x0..x1).step_by(step_x as usize) {
        for y in [y0.saturating_add(1).min(y1 - 1), y1.saturating_sub(2).max(y0)] {
            let idx = ((y * pw + x) * 4) as usize;
            if idx + 2 < rgba.len() {
                let rgb = [rgba[idx], rgba[idx + 1], rgba[idx + 2]];
                border_lums.push((rel_luminance_u8(rgb[0], rgb[1], rgb[2]), rgb));
            }
        }
    }
    if border_lums.is_empty() {
        return None;
    }
    border_lums.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (bg_lum, bg_rgb) = border_lums[border_lums.len() / 2];

    // Also inspect extremal pixel contrast inside the box alongside declared foreground color
    let fg_declared = [
        (node.style.color.r.clamp(0., 1.) * 255.).round() as u8,
        (node.style.color.g.clamp(0., 1.) * 255.).round() as u8,
        (node.style.color.b.clamp(0., 1.) * 255.).round() as u8,
    ];
    let mut best_lum_diff = 0.0_f32;
    let mut best_fg = fg_declared;
    for y in (y0..y1).step_by(step_y as usize) {
        for x in (x0..x1).step_by(step_x as usize) {
            let idx = ((y * pw + x) * 4) as usize;
            if idx + 2 < rgba.len() {
                let rgb = [rgba[idx], rgba[idx + 1], rgba[idx + 2]];
                let l = rel_luminance_u8(rgb[0], rgb[1], rgb[2]);
                let d = (l - bg_lum).abs();
                if d > best_lum_diff {
                    best_lum_diff = d;
                    best_fg = rgb;
                }
            }
        }
    }
    let fg_lum = rel_luminance_u8(fg_declared[0], fg_declared[1], fg_declared[2])
        .max(rel_luminance_u8(best_fg[0], best_fg[1], best_fg[2]));
    let fg_min_lum = rel_luminance_u8(fg_declared[0], fg_declared[1], fg_declared[2])
        .min(rel_luminance_u8(best_fg[0], best_fg[1], best_fg[2]));
    let chosen_lum = if (fg_lum - bg_lum).abs() >= (fg_min_lum - bg_lum).abs() {
        fg_lum
    } else {
        fg_min_lum
    };
    let (hi, lo) = if chosen_lum > bg_lum {
        (chosen_lum, bg_lum)
    } else {
        (bg_lum, chosen_lum)
    };
    let ratio = (hi + 0.05) / (lo + 0.05);
    Some((bg_rgb, fg_declared, ratio))
}

fn srgb_to_linear(v: u8) -> f32 {
    let x = v as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn rel_luminance_u8(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
}

fn percentile_hist(hist: &[u32; 256], total: u32, pct: f32) -> f32 {
    let target = (total as f32 * pct).round() as u32;
    let mut acc = 0u32;
    for (i, &c) in hist.iter().enumerate() {
        acc += c;
        if acc >= target {
            return i as f32 / 255.0;
        }
    }
    1.0
}
