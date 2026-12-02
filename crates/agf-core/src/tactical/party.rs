//! Party locomotion (contract §4, §10.2, §10.3): path following drives the same Rapier
//! character controller as the third-person demo (slope and step limits, sliding, snap), so a
//! clicked path is walked by the body, not replayed as a curve. Each tick a member's order
//! becomes an [`InputFrame`] (direction toward a look-ahead point on the smoothed path, gait
//! held as `run` / `walk`, magnitude eased for a clean stop) and the controller ticks it.
//! Formation slots, arrival, stuck detection and the locomotion cue (speed, turn rate,
//! start / stop / turn-in-place flags for the animation lane) live here too.
use super::nav::{NavMesh, NavPath};
use crate::play::controller::{CharacterState, Controller, World};
use crate::play::input::InputFrame;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Gait and following parameters (data: `locomotion` block).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LocomotionParams {
    /// Paths longer than this run by default (unless walking is toggled).
    pub run_beyond_m: f32,
    /// Which controller speed "run" means: `run` (run_speed) or `jog` (jog_speed).
    pub run_gait: String,
    /// Look-ahead along the path (m, grows with speed).
    pub lookahead_m: f32,
    /// Done when this close to the end and slow.
    pub arrive_m: f32,
    /// Ease into the stop over this deceleration (m/s²; below the controller's own).
    pub stop_decel_m_s2: f32,
    /// Corner rounding radius for smoothed paths (m).
    pub smooth_radius_m: f32,
    /// Turn in place (no forward motion) when the path direction is more than this far behind.
    pub turn_in_place_deg: f32,
    /// Formation: spacing behind the leader and to the side (m).
    pub formation_row_m: f32,
    pub formation_side_m: f32,
    /// Stuck: less than this progress (m) over `stuck_s` ends the order.
    pub stuck_m: f32,
    pub stuck_s: f32,
    /// Footstep event every this many metres (walk; run uses 1.4x).
    pub stride_m: f32,
}
impl Default for LocomotionParams {
    fn default() -> Self {
        Self {
            run_beyond_m: 6.0,
            run_gait: "run".into(),
            lookahead_m: 0.6,
            arrive_m: 0.12,
            stop_decel_m_s2: 14.0,
            smooth_radius_m: 0.9,
            turn_in_place_deg: 110.0,
            formation_row_m: 1.3,
            formation_side_m: 0.9,
            stuck_m: 0.08,
            stuck_s: 0.75,
            stride_m: 0.75,
        }
    }
}

/// A move order being walked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Order {
    pub path: NavPath,
    pub run: bool,
    /// Tick the order was given (click) and the first tick the body moved.
    pub issued_tick: u64,
    pub started_tick: Option<u64>,
    /// Waiting for the backend's acceptance (turn-based): not walked yet.
    pub awaiting: bool,
    /// Command id of the move, if one was sent.
    pub command_id: Option<String>,
    progress_ref: (f32, u64),
}

/// What the animation layer needs each tick: the interface the HUMANOID locomotion controller
/// (speed-matched playback, walk/run blend, lean, start/stop blends) plugs into. The body's
/// actual motion stays the Rapier controller's; this is what the path follower *wants* and
/// what lies ahead, so the animation can anticipate turns and stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LocomotionCue {
    /// World velocity the follower asks the controller for this tick (x, 0, z; m/s).
    pub desired_velocity: [f32; 3],
    /// Signed path curvature ahead (1/m; positive turns toward +X of the travel direction's
    /// left, i.e. counter-clockwise seen from above), averaged over the next ~1.5 m.
    pub curvature: f32,
    /// Path length left to the stop point (m); infinity when idle.
    pub stop_distance_m: f32,
    /// Gait target speed (walk or run speed of the controller).
    pub gait_speed_m_s: f32,
    /// Measured body speed this tick.
    pub speed_m_s: f32,
    /// Yaw rate (rad/s, positive turns toward +X).
    pub turn_rate: f32,
    pub run: bool,
    /// First moving tick of an order (start clip).
    pub starting: bool,
    /// Last moving tick before arriving (stop clip).
    pub stopping: bool,
    /// Turning in place toward the path (turn clip), signed degrees left to turn.
    pub turn_in_place_deg: f32,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    pub state: CharacterState,
    pub order: Option<Order>,
    pub cue: LocomotionCue,
    stride_left: f32,
    prev_yaw: f32,
    was_moving: bool,
}

/// What a tick of following produced, for the event bus.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepReport {
    /// First movement of an order: ticks since the click.
    pub started: Option<u64>,
    /// The order ended (reached the end or gave up).
    pub finished: Option<bool>,
    pub footstep: Option<Vec3>,
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

impl Member {
    pub fn new(id: &str, feet: Vec3, yaw: f32) -> Self {
        Self { id: id.into(), state: CharacterState::new(feet, yaw), order: None, cue: LocomotionCue::default(), stride_left: 0.0, prev_yaw: yaw, was_moving: false }
    }
    pub fn feet(&self) -> Vec3 {
        self.state.pos
    }
    pub fn is_moving(&self) -> bool {
        self.order.as_ref().is_some_and(|o| !o.awaiting) || self.state.speed() > 0.05
    }
    /// Give a new order (replaces the current one).
    pub fn command(&mut self, path: NavPath, run: bool, tick: u64, awaiting: bool, command_id: Option<String>) {
        self.order = Some(Order { path, run, issued_tick: tick, started_tick: None, awaiting, command_id, progress_ref: (0.0, tick) });
    }
    pub fn stop(&mut self) {
        self.order = None;
    }

    /// The controller input for this tick (camera yaw 0: +Z forward).
    fn frame(&mut self, ctl: &Controller, lp: &LocomotionParams, tick: u64) -> (InputFrame, Option<bool>) {
        let mut f = InputFrame::default();
        let Some(o) = self.order.as_mut() else { return (f, None) };
        if o.awaiting {
            return (f, None);
        }
        let pos = self.state.pos;
        let (s, _) = o.path.project(pos);
        let remaining = (o.path.length_m - s).max(0.0);
        let end = o.path.end().unwrap_or(pos);
        let to_end = Vec2::new(end.x - pos.x, end.z - pos.z).length();
        if (remaining < lp.arrive_m || to_end < lp.arrive_m) && self.state.speed() < 0.6 {
            return (f, Some(true));
        }
        // Stuck: no progress along the path for a while.
        let tick_s = 1.0 / ctl.params.tick_hz;
        if s > o.progress_ref.0 + lp.stuck_m {
            o.progress_ref = (s, tick);
        } else if (tick - o.progress_ref.1) as f32 * tick_s > lp.stuck_s && o.started_tick.is_some() {
            return (f, Some(false));
        }
        let speed = self.state.speed();
        let look = o.path.at(s + lp.lookahead_m.max(speed * 0.25));
        let mut d = Vec2::new(look.x - pos.x, look.z - pos.z);
        if d.length() < 1e-3 {
            d = Vec2::new(end.x - pos.x, end.z - pos.z);
        }
        let d = d.normalize_or_zero();
        let p = &ctl.params;
        let gait_speed = if o.run {
            if lp.run_gait == "jog" && p.jog_speed_m_s > 0.0 { p.jog_speed_m_s } else { p.run_speed_m_s }
        } else {
            p.walk_speed_m_s
        };
        let mut held = BTreeSet::new();
        if o.run {
            if lp.run_gait != "jog" {
                held.insert("run".to_string());
            }
        } else {
            held.insert("walk".to_string());
        }
        // Ease in the stop: target speed sqrt(2 a d) near the end.
        let ease = ((2.0 * lp.stop_decel_m_s2 * to_end.min(remaining.max(to_end))).sqrt() / gait_speed).min(1.0);
        // Turn in place when the path goes back behind the character.
        let facing = Vec2::new(self.state.yaw.sin(), self.state.yaw.cos());
        let ang = facing.angle_to(d).to_degrees();
        let mut mag = ease.max(0.15);
        self.cue.turn_in_place_deg = 0.0;
        if ang.abs() > lp.turn_in_place_deg && speed < 0.5 {
            // Rotate first: the controller turns toward the wish only when moving, so creep.
            mag = 0.06;
            self.cue.turn_in_place_deg = ang;
        }
        let want = d * mag;
        // Cue for the animation controller: desired velocity, curvature ahead, stop distance.
        let a = o.path.at(s + 0.1);
        let b = o.path.at(s + 0.85);
        let c = o.path.at(s + 1.6);
        let (u, v) = (Vec2::new(b.x - a.x, b.z - a.z), Vec2::new(c.x - b.x, c.z - b.z));
        let curv = if u.length() > 0.2 && v.length() > 0.2 { u.angle_to(v) / ((u.length() + v.length()) * 0.5) } else { 0.0 };
        self.cue.desired_velocity = [want.x * gait_speed, 0.0, want.y * gait_speed];
        self.cue.curvature = curv;
        self.cue.stop_distance_m = remaining.min(to_end.max(remaining));
        self.cue.gait_speed_m_s = gait_speed;
        // Camera-space for yaw 0: forward +Z, right -X.
        f.move_xy = [-want.x, want.y];
        f.held = held;
        (f, None)
    }

    /// One fixed tick: follow the order through the controller.
    pub fn tick(&mut self, ctl: &Controller, lp: &LocomotionParams, w: &World, h: f32, tick: u64, surface: &dyn Fn(Vec3) -> String) -> (StepReport, String) {
        let mut rep = StepReport::default();
        let (frame, done) = self.frame(ctl, lp, tick);
        if self.order.is_none() || done.is_some() {
            self.cue.desired_velocity = [0.0; 3];
            self.cue.curvature = 0.0;
            self.cue.stop_distance_m = if done.is_some() { 0.0 } else { f32::INFINITY };
        }
        if let Some(reached) = done {
            rep.finished = Some(reached);
            self.order = None;
        }
        let before = self.state.pos;
        let yaw0 = self.state.yaw;
        ctl.tick(&mut self.state, &frame, 0.0, h, w);
        let moved = Vec2::new(self.state.pos.x - before.x, self.state.pos.z - before.z).length();
        let moving = self.state.speed() > 0.05;
        if let Some(o) = self.order.as_mut()
            && o.started_tick.is_none()
            && moved > 1e-4
        {
            o.started_tick = Some(tick);
            rep.started = Some(tick.saturating_sub(o.issued_tick));
        }
        self.cue.speed_m_s = self.state.speed();
        self.cue.turn_rate = wrap(self.state.yaw - yaw0) / h;
        self.cue.run = self.order.as_ref().is_some_and(|o| o.run);
        self.cue.starting = moving && !self.was_moving;
        self.cue.stopping = self.order.as_ref().is_some_and(|o| (o.path.length_m - o.path.project(self.state.pos).0) < 0.6) && moving;
        self.was_moving = moving;
        self.prev_yaw = self.state.yaw;
        // Footfalls by distance (the motion lane can replace this with clip events).
        let mut kind = String::new();
        if moving && self.state.grounded {
            self.stride_left -= moved;
            if self.stride_left <= 0.0 {
                self.stride_left = lp.stride_m * if self.cue.run { 1.4 } else { 1.0 };
                rep.footstep = Some(self.state.pos);
                kind = surface(self.state.pos);
            }
        } else {
            self.stride_left = 0.0;
        }
        (rep, kind)
    }
}

/// Formation slots behind a leader standing at `dest`, facing along `dir` (ground plane):
/// slot 0 is the destination; the rest stagger behind in rows of two. Each slot is snapped to
/// the navmesh (or left out when it cannot be).
pub fn formation(nav: &NavMesh, dest: Vec3, dir: Vec2, n: usize, lp: &LocomotionParams) -> Vec<Vec3> {
    let dir = dir.normalize_or(Vec2::Y);
    let right = Vec2::new(-dir.y, dir.x);
    let mut out = vec![dest];
    for k in 1..n {
        let row = k.div_ceil(2) as f32;
        let side = if k % 2 == 1 { 1.0 } else { -1.0 };
        let off = -dir * lp.formation_row_m * row + right * lp.formation_side_m * side * if n == 2 { 0.0 } else { 1.0 };
        let want = dest + Vec3::new(off.x, 0.0, off.y);
        // Keep slots apart: snapping near walls must not stack two characters.
        let slot = nav.sample(want, 1.5).filter(|p| out.iter().all(|q: &Vec3| q.distance(*p) > lp.formation_side_m * 0.7)).unwrap_or_else(|| {
            // Fall back to a slot further back along the approach.
            nav.sample(dest - Vec3::new(dir.x, 0.0, dir.y) * lp.formation_row_m * (row + 1.0), 2.0).unwrap_or(dest)
        });
        out.push(slot);
    }
    out
}
