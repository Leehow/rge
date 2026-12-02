//! The demo session without a window: world, player simulation, hero actor, camera modes. The
//! window (`app`), the benchmark (`bench`) and tests drive it the same way.
use super::collision_build;
use super::config::PlayConfig;
use crate::outdoor_world::RivervaleWorld;
use crate::scene_gate::GateCamera;
use crate::world_builder::WorldBundle;
use agf_core::camera::Pose;
use agf_core::play::collision::{CollisionWorld, Ground};
use agf_core::play::controller::World;
use agf_core::play::input::{InputMap, RawInput};
use agf_core::play::sim::PlayerSim;
use anyhow::{Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Which camera owns the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamMode {
    Player,
    Follow(usize),
    Cinematic(usize),
}

/// Camera override driven by a Luau script (`rge.camera.set` / `rge.camera.follow`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptCameraOverride {
    pub name: String,
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_y_rad: f32,
}

/// Pure-`Send` UI state mirrored from a Luau script (`rge.ui.*`) into `Session`.
#[derive(Clone, Debug, Default)]
pub struct ScriptUiState {
    pub data: std::collections::BTreeMap<String, Value>,
    pub text_overrides: std::collections::BTreeMap<String, String>,
    pub visibility_overrides: std::collections::BTreeMap<String, bool>,
    /// Active timed toasts `(text, remaining_s)`.
    pub toasts: Vec<(String, f32)>,
    /// Semantic UI actions emitted by scripts (`rge.ui.emit_action`).
    pub actions_out: Vec<rge_ui::UiAction>,
}

/// Pure-`Send` record of an audio command emitted by a Luau script (`rge.audio.*`).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ScriptAudioEvent {
    pub kind: String,
    pub clip_id: Option<String>,
    pub handle: Option<u64>,
    pub bus: Option<String>,
    pub volume: Option<f32>,
    pub pitch: Option<f32>,
    pub looping: Option<bool>,
    pub position: Option<[f32; 3]>,
}

struct BundleGround<'a>(&'a WorldBundle);
impl Ground for BundleGround<'_> {
    fn height(&self, x: f32, z: f32) -> f32 {
        self.0.terrain(x, z)
    }
    fn water_level(&self) -> Option<f32> {
        Some(self.0.water_level)
    }
}

pub(super) type CameraDirector<'a> = Option<&'a mut dyn FnMut(&mut Session)>;

type LookTarget = Arc<Mutex<Option<(Vec3, Mat4)>>>;

pub struct Session {
    pub cfg: PlayConfig,
    pub bundle: WorldBundle,
    pub sim: PlayerSim,
    /// Fixed stepping presents the exact current tick, even after live play left time in the accumulator.
    live_presentation: bool,
    pub collision: CollisionWorld,
    canopies: Vec<(Vec3, Vec3)>,
    pub collision_report: Value,
    pub cameras: Vec<GateCamera>,
    follow: Vec<usize>,
    cinematic: Vec<usize>,
    pub mode: CamMode,
    pub clip: (f32, f32),
    pub show_help: bool,
    /// Frame-time graph overlay.
    pub show_stats: bool,
    /// Input/focus debug overlay.
    pub show_debug: bool,
    pub quality: usize,
    pub quit: bool,
    /// Sound on at start; `toggle_mute` flips it (the audio hook applies it).
    pub muted: bool,
    hero: Option<usize>,
    dragon: Option<usize>,
    look: LookTarget,
    prev_yaw: f32,
    pub diagnostics: Vec<String>,
    /// Motion events (footfalls, wingbeats, roars) of every actor since the last present, for
    /// the audio hook and effects: (actor id, event).
    pub events: Vec<(String, agf_core::actor_motion::MotionEvent)>,
    last_t: f32,
    reported_actions: std::collections::BTreeSet<String>,
    /// The character is hidden because the camera is too close (acceptance checks it).
    pub hero_hidden: bool,
    /// Frame aspect (width / height) for rig framing (`GateCamera::at_time`); the app sets it
    /// from the render size before it asks for a camera.
    pub aspect: f32,
    /// Path to the loaded world JSON (for `rge.world` initial document sync).
    pub world_path: PathBuf,
    /// Optional camera override written by a Luau script (`--features script`).
    pub script_camera: Option<ScriptCameraOverride>,
    /// Declarative UI data, patches, toasts, and actions mirrored from a Luau script.
    pub script_ui: ScriptUiState,
    /// Audio commands queued by Luau scripts since session start (drained or inspected by audio hook/tests).
    pub script_audio: Vec<ScriptAudioEvent>,
    /// Latest `rge.world.revision()` synced into this session.
    pub script_world_revision: u64,
    /// Latest `rge.world.time_of_day()` hours synced into this session.
    pub script_time_of_day_hours: Option<f32>,
    /// Queued interactive clock shortcuts (`KeyT`, `BracketLeft`, `BracketRight`).
    pending_clock_keys: Vec<String>,
    scrub_left_held: bool,
    scrub_right_held: bool,
}

/// Pose looking from `eye` at `target` (same convention as the scene-gate cameras).
pub fn pose_from(eye: Vec3, target: Vec3, fov_y_rad: f32, clip: (f32, f32)) -> Pose {
    let offset = eye - target;
    let distance = offset.length().max(0.5);
    let dir = offset / distance;
    let mut pose = crate::outdoor_world::default_pose();
    pose.focus = agf_core::camera::Focus { u: target.x, v: target.z, h: target.y };
    pose.distance = distance;
    pose.yaw_rad = (-dir.x).atan2(-dir.z);
    pose.pitch_rad = -dir.y.clamp(-1.0, 1.0).asin();
    pose.fov_y_rad = fov_y_rad;
    pose.near = clip.0;
    pose.far = clip.1;
    pose
}

pub fn resolve_world(play_dir: &Path, cfg: &PlayConfig) -> PathBuf {
    play_dir.join(&cfg.world)
}

impl Session {
    /// Build everything CPU-side (world, collision, actors). Slow; run behind the loading screen.
    pub fn load(cfg: PlayConfig, play_dir: &Path, world_override: Option<&Path>, progress: &dyn Fn(&str)) -> Result<Self> {
        let world_path = world_override.map(Path::to_path_buf).unwrap_or_else(|| resolve_world(play_dir, &cfg));
        progress(&format!("building world {}", world_path.display()));
        let mut bundle = crate::world_builder::build_world_file(&world_path, None)?;
        let mut diagnostics = bundle.diagnostics.clone();
        let map = InputMap::from_json(&std::fs::read(play_dir.join(&cfg.input_map)).with_context(|| format!("input map {}", cfg.input_map))?)?;
        let hero = bundle.world.actors.iter().position(|a| a.id == cfg.hero.actor);
        if hero.is_none() {
            diagnostics.push(format!("hero actor `{}` not loaded (model missing? set AGF_ASSET_PATH); the camera still follows the controller", cfg.hero.actor));
        }
        let dragon = cfg.hero.look_at_actor.as_ref().and_then(|id| bundle.world.actors.iter().position(|a| &a.id == id));
        let [sx, sz] = cfg.hero.spawn;
        let spawn = Vec3::new(sx, bundle.terrain(sx, sz), sz);
        let yaw = cfg.hero.yaw_deg.to_radians();
        // Collision snapshot with the LOD state around the spawn (full-detail building meshes are
        // used regardless; scatter near the hero is at its finest LOD).
        bundle.world.animate(0.0);
        bundle.world.update_lod(spawn + Vec3::Y * 1.6);
        progress("building collision proxies");
        let skip: Vec<usize> = bundle
            .world
            .actors
            .iter()
            .flat_map(|a| std::iter::once(a.shape_index).chain(a.attachments.iter().map(|t| t.shape)))
            .collect();
        let built = collision_build::build(&bundle.world, &BundleGround(&bundle), &cfg.collision, cfg.controller.wade_depth_m, &skip);
        // Verified-clear spawn: the nearest point to the data spawn where the body fits and it
        // can step away in most directions (not wedged against a cliff or inside a collider).
        let spawn = {
            let g = BundleGround(&bundle);
            let w = World { ground: &g, collision: &built.collision, bounds: Some(cfg.collision.region) };
            let c = agf_core::play::controller::Controller::new(cfg.controller.clone());
            match clear_spawn(&c, &w, spawn) {
                Some(p) => {
                    if p.distance(spawn) > 0.05 {
                        diagnostics.push(format!("spawn moved {:.1} m to a clear spot {:?} (data spawn was blocked)", p.distance(spawn), p.to_array()));
                    }
                    p
                }
                None => {
                    diagnostics.push("no clear spawn within 30 m of the data spawn; using it as is".into());
                    spawn
                }
            }
        };
        let mut sim = PlayerSim::new(map, cfg.controller.clone(), cfg.camera.clone(), spawn, yaw);
        {
            let g = BundleGround(&bundle);
            let w = World { ground: &g, collision: &built.collision, bounds: None };
            sim.controller.respawn(&mut sim.state, &w);
        }
        let cameras = crate::world_builder::world_cameras(&bundle);
        let find = |n: &String, what: &str, diags: &mut Vec<String>| {
            let i = cameras.iter().position(|c| c.name == n.as_str());
            if i.is_none() {
                diags.push(format!("camera_modes.{what}: world has no camera `{n}`"));
            }
            i
        };
        let follow = cfg.camera_modes.follow.iter().filter_map(|n| find(n, "follow", &mut diagnostics)).collect();
        let cinematic = cfg.camera_modes.cinematic.iter().filter_map(|n| find(n, "cinematic", &mut diagnostics)).collect();
        let clip = crate::world_builder::clip_planes(&bundle);
        let look: LookTarget = Arc::new(Mutex::new(None));
        if let Some(h) = hero
            && let Some(m) = bundle.world.actors[h].motion()
        {
            let shared = Arc::clone(&look);
            m.set_look_target(Some(Arc::new(move |_t| *shared.lock().unwrap_or_else(|e| e.into_inner()))));
        }
        if let Some(h) = hero
            && let Some(soft) = &bundle.world.actors[h].soft
        {
            let w = cfg.hero.wind_m_s;
            soft.set_wind(Some(Arc::new(agf_core::soft::SimpleWind { velocity: Vec3::from(w), gust: 0.4 })));
        }
        let quality = cfg.quality_order().iter().position(|q| *q == cfg.quality.default).unwrap_or(0);
        let mut s = Self {
            collision_report: built.report,
            collision: built.collision,
            canopies: built.canopies,
            cfg,
            bundle,
            sim,
            live_presentation: false,
            cameras,
            follow,
            cinematic,
            mode: CamMode::Player,
            clip,
            show_help: true,
            show_stats: false,
            show_debug: false,
            quality,
            quit: false,
            muted: false,
            hero,
            dragon,
            look,
            prev_yaw: yaw,
            diagnostics,
            events: Vec::new(),
            last_t: 0.0,
            reported_actions: Default::default(),
            hero_hidden: false,
            aspect: 16.0 / 9.0,
            world_path,
            script_camera: None,
            script_ui: ScriptUiState::default(),
            script_audio: Vec::new(),
            script_world_revision: 0,
            script_time_of_day_hours: None,
            pending_clock_keys: Vec::new(),
            scrub_left_held: false,
            scrub_right_held: false,
        };
        s.present(0.0);
        Ok(s)
    }

    pub fn hero_actor_index(&self) -> Option<usize> {
        self.hero
    }

    pub fn dragon_actor_index(&self) -> Option<usize> {
        self.dragon
    }

    pub fn tick_s(&self) -> f32 {
        self.sim.tick_s()
    }
    /// World time: simulation ticks, so the dragon loop replays with the input path.
    pub fn world_t(&self) -> f32 {
        (self.sim.tick as f64 * self.sim.tick_s() as f64) as f32
    }

    /// Sample the world on the same timeline as the interpolated live hero.
    pub fn render_t(&self) -> f32 {
        let alpha = if self.live_presentation { self.sim.alpha() } else { 1.0 };
        presentation_time(self.sim.tick, self.tick_s(), alpha)
    }

    /// Queue a raw event (window, replay or test: the same path).
    pub fn push(&mut self, e: RawInput) {
        match &e {
            RawInput::Key { code, down } => match code.as_str() {
                "KeyT" if *down => self.pending_clock_keys.push("KeyT".into()),
                "BracketLeft" => {
                    if *down && !self.scrub_left_held {
                        self.pending_clock_keys.push("BracketLeft".into());
                    }
                    self.scrub_left_held = *down;
                }
                "BracketRight" => {
                    if *down && !self.scrub_right_held {
                        self.pending_clock_keys.push("BracketRight".into());
                    }
                    self.scrub_right_held = *down;
                }
                _ => {}
            },
            RawInput::Focus { focused: false } => {
                self.scrub_left_held = false;
                self.scrub_right_held = false;
            }
            _ => {}
        }
        self.sim.push(e);
    }

    fn step_with(&mut self, ticks: Option<u32>, dt: f32, feed: Option<&agf_core::play::input::InputRecording>) {
        let g = BundleGround(&self.bundle);
        let cw = &self.collision;
        let w = World { ground: &g, collision: cw, bounds: Some(self.cfg.collision.region) };
        let canopies = &self.canopies;
        let occ = |a: Vec3, b: Vec3| {
            // Solid colliders (not water barriers) stop the camera; so do canopies, before it
            // enters foliage.
            let leaf = canopies
                .iter()
                .filter(|(lo, hi)| (((*lo + *hi) * 0.5) - a).length() < 25.0)
                .filter_map(|(lo, hi)| segment_box(a, b, *lo, *hi))
                .reduce(f32::min);
            let hit = match (cw.raycast(a, b, 0.15), leaf) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            };
            // Terrain occlusion: march the segment against the heightfield.
            let n = 24;
            let terrain = (1..=n).map(|k| k as f32 / n as f32).find(|f| {
                let p = a.lerp(b, *f);
                p.y < g.height(p.x, p.z) + 0.1
            });
            match (hit, terrain) {
                (Some(x), Some(y)) => Some(x.min((y - 1.0 / n as f32).max(0.0))),
                (x, None) => x,
                (None, Some(y)) => Some((y - 1.0 / n as f32).max(0.0)),
            }
        };
        self.sim.camera_input = self.mode == CamMode::Player;
        match ticks {
            Some(n) => {
                self.sim.pressed.clear();
                self.sim.pressed_edges.clear();
                for _ in 0..n {
                    if let Some(r) = feed {
                        self.sim.feed(r);
                    }
                    self.sim.step(&w, &occ);
                }
            }
            None => {
                self.sim.advance(dt, &w, &occ);
            }
        }
    }

    /// Advance real time (live play).
    pub fn advance(&mut self, dt: f32) {
        self.advance_with_director(dt, None);
    }

    pub(super) fn advance_with_director(&mut self, dt: f32, director: CameraDirector<'_>) {
        self.live_presentation = true;
        self.step_with(None, dt, None);
        self.after_step(dt, director);
    }

    /// Advance exactly `n` ticks with no recording (headless deterministic stepping).
    pub fn advance_ticks(&mut self, n: u32) {
        self.advance_fixed_with_director(n, None, None);
    }

    /// Advance exactly `n` ticks feeding a recording (benchmark replay).
    pub fn advance_replay(&mut self, n: u32, rec: &agf_core::play::input::InputRecording) {
        self.advance_fixed_with_director(n, Some(rec), None);
    }

    pub(super) fn advance_fixed_with_director(
        &mut self,
        n: u32,
        rec: Option<&agf_core::play::input::InputRecording>,
        director: CameraDirector<'_>,
    ) {
        self.live_presentation = false;
        let dt = n as f32 * self.tick_s();
        self.step_with(Some(n), dt, rec);
        self.after_step(dt, director);
    }

    fn after_step(&mut self, dt: f32, director: CameraDirector<'_>) {
        let scripted = director.is_some();
        if let Some(choose) = director {
            choose(self);
        }
        let pressed = std::mem::take(&mut self.sim.pressed);
        for a in &pressed {
            match a.as_str() {
                "toggle_camera" if !scripted => {
                    self.mode = match self.mode {
                        CamMode::Player if !self.follow.is_empty() => CamMode::Follow(0),
                        CamMode::Follow(i) if i + 1 < self.follow.len() => CamMode::Follow(i + 1),
                        _ => CamMode::Player,
                    }
                }
                "cycle_cinematic" if !scripted => {
                    self.mode = match self.mode {
                        CamMode::Cinematic(i) if i + 1 < self.cinematic.len() => CamMode::Cinematic(i + 1),
                        CamMode::Cinematic(_) => CamMode::Player,
                        _ if !self.cinematic.is_empty() => CamMode::Cinematic(0),
                        m => m,
                    }
                }
                "toggle_camera" | "cycle_cinematic" => {}
                "toggle_help" => self.show_help = !self.show_help,
                "toggle_debug" => self.show_debug = !self.show_debug,
                "toggle_stats" => self.show_stats = !self.show_stats,
                "cycle_quality" => self.quality = (self.quality + 1) % self.cfg.quality.presets.len().max(1),
                "cycle_season" => {
                    let s = self.bundle.world.cycle_season();
                    self.script_ui
                        .toasts
                        .push((format!("季节切换：{}", s.label_zh()), 2.2));
                }
                "quit" => self.quit = true,
                "toggle_mute" => self.muted = !self.muted,
                other => {
                    if let (Some(h), Some(clip)) = (self.hero, self.cfg.hero.actions.get(other))
                        && let Some(m) = self.bundle.world.actors[h].motion()
                        && let Err(e) = m.set_action(clip)
                        && self.reported_actions.insert(other.to_string())
                    {
                        self.diagnostics.push(format!("action `{other}`: {e:#} (ignored until the clip is in the model)"));
                    }
                }
            }
        }
        self.sim.pressed = pressed;
        for key in std::mem::take(&mut self.pending_clock_keys) {
            match key.as_str() {
                "KeyT" => {
                    let next = self.bundle.world.time_of_day.next();
                    self.bundle.world.set_time_of_day(next);
                }
                "BracketLeft" => {
                    let next = (self.bundle.world.hour - 0.5).rem_euclid(24.0);
                    self.bundle.world.set_hour(next);
                }
                "BracketRight" => {
                    let next = (self.bundle.world.hour + 0.5).rem_euclid(24.0);
                    self.bundle.world.set_hour(next);
                }
                _ => {}
            }
        }
        self.present(dt);
    }

    /// Pose the scene for the current presentation frame: world animation, hero, look-at, LOD.
    fn present(&mut self, dt: f32) {
        self.refresh_presentation(dt, true);
    }

    /// Re-apply world animation, hero placement/look-at, LOD, and script UI toast timers after
    /// a Luau script mutates actor overrides, hero transform, camera, or world fields.
    pub fn refresh_script_presentation(&mut self, dt: f32) {
        if dt > 0.0 {
            for (_, rem) in &mut self.script_ui.toasts {
                *rem -= dt;
            }
            self.script_ui.toasts.retain(|(_, rem)| *rem > 0.0);
        }
        self.refresh_presentation(dt, false);
    }

    fn refresh_presentation(&mut self, dt: f32, emit_motion_events: bool) {
        let t = self.render_t();
        let world_t = self.world_t();
        let s = &self.sim.state;
        let (hero_pos, hero_yaw) = if self.live_presentation {
            let (pos, yaw, _, _) = self.sim.interpolated();
            (pos, yaw)
        } else {
            // Keep the exact simulation pose for fixed-step evidence (including its float bits).
            (s.pos, s.yaw)
        };
        let world = &mut self.bundle.world;
        if emit_motion_events && dt > 0.0 {
            let scrub = (self.scrub_right_held as i32 - self.scrub_left_held as i32) as f32;
            if scrub != 0.0 {
                let next = (world.hour + scrub * 2.0 * dt).rem_euclid(24.0);
                world.set_hour(next);
            } else {
                world.advance_day_cycle(dt);
            }
        }
        if emit_motion_events && world.season_cycle_length_s > 0.0 {
            world.advance_season_cycle(dt);
        }
        world.animate(t);
        if let Some(h) = self.hero {
            let actor = &world.actors[h];
            let fwd = actor.motion().map_or(Vec3::Z, |m| m.model_forward);
            let mf = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::Z);
            let root = Mat4::from_rotation_translation(Quat::from_euler(EulerRot::YXZ, hero_yaw, 0.0, 0.0) * Quat::from_rotation_arc(mf, Vec3::Z), hero_pos);
            let model = actor.place(root);
            if emit_motion_events && let Some(m) = actor.motion() {
                let turn = if dt > 0.0 { wrap(s.yaw - self.prev_yaw) / dt } else { 0.0 };
                m.set_locomotion(s.speed(), turn, dt, actor.scale());
            }
            // `animate` just rebuilt the shape list, so this borrows it in place (no copy).
            let shapes = Arc::make_mut(&mut world.scene.shapes);
            if let Some(sh) = shapes.get_mut(actor.shape_index) {
                sh.placement.model = model;
            }
            agf_core::attach::update(shapes, &actor.attachments, t);
            if let Some(soft) = &actor.soft {
                soft.set_actor_transform(model);
            }
            // Look at the dragon while it is near enough.
            let target = self.dragon.and_then(|d| {
                let p = Vec3::from(world.actors[d].position(t));
                (p.distance(s.pos) <= self.cfg.hero.look_at_range_m).then_some((p, model))
            });
            *self.look.lock().unwrap_or_else(|e| e.into_inner()) = target;
        }
        if emit_motion_events {
            self.prev_yaw = s.yaw;
            self.events.clear();
            if world_t > self.last_t {
                for a in &self.bundle.world.actors {
                    if let Some(m) = a.motion() {
                        self.events.extend(m.events(self.last_t, world_t).into_iter().map(|e| (a.id.clone(), e)));
                    }
                }
            }
            self.last_t = world_t;
        }
        // LOD / scatter follow the hero in the player camera, not the orbiting eye: rotating the
        // view must not rebuild scatter (that was a frame-time spike source).
        let eye = match (self.script_camera.as_ref(), self.mode) {
            (Some(sc), _) => sc.eye,
            (None, CamMode::Player) => self.sim.state.pos + Vec3::Y * 1.6,
            (None, _) => self.camera().0,
        };
        self.bundle.world.update_lod(eye);
        // Fade the character out when the camera is inside or right next to it.
        if let Some(h) = self.hero {
            let head = self.sim.state.pos + Vec3::Y * (self.cfg.controller.height_m * 0.8);
            let (cam, _, _) = self.camera();
            let near = self.script_camera.is_none()
                && self.mode == CamMode::Player
                && cam.distance(head) < self.cfg.camera.hide_character_within_m;
            self.hero_hidden = near;
            if near {
                let world = &mut self.bundle.world;
                let actor = &world.actors[h];
                let mut idx = vec![actor.shape_index];
                idx.extend(actor.attachments.iter().map(|a| a.shape));
                let shapes = Arc::make_mut(&mut world.scene.shapes);
                for i in idx {
                    if let Some(sh) = shapes.get_mut(i) {
                        sh.placement.model = Mat4::from_scale(Vec3::ZERO);
                    }
                }
            }
        }
    }

    /// How far the character can walk straight from its position in 16 directions (m, capped
    /// at `max`) and what stopped it, for diagnosing a trapped spawn.
    pub fn probe_walk(&self, max: f32) -> Vec<(f32, f32, String)> {
        let g = BundleGround(&self.bundle);
        let w = World { ground: &g, collision: &self.collision, bounds: Some(self.cfg.collision.region) };
        let c = &self.sim.controller;
        (0..16)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                let (d, why) = c.probe(&w, self.sim.state.pos, glam::Vec2::new(a.sin(), a.cos()), max);
                (a.to_degrees(), d, why.unwrap_or_default())
            })
            .collect()
    }

    /// Walkability and cover at a candidate spawn: free straight-line distance in 16 directions
    /// (min / median / max), trees within 8 m, ground height, distance to the dragon's start.
    pub fn probe_spawn(&mut self, xz: [f32; 2]) -> serde_json::Value {
        let saved = self.sim.state.clone();
        let y = self.bundle.terrain(xz[0], xz[1]);
        self.sim.state.pos = Vec3::new(xz[0], y, xz[1]);
        let mut d: Vec<f32> = self.probe_walk(40.0).iter().map(|x| x.1).collect();
        d.sort_by(f32::total_cmp);
        self.sim.state = saved;
        let p = Vec3::new(xz[0], y, xz[1]);
        let trees = self.canopies.iter().filter(|(lo, hi)| Vec3::new((lo.x + hi.x) * 0.5, p.y, (lo.z + hi.z) * 0.5).distance(p) < 8.0).count();
        let dragon = self.dragon.map(|i| Vec3::from(self.bundle.world.actors[i].position(0.0)).distance(p));
        serde_json::json!({"at": xz, "ground_m": y, "water": y < self.bundle.water_level, "free_walk_min_med_max_m": [d[0], d[d.len() / 2], d[d.len() - 1]], "trees_within_8m": trees, "dragon_perch_distance_m": dragon})
    }

    /// Current camera: (eye, target, vertical fov).
    pub fn camera(&self) -> (Vec3, Vec3, f32) {
        self.camera_at(self.render_t())
    }

    /// Tick-aligned camera sample for deterministic evidence, not display.
    pub(super) fn tick_camera(&self) -> (Vec3, Vec3, f32) {
        self.camera_at(self.world_t())
    }

    fn camera_at(&self, t: f32) -> (Vec3, Vec3, f32) {
        if let Some(sc) = &self.script_camera {
            return (sc.eye, sc.target, sc.fov_y_rad);
        }
        let gate = |i: usize| {
            let c = self.cameras[i].at_time(&self.bundle.world, t, self.aspect);
            (Vec3::from(c.eye), Vec3::from(c.target), c.fov_y_rad)
        };
        match self.mode {
            CamMode::Player => (self.sim.camera.eye, self.sim.camera.target(), self.cfg.camera.fov_deg.to_radians()),
            CamMode::Follow(i) => gate(self.follow[i]),
            CamMode::Cinematic(i) => gate(self.cinematic[i]),
        }
    }
    pub fn pose(&self) -> Pose {
        let (e, t, f) = self.camera();
        pose_from(e, t, f, self.clip)
    }
    pub fn mode_label(&self) -> String {
        if let Some(sc) = &self.script_camera {
            return format!("script:{}", sc.name);
        }
        match self.mode {
            CamMode::Player => "player".into(),
            CamMode::Follow(i) => format!("follow:{}", self.cameras[self.follow[i]].name),
            CamMode::Cinematic(i) => format!("cinematic:{}", self.cameras[self.cinematic[i]].name),
        }
    }
    /// Stable identifier of the active camera (`"player"`, world camera name, or script camera name).
    pub fn active_camera_id(&self) -> String {
        if let Some(sc) = &self.script_camera {
            return sc.name.clone();
        }
        match self.mode {
            CamMode::Player => "player".into(),
            CamMode::Follow(i) => self.cameras[self.follow[i]].name.to_string(),
            CamMode::Cinematic(i) => self.cameras[self.cinematic[i]].name.to_string(),
        }
    }
    /// Resolved world camera names available to `toggle_camera` (`CamMode::Follow`).
    pub fn follow_camera_names(&self) -> Vec<String> {
        self.follow.iter().map(|&i| self.cameras[i].name.to_string()).collect()
    }
    /// Resolved world camera names available to `cycle_cinematic` (`CamMode::Cinematic`).
    pub fn cinematic_camera_names(&self) -> Vec<String> {
        self.cinematic.iter().map(|&i| self.cameras[i].name.to_string()).collect()
    }
    /// Whether the most recent simulation batch routed look/zoom input to the player orbit camera.
    pub fn camera_input_enabled(&self) -> bool {
        self.sim.camera_input
    }
    pub fn quality_name(&self) -> String {
        self.cfg.quality_order()[self.quality].clone()
    }
    /// Dragon routine state for the overlay (script override takes precedence over JSON routine).
    pub fn dragon_state(&self) -> Option<(String, f32)> {
        if let Some(d) = self.dragon {
            let actor = &self.bundle.world.actors[d];
            if let Some(ov) = actor.script_override()
                && let Some(st) = &ov.state
            {
                return Some((st.clone(), 0.0));
            }
            if let Some(r) = actor.routine.as_ref() {
                let p = r.sample(self.world_t());
                return Some((p.state, p.state_u));
            }
        }
        self.script_ui
            .data
            .get("dragon.state")
            .and_then(Value::as_str)
            .map(|st| (st.to_string(), 0.0))
    }
    /// Current hero look-at world point (if look-at is active), for CPU verification tests.
    pub fn current_look_target(&self) -> Option<Vec3> {
        self.look.lock().unwrap_or_else(|e| e.into_inner()).map(|(p, _)| p)
    }
    pub fn world(&self) -> &RivervaleWorld {
        &self.bundle.world
    }
    pub fn status(&self) -> Value {
        let s = &self.sim.state;
        json!({"tick": self.sim.tick, "world_t": self.world_t(), "pos": s.pos.to_array(), "yaw": s.yaw, "speed": s.speed(),
            "grounded": s.grounded, "camera": self.mode_label(), "quality": self.quality_name(), "dragon": self.dragon_state().map(|d| d.0)})
    }

    /// Canonical pure-CPU frame summary (actors, transforms, cameras, hero, UI/audio) for headless
    /// alignment between JSON routines and Luau scripts.
    pub fn cpu_summary(&self) -> Value {
        use sha2::{Digest, Sha256};
        let t = self.world_t();
        let (eye, target, fov_rad) = self.tick_camera();
        let mut actors_map = serde_json::Map::new();
        for a in &self.bundle.world.actors {
            let pos = a.position(t);
            let centre = a.centre(t);
            let model = self
                .bundle
                .world
                .scene
                .shapes
                .get(a.shape_index)
                .map(|sh| sh.placement.model.to_cols_array())
                .unwrap_or_else(|| a.transform(t).to_cols_array());
            let (source, state) = if let Some(ov) = a.script_override() {
                ("script", ov.state.clone())
            } else if let Some(r) = &a.routine {
                ("routine", Some(r.sample(t).state))
            } else {
                ("static", None)
            };
            actors_map.insert(
                a.id.clone(),
                json!({
                    "source": source,
                    "position": pos,
                    "centre": centre,
                    "model_matrix": model,
                    "state": state,
                }),
            );
        }
        let mut cam_samples = serde_json::Map::new();
        for cam in &self.cameras {
            let c = cam.at_time(&self.bundle.world, t, self.aspect);
            cam_samples.insert(
                cam.name.to_string(),
                json!({
                    "eye": c.eye,
                    "target": c.target,
                    "fov_deg": c.fov_y_rad.to_degrees(),
                }),
            );
        }
        let mut body = json!({
            "world": self.bundle.desc.id,
            "tick": self.sim.tick,
            "world_t": t,
            "time_of_day": format!("{:?}", self.bundle.world.time_of_day),
            "world_revision": self.script_world_revision,
            "hero": {
                "pos": self.sim.state.pos.to_array(),
                "yaw": self.sim.state.yaw,
                "speed": self.sim.state.speed(),
                "grounded": self.sim.state.grounded,
                "look_target": self.current_look_target().map(|p| p.to_array()),
            },
            "dragon_state": self.dragon_state().map(|(s, _)| s),
            "active_camera": {
                "mode": self.mode_label(),
                "eye": eye.to_array(),
                "target": target.to_array(),
                "fov_deg": fov_rad.to_degrees(),
            },
            "world_cameras": cam_samples,
            "actors": actors_map,
            "ui_data": self.script_ui.data,
            "audio_events_count": self.script_audio.len(),
        });
        let canonical = serde_json::to_vec(&body).unwrap_or_default();
        let digest = Sha256::digest(&canonical);
        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        body["digest_sha256"] = Value::String(hex);
        body
    }
}

fn presentation_time(tick: u64, tick_s: f32, alpha: f32) -> f32 {
    let tick = tick as f64;
    let sample = if alpha == 1.0 {
        tick
    } else {
        (tick - 1.0 + f64::from(alpha.clamp(0.0, 1.0))).max(0.0)
    };
    (sample * f64::from(tick_s)) as f32
}

#[cfg(test)]
mod tests {
    use super::presentation_time;

    #[test]
    fn render_t_alpha_one_matches_world_tick() {
        let tick_s = 1.0_f32 / 60.0;
        for tick in [0_u64, 1, 60, 3600] {
            let world_t = (tick as f64 * f64::from(tick_s)) as f32;
            assert_eq!(presentation_time(tick, tick_s, 1.0).to_bits(), world_t.to_bits());
        }
    }

    #[test]
    fn render_t_half_alpha_is_between_ticks_and_clamped_at_startup() {
        let tick_s = 1.0_f32 / 60.0;
        let t = presentation_time(2, tick_s, 0.5);
        assert!(tick_s < t && t < 2.0 * tick_s);
        assert_eq!(t, 1.5 * tick_s);
        assert_eq!(presentation_time(0, tick_s, 0.5), 0.0);
    }
}

/// Nearest clear spawn: the body fits, and it can walk 1 m away in at least 6 of 8 directions.
fn clear_spawn(c: &agf_core::play::controller::Controller, w: &World, want: Vec3) -> Option<Vec3> {
    let ok = |x: f32, z: f32| -> Option<Vec3> {
        let feet = c.settle(w, x, z)?;
        let free = (0..8)
            .filter(|k| {
                let a = *k as f32 * std::f32::consts::FRAC_PI_4;
                c.probe(w, feet, glam::Vec2::new(a.sin(), a.cos()), 1.0).1.is_none()
            })
            .count();
        (free >= 6).then_some(feet)
    };
    if let Some(p) = ok(want.x, want.z) {
        return Some(p);
    }
    let mut r = 0.5;
    while r <= 30.0 {
        let n = ((r * std::f32::consts::TAU) / 0.5).ceil() as usize;
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            if let Some(p) = ok(want.x + r * a.sin(), want.z + r * a.cos()) {
                return Some(p);
            }
        }
        r += 0.5;
    }
    None
}

/// Entry fraction of segment a -> b into the box (None if it misses or starts inside).
fn segment_box(a: Vec3, b: Vec3, lo: Vec3, hi: Vec3) -> Option<f32> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for i in 0..3 {
        if d[i].abs() < 1e-8 {
            if a[i] < lo[i] || a[i] > hi[i] {
                return None;
            }
        } else {
            let (mut ta, mut tb) = ((lo[i] - a[i]) / d[i], (hi[i] - a[i]) / d[i]);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return None;
            }
        }
    }
    (t0 > 0.0).then_some(t0)
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}
