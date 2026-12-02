//! `agf-routine/0.1`: a looping actor routine in world time (ADR-025). A creature's day as data:
//! hold at named anchors (perch), fly keyed paths between them (take-off, climb, circle, dive,
//! land), loop forever. [`Routine::sample`] gives the world pose and the current state name at
//! any time, independent of any camera, so the player demo, the sequence renderer and a still
//! all see the dragon at the same place for the same world time.
//!
//! **Flight envelope.** With `envelope`, a segment may leave out `duration_s`: its duration
//! comes from its path length and the speeds the envelope gives for its state, with the speed
//! ramping linearly from the previous segment's end speed (0 after a hold) to this state's
//! speed (0 before a hold), so speed is continuous across the whole loop. A `spiral` segment
//! generates a helix (climb or descent) around a centre from where the previous segment ended,
//! at the envelope's climb/dive angle unless `turns` fixes it, and `"from": "@prev"` starts a
//! keyed path at the previous segment's end. [`Routine::check`] reports every place where the
//! path leaves the envelope (too steep, too fast, too hard a turn), which is how a routine that
//! climbs at 70 deg at 270 km/h is caught before anyone looks at the dragon.
//!
//! States are free-form names (`perch`, `takeoff`, `climb`, `circle`, `dive`, `land`, ...): the
//! routine only moves the actor; a pose driver (P-10's motion states) maps the name and the
//! state-local time to a pose.
//!
//! ```json
//! {
//!   "schema": "agf-routine/0.1",
//!   "anchors": {"keep_roof": {"position": [34, 37, -18], "yaw_deg": 200}},
//!   "segments": [
//!     {"state": "perch", "duration_s": 18, "at": "keep_roof"},
//!     {"state": "takeoff", "duration_s": 6, "from": "keep_roof", "points": [[40, 60, -30]], "ease": "in"},
//!     {"state": "climb", "duration_s": 14, "points": [[40, 60, -30], [200, 900, -300]]},
//!     ...
//!     {"state": "land", "duration_s": 6, "points": [[60, 70, -10]], "to": "keep_roof", "ease": "out"}
//!   ]
//! }
//! ```
use anyhow::{Context, Result, ensure};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ROUTINE_SCHEMA: &str = "agf-routine/0.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub position: [f32; 3],
    /// Facing at the anchor (degrees about +Y; 0 = toward +Z, 90 = toward +X).
    #[serde(default)]
    pub yaw_deg: f32,
    /// Optional world-space support target, distinct from the actor pivot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_at_m: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    #[default]
    Linear,
    /// Accelerate from rest (take-off).
    In,
    /// Decelerate to rest (landing).
    Out,
    InOut,
}

impl Ease {
    fn apply(self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Ease::Linear => u,
            Ease::In => u * u,
            Ease::Out => 1.0 - (1.0 - u) * (1.0 - u),
            Ease::InOut => u * u * (3.0 - 2.0 * u),
        }
    }
}

/// Helix around `center` (world x, z) from the previous segment's end to height `to_y`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spiral {
    pub center: [f32; 2],
    pub to_y: f32,
    /// Full turns; default: as many as the envelope's climb or dive angle needs (at least 0.25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<f32>,
    /// Path angle (degrees, positive) instead of the envelope limit; ignored with `turns`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f32>,
    #[serde(default)]
    pub clockwise: bool,
    /// Leave the spiral flying this way (degrees, as anchor `yaw_deg`): extra turning is added
    /// (never less than the angle limit needs), so the exit lines up with what follows, e.g. a
    /// landing approach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_yaw_deg: Option<f32>,
}

/// What a flier can do: speeds per state (m/s; the speed at the end of a segment in that
/// state) and the steepest sustained climb and dive. Lateral acceleration is limited by the
/// bank limit (tan(max bank) g).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub speed_m_s: BTreeMap<String, f32>,
    pub max_climb_deg: f32,
    pub max_dive_deg: f32,
    /// Speed tolerance for [`Routine::check`] (fraction above the state speed).
    #[serde(default = "speed_tol")]
    pub speed_tolerance: f32,
    /// Largest sustained load factor from path curvature (g, beyond gravity), and per-state
    /// overrides (e.g. `{"dive": 2.5}` for the pull-out). Take-off and landing get twice the
    /// default unless overridden (the wings, not the path, carry those).
    #[serde(default = "load_g")]
    pub max_load_g: f32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub load_g: BTreeMap<String, f32>,
    /// Seconds over which the speed changes from one state's speed to the next.
    #[serde(default = "change_s")]
    pub change_s: f32,
    /// Glide slope of the final landing approach (degrees).
    #[serde(default = "approach_deg")]
    pub approach_deg: f32,
}
fn speed_tol() -> f32 {
    0.25
}
fn load_g() -> f32 {
    1.5
}
fn change_s() -> f32 {
    5.0
}
fn approach_deg() -> f32 {
    12.0
}
fn default_action_fade_s() -> f32 {
    0.35
}
fn default_action_speed() -> f32 {
    1.0
}

/// Optional perched action clip scheduled inside a routine segment (`segments[].perch_actions`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerchActionRef {
    /// Clip name in `rig.clips` (e.g. merged via `actors[].motion.extra_clips`), a relative
    /// `agf-perch-act-clip/0.1` JSON path, or a built-in perch act id (`"head_scratch_r7"`,
    /// `"head_scratch"`, `"crouch"`, `"look_around"`, `"head_shake"`).
    pub clip: String,
    /// Seconds after this segment starts.
    pub start_s: f32,
    /// Crossfade-in duration (seconds).
    #[serde(default = "default_action_fade_s")]
    pub fade_in_s: f32,
    /// Crossfade-out duration (seconds).
    #[serde(default = "default_action_fade_s")]
    pub fade_out_s: f32,
    /// Playback speed multiplier.
    #[serde(default = "default_action_speed")]
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub state: String,
    /// Required without an `envelope`; with one, derived from the path when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spiral: Option<Spiral>,
    /// Hold at this anchor for the whole segment (no path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Anchor the path starts from (prepended to `points`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Anchor the path ends at (appended to `points`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Path control points (world metres); the curve passes through each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub ease: Ease,
    /// With `to`: put a final approach point this far before the anchor, against its facing
    /// and a little above (12 deg glide slope), so the landing comes in straight along the
    /// direction the flier will face when perched. With an envelope and no `points`, the way
    /// from the previous segment's end to that point is planned (shortest turn-straight-turn
    /// path at the turn radius the speed and bank limit allow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approach_m: Option<f32>,
    /// Optional perched action clips blended over this segment (default empty = off).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub perch_actions: Vec<PerchActionRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutineDesc {
    pub schema: String,
    /// Free text for authors (ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default)]
    pub anchors: BTreeMap<String, Anchor>,
    pub segments: Vec<Segment>,
    /// Phase offset added to world time (seconds).
    #[serde(default)]
    pub start_s: f32,
    /// Coordinated-turn bank gain (0 = no banking) and limit.
    #[serde(default = "one")]
    pub bank_gain: f32,
    #[serde(default = "max_bank")]
    pub max_bank_deg: f32,
    /// Maximum climb / dive pitch from the path tangent (degrees).
    #[serde(default = "max_pitch")]
    pub max_pitch_deg: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<Envelope>,
}
fn one() -> f32 {
    1.0
}
fn max_bank() -> f32 {
    45.0
}
fn max_pitch() -> f32 {
    40.0
}

/// A built segment: hold or an arc-length-parameterised Catmull-Rom curve.
#[derive(Clone, Debug)]
struct Built {
    state: String,
    start: f32,
    duration: f32,
    ease: Ease,
    hold: Option<(Vec3, f32)>,
    points: Vec<Vec3>,
    /// Cumulative arc length at each dense sample.
    lengths: Vec<f32>,
    samples: Vec<Vec3>,
    /// Speed profile instead of `ease` (envelope-timed segments): hold `v0` for the first
    /// `cruise` metres, then change linearly in time to `v1` at the end.
    ramp: Option<Ramp>,
}

/// Speed profile of an envelope-timed segment: from `v0` to the steady `vm` over the first
/// `a` metres, steady, then to `v1` over the last `b` metres (each change linear in time).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    v0: f32,
    vm: f32,
    v1: f32,
    a: f32,
    b: f32,
}
impl Ramp {
    /// (lengths a, steady, b) and (times) for a path of length `len`.
    fn parts(&self, len: f32) -> ([f32; 3], [f32; 3]) {
        let scale = if self.a + self.b > len { len / (self.a + self.b).max(1e-6) } else { 1.0 };
        let (a, b) = (self.a * scale, self.b * scale);
        let m = (len - a - b).max(0.0);
        let t = |d: f32, u: f32, w: f32| if d > 0.0 { 2.0 * d / (u + w).max(1e-3) } else { 0.0 };
        ([a, m, b], [t(a, self.v0, self.vm), if m > 0.0 { m / self.vm.max(1e-3) } else { 0.0 }, t(b, self.vm, self.v1)])
    }
    fn duration(&self, len: f32) -> f32 {
        let (_, t) = self.parts(len);
        t[0] + t[1] + t[2]
    }
    /// Distance travelled after `t` seconds.
    fn distance(&self, t: f32, len: f32) -> f32 {
        let (d, ts) = self.parts(len);
        let change = |u: f32, from: f32, to: f32, dur: f32| from * u + (to - from) * u * u / (2.0 * dur.max(1e-6));
        let d_ = if t <= ts[0] {
            change(t, self.v0, self.vm, ts[0])
        } else if t <= ts[0] + ts[1] {
            d[0] + self.vm * (t - ts[0])
        } else {
            d[0] + d[1] + change((t - ts[0] - ts[1]).min(ts[2]), self.vm, self.v1, ts[2])
        };
        d_.min(len)
    }
}

/// One place where a routine leaves its flight envelope.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeIssue {
    pub segment: usize,
    pub state: String,
    pub time_s: f32,
    pub what: String,
}

/// Pose of the actor at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutinePose {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub bank: f32,
    /// Ground speed (m/s).
    pub speed: f32,
    /// Index and name of the active segment, its local time (s) and fraction.
    pub segment: usize,
    pub state: String,
    pub state_time: f32,
    pub state_u: f32,
}

impl RoutinePose {
    /// World transform of a model whose rest forward is `model_forward` (+Y up): yaw/pitch to
    /// the travel direction, then bank about it.
    pub fn transform(&self, model_forward: Vec3) -> Mat4 {
        let f = Vec3::new(model_forward.x, 0.0, model_forward.z).normalize_or(Vec3::Z);
        let rest_yaw = f.x.atan2(f.z);
        let q = Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0);
        // Positive bank = right wing down (turning right); right = forward x up.
        let roll = Quat::from_axis_angle(q * Vec3::Z, self.bank);
        Mat4::from_rotation_translation(roll * q * Quat::from_rotation_y(-rest_yaw), self.position)
    }
}

#[derive(Clone, Debug)]
pub struct Routine {
    pub desc: RoutineDesc,
    segments: Vec<Built>,
    period: f32,
}

fn catmull(p: [Vec3; 4], u: f32) -> Vec3 {
    let (p0, p1, p2, p3) = (p[0], p[1], p[2], p[3]);
    let u2 = u * u;
    let u3 = u2 * u;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * u
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
}

const DENSE: usize = 48;

impl Routine {
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let desc: RoutineDesc = serde_json::from_slice(bytes).context("routine JSON")?;
        Self::new(desc)
    }

    pub fn new(desc: RoutineDesc) -> Result<Self> {
        ensure!(
            desc.schema == ROUTINE_SCHEMA,
            "routine schema must be {ROUTINE_SCHEMA}, got {}",
            desc.schema
        );
        ensure!(!desc.segments.is_empty(), "routine needs segments");
        for (name, a) in &desc.anchors {
            ensure!(
                a.support_at_m.is_none_or(|p| p.into_iter().all(f32::is_finite)),
                "anchor `{name}`: support_at_m must be finite"
            );
        }
        let anchor = |name: &str| -> Result<&Anchor> {
            desc.anchors
                .get(name)
                .with_context(|| format!("routine anchor `{name}` is not defined"))
        };
        let mut segments = Vec::new();
        let mut start = 0.0;
        // End position of the previous segment (for `@prev` and spirals); the loop closes on
        // the last segment, so a first segment that needs it must not exist.
        let mut prev_end: Option<Vec3> = None;
        for (i, s) in desc.segments.iter().enumerate() {
            if let Some(d) = s.duration_s {
                ensure!(d.is_finite() && d > 0.0, "segment {i}: duration_s must be positive");
            } else {
                ensure!(desc.envelope.is_some(), "segment {i}: duration_s is required without an `envelope`");
            }
            let mut built = Built {
                state: s.state.clone(),
                start,
                duration: s.duration_s.unwrap_or(0.0),
                ease: s.ease,
                hold: None,
                points: Vec::new(),
                lengths: Vec::new(),
                samples: Vec::new(),
                ramp: None,
            };
            if let Some(a) = &s.at {
                ensure!(
                    s.points.is_empty() && s.from.is_none() && s.to.is_none() && s.spiral.is_none(),
                    "segment {i}: `at` holds; no path fields"
                );
                ensure!(s.duration_s.is_some(), "segment {i}: a hold needs duration_s");
                let a = anchor(a)?;
                built.hold = Some((Vec3::from(a.position), a.yaw_deg.to_radians()));
            } else {
                let mut pts: Vec<Vec3> = Vec::new();
                match s.from.as_deref() {
                    Some("@prev") => pts.push(prev_end.with_context(|| format!("segment {i}: `@prev` needs a previous segment"))?),
                    Some(a) => pts.push(Vec3::from(anchor(a)?.position)),
                    None => {}
                }
                if let Some(sp) = &s.spiral {
                    let p0 = match pts.last() {
                        Some(p) => *p,
                        None => prev_end.with_context(|| format!("segment {i}: a spiral starts where the previous segment ends"))?,
                    };
                    if pts.is_empty() {
                        pts.push(p0);
                    }
                    let env = desc.envelope.as_ref();
                    pts.extend(spiral_points(sp, p0, env).with_context(|| format!("segment {i}"))?);
                }
                // Waypoints after the start, and the final anchor (with its approach point).
                let mut way: Vec<(Vec3, Option<Vec3>)> = s.points.iter().map(|p| (Vec3::from(*p), None)).collect();
                let mut anchor_end = None;
                if let Some(a) = &s.to {
                    let a = anchor(a)?;
                    let p = Vec3::from(a.position);
                    if let Some(d) = s.approach_m {
                        let yaw = a.yaw_deg.to_radians();
                        let facing = Vec3::new(yaw.sin(), 0.0, yaw.cos());
                        let slope = desc.envelope.as_ref().map_or(12.0, |e| e.approach_deg);
                        way.push((p - facing * d + Vec3::Y * d * slope.to_radians().tan(), Some(facing)));
                    }
                    anchor_end = Some(p);
                }
                // With an envelope, a path that continues from the previous segment is planned:
                // turn-straight-turn arcs between waypoints at the turn radius the speed and
                // bank limit allow, each waypoint crossed along the line from its neighbours.
                let plan = desc.envelope.is_some() && s.from.as_deref() == Some("@prev") && s.spiral.is_none();
                match (plan, pts.last().copied(), segments.last()) {
                    (true, Some(start), Some(prev)) => {
                        let env = desc.envelope.as_ref().unwrap();
                        let prev: &Built = prev;
                        let mut heading = match prev.hold {
                            Some((_, y)) => Vec3::new(y.sin(), 0.0, y.cos()),
                            None => {
                                let k = prev.points.len();
                                prev.points[k - 1] - prev.points[k - 2]
                            }
                        };
                        // Turn radius for the speed while settling from the previous state's
                        // speed to this one's (the first arc is flown during that change).
                        let own = env.speed_m_s.get(&s.state).copied();
                        let before = env.speed_m_s.get(&prev.state).copied();
                        let v = match (own, before) {
                            (Some(a), Some(b)) => a.max(0.5 * (a + b)),
                            (a, b) => a.or(b).unwrap_or(10.0),
                        };
                        let radius = v * v / (9.81 * (desc.max_bank_deg * 0.8).to_radians().tan());
                        let mut from = start;
                        for k in 0..way.len() {
                            let (w, fixed) = way[k];
                            let next = way.get(k + 1).map(|n| n.0).or(anchor_end);
                            let h = fixed.unwrap_or_else(|| match next {
                                Some(n) => (n - from).with_y(0.0),
                                None => (w - from).with_y(0.0),
                            });
                            pts.extend(dubins(from, heading, w, h, radius));
                            pts.push(w);
                            from = w;
                            heading = h;
                        }
                    }
                    _ => pts.extend(way.iter().map(|w| w.0)),
                }
                if let Some(p) = anchor_end {
                    pts.push(p);
                }
                if plan {
                    // Even spacing keeps the spline through arcs and straights free of overshoot.
                    pts = densify(&pts, 20.0);
                }
                ensure!(
                    pts.len() >= 2,
                    "segment {i} (`{}`): a path needs at least two points (from/points/to)",
                    s.state
                );
                built.points = pts;
            }
            prev_end = Some(match built.hold {
                Some((p, _)) => p,
                None => *built.points.last().unwrap(),
            });
            start += built.duration;
            segments.push(built);
        }
        // Path ends extend into the neighbouring segments so tangents are continuous across them.
        let n = segments.len();
        let ends: Vec<(Vec3, Vec3)> = segments
            .iter()
            .map(|b| match b.hold {
                Some((p, _)) => (p, p),
                None => (b.points[0], *b.points.last().unwrap()),
            })
            .collect();
        for i in 0..n {
            let next = (i + 1) % n;
            let gap = ends[i].1.distance(ends[next].0);
            ensure!(
                gap < 0.5,
                "segment {i} ends {gap:.2} m from where segment {next} starts (the routine must be continuous and loop)"
            );
        }
        for i in 0..n {
            if segments[i].hold.is_some() {
                continue;
            }
            let prev = &segments[(i + n - 1) % n];
            let next = &segments[(i + 1) % n];
            let before = match prev.hold {
                Some(_) => None,
                None => prev.points.iter().rev().nth(1).copied(),
            };
            let after = match next.hold {
                Some(_) => None,
                None => next.points.get(1).copied(),
            };
            let b = &mut segments[i];
            let pts = &b.points;
            let k = pts.len();
            let first = before.unwrap_or(pts[0] * 2.0 - pts[1]);
            let last = after.unwrap_or(pts[k - 1] * 2.0 - pts[k - 2]);
            let at = |j: isize| -> Vec3 {
                if j < 0 {
                    first
                } else if j as usize >= k {
                    last
                } else {
                    pts[j as usize]
                }
            };
            let mut samples = Vec::with_capacity((k - 1) * DENSE + 1);
            for j in 0..k - 1 {
                let j = j as isize;
                for d in 0..DENSE {
                    samples.push(catmull(
                        [at(j - 1), at(j), at(j + 1), at(j + 2)],
                        d as f32 / DENSE as f32,
                    ));
                }
            }
            samples.push(pts[k - 1]);
            let mut lengths = vec![0.0f32];
            for w in samples.windows(2) {
                lengths.push(lengths.last().unwrap() + w[0].distance(w[1]));
            }
            b.samples = samples;
            b.lengths = lengths;
        }
        // Envelope timing: speed ramps from the previous end speed to this state's speed (0
        // next to a hold); duration = 2 L / (v0 + v1).
        if let Some(env) = &desc.envelope {
            let end_speed = |k: usize| -> Result<f32> {
                let b = &segments[k];
                if b.hold.is_some() || segments[(k + 1) % n].hold.is_some() {
                    return Ok(0.0);
                }
                env.speed_m_s.get(&b.state).copied().with_context(|| format!("envelope has no speed for state `{}`", b.state))
            };
            let ends: Vec<f32> = (0..n).map(end_speed).collect::<Result<_>>()?;
            for i in 0..n {
                if segments[i].hold.is_some() || desc.segments[i].duration_s.is_some() {
                    continue;
                }
                let v0 = ends[(i + n - 1) % n];
                let v1 = ends[i];
                let len = *segments[i].lengths.last().unwrap();
                ensure!(v0 + v1 > 0.1, "segment {i} (`{}`): starts and ends at rest; give it a speed or a duration", segments[i].state);
                // A landing keeps its speed until the final approach, then slows to the perch;
                // otherwise the speed changes over the first few seconds (or the whole segment
                // if it starts from rest) and is then held.
                let own = env.speed_m_s.get(&segments[i].state).copied().unwrap_or(v1.max(v0));
                let ramp = if v0 < 0.1 {
                    // From rest (take-off): accelerate over the whole segment.
                    Ramp { v0, vm: v1, v1, a: len, b: 0.0 }
                } else if v1 < 0.1 {
                    // Into a hold (landing): settle to the state's speed, fly the approach at
                    // it, slow to the perch over the final approach.
                    let b = desc.segments[i].approach_m.map_or(len * 0.5, |d| d * 1.2);
                    Ramp { v0, vm: own, v1, a: 0.5 * (v0 + own) * env.change_s, b }
                } else {
                    Ramp { v0, vm: v1, v1, a: 0.5 * (v0 + v1) * env.change_s, b: 0.0 }
                };
                segments[i].duration = ramp.duration(len);
                segments[i].ramp = Some(ramp);
            }
        }
        let mut start = 0.0;
        for (i, b) in segments.iter_mut().enumerate() {
            b.start = start;
            for pa in &desc.segments[i].perch_actions {
                ensure!(!pa.clip.trim().is_empty(), "segment {i}: perch_actions clip must be non-empty");
                ensure!(pa.start_s.is_finite() && pa.start_s >= 0.0, "segment {i}: perch_actions start_s must be non-negative");
                ensure!(pa.fade_in_s.is_finite() && pa.fade_in_s >= 0.0, "segment {i}: perch_actions fade_in_s must be non-negative");
                ensure!(pa.fade_out_s.is_finite() && pa.fade_out_s >= 0.0, "segment {i}: perch_actions fade_out_s must be non-negative");
                ensure!(pa.speed.is_finite() && pa.speed > 0.0, "segment {i}: perch_actions speed must be positive");
            }
            start += b.duration;
        }
        Ok(Self {
            desc,
            segments,
            period: start,
        })
    }

    /// Loop length (seconds).
    pub fn period(&self) -> f32 {
        self.period
    }

    /// `(segment index, local time)` at world time `t`.
    fn locate(&self, t: f32) -> (usize, f32) {
        let t = (t + self.desc.start_s).rem_euclid(self.period);
        let i = self
            .segments
            .iter()
            .position(|s| t < s.start + s.duration)
            .unwrap_or(self.segments.len() - 1);
        (i, t - self.segments[i].start)
    }

    fn position(&self, t: f32) -> Vec3 {
        let (i, lt) = self.locate(t);
        let s = &self.segments[i];
        if let Some((p, _)) = s.hold {
            return p;
        }
        let total = *s.lengths.last().unwrap();
        let target = match s.ramp {
            Some(r) => r.distance(lt.clamp(0.0, s.duration), total),
            None => s.ease.apply(lt / s.duration) * total,
        };
        let j = s
            .lengths
            .partition_point(|&l| l < target)
            .clamp(1, s.lengths.len() - 1);
        let (l0, l1) = (s.lengths[j - 1], s.lengths[j]);
        let w = if l1 > l0 {
            (target - l0) / (l1 - l0)
        } else {
            0.0
        };
        s.samples[j - 1].lerp(s.samples[j], w)
    }

    /// Nearest hold's yaw (radians) before `t`, for facing while (nearly) stationary.
    fn hold_yaw(&self, t: f32) -> f32 {
        let (i, _) = self.locate(t);
        let n = self.segments.len();
        (0..n)
            .map(|k| &self.segments[(i + n - k) % n])
            .find_map(|s| s.hold.map(|h| h.1))
            .unwrap_or(0.0)
    }

    /// World pose at world time `t`.
    pub fn sample(&self, t: f32) -> RoutinePose {
        let h = 1.0 / 30.0;
        let (p0, p, p1) = (self.position(t - h), self.position(t), self.position(t + h));
        let v = (p1 - p0) / (2.0 * h);
        let a = (p1 - 2.0 * p + p0) / (h * h);
        let speed = v.length();
        let w = smoothstep(0.5, 4.0, speed);
        let vel_yaw = v.x.atan2(v.z);
        let hold_yaw = self.hold_yaw(t);
        let mut dy = (vel_yaw - hold_yaw).rem_euclid(std::f32::consts::TAU);
        if dy > std::f32::consts::PI {
            dy -= std::f32::consts::TAU;
        }
        let yaw = hold_yaw + dy * w;
        let max_pitch = self.desc.max_pitch_deg.to_radians();
        let pitch = (v.y / speed.max(1e-3))
            .clamp(-1.0, 1.0)
            .asin()
            .clamp(-max_pitch, max_pitch)
            * w;
        // Coordinated turn: bank toward the centre of curvature, tan(bank) = a_lateral / g.
        let fwd = if speed > 1e-3 { v / speed } else { Vec3::Z };
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let lateral = a.dot(right);
        let max_bank = self.desc.max_bank_deg.to_radians();
        let bank = (lateral / 9.81).atan().clamp(-max_bank, max_bank) * self.desc.bank_gain * w;
        let (i, lt) = self.locate(t);
        let s = &self.segments[i];
        RoutinePose {
            position: p,
            yaw,
            pitch,
            bank: bank.clamp(-max_bank, max_bank),
            speed,
            segment: i,
            state: s.state.clone(),
            state_time: lt,
            state_u: lt / s.duration,
        }
    }

    /// Start time (within the loop) and duration of every segment, for timelines and UIs.
    pub fn timeline(&self) -> Vec<(String, f32, f32)> {
        self.segments
            .iter()
            .map(|s| (s.state.clone(), s.start, s.duration))
            .collect()
    }

    /// Authored support target for a perched hold, if supplied.
    pub fn perch_support_at(&self, segment: usize) -> Option<Vec3> {
        let segment = self.desc.segments.get(segment)?;
        if segment.state != "perch" {
            return None;
        }
        self.desc.anchors.get(segment.at.as_ref()?)?.support_at_m.map(Vec3::from)
    }

    /// Scheduled perch actions in loop time: `(segment_start_s, segment_duration_s, action)`.
    pub fn perch_actions(&self) -> Vec<(f32, f32, &PerchActionRef)> {
        let mut out = Vec::new();
        for (seg, desc) in self.segments.iter().zip(&self.desc.segments) {
            for pa in &desc.perch_actions {
                out.push((seg.start, seg.duration, pa));
            }
        }
        out
    }
}

impl Routine {
    /// Every place (sampled at 10 Hz) where the path is steeper, faster or turns harder than
    /// the envelope allows. Empty without an envelope. Take-off and landing may be steeper
    /// (their states are near the perch, where wings, not the path, carry the motion).
    pub fn check(&self) -> Vec<EnvelopeIssue> {
        let Some(env) = &self.desc.envelope else { return Vec::new() };
        let mut out: Vec<EnvelopeIssue> = Vec::new();
        let mut t = 0.0;
        while t < self.period {
            let (i, _) = self.locate(t);
            let s = &self.segments[i];
            if s.hold.is_none() {
                let h = 0.05;
                let (p0, p, p1) = (self.position(t - h), self.position(t), self.position(t + h));
                let v = (p1 - p0) / (2.0 * h);
                let speed = v.length();
                let mut what = Vec::new();
                if speed > 2.0 {
                    let angle = (v.y / speed).asin().to_degrees();
                    let near_perch = s.state == "takeoff" || s.state == "land";
                    let slack = if near_perch { 15.0 } else { 2.0 };
                    let max_lat = 9.81 * env.load_g.get(&s.state).copied().unwrap_or(if near_perch { env.max_load_g * 2.0 } else { env.max_load_g });
                    if angle > env.max_climb_deg + slack {
                        what.push(format!("climb {angle:.0} deg > {:.0}", env.max_climb_deg));
                    }
                    if -angle > env.max_dive_deg + slack {
                        what.push(format!("dive {:.0} deg > {:.0}", -angle, env.max_dive_deg));
                    }
                    let a = (p1 - 2.0 * p + p0) / (h * h);
                    let lat = (a - v * (a.dot(v) / (speed * speed))).length();
                    if lat > max_lat * 1.1 {
                        what.push(format!("turn {:.1} g > {:.1}", lat / 9.81, max_lat / 9.81));
                    }
                }
                let top = env.speed_m_s.values().fold(0.0f32, |a, b| a.max(*b));
                let lim = env.speed_m_s.get(&s.state).copied().unwrap_or(top).max(self.ramp_peak(i));
                if speed > lim * (1.0 + env.speed_tolerance) {
                    what.push(format!("speed {speed:.0} m/s > {lim:.0}"));
                }
                if !what.is_empty() && out.last().is_none_or(|l| l.segment != i || t - l.time_s > 1.0) {
                    out.push(EnvelopeIssue { segment: i, state: s.state.clone(), time_s: t, what: what.join(", ") });
                }
            }
            t += 0.1;
        }
        out
    }

    fn ramp_peak(&self, i: usize) -> f32 {
        self.segments[i].ramp.map_or(0.0, |r| r.v0.max(r.vm).max(r.v1))
    }
}

/// Insert points on straight spans longer than `step` (metres).
fn densify(pts: &[Vec3], step: f32) -> Vec<Vec3> {
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        let d = w[0].distance(w[1]);
        // Spans near the arc spacing stay as they are (splitting them would put corners in arcs).
        let n = if d > 1.5 * step { (d / step).ceil() as usize } else { 1 };
        for k in 1..=n {
            out.push(w[0].lerp(w[1], k as f32 / n as f32));
        }
    }
    out
}

/// Shortest turn-straight-turn path (Dubins CSC) in the horizontal plane from `p0` flying
/// `h0` to `p1` flying `h1` at turn radius `r`; height changes linearly with distance. Returns
/// the inner points (not `p0`, not `p1`), about every 10 degrees on the arcs.
fn dubins(p0: Vec3, h0: Vec3, p1: Vec3, h1: Vec3, r: f32) -> Vec<Vec3> {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let v2 = |p: Vec3| glam::Vec2::new(p.x, p.z);
    let (a, b) = (v2(p0), v2(p1));
    let (f0, f1) = (v2(h0).normalize_or(glam::Vec2::X), v2(h1).normalize_or(glam::Vec2::X));
    let (phi0, phi1) = (f0.y.atan2(f0.x), f1.y.atan2(f1.x));
    let dir = |phi: f32| glam::Vec2::new(phi.cos(), phi.sin());
    // Centre of a counter-clockwise (+1) or clockwise (-1) circle through p heading phi.
    let centre = |p: glam::Vec2, phi: f32, s: f32| p + dir(phi + s * FRAC_PI_2) * r;
    // (total length, s0, centre0, straight start, straight end, s1, centre1, phi of straight)
    let mut best: Option<(f32, f32, glam::Vec2, glam::Vec2, glam::Vec2, f32, glam::Vec2, f32)> = None;
    for (s0, s1) in [(1.0f32, 1.0f32), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)] {
        let (c0, c1) = (centre(a, phi0, s0), centre(b, phi1, s1));
        let d = c1 - c0;
        let dl = d.length();
        let phid = d.y.atan2(d.x);
        let phi = if s0 == s1 {
            phid
        } else {
            if dl < 2.0 * r {
                continue;
            }
            let k = (dl * dl - 4.0 * r * r).sqrt();
            phid + s0 * (2.0 * r).atan2(k)
        };
        // Point on a circle (centre c, direction s) where the heading is phi.
        let touch = |c: glam::Vec2, s: f32| c + dir(phi - s * FRAC_PI_2) * r;
        let (t0, t1) = (touch(c0, s0), touch(c1, s1));
        let arc = |from: f32, to: f32, s: f32| (s * (to - from)).rem_euclid(TAU);
        let len = r * (arc(phi0, phi, s0) + arc(phi, phi1, s1)) + t0.distance(t1);
        if best.is_none_or(|b| len < b.0) {
            best = Some((len, s0, c0, t0, t1, s1, c1, phi));
        }
    }
    let Some((len, s0, c0, t0, t1, s1, c1, phi)) = best else { return Vec::new() };
    let mut out: Vec<(glam::Vec2, f32)> = Vec::new();
    let mut walked = 0.0;
    let arc_pts = |c: glam::Vec2, s: f32, from: f32, to: f32, walked: &mut f32, out: &mut Vec<(glam::Vec2, f32)>| {
        let sweep = (s * (to - from)).rem_euclid(TAU);
        let n = (sweep / 10f32.to_radians()).ceil() as usize;
        for k in 1..=n {
            let h = from + s * sweep * k as f32 / n as f32;
            out.push((c + dir(h - s * FRAC_PI_2) * r, *walked + r * sweep * k as f32 / n as f32));
        }
        *walked += r * sweep;
    };
    arc_pts(c0, s0, phi0, phi, &mut walked, &mut out);
    // The straight, sampled at the arc spacing so the spline through all points stays even.
    let step = r * 10f32.to_radians();
    let straight = t0.distance(t1);
    let n = (straight / step).ceil().max(1.0) as usize;
    for k in 1..n {
        out.push((t0.lerp(t1, k as f32 / n as f32), walked + straight * k as f32 / n as f32));
    }
    walked += straight;
    arc_pts(c1, s1, phi, phi1, &mut walked, &mut out);
    out.pop(); // `p1` itself
    out.into_iter()
        .filter(|(q, _)| q.distance(a) > 1.0 && q.distance(b) > 1.0)
        .map(|(q, w)| Vec3::new(q.x, p0.y + (p1.y - p0.y) * (w / len.max(1e-3)), q.y))
        .collect()
}

/// Share of a spiral at each end over which the path angle ramps from level to its steepest
/// (a flier pitches over into a climb or dive; it cannot change pitch instantly).
const SPIRAL_RAMP: f32 = 0.2;

/// Height fraction along a spiral: slope ramps linearly over [`SPIRAL_RAMP`] at both ends.
fn pitch_profile(u: f32) -> f32 {
    let f = SPIRAL_RAMP;
    let k = 1.0 / (1.0 - f);
    if u < f {
        k * u * u / (2.0 * f)
    } else if u > 1.0 - f {
        1.0 - k * (1.0 - u) * (1.0 - u) / (2.0 * f)
    } else {
        k * (u - f / 2.0)
    }
}

fn spiral_points(sp: &Spiral, p0: Vec3, env: Option<&Envelope>) -> Result<Vec<Vec3>> {
    let c = Vec3::new(sp.center[0], p0.y, sp.center[1]);
    let r = (p0 - c).length();
    ensure!(r > 1.0, "spiral centre is on the start point");
    let dy = sp.to_y - p0.y;
    let turns = match sp.turns {
        Some(t) => t,
        None => {
            let lim = sp.angle_deg.or(env.map(|e| if dy >= 0.0 { e.max_climb_deg } else { e.max_dive_deg })).context("spiral needs `turns`, `angle_deg` or an envelope")?;
            // The steepest part (between the pitch ramps) stays a little under the limit.
            let per_turn = std::f32::consts::TAU * r * (lim * 0.92).to_radians().tan() * (1.0 - SPIRAL_RAMP);
            (dy.abs() / per_turn).max(0.25)
        }
    };
    let a0 = (p0.z - c.z).atan2(p0.x - c.x);
    let sign = if sp.clockwise { -1.0 } else { 1.0 };
    let turns = match sp.exit_yaw_deg {
        None => turns,
        Some(y) => {
            // Tangent of the circle at angle a is sign * (-sin a, cos a) in (x, z); heading yaw y
            // is (sin y, cos y): a = -y counter-clockwise, pi - y clockwise.
            let y = y.to_radians();
            let a_exit = if sp.clockwise { std::f32::consts::PI - y } else { -y };
            let need = (sign * (a_exit - a0)).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            need + (turns - need).max(0.0).ceil()
        }
    };
    let steps = ((turns * 36.0).ceil() as usize).max(3);
    Ok((1..=steps)
        .map(|k| {
            let u = k as f32 / steps as f32;
            let a = a0 + sign * u * turns * std::f32::consts::TAU;
            Vec3::new(c.x + r * a.cos(), p0.y + dy * pitch_profile(u), c.z + r * a.sin())
        })
        .collect())
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Reject a routine file whose JSON is not an object with the routine schema (quick check for
/// loaders that accept several file kinds).
pub fn is_routine(v: &serde_json::Value) -> bool {
    v.get("schema").and_then(|s| s.as_str()) == Some(ROUTINE_SCHEMA)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Routine {
        Routine::from_json(
            serde_json::json!({
                "schema": "agf-routine/0.1",
                "anchors": {"roof": {"position": [0, 30, 0], "yaw_deg": 90}},
                "segments": [
                    {"state": "perch", "duration_s": 15, "at": "roof"},
                    {"state": "takeoff", "duration_s": 5, "from": "roof", "points": [[40, 60, 0]], "ease": "in"},
                    {"state": "circle", "duration_s": 20, "points": [[40, 60, 0], [100, 80, 60], [40, 90, 120], [-20, 80, 60], [40, 60, 0]]},
                    {"state": "land", "duration_s": 6, "points": [[40, 60, 0]], "to": "roof", "ease": "out"}
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn loops_with_states_and_continuous_position() {
        let r = demo();
        assert_eq!(r.period(), 46.0);
        assert_eq!(r.sample(3.0).state, "perch");
        assert_eq!(r.sample(16.0).state, "takeoff");
        assert_eq!(r.sample(30.0).state, "circle");
        assert_eq!(r.sample(44.0).state, "land");
        assert_eq!(r.sample(3.0 + 46.0).position, r.sample(3.0).position);
        // Perched: at the anchor, facing its yaw, level.
        let p = r.sample(5.0);
        assert!(p.position.distance(Vec3::new(0.0, 30.0, 0.0)) < 1e-4);
        assert!((p.yaw - 90f32.to_radians()).abs() < 1e-4 && p.pitch == 0.0 && p.bank == 0.0);
        // No jumps anywhere in the loop (a 30 fps step moves less than 2 m).
        let mut t = 0.0;
        while t < 46.0 {
            let d = r
                .sample(t)
                .position
                .distance(r.sample(t + 1.0 / 30.0).position);
            assert!(d < 2.0, "jump of {d} m at t = {t}");
            t += 1.0 / 30.0;
        }
    }

    #[test]
    fn banks_into_turns_and_faces_travel() {
        let r = demo();
        let p = r.sample(28.0);
        assert!(p.speed > 5.0);
        assert!(p.bank.abs() > 0.05, "no bank in the circle: {}", p.bank);
        let f = p.transform(Vec3::Z).transform_vector3(Vec3::Z);
        let v = r.sample(28.0 + 0.05).position - r.sample(28.0 - 0.05).position;
        assert!(
            f.normalize().dot(v.normalize()) > 0.8,
            "model forward does not follow the path"
        );
        // Right wing (model -X when facing +Z) dips in a right turn and rises in a left one.
        let right_wing = p.transform(Vec3::Z).transform_vector3(-Vec3::X);
        assert_eq!(right_wing.y < 0.0, p.bank > 0.0);
    }

    #[test]
    fn rejects_gaps_and_unknown_anchors() {
        let bad = serde_json::json!({
            "schema": "agf-routine/0.1",
            "anchors": {"roof": {"position": [0, 30, 0]}},
            "segments": [
                {"state": "perch", "duration_s": 15, "at": "roof"},
                {"state": "fly", "duration_s": 5, "points": [[10, 30, 0], [0, 30, 0]]}
            ]
        });
        assert!(
            Routine::from_json(bad.to_string().as_bytes())
                .unwrap_err()
                .to_string()
                .contains("ends")
        );
        let bad = serde_json::json!({"schema": "agf-routine/0.1", "segments": [{"state": "perch", "duration_s": 1, "at": "nowhere"}]});
        assert!(Routine::from_json(bad.to_string().as_bytes()).is_err());
    }

    fn enveloped() -> Routine {
        Routine::from_json(
            serde_json::json!({
                "schema": "agf-routine/0.1",
                "anchors": {"roof": {"position": [0, 30, 0], "yaw_deg": 90}},
                "envelope": {"speed_m_s": {"takeoff": 12, "climb": 24, "glide": 28, "dive": 40, "land": 14}, "max_climb_deg": 30, "max_dive_deg": 45, "load_g": {"dive": 2.5}},
                "segments": [
                    {"state": "perch", "duration_s": 10, "at": "roof"},
                    {"state": "takeoff", "from": "roof", "points": [[40, 40, 0]]},
                    {"state": "climb", "spiral": {"center": [40, 200], "to_y": 600}},
                    {"state": "glide", "spiral": {"center": [40, 200], "to_y": 600, "turns": 1.0}},
                    {"state": "dive", "spiral": {"center": [40, 200], "to_y": 80, "clockwise": false}},
                    {"state": "land", "from": "@prev", "to": "roof", "approach_m": 120}
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn envelope_times_segments_with_continuous_speed_and_spirals_stay_in_the_envelope() {
        let r = enveloped();
        let issues = r.check();
        assert!(issues.is_empty(), "{issues:?}");
        // Speed has no jumps anywhere (10 Hz finite differences, 4 m/s per step at most).
        let mut prev: Option<f32> = None;
        let mut t = 0.0;
        while t < r.period() {
            let v = r.sample(t).speed;
            if let Some(p) = prev {
                assert!((v - p).abs() < 4.0, "speed jump {p} -> {v} at {t}");
            }
            prev = Some(v);
            t += 0.1;
        }
        // The climb really climbs to the deck at no more than the limit, and the glide circles.
        let tl = r.timeline();
        let climb = tl.iter().find(|s| s.0 == "climb").unwrap();
        let end = r.sample(climb.1 + climb.2 - 0.01).position;
        assert!((end.y - 600.0).abs() < 2.0, "climb ends at {end}");
        let mid = r.sample(climb.1 + climb.2 * 0.5);
        assert!(mid.pitch.to_degrees() > 15.0 && mid.pitch.to_degrees() <= 30.5, "climb pitch {}", mid.pitch.to_degrees());
        assert!((mid.speed - 24.0).abs() < 1.5, "climb speed {}", mid.speed);
        // Touches down on the roof at rest.
        assert!(r.sample(r.period() - 0.02).speed < 1.0);
    }

    #[test]
    fn check_flags_a_routine_that_climbs_like_an_elevator() {
        let r = Routine::from_json(
            serde_json::json!({
                "schema": "agf-routine/0.1",
                "anchors": {"roof": {"position": [0, 30, 0]}},
                "envelope": {"speed_m_s": {"flap": 24, "land": 12}, "max_climb_deg": 30, "max_dive_deg": 45},
                "segments": [
                    {"state": "perch", "duration_s": 10, "at": "roof"},
                    {"state": "flap", "duration_s": 20, "from": "roof", "points": [[100, 1500, 0]]},
                    {"state": "land", "duration_s": 20, "points": [[100, 1500, 0]], "to": "roof"}
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let issues = r.check();
        assert!(issues.iter().any(|i| i.state == "flap" && i.what.contains("climb")), "{issues:?}");
        assert!(issues.iter().any(|i| i.what.contains("speed")), "{issues:?}");
    }

    /// The shipped castle demo routine stays inside its flight envelope, loops in about two
    /// and a half minutes, and keeps the time above the cloud deck short.
    #[test]
    fn castle_dragon_routine_flies_inside_its_envelope() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/worlds/castle-dragon-flightplan.routine.json");
        let r = Routine::from_json(&std::fs::read(path).unwrap()).unwrap();
        for (name, start, dur) in r.timeline() {
            let mid = r.sample(start + dur * 0.5);
            eprintln!("{name:8} start {start:6.1} dur {dur:5.1}  mid: y {:6.1} speed {:5.1} pitch {:5.1} bank {:5.1}", mid.position.y, mid.speed, mid.pitch.to_degrees(), mid.bank.to_degrees());
        }
        let issues = r.check();
        assert!(issues.is_empty(), "{issues:#?}");
        assert!(r.period() < 160.0, "loop {} s", r.period());
    }

    #[test]
    fn perch_actions_parse_and_validate() {
        let r = Routine::from_json(
            serde_json::json!({
                "schema": "agf-routine/0.1",
                "anchors": {"merlon": {"position": [0, 30, 0], "yaw_deg": 30}},
                "segments": [
                    {"state": "land", "duration_s": 3.0, "points": [[10, 40, -10]], "to": "merlon"},
                    {"state": "perch", "duration_s": 7.0, "at": "merlon",
                     "perch_actions": [{"clip": "head_scratch_r7", "start_s": 0.75}]},
                    {"state": "takeoff", "duration_s": 3.0, "from": "merlon", "points": [[10, 40, -10]]}
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let pa = r.perch_actions();
        assert_eq!(pa.len(), 1);
        assert_eq!(pa[0].0, 3.0);
        assert_eq!(pa[0].1, 7.0);
        assert_eq!(pa[0].2.clip, "head_scratch_r7");
        assert!((pa[0].2.start_s - 0.75).abs() < 1e-6);
        assert!((pa[0].2.speed - 1.0).abs() < 1e-6);
        // Invalid speed rejected.
        let bad = Routine::from_json(
            serde_json::json!({
                "schema": "agf-routine/0.1",
                "anchors": {"merlon": {"position": [0, 30, 0]}},
                "segments": [
                    {"state": "perch", "duration_s": 7.0, "at": "merlon",
                     "perch_actions": [{"clip": "head_scratch_r7", "start_s": 0.75, "speed": 0.0}]}
                ]
            })
            .to_string()
            .as_bytes(),
        );
        assert!(bad.is_err());
    }
}
