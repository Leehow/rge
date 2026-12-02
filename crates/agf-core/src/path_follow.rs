//! Path follower (ADR-026): an actor moves along a centripetal Catmull-Rom spline at a set
//! speed (or the speed of its walk clip's root motion), faces along the tangent, and banks into
//! curves like a coordinated turn (`tan(bank) = v^2 * curvature / g`). The same evaluation feeds
//! the actor transform and, through [`MotionPath::bank_deg`], a flight driver's secondary motion.
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionPath {
    /// Control points (metres, world space); the curve passes through each.
    pub points: Vec<[f32; 3]>,
    /// Closed loop (the last point joins the first).
    #[serde(default)]
    pub closed: bool,
    /// Ground speed along the curve (m/s). `None`: the walk clip's root-motion speed.
    #[serde(default)]
    pub speed_m_s: Option<f32>,
    /// Arc-length offset at t = 0 (metres).
    #[serde(default)]
    pub start_m: f32,
    /// Multiplier on the coordinated-turn bank (0 = no banking, e.g. walkers).
    #[serde(default = "one")]
    pub bank_gain: f32,
    #[serde(default = "max_bank")]
    pub max_bank_deg: f32,
    /// Bank is averaged over this window (seconds) so it leads into and out of curves.
    #[serde(default = "smooth")]
    pub bank_smoothing_s: f32,
    /// Keep the actor upright (walkers): pitch from the tangent is dropped.
    #[serde(default)]
    pub level: bool,
}
fn one() -> f32 {
    1.0
}
fn max_bank() -> f32 {
    55.0
}
fn smooth() -> f32 {
    0.6
}

const GRAVITY: f32 = 9.81;
const SAMPLES_PER_SPAN: usize = 64;

/// A path with its arc-length table.
#[derive(Clone, Debug)]
pub struct PathFollower {
    pub desc: MotionPath,
    /// Arc length at each table sample and the sample's `(span, u)`.
    table: Vec<(f32, usize, f32)>,
    pub length: f32,
    speed: f32,
}

fn catmull(p: [Vec3; 4], u: f32) -> Vec3 {
    let d = |a: Vec3, b: Vec3| a.distance(b).sqrt().max(1e-4);
    let t1 = d(p[0], p[1]);
    let t2 = t1 + d(p[1], p[2]);
    let t3 = t2 + d(p[2], p[3]);
    let t = t1 + (t2 - t1) * u;
    let l = |a: Vec3, b: Vec3, ta: f32, tb: f32| a + (b - a) * ((t - ta) / (tb - ta));
    let a1 = l(p[0], p[1], 0.0, t1);
    let a2 = l(p[1], p[2], t1, t2);
    let a3 = l(p[2], p[3], t2, t3);
    let b1 = l(a1, a2, 0.0, t2);
    let b2 = l(a2, a3, t1, t3);
    l(b1, b2, t1, t2)
}

impl PathFollower {
    /// `clip_speed`: root-motion speed used when the path gives none.
    pub fn new(desc: MotionPath, clip_speed: Option<f32>) -> anyhow::Result<Self> {
        anyhow::ensure!(desc.points.len() >= 2, "motion path needs at least two points");
        anyhow::ensure!(desc.points.iter().flatten().all(|v| v.is_finite()), "motion path points must be finite");
        let speed = desc.speed_m_s.or(clip_speed).unwrap_or(0.0);
        anyhow::ensure!(speed.is_finite() && speed >= 0.0, "motion path speed must be >= 0");
        let mut f = Self { desc, table: Vec::new(), length: 0.0, speed };
        let spans = f.spans();
        let mut s = 0.0;
        let mut last = f.at(0, 0.0);
        f.table.push((0.0, 0, 0.0));
        for span in 0..spans {
            for k in 1..=SAMPLES_PER_SPAN {
                let u = k as f32 / SAMPLES_PER_SPAN as f32;
                let p = f.at(span, u);
                s += p.distance(last);
                last = p;
                f.table.push((s, span, u));
            }
        }
        f.length = s;
        anyhow::ensure!(s > 1e-4, "motion path has zero length");
        Ok(f)
    }
    pub fn speed(&self) -> f32 {
        self.speed
    }
    fn spans(&self) -> usize {
        let n = self.desc.points.len();
        if self.desc.closed { n } else { n - 1 }
    }
    fn point(&self, i: isize) -> Vec3 {
        let n = self.desc.points.len() as isize;
        let i = if self.desc.closed { i.rem_euclid(n) } else { i.clamp(0, n - 1) };
        Vec3::from(self.desc.points[i as usize])
    }
    fn at(&self, span: usize, u: f32) -> Vec3 {
        let i = span as isize;
        let mut p = [self.point(i - 1), self.point(i), self.point(i + 1), self.point(i + 2)];
        // Open ends: reflect so the end spans do not degenerate.
        if !self.desc.closed {
            if i == 0 {
                p[0] = 2.0 * p[1] - p[2];
            }
            if i + 2 >= self.desc.points.len() as isize {
                p[3] = 2.0 * p[2] - p[1];
            }
        }
        catmull(p, u)
    }
    /// Arc length at time `t` (wrapping when closed, clamped when open).
    pub fn distance(&self, t: f32) -> f32 {
        let s = self.desc.start_m + self.speed * t;
        if self.desc.closed { s.rem_euclid(self.length) } else { s.clamp(0.0, self.length) }
    }
    /// Position at arc length `s`.
    pub fn position_at(&self, s: f32) -> Vec3 {
        let i = self.table.partition_point(|e| e.0 < s).clamp(1, self.table.len() - 1);
        let (s0, sp0, u0) = self.table[i - 1];
        let (s1, sp1, u1) = self.table[i];
        let w = if s1 > s0 { ((s - s0) / (s1 - s0)).clamp(0.0, 1.0) } else { 0.0 };
        let (span, u) = if sp0 == sp1 { (sp0, u0 + (u1 - u0) * w) } else { (sp1, u1 * w) };
        self.at(span, u)
    }
    fn wrap(&self, s: f32) -> f32 {
        if self.desc.closed { s.rem_euclid(self.length) } else { s.clamp(0.0, self.length) }
    }
    /// Unit tangent and curvature vector (1/m) at arc length `s`.
    pub fn frame_at(&self, s: f32) -> (Vec3, Vec3) {
        let h = (self.length * 1e-3).clamp(0.05, 2.0);
        let a = self.position_at(self.wrap(s - h));
        let b = self.position_at(self.wrap(s));
        let c = self.position_at(self.wrap(s + h));
        let t = (c - a).normalize_or_zero();
        let k = (c - 2.0 * b + a) / (h * h);
        (t, k - t * t.dot(k))
    }
    /// Coordinated-turn bank (degrees; positive rolls the left side up, i.e. turning right)
    /// at time `t`, averaged over the smoothing window.
    pub fn bank_deg(&self, t: f32) -> f32 {
        if self.desc.bank_gain == 0.0 || self.speed == 0.0 {
            return 0.0;
        }
        let w = self.desc.bank_smoothing_s.max(0.0);
        let n = if w > 0.0 { 7 } else { 1 };
        let mut sum = 0.0;
        for i in 0..n {
            let dt = if n == 1 { 0.0 } else { w * (i as f32 / (n - 1) as f32 - 0.5) };
            let (tan, k) = self.frame_at(self.distance(t + dt));
            let left = Vec3::Y.cross(tan).normalize_or_zero();
            // Curvature toward the left side means a left turn: roll left side down (negative).
            let lateral = k.dot(left);
            sum += (-(self.speed * self.speed) * lateral / GRAVITY).atan();
        }
        let b = (sum / n as f32).to_degrees() * self.desc.bank_gain;
        b.clamp(-self.desc.max_bank_deg, self.desc.max_bank_deg)
    }
    /// Actor transform at `t`: the model's `model_forward` (rest facing) along the tangent,
    /// rolled by the bank (when `with_bank`), at the path position.
    pub fn transform(&self, t: f32, model_forward: Vec3, with_bank: bool) -> Mat4 {
        let s = self.distance(t);
        let p = self.position_at(s);
        let (mut tan, _) = self.frame_at(s);
        if self.desc.level {
            tan = Vec3::new(tan.x, 0.0, tan.z).normalize_or(Vec3::Z);
        }
        let mf = Vec3::new(model_forward.x, 0.0, model_forward.z).normalize_or(Vec3::Z);
        let align = Quat::from_rotation_arc(mf, Vec3::Z);
        let yaw = tan.x.atan2(tan.z);
        let pitch = -tan.y.clamp(-1.0, 1.0).asin();
        let roll = if with_bank { self.bank_deg(t).to_radians() } else { 0.0 };
        let q = Quat::from_euler(glam::EulerRot::YXZ, yaw, pitch, roll) * align;
        Mat4::from_rotation_translation(q, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(r: f32, n: usize, speed: f32) -> PathFollower {
        let points = (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                [r * a.cos(), 100.0, r * a.sin()]
            })
            .collect();
        PathFollower::new(
            MotionPath { points, closed: true, speed_m_s: Some(speed), start_m: 0.0, bank_gain: 1.0, max_bank_deg: 80.0, bank_smoothing_s: 0.0, level: false },
            None,
        )
        .unwrap()
    }

    #[test]
    fn closed_circle_length_speed_and_coordinated_bank() {
        let f = circle(50.0, 24, 20.0);
        assert!((f.length - std::f32::consts::TAU * 50.0).abs() < 2.0, "{}", f.length);
        // Constant speed: equal times give equal chord steps.
        let d = |t: f32| f.position_at(f.distance(t));
        let a = d(1.0).distance(d(1.1));
        let b = d(4.0).distance(d(4.1));
        assert!((a - b).abs() < 0.02 && (a - 2.0).abs() < 0.05, "{a} {b}");
        // tan(bank) = v^2 / (r g) = 400 / 490.5.
        let expected = (400.0f32 / (50.0 * GRAVITY)).atan().to_degrees();
        let bank = f.bank_deg(2.0).abs();
        assert!((bank - expected).abs() < 2.5, "{bank} vs {expected}");
        // A straight path does not bank.
        let s = PathFollower::new(
            MotionPath { points: vec![[0.0; 3], [0.0, 0.0, 100.0]], closed: false, speed_m_s: Some(30.0), start_m: 0.0, bank_gain: 1.0, max_bank_deg: 60.0, bank_smoothing_s: 0.5, level: false },
            None,
        )
        .unwrap();
        assert!(s.bank_deg(1.0).abs() < 1e-3);
    }

    #[test]
    fn transform_faces_along_the_path_and_banks_into_the_turn() {
        let f = circle(50.0, 16, 20.0);
        let m = f.transform(0.5, Vec3::Z, true);
        let (tan, k) = f.frame_at(f.distance(0.5));
        let fwd = m.transform_vector3(Vec3::Z).normalize();
        assert!(fwd.dot(tan) > 0.999, "{fwd} {tan}");
        // The model's up leans toward the centre of the turn.
        let up = m.transform_vector3(Vec3::Y);
        assert!(up.dot(k.normalize()) > 0.3, "{up} {k}");
        // Model forward -X is turned onto the path too.
        let m2 = f.transform(0.5, -Vec3::X, false);
        assert!(m2.transform_vector3(-Vec3::X).normalize().dot(tan) > 0.999);
    }
}
