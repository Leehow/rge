//! Clip mixing (ADR-026): a schedule of clips with crossfades, and root-motion extraction so a
//! walk clip plays in place while the actor transform carries the travel (along a
//! [`crate::path_follow::PathFollower`] at the clip's own speed).
//!
//! Root motion: the root-motion joint's (the pelvis's) horizontal travel over one clip cycle,
//! measured in scene space, gives the clip speed. Playing in place subtracts the linear part of
//! that travel (`displacement * time / duration`) from the joint, which keeps the sway and
//! removes the jump at the loop seam.
use crate::animation::{Pose, PoseDriver, Rig};
use glam::{Mat3, Vec3};
use serde::{Deserialize, Serialize};

/// One scheduled clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipEntry {
    /// Clip index in the rig.
    pub clip: usize,
    /// Schedule time (seconds) when this clip starts fading in.
    pub at_s: f32,
    /// Crossfade length from the previous entry (seconds).
    #[serde(default)]
    pub fade_s: f32,
    #[serde(default = "one")]
    pub speed: f32,
}
fn one() -> f32 {
    1.0
}

/// Horizontal travel of a clip's root-motion joint.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RootMotion {
    /// Scene-space displacement over one cycle (horizontal, metres in scene units).
    pub displacement: Vec3,
    pub duration: f32,
}
impl RootMotion {
    pub fn speed(&self) -> f32 {
        if self.duration > 0.0 { self.displacement.length() / self.duration } else { 0.0 }
    }
    pub fn direction(&self) -> Vec3 {
        self.displacement.normalize_or_zero()
    }
}

/// Extract the horizontal root motion of `clip` at node `root` (`up` = scene up).
pub fn root_motion(rig: &Rig, clip: usize, root: usize, up: Vec3) -> RootMotion {
    let Some(c) = rig.clips.get(clip) else { return RootMotion::default() };
    let at = |t: f32| {
        let mut p = rig.rest_pose();
        rig.sample_clip(clip, t, &mut p);
        rig.world(&p)[root].w_axis.truncate()
    };
    let d = at(c.duration) - at(0.0);
    RootMotion { displacement: d - up * d.dot(up), duration: c.duration }
}

/// Crossfading clip player with optional in-place root motion.
#[derive(Debug)]
pub struct ClipMix {
    pub schedule: Vec<ClipEntry>,
    /// Root-motion joint and the clips' extracted motion (index = clip).
    pub root: usize,
    pub in_place: bool,
    motion: Vec<RootMotion>,
    /// Inverse of the root joint's parent rest basis (scene -> parent-local vectors).
    parent_inv: Mat3,
}

impl ClipMix {
    pub fn new(rig: &Rig, schedule: Vec<ClipEntry>, root: usize, in_place: bool) -> anyhow::Result<Self> {
        anyhow::ensure!(!schedule.is_empty(), "clip schedule is empty");
        anyhow::ensure!(schedule.windows(2).all(|w| w[1].at_s >= w[0].at_s), "clip schedule must be in time order");
        for e in &schedule {
            anyhow::ensure!(e.clip < rig.clips.len(), "clip {} not in the rig", e.clip);
            anyhow::ensure!(e.fade_s >= 0.0 && e.speed.is_finite(), "bad clip entry");
        }
        anyhow::ensure!(root < rig.nodes.len(), "root-motion joint out of range");
        let world = rig.world(&rig.rest_pose());
        let parent_inv = rig.nodes[root].parent.map_or(Mat3::IDENTITY, |p| Mat3::from_mat4(world[p]).inverse());
        let motion = (0..rig.clips.len()).map(|c| root_motion(rig, c, root, Vec3::Y)).collect();
        Ok(Self { schedule, root, in_place, motion, parent_inv })
    }
    pub fn motion(&self, clip: usize) -> RootMotion {
        self.motion.get(clip).copied().unwrap_or_default()
    }
    /// `(entry index, weight)` pairs active at `t` (weights sum to 1).
    pub fn weights(&self, t: f32) -> Vec<(usize, f32)> {
        let cur = self.schedule.iter().rposition(|e| e.at_s <= t).unwrap_or(0);
        let e = &self.schedule[cur];
        if cur > 0 && e.fade_s > 0.0 && t < e.at_s + e.fade_s {
            let x = ((t - e.at_s) / e.fade_s).clamp(0.0, 1.0);
            let w = x * x * (3.0 - 2.0 * x);
            vec![(cur - 1, 1.0 - w), (cur, w)]
        } else {
            vec![(cur, 1.0)]
        }
    }
    /// Pose of schedule entry `i` at schedule time `t` (clip time counts from the entry start).
    fn entry_pose(&self, rig: &Rig, i: usize, t: f32) -> Pose {
        let e = &self.schedule[i];
        let c = &rig.clips[e.clip];
        let local = ((t - e.at_s) * e.speed).max(0.0);
        let time = if c.duration > 0.0 { local % c.duration } else { 0.0 };
        let mut p = rig.rest_pose();
        rig.sample_clip(e.clip, time, &mut p);
        if self.in_place {
            let m = self.motion(e.clip);
            if m.duration > 0.0 {
                p.0[self.root].t -= self.parent_inv * (m.displacement * (time / m.duration));
            }
        }
        p
    }
    /// Blended ground speed (scene units / s) at `t`.
    pub fn speed(&self, t: f32) -> f32 {
        self.weights(t)
            .iter()
            .map(|&(i, w)| w * self.motion(self.schedule[i].clip).speed() * self.schedule[i].speed.abs())
            .sum()
    }
    /// Travelled distance from 0 to `t` (integrated at a fixed 1/120 s step).
    pub fn distance(&self, t: f32) -> f32 {
        let dt = 1.0 / 120.0;
        let n = (t.max(0.0) / dt).floor() as usize;
        let mut s = 0.0;
        for k in 0..n {
            s += self.speed((k as f32 + 0.5) * dt) * dt;
        }
        s + self.speed(t) * (t.max(0.0) - n as f32 * dt)
    }
}

impl PoseDriver for ClipMix {
    fn drive(&self, rig: &Rig, seconds: f32, pose: &mut Pose) {
        let w = self.weights(seconds);
        let mut out = self.entry_pose(rig, w[0].0, seconds);
        if let Some(&(i, b)) = w.get(1) {
            out = out.blend(&self.entry_pose(rig, i, seconds), b);
        }
        *pose = out;
    }
}

/// Foot-slide measurement: per sample, `(time, foot world position)`; returns the mean and
/// peak horizontal speed of the foot while it is planted (within `contact_m` of its lowest
/// height over the samples), and the planted fraction.
pub fn foot_slide(samples: &[(f32, Vec3)], contact_m: f32) -> (f32, f32, f32) {
    if samples.len() < 3 {
        return (0.0, 0.0, 0.0);
    }
    let floor = samples.iter().map(|s| s.1.y).fold(f32::INFINITY, f32::min);
    let mut sum = 0.0;
    let mut peak = 0.0f32;
    let mut n = 0;
    for w in samples.windows(3) {
        let (t0, a) = w[0];
        let (_, b) = w[1];
        let (t2, c) = w[2];
        if b.y - floor > contact_m {
            continue;
        }
        let v = Vec3::new(c.x - a.x, 0.0, c.z - a.z).length() / (t2 - t0).max(1e-6);
        sum += v;
        peak = peak.max(v);
        n += 1;
    }
    let frac = n as f32 / (samples.len() - 2) as f32;
    (if n > 0 { sum / n as f32 } else { 0.0 }, peak, frac)
}
