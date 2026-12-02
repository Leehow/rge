//! Look-at (ADR-026): head and neck (and a little spine) turn toward a target, with yaw/pitch
//! limits and critically damped smoothing, layered over any other pose driver. General: the
//! chain comes from the skeleton map (spine tail, neck, head), the target is a closure giving a
//! rig-space point per time (a moving actor mapped through the inverse actor transform), so
//! actor scale does not matter.
//!
//! Smoothing is stepped at a fixed tick from t = 0 (re-simulated when time goes back), so the
//! result depends only on the time.
use crate::animation::{Pose, PoseDriver, Rig};
use crate::skeleton::Resolved;
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LookAtParams {
    pub max_yaw_deg: f32,
    pub max_pitch_up_deg: f32,
    pub max_pitch_down_deg: f32,
    /// Share of the turn taken by the upper spine, neck chain and head (normalised).
    pub weights: [f32; 3],
    /// Smoothing time constant (seconds, critically damped).
    pub smooth_s: f32,
    /// Beyond this yaw the target is "out of view": ease back to straight ahead.
    pub give_up_yaw_deg: f32,
    /// Pitch toward targets far above or below fades out between `give_up_pitch_deg - 20`
    /// and this angle (a person does not crane the neck to the zenith; they would look with
    /// the eyes or step back), instead of holding the limit.
    pub give_up_pitch_deg: f32,
    pub tick_hz: f32,
    /// Overall look-at blend weight in `[0, 1]` (default `1.0`; `0.0` = disabled / zero diff).
    pub weight: f32,
}
impl Default for LookAtParams {
    fn default() -> Self {
        Self {
            max_yaw_deg: 70.0,
            max_pitch_up_deg: 25.0,
            max_pitch_down_deg: 25.0,
            weights: [0.15, 0.35, 0.5],
            smooth_s: 0.35,
            give_up_yaw_deg: 120.0,
            give_up_pitch_deg: 75.0,
            tick_hz: 60.0,
            weight: 1.0,
        }
    }
}

impl LookAtParams {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.max_yaw_deg > 0.0 && self.max_yaw_deg <= 180.0,
            "look_at.max_yaw_deg must be in (0, 180]"
        );
        anyhow::ensure!(
            self.max_pitch_up_deg > 0.0 && self.max_pitch_up_deg <= 180.0,
            "look_at.max_pitch_up_deg must be in (0, 180]"
        );
        anyhow::ensure!(
            self.max_pitch_down_deg > 0.0 && self.max_pitch_down_deg <= 180.0,
            "look_at.max_pitch_down_deg must be in (0, 180]"
        );
        anyhow::ensure!(
            self.weights.iter().all(|w| w.is_finite() && *w >= 0.0),
            "look_at.weights must be finite and >= 0"
        );
        anyhow::ensure!(
            self.smooth_s.is_finite() && self.smooth_s >= 0.0,
            "look_at.smooth_s must be finite and >= 0"
        );
        anyhow::ensure!(
            (self.max_yaw_deg..=180.0).contains(&self.give_up_yaw_deg),
            "look_at.give_up_yaw_deg must be at least its yaw clamp(s) and at most 180"
        );
        anyhow::ensure!(
            (self.max_pitch_up_deg.max(self.max_pitch_down_deg)..=180.0).contains(&self.give_up_pitch_deg),
            "look_at.give_up_pitch_deg must be at least its pitch clamp(s) and at most 180"
        );
        anyhow::ensure!(
            self.tick_hz > 0.0 && self.tick_hz <= 240.0,
            "look_at.tick_hz must be in (0, 240]"
        );
        anyhow::ensure!(
            self.weight.is_finite() && (0.0..=1.0).contains(&self.weight),
            "look_at.weight must be in 0..=1"
        );
        Ok(())
    }
}

/// Target point (rig space) at a time; `None` = nothing to look at.
pub type Target = Arc<dyn Fn(f32) -> Option<Vec3> + Send + Sync>;

#[derive(Default)]
struct State {
    tick: u64,
    angle: [f32; 2],
    rate: [f32; 2],
    prev: [f32; 2],
}

pub struct LookAt {
    pub params: LookAtParams,
    inner: Option<Arc<dyn PoseDriver>>,
    map: Resolved,
    target: Mutex<Option<Target>>,
    /// Rest facing and eye position (rig space) and the rig for the reference pose.
    rest_eye: Vec3,
    state: Mutex<State>,
    rig: Rig,
}
impl std::fmt::Debug for LookAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LookAt").field("params", &self.params).finish_non_exhaustive()
    }
}

fn basis(m: &glam::Mat4) -> Quat {
    let m = Mat3::from_mat4(*m);
    let x = m.x_axis.normalize_or_zero();
    let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
    Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y)))
}

/// Pitch response (radians): smooth saturation toward the limit (`lim * tanh(x / lim)`, so the
/// neck never sits pinned at the stop), faded out beyond `give_up_pitch_deg`.
fn soft_pitch(p: &LookAtParams, pitch: f32) -> f32 {
    let deg = if pitch >= 0.0 { p.max_pitch_up_deg } else { p.max_pitch_down_deg };
    let lim = deg.to_radians();
    if lim <= 0.0 {
        return 0.0;
    }
    let give = p.give_up_pitch_deg.to_radians();
    let u = ((pitch.abs() - (give - 20f32.to_radians())) / 20f32.to_radians()).clamp(0.0, 1.0);
    let fade = 1.0 - u * u * (3.0 - 2.0 * u);
    lim * (pitch / lim).tanh() * fade
}

impl LookAt {
    pub fn new(rig: &Rig, map: Resolved, params: LookAtParams, inner: Option<Arc<dyn PoseDriver>>) -> anyhow::Result<Self> {
        params.validate()?;
        let head = map.head.or(map.neck.last().copied()).ok_or_else(|| anyhow::anyhow!("look-at needs a head or neck in the skeleton map"))?;
        let mut plain = rig.clone();
        plain.driver = None;
        let rest_eye = rig.world(&rig.rest_pose())[head].w_axis.truncate();
        Ok(Self { params, inner, map, target: Mutex::new(None), rest_eye, state: Mutex::new(State::default()), rig: plain })
    }
    /// The body driver before the look-at layer, for independent animation sampling.
    pub fn animation_driver(&self) -> Option<Arc<dyn PoseDriver>> {
        self.inner.clone()
    }

    pub fn set_target(&self, target: Option<Target>) {
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = target;
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State::default();
    }

    /// Clamped `[yaw, pitch]` (radians) toward the target at `t`, relative to the rest facing
    /// from the rest eye (0 when there is no target or it is out of view).
    fn desired(&self, t: f32) -> [f32; 2] {
        let p = &self.params;
        let target = self.target.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(pt) = target.and_then(|f| f(t)) else { return [0.0; 2] };
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = up.cross(fwd).normalize();
        let d = pt - self.rest_eye;
        let flat = Vec3::new(d.dot(fwd), 0.0, d.dot(left));
        let yaw = flat.z.atan2(flat.x);
        if yaw.abs() > p.give_up_yaw_deg.to_radians() {
            return [0.0; 2];
        }
        let pitch = d.dot(up).atan2(flat.length().max(1e-6));
        [yaw.clamp(-p.max_yaw_deg.to_radians(), p.max_yaw_deg.to_radians()), soft_pitch(p, pitch)]
    }

    fn smoothed(&self, t: f32) -> [f32; 2] {
        let p = &self.params;
        let t = t.max(0.0);
        if p.smooth_s <= 0.0 {
            return self.desired(t);
        }
        let tick_hz = p.tick_hz;
        let target = (t * tick_hz).floor() as u64;
        let frac = t * tick_hz - target as f32;
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.tick > target.saturating_add(1) {
            *s = State::default();
        }
        let dt = 1.0 / tick_hz;
        let w = 1.0 / p.smooth_s;
        let e = (-w * dt).exp();
        let bounds = [
            (-p.max_yaw_deg.to_radians(), p.max_yaw_deg.to_radians()),
            (-p.max_pitch_down_deg.to_radians(), p.max_pitch_up_deg.to_radians()),
        ];
        while s.tick <= target {
            s.prev = s.angle;
            let goal = self.desired(if s.tick == 0 { 0.0 } else { s.tick as f32 * dt });
            for a in 0..2 {
                // Exact analytic critically damped spring over one fixed tick (unconditionally
                // stable, zero overshoot, bounded velocity and acceleration).
                let y0 = s.angle[a] - goal[a];
                let v0 = s.rate[a];
                // Once the decay underflows, the spring has settled to the goal. Avoid
                // 0 * infinity for tiny positive rates or smoothing times.
                let (y1, v1) = if e == 0.0 {
                    (0.0, 0.0)
                } else {
                    (
                        e * (y0 + (v0 + w * y0) * dt),
                        e * (v0 - w * (v0 + w * y0) * dt),
                    )
                };
                let mut next = goal[a] + y1;
                let mut rate = v1;
                let (lo, hi) = bounds[a];
                if next < lo {
                    next = lo;
                    if rate < 0.0 {
                        rate = 0.0;
                    }
                } else if next > hi {
                    next = hi;
                    if rate > 0.0 {
                        rate = 0.0;
                    }
                }
                s.angle[a] = next;
                s.rate[a] = rate;
            }
            s.tick += 1;
        }
        [s.prev[0] + (s.angle[0] - s.prev[0]) * frac, s.prev[1] + (s.angle[1] - s.prev[1]) * frac]
    }

    /// Smoothed, clamped, and weighted `[yaw, pitch]` angles (radians) applied at `seconds`.
    pub fn resolved_angles(&self, seconds: f32) -> [f32; 2] {
        let weight = self.params.weight.clamp(0.0, 1.0);
        if weight <= 0.0 {
            return [0.0; 2];
        }
        let [yaw, pitch] = self.smoothed(seconds);
        [yaw * weight, pitch * weight]
    }
}

impl PoseDriver for LookAt {
    fn drive(&self, rig: &Rig, seconds: f32, pose: &mut Pose) {
        if let Some(d) = &self.inner {
            d.drive(rig, seconds, pose);
        }
        let [yaw, pitch] = self.resolved_angles(seconds);
        if yaw == 0.0 && pitch == 0.0 {
            return;
        }
        let up = self.map.up;
        let left = up.cross(self.map.forward).normalize();
        let w = self.params.weights;
        let mut groups: Vec<(Vec<usize>, f32)> = Vec::new();
        if w[0] > 0.0
            && let Some(&chest) = self.map.spine.last()
        {
            groups.push((vec![chest], w[0]));
        }
        if w[1] > 0.0 && !self.map.neck.is_empty() {
            groups.push((self.map.neck.clone(), w[1]));
        }
        if w[2] > 0.0
            && let Some(h) = self.map.head
        {
            groups.push((vec![h], w[2]));
        }
        let total: f32 = groups.iter().map(|(_, gw)| *gw).sum();
        if total <= 1e-6 {
            return;
        }
        // World-space rotations about up (yaw) and the turned lateral axis (pitch, nose up is
        // a negative rotation about `left`), applied root-to-tip on the current pose. Tracking
        // `cum_yaw` keeps every joint's pitch in the same vertical plane so multi-joint chains
        // sum to the exact clamped `[yaw, pitch]` without coupled yaw overshoot.
        let mut cum_yaw = 0.0f32;
        for (joints, gw) in groups {
            let share = gw / total;
            let per = share / joints.len() as f32;
            for j in joints {
                let world = self.rig.world(pose);
                cum_yaw += yaw * per;
                let y = Quat::from_axis_angle(up, yaw * per);
                let lat = Quat::from_axis_angle(up, cum_yaw) * left;
                let q = Quat::from_axis_angle(lat, -pitch * per) * y;
                let r = basis(&world[j]);
                let p = &mut pose.0[j];
                p.r = (p.r * (r.inverse() * q * r)).normalize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_turns_toward_the_target_within_limits_and_smoothly() {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let la = LookAt::new(&rig, map.clone(), LookAtParams::default(), None).unwrap();
        let head = ids.head;
        let eye = rig.world(&rig.rest_pose())[head].w_axis.truncate();
        // Target 45 degrees to the left (+X) and level.
        la.set_target(Some(Arc::new(move |_| Some(eye + Vec3::new(1.0, 0.0, 1.0) * 5.0))));
        let facing = |t: f32| {
            let mut p = rig.rest_pose();
            la.drive(&rig, t, &mut p);
            let w = rig.world(&p);
            // Head forward (+Z at rest; the synthetic rest rotations are identity).
            let f = basis(&w[head]) * Vec3::Z;
            f.x.atan2(f.z).to_degrees()
        };
        let early = facing(0.05);
        let late = facing(3.0);
        assert!(early.abs() < late.abs(), "smoothing: {early} then {late}");
        assert!((late - 45.0).abs() < 3.0, "settles on the target: {late}");
        // Beyond the yaw limit the head stops at the limit; behind the actor it gives up.
        la.set_target(Some(Arc::new(move |_| Some(eye + Vec3::new(5.0, 0.0, -1.0)))));
        let lim = facing(4.0);
        assert!((lim - 70.0).abs() < 3.0, "limit: {lim}");
        la.set_target(Some(Arc::new(move |_| Some(eye + Vec3::new(0.2, 0.0, -5.0)))));
        assert!(facing(4.0).abs() < 1.0);
        // Pitch: a target well above (dragon on a roof) lifts the head but stays inside the
        // limit with margin; one nearly overhead lets the head come back down.
        let pitch_at = |deg: f32| {
            let d = (eye + Vec3::new(0.0, deg.to_radians().tan() * 10.0, 10.0)).clone();
            la.set_target(Some(Arc::new(move |_| Some(d))));
            let mut p = rig.rest_pose();
            la.drive(&rig, 4.0, &mut p);
            let f = basis(&rig.world(&p)[head]) * Vec3::Z;
            f.y.atan2(f.z).to_degrees()
        };
        let p30 = pitch_at(30.0);
        let p60 = pitch_at(60.0);
        let p85 = pitch_at(85.0);
        assert!(p30 > 10.0 && p30 < 25.0, "30 deg target: {p30}");
        assert!(p60 <= 25.0 + 0.5 && p60 > p30 * 0.5, "60 deg target: {p60}");
        assert!(p85.abs() < 3.0, "overhead target fades out: {p85}");
        // Deterministic in time regardless of evaluation order.
        let a = facing(2.0);
        let _ = facing(0.5);
        assert_eq!(a, facing(2.0));
    }

    #[test]
    fn look_at_head_neck_only_leaves_body_idle_untouched() {
        #[derive(Debug)]
        struct BodyIdle {
            pelvis: usize,
            chest: usize,
            wing: usize,
        }
        impl PoseDriver for BodyIdle {
            fn drive(&self, _rig: &Rig, seconds: f32, pose: &mut Pose) {
                let s = (seconds * 1.7).sin();
                pose.0[self.pelvis].r = Quat::from_rotation_y(0.12 * s);
                pose.0[self.chest].r = Quat::from_rotation_x(0.08 * s);
                pose.0[self.wing].r = Quat::from_rotation_z(0.25 * s);
            }
        }
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let chest = *map.spine.last().unwrap();
        let idle = Arc::new(BodyIdle { pelvis: ids.pelvis, chest, wing: ids.wing_l[0] });
        let params = LookAtParams {
            max_yaw_deg: 60.0,
            max_pitch_up_deg: 60.0,
            max_pitch_down_deg: 60.0,
            weights: [0.0, 0.35, 0.65],
            smooth_s: 0.25,
            give_up_yaw_deg: 120.0,
            give_up_pitch_deg: 110.0,
            tick_hz: 60.0,
            weight: 1.0,
        };
        let la = LookAt::new(&rig, map.clone(), params, Some(idle.clone() as Arc<dyn PoseDriver>)).unwrap();
        let eye = rig.world(&rig.rest_pose())[ids.head].w_axis.truncate();
        la.set_target(Some(Arc::new(move |_| Some(eye + Vec3::new(3.0, 2.0, 4.0)))));

        let mut base = rig.rest_pose();
        idle.drive(&rig, 2.0, &mut base);
        let mut with_look = rig.rest_pose();
        la.drive(&rig, 2.0, &mut with_look);

        let head_neck: Vec<usize> = map.neck.iter().copied().chain(map.head).collect();
        for (idx, (a, b)) in base.0.iter().zip(&with_look.0).enumerate() {
            if head_neck.contains(&idx) {
                assert_ne!(a.r, b.r, "joint {idx} in head/neck chain should turn");
            } else {
                assert_eq!(a, b, "non-head/neck joint {idx} must stay bit-identical to body idle");
            }
        }
    }

    #[test]
    fn look_at_weight_zero_is_bit_identical_zero_diff() {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let params = LookAtParams { weight: 0.0, ..LookAtParams::default() };
        let la = LookAt::new(&rig, map, params, None).unwrap();
        let eye = rig.world(&rig.rest_pose())[ids.head].w_axis.truncate();
        la.set_target(Some(Arc::new(move |_| Some(eye + Vec3::new(4.0, 2.0, 4.0)))));
        let rest = rig.rest_pose();
        let mut posed = rest.clone();
        la.drive(&rig, 2.5, &mut posed);
        assert_eq!(posed, rest, "weight=0 must produce zero diff");
    }

    #[test]
    fn look_at_clamp_and_bounded_angular_velocity_and_accel() {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let smooth_s = 0.35f32;
        let params = LookAtParams {
            max_yaw_deg: 60.0,
            max_pitch_up_deg: 60.0,
            max_pitch_down_deg: 60.0,
            weights: [0.0, 0.35, 0.65],
            smooth_s,
            give_up_yaw_deg: 120.0,
            give_up_pitch_deg: 110.0,
            tick_hz: 60.0,
            weight: 1.0,
        };
        let la = LookAt::new(&rig, map, params, None).unwrap();
        let eye = rig.world(&rig.rest_pose())[ids.head].w_axis.truncate();
        // Step target at t=0 (100 deg left, 80 deg up -> clamped to 60 deg), then reverse at t=2.0.
        la.set_target(Some(Arc::new(move |t| {
            let dir = if t < 2.0 {
                Vec3::new(10.0, 12.0, -1.8)
            } else {
                Vec3::new(-10.0, -12.0, -1.8)
            };
            Some(eye + dir)
        })));
        let dt = 1.0 / 60.0;
        let mut angles = Vec::new();
        for i in 0..=240 {
            let [y, p] = la.resolved_angles(i as f32 * dt);
            assert!(y.to_degrees().abs() <= 60.0 + 1e-3, "yaw clamp exceeded: {}", y.to_degrees());
            assert!(p.to_degrees().abs() <= 60.0 + 1e-3, "pitch clamp exceeded: {}", p.to_degrees());
            angles.push([y, p]);
        }
        // Max step is 2 * 60 deg = 120 deg (2.094 rad). Analytic critically damped bounds:
        // |v|_max <= (w / e) * delta, |a|_max <= w^2 * delta.
        let w = 1.0 / smooth_s;
        let max_delta = 120.0f32.to_radians();
        let vel_bound = (w / std::f32::consts::E) * max_delta * 1.15;
        let acc_bound = w * w * max_delta * 1.15;
        let mut max_vel = 0.0f32;
        let mut max_acc = 0.0f32;
        for i in 1..angles.len() {
            for a in 0..2 {
                let v = (angles[i][a] - angles[i - 1][a]).abs() / dt;
                max_vel = max_vel.max(v);
                if i >= 2 {
                    let v_prev = (angles[i - 1][a] - angles[i - 2][a]) / dt;
                    let v_cur = (angles[i][a] - angles[i - 1][a]) / dt;
                    max_acc = max_acc.max((v_cur - v_prev).abs() / dt);
                }
            }
        }
        assert!(max_vel > 0.1 && max_vel <= vel_bound, "angular velocity {max_vel} rad/s vs bound {vel_bound}");
        assert!(max_acc > 0.1 && max_acc <= acc_bound, "angular accel {max_acc} rad/s^2 vs bound {acc_bound}");
    }

    #[test]
    fn look_at_uses_authored_sub_hz_ticks() {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let params = LookAtParams { tick_hz: 0.5, ..Default::default() };
        let look = LookAt::new(&rig, map, params, None).unwrap();
        let eye = rig.world(&rig.rest_pose())[ids.head].w_axis.truncate();
        let ticks = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&ticks);
        look.set_target(Some(Arc::new(move |t| {
            seen.lock().unwrap().push(t);
            Some(eye + Vec3::new(4.0, 1.0, 8.0))
        })));
        for t in [0.0, 0.75, 1.99, 2.0] {
            assert!(look.resolved_angles(t).into_iter().all(f32::is_finite));
        }
        assert_eq!(*ticks.lock().unwrap(), [0.0, 2.0]);
    }

    #[test]
    fn look_at_deterministic_seek_across_order() {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let params = LookAtParams {
            max_yaw_deg: 60.0,
            max_pitch_up_deg: 60.0,
            max_pitch_down_deg: 60.0,
            weights: [0.0, 0.35, 0.65],
            smooth_s: 0.35,
            give_up_yaw_deg: 120.0,
            give_up_pitch_deg: 110.0,
            tick_hz: 60.0,
            weight: 1.0,
        };
        let eye = rig.world(&rig.rest_pose())[ids.head].w_axis.truncate();
        let sample = |order: [usize; 7]| {
            // Each order gets a fresh solver; adjacent fractional samples exercise reuse of the
            // interpolation pair, while longer backwards seeks exercise reset and replay.
            let la = LookAt::new(&rig, map.clone(), params.clone(), None).unwrap();
            la.set_target(Some(Arc::new(move |t| {
                let ang = (t * 0.6).sin() * 0.9;
                Some(eye + Vec3::new(ang.sin() * 10.0, (t * 0.4).cos() * 4.0, ang.cos() * 10.0))
            })));
            let times = [0.0, 0.5, 1.37, 1.375, 1.39, 2.5, 4.2];
            let mut bits = [[0; 2]; 7];
            for i in order {
                let angles = la.resolved_angles(times[i]);
                assert!(angles.into_iter().all(f32::is_finite));
                bits[i] = angles.map(f32::to_bits);
            }
            bits
        };
        let forward = sample([0, 1, 2, 3, 4, 5, 6]);
        assert_ne!(forward[1], forward[6], "the moving target must change the angles");
        assert_eq!(forward, sample([6, 5, 4, 3, 2, 1, 0]));
        assert_eq!(forward, sample([3, 6, 1, 4, 0, 5, 2]));
    }
}
