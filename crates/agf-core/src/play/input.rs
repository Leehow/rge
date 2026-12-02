//! Input map as data (`agf-input-map/0.1`) and the single input path of the demo (ADR-028).
//!
//! Native window events, a recorded benchmark path and test injection all become [`RawInput`]
//! values and go through the same [`InputMapper`]; the mapper turns them into one
//! [`InputFrame`] per simulation tick. Key names are winit `KeyCode` names (`KeyW`,
//! `ShiftLeft`, `F1`, `Space`); mouse buttons `Left/Right/Middle`; gamepad names follow the
//! common south/east/west/north layout (`South`, `LeftStickX`, `RightTrigger`...).
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const INPUT_MAP_SCHEMA: &str = "agf-input-map/0.1";

/// One physical input event, as the window (or a replay file, or a test) delivers it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawInput {
    Key { code: String, down: bool },
    MouseButton { button: String, down: bool },
    /// Relative mouse motion in physical pixels.
    MouseMotion { dx: f32, dy: f32 },
    /// Wheel in lines (positive = away from the user).
    Wheel { lines: f32 },
    PadButton { button: String, down: bool },
    /// Gamepad axis in -1..1 (triggers 0..1).
    PadAxis { axis: String, value: f32 },
    /// Window focus; losing it releases everything so nothing sticks.
    Focus { focused: bool },
}

/// `agf-input-map/0.1`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputMap {
    pub schema: String,
    /// Digital actions -> bindings (`key:KeyW`, `mouse:Right`, `pad:South`).
    pub buttons: BTreeMap<String, Vec<String>>,
    /// Analog axes -> bindings: `pad_axis:LeftStickX`, or `-key:KeyA` / `+key:KeyD` pairs.
    #[serde(default)]
    pub axes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub mouse: MouseSettings,
    #[serde(default)]
    pub gamepad: PadSettings,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MouseSettings {
    /// Camera turn per pixel of motion (degrees).
    pub look_deg_per_px: f32,
    pub invert_y: bool,
    /// Only turn the camera while this button is held (`None` = always, cursor grabbed).
    pub look_button: Option<String>,
    /// Zoom step per wheel line (fraction of the distance).
    pub zoom_per_line: f32,
}
impl Default for MouseSettings {
    fn default() -> Self {
        Self { look_deg_per_px: 0.15, invert_y: false, look_button: None, zoom_per_line: 0.1 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PadSettings {
    pub deadzone: f32,
    /// Right-stick camera turn rate at full deflection (degrees / s).
    pub look_deg_s: f32,
    pub invert_y: bool,
}
impl Default for PadSettings {
    fn default() -> Self {
        Self { deadzone: 0.15, look_deg_s: 160.0, invert_y: false }
    }
}

/// What the simulation consumes each tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InputFrame {
    /// Movement intent in camera space: x = right, y = forward; length <= 1.
    pub move_xy: [f32; 2],
    /// Camera turn this tick (radians): yaw (positive = turn right), pitch (positive = look up).
    pub look: [f32; 2],
    /// Zoom (wheel lines this tick).
    pub zoom: f32,
    /// Digital actions held this tick.
    pub held: BTreeSet<String>,
    /// Digital actions that went down this tick (edges).
    pub pressed: BTreeSet<String>,
}
impl InputFrame {
    pub fn holds(&self, action: &str) -> bool {
        self.held.contains(action)
    }
    pub fn pressed(&self, action: &str) -> bool {
        self.pressed.contains(action)
    }
}

impl InputMap {
    pub fn from_json(bytes: &[u8]) -> anyhow::Result<Self> {
        let m: Self = serde_json::from_slice(bytes)?;
        m.validate()?;
        Ok(m)
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.schema == INPUT_MAP_SCHEMA, "input map schema `{}` (expected {INPUT_MAP_SCHEMA})", self.schema);
        for (action, binds) in &self.buttons {
            for b in binds {
                let (src, name) = b.split_once(':').ok_or_else(|| anyhow::anyhow!("{action}: binding `{b}` needs `source:name`"))?;
                anyhow::ensure!(matches!(src, "key" | "mouse" | "pad"), "{action}: unknown source `{src}` in `{b}`");
                anyhow::ensure!(!name.is_empty(), "{action}: empty name in `{b}`");
            }
        }
        for (axis, binds) in &self.axes {
            for b in binds {
                let body = b.trim_start_matches(['+', '-']);
                let (src, name) = body.split_once(':').ok_or_else(|| anyhow::anyhow!("{axis}: binding `{b}` needs `source:name`"))?;
                anyhow::ensure!(matches!(src, "key" | "pad" | "pad_axis"), "{axis}: unknown source `{src}` in `{b}`");
                anyhow::ensure!(!name.is_empty(), "{axis}: empty name in `{b}`");
                if src != "pad_axis" {
                    anyhow::ensure!(b.starts_with(['+', '-']), "{axis}: digital axis binding `{b}` needs a + or - sign");
                }
            }
        }
        anyhow::ensure!((0.0..1.0).contains(&self.gamepad.deadzone), "gamepad.deadzone must be 0..1");
        Ok(())
    }
}

/// Folds raw events into per-tick frames with the map.
#[derive(Clone, Debug)]
pub struct InputMapper {
    pub map: InputMap,
    /// Held physical inputs (`key:KeyW`, `mouse:Right`, `pad:South`).
    down: BTreeSet<String>,
    pad_axes: BTreeMap<String, f32>,
    mouse: [f32; 2],
    wheel: f32,
    prev_held: BTreeSet<String>,
}

impl InputMapper {
    pub fn new(map: InputMap) -> Self {
        Self { map, down: BTreeSet::new(), pad_axes: BTreeMap::new(), mouse: [0.0; 2], wheel: 0.0, prev_held: BTreeSet::new() }
    }
    pub fn event(&mut self, e: &RawInput) {
        let set = |down: &mut BTreeSet<String>, id: String, on: bool| {
            if on {
                down.insert(id);
            } else {
                down.remove(&id);
            }
        };
        match e {
            RawInput::Key { code, down } => set(&mut self.down, format!("key:{code}"), *down),
            RawInput::MouseButton { button, down } => set(&mut self.down, format!("mouse:{button}"), *down),
            RawInput::PadButton { button, down } => set(&mut self.down, format!("pad:{button}"), *down),
            RawInput::MouseMotion { dx, dy } => {
                self.mouse[0] += dx;
                self.mouse[1] += dy;
            }
            RawInput::Wheel { lines } => self.wheel += lines,
            RawInput::PadAxis { axis, value } => {
                self.pad_axes.insert(axis.clone(), value.clamp(-1.0, 1.0));
            }
            RawInput::Focus { focused } => {
                if !focused {
                    self.down.clear();
                    self.pad_axes.clear();
                    self.mouse = [0.0; 2];
                }
            }
        }
    }
    /// Current mapped button state, before folding the packet into an InputFrame.
    pub(crate) fn button_down(&self, action: &str) -> bool {
        self.map.buttons.get(action).is_some_and(|bindings| {
            bindings.iter().any(|binding| self.down.contains(binding))
        })
    }
    fn axis(&self, name: &str) -> f32 {
        let dz = self.map.gamepad.deadzone;
        let mut v = 0.0f32;
        for b in self.map.axes.get(name).into_iter().flatten() {
            let sign = if b.starts_with('-') { -1.0 } else { 1.0 };
            let body = b.trim_start_matches(['+', '-']);
            match body.split_once(':') {
                Some(("pad_axis", a)) => {
                    let raw = self.pad_axes.get(a).copied().unwrap_or(0.0);
                    let mag = ((raw.abs() - dz) / (1.0 - dz)).max(0.0);
                    v += sign * raw.signum() * mag;
                }
                Some(_) if self.down.contains(body) => v += sign,
                _ => {}
            }
        }
        v.clamp(-1.0, 1.0)
    }
    /// Close the tick: produce the frame for `dt` seconds and reset the per-tick accumulators.
    pub fn frame(&mut self, dt: f32) -> InputFrame {
        let held: BTreeSet<String> = self
            .map
            .buttons
            .iter()
            .filter(|(_, binds)| binds.iter().any(|b| self.down.contains(b)))
            .map(|(a, _)| a.clone())
            .collect();
        let pressed = held.difference(&self.prev_held).cloned().collect();
        let mut mv = [self.axis("move_x"), self.axis("move_y")];
        let len = (mv[0] * mv[0] + mv[1] * mv[1]).sqrt();
        if len > 1.0 {
            mv = [mv[0] / len, mv[1] / len];
        }
        let m = &self.map.mouse;
        let mouse_on = m.look_button.as_ref().is_none_or(|b| self.down.contains(b));
        let px = m.look_deg_per_px.to_radians();
        let mut look = if mouse_on {
            [self.mouse[0] * px, -self.mouse[1] * px * if m.invert_y { -1.0 } else { 1.0 }]
        } else {
            [0.0; 2]
        };
        let pad = self.map.gamepad.look_deg_s.to_radians() * dt;
        look[0] += self.axis("look_x") * pad;
        look[1] += self.axis("look_y") * pad * if self.map.gamepad.invert_y { -1.0 } else { 1.0 };
        let frame = InputFrame { move_xy: mv, look, zoom: self.wheel, pressed, held: held.clone() };
        self.mouse = [0.0; 2];
        self.wheel = 0.0;
        self.prev_held = held;
        frame
    }
}

/// A recorded input path: raw events stamped with the simulation tick they arrived before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InputRecording {
    pub schema: String,
    pub tick_hz: f32,
    pub events: Vec<(u64, RawInput)>,
    /// Ticks to run after the last event.
    #[serde(default)]
    pub tail_ticks: u64,
}
pub const RECORDING_SCHEMA: &str = "agf-input-recording/0.1";

impl InputRecording {
    pub fn length_ticks(&self) -> u64 {
        self.events.last().map_or(0, |e| e.0) + self.tail_ticks
    }
    /// Events due at `tick` (the slice is in tick order).
    pub fn at(&self, tick: u64) -> impl Iterator<Item = &RawInput> {
        let a = self.events.partition_point(|e| e.0 < tick);
        let b = self.events.partition_point(|e| e.0 <= tick);
        self.events[a..b].iter().map(|e| &e.1)
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.schema == RECORDING_SCHEMA, "recording schema `{}`", self.schema);
        anyhow::ensure!(self.tick_hz >= 30.0, "tick_hz must be >= 30");
        anyhow::ensure!(self.events.windows(2).all(|w| w[0].0 <= w[1].0), "events must be in tick order");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> InputMap {
        InputMap::from_json(
            br#"{"schema":"agf-input-map/0.1",
                "buttons":{"run":["key:ShiftLeft","pad:LeftShoulder"],"respawn":["key:KeyR"]},
                "axes":{"move_x":["-key:KeyA","+key:KeyD","pad_axis:LeftStickX"],
                        "move_y":["-key:KeyS","+key:KeyW","-pad_axis:LeftStickY"]},
                "gamepad":{"deadzone":0.2}}"#,
        )
        .unwrap()
    }

    #[test]
    fn parses_and_rejects_bad_maps() {
        assert_eq!(map().buttons["run"].len(), 2);
        let bad = br#"{"schema":"agf-input-map/0.1","buttons":{"x":["keyboard:W"]}}"#;
        assert!(InputMap::from_json(bad).is_err());
        let unsigned = br#"{"schema":"agf-input-map/0.1","buttons":{},"axes":{"move_x":["key:KeyA"]}}"#;
        assert!(InputMap::from_json(unsigned).is_err());
        let schema = br#"{"schema":"agf-input-map/9","buttons":{}}"#;
        assert!(InputMap::from_json(schema).is_err());
        let unknown = br#"{"schema":"agf-input-map/0.1","buttons":{},"extra":1}"#;
        assert!(InputMap::from_json(unknown).is_err());
    }

    #[test]
    fn keys_and_pad_fold_into_frames_with_edges() {
        let mut m = InputMapper::new(map());
        m.event(&RawInput::Key { code: "KeyW".into(), down: true });
        m.event(&RawInput::Key { code: "KeyD".into(), down: true });
        m.event(&RawInput::Key { code: "ShiftLeft".into(), down: true });
        let f = m.frame(1.0 / 60.0);
        let len = (f.move_xy[0].powi(2) + f.move_xy[1].powi(2)).sqrt();
        assert!((len - 1.0).abs() < 1e-5, "diagonal is normalised");
        assert!(f.pressed("run") && f.holds("run"));
        let f = m.frame(1.0 / 60.0);
        assert!(f.holds("run") && !f.pressed("run"), "edge only once");
        m.event(&RawInput::Focus { focused: false });
        let f = m.frame(1.0 / 60.0);
        assert_eq!(f.move_xy, [0.0, 0.0]);
        assert!(!f.holds("run"));
        // Pad: inside the dead zone nothing moves; full deflection forward is +y.
        m.event(&RawInput::PadAxis { axis: "LeftStickY".into(), value: -0.1 });
        assert_eq!(m.frame(0.016).move_xy, [0.0, 0.0]);
        m.event(&RawInput::PadAxis { axis: "LeftStickY".into(), value: -1.0 });
        assert!((m.frame(0.016).move_xy[1] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn mouse_motion_turns_by_degrees_per_pixel() {
        let mut m = InputMapper::new(map());
        m.event(&RawInput::MouseMotion { dx: 100.0, dy: -20.0 });
        let f = m.frame(0.016);
        assert!((f.look[0] - 15f32.to_radians()).abs() < 1e-5);
        assert!((f.look[1] - 3f32.to_radians()).abs() < 1e-5);
        assert_eq!(m.frame(0.016).look, [0.0, 0.0], "motion is consumed");
    }

    #[test]
    fn recording_lookup_by_tick() {
        let r = InputRecording {
            schema: RECORDING_SCHEMA.into(),
            tick_hz: 60.0,
            events: vec![
                (0, RawInput::Key { code: "KeyW".into(), down: true }),
                (5, RawInput::Key { code: "KeyW".into(), down: false }),
                (5, RawInput::Wheel { lines: 1.0 }),
            ],
            tail_ticks: 10,
        };
        r.validate().unwrap();
        assert_eq!(r.at(5).count(), 2);
        assert_eq!(r.at(3).count(), 0);
        assert_eq!(r.length_ticks(), 15);
        let text = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<InputRecording>(&text).unwrap(), r);
    }
}
