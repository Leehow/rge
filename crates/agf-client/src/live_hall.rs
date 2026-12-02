use crate::{
    Player, Scene, Shape, egui,
    live::{Frame, LiveGame, Phase, text_intent},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub struct LiveHall {
    last_input: Option<Value>,
    audio: crate::audio::Audio,
    pub watch: Option<crate::watch::Watch>,
    candidate: Option<(LiveGame, agf_assets::Project)>,
    backend_url: String,
    backend_token: String,

    game: LiveGame,
    frame: Frame,
    project: agf_assets::Project,
    mode: agf_core::Mode,
    time_ms: f64,
    next_frame: f64,
    scene: Scene,
    selected: Option<String>,
    selection: Vec<String>,
    point: Option<[f32; 2]>,
    draft: String,
    composing: bool,
    issue: Option<String>,
    projection_error: Option<String>,
    reload_error: Option<String>,
    content_generation: u64,
    render_limits: Option<wgpu::Limits>,
    started: Instant,
}
impl LiveHall {
    #[cfg(test)]
    pub fn new(base: &str, token: &str) -> Result<Self> {
        Self::with_project(
            agf_assets::Project::demo()?,
            agf_core::Mode::Map,
            base,
            token,
        )
    }
    pub fn with_project(
        data: agf_assets::Project,
        mode: agf_core::Mode,
        base: &str,
        token: &str,
    ) -> Result<Self> {
        let project = &data.config;
        let lock = &data.lock;
        let game = LiveGame::connect(
            base,
            token,
            project["project_id"]
                .as_str()
                .context("missing hall project id")?,
            lock["content_hash"]
                .as_str()
                .context("missing hall content hash")?,
            &["text_intent", "stream_text"],
        )?;
        let frame = Frame::default();
        Ok(Self {
            last_input: None,
            audio: Default::default(),
            watch: None,
            candidate: None,
            backend_url: base.into(),
            backend_token: token.into(),
            game,
            frame,
            project: data,
            mode,
            scene: Scene::empty(),
            time_ms: 0.,
            next_frame: f64::INFINITY,
            selected: None,
            selection: vec![],
            point: None,
            draft: String::new(),
            composing: false,
            issue: None,
            projection_error: None,
            reload_error: None,
            content_generation: 1,
            render_limits: None,
            started: Instant::now(),
        })
    }
    fn rebuild(&mut self) {
        self.next_frame = f64::INFINITY;
        if self.frame.view.is_null() {
            self.scene = Scene::empty();
            self.selection.clear();
            self.selected = None;
            self.projection_error = None;
            return;
        }
        match crate::projection::with_cues(
            &self.project,
            &self.frame.view,
            self.mode,
            self.time_ms,
            self.frame.cues.iter(),
            self.frame.clock_origin.elapsed().as_millis() as u64,
        ) {
            Ok((scene, next)) => {
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|id| !scene.shapes.iter().any(|s| s.object.as_ref() == Some(id)))
                {
                    self.selected = None
                }
                self.selection
                    .retain(|id| scene.shapes.iter().any(|s| s.object.as_ref() == Some(id)));
                self.selected = self.selection.last().cloned();
                self.scene = scene;
                self.next_frame = next;
                self.projection_error = None;
            }
            Err(e) => {
                self.scene = Scene::empty();
                self.selection.clear();
                self.selected = None;
                self.projection_error = Some(e.to_string());
            }
        }
    }
    pub fn inspect(&self) -> Value {
        let entities: serde_json::Map<_, _> = self.frame.view["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e["object_id"].as_str()?.to_owned(), e.clone())))
            .collect();
        let targets: Vec<_> = self
            .last_input
            .as_ref()
            .and_then(|v| v["targets"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v["object_id"].as_str())
            .collect();
        serde_json::json!({"content_generation":self.content_generation,"content_hash":self.project.lock["content_hash"],"semantic":{"seq":self.frame.seq,"revision":self.frame.revision,"ready":self.frame.phase==Phase::Ready,"selection":self.selection,"entities_by_object":entities},
            "input":{"last_command_target_ids":targets,"last_intent_text":self.last_input.as_ref().and_then(|v|v["text"].as_str())}})
    }
    pub fn action_label(&self, id: &str) -> Option<&str> {
        let entities = self.frame.view["entities"].as_array()?;
        entities
            .iter()
            .filter(|e| e["object_id"].as_str() == self.selected.as_deref())
            .flat_map(|e| e["actions"].as_array().into_iter().flatten())
            .chain(
                self.frame.view["ui"]["actions"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .find(|a| a["action_id"] == id)?["label"]
            .as_str()
    }
    fn validate_reload(&self, next: &agf_assets::Project, view: &Value) -> Result<()> {
        let (scene, _) = crate::projection::project(next, view, self.mode, self.time_ms)?;
        if let Some(limits) = &self.render_limits {
            agf_render::validate_scene_upload(&scene, limits)?;
        }
        Ok(())
    }
    fn intent(&self) -> Value {
        let mut input = text_intent(&self.draft, None);
        input["context"]["selected_object_ids"] = serde_json::json!(self.selection);
        if let Some([u, v]) = self.point {
            input["context"]["point"] = serde_json::json!({"scene_id":self.frame.view["scene_id"],"position":{"u":u,"v":v,"h":0}})
        }
        input
    }
    fn send(&mut self, input: Value) -> bool {
        match self.game.send(&self.frame, input.clone()) {
            Ok(_) => {
                self.last_input = Some(input);
                self.issue = None;
                true
            }
            Err(e) => {
                self.issue = Some(e.to_string());
                false
            }
        }
    }
}
impl Player for LiveHall {
    fn set_render_limits(&mut self, limits: wgpu::Limits) {
        self.render_limits = Some(limits);
    }
    fn semantic_state(&self) -> Value {
        self.inspect()
    }
    fn refresh(&mut self) {
        if let Some(update) = self.watch.as_ref().and_then(|w| w.poll()) {
            self.candidate = None;
            match update.map_err(anyhow::Error::msg).and_then(|p| {
                if !self.frame.view.is_null() {
                    self.validate_reload(&p, &self.frame.view)?;
                }
                if p.lock["content_hash"] == self.project.lock["content_hash"] {
                    self.project = p;
                    self.content_generation += 1;
                    self.rebuild();
                    self.reload_error = None;
                } else {
                    let game = LiveGame::connect(
                        &self.backend_url,
                        &self.backend_token,
                        p.config["project_id"].as_str().unwrap(),
                        p.lock["content_hash"].as_str().unwrap(),
                        &["text_intent", "stream_text"],
                    )?;
                    self.candidate = Some((game, p));
                }
                Ok(())
            }) {
                Ok(()) => {}
                Err(e) => self.reload_error = Some(format!("ASSET_RELOAD_FAILED · {e:#}")),
            }
        }
        if let Some((game, p)) = &self.candidate {
            let candidate = game.frame();
            if candidate.phase == Phase::Ready {
                if let Err(error) = self.validate_reload(p, &candidate.view) {
                    self.reload_error = Some(format!("ASSET_RELOAD_FAILED · {error:#}"));
                    self.candidate = None;
                } else if self.frame.commands.iter().all(|c| {
                    matches!(
                        c.status.as_str(),
                        "succeeded" | "rejected" | "cancelled" | "failed"
                    )
                }) {
                    let (game, p) = self.candidate.take().unwrap();
                    self.game = game;
                    self.project = p;
                    self.content_generation += 1;
                    self.reload_error = None;
                }
            } else if matches!(candidate.phase, Phase::Failed | Phase::Closed) {
                self.reload_error = Some(format!("ASSET_RELOAD_FAILED · {}", candidate.note));
                self.candidate = None;
            }
        }

        let next = self.game.frame();
        let changed = !Arc::ptr_eq(&next.view, &self.frame.view)
            || !next.cues.iter().map(|c| &c.payload["event_id"]).eq(self
                .frame
                .cues
                .iter()
                .map(|c| &c.payload["event_id"]));
        if self.frame.view["scene_id"] != next.view["scene_id"] {
            self.point = None;
            self.selection.clear();
            self.selected = None;
        }
        self.audio.update(
            next.cues.iter(),
            &self.project.sounds,
            next.clock_origin.elapsed().as_millis() as u64,
        );
        self.frame = next;
        if changed {
            self.rebuild()
        }
    }
    fn set_time(&mut self, ms: f64) {
        let update = ms < self.time_ms || ms >= self.next_frame;
        self.time_ms = ms;
        if update {
            self.rebuild()
        }
    }
    fn ready_to_capture(&self) -> std::result::Result<bool, String> {
        if self.candidate.is_some() {
            return Ok(false);
        }
        if let Some(e) = self
            .reload_error
            .as_ref()
            .or(self.projection_error.as_ref())
        {
            return Err(e.clone());
        }
        if matches!(self.frame.phase, Phase::Failed | Phase::Closed) {
            return Err(self.frame.note.clone());
        }
        if self.started.elapsed() > Duration::from_secs(30) && self.frame.phase != Phase::Ready {
            return Err("等待联机同步超时".into());
        }
        Ok(self.frame.phase == Phase::Ready)
    }
    fn set_mode(&mut self, mode: agf_core::Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.rebuild();
        }
    }
    fn overlays(&self, canvas: &crate::overlay::Canvas) {
        canvas.draw(
            &self.frame.view,
            self.frame.cues.iter(),
            self.frame.clock_origin.elapsed().as_millis() as u64,
        );
    }
    fn pose(&self, mode: agf_core::Mode) -> Option<agf_core::camera::Pose> {
        crate::projection::pose(&self.project, &self.frame.view, mode, None).map(|p| {
            crate::projection::focus(
                p,
                &self.frame.view,
                self.frame.cues.iter(),
                self.frame.clock_origin.elapsed().as_millis() as u64,
            )
        })
    }
    fn ui_project(&self) -> Option<&agf_assets::Project> {
        Some(&self.project)
    }
    fn environment(&self) -> Option<(agf_render::Environment, [f64; 4])> {
        crate::projection::environment(&self.project, &self.frame.view)
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn panel(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.project.config["title"].as_str().unwrap());
        let state = match self.frame.phase {
            Phase::Connecting => "正在连接",
            Phase::Synchronizing => "正在同步",
            Phase::Ready => "已连接",
            Phase::Reconnecting => "正在恢复连接",
            Phase::Failed => "连接失败",
            Phase::Closed => "会话已结束",
        };
        ui.label(format!(
            "{state} · 视图 {}",
            self.frame
                .revision
                .map_or_else(|| "—".into(), |r| r.to_string())
        ));
        for text in [
            self.projection_error.as_deref(),
            self.reload_error.as_deref(),
            self.issue.as_deref(),
            Some(self.frame.note.as_str()),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        {
            ui.label(text);
        }
        let view = self.frame.view.clone();
        if let Some(log) = view["ui"]["log"].as_array() {
            for msg in log {
                if let Some(text) = msg["text"].as_str() {
                    ui.label(text);
                }
            }
        }
        for draft in &self.frame.drafts {
            ui.label(draft);
        }
        let enabled = self.frame.phase == Phase::Ready
            && view["ui"]["input_enabled"] == true
            && self.projection_error.is_none();
        if let Some(id) = self.selected.clone()
            && let Some(obj) = view["entities"].as_array().and_then(|items| {
                items
                    .iter()
                    .find(|o| o["object_id"] == id && o["pickable"] == true)
            })
        {
            ui.separator();
            ui.strong(obj["label"].as_str().unwrap_or(&id));
            if let Some(actions) = obj["actions"].as_array() {
                for a in actions {
                    let target = crate::actions::targets(
                        a["target_kind"].as_str().unwrap_or_default(),
                        Some(&id),
                        &self.selection,
                        self.point,
                        &view["scene_id"],
                    );
                    let command = ui
                        .push_id((&id, a["action_id"].as_str()), |ui| {
                            crate::actions::action(ui, a, target, enabled)
                        })
                        .inner;
                    if let Some(command) = command {
                        self.send(command);
                    }
                }
            }
        }
        self.audio.panel(ui);
        crate::actions::details(ui, &view);
        if self.selection.len() > 1 {
            ui.label(format!("已选择 {} 个对象", self.selection.len()));
        }
        if let Some([u, v]) = self.point {
            ui.label(format!("地图位置 ({u:.2}, {v:.2})"));
        }
        for a in view["ui"]["actions"].as_array().into_iter().flatten() {
            let target = crate::actions::targets(
                a["target_kind"].as_str().unwrap_or_default(),
                self.selected.as_deref(),
                &self.selection,
                self.point,
                &view["scene_id"],
            );
            let cmd = ui
                .push_id(("global", a["action_id"].as_str()), |ui| {
                    crate::actions::action(ui, a, target, enabled)
                })
                .inner;
            if let Some(cmd) = cmd {
                self.send(cmd);
            }
        }
        if self.frame.text_enabled {
            ui.separator();
            ui.label("自由行动");
            let id = egui::Id::unique("intent-draft");
            let focused = ui.memory(|m| m.has_focus(id));
            let mut ime_frame = false;
            if focused {
                ui.input(|i| {
                    for event in &i.events {
                        match event {
                            egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                                self.composing = !text.is_empty();
                                ime_frame = true;
                            }
                            egui::Event::Ime(egui::ImeEvent::Commit(_)) => {
                                self.composing = false;
                                ime_frame = true;
                            }
                            _ => {}
                        }
                    }
                });
            } else {
                self.composing = false;
            }
            let enter = focused
                && !ime_frame
                && !self.composing
                && ui.input_mut(|i| {
                    !i.modifiers.any() && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                });
            let input = ui.add(
                egui::TextEdit::multiline(&mut self.draft)
                    .id(id)
                    .desired_rows(2)
                    .char_limit(16384)
                    .return_key(egui::KeyboardShortcut::new(
                        egui::Modifiers::SHIFT,
                        egui::Key::Enter,
                    )),
            );
            let can_send = enabled && !self.draft.is_empty() && !self.composing;
            let click = ui
                .add_enabled(can_send, egui::Button::new("发送"))
                .clicked();
            if (click || enter) && can_send && self.send(self.intent()) {
                self.draft.clear();
                input.request_focus();
            }
        }
        for c in self.frame.commands.iter().rev().take(4) {
            ui.label(&c.message);
            if c.status == "unknown"
                && ui
                    .add_enabled(enabled, egui::Button::new("查询结果"))
                    .clicked()
                && let Err(err) = self.game.query(&c.id)
            {
                self.issue = Some(err.to_string());
            }
        }
    }
    fn pick(&mut self, target: &Shape) {
        self.select(Some(target), false, None)
    }
    fn select(&mut self, target: Option<&Shape>, shift: bool, point: Option<[f32; 2]>) {
        crate::actions::select_object(&mut self.selection, target, shift);
        self.point = if target.and_then(|s| s.object.as_ref()).is_some() {
            None
        } else {
            point
        };
        self.selected = self.selection.last().cloned();
    }
    fn selected_objects(&self) -> &[String] {
        &self.selection
    }
    fn object_label(&self, id: &str) -> Option<&str> {
        self.frame.view["entities"]
            .as_array()?
            .iter()
            .find(|e| e["object_id"] == id)?["label"]
            .as_str()
    }
}

#[cfg(test)]
#[path = "live_hall_tests.rs"]
mod tests;
