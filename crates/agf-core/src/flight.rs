//! Procedural flight for winged skeletons (ADR-026): a [`PoseDriver`] built from a resolved
//! [`crate::skeleton`] map and [`FlightParams`] data. Nothing here knows joint names.
//!
//! Every rotation is authored in the creature's model frame (forward / up / left from the map)
//! and conjugated into the joint's rest frame, so it rotates the joint's subtree about the joint
//! by that model-space rotation whatever the joint's own axis convention.
//!
//! - Flap: the shoulder elevates about `outward x up` with an asymmetric cycle (a quicker
//!   downstroke, `downstroke_fraction` of the period); each further arm joint lags by
//!   `wave_lag` cycles, so the wing bends in a travelling wave.
//! - Upstroke fold: the wrist sweeps back about `up` and flexes down, and the finger chains
//!   close toward their mean direction, by `fold` x the upstroke envelope.
//! - Glide: `glide` blends the flap amplitude out toward a locked dihedral with small seeded
//!   adjustments.
//! - Body: bob counter to the wings (up while they beat down), slight pitch, and bank (static
//!   `bank_deg` plus an external bank signal, e.g. a path's).
//! - Neck/head: counter-rotate the body's roll and pitch over the neck chain (`head_stabilize`)
//!   and look into the turn.
//! - Tail: a damped spring chain (each joint's absolute angle follows its parent's) driven by
//!   the body's pitch, vertical acceleration and the turn; stepped at a fixed tick from t = 0, so
//!   any sample time gives the same pose regardless of evaluation order.
use crate::animation::{Pose, PoseDriver, Rig};
use crate::skeleton::Resolved;
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FlightParams {
    /// Wingbeats per second.
    pub flap_hz: f32,
    /// Shoulder elevation half-range (degrees).
    pub flap_amplitude_deg: f32,
    /// Mean wing elevation above the bind pose (degrees).
    pub dihedral_deg: f32,
    /// Fraction of the cycle spent in the downstroke (0.2..0.8).
    pub downstroke_fraction: f32,
    /// Phase lag per arm joint (cycles) for the bending wave.
    pub wave_lag: f32,
    /// Extra elevation of each outer arm joint relative to the shoulder swing (0..1).
    pub wave_gain: f32,
    /// Upstroke fold strength (0..1).
    pub fold: f32,
    /// Wrist sweep-back at full fold (degrees).
    pub wrist_sweep_deg: f32,
    /// Wrist downward flex at full fold (degrees).
    pub wrist_flex_deg: f32,
    /// Fraction of the finger spread closed at full fold (0..1).
    pub finger_fold: f32,
    /// 0 = flapping .. 1 = gliding with locked wings.
    pub glide: f32,
    /// Wing elevation while gliding (degrees above bind).
    pub glide_dihedral_deg: f32,
    /// Peak of the small seeded glide adjustments (degrees).
    pub glide_jitter_deg: f32,
    /// Static bank (degrees, positive rolls the left wing up).
    pub bank_deg: f32,
    /// Apply the bank as a body roll in the pose (studio). With an external bank source (a path
    /// that already rolls the actor transform) set false: the bank then only drives secondary
    /// motion (inner wing, head, tail).
    pub bank_in_pose: bool,
    /// Body bob as a fraction of the body length (moves opposite to the wings).
    pub body_bob: f32,
    /// Body pitch swing with the flap (degrees).
    pub body_pitch_deg: f32,
    /// Fraction of body roll/pitch the neck chain cancels at the head (0..1).
    pub head_stabilize: f32,
    /// Head yaw into a turn per degree of bank.
    pub look_into_turn: f32,
    /// Tail spring stiffness (1/s^2) and damping (1/s).
    pub tail_stiffness: f32,
    pub tail_damping: f32,
    /// How strongly body pitch and vertical acceleration drive the tail.
    pub tail_coupling: f32,
    /// Idle tail sway (degrees) and its frequency (Hz).
    pub tail_sway_deg: f32,
    pub tail_sway_hz: f32,
    /// Hind legs tucked back (degrees about the lateral axis).
    pub legs_tuck_deg: f32,
    /// Fixed simulation tick (Hz) for the tail.
    pub tick_hz: f32,
    pub seed: u32,
    /// Time offset (seconds) so several actors do not beat in phase.
    pub phase_s: f32,
    // ---- Posture (used by the motion states; 0 = flight posture) ----
    /// Wings folded along the body (0..1): shoulder down and back, elbow forward, wrist back,
    /// fingers closed.
    pub wing_fold: f32,
    /// Wings swept back at the shoulder (degrees; negative sweeps forward, e.g. a landing flare).
    pub wing_sweep_deg: f32,
    /// Static body pitch, nose up (degrees).
    pub body_pitch_up_deg: f32,
    /// Neck S-curve (0..1): base of the neck raised, upper neck bent down, head level.
    pub neck_s: f32,
    /// Tail lowered (degrees, spread along the chain).
    pub tail_droop_deg: f32,
    /// Legs swung forward/down (degrees), e.g. extended for landing.
    pub leg_extend_deg: f32,
    /// Body lowered toward the ground (0..1 of the leg reach), e.g. before a jump.
    pub crouch: f32,
    /// Breathing: chest pitch amplitude (degrees) at 0.25 Hz.
    pub breath_deg: f32,
    /// Seeded slow head turns (degrees).
    pub head_wander_deg: f32,
    /// Foot contact IK weight (0..1): feet on the ground plane (see `set_ground`).
    pub ik_weight: f32,
    // ---- Gestures (perch idles; 0 = none) ----
    /// Head yaw / pitch (degrees; pitch positive = nose down) and a fast head shake amplitude.
    pub head_yaw_deg: f32,
    pub head_pitch_deg: f32,
    pub head_shake_deg: f32,
    /// Chest heave amplitude (degrees, ~1.2 Hz): growl, roar.
    pub chest_heave_deg: f32,
    /// Fast wing ruffle amplitude (degrees at the shoulder).
    pub wing_ruffle_deg: f32,
    /// Tail flick (degrees, sideways pulse along the chain).
    pub tail_flick_deg: f32,
    /// First leg lifted off the surface (0..1 of the reach) and scraping back and forth (0..1).
    pub leg_lift: f32,
    pub leg_scrape: f32,
    /// Legs folded along the belly (thigh back-down, shin and feet trailing back), 0..1.
    pub leg_tuck: f32,
    /// Tail straightened to trail behind the body (0..1); the bind tail usually hangs.
    pub tail_trail: f32,
    /// Height of the upstroke above the mean elevation, as a fraction of the amplitude (the
    /// raised V is a brief top-of-upstroke moment).
    pub upstroke_height: f32,
    /// Stroke-plane tilt: wings sweep forward on the downstroke and back on the upstroke.
    pub stroke_tilt_deg: f32,
    /// Phase offsets (cycles) of the body heave and pitch channels against the wing cycle.
    pub heave_phase: f32,
    pub pitch_phase: f32,
    /// Depth of the downstroke below the mean elevation, as a fraction of the amplitude (the
    /// upstroke keeps the full amplitude). Lower = wings never hang far below the body.
    pub downstroke_depth: f32,
    /// Clamp on the body pitch (degrees, either sign) in the flying states.
    pub max_body_pitch_deg: f32,
}
impl Default for FlightParams {
    fn default() -> Self {
        Self {
            flap_hz: 0.8,
            flap_amplitude_deg: 34.0,
            dihedral_deg: 2.0,
            downstroke_fraction: 0.42,
            wave_lag: 0.07,
            wave_gain: 0.35,
            fold: 0.7,
            wrist_sweep_deg: 28.0,
            wrist_flex_deg: 26.0,
            finger_fold: 0.45,
            glide: 0.0,
            glide_dihedral_deg: 5.0,
            glide_jitter_deg: 1.5,
            bank_deg: 0.0,
            bank_in_pose: true,
            body_bob: 0.025,
            body_pitch_deg: 3.0,
            head_stabilize: 0.85,
            look_into_turn: 0.3,
            tail_stiffness: 55.0,
            tail_damping: 7.0,
            tail_coupling: 0.8,
            tail_sway_deg: 4.0,
            tail_sway_hz: 0.35,
            legs_tuck_deg: 0.0,
            tick_hz: 120.0,
            seed: 1,
            phase_s: 0.0,
            wing_fold: 0.0,
            wing_sweep_deg: 0.0,
            body_pitch_up_deg: 0.0,
            neck_s: 0.0,
            tail_droop_deg: 0.0,
            leg_extend_deg: 0.0,
            crouch: 0.0,
            breath_deg: 0.0,
            head_wander_deg: 0.0,
            ik_weight: 0.0,
            head_yaw_deg: 0.0,
            head_pitch_deg: 0.0,
            head_shake_deg: 0.0,
            chest_heave_deg: 0.0,
            wing_ruffle_deg: 0.0,
            tail_flick_deg: 0.0,
            leg_lift: 0.0,
            leg_scrape: 0.0,
            leg_tuck: 1.0,
            tail_trail: 1.0,
            upstroke_height: 0.6,
            stroke_tilt_deg: 10.0,
            heave_phase: 0.0,
            pitch_phase: 0.25,
            downstroke_depth: 1.0,
            max_body_pitch_deg: 20.0,
        }
    }
}
impl FlightParams {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.flap_hz.is_finite() && (0.0..=8.0).contains(&self.flap_hz), "flap_hz must be 0..=8");
        anyhow::ensure!((0.2..=0.8).contains(&self.downstroke_fraction), "downstroke_fraction must be 0.2..=0.8");
        for (n, v) in [("fold", self.fold), ("glide", self.glide), ("finger_fold", self.finger_fold), ("head_stabilize", self.head_stabilize)] {
            anyhow::ensure!((0.0..=1.0).contains(&v), "{n} must be 0..=1");
        }
        anyhow::ensure!(self.tick_hz >= 30.0 && self.tick_hz <= 1000.0, "tick_hz must be 30..=1000");
        anyhow::ensure!(self.tail_stiffness >= 0.0 && self.tail_damping >= 0.0, "tail spring constants must be >= 0");
        Ok(())
    }
}

/// Asymmetric wing cycle in [-1, 1]: +1 at the top, -1 at the bottom; the downstroke takes
/// `d` of the period. C1-continuous.
pub fn wing_wave(phase: f32, d: f32) -> f32 {
    let u = phase.rem_euclid(1.0);
    if u < d {
        (std::f32::consts::PI * u / d).cos()
    } else {
        -(std::f32::consts::PI * (u - d) / (1.0 - d)).cos()
    }
}
/// Upstroke envelope in [0, 1] (0 during the downstroke).
pub fn upstroke(phase: f32, d: f32) -> f32 {
    let u = phase.rem_euclid(1.0);
    if u < d { 0.0 } else { (std::f32::consts::PI * (u - d) / (1.0 - d)).sin() }
}

/// Deterministic smooth noise in [-1, 1] (hashed lattice, cosine-interpolated).
fn noise(seed: u32, x: f32) -> f32 {
    let h = |i: i64| {
        let mut v = (i as u64 as u32).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
        v ^= v >> 15;
        v = v.wrapping_mul(0x2C1B_3C6D);
        v ^= v >> 12;
        (v as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let i = x.floor();
    let f = x - i;
    let w = (1.0 - (std::f32::consts::PI * f).cos()) * 0.5;
    h(i as i64) * (1.0 - w) + h(i as i64 + 1) * w
}

/// External bank signal (degrees at a time), e.g. a path follower's.
pub type BankSource = Arc<dyn Fn(f32) -> f32 + Send + Sync>;

#[derive(Clone, Debug, Default)]
struct Wing {
    arm: Vec<usize>,
    fingers: Vec<Vec<usize>>,
    /// Elevation axis (`outward x up`), sweep axis (`up`, signed so positive sweeps back).
    lift_axis: Vec3,
    sweep_axis: Vec3,
    /// Per finger root: rotation that closes it fully onto the mean finger direction.
    finger_close: Vec<Quat>,
}

#[derive(Clone, Debug, Default)]
struct TailState {
    tick: u64,
    /// Per joint absolute angles `[pitch, yaw]` and rates; previous tick copy for interpolation.
    angle: Vec<[f32; 2]>,
    rate: Vec<[f32; 2]>,
    prev: Vec<[f32; 2]>,
}

/// A compiled perch action applied relative to its first sample during `[at_s, end_s]`.
#[derive(Clone, Debug)]
pub struct FlightPerchAction {
    pub clip: crate::animation::Clip,
    pub at_s: f32,
    pub fade_in_s: f32,
    pub fade_out_s: f32,
    pub speed: f32,
    /// Feet planted throughout the clip, in skeleton-map order.
    pub supports: [bool; 2],
}

impl FlightPerchAction {
    pub fn end_s(&self) -> f32 {
        self.at_s + self.clip.duration / self.speed.max(1e-4)
    }

    /// Smooth C1 blend weight in `(0, 1]` and clip-local time at wrapped driver time `t`.
    pub fn weight_and_time(&self, t: f32) -> Option<(f32, f32)> {
        let end = self.end_s();
        if t < self.at_s || t > end {
            return None;
        }
        let elapsed = (t - self.at_s).max(0.0);
        let remain = (end - t).max(0.0);
        let smooth5 = |x: f32| {
            let u = x.clamp(0.0, 1.0);
            u * u * u * (u * (u * 6.0 - 15.0) + 10.0)
        };
        let w_in = if self.fade_in_s > 1e-5 { smooth5(elapsed / self.fade_in_s) } else { 1.0 };
        let w_out = if self.fade_out_s > 1e-5 { smooth5(remain / self.fade_out_s) } else { 1.0 };
        let w = w_in.min(w_out);
        if w <= 1e-6 {
            return None;
        }
        let clip_t = (elapsed * self.speed).clamp(0.0, self.clip.duration);
        Some((w, clip_t))
    }
}

pub struct FlightDriver {
    pub params: FlightParams,
    map: Resolved,
    left: Vec3,
    /// Rest world rotations (normalised) and parent rest world bases per node.
    rest_rot: Vec<Quat>,
    parent_basis_inv: Vec<Mat3>,
    wings: Vec<Wing>,
    body_len: f32,
    bank: Option<BankSource>,
    tail: Mutex<TailState>,
    /// Motion states over time (empty: always `params`), looping every `period_s` when set.
    pub states: Vec<StateKey>,
    pub period_s: Option<f32>,
    /// Ground height (rig space) for the foot IK.
    ground: Mutex<Option<(f32, Option<Vec3>)>>,
    /// Per leg: `(hip, knee, tip)` joints for the two-bone IK.
    ik_legs: Vec<[usize; 3]>,
    /// Perch idle behaviours and their seed.
    pub perch_idles: Vec<PerchIdle>,
    pub idle_seed: u32,
    /// Optional compiled perch action clips blended over perch segments (empty = off).
    perch_actions: Vec<(FlightPerchAction, Pose)>,
    perch_support: Option<crate::perch_acts::SupportFoot>,
    /// Per-phase parameter overrides (JSON objects merged over the derived parameter set).
    pub overrides: std::collections::BTreeMap<FlightState, serde_json::Value>,
    /// Wing tips at bind (for the span) and the joints events are placed at.
    pub wingspan: f32,
    pub claw: Option<usize>,
    /// Full straightening rotations (model frame) per joint: tail trailing, legs tucked.
    trail: Vec<(usize, Quat)>,
    tuck: Vec<(usize, Quat)>,
}
impl std::fmt::Debug for FlightDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlightDriver").field("params", &self.params).finish_non_exhaustive()
    }
}

impl FlightDriver {
    pub fn new(rig: &Rig, map: Resolved, params: FlightParams) -> anyhow::Result<Self> {
        params.validate()?;
        anyhow::ensure!(map.wings.iter().any(Option::is_some), "flight needs at least one wing in the skeleton map");
        let world = rig.world(&rig.rest_pose());
        let rest_rot: Vec<Quat> = world.iter().map(|m| Quat::from_mat3(&orthonormal(Mat3::from_mat4(*m)))).collect();
        let parent_basis_inv = rig
            .nodes
            .iter()
            .map(|n| n.parent.map_or(Mat3::IDENTITY, |p| Mat3::from_mat4(world[p]).inverse()))
            .collect();
        let pos = |i: usize| world[i].w_axis.truncate();
        let up = map.up;
        let left = up.cross(map.forward).normalize();
        let flat = |v: Vec3| v - up * v.dot(up);
        let mut wings = Vec::new();
        for (arm, fingers) in map.wings.iter().flatten() {
            anyhow::ensure!(!arm.is_empty(), "wing without arm joints");
            let tip = fingers.iter().filter_map(|f| f.last()).map(|&i| pos(i)).fold(Vec3::ZERO, |a, b| a + b)
                / fingers.len().max(1) as f32;
            let tip = if fingers.is_empty() { pos(*arm.last().unwrap()) } else { tip };
            let out = flat(tip - pos(arm[0])).normalize_or_zero();
            anyhow::ensure!(out.length_squared() > 0.5, "wing has no horizontal span");
            let lift_axis = out.cross(up).normalize();
            let sweep_axis = if up.cross(out).dot(-map.forward) >= 0.0 { up } else { -up };
            let dirs: Vec<Vec3> = fingers
                .iter()
                .map(|f| (pos(*f.last().unwrap()) - pos(f[0])).normalize_or_zero())
                .collect();
            let mean = dirs.iter().fold(Vec3::ZERO, |a, b| a + *b).normalize_or_zero();
            let finger_close = dirs
                .iter()
                .map(|d| if d.length_squared() > 0.5 && mean.length_squared() > 0.5 { Quat::from_rotation_arc(*d, mean) } else { Quat::IDENTITY })
                .collect();
            wings.push(Wing { arm: arm.clone(), fingers: fingers.clone(), lift_axis, sweep_axis, finger_close });
        }
        let mut body_len = 0f32;
        for a in [map.head, map.tail.last().copied(), Some(map.pelvis)].into_iter().flatten() {
            for b in [map.head, map.tail.last().copied(), Some(map.pelvis)].into_iter().flatten() {
                body_len = body_len.max(pos(a).distance(pos(b)));
            }
        }
        let n = map.tail.len();
        let claw = map.legs.first().and_then(|l| l.last().copied());
        // Chain straightening: per joint the rotation that turns its segment onto the target
        // direction after the parents' corrections (applied in the model frame).
        let straighten = |chain: &[usize], targets: &dyn Fn(usize) -> Vec3| -> Vec<(usize, Quat)> {
            let mut total = Quat::IDENTITY;
            let mut out = Vec::new();
            for (k, w) in chain.windows(2).enumerate() {
                let d = (pos(w[1]) - pos(w[0])).normalize_or_zero();
                if d.length_squared() < 0.5 {
                    continue;
                }
                let want = total.inverse() * targets(k);
                let q = Quat::from_rotation_arc(d, want.normalize());
                out.push((w[0], q));
                total *= q;
            }
            out
        };
        let back = -map.forward;
        let trail = straighten(&map.tail, &|_| (back - map.up * 0.08).normalize());
        let mut tuck = Vec::new();
        for leg in &map.legs {
            if leg.len() >= 3 {
                let chain = &leg[..3];
                let thigh = (back * 0.85 - map.up * 0.5).normalize();
                tuck.extend(straighten(chain, &|k| if k == 0 { thigh } else { (back - map.up * 0.15).normalize() }));
            }
        }
        let tips: Vec<Vec3> = wings.iter().flat_map(|w| w.fingers.iter().filter_map(|f| f.last()).map(|&i| pos(i)).collect::<Vec<_>>()).collect();
        let mut wingspan = 0f32;
        for a in &tips {
            for b in &tips {
                wingspan = wingspan.max(a.distance(*b));
            }
        }
        // Knee: the leg joint farthest from the hip -> tip line in the rest pose.
        let ik_legs = map
            .legs
            .iter()
            .filter(|l| l.len() >= 3)
            .map(|l| {
                let (a, c) = (pos(l[0]), pos(*l.last().unwrap()));
                let d = (c - a).normalize_or_zero();
                let knee = l[1..l.len() - 1]
                    .iter()
                    .copied()
                    .max_by(|x, y| {
                        let off = |j: usize| (pos(j) - a - d * (pos(j) - a).dot(d)).length();
                        off(*x).total_cmp(&off(*y))
                    })
                    .unwrap();
                [l[0], knee, *l.last().unwrap()]
            })
            .collect();
        Ok(Self {
            params,
            map,
            left,
            rest_rot,
            parent_basis_inv,
            wings,
            body_len: body_len.max(1e-3),
            bank: None,
            tail: Mutex::new(TailState { tick: 0, angle: vec![[0.0; 2]; n], rate: vec![[0.0; 2]; n], prev: vec![[0.0; 2]; n] }),
            states: Vec::new(),
            period_s: None,
            ground: Mutex::new(None),
            ik_legs,
            perch_idles: Vec::new(),
            idle_seed: 0,
            perch_actions: Vec::new(),
            perch_support: None,
            overrides: Default::default(),
            wingspan,
            claw,
            trail,
            tuck,
        })
    }

    /// Drive secondary motion (and the body roll when `bank_in_pose`) from an external bank.
    pub fn with_bank(mut self, bank: BankSource) -> Self {
        self.bank = Some(bank);
        self
    }

    /// Rotate `node`'s subtree by the model-space rotation `q` about the node.
    fn rotate(&self, pose: &mut Pose, node: usize, q: Quat) {
        let r = self.rest_rot[node];
        let p = &mut pose.0[node];
        p.r = (p.r * (r.inverse() * q * r)).normalize();
    }

    /// Run motion states (perch, take-off, flap, glide, dive, land) over time, looping every
    /// `period_s` when given (world time wraps, so long runs do not drift).
    pub fn with_states(mut self, states: Vec<StateKey>, period_s: Option<f32>) -> anyhow::Result<Self> {
        anyhow::ensure!(states.windows(2).all(|w| w[1].at_s > w[0].at_s), "motion states must be in time order");
        anyhow::ensure!(states.iter().all(|s| s.blend_s >= 0.0 && s.at_s.is_finite()), "bad motion state");
        if let Some(p) = period_s {
            anyhow::ensure!(p > 0.0 && states.last().is_none_or(|s| s.at_s < p), "period_s must exceed the last state start");
        }
        self.states = states;
        self.period_s = period_s;
        Ok(self)
    }

    /// Per-phase parameter sets as data: `{"glide": {"glide_dihedral_deg": 8}, ...}` merged over
    /// the derived parameters of that phase.
    pub fn with_overrides(mut self, o: std::collections::BTreeMap<FlightState, serde_json::Value>) -> anyhow::Result<Self> {
        for (k, v) in &o {
            let mut probe = serde_json::to_value(state_params(*k, &self.params, 0.0, 2.0))?;
            merge(&mut probe, v);
            serde_json::from_value::<FlightParams>(probe).map_err(|e| anyhow::anyhow!("phase {k:?} override: {e}"))?;
        }
        self.overrides = o;
        Ok(self)
    }

    /// Perch idle behaviours (chosen deterministically from `seed` by weight).
    pub fn with_perch_idles(mut self, idles: Vec<PerchIdle>, seed: u32) -> Self {
        self.perch_idles = idles;
        self.idle_seed = seed;
        self
    }

    /// Optional compiled perch action clips blended over the procedural perch pose (empty = off).
    pub fn with_perch_actions(
        mut self,
        rig: &Rig,
        mesh: Option<&crate::mesh::Mesh>,
        mut actions: Vec<FlightPerchAction>,
    ) -> anyhow::Result<Self> {
        actions.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        for a in &actions {
            anyhow::ensure!(a.at_s.is_finite() && a.at_s >= 0.0, "perch_actions at_s must be non-negative");
            anyhow::ensure!(a.fade_in_s.is_finite() && a.fade_in_s >= 0.0, "perch_actions fade_in_s must be non-negative");
            anyhow::ensure!(a.fade_out_s.is_finite() && a.fade_out_s >= 0.0, "perch_actions fade_out_s must be non-negative");
            anyhow::ensure!(a.speed.is_finite() && a.speed > 0.0, "perch_actions speed must be positive");
            anyhow::ensure!(a.clip.duration.is_finite() && a.clip.duration > 0.0, "perch_actions clip duration must be positive");
        }
        for w in actions.windows(2) {
            anyhow::ensure!(
                w[1].at_s >= w[0].end_s() - 1e-4,
                "overlapping perch_actions: `{}` ends at {:.3} s, `{}` starts at {:.3} s",
                w[0].clip.name,
                w[0].end_s(),
                w[1].clip.name,
                w[1].at_s
            );
        }
        self.perch_support = if actions.is_empty() {
            None
        } else {
            let side = [1, 0]
                .into_iter()
                .find(|&i| actions.iter().all(|a| a.supports[i]) && self.map.legs[i].len() >= 3)
                .ok_or_else(|| anyhow::anyhow!("perch actions require a shared mapped support foot"))?;
            Some(crate::perch_acts::SupportFoot::new(rig, mesh, &self.map.legs[side], self.map.up)?)
        };
        self.perch_actions = actions.into_iter().map(|a| {
            let mut reference = rig.rest_pose();
            crate::perch_acts::PerchActClip::sample_compiled_into(&a.clip, 0.0, &mut reference);
            (a, reference)
        }).collect();
        Ok(self)
    }

    /// Active compiled perch action at wrapped driver time `t`, if any.
    fn perch_action_at(&self, t: f32) -> Option<(&FlightPerchAction, &Pose, f32, f32)> {
        if self.perch_actions.is_empty() || !self.is_perched(t) {
            return None;
        }
        self.perch_actions.iter().find_map(|(a, reference)| {
            a.weight_and_time(t).map(|(weight, time)| (a, reference, weight, time))
        })
    }

    fn is_perched(&self, t: f32) -> bool {
        self.states.iter().rfind(|s| s.at_s <= t)
            .is_some_and(|s| s.state == FlightState::Perch)
    }

    /// Ground height for the foot IK, in rig space (world surface mapped through the inverse
    /// actor transform, so any actor scale works).
    pub fn set_ground(&self, y: Option<f32>) {
        *self.ground.lock().unwrap_or_else(|e| e.into_inner()) = y.map(|height| (height, None));
    }

    /// Targets already crossed the world-to-raw-model boundary; do not de-normalize them.
    pub(crate) fn set_model_ground(&self, point: Option<Vec3>, support: Option<Vec3>) {
        let ground = if self.perch_support.is_some() {
            support.or(point).map(|p| (p.dot(self.map.up), support))
        } else {
            point.map(|p| (p.y, None))
        };
        *self.ground.lock().unwrap_or_else(|e| e.into_inner()) = ground;
    }

    /// Driver time: world time wrapped by the loop period.
    fn local_time(&self, t: f32) -> f32 {
        match self.period_s {
            Some(p) => t.rem_euclid(p),
            None => t,
        }
    }

    /// Active states at `t`: `(params, time since the state started, weight)`, one or two.
    pub fn states_at(&self, t: f32) -> Vec<(FlightParams, f32, f32)> {
        if self.states.is_empty() {
            return vec![(self.params.clone(), t, 1.0)];
        }
        let i = self.states.iter().rposition(|s| s.at_s <= t).unwrap_or(0);
        let seg = |k: usize| {
            let s = &self.states[k];
            let len = self.states.get(k + 1).map(|n| n.at_s - s.at_s).or(self.period_s.map(|p| p - s.at_s)).unwrap_or(f32::INFINITY);
            let local = (t - s.at_s).max(0.0);
            let mut p = state_params(s.state, &self.params, local, len);
            if let Some(o) = self.overrides.get(&s.state)
                && let Ok(mut v) = serde_json::to_value(&p)
            {
                merge(&mut v, o);
                if let Ok(q) = serde_json::from_value(v) {
                    p = q;
                }
            }
            if s.state == FlightState::Perch && self.perch_action_at(t).is_none() {
                let next_takeoff = self.states.get(k + 1).is_some_and(|n| n.state == FlightState::Takeoff)
                    || (k + 1 == self.states.len() && self.period_s.is_some() && self.states.first().is_some_and(|n| n.state == FlightState::Takeoff));
                if let Some((kind, u, _)) = perch_idle_at(&self.perch_idles, self.idle_seed.wrapping_add(k as u32 * 7919), local, len, next_takeoff) {
                    apply_idle(&mut p, kind, u);
                }
            }
            (p, local)
        };
        let cur = &self.states[i];
        let (pc, lc) = seg(i);
        if i > 0 && cur.blend_s > 0.0 && t < cur.at_s + cur.blend_s {
            let x = ((t - cur.at_s) / cur.blend_s).clamp(0.0, 1.0);
            let w = x * x * (3.0 - 2.0 * x);
            let (pp, lp) = seg(i - 1);
            vec![(pp, lp, 1.0 - w), (pc, lc, w)]
        } else {
            vec![(pc, lc, 1.0)]
        }
    }

    /// Wing-beat phase at world time `seconds`: `(state, phase in [0, 1))` of the dominant state;
    /// phase 0 is the top of the stroke, `downstroke_fraction` the bottom. Gliding and perched
    /// states report their (unused) clock as well.
    pub fn wing_phase(&self, seconds: f32) -> (Option<FlightState>, f32) {
        let t = self.local_time(seconds);
        let st = self.states_at(t);
        let (p, local, _) = st.iter().max_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
        let i = self.states.iter().rposition(|s| s.at_s <= t);
        (i.map(|i| self.states[i].state), (p.flap_hz * (local + p.phase_s)).rem_euclid(1.0))
    }

    /// The first time at or after `seconds` (within `search_s`) when the wing phase is
    /// `phase` (0 = top of the stroke), for picking stills; `None` if not reached.
    pub fn time_at_phase(&self, seconds: f32, phase: f32, search_s: f32) -> Option<f32> {
        let step = 1.0 / 240.0;
        let mut prev = self.wing_phase(seconds).1;
        let mut t = seconds;
        while t < seconds + search_s {
            t += step;
            let cur = self.wing_phase(t).1;
            let crossed = if cur >= prev { prev <= phase && phase < cur } else { phase >= prev || phase < cur };
            if crossed {
                return Some(t);
            }
            prev = cur;
        }
        None
    }

    /// The perch idle at world time `seconds` (kind, progress, start in driver time) and the
    /// state's start, when perched.
    pub fn idle_at(&self, seconds: f32) -> Option<(IdleKind, f32, f32)> {
        let t = self.local_time(seconds);
        let k = self.states.iter().rposition(|s| s.at_s <= t)?;
        let s = &self.states[k];
        if s.state != FlightState::Perch || self.perch_action_at(t).is_some() {
            return None;
        }
        let len = self.states.get(k + 1).map(|n| n.at_s).or(self.period_s).unwrap_or(f32::INFINITY) - s.at_s;
        let next_takeoff = self.states.get(k + 1).is_some_and(|n| n.state == FlightState::Takeoff)
            || (k + 1 == self.states.len() && self.period_s.is_some() && self.states.first().is_some_and(|n| n.state == FlightState::Takeoff));
        perch_idle_at(&self.perch_idles, self.idle_seed.wrapping_add(k as u32 * 7919), t - s.at_s, len, next_takeoff).map(|(kind, u, start)| (kind, u, start + s.at_s))
    }

    pub fn local_time_pub(&self, t: f32) -> f32 {
        self.local_time(t)
    }
    pub fn up(&self) -> Vec3 {
        self.map.up
    }
    pub fn body_node(&self) -> Option<usize> {
        Some(self.map.root.unwrap_or(self.map.pelvis))
    }
    pub fn head_node(&self) -> Option<usize> {
        self.map.head.or(self.map.neck.last().copied())
    }
    pub fn legs(&self) -> Vec<Vec<usize>> {
        self.map.legs.to_vec()
    }
    pub fn tail_node(&self) -> Option<usize> {
        self.map.tail.last().copied()
    }
    pub fn wing_node(&self) -> Option<usize> {
        self.wings.first().map(|w| *w.arm.last().unwrap())
    }

    /// Downwash strength (0..~2) at world time `seconds`: the downstroke envelope times the flap
    /// amplitude (relative to 30 degrees), heavier during take-off and the landing flare.
    pub fn downwash(&self, seconds: f32) -> f32 {
        let t = self.local_time(seconds);
        let mut out = 0.0;
        for (p, local, w) in self.states_at(t) {
            let ph = (p.flap_hz * (local + p.phase_s)).rem_euclid(1.0);
            let d = p.downstroke_fraction;
            let env = if ph < d { (std::f32::consts::PI * ph / d).sin() } else { 0.0 };
            out += w * env * (1.0 - p.glide) * (1.0 - p.wing_fold) * p.flap_amplitude_deg / 30.0;
        }
        let boost = match self.states.iter().rposition(|s| s.at_s <= t).map(|i| self.states[i].state) {
            Some(FlightState::Takeoff) => 1.8,
            Some(FlightState::Land) => 1.5,
            _ => 1.0,
        };
        out * boost
    }

    fn bank_at(&self, p: &FlightParams, t: f32) -> f32 {
        p.bank_deg + self.bank.as_ref().map_or(0.0, |b| b(t))
    }

    /// Body motion for one state: (bob along up as a fraction of body length, pitch rad (nose
    /// down positive, about `left`), roll rad).
    fn body_of(&self, p: &FlightParams, local: f32, t: f32) -> (f32, f32, f32) {
        let ph = p.flap_hz * (local + p.phase_s);
        let flap = 1.0 - p.glide;
        let w = wing_wave(ph + p.heave_phase, p.downstroke_fraction);
        let bob = -p.body_bob * w * flap;
        let breath = p.breath_deg.to_radians() * 0.3 * (std::f32::consts::TAU * 0.25 * t).sin();
        let mut pitch = p.body_pitch_deg.to_radians() * wing_wave(ph + p.pitch_phase, p.downstroke_fraction) * flap
            - p.body_pitch_up_deg.to_radians()
            + breath;
        // Flying (not perched / landing): keep the body near level.
        if p.ik_weight <= 0.0 && p.wing_fold < 0.5 {
            let m = p.max_body_pitch_deg.to_radians();
            pitch = pitch.clamp(-m, m);
        }
        let roll = if p.bank_in_pose { self.bank_at(p, t).to_radians() } else { 0.0 };
        (bob, pitch, roll)
    }

    /// Blended body motion at (wrapped) time `t`.
    fn body(&self, t: f32) -> (f32, f32, f32) {
        let mut out = (0.0, 0.0, 0.0);
        for (p, local, w) in self.states_at(t) {
            let b = self.body_of(&p, local, t);
            out = (out.0 + w * b.0, out.1 + w * b.1, out.2 + w * b.2);
        }
        out
    }

    /// Tail base excitation `[pitch, yaw]` (radians) at `t`.
    fn tail_input(&self, t: f32) -> [f32; 2] {
        let p = &self.params;
        let h = 1.0 / p.tick_hz;
        let bob = |t: f32| self.body(t).0;
        // Vertical acceleration of the body (body lengths / s^2) by central differences.
        let acc = (bob(t + h) - 2.0 * bob(t) + bob(t - h)) / (h * h);
        let (_, pitch, roll) = self.body(t);
        let sway = p.tail_sway_deg.to_radians() * (std::f32::consts::TAU * p.tail_sway_hz * t).sin();
        let turn = (roll + self.bank.as_ref().map_or(0.0, |b| b(t)).to_radians()) * 0.35;
        [-p.tail_coupling * (pitch + 0.02 * acc.clamp(-200.0, 200.0)), sway + p.tail_coupling * turn]
    }

    /// Advance the tail chain to `t` (re-simulating from 0 when `t` goes back); returns the
    /// interpolated absolute angles.
    fn tail_angles(&self, t: f32) -> Vec<[f32; 2]> {
        let p = &self.params;
        let n = self.map.tail.len();
        if n == 0 {
            return Vec::new();
        }
        let target = (t.max(0.0) * p.tick_hz).floor() as u64;
        let frac = t.max(0.0) * p.tick_hz - target as f32;
        let mut s = self.tail.lock().unwrap_or_else(|e| e.into_inner());
        if s.tick > target + 1 || s.angle.len() != n {
            *s = TailState { tick: 0, angle: vec![[0.0; 2]; n], rate: vec![[0.0; 2]; n], prev: vec![[0.0; 2]; n] };
        }
        let dt = 1.0 / p.tick_hz;
        // Stiffness limited so the explicit spring stays stable at this tick.
        let k = p.tail_stiffness.min(0.5 / (dt * dt));
        let c = p.tail_damping;
        while s.tick <= target {
            s.prev = s.angle.clone();
            let base = self.tail_input(s.tick as f32 * dt);
            for i in 0..n {
                for a in 0..2 {
                    let parent = if i == 0 { base[a] } else { s.angle[i - 1][a] };
                    let acc = k * (parent - s.angle[i][a]) - c * s.rate[i][a];
                    s.rate[i][a] += acc * dt;
                    let v = s.rate[i][a];
                    s.angle[i][a] += v * dt;
                }
            }
            s.tick += 1;
        }
        s.prev
            .iter()
            .zip(&s.angle)
            .map(|(a, b)| [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac])
            .collect()
    }

    /// The pose of one state (everything but the tail spring and the foot IK).
    fn state_pose(&self, rig: &Rig, base: &Pose, p: &FlightParams, local: f32, t: f32) -> Pose {
        let _ = rig;
        let mut pose = base.clone();
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = self.left;
        let ph = p.flap_hz * (local + p.phase_s);
        let d = p.downstroke_fraction;
        let flap = 1.0 - p.glide;
        let bank = self.bank_at(p, t).to_radians();

        let (bob, pitch, roll) = self.body_of(p, local, t);
        let body_rot = Quat::from_axis_angle(fwd, roll) * Quat::from_axis_angle(left, pitch);
        let body_node = self.map.root.unwrap_or(self.map.pelvis);
        pose.0[body_node].t += self.parent_basis_inv[body_node] * (up * bob * self.body_len);
        self.rotate(&mut pose, body_node, body_rot);

        let jitter = p.glide * p.glide_jitter_deg.to_radians();
        let fold = p.wing_fold.clamp(0.0, 1.0);
        for (wi, w) in self.wings.iter().enumerate() {
            // Positive bank rolls the left wing up: the inner (lower, here right) wing beats less.
            // `side` is -1 for the left wing.
            let side = w.lift_axis.cross(up).dot(left).signum();
            let inner = (1.0 - 0.25 * side * bank.sin()).clamp(0.5, 1.5);
            let amp = p.flap_amplitude_deg.to_radians() * flap * inner;
            let base_elev = p.dihedral_deg.to_radians() * flap + p.glide_dihedral_deg.to_radians() * p.glide;
            let adjust = jitter * noise(p.seed.wrapping_add(wi as u32 * 101), t * 0.7);
            let wave = wing_wave(ph, d);
            let wave = if wave < 0.0 { wave * p.downstroke_depth } else { wave * p.upstroke_height };
            let shoulder = (base_elev + adjust + amp * wave) * (1.0 - fold) - fold * 50f32.to_radians();
            let sweep = p.wing_sweep_deg.to_radians() + fold * 55f32.to_radians() + p.stroke_tilt_deg.to_radians() * wave * flap * (1.0 - fold);
            self.rotate(&mut pose, w.arm[0], Quat::from_axis_angle(w.sweep_axis, sweep) * Quat::from_axis_angle(w.lift_axis, shoulder));
            for (k, &j) in w.arm.iter().enumerate().skip(1) {
                let lagged = wing_wave(ph - p.wave_lag * k as f32, d) - wing_wave(ph - p.wave_lag * (k - 1) as f32, d);
                self.rotate(&mut pose, j, Quat::from_axis_angle(w.lift_axis, amp * p.wave_gain * lagged * (1.0 - fold)));
            }
            // Folding: the forearm swings forward, the hand back along it.
            let n = w.arm.len();
            if fold > 0.0 && n >= 3 {
                self.rotate(&mut pose, w.arm[n - 2], Quat::from_axis_angle(w.sweep_axis, -fold * 110f32.to_radians()));
            }
            let up_fold = p.fold * flap * upstroke(ph, d);
            let wrist = *w.arm.last().unwrap();
            let q = Quat::from_axis_angle(w.sweep_axis, up_fold * p.wrist_sweep_deg.to_radians() + fold * 120f32.to_radians())
                * Quat::from_axis_angle(w.lift_axis, -up_fold * p.wrist_flex_deg.to_radians());
            self.rotate(&mut pose, wrist, q);
            let close = (up_fold * p.finger_fold + fold).min(1.0);
            for (f, c) in w.fingers.iter().zip(&w.finger_close) {
                self.rotate(&mut pose, f[0], Quat::IDENTITY.slerp(*c, close));
            }
        }

        // Neck / head: cancel the body roll and pitch over the chain, look into the turn, an S
        // curve (base up, top down: net zero) and slow seeded head turns.
        let chain: Vec<usize> = self.map.neck.iter().copied().chain(self.map.head).collect();
        if !chain.is_empty() {
            let cancel = body_rot.inverse();
            let look = Quat::from_axis_angle(up, -bank * p.look_into_turn);
            let share = 1.0 / chain.len() as f32;
            let q = Quat::IDENTITY.slerp(cancel, p.head_stabilize * share) * Quat::IDENTITY.slerp(look, share);
            let half = chain.len().div_ceil(2);
            let s_angle = p.neck_s * 32f32.to_radians();
            for (k, &j) in chain.iter().enumerate() {
                let s = if k < half { -s_angle } else { s_angle * half as f32 / (chain.len() - half).max(1) as f32 };
                self.rotate(&mut pose, j, q * Quat::from_axis_angle(left, s));
            }
            if let Some(h) = self.map.head {
                let yaw = p.head_wander_deg.to_radians() * noise(p.seed.wrapping_add(7), t * 0.35);
                self.rotate(&mut pose, h, Quat::from_axis_angle(up, yaw));
            }
        }
        // Gestures.
        if let Some(h) = self.map.head {
            let shake = p.head_shake_deg.to_radians() * (std::f32::consts::TAU * 7.0 * t).sin();
            let q = Quat::from_axis_angle(up, p.head_yaw_deg.to_radians() + shake) * Quat::from_axis_angle(left, p.head_pitch_deg.to_radians());
            // Shared by the upper neck and the head.
            let chain: Vec<usize> = self.map.neck.iter().rev().take(2).copied().chain(std::iter::once(h)).collect();
            let share = 1.0 / chain.len() as f32;
            for j in chain {
                self.rotate(&mut pose, j, Quat::IDENTITY.slerp(q, share));
            }
        }
        if p.chest_heave_deg != 0.0
            && let Some(&chest) = self.map.spine.last()
        {
            let b = p.chest_heave_deg.to_radians() * (std::f32::consts::TAU * 1.2 * t).sin();
            self.rotate(&mut pose, chest, Quat::from_axis_angle(left, -b));
        }
        if p.wing_ruffle_deg != 0.0 {
            for (wi, w) in self.wings.iter().enumerate() {
                let r = p.wing_ruffle_deg.to_radians() * (std::f32::consts::TAU * 9.0 * t + wi as f32 * 1.7).sin();
                self.rotate(&mut pose, w.arm[0], Quat::from_axis_angle(w.lift_axis, r));
            }
        }
        if p.tail_flick_deg != 0.0 && !self.map.tail.is_empty() {
            let n = self.map.tail.len() as f32;
            for (k, &j) in self.map.tail.iter().enumerate() {
                let wave = (std::f32::consts::TAU * 2.0 * t - k as f32 * 0.5).sin();
                self.rotate(&mut pose, j, Quat::from_axis_angle(up, p.tail_flick_deg.to_radians() * wave * 2.0 / n));
            }
        }
        // Breathing in the chest.
        if p.breath_deg != 0.0
            && let Some(&chest) = self.map.spine.last()
        {
            let b = p.breath_deg.to_radians() * (std::f32::consts::TAU * 0.25 * t).sin();
            self.rotate(&mut pose, chest, Quat::from_axis_angle(left, -b));
        }
        // Flight posture: tail trails behind, legs fold along the belly.
        let trail = p.tail_trail.clamp(0.0, 1.0);
        if trail > 0.0 {
            for &(j, q) in &self.trail {
                self.rotate(&mut pose, j, Quat::IDENTITY.slerp(q, trail));
            }
        }
        let tuck = p.leg_tuck.clamp(0.0, 1.0);
        if tuck > 0.0 {
            for &(j, q) in &self.tuck {
                self.rotate(&mut pose, j, Quat::IDENTITY.slerp(q, tuck));
            }
        }
        // Legs: extra swing (landing extends forward).
        let legs = (p.leg_extend_deg - p.legs_tuck_deg).to_radians();
        if legs != 0.0 {
            for leg in &self.map.legs {
                if let Some(&j) = leg.first() {
                    self.rotate(&mut pose, j, Quat::from_axis_angle(left, -legs));
                }
            }
        }
        pose
    }

    /// Rotate `node` by the world-space rotation `q` given the node's current world matrix.
    fn rotate_world(pose: &mut Pose, world: &glam::Mat4, node: usize, q: Quat) {
        let r = Quat::from_mat3(&orthonormal(Mat3::from_mat4(*world)));
        let p = &mut pose.0[node];
        p.r = (p.r * (r.inverse() * q * r)).normalize();
    }

    /// Foot contact: lower/raise the body so the hips are within reach of the ground, then a
    /// two-bone IK per leg puts each leg tip on the ground under its hip.
    fn foot_ik(&self, rig: &Rig, pose: &mut Pose, weight: f32, crouch: f32, lift: f32, scrape: f32, t: f32) {
        if weight <= 0.0 || self.ik_legs.is_empty() {
            return;
        }
        // Feet are only planted on a known surface (`set_ground`); in the air nothing pulls them.
        let Some((ground, _)) = *self.ground.lock().unwrap_or_else(|e| e.into_inner()) else { return };
        let up = self.map.up;
        let world = rig.world(pose);
        let pos = |w: &[glam::Mat4], i: usize| w[i].w_axis.truncate();
        // Body height: hips at 85 % of the leg reach above the ground.
        let mut shift = f32::INFINITY;
        for [a, b, c] in &self.ik_legs {
            let reach = pos(&world, *a).distance(pos(&world, *b)) + pos(&world, *b).distance(pos(&world, *c));
            let want = ground + (0.85 - 0.3 * crouch.clamp(0.0, 1.0)) * reach;
            // Never move the body more than half a leg: a far surface is a placement error.
            shift = shift.min((want - pos(&world, *a).dot(up)).clamp(-0.5 * reach, 0.5 * reach));
        }
        if shift.is_finite() {
            let body_node = self.map.root.unwrap_or(self.map.pelvis);
            pose.0[body_node].t += self.parent_basis_inv[body_node] * (up * shift * weight);
        }
        for (li, leg) in self.ik_legs.iter().enumerate() {
            let [a, b, c] = *leg;
            let world = rig.world(pose);
            let (pa, pb, pc) = (pos(&world, a), pos(&world, b), pos(&world, c));
            let flat = |v: Vec3| v - up * v.dot(up);
            let mut target_full = flat(pa) + flat(self.map.forward) * 0.15 * pa.distance(pc) + up * ground;
            if li == 0 && (lift > 0.0 || scrape > 0.0) {
                // Lifted claw scraping the surface back and forth.
                let reach = pa.distance(pb) + pb.distance(pc);
                let sweep = scrape * (std::f32::consts::TAU * 2.5 * t).sin() * 0.18 * reach;
                target_full += up * lift * 0.3 * reach + flat(self.map.forward) * sweep;
            }
            let target = pc.lerp(target_full, weight);
            let (l1, l2) = (pa.distance(pb), pb.distance(pc));
            let dist = pa.distance(target).clamp((l1 - l2).abs() + 1e-4, l1 + l2 - 1e-4);
            // Knee: set the hip-tip distance by rotating about the leg plane normal.
            let n = (pb - pa).cross(pc - pb).normalize_or(self.left);
            let cur = pa.distance(pc);
            let angle_for = |d: f32| ((l1 * l1 + l2 * l2 - d * d) / (2.0 * l1 * l2)).clamp(-1.0, 1.0).acos();
            let delta = angle_for(dist) - angle_for(cur.clamp((l1 - l2).abs() + 1e-4, l1 + l2 - 1e-4));
            Self::rotate_world(pose, &world[b], b, Quat::from_axis_angle(n, -delta));
            // Hip: swing the tip onto the target direction.
            let world = rig.world(pose);
            let pc = pos(&world, c);
            let q = Quat::from_rotation_arc((pc - pa).normalize_or_zero(), (target - pa).normalize_or_zero());
            Self::rotate_world(pose, &world[a], a, q);
        }
    }
}

impl PoseDriver for FlightDriver {
    fn drive(&self, rig: &Rig, seconds: f32, pose: &mut Pose) {
        let t = self.local_time(seconds);
        let states = self.states_at(t);
        let base = pose.clone();
        let mut out = self.state_pose(rig, &base, &states[0].0, states[0].1, t);
        let s0 = &states[0];
        let (mut droop, mut ik, mut crouch) = (s0.0.tail_droop_deg * s0.2, s0.0.ik_weight * s0.2, s0.0.crouch * s0.2);
        let (mut lift, mut scrape) = (s0.0.leg_lift * s0.2, s0.0.leg_scrape * s0.2);
        if let Some((p, local, w)) = states.get(1) {
            out = out.blend(&self.state_pose(rig, &base, p, *local, t), *w);
            droop += p.tail_droop_deg * w;
            ik += p.ik_weight * w;
            crouch += p.crouch * w;
            lift += p.leg_lift * w;
            scrape += p.leg_scrape * w;
        }
        *pose = out;
        // Tail spring chain: joint i takes the difference of absolute angles to its parent;
        // the droop bends the chain progressively.
        let ang = self.tail_angles(t);
        let mut prev = [0.0f32; 2];
        let n = self.map.tail.len().max(1) as f32;
        for (k, (&j, a)) in self.map.tail.iter().zip(&ang).enumerate() {
            let sag = -droop.to_radians() * 2.0 * (k as f32 + 1.0) / (n * (n + 1.0));
            let q = Quat::from_axis_angle(self.left, a[0] - prev[0] + sag) * Quat::from_axis_angle(self.map.up, a[1] - prev[1]);
            self.rotate(pose, j, q);
            prev = *a;
        }
        let weight = ik.clamp(0.0, 1.0);
        if let Some(support_foot) = &self.perch_support
            && self.is_perched(t)
        {
            if let Some((act, reference, w, clip_t)) = self.perch_action_at(t) {
                let mut sample = reference.clone();
                crate::perch_acts::PerchActClip::sample_compiled_into(&act.clip, clip_t, &mut sample);
                for ((base, start), key) in pose.0.iter_mut().zip(&reference.0).zip(&sample.0) {
                    base.t += (key.t - start.t) * w;
                    if key.r != start.r && key.r != -start.r {
                        let delta = (start.r.inverse() * key.r).normalize();
                        base.r = (base.r * Quat::IDENTITY.slerp(delta, w)).normalize();
                    }
                }
            }
            let ground = *self.ground.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((height, target)) = ground && weight > 0.0 {
                support_foot.lock(rig, pose, self.map.up, height, target, weight);
            }
        } else {
            self.foot_ik(rig, pose, weight, crouch, lift, scrape, t);
        }
    }
}

/// A motion state of the flight state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlightState {
    Perch,
    Takeoff,
    Flap,
    Glide,
    Dive,
    Land,
}

/// A state starting at `at_s` (driver time), blended in over `blend_s`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateKey {
    pub state: FlightState,
    pub at_s: f32,
    #[serde(default)]
    pub blend_s: f32,
}

fn ramp(u: f32, a: f32, b: f32) -> f32 {
    let x = ((u - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Parameters of `state` at `local` seconds into a state lasting `len` seconds, derived from
/// the flight `base` (all states share the creature's tuning; only posture and timing change).
pub fn state_params(state: FlightState, base: &FlightParams, local: f32, len: f32) -> FlightParams {
    let perch = FlightParams {
        glide: 1.0,
        glide_jitter_deg: 0.0,
        glide_dihedral_deg: 0.0,
        wing_fold: 1.0,
        body_pitch_up_deg: 28.0,
        body_bob: 0.0,
        neck_s: 0.6,
        tail_droop_deg: 80.0,
        breath_deg: 1.2,
        head_wander_deg: 14.0,
        head_stabilize: 0.9,
        legs_tuck_deg: 0.0,
        leg_tuck: 0.0,
        tail_trail: 0.0,
        tail_sway_deg: base.tail_sway_deg * 0.5,
        ik_weight: 1.0,
        bank_deg: 0.0,
        ..base.clone()
    };
    match state {
        FlightState::Perch => perch,
        FlightState::Flap => FlightParams { body_pitch_up_deg: base.body_pitch_up_deg + 5.0, ..base.clone() },
        FlightState::Glide => FlightParams { glide: 1.0, body_pitch_up_deg: base.body_pitch_up_deg + 4.0, ..base.clone() },
        FlightState::Dive => FlightParams {
            glide: 1.0,
            glide_jitter_deg: base.glide_jitter_deg * 0.5,
            wing_fold: 0.35,
            wing_sweep_deg: 30.0,
            body_pitch_up_deg: -5.0,
            neck_s: -0.4,
            head_stabilize: 0.6,
            legs_tuck_deg: base.legs_tuck_deg + 20.0,
            ..base.clone()
        },
        FlightState::Takeoff => {
            // Crouch and open the wings (first 30 %), then two hard downstrokes ending at the
            // top of the stroke so the climb's flap continues without a jump.
            let d = if len.is_finite() { len.clamp(0.6, 6.0) } else { 1.8 };
            let u = local / d;
            let open = ramp(u, 0.05, 0.3);
            let leap = ramp(u, 0.25, 0.45);
            let beats = 2.0;
            let hz = beats / (0.7 * d);
            FlightParams {
                flap_hz: hz,
                flap_amplitude_deg: base.flap_amplitude_deg * 1.5,
                phase_s: -0.3 * d,
                glide: 1.0 - leap,
                glide_jitter_deg: 0.0,
                glide_dihedral_deg: 20.0,
                wing_fold: 1.0 - open,
                crouch: (1.0 - leap) * ramp(u, 0.0, 0.2),
                body_pitch_up_deg: 28.0 * (1.0 - leap) + 12.0 * leap,
                neck_s: 0.6 * (1.0 - open),
                tail_droop_deg: 80.0 * (1.0 - leap),
                ik_weight: 1.0 - ramp(u, 0.3, 0.45),
                legs_tuck_deg: base.legs_tuck_deg * ramp(u, 0.5, 1.0),
                leg_tuck: base.leg_tuck * ramp(u, 0.45, 1.0),
                tail_trail: base.tail_trail * leap,
                ..base.clone()
            }
        }
        FlightState::Land => {
            // Flare (wings forward and spread, legs out, back-winging), touchdown at 65 %,
            // then fold into the perch.
            // The flare and touchdown use the state's own length (a long approach holds the
            // flare until 55 %).
            let d = if len.is_finite() { len.max(0.8) } else { 2.2 };
            let u = local / d;
            let touch = ramp(u, 0.55, 0.7);
            let settle = ramp(u, 0.65, 1.0);
            let flare = FlightParams {
                flap_hz: base.flap_hz * 1.6,
                flap_amplitude_deg: base.flap_amplitude_deg * 0.8,
                dihedral_deg: 18.0,
                wing_sweep_deg: -25.0,
                body_pitch_up_deg: 35.0,
                leg_extend_deg: 40.0,
                legs_tuck_deg: 0.0,
                leg_tuck: base.leg_tuck * (1.0 - ramp(u, 0.0, 0.4)),
                tail_trail: base.tail_trail * 0.5,
                head_stabilize: 0.9,
                bank_deg: 0.0,
                ..base.clone()
            };
            let mut p = if settle > 0.0 { blend_params(&flare, &perch, settle) } else { flare };
            p.ik_weight = touch;
            p
        }
    }
}

/// Numeric blend of two parameter sets (posture fields and flapping amplitudes).
pub fn blend_params(a: &FlightParams, b: &FlightParams, w: f32) -> FlightParams {
    let l = |x: f32, y: f32| x + (y - x) * w;
    FlightParams {
        flap_amplitude_deg: l(a.flap_amplitude_deg, b.flap_amplitude_deg),
        dihedral_deg: l(a.dihedral_deg, b.dihedral_deg),
        glide: l(a.glide, b.glide),
        glide_dihedral_deg: l(a.glide_dihedral_deg, b.glide_dihedral_deg),
        glide_jitter_deg: l(a.glide_jitter_deg, b.glide_jitter_deg),
        wing_fold: l(a.wing_fold, b.wing_fold),
        wing_sweep_deg: l(a.wing_sweep_deg, b.wing_sweep_deg),
        body_pitch_up_deg: l(a.body_pitch_up_deg, b.body_pitch_up_deg),
        body_bob: l(a.body_bob, b.body_bob),
        neck_s: l(a.neck_s, b.neck_s),
        tail_droop_deg: l(a.tail_droop_deg, b.tail_droop_deg),
        leg_extend_deg: l(a.leg_extend_deg, b.leg_extend_deg),
        legs_tuck_deg: l(a.legs_tuck_deg, b.legs_tuck_deg),
        crouch: l(a.crouch, b.crouch),
        breath_deg: l(a.breath_deg, b.breath_deg),
        head_wander_deg: l(a.head_wander_deg, b.head_wander_deg),
        head_stabilize: l(a.head_stabilize, b.head_stabilize),
        ik_weight: l(a.ik_weight, b.ik_weight),
        bank_deg: l(a.bank_deg, b.bank_deg),
        head_yaw_deg: l(a.head_yaw_deg, b.head_yaw_deg),
        head_pitch_deg: l(a.head_pitch_deg, b.head_pitch_deg),
        head_shake_deg: l(a.head_shake_deg, b.head_shake_deg),
        chest_heave_deg: l(a.chest_heave_deg, b.chest_heave_deg),
        wing_ruffle_deg: l(a.wing_ruffle_deg, b.wing_ruffle_deg),
        tail_flick_deg: l(a.tail_flick_deg, b.tail_flick_deg),
        leg_lift: l(a.leg_lift, b.leg_lift),
        leg_tuck: l(a.leg_tuck, b.leg_tuck),
        tail_trail: l(a.tail_trail, b.tail_trail),
        leg_scrape: l(a.leg_scrape, b.leg_scrape),
        ..a.clone()
    }
}

/// Remove scale/shear from a basis (columns normalised and re-orthogonalised).
fn orthonormal(m: Mat3) -> Mat3 {
    let x = m.x_axis.normalize_or_zero();
    let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
    let z = x.cross(y);
    let z = if z.dot(m.z_axis) < 0.0 { -z } else { z };
    Mat3::from_cols(x, y, z)
}

#[cfg(test)]
mod tests;

/// A perched idle behaviour (`perch_idles[]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdleKind {
    Breathe,
    LookAround,
    /// Claw scraping the perch surface (the hind claw cannot reach the neck on generated rigs
    /// without bad deformation).
    Scratch,
    /// Jaw rubbed on the wing shoulder.
    Rub,
    Shake,
    TailFlick,
    WingRefold,
    Sniff,
    Growl,
    Roar,
    FeetShift,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerchIdle {
    pub kind: IdleKind,
    #[serde(default = "idle_weight")]
    pub weight: f32,
    pub duration_s: f32,
}
fn idle_weight() -> f32 {
    1.0
}

fn hash(seed: u32, k: u32) -> f32 {
    let mut v = seed.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^= v >> 12;
    v as f32 / u32::MAX as f32
}

/// Duration of the pre-take-off roar.
pub const TAKEOFF_ROAR_S: f32 = 2.2;
/// Rest between idles (breathing only).
pub const IDLE_GAP_S: f32 = 1.2;

/// The idle playing `local` seconds into a perch of length `len`: `(kind, progress 0..1,
/// start time)`. Idles follow each other with a breathing gap, chosen by weight from a seeded
/// sequence; a perch that ends in a take-off finishes with a roar.
pub fn perch_idle_at(idles: &[PerchIdle], seed: u32, local: f32, len: f32, next_takeoff: bool) -> Option<(IdleKind, f32, f32)> {
    if next_takeoff && len.is_finite() && local >= len - TAKEOFF_ROAR_S && len > TAKEOFF_ROAR_S {
        let start = len - TAKEOFF_ROAR_S;
        return Some((IdleKind::Roar, (local - start) / TAKEOFF_ROAR_S, start));
    }
    let total: f32 = idles.iter().map(|i| i.weight.max(0.0)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut t = IDLE_GAP_S;
    for k in 0..256u32 {
        let r = hash(seed, k) * total;
        let mut acc = 0.0;
        let idle = idles.iter().find(|i| {
            acc += i.weight.max(0.0);
            r < acc
        })?;
        let end = t + idle.duration_s.max(0.2);
        let limit = if next_takeoff { len - TAKEOFF_ROAR_S } else { len };
        if end > limit {
            return None;
        }
        if local < t {
            return None;
        }
        if local < end {
            return Some((idle.kind, (local - t) / (end - t), t));
        }
        t = end + IDLE_GAP_S;
    }
    None
}

/// The parameter changes of idle `kind` at progress `u` (0..1), eased in and out.
pub fn apply_idle(p: &mut FlightParams, kind: IdleKind, u: f32) {
    let env = ramp(u, 0.0, 0.15) * (1.0 - ramp(u, 0.85, 1.0));
    match kind {
        IdleKind::Breathe => p.breath_deg *= 1.0 + env,
        IdleKind::LookAround => {
            p.head_yaw_deg += 45.0 * env * (std::f32::consts::TAU * u).sin();
            p.head_pitch_deg += 10.0 * env * (std::f32::consts::PI * u).sin();
            p.head_wander_deg *= 1.0 - env;
        }
        IdleKind::Scratch => {
            p.leg_lift = env;
            p.leg_scrape = env;
            p.head_pitch_deg += 25.0 * env;
            p.head_wander_deg *= 1.0 - env;
        }
        IdleKind::Rub => {
            p.head_yaw_deg += 70.0 * env;
            p.head_pitch_deg += 30.0 * env;
            p.head_shake_deg += 4.0 * env;
            p.neck_s += 0.3 * env;
            p.head_wander_deg *= 1.0 - env;
        }
        IdleKind::Shake => {
            p.wing_fold = 1.0 - 0.25 * env;
            p.wing_ruffle_deg += 7.0 * env;
            p.head_shake_deg += 6.0 * env;
        }
        IdleKind::TailFlick => p.tail_flick_deg += 30.0 * env,
        IdleKind::WingRefold => {
            let open = (std::f32::consts::PI * u).sin();
            p.wing_fold = 1.0 - 0.55 * open;
            p.wing_ruffle_deg += 2.0 * env;
        }
        IdleKind::Sniff => {
            p.head_pitch_deg += 30.0 * env + 6.0 * env * (std::f32::consts::TAU * 3.0 * u).sin();
            p.neck_s -= 0.3 * env;
        }
        IdleKind::Growl => {
            p.neck_s -= 0.4 * env;
            p.head_pitch_deg += 12.0 * env;
            p.chest_heave_deg += 4.0 * env;
            p.head_wander_deg *= 1.0 - env;
        }
        IdleKind::Roar => {
            // Rear back, then extend forward with a head shake, chest heave and half-open wings.
            let rear = ramp(u, 0.0, 0.3) * (1.0 - ramp(u, 0.3, 0.45));
            let extend = ramp(u, 0.3, 0.45) * (1.0 - ramp(u, 0.85, 1.0));
            p.neck_s += 0.4 * rear - 0.7 * extend;
            p.head_pitch_deg += -30.0 * rear + 8.0 * extend;
            p.body_pitch_up_deg += 8.0 * rear;
            p.head_shake_deg += 7.0 * extend;
            p.chest_heave_deg += 6.0 * extend;
            p.wing_fold = 1.0 - 0.45 * (rear + extend).min(1.0);
            p.head_wander_deg *= 1.0 - (rear + extend).min(1.0);
        }
        IdleKind::FeetShift => {
            p.leg_lift = 0.35 * (std::f32::consts::PI * u).sin();
            p.crouch += 0.1 * env;
        }
    }
}

/// Cruise wingbeat frequency for a wingspan (metres, world scale): large fliers beat slowly
/// (about 0.6 Hz at 16 m, 2 Hz at 2 m; `f = 3.0 * span^-0.55`, fitted to that range).
pub fn flap_hz_for_span(span_m: f32) -> f32 {
    3.0 * span_m.max(0.1).powf(-0.55)
}

fn merge(dst: &mut serde_json::Value, src: &serde_json::Value) {
    if let (Some(d), Some(s)) = (dst.as_object_mut(), src.as_object()) {
        for (k, v) in s {
            d.insert(k.clone(), v.clone());
        }
    }
}
