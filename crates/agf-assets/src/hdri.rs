//! Equirectangular Radiance `.hdr` (RGBE) decoder, sun-peak detector, upper-hemisphere ambient
//! tint analysis, and IEEE-754 `Rgba16Float` packing. Pure CPU, zero external decoder crates.
//!
//! Coordinate convention (matches `agf_render::Environment` and `outdoor.wgsl` `hdri_uv`):
//! - World is right-handed Y-up; azimuth 0 is toward `-Z`, +90° is toward `-X`.
//! - Unit vector for `(az, el)`: `(-sin(az) * cos(el), sin(el), -cos(az) * cos(el))`.
//! - Looking outward from inside the sky sphere, increasing `u` moves clockwise from above
//!   (decreasing engine azimuth): `u = fract(0.5 - (az_world - yaw_rad) / TAU)`.
//! - `v = 0` is zenith (`+Y`, `el = +90°`), `v = 0.5` is horizon (`el = 0°`), `v = 1` is nadir.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI, TAU},
    path::{Path, PathBuf},
};

/// Named HDRI sky preset loaded from `assets/hdri/manifest.json`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct HdriPreset {
    pub path: String,
    #[serde(default)]
    pub target_sky_luminance: Option<f64>,
    #[serde(default)]
    pub exposure_ev: Option<f64>,
    #[serde(default)]
    pub rotation_deg: Option<f64>,
    #[serde(default)]
    pub vertical_offset_deg: Option<f64>,
    #[serde(default)]
    pub align_sun: Option<bool>,
    #[serde(default)]
    pub ambient_tint: Option<bool>,
    #[serde(default)]
    pub ambient_tint_strength: Option<f64>,
    #[serde(default)]
    pub replace_clouds: Option<bool>,
}

#[derive(Deserialize)]
struct HdriManifest {
    #[serde(default)]
    presets: BTreeMap<String, HdriPreset>,
}

/// Resolve a named HDRI preset (`sky.hdri.preset`) from `assets/hdri/manifest.json`.
pub fn resolve_hdri_preset(name: &str) -> Result<HdriPreset> {
    let manifest_path = crate::tools_root().join("assets/hdri/manifest.json");
    let text = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("read HDRI manifest {}", manifest_path.display()))?;
    let manifest: HdriManifest = serde_json::from_str(&text)
        .with_context(|| format!("parse HDRI manifest {}", manifest_path.display()))?;
    if let Some(p) = manifest.presets.get(name) {
        return Ok(p.clone());
    }
    let known: Vec<&str> = manifest.presets.keys().map(String::as_str).collect();
    bail!(
        "unknown sky.hdri.preset `{name}` (known presets: {})",
        known.join(", ")
    )
}

/// Damp a luminance-normalised `sky_ambient_tint` toward neutral `[1, 1, 1]` by `strength` in
/// `[0, 1]`. Because Rec.709 luminance is linear and both `[1, 1, 1]` and `tint` have unit
/// luminance, the convex combination preserves unit luminance exactly.
#[inline]
pub fn apply_ambient_tint_strength(tint: [f32; 3], strength: f32) -> [f32; 3] {
    let s = strength.clamp(0.0, 1.0);
    [
        1.0 + s * (tint[0] - 1.0),
        1.0 + s * (tint[1] - 1.0),
        1.0 + s * (tint[2] - 1.0),
    ]
}

/// Maximum finite IEEE-754 binary16 value.
pub const MAX_F16: f32 = 65_504.0;
/// Default linear-radiance cap when packing HDRIs to `Rgba16Float` (matches atmosphere disc cap).
pub const DEFAULT_RADIANCE_CAP: f32 = 2_000.0;

/// Decoded linear-RGB equirectangular HDR image (row-major, top-to-bottom, left-to-right).
#[derive(Debug, Clone)]
pub struct HdriImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<[f32; 3]>,
}

/// Summary derived from an equirectangular HDRI for sun alignment and sky-ambient tinting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdriAnalysis {
    /// Unrotated HDRI sun azimuth in degrees (engine convention: 0 = -Z, 90 = -X, in `[0, 360)`).
    pub sun_azimuth_deg: f64,
    /// Sun elevation above the horizon in degrees (`[0, 90]`).
    pub sun_elevation_deg: f64,
    /// Unit vector toward the sun in the unrotated HDRI frame.
    pub sun_dir: [f32; 3],
    /// Peak Rec.709 luminance found in the upper hemisphere.
    pub sun_peak_luminance: f32,
    /// Solid-angle-weighted mean linear RGB of the upper hemisphere (excluding 10° around sun).
    pub upper_hemi_mean_rgb: [f32; 3],
    /// Rec.709 luminance of `upper_hemi_mean_rgb`.
    pub upper_hemi_mean_luminance: f32,
    /// Median Rec.709 luminance of upper-hemisphere sky pixels (excluding 10° around sun).
    pub upper_hemi_median_luminance: f32,
    /// Luminance-normalised chromaticity tint factor (`upper_hemi_mean_rgb / mean_luminance`,
    /// so `dot(tint, Rec.709) == 1.0`).
    pub sky_ambient_tint: [f32; 3],
    /// Correlated colour temperature (K) of `sky_ambient_tint`, if well-defined.
    pub sky_ambient_cct_k: Option<f64>,
}

/// Rec.709 linear luminance.
#[inline]
pub fn rec709_luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// World-space unit direction for equirectangular pixel coordinates `(u, v)` in `[0, 1]^2`
/// (unrotated: `yaw_rad = 0`, `vertical_offset_rad = 0`).
pub fn equirect_dir(u: f64, v: f64) -> [f64; 3] {
    let az = (0.5 - u) * TAU;
    let el = (0.5 - v) * PI;
    let cos_el = el.cos();
    [-az.sin() * cos_el, el.sin(), -az.cos() * cos_el]
}

/// Equirectangular `(u, v)` in `[0, 1]^2` for a unit world ray `dir` with yaw rotation `yaw_rad`
/// (shifting an unrotated HDRI feature at `az_0` to world `az_0 + yaw_rad`) and optional pitch
/// shift `vertical_offset_rad`. Exact CPU mirror of `outdoor.wgsl` `hdri_uv`.
pub fn equirect_uv(dir: [f64; 3], yaw_rad: f64, vertical_offset_rad: f64) -> [f64; 2] {
    let az_world = (-dir[0]).atan2(-dir[2]);
    let u = (0.5 - (az_world - yaw_rad) / TAU).rem_euclid(1.0);
    let el = (dir[1].clamp(-1.0, 1.0).asin() + vertical_offset_rad).clamp(-FRAC_PI_2, FRAC_PI_2);
    let v = (0.5 - el / PI).clamp(0.0, 1.0);
    [u, v]
}

/// Resolve an HDRI asset path (`sky.hdri.path`) against the world directory and standard asset
/// directories (`AGF_HDRI_DIR`, sibling `hdri/` of `AGF_PACK_DIR` or `AGF_ASSET_CACHE`, repo
/// `assets/hdri`).
pub fn resolve_hdri_path(path: &str, base_dir: &Path) -> Result<PathBuf> {
    let raw = Path::new(path);
    let mut tried = Vec::new();
    if raw.is_absolute() {
        if raw.is_file() {
            return Ok(raw.to_path_buf());
        }
        tried.push(raw.to_path_buf());
    } else {
        let candidates = [
            Some(base_dir.join(raw)),
            std::env::var_os("AGF_HDRI_DIR")
                .filter(|v| !v.is_empty())
                .map(|d| PathBuf::from(d).join(raw)),
            std::env::var_os("AGF_PACK_DIR")
                .filter(|v| !v.is_empty())
                .and_then(|d| PathBuf::from(d).parent().map(|p| p.join("hdri").join(raw))),
            std::env::var_os("AGF_ASSET_CACHE")
                .filter(|v| !v.is_empty())
                .and_then(|d| PathBuf::from(d).parent().map(|p| p.join("hdri").join(raw))),
            Some(crate::tools_root().join("assets/hdri").join(raw)),
        ];
        for cand in candidates.into_iter().flatten() {
            if cand.is_file() {
                return Ok(cand);
            }
            tried.push(cand);
        }
    }
    let list = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    bail!("sky.hdri `{path}` not found (searched: {list})")
}

/// Read, hash (SHA-256) and decode a Radiance `.hdr` file from disk.
pub fn load_hdr_file(path: &Path) -> Result<(HdriImage, [u8; 32])> {
    let bytes = std::fs::read(path).with_context(|| format!("read HDRI {}", path.display()))?;
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    let img = decode_hdr(&bytes).with_context(|| format!("decode HDRI {}", path.display()))?;
    Ok((img, digest))
}

/// Decode a Radiance `.hdr` (RGBE) file into linear floating-point RGB.
pub fn decode_hdr(bytes: &[u8]) -> Result<HdriImage> {
    let mut pos = 0usize;
    let next_line = |pos: &mut usize| -> Result<&[u8]> {
        let start = *pos;
        if start >= bytes.len() {
            bail!("unexpected EOF in Radiance HDR header");
        }
        let end = bytes[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|rel| start + rel)
            .context("unterminated line in Radiance HDR header")?;
        *pos = end + 1;
        let line = &bytes[start..end];
        Ok(line.strip_suffix(b"\r").unwrap_or(line))
    };

    let magic = next_line(&mut pos)?;
    ensure!(
        magic == b"#?RADIANCE" || magic == b"#?RGBE" || magic.starts_with(b"#?"),
        "not a Radiance HDR file (bad header magic)"
    );

    let mut exposure = 1.0f32;
    let mut format_ok = false;
    loop {
        let line = next_line(&mut pos)?;
        if line.is_empty() {
            break;
        }
        let s = std::str::from_utf8(line).unwrap_or("");
        if let Some(fmt) = s.strip_prefix("FORMAT=") {
            ensure!(
                fmt.trim() == "32-bit_rle_rgbe",
                "unsupported Radiance HDR format `{}` (expected 32-bit_rle_rgbe)",
                fmt.trim()
            );
            format_ok = true;
        } else if let Some(exp) = s.strip_prefix("EXPOSURE=")
            && let Ok(v) = exp.trim().parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            exposure *= v;
        }
    }
    let _ = format_ok; // some valid RGBE files omit FORMAT=

    let res_line = std::str::from_utf8(next_line(&mut pos)?)
        .context("non-UTF-8 resolution line in Radiance HDR")?;
    let tokens: Vec<&str> = res_line.split_whitespace().collect();
    ensure!(
        tokens.len() == 4,
        "invalid Radiance HDR resolution line `{res_line}`"
    );
    let (flip_y, height, flip_x, width) = match (tokens[0], tokens[2]) {
        ("-Y", "+X") => (false, tokens[1].parse::<u32>()?, false, tokens[3].parse::<u32>()?),
        ("+Y", "+X") => (true, tokens[1].parse::<u32>()?, false, tokens[3].parse::<u32>()?),
        ("-Y", "-X") => (false, tokens[1].parse::<u32>()?, true, tokens[3].parse::<u32>()?),
        ("+Y", "-X") => (true, tokens[1].parse::<u32>()?, true, tokens[3].parse::<u32>()?),
        _ => bail!("unsupported Radiance HDR orientation `{res_line}`"),
    };
    ensure!(
        width > 0 && height > 0 && width <= 32_768 && height <= 16_384,
        "Radiance HDR dimensions {width}x{height} out of supported range"
    );

    let w = width as usize;
    let h = height as usize;
    let inv_exposure = 1.0 / exposure;
    let mut rgb = vec![[0.0f32; 3]; w * h];
    let mut scanline = vec![[0u8; 4]; w];
    let mut chan = vec![0u8; w];

    for y in 0..h {
        decode_scanline(bytes, &mut pos, &mut scanline, &mut chan)?;
        let dst_y = if flip_y { h - 1 - y } else { y };
        let row_base = dst_y * w;
        for x in 0..w {
            let dst_x = if flip_x { w - 1 - x } else { x };
            rgb[row_base + dst_x] = rgbe_to_rgb(scanline[x], inv_exposure);
        }
    }

    Ok(HdriImage { width, height, rgb })
}

fn decode_scanline(
    bytes: &[u8],
    pos: &mut usize,
    out: &mut [[u8; 4]],
    chan: &mut [u8],
) -> Result<()> {
    let w = out.len();
    ensure!(*pos + 4 <= bytes.len(), "truncated Radiance HDR scanline");
    let b0 = bytes[*pos];
    let b1 = bytes[*pos + 1];
    let b2 = bytes[*pos + 2];
    let b3 = bytes[*pos + 3];

    // New-style adaptive RLE (Radiance 2.0+): header bytes [2, 2, w_hi, w_lo].
    if w >= 8 && w <= 0x7fff && b0 == 2 && b1 == 2 && (b2 & 0x80) == 0 {
        let encoded_w = ((b2 as usize) << 8) | (b3 as usize);
        ensure!(
            encoded_w == w,
            "Radiance HDR RLE scanline width {encoded_w} != {w}"
        );
        *pos += 4;
        for c in 0..4 {
            let mut i = 0usize;
            while i < w {
                ensure!(*pos < bytes.len(), "truncated Radiance HDR RLE channel");
                let code = bytes[*pos];
                *pos += 1;
                if code > 128 {
                    let count = (code - 128) as usize;
                    ensure!(
                        *pos < bytes.len() && i + count <= w,
                        "corrupt Radiance HDR RLE run"
                    );
                    let val = bytes[*pos];
                    *pos += 1;
                    chan[i..i + count].fill(val);
                    i += count;
                } else {
                    let count = code as usize;
                    ensure!(
                        count > 0 && *pos + count <= bytes.len() && i + count <= w,
                        "corrupt Radiance HDR RLE literal"
                    );
                    chan[i..i + count].copy_from_slice(&bytes[*pos..*pos + count]);
                    *pos += count;
                    i += count;
                }
            }
            for x in 0..w {
                out[x][c] = chan[x];
            }
        }
        return Ok(());
    }

    // Uncompressed or old-style RLE scanline.
    let mut i = 0usize;
    let mut rshift = 0u32;
    while i < w {
        ensure!(*pos + 4 <= bytes.len(), "truncated Radiance HDR pixel");
        let px = [bytes[*pos], bytes[*pos + 1], bytes[*pos + 2], bytes[*pos + 3]];
        *pos += 4;
        if px[0] == 1 && px[1] == 1 && px[2] == 1 {
            ensure!(i > 0, "invalid old-style RLE at start of scanline");
            let count = (px[3] as usize) << rshift;
            ensure!(i + count <= w, "old-style RLE exceeds scanline width");
            let prev = out[i - 1];
            out[i..i + count].fill(prev);
            i += count;
            rshift += 8;
        } else {
            out[i] = px;
            i += 1;
            rshift = 0;
        }
    }
    Ok(())
}

#[inline]
fn rgbe_to_rgb(px: [u8; 4], inv_exposure: f32) -> [f32; 3] {
    if px[3] == 0 {
        return [0.0; 3];
    }
    let scale = 2.0f32.powi((px[3] as i32) - 128 - 8) * inv_exposure;
    let f = |c: u8| {
        let v = (c as f32 + 0.5) * scale;
        if v.is_finite() && v > 0.0 { v } else { 0.0 }
    };
    [f(px[0]), f(px[1]), f(px[2])]
}

/// Encode an [`HdriImage`] as an uncompressed Radiance `.hdr` (for tests and synthetic skies).
pub fn encode_hdr(img: &HdriImage) -> Vec<u8> {
    let header = format!(
        "#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {} +X {}\n",
        img.height, img.width
    );
    let mut out = Vec::with_capacity(header.len() + img.rgb.len() * 4);
    out.extend_from_slice(header.as_bytes());
    for &rgb in &img.rgb {
        out.extend_from_slice(&rgb_to_rgbe(rgb));
    }
    out
}

fn rgb_to_rgbe(rgb: [f32; 3]) -> [u8; 4] {
    let v = rgb[0].max(rgb[1]).max(rgb[2]);
    if !v.is_finite() || v < 1e-32 {
        return [0, 0, 0, 0];
    }
    let exp = v.log2().floor() as i32 + 1;
    let scale = 2.0f32.powi(8 - exp);
    let e = (exp + 128).clamp(1, 255) as u8;
    [
        (rgb[0] * scale).clamp(0.0, 255.0) as u8,
        (rgb[1] * scale).clamp(0.0, 255.0) as u8,
        (rgb[2] * scale).clamp(0.0, 255.0) as u8,
        e,
    ]
}

/// Detect the sun peak in the upper hemisphere and compute the solid-angle-weighted upper-
/// hemisphere mean RGB and luminance-normalised `sky_ambient_tint`.
pub fn analyze(img: &HdriImage) -> HdriAnalysis {
    let w = img.width as usize;
    let h = img.height as usize;
    let upper_rows = (h / 2).max(1);

    // 1. Locate brightest pixel in the upper hemisphere (el > 0).
    let mut peak_lum = -1.0f32;
    let mut peak_xy = (0usize, 0usize);
    for y in 0..upper_rows {
        let row = y * w;
        for x in 0..w {
            let l = rec709_luminance(img.rgb[row + x]);
            if l > peak_lum {
                peak_lum = l;
                peak_xy = (x, y);
            }
        }
    }
    let peak_u = (peak_xy.0 as f64 + 0.5) / w as f64;
    let peak_v = (peak_xy.1 as f64 + 0.5) / h as f64;
    let peak_dir = equirect_dir(peak_u, peak_v);

    // 2. Refine sun direction with a solid-angle- and luminance-weighted 3D centroid within 5°
    //    of the peak (handles both sharp and clipped sun discs, and seam wrap-around).
    let cos_sun_refine = 5.0f64.to_radians().cos();
    let refine_thresh = (peak_lum * 0.1).max(1e-6);
    let mut sun_sum = [0.0f64; 3];
    for y in 0..upper_rows {
        let v = (y as f64 + 0.5) / h as f64;
        let sin_theta = (v * PI).sin();
        let row = y * w;
        for x in 0..w {
            let l = rec709_luminance(img.rgb[row + x]);
            if l < refine_thresh {
                continue;
            }
            let u = (x as f64 + 0.5) / w as f64;
            let d = equirect_dir(u, v);
            let dot = d[0] * peak_dir[0] + d[1] * peak_dir[1] + d[2] * peak_dir[2];
            if dot >= cos_sun_refine {
                let wt = l as f64 * sin_theta;
                sun_sum[0] += d[0] * wt;
                sun_sum[1] += d[1] * wt;
                sun_sum[2] += d[2] * wt;
            }
        }
    }
    let slen = (sun_sum[0] * sun_sum[0] + sun_sum[1] * sun_sum[1] + sun_sum[2] * sun_sum[2]).sqrt();
    let sun_dir64 = if slen > 1e-12 {
        [sun_sum[0] / slen, sun_sum[1] / slen, sun_sum[2] / slen]
    } else {
        peak_dir
    };
    let sun_azimuth_deg = (-sun_dir64[0]).atan2(-sun_dir64[2]).to_degrees().rem_euclid(360.0);
    let sun_elevation_deg = sun_dir64[1].clamp(0.0, 1.0).asin().to_degrees();

    // 3. Solid-angle-weighted upper-hemisphere mean excluding the 10° solar disc cone.
    //    Sample every row/col (stride on huge 8k images only for the median sample array so
    //    analysis stays fast and deterministic; the mean uses every pixel).
    let cos_sun_excl = 10.0f64.to_radians().cos();
    let mut rgb_sum = [0.0f64; 3];
    let mut w_sum = 0.0f64;
    let stride = (w / 512).max(1);
    let mut lum_samples = Vec::with_capacity((upper_rows / stride + 1) * (w / stride + 1));
    for y in 0..upper_rows {
        let v = (y as f64 + 0.5) / h as f64;
        let theta = v * PI;
        let sin_theta = theta.sin();
        let el = FRAC_PI_2 - theta;
        let sin_el = el.sin();
        let cos_el = el.cos();
        let row = y * w;
        let sample_row = y % stride == 0;
        for x in 0..w {
            let u = (x as f64 + 0.5) / w as f64;
            let az = (0.5 - u) * TAU;
            let dx = -az.sin() * cos_el;
            let dz = -az.cos() * cos_el;
            let dot = dx * sun_dir64[0] + sin_el * sun_dir64[1] + dz * sun_dir64[2];
            if dot >= cos_sun_excl {
                continue;
            }
            let c = img.rgb[row + x];
            rgb_sum[0] += c[0] as f64 * sin_theta;
            rgb_sum[1] += c[1] as f64 * sin_theta;
            rgb_sum[2] += c[2] as f64 * sin_theta;
            w_sum += sin_theta;
            if sample_row && x % stride == 0 {
                lum_samples.push(rec709_luminance(c));
            }
        }
    }
    let mean = if w_sum > 1e-12 {
        [
            (rgb_sum[0] / w_sum) as f32,
            (rgb_sum[1] / w_sum) as f32,
            (rgb_sum[2] / w_sum) as f32,
        ]
    } else {
        [1.0, 1.0, 1.0]
    };
    let mean_lum = rec709_luminance(mean);
    let tint = if mean_lum > 1e-6 {
        [mean[0] / mean_lum, mean[1] / mean_lum, mean[2] / mean_lum]
    } else {
        [1.0, 1.0, 1.0]
    };
    let median_lum = if lum_samples.is_empty() {
        mean_lum
    } else {
        lum_samples.sort_by(f32::total_cmp);
        lum_samples[lum_samples.len() / 2]
    };

    HdriAnalysis {
        sun_azimuth_deg,
        sun_elevation_deg,
        sun_dir: [sun_dir64[0] as f32, sun_dir64[1] as f32, sun_dir64[2] as f32],
        sun_peak_luminance: peak_lum.max(0.0),
        upper_hemi_mean_rgb: mean,
        upper_hemi_mean_luminance: mean_lum,
        upper_hemi_median_luminance: median_lum,
        sky_ambient_tint: tint,
        sky_ambient_cct_k: crate::light_rig::linear_rgb_to_cct(tint.map(f64::from)),
    }
}

/// Convert a non-negative `f32` to IEEE-754 binary16 (`u16` bit pattern), clamping to `[0, MAX_F16]`.
#[inline]
pub fn f32_to_f16(v: f32) -> u16 {
    if !v.is_finite() || v <= 0.0 {
        return 0;
    }
    let clamped = v.min(MAX_F16);
    let bits = clamped.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mant = bits & 0x007f_ffff;
    if exp < -24 {
        0
    } else if exp < -14 {
        // Subnormal binary16
        let full = mant | 0x0080_0000;
        let shift = (-14 - exp) + 13;
        let round = 1u32 << (shift - 1);
        ((full + round) >> shift) as u16
    } else {
        let h_exp = (exp + 15) as u32;
        let h_mant = (mant + 0x1000) >> 13;
        if h_mant >= 0x400 {
            (((h_exp + 1) << 10) as u16).min(0x7bff)
        } else {
            ((h_exp << 10) | h_mant) as u16
        }
    }
}

/// Pack `img` into `Rgba16Float` little-endian bytes (`width * height * 8` bytes), clamping RGB
/// radiance to `[0, max_radiance.min(MAX_F16)]` so GPU textures stay finite.
pub fn to_rgba16f_bytes(img: &HdriImage, max_radiance: f32) -> Vec<u8> {
    let cap = max_radiance.clamp(1.0, MAX_F16);
    let one_f16 = f32_to_f16(1.0).to_le_bytes();
    let mut out = Vec::with_capacity(img.rgb.len() * 8);
    for &[r, g, b] in &img.rgb {
        out.extend_from_slice(&f32_to_f16(r.min(cap)).to_le_bytes());
        out.extend_from_slice(&f32_to_f16(g.min(cap)).to_le_bytes());
        out.extend_from_slice(&f32_to_f16(b.min(cap)).to_le_bytes());
        out.extend_from_slice(&one_f16);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light_rig::SolvedSun;

    #[test]
    fn f32_to_f16_matches_ieee754_reference() {
        assert_eq!(f32_to_f16(0.0), 0x0000);
        assert_eq!(f32_to_f16(-5.0), 0x0000);
        assert_eq!(f32_to_f16(f32::NAN), 0x0000);
        assert_eq!(f32_to_f16(1.0), 0x3c00);
        assert_eq!(f32_to_f16(0.5), 0x3800);
        assert_eq!(f32_to_f16(2.0), 0x4000);
        assert_eq!(f32_to_f16(65_504.0), 0x7bff);
        assert_eq!(f32_to_f16(1e9), 0x7bff);
    }

    #[test]
    fn equirect_dir_and_uv_round_trip_with_yaw() {
        for (az_deg, el_deg) in [(0.0, 40.0), (45.0, 38.0), (90.0, 15.0), (210.0, 44.0), (355.0, 60.0)] {
            for yaw_deg in [0.0, 37.5, -120.0, 180.0] {
                let sun_unrot = SolvedSun { azimuth_deg: az_deg, elevation_deg: el_deg };
                let uv0 = equirect_uv(sun_unrot.toward(), 0.0, 0.0);
                let back = equirect_dir(uv0[0], uv0[1]);
                for i in 0..3 {
                    assert!((back[i] - sun_unrot.toward()[i]).abs() < 1e-12);
                }
                let sun_rot = SolvedSun { azimuth_deg: (az_deg + yaw_deg).rem_euclid(360.0), elevation_deg: el_deg };
                let uv_rot = equirect_uv(sun_rot.toward(), yaw_deg.to_radians(), 0.0);
                let du = (uv_rot[0] - uv0[0]).abs();
                let du = du.min(1.0 - du);
                assert!(du < 1e-9 && (uv_rot[1] - uv0[1]).abs() < 1e-9, "du={du} dv={}", uv_rot[1] - uv0[1]);
            }
        }
    }

    #[test]
    fn hdr_round_trip_and_sun_tint_analysis() {
        let (w, h) = (128u32, 64u32);
        let target_sun = SolvedSun { azimuth_deg: 132.0, elevation_deg: 41.0 };
        let sun_d = target_sun.toward();
        let mut rgb = vec![[0.28f32, 0.44, 0.72]; (w * h) as usize];
        for y in 0..h as usize {
            let v = (y as f64 + 0.5) / h as f64;
            for x in 0..w as usize {
                let u = (x as f64 + 0.5) / w as f64;
                let d = equirect_dir(u, v);
                if d[1] < 0.0 {
                    rgb[y * w as usize + x] = [0.05, 0.04, 0.03];
                } else if d[0] * sun_d[0] + d[1] * sun_d[1] + d[2] * sun_d[2] > 2.5f64.to_radians().cos() {
                    rgb[y * w as usize + x] = [400.0, 380.0, 340.0];
                }
            }
        }
        let img = HdriImage { width: w, height: h, rgb };
        let bytes = encode_hdr(&img);
        let decoded = decode_hdr(&bytes).unwrap();
        assert_eq!((decoded.width, decoded.height), (w, h));
        let a = analyze(&decoded);
        let az_err = ((a.sun_azimuth_deg - target_sun.azimuth_deg + 540.0) % 360.0 - 180.0).abs();
        let el_err = (a.sun_elevation_deg - target_sun.elevation_deg).abs();
        assert!(az_err < 2.0, "az_err={az_err} got {}", a.sun_azimuth_deg);
        assert!(el_err < 2.0, "el_err={el_err} got {}", a.sun_elevation_deg);
        let tint_lum = rec709_luminance(a.sky_ambient_tint);
        assert!((tint_lum - 1.0).abs() < 1e-4, "tint lum={tint_lum}");
        assert!(a.sky_ambient_tint[2] > a.sky_ambient_tint[0], "blue sky tint {:?}", a.sky_ambient_tint);
    }

    #[test]
    fn decode_new_style_rle_hdr() {
        // Synthetic 16x4 new-style adaptive RLE Radiance HDR with uniform RGBE = [128, 128, 128, 129].
        let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 16\n".to_vec();
        for _ in 0..4 {
            bytes.extend_from_slice(&[2, 2, 0, 16]);
            bytes.extend_from_slice(&[128 + 16, 128]); // R run of 16 x 128
            bytes.extend_from_slice(&[128 + 16, 64]);  // G run of 16 x 64
            bytes.extend_from_slice(&[128 + 16, 192]); // B run of 16 x 192
            bytes.extend_from_slice(&[128 + 16, 129]); // E run of 16 x 129
        }
        let img = decode_hdr(&bytes).unwrap();
        assert_eq!((img.width, img.height), (16, 4));
        assert!(img.rgb[0][2] > img.rgb[0][0] && img.rgb[0][0] > img.rgb[0][1]);
    }

    #[test]
    fn hdri_presets_resolve_and_tint_strength_preserves_luminance() {
        let p48 = resolve_hdri_preset("kloofendal_48d_partly_cloudy_puresky").unwrap();
        assert_eq!(p48.path, "kloofendal_48d_partly_cloudy_puresky_8k.hdr");
        assert_eq!(p48.ambient_tint_strength, Some(0.5));
        assert_eq!(p48.replace_clouds, Some(true));
        let p38 = resolve_hdri_preset("kloofendal_38d_partly_cloudy_puresky").unwrap();
        assert_eq!(p38.path, "kloofendal_38d_partly_cloudy_puresky_8k.hdr");
        assert!(resolve_hdri_preset("sunflowers_puresky").is_err());
        assert!(resolve_hdri_preset("no_such_preset").is_err());

        let raw = [0.83612245f32, 0.9992746, 1.4897389];
        assert!((rec709_luminance(raw) - 1.0).abs() < 1e-5);
        let half = apply_ambient_tint_strength(raw, 0.5);
        assert!((half[0] - 0.9180612).abs() < 1e-5);
        assert!((half[1] - 0.9996373).abs() < 1e-5);
        assert!((half[2] - 1.2448695).abs() < 1e-5);
        assert!((rec709_luminance(half) - 1.0).abs() < 1e-5);
        assert_eq!(apply_ambient_tint_strength(raw, 0.0), [1.0, 1.0, 1.0]);
        assert_eq!(apply_ambient_tint_strength(raw, 1.0), raw);
    }
}
