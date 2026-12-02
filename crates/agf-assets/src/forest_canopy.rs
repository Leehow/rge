//! Canopy tiles for the far forest tier (P-14, docs/08 §8.3n): a periodic top-down texture per
//! biome baked from the same tree meshes the near and impostor tiers draw.
//!
//! Crowns are stamped from straight-down views of each species variant's LOD0
//! ([`agf_wb_impostor::top_view`]) on a jittered grid at the biome's spacing, with the same
//! species weights, scale range, random yaw and instance tint distribution
//! ([`crate::forest::tree_tint`]) as placed trees, and composited by height (the highest crown
//! wins). Stamps wrap at the tile edges so the tile repeats seamlessly. Gaps between crowns are
//! stored as dark understorey (the mean crown colour at `GAP_SHADE`) so the mip chain averages to
//! what a forest looks like from far away. Outputs per biome: sRGB albedo with alpha = crown
//! coverage, and normal (`n * 0.5 + 0.5`) with alpha = height over the tile's height scale.
use crate::forest::tree_tint;
use agf_wb_impostor::TopView;
use agf_core::mesh::Image;

/// Understorey brightness relative to the mean crown colour.
pub const GAP_SHADE: f32 = 0.3;

/// One stamp source: a species variant's top view and its pick weight.
pub struct CrownStamp<'a> {
    pub view: &'a TopView,
    pub weight: f32,
}

pub struct CanopyBiome<'a> {
    pub stamps: Vec<CrownStamp<'a>>,
    pub spacing_m: f32,
    pub scale: [f32; 2],
}

/// Colour statistics of covered texels (linear RGB mean and per-channel standard deviation).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct ColorStats {
    pub mean: [f32; 3],
    pub std: [f32; 3],
    pub coverage: f32,
}

pub struct CanopyTiles {
    pub tile_m: f32,
    pub px: u32,
    /// Metres represented by normal-height alpha 255.
    pub height_scale_m: f32,
    pub albedo: Vec<Image>,
    pub normal_height: Vec<Image>,
    pub stats: Vec<ColorStats>,
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn mix(mut h: u64) -> u64 {
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn unit(h: u64) -> f32 {
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Statistics of an sRGB+coverage image's covered texels (alpha >= 128), weighting by coverage.
pub fn color_stats(rgba: &[u8]) -> ColorStats {
    let (mut s, mut s2, mut n, mut total) = ([0f64; 3], [0f64; 3], 0f64, 0usize);
    for p in rgba.chunks_exact(4) {
        total += 1;
        if p[3] < 128 {
            continue;
        }
        n += 1.0;
        for k in 0..3 {
            let v = srgb_to_linear(p[k] as f32 / 255.0) as f64;
            s[k] += v;
            s2[k] += v * v;
        }
    }
    let n1 = n.max(1.0);
    ColorStats {
        mean: std::array::from_fn(|k| (s[k] / n1) as f32),
        std: std::array::from_fn(|k| ((s2[k] / n1 - (s[k] / n1).powi(2)).max(0.0)).sqrt() as f32),
        coverage: (n / total.max(1) as f64) as f32,
    }
}

/// Bake one tile per biome. Deterministic in `(inputs, seed)`.
pub fn bake(biomes: &[CanopyBiome], tile_m: f32, texel_m: f32, seed: u64) -> CanopyTiles {
    let px = ((tile_m / texel_m).round() as u32).clamp(16, 2048);
    let texel = tile_m / px as f32;
    // One height scale for every layer so the shader decodes heights the same way.
    let height_scale_m = biomes
        .iter()
        .flat_map(|b| b.stamps.iter().map(move |s| (s.view.center[1] - s.view.base_y + s.view.radius) * b.scale[1]))
        .fold(1.0f32, f32::max);
    let mut albedo = Vec::new();
    let mut normal_height = Vec::new();
    let mut stats = Vec::new();
    for (bi, b) in biomes.iter().enumerate() {
        let n = (px * px) as usize;
        let mut height = vec![f32::NEG_INFINITY; n];
        let mut color = vec![[0f32; 3]; n];
        let mut normal = vec![[0f32; 3]; n];
        let total_w: f32 = b.stamps.iter().map(|s| s.weight.max(0.0)).sum();
        if total_w > 0.0 {
            let cell = b.spacing_m.max(1.0) * 0.8;
            let cells = (tile_m / cell).round().max(1.0) as i32;
            let cell = tile_m / cells as f32;
            let keep = (cell / b.spacing_m.max(1.0)).powi(2) * 1.15;
            for gz in 0..cells {
                for gx in 0..cells {
                    let h = mix(seed ^ (bi as u64) << 48 ^ mix((gx as u64) << 32 | gz as u64));
                    let r = |k: u64| unit(mix(h ^ k.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
                    if r(1) >= keep {
                        continue;
                    }
                    let cx = (gx as f32 + 0.1 + 0.8 * r(2)) * cell;
                    let cz = (gz as f32 + 0.1 + 0.8 * r(3)) * cell;
                    let mut pick = r(4) * total_w;
                    let stamp = b.stamps.iter().find(|s| {
                        pick -= s.weight.max(0.0);
                        pick < 0.0
                    });
                    let Some(stamp) = stamp.or(b.stamps.last()) else { continue };
                    let scale = b.scale[0] + (b.scale[1] - b.scale[0]) * r(5);
                    let yaw = r(6) * std::f32::consts::TAU;
                    let tint = tree_tint(r(7), 0.5);
                    stamp_crown(stamp.view, [cx, cz], scale, yaw, tint, tile_m, texel, px, &mut height, &mut color, &mut normal);
                }
            }
        }
        // Mean crown colour (linear) for the understorey shade.
        let covered: Vec<usize> = (0..n).filter(|&i| height[i].is_finite()).collect();
        let mean: [f32; 3] = if covered.is_empty() {
            [0.05, 0.07, 0.03]
        } else {
            std::array::from_fn(|k| covered.iter().map(|&i| color[i][k]).sum::<f32>() / covered.len() as f32)
        };
        let mut a = vec![0u8; n * 4];
        let mut nh = vec![0u8; n * 4];
        for i in 0..n {
            let (c, nn, ht, cov) = if height[i].is_finite() {
                (color[i], normal[i], height[i].max(0.0), 255u8)
            } else {
                (mean.map(|v| v * GAP_SHADE), [0.0, 1.0, 0.0], 0.0, 0u8)
            };
            a[i * 4..i * 4 + 4].copy_from_slice(&[
                (linear_to_srgb(c[0]) * 255.0 + 0.5) as u8,
                (linear_to_srgb(c[1]) * 255.0 + 0.5) as u8,
                (linear_to_srgb(c[2]) * 255.0 + 0.5) as u8,
                cov,
            ]);
            let q = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            nh[i * 4..i * 4 + 4].copy_from_slice(&[q(nn[0]), q(nn[1]), q(nn[2]), ((ht / height_scale_m).clamp(0.0, 1.0) * 255.0 + 0.5) as u8]);
        }
        stats.push(color_stats(&a));
        albedo.push(Image { width: px, height: px, rgba: a });
        normal_height.push(Image { width: px, height: px, rgba: nh });
    }
    CanopyTiles { tile_m, px, height_scale_m, albedo, normal_height, stats }
}

#[allow(clippy::too_many_arguments)]
fn stamp_crown(
    v: &TopView,
    c: [f32; 2],
    scale: f32,
    yaw: f32,
    tint: [f32; 3],
    tile_m: f32,
    texel: f32,
    px: u32,
    height: &mut [f32],
    color: &mut [[f32; 3]],
    normal: &mut [[f32; 3]],
) {
    // Crown centre in the tile (the bounding-sphere centre's XZ offset is small; keep it).
    let r = v.radius * scale;
    let (s, co) = yaw.sin_cos();
    let reach = (r / texel).ceil() as i32 + 1;
    let (tx, tz) = ((c[0] / texel) as i32, (c[1] / texel) as i32);
    let vp = v.px as i32;
    for dz in -reach..=reach {
        for dx in -reach..=reach {
            // World offset of this texel's centre from the crown centre.
            let wx = (tx + dx) as f32 * texel + texel * 0.5 - c[0];
            let wz = (tz + dz) as f32 * texel + texel * 0.5 - c[1];
            // Into the tree's local frame (the tree is yawed by `yaw`: local = R(-yaw) world).
            let lx = (co * wx - s * wz) / scale;
            let lz = (s * wx + co * wz) / scale;
            let lx = lx - v.center[0];
            let lz = lz - v.center[2];
            let u = (1.0 - lx / v.radius) * 0.5;
            let vv = (1.0 - lz / v.radius) * 0.5;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&vv) {
                continue;
            }
            let (sx, sy) = ((u * vp as f32) as i32, (vv * vp as f32) as i32);
            let si = ((sy.clamp(0, vp - 1) * vp + sx.clamp(0, vp - 1)) * 4) as usize;
            if v.albedo[si + 3] < 128 {
                continue;
            }
            let h = v.height_at(v.normal_depth[si + 3]) * scale;
            let ix = (tx + dx).rem_euclid(px as i32) as usize;
            let iz = (tz + dz).rem_euclid(px as i32) as usize;
            let i = iz * px as usize + ix;
            if h <= height[i] {
                continue;
            }
            height[i] = h;
            color[i] = std::array::from_fn(|k| srgb_to_linear(v.albedo[si + k] as f32 / 255.0) * tint[k]);
            let n = [
                v.normal_depth[si] as f32 / 127.5 - 1.0,
                v.normal_depth[si + 1] as f32 / 127.5 - 1.0,
                v.normal_depth[si + 2] as f32 / 127.5 - 1.0,
            ];
            // Rotate the object-space normal by the tree's yaw (world = R(yaw) local).
            normal[i] = [co * n[0] + s * n[2], n[1], -s * n[0] + co * n[2]];
        }
    }
    let _ = tile_m;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic crown: a disc of radius 0.8 r with a dome depth, orange.
    fn disc(px: u32) -> TopView {
        let mut albedo = vec![0u8; (px * px * 4) as usize];
        let mut nd = vec![0u8; (px * px * 4) as usize];
        for y in 0..px {
            for x in 0..px {
                let (u, v) = ((x as f32 + 0.5) / px as f32 * 2.0 - 1.0, (y as f32 + 0.5) / px as f32 * 2.0 - 1.0);
                let d2 = u * u + v * v;
                let i = ((y * px + x) * 4) as usize;
                if d2 < 0.64 {
                    albedo[i..i + 4].copy_from_slice(&[200, 110, 40, 255]);
                    nd[i..i + 4].copy_from_slice(&[128, 255, 128, (d2 * 120.0) as u8]);
                }
            }
        }
        TopView { px, center: [0.0, 6.0, 0.0], radius: 4.0, base_y: 0.0, albedo, normal_depth: nd }
    }

    #[test]
    fn bake_is_deterministic_periodic_and_keeps_colour() {
        let v = disc(32);
        let b = [CanopyBiome { stamps: vec![CrownStamp { view: &v, weight: 1.0 }], spacing_m: 6.0, scale: [0.9, 1.1] }];
        let t = bake(&b, 24.0, 0.25, 5);
        let t2 = bake(&b, 24.0, 0.25, 5);
        assert_eq!(t.albedo[0].rgba, t2.albedo[0].rgba);
        assert_eq!(t.px, 96);
        let s = t.stats[0];
        assert!(s.coverage > 0.45 && s.coverage < 1.0, "coverage {}", s.coverage);
        // Mean crown colour equals the stamp colour times the mean tint (orange stays orange).
        assert!(s.mean[0] > s.mean[1] && s.mean[1] > s.mean[2], "{s:?}");
        // Heights: crowns stand above the gaps and stay within the height scale.
        let hs: Vec<u8> = t.normal_height[0].rgba.chunks(4).map(|p| p[3]).collect();
        assert!(hs.iter().any(|&h| h > 200) && hs.iter().any(|&h| h == 0));
        // Periodic: crowns that cross the edge appear on the opposite side too (column 0 and
        // column px-1 are both partially covered).
        let col = |x: u32| (0..t.px).filter(|&y| t.albedo[0].rgba[((y * t.px + x) * 4 + 3) as usize] > 0).count();
        assert!(col(0) > 0 && col(t.px - 1) > 0);
        // A different seed moves crowns.
        assert_ne!(bake(&b, 24.0, 0.25, 6).albedo[0].rgba, t.albedo[0].rgba);
    }
}
