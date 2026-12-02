//! CPU mip-chain generation and texture upload with full mip chains.
//!
//! Material textures are uploaded with mip chains so trilinear + anisotropic sampling
//! can minify without moiré. Colour data is averaged in linear light, normal maps are averaged as
//! vectors and renormalised, other data maps are averaged as stored.
use super::*;
use agf_core::mesh::{Image, preserve_alpha_coverage};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum MipKind {
    /// sRGB-encoded colour (albedo, emissive): average in linear light.
    Srgb,
    /// Linear data (metallic-roughness, occlusion, opacity).
    Linear,
    /// Tangent-space normal map in `[0, 1]` encoding: average vectors, renormalise.
    Normal,
    /// Alpha-tested foliage base color, with the actual RGBA8 cutoff.
    Cutout { cutoff: u8 },
    /// Albedo atlas: preserve each view's own cutout coverage.
    Impostor { frames: u32, cutoff: u8 },
    /// Normal/depth atlas: stop at the same frame boundary as albedo.
    ImpostorNormal { frames: u32 },
}

fn srgb_to_linear_table() -> &'static [f32; 256] {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// Number of levels in a full chain for `size`.
pub(crate) fn level_count(size: [u32; 2]) -> u32 {
    32 - size[0].max(size[1]).max(1).leading_zeros()
}

/// One 2x2 box-filter reduction of an RGBA8 image (odd edges clamp).
fn reduce(src: &[u8], w: u32, h: u32, kind: MipKind) -> (u32, u32, Vec<u8>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let lut = srgb_to_linear_table();
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(w - 1);
                let sy = (y * 2 + dy).min(h - 1);
                let i = ((sy * w + sx) * 4) as usize;
                for c in 0..4 {
                    let v = src[i + c];
                    acc[c] += match kind {
                        MipKind::Srgb | MipKind::Cutout { .. } | MipKind::Impostor { .. } if c < 3 => lut[v as usize],
                        MipKind::Normal | MipKind::ImpostorNormal { .. } if c < 3 => v as f32 / 255.0 * 2.0 - 1.0,
                        _ => v as f32 / 255.0,
                    };
                }
            }
            let o = ((y * nw + x) * 4) as usize;
            match kind {
                MipKind::Srgb | MipKind::Cutout { .. } | MipKind::Impostor { .. } => {
                    for c in 0..3 {
                        out[o + c] = linear_to_srgb_u8(acc[c] * 0.25);
                    }
                }
                MipKind::Linear => {
                    for c in 0..3 {
                        out[o + c] = (acc[c] * 0.25 * 255.0 + 0.5).min(255.0) as u8;
                    }
                }
                MipKind::Normal | MipKind::ImpostorNormal { .. } => {
                    let n = glam::Vec3::new(acc[0], acc[1], acc[2]).normalize_or(glam::Vec3::Z);
                    for (c, v) in n.to_array().into_iter().enumerate() {
                        out[o + c] = ((v * 0.5 + 0.5) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                    }
                }
            }
            out[o + 3] = (acc[3] * 0.25 * 255.0 + 0.5).min(255.0) as u8;
        }
    }
    (nw, nh, out)
}

/// Mip chain including level 0. Atlas reductions stop before their box footprints
/// would straddle two views.
pub(crate) fn chain(img: &Image, kind: MipKind) -> Vec<(u32, u32, Vec<u8>)> {
    let (frames, cutoff) = match kind {
        MipKind::Impostor { frames, cutoff } => (frames, Some(cutoff)),
        MipKind::ImpostorNormal { frames } => (frames, None),
        _ => (0, None),
    };
    if frames > 0 && img.width == img.height && img.width.is_multiple_of(frames) {
        return atlas_chain(img, kind, frames, cutoff);
    }
    if let MipKind::Cutout { cutoff } | MipKind::Impostor { cutoff, .. } = kind {
        return cutout_chain(img, cutoff);
    }
    let levels = level_count([img.width, img.height]);
    let mut out = Vec::with_capacity(levels as usize);
    out.push((img.width, img.height, img.rgba.clone()));
    // Cutout textures (foliage cards, grass, cloth edges) lose alpha coverage when averaged, so
    // canopies thin out with distance. Rescale each level's alpha so the fraction of texels
    // passing the cutout matches level 0 (alpha-to-coverage preserving mips).
    let target = (kind == MipKind::Srgb).then(|| coverage(&img.rgba, 1.0)).filter(|c| (0.02..0.98).contains(c));
    for _ in 1..levels {
        let (w, h, data) = out.last().unwrap();
        let mut next = reduce(data, *w, *h, kind);
        if let Some(c0) = target {
            preserve_coverage(&mut next.2, c0);
        }
        out.push(next);
    }
    out
}

/// Coverage correction is applied only to the uploaded copy, not the signal
/// that feeds the next mip. All levels target their own share of mip 0.
fn cutout_chain(img: &Image, cutoff: u8) -> Vec<(u32, u32, Vec<u8>)> {
    let mut out = vec![(img.width, img.height, img.rgba.clone())];
    let base_area = u64::from(img.width) * u64::from(img.height);
    let base_count = img.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= cutoff).count() as u64;
    let (mut w, mut h) = (img.width, img.height);
    let mut raw = std::borrow::Cow::Borrowed(img.rgba.as_slice());
    while w > 1 || h > 1 {
        let (nw, nh, filtered) = reduce(&raw, w, h, MipKind::Cutout { cutoff });
        (w, h) = (nw, nh);
        raw = std::borrow::Cow::Owned(filtered);
        let area = u64::from(w) * u64::from(h);
        let mut data = raw.to_vec();
        correct_alpha(&mut data, cutoff, ((base_count * area + base_area / 2) / base_area) as usize);
        out.push((w, h, data));
    }
    out
}

fn correct_alpha(data: &mut [u8], cutoff: u8, target: usize) {
    let mut alpha: Vec<_> = data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    preserve_alpha_coverage(&mut alpha, cutoff, target);
    for (p, a) in data.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
        p[3] = a;
    }
}

fn atlas_chain(img: &Image, kind: MipKind, frames: u32, cutoff: Option<u8>) -> Vec<(u32, u32, Vec<u8>)> {
    let base_px = img.width / frames;
    let mut px = base_px;
    let cells = || (0..frames).flat_map(|y| (0..frames).map(move |x| (x, y)));
    let indices = |x, y, px| {
        (0..px).flat_map(move |row| {
            let start = (((y * px + row) * frames + x) * px) as usize;
            start..start + px as usize
        })
    };
    let targets: Vec<_> = cutoff.map_or_else(Vec::new, |cutoff| {
        cells().map(|(x, y)| indices(x, y, px).filter(|i| img.rgba[i * 4 + 3] >= cutoff).count()).collect()
    });
    let mut out = vec![(img.width, img.height, img.rgba.clone())];
    let mut raw = std::borrow::Cow::Borrowed(img.rgba.as_slice());
    while px > 1 && px.is_multiple_of(2) {
        let (w, h, filtered) = reduce(&raw, px * frames, px * frames, kind);
        raw = std::borrow::Cow::Owned(filtered);
        let mut data = raw.to_vec();
        px /= 2;
        if let Some(cutoff) = cutoff {
            let base_area = u64::from(base_px).pow(2);
            let level_area = u64::from(px).pow(2);
            let mut alpha = Vec::with_capacity(level_area as usize);
            for ((x, y), &base_count) in cells().zip(&targets) {
                alpha.clear();
                alpha.extend(indices(x, y, px).map(|i| raw[i * 4 + 3]));
                let desired = (base_count as u64 * level_area + base_area / 2) / base_area;
                preserve_alpha_coverage(&mut alpha, cutoff, desired as usize);
                for (i, &a) in indices(x, y, px).zip(&alpha) {
                    data[i * 4 + 3] = a;
                }
            }
        }
        out.push((w, h, data));
    }
    out
}

/// Alpha cutoff used for coverage matching (foliage materials use 0.45).
const COVERAGE_CUTOFF: f32 = 0.45 * 255.0;

fn coverage(rgba: &[u8], scale: f32) -> f32 {
    let n = rgba.len() / 4;
    let pass = rgba
        .chunks_exact(4)
        .filter(|p| p[3] as f32 * scale >= COVERAGE_CUTOFF)
        .count();
    pass as f32 / n.max(1) as f32
}

fn preserve_coverage(rgba: &mut [u8], target: f32) {
    let (mut lo, mut hi) = (0.0f32, 4.0f32);
    for _ in 0..12 {
        let mid = 0.5 * (lo + hi);
        if coverage(rgba, mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let s = hi;
    for p in rgba.chunks_exact_mut(4) {
        p[3] = (p[3] as f32 * s).min(255.0) as u8;
    }
}

fn write_levels(q: &w::Queue, tex: &w::Texture, layer: u32, levels: &[(u32, u32, Vec<u8>)]) {
    for (mip, (w, h, data)) in levels.iter().enumerate() {
        q.write_texture(
            w::TexelCopyTextureInfo {
                texture: tex,
                mip_level: mip as u32,
                origin: w::Origin3d { x: 0, y: 0, z: layer },
                aspect: w::TextureAspect::All,
            },
            data,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(*h),
            },
            w::Extent3d {
                width: *w,
                height: *h,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// Upload one RGBA8 image and its generated mip chain.
pub(crate) fn upload_2d(
    d: &w::Device,
    q: &w::Queue,
    img: &Image,
    format: Format,
    kind: MipKind,
    label: &str,
) -> w::TextureView {
    let levels = chain(img, kind);
    let tex = d.create_texture(&w::TextureDescriptor {
        label: Some(label),
        size: w::Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
        view_formats: &[],
    });
    write_levels(q, &tex, 0, &levels);
    tex.create_view(&Default::default())
}

/// Upload equally sized RGBA8 layers as a 2D array texture with full mip chains.
pub(crate) fn upload_array(
    d: &w::Device,
    q: &w::Queue,
    layers: &[&Image],
    format: Format,
    kind: MipKind,
    label: &str,
) -> w::TextureView {
    let [w0, h0] = [layers[0].width, layers[0].height];
    let tex = d.create_texture(&w::TextureDescriptor {
        label: Some(label),
        size: w::Extent3d {
            width: w0,
            height: h0,
            depth_or_array_layers: layers.len() as u32,
        },
        mip_level_count: level_count([w0, h0]),
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
        view_formats: &[],
    });
    for (i, img) in layers.iter().enumerate() {
        debug_assert_eq!([img.width, img.height], [w0, h0]);
        write_levels(q, &tex, i as u32, &chain(img, kind));
    }
    tex.create_view(&w::TextureViewDescriptor {
        dimension: Some(w::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// Trilinear, 16x anisotropic repeat sampler for material textures.
pub(crate) fn material_sampler(d: &w::Device, nearest: bool) -> w::Sampler {
    if nearest {
        // Pixel-art materials keep crisp texels and never minify through the chain.
        return d.create_sampler(&w::SamplerDescriptor {
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Nearest,
            min_filter: w::FilterMode::Nearest,
            lod_max_clamp: 0.0,
            ..Default::default()
        });
    }
    d.create_sampler(&w::SamplerDescriptor {
        label: Some("material trilinear aniso"),
        address_mode_u: w::AddressMode::Repeat,
        address_mode_v: w::AddressMode::Repeat,
        mag_filter: w::FilterMode::Linear,
        min_filter: w::FilterMode::Linear,
        mipmap_filter: w::MipmapFilterMode::Linear,
        anisotropy_clamp: 16,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_reaches_one_texel_and_averages_srgb_in_linear_light() {
        let img = Image {
            width: 4,
            height: 2,
            rgba: [[0u8, 0, 0, 255], [255, 255, 255, 255]]
                .iter()
                .cycle()
                .take(8)
                .flatten()
                .copied()
                .collect(),
        };
        let levels = chain(&img, MipKind::Srgb);
        assert_eq!(levels.len(), 3);
        assert_eq!((levels[2].0, levels[2].1), (1, 1));
        // Half black/half white is 0.5 linear = 188 sRGB, not the naive 128.
        let v = levels[1].2[0];
        assert!((186..=190).contains(&v), "got {v}");
    }

    #[test]
    fn cutout_alpha_coverage_survives_minification() {
        // Leaf-like cutout: scattered discs covering roughly a third of the card.
        let (w, h) = (128u32, 128u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        let discs: Vec<(f32, f32, f32)> = (0..40).map(|_| (rnd() * 128.0, rnd() * 128.0, 3.0 + rnd() * 5.0)).collect();
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                rgba[o..o + 3].copy_from_slice(&[60, 110, 40]);
                let inside = discs.iter().any(|(cx, cy, r)| (x as f32 - cx).hypot(y as f32 - cy) < *r);
                rgba[o + 3] = if inside { 255 } else { 0 };
            }
        }
        let img = Image { width: w, height: h, rgba };
        let preserved = chain(&img, MipKind::Srgb);
        let c0 = coverage(&preserved[0].2, 1.0);
        // Same chain without preservation, for comparison.
        let mut raw = vec![(w, h, img.rgba.clone())];
        for _ in 1..preserved.len() {
            let (pw, ph, d) = raw.last().unwrap();
            raw.push(reduce(d, *pw, *ph, MipKind::Srgb));
        }
        let mut worst_raw = 0.0f32;
        for level in 2..=5 {
            let cp = coverage(&preserved[level].2, 1.0);
            let cr = coverage(&raw[level].2, 1.0);
            worst_raw = worst_raw.max((cr - c0).abs());
            assert!((cp - c0).abs() < 0.06, "level {level}: preserved {cp} vs {c0} (raw {cr})");
        }
        // The unpreserved chain drifts noticeably by the 4x4 level; the preserved one does not.
        assert!(worst_raw > 0.06, "test pattern should exercise coverage loss (raw drift {worst_raw})");
    }

    #[test]
    fn foliage_coverage_cutout_uses_material_cutoff_without_compounding() {
        let (width, height) = (32, 32);
        let rgba = (0..width * height).flat_map(|i| {
            let a = if (i + i / width) % 4 == 0 { 230 } else { 80 };
            [30, 70, 90, a]
        }).collect();
        let img = Image { width, height, rgba };
        for (cutoff, fraction) in [(179, 0.25), (77, 1.0)] {
            let levels = chain(&img, MipKind::Cutout { cutoff });
            assert_eq!(levels[0].2, img.rgba);
            for (w, h, rgba) in levels.iter().skip(1) {
                let n = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= cutoff).count();
                assert_eq!(n, ((*w * *h) as f64 * fraction).round() as usize);
                assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [30, 70, 90]));
            }
        }
    }

    #[test]
    fn foliage_coverage_impostor_mips_preserve_each_source_view_within_three_points() {
        let (frame_px, frames, cutoff) = (24, 2, 115);
        let size = frame_px * frames;
        let rgba = (0..size * size).flat_map(|i| {
            let x = i % size;
            let y = i / size;
            let covered = x % frame_px % 3 < (x / frame_px + y / frame_px);
            [42, 96, 30, if covered { 255 } else { 0 }]
        }).collect();
        let img = Image { width: size, height: size, rgba };
        let baked = chain(&img, MipKind::Impostor { frames, cutoff });
        let normal = chain(&img, MipKind::ImpostorNormal { frames });
        assert_eq!(baked.iter().map(|l| l.0).collect::<Vec<_>>(), [48, 24, 12, 6]);
        assert_eq!(normal.iter().map(|l| l.0).collect::<Vec<_>>(), [48, 24, 12, 6]);
        assert_eq!(baked[0].2, img.rgba);
        for (w, _, rgba) in baked {
            let px = w / frames;
            for y in 0..frames {
                for x in 0..frames {
                    let n = (0..px).flat_map(|dy| (0..px).map(move |dx| ((y * px + dy) * w + x * px + dx) as usize))
                        .filter(|i| rgba[i * 4 + 3] >= cutoff).count();
                    let source = (x + y) as f32 / 3.0;
                    let coverage = n as f32 / (px * px) as f32;
                    println!("frame={x},{y} level_px={px} source={source:.5} mip={coverage:.5}");
                    assert!((coverage - source).abs() <= 0.03, "{px}px view {x},{y}: source {source}, mip {coverage}");
                }
            }
        }
    }

    #[test]
    fn normal_mips_stay_unit_length() {
        let img = Image {
            width: 2,
            height: 2,
            rgba: vec![255, 128, 128, 255, 0, 128, 128, 255, 128, 128, 255, 255, 128, 128, 255, 255],
        };
        let levels = chain(&img, MipKind::Normal);
        let px = &levels[1].2;
        let n = glam::Vec3::new(px[0] as f32, px[1] as f32, px[2] as f32) / 255.0 * 2.0 - 1.0;
        assert!((n.length() - 1.0).abs() < 0.02);
    }
}
