use super::{RiverChannel, smooth};
use glam::Vec2;

#[derive(Clone, Debug, PartialEq)]
pub struct RiverStonePlacement {
    pub pos: [f32; 3],
    pub yaw: f32,
    pub tilt: [f32; 2],
    pub height_m: f32,
    pub sink_frac: f32,
    /// `0` = bank boulder, `1` = shallow bed / shoreline cobble or pebble.
    pub kind: u8,
    pub variant: usize,
    pub tint: [f32; 4],
}

pub(super) fn stone_hash(mut x: u64) -> f32 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    ((x >> 40) as f32) / 16_777_215.0
}

fn stone_tint(seed: u64) -> [f32; 4] {
    let pick = stone_hash(seed);
    let shade = stone_hash(seed ^ 0x51a7);
    // Wide enough that mid-range stones do not collapse to one grey.
    if pick < 0.14 {
        let m = 0.55 + 0.40 * shade;
        [0.62 * m, 0.84 * m, 0.40 * m, 1.0]
    } else if pick < 0.48 {
        let v = 0.58 + 0.46 * shade;
        [0.78 * v, 0.86 * v, 1.02 * v, 1.0]
    } else if pick < 0.82 {
        let v = 0.72 + 0.50 * shade;
        [1.16 * v, 0.90 * v, 0.64 * v, 1.0]
    } else {
        let v = 0.88 + 0.36 * shade;
        [v, 0.96 * v, 0.88 * v, 1.0]
    }
}

fn stone_noise(x: f32, z: f32, seed: u64) -> f32 {
    let x0 = x.floor() as i32;
    let z0 = z.floor() as i32;
    let fx = x - x0 as f32;
    let fz = z - z0 as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sz = fz * fz * (3.0 - 2.0 * fz);
    let h = |ix: i32, iz: i32| {
        stone_hash(
            seed ^ (ix as u64).wrapping_mul(0x9e37_79b9) ^ (iz as u64).wrapping_mul(0x7f4a_7c15),
        )
    };
    let ab = h(x0, z0) + (h(x0 + 1, z0) - h(x0, z0)) * sx;
    let cd = h(x0, z0 + 1) + (h(x0 + 1, z0 + 1) - h(x0, z0 + 1)) * sx;
    ab + (cd - ab) * sz
}

/// Instanced pebbles start above the fine-gravel grade (`lo`). `u`² keeps a long tail
/// toward that floor and only a few at `hi`. The small end stays buried so it cannot
/// read as a dot field; the taller stones keep a crown.
fn instance_pebble(lo: f32, hi: f32, u: f32, jitter: f32) -> (f32, f32) {
    let tail = u * u;
    let height = lo + (hi - lo) * tail;
    let sink = (0.60 - 0.14 * tail + (jitter - 0.5) * 0.04).clamp(0.46, 0.62);
    (height, sink)
}

/// Matches `outdoor.wgsl` `hash21` / `vnoise` / `fbm4` at zero footprint, including the
/// gravel-bar warp in `apply_river_pebbles`. Placement uses it so cobbles sit in the
/// dark bars the shader draws, not on the empty sand.
fn wgsl_fract(x: f32) -> f32 {
    x - x.floor()
}

fn wgsl_hash21(x: f32, y: f32) -> f32 {
    let (mut px, mut py, mut pz) = (
        wgsl_fract(x * 0.1031),
        wgsl_fract(y * 0.1031),
        wgsl_fract(x * 0.1031),
    );
    let d = px * (py + 33.33) + py * (pz + 33.33) + pz * (px + 33.33);
    px += d;
    py += d;
    pz += d;
    wgsl_fract((px + py) * pz)
}

fn wgsl_vnoise(x: f32, y: f32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let ux = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let uy = fy * fy * fy * (fy * (fy * 6.0 - 15.0) + 10.0);
    let a = wgsl_hash21(x0, y0);
    let b = wgsl_hash21(x0 + 1.0, y0);
    let c = wgsl_hash21(x0, y0 + 1.0);
    let d = wgsl_hash21(x0 + 1.0, y0 + 1.0);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

fn wgsl_fbm4(mut x: f32, mut y: f32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    for _ in 0..4 {
        sum += amp * wgsl_vnoise(x, y);
        let nx = (0.8 * x + 0.6 * y) * 2.03 + 11.7;
        let ny = (-0.6 * x + 0.8 * y) * 2.03 + 7.3;
        x = nx;
        y = ny;
        amp *= 0.5;
    }
    sum / 0.9375
}

fn gravel_bar(x: f32, z: f32) -> f32 {
    let wx = wgsl_fbm4(x * 0.17 + 2.1, z * 0.17 + 8.4) - 0.5;
    let wy = wgsl_fbm4(x * 0.17 - 6.2, z * 0.17 + 3.3) - 0.5;
    wgsl_fbm4(x * 0.09 + wx * 1.6 + 4.2, z * 0.09 + wy * 1.6 - 1.7)
}

fn gravel_shade(p: Vec2) -> f32 {
    smooth(0.42, 0.66, gravel_bar(p.x, p.y))
}

/// Fill the area of a shaded bar on the wet side, not its intersection with the
/// shoreline. A separate sparse placement rule handles the waterline itself.
pub(super) fn submerged_bar_density(width: f32, distance: f32, shade: f32) -> f32 {
    let lateral = distance / width;
    let shelf = smooth(0.30, 0.55, lateral) * (1.0 - smooth(0.85, 0.96, lateral));
    shelf * smooth(0.55, 0.85, shade)
}

impl RiverChannel {
    /// `(distance, side, turn)` at `p`. `side` is positive on the left of downstream.
    /// `turn` is positive when the channel is bending left, so `side * turn > 0` is the inner bank.
    pub(super) fn lateral(&self, p: Vec2) -> Option<(f32, f32, f32)> {
        if p.cmplt(self.bounds[0]).any() || p.cmpgt(self.bounds[1]).any() {
            return None;
        }
        let radius = self.desc.half_width_m + self.desc.bank_width_m;
        let mut best = radius * radius;
        let mut found: Option<(usize, f32, Vec2)> = None;
        for &([lo, hi], a, b) in &self.tiles {
            if p.cmplt(lo).any() || p.cmpgt(hi).any() {
                continue;
            }
            for i in a..b {
                let origin = self.spine[i];
                let edge = self.spine[i + 1] - origin;
                let len2 = edge.length_squared();
                if len2 < 1e-8 {
                    continue;
                }
                let t = ((p - origin).dot(edge) / len2).clamp(0.0, 1.0);
                let q = origin + edge * t;
                let d2 = p.distance_squared(q);
                if d2 < best {
                    best = d2;
                    found = Some((i, t, edge / len2.sqrt()));
                }
            }
        }
        let (i, t, dir) = found.filter(|_| best < radius * radius)?;
        let q = self.spine[i] + (self.spine[i + 1] - self.spine[i]) * t;
        let rel = p - q;
        let side = dir.x * rel.y - dir.y * rel.x;
        // Heading change over ~10 m, not one spine step. Adjacent samples on a
        // dense spline are almost parallel, so a one-step cross product misses the bend.
        let look = 12usize;
        let prev = {
            let j = i.saturating_sub(look);
            let d = self.spine[i] - self.spine[j];
            let len = d.length();
            if j == i || len < 1e-3 { dir } else { d / len }
        };
        let next = {
            let j = (i + look).min(self.spine.len() - 1);
            let d = self.spine[j] - self.spine[i];
            let len = d.length();
            if j == i || len < 1e-3 { dir } else { d / len }
        };
        let turn = prev.x * next.y - prev.y * next.x;
        Some((best.sqrt(), side, turn))
    }

    /// Shoreline boulders plus clustered bed stones. The finest gravel is a bed normal, not an instance.
    pub fn place_stones(&self, ground: impl Fn(f32, f32) -> f32) -> Vec<RiverStonePlacement> {
        let Some(cfg) = self.desc.stones else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let w = self.desc.half_width_m;
        let bank = self.desc.bank_width_m;
        // Wide terrain-grading shoulders smooth the heightfield without pulling shoreline
        // boulders and bed cobbles metres up the dry meadow.
        let shore_band = bank.min(3.0);
        let spacing = cfg.bank_spacing_m.max(0.5);
        let end = self.spine.len() - 1;
        let pebble_span = (cfg.pebble_height_m[1] - cfg.pebble_height_m[0]).max(0.0);
        let inst_lo = cfg.pebble_height_m[0] + pebble_span * 0.45;
        let inst_hi = cfg.pebble_height_m[1];

        // 1. Shoreline boulders. Spacing jitters and noise drops whole stretches, so the
        // ring is not a metronome. A companion sits only beside the rarer large boulders.
        for &(side_sign, salt) in &[(-1.0_f32, 0x101_u64), (1.0_f32, 0x202_u64)] {
            let mut carry = 0.0_f32;
            let mut k = 0_u64;
            for i in 0..end {
                let a = self.spine[i];
                let b = self.spine[i + 1];
                let seg = b - a;
                let len = seg.length();
                if len < 1e-4 {
                    continue;
                }
                let dir = seg / len;
                let side = Vec2::new(-dir.y, dir.x) * side_sign;
                let mut t = carry;
                while t < len {
                    let s = cfg.seed ^ salt ^ k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                    let step = spacing * (0.45 + 1.30 * stone_hash(s ^ 12));
                    let along = (t + (stone_hash(s ^ 2) - 0.5) * 0.35 * spacing).clamp(0.0, len);
                    let shore = a + dir * along + side * w;
                    let gap = stone_noise(shore.x * 0.085, shore.y * 0.085, cfg.seed ^ 0xB0A1);
                    let stretch = stone_noise(shore.x * 0.028, shore.y * 0.028, cfg.seed ^ 0x51C0);
                    // High gap gate plus a long stretch gate. A low gate draws a dotted line.
                    if stone_hash(s ^ 1) > 0.08 && gap > 0.46 && stretch > 0.42 {
                        // Scatter across the shelf and shoulder, rather than putting every
                        // crown on the wet/dry contour. A coarse offset varies across pockets;
                        // local jitter separates the boulders within each pocket.
                        let offset = (stretch - 0.5) * shore_band
                            + (stone_hash(s ^ 3) - 0.5) * (0.18 * w).min(shore_band);
                        let p = shore + side * offset;
                        let u = stone_hash(s ^ 4);
                        let tail = u * u * u;
                        let h = cfg.bank_height_m[0]
                            + (cfg.bank_height_m[1] - cfg.bank_height_m[0]) * tail;
                        // Keep the +side (near camera bank in showcase) slightly lower so stones
                        // nestle in the foreground grass without blocking the river.
                        let h_scaled = if side_sign > 0.0 { h * 0.62 } else { h };
                        out.push(RiverStonePlacement {
                            pos: [p.x, ground(p.x, p.y), p.y],
                            yaw: stone_hash(s ^ 5) * std::f32::consts::TAU,
                            tilt: [
                                (stone_hash(s ^ 6) - 0.5) * 0.18,
                                (stone_hash(s ^ 7) - 0.5) * 0.18,
                            ],
                            height_m: h_scaled,
                            sink_frac: 0.38 + 0.16 * (1.0 - tail),
                            kind: 0,
                            variant: (stone_hash(s ^ 9) * 1024.0) as usize,
                            tint: stone_tint(s ^ 10),
                        });
                        if tail > 0.50 {
                            let cs = s ^ 0x55aa_1234;
                            let ang = stone_hash(cs ^ 1) * std::f32::consts::TAU;
                            let rad = 0.35 + 0.55 * stone_hash(cs ^ 2);
                            let cp = p + Vec2::new(ang.cos(), ang.sin()) * rad;
                            let (ch, sink) = instance_pebble(
                                inst_lo,
                                inst_hi,
                                stone_hash(cs ^ 3),
                                stone_hash(cs ^ 7),
                            );
                            out.push(RiverStonePlacement {
                                pos: [cp.x, ground(cp.x, cp.y), cp.y],
                                yaw: stone_hash(cs ^ 4) * std::f32::consts::TAU,
                                tilt: [
                                    (stone_hash(cs ^ 5) - 0.5) * 0.24,
                                    (stone_hash(cs ^ 6) - 0.5) * 0.24,
                                ],
                                height_m: ch,
                                sink_frac: sink,
                                kind: 1,
                                variant: (stone_hash(cs ^ 8) * 1024.0) as usize,
                                tint: stone_tint(cs ^ 9),
                            });
                        }
                    }
                    k += 1;
                    t += step;
                }
                carry = t - len;
            }
        }

        // 2. Medium and rare large bed stones. Noise bars leave empty sand; the channel
        // center stays sparse and inner bends pick up more than the outer bank.
        if cfg.pebble_density_per_100m2 > 0.0 {
            let cell = (100.0 / cfg.pebble_density_per_100m2)
                .sqrt()
                .clamp(0.45, 4.0);
            let gx0 = (self.bounds[0].x / cell).floor() as i32;
            let gx1 = (self.bounds[1].x / cell).ceil() as i32;
            let gz0 = (self.bounds[0].y / cell).floor() as i32;
            let gz1 = (self.bounds[1].y / cell).ceil() as i32;
            let max_d = w + shore_band * 0.55;
            for gz in gz0..=gz1 {
                for gx in gx0..=gx1 {
                    let s = cfg.seed
                        ^ ((gx as u64).wrapping_mul(0x27d4_eb2d))
                        ^ ((gz as u64).wrapping_mul(0x1656_67b1));
                    let p = Vec2::new(
                        (gx as f32 + 0.10 + 0.80 * stone_hash(s ^ 1)) * cell,
                        (gz as f32 + 0.10 + 0.80 * stone_hash(s ^ 2)) * cell,
                    );
                    let Some((d, side, turn)) = self.lateral(p) else {
                        continue;
                    };
                    if d > max_d {
                        continue;
                    }
                    let bank_t = smooth(w * 0.25, w * 0.95, d);
                    let bend = (turn.abs() / 0.12).clamp(0.0, 1.0);
                    let inner = if side * turn > 0.0 { bend } else { 0.0 };
                    let bar = stone_noise(p.x * 0.09, p.y * 0.09, cfg.seed ^ 0xBA12);
                    let mott = stone_noise(p.x * 0.23, p.y * 0.23, cfg.seed ^ 0xA071);
                    let field = (0.78 * bar + 0.22 * mott).clamp(0.0, 1.0);
                    let cluster = smooth(0.30 - 0.12 * inner, 0.62 - 0.08 * inner, field);
                    // Same field the shader darkens. A 0.15 floor left the visible
                    // cobbles on the pale sand (069 matched 066). Require the bar.
                    let shade = gravel_shade(p);
                    if shade < 0.55 {
                        continue;
                    }
                    // 075's far waterline matched 072. A bar that follows the bank
                    // keeps every cell there, so the shore stays a dotted row.
                    // Only pockets of that line may hold stones.
                    let waterline = smooth(w * 0.85, w * 0.98, d);
                    if waterline > 0.45 {
                        let pocket = stone_noise(p.x * 0.08, p.y * 0.08, cfg.seed ^ 0xC0A7);
                        if pocket < 0.80 {
                            continue;
                        }
                    }
                    // Outer bank of a real bend stays thinner than the inner bank.
                    // The channel floor stays low so mid-river does not fill with dots.
                    let is_outer = turn.abs() > 0.08 && inner == 0.0;
                    let outer_cut = if is_outer { 0.55 } else { 1.0 };
                    // Submerged point bars accumulate on inner bends and straight shelves,
                    // not on scoured outer cutbanks.
                    let bar_core = if is_outer {
                        0.0
                    } else {
                        submerged_bar_density(w, d, shade)
                    };
                    let pocket_keep = (0.05 + 0.95 * bank_t) * cluster;
                    let keep = pocket_keep.max(0.85 * bar_core) * outer_cut;
                    if stone_hash(s ^ 3) > keep {
                        continue;
                    }
                    let (h, sink) =
                        instance_pebble(inst_lo, inst_hi, stone_hash(s ^ 4), stone_hash(s ^ 8));
                    out.push(RiverStonePlacement {
                        pos: [p.x, ground(p.x, p.y), p.y],
                        yaw: stone_hash(s ^ 5) * std::f32::consts::TAU,
                        tilt: [
                            (stone_hash(s ^ 6) - 0.5) * 0.26,
                            (stone_hash(s ^ 7) - 0.5) * 0.26,
                        ],
                        height_m: h,
                        sink_frac: sink,
                        kind: 1,
                        variant: (stone_hash(s ^ 9) * 1024.0) as usize,
                        tint: stone_tint(s ^ 10),
                    });
                    // A second stone beside the first, banks only. Same size curve, so the
                    // long tail stays. The channel does not get this mate.
                    if bank_t > 0.55 && stone_hash(s ^ 11) < 0.85 * bank_t {
                        let ang = stone_hash(s ^ 12) * std::f32::consts::TAU;
                        let rad = cell * (0.22 + 0.28 * stone_hash(s ^ 13));
                        let cp = p + Vec2::new(ang.cos(), ang.sin()) * rad;
                        if gravel_shade(cp) >= 0.55
                            && self.lateral(cp).is_some_and(|(d2, _, _)| d2 <= max_d)
                        {
                            let ms = s ^ 0x0B0A_7711;
                            let (mh, msink) = instance_pebble(
                                inst_lo,
                                inst_hi,
                                stone_hash(ms ^ 4),
                                stone_hash(ms ^ 8),
                            );
                            out.push(RiverStonePlacement {
                                pos: [cp.x, ground(cp.x, cp.y), cp.y],
                                yaw: stone_hash(ms ^ 5) * std::f32::consts::TAU,
                                tilt: [
                                    (stone_hash(ms ^ 6) - 0.5) * 0.26,
                                    (stone_hash(ms ^ 7) - 0.5) * 0.26,
                                ],
                                height_m: mh,
                                sink_frac: msink,
                                kind: 1,
                                variant: (stone_hash(ms ^ 9) * 1024.0) as usize,
                                tint: stone_tint(ms ^ 10),
                            });
                        }
                    }
                    // The bar gate can leave a large-heavy handful. A buried small mate
                    // sits only in a dark bar on the bank, so the long tail holds and
                    // the channel stays empty sand.
                    let mate_density = bank_t.max(bar_core);
                    if mate_density > 0.55 && stone_hash(s ^ 15) < 0.85 * mate_density {
                        let ang = stone_hash(s ^ 16) * std::f32::consts::TAU;
                        let rad = cell * (0.18 + 0.22 * stone_hash(s ^ 17));
                        let cp = p + Vec2::new(ang.cos(), ang.sin()) * rad;
                        if gravel_shade(cp) >= 0.55
                            && self.lateral(cp).is_some_and(|(d2, _, _)| d2 <= max_d)
                        {
                            let u = stone_hash(s ^ 18) * 0.52;
                            let (mh, msink) =
                                instance_pebble(inst_lo, inst_hi, u, stone_hash(s ^ 19));
                            let ss = s ^ 0x51A7_0E11;
                            out.push(RiverStonePlacement {
                                pos: [cp.x, ground(cp.x, cp.y), cp.y],
                                yaw: stone_hash(ss ^ 5) * std::f32::consts::TAU,
                                tilt: [
                                    (stone_hash(ss ^ 6) - 0.5) * 0.26,
                                    (stone_hash(ss ^ 7) - 0.5) * 0.26,
                                ],
                                height_m: mh,
                                sink_frac: msink,
                                kind: 1,
                                variant: (stone_hash(ss ^ 9) * 1024.0) as usize,
                                tint: stone_tint(ss ^ 10),
                            });
                        }
                    }
                }
            }
        }
        out
    }
}
