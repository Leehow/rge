//! `actors[].motion` (ADR-026): how a placed rigged model moves, as data. One entry point for
//! world loaders: [`ActorMotion::new`] turns the description into the rig's pose driver plus an
//! optional actor transform (a path at a set speed or at the walk clip's root-motion speed,
//! banked for fliers).
//!
//! ```json
//! "motion": {
//!   "skeleton_map": "rigs/wyvern_rig.skeleton.json",
//!   "flight": {"flap_hz": 0.9, "glide": 0.4},
//!   "path": {"points": [[0,2600,0],[800,2650,-400],[0,2700,-900]], "closed": true, "speed_m_s": 28}
//! }
//! "motion": {
//!   "skeleton_map": "rigs/fighter_hero_rig.skeleton.json",
//!   "extra_clips": [{"name": "idle", "model": "fighter_hero_anim_idle_4k.glb"},
//!                   {"name": "walk", "model": "fighter_hero_anim_walk_4k.glb"}],
//!   "clips": [{"clip": "idle", "at_s": 0}, {"clip": "walk", "at_s": 2, "fade_s": 0.5}],
//!   "root_motion": true,
//!   "path": {"points": [[0,0,0],[6,0,2],[12,0,0]], "level": true, "bank_gain": 0}
//! }
//! ```
use crate::animation::{PoseDriver, Rig};
use crate::clip_mix::{ClipEntry, ClipMix};
use crate::flight::{FlightDriver, FlightParams};
use crate::path_follow::{MotionPath, PathFollower};
use crate::skeleton::SkeletonMap;
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A clip GLB merged into the actor's model by joint name before loading
/// (`agf_assets::skinned_glb::merge_clips`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipSource {
    pub name: String,
    pub model: String,
}

/// An animation event for audio and effects.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionEvent {
    pub t: f32,
    pub kind: EventKind,
    /// Rig node the sound/effect comes from (claw, jaw/head, wing, pelvis): its world position
    /// at `t` is `actor * rig.world(rig.pose(..))[node]`.
    pub node: Option<usize>,
    /// Strength (downwash pulses, bursts), 0 otherwise.
    #[serde(default)]
    pub strength: f32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum EventKind {
    /// Foot `foot` (index into the skeleton map's legs, 0 = left) touched down.
    Footfall { foot: usize },
    WingDownstroke,
    /// One per downstroke, strength = amplitude x wingspan (rig units, scale by the actor).
    DownwashPulse,
    Takeoff,
    Landing,
    /// Take-off and landing-flare wind bursts.
    WindBurst,
    ScratchStart,
    ScratchStop,
    Roar,
    Growl,
    Snort,
    FeetShift,
    WingShake,
    TailFlick,
}

/// Wind emitted by a flapping actor, in world space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindEmission {
    pub pos: Vec3,
    /// Unit direction of the air push (down along the body normal for downwash; backward along
    /// the motion for the wake).
    pub dir: Vec3,
    /// 0..~2 (downstroke envelope x amplitude, heavier at take-off and flare; wake 0.3).
    pub strength: f32,
    pub radius: f32,
    /// Actor velocity (m/s).
    pub velocity: Vec3,
    pub wingspan: f32,
}

/// A mesh shown during `states` (see `MotionDesc::variants`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshVariant {
    pub model: String,
    pub states: Vec<crate::flight::FlightState>,
}

/// A scheduled clip by name (or index).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipRef {
    pub clip: serde_json::Value,
    #[serde(default)]
    pub at_s: f32,
    #[serde(default)]
    pub fade_s: f32,
    #[serde(default = "one")]
    pub speed: f32,
}
fn one() -> f32 {
    1.0
}
fn default_perch_action_fade_s() -> f32 {
    0.35
}

/// Optional perched action clip blended over a flight driver in driver time (`actors[].motion.perch_actions`
/// or translated from `routine.segments[].perch_actions`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerchActionDesc {
    /// Clip name in `rig.clips` (e.g. `extra_clips`), a relative `agf-perch-act-clip/0.1` JSON path,
    /// or a built-in perch act id (`"head_scratch_r7"`, `"head_scratch"`, `"crouch"`,
    /// `"look_around"`, `"head_shake"`).
    pub clip: String,
    /// Start time in driver (loop) seconds.
    pub at_s: f32,
    #[serde(default = "default_perch_action_fade_s")]
    pub fade_in_s: f32,
    #[serde(default = "default_perch_action_fade_s")]
    pub fade_out_s: f32,
    #[serde(default = "one")]
    pub speed: f32,
}

/// `actors[].motion`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionDesc {
    /// `agf-skeleton-map/0.1` file (relative like the actor's model). Required for `flight`
    /// and for root motion (its pelvis is the root-motion joint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skeleton_map: Option<String>,
    /// Procedural flight for a winged skeleton.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight: Option<FlightParams>,
    /// Clip GLBs to merge into the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_clips: Vec<ClipSource>,
    /// Clip schedule with crossfades (overrides `actors[].clip`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<ClipRef>,
    /// Play clips in place; the actor travels at their root-motion speed.
    #[serde(default)]
    pub root_motion: bool,
    /// `agf-sockets/0.1` file for `actors[].attach` (library models use their manifest
    /// `sockets`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sockets: Option<String>,
    /// Path follower (speed, banking). Replaces `actors[].path` when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<MotionPath>,
    /// Flight state machine (with `flight`): perch / take-off / flap / glide / dive / land over
    /// time, blended; a timeline track sets these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<crate::flight::StateKey>,
    /// Loop the states (and the path time) every `period_s` of world time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_s: Option<f32>,
    /// Controller-driven locomotion (idle / walk / run by speed); excludes `clips`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locomotion: Option<crate::locomotion::LocomotionDesc>,
    /// Mesh variants shown instead of the model during some flight states (e.g. a separately
    /// generated perched mesh): the loader keeps one shape per variant and shows the one
    /// `ActorMotion::variant_at` names; the swap happens at the middle of the state blend.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<MeshVariant>,
    /// Per-phase parameter sets merged over the derived ones (`{"glide": {...}, "flap": {...}}`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub phase_params: std::collections::BTreeMap<crate::flight::FlightState, serde_json::Value>,
    /// Perch idle behaviours (`[{kind, weight, duration_s}]`) and their seed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub perch_idles: Vec<crate::flight::PerchIdle>,
    #[serde(default)]
    pub idle_seed: u32,
    /// Optional perched action clips blended over perch states (empty = off).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub perch_actions: Vec<PerchActionDesc>,
    /// Secondary motion (cloth hems, hair, membranes); see `crate::soft`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<crate::soft::SoftDesc>,
    /// Head/neck look-at layered on top; the target is set at run time (`set_look_target`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_at: Option<crate::look_at::LookAtParams>,
}

/// Built motion: the pose driver to put on the actor's rig and the transform source.
pub struct ActorMotion {
    pub driver: Option<Arc<dyn PoseDriver>>,
    /// Handles for run-time inputs: the controller's locomotion, the look-at target, the
    /// flight driver's IK ground.
    pub locomotion: Option<Arc<crate::locomotion::Locomotion>>,
    pub look_at: Option<Arc<crate::look_at::LookAt>>,
    pub flight: Option<Arc<FlightDriver>>,
    period_s: Option<f32>,
    pub variants: Vec<MeshVariant>,
    pub path: Option<Arc<PathFollower>>,
    clips: Option<Arc<ClipMix>>,
    /// Resolved skeleton map (when `skeleton_map` was supplied), for bone role lookups.
    pub resolved_map: Option<crate::skeleton::Resolved>,
    /// Model-space facing from the skeleton map (rest pose).
    pub model_forward: Vec3,
}

impl ActorMotion {
    /// `map`: the parsed `skeleton_map` file when the description names one.
    pub fn new(rig: &Rig, desc: &MotionDesc, map: Option<&SkeletonMap>) -> Result<Self> {
        Self::new_with_perch_actions(rig, desc, map, None, Vec::new())
    }

    /// Build motion with pre-resolved compiled [`crate::flight::FlightPerchAction`] entries.
    /// When `perch_actions` is empty and `desc.perch_actions` references named clips already in
    /// `rig.clips`, those clips are resolved directly; external files or mesh-baked acts are
    /// supplied by the loader (`agf_assets::actor_rig::load`).
    pub fn new_with_perch_actions(
        rig: &Rig,
        desc: &MotionDesc,
        map: Option<&SkeletonMap>,
        mesh: Option<&crate::mesh::Mesh>,
        mut perch_actions: Vec<crate::flight::FlightPerchAction>,
    ) -> Result<Self> {
        let resolved = map.map(|m| m.resolve(rig)).transpose()?;
        let model_forward = resolved.as_ref().map_or(Vec3::Z, |r| r.forward);
        ensure!(
            desc.flight.is_some() || (perch_actions.is_empty() && desc.perch_actions.is_empty()),
            "perch_actions require actors[].motion.flight"
        );
        if perch_actions.is_empty() && !desc.perch_actions.is_empty() {
            for pa in &desc.perch_actions {
                let clip = rig
                    .clips
                    .iter()
                    .find(|c| c.name == pa.clip)
                    .cloned()
                    .with_context(|| format!("perch_actions clip `{}` not in the model", pa.clip))?;
                perch_actions.push(crate::flight::FlightPerchAction {
                    clip,
                    at_s: pa.at_s,
                    fade_in_s: pa.fade_in_s,
                    fade_out_s: pa.fade_out_s,
                    speed: pa.speed,
                    supports: [true; 2],
                });
            }
        }
        let mut clips = None;
        if !desc.clips.is_empty() {
            let mut schedule = Vec::new();
            for c in &desc.clips {
                let index = match &c.clip {
                    serde_json::Value::Number(n) => n.as_u64().map(|v| v as usize),
                    serde_json::Value::String(s) => rig.clips.iter().position(|k| &k.name == s),
                    _ => None,
                }
                .filter(|i| *i < rig.clips.len())
                .with_context(|| format!("motion clip {} not in the model", c.clip))?;
                schedule.push(ClipEntry { clip: index, at_s: c.at_s, fade_s: c.fade_s, speed: c.speed });
            }
            let root = match &resolved {
                Some(r) => r.pelvis,
                None => {
                    ensure!(!desc.root_motion, "root_motion needs a skeleton_map (its pelvis is the root-motion joint)");
                    0
                }
            };
            clips = Some(Arc::new(ClipMix::new(rig, schedule, root, desc.root_motion)?));
        }
        let clip_speed = clips.as_ref().filter(|_| desc.root_motion).map(|c| {
            let last = c.schedule.last().map_or(0, |e| e.clip);
            c.motion(last).speed()
        });
        let path = desc.path.clone().map(|p| PathFollower::new(p, clip_speed).map(Arc::new)).transpose()?;
        ensure!(!(desc.locomotion.is_some() && (clips.is_some() || desc.flight.is_some())), "motion: locomotion excludes clips and flight");
        let mut flight = None;
        let mut locomotion = None;
        let driver: Option<Arc<dyn PoseDriver>> = match (&desc.flight, &clips) {
            (Some(_), Some(_)) => anyhow::bail!("motion: flight and clips are exclusive"),
            (None, None) if desc.locomotion.is_some() => {
                let r = resolved.as_ref().context("locomotion needs a skeleton_map")?;
                let l = Arc::new(crate::locomotion::Locomotion::new(rig, r, desc.locomotion.clone().unwrap())?);
                locomotion = Some(l.clone());
                Some(l as Arc<dyn PoseDriver>)
            }
            (Some(params), None) => {
                let r = resolved.clone().context("flight needs a skeleton_map")?;
                let mut params = params.clone();
                // With a path the actor transform rolls; the bank then drives secondary motion.
                params.bank_in_pose &= path.is_none();
                let mut d = FlightDriver::new(rig, r, params)?;
                if let Some(p) = &path {
                    let p = Arc::clone(p);
                    let period = desc.period_s;
                    d = d.with_bank(Arc::new(move |t| p.bank_deg(period.map_or(t, |q| t.rem_euclid(q)))));
                }
                let d = d
                    .with_states(desc.states.clone(), desc.period_s)?
                    .with_perch_idles(desc.perch_idles.clone(), desc.idle_seed)
                    .with_overrides(desc.phase_params.clone())?;
                let d = if perch_actions.is_empty() {
                    Arc::new(d)
                } else {
                    Arc::new(d.with_perch_actions(rig, mesh, perch_actions)?)
                };
                flight = Some(d.clone());
                Some(d as Arc<dyn PoseDriver>)
            }
            (None, Some(c)) => Some(c.clone() as Arc<dyn PoseDriver>),
            (None, None) => None,
        };
        // Look-at wraps whatever drives the body.
        let mut look_at = None;
        let driver = match &desc.look_at {
            Some(params) => {
                let r = resolved.clone().context("look_at needs a skeleton_map")?;
                let l = Arc::new(crate::look_at::LookAt::new(rig, r, params.clone(), driver)?);
                look_at = Some(l.clone());
                Some(l as Arc<dyn PoseDriver>)
            }
            None => driver,
        };
        Ok(Self { driver, locomotion, look_at, flight, period_s: desc.period_s, variants: desc.variants.clone(), path, clips, resolved_map: resolved, model_forward })
    }

    /// Whether this motion owns a body pose driver (flight, locomotion, or clip schedule)
    /// rather than only a look-at layer.
    pub fn has_body_driver(&self) -> bool {
        self.flight.is_some() || self.locomotion.is_some() || self.clips.is_some()
    }

    /// Resolve a bone on `rig` by exact glTF node name first, then by semantic skeleton-map role
    /// (`"head"`, `"jaw"`, `"neck"`, `"chest"`, `"pelvis"`, `"root"`).
    pub fn resolve_bone(&self, rig: &Rig, name: &str) -> Option<usize> {
        if let Some(i) = rig.nodes.iter().position(|n| n.name == name) {
            return Some(i);
        }
        let map = self.resolved_map.as_ref()?;
        match name {
            "head" => map.head,
            "jaw" => map.jaw,
            "neck" => map.neck.last().copied(),
            "chest" => map.spine.last().copied(),
            "pelvis" => Some(map.pelvis),
            "root" => map.root,
            _ => None,
        }
    }

    /// Which mesh to show at `t`: `None` = the model, `Some(i)` = `variants[i]`. The swap
    /// happens halfway through the blend into or out of the variant's state (hide it with a
    /// cut, a wing snap or motion blur in the sequence).
    pub fn variant_at(&self, t: f32) -> Option<usize> {
        let f = self.flight.as_ref()?;
        let t = self.period_s.map_or(t, |q| t.rem_euclid(q));
        let i = f.states.iter().rposition(|s| s.at_s <= t)?;
        let k = &f.states[i];
        let state = if i > 0 && t < k.at_s + k.blend_s * 0.5 { f.states[i - 1].state } else { k.state };
        self.variants.iter().position(|v| v.states.contains(&state))
    }

    /// Time-based motion events in `(t0, t1]` (world time): wing downstrokes (flight phase
    /// crossing the top of the stroke while flapping), take-off (leaving the perch, 30 % into
    /// the state) and landing (touchdown, 65 % into the state). Footfalls come from the
    /// controller clock: [`crate::locomotion::Locomotion::drain_events`].
    pub fn events(&self, t0: f32, t1: f32) -> Vec<MotionEvent> {
        let mut out = Vec::new();
        let Some(f) = &self.flight else { return out };
        if t1 <= t0 {
            return out;
        }
        let step = 1.0 / 120.0;
        let mut t = t0;
        let mut prev = f.wing_phase(t0);
        while t < t1 {
            let n = (t + step).min(t1);
            let cur = f.wing_phase(n);
            let flapping = matches!(cur.0, None | Some(crate::flight::FlightState::Flap) | Some(crate::flight::FlightState::Takeoff));
            if flapping && cur.1 < prev.1 && prev.1 - cur.1 > 0.5 {
                let p = f.states_at(f.local_time_pub(n));
                let amp: f32 = p.iter().map(|(p, _, w)| w * p.flap_amplitude_deg / 30.0 * (1.0 - p.glide) * (1.0 - p.wing_fold)).sum();
                if amp > 0.05 {
                    out.push(MotionEvent { t: n, kind: EventKind::WingDownstroke, node: f.wing_node(), strength: 0.0 });
                    out.push(MotionEvent { t: n, kind: EventKind::DownwashPulse, node: f.body_node(), strength: amp * f.wingspan });
                }
            }
            // Perch idle starts (and the scratch stop).
            let (i0, i1) = (f.idle_at(t), f.idle_at(n));
            if let Some((kind, _, start)) = i1
                && i0.is_none_or(|(k0, _, s0)| k0 != kind || s0 != start)
            {
                use crate::flight::IdleKind as I;
                let (ev, node) = match kind {
                    I::Scratch => (Some(EventKind::ScratchStart), f.claw),
                    I::Rub => (Some(EventKind::ScratchStart), f.head_node()),
                    I::Roar => (Some(EventKind::Roar), f.head_node()),
                    I::Growl => (Some(EventKind::Growl), f.head_node()),
                    I::Sniff => (Some(EventKind::Snort), f.head_node()),
                    I::FeetShift => (Some(EventKind::FeetShift), f.claw),
                    I::Shake | I::WingRefold => (Some(EventKind::WingShake), f.wing_node()),
                    I::TailFlick => (Some(EventKind::TailFlick), f.tail_node()),
                    I::Breathe | I::LookAround => (None, None),
                };
                if let Some(kind) = ev {
                    out.push(MotionEvent { t: n, kind, node, strength: 0.0 });
                }
            }
            if let Some((k0, _, _)) = i0
                && matches!(k0, crate::flight::IdleKind::Scratch | crate::flight::IdleKind::Rub)
                && i1.is_none_or(|(k1, _, _)| k1 != k0)
            {
                out.push(MotionEvent { t: n, kind: EventKind::ScratchStop, node: if k0 == crate::flight::IdleKind::Scratch { f.claw } else { f.head_node() }, strength: 0.0 });
            }
            prev = cur;
            t = n;
        }
        // State milestones, including loop repeats inside the window.
        let period = self.period_s.unwrap_or(f32::INFINITY);
        let reps: Vec<f32> = if period.is_finite() {
            let k0 = (t0 / period).floor() as i64;
            let k1 = (t1 / period).floor() as i64;
            (k0..=k1).map(|k| k as f32 * period).collect()
        } else {
            vec![0.0]
        };
        for (i, k) in f.states.iter().enumerate() {
            let len = f.states.get(i + 1).map_or(period - k.at_s, |n| n.at_s - k.at_s);
            let (kind, frac, burst) = match k.state {
                crate::flight::FlightState::Takeoff => (EventKind::Takeoff, 0.3, 0.3),
                crate::flight::FlightState::Land => (EventKind::Landing, 0.65, 0.35),
                _ => continue,
            };
            for base in &reps {
                let at = base + k.at_s + frac * len.min(3.0).max(0.6);
                if at > t0 && at <= t1 {
                    out.push(MotionEvent { t: at, kind, node: f.claw, strength: 0.0 });
                }
                let b = base + k.at_s + burst * len.min(3.0).max(0.6);
                if b > t0 && b <= t1 {
                    out.push(MotionEvent { t: b, kind: EventKind::WindBurst, node: f.body_node(), strength: 2.0 * f.wingspan });
                }
            }
        }
        out.sort_by(|a, b| a.t.total_cmp(&b.t));
        out
    }

    /// Wind emitted at world time `t` by a winged actor: downwash under the body while the wings
    /// beat down (heavier at take-off and flare), else a wake behind a fast flier. `actor(t)`
    /// is the actor's world transform (scale included); `rig` the actor's rig.
    pub fn wind_emission(&self, rig: &Rig, t: f32, actor: &dyn Fn(f32) -> Mat4) -> Option<WindEmission> {
        let f = self.flight.as_ref()?;
        let m = actor(t);
        let scale = m.x_axis.truncate().length();
        let world = rig.world(&rig.pose(None, t));
        let body = f.body_node()?;
        let pos = m.transform_point3(world[body].w_axis.truncate());
        let h = 1.0 / 30.0;
        let velocity = (actor(t + h).transform_point3(world[body].w_axis.truncate()) - actor(t - h).transform_point3(world[body].w_axis.truncate())) / (2.0 * h);
        let span = f.wingspan * scale;
        let down = f.downwash(t);
        if down > 0.02 {
            let dir = -m.transform_vector3(f.up()).normalize_or(Vec3::NEG_Y);
            return Some(WindEmission { pos, dir, strength: down, radius: span * 0.75, velocity, wingspan: span });
        }
        let speed = velocity.length();
        if speed > 12.0 && f.idle_at(t).is_none() {
            return Some(WindEmission { pos, dir: -velocity / speed, strength: 0.3, radius: span * 0.5, velocity, wingspan: span });
        }
        None
    }

    /// One-shot action (jump, attack) over the locomotion.
    pub fn set_action(&self, name: &str) -> Result<()> {
        self.locomotion.as_ref().context("set_action needs locomotion")?.set_action(name)
    }

    /// Controller input (see [`crate::locomotion::Locomotion::set_locomotion`]); world speed
    /// is divided by `actor_scale` so the gait matches at any actor scale.
    pub fn set_locomotion(&self, speed_m_s: f32, turn_rate: f32, dt: f32, actor_scale: f32) {
        if let Some(l) = &self.locomotion {
            l.set_locomotion(speed_m_s / actor_scale.max(1e-6), turn_rate, dt);
        }
    }

    /// Look-at target: a world point per time and the actor's world transform per time (its
    /// inverse maps the point into rig space). `None` clears the target.
    pub fn set_look_target(&self, target: Option<Arc<dyn Fn(f32) -> Option<(Vec3, Mat4)> + Send + Sync>>) {
        if let Some(l) = &self.look_at {
            l.set_target(target.map(|f| {
                Arc::new(move |t: f32| f(t).map(|(p, actor)| actor.inverse().transform_point3(p))) as crate::look_at::Target
            }));
        }
    }

    /// Perch surface for the flight driver's foot IK: world height `y` under an actor whose
    /// world transform (including scale and pivot) is `actor`.
    pub fn set_perch_surface(&self, actor: Mat4, surface_y: Option<f32>) {
        self.set_perch_contact(actor, surface_y, None);
    }

    /// Pass the raw model placement M (not the renderer's M·D). World targets are
    /// converted with M⁻¹ exactly once. The foot's mesh vertices still need D.
    pub fn set_perch_contact(&self, actor: Mat4, surface_y: Option<f32>, support_at_m: Option<Vec3>) {
        if let Some(f) = &self.flight {
            if surface_y.is_none() && support_at_m.is_none() {
                f.set_model_ground(None, None);
            } else {
                let inv = actor.inverse();
                let point = surface_y.map(|y| inv.transform_point3(Vec3::new(actor.w_axis.x, y, actor.w_axis.z)));
                let support = support_at_m.map(|p| inv.transform_point3(p));
                f.set_model_ground(point, support);
            }
        }
    }

    /// Actor transform at `t` (before the actor's scale/pivot), or `None` without a path.
    /// With root motion and a path, the distance travelled is the integrated clip speed (idle
    /// stands still, the crossfade accelerates into the walk).
    pub fn transform(&self, t: f32) -> Option<Mat4> {
        let p = self.path.as_ref()?;
        let t = self.period_s.map_or(t, |q| t.rem_euclid(q));
        let t_path = match (&self.clips, p.speed()) {
            (Some(c), s) if s > 0.0 && c.in_place => c.distance(t) / s,
            _ => t,
        };
        Some(p.transform(t_path, self.model_forward, p.desc.bank_gain != 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_on_a_path_builds_and_banks_the_transform() {
        let (rig, _) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap();
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "skeleton_map": "w.json",
            "flight": {"flap_hz": 1.0},
            "path": {"points": [[0, 100, 0], [100, 100, 0], [100, 100, 100], [0, 100, 100]], "closed": true, "speed_m_s": 25}
        }))
        .unwrap();
        let m = ActorMotion::new(&rig, &desc, Some(&map)).unwrap();
        assert!(m.driver.is_some());
        let a = m.transform(0.0).unwrap();
        let b = m.transform(1.0).unwrap();
        assert!((a.w_axis.truncate().distance(b.w_axis.truncate()) - 25.0).abs() < 1.5);
        // Unknown fields are rejected; flight without a map fails clearly.
        assert!(serde_json::from_value::<MotionDesc>(serde_json::json!({"flyy": {}})).is_err());
        assert!(ActorMotion::new(&rig, &desc, None).is_err());
    }
}

#[cfg(test)]
mod data_tests {
    /// The checked-in rig data (skeleton maps, sockets, grips, flight params) parses with the
    /// engine types (the Tripo GLBs themselves live outside the repo).
    #[test]
    fn checked_in_rig_data_parses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for f in ["rigs/wyvern_rig.skeleton.json", "rigs/fighter_hero_rig.skeleton.json"] {
            let m = crate::skeleton::SkeletonMap::from_json(&std::fs::read(root.join(f)).unwrap()).unwrap();
            assert!(m.reviewed, "{f} must be reviewed");
        }
        let s: crate::attach::SocketSet = serde_json::from_slice(&std::fs::read(root.join("rigs/fighter_hero_rig.sockets.json")).unwrap()).unwrap();
        assert!(s.sockets.contains_key("hand_r") && s.sockets.contains_key("hip_l_sheath"));
        let g: crate::attach::GripSet = serde_json::from_slice(&std::fs::read(root.join("rigs/tripo_props.grips.json")).unwrap()).unwrap();
        assert_eq!(g.grips.len(), 3);
        let p: crate::flight::FlightParams = serde_json::from_slice(&std::fs::read(root.join("motion/wyvern_flight.json")).unwrap()).unwrap();
        p.validate().unwrap();
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;

    #[test]
    fn flight_events_follow_the_wing_phase_and_states() {
        let (rig, _) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap();
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "flight": {"flap_hz": 1.0},
            "states": [{"state": "perch", "at_s": 0}, {"state": "takeoff", "at_s": 2, "blend_s": 0.3}, {"state": "flap", "at_s": 4},
                       {"state": "land", "at_s": 10, "blend_s": 0.5}, {"state": "perch", "at_s": 12, "blend_s": 0.5}],
            "period_s": 16
        }))
        .unwrap();
        let m = ActorMotion::new(&rig, &desc, Some(&map)).unwrap();
        let ev = m.events(0.0, 16.0);
        let beats = ev.iter().filter(|e| e.kind == EventKind::WingDownstroke && e.t > 4.0 && e.t < 10.0).count();
        assert!((5..=7).contains(&beats), "{beats} downstrokes in 6 s at 1 Hz: {ev:?}");
        assert_eq!(ev.iter().filter(|e| e.kind == EventKind::Takeoff).count(), 1);
        assert_eq!(ev.iter().filter(|e| e.kind == EventKind::Landing).count(), 1);
        // Looping: the next period repeats them.
        let next = m.events(16.0, 32.0);
        assert_eq!(next.iter().filter(|e| e.kind == EventKind::Takeoff).count(), 1);
        // Windows split anywhere give the same events.
        let a: Vec<_> = m.events(0.0, 7.3).into_iter().chain(m.events(7.3, 16.0)).collect();
        assert_eq!(a.len(), ev.len());
    }

    #[test]
    fn perch_idles_emit_bone_events_and_flapping_emits_wind() {
        let (rig, _) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap();
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "flight": {"flap_hz": 1.0},
            "states": [{"state": "perch", "at_s": 0}, {"state": "takeoff", "at_s": 30, "blend_s": 0.3}, {"state": "flap", "at_s": 32}],
            "period_s": 40,
            "perch_idles": [{"kind": "scratch", "duration_s": 3}, {"kind": "growl", "duration_s": 2}, {"kind": "feet_shift", "duration_s": 1}],
            "idle_seed": 5
        }))
        .unwrap();
        let m = ActorMotion::new(&rig, &desc, Some(&map)).unwrap();
        let ev = m.events(0.0, 40.0);
        let kinds: Vec<EventKind> = ev.iter().map(|e| e.kind).collect();
        assert!(kinds.contains(&EventKind::ScratchStart) && kinds.contains(&EventKind::ScratchStop), "{kinds:?}");
        // The roar right before the take-off, at the head.
        let roar = ev.iter().find(|e| e.kind == EventKind::Roar).expect("roar");
        assert!((roar.t - (30.0 - crate::flight::TAKEOFF_ROAR_S)).abs() < 0.05, "{}", roar.t);
        assert_eq!(roar.node, m.flight.as_ref().unwrap().head_node());
        assert!(ev.iter().filter(|e| e.kind == EventKind::ScratchStart).all(|e| e.node == m.flight.as_ref().unwrap().claw));
        assert!(ev.iter().any(|e| e.kind == EventKind::DownwashPulse && e.strength > 0.0));
        assert!(ev.iter().any(|e| e.kind == EventKind::WindBurst));
        // Same seed, same idles; a different seed changes the sequence.
        let again = m.events(0.0, 30.0);
        assert_eq!(again, ev.iter().filter(|e| e.t <= 30.0).copied().collect::<Vec<_>>());
        // Wind: none while perched, downwash during the flap's downstroke.
        let actor = |_t: f32| Mat4::from_scale(Vec3::splat(4.0));
        assert!(m.wind_emission(&rig, 10.0, &actor).is_none());
        let flap: Vec<_> = (0..20).filter_map(|i| m.wind_emission(&rig, 33.0 + i as f32 * 0.05, &actor)).collect();
        assert!(!flap.is_empty() && flap.iter().all(|w| w.dir.y < -0.5 && w.wingspan > 4.0));
    }

    #[test]
    fn perch_action_world_contact_hits_cap_without_moving_the_body() {
        use crate::animation::{Clip, Curve, Interpolation, Pose, Property};
        use crate::flight::FlightPerchAction;
        use crate::mesh::{Material, Mesh, Part, Vertex};
        use glam::Quat;

        let (mut rig, ids) = crate::synthetic_rig::winged();
        let lo = Vec3::new(-1.5, -0.4, -0.5);
        let extent = Vec3::new(3.0, 2.0, 4.0);
        rig.denormalize = Mat4::from_scale_rotation_translation(extent, Quat::IDENTITY, lo);
        rig.normalize = rig.denormalize.inverse();

        let mut map = crate::skeleton::auto_map(&rig, "synthetic").unwrap();
        map.root = Some(rig.nodes[0].name.clone());
        map.leg_l = ids.legs[0].iter().map(|&i| rig.nodes[i].name.clone()).collect();
        map.leg_r = ids.legs[1].iter().map(|&i| rig.nodes[i].name.clone()).collect();
        let (hip, ankle) = (ids.legs[1][0], ids.legs[1][2]);
        let bind = rig.bindings.iter().position(|&(node, _)| node == ankle).unwrap() + 1;
        let sole_mesh = rig.normalize.transform_point3(
            rig.world(&rig.rest_pose())[ankle].w_axis.truncate() - Vec3::Y * 0.12
        );
        let mesh = Mesh {
            parts: vec![Part {
                weather_masks: None,
                vertices: vec![Vertex {
                    position: sole_mesh.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    uv: [0.0; 2],
                    uv1: [0.0; 2],
                    joints: [bind as u16, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                }],
                indices: Vec::new(),
                material: Material::default(),
            }],
            rig: None,
            bounds: [lo.to_array(), (lo + extent).to_array()],
            ..Default::default()
        };
        let desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "flight": {},
            "states": [{"state": "perch", "at_s": 0.0}]
        })).unwrap();
        let base_t = rig.rest_pose().0[ids.head].t;
        let motion = ActorMotion::new_with_perch_actions(&rig, &desc, Some(&map), Some(&mesh), vec![
            FlightPerchAction {
                clip: Clip {
                    name: "test_action".into(),
                    duration: 3.0,
                    curves: vec![Curve {
                        node: ids.head,
                        property: Property::Translation,
                        interpolation: Interpolation::Linear,
                        times: vec![0.0, 1.5, 3.0],
                        values: vec![base_t.extend(0.0), (base_t + Vec3::Z * 0.2).extend(0.0), base_t.extend(0.0)],
                    }],
                },
                at_s: 1.0,
                fade_in_s: 0.2,
                fade_out_s: 0.3,
                speed: 1.0,
                supports: [false, true],
            }
        ]).unwrap();
        rig.driver = motion.driver.clone();

        let cap = Vec3::new(55.642, 90.51, -36.168);
        let basis = Mat4::from_scale_rotation_translation(
            Vec3::splat(4.0), Quat::from_rotation_y(0.5), Vec3::ZERO
        );
        let raw_sole = |pose: &Pose| rig.denormalize.transform_point3(
            rig.palette_of(pose)[bind].transform_point3(sole_mesh)
        );
        let mut max_error = 0.0f32;
        let mut max_root_shift = 0.0f32;
        for frame in 0..=180 {
            let t = 1.0 + frame as f32 / 60.0;
            motion.set_perch_contact(basis, None, None);
            let free = rig.pose(None, t);
            let world = rig.world(&free);
            let joint = |i: usize| world[i].w_axis.truncate();
            let step = (joint(hip) - joint(ankle)) * 0.12;
            assert!(basis.transform_vector3(step).length() > 0.02);
            let model = Mat4::from_translation(cap - basis.transform_point3(raw_sole(&free) + step)) * basis;
            motion.set_perch_contact(model, Some(cap.y), Some(cap));
            let locked = rig.pose(None, t);
            max_error = max_error.max(model.transform_point3(raw_sole(&locked)).distance(cap));
            assert_eq!(locked.0[0], free.0[0], "support moved the root at {t}");

            if frame == 0 || frame == 90 {
                let far = cap - Vec3::Y * 10.0;
                motion.set_perch_contact(model, Some(far.y), Some(far));
                let unreachable = rig.pose(None, t);
                assert!(model.transform_point3(raw_sole(&unreachable)).distance(far) > 5.0);
                let after = rig.world(&unreachable);
                for i in [0, ids.head, ids.legs[0][2]] {
                    assert!(after[i].abs_diff_eq(world[i], 1e-6), "support moved node {i} at {t}");
                }
                max_root_shift = max_root_shift.max(
                    model.transform_vector3(after[0].w_axis.truncate() - joint(0)).length()
                );
            }
        }
        assert!(max_error <= 0.001, "support sole misses cap by {max_error} m");
        println!("max skinned support contact error {max_error:.6} m (181 samples); max extra root shift {max_root_shift:.6} m (unreachable samples)");
    }

    #[test]
    fn flight_perch_actions_zero_diff_when_empty_and_blends_when_active() {
        let (mut rig, _) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap();
        let cfg = crate::perch_acts::PerchActConfig::profile_scratch_r7();
        let baked = crate::perch_acts::bake_perch_act(
            &rig,
            map.resolve(&rig).unwrap(),
            crate::perch_acts::PerchActKind::HeadScratch,
            "w",
            "w.json",
            &cfg,
        )
        .unwrap();
        let mut compiled = baked.to_rig_clip(&rig).unwrap();
        compiled.name = "head_scratch_r7".to_string();
        rig.clips.push(compiled.clone());

        let base_desc: MotionDesc = serde_json::from_value(serde_json::json!({
            "flight": {"flap_hz": 1.0},
            "states": [{"state": "perch", "at_s": 0.0}, {"state": "takeoff", "at_s": 7.0}],
            "period_s": 10.0
        }))
        .unwrap();
        let m_off = ActorMotion::new(&rig, &base_desc, Some(&map)).unwrap();
        let m_off2 = ActorMotion::new_with_perch_actions(&rig, &base_desc, Some(&map), None, Vec::new()).unwrap();
        for &t in &[0.0f32, 0.5, 2.0, 5.0, 8.0] {
            let mut p1 = rig.rest_pose();
            let mut p2 = rig.rest_pose();
            m_off.driver.as_ref().unwrap().drive(&rig, t, &mut p1);
            m_off2.driver.as_ref().unwrap().drive(&rig, t, &mut p2);
            assert_eq!(p1, p2, "empty perch_actions must be bit-for-bit identical at t={t}");
        }

        let mut on_desc = base_desc;
        on_desc.perch_actions.push(PerchActionDesc {
            clip: "head_scratch_r7".into(),
            at_s: 0.75,
            fade_in_s: 0.35,
            fade_out_s: 0.35,
            speed: 1.0,
        });
        let m_on = ActorMotion::new(&rig, &on_desc, Some(&map)).unwrap();
        let mut p_off = rig.rest_pose();
        let mut p_on = rig.rest_pose();
        m_off.driver.as_ref().unwrap().drive(&rig, 0.5, &mut p_off);
        m_on.driver.as_ref().unwrap().drive(&rig, 0.5, &mut p_on);
        assert_eq!(p_off, p_on);
        let mut p_mid = rig.rest_pose();
        m_on.driver.as_ref().unwrap().drive(&rig, 2.25, &mut p_mid);
        let mut base = rig.rest_pose();
        m_off.driver.as_ref().unwrap().drive(&rig, 2.25, &mut base);
        let mut reference = rig.rest_pose();
        let mut sample = rig.rest_pose();
        crate::perch_acts::PerchActClip::sample_compiled_into(&compiled, 0.0, &mut reference);
        crate::perch_acts::PerchActClip::sample_compiled_into(&compiled, 1.50, &mut sample);
        assert_ne!(p_mid, base);
        for (((actual, base), start), key) in p_mid.0.iter().zip(&base.0).zip(&reference.0).zip(&sample.0) {
            assert!(actual.t.abs_diff_eq(base.t + key.t - start.t, 1e-5));
            let expected = (base.r * start.r.inverse() * key.r).normalize();
            assert!(actual.r.dot(expected).abs() > 1.0 - 1e-5);
        }
    }
}
