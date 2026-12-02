//! Procedural, linear RGBA smoke sprite from c2e2bb4f; no imported textures.
use super::sim::hash01;

pub const SPRITE_PX: u32 = 128;

/// One square RGBA8 sprite layer (mip 0).
#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub size: u32,
    pub rgba: Vec<u8>,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Value noise on a lattice, smooth interpolation, `seed`-dependent.
fn vnoise(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let h = |dx: i32, dy: i32| {
        let k = ((ix as i32 + dx) as u32).wrapping_mul(73_856_093)
            ^ ((iy as i32 + dy) as u32).wrapping_mul(19_349_663);
        hash01(seed, k, 7)
    };
    let a = h(0, 0) + (h(1, 0) - h(0, 0)) * ux;
    let b = h(0, 1) + (h(1, 1) - h(0, 1)) * ux;
    a + (b - a) * uy
}

fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut v, mut amp, mut f, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..octaves {
        v += amp
            * vnoise(
                x * f + 17.3 * o as f32,
                y * f - 9.1 * o as f32,
                seed.wrapping_add(o),
            );
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    v / norm
}

fn layer(f: impl Fn(f32, f32) -> ([f32; 3], f32)) -> Sprite {
    let n = SPRITE_PX;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            // Centred coordinates in [-1, 1].
            let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let (c, a) = f(u, v);
            for ch in c {
                rgba.push((ch.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            rgba.push((a.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    Sprite { size: n, rgba }
}

/// A billowing puff: soft radial core broken up by fBm at the rim; `wisp` widens the noise.
fn puff(seed: u32, rim_noise: f32, freq: f32, core: f32) -> Sprite {
    layer(|u, v| {
        let r = (u * u + v * v).sqrt();
        let n = fbm(u * freq + 3.0, v * freq - 1.0, 5, seed);
        let edge = 1.0 - smooth(core, 1.0, r + (n - 0.5) * rim_noise);
        let density = edge * (0.55 + 0.45 * n);
        // Slightly darker lumps inside (self-occlusion detail), white otherwise.
        let shade = 0.82 + 0.18 * fbm(u * freq * 1.7, v * freq * 1.7, 3, seed ^ 0x55);
        ([shade; 3], density.powf(1.2))
    })
}

pub fn smoke() -> Sprite {
    puff(11, 0.55, 2.2, 0.15)
}

/// Box-filtered mip chain (mip 0 first) of a square power-of-two RGBA8 sprite.
pub fn mip_chain(s: &Sprite) -> Vec<Vec<u8>> {
    let mut out = vec![s.rgba.clone()];
    let mut n = s.size as usize;
    while n > 1 {
        let prev = out.last().unwrap();
        let m = n / 2;
        let mut next = vec![0u8; m * m * 4];
        for y in 0..m {
            for x in 0..m {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| prev[(yy * n + xx) * 4 + c] as u32;
                    let sum = at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1);
                    next[(y * m + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push(next);
        n = m;
    }
    out
}
