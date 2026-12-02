//! Third-person character controller (ADR-028, ADR-032): walk/jog/run with acceleration, turn
//! toward the movement, gravity and an optional jump. The body is a capsule moved by Rapier's
//! `KinematicCharacterController` against the [`CollisionWorld`]: slope limit, autostep for
//! stairs and ledges, snap-to-ground and sliding along walls are Rapier's; speeds, timing and
//! input mapping are ours.
//!
//! The controller is presentation-level prediction for the local demo authority. It is a pure
//! function of (state, input frame, camera yaw, dt, world) stepped at a fixed tick, so a backend
//! can run the same code to verify or drive it, and a recorded input path replays exactly on the
//! same build (Rapier's queries are deterministic for identical inputs and insertion order).
use super::collision::{CollisionWorld, Ground, to_glam, to_rapier};
use super::input::InputFrame;
use glam::{Vec2, Vec3};
use rapier3d::control::{CharacterAutostep, CharacterLength, KinematicCharacterController};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude as rp;
use serde::{Deserialize, Serialize};

/// Gap Rapier keeps between the capsule and the world (m). Feet positions report the capsule
/// bottom minus this gap, so a grounded character's feet are on the surface.
pub const SKIN_M: f32 = 0.02;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ControllerParams {
    /// Speed while the `walk` action is held (or a light stick push).
    pub walk_speed_m_s: f32,
    /// Default speed (no modifier). 0 = same as walk.
    pub jog_speed_m_s: f32,
    pub run_speed_m_s: f32,
    pub accel_m_s2: f32,
    pub decel_m_s2: f32,
    pub turn_rate_deg_s: f32,
    pub radius_m: f32,
    pub height_m: f32,
    /// Highest ledge or stair the body steps up without jumping (Rapier autostep).
    pub step_height_m: f32,
    /// Steeper ground is not climbed and is slid down.
    pub slope_limit_deg: f32,
    pub gravity_m_s2: f32,
    pub max_fall_m_s: f32,
    /// Stay glued to the ground when it drops by at most this much in one tick.
    pub snap_down_m: f32,
    /// Water deeper than this blocks walking (applied when the collision world is built).
    pub wade_depth_m: f32,
    /// Fixed simulation rate.
    pub tick_hz: f32,
    /// Take-off speed of the optional `jump` action (0 disables it).
    pub jump_speed_m_s: f32,
}
impl Default for ControllerParams {
    fn default() -> Self {
        Self {
            walk_speed_m_s: 1.4,
            jog_speed_m_s: 3.2,
            run_speed_m_s: 5.5,
            accel_m_s2: 28.0,
            decel_m_s2: 37.0,
            turn_rate_deg_s: 720.0,
            radius_m: 0.32,
            height_m: 1.8,
            step_height_m: 0.45,
            slope_limit_deg: 40.0,
            gravity_m_s2: 19.6,
            max_fall_m_s: 45.0,
            snap_down_m: 0.35,
            wade_depth_m: 0.2,
            tick_hz: 120.0,
            jump_speed_m_s: 0.0,
        }
    }
}
impl ControllerParams {
    /// Sanity limits. Tunnelling no longer bounds the speed: every move is a continuous shape
    /// cast.
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.tick_hz >= 30.0 && self.tick_hz <= 1000.0, "tick_hz must be 30..=1000");
        anyhow::ensure!(self.walk_speed_m_s > 0.0 && self.run_speed_m_s >= self.walk_speed_m_s, "run >= walk > 0");
        anyhow::ensure!(self.jog_speed_m_s == 0.0 || (self.walk_speed_m_s..=self.run_speed_m_s).contains(&self.jog_speed_m_s), "jog must be 0 or between walk and run");
        anyhow::ensure!(self.radius_m > 0.05 && self.height_m > self.radius_m * 2.0 + 0.02, "capsule must be taller than its diameter");
        anyhow::ensure!(self.height_m > self.step_height_m * 2.0, "body too small for its step");
        anyhow::ensure!((5.0..=80.0).contains(&self.slope_limit_deg), "slope_limit_deg must be 5..=80");
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterState {
    /// Feet position.
    pub pos: Vec3,
    /// Horizontal velocity (x, z).
    pub vel: Vec2,
    pub vy: f32,
    /// Facing (radians; 0 faces +Z, positive turns toward +X).
    pub yaw: f32,
    pub grounded: bool,
    pub spawn: Vec3,
    pub spawn_yaw: f32,
    /// Fixed ticks simulated so far.
    pub tick: u64,
    /// Time not yet simulated (less than one tick).
    pub carry_s: f32,
}
impl CharacterState {
    pub fn new(spawn: Vec3, yaw: f32) -> Self {
        Self { pos: spawn, vel: Vec2::ZERO, vy: 0.0, yaw, grounded: false, spawn, spawn_yaw: yaw, tick: 0, carry_s: 0.0 }
    }
    pub fn speed(&self) -> f32 {
        self.vel.length()
    }
}

/// What the controller collides with.
pub struct World<'a> {
    /// Terrain height function (respawn height, safety net, camera) and water level.
    pub ground: &'a dyn Ground,
    pub collision: &'a CollisionWorld,
    /// Walkable XZ rectangle `[x0, z0, x1, z1]`; leaving it respawns.
    pub bounds: Option<[f32; 4]>,
}

/// One body move.
#[derive(Clone, Debug)]
pub struct Moved {
    pub delta: Vec3,
    pub grounded: bool,
    /// Surfaces hit on the way: (outward normal, collider).
    pub hits: Vec<(Vec3, rp::ColliderHandle)>,
    /// The step-up fallback lifted the body onto a ledge.
    pub stepped: bool,
}

/// Camera-relative forward / right on the ground plane for a camera yaw (0 looks along +Z).
pub fn camera_axes(cam_yaw: f32) -> (Vec2, Vec2) {
    let f = Vec2::new(cam_yaw.sin(), cam_yaw.cos());
    // Y-up right-handed: right = forward x up = (-fz, fx) in (x, z).
    let r = Vec2::new(-f.y, f.x);
    (f, r)
}

fn approach(v: Vec2, target: Vec2, accel: f32, decel: f32, h: f32) -> Vec2 {
    let d = target - v;
    let rate = if target.length() >= v.length() { accel } else { decel };
    let step = rate * h;
    if d.length() <= step { target } else { v + d.normalize() * step }
}

fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI
}

pub struct Controller {
    pub params: ControllerParams,
}

impl Controller {
    pub fn new(params: ControllerParams) -> Self {
        Self { params }
    }
    /// The body: an upright capsule `height_m` tall.
    pub fn shape(&self) -> rp::Capsule {
        let p = &self.params;
        rp::Capsule::new_y((p.height_m * 0.5 - p.radius_m).max(0.01), p.radius_m)
    }
    /// Capsule centre for feet at `feet`.
    pub fn center(&self, feet: Vec3) -> Vec3 {
        feet + Vec3::Y * (SKIN_M + self.params.height_m * 0.5)
    }
    /// Rapier's controller configured from the params.
    pub fn kcc(&self) -> KinematicCharacterController {
        let p = &self.params;
        let slope = p.slope_limit_deg.to_radians();
        KinematicCharacterController {
            up: rp::Vector::Y,
            offset: CharacterLength::Absolute(SKIN_M),
            slide: true,
            autostep: Some(CharacterAutostep { max_height: CharacterLength::Absolute(p.step_height_m), min_width: CharacterLength::Absolute(p.radius_m * 0.5), include_dynamic_bodies: false }),
            max_slope_climb_angle: slope,
            min_slope_slide_angle: slope,
            snap_to_ground: Some(CharacterLength::Absolute(p.snap_down_m)),
            ..Default::default()
        }
    }
    /// Move the body with feet at `feet` by `want` (one tick of `h` seconds).
    pub fn move_body(&self, w: &World, feet: Vec3, want: Vec3, h: f32) -> Moved {
        let q = w.collision.body_query();
        let shape = self.shape();
        let pose = rp::Pose::from_translation(to_rapier(self.center(feet)));
        let mut hits = Vec::new();
        let m = self.kcc().move_shape(h, &q, &shape, &pose, to_rapier(want), |c| hits.push((to_glam(c.hit.normal1), c.handle)));
        let mut moved = Moved { delta: to_glam(m.translation), grounded: m.grounded, hits, stepped: false };
        if let Some(d) = self.step_up(&q, &shape, self.center(feet), want, &moved) {
            moved.delta = d;
            moved.grounded = true;
            moved.stepped = true;
        }
        moved
    }

    /// Step-up fallback around Rapier's autostep. Rapier tests the climb from the pose where the
    /// wall cast stopped, exactly `offset` from the wall, and its upward cast then reports a
    /// contact with the wall edge from numerical noise (seen on a box ledge), so the step is
    /// refused. This runs the same three casts (up by the step height, forward, down onto a
    /// walkable floor) from that pose with a zero target distance for the upward one.
    fn step_up(&self, q: &rp::QueryPipeline, shape: &rp::Capsule, center: Vec3, want: Vec3, m: &Moved) -> Option<Vec3> {
        let p = &self.params;
        let wanted = Vec2::new(want.x, want.z);
        let got = Vec2::new(m.delta.x, m.delta.z);
        let wall_y = p.slope_limit_deg.to_radians().cos();
        if !m.grounded || wanted.length() < 1e-6 || got.dot(wanted.normalize()) > wanted.length() * 0.5 || !m.hits.iter().any(|(n, _)| n.y < wall_y && n.y > -0.1) {
            return None;
        }
        let dir = wanted.normalize();
        let dir3 = Vec3::new(dir.x, 0.0, dir.y);
        let cast = |from: Vec3, d: Vec3, max: f32, target: f32| {
            let o = ShapeCastOptions { target_distance: target, stop_at_penetration: false, max_time_of_impact: max, compute_impact_geometry_on_penetration: true };
            q.cast_shape(&rp::Pose::from_translation(to_rapier(from)), to_rapier(d), shape, o).map(|(_, hit)| (hit.time_of_impact, to_glam(hit.normal1)))
        };
        let start = center + m.delta;
        // 1. Up.
        let lift = p.step_height_m + SKIN_M;
        if cast(start, Vec3::Y, lift, 0.0).is_some() {
            return None;
        }
        let top = start + Vec3::Y * lift;
        // 2. Forward: room for at least half the radius on the step.
        let room = (p.radius_m * 0.5).max(wanted.length());
        if cast(top, dir3, room + SKIN_M, SKIN_M).is_some() {
            return None;
        }
        // 3. Down onto a walkable floor no higher than the step.
        let (toi, n) = cast(top + dir3 * room, -Vec3::Y, lift + p.snap_down_m, SKIN_M)?;
        let rise = lift - toi;
        if n.y < wall_y || rise < 0.01 || rise > p.step_height_m + 1e-3 {
            return None;
        }
        // Apply this tick's horizontal move (not `room`) at the step's height.
        Some(m.delta + Vec3::new(wanted.x - got.x, rise, wanted.y - got.y))
    }
    /// Advance by `dt` seconds of input `frame` with the camera at `cam_yaw`.
    pub fn update(&self, s: &mut CharacterState, frame: &InputFrame, cam_yaw: f32, dt: f32, w: &World) {
        if frame.pressed("respawn") {
            self.respawn(s, w);
        }
        let h = 1.0 / self.params.tick_hz;
        s.carry_s += dt.clamp(0.0, 0.25);
        while s.carry_s >= h {
            s.carry_s -= h;
            self.tick(s, frame, cam_yaw, h, w);
        }
    }
    pub fn respawn(&self, s: &mut CharacterState, w: &World) {
        let g = w.ground.height(s.spawn.x, s.spawn.z);
        s.pos = Vec3::new(s.spawn.x, s.spawn.y.max(g), s.spawn.z);
        s.vel = Vec2::ZERO;
        s.vy = 0.0;
        s.yaw = s.spawn_yaw;
    }
    /// One fixed tick.
    pub fn tick(&self, s: &mut CharacterState, frame: &InputFrame, cam_yaw: f32, h: f32, w: &World) {
        let p = &self.params;
        s.tick += 1;
        if frame.pressed("jump") && s.grounded && p.jump_speed_m_s > 0.0 {
            s.vy = p.jump_speed_m_s;
            s.grounded = false;
        }
        let (fwd, right) = camera_axes(cam_yaw);
        let wish = right * frame.move_xy[0] + fwd * frame.move_xy[1];
        let jog = if p.jog_speed_m_s > 0.0 { p.jog_speed_m_s } else { p.walk_speed_m_s };
        let speed = if frame.holds("run") {
            p.run_speed_m_s
        } else if frame.holds("walk") {
            p.walk_speed_m_s
        } else {
            jog
        };
        let target = if wish.length() > 1e-3 { wish.clamp_length_max(1.0) * speed } else { Vec2::ZERO };
        // Less control in the air.
        let air = if s.grounded { 1.0 } else { 0.25 };
        s.vel = approach(s.vel, target, p.accel_m_s2 * air, p.decel_m_s2 * air, h);
        if s.vel.length() > 0.05 {
            let want = s.vel.x.atan2(s.vel.y);
            let d = wrap(want - s.yaw);
            let max = p.turn_rate_deg_s.to_radians() * h;
            s.yaw = wrap(s.yaw + d.clamp(-max, max));
        }
        // Gravity: grounded bodies keep a one-tick push into the floor so Rapier reports ground
        // contact; snap-to-ground follows slopes and steps down.
        if s.grounded && s.vy < 0.0 {
            s.vy = 0.0;
        }
        s.vy = (s.vy - p.gravity_m_s2 * h).max(-p.max_fall_m_s);
        let want = Vec3::new(s.vel.x * h, s.vy * h, s.vel.y * h);
        let m = self.move_body(w, s.pos, want, h);
        s.pos += m.delta;
        // A wall takes the velocity component into it (sliding keeps the rest); a step climbed
        // (Rapier's autostep or the fallback) is not a block.
        let wall_y = p.slope_limit_deg.to_radians().cos();
        let climbed = m.stepped || m.delta.y > p.step_height_m * 0.25;
        if !climbed {
            for (n, _) in &m.hits {
                let n2 = Vec2::new(n.x, n.z);
                if n.y < wall_y && n.y > -0.1 && n2.length() > 1e-4 {
                    let n2 = n2.normalize();
                    let into = s.vel.dot(n2);
                    if into < 0.0 {
                        s.vel -= n2 * into;
                    }
                }
            }
        }
        // Head hit a ceiling.
        if want.y > 0.0 && m.delta.y < want.y * 0.5 {
            s.vy = 0.0;
        }
        s.grounded = m.grounded;
        if s.grounded && s.vy < 0.0 {
            s.vy = 0.0;
        }
        // Safety net: never sink through the terrain (heightfield vs. height function differ by
        // at most a few cm; this only fires on a real fall-through).
        let th = w.ground.height(s.pos.x, s.pos.z);
        if s.pos.y < th - 0.25 {
            s.pos.y = th;
            s.vy = 0.0;
            s.grounded = true;
        }
        if let Some([x0, z0, x1, z1]) = w.bounds
            && !(s.pos.x >= x0 && s.pos.x <= x1 && s.pos.z >= z0 && s.pos.z <= z1)
        {
            self.respawn(s, w);
        }
    }

    /// Walk straight from `feet` along `dir` in 5 cm steps up to `max` metres the way the
    /// controller would (steps, slopes, snap). Returns the distance covered and, if blocked,
    /// what blocked it.
    pub fn probe(&self, w: &World, feet: Vec3, dir: Vec2, max: f32) -> (f32, Option<String>) {
        let h = 1.0 / self.params.tick_hz;
        let step = 0.05;
        let dir = dir.normalize_or_zero();
        let d = dir * step;
        let mut at = feet;
        let mut gone = 0.0;
        while gone < max {
            let m = self.move_body(w, at, Vec3::new(d.x, -0.01, d.y), h);
            let moved = Vec2::new(m.delta.x, m.delta.z).dot(dir);
            at += m.delta;
            if moved < step * 0.5 {
                let why = m
                    .hits
                    .iter()
                    .filter(|(n, _)| n.y < 0.95)
                    .find_map(|(n, c)| w.collision.label(*c).map(|(k, l)| format!("{} {l} (normal y {:.2})", k.name(), n.y)))
                    .unwrap_or_else(|| "blocked".into());
                return (gone, Some(why));
            }
            gone += moved;
            if let Some([x0, z0, x1, z1]) = w.bounds
                && !(at.x >= x0 && at.x <= x1 && at.z >= z0 && at.z <= z1)
            {
                return (gone, Some("bounds".into()));
            }
        }
        (gone, None)
    }

    /// Where the body would stand at (x, z): the highest floor from 1 m above the terrain down
    /// to 3 m below it, if the capsule fits there.
    pub fn settle(&self, w: &World, x: f32, z: f32) -> Option<Vec3> {
        let top = w.ground.height(x, z) + 1.0;
        let (y, _) = w.collision.floor_below(x, z, top, 4.0)?;
        if y >= top - 1e-3 {
            return None; // started inside something
        }
        let feet = Vec3::new(x, y, z);
        w.collision.overlaps(&self.shape(), self.center(feet) + Vec3::Y * 0.01).is_empty().then_some(feet)
    }
}

#[cfg(test)]
mod tests {
    use super::super::collision::tests::{box_part, mesh};
    use super::super::collision::{FnGround, Ground};
    use super::*;
    use crate::mesh::Material;
    use glam::Mat4;
    use std::collections::BTreeSet;

    const REGION: [f32; 4] = [-20.0, -20.0, 20.0, 20.0];

    fn forward(run: bool) -> InputFrame {
        let mut held = BTreeSet::new();
        if run {
            held.insert("run".to_string());
        }
        InputFrame { move_xy: [0.0, 1.0], held, ..Default::default() }
    }
    fn run_for(c: &Controller, s: &mut CharacterState, f: &InputFrame, secs: f32, w: &World) {
        // Uneven frame times on purpose: the fixed tick makes the result independent of them.
        let mut t = 0.0;
        let mut k = 0;
        while t < secs {
            let dt = [1.0 / 60.0, 1.0 / 144.0, 1.0 / 30.0][k % 3];
            c.update(s, f, 0.0, dt, w);
            t += dt;
            k += 1;
        }
    }
    type Flat = FnGround<fn(f32, f32) -> f32>;
    fn flat() -> (Flat, CollisionWorld) {
        let g: Flat = FnGround(|_, _| 0.0, None);
        let cw = CollisionWorld::from_ground(&g, REGION, 0.5, 0.2);
        (g, cw)
    }
    /// A static model from unit-box parts, placed over the world box `lo..hi`.
    fn add_model(cw: &mut CollisionWorld, parts: Vec<crate::mesh::Part>, lo: Vec3, hi: Vec3) -> usize {
        cw.add_mesh(&mesh(parts), Mat4::IDENTITY, lo.to_array(), hi.to_array(), &[], "model")
    }

    #[test]
    fn walks_on_flat_ground_and_reaches_run_speed() {
        let c = Controller::new(ControllerParams::default());
        let (g, cw) = flat();
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &forward(true), 2.0, &w);
        assert!((s.speed() - 5.5).abs() < 1e-3, "{}", s.speed());
        assert!(s.pos.z > 6.0 && s.pos.x.abs() < 1e-3, "{:?}", s.pos);
        assert!(s.grounded && s.pos.y.abs() < 2e-3, "{:?}", s.pos);
    }

    #[test]
    fn responsive_start_and_stop_with_walk_jog_run() {
        let p = ControllerParams::default();
        let c = Controller::new(p.clone());
        let (g, cw) = flat();
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &InputFrame::default(), 0.1, &w);
        // Run speed within 0.2 s.
        run_for(&c, &mut s, &forward(true), 0.21, &w);
        assert!(s.speed() >= p.run_speed_m_s * 0.97, "{}", s.speed());
        // Stop within 0.15 s.
        run_for(&c, &mut s, &InputFrame::default(), 0.16, &w);
        assert!(s.speed() < 0.05, "{}", s.speed());
        // No modifier = jog; `walk` held = walk.
        run_for(&c, &mut s, &forward(false), 0.5, &w);
        assert!((s.speed() - p.jog_speed_m_s).abs() < 1e-3);
        let mut f = forward(false);
        f.held.insert("walk".into());
        run_for(&c, &mut s, &f, 0.5, &w);
        assert!((s.speed() - p.walk_speed_m_s).abs() < 1e-3);
    }

    #[test]
    fn camera_relative_directions() {
        // Camera looking along +X (yaw 90 deg): W goes +X, D goes +Z (forward x up = X x Y = Z
        // in a right-handed Y-up frame). Screen-space check lives in the play acceptance replay.
        let (f, r) = camera_axes(std::f32::consts::FRAC_PI_2);
        assert!((f - Vec2::new(1.0, 0.0)).length() < 1e-5);
        assert!((r - Vec2::new(0.0, 1.0)).length() < 1e-5, "{r}");
    }

    #[test]
    fn slope_limit_blocks_steep_climb_but_not_gentle() {
        let c = Controller::new(ControllerParams::default());
        // 30 degrees: walkable. 60 degrees: refused.
        for (deg, ok) in [(30.0f32, true), (60.0, false)] {
            let k = deg.to_radians().tan();
            let g = FnGround(move |_, z: f32| (z - 2.0).max(0.0) * k, None);
            let cw = CollisionWorld::from_ground(&g, REGION, 0.25, 0.2);
            let w = World { ground: &g, collision: &cw, bounds: None };
            let mut s = CharacterState::new(Vec3::ZERO, 0.0);
            run_for(&c, &mut s, &forward(false), 4.0, &w);
            assert_eq!(s.pos.z > 3.0, ok, "{deg} deg: z = {}", s.pos.z);
            assert!(s.pos.y >= g.height(s.pos.x, s.pos.z) - 0.02, "{:?}", s.pos);
        }
    }

    #[test]
    fn steps_up_a_0_35_m_ledge_and_refuses_0_6_m() {
        let c = Controller::new(ControllerParams::default());
        for (h, ok) in [(0.35f32, true), (0.6, false)] {
            let (g, mut cw) = flat();
            cw.add_box(Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, h, 8.0), "ledge");
            let w = World { ground: &g, collision: &cw, bounds: None };
            let mut s = CharacterState::new(Vec3::ZERO, 0.0);
            // Jog 1.5 s: past the ledge edge at z = 2, short of its far end at z = 8.
            run_for(&c, &mut s, &forward(false), 1.5, &w);
            assert_eq!(s.pos.z > 2.5, ok, "ledge {h}: z = {}", s.pos.z);
            if ok {
                assert!((s.pos.y - h).abs() < 2e-3, "stands on the ledge: {}", s.pos.y);
            } else {
                assert!(s.pos.z < 2.0 - c.params.radius_m + 0.05 && s.pos.y.abs() < 2e-3, "{:?}", s.pos);
            }
        }
    }

    #[test]
    fn climbs_a_staircase_of_mesh_steps() {
        // Ten 0.2 m risers, 0.3 m treads, as one triangle mesh (a stair model).
        let c = Controller::new(ControllerParams::default());
        let (g, mut cw) = flat();
        let boxes: Vec<[f32; 6]> = (0..10).map(|i| [0.0, 0.0, i as f32 * 0.1, 1.0, (i + 1) as f32 * 0.1, 1.0]).collect();
        add_model(&mut cw, vec![box_part(&boxes, Material::default())], Vec3::new(-2.0, 0.0, 2.0), Vec3::new(2.0, 2.0, 5.0));
        // Landing at the top.
        cw.add_box(Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 2.0, 12.0), "landing");
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &forward(false), 2.5, &w);
        assert!(s.pos.z > 5.5 && (s.pos.y - 2.0).abs() < 2e-3, "on the landing: {:?}", s.pos);
    }

    #[test]
    fn slides_along_a_wall() {
        let c = Controller::new(ControllerParams::default());
        let (g, mut cw) = flat();
        // Wall face at x = 2 along z.
        cw.add_box(Vec3::new(2.0, 0.0, -10.0), Vec3::new(3.0, 3.0, 10.0), "wall");
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        // 45 degrees into the wall (+X, +Z) at jog.
        let f = InputFrame { move_xy: [-1.0, 1.0], ..Default::default() };
        run_for(&c, &mut s, &f, 2.0, &w);
        assert!(s.pos.x <= 2.0 - c.params.radius_m + 1e-3, "inside the wall: {:?}", s.pos);
        assert!(s.pos.x > 2.0 - c.params.radius_m - 0.05, "not against the wall: {:?}", s.pos);
        // Sliding keeps going at the along-wall component (jog cos 45 = 2.26 m/s).
        assert!(s.pos.z > 3.5, "stalled at the wall: {:?}", s.pos);
        assert!(s.vel.x.abs() < 1e-3 && s.vel.y > 2.0, "velocity along the wall: {:?}", s.vel);
    }

    #[test]
    fn no_tunnelling_through_thin_wall_at_max_speed() {
        // Even far beyond run speed (60 m/s, 0.5 m per tick) a zero-thickness wall holds.
        let c = Controller::new(ControllerParams { run_speed_m_s: 60.0, ..Default::default() });
        let (g, mut cw) = flat();
        let v = vec![Vec3::new(-10.0, 0.0, 3.0), Vec3::new(10.0, 0.0, 3.0), Vec3::new(10.0, 4.0, 3.0), Vec3::new(-10.0, 4.0, 3.0)];
        cw.add_triangles(v, vec![[0, 1, 2], [0, 2, 3]], "sheet");
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        // Huge frame steps (0.25 s clamp) at run speed.
        for _ in 0..40 {
            c.update(&mut s, &forward(true), 0.0, 0.25, &w);
            assert!(s.pos.z < 3.0 - 0.2, "crossed the wall: {}", s.pos.z);
        }
        assert!(s.pos.z > 2.5, "reached the wall: {}", s.pos.z);
    }

    #[test]
    fn doorway_passable_only_when_taller_than_the_character() {
        let c = Controller::new(ControllerParams::default());
        for (door_h, ok) in [(2.2f32, true), (1.5, false)] {
            let (g, mut cw) = flat();
            // A 0.4 m thick wall at z 3..3.4 spanning x -5..5 with a 1.2 m wide opening at x
            // -0.6..0.6, `door_h` tall, modelled as two posts and a lintel (one mesh).
            let (x0, x1, top) = (-5.0f32, 5.0f32, 3.0f32);
            let u = |x: f32| (x - x0) / (x1 - x0);
            let parts = box_part(&[[0.0, 0.0, 0.0, u(-0.6), 1.0, 1.0], [u(0.6), 0.0, 0.0, 1.0, 1.0, 1.0], [u(-0.6), door_h / top, 0.0, u(0.6), 1.0, 1.0]], Material::default());
            add_model(&mut cw, vec![parts], Vec3::new(x0, 0.0, 3.0), Vec3::new(x1, top, 3.4));
            let w = World { ground: &g, collision: &cw, bounds: None };
            let mut s = CharacterState::new(Vec3::ZERO, 0.0);
            run_for(&c, &mut s, &forward(false), 2.5, &w);
            assert_eq!(s.pos.z > 4.0, ok, "door {door_h} m: {:?}", s.pos);
        }
    }

    #[test]
    fn canopy_does_not_block_the_body_but_the_trunk_does() {
        let c = Controller::new(ControllerParams::default());
        let (g, mut cw) = flat();
        // A low canopy (foliage cards, 0.2..2.5 m) across the whole path...
        let leaves = box_part(&[[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]], Material { foliage: true, ..Default::default() });
        assert_eq!(add_model(&mut cw, vec![leaves], Vec3::new(-3.0, 0.2, 3.0), Vec3::new(3.0, 2.5, 6.0)), 0);
        // ...and a trunk on a parallel line.
        cw.add_trunk(Vec3::new(1.5, 0.0, 4.5), 0.3, 4.0, "trunk");
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &forward(false), 3.0, &w);
        assert!(s.pos.z > 8.0, "the canopy stopped the body: {:?}", s.pos);
        // Walking straight at the trunk stops at its surface (or slides round it).
        let mut s = CharacterState::new(Vec3::new(1.5, 0.0, 0.0), 0.0);
        run_for(&c, &mut s, &forward(false), 3.0, &w);
        let r = Vec2::new(s.pos.x - 1.5, s.pos.z - 4.5).length();
        assert!(s.pos.z < 4.5 || (s.pos.x - 1.5).abs() > 0.3, "walked through the trunk: {:?}", s.pos);
        assert!(r >= 0.3 + c.params.radius_m - 0.01, "inside the trunk: {:?}", s.pos);
    }

    #[test]
    fn gravity_drops_from_a_height_and_lands() {
        let p = ControllerParams::default();
        let c = Controller::new(p.clone());
        let (g, cw) = flat();
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::new(0.0, 5.0, 0.0), 0.0);
        let idle = InputFrame::default();
        // Free fall from 5 m takes sqrt(2h/g) seconds.
        let t_fall = (2.0 * 5.0 / p.gravity_m_s2).sqrt();
        run_for(&c, &mut s, &idle, t_fall * 0.8, &w);
        assert!(s.pos.y > 0.5 && !s.grounded, "still falling at {}", s.pos.y);
        run_for(&c, &mut s, &idle, t_fall * 0.4, &w);
        assert!(s.pos.y.abs() < 2e-3, "{}", s.pos.y);
        assert!(s.grounded);
    }

    #[test]
    fn water_blocks_and_respawn_restores() {
        let c = Controller::new(ControllerParams::default());
        // Ground dips below the water level at z > 2.
        let g = FnGround(|_, z: f32| if z > 2.0 { -1.0 } else { 0.5 }, Some(0.0));
        let cw = CollisionWorld::from_ground(&g, REGION, 0.25, 0.2);
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::new(0.0, 0.5, 0.0), 0.0);
        run_for(&c, &mut s, &forward(true), 3.0, &w);
        assert!(s.pos.z <= 2.0, "walked into water: {}", s.pos.z);
        let mut f = InputFrame::default();
        f.pressed.insert("respawn".into());
        c.update(&mut s, &f, 0.0, 1.0 / 60.0, &w);
        assert!(s.pos.x.abs() < 1e-4 && s.pos.z.abs() < 1e-4, "{:?}", s.pos);
    }

    #[test]
    fn never_below_terrain_and_validates() {
        let p = ControllerParams::default();
        p.validate().unwrap();
        assert!(ControllerParams { height_m: 0.5, ..p.clone() }.validate().is_err());
        let c = Controller::new(p);
        let g = FnGround(|x: f32, z: f32| (x * 0.7).sin() * 2.0 + (z * 0.3).cos(), None);
        let cw = CollisionWorld::from_ground(&g, [-40.0, -40.0, 40.0, 40.0], 0.25, 0.2);
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::new(0.0, -10.0, 0.0), 0.3);
        for k in 0..600 {
            let f = InputFrame { move_xy: [((k / 60) as f32).sin(), 1.0], ..Default::default() };
            c.update(&mut s, &f, 0.4, 1.0 / 60.0, &w);
            assert!(s.pos.y >= g.height(s.pos.x, s.pos.z) - 0.05, "{k}: {:?} vs {}", s.pos, g.height(s.pos.x, s.pos.z));
        }
    }

    #[test]
    fn optional_jump_leaves_the_ground_and_lands() {
        let c = Controller::new(ControllerParams { jump_speed_m_s: 5.0, ..Default::default() });
        let (g, cw) = flat();
        let w = World { ground: &g, collision: &cw, bounds: None };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &InputFrame::default(), 0.1, &w);
        assert!(s.grounded);
        let mut f = InputFrame::default();
        f.pressed.insert("jump".into());
        c.update(&mut s, &f, 0.0, 1.0 / 60.0, &w);
        run_for(&c, &mut s, &InputFrame::default(), 0.1, &w);
        assert!(s.pos.y > 0.3 && !s.grounded, "{}", s.pos.y);
        run_for(&c, &mut s, &InputFrame::default(), 1.0, &w);
        assert!(s.grounded && s.pos.y.abs() < 2e-3);
        // Disabled by default.
        let c = Controller::new(ControllerParams::default());
        c.update(&mut s, &f, 0.0, 1.0 / 60.0, &w);
        assert!(s.grounded);
    }

    #[test]
    fn bounds_respawn() {
        let c = Controller::new(ControllerParams::default());
        let (g, cw) = flat();
        let w = World { ground: &g, collision: &cw, bounds: Some([-1.0, -1.0, 1.0, 1.0]) };
        let mut s = CharacterState::new(Vec3::ZERO, 0.0);
        run_for(&c, &mut s, &forward(true), 2.0, &w);
        assert!(s.pos.z <= 1.0);
    }

    #[test]
    fn probe_and_settle_report_what_blocks() {
        let c = Controller::new(ControllerParams::default());
        let (g, mut cw) = flat();
        cw.add_box(Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 3.0, 4.0), "wall");
        let w = World { ground: &g, collision: &cw, bounds: None };
        let (d, why) = c.probe(&w, Vec3::ZERO, Vec2::Y, 10.0);
        assert!((d - (3.0 - c.params.radius_m)).abs() < 0.1, "{d}");
        assert!(why.unwrap().starts_with("box wall"));
        assert_eq!(c.probe(&w, Vec3::ZERO, -Vec2::Y, 5.0).1, None);
        assert!(c.settle(&w, 0.0, 0.0).is_some());
        // The wall top is more than 1 m above the terrain: the probe ray starts inside it.
        assert!(c.settle(&w, 0.0, 3.5).is_none());
    }
}
