//! Deterministic W-1 ambient wind. X/Z are horizontal metres; Y is up.
use glam::{Mat4, Vec2, Vec3, Vec3Swizzles};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::hash::{Hash, Hasher};

/// Edge resolution (texels) of the seamless 2D tiling gust/turbulence texture.
pub const GUST_TEX_SIZE: u32 = 128;
/// World-space tile span (metres) of one full gust-front repeat.
pub const GUST_TILE_M: f32 = 64.0;
/// World-space tile span (metres) of small-scale turbulence noise.
pub const TURB_TILE_M: f32 = 16.0;

/// Global wind field parameters (world file `wind` block; absent = calm).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WindField {
    /// Horizontal direction the wind blows toward, in degrees (`0 = +X`, `90 = +Z`).
    pub dir_deg: f32,
    /// Base horizontal wind speed (m/s) at `y = 0`. `0` with zero gusts/turbulence is calm.
    pub speed_m_s: f32,
    /// Gust front strength multiplier (`0` = steady wind, `0.5` = gusts add up to +50% speed).
    pub gust_strength: f32,
    /// Seconds for one gust tile (`GUST_TILE_M`) to travel past a fixed world point (> 0).
    pub gust_period_s: f32,
    /// Small-scale turbulence amplitude (`0` = laminar flow).
    pub turbulence: f32,
    /// Deterministic noise seed for the gust/turbulence field.
    pub seed: u64,
    /// Fractional wind speed increase per metre of altitude above `y = 0` (clamped to +300%).
    pub altitude_gradient: f32,
}

impl Default for WindField {
    fn default() -> Self {
        Self::calm()
    }
}

impl WindField {
    /// Calm air: zero velocity, zero gusts, GPU consumers default-off.
    pub const fn calm() -> Self {
        Self {
            dir_deg: 0.0,
            speed_m_s: 0.0,
            gust_strength: 0.0,
            gust_period_s: 8.0,
            turbulence: 0.0,
            seed: 0,
            altitude_gradient: 0.0,
        }
    }

    /// True when the field carries no wind motion (all consumers should stay off / byte-identical).
    pub fn is_calm(&self) -> bool {
        !self.speed_m_s.is_finite()
            || (self.speed_m_s <= 1e-5 && self.gust_strength <= 1e-5 && self.turbulence <= 1e-5)
    }

    /// Unit downwind direction in the XZ plane `(cos(dir_deg), sin(dir_deg))`.
    pub fn dir_xz(&self) -> Vec2 {
        let r = self.dir_deg.to_radians();
        Vec2::new(r.cos(), r.sin())
    }

    /// Effective gust period clamped to a safe positive floor.
    pub fn effective_period_s(&self) -> f32 {
        if self.gust_period_s.is_finite() && self.gust_period_s > 0.25 {
            self.gust_period_s
        } else {
            0.25
        }
    }

    /// Speed (m/s) at which gust fronts travel downwind across the world.
    pub fn front_speed_m_s(&self) -> f32 {
        GUST_TILE_M / self.effective_period_s()
    }

    /// Altitude multiplier at height `y` (metres above `y = 0`).
    pub fn altitude_factor(&self, y: f32) -> f32 {
        1.0 + (self.altitude_gradient.max(0.0) * y.max(0.0)).clamp(0.0, 3.0)
    }

    /// Sample wind velocity (m/s) and scalar gust intensity at world position `pos` and time `t` (s).
    ///
    /// Gusts travel downwind as low-frequency fronts across `GUST_TILE_M`; turbulence adds
    /// smaller-scale fluctuations at `TURB_TILE_M`.
    pub fn sample(&self, pos: Vec3, t: f64) -> WindSample {
        if self.is_calm() {
            return WindSample::default();
        }
        let dir = self.dir_xz();
        let period = f64::from(self.effective_period_s());
        let alt = self.altitude_factor(pos.y);

        // Gust fronts advect downwind: f(x - dir * v * t).
        let gust_uv = pos.xz() / GUST_TILE_M - tile_offset(dir, t / period);
        let g_rgba = eval_tile_rgba(gust_uv, self.seed);
        let gust = (g_rgba[0] * self.gust_strength.max(0.0)).clamp(0.0, 4.0);

        // Small-scale turbulence advects faster over a tighter tile.
        let turb_uv = pos.xz() / TURB_TILE_M - tile_offset(dir, t * 1.5 / period);
        let t_rgba = eval_tile_rgba(turb_uv, self.seed);
        let speed = self.speed_m_s.max(0.0);
        let turb_amp = self.turbulence.max(0.0) * (0.5 + speed * 0.25) * alt;
        let turb = Vec3::new(
            (t_rgba[1] - 0.5) * 2.0,
            (t_rgba[3] - 0.5) * 0.8,
            (t_rgba[2] - 0.5) * 2.0,
        ) * turb_amp;

        let downwind = speed * alt * (1.0 + gust);
        let velocity = Vec3::new(dir.x * downwind, 0.0, dir.y * downwind) + turb;
        WindSample { velocity, gust }
    }

    /// Pack per-frame GPU uniform at time `t` (with `prev_t = t`, i.e. zero inter-frame delta).
    pub fn uniform(&self, t: f64) -> WindGpu {
        self.uniform_step(t, t)
    }

    /// Pack per-frame GPU uniform for current time `t` and previous-frame time `prev_t` (`t - dt`).
    pub fn uniform_step(&self, t: f64, prev_t: f64) -> WindGpu {
        if self.is_calm() {
            return WindGpu::zeroed();
        }
        let dir = self.dir_xz();
        let speed = self.speed_m_s.max(0.0);
        let period = self.effective_period_s();
        let period64 = f64::from(period);
        let phases = |t| {
            let gust = tile_offset(dir, t / period64);
            let turb = tile_offset(dir, t * 1.5 / period64);
            [gust.x, gust.y, turb.x, turb.y]
        };
        let seed_phase =
            (mix64(self.seed ^ 0x517c_c1b7_2722_0a95) & 0x00ff_ffff) as f32 / 16_777_216.0;
        WindGpu {
            dir_speed_alt: [dir.x, dir.y, speed, self.altitude_gradient.max(0.0)],
            gust_turb: [
                self.gust_strength.max(0.0),
                self.turbulence.max(0.0),
                1.0,
                seed_phase,
            ],
            offsets: phases(t),
            previous_offsets: phases(prev_t),
        }
    }

    /// Generate the seamless `GUST_TEX_SIZE x GUST_TEX_SIZE` RGBA8 tiling gust/turbulence texture.
    ///
    /// Channels: `R` = low-frequency gust front (`0..1`), `G`/`B` = horizontal turbulence X/Z
    /// (centred at `0.5`), `A` = vertical turbulence / secondary gust (centred at `0.5`).
    pub fn gust_texture(&self) -> GustTexture {
        let size = GUST_TEX_SIZE;
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        let inv = 1.0 / size as f32;
        for y in 0..size {
            for x in 0..size {
                let uv = Vec2::new((x as f32 + 0.5) * inv, (y as f32 + 0.5) * inv);
                let c = eval_tile_rgba(uv, self.seed);
                for ch in c {
                    rgba.push((ch.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
        }
        GustTexture { size, rgba }
    }

    /// Deterministic hash of all field parameters (used for GPU upload / cache keys).
    pub fn state_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for v in [
            self.dir_deg,
            self.speed_m_s,
            self.gust_strength,
            self.gust_period_s,
            self.turbulence,
            self.altitude_gradient,
        ] {
            v.to_bits().hash(&mut h);
        }
        self.seed.hash(&mut h);
        h.finish()
    }
}

/// Result of [`WindField::sample`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindSample {
    /// Instantaneous 3D wind velocity vector in metres/second.
    pub velocity: Vec3,
    /// Instantaneous gust intensity (`>= 0`, `0` in calm or zero-gust conditions).
    pub gust: f32,
}

/// CPU-generated seamless 2D RGBA8 gust/turbulence tile ready for GPU upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GustTexture {
    pub size: u32,
    pub rgba: Vec<u8>,
}

impl GustTexture {
    /// Bilinear lookup with repeating wrap (matches GPU `AddressMode::Repeat` + `FilterMode::Linear`).
    pub fn sample_bilinear(&self, uv: Vec2) -> [f32; 4] {
        let s = self.size as f32;
        let u = uv.x.rem_euclid(1.0) * s - 0.5;
        let v = uv.y.rem_euclid(1.0) * s - 0.5;
        let x0 = u.floor() as i32;
        let y0 = v.floor() as i32;
        let fx = u - x0 as f32;
        let fy = v - y0 as f32;
        let n = self.size as i32;
        let fetch = |ix: i32, iy: i32| {
            let x = ix.rem_euclid(n) as usize;
            let y = iy.rem_euclid(n) as usize;
            let o = (y * self.size as usize + x) * 4;
            [
                self.rgba[o] as f32 / 255.0,
                self.rgba[o + 1] as f32 / 255.0,
                self.rgba[o + 2] as f32 / 255.0,
                self.rgba[o + 3] as f32 / 255.0,
            ]
        };
        let c00 = fetch(x0, y0);
        let c10 = fetch(x0 + 1, y0);
        let c01 = fetch(x0, y0 + 1);
        let c11 = fetch(x0 + 1, y0 + 1);
        std::array::from_fn(|k| {
            let a = c00[k] + (c10[k] - c00[k]) * fx;
            let b = c01[k] + (c11[k] - c01[k]) * fx;
            a + (b - a) * fy
        })
    }
}

/// Per-frame GPU wind uniform (64 bytes, 16-byte aligned; mirrors WGSL `WindGpu`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindGpu {
    /// `xy` = unit downwind XZ, `z` = `speed_m_s`, `w` = `altitude_gradient`.
    pub dir_speed_alt: [f32; 4],
    /// Gust strength, turbulence, enabled flag, seeded animation phase.
    pub gust_turb: [f32; 4],
    /// Current and previous gust/turbulence XZ offsets, each wrapped by component.
    pub offsets: [f32; 4],
    pub previous_offsets: [f32; 4],
}
const _: () = assert!(size_of::<WindGpu>() == 64);

impl WindGpu {
    pub const fn zeroed() -> Self {
        Self {
            dir_speed_alt: [0.0; 4],
            gust_turb: [0.0; 4],
            offsets: [0.0; 4],
            previous_offsets: [0.0; 4],
        }
    }

    /// Pack into 64 little-endian bytes matching the WGSL `WindGpu` uniform layout.
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut out = [0; 64];
        for (dst, value) in out.chunks_exact_mut(4).zip(
            [
                self.dir_speed_alt,
                self.gust_turb,
                self.offsets,
                self.previous_offsets,
            ]
            .into_iter()
            .flatten(),
        ) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        out
    }
}

fn tile_offset(dir: Vec2, phase: f64) -> Vec2 {
    Vec2::new(
        (f64::from(dir.x) * phase).rem_euclid(1.0) as f32,
        (f64::from(dir.y) * phase).rem_euclid(1.0) as f32,
    )
}

fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[inline]
fn hash_lattice(ix: u32, iy: u32, seed: u64) -> f32 {
    let h = mix64(
        seed ^ (u64::from(ix).wrapping_mul(0x9e37_79b9_7f4a_7c15))
            ^ (u64::from(iy).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)),
    );
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Seamless periodic 2D C2-quintic value noise on a `period x period` lattice over `uv in [0, 1)^2`.
fn periodic_noise(uv: Vec2, period: u32, seed: u64) -> f32 {
    let p = period as f32;
    let x = uv.x.rem_euclid(1.0) * p;
    let y = uv.y.rem_euclid(1.0) * p;
    let x0 = (x.floor() as u32) % period;
    let y0 = (y.floor() as u32) % period;
    let x1 = (x0 + 1) % period;
    let y1 = (y0 + 1) % period;
    let fx = x.fract();
    let fy = y.fract();
    let ux = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let uy = fy * fy * fy * (fy * (fy * 6.0 - 15.0) + 10.0);
    let a = hash_lattice(x0, y0, seed);
    let b = hash_lattice(x1, y0, seed);
    let c = hash_lattice(x0, y1, seed);
    let d = hash_lattice(x1, y1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

/// Evaluate the 4-channel seamless periodic tile at `uv`.
fn eval_tile_rgba(uv: Vec2, seed: u64) -> [f32; 4] {
    let r = 0.65 * periodic_noise(uv, 4, seed.wrapping_add(11))
        + 0.35 * periodic_noise(uv, 8, seed.wrapping_add(23));
    let g = 0.60 * periodic_noise(uv, 8, seed.wrapping_add(37))
        + 0.40 * periodic_noise(uv, 16, seed.wrapping_add(53));
    let b = 0.60 * periodic_noise(uv, 8, seed.wrapping_add(71))
        + 0.40 * periodic_noise(uv, 16, seed.wrapping_add(89));
    let a = 0.60 * periodic_noise(uv, 6, seed.wrapping_add(101))
        + 0.40 * periodic_noise(uv, 12, seed.wrapping_add(131));
    [r, g, b, a]
}

fn default_rotor_axis() -> [f32; 3] {
    [0.0, 0.0, 1.0]
}

/// Data-driven wind-driven rotation of a named prop/node (e.g. windmill sails).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindRotor {
    /// Placed prop/shape object id to spin (or split and spin).
    pub node: String,
    /// Local rotation axis (normalised on use; default `[0, 0, 1]`).
    #[serde(default = "default_rotor_axis")]
    pub axis: [f32; 3],
    /// Local pivot point in model metres (default `[0, 0, 0]`).
    #[serde(default)]
    pub pivot: [f32; 3],
    /// Optional local-Z slab half-thickness (metres) around `pivot[2]` to split a
    /// single baked windmill mesh into stationary body + rotating sails in memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_plane_z_tol_m: Option<f32>,
    /// Revolutions per minute per m/s of local wind speed above `cut_in_m_s`.
    pub rpm_per_m_s: f32,
    /// Wind speed threshold (m/s) below which the rotor stays still.
    #[serde(default)]
    pub cut_in_m_s: f32,
    /// Maximum rotation rate in RPM (`0` = uncapped).
    #[serde(default)]
    pub max_rpm: f32,
    /// Initial phase angle in radians.
    #[serde(default)]
    pub phase_rad: f32,
}

impl WindRotor {
    /// Angular velocity (rad/s) for a given local wind speed (m/s).
    pub fn angular_velocity_rad_s(&self, wind_speed_m_s: f32) -> f32 {
        if !wind_speed_m_s.is_finite()
            || wind_speed_m_s <= self.cut_in_m_s
            || self.rpm_per_m_s == 0.0
        {
            return 0.0;
        }
        let mut rpm = (wind_speed_m_s - self.cut_in_m_s).max(0.0) * self.rpm_per_m_s;
        if self.max_rpm > 0.0 {
            rpm = rpm.clamp(-self.max_rpm, self.max_rpm);
        }
        rpm * TAU / 60.0
    }

    /// Deterministic rotation angle (radians) at world position `pos` and time `t` (s).
    ///
    /// Filters the scalar drive speed before cut-in/capping and integrates angular
    /// velocity on a fixed time grid. Seeks are independent of render frame history.
    /// Gust integration is bounded to the first hour of the timeline.
    pub fn angle_at(&self, wind: &WindField, pos: Vec3, t: f64) -> f32 {
        if wind.is_calm() || !t.is_finite() || self.rpm_per_m_s == 0.0 {
            return self.phase_rad;
        }
        let base_speed = wind.speed_m_s.max(0.0) * wind.altitude_factor(pos.y);
        let sign = t.signum();
        let total = t.abs().min(3600.0);
        let gust_strength = wind.gust_strength.max(0.0);
        if gust_strength == 0.0 || base_speed == 0.0 {
            return self.phase_rad
                + (sign * total) as f32 * self.angular_velocity_rad_s(base_speed);
        }
        let dir = wind.dir_xz();
        let period = f64::from(wind.effective_period_s());
        let spatial = f64::from(pos.xz().dot(dir) / GUST_TILE_M);
        let speed_at = |time: f64| {
            let uv = pos.xz() / GUST_TILE_M - tile_offset(dir, time / period);
            let gust = (eval_tile_rgba(uv, wind.seed)[0] * gust_strength).clamp(0.0, 4.0);
            let wave = (std::f64::consts::TAU * (time / period - spatial)).sin() as f32;
            f64::from((base_speed * (1.0 + 0.55 * gust + 0.28 * gust_strength * wave)).max(0.0))
        };
        let step = 1.0_f64 / 30.0;
        let n = (total / step).floor() as u64;
        let rem = total - n as f64 * step;
        let alpha = 1.0 - (-step / 1.1).exp();
        let mut filtered = speed_at(0.0);
        let mut angle = 0.0;
        for i in 0..n {
            let time = sign * (i as f64 + 0.5) * step;
            filtered += (speed_at(time) - filtered) * alpha;
            angle += f64::from(self.angular_velocity_rad_s(filtered as f32)) * step;
        }
        if rem > 1e-9 {
            let time = sign * (n as f64 * step + 0.5 * rem);
            filtered += (speed_at(time) - filtered) * (1.0 - (-rem / 1.1).exp());
            angle += f64::from(self.angular_velocity_rad_s(filtered as f32)) * rem;
        }
        self.phase_rad + (sign * angle) as f32
    }

    /// Local rotation matrix around [`Self::axis`] at `angle_rad`.
    pub fn rotation_matrix(&self, angle_rad: f32) -> Mat4 {
        let axis = Vec3::from(self.axis).normalize_or(Vec3::Z);
        Mat4::from_axis_angle(axis, angle_rad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calm_field_returns_zero_sample_and_zero_uniform() {
        let calm = WindField::calm();
        assert!(calm.is_calm());
        assert_eq!(
            calm.sample(Vec3::new(12.0, 5.0, -4.0), 3.5),
            WindSample::default()
        );
        assert_eq!(calm.uniform(3.5), WindGpu::zeroed());
        assert_eq!(calm.uniform_step(3.5, 3.4), WindGpu::zeroed());
    }

    #[test]
    fn wind_field_is_deterministic_and_seed_sensitive() {
        let w = WindField {
            dir_deg: 35.0,
            speed_m_s: 7.5,
            gust_strength: 0.6,
            gust_period_s: 6.0,
            turbulence: 0.4,
            seed: 42,
            altitude_gradient: 0.02,
        };
        let p = Vec3::new(14.5, 8.0, -22.3);
        let a = w.sample(p, 12.345);
        let b = w.sample(p, 12.345);
        assert_eq!(a, b);
        assert!(a.velocity.length() > 7.5);
        assert!(a.gust > 0.0);

        let w2 = WindField { seed: 99, ..w };
        assert_ne!(w.sample(p, 12.345), w2.sample(p, 12.345));
    }

    #[test]
    fn gusts_travel_downwind_at_front_speed() {
        let w = WindField {
            dir_deg: 30.0,
            speed_m_s: 6.0,
            gust_strength: 0.8,
            gust_period_s: 8.0,
            turbulence: 0.0, // isolate pure gust advection
            seed: 7,
            altitude_gradient: 0.0,
        };
        let dir2 = w.dir_xz();
        let dir3 = Vec3::new(dir2.x, 0.0, dir2.y);
        let v_front = w.front_speed_m_s();
        assert!((v_front - GUST_TILE_M / 8.0).abs() < 1e-5);

        let p0 = Vec3::new(-10.0, 2.0, 5.0);
        let t0 = 1.25;
        let dt = 2.0;
        let p1 = p0 + dir3 * (v_front * dt as f32);
        let s0 = w.sample(p0, t0);
        let s1 = w.sample(p1, t0 + dt);
        assert!(
            (s0.gust - s1.gust).abs() < 1e-5,
            "gust front must advect downwind: {} vs {}",
            s0.gust,
            s1.gust
        );
        assert!(
            (s0.velocity - s1.velocity).length() < 1e-4,
            "velocity must match on moving front: {:?} vs {:?}",
            s0.velocity,
            s1.velocity
        );

        // Moving upwind instead does NOT stay on the same front.
        let p_up = p0 - dir3 * (v_front * dt as f32);
        let s_up = w.sample(p_up, t0 + dt);
        assert!(
            (s0.gust - s_up.gust).abs() > 1e-3,
            "upwind point should see a different gust phase"
        );
    }

    #[test]
    fn gust_texture_tiles_seamlessly_and_matches_cpu_field() {
        let w = WindField {
            dir_deg: 20.0,
            speed_m_s: 5.0,
            gust_strength: 1.0,
            gust_period_s: 8.0,
            turbulence: 0.5,
            seed: 123,
            altitude_gradient: 0.0,
        };
        let tex = w.gust_texture();
        assert_eq!(tex.size, GUST_TEX_SIZE);
        assert_eq!(tex.rgba.len(), (GUST_TEX_SIZE * GUST_TEX_SIZE * 4) as usize);

        // Seam check across u=0/1 and v=0/1 boundaries.
        for i in 0..16 {
            let s = i as f32 / 16.0;
            let a = tex.sample_bilinear(Vec2::new(0.0, s));
            let b = tex.sample_bilinear(Vec2::new(1.0, s));
            for c in 0..4 {
                assert!((a[c] - b[c]).abs() < 1e-5);
            }
        }
        // CPU sample matches texture bilinear lookup closely.
        for (x, z) in [(3.5, 7.2), (-19.4, 41.0), (50.1, -12.8)] {
            let uv = Vec2::new(x / GUST_TILE_M, z / GUST_TILE_M);
            let analytic = eval_tile_rgba(uv, w.seed);
            let sampled = tex.sample_bilinear(uv);
            for c in 0..4 {
                assert!(
                    (analytic[c] - sampled[c]).abs() < 0.02,
                    "channel {c}: analytic {} vs tex {}",
                    analytic[c],
                    sampled[c]
                );
            }
        }
    }

    #[test]
    fn altitude_gradient_increases_wind_with_height() {
        let w = WindField {
            dir_deg: 0.0,
            speed_m_s: 5.0,
            gust_strength: 0.0,
            gust_period_s: 8.0,
            turbulence: 0.0,
            seed: 1,
            altitude_gradient: 0.05,
        };
        let low = w.sample(Vec3::new(0.0, 0.0, 0.0), 0.0);
        let high = w.sample(Vec3::new(0.0, 20.0, 0.0), 0.0);
        assert!((low.velocity.x - 5.0).abs() < 1e-5);
        assert!((high.velocity.x - 10.0).abs() < 1e-5);
    }

    #[test]
    fn diagonal_advection_does_not_jump_at_scalar_wrap() {
        let wind = WindField {
            dir_deg: -48.3,
            speed_m_s: 5.0,
            gust_strength: 0.7,
            turbulence: 0.5,
            ..WindField::default()
        };
        let pos = Vec3::new(14.5, 8.0, -22.3);
        for t in [8.0 / 1.5, 8.0] {
            let a = wind.sample(pos, t - 0.001);
            let b = wind.sample(pos, t + 0.001);
            assert!((a.velocity - b.velocity).length() < 0.025);
        }
        let u = wind.uniform_step(8.0, 7.25);
        assert_eq!(u.previous_offsets, wind.uniform(7.25).offsets);
        let packed = u.to_bytes();
        let values: Vec<_> = packed
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        assert_eq!(&values[0..4], &u.dir_speed_alt);
        assert_eq!(&values[4..8], &u.gust_turb);
        assert_eq!(&values[8..12], &u.offsets);
        assert_eq!(&values[12..16], &u.previous_offsets);
    }
    #[test]
    fn wind_rotor_turns_smoothly_and_non_uniformly_with_gusts() {
        let rotor = WindRotor {
            node: "mill".into(),
            axis: [0.0, 0.0, 1.0],
            pivot: [0.0, 12.0, -3.8],
            split_plane_z_tol_m: Some(0.15),
            rpm_per_m_s: 1.65,
            cut_in_m_s: 1.0,
            max_rpm: 12.0,
            phase_rad: 0.0,
        };
        let calm = WindField::calm();
        assert_eq!(rotor.angle_at(&calm, Vec3::ZERO, 5.0), 0.0);

        let wind = WindField {
            dir_deg: -48.3,
            speed_m_s: 5.0,
            gust_strength: 0.35,
            gust_period_s: 8.0,
            turbulence: 0.12,
            seed: 9,
            altitude_gradient: 0.0,
        };
        let pos = Vec3::new(40.7, 35.0, 75.5);
        let mut omegas = Vec::new();
        let mut prev = rotor.angle_at(&wind, pos, 0.0);
        assert_eq!(prev, 0.0);
        for k in 1..=32 {
            let t = k as f64 * 0.25;
            let a = rotor.angle_at(&wind, pos, t);
            let w = (a - prev) / 0.25;
            assert!(w > 0.4, "rotor must keep turning monotonically: w={w}");
            omegas.push(w);
            prev = a;
        }
        let min_w = omegas.iter().copied().fold(f32::INFINITY, f32::min);
        let max_w = omegas.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_w - min_w > 0.05,
            "rotation should modulate with gusts, not be mechanically uniform ({min_w}..{max_w})"
        );
        // 11.5 m blade tip speed should sit around 1.5-2.0x the 5 m/s wind (7.5..10.5 m/s).
        let mean_tip_speed = (prev / 8.0) * 11.5;
        assert!(
            (7.5..=10.5).contains(&mean_tip_speed),
            "unexpected tip speed {mean_tip_speed} m/s"
        );
    }
}
