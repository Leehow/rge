//! Humanoid locomotion for a character controller (ADR-026): idle, walk and run blended by
//! speed, all played in place (root motion removed); the gait phase advances by distance
//! travelled / stride, so playback rate matches speed and feet do not slide. The controller
//! calls [`Locomotion::set_locomotion`] once per tick; the pose is a function of that state.
//!
//! - Walk and run share one normalised gait phase (stride-synchronised blend).
//! - Without a run clip the walk clip plays faster as a stand-in (`run_rate`), at the speed its
//!   root motion implies.
//! - Below `min_rate` of the walk speed the walk keeps that rate and fades toward idle (a
//!   slower cycle would look like slow motion); the idle clip runs on its own clock.
//! - `turn_rate` leans the upper body into turns (clamped).
use crate::animation::{Pose, PoseDriver, Rig};
use crate::clip_mix::root_motion;
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocomotionDesc {
    /// Clip names (merged into the model).
    pub idle: String,
    pub walk: String,
    #[serde(default)]
    pub run: Option<String>,
    /// Playback-rate multiplier for the walk stand-in when there is no run clip.
    #[serde(default = "run_rate")]
    pub run_rate: f32,
    /// Lowest gait rate relative to the walk clip (below it the walk fades to idle).
    #[serde(default = "min_rate")]
    pub min_rate: f32,
    /// Speed smoothing time constant (seconds).
    #[serde(default = "smooth")]
    pub smooth_s: f32,
    /// Lean into turns: degrees per (rad/s x m/s), clamped to `max_lean_deg`.
    #[serde(default = "lean")]
    pub lean_deg: f32,
    #[serde(default = "max_lean")]
    pub max_lean_deg: f32,
    /// One-shot action clips (jump, attack) started with `set_action`.
    #[serde(default)]
    pub actions: Vec<String>,
    /// Crossfade in and out of an action (seconds).
    #[serde(default = "action_fade")]
    pub action_fade_s: f32,
}
fn action_fade() -> f32 {
    0.15
}
fn run_rate() -> f32 {
    1.9
}
fn min_rate() -> f32 {
    0.55
}
fn smooth() -> f32 {
    0.15
}
fn lean() -> f32 {
    4.0
}
fn max_lean() -> f32 {
    12.0
}

#[derive(Clone, Debug, Default)]
struct State {
    speed: f32,
    turn: f32,
    /// Normalised gait phase (cycles) and idle clock (seconds).
    phase: f32,
    idle_t: f32,
    /// Playing action: clip index and its time.
    action: Option<(usize, f32)>,
    /// Footfalls since the last `drain_events`: (foot index into the map's legs, idle clock).
    events: Vec<(usize, f32)>,
}

pub struct Locomotion {
    pub desc: LocomotionDesc,
    idle: usize,
    walk: usize,
    run: Option<usize>,
    root: usize,
    /// Scene-space speed of each gait clip at rate 1 and its displacement per cycle.
    walk_speed: f32,
    run_speed: f32,
    walk_disp: Vec3,
    run_disp: Vec3,
    walk_len: f32,
    /// Run phase = walk phase + this (aligned so the same foot is planted).
    run_offset: f32,
    parent_inv: Mat3,
    spine: Vec<usize>,
    rest_rot: Vec<Quat>,
    forward: Vec3,
    state: Mutex<State>,
    /// Action clips: name -> (clip, duration, horizontal root displacement over the clip).
    actions: Vec<(String, usize, f32, Vec3)>,
    /// Gait phase at which each leg's tip touches down (walk clip, from the tip height curve).
    contact_phase: Vec<f32>,
}
impl std::fmt::Debug for Locomotion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Locomotion").field("walk_speed", &self.walk_speed).field("run_speed", &self.run_speed).finish_non_exhaustive()
    }
}

impl Locomotion {
    pub fn new(rig: &Rig, map: &crate::skeleton::Resolved, desc: LocomotionDesc) -> anyhow::Result<Self> {
        let find = |n: &str| rig.clips.iter().position(|c| c.name == n).ok_or_else(|| anyhow::anyhow!("locomotion clip `{n}` not in the model"));
        let idle = find(&desc.idle)?;
        let walk = find(&desc.walk)?;
        let run = desc.run.as_deref().map(find).transpose()?;
        let root = map.pelvis;
        let wm = root_motion(rig, walk, root, map.up);
        anyhow::ensure!(wm.speed() > 1e-3, "walk clip has no root motion to derive its speed from");
        let (run_speed, run_disp) = match run {
            Some(r) => {
                let m = root_motion(rig, r, root, map.up);
                (m.speed(), m.displacement)
            }
            None => (wm.speed() * desc.run_rate, wm.displacement),
        };
        let world = rig.world(&rig.rest_pose());
        let parent_inv = rig.nodes[root].parent.map_or(Mat3::IDENTITY, |p| Mat3::from_mat4(world[p]).inverse());
        let rest_rot = world.iter().map(|m| Quat::from_mat3(&ortho(Mat3::from_mat4(*m)))).collect();
        let mut actions = Vec::new();
        for n in &desc.actions {
            let c = find(n)?;
            actions.push((n.clone(), c, rig.clips[c].duration, root_motion(rig, c, root, map.up).displacement));
        }
        let contact_phase = map.legs.iter().map(|l| l.last().map_or(0.0, |&tip| touchdown_phase(rig, map.up, walk, tip))).collect();
        Ok(Self {
            contact_phase,
            desc,
            idle,
            walk,
            run,
            root,
            walk_speed: wm.speed(),
            run_speed,
            walk_disp: wm.displacement,
            walk_len: rig.clips[walk].duration,
            run_offset: run.map_or(0.0, |r| align_phase(rig, map, walk, r)),
            run_disp,
            parent_inv,
            spine: map.spine.clone(),
            rest_rot,
            forward: map.forward,
            state: Mutex::new(State::default()),
            actions,
        })
    }
    /// Clip speeds (scene units / s at the rig's scale): walk at rate 1, run (or stand-in).
    pub fn speeds(&self) -> (f32, f32) {
        (self.walk_speed, self.run_speed)
    }
    /// Advance by `dt` seconds at ground `speed` (rig scene units / s; divide world speed by the
    /// actor scale) and `turn_rate` (rad/s, positive = turning left).
    pub fn set_locomotion(&self, speed: f32, turn_rate: f32, dt: f32) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let dt = dt.clamp(0.0, 0.25);
        let k = 1.0 - (-dt / self.desc.smooth_s.max(1e-3)).exp();
        s.speed += (speed.max(0.0) - s.speed) * k;
        s.turn += (turn_rate - s.turn) * k;
        let (rate_walk, _) = self.rates(s.speed);
        // Gait cycles per second: walk clip cycles at `rate_walk` (run shares the phase).
        let before = s.phase;
        s.phase = (s.phase + dt * rate_walk / self.walk_len).rem_euclid(1.0);
        // Footfalls: the gait phase crossed a leg's touchdown phase while moving.
        if s.speed > self.walk_speed * self.desc.min_rate * 0.5 {
            for (foot, &c) in self.contact_phase.iter().enumerate() {
                let crossed = if s.phase >= before { before < c && c <= s.phase } else { c > before || c <= s.phase };
                if crossed {
                    let at = s.idle_t + dt;
                    s.events.push((foot, at));
                }
            }
        }
        s.idle_t += dt;
        if let Some((a, t)) = s.action {
            let t = t + dt;
            s.action = (t < self.actions[a].2).then_some((a, t));
        }
    }
    /// Start the one-shot action `name` (restarts it if already playing); it crossfades over the
    /// locomotion and hands back when the clip ends. Horizontal root travel is removed (the
    /// controller moves the character); vertical motion (a jump) is kept.
    pub fn set_action(&self, name: &str) -> anyhow::Result<()> {
        let a = self.actions.iter().position(|a| a.0 == name).ok_or_else(|| anyhow::anyhow!("action `{name}` is not in locomotion.actions"))?;
        self.state.lock().unwrap_or_else(|e| e.into_inner()).action = Some((a, 0.0));
        Ok(())
    }
    /// The playing action and its progress (0..1), if any.
    pub fn action(&self) -> Option<(&str, f32)> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.action.map(|(a, t)| (self.actions[a].0.as_str(), t / self.actions[a].2.max(1e-6)))
    }
    /// Footfalls since the last call: `(foot, time)` with `foot` indexing the skeleton map's
    /// legs (0 = left) and time on the controller clock (sum of `dt`).
    pub fn drain_events(&self) -> Vec<(usize, f32)> {
        std::mem::take(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()).events)
    }
    /// Current smoothed speed.
    pub fn speed(&self) -> f32 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).speed
    }
    /// `(walk-clip playback rate, run weight)` at `speed`. The rate keeps distance per cycle
    /// equal to the blended stride, so the planted foot stays put.
    fn rates(&self, speed: f32) -> (f32, f32) {
        let w_run = ((speed - self.walk_speed) / (self.run_speed - self.walk_speed).max(1e-3)).clamp(0.0, 1.0);
        let stride = self.walk_disp.length() * (1.0 - w_run) + self.run_disp.length() * w_run;
        let cycle_len = self.walk_len;
        // Cycles per second needed: speed / stride; walk clip rate = that x clip length.
        let rate = (speed / stride.max(1e-6)) * cycle_len;
        (rate.max(self.desc.min_rate), w_run)
    }
    fn gait_pose(&self, rig: &Rig, clip: usize, phase: f32, disp: Vec3) -> Pose {
        let dur = rig.clips[clip].duration;
        let time = phase * dur;
        let mut p = rig.rest_pose();
        rig.sample_clip(clip, time, &mut p);
        p.0[self.root].t -= self.parent_inv * (disp * phase);
        p
    }
}

impl PoseDriver for Locomotion {
    fn drive(&self, rig: &Rig, _seconds: f32, pose: &mut Pose) {
        let s = { let g = self.state.lock().unwrap_or_else(|e| e.into_inner()); State { events: Vec::new(), ..(*g).clone() } };
        let (_, w_run) = self.rates(s.speed);
        let w_move = {
            let x = (s.speed / (self.walk_speed * self.desc.min_rate).max(1e-3)).clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let mut idle = rig.rest_pose();
        let id = &rig.clips[self.idle];
        rig.sample_clip(self.idle, if id.duration > 0.0 { s.idle_t % id.duration } else { 0.0 }, &mut idle);
        let mut gait = self.gait_pose(rig, self.walk, s.phase, self.walk_disp);
        if w_run > 0.0 {
            let run = match self.run {
                Some(r) => self.gait_pose(rig, r, (s.phase + self.run_offset).rem_euclid(1.0), self.run_disp),
                None => gait.clone(),
            };
            gait = gait.blend(&run, w_run);
        }
        let mut out = idle.blend(&gait, w_move);
        if let Some((a, t)) = s.action {
            let (_, clip, dur, disp) = &self.actions[a];
            let f = self.desc.action_fade_s.max(1e-3);
            let w = (t / f).min((dur - t) / f).clamp(0.0, 1.0);
            let mut act = rig.rest_pose();
            rig.sample_clip(*clip, t, &mut act);
            act.0[self.root].t -= self.parent_inv * (*disp * (t / dur.max(1e-6)));
            out = out.blend(&act, w * w * (3.0 - 2.0 * w));
        }
        // Lean into the turn: roll the spine about the facing direction.
        let lean = (s.turn * s.speed * self.desc.lean_deg).clamp(-self.desc.max_lean_deg, self.desc.max_lean_deg).to_radians();
        if lean != 0.0 && !self.spine.is_empty() {
            let per = -lean / self.spine.len() as f32;
            for &j in &self.spine {
                let r = self.rest_rot[j];
                let q = Quat::from_axis_angle(self.forward, per);
                out.0[j].r = (out.0[j].r * (r.inverse() * q * r)).normalize();
            }
        }
        *pose = out;
    }
}

/// Phase in [0, 1) where `tip` touches down in clip `c`: the steepest descent into the lowest
/// part of its height curve (first sample within 15 % of the range above the minimum after a
/// sample above it).
pub fn touchdown_phase(rig: &Rig, up: Vec3, c: usize, tip: usize) -> f32 {
    const N: usize = 96;
    let d = rig.clips[c].duration;
    let h: Vec<f32> = (0..N)
        .map(|i| {
            let mut p = rig.rest_pose();
            rig.sample_clip(c, d * i as f32 / N as f32, &mut p);
            rig.world(&p)[tip].w_axis.truncate().dot(up)
        })
        .collect();
    let (lo, hi) = h.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
    let th = lo + 0.15 * (hi - lo);
    (0..N).find(|&i| h[i] <= th && h[(i + N - 1) % N] > th).map_or(0.0, |i| i as f32 / N as f32)
}

/// Phase offset of clip `b` against clip `a` (both one gait cycle) that best matches the
/// left-leg tip height curve, so a stride-synchronised blend plants the same foot.
pub fn align_phase(rig: &Rig, map: &crate::skeleton::Resolved, a: usize, b: usize) -> f32 {
    let Some(&tip) = map.legs[0].last() else { return 0.0 };
    const N: usize = 64;
    let curve = |c: usize| -> Vec<f32> {
        let d = rig.clips[c].duration;
        (0..N)
            .map(|i| {
                let mut p = rig.rest_pose();
                rig.sample_clip(c, d * i as f32 / N as f32, &mut p);
                rig.world(&p)[tip].w_axis.dot(map.up.extend(0.0))
            })
            .collect()
    };
    let (ca, cb) = (curve(a), curve(b));
    let norm = |c: &[f32]| {
        let (lo, hi) = c.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |x, v| (x.0.min(*v), x.1.max(*v)));
        c.iter().map(|v| (v - lo) / (hi - lo).max(1e-6)).collect::<Vec<_>>()
    };
    let (ca, cb) = (norm(&ca), norm(&cb));
    let best = (0..N)
        .min_by(|x, y| {
            let err = |k: usize| (0..N).map(|i| (ca[i] - cb[(i + k) % N]).powi(2)).sum::<f32>();
            err(*x).total_cmp(&err(*y))
        })
        .unwrap_or(0);
    best as f32 / N as f32
}

fn ortho(m: Mat3) -> Mat3 {
    let x = m.x_axis.normalize_or_zero();
    let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
    Mat3::from_cols(x, y, x.cross(y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Clip, Curve, Interpolation, Property};
    use glam::Vec4;

    /// A two-joint "biped": the pelvis travels 1 m per 1 s walk cycle; the foot joint swings.
    fn rig() -> (Rig, crate::skeleton::Resolved) {
        let (mut rig, _) = crate::synthetic_rig::winged();
        let pelvis = 1;
        let base = rig.nodes[pelvis].translation;
        let tr = |x: f32| Vec4::new(base.x, base.y, base.z + x, 0.0);
        rig.clips.push(Clip { name: "idle".into(), duration: 2.0, curves: vec![] });
        rig.clips.push(Clip {
            name: "walk".into(),
            duration: 1.0,
            curves: vec![Curve { node: pelvis, property: Property::Translation, interpolation: Interpolation::Linear, times: vec![0.0, 1.0], values: vec![tr(0.0), tr(1.0)] }],
        });
        let map = crate::skeleton::auto_map(&rig, "x").unwrap().resolve(&rig).unwrap();
        (rig, map)
    }

    #[test]
    fn gait_rate_follows_speed_and_stays_in_place() {
        let (rig, map) = rig();
        let desc = LocomotionDesc { idle: "idle".into(), walk: "walk".into(), run: None, run_rate: 1.9, min_rate: 0.55, smooth_s: 0.01, lean_deg: 4.0, max_lean_deg: 12.0, actions: vec!["walk".into()], action_fade_s: 0.1 };
        let loco = Locomotion::new(&rig, &map, desc).unwrap();
        let (walk, run) = loco.speeds();
        assert!((walk - 1.0).abs() < 1e-3 && (run - 1.9).abs() < 1e-3);
        // At walk speed the phase advances one cycle per second; at run speed 1.9.
        for (v, cps) in [(1.0f32, 1.0f32), (1.9, 1.9)] {
            let start = loco.state.lock().unwrap().phase;
            for _ in 0..60 {
                loco.set_locomotion(v, 0.0, 1.0 / 120.0);
            }
            let p0 = loco.state.lock().unwrap().phase;
            for _ in 0..30 {
                loco.set_locomotion(v, 0.0, 1.0 / 120.0);
            }
            let adv = (loco.state.lock().unwrap().phase - p0).rem_euclid(1.0);
            assert!((adv - cps * 0.25).abs() < 0.01, "speed {v}: {adv} (from {start})");
        }
        // In place: the pelvis never leaves its rest position along the walk axis.
        let rest = rig.world(&rig.rest_pose())[1].w_axis.z;
        for _ in 0..200 {
            loco.set_locomotion(1.0, 0.0, 1.0 / 60.0);
            let mut p = rig.rest_pose();
            loco.drive(&rig, 0.0, &mut p);
            assert!((rig.world(&p)[1].w_axis.z - rest).abs() < 1e-3);
        }
        // Standing still fades to idle (rest pose here).
        for _ in 0..120 {
            loco.set_locomotion(0.0, 0.0, 1.0 / 60.0);
        }
        let mut p = rig.rest_pose();
        loco.drive(&rig, 0.0, &mut p);
        assert!(p.0.iter().zip(&rig.rest_pose().0).all(|(a, b)| a.t.distance(b.t) < 1e-4));
        // A one-shot action plays and hands back when it ends.
        assert!(loco.set_action("nope").is_err());
        loco.set_action("walk").unwrap();
        for _ in 0..5 {
            loco.set_locomotion(0.0, 0.0, 0.1);
        }
        assert!(loco.action().is_some_and(|(n, f)| n == "walk" && (f - 0.5).abs() < 1e-4));
        for _ in 0..6 {
            loco.set_locomotion(0.0, 0.0, 0.1);
        }
        assert!(loco.action().is_none());
    }
}
