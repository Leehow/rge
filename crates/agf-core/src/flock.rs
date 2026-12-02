//! Boids flock (wildlife batch, first step): a small deterministic CPU simulation.
//!
//! Separation, alignment and cohesion over all pairs (flocks are tens of birds), a soft pull
//! back into a cylinder (`center`, `radius`) and an altitude band, and a wandering goal that
//! keeps the flock circling. Fixed 1/30 s steps from a seed, so the state at time `t` is the
//! same in every run and for every capture. The renderer only gets per-bird transforms.
use glam::{Mat4, Quat, Vec3};

#[derive(Clone, Debug, PartialEq)]
pub struct FlockParams {
    pub count: usize,
    pub seed: u64,
    /// Centre of the area (world XZ) and its radius in metres.
    pub center: [f32; 2],
    pub radius: f32,
    /// Altitude band (world Y, metres).
    pub altitude: [f32; 2],
    /// Cruise speed, metres per second.
    pub speed: f32,
    /// Wing span in metres (instance scale).
    pub span: f32,
}

#[derive(Clone, Debug)]
pub struct Bird {
    pub pos: Vec3,
    pub vel: Vec3,
    /// Wing-beat phase in [0, 1).
    pub phase: f32,
    pub beat_hz: f32,
}

#[derive(Clone, Debug)]
pub struct Flock {
    pub params: FlockParams,
    pub birds: Vec<Bird>,
    /// Simulated time in seconds.
    pub time: f32,
    goal: Vec3,
    rng: u64,
}

pub const STEP_S: f32 = 1.0 / 30.0;

fn next(r: &mut u64) -> f32 {
    *r = r.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut x = *r;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

impl Flock {
    pub fn new(params: FlockParams) -> Self {
        let mut rng = params.seed ^ 0xB1_2D5;
        let c = Vec3::new(params.center[0], 0.5 * (params.altitude[0] + params.altitude[1]), params.center[1]);
        let heading = next(&mut rng) * std::f32::consts::TAU;
        let birds = (0..params.count)
            .map(|_| {
                let off = Vec3::new(next(&mut rng) - 0.5, (next(&mut rng) - 0.5) * 0.3, next(&mut rng) - 0.5) * params.radius * 0.35;
                let jitter = (next(&mut rng) - 0.5) * 0.6;
                let dir = Vec3::new((heading + jitter).cos(), 0.0, (heading + jitter).sin());
                Bird { pos: c + off, vel: dir * params.speed, phase: next(&mut rng), beat_hz: 3.0 + next(&mut rng) * 1.5 }
            })
            .collect();
        let goal = c;
        Self { params, birds, time: 0.0, goal, rng }
    }

    /// Advance one fixed step.
    pub fn step(&mut self) {
        let p = &self.params;
        let dt = STEP_S;
        // Wander the goal every ~4 s around the area.
        if (self.time / 4.0).floor() != ((self.time + dt) / 4.0).floor() || self.time == 0.0 {
            let a = next(&mut self.rng) * std::f32::consts::TAU;
            let r = p.radius * (0.2 + 0.6 * next(&mut self.rng));
            let y = p.altitude[0] + (p.altitude[1] - p.altitude[0]) * next(&mut self.rng);
            self.goal = Vec3::new(p.center[0] + a.cos() * r, y, p.center[1] + a.sin() * r);
        }
        let n = self.birds.len();
        let mut acc = vec![Vec3::ZERO; n];
        let (sep_r, view_r) = (p.span * 2.5, p.span * 12.0);
        for i in 0..n {
            let (mut sep, mut ali, mut coh, mut k) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0.0f32);
            let bi = &self.birds[i];
            for (j, bj) in self.birds.iter().enumerate() {
                if i == j {
                    continue;
                }
                let d = bj.pos - bi.pos;
                let l = d.length();
                if l < view_r {
                    ali += bj.vel;
                    coh += bj.pos;
                    k += 1.0;
                    if l < sep_r && l > 1e-4 {
                        sep -= d / (l * l);
                    }
                }
            }
            let mut a = sep * p.span * 6.0;
            if k > 0.0 {
                a += (ali / k - bi.vel) * 0.8 + (coh / k - bi.pos) * 0.25;
            }
            a += (self.goal - bi.pos).normalize_or_zero() * p.speed * 0.6;
            // Soft bounds: cylinder and altitude band.
            let flat = Vec3::new(bi.pos.x - p.center[0], 0.0, bi.pos.z - p.center[1]);
            let r = flat.length();
            if r > p.radius {
                a -= flat / r * (r - p.radius) * 0.8;
            }
            if bi.pos.y < p.altitude[0] {
                a.y += (p.altitude[0] - bi.pos.y) * 1.5;
            } else if bi.pos.y > p.altitude[1] {
                a.y -= (bi.pos.y - p.altitude[1]) * 1.5;
            }
            acc[i] = a;
        }
        for (b, a) in self.birds.iter_mut().zip(acc) {
            b.vel += a * dt;
            let s = b.vel.length().max(1e-4);
            // Keep speed near cruise and climb/dive gentle.
            b.vel = b.vel / s * s.clamp(p.speed * 0.7, p.speed * 1.3);
            b.vel.y = b.vel.y.clamp(-p.speed * 0.35, p.speed * 0.35);
            b.pos += b.vel * dt;
            b.phase = (b.phase + b.beat_hz * dt).fract();
        }
        self.time += dt;
    }

    /// Simulate to time `t` (restarting from the seed when `t` is earlier than now).
    pub fn advance_to(&mut self, t: f32) {
        if t + 1e-6 < self.time {
            *self = Flock::new(self.params.clone());
        }
        while self.time + STEP_S <= t + 1e-6 {
            self.step();
        }
    }

    /// Model matrix of bird `i` (local +Z forward, +Y up, span along X scaled to `span`).
    pub fn model(&self, i: usize) -> Mat4 {
        let b = &self.birds[i];
        let fwd = b.vel.normalize_or_zero();
        let yaw = fwd.x.atan2(fwd.z);
        let pitch = -fwd.y.asin();
        // Bank into the turn a little using the lateral velocity change proxy (phase-free).
        let rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        Mat4::from_scale_rotation_translation(Vec3::splat(self.params.span), rot, b.pos)
    }

    /// Wing pose bucket (0 up, 1 level, 2 down) from the wing-beat phase.
    pub fn pose(&self, i: usize) -> usize {
        let s = (self.birds[i].phase * std::f32::consts::TAU).sin();
        if s > 0.35 {
            0
        } else if s < -0.35 {
            2
        } else {
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> FlockParams {
        FlockParams { count: 24, seed: 7, center: [30.0, -20.0], radius: 60.0, altitude: [35.0, 55.0], speed: 9.0, span: 0.7 }
    }

    #[test]
    fn deterministic_and_restartable() {
        let mut a = Flock::new(params());
        let mut b = Flock::new(params());
        a.advance_to(6.0);
        b.advance_to(3.0);
        b.advance_to(6.0);
        for (x, y) in a.birds.iter().zip(&b.birds) {
            assert!((x.pos - y.pos).length() < 1e-4);
        }
        // Going back in time restarts from the seed and lands on the same state.
        b.advance_to(2.0);
        b.advance_to(6.0);
        assert!((a.birds[3].pos - b.birds[3].pos).length() < 1e-4);
    }

    #[test]
    fn stays_in_bounds_and_keeps_apart() {
        let mut f = Flock::new(params());
        for t in 1..=60 {
            f.advance_to(t as f32);
            for b in &f.birds {
                let r = (Vec3::new(b.pos.x - 30.0, 0.0, b.pos.z + 20.0)).length();
                assert!(r < 60.0 * 1.6, "t {t}: radius {r}");
                assert!(b.pos.y > 35.0 - 12.0 && b.pos.y < 55.0 + 12.0, "t {t}: altitude {}", b.pos.y);
            }
        }
        // No two birds on top of each other.
        let mut min = f32::MAX;
        for i in 0..f.birds.len() {
            for j in i + 1..f.birds.len() {
                min = min.min((f.birds[i].pos - f.birds[j].pos).length());
            }
        }
        assert!(min > 0.05, "closest pair {min}");
    }

    #[test]
    fn flock_coheres() {
        let mut f = Flock::new(params());
        f.advance_to(20.0);
        let c = f.birds.iter().map(|b| b.pos).sum::<Vec3>() / f.birds.len() as f32;
        let spread = f.birds.iter().map(|b| (b.pos - c).length()).fold(0.0, f32::max);
        assert!(spread < 60.0, "flock spread {spread}");
    }
}
