//! Native window host, hot-reload watcher, and offscreen GPU capture for `rge-ui`.
use agf_core::{Mode, Scene};
use agf_render::{Graphics, Renderer, ui::upload_viewport_texture};
use anyhow::{Context, Result};
use rge_ui::{Color, DebugOverlay, SimulateStep, UiAction, UiEngine, UiEvent};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Window, WindowId},
};

#[derive(Clone, Debug)]
pub struct UiRenderOptions {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub scale: f32,
    pub debug: DebugOverlay,
    pub hover: Option<String>,
    pub active: Option<String>,
    pub toggle: Vec<String>,
    pub states: Vec<String>,
    pub time_secs: f32,
    pub backdrop: Option<PathBuf>,
    pub scene_project: Option<PathBuf>,
    pub scene_snapshot: Option<PathBuf>,
    pub scene_profile: Mode,
}

impl Default for UiRenderOptions {
    fn default() -> Self {
        Self {
            width: None,
            height: None,
            scale: 2.0,
            debug: DebugOverlay::default(),
            hover: None,
            active: None,
            toggle: Vec::new(),
            states: Vec::new(),
            time_secs: 0.0,
            backdrop: None,
            scene_project: None,
            scene_snapshot: None,
            scene_profile: Mode::Diorama,
        }
    }
}

pub(crate) fn load_optional_scene(
    project_path: Option<&Path>,
    snapshot_path: Option<&Path>,
    mode: Mode,
) -> Result<Option<(Scene, Option<(agf_render::Environment, [f64; 4])>, Option<agf_core::camera::Pose>)>> {
    let Some(pp) = project_path else {
        return Ok(None);
    };
    let project = agf_assets::Project::load(pp)?;
    let snap_file = snapshot_path
        .map(PathBuf::from)
        .unwrap_or_else(|| pp.parent().unwrap_or(Path::new(".")).join("initial-view.json"));
    let view: Value = serde_json::from_str(&std::fs::read_to_string(&snap_file)?)?;
    let view = if let Some(v) = view.pointer("/payload/view") {
        v.clone()
    } else if let Some(v) = view.get("view") {
        v.clone()
    } else {
        view
    };
    let (scene, _) = crate::projection::project(&project, &view, mode, 0.)?;
    let env = crate::projection::environment(&project, &view);
    let pose = crate::projection::pose(&project, &view, mode, None);
    Ok(Some((scene, env, pose)))
}

pub(crate) fn load_backdrop(
    d: &wgpu::Device,
    q: &wgpu::Queue,
    path: Option<&Path>,
) -> Result<Option<(wgpu::Texture, wgpu::TextureView, [u32; 2])>> {
    let Some(p) = path else {
        return Ok(None);
    };
    let img = image::open(p)
        .with_context(|| format!("open UI backdrop {}", p.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let (tex, view) = upload_viewport_texture(d, q, w, h, img.as_raw(), "rge-ui backdrop");
    Ok(Some((tex, view, [w, h])))
}

/// Offscreen GPU render of a declarative `rge-ui` document + theme (+ optional 3D scene or backdrop),
/// producing `final.png` and `inspect.json` for Coding Agents and regression suites.
pub fn render_offscreen(
    ui_path: &Path,
    theme_override: Option<&Path>,
    out_dir: &Path,
    opts: &UiRenderOptions,
) -> Result<Value> {
    let mut engine = UiEngine::load_files(ui_path, theme_override)?;
    let logical_w = opts.width.unwrap_or(engine.doc.design_size[0]).max(1);
    let logical_h = opts.height.unwrap_or(engine.doc.design_size[1]).max(1);
    let scale = opts.scale.max(0.5);
    let phys_w = ((logical_w as f32) * scale).round().max(1.) as u32;
    let phys_h = ((logical_h as f32) * scale).round().max(1.) as u32;

    engine.state.hovered = opts.hover.clone();
    engine.state.active = opts.active.clone();
    engine.state.time_secs = opts.time_secs;
        for target in &opts.toggle {
            let def_vis = engine
                .doc
                .root
                .find(target)
                .and_then(|n| n.visible)
                .unwrap_or(true);
            engine.state.toggle_visibility(target, def_vis);
            if let Some(a) = engine.state.anims.get_mut(target) {
                a.appear_t = 1.0;
            }
        }

    let (display, report) = engine.frame([logical_w as f32, logical_h as f32], scale, opts.debug);

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut renderer = Renderer::with_samples(gpu, [phys_w, phys_h], None, 4)
        .or_else(|_| {
            let gpu = Graphics::connect(&instance, None)?;
            Renderer::new(gpu, [phys_w, phys_h], None)
        })?;

    let backdrop = load_backdrop(&renderer.gpu.device, &renderer.gpu.queue, opts.backdrop.as_deref())?;
    let mut extra_vp: HashMap<String, (&wgpu::TextureView, [u32; 2])> = HashMap::new();
    if let Some((_, view, sz)) = &backdrop {
        extra_vp.insert("main".into(), (view, *sz));
    }

    let loaded_scene = load_optional_scene(
        opts.scene_project.as_deref(),
        opts.scene_snapshot.as_deref(),
        opts.scene_profile,
    )?;
    if let Some((_, env, pose)) = &loaded_scene {
        if let Some((e, clear)) = env {
            renderer.environment = Some(*e);
            renderer.clear_rgba = *clear;
        }
        if let Some(p) = pose {
            renderer.camera = Some(p.camera(opts.scene_profile, [phys_w, phys_h]));
        }
    }

    let sub = renderer.draw_rge_ui(
        loaded_scene.as_ref().map(|(s, _, _)| (s, opts.scene_profile)),
        &display,
        &engine.theme,
        &engine.base_dir,
        &engine.text,
        Color::rgba(0.05, 0.06, 0.08, 1.),
        &extra_vp,
        None,
        false,
    )?;
    renderer.gpu.wait(sub)?;
    let capture = renderer.capture()?;

    std::fs::create_dir_all(out_dir)?;
    let info = renderer.gpu.adapter.get_info();

    // If `--states` is provided (e.g. "default,hover:btn_sword,toggle:pause_modal"),
    // render each state and stitch a 2-column multi-state Contact Sheet for Coding Agents!
    if !opts.states.is_empty() {
        let mut tiles: Vec<image::RgbaImage> = Vec::with_capacity(opts.states.len());
        let mut state_reports = Vec::new();
        let tile_w = (phys_w / 2).max(320).min(phys_w);
        let tile_h = (phys_h / 2).max(180).min(phys_h);
        for (idx, spec) in opts.states.iter().enumerate() {
            let mut st_engine = UiEngine::load_files(ui_path, theme_override)?;
            st_engine.state.time_secs = opts.time_secs;
            for part in spec.split('+').map(str::trim) {
                if let Some(id) = part.strip_prefix("hover:") {
                    st_engine.state.hovered = Some(id.to_owned());
                } else if let Some(id) = part.strip_prefix("active:") {
                    st_engine.state.active = Some(id.to_owned());
                } else if let Some(id) = part.strip_prefix("toggle:") {
                    let def = st_engine
                        .doc
                        .root
                        .find(id)
                        .and_then(|n| n.visible)
                        .unwrap_or(true);
                    st_engine.state.toggle_visibility(id, def);
                    // Snap appear transition to 1.0 for clean static capture
                    if let Some(a) = st_engine.state.anims.get_mut(id) {
                        a.appear_t = 1.0;
                    }
                }
            }
            let (st_disp, st_rep) =
                st_engine.frame([logical_w as f32, logical_h as f32], scale, opts.debug);
            let sub = renderer.draw_rge_ui(
                loaded_scene.as_ref().map(|(s, _, _)| (s, opts.scene_profile)),
                &st_disp,
                &st_engine.theme,
                &st_engine.base_dir,
                &st_engine.text,
                Color::rgba(0.05, 0.06, 0.08, 1.),
                &extra_vp,
                None,
                false,
            )?;
            renderer.gpu.wait(sub)?;
            let cap = renderer.capture()?;
            let name = format!("state_{idx:02}.png");
            let p = out_dir.join(&name);
            cap.save(&p)?;
            let full = image::RgbaImage::from_raw(cap.size[0], cap.size[1], cap.pixels)
                .context("contact sheet image buffer")?;
            let resized = image::imageops::resize(
                &full,
                tile_w,
                tile_h,
                image::imageops::FilterType::Triangle,
            );
            tiles.push(resized);
            state_reports.push(json!({
                "state": spec,
                "image": p,
                "diagnostics_count": st_rep.diagnostics.len(),
            }));
        }
        let cols = 2u32.min(tiles.len().max(1) as u32);
        let rows = (tiles.len() as u32).div_ceil(cols);
        let gap = 6u32;
        let sheet_w = cols * tile_w + (cols + 1) * gap;
        let sheet_h = rows * tile_h + (rows + 1) * gap;
        let mut sheet =
            image::RgbaImage::from_pixel(sheet_w, sheet_h, image::Rgba([16, 15, 14, 255]));
        for (i, tile) in tiles.iter().enumerate() {
            let cx = (i as u32) % cols;
            let cy = (i as u32) / cols;
            let ox = gap + cx * (tile_w + gap);
            let oy = gap + cy * (tile_h + gap);
            image::imageops::overlay(&mut sheet, tile, i64::from(ox), i64::from(oy));
        }
        let sheet_path = out_dir.join("contact_sheet.png");
        sheet.save(&sheet_path)?;
        return Ok(json!({
            "contact_sheet": sheet_path,
            "states": state_reports,
            "sheet_size": [sheet_w, sheet_h],
            "gpu": info.name,
            "backend": format!("{:?}", info.backend),
        }));
    }

    let png_path = out_dir.join("final.png");
    let inspect_path = out_dir.join("inspect.json");
    capture.save(&png_path)?;
    std::fs::write(&inspect_path, serde_json::to_vec_pretty(&report)?)?;

    Ok(json!({
        "image": png_path,
        "inspect": inspect_path,
        "logical_size": [logical_w, logical_h],
        "physical_size": [phys_w, phys_h],
        "scale": scale,
        "gpu": info.name,
        "backend": format!("{:?}", info.backend),
        "node_count": report.node_count,
        "draw_command_count": report.draw_command_count,
        "diagnostics": report.diagnostics,
    }))
}

/// Run a semantic interaction script (`Vec<SimulateStep>`) on a declarative UI document,
/// recording emitted `UiAction`s and rendering real GPU PNGs at every `Capture` step.
pub fn simulate_offscreen(
    ui_path: &Path,
    theme_override: Option<&Path>,
    script_path: &Path,
    out_dir: &Path,
    opts: &UiRenderOptions,
) -> Result<Value> {
    let steps: Vec<SimulateStep> = serde_json::from_str(
        &std::fs::read_to_string(script_path)
            .with_context(|| format!("read simulate script {}", script_path.display()))?,
    )?;
    let mut engine = UiEngine::load_files(ui_path, theme_override)?;
    let logical_w = opts.width.unwrap_or(engine.doc.design_size[0]).max(1);
    let logical_h = opts.height.unwrap_or(engine.doc.design_size[1]).max(1);
    let scale = opts.scale.max(0.5);
    let phys_w = ((logical_w as f32) * scale).round().max(1.) as u32;
    let phys_h = ((logical_h as f32) * scale).round().max(1.) as u32;

    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let mut renderer = Renderer::new(gpu, [phys_w, phys_h], None)?;
    let backdrop = load_backdrop(&renderer.gpu.device, &renderer.gpu.queue, opts.backdrop.as_deref())?;
    let mut extra_vp: HashMap<String, (&wgpu::TextureView, [u32; 2])> = HashMap::new();
    if let Some((_, view, sz)) = &backdrop {
        extra_vp.insert("main".into(), (view, *sz));
    }

    std::fs::create_dir_all(out_dir)?;
    let mut transcript = Vec::new();
    let mut captures = Vec::new();

    for (idx, step) in steps.iter().enumerate() {
        let actions = engine.simulate_step(step, [logical_w as f32, logical_h as f32], scale)?;
        if let SimulateStep::Capture { name } = step {
            let (display, report) =
                engine.frame([logical_w as f32, logical_h as f32], scale, opts.debug);
            let sub = renderer.draw_rge_ui(
                None,
                &display,
                &engine.theme,
                &engine.base_dir,
                &engine.text,
                Color::rgba(0.05, 0.06, 0.08, 1.),
                &extra_vp,
                None,
                false,
            )?;
            renderer.gpu.wait(sub)?;
            let img_path = out_dir.join(format!("{name}.png"));
            let ins_path = out_dir.join(format!("{name}.inspect.json"));
            renderer.capture()?.save(&img_path)?;
            std::fs::write(&ins_path, serde_json::to_vec_pretty(&report)?)?;
            captures.push(json!({
                "name": name,
                "image": img_path,
                "inspect": ins_path,
                "diagnostics_count": report.diagnostics.len(),
            }));
        }
        transcript.push(json!({
            "step": idx,
            "op": step,
            "actions": actions,
        }));
    }

    let report = json!({
        "steps": transcript,
        "captures": captures,
        "final_hovered": engine.state.hovered,
        "final_focused": engine.state.focused,
        "final_inputs": engine.state.input_values,
    });
    std::fs::write(
        out_dir.join("simulate.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

fn extract_hero_models(
    loaded: &Option<(
        Scene,
        Option<(agf_render::Environment, [f64; 4])>,
        Option<agf_core::camera::Pose>,
    )>,
) -> ([f32; 2], Vec<(usize, glam::Mat4)>) {
    let mut hero_base_models = Vec::new();
    let mut hero_base_uv = [0.0f32, 0.0];
    if let Some((scene, _, _)) = loaded {
        for (idx, s) in scene.shapes.iter().enumerate() {
            if s.object.as_deref() == Some("actor-investigator") {
                if hero_base_models.is_empty() {
                    let tr = s.placement.model.w_axis;
                    hero_base_uv = [tr.x, tr.z];
                }
                hero_base_models.push((idx, s.placement.model));
            }
        }
    }
    (hero_base_uv, hero_base_models)
}

/// Launch an interactive native window running `rge-ui` directly on `wgpu` + `winit` (zero `egui`),
/// with live file hot-reload, smooth 60fps shader/transition clock, native IME, and F2 debug overlay!
#[allow(clippy::too_many_arguments)]
pub fn run_window(
    ui_path: PathBuf,
    theme_override: Option<PathBuf>,
    backdrop_path: Option<PathBuf>,
    scene_project: Option<PathBuf>,
    scene_snapshot: Option<PathBuf>,
    scene_profile: Mode,
    probe: Option<PathBuf>,
) -> Result<()> {
    run_window_with_world(
        ui_path,
        theme_override,
        backdrop_path,
        scene_project,
        scene_snapshot,
        scene_profile,
        probe,
        None,
        None,
    )
}

/// Launch an interactive native window optionally initialized into the 160m Rivervale open-world village (`world_preset == Some("village")`).
#[allow(clippy::too_many_arguments)]
pub fn run_window_with_world(
    ui_path: PathBuf,
    theme_override: Option<PathBuf>,
    backdrop_path: Option<PathBuf>,
    scene_project: Option<PathBuf>,
    scene_snapshot: Option<PathBuf>,
    scene_profile: Mode,
    probe: Option<PathBuf>,
    world_preset: Option<String>,
    time_of_day: Option<String>,
) -> Result<()> {
    let mut engine = UiEngine::load_files(&ui_path, theme_override.as_deref())?;
    let mut dungeon_scene = load_optional_scene(
        scene_project.as_deref(),
        scene_snapshot.as_deref(),
        scene_profile,
    )?;
    let creative_rig = if let Some((scene, _, _)) = &mut dungeon_scene {
        match crate::creative::enrich_dungeon_scene(scene) {
            Ok(rig) => Some(rig),
            Err(err) => {
                eprintln!("[rge-creative] failed to enrich dungeon scene: {err:#}");
                None
            }
        }
    } else {
        None
    };

    let start_village = world_preset.as_deref() == Some("village");
    let init_tod = time_of_day
        .as_deref()
        .map(crate::outdoor_world::TimeOfDay::parse)
        .unwrap_or(crate::outdoor_world::TimeOfDay::Daylight);
    let mut outdoor_world = if start_village {
        Some(crate::outdoor_world::build_rivervale_world(init_tod)?)
    } else {
        None
    };

    let loaded_scene = if let Some(ow) = &outdoor_world {
        Some((
            ow.scene.clone(),
            Some((ow.environment, [0.02, 0.03, 0.05, 1.0])),
            Some(ow.default_pose),
        ))
    } else {
        dungeon_scene.clone()
    };

    let init_sun = outdoor_world
        .as_ref()
        .map(|w| w.environment.azimuth)
        .unwrap_or(0.7);
    let init_bloom = outdoor_world
        .as_ref()
        .map(|w| w.post_fx.bloom_intensity)
        .unwrap_or(0.56);

    // Seed initial showcase reactive bindings so sliders, HP bar, Arc ring, and callouts are live immediately
    engine.set_data("hero.hp_text", "生命 9 / 12");
    engine.set_data("hero.hp_ratio", 0.75);
    engine.set_data("hero.ap_ratio", 0.75);
    engine.set_data("round.label", "第 2 轮");
    if start_village {
        engine.set_data("location.title", "溪谷村落 · 野外大世界");
        engine.set_data(
            "location.sub",
            "拖拽环绕 · 滚轮缩放 · WASD 飞览 · 点击地形行走",
        );
        engine.set_data("callout.text", "WASD 自由飞览 · 点村落/湖畔释放法术与枪火");
    } else {
        engine.set_data("location.title", "东塔档案室 · 战术回合");
        engine.set_data(
            "location.sub",
            "拖拽旋转 3D · 滚轮缩放 · F2 排版 · F3 检查器",
        );
        engine.set_data("callout.text", "点地板移动 · 点底部火球/左轮看 HDR 特效");
    }
    engine.set_data("move.used", "移动 0尺");
    engine.set_data("move.rem", "剩余 30尺");
    engine.set_data("viewport.mode_3d", scene_profile == Mode::Diorama);
    engine.set_data("viewport.shadows", true);
    engine.set_data("viewport.outdoor_village", start_village);
    engine.set_data(
        "viewport.tod_btn",
        format!("切换时段：{}", init_tod.label_zh()),
    );
    engine.set_data("viewport.ue5_hdr", creative_rig.is_some() || start_village);
    engine.set_data("viewport.bloom_val", init_bloom);
    engine.set_data("viewport.sun_val", init_sun);
    engine.set_data("viewport.zoom_val", 1.0);
    engine.set_data("audio.music", false);
    engine.set_data("audio.combat", false);
    engine.set_data("theme.parchment", false);

    let (hero_base_uv, hero_base_models) = extract_hero_models(&loaded_scene);
    let alt_theme_active = engine.theme.name == "illuminated-manuscript";
    engine.set_data("theme.parchment", alt_theme_active);
    let events = EventLoop::new()?;
    let mut app = UiWindowApp {
        ui_path,
        theme_override,
        backdrop_path,
        scene_profile,
        loaded_scene,
        dungeon_scene_backup: dungeon_scene,
        outdoor_world: outdoor_world.take(),
        outdoor_active: start_village,
        cam_pan_uv: [0.0, 0.0],
        keys_held: HashSet::new(),
        engine,
        probe,
        live_test_frames: std::env::var("RGE_UI_LIVE_TEST")
            .ok()
            .and_then(|v| v.parse().ok()),
        live_frame_ms: Vec::new(),
        debug: DebugOverlay::default(),
        inspector_open: false,
        frame_history_ms: std::collections::VecDeque::with_capacity(64),
        last_ui_ms: 0.0,
        last_gpu_ms: 0.0,
        fps_smooth: 60.0,
        cam_yaw_offset: 0.0,
        cam_pitch_offset: 0.0,
        cam_zoom: 1.0,
        sun_azimuth: init_sun,
        shadows_enabled: true,
        creative_rig,
        ue5_hdr_enabled: true,
        bloom_intensity: init_bloom,
        active_vfx: Vec::new(),
        vfx_seed: 100,
        recoil_shake: 0.0,
        last_aim_uv: None,
        audio: crate::music::AdaptiveAudioEngine::new(),
        music_loaded: false,
        music_enabled: false,
        music_combat: false,
        sfx_fireball: None,
        sfx_gunshot: None,
        sfx_sword: None,
        selected_object: None,
        hero_base_uv,
        hero_pos_uv: hero_base_uv,
        hero_target_uv: hero_base_uv,
        hero_yaw: 0.0,
        hero_base_models,
        move_used_ft: 0,
        hero_hp: 9,
        round_num: 2,
        log_counter: 0,
        alt_theme_active,
        window: None,
        error: None,
        last_frame: Instant::now(),
        next_redraw_at: Instant::now(),
        last_watch: Instant::now(),
        mtimes: BTreeMap::new(),
        force_reload_gpu: false,
        dirty: true,
        modifiers: ModifiersState::empty(),
        last_action_log: Vec::new(),
    };
    app.snapshot_mtimes();
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct NativeUiWindow {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    backdrop: Option<(wgpu::Texture, wgpu::TextureView, [u32; 2])>,
    pointer_logical: [f32; 2],
}

struct UiWindowApp {
    ui_path: PathBuf,
    theme_override: Option<PathBuf>,
    backdrop_path: Option<PathBuf>,
    scene_profile: Mode,
    loaded_scene: Option<(
        Scene,
        Option<(agf_render::Environment, [f64; 4])>,
        Option<agf_core::camera::Pose>,
    )>,
    dungeon_scene_backup: Option<(
        Scene,
        Option<(agf_render::Environment, [f64; 4])>,
        Option<agf_core::camera::Pose>,
    )>,
    outdoor_world: Option<crate::outdoor_world::RivervaleWorld>,
    outdoor_active: bool,
    cam_pan_uv: [f32; 2],
    keys_held: HashSet<char>,
    engine: UiEngine,
    probe: Option<PathBuf>,
    live_test_frames: Option<usize>,
    live_frame_ms: Vec<f64>,
    debug: DebugOverlay,
    inspector_open: bool,
    frame_history_ms: std::collections::VecDeque<f32>,
    last_ui_ms: f32,
    last_gpu_ms: f32,
    fps_smooth: f32,
    cam_yaw_offset: f32,
    cam_pitch_offset: f32,
    cam_zoom: f32,
    sun_azimuth: f32,
    shadows_enabled: bool,
    creative_rig: Option<crate::creative::DungeonCreativeRig>,
    ue5_hdr_enabled: bool,
    bloom_intensity: f32,
    active_vfx: Vec<(agf_render::VfxEffect, f32)>,
    vfx_seed: u32,
    recoil_shake: f32,
    last_aim_uv: Option<[f32; 2]>,
    audio: crate::music::AdaptiveAudioEngine,
    music_loaded: bool,
    music_enabled: bool,
    music_combat: bool,
    sfx_fireball: Option<agf_assets::synth::StereoPcm>,
    sfx_gunshot: Option<agf_assets::synth::StereoPcm>,
    sfx_sword: Option<agf_assets::synth::StereoPcm>,
    selected_object: Option<String>,
    hero_base_uv: [f32; 2],
    hero_pos_uv: [f32; 2],
    hero_target_uv: [f32; 2],
    hero_yaw: f32,
    hero_base_models: Vec<(usize, glam::Mat4)>,
    move_used_ft: i32,
    hero_hp: i32,
    round_num: u32,
    log_counter: u32,
    alt_theme_active: bool,
    window: Option<NativeUiWindow>,
    error: Option<anyhow::Error>,
    last_frame: Instant,
    next_redraw_at: Instant,
    last_watch: Instant,
    mtimes: BTreeMap<PathBuf, SystemTime>,
    force_reload_gpu: bool,
    dirty: bool,
    modifiers: ModifiersState,
    last_action_log: Vec<UiAction>,
}

impl UiWindowApp {
    fn watched_files(&self) -> Vec<PathBuf> {
        let mut files = vec![self.ui_path.clone()];
        if let Some(tp) = &self.theme_override {
            files.push(tp.clone());
        } else if let Some(rel) = &self.engine.doc.theme {
            files.push(self.engine.base_dir.join(rel));
        }
        for sh in self.engine.theme.shaders.values() {
            files.push(self.engine.base_dir.join(&sh.path));
        }
        // Luau screens: the script, every required component module, and a live kit override.
        for p in &self.engine.source_files {
            if !files.contains(p) {
                files.push(p.clone());
            }
        }
        files
    }

    fn snapshot_mtimes(&mut self) {
        self.mtimes.clear();
        for p in self.watched_files() {
            if let Ok(md) = std::fs::metadata(&p)
                && let Ok(t) = md.modified()
            {
                self.mtimes.insert(p, t);
            }
        }
    }

    fn poll_hot_reload(&mut self) {
        if self.last_watch.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_watch = Instant::now();
        let mut changed = false;
        for p in self.watched_files() {
            if let Ok(md) = std::fs::metadata(&p)
                && let Ok(t) = md.modified()
                && self.mtimes.get(&p) != Some(&t)
            {
                changed = true;
                break;
            }
        }
        if changed {
            match self
                .engine
                .reload_files(&self.ui_path, self.theme_override.as_deref())
            {
                Ok(()) => {
                    self.force_reload_gpu = true;
                    self.snapshot_mtimes();
                    eprintln!("[rge-ui] hot-reloaded {}", self.ui_path.display());
                }
                Err(err) => {
                    // Keep previous valid UI state on syntax error!
                    self.snapshot_mtimes();
                    eprintln!("[rge-ui] hot-reload rejected (kept previous state): {err:#}");
                }
            }
        }
    }
    fn active_camera(&self, physical: [u32; 2]) -> Option<agf_core::Camera> {
        let (scene, _, pose) = self.loaded_scene.as_ref()?;
        if let Some(mut p) = *pose {
            let shake = self.recoil_shake * self.recoil_shake;
            let kick_yaw = (self.engine.state.time_secs * 58.0).sin() * 0.014 * shake;
            let kick_pitch = (self.engine.state.time_secs * 43.0).cos() * 0.018 * shake;
            p.yaw_rad += self.cam_yaw_offset + kick_yaw;
            let min_p = if self.outdoor_active { -1.25 } else { -1.35 };
            let max_p = if self.outdoor_active { -0.05 } else { -0.22 };
            p.pitch_rad = (p.pitch_rad + self.cam_pitch_offset + kick_pitch).clamp(min_p, max_p);
            if self.outdoor_active {
                p.focus.u = (p.focus.u + self.cam_pan_uv[0]).clamp(-64.0, 64.0);
                p.focus.v = (p.focus.v + self.cam_pan_uv[1]).clamp(-64.0, 64.0);
                p.focus.h = crate::outdoor_world::height_at(p.focus.u, p.focus.v).max(0.0) + 2.6;
                p.distance = (p.distance * self.cam_zoom).clamp(7.0, 110.0);
            } else {
                p.distance = (p.distance * self.cam_zoom).clamp(3.0, 60.0);
            }
            p.ortho_height = (p.ortho_height * self.cam_zoom).clamp(3.0, 90.0);
            Some(p.camera(self.scene_profile, physical))
        } else {
            Some(agf_core::Camera::fit(scene.bounds, physical, self.scene_profile))
        }
    }

    fn hero_ground_y(&self, u: f32, v: f32) -> f32 {
        if self.outdoor_active {
            crate::outdoor_world::height_at(u, v).max(0.02)
        } else {
            0.0
        }
    }

    fn switch_world_mode(&mut self, to_outdoor: bool) {
        if to_outdoor == self.outdoor_active {
            return;
        }
        self.outdoor_active = to_outdoor;
        self.engine.set_data("viewport.outdoor_village", to_outdoor);
        self.cam_yaw_offset = 0.0;
        self.cam_pitch_offset = 0.0;
        self.cam_zoom = 1.0;
        self.cam_pan_uv = [0.0, 0.0];
        self.active_vfx.clear();
        self.selected_object = None;
        self.last_aim_uv = None;
        self.engine.set_data("viewport.zoom_val", 1.0f32);
        if to_outdoor {
            if self.outdoor_world.is_none() {
                match crate::outdoor_world::build_rivervale_world(
                    crate::outdoor_world::TimeOfDay::Daylight,
                ) {
                    Ok(w) => self.outdoor_world = Some(w),
                    Err(e) => {
                        eprintln!("[rge-outdoor] build failed: {e:#}");
                        self.outdoor_active = false;
                        self.engine.set_data("viewport.outdoor_village", false);
                        return;
                    }
                }
            }
            if let Some(ow) = &self.outdoor_world {
                self.loaded_scene = Some((
                    ow.scene.clone(),
                    Some((ow.environment, [0.02, 0.03, 0.05, 1.0])),
                    Some(ow.default_pose),
                ));
                self.sun_azimuth = ow.environment.azimuth;
                self.bloom_intensity = ow.post_fx.bloom_intensity;
                self.engine.set_data("viewport.sun_val", self.sun_azimuth);
                self.engine.set_data("viewport.bloom_val", self.bloom_intensity);
                self.engine.set_data(
                    "viewport.tod_btn",
                    format!("切换时段：{}", ow.time_of_day.label_zh()),
                );
            }
            self.engine.set_data("location.title", "溪谷村落 · 野外大世界");
            self.engine.set_data(
                "location.sub",
                "拖拽环绕 · 滚轮缩放 · WASD 飞览 · 点击地形行走",
            );
            self.engine
                .set_data("callout.text", "WASD 自由飞览 · 点村落/湖畔释放法术与枪火");
            self.engine.push_toast(
                "[gold]切换大世界[/gold]：溪谷村落（160m 河谷 + 3.2 万株草丛 + 村落古堡）",
                2.5,
            );
        } else {
            self.loaded_scene = self.dungeon_scene_backup.clone();
            self.sun_azimuth = 0.72;
            self.bloom_intensity = 0.56;
            self.engine.set_data("viewport.sun_val", self.sun_azimuth);
            self.engine.set_data("viewport.bloom_val", self.bloom_intensity);
            self.engine.set_data("location.title", "东塔档案室 · 战术回合");
            self.engine.set_data(
                "location.sub",
                "拖拽旋转 3D · 滚轮缩放 · F2 排版 · F3 检查器",
            );
            self.engine
                .set_data("callout.text", "点地板移动 · 点底部火球/左轮看 HDR 特效");
            self.engine
                .push_toast("[gold]切换场景[/gold]：东塔档案室（UE5 烛火地下城）", 2.0);
        }
        let (base_uv, base_models) = extract_hero_models(&self.loaded_scene);
        self.hero_base_uv = base_uv;
        self.hero_pos_uv = base_uv;
        self.hero_target_uv = base_uv;
        self.hero_base_models = base_models;
    }

    fn set_outdoor_time_of_day(&mut self, tod: crate::outdoor_world::TimeOfDay) {
        if !self.outdoor_active {
            self.switch_world_mode(true);
        }
        if let Some(ow) = self.outdoor_world.as_mut() {
            ow.set_time_of_day(tod);
            self.sun_azimuth = ow.environment.azimuth;
            self.bloom_intensity = ow.post_fx.bloom_intensity;
            self.engine.set_data("viewport.sun_val", self.sun_azimuth);
            self.engine.set_data("viewport.bloom_val", self.bloom_intensity);
            self.engine.set_data(
                "viewport.tod_btn",
                format!("切换时段：{}", tod.label_zh()),
            );
            self.engine.push_toast(
                format!("[gold]时段切换[/gold]：{}", tod.label_zh()),
                2.0,
            );
        }
    }

    fn step_wasd_pan(&mut self, dt: f32) {
        if !self.outdoor_active || self.keys_held.is_empty() || self.engine.state.focused.is_some() {
            return;
        }
        let base_yaw = self
            .loaded_scene
            .as_ref()
            .and_then(|(_, _, p)| *p)
            .map(|p| p.yaw_rad)
            .unwrap_or(0.0);
        let yaw = base_yaw + self.cam_yaw_offset;
        // Camera looks along (-direction.xz) = (+sin(yaw), +cos(yaw))
        let fwd = [yaw.sin(), yaw.cos()];
        let right = [-yaw.cos(), yaw.sin()];
        let mut mv = [0.0f32, 0.0];
        if self.keys_held.contains(&'w') {
            mv[0] += fwd[0];
            mv[1] += fwd[1];
        }
        if self.keys_held.contains(&'s') {
            mv[0] -= fwd[0];
            mv[1] -= fwd[1];
        }
        if self.keys_held.contains(&'d') {
            mv[0] += right[0];
            mv[1] += right[1];
        }
        if self.keys_held.contains(&'a') {
            mv[0] -= right[0];
            mv[1] -= right[1];
        }
        let len = (mv[0] * mv[0] + mv[1] * mv[1]).sqrt();
        if len > 1e-4 {
            let speed = 22.0 * dt;
            self.cam_pan_uv[0] = (self.cam_pan_uv[0] + (mv[0] / len) * speed).clamp(-62.0, 62.0);
            self.cam_pan_uv[1] = (self.cam_pan_uv[1] + (mv[1] / len) * speed).clamp(-62.0, 62.0);
        }
    }

    fn sync_outdoor_animations(&mut self, time_secs: f32, physical: [u32; 2]) {
        if !self.outdoor_active {
            return;
        }
        let eye = self
            .active_camera(physical)
            .filter(|c| c.eye[3] > 0.5)
            .map(|c| glam::Vec3::new(c.eye[0], c.eye[1], c.eye[2]));
        let Some(ow) = self.outdoor_world.as_mut() else {
            return;
        };
        ow.animate(time_secs);
        if let Some(eye) = eye {
            ow.update_lod(eye);
        }
        if let Some((scene, _, _)) = self.loaded_scene.as_mut() {
            let mut shapes = scene.shapes.to_vec();
            for wm in &ow.windmills {
                if let (Some(dst), Some(src)) =
                    (shapes.get_mut(wm.shape_index), ow.scene.shapes.get(wm.shape_index))
                {
                    dst.placement.model = src.placement.model;
                }
            }
            if let Some(boat) = &ow.rowboat
                && let (Some(dst), Some(src)) = (
                    shapes.get_mut(boat.shape_index),
                    ow.scene.shapes.get(boat.shape_index),
                )
            {
                dst.placement.model = src.placement.model;
            }
            // Tree LOD meshes (and their batching order) come from the world.
            if let (Some(dst), Some(src)) = (
                shapes.get_mut(ow.tree_range.clone()),
                ow.scene.shapes.get(ow.tree_range.clone()),
            ) {
                dst.clone_from_slice(src);
            }
            scene.shapes = Arc::from(shapes);
        }
    }

    fn update_world_anchor(&mut self, physical: [u32; 2], scale: f32) {
        let Some((scene, _, _)) = &self.loaded_scene else {
            return;
        };
        let Some(cam) = self.active_camera(physical) else {
            return;
        };
        let target_id = self.selected_object.as_deref().unwrap_or("actor-investigator");
        if let Some(shape) = scene
            .shapes
            .iter()
            .find(|s| s.object.as_deref() == Some(target_id))
        {
            let top = glam::vec3(
                (shape.min[0] + shape.max[0]) * 0.5,
                shape.max[1] + 0.35,
                (shape.min[2] + shape.max[2]) * 0.5,
            );
            let world = shape.placement.model.transform_point3(top);
            let [px, py] = cam.project(world.to_array());
            let lw = physical[0] as f32 / scale;
            let lh = physical[1] as f32 / scale;
            self.engine.world_anchors.insert(
                "world_callout".into(),
                [
                    (px / scale).clamp(110.0, (lw - 110.0).max(110.0)),
                    (py / scale - 18.0).clamp(188.0, (lh - 132.0).max(188.0)),
                ],
            );
        }
    }

    fn append_rich_log(&mut self, bbcode: String) {
        self.log_counter += 1;
        let _ = self.engine.apply_patch(rge_ui::UiPatch::AppendChild {
            parent_id: "narrative_scroll".into(),
            node: rge_ui::UiNode {
                id: format!("dyn_log_{}", self.log_counter),
                kind: rge_ui::NodeKind::RichText,
                style: rge_ui::StylePatch {
                    font_size: Some(13.0),
                    line_height: Some(20.0),
                    color: Some(rge_ui::ColorSpec::Str("$text_light".into())),
                    ..Default::default()
                },
                text: Some(bbcode),
                ..Default::default()
            },
        });
        // Keep the scroll list bounded and auto-scroll toward the newest log entry
        if let Some(sc) = self.engine.doc.root.find_mut("narrative_scroll")
            && sc.children.len() > 40
        {
            let excess = sc.children.len() - 40;
            sc.children.drain(0..excess);
        }
        if let Some(node) = self
            .engine
            .last_layout
            .as_ref()
            .and_then(|l| l.get("narrative_scroll"))
        {
            let target_y = (node.content_height + 48.0 - node.layout_rect.h).max(0.0);
            self.engine
                .state
                .scroll_offsets
                .insert("narrative_scroll".into(), [0.0, target_y]);
        }
    }

    fn toggle_alt_theme(&mut self) {
        self.alt_theme_active = !self.alt_theme_active;
        let target_name = if self.alt_theme_active {
            "parchment_alt.theme.json"
        } else {
            "tactical.theme.json"
        };
        let path = self.engine.base_dir.join(target_name);
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(theme) = serde_json::from_str::<rge_ui::Theme>(&raw)
        {
            self.engine.swap_theme(theme);
            self.engine.set_data("theme.parchment", self.alt_theme_active);
            self.force_reload_gpu = true;
            let label = if self.alt_theme_active {
                "[gold]主题切换[/gold]：古卷羊皮纸"
            } else {
                "[gold]主题切换[/gold]：暗金黑曜石"
            };
            self.engine.push_toast(label, 2.0);
        }
    }

    fn command_hero_walk(&mut self, target_uv: [f32; 2]) {
        let Some((scene, _, _)) = &self.loaded_scene else {
            return;
        };
        if self.hero_base_models.is_empty() {
            return;
        }
        let b = scene.bounds;
        let clamped = [
            target_uv[0].clamp(b[0] + 0.5, b[2] - 0.5),
            target_uv[1].clamp(b[1] + 0.5, b[3] - 0.5),
        ];
        let du = clamped[0] - self.hero_pos_uv[0];
        let dv = clamped[1] - self.hero_pos_uv[1];
        let dist = (du * du + dv * dv).sqrt();
        if dist < 0.08 {
            return;
        }
        self.hero_target_uv = clamped;
        self.hero_yaw = du.atan2(dv);
        self.selected_object = Some("actor-investigator".into());
        let step_ft = (dist * 5.0).round().max(5.0) as i32;
        self.move_used_ft = (self.move_used_ft + step_ft).min(30);
        let rem = (30 - self.move_used_ft).max(0);
        self.engine
            .set_data("move.used", format!("移动 {}尺", self.move_used_ft));
        self.engine
            .set_data("move.rem", format!("剩余 {}尺", rem));
        self.engine.set_data(
            "callout.text",
            format!("移动至 ({:.1}, {:.1}) · 本步 {}尺", clamped[0], clamped[1], step_ft),
        );
        self.append_rich_log(format!(
            "• [b]战士[/b] 步向地图坐标 [gold]({:.1}, {:.1})[/gold]（消耗 {}尺，剩余 {}尺）。",
            clamped[0], clamped[1], step_ft, rem
        ));
        self.engine.push_toast(
            format!("[gold]移动中[/gold] → ({:.1}, {:.1}) · 剩余 {}尺", clamped[0], clamped[1], rem),
            1.6,
        );
    }

    fn is_hero_walking(&self) -> bool {
        let du = self.hero_target_uv[0] - self.hero_pos_uv[0];
        let dv = self.hero_target_uv[1] - self.hero_pos_uv[1];
        (du * du + dv * dv) > 0.0004
    }

    fn step_hero_walk(&mut self, dt: f32) {
        if self.hero_base_models.is_empty() || !self.is_hero_walking() {
            return;
        }
        let du = self.hero_target_uv[0] - self.hero_pos_uv[0];
        let dv = self.hero_target_uv[1] - self.hero_pos_uv[1];
        let dist = (du * du + dv * dv).sqrt();
        let speed = 5.5_f32;
        let bob = if dist <= speed * dt {
            self.hero_pos_uv = self.hero_target_uv;
            0.0
        } else {
            let step = (speed * dt) / dist;
            self.hero_pos_uv[0] += du * step;
            self.hero_pos_uv[1] += dv * step;
            (self.engine.state.time_secs * 15.0).sin().abs() * 0.14
        };
        let dx = self.hero_pos_uv[0] - self.hero_base_uv[0];
        let dz = self.hero_pos_uv[1] - self.hero_base_uv[1];
        let base_y = self.hero_ground_y(self.hero_base_uv[0], self.hero_base_uv[1]);
        let cur_y = self.hero_ground_y(self.hero_pos_uv[0], self.hero_pos_uv[1]);
        if let Some((scene, _, _)) = &mut self.loaded_scene {
            let mut shapes = scene.shapes.to_vec();
            let base_p = glam::vec3(self.hero_base_uv[0], base_y, self.hero_base_uv[1]);
            let rot = glam::Mat4::from_rotation_y(self.hero_yaw);
            for &(idx, base_model) in &self.hero_base_models {
                if let Some(sh) = shapes.get_mut(idx) {
                    let local = glam::Mat4::from_translation(-base_p) * base_model;
                    sh.placement.model = glam::Mat4::from_translation(glam::vec3(
                        self.hero_base_uv[0] + dx,
                        cur_y + bob,
                        self.hero_base_uv[1] + dz,
                    )) * rot
                        * local;
                }
            }
            scene.shapes = Arc::from(shapes);
        }
    }

    fn aim_target_world(&self, height: f32) -> [f32; 3] {
        let [hu, hv] = self.hero_pos_uv;
        if let Some([tu, tv]) = self.last_aim_uv {
            let du = tu - hu;
            let dv = tv - hv;
            if du * du + dv * dv > 2.25 {
                let gy = self.hero_ground_y(tu, tv);
                return [tu, gy + height, tv];
            }
        }
        if self.outdoor_active {
            // Dramatic default shot/spell sweeping across the shimmering village lake toward the pier & bridge!
            return [3.5, 0.8 + height, 14.5];
        }
        // Default dramatic shot/spell trajectory across the cathedral vault toward the archive gate
        if hu > 20.0 {
            [14.0, height, 25.0]
        } else {
            [22.4, height, 26.4]
        }
    }

    fn face_hero_toward(&mut self, target_uv: [f32; 2]) {
        if self.hero_base_models.is_empty() {
            return;
        }
        let du = target_uv[0] - self.hero_pos_uv[0];
        let dv = target_uv[1] - self.hero_pos_uv[1];
        if du * du + dv * dv < 0.01 {
            return;
        }
        self.hero_yaw = du.atan2(dv);
        let dx = self.hero_pos_uv[0] - self.hero_base_uv[0];
        let dz = self.hero_pos_uv[1] - self.hero_base_uv[1];
        let base_y = self.hero_ground_y(self.hero_base_uv[0], self.hero_base_uv[1]);
        let cur_y = self.hero_ground_y(self.hero_pos_uv[0], self.hero_pos_uv[1]);
        if let Some((scene, _, _)) = &mut self.loaded_scene {
            let mut shapes = scene.shapes.to_vec();
            let base_p = glam::vec3(self.hero_base_uv[0], base_y, self.hero_base_uv[1]);
            let rot = glam::Mat4::from_rotation_y(self.hero_yaw);
            for &(idx, base_model) in &self.hero_base_models {
                if let Some(sh) = shapes.get_mut(idx) {
                    let local = glam::Mat4::from_translation(-base_p) * base_model;
                    sh.placement.model = glam::Mat4::from_translation(glam::vec3(
                        self.hero_base_uv[0] + dx,
                        cur_y,
                        self.hero_base_uv[1] + dz,
                    )) * rot
                        * local;
                }
            }
            scene.shapes = Arc::from(shapes);
        }
    }

    fn cast_arcane_fireball(&mut self) {
        self.vfx_seed = self.vfx_seed.wrapping_add(17);
        let target = self.aim_target_world(0.55);
        self.face_hero_toward([target[0], target[2]]);
        let gy = self.hero_ground_y(self.hero_pos_uv[0], self.hero_pos_uv[1]);
        let origin = [self.hero_pos_uv[0], gy + 1.15, self.hero_pos_uv[1]];
        let now = self.engine.state.time_secs;
        let flight_dur = 0.65;
        self.active_vfx.push((
            agf_render::VfxEffect::ArcaneFireball {
                origin,
                target,
                start_sec: now,
                flight_dur,
                seed: self.vfx_seed,
            },
            now + 0.25 + flight_dur + 1.55,
        ));
        if self.sfx_fireball.is_none() {
            self.sfx_fireball = agf_assets::synth::render_sfx(
                &agf_assets::synth::preset_arcane_fireball(self.vfx_seed as u64),
                44_100,
            )
            .ok();
        }
        if let Some(pcm) = &self.sfx_fireball {
            let _ = self.audio.play_sfx(pcm);
        }
        self.recoil_shake = 0.45;
        self.engine.set_data("hero.ap_ratio", 0.35f32);
        self.engine.set_data(
            "callout.text",
            format!("烈焰火球！轰击 ({:.1}, {:.1})", target[0], target[2]),
        );
        self.append_rich_log(format!(
            "• [b]施法者[/b] 展开奥术法阵释放 [gold][b]【烈焰火球】[/b][/gold]！火球呼啸掠过殿堂，在 [gold]({:.1}, {:.1})[/gold] 爆裂造成 [red][b]28 点火焰伤害[/b][/red]（物理建模爆裂音效）。",
            target[0], target[2]
        ));
        self.engine.push_toast(
            "[gold]烈焰火球！[/gold] 奥术法阵 + 爆裂 HDR 冲击波",
            2.4,
        );
    }

    fn fire_coc_gunshot(&mut self) {
        self.vfx_seed = self.vfx_seed.wrapping_add(29);
        let target = self.aim_target_world(1.05);
        self.face_hero_toward([target[0], target[2]]);
        let du = target[0] - self.hero_pos_uv[0];
        let dv = target[2] - self.hero_pos_uv[1];
        let len = (du * du + dv * dv).sqrt().max(0.01);
        let gy = self.hero_ground_y(self.hero_pos_uv[0], self.hero_pos_uv[1]);
        let origin = [
            self.hero_pos_uv[0] + (du / len) * 0.48,
            gy + 1.20,
            self.hero_pos_uv[1] + (dv / len) * 0.48,
        ];
        let now = self.engine.state.time_secs;
        self.active_vfx.push((
            agf_render::VfxEffect::CocGunshot {
                origin,
                target,
                start_sec: now,
                seed: self.vfx_seed,
            },
            now + 2.25,
        ));
        if self.sfx_gunshot.is_none() {
            self.sfx_gunshot = agf_assets::synth::render_sfx(
                &agf_assets::synth::preset_coc_revolver_shot(self.vfx_seed as u64),
                44_100,
            )
            .ok();
        }
        if let Some(pcm) = &self.sfx_gunshot {
            let _ = self.audio.play_sfx(pcm);
        }
        self.recoil_shake = 1.0;
        self.engine.set_data(
            "callout.text",
            format!(".38 左轮开火！目标 ({:.1}, {:.1})", target[0], target[2]),
        );
        self.append_rich_log(format!(
            "• [b]调查员[/b] 扣动 [gold][b].38 左轮扳机[/b][/gold]！耀眼枪口火光照亮石室，黄金曳光弹击中 [gold]({:.1}, {:.1})[/gold] 溅起跳弹火星，硝烟弥漫。",
            target[0], target[2]
        ));
        self.engine.push_toast(
            "[gold]BANG![/gold] .38 左轮开火 · 全室火光 + 弹道 + 硝烟",
            2.2,
        );
    }

    fn set_adaptive_music(&mut self, enabled: bool) {
        self.music_enabled = enabled;
        self.engine.set_data("audio.music", enabled);
        if enabled {
            if !self.music_loaded {
                match agf_assets::synth::render_score(
                    &agf_assets::synth::preset_dungeon_score(),
                    agf_assets::synth::DEFAULT_SAMPLE_RATE,
                ) {
                    Ok(score) => {
                        if let Err(e) = self.audio.load_rendered_score(&score) {
                            eprintln!("[rge-audio] load score failed: {e:#}");
                        } else {
                            self.music_loaded = true;
                        }
                    }
                    Err(e) => eprintln!("[rge-audio] synth score failed: {e:#}"),
                }
            }
            if self.music_loaded {
                self.audio.set_mood(self.music_combat);
                self.audio.set_music_enabled(true);
                let _ = self.audio.start_music();
            }
            self.engine.push_toast(
                "[gold]纯数学物理建模配乐[/gold]：D-Dorian 鲁特琴 / 大提琴 / 教堂钟已开启",
                2.4,
            );
        } else {
            self.audio.set_music_enabled(false);
            self.engine.push_toast("[muted]物理建模配乐已淡出静音[/muted]", 1.6);
        }
    }

    fn handle_natural_move_intent(&mut self, text: &str) -> bool {
        let lower = text.to_lowercase();
        if text.contains("火球") || text.contains("法术") || lower.contains("fireball") {
            self.cast_arcane_fireball();
            return true;
        }
        if text.contains("开枪") || text.contains("左轮") || text.contains("射击") || lower.contains("gun") {
            self.fire_coc_gunshot();
            return true;
        }
        if text.contains("音乐") || text.contains("配乐") {
            self.set_adaptive_music(!self.music_enabled);
            return true;
        }
        if text.contains("黄昏") || text.contains("日落") || lower.contains("golden") {
            self.set_outdoor_time_of_day(crate::outdoor_world::TimeOfDay::GoldenHour);
            return true;
        }
        if text.contains("晴天") || text.contains("白天") || lower.contains("day") {
            self.set_outdoor_time_of_day(crate::outdoor_world::TimeOfDay::Daylight);
            return true;
        }
        if text.contains("晨雾") || text.contains("黎明") || lower.contains("dawn") {
            self.set_outdoor_time_of_day(crate::outdoor_world::TimeOfDay::MistyDawn);
            return true;
        }
        if text.contains("春") || lower.contains("spring") {
            if let Some(ow) = self.outdoor_world.as_mut() {
                ow.set_season(agf_core::season::Season::Spring);
                self.engine.push_toast(format!("[gold]四季切换[/gold]：{}", agf_core::season::Season::Spring.label_zh()), 2.0);
            }
            return true;
        }
        if text.contains("夏") || lower.contains("summer") {
            if let Some(ow) = self.outdoor_world.as_mut() {
                ow.set_season(agf_core::season::Season::Summer);
                self.engine.push_toast(format!("[gold]四季切换[/gold]：{}", agf_core::season::Season::Summer.label_zh()), 2.0);
            }
            return true;
        }
        if text.contains("秋") || text.contains("红叶") || lower.contains("autumn") {
            if let Some(ow) = self.outdoor_world.as_mut() {
                ow.set_season(agf_core::season::Season::Autumn);
                self.engine.push_toast(format!("[gold]四季切换[/gold]：{}", agf_core::season::Season::Autumn.label_zh()), 2.0);
            }
            return true;
        }
        if text.contains("冬") || text.contains("下雪") || lower.contains("winter") {
            if let Some(ow) = self.outdoor_world.as_mut() {
                ow.set_season(agf_core::season::Season::Winter);
                self.engine.push_toast(format!("[gold]四季切换[/gold]：{}", agf_core::season::Season::Winter.label_zh()), 2.0);
            }
            return true;
        }
        if text.contains("村落") || text.contains("野外") {
            self.switch_world_mode(true);
            return true;
        }
        if text.contains("地牢") || text.contains("档案室") {
            self.switch_world_mode(false);
            return true;
        }
        if self.hero_base_models.is_empty() {
            return false;
        }
        let [u, v] = self.hero_pos_uv;
        let dest = if text.contains("门") {
            Some([22.0, 26.5])
        } else if text.contains("前") || text.contains("北") || text.contains("上") {
            Some([u + 2.0, v])
        } else if text.contains("后") || text.contains("南") || text.contains("下") {
            Some([u - 2.0, v])
        } else if text.contains("左") || text.contains("西") {
            Some([u, v - 2.0])
        } else if text.contains("右") || text.contains("东") {
            Some([u, v + 2.0])
        } else {
            None
        };
        if let Some(d) = dest {
            self.command_hero_walk(d);
            return true;
        }
        false
    }

    fn dispatch_actions(&mut self, actions: Vec<UiAction>, physical: [u32; 2], scale: f32) {
        for act in actions {
            if !matches!(act, UiAction::ViewportHover { .. }) {
                eprintln!("[rge-ui action] {:?}", act);
                self.last_action_log.push(act.clone());
            }
            match act {
                UiAction::ViewportDrag { delta, .. } => {
                    self.cam_yaw_offset += delta[0] * 0.0085;
                    self.cam_pitch_offset = (self.cam_pitch_offset + delta[1] * 0.006).clamp(-0.55, 0.55);
                }
                UiAction::ViewportZoom { delta_y, .. } => {
                    self.cam_zoom = (self.cam_zoom * (1.0 - delta_y * 0.0018)).clamp(0.45, 2.2);
                    self.engine.set_data("viewport.zoom_val", self.cam_zoom);
                    self.engine.state.slider_values.insert("sld_zoom".into(), self.cam_zoom);
                }
                UiAction::ViewportClick { local_pos, .. } => {
                    let coords = [local_pos[0] * scale, local_pos[1] * scale];
                    let (picked, ground_pt) = match self.active_camera(physical) {
                        Some(cam) => {
                            if let Some((scene, _, _)) = self.loaded_scene.as_ref() {
                                let obj = cam.pick(scene, coords).and_then(|s| s.object.clone());
                                let b = scene.bounds;
                                let g = cam.ground(coords).filter(|p| {
                                    p[0] >= b[0] && p[1] >= b[1] && p[0] <= b[2] && p[1] <= b[3]
                                });
                                (obj, g)
                            } else {
                                (None, None)
                            }
                        }
                        None => (None, None),
                    };
                    if let Some(obj_id) = picked {
                        if let Some(pt) = ground_pt {
                            self.last_aim_uv = Some(pt);
                        }
                        let friendly = match obj_id.as_str() {
                            "archive-gate" => "东塔档案室侧门（红木锁门）",
                            "actor-investigator" => "调查员 · 战士 Lv.3",
                            "arcane-obelisk" => "符文黑曜石方尖碑（奥术冷光）",
                            "cliffside-castle-keep" => "悬崖石堡要塞（中世纪红旗主塔）",
                            "tudor-tavern" => "都铎半木酒馆（悬挑二层）",
                            "tudor-smithy" => "村落铁匠铺（半木石基）",
                            "tudor-manor" => "溪谷庄园民居（半木结构）",
                            "lakeside-cottage-south" | "lakeside-cottage-north" | "fisherman-cottage" => "湖畔茅草农舍",
                            "hillside-windmill-1" | "hillside-windmill-2" => "山坡风车（实时旋转帆叶）",
                            "lakeside-wooden-pier" => "湖畔木栈桥与渔灯",
                            "moored-rowboat" => "系泊木舟（随波轻晃）",
                            "river-stone-bridge" => "河谷石拱桥",
                            "village-stone-well" => "村落石砌水井",
                            "village-hearth" => "村口广场篝火盆",
                            id if id.starts_with("wooden-cart") => "乡村木轮手推车",
                            id if id.starts_with("dungeon-brazier") => "锻铜火盆（程序化 3D + 实时火焰）",
                            id if id.starts_with("gothic-pillar") => "哥特槽纹石柱（程序化 PBR）",
                            other => other,
                        };
                        self.selected_object = Some(obj_id.clone());
                        self.engine
                            .set_data("callout.text", format!("已锁定：{friendly}"));
                        self.engine
                            .push_toast(format!("[gold]3D 射线拾取[/gold]：{friendly}"), 2.2);
                    } else if let Some(pt) = ground_pt {
                        self.last_aim_uv = Some(pt);
                        self.command_hero_walk(pt);
                    }
                }
                UiAction::ValueChanged {
                    action: Some(cmd),
                    value,
                    ..
                } => {
                    if cmd == "viewport.sun_azimuth" {
                        self.sun_azimuth = value;
                        self.engine.set_data("viewport.sun_val", value);
                    } else if cmd == "viewport.zoom" {
                        self.cam_zoom = value.clamp(0.45, 2.2);
                        self.engine.set_data("viewport.zoom_val", self.cam_zoom);
                    } else if cmd == "viewport.bloom" {
                        self.bloom_intensity = value.clamp(0.0, 1.5);
                        self.engine.set_data("viewport.bloom_val", self.bloom_intensity);
                    }
                }
                UiAction::CheckedChanged {
                    action: Some(cmd),
                    checked,
                    ..
                } => {
                    if cmd == "viewport.mode_3d" {
                        self.scene_profile = if checked { Mode::Diorama } else { Mode::Map };
                        self.engine.set_data("viewport.mode_3d", checked);
                        self.engine.push_toast(
                            if checked {
                                "[gold]投影切换[/gold]：3D 立体箱庭"
                            } else {
                                "[gold]投影切换[/gold]：2D 战术俯视"
                            },
                            1.8,
                        );
                    } else if cmd == "viewport.shadows" {
                        self.shadows_enabled = checked;
                        self.engine.set_data("viewport.shadows", checked);
                    } else if cmd == "viewport.outdoor_village" {
                        self.switch_world_mode(checked);
                    } else if cmd == "viewport.ue5_hdr" {
                        self.ue5_hdr_enabled = checked;
                        self.engine.set_data("viewport.ue5_hdr", checked);
                        self.engine.push_toast(
                            if checked {
                                "[gold]UE5 电影光效[/gold]：16 动态光 + Dual-Kawase Bloom + ACES 已开启"
                            } else {
                                "[muted]已切换为经典 SDR 基础光照[/muted]"
                            },
                            2.0,
                        );
                    } else if cmd == "audio.music" {
                        self.set_adaptive_music(checked);
                    } else if cmd == "audio.combat" {
                        self.music_combat = checked;
                        self.engine.set_data("audio.combat", checked);
                        self.audio.set_mood(checked);
                        if checked && !self.music_enabled {
                            self.set_adaptive_music(true);
                        } else {
                            self.engine.push_toast(
                                if checked {
                                    "[red]情绪变奏[/red]：切入战斗分轨（战鼓 + 铜管号角平滑渐入）"
                                } else {
                                    "[gold]情绪变奏[/gold]：回归地牢探索分轨（鲁特琴 + 长笛）"
                                },
                                2.2,
                            );
                        }
                    } else if cmd == "theme.parchment" {
                        if checked != self.alt_theme_active {
                            self.toggle_alt_theme();
                        }
                    }
                }
                UiAction::Click {
                    action: Some(cmd), ..
                } => match cmd.as_str() {
                    "ui.toggle_inspector" => {
                        self.inspector_open = !self.inspector_open;
                    }
                    "ui.toggle_debug" => {
                        let any = self.debug.any();
                        self.debug = if any {
                            DebugOverlay::default()
                        } else {
                            DebugOverlay::parse("all")
                        };
                    }
                    "ui.toggle_theme" => {
                        self.toggle_alt_theme();
                    }
                    "viewport.cycle_tod" => {
                        let next = self
                            .outdoor_world
                            .as_ref()
                            .map(|w| w.time_of_day.next())
                            .unwrap_or(crate::outdoor_world::TimeOfDay::Daylight);
                        self.set_outdoor_time_of_day(next);
                    }
                    "combat.cast_fireball" => {
                        self.cast_arcane_fireball();
                    }
                    "combat.coc_gunshot" | "combat.attack.bow" => {
                        self.fire_coc_gunshot();
                    }
                    "combat.attack" | "combat.attack.longsword" => {
                        if self.sfx_sword.is_none() {
                            self.sfx_sword = agf_assets::synth::render_sfx(
                                &agf_assets::synth::preset_steel_sword_clash(77),
                                44_100,
                            )
                            .ok();
                        }
                        if let Some(pcm) = &self.sfx_sword {
                            let _ = self.audio.play_sfx(pcm);
                        }
                        self.hero_hp = (self.hero_hp - 2).max(2);
                        let ratio = self.hero_hp as f32 / 12.0;
                        self.engine
                            .set_data("hero.hp_text", format!("生命 {} / 12", self.hero_hp));
                        self.engine.set_data("hero.hp_ratio", ratio);
                        self.engine.set_data("hero.ap_ratio", (ratio * 0.9 + 0.1).min(1.0));
                        self.append_rich_log(
                            "• [b]战士[/b] 挥舞 [gold]【长剑】[/gold] 猛击！命中 [b]18[/b]，造成 [red][b]9 点挥砍伤害[/b][/red]（反击受创 -2 HP）。".into(),
                        );
                        self.engine.push_toast("[red]剑锋交击！[/red] 造成 [b]9[/b] 伤害 · 受反击 [red]-2 HP[/red]", 2.2);
                    }
                    "combat.heal" | "combat.second_wind" => {
                        let before = self.hero_hp;
                        self.hero_hp = (self.hero_hp + 4).min(12);
                        let healed = self.hero_hp - before;
                        let ratio = self.hero_hp as f32 / 12.0;
                        self.engine
                            .set_data("hero.hp_text", format!("生命 {} / 12", self.hero_hp));
                        self.engine.set_data("hero.hp_ratio", ratio);
                        self.engine.set_data("hero.ap_ratio", 1.0);
                        self.append_rich_log(format!(
                            "• [b]战士[/b] 发动 [green][b]【回气】[/b][/green]，恢复 [green]+{healed} 生命[/green]（当前 {}/12）。",
                            self.hero_hp
                        ));
                        self.engine.push_toast(format!("[green]回气生效[/green]：恢复 +{healed} 生命值"), 2.0);
                    }
                    "combat.end_turn" => {
                        self.round_num += 1;
                        self.move_used_ft = 0;
                        self.engine.set_data("move.used", "移动 0尺");
                        self.engine.set_data("move.rem", "剩余 30尺");
                        self.engine
                            .set_data("round.label", format!("第 {} 轮", self.round_num));
                        self.append_rich_log(format!(
                            "• [gold][b]进入第 {} 轮[/b][/gold] — 先攻序列与 30尺移动力已刷新。",
                            self.round_num
                        ));
                        self.engine.push_toast(format!("[gold]第 {} 轮开始[/gold]", self.round_num), 1.8);
                    }
                    "intent.send" => {
                        let txt = self
                            .engine
                            .state
                            .input_values
                            .get("free_input")
                            .cloned()
                            .unwrap_or_default();
                        if !txt.trim().is_empty() {
                            self.append_rich_log(format!("• [gold]玩家意图[/gold]：{txt}"));
                            self.engine
                                .state
                                .input_values
                                .insert("free_input".into(), String::new());
                            self.engine.state.input_cursors.remove("free_input");
                            if !self.handle_natural_move_intent(&txt) {
                                self.engine.push_toast("[green]自由意图已提交[/green]", 1.8);
                            }
                        }
                    }
                    other if other.starts_with("item.inspect:") => {
                        let item = other.trim_start_matches("item.inspect:");
                        self.engine.push_toast(format!("[gold]检视装备[/gold]：{item}"), 2.0);
                    }
                    _ => {}
                },
                UiAction::InputSubmit { id, text, .. } if id == "free_input" => {
                    if !text.trim().is_empty() {
                        self.append_rich_log(format!("• [gold]玩家意图[/gold]：{text}"));
                        self.engine
                            .state
                            .input_values
                            .insert("free_input".into(), String::new());
                        self.engine.state.input_cursors.remove("free_input");
                        if !self.handle_natural_move_intent(&text) {
                            self.engine.push_toast("[green]自由意图已提交[/green]", 1.8);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn push_actions(log: &mut Vec<UiAction>, actions: Vec<UiAction>) {
    for act in actions {
        if !matches!(act, UiAction::ViewportHover { .. }) {
            eprintln!("[rge-ui action] {:?}", act);
            log.push(act);
        }
    }
}

fn copy_to_clipboard(text: &str) {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        if let Ok(mut child) = std::process::Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
    }
}

fn read_from_clipboard() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste").output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

impl ApplicationHandler for UiWindowApp {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = if self.engine.doc.title.is_empty() {
            "RGE UI Engine"
        } else {
            &self.engine.doc.title
        };
        let [dw, dh] = self.engine.doc.design_size;
        let result = (|| -> Result<NativeUiWindow> {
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
            let backdrop = load_backdrop(
                &renderer.gpu.device,
                &renderer.gpu.queue,
                self.backdrop_path.as_deref(),
            )?;
            window.request_redraw();
            Ok(NativeUiWindow {
                window,
                surface,
                config,
                renderer,
                backdrop,
                pointer_logical: [0., 0.],
            })
        })();
        match result {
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
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::CursorMoved { position, .. } => {
                let pos = [position.x as f32 / scale, position.y as f32 / scale];
                win.pointer_logical = pos;
                let sz = win.window.inner_size();
                let acts = self.engine.handle_event(UiEvent::PointerMove { pos });
                self.dispatch_actions(acts, [sz.width, sz.height], scale);
                self.dirty = true;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let pos = win.pointer_logical;
                let sz = win.window.inner_size();
                let ev = match state {
                    ElementState::Pressed => UiEvent::PointerDown { pos },
                    ElementState::Released => UiEvent::PointerUp { pos },
                };
                let acts = self.engine.handle_event(ev);
                if let Some(rect) = self.engine.ime_cursor_rect() {
                    win.window.set_ime_allowed(true);
                    win.window.set_ime_cursor_area(
                        LogicalPosition::new(rect.x, rect.y),
                        LogicalSize::new(rect.w, rect.h),
                    );
                } else {
                    win.window.set_ime_allowed(false);
                }
                self.dispatch_actions(acts, [sz.width, sz.height], scale);
                self.dirty = true;
                self.next_redraw_at = Instant::now();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let sz = win.window.inner_size();
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => [x * 32., y * 32.],
                    MouseScrollDelta::PixelDelta(p) => [p.x as f32 / scale, p.y as f32 / scale],
                };
                let acts = self.engine.handle_event(UiEvent::Wheel {
                    pos: win.pointer_logical,
                    delta: d,
                });
                self.dispatch_actions(acts, [sz.width, sz.height], scale);
                self.dirty = true;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                if let Key::Character(ref ch) = event.logical_key
                    && let Some(c) = ch.to_lowercase().chars().next()
                {
                    self.keys_held.remove(&c);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if self.engine.state.focused.is_none()
                    && let Key::Character(ref ch) = event.logical_key
                    && let Some(c) = ch.to_lowercase().chars().next()
                {
                    if matches!(c, 'w' | 'a' | 's' | 'd') {
                        self.keys_held.insert(c);
                    } else if c == 'y' && !event.repeat && self.outdoor_active {
                        if let Some(ow) = self.outdoor_world.as_mut() {
                            let s = ow.cycle_season();
                            self.engine.push_toast(
                                format!("[gold]四季切换[/gold]：{}", s.label_zh()),
                                2.0,
                            );
                        }
                    }
                }
                let sz = win.window.inner_size();
                let shift = self.modifiers.shift_key();
                let cmd = self.modifiers.super_key() || self.modifiers.control_key();
                match event.logical_key {
                    Key::Named(NamedKey::F2) => {
                        let any = self.debug.any();
                        self.debug = if any {
                            DebugOverlay::default()
                        } else {
                            DebugOverlay::parse("all")
                        };
                    }
                    Key::Named(NamedKey::F3) => {
                        self.inspector_open = !self.inspector_open;
                    }
                    Key::Named(NamedKey::Escape) => {
                        let acts = self.engine.handle_event(UiEvent::Escape);
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::Backspace) => {
                        let acts = self.engine.handle_event(UiEvent::Backspace);
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::Delete) => {
                        let acts = self.engine.handle_event(UiEvent::DeleteForward);
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::ArrowLeft) => {
                        let acts = self.engine.handle_event(UiEvent::MoveCursor {
                            delta: -1,
                            select: shift,
                        });
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        let acts = self.engine.handle_event(UiEvent::MoveCursor {
                            delta: 1,
                            select: shift,
                        });
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::Home) => {
                        let acts = self
                            .engine
                            .handle_event(UiEvent::MoveHome { select: shift });
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::End) => {
                        let acts = self
                            .engine
                            .handle_event(UiEvent::MoveEnd { select: shift });
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Named(NamedKey::Enter) => {
                        let acts = self.engine.handle_event(UiEvent::Enter { shift });
                        self.dispatch_actions(acts, [sz.width, sz.height], scale);
                    }
                    Key::Character(ref ch) if cmd => match ch.to_lowercase().as_str() {
                        "a" => {
                            let acts = self.engine.handle_event(UiEvent::SelectAll);
                            push_actions(&mut self.last_action_log, acts);
                        }
                        "c" => {
                            if let Some(fid) = self.engine.state.focused.clone()
                                && let Some(sel) = self.engine.state.selected_text(&fid)
                            {
                                copy_to_clipboard(&sel);
                            }
                        }
                        "x" => {
                            let acts = self.engine.handle_event(UiEvent::Cut);
                            for a in &acts {
                                if let UiAction::ClipboardCopy { text } = a {
                                    copy_to_clipboard(text);
                                }
                            }
                            push_actions(&mut self.last_action_log, acts);
                        }
                        "v" => {
                            if let Some(clip) = read_from_clipboard() {
                                let acts =
                                    self.engine.handle_event(UiEvent::Paste { text: clip });
                                push_actions(&mut self.last_action_log, acts);
                            }
                        }
                        _ => {}
                    },
                    _ => {
                        if !cmd
                            && let Some(text) = event.text
                            && !text.chars().all(|c| c.is_control())
                        {
                            let acts = self.engine.handle_event(UiEvent::TextInput {
                                text: text.to_string(),
                            });
                            push_actions(&mut self.last_action_log, acts);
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
                let acts = self.engine.handle_event(ev);
                push_actions(&mut self.last_action_log, acts);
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
                self.engine.tick(dt);
                self.recoil_shake = (self.recoil_shake - dt * 6.0).max(0.0);
                let now_t = self.engine.state.time_secs;
                self.active_vfx.retain(|(_, exp)| now_t <= *exp);
                self.step_wasd_pan(dt);
                let lod_size = self
                    .window
                    .as_ref()
                    .map(|w| w.window.inner_size())
                    .map_or([1, 1], |s| [s.width.max(1), s.height.max(1)]);
                self.sync_outdoor_animations(now_t, lod_size);
                self.step_hero_walk(dt);
                self.poll_hot_reload();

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
                let _ = win;
                self.update_world_anchor(physical, scale);
                let collect_ui = self.inspector_open || agf_core::perf::is_enabled();
                self.engine.collect_stats = collect_ui;
                let t_ui0 = Instant::now();
                let mut display = self.engine.render_frame(logical, scale, self.debug);
                if collect_ui {
                    let u = self.engine.last_frame_stats();
                    agf_core::perf::record_span_ms("ui.layout", u.layout_ms);
                    agf_core::perf::record_span_ms("ui.paint", u.paint_ms);
                }
                if self.inspector_open {
                    let mut st = prev_stats;
                    let u = self.engine.last_frame_stats();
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
                    self.engine.append_inspector_hud(&mut display, &metrics);
                }
                self.last_ui_ms = t_ui0.elapsed().as_secs_f32() * 1000.;
                let active_cam = self.active_camera(physical);
                let Some(win) = self.window.as_mut() else {
                    return;
                };

                win.renderer.time_seconds = self.engine.state.time_secs;
                let particles = self.outdoor_world.as_ref()
                    .filter(|_| self.outdoor_active && self.loaded_scene.is_some())
                    .and_then(|world| world.particles.clone());
                win.renderer.set_world_particles(particles);
                if let Some((_, env, _)) = &self.loaded_scene {
                    if let (true, Some(ow)) = (self.outdoor_active, &self.outdoor_world) {
                        win.renderer.set_outdoor(Some(Arc::clone(&ow.outdoor)));
                        win.renderer.set_surface(ow.surface.clone());
                        let mut e = ow.environment;
                        e.azimuth = self.sun_azimuth;
                        e.shadows = self.shadows_enabled;
                        win.renderer.environment = Some(e);
                        win.renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
                        win.renderer.set_lighting_ext(ow.lighting_ext.clone());
                        win.renderer.set_season(ow.season);
                        let mut pfx = ow.post_fx;
                        pfx.enabled = self.ue5_hdr_enabled;
                        pfx.bloom_intensity = self.bloom_intensity;
                        win.renderer.set_post_fx(pfx);
                        let mut all_vfx = ow.base_vfx.clone();
                        all_vfx.extend(self.active_vfx.iter().map(|(v, _)| *v));
                        win.renderer.set_vfx(all_vfx);
                    } else if let (true, Some(rig)) = (self.ue5_hdr_enabled, &self.creative_rig) {
                        win.renderer.set_outdoor(None);
                        win.renderer.set_surface(agf_render::Surface::default());
                        let mut e = rig.environment;
                        e.azimuth = self.sun_azimuth;
                        e.shadows = self.shadows_enabled;
                        win.renderer.environment = Some(e);
                        win.renderer.clear_rgba = rig.clear_rgba;
                        win.renderer.set_lighting_ext(rig.lighting_ext.clone());
                        win.renderer.set_season(agf_core::season::SeasonState::default());
                        let mut pfx = rig.post_fx;
                        pfx.bloom_intensity = self.bloom_intensity;
                        win.renderer.set_post_fx(pfx);
                        let mut all_vfx = rig.base_vfx.clone();
                        all_vfx.extend(self.active_vfx.iter().map(|(v, _)| *v));
                        win.renderer.set_vfx(all_vfx);
                    } else {
                        win.renderer.set_outdoor(None);
                        win.renderer.set_surface(agf_render::Surface::default());
                        if let Some((mut e, clear)) = *env {
                            e.azimuth = self.sun_azimuth;
                            e.shadows = self.shadows_enabled;
                            win.renderer.environment = Some(e);
                            win.renderer.clear_rgba = clear;
                        }
                        win.renderer.set_lighting_ext(agf_render::SceneLightingExt::default());
                        win.renderer.set_season(agf_core::season::SeasonState::default());
                        win.renderer.set_post_fx(agf_render::PostFx::default());
                        win.renderer.set_vfx(self.active_vfx.iter().map(|(v, _)| *v).collect());
                    }
                    if let Some(cam) = active_cam {
                        win.renderer.camera = Some(cam);
                    }
                }
                let t_gpu0 = Instant::now();
                let mut extra_vp: HashMap<String, (&wgpu::TextureView, [u32; 2])> = HashMap::new();
                if let Some((_, view, sz)) = &win.backdrop {
                    extra_vp.insert("main".into(), (view, *sz));
                }
                let target = frame.texture.create_view(&Default::default());
                let force_reload = std::mem::take(&mut self.force_reload_gpu);
                match win.renderer.draw_rge_ui(
                    self.loaded_scene
                        .as_ref()
                        .map(|(s, _, _)| (s, self.scene_profile)),
                    &display,
                    &self.engine.theme,
                    &self.engine.base_dir,
                    &self.engine.text,
                    Color::rgba(0.05, 0.06, 0.08, 1.),
                    &extra_vp,
                    Some(&target),
                    force_reload,
                ) {
                    Ok(ticket) => {
                        {
                            let _perf_pres = agf_core::perf::span("present_wait");
                            win.window.pre_present_notify();
                            win.renderer.gpu.queue.present(frame);
                        }
                        let gpu_ms = t_gpu0.elapsed().as_secs_f32() * 1000.;
                        let frame_work_ms = now.elapsed().as_secs_f64() * 1000.;
                        self.last_gpu_ms = gpu_ms;
                        if dt > 0.0005 {
                            self.fps_smooth = self.fps_smooth * 0.88 + (1.0 / dt).min(240.0) * 0.12;
                        }
                        if self.frame_history_ms.len() >= 60 {
                            self.frame_history_ms.pop_front();
                        }
                        self.frame_history_ms.push_back(frame_work_ms as f32);
                        if let Some(target_frames) = self.live_test_frames {
                            self.live_frame_ms.push(frame_work_ms);
                            let idx = self.live_frame_ms.len();
                            // Inject real pointer sweep + modal click + resume click inside the live window
                            if idx == 15
                                && let Some(pos) = self
                                    .engine
                                    .last_layout
                                    .as_ref()
                                    .and_then(|l| l.get("btn_system"))
                                    .map(|n| n.layout_rect.center())
                            {
                                let a = self.engine.handle_event(UiEvent::PointerDown { pos });
                                let b = self.engine.handle_event(UiEvent::PointerUp { pos });
                                push_actions(&mut self.last_action_log, a);
                                push_actions(&mut self.last_action_log, b);
                                self.dirty = true;
                            } else if idx == 30
                                && let Some(pos) = self
                                    .engine
                                    .last_layout
                                    .as_ref()
                                    .and_then(|l| l.get("btn_resume"))
                                    .map(|n| n.layout_rect.center())
                            {
                                let a = self.engine.handle_event(UiEvent::PointerDown { pos });
                                let b = self.engine.handle_event(UiEvent::PointerUp { pos });
                                push_actions(&mut self.last_action_log, a);
                                push_actions(&mut self.last_action_log, b);
                                self.dirty = true;
                            } else if idx == 45
                                && let Some(pos) = self
                                    .engine
                                    .last_layout
                                    .as_ref()
                                    .and_then(|l| l.get("ico_drawer"))
                                    .map(|n| n.layout_rect.center())
                            {
                                // Click directly on the icon child inside btn_drawer to test bubbling!
                                let a = self.engine.handle_event(UiEvent::PointerDown { pos });
                                let b = self.engine.handle_event(UiEvent::PointerUp { pos });
                                push_actions(&mut self.last_action_log, a);
                                push_actions(&mut self.last_action_log, b);
                                self.dirty = true;
                            }
                            if idx >= target_frames {
                                let mut sorted = self.live_frame_ms.clone();
                                sorted.sort_by(|a, b| a.total_cmp(b));
                                let p50 = sorted[sorted.len() / 2];
                                let p95 = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
                                eprintln!(
                                    "RGE_UI_LIVE_BENCH frames={} p50_ms={:.2} p95_ms={:.2} actions={}",
                                    idx,
                                    p50,
                                    p95,
                                    self.last_action_log.len()
                                );
                                if let Some(probe_path) = &self.probe {
                                    let _ = win
                                        .renderer
                                        .gpu
                                        .wait(ticket)
                                        .and_then(|()| win.renderer.capture())
                                        .and_then(|cap| cap.save(probe_path));
                                }
                                events.exit();
                                return;
                            }
                        } else if let Some(probe_path) = &self.probe {
                            let res = win
                                .renderer
                                .gpu
                                .wait(ticket)
                                .and_then(|()| win.renderer.capture())
                                .and_then(|cap| cap.save(probe_path));
                            if let Err(e) = res {
                                self.error = Some(e);
                            }
                            events.exit();
                        }
                    }
                    Err(e) => {
                        eprintln!("[rge-ui] render error: {e:#}");
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        let needs_anim = !self.engine.theme.shaders.is_empty()
            || self.engine.state.is_animating()
            || self.is_hero_walking()
            || self.creative_rig.is_some()
            || self.outdoor_active
            || !self.keys_held.is_empty()
            || !self.active_vfx.is_empty()
            || self.recoil_shake > 0.001
            || self.inspector_open;
        if (self.dirty || needs_anim) && now >= self.next_redraw_at {
            if let Some(win) = &self.window {
                win.window.request_redraw();
            }
            self.next_redraw_at = now + Duration::from_millis(16);
        }
        let wake = if self.dirty || needs_anim {
            self.next_redraw_at
        } else {
            now + Duration::from_millis(250)
        };
        events.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}
