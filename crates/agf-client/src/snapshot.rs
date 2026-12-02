use crate::projection::project;
use crate::{Player, Scene, Shape, egui, projection};
use agf_assets::Project;
use agf_core::{Mode, replay::Replica};
use agf_protocol::Envelope;
use anyhow::{Context, Result};
use std::collections::VecDeque;
pub struct SnapshotPlayer {
    audio: crate::audio::Audio,
    pub watch: Option<crate::watch::Watch>,
    pub content_generation: u64,
    render_limits: Option<wgpu::Limits>,
    pub(crate) scene: Scene,
    pub(crate) replica: Replica,
    selected: Vec<String>,
    updates: VecDeque<Envelope>,
    started: std::time::Instant,
    pub(crate) project: Project,
    time_ms: f64,
    next_frame: f64,
    mode: Mode,
    issue: Option<String>,
}
impl SnapshotPlayer {
    pub fn load(
        project_data: Project,
        mode: Mode,
        snapshot: Option<&std::path::Path>,
    ) -> Result<Self> {
        let envelope = snapshot
            .map(|path| Envelope::decode(&std::fs::read_to_string(path)?))
            .transpose()?;
        Self::create(project_data, mode, envelope)
    }
    pub fn reload(&mut self, next: Result<Project, String>) -> Result<()> {
        let candidate = next.map_err(anyhow::Error::msg).and_then(|p| {
            let (scene, next) = project(&p, self.replica.view(), self.mode, self.time_ms)?;
            if let Some(limits) = &self.render_limits {
                agf_render::validate_scene_upload(&scene, limits)?;
            }
            Ok((p, scene, next))
        });
        match candidate {
            Ok((p, scene, next)) => {
                self.project = p;
                self.selected.retain(|id| {
                    scene
                        .shapes
                        .iter()
                        .any(|shape| shape.object.as_ref() == Some(id))
                });
                self.scene = scene;
                self.next_frame = next;
                self.content_generation += 1;
                self.issue = None;
                Ok(())
            }
            Err(e) => {
                self.issue = Some(format!("ASSET_RELOAD_FAILED · {e:#}"));
                Err(e)
            }
        }
    }
    fn frame(&self, mode: Mode) -> Result<(Scene, f64)> {
        projection::with_cues(
            &self.project,
            self.replica.view(),
            mode,
            self.time_ms,
            self.replica.transient.active.iter(),
            self.started.elapsed().as_millis() as u64,
        )
    }
    pub fn from_snapshot(project: Project, mode: Mode, envelope: Envelope) -> Result<Self> {
        Self::create(project, mode, Some(envelope))
    }
    fn create(project_data: Project, mode: Mode, snapshot: Option<Envelope>) -> Result<Self> {
        let mut replica = Replica::default();
        let mut updates = VecDeque::new();
        if let Some(envelope) = snapshot {
            anyhow::ensure!(
                envelope.kind == "view.snapshot",
                "expected a snapshot envelope"
            );
            replica.apply(envelope)?;
        } else {
            updates = include_str!("../../../examples/happy-path.trace.jsonl")
                .lines()
                .map(Envelope::decode)
                .collect::<Result<_>>()?;
            while !replica.ready {
                replica.apply(
                    updates
                        .pop_front()
                        .context("trace ended before synchronization")?,
                )?;
            }
        }
        let (scene, next_frame) = project(&project_data, replica.view(), mode, 0.)?;
        Ok(Self {
            audio: Default::default(),
            watch: None,
            content_generation: 1,
            render_limits: None,
            scene,
            next_frame,
            time_ms: 0.,
            replica,
            selected: vec![],
            started: std::time::Instant::now(),
            updates,
            project: project_data,
            mode,
            issue: None,
        })
    }
}
impl Player for SnapshotPlayer {
    fn set_render_limits(&mut self, limits: wgpu::Limits) {
        self.render_limits = Some(limits);
    }
    fn ready_to_capture(&self) -> std::result::Result<bool, String> {
        self.issue.as_ref().map_or(Ok(true), |e| Err(e.clone()))
    }
    fn semantic_state(&self) -> serde_json::Value {
        let mut s = self.replica.inspect();
        s["content_hash"] = self.project.lock["content_hash"].clone();
        s["content_generation"] = serde_json::json!(self.content_generation);
        s["semantic"]["selection"] = serde_json::json!(self.selected);
        s
    }
    fn refresh(&mut self) {
        self.audio.update(
            self.replica.transient.active.iter(),
            &self.project.sounds,
            self.started.elapsed().as_millis() as u64,
        );
        if let Some(next) = self.watch.as_ref().and_then(|w| w.poll()) {
            let _ = self.reload(next);
        }
    }
    fn set_time(&mut self, ms: f64) {
        let update = ms < self.time_ms || ms >= self.next_frame;
        self.time_ms = ms;
        if update {
            match self.frame(self.mode) {
                Ok((scene, next)) => {
                    self.selected.retain(|id| {
                        scene
                            .shapes
                            .iter()
                            .any(|shape| shape.object.as_ref() == Some(id))
                    });
                    self.scene = scene;
                    self.next_frame = next;
                }
                Err(e) => self.issue = Some(e.to_string()),
            }
        }
    }
    fn overlays(&self, canvas: &crate::overlay::Canvas) {
        canvas.draw(
            self.replica.view(),
            self.replica.transient.active.iter(),
            self.started.elapsed().as_millis() as u64,
        );
    }
    fn pose(&self, mode: Mode) -> Option<agf_core::camera::Pose> {
        projection::pose(&self.project, self.replica.view(), mode, None).map(|p| {
            projection::focus(
                p,
                self.replica.view(),
                self.replica.transient.active.iter(),
                self.started.elapsed().as_millis() as u64,
            )
        })
    }

    fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode {
            self.mode = mode;
            match self.frame(mode) {
                Ok((scene, next)) => {
                    self.selected.retain(|id| {
                        scene
                            .shapes
                            .iter()
                            .any(|shape| shape.object.as_ref() == Some(id))
                    });
                    self.scene = scene;
                    self.next_frame = next;
                }
                Err(e) => {
                    self.issue = Some(e.to_string());
                    self.scene = Scene::empty();
                }
            }
        }
    }
    fn ui_project(&self) -> Option<&agf_assets::Project> {
        Some(&self.project)
    }
    fn environment(&self) -> Option<(agf_render::Environment, [f64; 4])> {
        projection::environment(&self.project, self.replica.view())
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn panel(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.project.config["title"].as_str().unwrap());
        if ui
            .add_enabled(
                !self.updates.is_empty() && self.issue.is_none(),
                egui::Button::new("回放下一条消息"),
            )
            .clicked()
            && let Some(event) = self.updates.pop_front()
        {
            match self
                .replica
                .apply_at(event, self.started.elapsed().as_millis() as u64)
                .and_then(|()| self.frame(self.mode))
            {
                Ok((scene, next)) => {
                    self.selected.retain(|id| {
                        scene
                            .shapes
                            .iter()
                            .any(|shape| shape.object.as_ref() == Some(id))
                    });
                    self.scene = scene;
                    self.next_frame = next;
                }
                Err(err) => self.issue = Some(err.to_string()),
            }
        }
        ui.label(format!(
            "消息 {} · 视图版本 {}",
            self.replica.seq,
            self.replica.revision.unwrap_or(0)
        ));
        if let Some(issue) = &self.issue {
            ui.label(issue);
        }
        for draft in self.replica.transient.drafts.values() {
            ui.label(&draft.text);
        }
        self.audio.panel(ui);
        let view = self.replica.view();
        crate::actions::details(ui, view);
        if let Some(log) = view["ui"]["log"].as_array() {
            for msg in log {
                if let Some(text) = msg["text"].as_str() {
                    ui.label(text);
                }
            }
        }
        if let Some(id) = self.selected.last()
            && let Some(obj) = view["entities"]
                .as_array()
                .and_then(|l| l.iter().find(|o| o["object_id"] == *id))
        {
            ui.separator();
            ui.strong(obj["label"].as_str().unwrap_or(id));
            ui.label(obj["state"].as_str().unwrap_or(""));
        }
    }
    fn pick(&mut self, target: &Shape) {
        self.select(Some(target), false, None);
    }
    fn select(&mut self, target: Option<&Shape>, shift: bool, _point: Option<[f32; 2]>) {
        crate::actions::select_object(&mut self.selected, target, shift);
    }
    fn selected_objects(&self) -> &[String] {
        &self.selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_rejects_reload_before_player_commits_its_generation() -> Result<()> {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/archive-room");
        let file = root.join("project.agf.json");
        let mut player = SnapshotPlayer::load(
            Project::load(&file)?,
            Mode::Diorama,
            Some(&root.join("initial-view.json")),
        )?;
        let before = player.scene.shapes.clone();
        player.set_render_limits(wgpu::Limits {
            max_texture_dimension_2d: 1,
            ..Default::default()
        });
        let err = player
            .reload(Ok(Project::load(&file)?))
            .expect_err("asset exceeds injected device budget");
        assert!(err.to_string().contains("ASSET_GPU_LIMIT"));
        assert!(player.ready_to_capture().is_err());
        assert_eq!(player.content_generation, 1);
        assert!(std::sync::Arc::ptr_eq(&before, &player.scene.shapes));
        player.set_render_limits(wgpu::Limits::default());
        player.reload(Ok(Project::load(&file)?))?;
        assert_eq!(player.content_generation, 2);
        assert_eq!(player.ready_to_capture(), Ok(true));
        Ok(())
    }
    #[test]
    fn rejected_reload_keeps_scene_and_valid_repair_commits_once() -> Result<()> {
        let scratch = tempfile::tempdir()?;
        let root = scratch.path();
        agf_assets::project::initialize(root)?;
        let cfg = root.join("project.agf.json");
        let p = Project::load(&cfg)?;
        let watcher = crate::watch::Watch::start(&cfg, &p)?;
        let mut hall = SnapshotPlayer::load(p, Mode::Map, Some(&root.join("initial-view.json")))?;
        hall.watch = Some(watcher);
        let old = hall.scene.shapes.clone();
        let scene = root.join("hall.scene.json");
        let original = std::fs::read(&scene)?;
        std::fs::write(&scene, b"{invalid")?;
        fn await_state(
            h: &mut SnapshotPlayer,
            done: impl Fn(&SnapshotPlayer) -> bool,
        ) -> Result<()> {
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(6);
            loop {
                h.refresh();
                if done(h) {
                    return Ok(());
                }
                anyhow::ensure!(std::time::Instant::now() < limit, "reload timeout");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        await_state(&mut hall, |h| {
            h.issue
                .as_ref()
                .is_some_and(|e| e.starts_with("ASSET_RELOAD_FAILED"))
        })?;
        assert!(
            hall.ready_to_capture()
                .unwrap_err()
                .contains("ASSET_RELOAD_FAILED")
        );
        assert_eq!(hall.content_generation, 1);
        assert!(std::sync::Arc::ptr_eq(&old, &hall.scene.shapes));
        let mut valid: serde_json::Value = serde_json::from_slice(&original)?;
        valid["bounds"]["max_u"] = serde_json::json!(14);
        std::fs::write(&scene, serde_json::to_vec(&valid)?)?;
        await_state(&mut hall, |h| h.content_generation == 2)?;
        assert_eq!(hall.scene.bounds[2], 14.);
        assert_eq!(hall.ready_to_capture(), Ok(true));
        assert_eq!(hall.semantic_state()["content_generation"], 2);
        assert!(hall.issue.is_none());
        assert_eq!(hall.replica.revision, Some(0));
        Ok(())
    }
}
