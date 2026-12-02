use super::*;
use crate::lighting::PointLight;
use glam::{Mat4, Vec3};
use std::hash::{Hash, Hasher};

const KIND_FLAME: f32 = 0.0;
const KIND_SPARK: f32 = 1.0;
const KIND_RIBBON: f32 = 2.0;
const KIND_MAGIC_CIRCLE: f32 = 3.0;
const KIND_SHOCKWAVE: f32 = 4.0;
const KIND_MUZZLE_FLASH: f32 = 5.0;
const KIND_SMOKE: f32 = 6.0;

/// Built-in stateless deterministic HDR VFX presets.
/// Every effect is evaluated as a pure analytical function of `(effect, time_seconds)`
/// supporting O(1) arbitrary `seek(time_seconds)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VfxEffect {
    /// Looping flickering torch/brazier fire with rising curling sparks, warm smoke,
    /// and a synchronized flickering warm orange `PointLight`.
    BrazierFlame {
        pos: [f32; 3],
        scale: f32,
        seed: u32,
    },
    /// 3-phase cinematic CRPG spell:
    /// - Phase 1 (`0..0.35s`): rotating cyan-gold Arcane Magic Circle decal + gathering sparks + caster light
    /// - Phase 2 (`0.25..0.25+flight_dur`): HDR plasma orb + twin helical comet ribbons + moving point light
    /// - Phase 3 (`impact..impact+1.4s`): expanding molten-gold shockwave decal + 120ms flash + 160 HDR sparks + plumes + smoke
    ArcaneFireball {
        origin: [f32; 3],
        target: [f32; 3],
        start_sec: f32,
        flight_dur: f32,
        seed: u32,
    },
    /// Authentic 1920s Call of Cthulhu firearm discharge:
    /// - `0..0.09s`: blinding starburst muzzle flash + 70ms piercing warm-white room-lighting flash
    /// - `0..0.14s`: razor-sharp golden-white 3D tracer bullet streak ribbon
    /// - `0.02..0.7s`: bright white-gold stone ricochet impact sparks + tiny impact flash
    /// - `0.03..2.0s`: swirling cool blue-gray gunsmoke puffs
    CocGunshot {
        origin: [f32; 3],
        target: [f32; 3],
        start_sec: f32,
        seed: u32,
    },
}

pub(crate) fn state_hash(effects: &[VfxEffect]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    effects.len().hash(&mut h);
    for e in effects {
        match *e {
            VfxEffect::BrazierFlame { pos, scale, seed } => {
                0u8.hash(&mut h);
                for v in pos {
                    v.to_bits().hash(&mut h);
                }
                scale.to_bits().hash(&mut h);
                seed.hash(&mut h);
            }
            VfxEffect::ArcaneFireball {
                origin,
                target,
                start_sec,
                flight_dur,
                seed,
            } => {
                1u8.hash(&mut h);
                for v in origin {
                    v.to_bits().hash(&mut h);
                }
                for v in target {
                    v.to_bits().hash(&mut h);
                }
                start_sec.to_bits().hash(&mut h);
                flight_dur.to_bits().hash(&mut h);
                seed.hash(&mut h);
            }
            VfxEffect::CocGunshot {
                origin,
                target,
                start_sec,
                seed,
            } => {
                2u8.hash(&mut h);
                for v in origin {
                    v.to_bits().hash(&mut h);
                }
                for v in target {
                    v.to_bits().hash(&mut h);
                }
                start_sec.to_bits().hash(&mut h);
                seed.hash(&mut h);
            }
        }
    }
    h.finish()
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

#[inline]
fn rand01(seed: u32, idx: u32, salt: u32) -> f32 {
    let h = hash_u32(
        seed.wrapping_mul(0x9e37_79b9)
            ^ idx.wrapping_mul(0x85eb_ca6b)
            ^ salt.wrapping_mul(0xc2b2_ae35),
    );
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

#[inline]
fn rand_signed(seed: u32, idx: u32, salt: u32) -> f32 {
    rand01(seed, idx, salt) * 2.0 - 1.0
}

#[inline]
fn ground_decal_y(ref_y: f32) -> f32 {
    if (0.0..=2.5).contains(&ref_y) {
        0.03
    } else {
        ref_y + 0.03
    }
}

#[inline]
fn fireball_pos(origin: Vec3, target: Vec3, u: f32) -> Vec3 {
    let arc_h = (origin.distance(target) * 0.14).clamp(0.35, 1.8);
    origin.lerp(target, u) + Vec3::Y * (4.0 * u * (1.0 - u) * arc_h)
}

/// Collect synchronized dynamic `PointLight`s emitted by active VFX at timestamp `seconds`.
pub fn collect_lights(effects: &[VfxEffect], seconds: f32) -> Vec<PointLight> {
    let mut out = Vec::new();
    for effect in effects {
        match *effect {
            VfxEffect::BrazierFlame { pos, scale, seed } => {
                let s = scale.max(0.2);
                out.push(PointLight {
                    pos: [pos[0], pos[1] + 0.45 * s, pos[2]],
                    range: 11.0 * s.max(0.5),
                    color: [1.0, 0.54, 0.16],
                    intensity: 26.0 * s.max(0.4),
                    flicker_hz: 6.5,
                    flicker_amp: 0.24,
                    seed,
                    ..Default::default()
                });
            }
            VfxEffect::ArcaneFireball {
                origin,
                target,
                start_sec,
                flight_dur,
                seed,
            } => {
                let t = seconds - start_sec;
                if t < 0.0 {
                    continue;
                }
                let launch_t = 0.25;
                let flight = flight_dur.max(0.05);
                let impact_t = launch_t + flight;
                let orig_v = Vec3::from(origin);
                let targ_v = Vec3::from(target);

                // Phase 1: Arcane summoning caster glow
                if t <= 0.42 {
                    let p = (t / 0.42).clamp(0.0, 1.0);
                    let env = (p * std::f32::consts::PI).sin().powf(0.75);
                    out.push(PointLight {
                        pos: [origin[0], origin[1] + 0.45, origin[2]],
                        range: 9.0,
                        color: [0.55, 0.85, 1.0],
                        intensity: 22.0 * env,
                        flicker_hz: 11.0,
                        flicker_amp: 0.12,
                        seed,
                        ..Default::default()
                    });
                }

                // Phase 2: Moving meteor point light
                if t >= launch_t && t < impact_t {
                    let u = ((t - launch_t) / flight).clamp(0.0, 1.0);
                    let p = fireball_pos(orig_v, targ_v, u);
                    out.push(PointLight {
                        pos: p.to_array(),
                        range: 13.0,
                        color: [1.0, 0.56, 0.18],
                        intensity: 34.0,
                        flicker_hz: 16.0,
                        flicker_amp: 0.16,
                        seed: seed ^ 0x55aa_1234,
                        ..Default::default()
                    });
                }

                // Phase 3: Blinding 120ms impact flash + roaring ember afterglow
                if t >= impact_t {
                    let dt = t - impact_t;
                    if dt < 0.14 {
                        let flash = (1.0 - dt / 0.14).powi(2);
                        out.push(PointLight {
                            pos: [target[0], target[1] + 0.4, target[2]],
                            range: 18.0,
                            color: [1.0, 0.88, 0.58],
                            intensity: 85.0 * flash,
                            ..Default::default()
                        });
                    }
                    if dt < 1.25 {
                        let glow = (1.0 - dt / 1.25).powi(2);
                        out.push(PointLight {
                            pos: [target[0], target[1] + 0.55, target[2]],
                            range: 13.0,
                            color: [1.0, 0.42, 0.10],
                            intensity: 28.0 * glow,
                            flicker_hz: 9.0,
                            flicker_amp: 0.22,
                            seed: seed ^ 0x9988_7766,
                            ..Default::default()
                        });
                    }
                }
            }
            VfxEffect::CocGunshot {
                origin,
                target,
                start_sec,
                seed: _,
            } => {
                let t = seconds - start_sec;
                if t < 0.0 || t > 0.2 {
                    continue;
                }
                let orig_v = Vec3::from(origin);
                let targ_v = Vec3::from(target);
                let dir = (targ_v - orig_v).normalize_or(Vec3::X);

                // Instantaneous piercing 60-70ms warm-white muzzle flash lighting the entire room
                if t <= 0.075 {
                    let rise = (t / 0.008).clamp(0.0, 1.0);
                    let decay = (1.0 - t / 0.075).clamp(0.0, 1.0).powf(1.6);
                    let env = rise * decay;
                    if env > 0.01 {
                        out.push(PointLight {
                            pos: (orig_v + dir * 0.18).to_array(),
                            range: 20.0,
                            color: [1.0, 0.90, 0.72],
                            intensity: 75.0 * env,
                            ..Default::default()
                        });
                    }
                }

                // Tiny stone ricochet spark flash at target
                if (0.015..=0.14).contains(&t) {
                    let dt = (t - 0.015) / 0.125;
                    let env = (1.0 - dt).powi(2);
                    out.push(PointLight {
                        pos: (targ_v - dir * 0.08).to_array(),
                        range: 6.5,
                        color: [1.0, 0.78, 0.42],
                        intensity: 18.0 * env,
                        ..Default::default()
                    });
                }
            }
        }
    }
    out
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VfxQuadGpu {
    center_kind: [f32; 4],
    axis_u_phase: [f32; 4],
    axis_v_seed: [f32; 4],
    color_a: [f32; 4],
    color_b: [f32; 4],
}

const _: () = {
    assert!(size_of::<VfxQuadGpu>() == 80);
};

const INSTANCE_ATTRS: [w::VertexAttribute; 5] = w::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
    2 => Float32x4,
    3 => Float32x4,
    4 => Float32x4
];

struct CameraBasis {
    vp: Mat4,
    right: Vec3,
    up: Vec3,
    to_eye: Vec3,
    eye: [f32; 4],
}
impl CameraBasis {
    fn from_camera(camera: &Camera) -> Self {
        let vp = Mat4::from_cols_array(&camera.matrix());
        let inv = vp.inverse();
        let c = inv.project_point3(Vec3::new(0.0, 0.0, 0.5));
        let r = inv.project_point3(Vec3::new(1.0, 0.0, 0.5));
        let u = inv.project_point3(Vec3::new(0.0, 1.0, 0.5));
        let right = (r - c).normalize_or(Vec3::X);
        let up = (u - c).normalize_or(Vec3::Y);
        let to_eye = right.cross(up).normalize_or(Vec3::Y);
        Self {
            vp,
            right,
            up,
            to_eye,
            eye: camera.eye,
        }
    }
    #[inline]
    fn dir_to_camera(&self, pos: Vec3) -> Vec3 {
        if self.eye[3] > 0.5 {
            (Vec3::new(self.eye[0], self.eye[1], self.eye[2]) - pos).normalize_or(self.to_eye)
        } else {
            Vec3::new(self.eye[0], self.eye[1], self.eye[2]).normalize_or(self.to_eye)
        }
    }
    #[inline]
    fn clip_depth(&self, pos: Vec3) -> f32 {
        self.vp.project_point3(pos).z
    }
}

struct QuadBuilder<'a> {
    cam: &'a CameraBasis,
    alpha: &'a mut Vec<VfxQuadGpu>,
    additive: &'a mut Vec<VfxQuadGpu>,
}

impl<'a> QuadBuilder<'a> {
    #[allow(clippy::too_many_arguments)]
    fn push_billboard(
        &mut self,
        is_alpha: bool,
        kind: f32,
        center: Vec3,
        half_w: f32,
        half_h: f32,
        spin_rad: f32,
        phase: f32,
        seed: f32,
        color_a: [f32; 4],
        color_b: [f32; 4],
    ) {
        let (s, c) = spin_rad.sin_cos();
        let u = (self.cam.right * c + self.cam.up * s) * half_w;
        let v = (-self.cam.right * s + self.cam.up * c) * half_h;
        let q = VfxQuadGpu {
            center_kind: [center.x, center.y, center.z, kind],
            axis_u_phase: [u.x, u.y, u.z, phase],
            axis_v_seed: [v.x, v.y, v.z, seed],
            color_a,
            color_b,
        };
        if is_alpha {
            self.alpha.push(q);
        } else {
            self.additive.push(q);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_stretched_spark(
        &mut self,
        center: Vec3,
        vel: Vec3,
        half_w: f32,
        half_len: f32,
        phase: f32,
        seed: f32,
        color_a: [f32; 4],
        color_b: [f32; 4],
    ) {
        let dir = vel.normalize_or(self.cam.up);
        let to_cam = self.cam.dir_to_camera(center);
        let mut side = dir.cross(to_cam);
        if side.length_squared() < 1e-6 {
            side = self.cam.right;
        } else {
            side = side.normalize();
        }
        let u = side * half_w;
        let v = dir * half_len;
        self.additive.push(VfxQuadGpu {
            center_kind: [center.x, center.y, center.z, KIND_SPARK],
            axis_u_phase: [u.x, u.y, u.z, phase],
            axis_v_seed: [v.x, v.y, v.z, seed],
            color_a,
            color_b,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_ribbon(
        &mut self,
        p0: Vec3,
        p1: Vec3,
        half_w: f32,
        phase: f32,
        seed: f32,
        color_a: [f32; 4],
        color_b: [f32; 4],
    ) {
        let seg = p1 - p0;
        if seg.length_squared() < 1e-8 {
            return;
        }
        let center = (p0 + p1) * 0.5;
        let dir = seg.normalize();
        let to_cam = self.cam.dir_to_camera(center);
        let mut side = dir.cross(to_cam);
        if side.length_squared() < 1e-6 {
            side = dir.any_orthogonal_vector();
        } else {
            side = side.normalize();
        }
        let u = side * half_w;
        let v = seg * 0.5;
        self.additive.push(VfxQuadGpu {
            center_kind: [center.x, center.y, center.z, KIND_RIBBON],
            axis_u_phase: [u.x, u.y, u.z, phase],
            axis_v_seed: [v.x, v.y, v.z, seed],
            color_a,
            color_b,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_ground_decal(
        &mut self,
        kind: f32,
        center: Vec3,
        radius: f32,
        rot_rad: f32,
        phase: f32,
        seed: f32,
        color_a: [f32; 4],
        color_b: [f32; 4],
    ) {
        let (s, c) = rot_rad.sin_cos();
        let u = Vec3::new(c, 0.0, s) * radius;
        let v = Vec3::new(-s, 0.0, c) * radius;
        self.additive.push(VfxQuadGpu {
            center_kind: [center.x, center.y, center.z, kind],
            axis_u_phase: [u.x, u.y, u.z, phase],
            axis_v_seed: [v.x, v.y, v.z, seed],
            color_a,
            color_b,
        });
    }

    fn emit_brazier(&mut self, pos: [f32; 3], scale: f32, seed: u32, seconds: f32) {
        let s = scale.max(0.2);
        let base = Vec3::from(pos);
        let flick = crate::lighting::eval_flicker(seconds, 6.5, 0.25, seed);

        // 1. Overlapping fiery flame plumes (core + licking tongues)
        for i in 0..6u32 {
            let phase_off = rand01(seed, i, 1);
            let cycle = (seconds * (1.7 + 0.45 * rand01(seed, i, 2)) + phase_off).fract();
            let sway = (seconds * 5.2 + i as f32 * 1.9 + phase_off * std::f32::consts::TAU).sin() * 0.07 * s;
            let sway_z = (seconds * 4.3 + i as f32 * 2.3).cos() * 0.06 * s;
            let ox = rand_signed(seed, i, 3) * 0.14 * s + sway * cycle;
            let oz = rand_signed(seed, i, 4) * 0.14 * s + sway_z * cycle;
            let oy = (0.14 + cycle * 0.58) * s;
            let w = (0.32 - cycle * 0.14) * s * (0.85 + 0.25 * flick);
            let h = (0.44 + cycle * 0.16) * s * (0.85 + 0.25 * flick);
            let alpha = (1.0 - (cycle - 0.35).abs() * 1.45).clamp(0.0, 1.0) * 0.85;
            self.push_billboard(
                false,
                KIND_FLAME,
                base + Vec3::new(ox, oy, oz),
                w,
                h,
                sway * 0.8,
                seconds * 1.5 + phase_off * 4.0,
                rand01(seed, i, 5) * 10.0,
                [5.5 * flick, 3.2 * flick, 1.1 * flick, alpha],
                [2.8, 0.65, 0.08, 0.0],
            );
        }

        // 2. Rising curling bright orange-gold sparks
        for i in 0..22u32 {
            let period = 1.1 + rand01(seed, i, 10) * 1.2;
            let age = ((seconds / period) + rand01(seed, i, 11)).fract();
            let angle = rand01(seed, i, 12) * std::f32::consts::TAU + age * 4.5;
            let swirl_r = (0.08 + age * 0.36 * (0.5 + rand01(seed, i, 13))) * s;
            let height = (0.12 + age * 1.65 * (0.7 + 0.5 * rand01(seed, i, 14))) * s;
            let p = base + Vec3::new(angle.cos() * swirl_r, height, angle.sin() * swirl_r);
            let vel = Vec3::new(-angle.sin() * 0.35, 1.45, angle.cos() * 0.35);
            let fade = (age * 6.0).min(1.0) * (1.0 - age).powf(1.4);
            let sz = (0.032 + 0.025 * (1.0 - age)) * s;
            self.push_stretched_spark(
                p,
                vel,
                sz * 0.75,
                sz * 2.1,
                age,
                i as f32,
                [7.2, 3.8, 0.75, fade],
                [3.5, 0.9, 0.12, 0.0],
            );
        }

        // 3. Subtle warm dark smoke wisps above flame
        for i in 0..8u32 {
            let period = 2.4 + rand01(seed, i, 20) * 1.0;
            let age = ((seconds / period) + rand01(seed, i, 21)).fract();
            let drift_x = (seconds * 0.7 + i as f32 * 1.3).sin() * 0.22 * age * s;
            let drift_z = (seconds * 0.55 + i as f32 * 2.1).cos() * 0.22 * age * s;
            let p = base + Vec3::new(drift_x, (0.65 + age * 1.6) * s, drift_z);
            let r = (0.18 + age * 0.42) * s;
            let alpha = (age * 4.0).min(1.0) * (1.0 - age).powf(1.3) * 0.28;
            self.push_billboard(
                true,
                KIND_SMOKE,
                p,
                r,
                r,
                age * 1.4 + rand01(seed, i, 22) * std::f32::consts::TAU,
                age,
                rand01(seed, i, 23) * 10.0,
                [0.14, 0.11, 0.09, alpha],
                [0.05, 0.04, 0.04, 0.0],
            );
        }
    }

    fn emit_arcane_fireball(
        &mut self,
        origin: [f32; 3],
        target: [f32; 3],
        start_sec: f32,
        flight_dur: f32,
        seed: u32,
        seconds: f32,
    ) {
        let t = seconds - start_sec;
        let launch_t = 0.25;
        let flight = flight_dur.max(0.05);
        let impact_t = launch_t + flight;
        let explosion_dur = 1.4;
        if t < 0.0 || t > impact_t + explosion_dur + 0.05 {
            return;
        }
        let orig_v = Vec3::from(origin);
        let targ_v = Vec3::from(target);

        // === Phase 1 (0..0.42s): Arcane Magic Circle Decal + Gathering Energy Sparks ===
        if t <= 0.45 {
            let p = (t / 0.45).clamp(0.0, 1.0);
            let expand = 1.0 - (1.0 - (t / 0.22).clamp(0.0, 1.0)).powi(3);
            let fade = if t < 0.30 {
                (t / 0.08).clamp(0.0, 1.0)
            } else {
                (1.0 - (t - 0.30) / 0.15).clamp(0.0, 1.0)
            };
            let radius = 0.25 + 1.35 * expand;
            let decal_y = ground_decal_y(origin[1]);
            self.push_ground_decal(
                KIND_MAGIC_CIRCLE,
                Vec3::new(origin[0], decal_y, origin[2]),
                radius,
                t * 1.8 + rand01(seed, 0, 1) * std::f32::consts::TAU,
                p,
                rand01(seed, 1, 2) * 10.0,
                [2.2, 6.0, 7.5, fade], // Intense cyan-white arcane inner star
                [6.5, 4.2, 0.85, 0.0], // Molten gold outer rune rings
            );

            // Gathering arcane sparks spiraling inward into caster's palm
            for i in 0..24u32 {
                let stagger = rand01(seed, i, 30) * 0.14;
                let sp = ((t - stagger) / 0.26).clamp(0.0, 1.0);
                if sp <= 0.0 || sp >= 1.0 {
                    continue;
                }
                let ang = rand01(seed, i, 31) * std::f32::consts::TAU + sp * 4.2;
                let r_in = (1.0 - sp).powf(1.4) * (1.2 + rand01(seed, i, 32) * 0.7);
                let h_in = (1.0 - sp) * (rand_signed(seed, i, 33) * 0.65);
                let pos = orig_v + Vec3::new(ang.cos() * r_in, h_in, ang.sin() * r_in);
                let inward = (orig_v - pos).normalize_or(Vec3::Y);
                let a = (sp * 5.0).min(1.0) * (1.0 - sp);
                self.push_stretched_spark(
                    pos,
                    inward,
                    0.035,
                    0.14,
                    sp,
                    i as f32,
                    [2.5, 6.2, 8.0, a],
                    [6.8, 3.8, 0.9, 0.0],
                );
            }
        }

        // === Phase 2 (launch_t..impact_t): Soaring HDR Plasma Orb + Twin Comet Ribbons + Embers ===
        if t >= launch_t && t < impact_t {
            let u = ((t - launch_t) / flight).clamp(0.0, 1.0);
            let head = fireball_pos(orig_v, targ_v, u);
            let head_prev = fireball_pos(orig_v, targ_v, (u - 0.01).max(0.0));
            let fwd = (head - head_prev).normalize_or((targ_v - orig_v).normalize_or(Vec3::X));
            let ortho_a = fwd.any_orthogonal_vector().normalize();
            let ortho_b = fwd.cross(ortho_a).normalize();

            // Layered incandescent plasma orb core
            for layer in 0..4u32 {
                let r = 0.24 + layer as f32 * 0.11;
                let intensity = 1.0 - layer as f32 * 0.18;
                self.push_billboard(
                    false,
                    KIND_FLAME,
                    head,
                    r,
                    r,
                    seconds * (5.0 + layer as f32 * 2.5) * if layer % 2 == 0 { 1.0 } else { -1.0 },
                    seconds * 3.0 + layer as f32,
                    layer as f32 * 3.7 + rand01(seed, layer, 40) * 5.0,
                    [12.0 * intensity, 8.2 * intensity, 3.4 * intensity, 0.95],
                    [6.5 * intensity, 1.8 * intensity, 0.22 * intensity, 0.0],
                );
            }

            // Twin swirling helical comet trail ribbons
            let trail_span = 0.34f32.min(u);
            let segs = 14usize;
            if trail_span > 0.005 {
                for helix in 0..2u32 {
                    let h_off = helix as f32 * std::f32::consts::PI;
                    let (col_a, col_b) = if helix == 0 {
                        ([6.5, 3.0, 0.45, 0.9], [3.5, 0.7, 0.1, 0.0])
                    } else {
                        ([2.4, 4.8, 6.8, 0.7], [5.5, 2.2, 0.35, 0.0])
                    };
                    for s_idx in 0..segs {
                        let f0 = s_idx as f32 / segs as f32;
                        let f1 = (s_idx + 1) as f32 / segs as f32;
                        let u0 = (u - trail_span * (1.0 - f0)).max(0.0);
                        let u1 = (u - trail_span * (1.0 - f1)).max(0.0);
                        let spiral = |uu: f32, frac: f32| {
                            let c = fireball_pos(orig_v, targ_v, uu);
                            let ang = uu * 24.0 + h_off;
                            let rad = 0.16 * (1.0 - frac * 0.75);
                            c + (ortho_a * ang.cos() + ortho_b * ang.sin()) * rad
                        };
                        let p0 = spiral(u0, f0);
                        let p1 = spiral(u1, f1);
                        let half_w = 0.04 + 0.13 * f1;
                        let mut ca = col_a;
                        ca[3] *= f1;
                        self.push_ribbon(p0, p1, half_w, seconds * 2.0, helix as f32, ca, col_b);
                    }
                }
            }

            // Trailing shedding embers along the meteor wake
            for i in 0..32u32 {
                let frac = rand01(seed, i, 50);
                let spawn_u = u - frac * 0.42;
                if spawn_u < 0.0 {
                    continue;
                }
                let age = (u - spawn_u) * flight;
                let base_p = fireball_pos(orig_v, targ_v, spawn_u);
                let jitter = Vec3::new(
                    rand_signed(seed, i, 51),
                    rand_signed(seed, i, 52) * 0.7 + 0.4,
                    rand_signed(seed, i, 53),
                ) * (1.1 + rand01(seed, i, 54));
                let pos = base_p + jitter * age + Vec3::new(0.0, -2.5 * age * age, 0.0);
                let vel = jitter + Vec3::new(0.0, -5.0 * age, 0.0);
                let fade = (1.0 - frac).powf(1.3);
                self.push_stretched_spark(
                    pos,
                    vel,
                    0.028,
                    0.11,
                    frac,
                    i as f32,
                    [8.5, 4.4, 0.85, fade],
                    [4.0, 0.8, 0.1, 0.0],
                );
            }
        }

        // === Phase 3 (impact_t..impact_t+1.4s): Shockwave Decal + 160 HDR Sparks + Plumes + Smoke ===
        if t >= impact_t {
            let dt = t - impact_t;
            let p_exp = (dt / explosion_dur).clamp(0.0, 1.0);

            // Expanding molten-gold Shockwave Ground Ring Decal
            if dt <= 0.88 {
                let sp = (dt / 0.88).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - sp).powi(3);
                let radius = 0.35 + 3.45 * ease;
                let fade = (1.0 - sp).powf(1.4);
                let decal_y = ground_decal_y(target[1]);
                self.push_ground_decal(
                    KIND_SHOCKWAVE,
                    Vec3::new(target[0], decal_y, target[2]),
                    radius,
                    sp * 0.6,
                    sp,
                    rand01(seed, 0, 60) * 10.0,
                    [9.5, 4.8, 1.1, fade],
                    [4.2, 0.9, 0.15, 0.0],
                );
                // Secondary plasma burst ring right at target impact height if elevated
                if (target[1] - decal_y).abs() > 0.25 {
                    self.push_ground_decal(
                        KIND_SHOCKWAVE,
                        targ_v,
                        radius * 0.68,
                        -sp * 0.9,
                        sp,
                        rand01(seed, 1, 60) * 10.0,
                        [10.0, 5.5, 1.4, fade * 0.8],
                        [4.8, 1.1, 0.18, 0.0],
                    );
                }
            }

            // Blinding central flash core (first 180ms)
            if dt <= 0.18 {
                let fp = dt / 0.18;
                let r = 0.45 + fp * 1.45;
                let a = (1.0 - fp).powi(2);
                self.push_billboard(
                    false,
                    KIND_FLAME,
                    targ_v + Vec3::Y * 0.2,
                    r,
                    r,
                    fp * 2.0,
                    fp,
                    1.0,
                    [15.0, 11.5, 5.5, a],
                    [8.0, 3.2, 0.4, 0.0],
                );
            }

            // Swirling fireball explosion plumes (24 billboards)
            if dt <= 0.95 {
                let pp = (dt / 0.95).clamp(0.0, 1.0);
                for i in 0..24u32 {
                    let delay = rand01(seed, i, 70) * 0.12;
                    let local = ((dt - delay) / 0.82).clamp(0.0, 1.0);
                    if local <= 0.0 || local >= 1.0 {
                        continue;
                    }
                    let theta = rand01(seed, i, 71) * std::f32::consts::TAU;
                    let elev = rand01(seed, i, 72) * 0.95;
                    let speed = 1.6 + rand01(seed, i, 73) * 2.4;
                    let dir = Vec3::new(theta.cos() * (1.0 - elev * 0.4), elev + 0.35, theta.sin() * (1.0 - elev * 0.4)).normalize();
                    let drag = 1.0 - (-local * 3.0).exp();
                    let pos = targ_v + dir * (speed * drag * 0.85) + Vec3::Y * (local * 0.75);
                    let r = (0.28 + local * 0.72) * (0.7 + 0.5 * rand01(seed, i, 74));
                    let fade = (local * 7.0).min(1.0) * (1.0 - local).powf(1.7);
                    self.push_billboard(
                        false,
                        KIND_FLAME,
                        pos,
                        r,
                        r,
                        local * 2.2 * rand_signed(seed, i, 75),
                        local * 2.5 + pp,
                        rand01(seed, i, 76) * 10.0,
                        [8.5 * (1.0 - local * 0.5), 3.6 * (1.0 - local * 0.6), 0.75, fade],
                        [3.2, 0.55, 0.08, 0.0],
                    );
                }
            }

            // 160 HDR Exploding Sparks showering out with gravity + floor bounce!
            let floor_y = ground_decal_y(target[1]) + 0.02;
            for i in 0..160u32 {
                let life = 0.55 + rand01(seed, i, 80) * 0.85;
                if dt > life {
                    continue;
                }
                let age = dt / life;
                let theta = rand01(seed, i, 81) * std::f32::consts::TAU;
                let up = 0.15 + rand01(seed, i, 82) * 0.95;
                let horiz = (1.0 - up * up).max(0.05).sqrt();
                let speed = 2.2 + rand01(seed, i, 83) * 6.2;
                let v0 = Vec3::new(theta.cos() * horiz, up, theta.sin() * horiz) * speed;
                let g = -6.8;
                let mut pos = targ_v + v0 * dt + Vec3::new(0.0, 0.5 * g * dt * dt, 0.0);
                let mut vel = v0 + Vec3::new(0.0, g * dt, 0.0);
                // Elastic floor bounce so embers dance across the stone floor!
                if pos.y < floor_y {
                    pos.y = floor_y + (floor_y - pos.y) * 0.42;
                    vel.y = vel.y.abs() * 0.45;
                }
                let cool = age;
                let fade = (1.0 - age).powf(1.5);
                let w = 0.026 * (1.0 - age * 0.45);
                let len = (0.09 + vel.length() * 0.022) * (1.0 - age * 0.35);
                self.push_stretched_spark(
                    pos,
                    vel,
                    w,
                    len,
                    age,
                    i as f32,
                    [10.5 * (1.0 - cool * 0.4), 6.2 * (1.0 - cool * 0.75), 1.8 * (1.0 - cool), fade],
                    [5.0, 1.1, 0.15, 0.0],
                );
            }

            // Rising dark explosion smoke billows (18 alpha-blended volumetric puffs)
            if dt >= 0.06 {
                for i in 0..18u32 {
                    let delay = 0.06 + rand01(seed, i, 90) * 0.18;
                    let life = 0.95 + rand01(seed, i, 91) * 0.45;
                    let local = ((dt - delay) / life).clamp(0.0, 1.0);
                    if local <= 0.0 || local >= 1.0 {
                        continue;
                    }
                    let theta = rand01(seed, i, 92) * std::f32::consts::TAU;
                    let spread = (0.35 + rand01(seed, i, 93) * 1.4) * (1.0 - (-local * 2.5).exp());
                    let rise = 0.35 + local * (1.6 + rand01(seed, i, 94) * 1.2);
                    let pos = targ_v + Vec3::new(theta.cos() * spread, rise, theta.sin() * spread);
                    let r = (0.32 + local * 0.85) * (0.75 + 0.4 * rand01(seed, i, 95));
                    let alpha = (local * 5.0).min(1.0) * (1.0 - local).powf(1.3) * 0.46;
                    self.push_billboard(
                        true,
                        KIND_SMOKE,
                        pos,
                        r,
                        r,
                        local * 1.6 * rand_signed(seed, i, 96) + rand01(seed, i, 97) * std::f32::consts::TAU,
                        local + p_exp,
                        rand01(seed, i, 98) * 10.0,
                        [0.14, 0.11, 0.10, alpha],
                        [0.04, 0.035, 0.04, 0.0],
                    );
                }
            }
        }
    }

    fn emit_coc_gunshot(
        &mut self,
        origin: [f32; 3],
        target: [f32; 3],
        start_sec: f32,
        seed: u32,
        seconds: f32,
    ) {
        let t = seconds - start_sec;
        if !(0.0..=2.05).contains(&t) {
            return;
        }
        let orig_v = Vec3::from(origin);
        let targ_v = Vec3::from(target);
        let delta = targ_v - orig_v;
        let dist = delta.length().max(0.1);
        let dir = delta / dist;
        let ortho_a = dir.any_orthogonal_vector().normalize();
        let ortho_b = dir.cross(ortho_a).normalize();

        // 1. Blinding Starburst Muzzle Flash (0..0.09s)
        if t <= 0.09 {
            let p = t / 0.09;
            let env = (t / 0.012).min(1.0) * (1.0 - p).powf(1.4);
            let flash_pos = orig_v + dir * 0.09;
            let r = (0.34 + 0.14 * (1.0 - p)) * (0.85 + 0.3 * env);
            let spin = rand01(seed, 0, 100) * std::f32::consts::TAU;
            // Primary starburst
            self.push_billboard(
                false,
                KIND_MUZZLE_FLASH,
                flash_pos,
                r,
                r,
                spin,
                p,
                rand01(seed, 1, 100) * 10.0,
                [16.0, 12.5, 6.8, env],
                [9.5, 4.0, 0.65, 0.0],
            );
            // Crossed offset secondary flare
            self.push_billboard(
                false,
                KIND_MUZZLE_FLASH,
                flash_pos + dir * 0.05,
                r * 0.72,
                r * 0.72,
                spin + 0.85,
                p,
                rand01(seed, 2, 100) * 10.0,
                [13.0, 9.5, 4.2, env * 0.85],
                [7.0, 2.5, 0.35, 0.0],
            );
            // Forward supersonic muzzle gas jet
            self.push_ribbon(
                orig_v,
                orig_v + dir * (0.52 * (0.6 + 0.4 * env)),
                0.14 * env,
                p,
                0.0,
                [12.0, 8.8, 3.6, env * 0.9],
                [6.5, 2.6, 0.4, 1.0],
            );
        }

        // 2. High-Velocity Golden-White Tracer Bullet Streak Ribbon (0..0.14s)
        if t <= 0.14 {
            let travel_dur = 0.028f32;
            let head_u = (t / travel_dur).clamp(0.0, 1.0);
            let tail_u = ((t - 0.018) / 0.11).clamp(0.0, 0.92);
            let fade = (1.0 - t / 0.14).powf(1.3);
            if head_u > tail_u + 0.01 && fade > 0.01 {
                let p0 = orig_v.lerp(targ_v, tail_u);
                let p1 = orig_v.lerp(targ_v, head_u);
                self.push_ribbon(
                    p0,
                    p1,
                    0.042 * (0.5 + 0.5 * fade),
                    t * 15.0,
                    rand01(seed, 3, 101) * 5.0,
                    [11.5, 9.4, 4.6, fade],
                    [5.8, 3.1, 0.65, 1.0], // extra = 1.0 => sharp bullet tracer taper
                );
            }
        }

        // 3. Stone Impact Ricochet Sparks (0.02..0.70s)
        if (0.018..=0.72).contains(&t) {
            let dt = t - 0.018;
            // Brief impact flash spark core
            if dt < 0.08 {
                let fp = 1.0 - dt / 0.08;
                self.push_billboard(
                    false,
                    KIND_MUZZLE_FLASH,
                    targ_v - dir * 0.04,
                    0.24 * fp,
                    0.24 * fp,
                    rand01(seed, 4, 102) * std::f32::consts::TAU,
                    dt,
                    2.5,
                    [12.0, 9.5, 4.5, fp],
                    [6.0, 2.4, 0.35, 0.0],
                );
            }
            // 28 high-velocity ricochet sparks spraying off the stone surface
            let back = -dir;
            for i in 0..28u32 {
                let life = 0.25 + rand01(seed, i, 110) * 0.45;
                if dt > life {
                    continue;
                }
                let age = dt / life;
                let spread_a = rand_signed(seed, i, 111) * 0.85;
                let spread_b = rand_signed(seed, i, 112) * 0.85;
                let spray = (back * (0.65 + rand01(seed, i, 113) * 0.7)
                    + ortho_a * spread_a
                    + ortho_b * spread_b
                    + Vec3::Y * (0.35 + rand01(seed, i, 114) * 0.65))
                    .normalize();
                let speed = 2.4 + rand01(seed, i, 115) * 4.8;
                let v0 = spray * speed;
                let g = -9.2;
                let pos = targ_v + v0 * dt + Vec3::new(0.0, 0.5 * g * dt * dt, 0.0);
                let vel = v0 + Vec3::new(0.0, g * dt, 0.0);
                let fade = (1.0 - age).powf(1.4);
                self.push_stretched_spark(
                    pos,
                    vel,
                    0.022 * (1.0 - age * 0.4),
                    0.09 + vel.length() * 0.018,
                    age,
                    i as f32,
                    [11.0, 8.2, 3.2, fade],
                    [5.2, 1.8, 0.25, 0.0],
                );
            }
        }

        // 4. Swirling Cool Blue-Gray Gunsmoke Puffs (0.03..2.0s)
        if t >= 0.025 {
            for i in 0..16u32 {
                let delay = 0.025 + rand01(seed, i, 120) * 0.14;
                let life = 1.2 + rand01(seed, i, 121) * 0.7;
                let local = (t - delay) / life;
                if local <= 0.0 || local >= 1.0 {
                    continue;
                }
                // Decelerating forward barrel push + rising curling drift
                let fwd_dist = (0.25 + rand01(seed, i, 122) * 0.95) * (1.0 - (-local * 3.8).exp());
                let curl_ang = local * 3.2 + rand01(seed, i, 123) * std::f32::consts::TAU;
                let curl_r = (0.04 + local * 0.26) * (0.6 + rand01(seed, i, 124) * 0.7);
                let rise = local * (0.45 + rand01(seed, i, 125) * 0.55);
                let pos = orig_v
                    + dir * fwd_dist
                    + ortho_a * (curl_ang.cos() * curl_r)
                    + ortho_b * (curl_ang.sin() * curl_r)
                    + Vec3::Y * rise;
                let r = (0.09 + local * 0.48) * (0.75 + 0.45 * rand01(seed, i, 126));
                let alpha = (local * 7.0).min(1.0) * (1.0 - local).powf(1.35) * 0.44;
                self.push_billboard(
                    true,
                    KIND_SMOKE,
                    pos,
                    r,
                    r,
                    local * 1.5 * rand_signed(seed, i, 127) + rand01(seed, i, 128) * std::f32::consts::TAU,
                    local,
                    rand01(seed, i, 129) * 10.0,
                    [0.42, 0.49, 0.58, alpha], // Cool blue-gray top lit cordite smoke
                    [0.16, 0.20, 0.26, 0.0],   // Deeper slate underside
                );
            }
        }
    }
}

pub(crate) struct VfxRenderer {
    alpha_pipe: w::RenderPipeline,
    additive_pipe: w::RenderPipeline,
    camera_bg: w::BindGroup,
    lighting_bg: w::BindGroup,
    #[cfg(feature = "shader-hot")]
    camera_layout: w::BindGroupLayout,
    #[cfg(feature = "shader-hot")]
    samples: u32,
    alpha_buf: w::Buffer,
    alpha_cap: usize,
    alpha_count: u32,
    add_buf: w::Buffer,
    add_cap: usize,
    add_count: u32,
    scratch_alpha: Vec<VfxQuadGpu>,
    scratch_add: Vec<VfxQuadGpu>,
}

impl VfxRenderer {
    pub fn set_lighting(&mut self, group: w::BindGroup) {
        self.lighting_bg = group;
    }
    pub fn new(
        d: &w::Device,
        camera_buf: &w::Buffer,
        lights: &lighting::Lights,
        samples: u32,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let shader = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("hdr vfx"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Vfx)
                    .into_single_source()
                    .into(),
            ),
        });
        let camera_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("vfx camera"),
            entries: &[w::BindGroupLayoutEntry {
                binding: 0,
                visibility: w::ShaderStages::VERTEX,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let camera_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("vfx camera bg"),
            layout: &camera_layout,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });
        let lighting_bg = lights.group(d, &lights.layout);
        let pipe_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("vfx layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&lights.layout)],
            immediate_size: 0,
        });
        let instance_layout = w::VertexBufferLayout {
            array_stride: size_of::<VfxQuadGpu>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        };
        let make_pipe = |label, blend| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipe_layout),
                vertex: w::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    buffers: &[Some(instance_layout.clone())],
                    compilation_options: Default::default(),
                },
                primitive: w::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(w::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: w::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(w::FragmentState {
                    module: &shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: Some(blend),
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };

        let alpha_pipe = make_pipe("vfx alpha", w::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let additive_pipe = make_pipe(
            "vfx additive",
            w::BlendState {
                color: w::BlendComponent {
                    src_factor: w::BlendFactor::One,
                    dst_factor: w::BlendFactor::One,
                    operation: w::BlendOperation::Add,
                },
                alpha: w::BlendComponent {
                    src_factor: w::BlendFactor::Zero,
                    dst_factor: w::BlendFactor::One,
                    operation: w::BlendOperation::Add,
                },
            },
        );

        let initial_cap = 256usize;
        let make_buf = |label| {
            d.create_buffer(&w::BufferDescriptor {
                label: Some(label),
                size: (initial_cap * size_of::<VfxQuadGpu>()) as u64,
                usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        Self {
            alpha_pipe,
            additive_pipe,
            camera_bg,
            lighting_bg,
            #[cfg(feature = "shader-hot")]
            camera_layout,
            #[cfg(feature = "shader-hot")]
            samples,
            alpha_buf: make_buf("vfx alpha instances"),
            alpha_cap: initial_cap,
            alpha_count: 0,
            add_buf: make_buf("vfx additive instances"),
            add_cap: initial_cap,
            add_count: 0,
            scratch_alpha: Vec::with_capacity(64),
            scratch_add: Vec::with_capacity(256),
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let pipe_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("vfx layout"),
            bind_group_layouts: &[Some(&self.camera_layout), Some(&lights.layout)],
            immediate_size: 0,
        });
        let instance_layout = w::VertexBufferLayout {
            array_stride: size_of::<VfxQuadGpu>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        };
        let make_pipe = |label, blend| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipe_layout),
                vertex: w::VertexState {
                    module: shader,
                    entry_point: Some("vertex"),
                    buffers: &[Some(instance_layout.clone())],
                    compilation_options: Default::default(),
                },
                primitive: w::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(w::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: w::MultisampleState {
                    count: self.samples,
                    ..Default::default()
                },
                fragment: Some(w::FragmentState {
                    module: shader,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: Some(blend),
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        self.alpha_pipe = make_pipe("vfx alpha", w::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        self.additive_pipe = make_pipe(
            "vfx additive",
            w::BlendState {
                color: w::BlendComponent {
                    src_factor: w::BlendFactor::One,
                    dst_factor: w::BlendFactor::One,
                    operation: w::BlendOperation::Add,
                },
                alpha: w::BlendComponent {
                    src_factor: w::BlendFactor::Zero,
                    dst_factor: w::BlendFactor::One,
                    operation: w::BlendOperation::Add,
                },
            },
        );
    }

    /// Reset per-frame VFX draw counts and scratch buffers for a brand-new resident request.
    /// VFX presets are stateless analytical functions of `(VfxEffect, time_seconds)` with no
    /// cross-frame particle simulation state; clearing counts prevents stale draws if `prepare`
    /// is skipped on an empty frame.
    pub fn reset_for_new_request(&mut self) {
        self.alpha_count = 0;
        self.add_count = 0;
        self.scratch_alpha.clear();
        self.scratch_add.clear();
    }

    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        effects: &[VfxEffect],
        seconds: f32,
        camera: &Camera,
    ) {
        self.alpha_count = 0;
        self.add_count = 0;
        if effects.is_empty() {
            return;
        }
        self.scratch_alpha.clear();
        self.scratch_add.clear();

        let cam = CameraBasis::from_camera(camera);
        {
            let mut builder = QuadBuilder {
                cam: &cam,
                alpha: &mut self.scratch_alpha,
                additive: &mut self.scratch_add,
            };
            for effect in effects {
                match *effect {
                    VfxEffect::BrazierFlame { pos, scale, seed } => {
                        builder.emit_brazier(pos, scale, seed, seconds);
                    }
                    VfxEffect::ArcaneFireball {
                        origin,
                        target,
                        start_sec,
                        flight_dur,
                        seed,
                    } => {
                        builder.emit_arcane_fireball(origin, target, start_sec, flight_dur, seed, seconds);
                    }
                    VfxEffect::CocGunshot {
                        origin,
                        target,
                        start_sec,
                        seed,
                    } => {
                        builder.emit_coc_gunshot(origin, target, start_sec, seed, seconds);
                    }
                }
            }
        }

        // Back-to-front depth sort for alpha-blended smoke puffs
        if self.scratch_alpha.len() > 1 {
            self.scratch_alpha.sort_by(|a, b| {
                let da = cam.clip_depth(Vec3::new(a.center_kind[0], a.center_kind[1], a.center_kind[2]));
                let db = cam.clip_depth(Vec3::new(b.center_kind[0], b.center_kind[1], b.center_kind[2]));
                db.total_cmp(&da)
            });
        }

        let upload = |buf: &mut w::Buffer, cap: &mut usize, data: &[VfxQuadGpu], label: &str| {
            if data.is_empty() {
                return 0u32;
            }
            if data.len() > *cap {
                let next_cap = data.len().next_power_of_two().max(256);
                *buf = d.create_buffer(&w::BufferDescriptor {
                    label: Some(label),
                    size: (next_cap * size_of::<VfxQuadGpu>()) as u64,
                    usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                *cap = next_cap;
            }
            q.write_buffer(buf, 0, bytemuck::cast_slice(data));
            data.len() as u32
        };

        self.alpha_count = upload(
            &mut self.alpha_buf,
            &mut self.alpha_cap,
            &self.scratch_alpha,
            "vfx alpha instances",
        );
        self.add_count = upload(
            &mut self.add_buf,
            &mut self.add_cap,
            &self.scratch_add,
            "vfx additive instances",
        );
    }

    pub fn draw(&self, pass: &mut w::RenderPass<'_>) {
        if self.alpha_count == 0 && self.add_count == 0 {
            return;
        }
        if self.alpha_count > 0 {
            pass.set_pipeline(&self.alpha_pipe);
            pass.set_bind_group(0, &self.camera_bg, &[]);
            pass.set_bind_group(1, &self.lighting_bg, &[]);
            pass.set_vertex_buffer(0, self.alpha_buf.slice(..));
            pass.draw(0..6, 0..self.alpha_count);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                2,
                self.alpha_count,
            );
        }
        if self.add_count > 0 {
            pass.set_pipeline(&self.additive_pipe);
            pass.set_bind_group(0, &self.camera_bg, &[]);
            pass.set_bind_group(1, &self.lighting_bg, &[]);
            pass.set_vertex_buffer(0, self.add_buf.slice(..));
            pass.draw(0..6, 0..self.add_count);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                2,
                self.add_count,
            );
        }
    }
}
