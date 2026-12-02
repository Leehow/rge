//! Headless Persistent GPU Session for autonomous Coding-Agent visual iteration (`agf mcp`).
//!
//! Keeps a single offscreen `wgpu` device, `UiRenderer`, fonts, textures, and optional 3D scene
//! resident in memory with ZERO native window popups. Each `patch -> render -> visual_probe`
//! cycle completes in a few milliseconds, giving Coding Agents a Playwright-MCP-grade closed loop
//! plus real framebuffer Visual-to-Code telemetry (`visual_probe`, `som`, `diff_mockup`).

use crate::ui_host::{load_backdrop, load_optional_scene};
use agf_core::{Camera, Mode, Scene};
use agf_render::{Graphics, Renderer};
use anyhow::{Context, Result, bail};
use rge_ui::{
    Color, DebugOverlay, SemanticSnapshot, StylePatch, Theme, UiDocument, UiEngine, UiEvent,
    UiPatch, VisualProbeReport, WorldObjectProjection, agent,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    time::Instant,
};

struct ActiveDoc {
    ui_path: PathBuf,
    theme_path: Option<PathBuf>,
    engine: UiEngine,
    logical: [f32; 2],
    scale: f32,
    physical: [u32; 2],
    scene_profile: Mode,
    loaded_scene: Option<(
        Scene,
        Option<(agf_render::Environment, [f64; 4])>,
        Option<agf_core::camera::Pose>,
    )>,
    creative_rig: Option<crate::creative::DungeonCreativeRig>,
    outdoor_world: Option<crate::outdoor_world::RivervaleWorld>,
    active_vfx: Vec<agf_render::VfxEffect>,
    entity_labels: BTreeMap<String, String>,
    backend_revision: Option<u64>,
    backdrop: Option<(wgpu::Texture, wgpu::TextureView, [u32; 2])>,
    cam_yaw_offset: f32,
    cam_pitch_offset: f32,
    cam_zoom: f32,
    undo_stack: Vec<(UiDocument, Theme)>,
    last_rgba: Vec<u8>,
    last_snapshot: Option<SemanticSnapshot>,
    last_probe: Option<VisualProbeReport>,
    theme_dirty: bool,
    force_reload_gpu: bool,
    shot_seq: u64,
}

/// Stateful, silent background GPU rendering session controlled by Coding Agents via MCP or JSON-RPC.
pub struct AgentUiSession {
    renderer: Option<Renderer>,
    doc: Option<ActiveDoc>,
    resident: crate::resident_session::ResidentSession,
    audio: crate::music::AdaptiveAudioEngine,
    temp_dir: PathBuf,
}

impl Default for AgentUiSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentUiSession {
    pub fn new() -> Self {
        let temp_dir = std::env::temp_dir().join(format!("rge-agent-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        Self {
            renderer: None,
            doc: None,
            resident: crate::resident_session::ResidentSession::new(),
            audio: crate::music::AdaptiveAudioEngine::new(),
            temp_dir,
        }
    }

    /// Dispatch a resident world/hot-reload command (`load_world`, `set`, `reload`, `capture`,
    /// `status`, `release_gpu`). GPU ticket is held strictly per-capture and released on idle.
    pub fn world_command(&mut self, command: &str, args: &Value) -> Result<Value> {
        self.resident.dispatch(command, args)
    }

    /// `rge_build_candidate`: Deterministically build 3D mesh GLB, PBR material maps,
    /// procedural SFX WAV, or pure-math adaptive music score into an immutable candidate revision.
    pub fn build_candidate(&mut self, args: &Value) -> Result<Value> {
        crate::creative::build_candidate(args)
    }

    /// `rge_preview`: Unified multi-domain closed-loop preview (`mesh` 2x2 turntable,
    /// `vfx` 2x3 muted temporal storyboard, or `audio` acoustic probe + spectrogram PNG).
    pub fn preview(&mut self, args: &Value) -> Result<Value> {
        let kind = args["kind"].as_str().unwrap_or("vfx");
        match kind {
            "mesh" => {
                let renderer = self.ensure_renderer([512, 512])?;
                crate::creative::preview_mesh_turntable(renderer, args)
            }
            "vfx" => {
                let renderer = self.ensure_renderer([560, 340])?;
                crate::creative::preview_vfx_storyboard(renderer, args)
            }
            "audio" => {
                let mut build_args = args.clone();
                if build_args.get("kind").is_none() || build_args["kind"] == "audio" {
                    build_args["kind"] = if args["preset"].as_str() == Some("dungeon_score")
                        || args.get("score").is_some()
                    {
                        json!("score")
                    } else {
                        json!("sfx")
                    };
                }
                crate::creative::build_candidate(&build_args)
            }
            other => anyhow::bail!("unsupported rge_preview kind `{other}` (expected mesh, vfx, or audio)"),
        }
    }

    /// `rge_audio_play`: Trigger live host audio audition for human quality verification.
    pub fn audio_play(&mut self, args: &Value) -> Result<Value> {
        crate::creative::audio_play(&mut self.audio, args)
    }

    fn ensure_renderer(&mut self, physical: [u32; 2]) -> Result<&mut Renderer> {
        if let Some(r) = self.renderer.as_mut() {
            if r.size != physical {
                r.resize(physical)?;
            }
            return Ok(self.renderer.as_mut().unwrap());
        }
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        let gpu = Graphics::connect(&instance, None).context("GPU_UNAVAILABLE")?;
        let renderer = Renderer::new(gpu, physical, None)?;
        self.renderer = Some(renderer);
        Ok(self.renderer.as_mut().unwrap())
    }

    /// `rge_open`: Load a `.ui.json` document (plus optional theme, viewport size, 3D scene/snapshot,
    /// or static backdrop) into the persistent silent GPU session.
    pub fn open(&mut self, args: &Value) -> Result<Value> {
        let t0 = Instant::now();
        let ui_str = args["ui"]
            .as_str()
            .context("rge_open requires `ui` path to a .ui.json file")?;
        let ui_path = PathBuf::from(ui_str);
        let theme_override = args["theme"].as_str().map(PathBuf::from);
        let mut engine = UiEngine::load_files(&ui_path, theme_override.as_deref())?;
        let theme_path = theme_override.or_else(|| {
            engine
                .doc
                .theme
                .as_ref()
                .map(|rel| engine.base_dir.join(rel))
        });

        let w = args["width"]
            .as_f64()
            .map(|v| v as f32)
            .unwrap_or(engine.doc.design_size[0] as f32);
        let h = args["height"]
            .as_f64()
            .map(|v| v as f32)
            .unwrap_or(engine.doc.design_size[1] as f32);
        let scale = args["scale"].as_f64().map(|v| v as f32).unwrap_or(2.0);
        let physical = [
            (w * scale).round().max(1.) as u32,
            (h * scale).round().max(1.) as u32,
        ];

        let scene_profile = match args["scene_profile"].as_str() {
            Some("2d") => Mode::Map,
            _ => Mode::Diorama,
        };
        let scene_project = args["scene_project"].as_str().map(PathBuf::from);
        let scene_snapshot = args["scene_snapshot"].as_str().map(PathBuf::from);
        let world_preset = args["world"].as_str();
        let mut outdoor_world = None;
        let mut loaded_scene = if world_preset == Some("village") {
            let tod = args["time_of_day"]
                .as_str()
                .map(crate::outdoor_world::TimeOfDay::parse)
                .unwrap_or(crate::outdoor_world::TimeOfDay::Daylight);
            let mut w = crate::outdoor_world::build_rivervale_world(tod)?;
            if let Some(h) = args["hour"].as_f64().or_else(|| args["time_of_day"].as_f64()) {
                w.set_hour(h as f32);
            }
            if let Some(arr) = args["cam_focus"].as_array()
                && arr.len() >= 3
            {
                w.default_pose.focus = agf_core::camera::Focus {
                    u: arr[0].as_f64().unwrap_or(1.5) as f32,
                    v: arr[1].as_f64().unwrap_or(4.0) as f32,
                    h: arr[2].as_f64().unwrap_or(3.2) as f32,
                };
            }
            if let Some(d) = args["cam_distance"].as_f64() {
                w.default_pose.distance = d as f32;
            }
            if let Some(y) = args["cam_yaw"].as_f64() {
                w.default_pose.yaw_rad = y as f32;
            }
            if let Some(p) = args["cam_pitch"].as_f64() {
                w.default_pose.pitch_rad = p as f32;
            }
            engine.set_data("location.title", "溪谷村落 · 野外大世界");
            engine.set_data("location.sub", "拖拽环绕 · 滚轮缩放 · WASD 飞览 · 点击地形行走");
            engine.set_data("callout.text", "溪谷村落 · 自由探索");
            engine.set_data("viewport.outdoor_village", true);
            engine.set_data("viewport.tod_btn", format!("切换时段：{}", tod.label_zh()));
            if let Some(node) = engine.doc.root.find_mut("world_callout") {
                node.visible = Some(false);
            }
            let ls = (
                w.scene.clone(),
                Some((w.environment, [0.02, 0.03, 0.05, 1.0])),
                Some(w.default_pose),
            );
            outdoor_world = Some(w);
            Some(ls)
        } else {
            load_optional_scene(
                scene_project.as_deref(),
                scene_snapshot.as_deref(),
                scene_profile,
            )?
        };
        let ue5_hdr = args["ue5_hdr"].as_bool().unwrap_or(false);
        let mut creative_rig = None;
        if ue5_hdr
            && outdoor_world.is_none()
            && let Some((scene, env_opt, _)) = loaded_scene.as_mut()
            && let Ok(rig) = crate::creative::enrich_dungeon_scene(scene)
        {
            *env_opt = Some((rig.environment, rig.clear_rgba));
            creative_rig = Some(rig);
        }

        let mut entity_labels = BTreeMap::new();
        let mut backend_revision = None;
        if let Some(snap_path) = scene_snapshot.as_deref().or_else(|| {
            scene_project
                .as_deref()
                .and_then(|p| p.parent())
                .map(|d| d.join("initial-view.json"))
                .and_then(|p| p.is_file().then_some(p))
                .as_deref()
                .map(|_| Path::new(""))
        }) {
            let resolved = if snap_path.as_os_str().is_empty() {
                scene_project
                    .as_deref()
                    .unwrap()
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join("initial-view.json")
            } else {
                snap_path.to_path_buf()
            };
            if let Ok(raw) = std::fs::read_to_string(&resolved)
                && let Ok(val) = serde_json::from_str::<Value>(&raw)
            {
                backend_revision = val.pointer("/payload/revision").and_then(Value::as_u64);
                let view = val
                    .pointer("/payload/view")
                    .or_else(|| val.get("view"))
                    .unwrap_or(&val);
                if let Some(arr) = view["entities"].as_array() {
                    for ent in arr {
                        if let Some(oid) = ent["object_id"].as_str()
                            && let Some(lbl) = ent["label"].as_str()
                        {
                            entity_labels.insert(oid.to_owned(), lbl.to_owned());
                        }
                    }
                }
            }
        }

        // Apply optional initial data bindings
        if let Some(data_obj) = args["data"].as_object() {
            for (k, v) in data_obj {
                engine.set_data(k.clone(), v.clone());
            }
        }

        let backdrop_path = args["backdrop"].as_str().map(PathBuf::from);
        let renderer = self.ensure_renderer(physical)?;
        let backdrop = load_backdrop(
            &renderer.gpu.device,
            &renderer.gpu.queue,
            backdrop_path.as_deref(),
        )?;

        let mut initial_vfx = Vec::new();
        if let Some(vfx_name) = args["vfx"].as_str() {
            match vfx_name {
                "arcane_fireball" => initial_vfx.push(agf_render::VfxEffect::ArcaneFireball {
                    origin: [14.2, 1.05, 25.0],
                    target: [22.4, 0.55, 26.2],
                    start_sec: 0.0,
                    flight_dur: 0.70,
                    seed: 42,
                }),
                "coc_gunshot" => initial_vfx.push(agf_render::VfxEffect::CocGunshot {
                    origin: [14.4, 1.18, 25.1],
                    target: [22.6, 1.10, 26.5],
                    start_sec: 0.0,
                    seed: 1924,
                }),
                _ => {}
            }
        }
        if let Some(t_sec) = args["time_s"].as_f64() {
            engine.state.time_secs = t_sec as f32;
        }

        self.doc = Some(ActiveDoc {
            ui_path,
            theme_path,
            engine,
            logical: [w, h],
            scale,
            physical,
            scene_profile,
            loaded_scene,
            creative_rig,
            outdoor_world,
            active_vfx: initial_vfx,
            entity_labels,
            backend_revision,
            backdrop,
            cam_yaw_offset: 0.0,
            cam_pitch_offset: 0.0,
            cam_zoom: 1.0,
            undo_stack: Vec::new(),
            last_rgba: Vec::new(),
            last_snapshot: None,
            last_probe: None,
            theme_dirty: false,
            force_reload_gpu: true,
            shot_seq: 0,
        });

        let (snap, probe, render_ms) = self.render_and_probe(DebugOverlay::default(), false)?;
        let gpu_name = self.renderer.as_ref().unwrap().gpu.adapter.get_info().name;
        Ok(json!({
            "ok": true,
            "gpu": gpu_name,
            "logical_size": [w, h],
            "physical_size": physical,
            "scale": scale,
            "backend_revision": self.doc.as_ref().unwrap().backend_revision,
            "open_ms": (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
            "render_ms": (render_ms * 10.0).round() / 10.0,
            "visual_score": probe.overall_score,
            "visual_issues_count": probe.visual_issues.len(),
            "diagnostics_count": snap.diagnostics.len(),
            "yaml": snap.yaml,
        }))
    }

    /// `rge_snapshot`: Return Playwright-MCP-style compact YAML + `[ref=eN]`/`[ref=wN]` + diagnostics.
    pub fn snapshot(&mut self) -> Result<Value> {
        let doc = self
            .doc
            .as_ref()
            .context("no UI document open; call `rge_open` first")?;
        if let Some(snap) = &doc.last_snapshot {
            return Ok(json!({
                "ok": true,
                "backend_revision": doc.backend_revision,
                "theme": snap.theme,
                "viewport": snap.viewport,
                "yaml": snap.yaml,
                "refs": snap.refs,
                "world_objects": snap.world_objects,
                "diagnostics": snap.diagnostics,
            }));
        }
        let (snap, _, _) = self.render_and_probe(DebugOverlay::default(), false)?;
        Ok(json!({
            "ok": true,
            "backend_revision": self.doc.as_ref().unwrap().backend_revision,
            "theme": snap.theme,
            "viewport": snap.viewport,
            "yaml": snap.yaml,
            "refs": snap.refs,
            "world_objects": snap.world_objects,
            "diagnostics": snap.diagnostics,
        }))
    }

    /// `rge_visual_probe`: Real GPU framebuffer Visual-to-Code telemetry report.
    pub fn visual_probe(&mut self) -> Result<Value> {
        let doc = self
            .doc
            .as_ref()
            .context("no UI document open; call `rge_open` first")?;
        if let Some(probe) = &doc.last_probe {
            return Ok(serde_json::to_value(probe)?);
        }
        let (_, probe, _) = self.render_and_probe(DebugOverlay::default(), false)?;
        Ok(serde_json::to_value(probe)?)
    }

    /// `rge_screenshot`: Capture silent offscreen PNG (full, Set-of-Mark `som=true`, node `crop`,
    /// wireframe `debug`, or multi-state `states` 2x2 Contact Sheet).
    pub fn screenshot(&mut self, args: &Value) -> Result<Value> {
        let t0 = Instant::now();
        let som = args["som"].as_bool().unwrap_or(false);
        let debug = args["debug"]
            .as_str()
            .map(DebugOverlay::parse)
            .unwrap_or_default();
        let crop_target = args["crop"].as_str().map(str::to_owned);
        let states: Vec<String> = args["states"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        if !states.is_empty() {
            return self.render_contact_sheet(&states, args["out"].as_str());
        }

        if let Some(doc) = self.doc.as_mut() {
            if let Some(t) = args["time_s"].as_f64() {
                doc.engine.state.time_secs = t as f32;
            }
            if let Some(ow) = doc.outdoor_world.as_mut() {
                if let Some(h) = args["hour"].as_f64().or_else(|| args["time_of_day"].as_f64()) {
                    ow.set_hour(h as f32);
                    doc.engine.set_data(
                        "viewport.tod_btn",
                        format!(
                            "切换时段：{} {}",
                            ow.time_of_day.label_zh(),
                            crate::outdoor_world::TimeOfDay::format_clock(ow.hour)
                        ),
                    );
                } else if let Some(tod_str) = args["time_of_day"].as_str() {
                    let tod = crate::outdoor_world::TimeOfDay::parse(tod_str);
                    ow.set_time_of_day(tod);
                    doc.engine
                        .set_data("viewport.tod_btn", format!("切换时段：{}", tod.label_zh()));
                }
            }
            if let Some((_, _, Some(pose))) = doc.loaded_scene.as_mut() {
                if let Some(arr) = args["cam_focus"].as_array()
                    && arr.len() >= 3
                {
                    pose.focus = agf_core::camera::Focus {
                        u: arr[0].as_f64().unwrap_or(pose.focus.u as f64) as f32,
                        v: arr[1].as_f64().unwrap_or(pose.focus.v as f64) as f32,
                        h: arr[2].as_f64().unwrap_or(pose.focus.h as f64) as f32,
                    };
                }
                if let Some(d) = args["cam_distance"].as_f64() {
                    pose.distance = d as f32;
                }
                if let Some(y) = args["cam_yaw"].as_f64() {
                    pose.yaw_rad = y as f32;
                }
                if let Some(p) = args["cam_pitch"].as_f64() {
                    pose.pitch_rad = p as f32;
                }
            }
            if let Some(vfx_name) = args["vfx"].as_str() {
                doc.active_vfx.clear();
                let is_outdoor = doc.outdoor_world.is_some();
                match vfx_name {
                    "arcane_fireball" => doc.active_vfx.push(agf_render::VfxEffect::ArcaneFireball {
                        origin: if is_outdoor { [-12.2, 2.8, 15.8] } else { [14.0, 1.15, 25.0] },
                        target: if is_outdoor { [4.0, 1.2, 16.0] } else { [22.2, 0.55, 26.2] },
                        start_sec: 0.0,
                        flight_dur: 0.65,
                        seed: 42,
                    }),
                    "coc_gunshot" => doc.active_vfx.push(agf_render::VfxEffect::CocGunshot {
                        origin: if is_outdoor { [-11.8, 2.9, 15.8] } else { [14.4, 1.20, 25.0] },
                        target: if is_outdoor { [2.0, 1.8, 18.0] } else { [22.4, 1.05, 26.4] },
                        start_sec: 0.0,
                        seed: 77,
                    }),
                    _ => {}
                }
            }
        }

        let (rgba, phys, snap) = self.capture_frame(debug, som)?;
        let doc = self.doc.as_mut().unwrap();
        doc.shot_seq += 1;
        let out_path = args["out"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.temp_dir.join(format!("shot_{:04}.png", doc.shot_seq)));
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        let full_img = image::RgbaImage::from_raw(phys[0], phys[1], rgba)
            .context("framebuffer size mismatch")?;

        let (final_img, cropped_rect) = if let Some(target) = crop_target {
            let node_id = resolve_ref(&snap, &target);
            let node = doc
                .engine
                .last_layout
                .as_ref()
                .and_then(|l| l.get(&node_id))
                .with_context(|| format!("crop target `{target}` not found"))?;
            let pad = 16.0_f32;
            let r = node.visual_rect;
            let x0 = ((r.x - pad) * doc.scale).floor().clamp(0., phys[0] as f32) as u32;
            let y0 = ((r.y - pad) * doc.scale).floor().clamp(0., phys[1] as f32) as u32;
            let x1 = ((r.right() + pad) * doc.scale)
                .ceil()
                .clamp(0., phys[0] as f32) as u32;
            let y1 = ((r.bottom() + pad) * doc.scale)
                .ceil()
                .clamp(0., phys[1] as f32) as u32;
            let cw = x1.saturating_sub(x0).max(1);
            let ch = y1.saturating_sub(y0).max(1);
            let cropped = image::imageops::crop_imm(&full_img, x0, y0, cw, ch).to_image();
            (cropped, Some([x0, y0, cw, ch]))
        } else {
            (full_img, None)
        };

        let saved_size = [final_img.width(), final_img.height()];
        final_img.save(&out_path)?;
        Ok(json!({
            "ok": true,
            "path": out_path,
            "size": saved_size,
            "som": som,
            "crop_rect": cropped_rect,
            "diagnostics_count": snap.diagnostics.len(),
            "render_ms": (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
        }))
    }

    fn render_contact_sheet(&mut self, states: &[String], out_opt: Option<&str>) -> Result<Value> {
        let t0 = Instant::now();
        let saved_state = self
            .doc
            .as_ref()
            .context("no UI document open")?
            .engine
            .state
            .clone();
        let mut tiles: Vec<(String, image::RgbaImage, usize)> = Vec::new();
        for st in states {
            let doc = self.doc.as_mut().unwrap();
            doc.engine.state = saved_state.clone();
            for clause in st.split('+').map(str::trim).filter(|s| !s.is_empty()) {
                if clause == "default" {
                    continue;
                } else if let Some(id) = clause.strip_prefix("hover:") {
                    doc.engine.state.hovered = Some(id.to_owned());
                } else if let Some(id) = clause.strip_prefix("active:") {
                    doc.engine.state.active = Some(id.to_owned());
                } else if let Some(id) = clause.strip_prefix("toggle:") {
                    let def = doc
                        .engine
                        .doc
                        .root
                        .find(id)
                        .and_then(|n| n.visible)
                        .unwrap_or(true);
                    doc.engine.state.toggle_visibility(id, def);
                    if let Some(a) = doc.engine.state.anims.get_mut(id) {
                        a.appear_t = 1.0;
                    }
                }
            }
            let (rgba, phys, snap) = self.capture_frame(DebugOverlay::default(), false)?;
            let img = image::RgbaImage::from_raw(phys[0], phys[1], rgba)
                .context("contact sheet tile mismatch")?;
            let thumb = image::imageops::resize(
                &img,
                (phys[0] / 2).max(1),
                (phys[1] / 2).max(1),
                image::imageops::FilterType::Triangle,
            );
            tiles.push((st.clone(), thumb, snap.diagnostics.len()));
        }
        // Restore state before sheet
        self.doc.as_mut().unwrap().engine.state = saved_state;

        let cols = if tiles.len() <= 2 { tiles.len().max(1) } else { 2 };
        let rows = tiles.len().div_ceil(cols).max(1);
        let tw = tiles[0].1.width();
        let th = tiles[0].1.height();
        let pad = 6u32;
        let sw = cols as u32 * tw + (cols as u32 + 1) * pad;
        let sh = rows as u32 * th + (rows as u32 + 1) * pad;
        let mut sheet = image::RgbaImage::from_pixel(sw, sh, image::Rgba([14, 13, 12, 255]));
        let mut summary = Vec::new();
        for (i, (name, tile, diag_cnt)) in tiles.into_iter().enumerate() {
            let cx = (i % cols) as u32;
            let cy = (i / cols) as u32;
            image::imageops::overlay(
                &mut sheet,
                &tile,
                i64::from(pad + cx * (tw + pad)),
                i64::from(pad + cy * (th + pad)),
            );
            summary.push(json!({"state": name, "diagnostics_count": diag_cnt}));
        }
        let doc = self.doc.as_mut().unwrap();
        doc.shot_seq += 1;
        let out_path = out_opt
            .map(PathBuf::from)
            .unwrap_or_else(|| self.temp_dir.join(format!("sheet_{:04}.png", doc.shot_seq)));
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        sheet.save(&out_path)?;
        Ok(json!({
            "ok": true,
            "path": out_path,
            "size": [sw, sh],
            "states": summary,
            "render_ms": (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
        }))
    }

    /// `rge_act`: Drive real UI / Viewport interactions via deterministic `[ref=eN]` or `[ref=wN]`.
    pub fn act(&mut self, args: &Value) -> Result<Value> {
        let op = args["op"]
            .as_str()
            .context("rge_act requires `op` (click|hover|type|submit|slider|switch|tab|scroll|escape|wait_ms|orbit|zoom|click_world)")?;
        let target = args["ref"].as_str().or_else(|| args["id"].as_str());
        let prev_rgba = self
            .doc
            .as_ref()
            .context("no UI document open")?
            .last_rgba
            .clone();
        let snap_before = self
            .doc
            .as_ref()
            .unwrap()
            .last_snapshot
            .clone()
            .context("snapshot missing")?;

        let mut fired = Vec::new();
        {
            let doc = self.doc.as_mut().unwrap();
            let layout_center = |doc: &ActiveDoc, t: &str| -> Result<[f32; 2]> {
                let node_id = resolve_ref(&snap_before, t);
                let node = doc
                    .engine
                    .last_layout
                    .as_ref()
                    .and_then(|l| l.get(&node_id))
                    .with_context(|| format!("unknown node `{t}` (resolved `{node_id}`)"))?;
                Ok(node.layout_rect.center())
            };

            match op {
                "hover" => {
                    let pos = layout_center(doc, target.context("hover needs `ref`")?)?;
                    fired.extend(doc.engine.handle_event(UiEvent::PointerMove { pos }));
                    // Advance hover timer past tooltip delay if requested
                    let ms = args["wait_ms"].as_f64().unwrap_or(450.0) as f32;
                    for _ in 0..((ms / 50.0).ceil() as usize).max(1) {
                        doc.engine.tick(0.05);
                    }
                }
                "click" => {
                    let pos = layout_center(doc, target.context("click needs `ref`")?)?;
                    fired.extend(doc.engine.handle_event(UiEvent::PointerMove { pos }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerDown { pos }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerUp { pos }));
                    // Settle opening transitions so screenshot/probe sees full opacity
                    for _ in 0..6 {
                        doc.engine.tick(0.05);
                    }
                }
                "type" => {
                    let text = args["text"].as_str().context("type needs `text`")?;
                    if let Some(t) = target {
                        let pos = layout_center(doc, t)?;
                        let _ = doc.engine.handle_event(UiEvent::PointerDown { pos });
                        let _ = doc.engine.handle_event(UiEvent::PointerUp { pos });
                    }
                    fired.extend(doc.engine.handle_event(UiEvent::TextInput {
                        text: text.to_owned(),
                    }));
                }
                "submit" => {
                    if let Some(t) = target {
                        let node_id = resolve_ref(&snap_before, t);
                        doc.engine.state.focused = Some(node_id);
                    }
                    fired.extend(doc.engine.handle_event(UiEvent::Enter { shift: false }));
                }
                "slider" => {
                    let t = target.context("slider needs `ref`")?;
                    let val = args["value"].as_f64().context("slider needs `value`")? as f32;
                    let node_id = resolve_ref(&snap_before, t);
                    let node = doc
                        .engine
                        .last_layout
                        .as_ref()
                        .and_then(|l| l.get(&node_id))
                        .with_context(|| format!("unknown slider `{t}`"))?;
                    let ratio = ((val - node.slider_min)
                        / (node.slider_max - node.slider_min).max(0.0001))
                    .clamp(0., 1.);
                    let pad = 8.0_f32.min(node.layout_rect.w * 0.15);
                    let x = node.layout_rect.x + pad + ratio * (node.layout_rect.w - pad * 2.0);
                    let y = node.layout_rect.center()[1];
                    fired.extend(doc.engine.handle_event(UiEvent::PointerDown { pos: [x, y] }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerUp { pos: [x, y] }));
                }
                "switch" => {
                    let pos = layout_center(doc, target.context("switch needs `ref`")?)?;
                    fired.extend(doc.engine.handle_event(UiEvent::PointerDown { pos }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerUp { pos }));
                    for _ in 0..5 {
                        doc.engine.tick(0.05);
                    }
                }
                "tab" => {
                    let t = target.context("tab needs `ref`")?;
                    let tab_id = args["tab_id"].as_str().context("tab needs `tab_id`")?;
                    let node_id = resolve_ref(&snap_before, t);
                    let node = doc
                        .engine
                        .last_layout
                        .as_ref()
                        .and_then(|l| l.get(&node_id))
                        .with_context(|| format!("unknown tab_bar `{t}`"))?;
                    let idx = node
                        .tabs
                        .iter()
                        .position(|tb| tb.id == tab_id)
                        .with_context(|| format!("tab `{tab_id}` not found in `{node_id}`"))?;
                    let tab_w = node.layout_rect.w / node.tabs.len().max(1) as f32;
                    let pos = [
                        node.layout_rect.x + (idx as f32 + 0.5) * tab_w,
                        node.layout_rect.center()[1],
                    ];
                    fired.extend(doc.engine.handle_event(UiEvent::PointerDown { pos }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerUp { pos }));
                }
                "scroll" => {
                    let pos = layout_center(doc, target.context("scroll needs `ref`")?)?;
                    let dy = args["delta_y"].as_f64().unwrap_or(-120.0) as f32;
                    fired.extend(doc.engine.handle_event(UiEvent::Wheel {
                        pos,
                        delta: [0., dy],
                    }));
                }
                "escape" => {
                    fired.extend(doc.engine.handle_event(UiEvent::Escape));
                }
                "wait_ms" => {
                    let ms = args["ms"].as_f64().unwrap_or(200.0) as f32;
                    let steps = (ms / 40.0).ceil().clamp(1.0, 60.0) as usize;
                    let dt = (ms / 1000.0) / steps as f32;
                    for _ in 0..steps {
                        doc.engine.tick(dt);
                    }
                }
                "orbit" => {
                    let dx = args["dx"].as_f64().unwrap_or(0.0) as f32;
                    let dy = args["dy"].as_f64().unwrap_or(0.0) as f32;
                    doc.cam_yaw_offset += dx * 0.01;
                    doc.cam_pitch_offset = (doc.cam_pitch_offset + dy * 0.01).clamp(-0.55, 0.55);
                }
                "zoom" => {
                    let dy = args["delta_y"].as_f64().unwrap_or(0.0) as f32;
                    doc.cam_zoom = (doc.cam_zoom * (1.0 - dy * 0.002)).clamp(0.45, 2.2);
                }
                "click_world" => {
                    let wref = target.context("click_world needs `ref` (e.g. w0 or object_id)")?;
                    let obj = if let Some(idx_str) = wref.strip_prefix('w')
                        && let Ok(i) = idx_str.parse::<usize>()
                    {
                        snap_before.world_objects.get(i)
                    } else {
                        snap_before
                            .world_objects
                            .iter()
                            .find(|o| o.object_id == wref)
                    }
                    .with_context(|| format!("world entity `{wref}` not found in viewport"))?;
                    let pos = obj.screen_logical;
                    fired.extend(doc.engine.handle_event(UiEvent::PointerDown { pos }));
                    fired.extend(doc.engine.handle_event(UiEvent::PointerUp { pos }));
                }
                other => bail!("unsupported rge_act op `{other}`"),
            }
        }

        let (snap, probe, render_ms) = self.render_and_probe(DebugOverlay::default(), false)?;
        let delta_pct = pixel_delta_pct(&prev_rgba, &self.doc.as_ref().unwrap().last_rgba);
        Ok(json!({
            "ok": true,
            "actions": fired,
            "pixel_delta_pct": delta_pct,
            "visual_score": probe.overall_score,
            "visual_issues_count": probe.visual_issues.len(),
            "render_ms": (render_ms * 10.0).round() / 10.0,
            "yaml": snap.yaml,
        }))
    }

    /// `rge_patch`: Millisecond live hot-patch in memory with Undo stack + immediate
    /// visual delta & score feedback (`score_before -> score_after`).
    pub fn patch(&mut self, args: &Value) -> Result<Value> {
        let doc_ref = self
            .doc
            .as_ref()
            .context("no UI document open; call `rge_open` first")?;
        let prev_rgba = doc_ref.last_rgba.clone();
        let score_before = doc_ref
            .last_probe
            .as_ref()
            .map(|p| p.overall_score)
            .unwrap_or(100.0);
        let snap_before = doc_ref
            .last_snapshot
            .clone()
            .context("snapshot missing")?;

        // Save undo checkpoint
        let doc = self.doc.as_mut().unwrap();
        if doc.undo_stack.len() >= 32 {
            doc.undo_stack.remove(0);
        }
        doc.undo_stack
            .push((doc.engine.doc.clone(), doc.engine.theme.clone()));

        let mut applied = Vec::new();

        // 1. Optional theme token mutation
        if let Some(tokens) = args["tokens"].as_object() {
            for (k, v) in tokens {
                doc.engine.theme.tokens.insert(k.clone(), v.clone());
                doc.theme_dirty = true;
                applied.push(format!("token:{k}"));
            }
        }
        // 2. Optional theme class style mutation
        if let Some(cls) = args["class_name"].as_str()
            && let Some(style_val) = args.get("class_style")
        {
            let sp: StylePatch = serde_json::from_value(style_val.clone())
                .context("invalid `class_style` patch")?;
            doc.engine
                .theme
                .classes
                .entry(cls.to_owned())
                .or_default()
                .merge_from(&sp);
            doc.theme_dirty = true;
            applied.push(format!("class:{cls}"));
        }
        // 3. Optional runtime data bindings
        if let Some(data_obj) = args["data"].as_object() {
            for (k, v) in data_obj {
                doc.engine.set_data(k.clone(), v.clone());
                applied.push(format!("data:{k}"));
            }
        }
        // 4. Optional node mutation by `ref` or `id`
        if let Some(target) = args["ref"].as_str().or_else(|| args["id"].as_str()) {
            let node_id = resolve_ref(&snap_before, target);
            if let Some(style_val) = args.get("style")
                && !style_val.is_null()
            {
                let sp: StylePatch =
                    serde_json::from_value(style_val.clone()).context("invalid `style` patch")?;
                doc.engine.apply_patch(UiPatch::MergeStyle {
                    id: node_id.clone(),
                    style: sp,
                })?;
                applied.push(format!("style:#{node_id}"));
            }
            if let Some(txt) = args["text"].as_str() {
                doc.engine.apply_patch(UiPatch::SetText {
                    id: node_id.clone(),
                    text: txt.to_owned(),
                })?;
                applied.push(format!("text:#{node_id}"));
            }
            if let Some(vis) = args["visible"].as_bool() {
                doc.engine.apply_patch(UiPatch::SetVisible {
                    id: node_id.clone(),
                    visible: vis,
                })?;
                applied.push(format!("visible:#{node_id}={vis}"));
            }
            if let Some(dis) = args["disabled"].as_bool() {
                doc.engine.apply_patch(UiPatch::SetDisabled {
                    id: node_id.clone(),
                    disabled: dis,
                })?;
                applied.push(format!("disabled:#{node_id}={dis}"));
            }
            if let Some(img) = args["image"].as_str() {
                doc.engine.apply_patch(UiPatch::SetImage {
                    id: node_id.clone(),
                    image: img.to_owned(),
                })?;
                applied.push(format!("image:#{node_id}"));
            }
        }

        if applied.is_empty() {
            doc.undo_stack.pop();
            bail!("rge_patch received no mutations (provide ref+style/text/visible, tokens, class_name+class_style, or data)");
        }

        let (snap, probe, render_ms) = self.render_and_probe(DebugOverlay::default(), false)?;
        let delta_pct = pixel_delta_pct(&prev_rgba, &self.doc.as_ref().unwrap().last_rgba);
        Ok(json!({
            "ok": true,
            "applied": applied,
            "undo_depth": self.doc.as_ref().unwrap().undo_stack.len(),
            "pixel_delta_pct": delta_pct,
            "score_before": score_before,
            "score_after": probe.overall_score,
            "score_delta": probe.overall_score - score_before,
            "visual_issues": probe.visual_issues,
            "diagnostics_count": snap.diagnostics.len(),
            "render_ms": (render_ms * 10.0).round() / 10.0,
        }))
    }

    /// `rge_undo`: Instant rollback of the most recent `rge_patch`.
    pub fn undo(&mut self) -> Result<Value> {
        let doc = self
            .doc
            .as_mut()
            .context("no UI document open; call `rge_open` first")?;
        let (prev_doc, prev_theme) = doc
            .undo_stack
            .pop()
            .context("undo stack is empty")?;
        doc.engine.doc = prev_doc;
        doc.engine.theme = prev_theme;
        doc.force_reload_gpu = true;
        let (snap, probe, render_ms) = self.render_and_probe(DebugOverlay::default(), false)?;
        Ok(json!({
            "ok": true,
            "undo_depth": self.doc.as_ref().unwrap().undo_stack.len(),
            "visual_score": probe.overall_score,
            "visual_issues_count": probe.visual_issues.len(),
            "diagnostics_count": snap.diagnostics.len(),
            "render_ms": (render_ms * 10.0).round() / 10.0,
        }))
    }

    /// `rge_diff_mockup`: Compare live rendered GPU framebuffer against an AI concept mockup,
    /// returning global match score, 4x3 regional deviation grid, and optional diff heatmap PNG.
    pub fn diff_mockup(&mut self, args: &Value) -> Result<Value> {
        let mockup_path = PathBuf::from(
            args["mockup"]
                .as_str()
                .context("rge_diff_mockup requires `mockup` image path")?,
        );
        let doc = self
            .doc
            .as_ref()
            .context("no UI document open; call `rge_open` first")?;
        let [pw, ph] = doc.physical;
        let cur_rgba = doc.last_rgba.clone();
        let ref_img = image::open(&mockup_path)
            .with_context(|| format!("open mockup {}", mockup_path.display()))?
            .to_rgba8();
        let ref_resized = if ref_img.width() != pw || ref_img.height() != ph {
            image::imageops::resize(&ref_img, pw, ph, image::imageops::FilterType::Triangle)
        } else {
            ref_img
        };
        let ref_raw = ref_resized.as_raw();

        let cols = 4usize;
        let rows = 3usize;
        let mut cell_sum = vec![0.0_f64; cols * rows];
        let mut cell_cnt = vec![0u64; cols * rows];
        let mut total_l1 = 0.0_f64;
        let mut heatmap = args["heatmap_out"]
            .as_str()
            .map(|_| vec![0u8; (pw * ph * 4) as usize]);

        for y in 0..ph {
            let ry = ((y as usize) * rows / ph.max(1) as usize).min(rows - 1);
            for x in 0..pw {
                let rx = ((x as usize) * cols / pw.max(1) as usize).min(cols - 1);
                let i = ((y * pw + x) * 4) as usize;
                let dr = (cur_rgba[i] as i32 - ref_raw[i] as i32).abs();
                let dg = (cur_rgba[i + 1] as i32 - ref_raw[i + 1] as i32).abs();
                let db = (cur_rgba[i + 2] as i32 - ref_raw[i + 2] as i32).abs();
                let diff = (dr + dg + db) as f64 / (3.0 * 255.0);
                total_l1 += diff;
                let cidx = ry * cols + rx;
                cell_sum[cidx] += diff;
                cell_cnt[cidx] += 1;
                if let Some(hm) = heatmap.as_mut() {
                    let boost = (diff * 4.0).clamp(0., 1.);
                    hm[i] = (boost * 255.0) as u8;
                    hm[i + 1] = ((1.0 - boost) * 180.0 * diff.min(0.4)) as u8;
                    hm[i + 2] = 40;
                    hm[i + 3] = 255;
                }
            }
        }
        let mean_l1 = total_l1 / ((pw as f64) * (ph as f64)).max(1.0);
        let match_pct = ((1.0 - mean_l1) * 1000.0).round() / 10.0;
        let mut regions = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let avg = cell_sum[idx] / cell_cnt[idx].max(1) as f64;
                regions.push(json!({
                    "row": r,
                    "col": c,
                    "mean_l1": (avg * 1000.0).round() / 1000.0,
                    "match_pct": ((1.0 - avg) * 1000.0).round() / 10.0,
                }));
            }
        }
        regions.sort_by(|a, b| {
            b["mean_l1"]
                .as_f64()
                .unwrap_or(0.)
                .total_cmp(&a["mean_l1"].as_f64().unwrap_or(0.))
        });

        let heatmap_path = if let (Some(out), Some(hm)) = (args["heatmap_out"].as_str(), heatmap) {
            let p = PathBuf::from(out);
            if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            image::RgbaImage::from_raw(pw, ph, hm)
                .context("heatmap size mismatch")?
                .save(&p)?;
            Some(p)
        } else {
            None
        };

        Ok(json!({
            "ok": true,
            "mockup": mockup_path,
            "mean_l1": (mean_l1 * 1000.0).round() / 1000.0,
            "match_pct": match_pct,
            "worst_regions": regions.into_iter().take(4).collect::<Vec<_>>(),
            "heatmap": heatmap_path,
        }))
    }

    /// `rge_save`: Atomically persist patched `.ui.json` (and `.theme.json` if modified) back to disk.
    pub fn save(&mut self, args: &Value) -> Result<Value> {
        let doc = self
            .doc
            .as_mut()
            .context("no UI document open; call `rge_open` first")?;
        let out_ui = args["out_ui"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| doc.ui_path.clone());
        if out_ui.extension().is_some_and(|e| e == "luau") {
            anyhow::bail!(
                "`{}` is a Luau screen: edit the script (it hot-reloads) or pass `out_ui` with a .ui.json path to save the expanded document",
                out_ui.display()
            );
        }
        let ui_json = serde_json::to_vec_pretty(&doc.engine.doc)?;
        let tmp_ui = out_ui.with_extension("ui.json.tmp");
        std::fs::write(&tmp_ui, ui_json)?;
        std::fs::rename(&tmp_ui, &out_ui)?;

        let mut saved_theme = None;
        if doc.theme_dirty || args["out_theme"].is_string() {
            if let Some(tp) = args["out_theme"]
                .as_str()
                .map(PathBuf::from)
                .or_else(|| doc.theme_path.clone())
            {
                let theme_json = serde_json::to_vec_pretty(&doc.engine.theme)?;
                let tmp_t = tp.with_extension("theme.json.tmp");
                std::fs::write(&tmp_t, theme_json)?;
                std::fs::rename(&tmp_t, &tp)?;
                doc.theme_dirty = false;
                saved_theme = Some(tp);
            }
        }
        Ok(json!({
            "ok": true,
            "saved_ui": out_ui,
            "saved_theme": saved_theme,
        }))
    }

    fn capture_frame(&mut self, debug: DebugOverlay, som: bool) -> Result<(Vec<u8>, [u32; 2], SemanticSnapshot)> {
        let doc = self
            .doc
            .as_mut()
            .context("no UI document open; call `rge_open` first")?;
        let physical = doc.physical;
        let logical = doc.logical;
        let scale = doc.scale;
        let (mut display, report) = doc.engine.frame(logical, scale, debug);

        // Project 3D/2D world entities into screen logical pixels for `[ref=wN]`
        let world_objects = project_world_objects(doc);
        let tree = doc.engine.last_layout.as_ref().unwrap();
        let snap = agent::semantic_snapshot(
            tree,
            &doc.engine.doc,
            &doc.engine.theme,
            &doc.engine.state,
            &report,
            world_objects,
        );
        if som {
            agent::emit_som_overlay(tree, &snap, &mut doc.engine.text, &mut display);
        }

        let renderer = self.renderer.as_mut().context("renderer uninitialized")?;
        if renderer.size != physical {
            renderer.resize(physical)?;
        }
        renderer.time_seconds = doc.engine.state.time_secs;
        if let Some(ow) = doc.outdoor_world.as_mut() {
            ow.animate(doc.engine.state.time_secs);
            if let Some((scene, _, pose)) = &doc.loaded_scene {
                let cam = active_camera(scene, *pose, doc.scene_profile, physical, doc.cam_yaw_offset, doc.cam_pitch_offset, doc.cam_zoom);
                if cam.eye[3] > 0.5 {
                    ow.update_lod(glam::Vec3::new(cam.eye[0], cam.eye[1], cam.eye[2]));
                }
            }
            if let Some((scene, _, _)) = doc.loaded_scene.as_mut() {
                scene.shapes = std::sync::Arc::clone(&ow.scene.shapes);
            }
        }
        if let Some((scene, env, pose)) = &doc.loaded_scene {
            if let Some(ow) = &doc.outdoor_world {
                renderer.set_outdoor(Some(std::sync::Arc::clone(&ow.outdoor)));
                renderer.set_surface(ow.surface.clone());
                renderer.environment = Some(ow.environment);
                renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
                renderer.set_lighting_ext(ow.lighting_ext.clone());
                renderer.set_season(ow.season);
                renderer.set_post_fx(ow.post_fx);
                let mut vfx = ow.base_vfx.clone();
                vfx.extend(doc.active_vfx.iter().cloned());
                renderer.set_vfx(vfx);
            } else if let Some(rig) = &doc.creative_rig {
                renderer.set_outdoor(None);
                renderer.set_surface(agf_render::Surface::default());
                renderer.environment = Some(rig.environment);
                renderer.clear_rgba = rig.clear_rgba;
                renderer.set_lighting_ext(rig.lighting_ext.clone());
                renderer.set_season(agf_core::season::SeasonState::default());
                renderer.set_post_fx(rig.post_fx);
                let mut vfx = rig.base_vfx.clone();
                vfx.extend(doc.active_vfx.iter().cloned());
                renderer.set_vfx(vfx);
            } else {
                renderer.set_outdoor(None);
                renderer.set_surface(agf_render::Surface::default());
                if let Some((e, clear)) = env {
                    renderer.environment = Some(*e);
                    renderer.clear_rgba = *clear;
                }
                renderer.set_lighting_ext(agf_render::SceneLightingExt::default());
                renderer.set_season(agf_core::season::SeasonState::default());
                renderer.set_post_fx(agf_render::PostFx::default());
                renderer.set_vfx(doc.active_vfx.clone());
            }
            let cam = active_camera(scene, *pose, doc.scene_profile, physical, doc.cam_yaw_offset, doc.cam_pitch_offset, doc.cam_zoom);
            renderer.camera = Some(cam);
        }
        let mut extra_vp: HashMap<String, (&wgpu::TextureView, [u32; 2])> = HashMap::new();
        if let Some((_, view, sz)) = &doc.backdrop {
            extra_vp.insert("main".into(), (view, *sz));
        }
        let force_reload = std::mem::take(&mut doc.force_reload_gpu);
        let ticket = renderer.draw_rge_ui(
            doc.loaded_scene
                .as_ref()
                .map(|(s, _, _)| (s, doc.scene_profile)),
            &display,
            &doc.engine.theme,
            &doc.engine.base_dir,
            &doc.engine.text,
            Color::rgba(0.05, 0.06, 0.08, 1.),
            &extra_vp,
            None,
            force_reload,
        )?;
        renderer.gpu.wait(ticket)?;
        let cap = renderer.capture()?;
        Ok((cap.pixels, physical, snap))
    }

    fn render_and_probe(
        &mut self,
        debug: DebugOverlay,
        som: bool,
    ) -> Result<(SemanticSnapshot, VisualProbeReport, f64)> {
        let t0 = Instant::now();
        let (rgba, phys, snap) = self.capture_frame(debug, som)?;
        let doc = self.doc.as_mut().unwrap();
        let tree = doc.engine.last_layout.as_ref().unwrap();
        let probe = agent::visual_probe(&rgba, phys, doc.scale, tree, &snap);
        doc.last_rgba = rgba;
        doc.last_snapshot = Some(snap.clone());
        doc.last_probe = Some(probe.clone());
        Ok((snap, probe, t0.elapsed().as_secs_f64() * 1000.0))
    }
}

fn active_camera(
    scene: &Scene,
    pose: Option<agf_core::camera::Pose>,
    mode: Mode,
    physical: [u32; 2],
    yaw_off: f32,
    pitch_off: f32,
    zoom: f32,
) -> Camera {
    if let Some(mut p) = pose {
        p.yaw_rad += yaw_off;
        p.pitch_rad = (p.pitch_rad + pitch_off).clamp(-1.35, -0.22);
        p.distance = (p.distance * zoom).clamp(3.0, 60.0);
        p.ortho_height = (p.ortho_height * zoom).clamp(3.0, 60.0);
        p.camera(mode, physical)
    } else {
        Camera::fit(scene.bounds, physical, mode)
    }
}

fn project_world_objects(doc: &ActiveDoc) -> Vec<WorldObjectProjection> {
    let Some((scene, _, pose)) = &doc.loaded_scene else {
        return Vec::new();
    };
    let cam = active_camera(
        scene,
        *pose,
        doc.scene_profile,
        doc.physical,
        doc.cam_yaw_offset,
        doc.cam_pitch_offset,
        doc.cam_zoom,
    );
    let mut seen = BTreeMap::new();
    for s in scene.shapes.iter() {
        let Some(oid) = s.object.as_ref() else {
            continue;
        };
        if seen.contains_key(oid) {
            continue;
        }
        let center = glam::vec3(
            (s.min[0] + s.max[0]) * 0.5,
            (s.min[1] + s.max[1]) * 0.5,
            (s.min[2] + s.max[2]) * 0.5,
        );
        let world = s.placement.model.transform_point3(center);
        let [px, py] = cam.project(world.to_array());
        seen.insert(
            oid.clone(),
            WorldObjectProjection {
                object_id: oid.clone(),
                label: doc.entity_labels.get(oid).cloned(),
                screen_logical: [px / doc.scale, py / doc.scale],
                world_uv: Some([world.x, world.z]),
            },
        );
    }
    seen.into_values().collect()
}

fn resolve_ref(snap: &SemanticSnapshot, target: &str) -> String {
    snap.refs
        .get(target)
        .cloned()
        .unwrap_or_else(|| target.to_owned())
}

fn pixel_delta_pct(a: &[u8], b: &[u8]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 100.0;
    }
    let mut diff_px = 0u64;
    let total = (a.len() / 4) as u64;
    for (ca, cb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if (ca[0] as i32 - cb[0] as i32).abs()
            + (ca[1] as i32 - cb[1] as i32).abs()
            + (ca[2] as i32 - cb[2] as i32).abs()
            > 6
        {
            diff_px += 1;
        }
    }
    ((diff_px as f64 / total.max(1) as f64) * 10000.0).round() as f32 / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_agent_self_iteration_loop_detects_fixes_verifies_and_undoes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let ui_path = dir.path().join("bad_contrast.ui.json");
        // Intentionally low-contrast dark text on dark obsidian card!
        let doc = json!({
            "schema_version": "rge-ui/0.1",
            "title": "Agent Self-Refine Test",
            "design_size": [640, 360],
            "root": {
                "id": "root",
                "kind": "stack",
                "style": { "width": "100%", "height": "100%", "background": "#121110", "padding": 24 },
                "children": [
                    {
                        "id": "card",
                        "kind": "column",
                        "style": { "width": 320, "padding": 16, "gap": 10, "radius": 8, "background": "#1d1b18" },
                        "children": [
                            {
                                "id": "dim_label",
                                "kind": "text",
                                "text": "这段文字故意很暗，测试视觉探针能否抓出低对比度",
                                "style": { "font_size": 15, "color": "#2c2924" }
                            },
                            {
                                "id": "btn_go",
                                "kind": "button",
                                "text": "确认行动",
                                "action": "test.go",
                                "style": { "height": 38, "radius": 6, "background": "#c8a45d", "color": "#181410" }
                            }
                        ]
                    }
                ]
            }
        });
        std::fs::write(&ui_path, serde_json::to_vec_pretty(&doc)?)?;

        let mut sess = AgentUiSession::new();
        let opened = sess.open(&json!({ "ui": ui_path.to_str().unwrap(), "scale": 1.0 }))?;
        assert_eq!(opened["ok"], true);
        let snap = sess.snapshot()?;
        let dim_ref = snap["refs"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, v)| v.as_str() == Some("dim_label"))
            .map(|(k, _)| k.clone())
            .context("dim_label ref missing")?;

        // 1. Real GPU framebuffer visual probe MUST catch LOW_REAL_CONTRAST on dim_label!
        let probe1 = sess.visual_probe()?;
        let issues1 = probe1["visual_issues"].as_array().unwrap();
        assert!(
            issues1
                .iter()
                .any(|i| i["code"] == "LOW_REAL_CONTRAST" && i["node_id"] == "dim_label"),
            "expected LOW_REAL_CONTRAST on dim_label, got: {probe1}"
        );
        let score1 = probe1["overall_score"].as_f64().unwrap();

        // 2. Agent hot-patches dim_label color to bright parchment using its short ref!
        let patched = sess.patch(&json!({
            "ref": dim_ref,
            "style": { "color": "#f4ecdc" }
        }))?;
        assert_eq!(patched["ok"], true);
        let score2 = patched["score_after"].as_f64().unwrap();
        assert!(
            score2 > score1,
            "expected visual score to improve after contrast fix ({score1} -> {score2})"
        );
        assert!(
            patched["pixel_delta_pct"].as_f64().unwrap() > 0.0,
            "expected real GPU framebuffer pixel delta after patch"
        );

        // 3. Set-of-Mark screenshot + tight node crop + undo work silently with zero window!
        let som_path = dir.path().join("som.png");
        let som_res = sess.screenshot(&json!({ "som": true, "out": som_path.to_str().unwrap() }))?;
        assert_eq!(som_res["ok"], true);
        assert!(som_path.is_file());

        let crop_path = dir.path().join("crop.png");
        let crop_res = sess.screenshot(&json!({ "crop": dim_ref, "out": crop_path.to_str().unwrap() }))?;
        assert_eq!(crop_res["ok"], true);
        assert!(crop_path.is_file());

        // 4. Undo restores original score cleanly!
        let undone = sess.undo()?;
        assert_eq!(undone["visual_score"].as_f64().unwrap(), score1);
        Ok(())
    }
}
