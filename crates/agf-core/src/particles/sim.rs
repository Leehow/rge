//! Fixed 60 Hz world-space simulation, specialized to continuous point/disc emitters.
//! Seeded sampling, soft-puff curves and wind/drag/curl follow the original particle slice.
use super::*;
use glam::Vec3;

pub const STEP_S: f64 = 1.0 / 60.0;
const MAX_PREWARM_S: f32 = 30.0;
pub const MAX_PARTICLES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderParticle {
    pub pos_size: [f32; 4],
    pub vel_rot: [f32; 4],
    pub color: [f32; 4],
    /// Soft depth (m), optical density, phase asymmetry, lighting flags.
    pub shading: [f32; 4],
}

#[derive(Clone, Copy)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: f32,
    rot: f32,
    spin: f32,
}

pub struct Emitter {
    effect: EffectDesc,
    position: Vec3,
    seed: u32,
    rate: f64,
    acc: f64,
    serial: u32,
    color: [f32; 3],
    colors: Vec<(f32, [f32; 3])>,
    live: Vec<Particle>,
}

fn in_range(x: f32, lo: f32, hi: f32) -> bool {
    (lo..=hi).contains(&x)
}

impl Emitter {
    pub fn new(
        effect: EffectDesc,
        position: Vec3,
        rate_scale: f32,
        seed: u32,
    ) -> anyhow::Result<Self> {
        use anyhow::{Context, ensure};
        let init = &effect.init;
        let range = |r: Range, lo, hi| r.0.iter().all(|&v| in_range(v, lo, hi));
        ensure!(
            position.is_finite() && position.abs().max_element() <= 1e6,
            "invalid emitter position"
        );
        ensure!(
            (1..=MAX_PARTICLES as u32).contains(&effect.capacity),
            "invalid particle capacity"
        );
        ensure!(
            in_range(effect.prewarm_s, 0.0, MAX_PREWARM_S),
            "invalid prewarm"
        );
        let rate = effect.spawn.rate_per_s * rate_scale;
        ensure!(
            rate_scale.is_finite()
                && rate_scale >= 0.0
                && in_range(rate, 0.0, 240.0)
                && effect.spawn.rate_per_s >= 0.0,
            "invalid emission rate"
        );
        ensure!(
            range(init.lifetime_s, 0.05, 30.0)
                && range(init.size_m, 0.01, 32.0)
                && range(init.speed_m_s, 0.0, 30.0)
                && range(init.rotation_deg, -3600.0, 3600.0)
                && range(init.spin_deg_s, -3600.0, 3600.0)
                && in_range(init.direction_cone_deg, 0.0, 180.0)
                && in_range(init.alpha, 0.0, 1.0),
            "invalid initial particle parameters"
        );
        if let ShapeDesc::Disc { radius_m, normal } = effect.shape {
            let n = Vec3::from_array(normal);
            ensure!(
                in_range(radius_m, 0.0, 32.0) && (1e-6..=1e6).contains(&n.length_squared()),
                "invalid disc"
            );
        }
        ensure!(
            in_range(effect.render.soft_depth_m, 0.001, 32.0)
                && in_range(effect.shading.density, 0.0, 8.0)
                && in_range(effect.shading.phase_g, -0.95, 0.95),
            "invalid particle shading"
        );
        ensure!(
            effect.forces.len() <= 4
                && effect.forces.iter().all(|f| match *f {
                    ForceDesc::Wind { scale } => in_range(scale, 0.0, 8.0),
                    ForceDesc::Drag { per_s } => in_range(per_s, 0.0, 30.0),
                    ForceDesc::Buoyancy {
                        accel_m_s2,
                        decay_s,
                    } =>
                        in_range(accel_m_s2, -30.0, 30.0)
                            && decay_s.is_none_or(|s| in_range(s, 0.001, 60.0)),
                    ForceDesc::CurlNoise { strength, scale_m } =>
                        in_range(strength, 0.0, 8.0) && in_range(scale_m, 0.01, 100.0),
                }),
            "invalid particle forces"
        );
        let times_valid = |ts: &[f32]| {
            ts.len() <= 32
                && ts.iter().all(|&t| in_range(t, 0.0, 1.0))
                && ts.windows(2).all(|w| w[0] < w[1])
        };
        for (c, max) in [
            (&effect.over_life.size, 16.0),
            (&effect.over_life.alpha, 1.0),
        ] {
            if let Some(c) = c {
                ensure!(
                    times_valid(&c.iter().map(|p| p[0]).collect::<Vec<_>>())
                        && c.iter().all(|p| in_range(p[1], 0.0, max)),
                    "invalid particle scalar curve"
                );
            }
        }
        let color = hex_linear(&init.color).context("invalid particle colour")?;
        let mut colors = Vec::new();
        if let Some(keys) = &effect.over_life.color {
            ensure!(
                times_valid(&keys.iter().map(|p| p.0).collect::<Vec<_>>()),
                "invalid particle colour curve"
            );
            for (t, color) in keys {
                colors.push((
                    *t,
                    hex_linear(color).context("invalid particle colour key")?,
                ));
            }
        }
        Ok(Self {
            effect,
            position,
            seed,
            rate: f64::from(rate),
            acc: 0.0,
            serial: 0,
            color,
            colors,
            live: Vec::new(),
        })
    }

    fn spawn(&self) -> Particle {
        let r = |salt| hash01(self.seed, self.serial, salt);
        let (radius, normal) = match self.effect.shape {
            ShapeDesc::Point => (0.0, Vec3::Y),
            ShapeDesc::Disc { radius_m, normal } => {
                (radius_m, Vec3::from_array(normal).normalize())
            }
        };
        let tangent = normal
            .cross(if normal.y.abs() > 0.9 {
                Vec3::X
            } else {
                Vec3::Y
            })
            .normalize();
        let bitangent = normal.cross(tangent);
        let radial = |salt| {
            let (s, c) = (std::f32::consts::TAU * r(salt)).sin_cos();
            tangent * c + bitangent * s
        };
        let i = &self.effect.init;
        let cos = 1.0 - r(5) * (1.0 - i.direction_cone_deg.to_radians().cos());
        let dir = normal * cos + radial(6) * (1.0 - cos * cos).max(0.0).sqrt();
        Particle {
            pos: self.position + radial(2) * (radius * r(1).sqrt()),
            vel: dir * i.speed_m_s.at(r(7)),
            age: 0.0,
            life: i.lifetime_s.at(r(9)),
            size: i.size_m.at(r(10)),
            rot: i.rotation_deg.at(r(11)).to_radians(),
            spin: i.spin_deg_s.at(r(12)).to_radians() * if r(13) < 0.5 { -1.0 } else { 1.0 },
        }
    }

    fn step(&mut self, t: f32, wind: Vec3) {
        let dt = STEP_S as f32;
        let forces = &self.effect.forces;
        let has_air = forces
            .iter()
            .any(|f| matches!(f, ForceDesc::Wind { .. } | ForceDesc::CurlNoise { .. }));
        let drag = forces
            .iter()
            .find_map(|f| match *f {
                ForceDesc::Drag { per_s } => Some(per_s),
                _ => None,
            })
            .unwrap_or(if has_air { 1.0 } else { 0.0 });
        self.live.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.life {
                return false;
            }
            let mut air = Vec3::ZERO;
            let mut accel = Vec3::ZERO;
            for force in forces {
                match *force {
                    ForceDesc::Wind { scale } => air += wind * scale,
                    ForceDesc::Drag { .. } => {}
                    ForceDesc::Buoyancy {
                        accel_m_s2,
                        decay_s,
                    } => {
                        accel.y += accel_m_s2 * decay_s.map_or(1.0, |d| (-p.age / d).exp());
                    }
                    ForceDesc::CurlNoise { strength, scale_m } => {
                        air += curl_noise(p.pos / scale_m, t, self.seed) * strength;
                    }
                }
            }
            p.vel += (accel + (air - p.vel) * drag) * dt;
            p.pos += p.vel * dt;
            p.rot += p.spin * dt;
            true
        });
        self.acc += self.rate * STEP_S;
        let count = (self.acc + 1e-9).floor() as usize;
        self.acc -= count as f64;
        for _ in 0..count {
            if self.live.len() < self.effect.capacity as usize {
                self.live.push(self.spawn());
            }
            self.serial = self.serial.wrapping_add(1);
        }
    }

    fn render(&self, remainder: f32, out: &mut Vec<RenderParticle>) {
        let d = &self.effect;
        let shading = d.shading;
        let flags = u8::from(d.render.lit)
            | (u8::from(shading.sun_shadow == SunShadow::VertexOneCascade) << 1)
            | (u8::from(shading.ambient == Ambient::SkyProbe) << 2)
            | (u8::from(shading.fog) << 3);
        for p in &self.live {
            let age = p.age + remainder;
            if age >= p.life {
                continue;
            }
            let u = (age / p.life).clamp(0.0, 1.0);
            let size = 0.5 * p.size * d.over_life.size.as_deref().map_or(1.0, |c| curve(c, u));
            let alpha = d.init.alpha * d.over_life.alpha.as_deref().map_or(1.0, |c| curve(c, u));
            let tint = if self.colors.is_empty() {
                self.color
            } else {
                color_curve(&self.colors, u)
            };
            let pos = p.pos + p.vel * remainder;
            out.push(RenderParticle {
                pos_size: [pos.x, pos.y, pos.z, size],
                vel_rot: [p.vel.x, p.vel.y, p.vel.z, p.rot + p.spin * remainder],
                color: [tint[0], tint[1], tint[2], alpha],
                shading: [
                    d.render.soft_depth_m,
                    shading.density,
                    shading.phase_g,
                    f32::from(flags),
                ],
            });
        }
    }
}

/// Camera-independent, bounded pools. A rewind or discontinuous seek starts a new prewarm.
pub struct ParticleSystem {
    emitters: Vec<Emitter>,
    start: Option<f64>,
    tick: i64,
    last_time: f64,
    wind: Vec3,
}

impl ParticleSystem {
    pub fn new(emitters: Vec<Emitter>, wind: Vec3) -> anyhow::Result<Self> {
        anyhow::ensure!(
            emitters.len() <= 32
                && emitters
                    .iter()
                    .map(|e| e.effect.capacity as usize)
                    .sum::<usize>()
                    <= MAX_PARTICLES,
            "world particle budget exceeded"
        );
        anyhow::ensure!(
            wind.is_finite() && wind.length() <= 60.0,
            "invalid wind velocity"
        );
        Ok(Self {
            emitters,
            start: None,
            tick: 0,
            last_time: 0.0,
            wind,
        })
    }

    pub fn reset(&mut self) {
        self.start = None;
    }

    pub fn sample(&mut self, time: f64, out: &mut Vec<RenderParticle>) {
        out.clear();
        if !time.is_finite() {
            return;
        }
        if self.start.is_none()
            || time < self.last_time
            || time - self.last_time > f64::from(MAX_PREWARM_S)
        {
            self.start = Some(time);
            self.tick = 0;
            for emitter in &mut self.emitters {
                emitter.live.clear();
                emitter.serial = 0;
                emitter.acc = 0.0;
                let warm_ticks = (f64::from(emitter.effect.prewarm_s) / STEP_S).ceil() as i64;
                for i in -warm_ticks..0 {
                    emitter.step((time + i as f64 * STEP_S) as f32, self.wind);
                }
            }
        }
        self.last_time = time;
        let start = self.start.unwrap();
        let target = (((time - start) / STEP_S) + 1e-8).floor() as i64;
        while self.tick < target {
            let t = (start + self.tick as f64 * STEP_S) as f32;
            for emitter in &mut self.emitters {
                emitter.step(t, self.wind);
            }
            self.tick += 1;
        }
        let remainder = ((time - start) - self.tick as f64 * STEP_S).clamp(0.0, STEP_S) as f32;
        for emitter in &self.emitters {
            emitter.render(remainder, out);
        }
    }
}

#[inline]
pub fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Uniform [0, 1) from (seed, index, salt).
#[inline]
pub fn hash01(seed: u32, idx: u32, salt: u32) -> f32 {
    let h = hash_u32(
        seed.wrapping_mul(0x9e37_79b9)
            ^ hash_u32(idx.wrapping_mul(0x85eb_ca6b) ^ salt.wrapping_mul(0xc2b2_ae35)),
    );
    (h >> 8) as f32 / 16_777_216.0
}

/// Divergence-free turbulence: the curl of a sum-of-sines vector potential (two octaves).
pub fn curl_noise(p: Vec3, t: f32, seed: u32) -> Vec3 {
    let ph = |k: u32| hash01(seed, k, 0xc0) * std::f32::consts::TAU;
    let mut v = Vec3::ZERO;
    for (o, (f, amp)) in [(1.0f32, 1.0f32), (2.3, 0.5)].into_iter().enumerate() {
        let q = p * f;
        let b = o as u32 * 8;
        let (p1, p2, p3, p4, p5, p6) = (
            ph(b + 1),
            ph(b + 2),
            ph(b + 3),
            ph(b + 4),
            ph(b + 5),
            ph(b + 6),
        );
        // psi_x = sin(1.3y + p1 + .3t) + sin(.7z + p2); psi_y = sin(1.1z + p3 + .25t) + sin(.9x + p4);
        // psi_z = sin(1.2x + p5 + .2t) + sin(.8y + p6).
        let dzy = 0.8 * (0.8 * q.y + p6).cos();
        let dzx = 1.2 * (1.2 * q.x + p5 + 0.2 * t).cos();
        let dyz = 1.1 * (1.1 * q.z + p3 + 0.25 * t).cos();
        let dyx = 0.9 * (0.9 * q.x + p4).cos();
        let dxz = 0.7 * (0.7 * q.z + p2).cos();
        let dxy = 1.3 * (1.3 * q.y + p1 + 0.3 * t).cos();
        v += Vec3::new(dzy - dyz, dxz - dzx, dyx - dxy) * amp;
    }
    v * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect() -> EffectDesc {
        serde_json::from_str(r##"{
            "capacity": 16, "prewarm_s": 4, "spawn": {"rate_per_s": 9},
            "init": {"lifetime_s": [0.7, 3.0], "size_m": [0.1, 0.4], "speed_m_s": 1, "color": "#ffffff"},
            "forces": [{"kind": "wind"}, {"kind": "curl_noise", "scale_m": 3, "strength": 0.2}],
            "render": {"material": "smoke_soft"}
        }"##).unwrap()
    }

    fn system(seed: u32) -> ParticleSystem {
        let emitter = Emitter::new(effect(), Vec3::ZERO, 1.0, seed).unwrap();
        ParticleSystem::new(vec![emitter], Vec3::X).unwrap()
    }

    #[test]
    fn ambient_particles_fixed_step_rewind_and_capacity() {
        let (mut a, mut b) = (system(42), system(42));
        let (mut x, mut y) = (Vec::new(), Vec::new());
        a.sample(0.0, &mut x);
        assert!(!x.is_empty());
        let first = x.clone();
        b.sample(0.0, &mut y);
        for i in 1..=73 {
            a.sample(i as f64 / 73.0, &mut x);
            assert!(x.len() <= 16);
        }
        b.sample(1.0, &mut y);
        assert_eq!(
            x, y,
            "frame subdivision must not affect the 60 Hz simulation"
        );
        assert_ne!(x, first);
        a.sample(0.0, &mut x);
        assert_eq!(
            x, first,
            "rewind must discard previous state and prewarm again"
        );
        b.reset();
        b.sample(0.0, &mut y);
        assert_eq!(x, y);
        system(43).sample(0.0, &mut y);
        assert_ne!(x, y);
    }

    #[test]
    fn ambient_particles_reject_invalid_effects_and_world_budget() {
        let mut bad = effect();
        bad.prewarm_s = 31.0;
        assert!(Emitter::new(bad, Vec3::ZERO, 1.0, 0).is_err());
        let mut bad = effect();
        bad.over_life.alpha = Some(vec![[0.7, 0.5], [0.0, 0.0]]);
        assert!(Emitter::new(bad, Vec3::ZERO, 1.0, 0).is_err());
        let mut full = effect();
        full.capacity = MAX_PARTICLES as u32;
        let emitters = (0..2)
            .map(|i| Emitter::new(full.clone(), Vec3::ZERO, 1.0, i).unwrap())
            .collect();
        assert!(ParticleSystem::new(emitters, Vec3::X).is_err());
    }
}
