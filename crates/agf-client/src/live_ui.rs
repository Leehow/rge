//! Live HTTP POST + SSE backend host rendered natively with `rge-ui` (zero `egui`).
use crate::live::{Frame, LiveGame, Phase, text_intent};
use agf_core::{Camera, Mode, Scene};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result};
use rge_ui::{
    Color, DebugOverlay, NodeKind, StylePatch, UiAction, UiEngine, UiEvent, UiNode, UiPatch,
};
use serde_json::json;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

pub struct LiveUiController {
    pub game: LiveGame,
    pub frame: Frame,
    pub project: agf_assets::Project,
    pub mode: Mode,
    pub scene: Scene,
    pub selected: Option<String>,
    pub issue: Option<String>,
    pub ui: UiEngine,
    last_revision_synced: Option<u64>,
    last_phase_synced: Option<Phase>,
    last_selected_synced: Option<String>,
    last_log_len: usize,
    last_draft_len: usize,
    last_issue_synced: Option<String>,
    cam_pan: [f32; 2],
    cam_zoom: f32,
}

impl LiveUiController {
    pub fn connect(
        ui_path: &Path,
        theme_override: Option<&Path>,
        project: agf_assets::Project,
        mode: Mode,
        base_url: &str,
        token: &str,
    ) -> Result<Self> {
        let ui = UiEngine::load_files(ui_path, theme_override)?;
        let game = LiveGame::connect(
            base_url,
            token,
            project.config["project_id"]
                .as_str()
                .context("missing project_id")?,
            project.lock["content_hash"]
                .as_str()
                .context("missing content_hash")?,
            &["text_intent", "stream_text"],
        )?;
        let mut ctrl = Self {
            game,
            frame: Frame::default(),
            project,
            mode,
            scene: Scene::empty(),
            selected: None,
            issue: None,
            ui,
            last_revision_synced: None,
            last_phase_synced: None,
            last_selected_synced: None,
            last_log_len: usize::MAX,
            last_draft_len: usize::MAX,
            last_issue_synced: None,
            cam_pan: [0., 0.],
            cam_zoom: 1.0,
        };
        ctrl.sync_ui_bindings();
        Ok(ctrl)
    }

    pub fn camera(&self, physical: [u32; 2]) -> Camera {
        if let Some(mut pose) = crate::projection::pose(&self.project, &self.frame.view, self.mode, None) {
            pose.focus.u += self.cam_pan[0];
            pose.focus.v += self.cam_pan[1];
            pose.distance = (pose.distance * self.cam_zoom).clamp(2.0, 80.0);
            pose.ortho_height = (pose.ortho_height * self.cam_zoom).clamp(2.0, 80.0);
            pose.camera(self.mode, physical)
        } else {
            Camera::fit(self.scene.bounds, physical, self.mode)
        }
    }

    pub fn environment(&self) -> Option<(agf_render::Environment, [f64; 4])> {
        crate::projection::environment(&self.project, &self.frame.view)
    }

    /// Poll live SSE frame from network worker and reconcile scene + `rge-ui` bindings.
    /// Returns true if visual state changed.
    pub fn poll_backend(&mut self) -> bool {
        let next = self.game.frame();
        let view_changed = !Arc::ptr_eq(&next.view, &self.frame.view);
        let phase_changed = next.phase != self.frame.phase || next.note != self.frame.note;
        let drafts_changed = next.drafts != self.frame.drafts;
        self.frame = next;

        if view_changed && !self.frame.view.is_null() {
            let _perf_proj = agf_core::perf::span("project.delta");
            if let Ok((scene, _)) = crate::projection::with_cues(
                &self.project,
                &self.frame.view,
                self.mode,
                f64::from(self.ui.state.time_secs) * 1000.,
                self.frame.cues.iter(),
                self.frame.clock_origin.elapsed().as_millis() as u64,
            ) {
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|id| !scene.shapes.iter().any(|s| s.object.as_ref() == Some(id)))
                {
                    self.selected = None;
                }
                self.scene = scene;
            }
        }
        if view_changed || phase_changed || drafts_changed {
            self.sync_ui_bindings();
            return true;
        }
        false
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            if !self.frame.view.is_null()
                && let Ok((scene, _)) =
                    crate::projection::project(&self.project, &self.frame.view, self.mode, 0.)
            {
                self.scene = scene;
            }
            self.sync_ui_bindings();
        }
    }

    pub fn select_object(&mut self, object_id: Option<String>) {
        self.selected = object_id;
        self.sync_ui_bindings();
    }

    pub fn update_world_anchor(&mut self, physical: [u32; 2], scale: f32) {
        if let Some(sel_id) = self.selected.as_deref()
            && let Some(shape) = self
                .scene
                .shapes
                .iter()
                .find(|s| s.object.as_deref() == Some(sel_id))
        {
            let cam = self.camera(physical);
            let top_center = glam::vec3(
                (shape.min[0] + shape.max[0]) * 0.5,
                shape.max[1] + 0.15,
                (shape.min[2] + shape.max[2]) * 0.5,
            );
            let world = shape.placement.model.transform_point3(top_center);
            let [px, py] = cam.project(world.to_array());
            self.ui
                .world_anchors
                .insert("world_callout".into(), [px / scale, py / scale - 10.]);
        }
    }

    pub fn sync_ui_bindings(&mut self) {
        let title = self.project.config["title"]
            .as_str()
            .unwrap_or("AGF Live")
            .to_owned();
        let phase_txt = match self.frame.phase {
            Phase::Connecting => "正在连接",
            Phase::Synchronizing => "正在同步",
            Phase::Ready => "已连接",
            Phase::Reconnecting => "正在重连",
            Phase::Failed => "连接失败",
            Phase::Closed => "会话结束",
        };
        let rev = self
            .frame
            .revision
            .map_or_else(|| "—".into(), |r| r.to_string());
        self.ui.set_data("scene.title", title);
        self.ui
            .set_data("status.badge", format!("{phase_txt} · 视图 {rev}"));
        self.ui.set_data(
            "mode.label",
            if self.mode == Mode::Diorama {
                "当前视图：3D 立体"
            } else {
                "当前视图：2D 俯视"
            },
        );

        let selected_entity = self.selected.as_deref().and_then(|id| {
            self.frame.view["entities"]
                .as_array()?
                .iter()
                .find(|e| e["object_id"] == id)
                .cloned()
        });
        let has_sel = selected_entity.is_some();
        self.ui.set_data("selected.visible", has_sel);
        if let Some(ent) = &selected_entity {
            let label = ent["label"]
                .as_str()
                .or_else(|| ent["object_id"].as_str())
                .unwrap_or("对象");
            let state_str = ent["state"].as_str().unwrap_or("default");
            self.ui.set_data("selected.title", label);
            self.ui
                .set_data("selected.state", format!("当前状态：{state_str}"));
            self.ui
                .set_data("callout.text", format!("{label} · {state_str}"));
        }

        // Rebuild dynamic action buttons when selection, revision, or phase changed
        let needs_actions = self.last_revision_synced != self.frame.revision
            || self.last_phase_synced != Some(self.frame.phase)
            || self.last_selected_synced != self.selected;
        if needs_actions {
            if let Some(container) = self.ui.doc.root.find_mut("selected_actions") {
                container.children.clear();
                let ready = self.frame.phase == Phase::Ready
                    && self.frame.view["ui"]["input_enabled"] == true;
                if let Some(ent) = &selected_entity
                    && let Some(actions) = ent["actions"].as_array()
                {
                    for (i, a) in actions.iter().enumerate() {
                        let aid = a["action_id"].as_str().unwrap_or("action");
                        let label = a["label"].as_str().unwrap_or(aid);
                        let enabled = ready && a["enabled"] == true;
                        container.children.push(UiNode {
                            id: format!("dyn_act_{i}"),
                            kind: NodeKind::Button,
                            class: Some("action_btn".into()),
                            disabled: !enabled,
                            text: Some(label.to_owned()),
                            action: Some(format!("backend.action:{aid}")),
                            ..Default::default()
                        });
                    }
                }
            }
            self.last_revision_synced = self.frame.revision;
            self.last_phase_synced = Some(self.frame.phase);
            self.last_selected_synced = self.selected.clone();
        }

        // Sync authoritative narrative log + streaming drafts + errors into #log_scroll
        let log_entries = self.frame.view["ui"]["log"].as_array();
        let log_len = log_entries.map_or(0, Vec::len);
        let draft_len = self.frame.drafts.len();
        if log_len != self.last_log_len
            || draft_len != self.last_draft_len
            || self.issue != self.last_issue_synced
        {
            if let Some(scroll) = self.ui.doc.root.find_mut("log_scroll") {
                scroll.children.clear();
                if let Some(items) = log_entries {
                    for (i, item) in items.iter().enumerate() {
                        if let Some(text) = item["text"].as_str() {
                            scroll.children.push(make_log_line(
                                format!("log_auth_{i}"),
                                text.to_owned(),
                                "$text_light",
                            ));
                        }
                    }
                }
                for (i, draft) in self.frame.drafts.iter().enumerate() {
                    scroll.children.push(make_log_line(
                        format!("log_draft_{i}"),
                        draft.clone(),
                        "$gold_bright",
                    ));
                }
                if let Some(err) = self
                    .issue
                    .as_deref()
                    .or_else(|| (!self.frame.note.is_empty()).then_some(self.frame.note.as_str()))
                {
                    scroll.children.push(make_log_line(
                        "log_note".into(),
                        err.to_owned(),
                        "#e57065",
                    ));
                }
            }
            self.last_log_len = log_len;
            self.last_draft_len = draft_len;
            self.last_issue_synced = self.issue.clone();
        }
    }

    pub fn handle_actions(&mut self, actions: Vec<UiAction>, physical: [u32; 2], scale: f32) -> bool {
        let mut changed = false;
        for act in actions {
            match act {
                UiAction::ViewportDrag { delta, .. } => {
                    self.cam_pan[0] -= delta[0] * 0.025;
                    self.cam_pan[1] -= delta[1] * 0.025;
                    changed = true;
                }
                UiAction::ViewportZoom { delta_y, .. } => {
                    self.cam_zoom = (self.cam_zoom * (1.0 - delta_y * 0.0018)).clamp(0.45, 2.2);
                    changed = true;
                }
                UiAction::ViewportClick { local_pos, .. } => {
                    let coords = [local_pos[0] * scale, local_pos[1] * scale];
                    let cam = self.camera(physical);
                    let picked = cam
                        .pick(&self.scene, coords)
                        .and_then(|s| s.object.clone());
                    self.select_object(picked);
                    changed = true;
                }
                UiAction::Click {
                    action: Some(cmd), ..
                } => {
                    if cmd == "mode.2d" {
                        self.set_mode(Mode::Map);
                        changed = true;
                    } else if cmd == "mode.3d" {
                        self.set_mode(Mode::Diorama);
                        changed = true;
                    } else if cmd == "intent.send" {
                        let text = self
                            .ui
                            .state
                            .input_values
                            .get("free_input")
                            .cloned()
                            .unwrap_or_default();
                        if !text.trim().is_empty() {
                            self.submit_free_text(&text);
                            changed = true;
                        }
                    } else if let Some(action_id) = cmd.strip_prefix("backend.action:") {
                        self.submit_entity_action(action_id);
                        changed = true;
                    }
                }
                UiAction::InputSubmit { id, text, .. } if id == "free_input" => {
                    if !text.trim().is_empty() {
                        self.submit_free_text(&text);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }

    pub fn submit_entity_action(&mut self, action_id: &str) {
        let targets = match &self.selected {
            Some(id) => json!([{"kind": "object", "object_id": id}]),
            None => json!([]),
        };
        let input = json!({
            "kind": "action",
            "action_id": action_id,
            "targets": targets,
            "args": {},
        });
        match self.game.send(&self.frame, input) {
            Ok(_) => self.issue = None,
            Err(e) => self.issue = Some(format!("{e:#}")),
        }
        self.sync_ui_bindings();
    }

    pub fn submit_free_text(&mut self, text: &str) {
        let mut input = text_intent(text, None);
        let sel: Vec<String> = self.selected.iter().cloned().collect();
        input["context"]["selected_object_ids"] = json!(sel);
        match self.game.send(&self.frame, input) {
            Ok(_) => {
                self.issue = None;
                self.ui.state.input_values.insert("free_input".into(), String::new());
                self.ui.state.input_cursors.remove("free_input");
                let _ = self.ui.apply_patch(UiPatch::SetText {
                    id: "free_input".into(),
                    text: String::new(),
                });
            }
            Err(e) => self.issue = Some(format!("{e:#}")),
        }
        self.sync_ui_bindings();
    }
}

fn make_log_line(id: String, text: String, color_token: &str) -> UiNode {
    UiNode {
        id,
        kind: NodeKind::RichText,
        style: StylePatch {
            font_size: Some(13.),
            line_height: Some(20.),
            color: Some(rge_ui::ColorSpec::Str(color_token.into())),
            ..Default::default()
        },
        text: Some(text),
        ..Default::default()
    }
}

/// Launch a live native window connecting `rge-ui` directly to an `agf/0.1` HTTP+SSE backend.
pub fn run_live_ui_window(
    ui_path: PathBuf,
    theme_override: Option<PathBuf>,
    project: agf_assets::Project,
    mode: Mode,
    base_url: &str,
    token: &str,
) -> Result<()> {
    let ctrl = LiveUiController::connect(
        &ui_path,
        theme_override.as_deref(),
        project,
        mode,
        base_url,
        token,
    )?;
    let events = EventLoop::new()?;
    let mut app = LiveUiWindowApp {
        ctrl,
        debug: DebugOverlay::default(),
        inspector_open: false,
        fps_smooth: 60.0,
        last_ui_ms: 0.0,
        last_gpu_ms: 0.0,
        frame_history_ms: std::collections::VecDeque::with_capacity(64),
        window: None,
        error: None,
        last_frame: Instant::now(),
        next_redraw_at: Instant::now(),
        dirty: true,
        modifiers: ModifiersState::empty(),
    };
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct LiveNativeWin {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    pointer_logical: [f32; 2],
}

struct LiveUiWindowApp {
    ctrl: LiveUiController,
    debug: DebugOverlay,
    inspector_open: bool,
    fps_smooth: f32,
    last_ui_ms: f32,
    last_gpu_ms: f32,
    frame_history_ms: std::collections::VecDeque<f32>,
    window: Option<LiveNativeWin>,
    error: Option<anyhow::Error>,
    last_frame: Instant,
    next_redraw_at: Instant,
    dirty: bool,
    modifiers: ModifiersState,
}

impl ApplicationHandler for LiveUiWindowApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = self.ctrl.project.config["title"]
            .as_str()
            .unwrap_or("RGE Live");
        let [dw, dh] = self.ctrl.ui.doc.design_size;
        let res = (|| -> Result<LiveNativeWin> {
            crate::app_icon::install_dock_icon();
            let window = Arc::new(
                events.create_window(
                    Window::default_attributes()
                        .with_title(title)
                        .with_inner_size(LogicalSize::new(dw, dh))
                        .with_window_icon(crate::app_icon::window_icon()),
                )?,
            );
            let instance =
                agf_render::instance(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
                    events.owned_display_handle(),
                )));
            let surface = instance.create_surface(window.clone())?;
            let gpu = Graphics::connect(&instance, Some(&surface))?;
            let size = window.inner_size();
            let config = surface
                .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
                .context("no SDR surface configuration")?;
            surface.configure(&gpu.device, &config);
            let renderer = Renderer::with_samples(
                gpu,
                [config.width, config.height],
                Some(config.format),
                4,
            )?;
            window.request_redraw();
            Ok(LiveNativeWin {
                window,
                surface,
                config,
                renderer,
                pointer_logical: [0., 0.],
            })
        })();
        match res {
            Ok(w) => self.window = Some(w),
            Err(e) => {
                self.error = Some(e);
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(win) = self.window.as_mut() else {
            return;
        };
        if win.window.id() != id {
            return;
        }
        let scale = win.window.scale_factor() as f32;
        let physical = [win.config.width, win.config.height];
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let pos = [position.x as f32 / scale, position.y as f32 / scale];
                win.pointer_logical = pos;
                let acts = self.ctrl.ui.handle_event(UiEvent::PointerMove { pos });
                self.ctrl.handle_actions(acts, physical, scale);
                self.dirty = true;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let pos = win.pointer_logical;
                let ev = match state {
                    ElementState::Pressed => UiEvent::PointerDown { pos },
                    ElementState::Released => UiEvent::PointerUp { pos },
                };
                let acts = self.ctrl.ui.handle_event(ev);
                if let Some(rect) = self.ctrl.ui.ime_cursor_rect() {
                    win.window.set_ime_allowed(true);
                    win.window.set_ime_cursor_area(
                        LogicalPosition::new(rect.x, rect.y),
                        LogicalSize::new(rect.w, rect.h),
                    );
                } else {
                    win.window.set_ime_allowed(false);
                }
                self.ctrl.handle_actions(acts, physical, scale);
                self.dirty = true;
                self.next_redraw_at = Instant::now();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => [x * 32., y * 32.],
                    MouseScrollDelta::PixelDelta(p) => [p.x as f32 / scale, p.y as f32 / scale],
                };
                // Zoom camera if hovering over the world viewport; otherwise scroll UI container
                if self.ctrl.ui.state.hovered.as_deref() == Some("world_viewport") {
                    self.ctrl.cam_zoom = (self.ctrl.cam_zoom * (-d[1] * 0.002).exp()).clamp(0.4, 2.5);
                } else {
                    let _ = self.ctrl.ui.handle_event(UiEvent::Wheel {
                        pos: win.pointer_logical,
                        delta: d,
                    });
                }
                self.dirty = true;
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let shift = self.modifiers.shift_key();
                let focused_input = self.ctrl.ui.state.focused.is_some();
                match event.logical_key {
                    Key::Named(NamedKey::F2) => {
                        self.debug = if self.debug.any() {
                            DebugOverlay::default()
                        } else {
                            DebugOverlay::parse("all")
                        };
                    }
                    Key::Named(NamedKey::F3) => {
                        self.inspector_open = !self.inspector_open;
                    }
                    Key::Named(NamedKey::Escape) => {
                        let _ = self.ctrl.ui.handle_event(UiEvent::Escape);
                    }
                    Key::Named(NamedKey::Backspace) if focused_input => {
                        let _ = self.ctrl.ui.handle_event(UiEvent::Backspace);
                    }
                    Key::Named(NamedKey::Delete) if focused_input => {
                        let _ = self.ctrl.ui.handle_event(UiEvent::DeleteForward);
                    }
                    Key::Named(NamedKey::ArrowLeft) if focused_input => {
                        let _ = self
                            .ctrl
                            .ui
                            .handle_event(UiEvent::MoveCursor { delta: -1, select: shift });
                    }
                    Key::Named(NamedKey::ArrowRight) if focused_input => {
                        let _ = self
                            .ctrl
                            .ui
                            .handle_event(UiEvent::MoveCursor { delta: 1, select: shift });
                    }
                    Key::Named(NamedKey::Enter) if focused_input => {
                        let acts = self.ctrl.ui.handle_event(UiEvent::Enter { shift });
                        self.ctrl.handle_actions(acts, physical, scale);
                    }
                    _ => {
                        if let Some(text) = event.text
                            && !text.chars().all(|c| c.is_control())
                        {
                            if focused_input {
                                let _ = self.ctrl.ui.handle_event(UiEvent::TextInput {
                                    text: text.to_string(),
                                });
                            } else {
                                match text.as_str() {
                                    "w" | "W" => self.ctrl.cam_pan[1] -= 0.5,
                                    "s" | "S" => self.ctrl.cam_pan[1] += 0.5,
                                    "a" | "A" => self.ctrl.cam_pan[0] -= 0.5,
                                    "d" | "D" => self.ctrl.cam_pan[0] += 0.5,
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                self.dirty = true;
                self.next_redraw_at = Instant::now();
            }
            WindowEvent::Ime(ime) => {
                let ev = match ime {
                    Ime::Preedit(s, _) => UiEvent::ImePreedit(Some(s)),
                    Ime::Commit(s) => UiEvent::ImeCommit(s),
                    Ime::Disabled => UiEvent::ImePreedit(None),
                    Ime::Enabled => return,
                };
                let _ = self.ctrl.ui.handle_event(ev);
                self.dirty = true;
                self.next_redraw_at = Instant::now();
            }
            WindowEvent::Resized(_) => {
                self.dirty = true;
                self.next_redraw_at = Instant::now();
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().min(0.05);
                self.last_frame = now;
                self.dirty = false;
                self.next_redraw_at = now + Duration::from_millis(16);
                self.ctrl.ui.tick(dt);
                self.ctrl.poll_backend();

                let Some(win) = self.window.as_mut() else {
                    return;
                };
                let size = win.window.inner_size();
                if size.width == 0 || size.height == 0 {
                    return;
                }
                let physical = [size.width, size.height];
                if physical != win.renderer.size {
                    win.config.width = size.width;
                    win.config.height = size.height;
                    win.surface
                        .configure(&win.renderer.gpu.device, &win.config);
                    if let Err(e) = win.renderer.resize(physical) {
                        self.error = Some(e);
                        events.exit();
                        return;
                    }
                }
                let frame = match win.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    wgpu::CurrentSurfaceTexture::Outdated => {
                        win.surface
                            .configure(&win.renderer.gpu.device, &win.config);
                        return;
                    }
                    _ => return,
                };
                let scale = win.window.scale_factor() as f32;
                let logical = [size.width as f32 / scale, size.height as f32 / scale];
                let backend_name = format!("{:?}", win.renderer.gpu.adapter.get_info().backend);
                win.renderer.set_stats_enabled(self.inspector_open);
                let prev_stats = win.renderer.last_frame_stats().clone();
                self.ctrl.update_world_anchor(physical, scale);
                let collect_ui = self.inspector_open || agf_core::perf::is_enabled();
                self.ctrl.ui.collect_stats = collect_ui;
                let t_ui0 = Instant::now();
                let mut display = self.ctrl.ui.render_frame(logical, scale, self.debug);
                if collect_ui {
                    let u = self.ctrl.ui.last_frame_stats();
                    agf_core::perf::record_span_ms("ui.layout", u.layout_ms);
                    agf_core::perf::record_span_ms("ui.paint", u.paint_ms);
                }
                if self.inspector_open {
                    let mut st = prev_stats;
                    let u = self.ctrl.ui.last_frame_stats();
                    st.apply_ui_cpu(
                        u.nodes_total,
                        u.nodes_layout,
                        u.paint_area_px,
                        u.primitives,
                        u.text_cache_hits,
                        u.text_cache_misses,
                    );
                    let metrics = rge_ui::InspectorMetrics {
                        fps: self.fps_smooth,
                        ui_ms: self.last_ui_ms,
                        gpu_ms: self.last_gpu_ms,
                        frame_history_ms: self.frame_history_ms.iter().copied().collect(),
                        backend_name,
                        perf_summary: Some(st.hud_summary()),
                    };
                    self.ctrl.ui.append_inspector_hud(&mut display, &metrics);
                }
                self.last_ui_ms = t_ui0.elapsed().as_secs_f32() * 1000.;

                if let Some((env, clear)) = self.ctrl.environment() {
                    win.renderer.environment = Some(env);
                    win.renderer.clear_rgba = clear;
                }
                win.renderer.camera = Some(self.ctrl.camera(physical));
                let target = frame.texture.create_view(&Default::default());
                let t_gpu0 = Instant::now();
                if let Ok(_ticket) = win.renderer.draw_rge_ui(
                    Some((&self.ctrl.scene, self.ctrl.mode)),
                    &display,
                    &self.ctrl.ui.theme,
                    &self.ctrl.ui.base_dir,
                    &self.ctrl.ui.text,
                    Color::rgba(0.05, 0.06, 0.08, 1.),
                    &HashMap::new(),
                    Some(&target),
                    false,
                ) {
                    let _perf_pres = agf_core::perf::span("present_wait");
                    win.window.pre_present_notify();
                    win.renderer.gpu.queue.present(frame);
                    self.last_gpu_ms = t_gpu0.elapsed().as_secs_f32() * 1000.;
                    let frame_work_ms = now.elapsed().as_secs_f32() * 1000.;
                    if dt > 0.0005 {
                        self.fps_smooth = self.fps_smooth * 0.88 + (1.0 / dt).min(240.0) * 0.12;
                    }
                    if self.frame_history_ms.len() >= 60 {
                        self.frame_history_ms.pop_front();
                    }
                    self.frame_history_ms.push_back(frame_work_ms);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if self.ctrl.poll_backend() {
            self.dirty = true;
        }
        let has_shaders = !self.ctrl.ui.theme.shaders.is_empty();
        if (self.dirty || has_shaders || self.ctrl.ui.state.is_animating())
            && now >= self.next_redraw_at
        {
            if let Some(win) = &self.window {
                win.window.request_redraw();
            }
            self.next_redraw_at = now + Duration::from_millis(16);
        }
        let wake = if self.dirty || has_shaders || self.ctrl.ui.state.is_animating() {
            self.next_redraw_at
        } else {
            now + Duration::from_millis(32)
        };
        events.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        thread,
    };

    struct HallProc {
        child: Child,
        url: String,
        token: String,
    }

    impl HallProc {
        fn start(project: &Path) -> Result<Self> {
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hall_backend.py");
            let token = format!("test-live-ui-{}", uuid::Uuid::new_v4());
            let mut child = Command::new("python3")
                .arg(script)
                .arg("--stop-on-eof")
                .arg("--project")
                .arg(project)
                .env("AGF_BACKEND_TOKEN", &token)
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let mut url = String::new();
            BufReader::new(child.stdout.take().context("no stdout")?).read_line(&mut url)?;
            let url = url.trim().to_owned();
            anyhow::ensure!(url.starts_with("http://127.0.0.1:"), "hall_backend failed: {url}");
            Ok(Self { child, url, token })
        }
    }

    impl Drop for HallProc {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn wait_until(ctrl: &mut LiveUiController, label: &str, pred: impl Fn(&LiveUiController) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            ctrl.poll_backend();
            if pred(ctrl) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "timed out waiting for `{label}` (phase={:?}, rev={:?}, note={}, issue={:?})",
            ctrl.frame.phase, ctrl.frame.revision, ctrl.frame.note, ctrl.issue
        );
    }

    #[test]
    fn live_ui_connects_clicks_3d_door_runs_action_and_sends_chinese_text() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let project_path = root.join("examples/archive-room/project.agf.json");
        let ui_path = root.join("examples/ui-showcase/live_hall.ui.json");
        let server = HallProc::start(&project_path)?;
        let project = agf_assets::Project::load(&project_path)?;

        let mut ctrl = LiveUiController::connect(
            &ui_path,
            None,
            project,
            Mode::Diorama,
            &server.url,
            &server.token,
        )?;
        wait_until(&mut ctrl, "ready with scene", |c| {
            c.frame.phase == Phase::Ready && !c.scene.shapes.is_empty()
        });
        let initial_rev = ctrl.frame.revision.unwrap_or(0);

        // Render declarative UI layout
        let viewport = [1280.0f32, 720.0];
        let physical = [1280u32, 720];
        let _ = ctrl.ui.render_frame(viewport, 1.0, DebugOverlay::default());

        // Project the 3D archive-gate center to screen pixels and click through rge-ui!
        let gate = ctrl
            .scene
            .shapes
            .iter()
            .find(|s| s.object.as_deref() == Some("archive-gate"))
            .context("archive-gate shape missing")?;
        let center_local = glam::vec3(
            (gate.min[0] + gate.max[0]) * 0.5,
            (gate.min[1] + gate.max[1]) * 0.5,
            (gate.min[2] + gate.max[2]) * 0.5,
        );
        let center_world = gate.placement.model.transform_point3(center_local);
        let screen_pos = ctrl.camera(physical).project(center_world.to_array());

        let _ = ctrl.ui.handle_event(UiEvent::PointerDown { pos: screen_pos });
        let click_acts = ctrl.ui.handle_event(UiEvent::PointerUp { pos: screen_pos });
        assert!(
            click_acts
                .iter()
                .any(|a| matches!(a, UiAction::ViewportClick { .. })),
            "expected ViewportClick at {screen_pos:?}, got {click_acts:?}"
        );
        ctrl.handle_actions(click_acts, physical, 1.0);
        assert_eq!(ctrl.selected.as_deref(), Some("archive-gate"));

        // Re-layout so the dynamically generated "打开" button (`dyn_act_0`) has a layout rect, then click it!
        let _ = ctrl.ui.render_frame(viewport, 1.0, DebugOverlay::default());
        let btn_center = ctrl
            .ui
            .last_layout
            .as_ref()
            .unwrap()
            .get("dyn_act_0")
            .context("dynamic action button dyn_act_0 missing")?
            .layout_rect
            .center();
        let _ = ctrl.ui.handle_event(UiEvent::PointerDown { pos: btn_center });
        let btn_acts = ctrl.ui.handle_event(UiEvent::PointerUp { pos: btn_center });
        ctrl.handle_actions(btn_acts, physical, 1.0);

        wait_until(&mut ctrl, "door opened revision advance", |c| {
            c.frame.revision.unwrap_or(0) > initial_rev
                && c.frame.view["entities"]
                    .as_array()
                    .and_then(|arr| arr.iter().find(|e| e["object_id"] == "archive-gate"))
                    .and_then(|e| e["state"].as_str())
                    == Some("open")
        });

        // Submit Chinese free text through `free_input` and verify authoritative log grows
        let log_before = ctrl.frame.view["ui"]["log"].as_array().map_or(0, Vec::len);
        let _ = ctrl.ui.render_frame(viewport, 1.0, DebugOverlay::default());
        let input_center = ctrl
            .ui
            .last_layout
            .as_ref()
            .unwrap()
            .get("free_input")
            .context("free_input missing")?
            .layout_rect
            .center();
        let _ = ctrl.ui.handle_event(UiEvent::PointerDown { pos: input_center });
        let _ = ctrl.ui.handle_event(UiEvent::PointerUp { pos: input_center });
        let _ = ctrl.ui.handle_event(UiEvent::TextInput {
            text: "透过敞开的侧门观察档案室内部".into(),
        });
        let submit_acts = ctrl.ui.handle_event(UiEvent::Enter { shift: false });
        ctrl.handle_actions(submit_acts, physical, 1.0);

        wait_until(&mut ctrl, "authoritative log includes free intent", |c| {
            c.frame.view["ui"]["log"].as_array().map_or(0, Vec::len) > log_before
        });
        assert!(ctrl.issue.is_none(), "unexpected live issue: {:?}", ctrl.issue);
        Ok(())
    }
}
