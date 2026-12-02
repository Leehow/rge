//! The fixed-tick player simulation: input mapper -> orbit camera -> character controller.
//!
//! Live play, a recorded benchmark path and test injection all call [`PlayerSim::push`] with
//! [`RawInput`] and advance with [`PlayerSim::advance`]; events are stamped with the tick that
//! consumes them, so a recording replays to bit-identical states at any frame rate.
use super::collision::Ground;
use super::controller::{CharacterState, Controller, ControllerParams, World};
use super::input::{InputFrame, InputMap, InputMapper, InputRecording, RECORDING_SCHEMA, RawInput};
use super::orbit::{OrbitCamera, OrbitParams};
use glam::Vec3;

pub struct PlayerSim {
    pub mapper: InputMapper,
    pub controller: Controller,
    pub state: CharacterState,
    pub camera: OrbitCamera,
    /// Simulation ticks run so far.
    pub tick: u64,
    carry_s: f32,
    pending: Vec<RawInput>,
    /// Events as consumed, for `--record`.
    pub recording: Option<InputRecording>,
    /// Actions pressed during the last `advance` (edges, for camera modes / UI).
    pub pressed: Vec<String>,
    /// `(tick, action)` edges produced during the last batch (`advance` / `step_with`),
    /// preserving the exact tick index and per-tick `BTreeSet` emission order.
    pub pressed_edges: Vec<(u64, String)>,
    /// Last tick's frame.
    pub last: InputFrame,
    /// Camera turn applied by the player camera (false while another camera mode owns the view).
    pub camera_input: bool,
    /// State before the last tick (feet, yaw, eye, target) for render interpolation.
    prev: (Vec3, f32, Vec3, Vec3),
}

impl PlayerSim {
    pub fn new(map: InputMap, controller: ControllerParams, orbit: OrbitParams, spawn: Vec3, yaw: f32) -> Self {
        Self {
            mapper: InputMapper::new(map),
            controller: Controller::new(controller),
            state: CharacterState::new(spawn, yaw),
            camera: OrbitCamera::new(orbit, yaw, spawn),
            tick: 0,
            carry_s: 0.0,
            pending: Vec::new(),
            recording: None,
            pressed: Vec::new(),
            pressed_edges: Vec::new(),
            last: InputFrame::default(),
            camera_input: true,
            prev: (spawn, yaw, Vec3::ZERO, Vec3::ZERO),
        }
        .with_prev()
    }
    fn with_prev(mut self) -> Self {
        self.prev = (self.state.pos, self.state.yaw, self.camera.eye, self.camera.target());
        self
    }
    /// Presentation between the last two ticks (one tick of latency, smooth at any frame rate):
    /// feet, yaw, eye, target.
    pub fn interpolated(&self) -> (Vec3, f32, Vec3, Vec3) {
        let a = self.alpha().clamp(0.0, 1.0);
        let (p, y, e, t) = self.prev;
        let dy = (self.state.yaw - y + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        (p.lerp(self.state.pos, a), y + dy * a, e.lerp(self.camera.eye, a), t.lerp(self.camera.target(), a))
    }
    /// Snap the interpolation to the current state (after a respawn or teleport).
    pub fn snap(&mut self) {
        self.prev = (self.state.pos, self.state.yaw, self.camera.eye, self.camera.target());
    }
    pub fn tick_s(&self) -> f32 {
        1.0 / self.controller.params.tick_hz
    }
    pub fn start_recording(&mut self) {
        self.recording = Some(InputRecording { schema: RECORDING_SCHEMA.into(), tick_hz: self.controller.params.tick_hz, events: Vec::new(), tail_ticks: 0 });
    }
    /// Queue an event for the next tick.
    pub fn push(&mut self, e: RawInput) {
        self.pending.push(e);
    }
    /// Run one tick.
    pub fn step(&mut self, world: &World, occluder: &dyn Fn(Vec3, Vec3) -> Option<f32>) {
        self.prev = (self.state.pos, self.state.yaw, self.camera.eye, self.camera.target());
        let h = self.tick_s();
        for e in self.pending.drain(..) {
            if let Some(r) = &mut self.recording {
                r.events.push((self.tick, e.clone()));
            }
            self.mapper.event(&e);
        }
        let f = self.mapper.frame(h);
        let g: &dyn Ground = world.ground;
        let zoom_step = self.mapper.map.mouse.zoom_per_line;
        if self.camera_input {
            self.camera.update(f.look, f.zoom, zoom_step, self.state.pos, h, occluder, &|x, z| g.height(x, z));
        } else {
            self.camera.update([0.0; 2], 0.0, zoom_step, self.state.pos, h, occluder, &|x, z| g.height(x, z));
        }
        if f.pressed("respawn") {
            self.controller.respawn(&mut self.state, world);
        }
        self.controller.tick(&mut self.state, &f, self.camera.yaw, h, world);
        self.pressed.extend(f.pressed.iter().cloned());
        for action in &f.pressed {
            self.pressed_edges.push((self.tick, action.clone()));
        }
        self.last = f;
        self.tick += 1;
    }
    /// Advance real time `dt`; returns the ticks run.
    pub fn advance(&mut self, dt: f32, world: &World, occluder: &dyn Fn(Vec3, Vec3) -> Option<f32>) -> u32 {
        self.pressed.clear();
        self.pressed_edges.clear();
        let h = self.tick_s();
        self.carry_s += dt.clamp(0.0, 0.25);
        let mut n = 0;
        while self.carry_s >= h {
            self.carry_s -= h;
            self.step(world, occluder);
            n += 1;
        }
        n
    }
    /// Fraction of a tick not yet simulated (for presentation interpolation).
    pub fn alpha(&self) -> f32 {
        self.carry_s / self.tick_s()
    }
    /// Feed a recording's events for the current tick (replay through the same path).
    pub fn feed(&mut self, rec: &InputRecording) {
        let due: Vec<RawInput> = rec.at(self.tick).cloned().collect();
        self.pending.extend(due);
    }
}

#[cfg(test)]
mod tests {
    use super::super::collision::{CollisionWorld, FnGround};
    use super::*;

    fn map() -> InputMap {
        InputMap::from_json(
            br#"{"schema":"agf-input-map/0.1","buttons":{"run":["key:ShiftLeft"],"respawn":["key:KeyR"]},
            "axes":{"move_x":["-key:KeyA","+key:KeyD"],"move_y":["-key:KeyS","+key:KeyW"]}}"#,
        )
        .unwrap()
    }
    fn path() -> Vec<(u64, RawInput)> {
        let k = |code: &str, down| RawInput::Key { code: code.into(), down };
        vec![
            (0, k("KeyW", true)),
            (60, k("ShiftLeft", true)),
            (90, RawInput::MouseMotion { dx: 240.0, dy: 30.0 }),
            (200, k("KeyD", true)),
            (260, k("ShiftLeft", false)),
            (300, RawInput::MouseMotion { dx: -500.0, dy: 0.0 }),
            (420, k("KeyD", false)),
            (500, k("KeyW", false)),
        ]
    }

    #[test]
    fn replay_is_deterministic_and_frame_rate_independent() {
        let g = FnGround(|x: f32, z: f32| (x * 0.2).sin() + (z * 0.15).cos() * 0.5, None);
        // The collision world is rebuilt for every run: building it is part of what must be
        // deterministic.
        let build = || {
            let mut cw = CollisionWorld::from_ground(&g, [-40.0, -40.0, 40.0, 40.0], 0.25, 0.2);
            cw.add_box(Vec3::new(-2.0, -5.0, 12.0), Vec3::new(30.0, 6.0, 13.0), "wall");
            cw.add_trunk(Vec3::new(3.0, g.height(3.0, 6.0), 6.0), 0.3, 4.0, "trunk");
            cw
        };
        let rec = InputRecording { schema: RECORDING_SCHEMA.into(), tick_hz: 120.0, events: path(), tail_ticks: 120 };
        let run = |frame_dt: &[f32]| {
            let cw = build();
            let w = World { ground: &g, collision: &cw, bounds: None };
            let occ = |a: Vec3, b: Vec3| cw.raycast(a, b, 0.2);
            let mut s = PlayerSim::new(map(), Default::default(), Default::default(), Vec3::ZERO, 0.0);
            let mut k = 0;
            while s.tick < rec.length_ticks() {
                // Feed by tick inside the advance loop: one tick at a time.
                let dt = frame_dt[k % frame_dt.len()];
                k += 1;
                let mut left = dt;
                let h = s.tick_s();
                while left >= h * 0.999 && s.tick < rec.length_ticks() {
                    s.feed(&rec);
                    s.step(&w, &occ);
                    left -= h;
                }
            }
            (s.state.clone(), s.camera.eye, s.camera.yaw)
        };
        let a = run(&[1.0 / 120.0]);
        let b = run(&[1.0 / 120.0, 1.0 / 40.0, 1.0 / 60.0]);
        assert_eq!(a.0, b.0);
        assert_eq!(a.1, b.1);
        assert_eq!(a.2, b.2);
        assert!(a.0.pos.distance(Vec3::ZERO) > 5.0, "the path moves the character: {:?}", a.0.pos);
        // Same frame pattern twice: bit-identical, not merely close.
        let c = run(&[1.0 / 120.0, 1.0 / 40.0, 1.0 / 60.0]);
        assert_eq!(b.0.pos.to_array().map(f32::to_bits), c.0.pos.to_array().map(f32::to_bits));
    }

    #[test]
    fn interpolation_is_smooth_between_ticks() {
        let g = FnGround(|_, _| 0.0, None);
        let cw = CollisionWorld::from_ground(&g, [-60.0, -60.0, 60.0, 60.0], 0.5, 0.2);
        let w = World { ground: &g, collision: &cw, bounds: None };
        let none = |_: Vec3, _: Vec3| None;
        let mut s = PlayerSim::new(map(), Default::default(), Default::default(), Vec3::ZERO, 0.0);
        s.push(RawInput::Key { code: "KeyW".into(), down: true });
        // Uneven frames: presented positions must still advance monotonically and evenly per
        // unit of real time (no 1-tick / 3-tick judder).
        let mut last_z = s.interpolated().0.z;
        let mut t = 0.0;
        let mut speeds = Vec::new();
        for k in 0..240 {
            let dt = if k % 2 == 0 { 0.013 } else { 0.020 };
            s.advance(dt, &w, &none);
            t += dt;
            let z = s.interpolated().0.z;
            assert!(z >= last_z - 1e-6);
            if t > 1.0 {
                speeds.push((z - last_z) / dt);
            }
            last_z = z;
        }
        let (lo, hi) = speeds.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(hi - lo < 0.05 * hi, "presented speed varies {lo}..{hi}");
    }

    #[test]
    fn live_recording_replays_to_the_same_state() {
        let g = FnGround(|_, _| 0.0, None);
        let cw = CollisionWorld::from_ground(&g, [-60.0, -60.0, 60.0, 60.0], 0.5, 0.2);
        let w = World { ground: &g, collision: &cw, bounds: None };
        let none = |_: Vec3, _: Vec3| None;
        let mut live = PlayerSim::new(map(), Default::default(), Default::default(), Vec3::ZERO, 0.0);
        live.start_recording();
        let events = path();
        let mut i = 0;
        // Live: events arrive between irregular frames.
        for frame in 0..300u64 {
            while i < events.len() && events[i].0 <= frame * 2 {
                live.push(events[i].1.clone());
                i += 1;
            }
            live.advance(if frame % 2 == 0 { 1.0 / 60.0 } else { 1.0 / 30.0 }, &w, &none);
        }
        let mut rec = live.recording.take().unwrap();
        rec.tail_ticks = live.tick - rec.events.last().unwrap().0;
        let mut re = PlayerSim::new(map(), Default::default(), Default::default(), Vec3::ZERO, 0.0);
        while re.tick < live.tick {
            re.feed(&rec);
            re.step(&w, &none);
        }
        assert_eq!(re.state, live.state);
        assert_eq!(re.camera.eye, live.camera.eye);
    }

    #[test]
    fn pressed_edges_record_tick_order_zero_tick_frames_and_camera_input_gate() {
        let g = FnGround(|_, _| 0.0, None);
        let cw = CollisionWorld::from_ground(&g, [-60.0, -60.0, 60.0, 60.0], 0.5, 0.2);
        let w = World { ground: &g, collision: &cw, bounds: None };
        let none = |_: Vec3, _: Vec3| None;
        let map = InputMap::from_json(
            br#"{"schema":"agf-input-map/0.1",
                "buttons":{
                    "toggle_camera":["key:KeyC"],
                    "cycle_cinematic":["key:KeyV"]
                },
                "axes":{"move_x":["-key:KeyA","+key:KeyD"],"move_y":["-key:KeyS","+key:KeyW"]}}"#,
        )
        .unwrap();
        let mut s = PlayerSim::new(map, Default::default(), Default::default(), Vec3::ZERO, 0.0);
        let yaw0 = s.camera.yaw;

        // Zero-tick frame (dt < 1/120 s): pending events stay queued, no edges fire.
        s.push(RawInput::Key { code: "KeyC".into(), down: true });
        s.push(RawInput::Key { code: "KeyV".into(), down: true });
        let n0 = s.advance(0.002, &w, &none);
        assert_eq!(n0, 0);
        assert_eq!(s.tick, 0);
        assert!(s.pressed.is_empty());
        assert!(s.pressed_edges.is_empty());

        // Next frame crosses 1 tick: both edges fire on tick 0 in BTreeSet order.
        let n1 = s.advance(0.007, &w, &none);
        assert_eq!(n1, 1);
        assert_eq!(s.tick, 1);
        assert_eq!(s.pressed, vec!["cycle_cinematic".to_string(), "toggle_camera".to_string()]);
        assert_eq!(
            s.pressed_edges,
            vec![(0, "cycle_cinematic".to_string()), (0, "toggle_camera".to_string())]
        );

        // Multi-tick batch while keys remain held: no duplicate edges, and camera_input=false
        // suppresses mouse look while camera_input=true applies it.
        s.camera_input = false;
        s.push(RawInput::MouseMotion { dx: 80.0, dy: 0.0 });
        let n2 = s.advance(0.017, &w, &none);
        assert!(n2 >= 2, "expected multi-tick batch, got {n2}");
        assert!(s.pressed_edges.is_empty(), "held keys must not re-fire edges");
        assert_eq!(s.camera.yaw, yaw0, "camera_input=false must suppress orbit turn");

        s.camera_input = true;
        s.push(RawInput::MouseMotion { dx: 80.0, dy: 0.0 });
        let n3 = s.advance(0.009, &w, &none);
        assert!(n3 >= 1);
        assert!(
            (s.camera.yaw - yaw0).abs() > 0.1,
            "camera_input=true must apply orbit turn"
        );
    }
}
