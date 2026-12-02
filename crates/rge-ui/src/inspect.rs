use crate::layout::LayoutTree;
use crate::paint::DisplayList;
use crate::schema::{NodeKind, Rect, Theme};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct NodeInspection {
    pub id: String,
    pub parent_id: Option<String>,
    pub kind: NodeKind,
    pub visible: bool,
    pub interactive: bool,
    pub state: Vec<&'static str>,
    pub layout_rect: Rect,
    pub visual_rect: Rect,
    pub clipped: bool,
    pub child_overflow: bool,
    pub text_truncated: bool,
    pub action: Option<String>,
    pub text: Option<String>,
    pub image: Option<String>,
    pub z_index: i32,
}

#[derive(Clone, Debug, Serialize)]
pub struct UiDiagnostic {
    pub code: &'static str,
    pub severity: &'static str,
    pub node_id: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct InspectReport {
    pub viewport: [f32; 2],
    pub scale_factor: f32,
    pub node_count: usize,
    pub draw_command_count: usize,
    pub nodes: Vec<NodeInspection>,
    pub diagnostics: Vec<UiDiagnostic>,
}

pub fn inspect(layout: &LayoutTree, display: &DisplayList, theme: &Theme) -> InspectReport {
    let mut nodes = Vec::with_capacity(layout.nodes.len());
    let mut diagnostics = Vec::new();
    let mut interactive_rects: Vec<(&str, i32, Option<&str>, Rect)> = Vec::new();

    for node in &layout.nodes {
        let mut st = Vec::new();
        if node.hovered {
            st.push("hover");
        }
        if node.active {
            st.push("active");
        }
        if node.focused {
            st.push("focus");
        }
        if node.disabled {
            st.push("disabled");
        }
        let text_truncated = display
            .text_truncated_nodes
            .get(&node.id)
            .copied()
            .unwrap_or(false);

        if node.visible {
            if text_truncated {
                diagnostics.push(UiDiagnostic {
                    code: "TEXT_TRUNCATED",
                    severity: "warning",
                    node_id: node.id.clone(),
                    message: format!(
                        "text exceeds content box ({:.1}x{:.1})",
                        node.layout_rect.w, node.layout_rect.h
                    ),
                });
            }
            if node.child_overflow {
                diagnostics.push(UiDiagnostic {
                    code: "CHILD_OVERFLOW",
                    severity: "warning",
                    node_id: node.id.clone(),
                    message: format!(
                        "children overflow container ({:.1}x{:.1})",
                        node.layout_rect.w, node.layout_rect.h
                    ),
                });
            }
            if let Some(img) = &node.image
                && !theme.images.contains_key(img)
            {
                diagnostics.push(UiDiagnostic {
                    code: "MISSING_IMAGE",
                    severity: "error",
                    node_id: node.id.clone(),
                    message: format!("image asset `{img}` is not registered in theme"),
                });
            }
            // Check WCAG contrast when solid opaque background & text are both set on the node.
            if node.display_text.as_deref().is_some_and(|s| !s.is_empty())
                && let Some(bg) = node.style.background
                && bg.a >= 0.8
                && node.image.is_none()
            {
                let ratio = node.style.color.contrast_ratio(bg);
                if ratio < 3.0 {
                    diagnostics.push(UiDiagnostic {
                        code: "LOW_CONTRAST",
                        severity: "warning",
                        node_id: node.id.clone(),
                        message: format!(
                            "text contrast ratio {:.2} is below 3.0 against background",
                            ratio
                        ),
                    });
                }
            }
            if node.interactive && !node.layout_rect.is_empty() {
                interactive_rects.push((
                    &node.id,
                    node.style.z_index,
                    node.parent_id.as_deref(),
                    node.layout_rect,
                ));
            }
        }

        nodes.push(NodeInspection {
            id: node.id.clone(),
            parent_id: node.parent_id.clone(),
            kind: node.kind,
            visible: node.visible,
            interactive: node.interactive,
            state: st,
            layout_rect: node.layout_rect,
            visual_rect: node.visual_rect,
            clipped: node.clipped,
            child_overflow: node.child_overflow,
            text_truncated,
            action: node.action.clone(),
            text: node.display_text.clone(),
            image: node.image.clone(),
            z_index: node.style.z_index,
        });
    }

    // Detect unintended overlaps between sibling interactive elements on the same z_index.
    for i in 0..interactive_rects.len() {
        for j in (i + 1)..interactive_rects.len() {
            let (id_a, z_a, p_a, r_a) = interactive_rects[i];
            let (id_b, z_b, p_b, r_b) = interactive_rects[j];
            if z_a == z_b && p_a == p_b && r_a.intersects(r_b) {
                diagnostics.push(UiDiagnostic {
                    code: "INTERACTIVE_OVERLAP",
                    severity: "warning",
                    node_id: id_b.to_owned(),
                    message: format!("interactive node `{id_b}` overlaps sibling `{id_a}`"),
                });
            }
        }
    }

    InspectReport {
        viewport: layout.viewport,
        scale_factor: layout.scale_factor,
        node_count: nodes.len(),
        draw_command_count: display.commands.len(),
        nodes,
        diagnostics,
    }
}
