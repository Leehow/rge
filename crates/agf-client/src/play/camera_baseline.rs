//! Pure-CPU differential baseline harness for `agf-client::play` camera switching (ARCH-M3A A1).
//!
//! Drives the real [`Session`] input path (`RawInput` -> `InputMapper` -> `PlayerSim` ->
//! `Session::after_step` -> tick-aligned camera sample) without touching any renderer or GPU.
//! Records both per-tick input edges and per-batch application points so future
//! adapters (e.g. A2 Luau camera director) can be diffed against the Rust baseline to the exact
//! first divergence.
use super::session::{CamMode, Session, pose_from};
use agf_core::camera::Pose;
use agf_core::play::input::{InputRecording, RawInput};
use agf_core::play::orbit::OrbitCamera;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const CAMERA_BASELINE_SCHEMA: &str = "agf-play-camera-baseline/0.1";

#[inline]
fn clean_f32(v: f32) -> f32 {
    if v == 0.0 { 0.0 } else { v }
}

#[inline]
fn clean_vec3(v: Vec3) -> [f32; 3] {
    [clean_f32(v.x), clean_f32(v.y), clean_f32(v.z)]
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// One rising-edge action recorded inside [`agf_core::play::sim::PlayerSim::step`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickEdge {
    pub tick: u64,
    pub action: String,
}

/// Snapshot of the player orbit camera state after a batch, used to verify `camera_input` gating.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitCameraSnapshot {
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub distance_m: f32,
    pub current_m: f32,
    pub eye: [f32; 3],
}

impl OrbitCameraSnapshot {
    pub fn from_orbit(c: &OrbitCamera) -> Self {
        Self {
            yaw_rad: clean_f32(c.yaw),
            pitch_rad: clean_f32(c.pitch),
            distance_m: clean_f32(c.distance),
            current_m: clean_f32(c.current),
            eye: clean_vec3(c.eye),
        }
    }
}

/// Active view tuple `(eye, target, fov_y_rad)` returned by [`Session::camera`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraViewSnapshot {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov_y_rad: f32,
}

impl CameraViewSnapshot {
    pub fn from_camera((eye, target, fov_y_rad): (Vec3, Vec3, f32)) -> Self {
        Self {
            eye: clean_vec3(eye),
            target: clean_vec3(target),
            fov_y_rad: clean_f32(fov_y_rad),
        }
    }
}

/// Serializable projection/frustum snapshot of [`agf_core::camera::Pose`] from [`Session::pose`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseSnapshot {
    /// `[u, v, h]` matching [`agf_core::camera::Focus`].
    pub focus: [f32; 3],
    pub distance: f32,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub fov_y_rad: f32,
    pub near: f32,
    pub far: f32,
}

impl PoseSnapshot {
    pub fn from_pose(p: Pose) -> Self {
        Self {
            focus: [clean_f32(p.focus.u), clean_f32(p.focus.v), clean_f32(p.focus.h)],
            distance: clean_f32(p.distance),
            yaw_rad: clean_f32(p.yaw_rad),
            pitch_rad: clean_f32(p.pitch_rad),
            fov_y_rad: clean_f32(p.fov_y_rad),
            near: clean_f32(p.near),
            far: clean_f32(p.far),
        }
    }

    pub fn is_finite(&self) -> bool {
        self.focus.iter().all(|v| v.is_finite())
            && self.distance.is_finite()
            && self.yaw_rad.is_finite()
            && self.pitch_rad.is_finite()
            && self.fov_y_rad.is_finite()
            && self.near.is_finite()
            && self.far.is_finite()
    }
}

/// One presentation batch (`advance_replay` / `advance`) observable record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraBatchRecord {
    pub batch_index: u64,
    pub start_tick: u64,
    pub end_tick: u64,
    pub ticks_run: u64,
    pub dt_s: f32,
    pub world_t: f32,
    pub mode_before: String,
    /// Whether the orbit camera accepted look/zoom during this batch's simulation ticks.
    pub camera_input_during_batch: bool,
    /// Exact `(tick, action)` rising edges emitted by `InputMapper` inside this batch.
    pub tick_edges: Vec<TickEdge>,
    /// Ordered actions applied at this batch's `Session::after_step` boundary.
    pub batch_applied_actions: Vec<String>,
    pub mode_after: String,
    /// Stable active camera identifier (`"player"` or resolved world camera name).
    pub active_camera_id: String,
    /// Whether the next simulation batch will route look/zoom to the player orbit camera.
    pub next_camera_input: bool,
    pub hero_hidden: bool,
    pub player_orbit: OrbitCameraSnapshot,
    pub camera: CameraViewSnapshot,
    pub pose: PoseSnapshot,
}

/// Complete frozen camera-switching baseline trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraBaselineTrace {
    pub schema: String,
    pub world_id: String,
    pub tick_hz: f32,
    pub aspect: f32,
    pub frame_grouping: String,
    pub recording_sha256: String,
    pub recording_length_ticks: u64,
    pub configured_follow: Vec<String>,
    pub resolved_follow: Vec<String>,
    pub configured_cinematic: Vec<String>,
    pub resolved_cinematic: Vec<String>,
    pub camera_diagnostics: Vec<String>,
    pub batches: Vec<CameraBatchRecord>,
    pub digest_sha256: String,
}

/// Numeric tolerances for comparing two [`CameraBaselineTrace`] runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseTolerance {
    pub position_m: f32,
    pub angle_rad: f32,
    pub distance_m: f32,
}

impl PoseTolerance {
    pub const EXACT: Self = Self {
        position_m: 0.0,
        angle_rad: 0.0,
        distance_m: 0.0,
    };
    pub const DEFAULT: Self = Self {
        position_m: 1e-5,
        angle_rad: 1e-5,
        distance_m: 1e-5,
    };
}

/// First divergence found by [`diff_camera_baselines`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraBaselineDivergence {
    pub batch_index: Option<usize>,
    pub start_tick: Option<u64>,
    pub end_tick: Option<u64>,
    pub field: String,
    pub expected: String,
    pub actual: String,
}

impl fmt::Display for CameraBaselineDivergence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.batch_index, self.start_tick, self.end_tick) {
            (Some(b), Some(s), Some(e)) => write!(
                f,
                "first divergence at batch {b} (ticks {s}..{e}) field `{}`: expected {}, got {}",
                self.field, self.expected, self.actual
            ),
            _ => write!(
                f,
                "first divergence in header field `{}`: expected {}, got {}",
                self.field, self.expected, self.actual
            ),
        }
    }
}

impl std::error::Error for CameraBaselineDivergence {}

/// Canonical SHA-256 digest of an [`InputRecording`].
pub fn recording_sha256(rec: &InputRecording) -> String {
    let bytes = serde_json::to_vec(rec).unwrap_or_default();
    sha256_hex(&bytes)
}

fn camera_diagnostics_from(session: &Session) -> Vec<String> {
    session
        .diagnostics
        .iter()
        .filter(|d| d.starts_with("camera_modes."))
        .cloned()
        .collect()
}

fn capture_batch_record(
    session: &Session,
    batch_index: u64,
    start_tick: u64,
    dt_s: f32,
    mode_before: String,
) -> CameraBatchRecord {
    let end_tick = session.sim.tick;
    let camera = session.tick_camera();
    let tick_edges = session
        .sim
        .pressed_edges
        .iter()
        .map(|(tick, action)| TickEdge {
            tick: *tick,
            action: action.clone(),
        })
        .collect();
    CameraBatchRecord {
        batch_index,
        start_tick,
        end_tick,
        ticks_run: end_tick.saturating_sub(start_tick),
        dt_s: clean_f32(dt_s),
        world_t: clean_f32(session.world_t()),
        mode_before,
        camera_input_during_batch: session.camera_input_enabled(),
        tick_edges,
        batch_applied_actions: session.sim.pressed.clone(),
        mode_after: session.mode_label(),
        active_camera_id: session.active_camera_id(),
        next_camera_input: session.mode == CamMode::Player,
        hero_hidden: session.hero_hidden,
        player_orbit: OrbitCameraSnapshot::from_orbit(&session.sim.camera),
        camera: CameraViewSnapshot::from_camera(camera),
        pose: PoseSnapshot::from_pose(pose_from(camera.0, camera.1, camera.2, session.clip)),
    }
}

fn finalize_trace(mut trace: CameraBaselineTrace) -> CameraBaselineTrace {
    trace.digest_sha256.clear();
    let canonical = serde_json::to_vec(&trace).unwrap_or_default();
    trace.digest_sha256 = sha256_hex(&canonical);
    trace
}

/// Replay `rec` through [`Session::advance_replay`] using an explicit per-batch tick count
/// schedule (including `0`-tick frames and multi-tick batches).
pub fn record_replay_schedule(
    session: &mut Session,
    rec: &InputRecording,
    batch_ticks: &[u32],
    grouping_label: impl Into<String>,
) -> CameraBaselineTrace {
    record_replay_schedule_with(session, rec, batch_ticks, grouping_label, |s, n, rec| {
        s.advance_replay(n, rec);
    })
}

/// Record the same A1 trace using a supplied production replay driver.
pub fn record_replay_schedule_with(
    session: &mut Session,
    rec: &InputRecording,
    batch_ticks: &[u32],
    grouping_label: impl Into<String>,
    mut advance: impl FnMut(&mut Session, u32, &InputRecording),
) -> CameraBaselineTrace {
    let mut batches = Vec::with_capacity(batch_ticks.len());
    for (idx, &n) in batch_ticks.iter().enumerate() {
        let start_tick = session.sim.tick;
        let mode_before = session.mode_label();
        let dt_s = n as f32 * session.tick_s();
        advance(session, n, rec);
        batches.push(capture_batch_record(
            session,
            idx as u64,
            start_tick,
            dt_s,
            mode_before,
        ));
    }
    finalize_trace(CameraBaselineTrace {
        schema: CAMERA_BASELINE_SCHEMA.into(),
        world_id: session.bundle.desc.id.clone(),
        tick_hz: clean_f32(session.sim.controller.params.tick_hz),
        aspect: clean_f32(session.aspect),
        frame_grouping: grouping_label.into(),
        recording_sha256: recording_sha256(rec),
        recording_length_ticks: rec.length_ticks(),
        configured_follow: session.cfg.camera_modes.follow.clone(),
        resolved_follow: session.follow_camera_names(),
        configured_cinematic: session.cfg.camera_modes.cinematic.clone(),
        resolved_cinematic: session.cinematic_camera_names(),
        camera_diagnostics: camera_diagnostics_from(session),
        batches,
        digest_sha256: String::new(),
    })
}

/// Replay the entire `rec` in fixed `ticks_per_batch` batches (`>= 1`) through
/// [`Session::advance_replay`].
pub fn record_replay_fixed_step(
    session: &mut Session,
    rec: &InputRecording,
    ticks_per_batch: u32,
) -> CameraBaselineTrace {
    assert!(ticks_per_batch >= 1, "ticks_per_batch must be >= 1");
    let mut remaining = rec.length_ticks();
    let mut schedule = Vec::new();
    while remaining > 0 {
        let step = remaining.min(u64::from(ticks_per_batch)) as u32;
        schedule.push(step);
        remaining -= u64::from(step);
    }
    record_replay_schedule(
        session,
        rec,
        &schedule,
        format!("fixed:{ticks_per_batch}"),
    )
}

/// Drive the live accumulator path ([`Session::push`] + [`Session::advance`]) over a sequence of
/// `(dt_s, raw_inputs)` presentation frames, covering zero-tick sub-step frames and multi-tick
/// frames identically to the window loop.
pub fn record_live_dt_schedule(
    session: &mut Session,
    frames: &[(f32, Vec<RawInput>)],
    grouping_label: impl Into<String>,
) -> CameraBaselineTrace {
    record_live_dt_schedule_with(session, frames, grouping_label, Session::advance)
}

/// Record the same A1 trace using a supplied production live-frame driver.
pub fn record_live_dt_schedule_with(
    session: &mut Session,
    frames: &[(f32, Vec<RawInput>)],
    grouping_label: impl Into<String>,
    mut advance: impl FnMut(&mut Session, f32),
) -> CameraBaselineTrace {
    let input_hash = sha256_hex(&serde_json::to_vec(frames).unwrap_or_default());
    let mut batches = Vec::with_capacity(frames.len());
    for (idx, (dt_s, events)) in frames.iter().enumerate() {
        let start_tick = session.sim.tick;
        let mode_before = session.mode_label();
        for ev in events {
            session.push(ev.clone());
        }
        advance(session, *dt_s);
        batches.push(capture_batch_record(
            session,
            idx as u64,
            start_tick,
            *dt_s,
            mode_before,
        ));
    }
    let total_ticks = batches
        .last()
        .map_or(0, |last| last.end_tick)
        .saturating_sub(batches.first().map_or(0, |first| first.start_tick));
    finalize_trace(CameraBaselineTrace {
        schema: CAMERA_BASELINE_SCHEMA.into(),
        world_id: session.bundle.desc.id.clone(),
        tick_hz: clean_f32(session.sim.controller.params.tick_hz),
        aspect: clean_f32(session.aspect),
        frame_grouping: grouping_label.into(),
        recording_sha256: input_hash,
        recording_length_ticks: total_ticks,
        configured_follow: session.cfg.camera_modes.follow.clone(),
        resolved_follow: session.follow_camera_names(),
        configured_cinematic: session.cfg.camera_modes.cinematic.clone(),
        resolved_cinematic: session.cinematic_camera_names(),
        camera_diagnostics: camera_diagnostics_from(session),
        batches,
        digest_sha256: String::new(),
    })
}

fn float_within(a: f32, b: f32, tol: f32) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= tol
}

fn vec3_within(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    float_within(a[0], b[0], tol)
        && float_within(a[1], b[1], tol)
        && float_within(a[2], b[2], tol)
}

fn header_div(field: &str, expected: String, actual: String) -> CameraBaselineDivergence {
    CameraBaselineDivergence {
        batch_index: None,
        start_tick: None,
        end_tick: None,
        field: field.into(),
        expected,
        actual,
    }
}

fn batch_div(
    idx: usize,
    b: &CameraBatchRecord,
    field: &str,
    expected: String,
    actual: String,
) -> CameraBaselineDivergence {
    CameraBaselineDivergence {
        batch_index: Some(idx),
        start_tick: Some(b.start_tick),
        end_tick: Some(b.end_tick),
        field: field.into(),
        expected,
        actual,
    }
}

/// Compare two traces in deterministic order and return the first divergence, if any.
pub fn diff_camera_baselines(
    expected: &CameraBaselineTrace,
    actual: &CameraBaselineTrace,
    tol: PoseTolerance,
) -> Result<(), CameraBaselineDivergence> {
    if expected.schema != actual.schema {
        return Err(header_div("schema", expected.schema.clone(), actual.schema.clone()));
    }
    if expected.world_id != actual.world_id {
        return Err(header_div("world_id", expected.world_id.clone(), actual.world_id.clone()));
    }
    if !float_within(expected.tick_hz, actual.tick_hz, 0.0) {
        return Err(header_div("tick_hz", format!("{}", expected.tick_hz), format!("{}", actual.tick_hz)));
    }
    if !float_within(expected.aspect, actual.aspect, 1e-6) {
        return Err(header_div("aspect", format!("{}", expected.aspect), format!("{}", actual.aspect)));
    }
    if expected.resolved_follow != actual.resolved_follow {
        return Err(header_div(
            "resolved_follow",
            format!("{:?}", expected.resolved_follow),
            format!("{:?}", actual.resolved_follow),
        ));
    }
    if expected.resolved_cinematic != actual.resolved_cinematic {
        return Err(header_div(
            "resolved_cinematic",
            format!("{:?}", expected.resolved_cinematic),
            format!("{:?}", actual.resolved_cinematic),
        ));
    }
    if expected.camera_diagnostics != actual.camera_diagnostics {
        return Err(header_div(
            "camera_diagnostics",
            format!("{:?}", expected.camera_diagnostics),
            format!("{:?}", actual.camera_diagnostics),
        ));
    }
    if expected.batches.len() != actual.batches.len() {
        return Err(header_div(
            "batches.len",
            expected.batches.len().to_string(),
            actual.batches.len().to_string(),
        ));
    }

    for (idx, (e, a)) in expected.batches.iter().zip(actual.batches.iter()).enumerate() {
        if e.start_tick != a.start_tick {
            return Err(batch_div(idx, e, "start_tick", e.start_tick.to_string(), a.start_tick.to_string()));
        }
        if e.end_tick != a.end_tick {
            return Err(batch_div(idx, e, "end_tick", e.end_tick.to_string(), a.end_tick.to_string()));
        }
        if e.ticks_run != a.ticks_run {
            return Err(batch_div(idx, e, "ticks_run", e.ticks_run.to_string(), a.ticks_run.to_string()));
        }
        if e.mode_before != a.mode_before {
            return Err(batch_div(idx, e, "mode_before", e.mode_before.clone(), a.mode_before.clone()));
        }
        if e.camera_input_during_batch != a.camera_input_during_batch {
            return Err(batch_div(
                idx,
                e,
                "camera_input_during_batch",
                e.camera_input_during_batch.to_string(),
                a.camera_input_during_batch.to_string(),
            ));
        }
        if e.tick_edges != a.tick_edges {
            return Err(batch_div(
                idx,
                e,
                "tick_edges",
                format!("{:?}", e.tick_edges),
                format!("{:?}", a.tick_edges),
            ));
        }
        if e.batch_applied_actions != a.batch_applied_actions {
            return Err(batch_div(
                idx,
                e,
                "batch_applied_actions",
                format!("{:?}", e.batch_applied_actions),
                format!("{:?}", a.batch_applied_actions),
            ));
        }
        if e.mode_after != a.mode_after {
            return Err(batch_div(idx, e, "mode_after", e.mode_after.clone(), a.mode_after.clone()));
        }
        if e.active_camera_id != a.active_camera_id {
            return Err(batch_div(
                idx,
                e,
                "active_camera_id",
                e.active_camera_id.clone(),
                a.active_camera_id.clone(),
            ));
        }
        if e.next_camera_input != a.next_camera_input {
            return Err(batch_div(
                idx,
                e,
                "next_camera_input",
                e.next_camera_input.to_string(),
                a.next_camera_input.to_string(),
            ));
        }
        if e.hero_hidden != a.hero_hidden {
            return Err(batch_div(
                idx,
                e,
                "hero_hidden",
                e.hero_hidden.to_string(),
                a.hero_hidden.to_string(),
            ));
        }
        if !float_within(e.player_orbit.yaw_rad, a.player_orbit.yaw_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "player_orbit.yaw_rad",
                format!("{}", e.player_orbit.yaw_rad),
                format!("{}", a.player_orbit.yaw_rad),
            ));
        }
        if !float_within(e.player_orbit.pitch_rad, a.player_orbit.pitch_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "player_orbit.pitch_rad",
                format!("{}", e.player_orbit.pitch_rad),
                format!("{}", a.player_orbit.pitch_rad),
            ));
        }
        if !float_within(e.player_orbit.distance_m, a.player_orbit.distance_m, tol.distance_m) {
            return Err(batch_div(
                idx,
                e,
                "player_orbit.distance_m",
                format!("{}", e.player_orbit.distance_m),
                format!("{}", a.player_orbit.distance_m),
            ));
        }
        if !float_within(e.player_orbit.current_m, a.player_orbit.current_m, tol.distance_m) {
            return Err(batch_div(
                idx,
                e,
                "player_orbit.current_m",
                format!("{}", e.player_orbit.current_m),
                format!("{}", a.player_orbit.current_m),
            ));
        }
        if !vec3_within(e.player_orbit.eye, a.player_orbit.eye, tol.position_m) {
            return Err(batch_div(
                idx,
                e,
                "player_orbit.eye",
                format!("{:?}", e.player_orbit.eye),
                format!("{:?}", a.player_orbit.eye),
            ));
        }
        if !vec3_within(e.camera.eye, a.camera.eye, tol.position_m) {
            return Err(batch_div(
                idx,
                e,
                "camera.eye",
                format!("{:?}", e.camera.eye),
                format!("{:?}", a.camera.eye),
            ));
        }
        if !vec3_within(e.camera.target, a.camera.target, tol.position_m) {
            return Err(batch_div(
                idx,
                e,
                "camera.target",
                format!("{:?}", e.camera.target),
                format!("{:?}", a.camera.target),
            ));
        }
        if !float_within(e.camera.fov_y_rad, a.camera.fov_y_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "camera.fov_y_rad",
                format!("{}", e.camera.fov_y_rad),
                format!("{}", a.camera.fov_y_rad),
            ));
        }
        if !vec3_within(e.pose.focus, a.pose.focus, tol.position_m) {
            return Err(batch_div(
                idx,
                e,
                "pose.focus",
                format!("{:?}", e.pose.focus),
                format!("{:?}", a.pose.focus),
            ));
        }
        if !float_within(e.pose.distance, a.pose.distance, tol.distance_m) {
            return Err(batch_div(
                idx,
                e,
                "pose.distance",
                format!("{}", e.pose.distance),
                format!("{}", a.pose.distance),
            ));
        }
        if !float_within(e.pose.yaw_rad, a.pose.yaw_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "pose.yaw_rad",
                format!("{}", e.pose.yaw_rad),
                format!("{}", a.pose.yaw_rad),
            ));
        }
        if !float_within(e.pose.pitch_rad, a.pose.pitch_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "pose.pitch_rad",
                format!("{}", e.pose.pitch_rad),
                format!("{}", a.pose.pitch_rad),
            ));
        }
        if !float_within(e.pose.fov_y_rad, a.pose.fov_y_rad, tol.angle_rad) {
            return Err(batch_div(
                idx,
                e,
                "pose.fov_y_rad",
                format!("{}", e.pose.fov_y_rad),
                format!("{}", a.pose.fov_y_rad),
            ));
        }
        if !float_within(e.pose.near, a.pose.near, tol.distance_m) {
            return Err(batch_div(
                idx,
                e,
                "pose.near",
                format!("{}", e.pose.near),
                format!("{}", a.pose.near),
            ));
        }
        if !float_within(e.pose.far, a.pose.far, tol.distance_m) {
            return Err(batch_div(
                idx,
                e,
                "pose.far",
                format!("{}", e.pose.far),
                format!("{}", a.pose.far),
            ));
        }
    }

    Ok(())
}
