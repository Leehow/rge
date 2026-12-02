/// GPU ticket hooks and backend helpers for shared machines.
pub use agf_render::{backend_tag, gpu_ticket, normalize_backend_name, planned_backend_tag};
pub mod actions;
pub mod actors;
pub mod asset_lint;
pub mod agent_session;
pub mod app_icon;
pub mod audio;
pub mod blender_export;
pub mod blender_compare;
pub mod bench;
pub mod cache_check;
pub mod capture;
pub mod cinematic;
pub mod creative;
pub mod kit_buildings;
pub mod kit_sheet;
pub mod live;
pub mod live_hall;
pub mod live_ui;
pub mod music;
pub mod outdoor_world;
pub mod perf_bench;
pub mod play;
pub mod resident_session;
pub mod scanned_materials;
pub mod scene_gate;
pub mod tactical;
pub mod tree_sheet;
pub mod tree_species;
pub mod scanned_trees;
pub mod world_assets;
pub mod village_trees;
pub mod composition_gate;
pub mod lighting_lint;
pub mod shot_look;
pub mod compound_build;
pub mod material_family;
pub mod shot_proxy;
pub mod shot_search;
pub mod wildlife;
pub mod world_builder;
mod world_particles;
pub mod world_forest;
pub mod world_gen;
pub mod world_digest;
pub mod world_hot;
pub mod world_scatter;
mod world_wind;
pub mod world_surface;
mod navigation;
pub mod overlay;
pub mod projection;
pub mod snapshot;
pub mod startup;
mod sprite;
pub mod ui;
pub mod ui_host;
pub mod watch;
#[cfg(feature = "window-tests")]
pub mod window_test;
pub use agf_core::{Camera, Mode, Scene, Shape};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result, bail};
pub use egui;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

/// A local presentation source. Adapters own authority and consume high-level input.
pub trait Player {
    fn semantic_state(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
    fn refresh(&mut self) {}
    fn set_render_limits(&mut self, _limits: wgpu::Limits) {}
    fn set_time(&mut self, _ms: f64) {}
    fn set_mode(&mut self, _mode: Mode) {}
    fn ready_to_capture(&self) -> std::result::Result<bool, String> {
        Ok(true)
    }
    fn pose(&self, _mode: Mode) -> Option<agf_core::camera::Pose> {
        None
    }
    fn camera(&self, mode: Mode, size: [u32; 2]) -> Camera {
        self.pose(mode)
            .map(|p| p.camera(mode, size))
            .unwrap_or_else(|| Camera::fit(self.scene().bounds, size, mode))
    }
    fn ui_project(&self) -> Option<&agf_assets::Project> {
        None
    }
    fn environment(&self) -> Option<(agf_render::Environment, [f64; 4])> {
        None
    }
    fn scene(&self) -> &Scene;
    fn panel(&mut self, ui: &mut egui::Ui);
    fn pick(&mut self, target: &Shape);
    fn select(&mut self, target: Option<&Shape>, _shift: bool, _point: Option<[f32; 2]>) {
        if let Some(t) = target {
            self.pick(t)
        }
    }
    fn selected_objects(&self) -> &[String] {
        &[]
    }
    fn overlays(&self, _canvas: &overlay::Canvas) {}
    fn object_label(&self, _id: &str) -> Option<&str> {
        None
    }
}
pub fn run(
    title: &str,
    player: impl Player + 'static,
    mode: Mode,
    probe: Option<PathBuf>,
) -> Result<()> {
    run_at(title, player, mode, probe, None)
}
pub fn run_at(
    title: &str,
    player: impl Player + 'static,
    mode: Mode,
    probe: Option<PathBuf>,
    tick: Option<u64>,
) -> Result<()> {
    run_configured(title, player, mode, probe, tick, 4, false)
}
pub fn run_configured(
    title: &str,
    player: impl Player + 'static,
    mode: Mode,
    probe: Option<PathBuf>,
    tick: Option<u64>,
    samples: u32,
    reference: bool,
) -> Result<()> {
    let events = EventLoop::new()?;
    let mut app = App::new(title, player, mode, probe, tick, samples, reference);
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}
struct App<P> {
    evidence: Option<PathBuf>,
    samples: u32,
    reference: bool,
    start: Instant,
    fixed_time: Option<f32>,
    title: String,
    player: P,
    probe: Option<PathBuf>,
    window: Option<Native>,
    mode: Mode,
    error: Option<anyhow::Error>,
    next_poll: Instant,
}
impl<P> App<P> {
    fn new(
        title: &str,
        player: P,
        mode: Mode,
        probe: Option<PathBuf>,
        tick: Option<u64>,
        samples: u32,
        reference: bool,
    ) -> Self {
        Self {
            evidence: None,
            samples,
            reference,
            start: Instant::now(),
            fixed_time: tick.map(|t| t as f32 / 60.),
            title: title.into(),
            player,
            probe,
            window: None,
            mode,
            error: None,
            next_poll: Instant::now(),
        }
    }
}
#[cfg(target_os = "android")]
pub fn android_window(
    app: winit::platform::android::activity::AndroidApp,
    player: impl Player + 'static,
    mode: Mode,
    proof: PathBuf,
) -> Result<()> {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    let events = EventLoop::builder().with_android_app(app).build()?;
    let mut state = App::new("AGF", player, mode, None, None, 4, false);
    state.evidence = Some(proof);
    events.run_app(&mut state)?;
    state.error.map_or(Ok(()), Err)
}
struct Native {
    last_surface_issue: Option<&'static str>,
    captured_state: Option<String>,
    proof_slot: usize,
    observed_state: Option<String>,
    ui_key: Option<String>,
    scripted_input: bool,
    extra_input: Vec<egui::Event>,
    last_viewport: [u32; 4],
    timings: [f64; 3],
    reference: bool,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    input: egui_winit::State,
    ctx: egui::Context,
}
impl Native {
    fn new(
        events: &ActiveEventLoop,
        title: &str,
        samples: u32,
        reference: bool,
        timing: bool,
    ) -> Result<Self> {
        app_icon::install_dock_icon();
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title(title)
                    .with_inner_size(LogicalSize::new(1080, 700))
                    .with_window_icon(app_icon::window_icon()),
            )?,
        );
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(events.owned_display_handle()),
        ));
        let surface = instance.create_surface(window.clone())?;
        let gpu = if timing {
            Graphics::connect_for_timing(&instance, Some(&surface))?
        } else {
            Graphics::connect(&instance, Some(&surface))?
        };
        let size = window.inner_size();
        let config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .context("no SDR surface configuration")?;
        surface.configure(&gpu.device, &config);
        let renderer = Renderer::with_samples(
            gpu,
            [config.width, config.height],
            Some(config.format),
            samples,
        )?;
        let ctx = ui_context();
        let input = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        Ok(Self {
            last_surface_issue: None,
            captured_state: None,
            proof_slot: 0,
            observed_state: None,
            ui_key: None,
            scripted_input: false,
            extra_input: Vec::new(),
            last_viewport: [0, 0, 1, 1],
            timings: [0.; 3],
            reference,
            window,
            surface,
            config,
            renderer,
            input,
            ctx,
        })
    }
    fn frame(
        &mut self,
        player: &mut impl Player,
        mode: &mut Mode,
        probe: Option<&std::path::Path>,
        evidence: Option<&std::path::Path>,
    ) -> Result<bool> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            self.last_surface_issue = Some("zero-sized window");
            return Ok(false);
        }
        let physical = [size.width, size.height];
        if physical != self.renderer.size {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface
                .configure(&self.renderer.gpu.device, &self.config);
            self.renderer.resize(physical)?;
        }
        let acquire = Instant::now();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Timeout => {
                self.last_surface_issue = Some("surface timed out");
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                self.last_surface_issue = Some("window occluded");
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.last_surface_issue = Some("surface outdated");
                self.surface
                    .configure(&self.renderer.gpu.device, &self.config);
                return Ok(false);
            }
            other => bail!("surface acquisition: {other:?}"),
        };
        self.last_surface_issue = None;
        let logic = Instant::now();
        player.refresh();
        player.set_time(f64::from(self.renderer.time_seconds) * 1000.);
        if let Some(p) = player.ui_project() {
            let key = format!(
                "{}:{}",
                p.lock["content_hash"].as_str().unwrap_or(""),
                p.config["ui"]
            );
            if self.ui_key.as_ref() != Some(&key) {
                configure_ui(&self.ctx, p);
                self.ui_key = Some(key);
            }
        }
        let mut input = self.input.take_egui_input(&self.window);
        if self.scripted_input {
            // Scripted clicks have a fixed event clock. Separately measure actual time to presentation.
            input.time = Some(self.renderer.frame_id as f64 / 60.);
            input.predicted_dt = 1. / 60.;
            input.events.clear();
            input.focused = true;
        }
        input.events.append(&mut self.extra_input);
        let (output, viewport) = player_frame(&self.ctx, input, player, mode, physical);
        self.last_viewport = viewport;
        let proof = evidence.and_then(|dir| {
            let state = player.semantic_state();
            let key = format!("{mode:?}:{physical:?}:{state}");
            // Selection is routed after the side panel. Wait for the first frame
            // whose panel and world have both seen the committed selection.
            if self.observed_state.as_ref() != Some(&key) {
                self.observed_state = Some(key);
                return None;
            }
            if self.captured_state.as_ref() == Some(&key)
                || !player.ready_to_capture().is_ok_and(|r| r)
            {
                return None;
            }
            let scale = self.ctx.pixels_per_point();
            let widgets: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        let name = t.galley.text();
                        let p = t.visual_bounding_rect().center();
                        Some(serde_json::json!({"label":name,"pixel":[p.x*scale,p.y*scale]}))
                    } else {
                        None
                    }
                })
                .collect();
            Some((dir, key, state, widgets))
        });
        self.input
            .handle_platform_output(&self.window, output.platform_output.clone());
        let target = frame.texture.create_view(&Default::default());
        if let Some((env, clear)) = player.environment() {
            self.renderer.environment = Some(env);
            self.renderer.clear_rgba = clear;
        } else {
            self.renderer.environment = None;
        }
        self.renderer.camera = Some(navigation::camera(
            &self.ctx,
            player,
            *mode,
            [viewport[2], viewport[3]],
        ));
        let encode = Instant::now();
        let ticket = self.renderer.draw(
            player.scene(),
            *mode,
            viewport,
            self.reference,
            Some((&self.ctx, output)),
            Some(&target),
        )?;
        let submit = Instant::now();
        self.timings = [
            (logic - acquire).as_secs_f64() * 1000.,
            (encode - logic).as_secs_f64() * 1000.,
            (submit - encode).as_secs_f64() * 1000.,
        ];
        self.window.pre_present_notify();
        self.renderer.gpu.queue.present(frame);
        if let Some((dir, key, state, widgets)) = proof {
            self.renderer.gpu.wait(ticket.clone())?;
            let frame = self.renderer.capture()?;
            let camera = self.renderer.camera.unwrap();
            let objects:Vec<_>=player.scene().shapes.iter().filter_map(|s|{
                let id=s.object.as_ref()?;let (lo,hi)=s.placement.proxy.unwrap_or((s.min,s.max));let center=(glam::Vec3::from(lo)+glam::Vec3::from(hi))*0.5;
                let world=s.placement.pick_transform.unwrap_or(s.placement.model).transform_point3(center);
                let xy=camera.project(world.to_array());
                Some(serde_json::json!({"object_id":id,"pixel":[xy[0]+viewport[0]as f32,xy[1]+viewport[1]as f32]}))
            }).collect();
            let info = self.renderer.gpu.adapter.get_info();
            let profile = if *mode == Mode::Map { "2d" } else { "3d" };
            use sha2::{Digest, Sha256};
            self.proof_slot ^= 1;
            let name = format!("{profile}-{}.png", self.proof_slot);
            let temp = dir.join("capture.tmp");
            frame.save(&temp)?;
            let digest = format!("{:x}", Sha256::digest(std::fs::read(&temp)?));
            std::fs::rename(&temp, dir.join(&name))?;
            let stamp = frame.frame;
            let report = serde_json::json!({"profile":profile,"frame_id":stamp.frame_id,"device_epoch":stamp.device_epoch,
                "target_generation":stamp.target_generation,"pipeline_generation":stamp.pipeline_generation,"gpu_layout_version":agf_render::GPU_LAYOUT_VERSION,
                "image":{"file":name,"sha256":digest},"gpu":info.name,"backend":format!("{:?}",info.backend),
                "size":physical,"viewport":viewport,"samples":self.renderer.samples,"state":state,"objects":objects,"widgets":widgets});
            std::fs::write(dir.join("frame.tmp"), serde_json::to_vec(&report)?)?;
            std::fs::rename(dir.join("frame.tmp"), dir.join("frame.json"))?;
            self.captured_state = Some(key);
        }
        if let Some(path) = probe
            && player.ready_to_capture().map_err(anyhow::Error::msg)?
        {
            let metrics = serde_json::json!({
                "initial_geometry_display_pipeline_cpu_ms":self.renderer.initial_pipeline_time.as_secs_f64()*1000.,
                "first_scene_prepare_upload_cpu_ms":self.renderer.first_scene_upload_time.map(|d| d.as_secs_f64()*1000.),
                "frame_id":self.renderer.frame_id,
                "gpu":self.renderer.gpu.adapter.get_info().name,
                "size":[size.width,size.height], "samples":self.renderer.samples
            });
            eprintln!("AGF_FIRST_READY_PRESENT {metrics}");
            self.renderer.gpu.wait(ticket)?;
            self.renderer.capture()?.save(path)?;
            eprintln!(
                "Presented {}x{} on {:?}",
                size.width,
                size.height,
                self.renderer.gpu.adapter.get_info()
            );
            return Ok(true);
        }
        Ok(false)
    }
}
/// Route native or replayed input through the same player UI, viewport and map picker.
pub fn player_frame(
    ctx: &egui::Context,
    input: egui::RawInput,
    player: &mut impl Player,
    mode: &mut Mode,
    physical: [u32; 2],
) -> (egui::FullOutput, [u32; 4]) {
    let mut viewport = [0, 0, physical[0], physical[1]];
    let output = ctx.run_ui(input, |ui| viewport = layout(ui, player, mode, physical));
    (output, viewport)
}
fn layout(
    ui: &mut egui::Ui,
    player: &mut impl Player,
    mode: &mut Mode,
    physical: [u32; 2],
) -> [u32; 4] {
    egui::Panel::left("player")
        .exact_size((ui.available_width() * 0.28).clamp(115., 320.))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(mode, Mode::Map, "2D");
                ui.selectable_value(mode, Mode::Diorama, "3D");
            });
            player.set_mode(*mode);
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| player.panel(ui));
        });
    let rect = ui.available_rect_before_wrap();
    let scale = ui.ctx().pixels_per_point();
    let x = (rect.left() * scale)
        .round()
        .clamp(0., (physical[0] - 1) as f32) as u32;
    let y = (rect.top() * scale)
        .round()
        .clamp(0., (physical[1] - 1) as f32) as u32;
    let viewport = [x, y, physical[0] - x, physical[1] - y];
    let hit = ui.allocate_rect(rect, egui::Sense::click_and_drag());
    #[cfg(feature = "window-tests")]
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::unique("agf-map-widget"), hit.id));
    if hit.clicked() {
        hit.request_focus();
        #[cfg(feature = "window-tests")]
        ui.ctx().data_mut(|d| {
            d.get_temp_mut_or_default::<(u64, u64)>(egui::Id::unique("agf-map-events"))
                .1 += 1
        });
    }
    navigation::control(ui, &hit, player, *mode, viewport, scale);
    let camera = navigation::camera(ui.ctx(), player, *mode, [viewport[2], viewport[3]]);
    let painter = ui.painter().with_clip_rect(rect);
    let canvas = overlay::Canvas {
        painter: &painter,
        camera,
        origin: [x, y],
        scale,
    };
    player.overlays(&canvas);
    if !player.selected_objects().is_empty() {
        let mut selected_bounds = std::collections::BTreeMap::new();
        for shape in player.scene().shapes.iter() {
            if let Some(id) = shape.object.as_ref()
                && player.selected_objects().contains(id)
                && let Some(rect) = canvas.bounds(shape)
            {
                let region = selected_bounds.entry(id).or_insert(egui::Rect::NOTHING);
                *region = region.union(rect);
            }
        }
        for region in selected_bounds.values() {
            painter.rect_stroke(
                *region,
                2.,
                egui::Stroke::new(2., egui::Color32::from_rgb(255, 205, 82)),
                egui::StrokeKind::Outside,
            );
        }
    }
    if let Some(pos) = hit.hover_pos() {
        let coords = [pos.x * scale - x as f32, pos.y * scale - y as f32];
        let target = camera.pick(player.scene(), coords);
        if let Some(target) = target
            && let Some(id) = target.object.as_deref()
        {
            if let Some(label) = player.object_label(id) {
                hit.clone().on_hover_text(label);
            }
            if !player.selected_objects().iter().any(|v| v == id)
                && let Some(region) = canvas.bounds(target)
            {
                painter.rect_stroke(
                    region,
                    1.,
                    egui::Stroke::new(1., egui::Color32::LIGHT_BLUE),
                    egui::StrokeKind::Outside,
                );
            }
        }
    }
    // Touch release clears hover on Android. Use the completed interaction location for taps.
    if hit.clicked()
        && let Some(pos) = hit.interact_pointer_pos()
    {
        let coords = [pos.x * scale - x as f32, pos.y * scale - y as f32];
        let target = camera.pick(player.scene(), coords).cloned();
        let b = player.scene().bounds;
        let point = camera
            .ground(coords)
            .filter(|p| p[0] >= b[0] && p[1] >= b[1] && p[0] < b[2] && p[1] < b[3]);
        player.select(target.as_ref(), ui.input(|i| i.modifiers.shift), point);
    }
    viewport
}
impl<P: Player> ApplicationHandler for App<P> {
    fn suspended(&mut self, _: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        {
            self.window = None;
        }
    }
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_none() {
            if self.probe.is_some() {
                eprintln!("AGF window probe: creating window and graphics device");
            }
            match Native::new(events, &self.title, self.samples, self.reference, false) {
                Ok(n) => {
                    self.player
                        .set_render_limits(n.renderer.gpu.device.limits());
                    if self.probe.is_some() {
                        eprintln!(
                            "AGF window probe: {:?} surface {:?}, {:?}",
                            n.renderer.gpu.adapter.get_info().backend,
                            n.config.format,
                            n.window.inner_size()
                        );
                    }
                    n.window.request_redraw();
                    self.window = Some(n);
                }
                Err(err) => {
                    self.error = Some(err);
                    events.exit();
                }
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(n) = self.window.as_mut() else {
            return;
        };
        if n.window.id() != id {
            return;
        }
        let response = n.input.on_window_event(&n.window, &event);
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::RedrawRequested => {
                n.renderer.time_seconds = self
                    .fixed_time
                    .unwrap_or_else(|| self.start.elapsed().as_secs_f32());
                match n.frame(
                    &mut self.player,
                    &mut self.mode,
                    self.probe.as_deref(),
                    self.evidence.as_deref(),
                ) {
                    Ok(true) => events.exit(),
                    Ok(false) => {}
                    Err(err) => {
                        self.error = Some(err);
                        events.exit();
                    }
                }
            }
            _ if response.repaint => n.window.request_redraw(),
            _ => {}
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if self.probe.is_some() && now.duration_since(self.start) > Duration::from_secs(30) {
            let hint = self
                .window
                .as_ref()
                .map_or("waiting for native surface", |n| {
                    n.last_surface_issue
                        .unwrap_or("waiting for a ready player frame")
                });
            self.error = Some(anyhow::anyhow!("WINDOW_PROBE_TIMEOUT: {hint}"));
            events.exit();
            return;
        }
        if now >= self.next_poll {
            if let Some(n) = &self.window {
                n.window.request_redraw();
            }
            self.next_poll = now
                + Duration::from_millis(
                    if self
                        .player
                        .scene()
                        .shapes
                        .iter()
                        .any(|s| s.placement.playback.is_some())
                    {
                        16
                    } else {
                        32
                    },
                );
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.next_poll));
    }
}

fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "CJK".into(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../assets/fonts/DroidSansFallbackFull.ttf"
        ))),
    );
    for list in fonts.families.values_mut() {
        list.push("CJK".into())
    }
    fonts
}
pub fn ui_context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx
}
pub fn configure_ui(ctx: &egui::Context, p: &agf_assets::Project) {
    let cfg = &p.config["ui"];
    ctx.set_theme(if cfg["theme"] == "light" {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    ctx.set_zoom_factor(cfg["scale"].as_f64().unwrap_or(1.) as f32);
    let mut f = fonts();
    for id in cfg["font_asset_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter_map(|v| v.as_str())
    {
        if let Some(bytes) = p.fonts.get(id) {
            let key = format!("asset/{id}");
            f.font_data.insert(
                key.clone(),
                Arc::new(egui::FontData::from_owned(bytes.clone())),
            );
            for list in f.families.values_mut() {
                list.insert(0, key.clone());
            }
        }
    }
    ctx.set_fonts(f);
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Board {
        scene: Scene,
        hits: Vec<String>,
        button: egui::Pos2,
        presses: u32,
    }
    impl Player for Board {
        fn scene(&self) -> &Scene {
            &self.scene
        }
        fn panel(&mut self, ui: &mut egui::Ui) {
            let click = ui.button("Inspect");
            self.button = click.rect.center();
            if click.clicked() {
                self.presses += 1;
            }
        }
        fn pick(&mut self, shape: &Shape) {
            self.hits.push(shape.object.clone().unwrap());
        }
    }
    fn frame(
        ctx: &egui::Context,
        board: &mut Board,
        mode: &mut Mode,
        events: Vec<egui::Event>,
    ) -> [u32; 4] {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let mut viewport = [0; 4];
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ui| {
                viewport = layout(ui, board, mode, [640, 480]);
            },
        );
        output.textures_delta.clear();
        viewport
    }
    fn click(ctx: &egui::Context, board: &mut Board, mode: &mut Mode, pos: egui::Pos2) {
        for pressed in [true, false] {
            frame(
                ctx,
                board,
                mode,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    #[test]
    fn player_panel_consumes_click_and_both_projections_pick_same_object() {
        let mut board = Board {
            scene: Scene {
                visibility: None,
                bounds: [0., 0., 8., 8.],
                shapes: Arc::from([Shape {
                    placement: Default::default(),
                    min: [3., 0., 3.],
                    max: [5., 1., 5.],
                    color: [1.; 4],
                    object: Some("door".into()),
                    cell: None,
                }]),
            },
            hits: vec![],
            button: egui::Pos2::ZERO,
            presses: 0,
        };
        let ctx = egui::Context::default();
        let mut mode = Mode::Map;
        frame(&ctx, &mut board, &mut mode, vec![]);
        let button = board.button;
        click(&ctx, &mut board, &mut mode, button);
        assert_eq!(board.presses, 1);
        assert!(board.hits.is_empty());
        for projection in [Mode::Map, Mode::Diorama] {
            mode = projection;
            let [x, y, w, h] = frame(&ctx, &mut board, &mut mode, vec![]);
            click(
                &ctx,
                &mut board,
                &mut mode,
                egui::pos2((x + w / 2) as f32, (y + h / 2) as f32),
            );
        }
        assert_eq!(board.hits, ["door", "door"]);
    }
}
