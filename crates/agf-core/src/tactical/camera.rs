//! `tactical_orbit` camera (contract §2): follows the selection (smoothed), free pan with keys
//! and screen edges (detaches; re-centre re-attaches), yaw by keys or middle-drag, zoom by
//! wheel from about 3 m over the shoulder to about 40 m tactical, pitch tied to zoom by a curve
//! in data. Camera collision is a sphere cast from the target against the terrain only; walls,
//! roofs and canopies between the camera and the selected characters are not collided with but
//! faded (the client dithers them; picking ignores them).
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TacticalCameraParams {
    /// Distance range (m): close over-the-shoulder .. high tactical.
    pub zoom_m: [f32; 2],
    /// Pitch (degrees below the horizon) at zoom distances, piecewise linear.
    pub pitch_deg_at_zoom: Vec<[f32; 2]>,
    pub start_zoom_m: f32,
    pub start_yaw_deg: f32,
    pub pan_speed_m_s: f32,
    /// Cursor within this many pixels of the screen edge pans.
    pub edge_pan_px: f32,
    pub rotate_deg_s: f32,
    /// Degrees per pixel of middle-drag.
    pub drag_deg_per_px: f32,
    /// Zoom factor per wheel line.
    pub zoom_per_line: f32,
    /// Target follow smoothing (s).
    pub smooth_s: f32,
    /// Look-at height above the selection's feet (m).
    pub target_height_m: f32,
    pub fov_deg: f32,
    /// `dither` or `cutaway` (how the client hides occluders).
    pub occluder_fade: String,
    /// Occluders within this radius of the eye-to-character line fade (m).
    pub fade_radius_m: f32,
    /// Seconds to fade an occluder out / back in.
    pub fade_s: f32,
    /// Opacity a faded occluder keeps (dither density).
    pub faded_alpha: f32,
    /// Clearance kept above the terrain (m).
    pub clearance_m: f32,
}
impl Default for TacticalCameraParams {
    fn default() -> Self {
        Self {
            zoom_m: [3.0, 40.0],
            pitch_deg_at_zoom: vec![[3.0, 12.0], [12.0, 38.0], [40.0, 58.0]],
            start_zoom_m: 14.0,
            start_yaw_deg: 0.0,
            pan_speed_m_s: 18.0,
            edge_pan_px: 12.0,
            rotate_deg_s: 90.0,
            drag_deg_per_px: 0.25,
            zoom_per_line: 0.12,
            smooth_s: 0.15,
            target_height_m: 1.2,
            fov_deg: 50.0,
            occluder_fade: "dither".into(),
            fade_radius_m: 0.9,
            fade_s: 0.2,
            faded_alpha: 0.18,
            clearance_m: 0.6,
        }
    }
}
impl TacticalCameraParams {
    /// Pitch below the horizon (radians) at a zoom distance.
    pub fn pitch_at(&self, zoom: f32) -> f32 {
        let c = &self.pitch_deg_at_zoom;
        let deg = match c.len() {
            0 => 35.0,
            1 => c[0][1],
            _ => {
                if zoom <= c[0][0] {
                    c[0][1]
                } else if zoom >= c[c.len() - 1][0] {
                    c[c.len() - 1][1]
                } else {
                    let i = c.windows(2).position(|w| zoom >= w[0][0] && zoom <= w[1][0]).unwrap_or(0);
                    let (a, b) = (c[i], c[i + 1]);
                    let u = (zoom - a[0]) / (b[0] - a[0]).max(1e-6);
                    a[1] + (b[1] - a[1]) * u
                }
            }
        };
        deg.to_radians()
    }
}

/// An occluder the camera may fade: a scene shape's world AABB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occluder {
    pub shape: usize,
    pub lo: Vec3,
    pub hi: Vec3,
}

/// What moves the camera this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraInput {
    /// Key pan in view space: x right, y forward (-1..1).
    pub pan: Vec2,
    /// Key rotate (-1..1, positive turns right).
    pub rotate: f32,
    /// Middle-drag pixels this tick (x).
    pub drag_px: f32,
    pub wheel_lines: f32,
    /// Cursor position and viewport size for edge pan.
    pub cursor: Option<Vec2>,
    pub viewport: Vec2,
    pub recenter: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TacticalCamera {
    pub params: TacticalCameraParams,
    /// Focus point on the ground.
    pub target: Vec3,
    pub yaw: f32,
    pub zoom: f32,
    /// Distance in use after terrain collision.
    pub current: f32,
    pub eye: Vec3,
    /// Following the selection (false after a free pan).
    pub attached: bool,
    /// Opacity per faded shape (1 = fully visible; entries leave when back to 1).
    pub fades: Vec<(usize, f32)>,
    /// Extra pitch (radians) raised while the terrain hides the subject's feet.
    pub pitch_boost: f32,
}

impl TacticalCamera {
    pub fn new(params: TacticalCameraParams, target: Vec3) -> Self {
        let zoom = params.start_zoom_m.clamp(params.zoom_m[0], params.zoom_m[1]);
        let mut c = Self { yaw: params.start_yaw_deg.to_radians(), zoom, current: zoom, target, eye: target, attached: true, fades: Vec::new(), pitch_boost: 0.0, params };
        c.eye = c.eye_at(c.current);
        c
    }
    /// Look target (the focus raised to the character's chest).
    pub fn look_at(&self) -> Vec3 {
        self.target + Vec3::Y * self.params.target_height_m
    }
    pub fn pitch(&self) -> f32 {
        (self.params.pitch_at(self.zoom) + self.pitch_boost).min(80f32.to_radians())
    }
    /// Unit view direction (eye toward the look target).
    pub fn forward(&self) -> Vec3 {
        let p = self.pitch();
        Vec3::new(self.yaw.sin() * p.cos(), -p.sin(), self.yaw.cos() * p.cos())
    }
    /// Ground-plane forward and right of the view.
    pub fn ground_axes(&self) -> (Vec2, Vec2) {
        let f = Vec2::new(self.yaw.sin(), self.yaw.cos());
        (f, Vec2::new(-f.y, f.x))
    }
    fn eye_at(&self, dist: f32) -> Vec3 {
        self.look_at() - self.forward() * dist
    }
    pub fn fov_rad(&self) -> f32 {
        self.params.fov_deg.to_radians()
    }

    /// One tick. `follow`: the selection's centre (None: nothing selected). `ground` is the
    /// terrain height; `terrain_hit` is the camera sphere cast against the terrain only (fraction
    /// of the segment, as the orbit camera's occluder).
    pub fn update(&mut self, input: &CameraInput, follow: Option<Vec3>, dt: f32, ground: &dyn Fn(f32, f32) -> f32, terrain_hit: &dyn Fn(Vec3, Vec3) -> Option<f32>) {
        let p = self.params.clone();
        // Rotate: keys and middle-drag. Positive turns the view right (yaw decreases, as the
        // orbit camera).
        self.yaw -= input.rotate * p.rotate_deg_s.to_radians() * dt + input.drag_px * p.drag_deg_per_px.to_radians();
        if input.wheel_lines != 0.0 {
            self.zoom = (self.zoom * (1.0 - p.zoom_per_line).powf(input.wheel_lines)).clamp(p.zoom_m[0], p.zoom_m[1]);
        }
        // Pan: keys plus screen edges; any pan detaches from the selection.
        let mut pan = input.pan;
        // Edge pan only while the cursor is inside the view (a cursor that left the window
        // does not scroll it).
        if let Some(c) = input.cursor
            && input.viewport.x > 0.0
            && p.edge_pan_px > 0.0
            && c.x >= 0.0
            && c.y >= 0.0
            && c.x < input.viewport.x
            && c.y < input.viewport.y
        {
            let e = p.edge_pan_px;
            if c.x <= e {
                pan.x -= 1.0;
            } else if c.x >= input.viewport.x - 1.0 - e {
                pan.x += 1.0;
            }
            if c.y <= e {
                pan.y += 1.0;
            } else if c.y >= input.viewport.y - 1.0 - e {
                pan.y -= 1.0;
            }
        }
        if input.recenter {
            self.attached = true;
        }
        if pan.length_squared() > 1e-6 {
            self.attached = false;
            let (f, r) = self.ground_axes();
            // Pan speed grows with zoom so the tactical view crosses the map in a few seconds.
            let speed = p.pan_speed_m_s * (self.zoom / 20.0).clamp(0.35, 2.0);
            let d = (r * pan.x + f * pan.y).clamp_length_max(1.0) * speed * dt;
            self.target.x += d.x;
            self.target.z += d.y;
            self.target.y = ground(self.target.x, self.target.z);
        } else if self.attached
            && let Some(goal) = follow
        {
            let a = if p.smooth_s > 0.0 { 1.0 - (-dt / p.smooth_s).exp() } else { 1.0 };
            self.target = self.target.lerp(goal, a);
        }
        // Terrain collision: pull straight in to the first terrain hit, ease back out.
        let want = self.eye_at(self.zoom);
        let allowed = match terrain_hit(self.look_at(), want) {
            Some(f) => (f * self.zoom - p.clearance_m).max(p.zoom_m[0].min(2.0)),
            None => self.zoom,
        };
        if allowed < self.current {
            self.current = allowed;
        } else {
            let b = 1.0 - (-dt / 0.3f32).exp();
            self.current += (allowed - self.current) * b;
        }
        // Terrain cannot fade: when it hides the subject's feet from the eye, raise the pitch
        // (at once) until it does not; lower it back slowly.
        let feet = self.target + Vec3::Y * 0.3;
        let mut want_boost = 0.0;
        let base = self.pitch_boost;
        for k in 0..=6 {
            self.pitch_boost = k as f32 * 6f32.to_radians();
            let e = self.eye_at(self.current);
            if terrain_hit(e, feet).is_none_or(|f| f > 0.97) {
                want_boost = self.pitch_boost;
                break;
            }
            want_boost = self.pitch_boost;
        }
        self.pitch_boost = if want_boost >= base { want_boost } else { base + (want_boost - base) * (1.0 - (-dt / 0.6f32).exp()) };
        let mut eye = self.eye_at(self.current);
        let floor = ground(eye.x, eye.z) + p.clearance_m;
        if eye.y < floor {
            eye.y = floor;
        }
        self.eye = eye;
    }

    /// Update occluder fades: every occluder whose box comes within `fade_radius_m` of a
    /// segment from the eye to a subject's chest fades toward `faded_alpha`; others recover.
    /// Returns the shapes currently faded below 0.99.
    pub fn update_fades(&mut self, subjects: &[Vec3], occluders: &[Occluder], dt: f32) -> Vec<usize> {
        step_fades(self.eye, subjects, occluders, &self.params, &mut self.fades, dt)
    }
    pub fn fade_of(&self, shape: usize) -> f32 {
        self.fades.iter().find(|(k, _)| *k == shape).map_or(1.0, |f| f.1)
    }
}

/// Step a fade table `(shape_index, alpha)` against `occluders` from `eye` toward `subjects`.
/// Shared by the camera's collision-aligned occluder list and the client's live LOD/forest tail.
pub fn step_fades(eye: Vec3, subjects: &[Vec3], occluders: &[Occluder], p: &TacticalCameraParams, fades: &mut Vec<(usize, f32)>, dt: f32) -> Vec<usize> {
    let mut want: Vec<usize> = Vec::new();
    for s in subjects {
        // Lines to the knees and to the chest: low walls and fences hide the legs.
        let aims = [*s + Vec3::Y * 0.35, *s + Vec3::Y * 1.1];
        for o in occluders {
            let lo = o.lo - Vec3::splat(p.fade_radius_m);
            let hi = o.hi + Vec3::splat(p.fade_radius_m);
            if aims.iter().any(|a| segment_box(eye, *a, lo, hi).is_some()) && !want.contains(&o.shape) {
                want.push(o.shape);
            }
        }
    }
    let step = if p.fade_s > 0.0 { dt / p.fade_s } else { 1.0 };
    let floor = p.faded_alpha.clamp(0.0, 1.0);
    for s in &want {
        if !fades.iter().any(|(k, _)| k == s) {
            fades.push((*s, 1.0));
        }
    }
    for (k, a) in fades.iter_mut() {
        if want.contains(k) {
            *a = (*a - step * (1.0 - floor)).max(floor);
        } else {
            *a = (*a + step * (1.0 - floor)).min(1.0);
        }
    }
    fades.retain(|(_, a)| *a < 0.999);
    fades.sort_by_key(|(k, _)| *k);
    fades.iter().filter(|(_, a)| *a < 0.99).map(|(k, _)| *k).collect()
}

/// Entry fraction of segment a -> b into box lo..hi.
pub fn segment_box(a: Vec3, b: Vec3, lo: Vec3, hi: Vec3) -> Option<f32> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if a[k] < lo[k] || a[k] > hi[k] {
                return None;
            }
        } else {
            let (mut u0, mut u1) = ((lo[k] - a[k]) / d[k], (hi[k] - a[k]) / d[k]);
            if u0 > u1 {
                std::mem::swap(&mut u0, &mut u1);
            }
            t0 = t0.max(u0);
            t1 = t1.min(u1);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_follows_the_zoom_curve() {
        let p = TacticalCameraParams { pitch_deg_at_zoom: vec![[3.0, 12.0], [40.0, 58.0]], ..Default::default() };
        assert!((p.pitch_at(3.0).to_degrees() - 12.0).abs() < 1e-4);
        assert!((p.pitch_at(40.0).to_degrees() - 58.0).abs() < 1e-4);
        assert!((p.pitch_at(21.5).to_degrees() - 35.0).abs() < 1e-3);
        assert!((p.pitch_at(100.0).to_degrees() - 58.0).abs() < 1e-4);
    }

    #[test]
    fn follows_pans_detaches_and_recenters() {
        let mut c = TacticalCamera::new(TacticalCameraParams { smooth_s: 0.0, ..Default::default() }, Vec3::ZERO);
        let flat = |_: f32, _: f32| 0.0;
        let none = |_: Vec3, _: Vec3| None;
        let inp = CameraInput { viewport: Vec2::new(1920.0, 1080.0), ..Default::default() };
        c.update(&inp, Some(Vec3::new(5.0, 0.0, 5.0)), 1.0 / 120.0, &flat, &none);
        assert!(c.target.distance(Vec3::new(5.0, 0.0, 5.0)) < 1e-4);
        let pan = CameraInput { pan: Vec2::new(1.0, 0.0), ..inp };
        for _ in 0..60 {
            c.update(&pan, Some(Vec3::new(5.0, 0.0, 5.0)), 1.0 / 120.0, &flat, &none);
        }
        assert!(!c.attached);
        assert!(c.target.distance(Vec3::new(5.0, 0.0, 5.0)) > 1.0);
        c.update(&CameraInput { recenter: true, ..inp }, Some(Vec3::new(5.0, 0.0, 5.0)), 1.0 / 120.0, &flat, &none);
        assert!(c.attached && c.target.distance(Vec3::new(5.0, 0.0, 5.0)) < 1e-4);
        // Edge pan: the cursor at the right edge pans right.
        let t0 = c.target;
        c.update(&CameraInput { cursor: Some(Vec2::new(1919.0, 500.0)), ..inp }, None, 0.1, &flat, &none);
        assert!(!c.attached && c.target.distance(t0) > 0.1);
    }

    #[test]
    fn zoom_is_clamped_and_terrain_pushes_in() {
        let mut c = TacticalCamera::new(TacticalCameraParams::default(), Vec3::ZERO);
        let flat = |_: f32, _: f32| 0.0;
        let inp = CameraInput { wheel_lines: 100.0, viewport: Vec2::new(100.0, 100.0), ..Default::default() };
        c.update(&inp, None, 0.01, &flat, &|_, _| None);
        assert!((c.zoom - 3.0).abs() < 1e-4);
        let inp = CameraInput { wheel_lines: -100.0, viewport: Vec2::new(100.0, 100.0), ..Default::default() };
        c.update(&inp, None, 0.01, &flat, &|_, _| Some(0.5));
        assert!((c.zoom - 40.0).abs() < 1e-3);
        assert!(c.current < 21.0, "{}", c.current);
    }

    #[test]
    fn occluders_on_the_line_fade_and_recover() {
        let mut c = TacticalCamera::new(TacticalCameraParams { smooth_s: 0.0, fade_s: 0.1, ..Default::default() }, Vec3::ZERO);
        c.update(&CameraInput::default(), Some(Vec3::ZERO), 0.01, &|_, _| 0.0, &|_, _| None);
        // A wall between the eye (behind, -z, above) and the subject.
        let mid = c.eye.lerp(Vec3::Y, 0.5);
        let wall = Occluder { shape: 7, lo: mid - Vec3::new(3.0, 1.0, 0.2), hi: mid + Vec3::new(3.0, 1.0, 0.2) };
        let side = Occluder { shape: 9, lo: Vec3::new(30.0, 0.0, 30.0), hi: Vec3::new(31.0, 5.0, 31.0) };
        let mut faded = vec![];
        for _ in 0..30 {
            faded = c.update_fades(&[Vec3::ZERO], &[wall, side], 0.01);
        }
        assert_eq!(faded, vec![7]);
        assert!((c.fade_of(7) - c.params.faded_alpha).abs() < 1e-4);
        for _ in 0..30 {
            faded = c.update_fades(&[Vec3::ZERO], &[side], 0.01);
        }
        assert!(faded.is_empty() && c.fade_of(7) == 1.0);
    }
}
