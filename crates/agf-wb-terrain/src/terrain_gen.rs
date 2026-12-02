//! Deterministic CPU terrain: seeded fbm/ridged gradient noise + droplet hydraulic erosion
//! (moved from `agf-assets::terrain_gen`, WBC slice 2).
//!
//! The grid is `resolution x resolution` samples, row-major (`z * resolution + x`), spanning
//! `size_m` metres centred on the world origin (sample spacing `size_m / (resolution - 1)`).
use crate::desc::{Erosion, FarRing, NoiseKind, NoiseLayer, TerrainDesc};
use agf_geom::Heightfield;
use agf_wb_ground::{gradient_noise, smoothstep_f64 as smoothstep, splitmix};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Decoded 16-bit greyscale DEM raster passed into [`generate_far_ring_with_dem`] by IO-capable
/// callers (e.g. `agf-assets` / `agf-client`) so `agf-wb-terrain` stays pure CPU with zero file IO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarRingDem {
    pub width: u32,
    pub height: u32,
    pub samples: Vec<u16>,
}

/// Bump when the generation algorithm changes so stale cache entries are never reused.
pub const GENERATOR_VERSION: u32 = 1;

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = splitmix(self.0);
        self.0
    }
    /// Uniform in [0, 1).
    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Layer value in [-amplitude, amplitude] (ridged is re-centred to be zero-mean-ish).
fn layer_value(l: &NoiseLayer, seed: u64, x_km: f64, z_km: f64) -> f64 {
    // Optional domain warp (ag/d6-atmosphere): bends ridges out of straight noise lines.
    let (x_km, z_km) = if l.warp_km > 0.0 {
        let wf = l.frequency_per_km * 0.55;
        let wx = gradient_noise(splitmix(seed ^ 0x5741_5250_0001), x_km * wf, z_km * wf) * l.warp_km;
        let wz = gradient_noise(splitmix(seed ^ 0x5741_5250_0002), x_km * wf + 5.2, z_km * wf - 3.7) * l.warp_km;
        (x_km + wx, z_km + wz)
    } else {
        (x_km, z_km)
    };
    let (mut freq, mut amp, mut sum, mut norm) = (l.frequency_per_km, 1.0, 0.0, 0.0);
    let mut weight = 1.0;
    for o in 0..l.octaves {
        let s = seed.wrapping_add(splitmix(o as u64 + 1));
        let n = gradient_noise(s, x_km * freq, z_km * freq).clamp(-1., 1.);
        let v = match l.kind {
            NoiseKind::Fbm => n,
            NoiseKind::Ridged => {
                let r = 1. - n.abs();
                let r = r * r * weight;
                weight = (r * 2.).clamp(0., 1.);
                r * 2. - 1.
            }
        };
        sum += v * amp;
        norm += amp;
        freq *= l.lacunarity;
        amp *= l.gain;
    }
    sum / norm * l.amplitude_m
}

fn brush(radius: u32) -> Vec<(i32, i32, f32)> {
    let r = radius as i32;
    let mut cells = Vec::new();
    let mut total = 0.;
    for dz in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dz * dz) as f32).sqrt();
            if d < radius as f32 {
                let w = radius as f32 - d;
                cells.push((dx, dz, w));
                total += w;
            }
        }
    }
    cells.iter_mut().for_each(|c| c.2 /= total);
    cells
}

/// Bilinear height and gradient (metres per cell) at fractional cell coordinates.
fn sample_with_gradient(h: &[f32], res: usize, px: f32, pz: f32) -> (f32, f32, f32) {
    let (x, z) = (px as usize, pz as usize);
    let (u, v) = (px - x as f32, pz - z as f32);
    let i = z * res + x;
    let (a, b, c, d) = (h[i], h[i + 1], h[i + res], h[i + res + 1]);
    let gx = (b - a) * (1. - v) + (d - c) * v;
    let gz = (c - a) * (1. - u) + (d - b) * u;
    let height = a * (1. - u) * (1. - v) + b * u * (1. - v) + c * (1. - u) * v + d * u * v;
    (height, gx, gz)
}

fn erode(h: &mut [f32], res: usize, e: &Erosion, seed: u64) {
    let brush = brush(e.radius);
    let mut rng = Rng(splitmix(seed ^ 0xE20D_E20D));
    let (inertia, capacity_k) = (e.inertia as f32, e.capacity as f32);
    let (dep_k, ero_k, evap) = (e.deposition as f32, e.erosion as f32, e.evaporation as f32);
    const GRAVITY: f32 = 4.0;
    const MIN_SLOPE: f32 = 0.01;
    let limit = (res - 1) as f32;
    for _ in 0..e.droplets {
        let (mut px, mut pz) = (rng.next_f32() * (limit - 1.), rng.next_f32() * (limit - 1.));
        let (mut dx, mut dz) = (0f32, 0f32);
        let (mut speed, mut water, mut sediment) = (1f32, 1f32, 0f32);
        for _ in 0..e.lifetime {
            let (cx, cz) = (px as usize, pz as usize);
            let (u, v) = (px - cx as f32, pz - cz as f32);
            let (old_h, gx, gz) = sample_with_gradient(h, res, px, pz);
            dx = dx * inertia - gx * (1. - inertia);
            dz = dz * inertia - gz * (1. - inertia);
            let len = (dx * dx + dz * dz).sqrt();
            if len < 1e-6 {
                break;
            }
            dx /= len;
            dz /= len;
            px += dx;
            pz += dz;
            if px < 0. || pz < 0. || px >= limit - 1e-3 || pz >= limit - 1e-3 {
                break;
            }
            let (new_h, _, _) = sample_with_gradient(h, res, px, pz);
            let dh = new_h - old_h;
            let cap = (-dh).max(MIN_SLOPE) * speed * water * capacity_k;
            if sediment > cap || dh > 0. {
                let amount = if dh > 0. { dh.min(sediment) } else { (sediment - cap) * dep_k };
                sediment -= amount;
                let i = cz * res + cx;
                h[i] += amount * (1. - u) * (1. - v);
                h[i + 1] += amount * u * (1. - v);
                h[i + res] += amount * (1. - u) * v;
                h[i + res + 1] += amount * u * v;
            } else {
                let amount = ((cap - sediment) * ero_k).min(-dh);
                for &(bx, bz, w) in &brush {
                    let (x, z) = (cx as i32 + bx, cz as i32 + bz);
                    if x >= 0 && z >= 0 && (x as usize) < res && (z as usize) < res {
                        let i = z as usize * res + x as usize;
                        let take = (amount * w).min(h[i]);
                        h[i] -= take;
                        sediment += take;
                    }
                }
            }
            speed = (speed * speed + dh * GRAVITY).max(0.).sqrt();
            water *= 1. - evap;
        }
    }
}

/// Un-eroded terrain function at noise coordinates (km from the near field's minimum corner).
fn noise_height(desc: &TerrainDesc, xk: f64, zk: f64) -> f64 {
    let mut y = desc.base_height_m;
    for (i, l) in desc.noise.iter().enumerate() {
        y += layer_value(l, splitmix(desc.seed ^ splitmix(i as u64 + 100)), xk, zk);
    }
    y
}

fn terrain_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 16)
}

/// Fill `res x res` row-major samples with `f(x_index, z_index)`, rows split across threads.
/// Each sample depends only on its indices, so the result is identical for any thread count.
fn fill_rows(res: usize, threads: usize, f: impl Fn(usize, usize) -> f32 + Sync) -> Vec<f32> {
    let mut out = vec![0f32; res * res];
    let fill = |first_z: usize, rows: &mut [f32]| {
        for (r, row) in rows.chunks_mut(res).enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                *v = f(x, first_z + r);
            }
        }
    };
    if threads == 1 {
        fill(0, &mut out);
        return out;
    }
    let rows_per = res.div_ceil(threads);
    std::thread::scope(|s| {
        for (chunk_i, chunk) in out.chunks_mut(rows_per * res).enumerate() {
            let fill = &fill;
            s.spawn(move || fill(chunk_i * rows_per, chunk));
        }
    });
    out
}

pub fn generate_heightfield(desc: &TerrainDesc) -> Heightfield {
    let res = desc.resolution as usize;
    let size_km = desc.size_m / 1000.;
    let step_km = size_km / (res - 1) as f64;
    let mut heights = fill_rows(res, terrain_threads(), |x, z| {
        noise_height(desc, x as f64 * step_km, z as f64 * step_km) as f32
    });
    if desc.erosion.droplets > 0 {
        erode(&mut heights, res, &desc.erosion, desc.seed);
    }
    Heightfield { resolution: desc.resolution, size_m: desc.size_m as f32, heights }
}

/// Far-ring heightfield (centred on the world origin like the near field) from `desc.far_ring`.
///
/// Inside the near field the ring copies `near` (already eroded/patched); outside it evaluates
/// the same un-eroded base noise plus the radial mountain layers and smoothly decays only the
/// boundary residual (`near - far_edge`), diffused laterally along the boundary as distance grows,
/// so eroded edge gullies cannot extrude as straight 1D trenches into the far ring while the
/// near/far seam remains continuous. Returns `None` when the desc has no far ring.
pub fn generate_far_ring(desc: &TerrainDesc, near: &Heightfield) -> Option<Heightfield> {
    generate_far_ring_with_threads(desc, near, terrain_threads())
}

/// Returns `(idx_min, idx_max, halo_half)` for the far-ring texels whose bilinear stencil
/// contributes to `ring.height_at(x, z)` anywhere inside `[-near_size_m/2, near_size_m/2]^2`.
///
/// On integer-aligned worlds (`half_near / step` is an integer), `idx_min..=idx_max` matches
/// `|wx| <= half_near` and `halo_half == half_near` (zero extra halo). On non-integer grids
/// (e.g. `snow-monastery` `half/step = 85.3333`, `skyreach` `153.6`), it extends by at most
/// one ring cell to the outermost bilinear-stencil texel so outer far-ring elevation, residual,
/// or erosion changes cannot leak across `[-half_near, half_near]` through `stitch_near_to_ring`.
fn near_stencil_bounds(near_size_m: f32, ring_size_m: f64, res: usize) -> (usize, usize, f64) {
    let step = ring_size_m / (res - 1) as f64;
    let half_near = near_size_m as f64 * 0.5;
    let max_f = (res - 1) as f32;
    let half_f = near_size_m * 0.5;
    let size_f = ring_size_m as f32;
    let gx_lo = ((-half_f / size_f + 0.5) * max_f).clamp(0.0, max_f);
    let gx_hi = ((half_f / size_f + 0.5) * max_f).clamp(0.0, max_f);
    let idx_min = (gx_lo as usize).min(res - 2);
    let x0_hi = (gx_hi as usize).min(res - 2);
    let idx_max = if gx_hi - x0_hi as f32 > 0.0 { x0_hi + 1 } else { x0_hi };
    let wx_min = -ring_size_m * 0.5 + idx_min as f64 * step;
    let wx_max = -ring_size_m * 0.5 + idx_max as f64 * step;
    let halo_half = wx_min.abs().max(wx_max.abs()).max(half_near);
    (idx_min, idx_max, halo_half)
}

const BOUNDARY_DIFFUSE_TAPS: [(f64, f64); 5] = [(-1.0, 0.1), (-0.5, 0.2), (0.0, 0.4), (0.5, 0.2), (1.0, 0.1)];

/// Same generation with an explicit row worker limit (clamped to 1–16; 1 runs inline).
/// Useful for comparing the serial and parallel results without process-wide state.
pub fn generate_far_ring_with_threads(
    desc: &TerrainDesc,
    near: &Heightfield,
    threads: usize,
) -> Option<Heightfield> {
    let ring = desc.far_ring.as_ref()?;
    let res = ring.resolution as usize;
    let size = ring.size_m;
    let step = size / (res - 1) as f64;
    let half_near = near.size_m as f64 * 0.5;
    let (stencil_min, stencil_max, halo_half) = near_stencil_bounds(near.size_m, size, res);
    let in_near_stencil = |ix: usize, iz: usize| {
        (stencil_min..=stencil_max).contains(&ix) && (stencil_min..=stencil_max).contains(&iz)
    };
    let rise = ring.mountain_rise_m.unwrap_or([half_near, size * 0.25]);
    let far_at = |wx: f64, wz: f64| -> f64 {
        let (xk, zk) = ((wx + half_near) / 1000., (wz + half_near) / 1000.);
        let g = smoothstep(rise[0], rise[1], (wx * wx + wz * wz).sqrt());
        let mut far = noise_height(desc, xk, zk);
        if g > 0. {
            far += g * mountain_height(ring, desc.seed, xk, zk);
        }
        far
    };
    let mut heights = fill_rows(res, threads.clamp(1, 16), |ix, iz| {
        let (wx, wz) = (-size * 0.5 + ix as f64 * step, -size * 0.5 + iz as f64 * step);
        if in_near_stencil(ix, iz) {
            return near.height_at(wx as f32, wz as f32);
        }
        let (ox, oz) = ((wx.abs() - halo_half).max(0.), (wz.abs() - halo_half).max(0.));
        let d = (ox * ox + oz * oz).sqrt();
        if d <= 0. {
            return near.height_at(wx as f32, wz as f32);
        }
        let far = far_at(wx, wz);
        let s = smoothstep(0., ring.blend_m, d);
        if s >= 1. {
            return far as f32;
        }
        let (bx, bz) = (wx.clamp(-half_near, half_near), wz.clamp(-half_near, half_near));
        // Outward normal from the near box -> unit tangent along the boundary (continuous at corners).
        let (nx, nz) = (wx.signum() * ox / d, wz.signum() * oz / d);
        let (tx, tz) = (-nz, nx);
        let spread = (d * 0.65).min(half_near);
        let mut delta = 0.0;
        for (k, w) in BOUNDARY_DIFFUSE_TAPS {
            let px = (bx + tx * k * spread).clamp(-half_near, half_near);
            let pz = (bz + tz * k * spread).clamp(-half_near, half_near);
            delta += w * (near.height_at(px as f32, pz as f32) as f64 - far_at(px, pz));
        }
        (far + delta * (1.0 - s)) as f32
    });
    apply_far_ring_erosion(&mut heights, res, size, half_near, ring, desc.seed, near);
    Some(Heightfield { resolution: ring.resolution, size_m: size as f32, heights })
}

/// Pure-CPU far-ring heightfield generation with an optional pre-decoded 16-bit DEM raster.
///
/// When `far_ring.heightmap` or `dem` is `None`, delegates directly to [`generate_far_ring`]
/// (bit-identical).
pub fn generate_far_ring_with_dem(
    desc: &TerrainDesc,
    near: &Heightfield,
    dem: Option<&FarRingDem>,
) -> Option<Heightfield> {
    let ring = desc.far_ring.as_ref()?;
    let (Some(hm), Some(dem)) = (ring.heightmap.as_ref(), dem) else {
        return generate_far_ring(desc, near);
    };
    let (iw, ih) = (dem.width as usize, dem.height as usize);
    assert!(
        iw >= 2 && ih >= 2 && dem.samples.len() == iw * ih,
        "FarRingDem must be at least 2x2 with width*height samples (got {}x{}, len={})",
        dem.width,
        dem.height,
        dem.samples.len()
    );
    let raw = &dem.samples;
    let sample_hm = |u: f64, v: f64| -> f64 {
        let gx = (u.clamp(0.0, 1.0) * (iw - 1) as f64).clamp(0.0, (iw - 1) as f64);
        let gz = (v.clamp(0.0, 1.0) * (ih - 1) as f64).clamp(0.0, (ih - 1) as f64);
        let x0 = (gx.floor() as usize).min(iw - 2);
        let z0 = (gz.floor() as usize).min(ih - 2);
        let fx = gx - x0 as f64;
        let fz = gz - z0 as f64;
        let at = |x: usize, z: usize| raw[z * iw + x] as f64 / 65535.0;
        let top = at(x0, z0) * (1.0 - fx) + at(x0 + 1, z0) * fx;
        let bot = at(x0, z0 + 1) * (1.0 - fx) + at(x0 + 1, z0 + 1) * fx;
        let norm = top * (1.0 - fz) + bot * fz;
        hm.height_range_m[0] + norm * (hm.height_range_m[1] - hm.height_range_m[0])
    };

    let res = ring.resolution as usize;
    let size = ring.size_m;
    let step = size / (res - 1) as f64;
    let half_near = near.size_m as f64 * 0.5;
    let (stencil_min, stencil_max, halo_half) = near_stencil_bounds(near.size_m, size, res);
    let in_near_stencil = |ix: usize, iz: usize| {
        (stencil_min..=stencil_max).contains(&ix) && (stencil_min..=stencil_max).contains(&iz)
    };
    let rise = hm.radial_rise_m.or(ring.mountain_rise_m).unwrap_or([half_near, size * 0.25]);
    let inv_res = 1.0 / (res - 1) as f64;
    let mut heights = fill_rows(res, terrain_threads(), |ix, iz| {
        let (wx, wz) = (-size * 0.5 + ix as f64 * step, -size * 0.5 + iz as f64 * step);
        let near_h = near.height_at(wx as f32, wz as f32) as f64;
        if in_near_stencil(ix, iz) {
            return near_h as f32;
        }
        let (ox, oz) = ((wx.abs() - halo_half).max(0.), (wz.abs() - halo_half).max(0.));
        let s = smoothstep(0., ring.blend_m, (ox * ox + oz * oz).sqrt());
        if s <= 0. {
            return near_h as f32;
        }
        let (xk, zk) = ((wx + half_near) / 1000., (wz + half_near) / 1000.);
        let g = smoothstep(rise[0], rise[1], (wx * wx + wz * wz).sqrt());
        let mut far = if hm.blend_base_noise {
            noise_height(desc, xk, zk)
        } else {
            desc.base_height_m
        };
        if g > 0. {
            far += g * sample_hm(ix as f64 * inv_res, iz as f64 * inv_res);
            if !ring.mountains.is_empty() {
                far += g * mountain_height(ring, desc.seed, xk, zk);
            }
        }
        (near_h + (far - near_h) * s) as f32
    });
    apply_far_ring_erosion(&mut heights, res, size, half_near, ring, desc.seed, near);
    Some(Heightfield { resolution: ring.resolution, size_m: size as f32, heights })
}

fn apply_far_ring_erosion(
    heights: &mut [f32],
    res: usize,
    size: f64,
    half_near: f64,
    ring: &FarRing,
    seed: u64,
    near: &Heightfield,
) {
    let step = size / (res - 1) as f64;
    if let Some(e) = &ring.erosion
        && e.droplets > 0
    {
        let (stencil_min, stencil_max, halo_half) = near_stencil_bounds(near.size_m, size, res);
        let in_near_stencil = |ix: usize, iz: usize| {
            (stencil_min..=stencil_max).contains(&ix) && (stencil_min..=stencil_max).contains(&iz)
        };
        erode(heights, res, e, splitmix(seed ^ 0xFA20_E20D));
        // Re-blend the near-field interior and blend margin so the near/far seam stays exact
        // without re-introducing 1D boundary extrusion.
        let eroded = heights.to_vec();
        let eroded_at = |wx: f64, wz: f64| -> f64 {
            let fx = ((wx + size * 0.5) / step).clamp(0., (res - 1) as f64);
            let fz = ((wz + size * 0.5) / step).clamp(0., (res - 1) as f64);
            let x0 = (fx.floor() as usize).min(res - 2);
            let z0 = (fz.floor() as usize).min(res - 2);
            let (tx, tz) = (fx - x0 as f64, fz - z0 as f64);
            let h00 = eroded[z0 * res + x0] as f64;
            let h10 = eroded[z0 * res + x0 + 1] as f64;
            let h01 = eroded[(z0 + 1) * res + x0] as f64;
            let h11 = eroded[(z0 + 1) * res + x0 + 1] as f64;
            let a = h00 + (h10 - h00) * tx;
            let b = h01 + (h11 - h01) * tx;
            a + (b - a) * tz
        };
        for iz in 0..res {
            let wz = -size * 0.5 + iz as f64 * step;
            let oz = (wz.abs() - halo_half).max(0.);
            for ix in 0..res {
                let wx = -size * 0.5 + ix as f64 * step;
                let i = iz * res + ix;
                if in_near_stencil(ix, iz) {
                    heights[i] = near.height_at(wx as f32, wz as f32);
                    continue;
                }
                let ox = (wx.abs() - halo_half).max(0.);
                let d = (ox * ox + oz * oz).sqrt();
                if d <= 0. {
                    heights[i] = near.height_at(wx as f32, wz as f32);
                    continue;
                }
                let s = smoothstep(0., ring.blend_m, d);
                if s < 1. {
                    let (bx, bz) = (wx.clamp(-half_near, half_near), wz.clamp(-half_near, half_near));
                    let (nx, nz) = (wx.signum() * ox / d, wz.signum() * oz / d);
                    let (tx, tz) = (-nz, nx);
                    let spread = (d * 0.65).min(half_near);
                    let mut delta = 0.0;
                    for (k, w) in BOUNDARY_DIFFUSE_TAPS {
                        let px = (bx + tx * k * spread).clamp(-half_near, half_near);
                        let pz = (bz + tz * k * spread).clamp(-half_near, half_near);
                        delta += w * (near.height_at(px as f32, pz as f32) as f64 - eroded_at(px, pz));
                    }
                    heights[i] = (eroded[i] as f64 + delta * (1.0 - s)) as f32;
                }
            }
        }
    }
}

/// Sum of the far ring's mountain layers, each mapped from `[-amp, amp]` to `[0, amp]`,
/// optionally shaped by `power` and modulated by a low-frequency massif envelope (the massif,
/// power, warp and far-ring erosion are ported from ag/d6-atmosphere, PR #12).
fn mountain_height(ring: &FarRing, seed: u64, xk: f64, zk: f64) -> f64 {
    let sum: f64 = ring
        .mountains
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let v = layer_value(l, splitmix(seed ^ splitmix(i as u64 + 200)), xk, zk);
            if l.power == 1.0 {
                (v + l.amplitude_m) * 0.5
            } else {
                let t = ((v + l.amplitude_m) / (2.0 * l.amplitude_m).max(1e-9)).clamp(0.0, 1.0);
                t.powf(l.power) * l.amplitude_m
            }
        })
        .sum();
    match ring.massif_frequency_per_km {
        Some(mf) => {
            let s1 = splitmix(seed ^ 0x4D41_5353_0001);
            let s2 = splitmix(seed ^ 0x4D41_5353_0002);
            let n = (gradient_noise(s1, xk * mf, zk * mf) * 0.72
                + gradient_noise(s2, xk * mf * 2.13 + 7.4, zk * mf * 2.13 - 4.1) * 0.28)
                .clamp(-1.0, 1.0);
            let env = smoothstep(0.18, 0.82, n * 0.5 + 0.5);
            let floor = ring.massif_floor.unwrap_or(0.25);
            sum * (floor + (1.0 - floor) * env)
        }
        None => sum,
    }
}

/// Blend the outer `band_m` of the near field towards the ring's interpolation so both fields
/// agree along the seam (exactly when the ring texels fall on near samples, i.e. the size ratio
/// divides the ring's cell count; within a fraction of a near cell's curvature otherwise).
pub fn stitch_near_to_ring(near: &mut Heightfield, ring: &Heightfield, band_m: f32) {
    let res = near.resolution as usize;
    let half = near.size_m * 0.5;
    let step = near.cell_m();
    let band = band_m.max(step);
    for z in 0..res {
        for x in 0..res {
            let (wx, wz) = (-half + x as f32 * step, -half + z as f32 * step);
            let d_in = (half - wx.abs()).min(half - wz.abs()).max(0.);
            if d_in >= band {
                continue;
            }
            let t = smoothstep(0., band as f64, d_in as f64) as f32;
            let i = z * res + x;
            let r = ring.height_at(wx, wz);
            near.heights[i] = r + (near.heights[i] - r) * t;
        }
    }
}

/// Largest |near - ring| sampled every `step_m` along the near field's boundary.
pub fn seam_error(near: &Heightfield, ring: &Heightfield, step_m: f32) -> f32 {
    let half = near.size_m * 0.5;
    let n = (near.size_m / step_m).ceil() as usize;
    let mut worst = 0f32;
    for i in 0..=n {
        let t = -half + (i as f32 * step_m).min(near.size_m);
        for (x, z) in [(t, -half), (t, half), (-half, t), (half, t)] {
            worst = worst.max((near.height_at(x, z) - ring.height_at(x, z)).abs());
        }
    }
    worst
}

/// Default stitch band: two ring cells.
pub fn default_stitch_m(ring: &FarRing) -> f64 {
    ring.stitch_m.unwrap_or(2. * ring.size_m / (ring.resolution - 1) as f64)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 of the canonical (key-sorted) JSON of the desc plus the generator version.
/// Far ring and river inputs are applied after the unshaped near field is cached.
pub fn terrain_key(desc: &TerrainDesc) -> String {
    let near_only = TerrainDesc { far_ring: None, river: None, ..desc.clone() };
    let canonical = serde_json::to_value(&near_only).expect("terrain desc serialises").to_string();
    let mut h = Sha256::new();
    h.update(GENERATOR_VERSION.to_le_bytes());
    h.update(canonical.as_bytes());
    hex(&h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(seed: u64, droplets: u32) -> TerrainDesc {
        TerrainDesc {
            size_m: 256.,
            resolution: 129,
            seed,
            base_height_m: 100.,
            noise: vec![
                NoiseLayer { kind: NoiseKind::Fbm, frequency_per_km: 6., amplitude_m: 20., octaves: 5, lacunarity: 2., gain: 0.5, warp_km: 0., power: 1. },
                NoiseLayer { kind: NoiseKind::Ridged, frequency_per_km: 10., amplitude_m: 25., octaves: 4, lacunarity: 2., gain: 0.5, warp_km: 0., power: 1. },
            ],
            erosion: Erosion { droplets, ..Erosion::default() },
            water_level_m: 0.,
            river: None,
            far_ring: None,
        }
    }

    fn roughness(h: &Heightfield) -> f64 {
        let n = h.resolution as usize;
        let mut s = 0.;
        for z in 1..n - 1 {
            for x in 1..n - 1 {
                let lap = h.at(x - 1, z) + h.at(x + 1, z) + h.at(x, z - 1) + h.at(x, z + 1) - 4. * h.at(x, z);
                s += lap.abs() as f64;
            }
        }
        s / ((n - 2) * (n - 2)) as f64
    }

    #[test]
    fn deterministic_and_seed_sensitive() {
        let a = generate_heightfield(&desc(7, 5000));
        let b = generate_heightfield(&desc(7, 5000));
        assert_eq!(a.content_hash(), b.content_hash());
        assert_ne!(a.content_hash(), generate_heightfield(&desc(8, 5000)).content_hash());
        assert!(a.heights.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn erosion_lowers_peaks_and_fills_valleys() {
        let raw = generate_heightfield(&desc(3, 0));
        let eroded = generate_heightfield(&desc(3, 60_000));
        let max = |h: &Heightfield| h.heights.iter().copied().fold(f32::MIN, f32::max);
        let min = |h: &Heightfield| h.heights.iter().copied().fold(f32::MAX, f32::min);
        let std = |h: &Heightfield| {
            let n = h.heights.len() as f64;
            let m = h.heights.iter().map(|v| *v as f64).sum::<f64>() / n;
            (h.heights.iter().map(|v| (*v as f64 - m).powi(2)).sum::<f64>() / n).sqrt()
        };
        assert!(max(&eroded) < max(&raw) - 3., "peak {} -> {}", max(&raw), max(&eroded));
        assert!(min(&eroded) > min(&raw) + 0.3, "valley {} -> {}", min(&raw), min(&eroded));
        assert!(std(&eroded) < std(&raw) * 0.95, "relief {} -> {}", std(&raw), std(&eroded));
        // Droplets cut channels, so fine-scale curvature is NOT expected to drop; only large-scale relief is.
        assert!(roughness(&eroded).is_finite());
        assert_ne!(raw.content_hash(), eroded.content_hash());
    }

    #[test]
    fn height_at_matches_grid_and_interpolates() {
        let h = generate_heightfield(&desc(5, 0));
        let n = h.resolution as usize;
        for &(x, z) in &[(0, 0), (10, 20), (64, 64), (n - 1, n - 1), (n - 1, 0)] {
            let wx = (x as f32 / (n - 1) as f32 - 0.5) * h.size_m;
            let wz = (z as f32 / (n - 1) as f32 - 0.5) * h.size_m;
            assert!((h.height_at(wx, wz) - h.at(x, z)).abs() < 1e-3, "({x},{z})");
        }
        // Midpoint between two samples on a row is their mean.
        let (wx, wz) = ((10.5 / 128. - 0.5) * h.size_m, (20. / 128. - 0.5) * h.size_m);
        let mid = (h.at(10, 20) + h.at(11, 20)) / 2.;
        assert!((h.height_at(wx, wz) - mid).abs() < 1e-3);
    }

    #[test]
    fn normals_and_slope_on_known_plane() {
        // Pure plane: 45 degree ramp along x built by hand.
        let n = 65u32;
        let size = 64.;
        let heights = (0..n * n).map(|i| (i % n) as f32).collect();
        let h = Heightfield { resolution: n, size_m: size, heights };
        let nm = h.normal_at(0., 0.);
        assert!((nm[0] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3 && nm[2].abs() < 1e-4);
        assert!((h.slope_deg_at(0., 0.) - 45.).abs() < 0.1);
        let flat = generate_heightfield(&TerrainDesc { noise: vec![], ..desc(1, 0) });
        assert!(flat.slope_deg_at(3., 4.) < 1e-3);
    }

    fn ring_desc(ring_size: f64) -> TerrainDesc {
        let mut d = desc(9, 3000);
        d.far_ring = Some(FarRing {
            size_m: ring_size,
            resolution: 129,
            blend_m: 600.,
            stitch_m: None,
            mountains: vec![NoiseLayer { kind: NoiseKind::Ridged, frequency_per_km: 0.8, amplitude_m: 900., octaves: 5, lacunarity: 2., gain: 0.5, warp_km: 0., power: 1. }],
            mountain_rise_m: Some([400., 1500.]),
            massif_frequency_per_km: None,
            massif_floor: None,
            erosion: None,
            heightmap: None,
        });
        d
    }

    fn stitched(d: &TerrainDesc) -> (Heightfield, Heightfield, f32, f32) {
        let mut near = generate_heightfield(d);
        let ring = generate_far_ring(d, &near).unwrap();
        let before = seam_error(&near, &ring, 0.5);
        stitch_near_to_ring(&mut near, &ring, default_stitch_m(d.far_ring.as_ref().unwrap()) as f32);
        let after = seam_error(&near, &ring, 0.5);
        (near, ring, before, after)
    }

    #[test]
    fn far_ring_seam_is_continuous() {
        // Aligned grids: ring cell 32 m, near cell 2 m, near edge on a ring texel.
        let (near, ring, before, after) = stitched(&ring_desc(4096.));
        assert!(after < 0.01, "aligned seam error {after} m (before stitch {before} m)");
        assert!(before > 0.05, "test terrain too smooth to exercise the stitch: {before}");
        // Unaligned grids: residual is bilinear-vs-bilinear at ring kinks inside a near cell
        // (this test terrain is far rougher than real data: ~16 m steps before stitching).
        let (_, _, before_u, after_u) = stitched(&ring_desc(3000.));
        assert!(after_u < 0.6 && after_u < before_u * 0.05, "unaligned seam error {after_u} m (before {before_u} m)");
        // Mountains rise towards the horizon; the near field stays as generated in its interior.
        let near_max = near.heights.iter().copied().fold(f32::MIN, f32::max);
        let outer_max = (0..ring.resolution as usize).map(|x| ring.at(x, 4)).fold(f32::MIN, f32::max);
        assert!(outer_max > near_max + 300., "outer ring {outer_max} vs near {near_max}");
        let raw = generate_heightfield(&ring_desc(4096.));
        assert_eq!(near.height_at(0., 0.), raw.height_at(0., 0.));
        // Deterministic.
        let (near2, ring2, _, _) = stitched(&ring_desc(4096.));
        assert_eq!((near.content_hash(), ring.content_hash()), (near2.content_hash(), ring2.content_hash()));
        assert_eq!(terrain_key(&ring_desc(4096.)), terrain_key(&ring_desc(3000.)), "near cache key ignores the ring");
    }

    #[test]
    fn far_ring_blend_does_not_extrude_boundary_trenches() {
        let mut d = ring_desc(4096.);
        d.erosion.droplets = 0;
        let mut near = generate_heightfield(&d);
        let half = near.size_m * 0.5;
        let step = near.cell_m();
        let res = near.resolution as usize;
        // Carve a narrow 40 m trench intersecting the eastern boundary (x = +half, z = 0).
        for iz in 0..res {
            let wz = -half + iz as f32 * step;
            if wz.abs() < 20.0 {
                let depth = 12.0 * (1.0 - wz.abs() / 20.0);
                for ix in (res - 24)..res {
                    near.heights[iz * res + ix] -= depth;
                }
            }
        }
        let ring = generate_far_ring(&d, &near).unwrap();
        // Exact continuity right on the eastern boundary texel.
        let seam_err = (ring.height_at(half, 0.0) - near.height_at(half, 0.0)).abs();
        assert!(seam_err < 0.05, "boundary seam drifted by {seam_err} m");
        // 256 m outside the boundary, the narrow trench must diffuse laterally rather than
        // follow the distance fade alone (the old clamped lerp retained about 61% here).
        let base_far = generate_far_ring(&d, &generate_heightfield(&d)).unwrap();
        let diff_at_edge = (base_far.height_at(half, 0.0) - ring.height_at(half, 0.0)).abs();
        let diff_at_256 = (base_far.height_at(half + 256.0, 0.0) - ring.height_at(half + 256.0, 0.0)).abs();
        assert!(
            diff_at_256 < diff_at_edge * 0.35,
            "narrow boundary trench extruded too far into far ring: edge={diff_at_edge:.2} m, +256m={diff_at_256:.2} m"
        );
    }

    #[test]
    fn non_integer_far_ring_outer_changes_do_not_perturb_stitched_near() {
        // Integer-aligned geometry (rivervale: 2048 m near, 32768 m / 1025 ring, half/step = 32.0)
        // must add zero extra halo so integer worlds stay bit-identical.
        let (int_min, int_max, int_halo) = near_stencil_bounds(2048.0, 32768.0, 1025);
        assert_eq!((int_min, int_max), (480, 544));
        assert_eq!(int_halo, 1024.0);

        let make_non_int_desc = |near_size_m: f64, ring_size_m: f64, ring_res: u32, blend_m: f64, amp: f64, rise: [f64; 2], droplets: u32| {
            TerrainDesc {
                size_m: near_size_m,
                resolution: 129,
                seed: 19,
                base_height_m: 120.0,
                noise: vec![NoiseLayer {
                    kind: NoiseKind::Fbm,
                    frequency_per_km: 0.45,
                    amplitude_m: 45.0,
                    octaves: 2,
                    lacunarity: 2.0,
                    gain: 0.5,
                    warp_km: 0.0,
                    power: 1.0,
                }],
                erosion: Erosion { droplets: 0, ..Erosion::default() },
                water_level_m: 0.0,
                river: None,
                far_ring: Some(FarRing {
                    size_m: ring_size_m,
                    resolution: ring_res,
                    blend_m,
                    stitch_m: None,
                    mountains: vec![NoiseLayer {
                        kind: NoiseKind::Ridged,
                        frequency_per_km: 0.25,
                        amplitude_m: amp,
                        octaves: 2,
                        lacunarity: 2.0,
                        gain: 0.5,
                        warp_km: 0.0,
                        power: 1.0,
                    }],
                    mountain_rise_m: Some(rise),
                    massif_frequency_per_km: None,
                    massif_floor: None,
                    erosion: (droplets > 0).then(|| Erosion { droplets, ..Erosion::default() }),
                    heightmap: None,
                }),
            }
        };

        // 1. Exact snow-monastery grid geometry: near=4000, ring=24000/1025 (half/step = 85.3333).
        // 2. Exact skyreach grid geometry: near=6000, ring=40000/2049 (half/step = 153.6), with erosion.
        for (label, da, db) in [
            (
                "snow-monastery",
                make_non_int_desc(4000.0, 24000.0, 1025, 1200.0, 500.0, [2000.0, 6000.0], 0),
                make_non_int_desc(4000.0, 24000.0, 1025, 600.0, 2200.0, [1500.0, 4000.0], 0),
            ),
            (
                "skyreach",
                make_non_int_desc(6000.0, 40000.0, 2049, 2000.0, 800.0, [3000.0, 12000.0], 0),
                make_non_int_desc(6000.0, 40000.0, 2049, 1200.0, 3400.0, [2000.0, 8000.0], 4_000),
            ),
        ] {
            let near_base = generate_heightfield(&da);
            let mut near_a = near_base.clone();
            let mut near_b = near_base;
            let ring_a = generate_far_ring(&da, &near_a).unwrap();
            let ring_b = generate_far_ring(&db, &near_b).unwrap();
            assert_ne!(ring_a.heights, ring_b.heights, "{label}: outer far-ring fixture must differ");

            let band = default_stitch_m(da.far_ring.as_ref().unwrap()) as f32;
            stitch_near_to_ring(&mut near_a, &ring_a, band);
            stitch_near_to_ring(&mut near_b, &ring_b, band);

            let diff_count = near_a
                .heights
                .iter()
                .zip(&near_b.heights)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            assert_eq!(
                diff_count, 0,
                "{label}: outer far-ring change perturbed {diff_count} stitched near heightfield texels"
            );
            let err_b = seam_error(&near_b, &ring_b, near_b.cell_m() * 0.5);
            assert!(err_b < 1.0, "{label}: seam error regressed to {err_b} m");
        }
    }

    #[test]
    fn far_ring_dem_stitches_deterministically() {
        let (w, h) = (65u32, 65u32);
        let mut samples = vec![0u16; (w * h) as usize];
        for z in 0..h {
            for x in 0..w {
                let fx = x as f32 / (w - 1) as f32;
                let fz = z as f32 / (h - 1) as f32;
                let v = ((fx * std::f32::consts::PI).sin() * (fz * std::f32::consts::PI).sin()).clamp(0.0, 1.0);
                samples[(z * w + x) as usize] = (v * 65535.0).round() as u16;
            }
        }
        let dem = FarRingDem { width: w, height: h, samples };

        let mut d = ring_desc(4096.);
        let near_base = generate_heightfield(&d);
        let off = generate_far_ring_with_dem(&d, &near_base, None).unwrap();
        assert_eq!(off.content_hash(), generate_far_ring(&d, &near_base).unwrap().content_hash());

        let ring = d.far_ring.as_mut().unwrap();
        ring.mountains.clear();
        ring.heightmap = Some(crate::desc::FarRingHeightmap {
            path: "synthetic_dem.png".into(),
            height_range_m: [0.0, 1800.0],
            radial_rise_m: Some([400.0, 1500.0]),
            blend_base_noise: false,
        });
        let mut near = near_base.clone();
        let hm_ring = generate_far_ring_with_dem(&d, &near, Some(&dem)).unwrap();
        stitch_near_to_ring(&mut near, &hm_ring, default_stitch_m(d.far_ring.as_ref().unwrap()) as f32);
        let err = seam_error(&near, &hm_ring, 0.5);
        assert!(err < 0.01, "DEM far-ring seam error {err} m");
        let hm_ring2 = generate_far_ring_with_dem(&d, &near_base, Some(&dem)).unwrap();
        assert_eq!(hm_ring.content_hash(), hm_ring2.content_hash());
        let max_h = hm_ring.heights.iter().copied().fold(f32::MIN, f32::max);
        assert!(max_h > 1000.0, "expected DEM relief > 1000 m, got {max_h}");
    }

    #[test]
    #[ignore]
    fn terrain_perf() {
        let mut d = desc(42, 200_000);
        d.size_m = 4000.;
        d.resolution = 2049;
        let t = std::time::Instant::now();
        let h = generate_heightfield(&d);
        println!("terrain_perf: 2049^2, 200k droplets: {:.2}s hash={}", t.elapsed().as_secs_f64(), &h.content_hash()[..16]);
        let mut d0 = d.clone();
        d0.erosion.droplets = 0;
        let t = std::time::Instant::now();
        generate_heightfield(&d0);
        println!("terrain_perf: noise only: {:.2}s", t.elapsed().as_secs_f64());
    }
}
