use agf_client::{Mode, Player, egui, live_hall::LiveHall};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Backend(Child);
impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub struct Door {
    player: LiveHall,
    ctx: egui::Context,
    mode: Mode,
    viewport: [u32; 4],
    widgets: HashMap<String, egui::Pos2>,
    _backend: Backend,
}
impl Door {
    pub fn open(mode: Mode) -> Result<Self> {
        let (player, backend) = Self::session(mode)?;
        Ok(Self {
            player,
            ctx: agf_client::ui_context(),
            mode,
            viewport: [0, 0, 1, 1],
            widgets: HashMap::new(),
            _backend: backend,
        })
    }
    fn session(mode: Mode) -> Result<(LiveHall, Backend)> {
        let token = uuid::Uuid::new_v4().to_string();
        let py = std::env::var_os("AGF_TEST_PYTHON").unwrap_or_else(|| "python3".into());
        let mut backend = Backend(
            Command::new(py)
                .arg("examples/hall_backend.py")
                .arg("--stop-on-eof")
                .env("AGF_BACKEND_TOKEN", &token)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut url = String::new();
        BufReader::new(backend.0.stdout.take().unwrap()).read_line(&mut url)?;
        let project =
            agf_assets::Project::load(std::path::Path::new("examples/content/project.agf.json"))?;
        let player = LiveHall::with_project(project, mode, url.trim(), &token)?;
        Ok((player, backend))
    }
    pub fn inspect(&self) -> Value {
        self.player.inspect()
    }
    pub fn ready(&mut self, rev: u64, deadline: u64) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(deadline);
        loop {
            self.player.refresh();
            let state = self.inspect();
            if self.player.ready_to_capture().map_err(anyhow::Error::msg)?
                && state["semantic"]["revision"]
                    .as_u64()
                    .is_some_and(|n| n >= rev)
            {
                return Ok(());
            }
            ensure!(Instant::now() < end, "READINESS_TIMEOUT");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    pub fn frame(
        &mut self,
        r: &mut agf_render::Renderer,
        events: Vec<egui::Event>,
    ) -> Result<wgpu::SubmissionIndex> {
        let size = r.size;
        self.player.refresh();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0] as f32, size[1] as f32),
            )),
            time: Some(r.frame_id as f64 / 60.),
            events,
            ..Default::default()
        };
        let (out, vp) =
            agf_client::player_frame(&self.ctx, input, &mut self.player, &mut self.mode, size);
        self.viewport = vp;
        self.widgets.clear();
        for item in &out.shapes {
            if let egui::Shape::Text(t) = &item.shape {
                self.widgets
                    .insert(t.galley.text().into(), t.visual_bounding_rect().center());
            }
        }
        r.camera = Some(self.player.camera(self.mode, [vp[2], vp[3]]));
        if let Some((env, clear)) = self.player.environment() {
            r.environment = Some(env);
            r.clear_rgba = clear
        }
        r.draw(
            self.player.scene(),
            self.mode,
            vp,
            true,
            Some((&self.ctx, out)),
            None,
        )
    }
    pub fn input(
        &mut self,
        r: &mut agf_render::Renderer,
        event: &Value,
    ) -> Result<wgpu::SubmissionIndex> {
        self.frame(r, vec![])?;
        let [x, y, w, h] = self.viewport;
        let pos = match event["kind"].as_str() {
            Some("pointer_click") => {
                let p = &event["position"];
                if p["kind"] == "pixel" {
                    egui::pos2(
                        p["x"].as_u64().context("x")? as f32,
                        p["y"].as_u64().context("y")? as f32,
                    )
                } else {
                    let s = self
                        .player
                        .scene()
                        .shapes
                        .iter()
                        .find(|s| s.object.as_deref() == p["object_id"].as_str())
                        .context("unknown object anchor")?;
                    let (lo, hi) = s.placement.proxy.unwrap_or((s.min, s.max));
                    let center = (glam::Vec3::from(lo) + glam::Vec3::from(hi)) * 0.5;
                    let world = s
                        .placement
                        .pick_transform
                        .unwrap_or(s.placement.model)
                        .transform_point3(center);
                    let xy = self
                        .player
                        .camera(self.mode, [w, h])
                        .project(world.to_array());
                    egui::pos2(x as f32 + xy[0], y as f32 + xy[1])
                }
            }
            Some("invoke_action") => {
                let label = self
                    .player
                    .action_label(event["action_id"].as_str().context("action id")?)
                    .context("action is not visible")?;
                *self
                    .widgets
                    .get(label)
                    .context("action button missing from player frame")?
            }
            _ => anyhow::bail!("unsupported graphical input {event}"),
        };
        let mut last = None;
        for pressed in [true, false] {
            let modifiers = egui::Modifiers {
                shift: event["shift"] == true,
                ..Default::default()
            };
            last = Some(self.frame(
                r,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ],
            )?);
        }
        Ok(last.unwrap())
    }
}

pub fn window(width: u32, height: u32, seed: u64) -> Result<()> {
    use std::io::{self, BufRead};
    let (player, _backend) = Door::session(Mode::Map)?;
    let mut host = match agf_client::window_test::TestWindow::open(player, [width, height]) {
        Ok(h) => h,
        Err(e) => {
            super::reply(
                serde_json::json!({"blocked":format!("native window unavailable: {e:#}")}),
            )?;
            return Ok(());
        }
    };
    super::reply(host.environment())?;
    let mut tick = 0;
    for line in io::stdin().lock().lines() {
        let step: Value = serde_json::from_str(&line?)?;
        let inspect = host.step(&step, &mut tick)?;
        super::reply(serde_json::json!({"tick":tick,"seed":seed,"inspect":inspect}))?;
    }
    Ok(())
}
