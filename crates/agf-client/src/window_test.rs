//! Development runner for normalized input at a real presentation surface.
//! winit handles redrawing in its normal synchronous OS event callback.
use super::*;
use anyhow::{Context, ensure};
use egui::{Event, Id, Key, Modifiers};
use serde_json::{Value, json};
use winit::{
    dpi::PhysicalSize,
    platform::pump_events::{EventLoopExtPumpEvents, PumpStatus},
};

pub struct TestWindow {
    app: App<live_hall::LiveHall>,
    events: EventLoop<()>,
}
impl TestWindow {
    pub fn open(player: live_hall::LiveHall, size: [u32; 2]) -> Result<Self> {
        let mut host = Self {
            app: App::new("AGF · 输入验收", player, Mode::Map, None, Some(0), 1, true),
            events: EventLoop::new()?,
        };
        let deadline = Instant::now() + Duration::from_secs(12);
        while host.app.window.is_none() {
            host.pump(deadline)?;
        }
        let n = host.app.window.as_mut().unwrap();
        n.scripted_input = true;
        let _ = n
            .window
            .request_inner_size(PhysicalSize::new(size[0], size[1]));
        // Physical test pixels use the scale specified by the frozen suite.
        loop {
            host.frame(Vec::new(), deadline)?;
            let n = host.app.window.as_mut().unwrap();
            n.ctx.set_zoom_factor(1. / n.window.scale_factor() as f32);
            if n.renderer.size == size && (n.ctx.pixels_per_point() - 1.).abs() < 0.001 {
                break;
            }
        }
        Ok(host)
    }
    fn pump(&mut self, deadline: Instant) -> Result<()> {
        ensure!(
            Instant::now() < deadline,
            "window presentation deadline exceeded"
        );
        let status = self
            .events
            .pump_app_events(Some(Duration::from_millis(5)), &mut self.app);
        if let Some(e) = self.app.error.take() {
            return Err(e);
        }
        ensure!(!matches!(status, PumpStatus::Exit(_)), "window closed");
        Ok(())
    }
    fn frame(&mut self, events: Vec<Event>, deadline: Instant) -> Result<()> {
        let n = self
            .app
            .window
            .as_mut()
            .context("native surface unavailable")?;
        let old = n.renderer.frame_id;
        n.extra_input.extend(events);
        n.window.request_redraw();
        while self
            .app
            .window
            .as_ref()
            .is_some_and(|n| n.renderer.frame_id == old)
        {
            self.pump(deadline)?;
        }
        self.app.window.as_ref().context("surface lost")?;
        Ok(())
    }
    pub fn environment(&self) -> Value {
        let n = self.app.window.as_ref().unwrap();
        let info = n.renderer.gpu.adapter.get_info();
        let driver = format!("{} {}", info.driver, info.driver_info)
            .trim()
            .to_owned();
        json!({"gpu":info.name,"backend":format!("{:?}",info.backend).to_lowercase(),"driver":if driver.is_empty(){None}else{Some(&driver)},
            "driver_unavailable_reason":driver.is_empty().then_some("adapter returned empty driver fields"),
            "available_capabilities":["cpu_core","window","gpu_render","input_router","capture_rgba8"]})
    }
    pub fn step(&mut self, step: &Value, tick: &mut u64) -> Result<Value> {
        let deadline =
            Instant::now() + Duration::from_millis(step["deadline_ms"].as_u64().unwrap_or(10000));
        match step["op"].as_str() {
            Some("await") if step["barrier"]["kind"] == "scene_ready" => {
                while !self
                    .app
                    .player
                    .ready_to_capture()
                    .map_err(anyhow::Error::msg)?
                {
                    self.frame(Vec::new(), deadline)?;
                }
                self.frame(Vec::new(), deadline)?;
            }
            Some("input") => {
                let event = &step["event"];
                match event["kind"].as_str() {
                    Some("focus_control") => {
                        let ctx = &self.app.window.as_ref().unwrap().ctx;
                        let id = match event["control_id"].as_str() {
                            Some("intent_input") => Id::unique("intent-draft"),
                            Some("map_view") => ctx
                                .data_mut(|d| d.get_temp::<Id>(Id::unique("agf-map-widget")))
                                .context("map widget missing")?,
                            _ => anyhow::bail!("unknown focus control"),
                        };
                        ctx.memory_mut(|m| m.request_focus(id));
                        self.frame(Vec::new(), deadline)?;
                    }
                    Some("text_commit") => self.frame(
                        vec![Event::Text(event["text"].as_str().context("text")?.into())],
                        deadline,
                    )?,
                    Some("key") => {
                        let key = match event["key"].as_str() {
                            Some("Enter") => Key::Enter,
                            Some("Escape") => Key::Escape,
                            Some("W") => Key::W,
                            _ => anyhow::bail!("unknown key"),
                        };
                        let modifiers = Modifiers {
                            shift: event["shift"].as_bool().unwrap_or(false),
                            ..Default::default()
                        };
                        for pressed in [true, false] {
                            self.frame(
                                vec![
                                    Event::ModifiersChanged(modifiers),
                                    Event::Key {
                                        key,
                                        physical_key: Some(key),
                                        pressed,
                                        repeat: false,
                                        modifiers,
                                    },
                                ],
                                deadline,
                            )?;
                        }
                    }
                    _ => anyhow::bail!("unsupported window input"),
                }
            }
            Some("advance_ticks") => {
                for _ in 0..step["count"].as_u64().context("tick count")? {
                    *tick += 1;
                    self.app.fixed_time = Some(*tick as f32 / 60.);
                    self.frame(Vec::new(), deadline)?;
                }
            }
            _ => anyhow::bail!("unsupported window step"),
        }
        let n = self.app.window.as_ref().context("window lost")?;
        let mut state = self.app.player.inspect();
        let (keys, clicks) = n
            .ctx
            .data_mut(|d| d.get_temp::<(u64, u64)>(Id::unique("agf-map-events")))
            .unwrap_or_default();
        let focus = navigation::current(&n.ctx, &self.app.player, self.app.mode)
            .map(|p| [p.focus.u, p.focus.v, p.focus.h]);
        let map_id = n
            .ctx
            .data_mut(|d| d.get_temp::<Id>(Id::unique("agf-map-widget")));
        let focused = n.ctx.memory(|m| m.focused());
        let label = if focused == Some(Id::unique("intent-draft")) {
            Some("intent_input")
        } else if focused.is_some() && focused == map_id {
            Some("map_view")
        } else {
            None
        };
        state["input"]["focus_control"] = json!(label);
        state["input"]["map_camera_focus"] = json!(focus);
        state["input"]["map_key_count"] = json!(keys);
        state["input"]["map_click_count"] = json!(clicks);
        state["render"] = json!({"last_frame_id":n.renderer.frame_id,"physical_size":n.renderer.size,"pixels_per_point":n.ctx.pixels_per_point()});
        Ok(state)
    }
}

/// Move a real player window across the available monitors. All positions, scale
/// factors and backing sizes are read from winit and the configured GPU surface.
pub fn display_lifecycle(
    project: &std::path::Path,
    snapshot: &std::path::Path,
    out: &std::path::Path,
) -> Result<()> {
    use winit::dpi::{LogicalSize, PhysicalPosition};

    let mut events = EventLoop::new()?;
    let player = crate::snapshot::SnapshotPlayer::load(
        agf_assets::Project::load(project)?,
        Mode::Map,
        Some(snapshot),
    )?;
    let mut app = App::new(
        "AGF · 显示器验收",
        player,
        Mode::Map,
        None,
        Some(0),
        4,
        false,
    );
    let mut await_window = |app: &mut App<crate::snapshot::SnapshotPlayer>,
                            label: &str,
                            ready: &dyn Fn(&Native) -> bool|
     -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(n) = &app.window {
                if ready(n) {
                    return Ok(());
                }
                n.window.request_redraw();
            }
            ensure!(
                Instant::now() < deadline,
                "native display transition timed out: {label}"
            );
            let status = events.pump_app_events(Some(Duration::from_millis(8)), app);
            if let Some(error) = app.error.take() {
                return Err(error);
            }
            ensure!(
                !matches!(status, PumpStatus::Exit(_)),
                "player closed during {label}"
            );
        }
    };
    std::fs::create_dir(out)?;
    await_window(&mut app, "initial frame", &|n| n.renderer.frame_id > 0)?;
    let window = app.window.as_ref().unwrap().window.clone();
    let displays: Vec<_> = window.available_monitors().collect();
    ensure!(
        !displays.is_empty(),
        "no monitor available for display qualification"
    );
    let mut observed = Vec::new();
    for (index, display) in displays.iter().enumerate() {
        let pos = display.position();
        let size = display.size();
        window.set_outer_position(PhysicalPosition::new(
            pos.x + (size.width / 5) as i32,
            pos.y + (size.height / 5) as i32,
        ));
        await_window(&mut app, "monitor move", &|n| {
            n.window.current_monitor().as_ref() == Some(display)
        })?;
        for (width, height) in [(540., 380.), (720., 460.)] {
            let desired = LogicalSize::new(width, height);
            let scale = window.scale_factor();
            let wanted: PhysicalSize<u32> = desired.to_physical(scale);
            let old = app.window.as_ref().unwrap().renderer.frame_id;
            let _ = window.request_inner_size(desired);
            await_window(&mut app, "resize and next frame", &|n| {
                n.renderer.frame_id > old
                    && n.window.inner_size() == wanted
                    && n.renderer.size == [wanted.width, wanted.height]
                    && (f64::from(n.ctx.pixels_per_point()) - scale).abs() < 0.001
            })?;
            let n = app.window.as_ref().unwrap();
            let image = n.renderer.capture()?;
            let path = format!("display-{index}-{}x{}.png", wanted.width, wanted.height);
            image.save(&out.join(&path))?;
            observed.push(json!({"monitor":display.name(),"position":[pos.x,pos.y],"scale":scale,
                "logical":[width,height],"physical":image.size,"ui_scale":n.ctx.pixels_per_point(),
                "viewport":n.last_viewport,"frame_id":image.frame.frame_id,"target_generation":image.frame.target_generation,"image":path}));
        }
    }
    let before = app.window.as_ref().unwrap().renderer.frame_id;
    window.set_minimized(true);
    await_window(&mut app, "minimize", &|n| {
        n.window.is_minimized() == Some(true)
    })?;
    window.set_minimized(false);
    await_window(&mut app, "restore", &|n| {
        n.window.is_minimized() == Some(false) && n.renderer.frame_id > before
    })?;
    let n = app.window.as_ref().unwrap();
    let restored = n.renderer.capture()?;
    restored.save(&out.join("restored.png"))?;
    let record = json!({"displays":observed,"minimized_then_restored":true,"restored_frame":restored.frame.frame_id,
        "restored_size":restored.size,"backend":format!("{:?}",n.renderer.gpu.adapter.get_info().backend),
        "gpu":n.renderer.gpu.adapter.get_info().name});
    std::fs::write(out.join("report.json"), serde_json::to_vec_pretty(&record)?)?;
    Ok(())
}
