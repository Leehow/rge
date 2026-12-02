//! Deterministic, tiling noise for the volumetric cloud layer (ADR-025, docs/08 §8.3j).
//!
//! Everything here is generated on the CPU from a seed so the volumes are reproducible and
//! testable without a GPU:
//! - [`base_volume`]: 128³ RGBA8. R = Perlin-Worley (Perlin fBm "dilated" by inverted Worley,
//!   Schneider 2015), G/B/A = inverted Worley fBm at 2×, 4×, 8× the base frequency. The cloud
//!   shader builds the base shape from R eroded by the G/B/A fBm.
//! - [`detail_volume`]: 32³ RGBA8, RGB = inverted Worley fBm at three frequencies (erosion of
//!   the base shape's edges).
//! - [`weather_map`]: 2D RGBA8. R = coverage field, histogram-equalised to a uniform
//!   distribution so a data `coverage` of c covers a fraction c of the map (threshold 1 − c);
//!   G = cloud type (0 stratus .. 1 cumulus), also equalised.
//! - [`blue_noise`]: 2D void-and-cluster blue noise (R8, a permutation of ranks) for the
//!   per-pixel ray-start jitter.
//!
//! All volumes tile: every lattice (Perlin gradients, Worley feature points) wraps with the
//! texture, so `sample(p) == sample(p + 1)` per axis and repeat seams are invisible.
use std::sync::{Arc, Mutex, OnceLock};

/// Edge of the base-shape volume (texels).
pub const BASE_SIZE: u32 = 128;
/// Edge of the detail-erosion volume (texels).
pub const DETAIL_SIZE: u32 = 32;
/// Edge of the 2D weather map (texels).
pub const WEATHER_SIZE: u32 = 512;
/// Edge of the blue-noise tile (texels).
pub const BLUE_NOISE_SIZE: u32 = 64;

#[inline]
fn pcg(mut v: u32) -> u32 {
    v = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((v >> ((v >> 28) + 4)) ^ v).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

#[inline]
fn hash3(x: u32, y: u32, z: u32, seed: u32) -> u32 {
    pcg(x ^ pcg(y ^ pcg(z ^ pcg(seed))))
}

#[inline]
fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

#[inline]
fn wrap(i: i32, period: u32) -> u32 {
    i.rem_euclid(period as i32) as u32
}

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn remap(v: f32, lo: f32, hi: f32, nlo: f32, nhi: f32) -> f32 {
    nlo + (v - lo) / (hi - lo).max(1e-6) * (nhi - nlo)
}

const GRAD3: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// Periodic 3D gradient (Perlin) noise in about [-1, 1]; `p` in lattice units, lattice period
/// `period` per axis.
pub fn perlin3(p: [f32; 3], period: u32, seed: u32) -> f32 {
    let i = p.map(|v| v.floor() as i32);
    let f: [f32; 3] = std::array::from_fn(|k| p[k] - i[k] as f32);
    let u = f.map(fade);
    let g = |dx: i32, dy: i32, dz: i32| {
        let h = hash3(
            wrap(i[0] + dx, period),
            wrap(i[1] + dy, period),
            wrap(i[2] + dz, period),
            seed,
        );
        let gr = GRAD3[(h % 12) as usize];
        gr[0] * (f[0] - dx as f32) + gr[1] * (f[1] - dy as f32) + gr[2] * (f[2] - dz as f32)
    };
    let x00 = lerp(g(0, 0, 0), g(1, 0, 0), u[0]);
    let x10 = lerp(g(0, 1, 0), g(1, 1, 0), u[0]);
    let x01 = lerp(g(0, 0, 1), g(1, 0, 1), u[0]);
    let x11 = lerp(g(0, 1, 1), g(1, 1, 1), u[0]);
    lerp(lerp(x00, x10, u[1]), lerp(x01, x11, u[1]), u[2])
}

/// Periodic Perlin fBm over the unit cube (`uvw` in [0, 1)), `base` lattice cells per unit;
/// output remapped to about [0, 1].
pub fn perlin_fbm3(uvw: [f32; 3], base: u32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;
    let mut freq = base;
    for o in 0..octaves {
        sum += perlin3(
            uvw.map(|v| v * freq as f32),
            freq,
            seed.wrapping_add(o * 7919),
        ) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2;
    }
    (sum / norm * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// Feature points of a periodic Worley lattice (one jittered point per cell).
struct Cells {
    period: u32,
    points: Vec<[f32; 3]>,
}

impl Cells {
    fn new(period: u32, seed: u32) -> Self {
        let n = period as usize;
        let mut points = Vec::with_capacity(n * n * n);
        for z in 0..period {
            for y in 0..period {
                for x in 0..period {
                    let h = hash3(x, y, z, seed);
                    points.push([unit(h), unit(pcg(h)), unit(pcg(pcg(h)))]);
                }
            }
        }
        Self { period, points }
    }

    /// Inverted, normalised F1 distance in [0, 1] (1 at a feature point): billowy cells.
    fn inverted_f1(&self, p: [f32; 3]) -> f32 {
        let i = p.map(|v| v.floor() as i32);
        let f: [f32; 3] = std::array::from_fn(|k| p[k] - i[k] as f32);
        let n = self.period;
        let mut best = f32::MAX;
        for dz in -1..=1 {
            let cz = wrap(i[2] + dz, n) as usize;
            for dy in -1..=1 {
                let cy = wrap(i[1] + dy, n) as usize;
                for dx in -1..=1 {
                    let cx = wrap(i[0] + dx, n) as usize;
                    let fp = self.points[(cz * n as usize + cy) * n as usize + cx];
                    let d = [
                        dx as f32 + fp[0] - f[0],
                        dy as f32 + fp[1] - f[1],
                        dz as f32 + fp[2] - f[2],
                    ];
                    best = best.min(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
                }
            }
        }
        // Max F1 for one point per unit cell is sqrt(3)/... in practice < 1; clamp.
        (1.0 - best.sqrt()).clamp(0.0, 1.0)
    }
}

/// Three-octave inverted Worley fBm (0.625, 0.25, 0.125) with lattices `f`, `2f`, `4f` cells
/// per unit.
struct WorleyFbm {
    octaves: [Cells; 3],
}

impl WorleyFbm {
    fn new(f: u32, seed: u32) -> Self {
        Self {
            octaves: [
                Cells::new(f, seed),
                Cells::new(f * 2, seed.wrapping_add(101)),
                Cells::new(f * 4, seed.wrapping_add(211)),
            ],
        }
    }
    fn sample(&self, uvw: [f32; 3]) -> f32 {
        let w = [0.625, 0.25, 0.125];
        self.octaves
            .iter()
            .zip(w)
            .map(|(c, w)| c.inverted_f1(uvw.map(|v| v * c.period as f32)) * w)
            .sum()
    }
}

/// Generators of the base-shape channels as continuous periodic functions of `uvw` (period 1).
struct BaseFns {
    seed: u32,
    worley: WorleyFbm,
    g: WorleyFbm,
    b: WorleyFbm,
    a: WorleyFbm,
}

impl BaseFns {
    fn new(seed: u32) -> Self {
        Self {
            seed,
            worley: WorleyFbm::new(4, seed ^ 0x51ed),
            g: WorleyFbm::new(8, seed ^ 0x2b7e),
            b: WorleyFbm::new(16, seed ^ 0x9a31),
            a: WorleyFbm::new(32, seed ^ 0x77c5),
        }
    }
    fn sample(&self, uvw: [f32; 3]) -> [f32; 4] {
        let perlin = perlin_fbm3(uvw, 4, 5, self.seed);
        let worley = self.worley.sample(uvw);
        // Perlin-Worley: Perlin dilated by the inverted Worley so blobs get round, billowy edges.
        let pw = remap(perlin, worley - 1.0, 1.0, 0.0, 1.0).clamp(0.0, 1.0);
        [
            pw,
            self.g.sample(uvw),
            self.b.sample(uvw),
            self.a.sample(uvw),
        ]
    }
}

struct DetailFns {
    w: [WorleyFbm; 3],
}

impl DetailFns {
    fn new(seed: u32) -> Self {
        Self {
            w: [
                WorleyFbm::new(2, seed ^ 0x1234),
                WorleyFbm::new(4, seed ^ 0x5678),
                WorleyFbm::new(8, seed ^ 0x9abc),
            ],
        }
    }
    fn sample(&self, uvw: [f32; 3]) -> [f32; 4] {
        [
            self.w[0].sample(uvw),
            self.w[1].sample(uvw),
            self.w[2].sample(uvw),
            1.0,
        ]
    }
}

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Fill a `size³` RGBA8 volume from `f(uvw)` at texel centres, sliced over worker threads.
fn fill_volume(size: u32, f: &(dyn Fn([f32; 3]) -> [f32; 4] + Sync)) -> Vec<[u8; 4]> {
    let n = size as usize;
    let mut out = vec![[0u8; 4]; n * n * n];
    let threads = std::thread::available_parallelism()
        .map_or(4, |t| t.get())
        .clamp(1, 16);
    let slices_per = n.div_ceil(threads);
    std::thread::scope(|s| {
        for (chunk_index, chunk) in out.chunks_mut(n * n * slices_per).enumerate() {
            s.spawn(move || {
                for (k, texel) in chunk.iter_mut().enumerate() {
                    let idx = chunk_index * n * n * slices_per + k;
                    let (x, y, z) = (idx % n, (idx / n) % n, idx / (n * n));
                    let uvw = [x, y, z].map(|c| (c as f32 + 0.5) / size as f32);
                    *texel = f(uvw).map(to_u8);
                }
            });
        }
    });
    out
}

/// `size³` RGBA8 base-shape volume, x fastest then y then z.
pub fn base_volume(size: u32, seed: u32) -> Vec<[u8; 4]> {
    let f = BaseFns::new(seed);
    fill_volume(size, &|p| f.sample(p))
}

/// `size³` RGBA8 detail-erosion volume.
pub fn detail_volume(size: u32, seed: u32) -> Vec<[u8; 4]> {
    let f = DetailFns::new(seed);
    fill_volume(size, &|p| f.sample(p))
}

/// Periodic 2D Perlin fBm sampled on the `z = 0` plane of the 3D lattice.
fn perlin_fbm2(uv: [f32; 2], base: u32, octaves: u32, seed: u32) -> f32 {
    perlin_fbm3([uv[0], uv[1], 0.0], base, octaves, seed)
}

/// Replace values by their rank / (n − 1) (stable: ties by index), giving a uniform histogram.
pub fn equalize(values: &mut [f32]) {
    let n = values.len();
    if n < 2 {
        return;
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]).then(a.cmp(&b)));
    let mut out = vec![0.0; n];
    for (rank, &i) in order.iter().enumerate() {
        out[i] = rank as f32 / (n - 1) as f32;
    }
    values.copy_from_slice(&out);
}

/// `size²` RGBA8 weather map: R = equalised coverage field, G = equalised cloud type,
/// B = 0, A = 255. `feature_cells` = coverage blobs across the tile (larger = smaller clouds).
pub fn weather_map(size: u32, seed: u32, feature_cells: u32) -> Vec<[u8; 4]> {
    let n = size as usize;
    let cells = feature_cells.max(1);
    let worley = Cells2::new(cells * 2, seed ^ 0xbeef);
    let mut cov = vec![0.0f32; n * n];
    let mut kind = vec![0.0f32; n * n];
    for y in 0..n {
        for x in 0..n {
            let uv = [
                (x as f32 + 0.5) / size as f32,
                (y as f32 + 0.5) / size as f32,
            ];
            let p = perlin_fbm2(uv, cells, 5, seed);
            let w = worley.inverted_f1([uv[0] * (cells * 2) as f32, uv[1] * (cells * 2) as f32]);
            cov[y * n + x] = remap(p, w - 1.0, 1.0, 0.0, 1.0).clamp(0.0, 1.0) * 0.7 + p * 0.3;
            kind[y * n + x] = perlin_fbm2(uv, (cells / 2).max(1), 3, seed ^ 0x7777);
        }
    }
    equalize(&mut cov);
    equalize(&mut kind);
    cov.iter()
        .zip(&kind)
        .map(|(&c, &k)| [to_u8(c), to_u8(k), 0, 255])
        .collect()
}

struct Cells2 {
    period: u32,
    points: Vec<[f32; 2]>,
}

impl Cells2 {
    fn new(period: u32, seed: u32) -> Self {
        let points = (0..period * period)
            .map(|i| {
                let h = hash3(i % period, i / period, 0, seed);
                [unit(h), unit(pcg(h))]
            })
            .collect();
        Self { period, points }
    }
    fn inverted_f1(&self, p: [f32; 2]) -> f32 {
        let i = p.map(|v| v.floor() as i32);
        let f = [p[0] - i[0] as f32, p[1] - i[1] as f32];
        let mut best = f32::MAX;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let c = (wrap(i[1] + dy, self.period) * self.period + wrap(i[0] + dx, self.period))
                    as usize;
                let fp = self.points[c];
                let d = [dx as f32 + fp[0] - f[0], dy as f32 + fp[1] - f[1]];
                best = best.min(d[0] * d[0] + d[1] * d[1]);
            }
        }
        (1.0 - best.sqrt()).clamp(0.0, 1.0)
    }
}

/// `size²` void-and-cluster blue noise (Ulichney 1993): ranks 0..size² mapped to u8, toroidal
/// Gaussian energy (σ = 1.5).
pub fn blue_noise(size: u32, seed: u32) -> Vec<u8> {
    let n = size as usize;
    let total = n * n;
    let sigma = 1.5f32;
    // Toroidal energy kernel by offset.
    let mut kernel = vec![0.0f32; total];
    for dy in 0..n {
        for dx in 0..n {
            let ox = dx.min(n - dx) as f32;
            let oy = dy.min(n - dy) as f32;
            kernel[dy * n + dx] = (-(ox * ox + oy * oy) / (2.0 * sigma * sigma)).exp();
        }
    }
    let mut energy = vec![0.0f32; total];
    let splat = |energy: &mut [f32], i: usize, s: f32| {
        let (ix, iy) = (i % n, i / n);
        for y in 0..n {
            let ky = (y + n - iy) % n;
            for x in 0..n {
                let kx = (x + n - ix) % n;
                energy[y * n + x] += s * kernel[ky * n + kx];
            }
        }
    };
    // Initial binary pattern: ~10 % ones, seeded.
    let ones = (total / 10).max(1);
    let mut bits = vec![false; total];
    let mut placed = 0;
    let mut h = seed;
    while placed < ones {
        h = pcg(h.wrapping_add(0x9e37_79b9));
        let i = (h as usize) % total;
        if !bits[i] {
            bits[i] = true;
            placed += 1;
            splat(&mut energy, i, 1.0);
        }
    }
    let tightest = |bits: &[bool], energy: &[f32]| {
        (0..total)
            .filter(|&i| bits[i])
            .max_by(|&a, &b| energy[a].total_cmp(&energy[b]).then(b.cmp(&a)))
            .unwrap()
    };
    let largest_void = |bits: &[bool], energy: &[f32]| {
        (0..total)
            .filter(|&i| !bits[i])
            .min_by(|&a, &b| energy[a].total_cmp(&energy[b]).then(a.cmp(&b)))
            .unwrap()
    };
    // Relax the initial pattern: move the tightest cluster into the largest void.
    for _ in 0..total {
        let c = tightest(&bits, &energy);
        bits[c] = false;
        splat(&mut energy, c, -1.0);
        let v = largest_void(&bits, &energy);
        if v == c {
            bits[c] = true;
            splat(&mut energy, c, 1.0);
            break;
        }
        bits[v] = true;
        splat(&mut energy, v, 1.0);
    }
    let mut rank = vec![0usize; total];
    // Phase 1: ranks below the initial count, removing tightest clusters.
    {
        let mut b = bits.clone();
        let mut e = energy.clone();
        for r in (0..ones).rev() {
            let c = tightest(&b, &e);
            b[c] = false;
            splat(&mut e, c, -1.0);
            rank[c] = r;
        }
    }
    // Phase 2/3: fill the largest voids up to all ones.
    for r in ones..total {
        let v = largest_void(&bits, &energy);
        bits[v] = true;
        splat(&mut energy, v, 1.0);
        rank[v] = r;
    }
    rank.iter().map(|&r| (r * 256 / total) as u8).collect()
}

/// The generated cloud textures for one seed, shared by every renderer in the process.
pub struct CloudNoise {
    pub base: Vec<[u8; 4]>,
    pub detail: Vec<[u8; 4]>,
    pub blue: Vec<u8>,
}

/// Process-wide cache of [`CloudNoise`] by seed (generation takes ~0.2 s in release).
pub fn shared_noise(seed: u32) -> Arc<CloudNoise> {
    static CACHE: OnceLock<Mutex<Vec<(u32, Arc<CloudNoise>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, n)) = cache.lock().unwrap().iter().find(|(s, _)| *s == seed) {
        return Arc::clone(n);
    }
    let noise = Arc::new(CloudNoise {
        base: base_volume(BASE_SIZE, seed),
        detail: detail_volume(DETAIL_SIZE, seed),
        blue: blue_noise(BLUE_NOISE_SIZE, seed),
    });
    cache.lock().unwrap().push((seed, Arc::clone(&noise)));
    noise
}

/// Process-wide cache of weather maps by `(seed, feature_cells)`.
pub fn shared_weather(seed: u32, feature_cells: u32) -> Arc<Vec<[u8; 4]>> {
    static CACHE: OnceLock<Mutex<Vec<((u32, u32), Arc<Vec<[u8; 4]>>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (seed, feature_cells);
    if let Some((_, n)) = cache.lock().unwrap().iter().find(|(s, _)| *s == key) {
        return Arc::clone(n);
    }
    let map = Arc::new(weather_map(WEATHER_SIZE, seed, feature_cells));
    cache.lock().unwrap().push((key, Arc::clone(&map)));
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_are_deterministic_and_seeded() {
        let a = base_volume(16, 7);
        let b = base_volume(16, 7);
        let c = base_volume(16, 8);
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(detail_volume(8, 3), detail_volume(8, 3));
        assert_eq!(weather_map(32, 5, 4), weather_map(32, 5, 4));
        assert_eq!(blue_noise(16, 9), blue_noise(16, 9));
        assert_ne!(blue_noise(16, 9), blue_noise(16, 10));
    }

    #[test]
    fn base_and_detail_functions_are_periodic() {
        let base = BaseFns::new(42);
        let detail = DetailFns::new(42);
        for p in [[0.13, 0.71, 0.42], [0.99, 0.01, 0.5], [0.3, 0.3, 0.97]] {
            for axis in 0..3 {
                let mut q = p;
                q[axis] += 1.0;
                let (a, b) = (base.sample(p), base.sample(q));
                for k in 0..4 {
                    assert!(
                        (a[k] - b[k]).abs() < 1e-4,
                        "base channel {k} axis {axis}: {} vs {}",
                        a[k],
                        b[k]
                    );
                }
                let (a, b) = (detail.sample(p), detail.sample(q));
                for k in 0..3 {
                    assert!((a[k] - b[k]).abs() < 1e-4, "detail channel {k} axis {axis}");
                }
            }
        }
    }

    /// The wrap seam (last texel next to the first) is no rougher than ordinary neighbours.
    #[test]
    fn volume_has_no_seam_at_the_wrap() {
        let n = 32usize;
        let v = base_volume(n as u32, 11);
        let at = |x: usize, y: usize, z: usize| v[(z * n + y) * n + x][0] as f32;
        let (mut inner, mut seam) = (0.0f32, 0.0f32);
        for z in 0..n {
            for y in 0..n {
                for x in 0..n - 1 {
                    inner += (at(x + 1, y, z) - at(x, y, z)).abs();
                }
                seam += (at(0, y, z) - at(n - 1, y, z)).abs();
            }
        }
        let inner = inner / ((n - 1) * n * n) as f32;
        let seam = seam / (n * n) as f32;
        assert!(seam < inner * 1.5 + 0.5, "seam {seam} vs inner {inner}");
    }

    #[test]
    fn weather_coverage_is_uniform_so_thresholds_match_coverage() {
        let w = weather_map(64, 3, 4);
        for c in [0.2f32, 0.5, 0.85] {
            let thr = 1.0 - c;
            let frac =
                w.iter().filter(|t| t[0] as f32 / 255.0 > thr).count() as f32 / w.len() as f32;
            assert!((frac - c).abs() < 0.02, "coverage {c}: fraction {frac}");
        }
        // Tiles: equalised field still varies smoothly across the wrap (no hard seam).
        let n = 64;
        let mut seam = 0.0;
        let mut inner = 0.0;
        for y in 0..n {
            seam += (w[y * n][0] as f32 - w[y * n + n - 1][0] as f32).abs();
            inner += (w[y * n + 1][0] as f32 - w[y * n][0] as f32).abs();
        }
        assert!(
            seam < inner * 2.0 + n as f32 * 4.0,
            "seam {seam} inner {inner}"
        );
    }

    #[test]
    fn blue_noise_is_a_flat_histogram_with_little_low_frequency_energy() {
        let n = 32usize;
        let b = blue_noise(n as u32, 1);
        let mut hist = [0usize; 256];
        for &v in &b {
            hist[v as usize] += 1;
        }
        let per = n * n / 256;
        assert!(hist.iter().all(|&h| h == per), "histogram not flat");
        // 3x3 box filter: blue noise averages out far better than white noise (var/9).
        let f: Vec<f32> = b.iter().map(|&v| v as f32 / 255.0).collect();
        let mean = f.iter().sum::<f32>() / f.len() as f32;
        let var = f.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / f.len() as f32;
        let mut box_var = 0.0;
        for y in 0..n {
            for x in 0..n {
                let mut s = 0.0;
                for dy in 0..3 {
                    for dx in 0..3 {
                        s += f[((y + dy) % n) * n + (x + dx) % n];
                    }
                }
                box_var += (s / 9.0 - mean).powi(2);
            }
        }
        box_var /= (n * n) as f32;
        assert!(
            box_var < var / 9.0 * 0.5,
            "box variance {box_var} vs white {}",
            var / 9.0
        );
    }
}
