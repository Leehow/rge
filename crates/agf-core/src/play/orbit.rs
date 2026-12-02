//! Third-person orbit camera (ADR-028): yaw/pitch/distance around a pivot above the character,
//! pushed in by occluders, eased back out, kept above the ground. FOV and distances are data.
use glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OrbitParams {
    pub fov_deg: f32,
    pub distance_m: f32,
    pub min_distance_m: f32,
    pub max_distance_m: f32,
    /// Pivot height above the feet.
    pub pivot_height_m: f32,
    /// Shoulder offset (to the right of the view, metres).
    pub shoulder_m: f32,
    pub min_pitch_deg: f32,
    pub max_pitch_deg: f32,
    pub start_pitch_deg: f32,
    /// Pivot follow smoothing time constant (s).
    pub follow_s: f32,
    /// Time constant for easing back out after an occluder push-in (s).
    pub recover_s: f32,
    /// Clearance kept from occluders and the ground (m).
    pub clearance_m: f32,
    /// Hide the character when the eye comes closer than this to its head (m).
    pub hide_character_within_m: f32,
}
impl Default for OrbitParams {
    fn default() -> Self {
        Self {
            fov_deg: 55.0,
            distance_m: 5.0,
            min_distance_m: 1.2,
            max_distance_m: 14.0,
            pivot_height_m: 1.55,
            shoulder_m: 0.35,
            min_pitch_deg: -70.0,
            max_pitch_deg: 35.0,
            start_pitch_deg: -12.0,
            follow_s: 0.08,
            recover_s: 0.35,
            clearance_m: 0.25,
            hide_character_within_m: 0.6,
        }
    }
}

/// Camera state. `yaw` 0 looks along +Z; pitch negative looks down.
#[derive(Clone, Debug, PartialEq)]
pub struct OrbitCamera {
    pub params: OrbitParams,
    pub yaw: f32,
    pub pitch: f32,
    /// Wanted distance (wheel).
    pub distance: f32,
    /// Distance in use after occlusion.
    pub current: f32,
    pub pivot: Vec3,
    pub eye: Vec3,
}

/// What the camera collides with: returns the hit fraction of segment a -> b.
pub type Occluder<'a> = &'a dyn Fn(Vec3, Vec3) -> Option<f32>;

impl OrbitCamera {
    pub fn new(params: OrbitParams, yaw: f32, feet: Vec3) -> Self {
        let pivot = feet + Vec3::Y * params.pivot_height_m;
        let mut c = Self {
            yaw,
            pitch: params.start_pitch_deg.to_radians(),
            distance: params.distance_m,
            current: params.distance_m,
            pivot,
            eye: pivot,
            params,
        };
        c.eye = c.desired_eye(c.current);
        c
    }
    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), self.yaw.cos() * self.pitch.cos())
    }
    fn desired_eye(&self, dist: f32) -> Vec3 {
        let right = Vec3::new(-self.yaw.cos(), 0.0, self.yaw.sin());
        self.pivot + right * self.params.shoulder_m - self.forward() * dist
    }
    /// Look target (a point ahead of the eye through the shoulder-offset pivot).
    pub fn target(&self) -> Vec3 {
        self.eye + self.forward() * self.current.max(1.0)
    }
    /// Turn and zoom from input (`look` radians, `zoom` wheel lines) and follow `feet`.
    pub fn update(&mut self, look: [f32; 2], zoom_lines: f32, zoom_step: f32, feet: Vec3, dt: f32, occluder: Occluder, ground: &dyn Fn(f32, f32) -> f32) {
        let p = &self.params;
        // Positive look = turn right. Yaw grows toward +X, which is to the left of a +Z view
        // (right = forward x up = -X), so turning right decreases yaw.
        self.yaw -= look[0];
        self.pitch = (self.pitch + look[1]).clamp(p.min_pitch_deg.to_radians(), p.max_pitch_deg.to_radians());
        if zoom_lines != 0.0 {
            self.distance = (self.distance * (1.0 - zoom_step * zoom_lines)).clamp(p.min_distance_m, p.max_distance_m);
        }
        let goal = feet + Vec3::Y * p.pivot_height_m;
        let a = if p.follow_s > 0.0 { 1.0 - (-dt / p.follow_s).exp() } else { 1.0 };
        self.pivot = self.pivot.lerp(goal, a);
        // Occlusion: pull straight in to the first hit, ease back out.
        let want = self.desired_eye(self.distance);
        let allowed = match occluder(self.pivot, want) {
            Some(f) => (f * self.distance - p.clearance_m).max(p.min_distance_m.min(0.4)),
            None => self.distance,
        };
        if allowed < self.current {
            self.current = allowed;
        } else {
            let b = if p.recover_s > 0.0 { 1.0 - (-dt / p.recover_s).exp() } else { 1.0 };
            self.current += (allowed - self.current) * b;
        }
        let mut eye = self.desired_eye(self.current);
        let floor = ground(eye.x, eye.z) + p.clearance_m;
        if eye.y < floor {
            eye.y = floor;
        }
        self.eye = eye;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: Vec3, _: Vec3) -> Option<f32> {
        None
    }

    #[test]
    fn follows_at_distance_behind_the_view() {
        let mut c = OrbitCamera::new(OrbitParams { shoulder_m: 0.0, follow_s: 0.0, ..Default::default() }, 0.0, Vec3::ZERO);
        c.update([0.0, 0.0], 0.0, 0.1, Vec3::ZERO, 1.0 / 60.0, &none, &|_, _| -100.0);
        // Yaw 0 looks along +Z, so the eye is behind (negative z) the pivot.
        assert!(c.eye.z < -3.0, "{:?}", c.eye);
        assert!((c.eye.distance(c.pivot) - 5.0).abs() < 1e-3);
    }

    #[test]
    fn occluder_pushes_in_then_recovers_smoothly() {
        let p = OrbitParams { shoulder_m: 0.0, follow_s: 0.0, ..Default::default() };
        let mut c = OrbitCamera::new(p, 0.0, Vec3::ZERO);
        let wall = |_: Vec3, _: Vec3| Some(0.5);
        c.update([0.0, 0.0], 0.0, 0.1, Vec3::ZERO, 1.0 / 60.0, &wall, &|_, _| -100.0);
        assert!((c.current - (0.5 * 5.0 - 0.25)).abs() < 1e-4, "push-in is immediate: {}", c.current);
        c.update([0.0, 0.0], 0.0, 0.1, Vec3::ZERO, 1.0 / 60.0, &none, &|_, _| -100.0);
        assert!(c.current < 4.5, "eases out, does not snap: {}", c.current);
        for _ in 0..240 {
            c.update([0.0, 0.0], 0.0, 0.1, Vec3::ZERO, 1.0 / 60.0, &none, &|_, _| -100.0);
        }
        assert!((c.current - 5.0).abs() < 1e-2);
    }

    #[test]
    fn stays_above_ground_and_pitch_is_clamped() {
        let mut c = OrbitCamera::new(OrbitParams::default(), 0.0, Vec3::ZERO);
        c.update([0.0, 3.0], 0.0, 0.1, Vec3::ZERO, 1.0 / 60.0, &none, &|_, _| 0.0);
        assert!((c.pitch - 35f32.to_radians()).abs() < 1e-5);
        assert!(c.eye.y >= 0.25 - 1e-5);
    }

    #[test]
    fn mouse_right_turns_the_view_right() {
        let mut c = OrbitCamera::new(OrbitParams { shoulder_m: 0.0, follow_s: 0.0, ..Default::default() }, 0.0, Vec3::ZERO);
        let right_before = Vec3::new(-c.yaw.cos(), 0.0, c.yaw.sin());
        c.update([0.3, 0.0], 0.0, 0.1, Vec3::ZERO, 0.016, &none, &|_, _| -9.0);
        // The new forward leans toward the old right.
        assert!(c.forward().dot(right_before) > 0.2, "{:?}", c.forward());
    }

    #[test]
    fn zoom_is_clamped() {
        let mut c = OrbitCamera::new(OrbitParams::default(), 0.0, Vec3::ZERO);
        c.update([0.0, 0.0], 100.0, 0.1, Vec3::ZERO, 0.016, &none, &|_, _| -9.0);
        assert_eq!(c.distance, 1.2);
    }
}
