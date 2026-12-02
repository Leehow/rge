//! RGE Declarative UI Engine (pure CPU core: schema, Taffy layout, Cosmic-Text, hit-testing, paint & diagnostics).
pub mod agent;
pub mod inspect;
pub mod kit;
pub mod layout;
pub mod paint;
pub mod schema;
pub mod state;
pub mod text;

use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use agent::{
    PaletteSwatch, QuadrantDensity, RefEntry, SemanticSnapshot, TextContrastSample, VisualIssue,
    VisualProbeReport, WorldObjectProjection,
};
pub use inspect::{InspectReport, NodeInspection, UiDiagnostic};
pub use layout::{ComputedNode, LayoutTree};
pub use paint::{DebugOverlay, DisplayList, DrawCommand, InspectorMetrics};
pub use schema::*;
pub use state::{AlphaMask, UiAction, UiEvent, UiRuntimeState};
pub use text::{PositionedGlyph, RasterizedGlyph, RichPalette, TextEngine};
pub use cosmic_text::CacheKey as GlyphKey;

/// Per-frame CPU UI telemetry populated when [`UiEngine::collect_stats`] is enabled.
#[derive(Clone, Debug, Default)]
pub struct UiFrameStats {
    pub nodes_total: u32,
    pub nodes_layout: u32,
    pub nodes_visible: u32,
    pub primitives: u32,
    pub paint_area_px: f64,
    pub layout_ms: f64,
    pub paint_ms: f64,
    pub text_cache_hits: u64,
    pub text_cache_misses: u64,
}

pub struct UiEngine {
    pub doc: UiDocument,
    pub theme: Theme,
    pub base_dir: PathBuf,
    pub state: UiRuntimeState,
    pub text: TextEngine,
    pub alpha_masks: BTreeMap<String, AlphaMask>,
    pub world_anchors: BTreeMap<String, [f32; 2]>,
    pub last_layout: Option<LayoutTree>,
    pub collect_stats: bool,
    pub last_stats: UiFrameStats,
    /// Raw document as authored (before kit expansion), kept for design lint / review.
    pub kit_source: Option<serde_json::Value>,
    /// Extra files the document was built from (Luau screen, required modules) — hot-reload watches these.
    pub source_files: Vec<PathBuf>,
}

impl UiEngine {
    pub fn new(mut doc: UiDocument, theme: Theme, base_dir: PathBuf) -> Result<Self> {
        ensure!(
            doc.schema_version == UI_SCHEMA_VERSION,
            "unsupported UI schema version {}",
            doc.schema_version
        );
        doc.expand_components(&theme)?;
        let mut theme = theme;
        let mut text = TextEngine::new(true);
        for font_rel in &theme.fonts {
            let p = base_dir.join(font_rel);
            if p.is_file() {
                text.load_font_file(&p)
                    .with_context(|| format!("load theme font {}", p.display()))?;
            }
        }
        kit::resolve_font_stacks(&mut theme, &|f| text.has_family(f));
        let mut state = UiRuntimeState::default();
        init_tab_visibility(&doc.root, &mut state);
        let mut engine = Self {
            doc,
            theme,
            base_dir,
            state,
            text,
            alpha_masks: BTreeMap::new(),
            world_anchors: BTreeMap::new(),
            last_layout: None,
            collect_stats: false,
            last_stats: UiFrameStats::default(),
            kit_source: None,
            source_files: Vec::new(),
        };
        engine.preload_alpha_masks();
        Ok(engine)
    }

    /// Hot-swap theme at runtime (Godot-style live theme switching without losing state).
    pub fn swap_theme(&mut self, theme: Theme) {
        let mut theme = theme;
        for font_rel in &theme.fonts {
            let p = self.base_dir.join(font_rel);
            if p.is_file() {
                let _ = self.text.load_font_file(&p);
            }
        }
        let text = &self.text;
        kit::resolve_font_stacks(&mut theme, &|f| text.has_family(f));
        self.theme = theme;
        self.preload_alpha_masks();
    }

    pub fn push_toast(&mut self, text: impl Into<String>, duration: f32) {
        self.state.push_toast(text, duration);
    }

    pub fn load_files(ui_path: &Path, theme_override: Option<&Path>) -> Result<Self> {
        let base_dir = ui_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        // `.ui.luau` screens are Luau scripts that return the document table.
        let is_luau = ui_path.extension().is_some_and(|e| e == "luau");
        let lua = if is_luau { Some(kit::luau::UiLua::new(&base_dir)?) } else { None };
        let raw: serde_json::Value = match &lua {
            Some(l) => l.run_screen(ui_path).with_context(|| format!("run UI script {}", ui_path.display()))?,
            None => {
                let raw_ui = std::fs::read_to_string(ui_path)
                    .with_context(|| format!("read UI document {}", ui_path.display()))?;
                serde_json::from_str(&raw_ui).with_context(|| format!("parse UI document {}", ui_path.display()))?
            }
        };
        let theme_path = theme_override.map(PathBuf::from).or_else(|| {
            raw.get("theme")
                .and_then(|t| t.as_str())
                .filter(|t| !t.starts_with("kit:"))
                .map(|rel| base_dir.join(rel))
        });
        let file_theme = match theme_path {
            Some(tp) => {
                let raw_theme = std::fs::read_to_string(&tp)
                    .with_context(|| format!("read UI theme {}", tp.display()))?;
                Some(
                    serde_json::from_str::<serde_json::Value>(&raw_theme)
                        .with_context(|| format!("parse UI theme {}", tp.display()))?,
                )
            }
            None => None,
        };
        Self::from_values_with(raw, file_theme, base_dir, lua)
            .with_context(|| format!("load UI document {}", ui_path.display()))
    }

    /// Build an engine from raw JSON values: applies kit theme generation and component expansion.
    pub fn from_values(
        raw_doc: serde_json::Value,
        file_theme: Option<serde_json::Value>,
        base_dir: PathBuf,
    ) -> Result<Self> {
        Self::from_values_with(raw_doc, file_theme, base_dir, None)
    }

    /// Like [`Self::from_values`], reusing a Luau VM that already ran the screen script (so
    /// components it defined with `kit.define` are known when the tree is expanded).
    pub fn from_values_with(
        raw_doc: serde_json::Value,
        file_theme: Option<serde_json::Value>,
        base_dir: PathBuf,
        lua: Option<kit::luau::UiLua>,
    ) -> Result<Self> {
        let theme = kit::resolve_theme(&raw_doc, file_theme)?.unwrap_or_default();
        let source = raw_doc.clone();
        let mut doc_value = raw_doc;
        let is_kit = kit::wants_kit(&doc_value) || theme.tokens.contains_key("kit.pack");
        let mut source_files = Vec::new();
        if is_kit {
            let lua = match lua {
                Some(l) => l,
                None => kit::luau::UiLua::new(&base_dir)?,
            };
            kit::preprocess(&mut doc_value, &theme, &lua)?;
            source_files = lua.sources.borrow().clone();
        } else if let Some(l) = lua {
            source_files = l.sources.borrow().clone();
        }
        if let Some(p) = std::env::var_os("RGE_UI_DUMP_EXPANDED") {
            let _ = std::fs::write(p, serde_json::to_string_pretty(&doc_value).unwrap_or_default());
        }
        let doc: UiDocument = serde_json::from_value(doc_value).context("parse UI document")?;
        let mut engine = Self::new(doc, theme, base_dir)?;
        if is_kit {
            engine.kit_source = Some(source);
        }
        engine.source_files = source_files;
        Ok(engine)
    }

    /// Design lint + deterministic review score for the last layout (kit documents).
    pub fn review(&mut self, viewport: [f32; 2], scale_factor: f32) -> (Vec<UiDiagnostic>, kit::lint::ReviewScore) {
        let (_display, report) = self.frame(viewport, scale_factor, DebugOverlay::default());
        let tree = self.last_layout.as_ref().expect("frame sets layout");
        let src = self.kit_source.clone().unwrap_or(serde_json::Value::Null);
        kit::lint::review(&src, &self.theme, tree, &report)
    }

    /// Hot-reload UI & theme files while preserving scroll, focus, input values, and visibility toggles!
    pub fn reload_files(&mut self, ui_path: &Path, theme_override: Option<&Path>) -> Result<()> {
        let fresh = Self::load_files(ui_path, theme_override)?;
        self.doc = fresh.doc;
        self.theme = fresh.theme;
        self.base_dir = fresh.base_dir;
        self.source_files = fresh.source_files;
        self.kit_source = fresh.kit_source;
        self.alpha_masks = fresh.alpha_masks;
        for font_rel in &self.theme.fonts {
            let p = self.base_dir.join(font_rel);
            if p.is_file() {
                let _ = self.text.load_font_file(&p);
            }
        }
        self.last_layout = None;
        Ok(())
    }

    fn preload_alpha_masks(&mut self) {
        fn collect(node: &UiNode, out: &mut Vec<String>) {
            if let Some(HitShape::AlphaMask { image, .. }) = &node.style.hit_shape {
                out.push(image.clone());
            }
            for c in &node.children {
                collect(c, out);
            }
        }
        let mut needed = Vec::new();
        collect(&self.doc.root, &mut needed);
        for id in needed {
            if let Some(asset) = self.theme.images.get(&id) {
                let path = self.base_dir.join(&asset.path);
                if let Ok(file) = std::fs::File::open(&path) {
                    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
                    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
                    if let Ok(mut reader) = dec.read_info() {
                        let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
                        if let Ok(info) = reader.next_frame(&mut buf)
                            && info.color_type == png::ColorType::Rgba
                        {
                            self.alpha_masks.insert(
                                id,
                                AlphaMask::from_rgba(info.width, info.height, &buf[..info.buffer_size()]),
                            );
                        }
                    }
                }
            }
        }
    }

    pub fn set_data(&mut self, key: impl Into<String>, value: impl Into<serde_json::Value>) {
        self.state.data.insert(key.into(), value.into());
    }

    pub fn apply_patch(&mut self, patch: UiPatch) -> Result<()> {
        match patch {
            UiPatch::SetText { id, text } => {
                let node = self
                    .doc
                    .root
                    .find_mut(&id)
                    .with_context(|| format!("unknown node `{id}`"))?;
                node.text = Some(text);
            }
            UiPatch::SetVisible { id, visible } => {
                let node = self
                    .doc
                    .root
                    .find_mut(&id)
                    .with_context(|| format!("unknown node `{id}`"))?;
                node.visible = Some(visible);
                self.state.visibility_overrides.remove(&id);
            }
            UiPatch::SetDisabled { id, disabled } => {
                let node = self
                    .doc
                    .root
                    .find_mut(&id)
                    .with_context(|| format!("unknown node `{id}`"))?;
                node.disabled = disabled;
            }
            UiPatch::SetImage { id, image } => {
                let node = self
                    .doc
                    .root
                    .find_mut(&id)
                    .with_context(|| format!("unknown node `{id}`"))?;
                node.image = Some(image);
            }
            UiPatch::MergeStyle { id, style } => {
                let node = self
                    .doc
                    .root
                    .find_mut(&id)
                    .with_context(|| format!("unknown node `{id}`"))?;
                node.style.merge_from(&style);
            }
            UiPatch::AppendChild { parent_id, node } => {
                let parent = self
                    .doc
                    .root
                    .find_mut(&parent_id)
                    .with_context(|| format!("unknown parent node `{parent_id}`"))?;
                parent.children.push(node);
            }
            UiPatch::RemoveNode { id } => {
                fn remove(node: &mut UiNode, target: &str) -> bool {
                    if let Some(pos) = node.children.iter().position(|c| c.id == target) {
                        node.children.remove(pos);
                        return true;
                    }
                    node.children.iter_mut().any(|c| remove(c, target))
                }
                if self.doc.root.id == id || !remove(&mut self.doc.root, &id) {
                    bail!("cannot remove node `{id}`");
                }
            }
        }
        Ok(())
    }

    pub fn layout(&mut self, viewport: [f32; 2], scale_factor: f32) -> &LayoutTree {
        let tree = layout::compute_layout(
            &self.doc,
            &self.theme,
            &self.state,
            &mut self.text,
            viewport,
            scale_factor,
            &self.world_anchors,
        );
        self.last_layout = Some(tree);
        self.last_layout.as_ref().unwrap()
    }

    pub fn frame(
        &mut self,
        viewport: [f32; 2],
        scale_factor: f32,
        debug: DebugOverlay,
    ) -> (DisplayList, InspectReport) {
        let tree = layout::compute_layout(
            &self.doc,
            &self.theme,
            &self.state,
            &mut self.text,
            viewport,
            scale_factor,
            &self.world_anchors,
        );
        let display =
            paint::build_display_list(&tree, &self.theme, &self.state, &mut self.text, debug);
        let report = inspect::inspect(&tree, &display, &self.theme);
        self.last_layout = Some(tree);
        (display, report)
    }

    /// Fast interactive frame path: skips building the JSON diagnostic report.
    pub fn render_frame(
        &mut self,
        viewport: [f32; 2],
        scale_factor: f32,
        debug: DebugOverlay,
    ) -> DisplayList {
        if !self.collect_stats {
            let tree = layout::compute_layout(
                &self.doc,
                &self.theme,
                &self.state,
                &mut self.text,
                viewport,
                scale_factor,
                &self.world_anchors,
            );
            let display =
                paint::build_display_list(&tree, &self.theme, &self.state, &mut self.text, debug);
            self.last_layout = Some(tree);
            return display;
        }
        let _ = self.text.take_cache_counters();
        let t_layout = std::time::Instant::now();
        let tree = layout::compute_layout(
            &self.doc,
            &self.theme,
            &self.state,
            &mut self.text,
            viewport,
            scale_factor,
            &self.world_anchors,
        );
        let layout_ms = t_layout.elapsed().as_secs_f64() * 1000.0;
        let t_paint = std::time::Instant::now();
        let display =
            paint::build_display_list(&tree, &self.theme, &self.state, &mut self.text, debug);
        let paint_ms = t_paint.elapsed().as_secs_f64() * 1000.0;
        let (text_hits, text_misses) = self.text.take_cache_counters();
        let nodes_total = tree.nodes.len() as u32;
        let nodes_visible = tree.nodes.iter().filter(|n| n.visible).count() as u32;
        let s2 = f64::from(scale_factor * scale_factor);
        let paint_area_px: f64 = display
            .commands
            .iter()
            .map(|cmd| match cmd {
                DrawCommand::Quad { rect, .. }
                | DrawCommand::Shadow { rect, .. }
                | DrawCommand::BackdropBlur { rect, .. }
                | DrawCommand::Image { rect, .. }
                | DrawCommand::CustomShader { rect, .. }
                | DrawCommand::Arc { rect, .. }
                | DrawCommand::Viewport { rect, .. } => {
                    f64::from(rect.w.max(0.0)) * f64::from(rect.h.max(0.0)) * s2
                }
                DrawCommand::Line { p0, p1, thickness, .. } => {
                    let dx = f64::from(p1[0] - p0[0]);
                    let dy = f64::from(p1[1] - p0[1]);
                    dx.hypot(dy) * f64::from(thickness.max(1.0)) * s2
                }
                DrawCommand::Text { glyphs, .. } => glyphs
                    .iter()
                    .map(|g| f64::from(g.width) * f64::from(g.height))
                    .sum(),
                DrawCommand::PushClip { .. } | DrawCommand::PopClip => 0.0,
            })
            .sum();
        self.last_stats = UiFrameStats {
            nodes_total,
            // Current rge-ui lays out the full tree every frame (U-1).
            nodes_layout: nodes_total,
            nodes_visible,
            primitives: display.commands.len() as u32,
            paint_area_px,
            layout_ms,
            paint_ms,
            text_cache_hits: text_hits,
            text_cache_misses: text_misses,
        };
        self.last_layout = Some(tree);
        display
    }

    pub fn last_frame_stats(&self) -> &UiFrameStats {
        &self.last_stats
    }

    pub fn tick(&mut self, dt_secs: f32) {
        if let Some(tree) = &self.last_layout {
            self.state.tick(dt_secs, tree);
        } else {
            self.state.time_secs += dt_secs.max(0.);
        }
    }

    pub fn handle_event(&mut self, event: UiEvent) -> Vec<UiAction> {
        let Some(tree) = &self.last_layout else {
            return Vec::new();
        };
        state::route_event(event, tree, &self.doc, &mut self.state, &self.alpha_masks)
    }

    pub fn ime_cursor_rect(&self) -> Option<Rect> {
        let tree = self.last_layout.as_ref()?;
        state::ime_cursor_rect(tree, &self.state)
    }

    /// Append a Godot-style live Remote SceneTree + Inspector + Frame-Time Sparkline HUD (`F3`).
    pub fn append_inspector_hud(&mut self, display: &mut DisplayList, metrics: &paint::InspectorMetrics) {
        if let Some(tree) = &self.last_layout {
            paint::emit_inspector_hud(tree, &self.theme, &self.state, &mut self.text, metrics, display);
        }
    }

    /// Run a semantic interaction script step-by-step for Coding Agent verification.
    pub fn simulate_step(
        &mut self,
        step: &SimulateStep,
        viewport: [f32; 2],
        scale_factor: f32,
    ) -> Result<Vec<UiAction>> {
        let tree = layout::compute_layout(
            &self.doc,
            &self.theme,
            &self.state,
            &mut self.text,
            viewport,
            scale_factor,
            &self.world_anchors,
        );
        let mut actions = Vec::new();
        match step {
            SimulateStep::Hover { id } => {
                let center = tree
                    .get(id)
                    .with_context(|| format!("simulate hover: unknown node `{id}`"))?
                    .layout_rect
                    .center();
                actions.extend(state::route_event(
                    UiEvent::PointerMove { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
            }
            SimulateStep::Click { id } => {
                let center = tree
                    .get(id)
                    .with_context(|| format!("simulate click: unknown node `{id}`"))?
                    .layout_rect
                    .center();
                actions.extend(state::route_event(
                    UiEvent::PointerMove { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
                actions.extend(state::route_event(
                    UiEvent::PointerDown { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
                actions.extend(state::route_event(
                    UiEvent::PointerUp { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
            }
            SimulateStep::Type { id, text } => {
                let center = tree
                    .get(id)
                    .with_context(|| format!("simulate type: unknown node `{id}`"))?
                    .layout_rect
                    .center();
                let _ = state::route_event(
                    UiEvent::PointerDown { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                );
                let _ = state::route_event(
                    UiEvent::PointerUp { pos: center },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                );
                actions.extend(state::route_event(
                    UiEvent::TextInput { text: text.clone() },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
            }
            SimulateStep::Submit { id } => {
                self.state.focused = Some(id.clone());
                actions.extend(state::route_event(
                    UiEvent::Enter { shift: false },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
            }
            SimulateStep::Scroll { id, delta_y } => {
                let center = tree
                    .get(id)
                    .with_context(|| format!("simulate scroll: unknown node `{id}`"))?
                    .layout_rect
                    .center();
                actions.extend(state::route_event(
                    UiEvent::Wheel {
                        pos: center,
                        delta: [0., *delta_y],
                    },
                    &tree,
                    &self.doc,
                    &mut self.state,
                    &self.alpha_masks,
                ));
            }
            SimulateStep::WaitMs { ms } => {
                self.state.tick((*ms / 1000.).max(0.), &tree);
            }
            SimulateStep::Capture { .. } => {}
        }
        self.last_layout = Some(tree);
        Ok(actions)
    }
}

fn init_tab_visibility(node: &UiNode, state: &mut UiRuntimeState) {
    if node.kind == NodeKind::TabBar && !node.tabs.is_empty() {
        let active = node
            .active_tab
            .clone()
            .unwrap_or_else(|| node.tabs[0].id.clone());
        state.active_tabs.insert(node.id.clone(), active.clone());
        for tab in &node.tabs {
            if let Some(target) = &tab.target {
                state.visibility_overrides.insert(target.clone(), tab.id == active);
            }
        }
    }
    for ch in &node.children {
        init_tab_visibility(ch, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_doc() -> (UiDocument, Theme) {
        let theme: Theme = serde_json::from_value(serde_json::json!({
            "name": "test-theme",
            "tokens": {
                "gold": "#d4af37",
                "ink": "#181412",
                "paper": "#f2eadc"
            },
            "classes": {
                "btn": {
                    "padding": [10, 20],
                    "radius": 8,
                    "background": "$ink",
                    "color": "$paper",
                    "border_width": 1.5,
                    "border_color": "$gold"
                }
            }
        }))
        .unwrap();

        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "title": "Unit Test",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "viewport",
                        "kind": "viewport",
                        "viewport_scene": "main",
                        "style": { "width": "100%", "height": "100%" }
                    },
                    {
                        "id": "dock",
                        "kind": "row",
                        "style": {
                            "position": "absolute",
                            "left": 20,
                            "bottom": 20,
                            "gap": 12,
                            "align_items": "center"
                        },
                        "children": [
                            {
                                "id": "btn_attack",
                                "kind": "button",
                                "class": "btn",
                                "text": "攻击",
                                "action": "combat.attack",
                                "style": { "visual_outset": 6 }
                            },
                            {
                                "id": "btn_menu",
                                "kind": "button",
                                "class": "btn",
                                "text": "系统",
                                "toggle_target": "modal"
                            }
                        ]
                    },
                    {
                        "id": "modal",
                        "kind": "column",
                        "visible": false,
                        "style": {
                            "position": "absolute",
                            "left": 200,
                            "top": 120,
                            "width": 260,
                            "height": 180,
                            "background": "$paper",
                            "color": "$ink",
                            "padding": 16
                        },
                        "children": [
                            {
                                "id": "modal_title",
                                "kind": "text",
                                "text": "冒险暂停",
                                "style": { "color": "$ink", "font_size": 22 }
                            }
                        ]
                    }
                ]
            }
        }))
        .unwrap();
        (doc, theme)
    }

    #[test]
    fn three_box_layout_toggle_and_viewport_routing() {
        let (doc, theme) = sample_doc();
        let mut engine = UiEngine::new(doc, theme, PathBuf::from(".")).unwrap();
        let (display, report) = engine.frame([1280., 720.], 2.0, DebugOverlay::default());
        assert!(!display.commands.is_empty());

        let btn = report.nodes.iter().find(|n| n.id == "btn_attack").unwrap();
        assert!(btn.layout_rect.w > 40. && btn.layout_rect.h > 20.);
        // Visual outset expands visual_rect by 6px on every side without altering layout_rect
        assert!((btn.visual_rect.w - (btn.layout_rect.w + 12.)).abs() < 0.01);
        assert!((btn.visual_rect.x - (btn.layout_rect.x - 6.)).abs() < 0.01);

        // Clicking empty sky hits the underlying full-bleed viewport!
        let vp_actions = engine.handle_event(UiEvent::PointerDown { pos: [600., 200.] });
        assert!(vp_actions.is_empty());
        let vp_up = engine.handle_event(UiEvent::PointerUp { pos: [600., 200.] });
        assert!(matches!(
            vp_up.as_slice(),
            [UiAction::ViewportClick { id, .. }] if id == "viewport"
        ));

        // Clicking toggle button opens the hidden modal
        let actions = engine
            .simulate_step(&SimulateStep::Click { id: "btn_menu".into() }, [1280., 720.], 2.0)
            .unwrap();
        assert!(actions.iter().any(|a| matches!(
            a,
            UiAction::Toggle { target, visible: true, .. } if target == "modal"
        )));
        let (_, report2) = engine.frame([1280., 720.], 2.0, DebugOverlay::default());
        let modal = report2.nodes.iter().find(|n| n.id == "modal").unwrap();
        assert!(modal.visible);
    }

    #[test]
    fn alpha_mask_irregular_hit_testing_and_overflow_diagnostics() {
        let mut doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "diamond_btn",
                        "kind": "button",
                        "action": "cast",
                        "style": {
                            "position": "absolute",
                            "left": 100,
                            "top": 100,
                            "width": 100,
                            "height": 100,
                            "hit_shape": { "kind": "alpha_mask", "image": "diamond", "threshold": 0.5 }
                        }
                    },
                    {
                        "id": "tiny_text",
                        "kind": "text",
                        "text": "这是一段故意超长以触发截断检测的中文说明文字",
                        "style": {
                            "position": "absolute",
                            "left": 10,
                            "top": 10,
                            "width": 60,
                            "height": 18,
                            "overflow": "hidden",
                            "font_size": 16
                        }
                    }
                ]
            }
        }))
        .unwrap();
        // Register diamond alpha mask (only center 50x50 is opaque)
        let mut rgba = vec![0u8; 100 * 100 * 4];
        for y in 25..75 {
            for x in 25..75 {
                rgba[(y * 100 + x) * 4 + 3] = 255;
            }
        }
        doc.design_size = [400, 300];
        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        engine
            .alpha_masks
            .insert("diamond".into(), AlphaMask::from_rgba(100, 100, &rgba));
        let (_, report) = engine.frame([400., 300.], 1.0, DebugOverlay::default());

        // Corner inside layout box (105, 105) is transparent -> miss!
        let tree = engine.last_layout.as_ref().unwrap();
        assert!(state::hit_test(tree, [105., 105.], &engine.alpha_masks).is_none());
        // Center (150, 150) is opaque -> hit!
        assert_eq!(
            state::hit_test(tree, [150., 150.], &engine.alpha_masks)
                .unwrap()
                .id,
            "diamond_btn"
        );
        // Diagnostics detect truncated Chinese text
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "TEXT_TRUNCATED" && d.node_id == "tiny_text")
        );
    }

    #[test]
    fn clicking_icon_child_bubbles_to_enclosing_button() {
        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "btn_icon",
                        "kind": "button",
                        "action": "do_thing",
                        "style": { "position": "absolute", "left": 20, "top": 20, "padding": 10, "gap": 8 },
                        "children": [
                            { "id": "ico", "kind": "image", "image": "sword", "style": { "width": 24, "height": 24 } },
                            { "id": "lbl", "kind": "text", "text": "长剑" }
                        ]
                    }
                ]
            }
        }))
        .unwrap();
        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        let _ = engine.frame([300., 200.], 1.0, DebugOverlay::default());
        let icon_center = engine
            .last_layout
            .as_ref()
            .unwrap()
            .get("ico")
            .unwrap()
            .layout_rect
            .center();
        let _ = engine.handle_event(UiEvent::PointerDown { pos: icon_center });
        let acts = engine.handle_event(UiEvent::PointerUp { pos: icon_center });
        assert!(acts.iter().any(|a| matches!(
            a,
            UiAction::Click { id, action } if id == "btn_icon" && action.as_deref() == Some("do_thing")
        )));
    }

    #[test]
    fn m2_text_editing_selection_clipboard_and_escape_modal() {
        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "input",
                        "kind": "input",
                        "style": { "position": "absolute", "left": 20, "top": 20, "width": 300, "height": 40, "padding": 8 }
                    },
                    {
                        "id": "btn_open",
                        "kind": "button",
                        "text": "打开弹窗",
                        "toggle_target": "dialog_modal",
                        "style": { "position": "absolute", "left": 20, "top": 80, "width": 120, "height": 36 }
                    },
                    {
                        "id": "dialog_modal",
                        "kind": "column",
                        "visible": false,
                        "style": { "position": "absolute", "left": 100, "top": 100, "width": 200, "height": 120, "z_index": 50 }
                    }
                ]
            }
        }))
        .unwrap();
        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        let _ = engine.frame([400., 300.], 1.0, DebugOverlay::default());

        // Focus input and type Chinese text
        let input_center = engine
            .last_layout
            .as_ref()
            .unwrap()
            .get("input")
            .unwrap()
            .layout_rect
            .center();
        let _ = engine.handle_event(UiEvent::PointerDown { pos: input_center });
        let _ = engine.handle_event(UiEvent::PointerUp { pos: input_center });
        let _ = engine.handle_event(UiEvent::TextInput { text: "你好世界".into() });
        assert_eq!(engine.state.input_values.get("input").map(String::as_str), Some("你好世界"));

        // Move left 2 chars (before "世界"), select left 2 chars ("你好"), cut
        let _ = engine.handle_event(UiEvent::MoveCursor { delta: -1, select: false });
        let _ = engine.handle_event(UiEvent::MoveCursor { delta: -1, select: false });
        let _ = engine.handle_event(UiEvent::MoveCursor { delta: -1, select: true });
        let _ = engine.handle_event(UiEvent::MoveCursor { delta: -1, select: true });
        let cut_acts = engine.handle_event(UiEvent::Cut);
        assert!(cut_acts.iter().any(|a| matches!(a, UiAction::ClipboardCopy { text } if text == "你好")));
        assert_eq!(engine.state.input_values.get("input").map(String::as_str), Some("世界"));

        // Home + Paste("重塑") -> "重塑世界"
        let _ = engine.handle_event(UiEvent::MoveHome { select: false });
        let _ = engine.handle_event(UiEvent::Paste { text: "重塑".into() });
        assert_eq!(engine.state.input_values.get("input").map(String::as_str), Some("重塑世界"));

        // SelectAll + DeleteForward -> ""
        let _ = engine.handle_event(UiEvent::SelectAll);
        let _ = engine.handle_event(UiEvent::DeleteForward);
        assert_eq!(engine.state.input_values.get("input").map(String::as_str), Some(""));

        // Toggle modal open, then press Escape to close it
        let _ = engine
            .simulate_step(&SimulateStep::Click { id: "btn_open".into() }, [400., 300.], 1.0)
            .unwrap();
        let _ = engine.frame([400., 300.], 1.0, DebugOverlay::default());
        assert!(engine.last_layout.as_ref().unwrap().get("dialog_modal").unwrap().visible);
        let esc_acts = engine.handle_event(UiEvent::Escape);
        assert!(esc_acts.iter().any(|a| matches!(
            a,
            UiAction::Toggle { target, visible: false, .. } if target == "dialog_modal"
        )));
        let _ = engine.frame([400., 300.], 1.0, DebugOverlay::default());
        assert!(!engine.last_layout.as_ref().unwrap().get("dialog_modal").unwrap().visible);
    }

    #[test]
    fn m2_data_bindings_backdrop_blur_and_vector_arc() {
        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "glass_card",
                        "kind": "column",
                        "bind_visible": "card.show",
                        "style": {
                            "position": "absolute",
                            "left": 20,
                            "top": 20,
                            "width": 200,
                            "height": 100,
                            "radius": 12,
                            "backdrop_blur": 14.0
                        },
                        "layers": [
                            {
                                "kind": "arc",
                                "start_deg": -90.0,
                                "sweep_deg": 90.0,
                                "thickness": 5.0,
                                "color": "#d4af37"
                            }
                        ],
                        "bind_progress": "hero.mana",
                        "children": [
                            { "id": "lbl", "kind": "text", "text": "fallback", "bind_text": "hero.title" },
                            {
                                "id": "bar_track",
                                "kind": "box",
                                "style": { "width": 100, "height": 8 },
                                "children": [
                                    { "id": "bar_fill", "kind": "box", "bind_width": "hero.hp_pct", "style": { "height": 8, "background": "#c93b2b" } }
                                ]
                            }
                        ]
                    }
                ]
            }
        }))
        .unwrap();
        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        engine.set_data("card.show", true);
        engine.set_data("hero.title", "圣骑士 莱恩");
        engine.set_data("hero.hp_pct", "65%");
        engine.set_data("hero.mana", 0.8);

        let (dl, report) = engine.frame([400., 300.], 1.0, DebugOverlay::default());
        assert!(dl.commands.iter().any(|c| matches!(c, DrawCommand::BackdropBlur { blur, .. } if (*blur - 14.0).abs() < 0.01)));
        assert!(dl.commands.iter().any(|c| matches!(c, DrawCommand::Arc { sweep_deg, .. } if (*sweep_deg - 288.0).abs() < 0.1)));
        assert!(dl.commands.iter().any(|c| matches!(c, DrawCommand::Text { glyphs, .. } if !glyphs.is_empty())));
        assert_eq!(
            engine.last_layout.as_ref().unwrap().get("lbl").unwrap().display_text.as_deref(),
            Some("圣骑士 莱恩")
        );
        let fill = report.nodes.iter().find(|n| n.id == "bar_fill").unwrap();
        assert!((fill.layout_rect.w - 65.0).abs() < 1.0, "expected ~65px bound width, got {}", fill.layout_rect.w);

        // Toggle bind_visible to false
        engine.set_data("card.show", false);
        let (_, report2) = engine.frame([400., 300.], 1.0, DebugOverlay::default());
        assert!(!report2.nodes.iter().find(|n| n.id == "glass_card").unwrap().visible);
    }

    #[test]
    fn m3_godot_controls_components_richtext_tooltip_and_inspector() {
        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "components": {
                "Slot": {
                    "id": "slot_base",
                    "kind": "button",
                    "action": "use:{{item}}",
                    "tooltip": "[gold][b]{{item}}[/b][/gold]\n说明文本",
                    "style": { "height": 40 },
                    "children": [
                        { "id": "lbl", "kind": "text", "text": "{{item}}" }
                    ]
                }
            },
            "root": {
                "id": "root",
                "kind": "column",
                "style": { "width": "100%", "height": "100%", "padding": 16, "gap": 10 },
                "children": [
                    {
                        "id": "tabs",
                        "kind": "tab_bar",
                        "active_tab": "a",
                        "tabs": [
                            { "id": "a", "label": "标签A", "target": "panel_a" },
                            { "id": "b", "label": "标签B", "target": "panel_b" }
                        ],
                        "style": { "height": 34 }
                    },
                    {
                        "id": "panel_a",
                        "kind": "grid",
                        "style": { "columns": 2, "gap": 8, "width": "100%" },
                        "children": [
                            { "id": "slot_1", "use": "Slot", "props": { "item": "精钢长剑" } },
                            { "id": "slot_2", "use": "Slot", "props": { "item": "生命药水" } }
                        ]
                    },
                    {
                        "id": "panel_b",
                        "kind": "column",
                        "visible": false,
                        "style": { "gap": 8 },
                        "children": [
                            { "id": "rich", "kind": "rich_text", "text": "造成 [red][b]12 伤害[/b][/red]" },
                            { "id": "sld", "kind": "slider", "min": 0.0, "max": 100.0, "step": 5.0, "value": 25.0, "action": "vol" },
                            { "id": "sw", "kind": "switch", "checked": false, "action": "shadows" },
                            { "id": "hp", "kind": "progress_bar", "value": 0.8, "bind_progress": "hp" }
                        ]
                    }
                ]
            }
        }))
        .unwrap();

        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        // Verify component expansion prefixed descendant IDs and substituted props
        let slot1 = engine.doc.root.find("slot_1").unwrap();
        assert_eq!(slot1.action.as_deref(), Some("use:精钢长剑"));
        assert!(slot1.find("slot_1__lbl").is_some());

        let _ = engine.frame([400., 400.], 1.0, DebugOverlay::default());
        assert!(engine.last_layout.as_ref().unwrap().get("panel_a").unwrap().visible);
        assert!(!engine.last_layout.as_ref().unwrap().get("panel_b").unwrap().visible);

        // Hover slot_1 and advance 0.35s -> Tooltip appears in DisplayList!
        let s1_center = engine.last_layout.as_ref().unwrap().get("slot_1").unwrap().layout_rect.center();
        let _ = engine.handle_event(UiEvent::PointerMove { pos: s1_center });
        engine.tick(0.05);
        engine.tick(0.10);
        engine.tick(0.10);
        engine.tick(0.10);
        engine.tick(0.10);
        let dl_tip = engine.render_frame([400., 400.], 1.0, DebugOverlay::default());
        assert!(dl_tip.commands.iter().any(|c| matches!(c, DrawCommand::BackdropBlur { .. })));

        // Click second tab ("标签B") -> hides panel_a and reveals panel_b
        let tabs_rect = engine.last_layout.as_ref().unwrap().get("tabs").unwrap().layout_rect;
        let tab_b_pos = [tabs_rect.x + tabs_rect.w * 0.75, tabs_rect.center()[1]];
        let _ = engine.handle_event(UiEvent::PointerDown { pos: tab_b_pos });
        let tab_acts = engine.handle_event(UiEvent::PointerUp { pos: tab_b_pos });
        assert!(tab_acts.iter().any(|a| matches!(a, UiAction::TabChanged { tab_id, .. } if tab_id == "b")));

        let _ = engine.frame([400., 400.], 1.0, DebugOverlay::default());
        assert!(!engine.last_layout.as_ref().unwrap().get("panel_a").unwrap().visible);
        assert!(engine.last_layout.as_ref().unwrap().get("panel_b").unwrap().visible);

        // Toggle Switch & Drag Slider & check ProgressBar + Inspector HUD
        let sw_pos = engine.last_layout.as_ref().unwrap().get("sw").unwrap().layout_rect.center();
        let _ = engine.handle_event(UiEvent::PointerDown { pos: sw_pos });
        let sw_acts = engine.handle_event(UiEvent::PointerUp { pos: sw_pos });
        assert!(sw_acts.iter().any(|a| matches!(a, UiAction::CheckedChanged { checked: true, .. })));

        let sld_rect = engine.last_layout.as_ref().unwrap().get("sld").unwrap().layout_rect;
        let sld_mid = [sld_rect.x + sld_rect.w * 0.5, sld_rect.center()[1]];
        let sld_acts = engine.handle_event(UiEvent::PointerDown { pos: sld_mid });
        let _ = engine.handle_event(UiEvent::PointerUp { pos: sld_mid });
        assert!(sld_acts.iter().any(|a| matches!(a, UiAction::ValueChanged { value, .. } if (*value - 50.0).abs() <= 5.01)));

        // Verify RichText emitted colored glyphs and Inspector HUD appends sparkline lines
        engine.set_data("hp", 0.35);
        engine.tick(0.05);
        let mut dl = engine.render_frame([400., 400.], 1.0, DebugOverlay::default());
        let before = dl.commands.len();
        engine.append_inspector_hud(
            &mut dl,
            &InspectorMetrics {
                fps: 120.0,
                ui_ms: 0.25,
                gpu_ms: 1.50,
                frame_history_ms: vec![1.8, 2.0, 1.7, 1.9],
                backend_name: "Metal".into(),
                perf_summary: None,
            },
        );
        assert!(dl.commands.len() > before + 5);
        assert!(dl.commands.iter().any(|c| matches!(c, DrawCommand::Line { .. })));
    }

    #[test]
    fn scroll_container_with_30_items_stays_clamped_inside_drawer() {
        let mut items = Vec::new();
        for i in 0..30 {
            items.push(serde_json::json!({
                "id": format!("line_{i}"),
                "kind": "rich_text",
                "text": format!("• [b]战士[/b] 步向坐标 [gold]({i}, 20)[/gold] 消耗 10尺。"),
                "style": { "font_size": 13, "line_height": 20 }
            }));
        }
        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "drawer",
                        "kind": "column",
                        "style": {
                            "position": "absolute",
                            "right": 20, "top": 68, "bottom": 108, "width": 340,
                            "padding": 16, "gap": 10, "overflow": "hidden"
                        },
                        "children": [
                            { "id": "hdr", "kind": "text", "text": "工作台" },
                            {
                                "id": "tab_wrap",
                                "kind": "column",
                                "style": { "flex_grow": 1, "gap": 8 },
                                "children": [
                                    {
                                        "id": "scroll",
                                        "kind": "scroll",
                                        "style": { "flex_grow": 1, "gap": 6, "overflow": "scroll" },
                                        "children": items
                                    },
                                    {
                                        "id": "footer",
                                        "kind": "box",
                                        "style": { "height": 38 }
                                    }
                                ]
                            }
                        ]
                    }
                ]
            }
        }))
        .unwrap();
        let mut engine = UiEngine::new(doc, Theme::default(), PathBuf::from(".")).unwrap();
        let (_, report) = engine.frame([1280., 720.], 1.0, DebugOverlay::default());
        let tree = engine.last_layout.as_ref().unwrap();
        let drawer = tree.get("drawer").unwrap();
        let scroll = tree.get("scroll").unwrap();
        let footer = tree.get("footer").unwrap();
        let line0 = tree.get("line_0").unwrap();
        let line1 = tree.get("line_1").unwrap();
        // Drawer height = 720 - 68 - 108 = 544; footer must stay INSIDE drawer, never pushed off!
        assert!((drawer.layout_rect.h - 544.0).abs() < 1.5, "drawer h={}", drawer.layout_rect.h);
        assert!(footer.layout_rect.bottom() <= drawer.layout_rect.bottom() + 1.0, "footer overflowed drawer!");
        assert!(scroll.layout_rect.h < 460.0 && scroll.content_height > scroll.layout_rect.h);
        // Children inside scroll must NOT squish on top of each other!
        assert!(line1.layout_rect.y >= line0.layout_rect.bottom() + 4.0, "scroll children overlapped!");
        assert!(!report.diagnostics.iter().any(|d| d.node_id == "drawer" && d.code == "CHILD_OVERFLOW"));
    }

    #[test]
    fn theme_class_layers_anchored_ornaments_tiled_image_control_skins_and_rich_palette() {
        let theme: Theme = serde_json::from_value(serde_json::json!({
            "name": "ornate-parchment",
            "tokens": {
                "bb_gold": "#643604",
                "bb_red": "#8f1b16",
                "bb_green": "#1e5b34",
                "bb_muted": "#614932"
            },
            "images": {
                "folio": { "path": "folio.png", "nine_slice": { "top": 40, "right": 40, "bottom": 40, "left": 40, "scale": 0.5, "tile_center": true } },
                "grain": { "path": "grain.png" },
                "compass": { "path": "compass.png" }
            },
            "classes": {
                "folio_box": { "image": "folio" },
                "brass_slider": { "thumb_image": "compass" }
            },
            "class_layers": {
                "folio_box": [
                    { "kind": "image", "image": "grain", "fit": "tile", "blend": "multiply" }
                ]
            },
            "class_foreground_layers": {
                "folio_box": [
                    { "kind": "image", "image": "compass", "fit": "contain", "size": [28, 28], "align": [0.5, 0.0], "offset": [0, -14] }
                ]
            }
        }))
        .unwrap();

        let doc: UiDocument = serde_json::from_value(serde_json::json!({
            "schema_version": "rge-ui/0.1",
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%" },
                "children": [
                    {
                        "id": "panel",
                        "kind": "column",
                        "class": "folio_box",
                        "style": { "position": "absolute", "left": 40, "top": 40, "width": 300, "height": 200, "padding": 16, "gap": 10 },
                        "children": [
                            { "id": "rt", "kind": "rich_text", "text": "测试 [gold]羊皮纸[/gold] [green]成功[/green]" },
                            { "id": "sld", "kind": "slider", "class": "brass_slider", "min": 0.0, "max": 1.0, "value": 0.5, "style": { "height": 26 } }
                        ]
                    }
                ]
            }
        }))
        .unwrap();

        let mut engine = UiEngine::new(doc, theme, PathBuf::from(".")).unwrap();
        let (dl, _) = engine.frame([640., 400.], 1.0, DebugOverlay::default());

        // 1. Class-injected 9-slice image with tile_center
        assert!(dl.commands.iter().any(|c| matches!(
            c,
            DrawCommand::Image { image_id, nine_slice: Some(ns), .. } if image_id == "folio" && ns.tile_center
        )));
        // 2. Class background layer with ImageFit::Tile + BlendMode::Multiply
        assert!(dl.commands.iter().any(|c| matches!(
            c,
            DrawCommand::Image { image_id, fit: ImageFit::Tile, blend: BlendMode::Multiply, .. } if image_id == "grain"
        )));
        // 3. Anchored foreground emblem positioned at top-center (x = 40 + (300-28)/2 = 176, y = 40 - 14 = 26)
        assert!(dl.commands.iter().any(|c| matches!(
            c,
            DrawCommand::Image { image_id, rect, .. }
                if image_id == "compass"
                && (rect.w - 28.0).abs() < 0.1
                && (rect.x - 176.0).abs() < 0.5
                && (rect.y - 26.0).abs() < 0.5
        )));
        // 4. Skinned slider thumb using compass image
        let compass_draws = dl
            .commands
            .iter()
            .filter(|c| matches!(c, DrawCommand::Image { image_id, .. } if image_id == "compass"))
            .count();
        assert!(compass_draws >= 2, "expected both anchored ornament and skinned slider thumb");
        // 5. Theme-aware BBCode palette applied (deep ochre #643604 instead of light #f2cf73)
        let has_themed_gold = dl.commands.iter().any(|c| match c {
            DrawCommand::Text { glyphs, .. } => glyphs.iter().any(|g| g.color.r < 0.45 && g.color.r > 0.35 && g.color.b < 0.05),
            _ => false,
        });
        assert!(has_themed_gold, "RichText [gold] should use theme bb_gold token");
    }
}
