//! Deterministic 2D gradient noise and smoothing helpers shared by ground relief and terrain
//! generation (moved from `agf-assets::terrain_gen`, WBC slice 2).

pub fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// 2D gradient noise in roughly [-1, 1].
pub fn gradient_noise(seed: u64, x: f64, y: f64) -> f64 {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (ix, iy) = (x0 as i64, y0 as i64);
    let grad = |cx: i64, cy: i64, dx: f64, dy: f64| {
        let h = splitmix(seed ^ splitmix((cx as u64).wrapping_mul(0x632B_E59B_D9B4_E019) ^ (cy as u64)));
        let a = (h >> 11) as f64 / (1u64 << 53) as f64 * std::f64::consts::TAU;
        a.cos() * dx + a.sin() * dy
    };
    let fade = |t: f64| t * t * t * (t * (t * 6. - 15.) + 10.);
    let (u, v) = (fade(fx), fade(fy));
    let n00 = grad(ix, iy, fx, fy);
    let n10 = grad(ix + 1, iy, fx - 1., fy);
    let n01 = grad(ix, iy + 1, fx, fy - 1.);
    let n11 = grad(ix + 1, iy + 1, fx - 1., fy - 1.);
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    // Max magnitude of unit-gradient 2D noise is sqrt(2)/2; rescale towards [-1, 1].
    (a + (b - a) * v) * std::f64::consts::SQRT_2
}

pub fn smoothstep_f64(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0).max(1e-9)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn smoothstep_f32(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
