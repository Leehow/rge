//! `agf play`: the native window. Loading screen while the world builds on a worker thread,
//! pipeline/asset warm-up across every camera mode, then the live loop. Window events become
//! [`RawInput`] and go through the same session path as replays and tests.
use super::bench::Bench;
use super::config::QualityPreset;
use super::session::Session;
use super::Options;
use agf_core::play::input::RawInput;
use agf_core::{Mode, Scene};
use agf_render::{AutoExposure, Graphics, Renderer, Temporal, TemporalBackend};
use anyhow::{Context, Result};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::PhysicalKey,
    window::{CursorGrabMode, Window, WindowId},
};

enum Phase {
    Loading { rx: mpsc::Receiver<Result<Session>>, status: Arc<std::sync::Mutex<String>>, started: Instant },
    Running(Box<Session>),
    Failed,
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    egui: egui_winit::State,
    ctx: egui::Context,
}

/// Controls card (also printed to the terminal at start).
pub const CONTROLS: &[&str] = &[
    "移动: W A S D / 方向键（相对镜头方向）",
    "慢跑是默认速度；按住 Shift 奔跑；按住 Ctrl 慢走",
    "转视角: 先点击画面锁定鼠标，然后移动鼠标；Esc 释放鼠标",
    "缩放: 鼠标滚轮 / 触控板双指",
    "跳跃: 空格    攻击: 鼠标左键（动作片段到位后生效）",
    "C: 切换 主角镜头 / 龙追随 / 龙环绕（看龙飞到云上）",
    "V: 电影预设镜头    T: 切换时段（含星夜）    [ / ]: 调节时间    Y: 切换四季（春/夏/秋/冬）",
    "F3: 画质    M: 静音    R: 回到起点    F1: 操作说明    F2: 帧时间曲线    F4: 输入调试",
    "F10 或关闭窗口: 退出",
];

struct DebugInfo {
    focused: bool,
    grabbed: bool,
    last_mouse: [f32; 2],
    ime: bool,
}

pub struct PlayApp {
    opts: Options,
    gfx: Option<Gfx>,
    phase: Phase,
    error: Option<anyhow::Error>,
    last: Instant,
    grabbed: bool,
    applied_quality: Option<usize>,
    base_clouds: Option<agf_render::CloudLayer>,
    bench: Option<Bench>,
    pub report: Option<serde_json::Value>,
    fps: f32,
    focused: bool,
    last_mouse: [f32; 2],
    refresh_hz: f32,
    log: Option<super::session_log::SessionLog>,
    log_tick: Instant,
    log_mode: String,
    /// Per-frame log: (frame interval ms, sim + present ms, encode ms), written on exit.
    frame_log: Vec<[f32; 3]>,
    last_sim_ms: f64,
    audio: Box<dyn super::audio_hook::PlayAudio>,
    audio_muted: bool,
    pointer: [f32; 2],
    #[cfg(feature = "script")]
    script: Option<super::script_bridge::ScriptBridge>,
}

/// While an interactive `agf play` runs, `logs/play.active.d/<pid>` exists so the shared
/// build/GPU scripts pause new jobs; removed on exit and on panic (drop). A SIGINT kill skips
/// drops, so the scripts also check that the pid is alive.
struct PlayGuard(Option<std::path::PathBuf>);
impl PlayGuard {
    fn new() -> Self {
        let dir = std::env::var_os("AGF_PLAY_ACTIVE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("../rge-support/logs/play.active.d"));
        if !dir.is_dir() {
            return Self(None);
        }
        let f = dir.join(std::process::id().to_string());
        Self(std::fs::write(&f, b"").ok().map(|_| f))
    }
}
impl Drop for PlayGuard {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            let _ = std::fs::remove_file(f);
        }
    }
}

pub fn run(opts: Options) -> Result<Option<serde_json::Value>> {
    if cfg!(debug_assertions) {
        eprintln!("\n!!! agf play: DEBUG BUILD. Frame times are not representative; build with --release. !!!\n");
    }
    // Only an interactive session (no --replay/--bench/--soak/--window-replay) pauses the shared
    // build/GPU queues; automated runs must never stall the farm.
    let _guard = if opts.bench_mode.is_none() { PlayGuard::new() } else { PlayGuard(None) };
    eprintln!("agf play: 操作说明 / controls:");
    for l in CONTROLS {
        eprintln!("  {l}");
    }
    let events = EventLoop::new()?;
    let status = Arc::new(std::sync::Mutex::new("starting".to_string()));
    let (tx, rx) = mpsc::channel();
    {
        let (cfg, dir, world) = (opts.cfg.clone(), opts.play_dir.clone(), opts.world.clone());
        let status = Arc::clone(&status);
        std::thread::Builder::new()
            .name("agf-play-load".into())
            .spawn(move || {
                let progress = |m: &str| {
                    eprintln!("agf play: {m}");
                    *status.lock().unwrap_or_else(|e| e.into_inner()) = m.to_string();
                };
                let _ = tx.send(Session::load(cfg, &dir, world.as_deref(), &progress));
            })?;
    }
    let bench = opts.bench_mode.clone().map(|m| Bench::new(m, &opts)).transpose()?;
    let mut app = PlayApp {
        opts,
        gfx: None,
        phase: Phase::Loading { rx, status, started: Instant::now() },
        error: None,
        last: Instant::now(),
        grabbed: false,
        applied_quality: None,
        base_clouds: None,
        bench,
        report: None,
        fps: 60.0,
        focused: false,
        last_mouse: [0.0; 2],
        refresh_hz: 0.0,
        log: None,
        log_tick: Instant::now(),
        log_mode: String::new(),
        frame_log: Vec::new(),
        last_sim_ms: 0.0,
        audio: Box::new(super::audio_hook::NoAudio::default()),
        audio_muted: false,
        pointer: [0.0, 0.0],
        #[cfg(feature = "script")]
        script: None,
    };
    app.log = super::session_log::SessionLog::open();
    if let Some(l) = &mut app.log {
        l.line(&format!("launch args={:?} release={} window_replay={}", app.opts.args, !cfg!(debug_assertions), app.opts.window_replay));
    }
    events.run_app(&mut app)?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(app.report),
    }
}

impl Gfx {
    fn new(events: &ActiveEventLoop, opts: &Options) -> Result<Self> {
        crate::app_icon::install_dock_icon();
        let w = &opts.cfg.window;
        let size = opts.size.unwrap_or(w.size);
        let window = Arc::new(events.create_window(
            Window::default_attributes().with_title(&w.title).with_inner_size(PhysicalSize::new(size[0], size[1])).with_window_icon(crate::app_icon::window_icon()).with_active(true),
        )?);
        // Game controls read physical keys; keep the IME (Chinese pinyin) out of the window so
        // WASD never goes into a composition, and take keyboard focus from the terminal.
        window.set_ime_allowed(false);
        window.focus_window();
        let hz = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(0.0, |v| v as f32 / 1000.0);
        eprintln!("agf play: window {:?}, scale {}, display refresh {hz} Hz, focus requested, IME off", window.inner_size(), window.scale_factor());
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(events.owned_display_handle())));
        let surface = instance.create_surface(window.clone())?;
        // Timestamp queries feed the benchmark's GPU timings (cheap when not read).
        let gpu = Graphics::connect_for_timing(&instance, Some(&surface)).or_else(|_| Graphics::connect(&instance, Some(&surface)))?;
        let phys = window.inner_size();
        let mut config = surface.get_default_config(&gpu.adapter, phys.width.max(1), phys.height.max(1)).context("no SDR surface configuration")?;
        let vsync = opts.vsync.unwrap_or(w.vsync);
        config.present_mode = if vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        surface.configure(&gpu.device, &config);
        let samples = opts.cfg.quality.presets.get(&opts.quality_name()).map_or(4, |q| q.samples);
        let renderer = Renderer::with_samples(gpu, [config.width, config.height], Some(config.format), samples)?;
        let ctx = crate::ui_context();
        let egui = egui_winit::State::new(ctx.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), window.theme(), None);
        eprintln!("agf play: present mode {:?}", config.present_mode);
        Ok(Self { window, surface, config, renderer, egui, ctx })
    }
    fn resize_if_needed(&mut self) -> bool {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return false;
        }
        if [size.width, size.height] != self.renderer.size {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.renderer.gpu.device, &self.config);
            if let Err(e) = self.renderer.resize([size.width, size.height]) {
                eprintln!("agf play: resize failed: {e:#}");
                return false;
            }
        }
        true
    }
    fn acquire(&mut self) -> Result<Option<wgpu::SurfaceTexture>> {
        Ok(match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => None,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.renderer.gpu.device, &self.config);
                None
            }
            other => anyhow::bail!("surface acquisition: {other:?}"),
        })
    }
}

fn key_name(k: &PhysicalKey) -> Option<String> {
    match k {
        PhysicalKey::Code(c) => Some(format!("{c:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Apply a quality preset to the renderer and the world's cloud layer.
pub fn apply_quality(renderer: &mut Renderer, s: &mut Session, q: &QualityPreset, base_clouds: &agf_render::CloudLayer) -> Vec<String> {
    let mut notes = Vec::new();
    let mut t = Temporal::default();
    if q.temporal != "off" {
        t.enabled = true;
        t.backend = TemporalBackend::parse(&q.temporal).unwrap_or(TemporalBackend::Wgsl);
    }
    t.render_scale = q.render_scale;
    if !t.enabled && q.render_scale < 1.0 {
        notes.push("render_scale < 1 needs a temporal backend; ignored with temporal off".into());
    }
    renderer.set_temporal(t);
    renderer.reset_temporal_history();
    let mut gi = s.bundle.gi.clone();
    if q.gi == "off" {
        gi.enabled = false;
    }
    renderer.set_gi(gi);
    let shadow_desc = s.bundle.desc.render.as_ref().and_then(|r| r.shadows.as_ref());
    renderer.set_soft_shadows(crate::world_builder::soft_shadows_from_desc(shadow_desc));
    crate::world_builder::apply_shadow_realism_overrides(
        shadow_desc,
        &mut s.bundle.world.lighting_ext.atmosphere.realism,
    );
    let mut c = *base_clouds;
    c.enabled = c.enabled && q.clouds;
    if let Some(v) = q.cloud_march_steps {
        c.march_steps = v;
    }
    if let Some(v) = q.cloud_light_steps {
        c.light_steps = v;
    }
    if let Some(v) = q.cloud_march_scale {
        c.march_scale = v;
    }
    if let Some(v) = q.cloud_shadows {
        c.shadows = v;
    }
    s.bundle.world.clouds = c;
    if q.samples != renderer.samples {
        notes.push(format!("samples {} applies at start-up only (running with {})", q.samples, renderer.samples));
    }
    if q.shadow_cascades != 4 {
        notes.push("shadow_cascades not_enforced (renderer fits 4 outdoors)".into());
    }
    if q.max_texture_px.is_some() {
        notes.push("max_texture_px not_enforced".into());
    }
    notes
}

/// Renderer setup shared by the window and the headless replay: exposure, quality preset and a
/// warm-up draw from every camera mode (pipelines compile, meshes/textures upload). Returns
/// the world's own cloud layer (presets modify a copy) and the warm-up time.
pub fn prepare_renderer(r: &mut Renderer, s: &mut Session, opts: &Options) -> Result<(agf_render::CloudLayer, f64)> {
    for d in &s.diagnostics {
        eprintln!("agf play: {d}");
    }
    eprintln!("agf play: collision {}", s.collision_report);
    let base_clouds = s.bundle.world.clouds;
    r.set_auto_exposure(auto_exposure(s));
    r.set_smaa(crate::shot_look::smaa_preset(
        s.bundle.desc.render.as_ref().and_then(|r| r.smaa.as_deref()),
    )?);
    r.set_upscale(crate::shot_look::upscale_config(
        s.bundle.desc.render.as_ref().and_then(|r| r.upscale.as_ref()),
    )?);
    let order = s.cfg.quality_order();
    let q = opts.quality.clone().unwrap_or_else(|| s.cfg.quality.default.clone());
    s.quality = order.iter().position(|n| *n == q).with_context(|| format!("unknown quality preset `{q}`"))?;
    let mut preset = s.cfg.quality.presets[&order[s.quality]].clone();
    if let Some(rs) = opts.render_scale {
        preset.render_scale = rs;
    }
    for n in apply_quality(r, s, &preset, &base_clouds) {
        eprintln!("agf play: quality: {n}");
    }
    let t0 = Instant::now();
    let size = r.size;
    let full = [0, 0, size[0], size[1]];
    s.aspect = size[0] as f32 / size[1].max(1) as f32;
    let modes: Vec<_> = std::iter::once(super::session::CamMode::Player)
        .chain((0..s.cfg.camera_modes.follow.len()).map(super::session::CamMode::Follow))
        .chain((0..s.cfg.camera_modes.cinematic.len()).map(super::session::CamMode::Cinematic))
        .collect();
    for m in modes {
        s.mode = m;
        let (eye, _, _) = s.camera();
        s.bundle.world.update_lod(eye);
        crate::scene_gate::apply_world(r, &s.bundle.world);
        r.camera = Some(s.pose().camera(Mode::Diorama, size));
        for _ in 0..2 {
            r.draw(&s.bundle.world.scene, Mode::Diorama, full, false, None, None)?;
        }
    }
    s.mode = super::session::CamMode::Player;
    let (eye, _, _) = s.camera();
    s.bundle.world.update_lod(eye);
    let ticket = r.draw(&s.bundle.world.scene, Mode::Diorama, full, false, None, None)?;
    r.gpu.wait(ticket)?;
    r.reset_temporal_history();
    let warm_ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!("agf play: warm-up {warm_ms:.0} ms (pipelines + uploads for all camera modes)");
    Ok((base_clouds, warm_ms))
}

/// Draw one frame of the session into the renderer (surface optional).
pub fn draw_session(r: &mut Renderer, s: &mut Session, ui: Option<(&egui::Context, egui::FullOutput)>, target: Option<&wgpu::TextureView>) -> Result<wgpu::SubmissionIndex> {
    let size = r.size;
    let full = [0, 0, size[0], size[1]];
    prepare_frame(r, s);
    r.draw(&s.bundle.world.scene, Mode::Diorama, full, false, ui, target)
}

fn auto_exposure(s: &Session) -> AutoExposure {
    let mut a = AutoExposure::default();
    if let Some(e) = s.bundle.desc.render.as_ref().and_then(|r| r.auto_exposure.as_ref()) {
        a.enabled = e.enabled;
        let set = |d: &mut f32, v: Option<f64>| {
            if let Some(v) = v {
                *d = v as f32;
            }
        };
        set(&mut a.key, e.key);
        set(&mut a.min_ev, e.min_ev);
        set(&mut a.max_ev, e.max_ev);
        set(&mut a.speed_up, e.speed_up);
        set(&mut a.speed_down, e.speed_down);
        set(&mut a.low_fraction, e.low_fraction);
        set(&mut a.high_fraction, e.high_fraction);
    }
    a
}

fn prepare_frame(r: &mut Renderer, s: &mut Session) {
    let size = r.size;
    s.aspect = size[0] as f32 / size[1].max(1) as f32;
    let render_t = s.render_t();
    r.time_seconds = render_t;
    crate::scene_gate::apply_world(r, &s.bundle.world);
    let dof = match s.mode {
        super::session::CamMode::Player => None,
        _ => {
            let name = s.mode_label();
            let n = name.split_once(':').map_or("", |x| x.1);
            s.cameras
                .iter()
                .find(|c| c.name == n)
                .and_then(|c| c.at_time(&s.bundle.world, render_t, s.aspect).dof)
        }
    };
    r.set_depth_of_field(dof.unwrap_or_default());
    r.camera = Some(s.pose().camera(Mode::Diorama, size));
}

/// Draw the actual post-replay Play session without creating a window or HUD.
pub(super) fn capture_final(
    s: &mut Session,
    opts: &Options,
    size: [u32; 2],
    dir: &std::path::Path,
) -> Result<serde_json::Value> {
    anyhow::ensure!(size[0] > 0 && size[1] > 0, "capture size must be nonzero");
    let quality = opts.quality_name();
    let mut preset = s
        .cfg
        .quality
        .presets
        .get(&quality)
        .cloned()
        .with_context(|| format!("unknown quality preset `{quality}`"))?;
    if let Some(scale) = opts.render_scale {
        preset.render_scale = scale;
    }
    let (adapter, mut r) =
        crate::startup::join_renderer(crate::startup::spawn_renderer(size, preset.samples))?;
    let mut exposure = auto_exposure(s);
    // The replay advances simulation only; there are no preceding rendered exposure frames.
    exposure.instant = true;
    r.set_auto_exposure(exposure);
    r.set_smaa(crate::shot_look::smaa_preset(
        s.bundle.desc.render.as_ref().and_then(|r| r.smaa.as_deref()),
    )?);
    r.set_upscale(crate::shot_look::upscale_config(
        s.bundle.desc.render.as_ref().and_then(|r| r.upscale.as_ref()),
    )?);
    let clouds = s.bundle.world.clouds;
    for note in apply_quality(&mut r, s, &preset, &clouds) {
        eprintln!("agf play: quality: {note}");
    }
    let ticket = draw_session(&mut r, s, None, None)?;
    r.gpu.wait(ticket)?;

    std::fs::create_dir_all(dir)?;
    const IMAGE: &str = "final.jpg";
    crate::scene_gate::save_jpeg_quality(&r, &dir.join(IMAGE), 88)?;
    Ok(serde_json::json!({
        "image": IMAGE,
        "size": size,
        "quality": quality,
        "samples": r.samples,
        "render_size": r.render_size(),
        "temporal": preset.temporal,
        "adapter": {"name": adapter.name, "backend": format!("{:?}", adapter.backend), "driver": adapter.driver_info},
        "tick": s.sim.tick,
        "world_t": s.world_t(),
    }))
}

impl PlayApp {
    fn ui(&mut self, raw: egui::RawInput) -> egui::FullOutput {
        let gfx = self.gfx.as_ref().unwrap();
        let phase = &self.phase;
        let bench = self.bench.as_ref().map(|b| b.label());
        let graph: Vec<f32> = self.frame_log.iter().rev().take(360).map(|r| r[0]).collect::<Vec<_>>().into_iter().rev().collect();
        // Frame-time percentiles over the last ~2 s (an average fps hides hitches).
        let recent: Vec<f32> = {
            let mut v: Vec<f32> = graph.iter().rev().take(120).copied().collect();
            v.sort_by(f32::total_cmp);
            v
        };
        let q = |p: f32| recent.get(((recent.len().max(1) - 1) as f32 * p) as usize).copied().unwrap_or(0.0);
        let (p50, p99, worst) = (q(0.5), q(0.99), q(1.0));
        let hz = self.refresh_hz;
        let dbg = DebugInfo { focused: self.focused, grabbed: self.grabbed, last_mouse: self.last_mouse, ime: false };
        let stats_summary = gfx.renderer.last_frame_stats().hud_summary();
        gfx.ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            let shadow = |t: String, c: egui::Color32| egui::RichText::new(t).color(c).background_color(egui::Color32::from_black_alpha(140));
            match phase {
                Phase::Loading { status, started, .. } => {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.3);
                            ui.heading("城堡与龙 · 载入中");
                            ui.label(status.lock().map(|s| s.clone()).unwrap_or_default());
                            ui.label(format!("{:.0} s", started.elapsed().as_secs_f32()));
                            ui.spinner();
                            ui.add_space(20.0);
                            for l in CONTROLS {
                                ui.label(*l);
                            }
                        });
                    });
                }
                Phase::Running(s) => {
                    egui::Area::new(egui::Id::unique("agf-play-hud")).anchor(egui::Align2::LEFT_TOP, [28.0, 28.0]).show(&ctx, |ui| {
                        let dragon = s.dragon_state().map(|(st, u)| format!("  龙: {st} {:.0}%", u * 100.0)).unwrap_or_default();
                        let season = format!("  季节: {}", s.bundle.world.season.current_season().label_zh());
                        let c = if p99 > 33.4 { egui::Color32::from_rgb(255, 120, 100) } else { egui::Color32::WHITE };
                        ui.label(shadow(format!("帧时间 p50 {p50:.1} ms · p99 {p99:.1} · 最差 {worst:.1}  (显示器 {hz:.0} Hz)"), c));
                        let clock = crate::outdoor_world::TimeOfDay::format_clock(s.bundle.world.hour);
                        ui.label(shadow(
                            format!(
                                "镜头: {}  画质: {}  时段: {} {}{season}{dragon}",
                                s.mode_label(),
                                s.quality_name(),
                                s.bundle.world.time_of_day.label_zh(),
                                clock
                            ),
                            egui::Color32::WHITE,
                        ));
                        if let Some(b) = &bench {
                            ui.label(shadow(b.clone(), egui::Color32::YELLOW));
                        }
                        if !s.script_ui.data.is_empty() {
                            let summary: Vec<String> = s
                                .script_ui
                                .data
                                .iter()
                                .take(4)
                                .map(|(k, v)| format!("{k}={v}"))
                                .collect();
                            ui.label(
                                egui::RichText::new(format!("脚本: {}", summary.join("  ")))
                                    .color(egui::Color32::LIGHT_BLUE)
                                    .background_color(egui::Color32::from_black_alpha(120)),
                            );
                        }
                    });
                    if bench.is_some() {
                        egui::Area::new(egui::Id::unique("agf-play-replay-banner")).anchor(egui::Align2::CENTER_CENTER, [0.0, -120.0]).show(&ctx, |ui| {
                            ui.label(egui::RichText::new("自动回放中——按任意键/点击接管").size(40.0).color(egui::Color32::YELLOW).background_color(egui::Color32::from_black_alpha(170)));
                        });
                    }
                    if !s.show_help && s.script_ui.toasts.is_empty() {
                        egui::Area::new(egui::Id::unique("agf-play-hint")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -28.0]).show(&ctx, |ui| {
                            let hint = if dbg.grabbed { "WASD 移动 · Shift 跑 · 鼠标转视角 · C 龙镜头 · Y 四季 · F1 操作说明 · Esc 释放鼠标" } else { "点击画面锁定鼠标以转动视角 · WASD 移动 · Y 切换四季 · F1 操作说明" };
                            ui.label(shadow(hint.into(), egui::Color32::from_gray(230)));
                        });
                    }
                    if !s.script_ui.toasts.is_empty() {
                        egui::Area::new(egui::Id::unique("agf-play-script-toasts"))
                            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -24.0])
                            .show(&ctx, |ui| {
                                for (text, _) in &s.script_ui.toasts {
                                    ui.label(
                                        egui::RichText::new(text)
                                            .color(egui::Color32::WHITE)
                                            .background_color(egui::Color32::from_black_alpha(170)),
                                    );
                                }
                            });
                    }
                    if cfg!(debug_assertions) {
                        egui::Area::new(egui::Id::unique("agf-play-debug-build")).anchor(egui::Align2::CENTER_TOP, [0.0, 10.0]).show(&ctx, |ui| {
                            ui.label(egui::RichText::new("DEBUG BUILD — use cargo run --release").color(egui::Color32::RED).size(22.0));
                        });
                    }
                    if s.show_stats {
                        egui::Area::new(egui::Id::unique("agf-play-graph")).anchor(egui::Align2::LEFT_BOTTOM, [28.0, -28.0]).show(&ctx, |ui| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(360.0, 90.0), egui::Sense::hover());
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, 2.0, egui::Color32::from_black_alpha(150));
                            let y = |ms: f32| rect.bottom() - (ms / 50.0).min(1.0) * rect.height();
                            for (ms, c) in [(16.7, egui::Color32::GREEN), (33.3, egui::Color32::YELLOW)] {
                                p.hline(rect.x_range(), y(ms), egui::Stroke::new(1.0, c));
                            }
                            let n = graph.len().max(1) as f32;
                            for (i, ms) in graph.iter().enumerate() {
                                let x = rect.left() + i as f32 / n * rect.width();
                                let c = if *ms > 33.3 { egui::Color32::RED } else if *ms > 16.7 { egui::Color32::YELLOW } else { egui::Color32::LIGHT_GREEN };
                                p.vline(x, y(*ms)..=rect.bottom(), egui::Stroke::new(1.0, c));
                            }
                            p.text(rect.left_top() + egui::vec2(4.0, 2.0), egui::Align2::LEFT_TOP, "帧时间 ms（绿线 16.7，黄线 33.3）", egui::FontId::proportional(11.0), egui::Color32::WHITE);
                            for line in stats_summary.lines() {
                                ui.label(shadow(line.to_owned(), egui::Color32::from_gray(220)));
                            }
                        });
                    }
                    if s.show_debug {
                        egui::Area::new(egui::Id::unique("agf-play-dbg")).anchor(egui::Align2::LEFT_BOTTOM, [28.0, -130.0]).show(&ctx, |ui| {
                            let st = &s.sim.state;
                            let held: Vec<&String> = s.sim.last.held.iter().collect();
                            for l in [
                                format!("窗口焦点: {}  鼠标锁定: {}  IME: {}", dbg.focused, dbg.grabbed, if dbg.ime { "开" } else { "关" }),
                                format!("镜头模式: {}  tick {}", s.mode_label(), s.sim.tick),
                                format!("按住的动作: {held:?}  移动输入: [{:.2}, {:.2}]", s.sim.last.move_xy[0], s.sim.last.move_xy[1]),
                                format!("鼠标增量(最近): [{:.0}, {:.0}] px", dbg.last_mouse[0], dbg.last_mouse[1]),
                                format!("角色: 速度 {:.2} m/s  着地 {}  位置 [{:.1}, {:.1}, {:.1}]", st.speed(), st.grounded, st.pos.x, st.pos.y, st.pos.z),
                            ] {
                                ui.label(shadow(l, egui::Color32::from_rgb(160, 255, 200)));
                            }
                        });
                    }
                    if s.show_help {
                        egui::Window::new("操作说明 · Controls").anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).resizable(false).collapsible(false).title_bar(true).show(&ctx, |ui| {
                            for l in CONTROLS {
                                ui.label(egui::RichText::new(*l).size(18.0));
                            }
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("点击画面或按任意键开始（Click or press any key）").size(20.0).color(egui::Color32::YELLOW));
                        });
                    }
                }
                Phase::Failed => {}
            }
        })
    }

    fn finish_loading(&mut self, s: Session) -> Result<()> {
        let gfx = self.gfx.as_mut().unwrap();
        let mut s = s;
        let (clouds, warm_ms) = prepare_renderer(&mut gfx.renderer, &mut s, &self.opts)?;
        self.base_clouds = Some(clouds);
        self.applied_quality = Some(s.quality);
        if let Some(b) = &mut self.bench {
            b.loaded(&s, warm_ms, &mut gfx.renderer);
            s.show_help = false;
        }
        if self.opts.record.is_some() {
            s.sim.start_recording();
        }
        #[cfg(feature = "script")]
        if !self.opts.scripts.is_empty() {
            let bridge = super::script_bridge::ScriptBridge::new(
                &mut s,
                &self.opts.scripts,
                self.opts.script_seed,
            )?;
            self.script = Some(bridge);
        }
        if let Some(l) = &mut self.log {
            l.line(&format!("loaded world={} quality={} warmup_ms={warm_ms:.0} internal_scale={:.2} samples={} size={:?}", s.bundle.desc.id, s.quality_name(), gfx.renderer.temporal().render_scale, gfx.renderer.samples, gfx.renderer.size));
            for d in &s.diagnostics {
                l.line(&format!("diagnostic {d}"));
            }
        }
        self.audio.start(self.opts.master_volume);
        self.phase = Phase::Running(Box::new(s));
        self.last = Instant::now();
        Ok(())
    }

    fn redraw(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if let Phase::Loading { rx, .. } = &self.phase
            && let Ok(res) = rx.try_recv()
        {
            match res {
                Ok(s) => self.finish_loading(s)?,
                Err(e) => {
                    self.phase = Phase::Failed;
                    return Err(e.context("world load"));
                }
            }
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32();
        self.last = now;
        if dt > 0.0 {
            self.fps = self.fps * 0.9 + 0.1 / dt.max(1e-4);
        }
        if !self.gfx.as_mut().unwrap().resize_if_needed() {
            return Ok(());
        }
        // Simulation.
        let mut quit = false;
        if let Phase::Running(s) = &mut self.phase {
            let t_sim = Instant::now();
            #[cfg(feature = "script")]
            if let Some(sb) = &mut self.script {
                match &mut self.bench {
                    Some(b) => sb.advance_bench(s, b),
                    None => sb.advance(s, dt),
                }
            } else {
                match &mut self.bench {
                    Some(b) => b.step(s),
                    None => s.advance(dt),
                }
            }
            #[cfg(not(feature = "script"))]
            match &mut self.bench {
                Some(b) => b.step(s),
                None => s.advance(dt),
            }
            #[cfg(feature = "script")]
            if let Some(sb) = &mut self.script {
                let viewport = self.gfx.as_ref().map_or([1280, 720], |g| g.renderer.size);
                if let Err(e) = sb.step(s, dt, self.pointer, viewport, self.bench.is_none()) {
                    let msg = format!("script step error: {e:#}");
                    eprintln!("agf play: {msg}");
                    s.diagnostics.push(msg);
                }
            }
            self.last_sim_ms = t_sim.elapsed().as_secs_f64() * 1000.0;
            if let Some(l) = &mut self.log {
                let mode = s.mode_label();
                if mode != self.log_mode {
                    l.line(&format!("camera {mode}"));
                    self.log_mode = mode;
                }
                if self.log_tick.elapsed().as_secs_f32() >= 1.0 {
                    self.log_tick = Instant::now();
                    l.mouse_summary();
                    let st = &s.sim.state;
                    l.line(&format!("actor pos=[{:.2},{:.2},{:.2}] vel=[{:.2},{:.2}] grounded={} held={:?} dragon={:?}", st.pos.x, st.pos.y, st.pos.z, st.vel.x, st.vel.y, st.grounded, s.sim.last.held, s.dragon_state().map(|d| d.0)));
                    let mut v: Vec<f32> = self.frame_log.iter().rev().take(60).map(|r| r[0]).collect();
                    v.sort_by(f32::total_cmp);
                    if !v.is_empty() {
                        let q = |p: f32| v[((v.len() - 1) as f32 * p) as usize];
                        l.line(&format!("frame_ms last1s p50={:.1} p99={:.1} worst={:.1} sim_ms={:.2} quality={}", q(0.5), q(0.99), q(1.0), self.last_sim_ms, s.quality_name()));
                    }
                }
            }
            if s.muted != self.audio_muted {
                self.audio.set_muted(s.muted);
                self.audio_muted = s.muted;
            }
            self.audio.frame(s.world_t(), s.dragon_state().as_ref().map(|d| d.0.as_str()), &s.mode_label());
            self.audio.events(&s.events);
            quit = s.quit || self.bench.as_ref().is_some_and(|b| b.done());
            if self.applied_quality != Some(s.quality) {
                let name = s.quality_name();
                let q = s.cfg.quality.presets[&name].clone();
                let gfx = self.gfx.as_mut().unwrap();
                for n in apply_quality(&mut gfx.renderer, s, &q, self.base_clouds.as_ref().unwrap()) {
                    eprintln!("agf play: quality {name}: {n}");
                }
                self.applied_quality = Some(s.quality);
            }
        }
        let gfx = self.gfx.as_mut().unwrap();
        let Some(frame) = gfx.acquire()? else { return Ok(()) };
        let raw = gfx.egui.take_egui_input(&gfx.window);
        let output = self.ui(raw);
        let gfx = self.gfx.as_mut().unwrap();
        gfx.egui.handle_platform_output(&gfx.window, output.platform_output.clone());
        let target = frame.texture.create_view(&Default::default());
        let show_perf = matches!(&self.phase, Phase::Running(s) if s.show_stats || s.show_debug);
        let r = &mut gfx.renderer;
        r.set_stats_enabled(show_perf);
        let size = r.size;
        let full = [0, 0, size[0], size[1]];
        let cpu0 = Instant::now();
        let ticket = match &mut self.phase {
            Phase::Running(s) => draw_session(r, s, Some((&gfx.ctx, output)), Some(&target))?,
            _ => {
                r.environment = None;
                r.camera = None;
                r.draw(&Scene::empty(), Mode::Map, full, false, Some((&gfx.ctx, output)), Some(&target))?
            }
        };
        let encode_ms = cpu0.elapsed().as_secs_f64() * 1000.0;
        if matches!(self.phase, Phase::Running(_)) {
            self.frame_log.push([dt * 1000.0, self.last_sim_ms as f32, encode_ms as f32]);
        }
        {
            let _perf_pres = agf_core::perf::span("present_wait");
            gfx.window.pre_present_notify();
            gfx.renderer.gpu.queue.present(frame);
        }
        if let (Some(b), Phase::Running(s)) = (&mut self.bench, &self.phase) {
            b.frame(s, &mut gfx.renderer, ticket, encode_ms, self.last_sim_ms)?;
        }
        if quit {
            self.finish(events)?;
        }
        Ok(())
    }

    fn write_frame_log(&self) {
        if self.frame_log.is_empty() {
            return;
        }
        let path = self.opts.frame_log.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("agf-play-frames-{}.csv", std::process::id())));
        let mut csv = String::from("frame,interval_ms,sim_present_ms,encode_ms\n");
        for (i, r) in self.frame_log.iter().enumerate() {
            csv.push_str(&format!("{i},{:.3},{:.3},{:.3}\n", r[0], r[1], r[2]));
        }
        let mut v: Vec<f32> = self.frame_log.iter().skip(1).map(|r| r[0]).collect();
        v.sort_by(f32::total_cmp);
        let q = |p: f32| v.get(((v.len().max(1) - 1) as f32 * p) as usize).copied().unwrap_or(0.0);
        match std::fs::write(&path, csv) {
            Ok(()) => eprintln!("agf play: frame log {} ({} frames, p50 {:.1} ms, p95 {:.1}, p99 {:.1}, worst {:.1})", path.display(), v.len(), q(0.5), q(0.95), q(0.99), q(1.0)),
            Err(e) => eprintln!("agf play: frame log {}: {e}", path.display()),
        }
    }

    fn finish(&mut self, events: &ActiveEventLoop) -> Result<()> {
        self.write_frame_log();
        self.frame_log.clear();
        if let Phase::Running(s) = &mut self.phase {
            if let (Some(path), Some(rec)) = (&self.opts.record, s.sim.recording.as_mut()) {
                rec.tail_ticks = s.sim.tick.saturating_sub(rec.events.last().map_or(0, |e| e.0));
                std::fs::write(path, serde_json::to_vec_pretty(rec)?)?;
                eprintln!("agf play: recorded {} events to {}", rec.events.len(), path.display());
            }
            if let Some(b) = self.bench.take() {
                let gfx = self.gfx.as_ref().unwrap();
                self.report = Some(b.report(s, &gfx.renderer)?);
            }
        }
        events.exit();
        Ok(())
    }

    fn set_grab(&mut self, on: bool) {
        let Some(gfx) = &self.gfx else { return };
        if on {
            let ok = gfx.window.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| gfx.window.set_cursor_grab(CursorGrabMode::Confined)).is_ok();
            gfx.window.set_cursor_visible(!ok);
            self.grabbed = ok;
        } else {
            let _ = gfx.window.set_cursor_grab(CursorGrabMode::None);
            gfx.window.set_cursor_visible(true);
            self.grabbed = false;
        }
    }

    fn push(&mut self, e: RawInput) {
        // A windowed replay is an attract mode: any key or click hands control to the player.
        if self.bench.is_some() {
            let takeover = matches!(&e, RawInput::Key { down: true, .. } | RawInput::MouseButton { down: true, .. });
            if !takeover {
                return;
            }
            self.bench = None;
            if let Phase::Running(s) = &mut self.phase {
                s.push(RawInput::Focus { focused: false });
                s.show_help = false;
            }
            if let Some(l) = &mut self.log {
                l.line("replay taken over by the player");
            }
            return;
        }
        if let Phase::Running(s) = &mut self.phase {
            s.push(e);
        }
    }
}

impl ApplicationHandler for PlayApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.gfx.is_none() {
            match Gfx::new(events, &self.opts) {
                Ok(g) => {
                    self.refresh_hz = g.window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(0.0, |v| v as f32 / 1000.0);
                    if let Some(l) = &mut self.log {
                        let info = g.renderer.gpu.adapter.get_info();
                        let phys = g.window.inner_size();
                        let logical = phys.to_logical::<f64>(g.window.scale_factor());
                        l.line(&format!("window physical={}x{} logical={:.0}x{:.0} scale={} refresh_hz={} present={:?} adapter={} backend={:?}", phys.width, phys.height, logical.width, logical.height, g.window.scale_factor(), self.refresh_hz, g.config.present_mode, info.name, info.backend));
                    }
                    g.window.request_redraw();
                    self.gfx = Some(g);
                }
                Err(e) => {
                    self.error = Some(e);
                    events.exit();
                }
            }
        }
    }
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
        {
            self.last_mouse = [delta.0 as f32, delta.1 as f32];
            if let Some(l) = &mut self.log {
                l.mouse(delta.0 as f32, delta.1 as f32);
            }
            self.push(RawInput::MouseMotion { dx: delta.0 as f32, dy: delta.1 as f32 });
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        if gfx.window.id() != id {
            return;
        }
        let _ = gfx.egui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                if let Err(e) = self.finish(events) {
                    self.error = Some(e);
                }
                events.exit();
            }
            WindowEvent::Focused(f) => {
                eprintln!("agf play: window {} focus", if f { "gained" } else { "lost" });
                if let Some(l) = &mut self.log {
                    l.line(&format!("focus {f}"));
                }
                self.focused = f;
                if !f {
                    self.set_grab(false);
                }
                self.push(RawInput::Focus { focused: f });
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.repeat {
                    return;
                }
                if let Some(code) = key_name(&event.physical_key) {
                    let down = event.state == ElementState::Pressed;
                    if let Some(l) = &mut self.log {
                        l.line(&format!("key {code} {}", if down { "down" } else { "up" }));
                    }
                    // A help key toggles the card through the input map.
                    if down && !matches!(code.as_str(), "F1" | "KeyH") && let Phase::Running(s) = &mut self.phase && s.show_help {
                        s.show_help = false;
                    }
                    if code == "Escape" && down && self.grabbed {
                        self.set_grab(false);
                        return;
                    }
                    self.push(RawInput::Key { code, down });
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let name = match button {
                    MouseButton::Left => "Left",
                    MouseButton::Right => "Right",
                    MouseButton::Middle => "Middle",
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                if down && let Phase::Running(s) = &mut self.phase && s.show_help {
                    s.show_help = false;
                }
                if down && !self.grabbed && button == MouseButton::Left && matches!(self.phase, Phase::Running(_)) && self.bench.is_none() {
                    self.set_grab(true);
                    return;
                }
                self.push(RawInput::MouseButton { button: name.into(), down });
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = [position.x as f32, position.y as f32];
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.push(RawInput::Wheel { lines });
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw(events) {
                    self.error = Some(e);
                    events.exit();
                }
            }
            _ => {}
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        events.set_control_flow(ControlFlow::Poll);
    }
}
