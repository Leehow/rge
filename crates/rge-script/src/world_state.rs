//! Pure-CPU host state shared between Rust callers and sandboxed Luau API v0 bindings.
//!
//! No GPU, window, or audio-device handles live here: scripts read/write deterministic data
//! structures and emit typed commands that the engine host applies.
use crate::rng::ScriptRng;
use agf_assets::mesh_gen::{BuiltMesh, MeshRecipe, build_glb};
use agf_assets::world_cinematic::{CameraKey, CameraPathDesc};
use agf_core::play::input::InputFrame;
use agf_core::routine::{Routine, RoutineDesc, RoutinePose};
use agf_core::{Camera, Clock, Scene};
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use rge_ui::{UiAction, UiPatch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

pub const MAX_POINTER_SEGMENTS: usize = 64;
pub const MAX_POINTER_BYTES: usize = 4096;

/// Native host resource ceilings enforced at the Rust boundary (S2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceLimits {
    pub max_meshes: usize,
    pub max_mesh_total_bytes: usize,
    pub max_routines: usize,
    pub max_entities: usize,
    pub max_logs: usize,
    pub max_emitted_events: usize,
    pub max_pending_events: usize,
    pub max_ui_patches: usize,
    pub max_ui_toasts: usize,
    pub max_ui_actions_out: usize,
    pub max_audio_commands: usize,
    pub max_callbacks: usize,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_meshes: 64,
            max_mesh_total_bytes: 64 * 1024 * 1024,
            max_routines: 128,
            max_entities: 4096,
            max_logs: 4096,
            max_emitted_events: 4096,
            max_pending_events: 1024,
            max_ui_patches: 4096,
            max_ui_toasts: 256,
            max_ui_actions_out: 1024,
            max_audio_commands: 4096,
            max_callbacks: 512,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityTransform {
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for EntityTransform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation_deg: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimPlaybackRequest {
    pub clip: String,
    pub speed: f32,
    pub looping: bool,
    pub fade_s: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityAttachment {
    pub socket: String,
    pub model: String,
    pub grip_pos: [f32; 3],
    pub grip_rot_deg: [f32; 3],
    pub grip_scale: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveToOrder {
    pub target: [f32; 3],
    pub speed_mps: f32,
}

/// Provenance of a transform written by `entity.set_routine_pose`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoutineSample {
    pub handle: String,
    pub routine_time_s: f32,
    pub world_time_s: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityRecord {
    pub id: String,
    pub model: Option<String>,
    pub transform: EntityTransform,
    pub move_to: Option<MoveToOrder>,
    pub anim: Option<AnimPlaybackRequest>,
    pub attachments: BTreeMap<String, EntityAttachment>,
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine_sample: Option<RoutineSample>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub fov_deg: Option<f64>,
    pub focal_length_mm: Option<f64>,
    pub time_of_day: Option<f64>,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            eye: [0.0, 10.0, 20.0],
            target: [0.0, 0.0, 0.0],
            fov_deg: Some(45.0),
            focal_length_mm: None,
            time_of_day: None,
        }
    }
}

impl CameraPose {
    pub fn lerp(&self, other: &Self, alpha: f64) -> Self {
        let a = alpha.clamp(0.0, 1.0);
        let lerp3 = |u: [f64; 3], v: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| u[i] + (v[i] - u[i]) * a)
        };
        let lerp_opt = |u: Option<f64>, v: Option<f64>| match (u, v) {
            (Some(x), Some(y)) => Some(x + (y - x) * a),
            (Some(x), None) => Some(x),
            (None, Some(y)) => Some(y),
            (None, None) => None,
        };
        Self {
            eye: lerp3(self.eye, other.eye),
            target: lerp3(self.target, other.target),
            fov_deg: lerp_opt(self.fov_deg, other.fov_deg),
            focal_length_mm: lerp_opt(self.focal_length_mm, other.focal_length_mm),
            time_of_day: lerp_opt(self.time_of_day, other.time_of_day),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraFollow {
    pub kind: String,
    pub actor: String,
    pub distance_m: f64,
    pub height_m: f64,
    pub yaw_deg: f64,
    pub orbit_deg_s: f64,
    pub look_ahead_s: f64,
    pub eye_m: Option<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AudioCommand {
    Play {
        handle: u64,
        clip_id: String,
        bus: String,
        volume: f32,
        pitch: f32,
        looping: bool,
        position: Option<[f32; 3]>,
    },
    Stop {
        handle: u64,
    },
    SetBusVolume {
        bus: String,
        volume: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub tick: u64,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptEvent {
    pub tick: u64,
    pub name: String,
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PickResult {
    pub object: Option<String>,
    pub cell: Option<[i32; 2]>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Snapshot of all script-mutable host fields for atomic hot-reload/load transactions (C1).
#[derive(Clone)]
pub struct HostStateTxSnapshot {
    rng: ScriptRng,
    module_rngs: BTreeMap<String, ScriptRng>,
    entities: BTreeMap<String, EntityRecord>,
    next_entity_seq: u64,
    cameras: BTreeMap<String, CameraPose>,
    active_camera: Option<String>,
    camera_follow: Option<CameraFollow>,
    camera_sequences: BTreeMap<String, CameraPathDesc>,
    world_json: Value,
    world_revision: u64,
    time_of_day: f32,
    day_cycle_length_s: f32,
    season_phase: Option<f32>,
    season_cycle_length_s: f32,
    routines: BTreeMap<String, Arc<Routine>>,
    next_routine_seq: u64,
    meshes: BTreeMap<String, Arc<BuiltMesh>>,
    next_mesh_seq: u64,
    ui_data: BTreeMap<String, Value>,
    ui_patches: Vec<UiPatch>,
    ui_toasts: Vec<(String, f32)>,
    ui_actions_in: Vec<UiAction>,
    ui_actions_out: Vec<UiAction>,
    audio_commands: Vec<AudioCommand>,
    audio_bus_volumes: BTreeMap<String, f32>,
    next_audio_handle: u64,
    logs: Vec<LogEntry>,
    emitted_events: Vec<ScriptEvent>,
    pending_events: VecDeque<ScriptEvent>,
}

/// Complete deterministic host state accessible to Luau scripts through API v0.
pub struct HostState {
    pub clock: Clock,
    pub tick_hz: f32,
    pub time_s: f64,
    pub dt_s: f64,
    pub frame: u64,
    fixed_ticks: u64,
    extra_time_s: f64,

    pub rng: ScriptRng,
    pub module_rngs: BTreeMap<String, ScriptRng>,
    pub limits: ResourceLimits,

    pub input: InputFrame,
    pub pointer: [f32; 2],
    pub pick_scene: Option<(Camera, Scene)>,

    pub entities: BTreeMap<String, EntityRecord>,
    next_entity_seq: u64,

    pub cameras: BTreeMap<String, CameraPose>,
    pub active_camera: Option<String>,
    pub camera_follow: Option<CameraFollow>,
    pub camera_sequences: BTreeMap<String, CameraPathDesc>,

    pub world_json: Value,
    /// Authoritative backend replica projection (read-only to scripts via `/replica/...`).
    pub replica_json: Value,
    pub world_revision: u64,
    pub time_of_day: f32,
    /// Continuous 24h cycle period in seconds (`0.0` = paused).
    pub day_cycle_length_s: f32,
    /// Script-controlled seasonal phase `[0, 4)` (`None` leaves the world's season untouched).
    pub season_phase: Option<f32>,
    /// Script-controlled full 4-season cycle duration in seconds (`0` = static).
    pub season_cycle_length_s: f32,

    pub routines: BTreeMap<String, Arc<Routine>>,
    next_routine_seq: u64,
    pub meshes: BTreeMap<String, Arc<BuiltMesh>>,
    next_mesh_seq: u64,

    pub ui_data: BTreeMap<String, Value>,
    pub ui_patches: Vec<UiPatch>,
    pub ui_toasts: Vec<(String, f32)>,
    pub ui_actions_in: Vec<UiAction>,
    pub ui_actions_out: Vec<UiAction>,

    pub audio_commands: Vec<AudioCommand>,
    pub audio_bus_volumes: BTreeMap<String, f32>,
    next_audio_handle: u64,

    pub logs: Vec<LogEntry>,
    pub emitted_events: Vec<ScriptEvent>,
    pub pending_events: VecDeque<ScriptEvent>,
}

impl HostState {
    pub fn new(seed: u64, tick_hz: f32) -> Self {
        Self::with_limits(seed, tick_hz, ResourceLimits::default())
    }

    pub fn with_limits(seed: u64, tick_hz: f32, limits: ResourceLimits) -> Self {
        let mut bus = BTreeMap::new();
        bus.insert("master".to_string(), 1.0);
        bus.insert("sfx".to_string(), 1.0);
        bus.insert("music".to_string(), 1.0);
        Self {
            clock: Clock::new(seed),
            tick_hz: tick_hz.max(1.0),
            time_s: 0.0,
            dt_s: 0.0,
            frame: 0,
            fixed_ticks: 0,
            extra_time_s: 0.0,
            rng: ScriptRng::from_seed(seed),
            module_rngs: BTreeMap::new(),
            limits,
            input: InputFrame::default(),
            pointer: [0.0, 0.0],
            pick_scene: None,
            entities: BTreeMap::new(),
            next_entity_seq: 1,
            cameras: BTreeMap::new(),
            active_camera: None,
            camera_follow: None,
            camera_sequences: BTreeMap::new(),
            world_json: json!({}),
            replica_json: Value::Null,
            world_revision: 0,
            time_of_day: 12.0,
            day_cycle_length_s: 0.0,
            season_phase: None,
            season_cycle_length_s: 0.0,
            routines: BTreeMap::new(),
            next_routine_seq: 1,
            meshes: BTreeMap::new(),
            next_mesh_seq: 1,
            ui_data: BTreeMap::new(),
            ui_patches: Vec::new(),
            ui_toasts: Vec::new(),
            ui_actions_in: Vec::new(),
            ui_actions_out: Vec::new(),
            audio_commands: Vec::new(),
            audio_bus_volumes: bus,
            next_audio_handle: 1,
            logs: Vec::new(),
            emitted_events: Vec::new(),
            pending_events: VecDeque::new(),
        }
    }

    /// Snapshot all script-mutable host fields for transactional rollback.
    pub fn snapshot_tx(&self) -> HostStateTxSnapshot {
        HostStateTxSnapshot {
            rng: self.rng.clone(),
            module_rngs: self.module_rngs.clone(),
            entities: self.entities.clone(),
            next_entity_seq: self.next_entity_seq,
            cameras: self.cameras.clone(),
            active_camera: self.active_camera.clone(),
            camera_follow: self.camera_follow.clone(),
            camera_sequences: self.camera_sequences.clone(),
            world_json: self.world_json.clone(),
            world_revision: self.world_revision,
            time_of_day: self.time_of_day,
            day_cycle_length_s: self.day_cycle_length_s,
            season_phase: self.season_phase,
            season_cycle_length_s: self.season_cycle_length_s,
            routines: self.routines.clone(),
            next_routine_seq: self.next_routine_seq,
            meshes: self.meshes.clone(),
            next_mesh_seq: self.next_mesh_seq,
            ui_data: self.ui_data.clone(),
            ui_patches: self.ui_patches.clone(),
            ui_toasts: self.ui_toasts.clone(),
            ui_actions_in: self.ui_actions_in.clone(),
            ui_actions_out: self.ui_actions_out.clone(),
            audio_commands: self.audio_commands.clone(),
            audio_bus_volumes: self.audio_bus_volumes.clone(),
            next_audio_handle: self.next_audio_handle,
            logs: self.logs.clone(),
            emitted_events: self.emitted_events.clone(),
            pending_events: self.pending_events.clone(),
        }
    }

    /// Restore all script-mutable host fields from a transaction snapshot.
    pub fn restore_tx(&mut self, snap: HostStateTxSnapshot) {
        self.rng = snap.rng;
        self.module_rngs = snap.module_rngs;
        self.entities = snap.entities;
        self.next_entity_seq = snap.next_entity_seq;
        self.cameras = snap.cameras;
        self.active_camera = snap.active_camera;
        self.camera_follow = snap.camera_follow;
        self.camera_sequences = snap.camera_sequences;
        self.world_json = snap.world_json;
        self.world_revision = snap.world_revision;
        self.time_of_day = snap.time_of_day;
        self.day_cycle_length_s = snap.day_cycle_length_s;
        self.season_phase = snap.season_phase;
        self.season_cycle_length_s = snap.season_cycle_length_s;
        self.routines = snap.routines;
        self.next_routine_seq = snap.next_routine_seq;
        self.meshes = snap.meshes;
        self.next_mesh_seq = snap.next_mesh_seq;
        self.ui_data = snap.ui_data;
        self.ui_patches = snap.ui_patches;
        self.ui_toasts = snap.ui_toasts;
        self.ui_actions_in = snap.ui_actions_in;
        self.ui_actions_out = snap.ui_actions_out;
        self.audio_commands = snap.audio_commands;
        self.audio_bus_volumes = snap.audio_bus_volumes;
        self.next_audio_handle = snap.next_audio_handle;
        self.logs = snap.logs;
        self.emitted_events = snap.emitted_events;
        self.pending_events = snap.pending_events;
    }

    /// Obtain the deterministic per-module forked RNG stream (or the host stream for `<global>`).
    pub fn rng_for_module(&mut self, module: &str) -> &mut ScriptRng {
        if module == "<global>" {
            return &mut self.rng;
        }
        let seed = self.clock.seed;
        self.module_rngs
            .entry(module.to_string())
            .or_insert_with(|| ScriptRng::from_seed(seed).fork(module))
    }

    /// Total RNG draws across the root stream and all per-module forked streams.
    pub fn total_rng_draws(&self) -> u64 {
        self.rng.draws()
            + self
                .module_rngs
                .values()
                .map(ScriptRng::draws)
                .sum::<u64>()
    }

    /// Update the read-only authoritative backend replica projection exposed at `/replica`.
    pub fn set_replica_view(&mut self, value: Value) {
        self.replica_json = value;
    }

    /// Advance fixed simulation clock by one tick (`1 / tick_hz`) and step active `move_to` orders
    /// and camera follow rigs deterministically.
    ///
    /// Keeps exact rational `fixed_ticks / tick_hz` precision while remaining strictly monotonic
    /// even if interleaved with `step_dt`.
    pub fn step_tick(&mut self) {
        self.fixed_ticks += 1;
        let time_s = self.extra_time_s + (self.fixed_ticks as f64) / f64::from(self.tick_hz);
        self.advance_fixed_tick(time_s);
    }

    /// Use the caller's timestamp for both kinematics and script dispatch, and anchor
    /// subsequent unpinned steps to it.
    pub(crate) fn step_tick_at(&mut self, time_s: f64) -> Result<()> {
        ensure!(
            time_s.is_finite() && time_s >= self.time_s,
            "tick_at requires finite nondecreasing time_s (got {time_s}, current {})",
            self.time_s
        );
        self.extra_time_s = time_s;
        self.fixed_ticks = 0;
        self.advance_fixed_tick(time_s);
        Ok(())
    }

    fn advance_fixed_tick(&mut self, time_s: f64) {
        let dt = 1.0 / f64::from(self.tick_hz);
        self.clock.advance(1);
        self.dt_s = dt;
        self.time_s = time_s;
        self.frame += 1;
        self.step_kinematics(dt as f32);
    }

    /// Advance by an explicit finite non-negative `dt_s` without breaking `step_tick` monotonicity.
    pub fn step_dt(&mut self, dt_s: f64) -> Result<()> {
        ensure!(
            dt_s.is_finite() && dt_s >= 0.0,
            "step_dt requires finite dt_s >= 0 (got {dt_s})"
        );
        self.clock.advance(1);
        self.extra_time_s += dt_s;
        self.dt_s = dt_s;
        self.time_s = self.extra_time_s + (self.fixed_ticks as f64) / f64::from(self.tick_hz);
        self.frame += 1;
        self.step_kinematics(dt_s as f32);
        Ok(())
    }

    fn step_kinematics(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        for ent in self.entities.values_mut() {
            if let Some(order) = ent.move_to.clone() {
                let cur = Vec3::from(ent.transform.position);
                let dst = Vec3::from(order.target);
                let delta = dst - cur;
                let dist = delta.length();
                let step = order.speed_mps.max(0.0) * dt;
                if dist <= step + 1e-5 {
                    ent.transform.position = order.target;
                    ent.move_to = None;
                } else {
                    let next = cur + (delta / dist) * step;
                    ent.transform.position = next.to_array();
                    let yaw_deg = delta.x.atan2(delta.z).to_degrees();
                    ent.transform.rotation_deg[0] = yaw_deg;
                }
            }
        }
        self.update_camera_follow();
    }

    pub fn update_camera_follow(&mut self) {
        let Some(follow) = self.camera_follow.clone() else {
            return;
        };
        let Some(actor) = self.entities.get(&follow.actor) else {
            return;
        };
        let p = [
            f64::from(actor.transform.position[0]),
            f64::from(actor.transform.position[1]),
            f64::from(actor.transform.position[2]),
        ];
        let pose = match follow.kind.as_str() {
            "orbit" => {
                let a = (follow.yaw_deg + follow.orbit_deg_s * self.time_s).to_radians();
                CameraPose {
                    eye: [
                        p[0] + a.sin() * follow.distance_m,
                        p[1] + follow.height_m,
                        p[2] + a.cos() * follow.distance_m,
                    ],
                    target: p,
                    ..self.active_camera_pose().unwrap_or_default()
                }
            }
            "chase" => {
                let yaw = f64::from(actor.transform.rotation_deg[0]).to_radians();
                let fwd = [yaw.sin(), 0.0, yaw.cos()];
                let (s, c) = follow.yaw_deg.to_radians().sin_cos();
                let back = [-(fwd[0] * c - fwd[2] * s), 0.0, -(fwd[0] * s + fwd[2] * c)];
                CameraPose {
                    eye: [
                        p[0] + back[0] * follow.distance_m,
                        p[1] + follow.height_m,
                        p[2] + back[2] * follow.distance_m,
                    ],
                    target: [
                        p[0] + fwd[0] * follow.look_ahead_s,
                        p[1],
                        p[2] + fwd[2] * follow.look_ahead_s,
                    ],
                    ..self.active_camera_pose().unwrap_or_default()
                }
            }
            "track" => CameraPose {
                eye: follow.eye_m.unwrap_or([0.0, 10.0, 20.0]),
                target: p,
                ..self.active_camera_pose().unwrap_or_default()
            },
            _ => return,
        };
        let name = self
            .active_camera
            .clone()
            .unwrap_or_else(|| "script_follow".to_string());
        self.active_camera = Some(name.clone());
        self.cameras.insert(name, pose);
    }

    pub fn active_camera_pose(&self) -> Option<CameraPose> {
        let name = self.active_camera.as_deref()?;
        self.cameras.get(name).cloned()
    }

    pub fn spawn_entity(
        &mut self,
        id: Option<String>,
        model: Option<String>,
        transform: EntityTransform,
        state: Option<String>,
    ) -> Result<String> {
        let eid = match id {
            Some(explicit) => {
                if !self.entities.contains_key(&explicit)
                    && self.entities.len() >= self.limits.max_entities
                {
                    bail!(
                        "SCRIPT_RESOURCE_LIMIT: entity count limit ({}) reached",
                        self.limits.max_entities
                    );
                }
                explicit
            }
            None => {
                if self.entities.len() >= self.limits.max_entities {
                    bail!(
                        "SCRIPT_RESOURCE_LIMIT: entity count limit ({}) reached",
                        self.limits.max_entities
                    );
                }
                let n = self.next_entity_seq;
                self.next_entity_seq += 1;
                format!("ent_{n}")
            }
        };
        self.entities.insert(
            eid.clone(),
            EntityRecord {
                id: eid.clone(),
                model,
                transform,
                move_to: None,
                anim: None,
                attachments: BTreeMap::new(),
                state,
                routine_sample: None,
            },
        );
        Ok(eid)
    }

    pub fn pick_world(&self, px: f32, py: f32) -> Option<PickResult> {
        let (cam, scene) = self.pick_scene.as_ref()?;
        let hit = cam.pick(scene, [px, py])?;
        Some(PickResult {
            object: hit.object.clone(),
            cell: hit.cell,
            min: hit.min,
            max: hit.max,
        })
    }

    pub fn pick_ground(&self, px: f32, py: f32) -> Option<[f32; 2]> {
        let (cam, _) = self.pick_scene.as_ref()?;
        cam.ground([px, py])
    }

    pub fn world_get(&self, pointer: &str) -> Result<Value> {
        validate_pointer_bounds(pointer)?;
        if pointer.is_empty() || pointer == "/" {
            return Ok(self.world_json.clone());
        }
        ensure!(
            pointer.starts_with('/'),
            "world JSON pointer `{pointer}` must start with `/`"
        );
        let tokens = parse_pointer_tokens(pointer)?;
        if tokens.first().map(String::as_str) == Some("replica") {
            return Ok(get_json_pointer(&self.replica_json, &tokens[1..]));
        }
        Ok(get_json_pointer(&self.world_json, &tokens))
    }

    /// Script-facing world write: forbids root overwrites (`""`, `"/"`) and the read-only
    /// `/replica` authoritative backend projection (C4).
    pub fn world_set_from_script(&mut self, pointer: &str, value: Value) -> Result<u64> {
        validate_pointer_bounds(pointer)?;
        if pointer.is_empty() || pointer == "/" {
            bail!(
                "SCRIPT_AUTHORITY_VIOLATION: scripts cannot overwrite world root `{pointer}`"
            );
        }
        ensure!(
            pointer.starts_with('/'),
            "world JSON pointer `{pointer}` must start with `/`"
        );
        let tokens = parse_pointer_tokens(pointer)?;
        if tokens.first().map(String::as_str) == Some("replica") {
            bail!(
                "SCRIPT_AUTHORITY_VIOLATION: `{pointer}` is a read-only authoritative replica projection"
            );
        }
        set_json_pointer(&mut self.world_json, &tokens, value)?;
        self.world_revision += 1;
        Ok(self.world_revision)
    }

    /// Host-facing world JSON write (allows setting root world document from Rust, while keeping
    /// `/replica` strictly isolated in `replica_json`).
    pub fn world_set(&mut self, pointer: &str, value: Value) -> Result<u64> {
        validate_pointer_bounds(pointer)?;
        if pointer.is_empty() || pointer == "/" {
            self.world_json = value;
            self.world_revision += 1;
            return Ok(self.world_revision);
        }
        ensure!(
            pointer.starts_with('/'),
            "world JSON pointer `{pointer}` must start with `/`"
        );
        let tokens = parse_pointer_tokens(pointer)?;
        if tokens.first().map(String::as_str) == Some("replica") {
            bail!(
                "SCRIPT_AUTHORITY_VIOLATION: `{pointer}` is reserved for authoritative replica projection; use set_replica_view"
            );
        }
        set_json_pointer(&mut self.world_json, &tokens, value)?;
        self.world_revision += 1;
        Ok(self.world_revision)
    }

    pub fn compile_routine(&mut self, desc: RoutineDesc) -> Result<String> {
        ensure!(
            self.routines.len() < self.limits.max_routines,
            "SCRIPT_RESOURCE_LIMIT: routine handle limit ({}) reached; call rge.geom.free_routine",
            self.limits.max_routines
        );
        let routine = Routine::new(desc)?;
        let handle = format!("routine_{}", self.next_routine_seq);
        self.next_routine_seq += 1;
        self.routines.insert(handle.clone(), Arc::new(routine));
        Ok(handle)
    }

    pub fn free_routine(&mut self, handle: &str) -> bool {
        self.routines.remove(handle).is_some()
    }

    pub fn sample_routine(&self, handle: &str, t: f32) -> Result<RoutinePose> {
        ensure!(t.is_finite(), "sample_routine time `t` must be finite");
        let r = self
            .routines
            .get(handle)
            .with_context(|| format!("unknown routine handle `{handle}`"))?;
        Ok(r.sample(t))
    }

    pub fn mesh_total_bytes(&self) -> usize {
        self.meshes.values().map(|m| m.glb_bytes.len()).sum()
    }

    pub fn build_mesh(&mut self, recipe: &MeshRecipe) -> Result<(String, Arc<BuiltMesh>)> {
        ensure!(
            self.meshes.len() < self.limits.max_meshes,
            "SCRIPT_RESOURCE_LIMIT: mesh handle limit ({}) reached; call rge.geom.free_mesh",
            self.limits.max_meshes
        );
        let built = build_glb(recipe)?;
        let next_bytes = self.mesh_total_bytes().saturating_add(built.glb_bytes.len());
        ensure!(
            next_bytes <= self.limits.max_mesh_total_bytes,
            "SCRIPT_RESOURCE_LIMIT: total mesh GLB bytes ({next_bytes}) exceeds limit ({})",
            self.limits.max_mesh_total_bytes
        );
        let handle = format!("mesh_{}", self.next_mesh_seq);
        self.next_mesh_seq += 1;
        let arc = Arc::new(built);
        self.meshes.insert(handle.clone(), Arc::clone(&arc));
        Ok((handle, arc))
    }

    pub fn free_mesh(&mut self, handle: &str) -> bool {
        self.meshes.remove(handle).is_some()
    }

    pub fn define_camera_sequence(&mut self, name: String, keys: Vec<CameraKey>) -> Result<()> {
        ensure!(
            keys.len() >= 2,
            "camera sequence `{name}` requires at least 2 keyframes"
        );
        ensure!(
            keys.windows(2).all(|w| w[1].t > w[0].t),
            "camera sequence `{name}` keyframes must have strictly increasing `t`"
        );
        let cam_name = self
            .active_camera
            .clone()
            .unwrap_or_else(|| name.clone());
        self.camera_sequences.insert(
            name.clone(),
            CameraPathDesc {
                name,
                camera: cam_name,
                keys,
            },
        );
        Ok(())
    }

    pub fn sample_camera_sequence(&self, name: &str, t: f64) -> Result<CameraPose> {
        ensure!(t.is_finite(), "sample_camera_sequence time `t` must be finite");
        let seq = self
            .camera_sequences
            .get(name)
            .with_context(|| format!("unknown camera sequence `{name}`"))?;
        let (eye, target, focal_length_mm, _) = seq.sample(t);
        Ok(CameraPose {
            eye,
            target,
            fov_deg: None,
            focal_length_mm,
            time_of_day: Some(f64::from(self.time_of_day)),
        })
    }

    pub fn queue_audio_play(
        &mut self,
        clip_id: String,
        bus: String,
        volume: f32,
        pitch: f32,
        looping: bool,
        position: Option<[f32; 3]>,
    ) -> Result<u64> {
        ensure!(
            self.audio_commands.len() < self.limits.max_audio_commands,
            "SCRIPT_RESOURCE_LIMIT: audio command queue limit ({}) reached",
            self.limits.max_audio_commands
        );
        let handle = self.next_audio_handle;
        self.next_audio_handle += 1;
        self.audio_commands.push(AudioCommand::Play {
            handle,
            clip_id,
            bus,
            volume: volume.clamp(0.0, 2.0),
            pitch: pitch.clamp(0.1, 4.0),
            looping,
            position,
        });
        Ok(handle)
    }

    pub fn push_audio_command(&mut self, cmd: AudioCommand) -> Result<()> {
        ensure!(
            self.audio_commands.len() < self.limits.max_audio_commands,
            "SCRIPT_RESOURCE_LIMIT: audio command queue limit ({}) reached",
            self.limits.max_audio_commands
        );
        self.audio_commands.push(cmd);
        Ok(())
    }

    pub fn push_ui_patch(&mut self, patch: UiPatch) -> Result<()> {
        ensure!(
            self.ui_patches.len() < self.limits.max_ui_patches,
            "SCRIPT_RESOURCE_LIMIT: UI patch queue limit ({}) reached",
            self.limits.max_ui_patches
        );
        self.ui_patches.push(patch);
        Ok(())
    }

    pub fn push_ui_toast(&mut self, text: String, duration_s: f32) -> Result<()> {
        ensure!(
            self.ui_toasts.len() < self.limits.max_ui_toasts,
            "SCRIPT_RESOURCE_LIMIT: UI toast queue limit ({}) reached",
            self.limits.max_ui_toasts
        );
        self.ui_toasts.push((text, duration_s.max(0.1)));
        Ok(())
    }

    pub fn push_ui_action_out(&mut self, action: UiAction) -> Result<()> {
        ensure!(
            self.ui_actions_out.len() < self.limits.max_ui_actions_out,
            "SCRIPT_RESOURCE_LIMIT: UI outbound action queue limit ({}) reached",
            self.limits.max_ui_actions_out
        );
        self.ui_actions_out.push(action);
        Ok(())
    }

    pub fn push_log(&mut self, level: LogLevel, message: String) -> Result<()> {
        ensure!(
            self.logs.len() < self.limits.max_logs,
            "SCRIPT_RESOURCE_LIMIT: log buffer limit ({}) reached",
            self.limits.max_logs
        );
        self.logs.push(LogEntry {
            tick: self.clock.tick,
            level,
            message,
        });
        Ok(())
    }

    /// Host-internal deterministic log entry (bounded by `max_logs` without failing host control flow).
    pub fn push_host_log(&mut self, level: LogLevel, message: String) {
        if self.logs.len() < self.limits.max_logs {
            self.logs.push(LogEntry {
                tick: self.clock.tick,
                level,
                message,
            });
        }
    }

    pub fn queue_event(&mut self, name: String, payload: Value) -> Result<()> {
        ensure!(
            self.pending_events.len() < self.limits.max_pending_events,
            "SCRIPT_RESOURCE_LIMIT: pending event queue limit ({}) reached",
            self.limits.max_pending_events
        );
        ensure!(
            self.emitted_events.len() < self.limits.max_emitted_events,
            "SCRIPT_RESOURCE_LIMIT: emitted event history limit ({}) reached",
            self.limits.max_emitted_events
        );
        let ev = ScriptEvent {
            tick: self.clock.tick,
            name,
            payload,
        };
        self.emitted_events.push(ev.clone());
        self.pending_events.push_back(ev);
        Ok(())
    }
}

fn validate_pointer_bounds(pointer: &str) -> Result<()> {
    ensure!(
        pointer.len() <= MAX_POINTER_BYTES,
        "SCRIPT_RESOURCE_LIMIT: world JSON pointer byte length ({}) exceeds limit ({MAX_POINTER_BYTES})",
        pointer.len()
    );
    Ok(())
}

fn parse_pointer_tokens(pointer: &str) -> Result<Vec<String>> {
    let tokens: Vec<String> = pointer[1..]
        .split('/')
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect();
    ensure!(
        tokens.len() <= MAX_POINTER_SEGMENTS,
        "SCRIPT_RESOURCE_LIMIT: world JSON pointer segments ({}) exceeds limit ({MAX_POINTER_SEGMENTS})",
        tokens.len()
    );
    Ok(tokens)
}

fn get_json_pointer(root: &Value, tokens: &[String]) -> Value {
    let mut cur = root;
    for tok in tokens {
        match cur {
            Value::Object(map) => match map.get(tok) {
                Some(next) => cur = next,
                None => return Value::Null,
            },
            Value::Array(arr) => match tok.parse::<usize>().ok().and_then(|i| arr.get(i)) {
                Some(next) => cur = next,
                None => return Value::Null,
            },
            _ => return Value::Null,
        }
    }
    cur.clone()
}

fn set_json_pointer(root: &mut Value, tokens: &[String], value: Value) -> Result<()> {
    let Some((first, rest)) = tokens.split_first() else {
        *root = value;
        return Ok(());
    };
    if rest.is_empty() {
        match root {
            Value::Object(map) => {
                map.insert(first.clone(), value);
                return Ok(());
            }
            Value::Array(arr) => {
                let idx: usize = first
                    .parse()
                    .with_context(|| format!("invalid array index `{first}`"))?;
                ensure!(idx < arr.len(), "array index {idx} out of bounds");
                arr[idx] = value;
                return Ok(());
            }
            Value::Null => {
                let mut map = serde_json::Map::new();
                map.insert(first.clone(), value);
                *root = Value::Object(map);
                return Ok(());
            }
            _ => bail!("cannot index into scalar at `{first}`"),
        }
    }
    match root {
        Value::Object(map) => {
            let entry = map
                .entry(first.clone())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            set_json_pointer(entry, rest, value)
        }
        Value::Array(arr) => {
            let idx: usize = first
                .parse()
                .with_context(|| format!("invalid array index `{first}`"))?;
            ensure!(idx < arr.len(), "array index {idx} out of bounds");
            set_json_pointer(&mut arr[idx], rest, value)
        }
        Value::Null => {
            let mut map = serde_json::Map::new();
            map.insert(first.clone(), Value::Object(serde_json::Map::new()));
            *root = Value::Object(map);
            let next = root.get_mut(first).unwrap();
            set_json_pointer(next, rest, value)
        }
        _ => bail!("cannot traverse scalar at `{first}`"),
    }
}
