//! Procedural PBR material texture baker (`agf-mat/0.1`).
//!
//! Synthesizes seamless, deterministic, tileable PBR texture sets from explicit geometric
//! height fields:
//! - Explicit height map -> Sobel tangent-space normal map (`[128, 128, 255]` = flat `+Z`)
//! - Explicit height map -> Multi-ring cavity ambient occlusion (`R` channel)
//! - glTF 2.0 Metallic-Roughness map (`G` = linear roughness, `B` = linear metallic)
//! - Calibrated sRGB Albedo map and optional sRGB Emissive map.

use anyhow::{Result, ensure};
use image::{ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

pub const DEFAULT_TEXTURE_SIZE: u32 = 256;
pub const MIN_TEXTURE_SIZE: u32 = 32;
pub const MAX_TEXTURE_SIZE: u32 = 1024;

/// Built-in procedural PBR material presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatPreset {
    #[serde(alias = "DungeonFlagstone")]
    DungeonFlagstone,
    #[serde(alias = "HammeredBronze")]
    HammeredBronze,
    #[serde(alias = "ObsidianRune")]
    ObsidianRune,
    #[serde(alias = "CharredOak")]
    CharredOak,
    #[serde(alias = "GlowingCoals")]
    GlowingCoals,
    #[serde(alias = "WeatheredMarble")]
    WeatheredMarble,
    #[serde(alias = "TudorPlaster")]
    TudorPlaster,
    #[serde(alias = "DarkTimber")]
    DarkTimber,
    #[serde(alias = "ThatchRoof")]
    ThatchRoof,
    #[serde(alias = "SlateRoof")]
    SlateRoof,
    #[serde(alias = "FieldstoneWall")]
    FieldstoneWall,
    #[serde(alias = "RoughBark")]
    RoughBark,
    #[serde(alias = "LeafCanopyEmerald")]
    LeafCanopyEmerald,
    #[serde(alias = "LeafCanopyAutumn")]
    LeafCanopyAutumn,
    #[serde(alias = "WarmWindowGlow")]
    WarmWindowGlow,
}

fn default_size() -> u32 {
    DEFAULT_TEXTURE_SIZE
}

/// Declarative recipe for deterministic procedural PBR texture synthesis (`agf-mat/0.1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatRecipe {
    pub preset: MatPreset,
    #[serde(default = "default_size")]
    pub size: u32,
    #[serde(default)]
    pub seed: u32,
    #[serde(default)]
    pub base_tint: Option<[f32; 3]>,
    #[serde(default)]
    pub emissive_tint: Option<[f32; 3]>,
    #[serde(default)]
    pub roughness_scale: Option<f32>,
    #[serde(default)]
    pub metallic_override: Option<f32>,
    #[serde(default)]
    pub tile_scale: Option<f32>,
}

impl MatRecipe {
    /// Construct a recipe with sensible defaults for the given preset.
    pub fn new(preset: MatPreset) -> Self {
        Self {
            preset,
            size: DEFAULT_TEXTURE_SIZE,
            seed: 0,
            base_tint: None,
            emissive_tint: None,
            roughness_scale: None,
            metallic_override: None,
            tile_scale: None,
        }
    }
}

/// Complete set of glTF 2.0-ready PNG textures baked from a [`MatRecipe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PbrTextureSet {
    pub albedo_png: Vec<u8>,
    pub normal_png: Vec<u8>,
    pub metallic_roughness_png: Vec<u8>,
    pub ao_png: Vec<u8>,
    pub emissive_png: Option<Vec<u8>>,
    pub size: u32,
}

#[derive(Clone, Copy)]
struct SurfaceSample {
    height: f32,
    albedo: [f32; 3],
    roughness: f32,
    metallic: f32,
    emissive: [f32; 3],
    cavity_bias: f32,
}

/// Deterministic integer hash (bit-exact across platforms).
#[inline]
fn hash3(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d)
        ^ (y as u32).wrapping_mul(0x1656_67b1)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

#[inline]
fn hash01(x: i32, y: i32, seed: u32) -> f32 {
    (hash3(x, y, seed) >> 8) as f32 * (1.0 / 16_777_216.0)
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
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() <= 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Seamless periodic 2D value noise on `[0, 1)^2` with integer period `(period_x, period_y)`.
#[inline]
fn value_noise_periodic(u: f32, v: f32, period_x: i32, period_y: i32, seed: u32) -> f32 {
    let px = period_x.max(1);
    let py = period_y.max(1);
    let x = u.rem_euclid(1.0) * px as f32;
    let y = v.rem_euclid(1.0) * py as f32;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = fade(x - x0 as f32);
    let fy = fade(y - y0 as f32);

    let ix0 = x0.rem_euclid(px);
    let iy0 = y0.rem_euclid(py);
    let ix1 = (ix0 + 1).rem_euclid(px);
    let iy1 = (iy0 + 1).rem_euclid(py);

    let v00 = hash01(ix0, iy0, seed);
    let v10 = hash01(ix1, iy0, seed);
    let v01 = hash01(ix0, iy1, seed);
    let v11 = hash01(ix1, iy1, seed);

    let nx0 = lerp(v00, v10, fx);
    let nx1 = lerp(v01, v11, fx);
    lerp(nx0, nx1, fy)
}

/// Seamless periodic multi-octave fBm returning `[0, 1]`.
fn fbm_periodic(u: f32, v: f32, base_x: i32, base_y: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut norm = 0.0_f32;
    let mut fx = base_x.max(1);
    let mut fy = base_y.max(1);
    for oct in 0..octaves {
        sum += amp * value_noise_periodic(u, v, fx, fy, seed.wrapping_add(oct * 1013 + 17));
        norm += amp;
        amp *= 0.5;
        fx = fx.saturating_mul(2);
        fy = fy.saturating_mul(2);
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Seamless periodic ridged fBm returning `[0, 1]` with sharp ridges near `1.0`.
fn ridged_fbm_periodic(u: f32, v: f32, base_x: i32, base_y: i32, octaves: u32, seed: u32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut norm = 0.0_f32;
    let mut fx = base_x.max(1);
    let mut fy = base_y.max(1);
    for oct in 0..octaves {
        let n = value_noise_periodic(u, v, fx, fy, seed.wrapping_add(oct * 1427 + 53));
        let r = 1.0 - (2.0 * n - 1.0).abs();
        sum += amp * r * r;
        norm += amp;
        amp *= 0.5;
        fx = fx.saturating_mul(2);
        fy = fy.saturating_mul(2);
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Seamless periodic 2D Worley (Voronoi) cellular noise.
/// Returns `(f1, f2, edge_dist, cell_hash)` where `edge_dist = f2 - f1`.
fn worley_periodic(
    u: f32,
    v: f32,
    cells_x: i32,
    cells_y: i32,
    jitter: f32,
    seed: u32,
) -> (f32, f32, f32, f32) {
    let cx_n = cells_x.max(1);
    let cy_n = cells_y.max(1);
    let x = u.rem_euclid(1.0) * cx_n as f32;
    let y = v.rem_euclid(1.0) * cy_n as f32;
    let base_x = x.floor() as i32;
    let base_y = y.floor() as i32;
    let j = jitter.clamp(0.0, 0.95);

    let mut f1 = f32::INFINITY;
    let mut f2 = f32::INFINITY;
    let mut best_hash = 0.0_f32;

    for dy in -1..=1 {
        for dx in -1..=1 {
            let nx = base_x + dx;
            let ny = base_y + dy;
            let wx = nx.rem_euclid(cx_n);
            let wy = ny.rem_euclid(cy_n);
            let ox = 0.5 + (hash01(wx, wy, seed.wrapping_add(11)) - 0.5) * j;
            let oy = 0.5 + (hash01(wx, wy, seed.wrapping_add(29)) - 0.5) * j;
            let px = nx as f32 + ox;
            let py = ny as f32 + oy;
            let d = (px - x).hypot(py - y);
            if d < f1 {
                f2 = f1;
                f1 = d;
                best_hash = hash01(wx, wy, seed.wrapping_add(71));
            } else if d < f2 {
                f2 = d;
            }
        }
    }
    (f1, f2, (f2 - f1).max(0.0), best_hash)
}

#[inline]
fn scaled_freq(base: i32, tile: f32) -> i32 {
    ((base as f32 * tile).round() as i32).max(1)
}

#[inline]
fn even_freq(base: i32, tile: f32) -> i32 {
    let n = scaled_freq(base, tile);
    ((n + 1) / 2 * 2).max(2)
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn srgb3_to_linear(rgb: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(rgb[0]),
        srgb_to_linear(rgb[1]),
        srgb_to_linear(rgb[2]),
    ]
}

#[inline]
fn linear_to_srgb_u8(c: f32) -> u8 {
    let x = c.clamp(0.0, 1.0);
    let s = if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn linear_to_u8(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn sample_dungeon_flagstone(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let rows = scaled_freq(4, tile);
    let cols = scaled_freq(2, tile);

    // Subtle periodic domain warp so mortar lines feel hand-dressed rather than laser-cut
    let warp_u = (fbm_periodic(u, v, scaled_freq(4, tile), scaled_freq(4, tile), 3, seed ^ 0x101)
        - 0.5)
        * 0.022;
    let warp_v = (fbm_periodic(u, v, scaled_freq(4, tile), scaled_freq(4, tile), 3, seed ^ 0x202)
        - 0.5)
        * 0.022;

    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    let y_grid = wv * rows as f32;
    let row = (y_grid.floor() as i32).rem_euclid(rows);
    let fy = y_grid - y_grid.floor();

    // Running-bond stagger every odd row (offset 0.25/0.75 so seams don't sit on u=0) + per-row jitter
    let stagger = if row % 2 == 1 { 0.75 } else { 0.25 }
        + (hash01(0, row, seed ^ 0x303) - 0.5) * 0.14;
    let x_grid = (wu * cols as f32 + stagger).rem_euclid(cols as f32);
    let col = (x_grid.floor() as i32).rem_euclid(cols);
    let fx = x_grid - x_grid.floor();

    let cell_rand = hash01(col, row, seed ^ 0x404);
    let cell_hue = hash01(col, row, seed ^ 0x505);

    // Distance to nearest mortar seam in normalized block space
    let dx_edge = fx.min(1.0 - fx);
    let dy_edge = fy.min(1.0 - fy);
    let edge_dist = (dx_edge * (rows as f32 / cols as f32)).min(dy_edge);

    let mortar_w = 0.042;
    let bevel_w = 0.11;
    let stone_mask = smoothstep(mortar_w, mortar_w + bevel_w, edge_dist);

    // Stone surface pitting, micro-grain, and subtle crack veins
    let macro_grain = fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 4, seed ^ 0x606);
    let fine_grain = fbm_periodic(u, v, scaled_freq(24, tile), scaled_freq(24, tile), 3, seed ^ 0x707);
    let cracks = ridged_fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(5, tile), 3, seed ^ 0x808);
    let crack_cut = smoothstep(0.84, 0.96, cracks) * 0.18;

    let slab_offset = (cell_rand - 0.5) * 0.10;
    let stone_height = (0.74 + slab_offset + (macro_grain - 0.5) * 0.14 + (fine_grain - 0.5) * 0.06
        - crack_cut)
        .clamp(0.25, 1.0);
    let mortar_height = 0.10 + fine_grain * 0.08;
    let height = lerp(mortar_height, stone_height, stone_mask).clamp(0.0, 1.0);

    // Calibrated linear dungeon flagstone colors (cool slate to warm limestone + damp mortar)
    let cool_stone = [0.11, 0.12, 0.135];
    let warm_stone = [0.185, 0.175, 0.155];
    let base_stone = lerp3(cool_stone, warm_stone, cell_hue);
    let grain_mod = 0.80 + 0.34 * macro_grain + 0.12 * (fine_grain - 0.5);
    let mut stone_col = [
        base_stone[0] * grain_mod,
        base_stone[1] * grain_mod,
        base_stone[2] * grain_mod,
    ];
    // Faint dungeon damp/moss tint hugging select mortar margins
    let moss_patch = smoothstep(0.58, 0.84, macro_grain) * (1.0 - smoothstep(0.05, 0.24, edge_dist));
    stone_col = lerp3(stone_col, [0.065, 0.095, 0.055], moss_patch * 0.45);
    stone_col = lerp3(stone_col, [0.045, 0.043, 0.040], crack_cut * 2.2);

    let mortar_col = [0.048, 0.046, 0.043];
    let albedo = lerp3(mortar_col, stone_col, stone_mask);

    let roughness = lerp(0.95, 0.72 + (1.0 - macro_grain) * 0.18 + crack_cut * 0.4, stone_mask)
        .clamp(0.55, 0.98);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: 1.0 - stone_mask,
    }
}

fn sample_hammered_bronze(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let dimple_n = scaled_freq(10, tile);
    let dimple_fine = scaled_freq(18, tile);

    let (f1, _f2, edge, cell_hash) = worley_periodic(u, v, dimple_n, dimple_n, 0.82, seed ^ 0x111);
    let (f1_b, _, _, _) = worley_periodic(u, v, dimple_fine, dimple_fine, 0.85, seed ^ 0x222);

    // Concave hammered planishing cups: lowest in center, rising smoothly toward dimple rim
    let cup_a = (f1 * 1.45).clamp(0.0, 1.0);
    let cup_b = (f1_b * 1.45).clamp(0.0, 1.0);
    let dimple_h = 0.68 * (cup_a * cup_a) + 0.32 * (cup_b * cup_b);

    // Subtle brushed metalwork micro-scratches
    let brush = fbm_periodic(
        u,
        v,
        scaled_freq(28, tile),
        scaled_freq(6, tile),
        3,
        seed ^ 0x333,
    );
    let tarnish_noise = fbm_periodic(
        u,
        v,
        scaled_freq(5, tile),
        scaled_freq(5, tile),
        4,
        seed ^ 0x444,
    );

    let height = (0.28 + dimple_h * 0.62 + (brush - 0.5) * 0.06).clamp(0.0, 1.0);

    // Patina settles along hammered dimple rims and aged blotches
    let rim_crevice = 1.0 - smoothstep(0.02, 0.22, edge);
    let patina = (rim_crevice * 0.55 + smoothstep(0.62, 0.88, tarnish_noise) * 0.45).clamp(0.0, 1.0);

    let burnished_bronze = [0.58, 0.34, 0.14];
    let aged_bronze = [0.34, 0.19, 0.08];
    let verdigris = [0.09, 0.18, 0.14];

    let base_bronze = lerp3(aged_bronze, burnished_bronze, 0.45 + 0.45 * cell_hash + 0.10 * brush);
    let albedo = lerp3(base_bronze, verdigris, patina * 0.42);

    let roughness = lerp(0.24 + (1.0 - cup_a) * 0.08, 0.62, patina)
        + (brush - 0.5) * 0.06;
    let metallic = lerp(0.94, 0.52, patina);

    SurfaceSample {
        height,
        albedo,
        roughness: roughness.clamp(0.16, 0.85),
        metallic: metallic.clamp(0.0, 1.0),
        emissive: [0.0; 3],
        cavity_bias: rim_crevice * 0.55,
    }
}

fn sample_obsidian_rune(
    u: f32,
    v: f32,
    tile: f32,
    seed: u32,
    emissive_tint: Option<[f32; 3]>,
) -> SurfaceSample {
    let cell_n = scaled_freq(6, tile);
    let (f1, _f2, edge, cell_hash) = worley_periodic(u, v, cell_n, cell_n, 0.78, seed ^ 0x511);
    let conchoidal = ridged_fbm_periodic(
        u,
        v,
        scaled_freq(8, tile),
        scaled_freq(8, tile),
        4,
        seed ^ 0x522,
    );

    // Geometric carved arcane rune grid + diamond sigil channels (100% periodic)
    let rune_n = scaled_freq(2, tile) as f32;
    let ru = (u * rune_n).rem_euclid(1.0);
    let rv = (v * rune_n).rem_euclid(1.0);
    let cx = (ru - 0.5).abs();
    let cy = (rv - 0.5).abs();

    // Diamond ring, inner square frame, and orthogonal conduit channels
    let d_diamond = (cx + cy - 0.34).abs();
    let d_inner = (cx.max(cy) - 0.14).abs();
    let d_border = (0.5 - cx.max(cy)).abs();
    let d_cross_h = if cx > 0.14 && cx < 0.34 { cy } else { 1.0 };
    let d_cross_v = if cy > 0.14 && cy < 0.34 { cx } else { 1.0 };
    let rune_dist = d_diamond
        .min(d_inner)
        .min(d_border)
        .min(d_cross_h)
        .min(d_cross_v);

    // Modulate rune groove slightly so it looks hand-chiseled into volcanic glass
    let chisel_jit =
        (value_noise_periodic(u, v, scaled_freq(24, tile), scaled_freq(24, tile), seed ^ 0x533)
            - 0.5)
            * 0.008;
    let groove_d = (rune_dist + chisel_jit).max(0.0);

    let groove_mask = 1.0 - smoothstep(0.016, 0.044, groove_d);
    let glow_core = 1.0 - smoothstep(0.006, 0.028, groove_d);

    let glass_height = (0.76 + (cell_hash - 0.5) * 0.08 + conchoidal * 0.12 - (1.0 - smoothstep(0.0, 0.08, edge)) * 0.08
        + f1 * 0.04)
        .clamp(0.55, 0.98);
    let height = lerp(glass_height, 0.14, groove_mask);

    let dark_glass = [0.012, 0.015, 0.026];
    let ridge_sheen = [0.040, 0.046, 0.072];
    let obsidian_col = lerp3(dark_glass, ridge_sheen, conchoidal * 0.6 + cell_hash * 0.3);
    let albedo = lerp3(obsidian_col, [0.018, 0.025, 0.038], groove_mask);

    let roughness = lerp(0.14 + (1.0 - conchoidal) * 0.12, 0.64, groove_mask);
    let metallic = lerp(0.12, 0.02, groove_mask);

    let rune_color = emissive_tint.unwrap_or([0.16, 0.86, 1.0]);
    let pulse = 0.78 + 0.22 * value_noise_periodic(u, v, scaled_freq(8, tile), scaled_freq(8, tile), seed ^ 0x544);
    let emissive = [
        rune_color[0] * glow_core * pulse,
        rune_color[1] * glow_core * pulse,
        rune_color[2] * glow_core * pulse,
    ];

    SurfaceSample {
        height,
        albedo,
        roughness: roughness.clamp(0.08, 0.85),
        metallic,
        emissive,
        cavity_bias: groove_mask * 0.85,
    }
}

fn sample_charred_oak(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let planks = scaled_freq(3, tile);
    let px = (u * planks as f32).rem_euclid(1.0);
    let plank_id = ((u * planks as f32).floor() as i32).rem_euclid(planks);
    let plank_edge = px.min(1.0 - px);
    let plank_seam = smoothstep(0.015, 0.055, plank_edge);

    // Stretched anisotropic wood grain along V
    let grain_warp = fbm_periodic(
        u,
        v,
        scaled_freq(6, tile),
        scaled_freq(2, tile),
        3,
        seed ^ 0x611,
    );
    let ring_phase = (u * scaled_freq(12, tile) as f32
        + grain_warp * 3.8
        + hash01(plank_id, 0, seed ^ 0x622) * 5.0)
        * std::f32::consts::TAU;
    let grain_wave = 0.5 + 0.5 * ring_phase.sin();
    let fine_fiber = fbm_periodic(
        u,
        v,
        scaled_freq(32, tile),
        scaled_freq(6, tile),
        3,
        seed ^ 0x633,
    );

    // Alligator-skin charcoal cracking across the grain
    let (_f1, _f2, char_edge, cell_hash) = worley_periodic(
        u,
        v,
        scaled_freq(10, tile),
        scaled_freq(16, tile),
        0.72,
        seed ^ 0x644,
    );
    let char_crack = 1.0 - smoothstep(0.02, 0.14, char_edge);
    let scorch_patch = fbm_periodic(
        u,
        v,
        scaled_freq(4, tile),
        scaled_freq(4, tile),
        3,
        seed ^ 0x655,
    );
    let char_intensity = smoothstep(0.30, 0.72, scorch_patch);

    let wood_h = 0.42 + grain_wave * 0.24 + fine_fiber * 0.14 + cell_hash * 0.12;
    let height = (wood_h * plank_seam - char_crack * 0.34 * (0.4 + 0.6 * char_intensity))
        .clamp(0.05, 0.98);

    let dark_oak = [0.095, 0.055, 0.030];
    let warm_grain = [0.155, 0.092, 0.048];
    let charcoal = [0.018, 0.016, 0.015];
    let ash = [0.045, 0.042, 0.040];

    let wood_col = lerp3(dark_oak, warm_grain, grain_wave * 0.7 + fine_fiber * 0.3);
    let scorched = lerp3(wood_col, charcoal, 0.55 + 0.40 * char_intensity);
    let albedo = lerp3(
        lerp3(scorched, ash, char_crack * 0.45),
        [0.012, 0.010, 0.009],
        1.0 - plank_seam,
    );

    let roughness = (0.78 + char_intensity * 0.14 + char_crack * 0.06).clamp(0.72, 0.98);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - plank_seam) + char_crack * 0.7).clamp(0.0, 1.0),
    }
}

fn sample_glowing_coals(
    u: f32,
    v: f32,
    tile: f32,
    seed: u32,
    emissive_tint: Option<[f32; 3]>,
) -> SurfaceSample {
    let warp_u = (fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(5, tile), 3, seed ^ 0x711)
        - 0.5)
        * 0.05;
    let warp_v = (fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(5, tile), 3, seed ^ 0x722)
        - 0.5)
        * 0.05;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    let chunks = scaled_freq(7, tile);
    let (f1, _f2, edge, cell_hash) = worley_periodic(wu, wv, chunks, chunks, 0.88, seed ^ 0x733);
    let micro = fbm_periodic(u, v, scaled_freq(20, tile), scaled_freq(20, tile), 3, seed ^ 0x744);
    let heat_macro =
        fbm_periodic(u, v, scaled_freq(3, tile), scaled_freq(3, tile), 3, seed ^ 0x755);

    // Raised jagged charcoal lumps separated by recessed glowing ember fissures
    let chunk_mask = smoothstep(0.04, 0.24, edge);
    let chunk_crown = (1.0 - (f1 * 1.15).clamp(0.0, 1.0)).powf(0.65);
    let chunk_h = 0.52 + chunk_crown * 0.34 + (micro - 0.5) * 0.14 + (cell_hash - 0.5) * 0.08;
    let ember_bed_h = 0.08 + micro * 0.12;
    let height = lerp(ember_bed_h, chunk_h, chunk_mask).clamp(0.02, 0.99);

    // Incandescent heat concentrates in the fissures and bleeds along lower chunk flanks
    let fissure_heat = (1.0 - smoothstep(0.02, 0.30, edge)) * (0.65 + 0.55 * heat_macro);
    let hot_spot = smoothstep(0.55, 0.95, 1.0 - height) * 0.45;
    let heat = (fissure_heat + hot_spot).clamp(0.0, 1.0);

    let char_black = [0.022, 0.018, 0.017];
    let ash_gray = [0.068, 0.060, 0.056];
    let hot_crust = [0.16, 0.032, 0.008];
    let crust = lerp3(char_black, ash_gray, smoothstep(0.55, 0.92, micro) * 0.65);
    let albedo = lerp3(crust, hot_crust, smoothstep(0.25, 0.85, heat));

    // Blackbody-inspired ember ramp (deep crimson -> bright orange -> yellow-white core)
    let raw_emissive = if heat <= 0.12 {
        [0.0, 0.0, 0.0]
    } else {
        let t = ((heat - 0.12) / 0.88).clamp(0.0, 1.0);
        let r = smoothstep(0.0, 0.42, t);
        let g = smoothstep(0.24, 0.85, t) * 0.78;
        let b = smoothstep(0.68, 1.0, t) * 0.42;
        [r, g, b]
    };
    let emissive = if let Some(tint) = emissive_tint {
        let lum = (raw_emissive[0] * 0.45 + raw_emissive[1] * 0.45 + raw_emissive[2] * 0.10)
            .clamp(0.0, 1.0);
        [tint[0] * lum, tint[1] * lum, tint[2] * lum]
    } else {
        raw_emissive
    };

    let roughness = lerp(0.94, 0.48, smoothstep(0.55, 0.95, heat));

    SurfaceSample {
        height,
        albedo,
        roughness: roughness.clamp(0.42, 0.98),
        metallic: 0.0,
        emissive,
        cavity_bias: 1.0 - chunk_mask,
    }
}

fn sample_weathered_marble(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let f4 = scaled_freq(4, tile);
    let f8 = scaled_freq(8, tile);
    let warp_a = fbm_periodic(u, v, f4, f4, 4, seed ^ 0x811);
    let warp_b = fbm_periodic(u, v, f4, f4, 4, seed ^ 0x822);

    let wu = (u + (warp_a - 0.5) * 0.24).rem_euclid(1.0);
    let wv = (v + (warp_b - 0.5) * 0.24).rem_euclid(1.0);

    // Sweeping diagonal primary veins + delicate secondary mineral hairline fractures
    let band_phase =
        ((wu * scaled_freq(2, tile) as f32 + wv * scaled_freq(2, tile) as f32) * std::f32::consts::TAU)
            + warp_a * 4.2;
    let primary_vein = (1.0 - band_phase.sin().abs()).powf(7.0);
    let secondary_vein = smoothstep(
        0.74,
        0.95,
        ridged_fbm_periodic(wu, wv, f8, f8, 4, seed ^ 0x833),
    );
    let vein = (primary_vein * 0.78 + secondary_vein * 0.45).clamp(0.0, 1.0);

    // Fine age pitting & weathered surface erosion
    let pit_noise = fbm_periodic(
        u,
        v,
        scaled_freq(18, tile),
        scaled_freq(18, tile),
        3,
        seed ^ 0x844,
    );
    let pit = 1.0 - smoothstep(0.18, 0.34, pit_noise);

    let height = (0.86 - vein * 0.14 - pit * 0.24 + (warp_b - 0.5) * 0.05).clamp(0.25, 0.98);

    let ivory = [0.74, 0.70, 0.63];
    let cream = [0.84, 0.81, 0.75];
    let slate_vein = [0.22, 0.23, 0.26];
    let gold_vein = [0.46, 0.39, 0.26];

    let body = lerp3(ivory, cream, warp_b);
    let vein_col = lerp3(slate_vein, gold_vein, smoothstep(0.35, 0.75, warp_a));
    let mut albedo = lerp3(body, vein_col, vein * 0.75);
    albedo = lerp3(albedo, [0.42, 0.40, 0.36], pit * 0.45);

    let roughness = (0.20 + vein * 0.16 + pit * 0.28 + (1.0 - warp_b) * 0.06).clamp(0.14, 0.72);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: (pit * 0.6 + vein * 0.25).clamp(0.0, 1.0),
    }
}

fn sample_tudor_plaster(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let f3 = scaled_freq(3, tile);
    let f6 = scaled_freq(6, tile);
    let f24 = scaled_freq(24, tile);

    // Sweeping hand-troweled lime plaster undulation
    let warp_u = (fbm_periodic(u, v, f3, f3, 3, seed ^ 0x911) - 0.5) * 0.08;
    let warp_v = (fbm_periodic(u, v, f3, f3, 3, seed ^ 0x922) - 0.5) * 0.08;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    let trowel_broad = fbm_periodic(wu, wv, f3, scaled_freq(4, tile), 4, seed ^ 0x933);
    let trowel_arc = fbm_periodic(wu, wv, scaled_freq(7, tile), scaled_freq(5, tile), 3, seed ^ 0x944);
    let sand_grit = fbm_periodic(u, v, f24, f24, 3, seed ^ 0x955);

    // Subtle hairline lime craze cracks
    let crack_field = ridged_fbm_periodic(wu, wv, f6, f6, 3, seed ^ 0x966);
    let craze = smoothstep(0.87, 0.97, crack_field);

    // Vertically stretched rainwater / age stain mottling
    let stain_noise = fbm_periodic(u, v, scaled_freq(4, tile), scaled_freq(2, tile), 4, seed ^ 0x977);
    let stain = smoothstep(0.50, 0.84, stain_noise);

    let height = (0.58
        + (trowel_broad - 0.5) * 0.22
        + (trowel_arc - 0.5) * 0.14
        + (sand_grit - 0.5) * 0.06
        - craze * 0.14)
        .clamp(0.15, 0.96);

    // Calibrated warm cream-ochre medieval lime plaster (~[0.78, 0.72, 0.62] sRGB)
    let cream_light = srgb3_to_linear([0.84, 0.78, 0.68]);
    let ochre_warm = srgb3_to_linear([0.75, 0.68, 0.57]);
    let damp_stain = srgb3_to_linear([0.62, 0.54, 0.44]);
    let crack_col = srgb3_to_linear([0.46, 0.41, 0.34]);

    let base = lerp3(ochre_warm, cream_light, (trowel_broad * 0.6 + trowel_arc * 0.4).clamp(0.0, 1.0));
    let mottled = lerp3(base, damp_stain, stain * 0.42);
    let albedo = lerp3(mottled, crack_col, craze * 0.45);

    let roughness = (0.85 + (1.0 - trowel_broad) * 0.05 + stain * 0.04 + (sand_grit - 0.5) * 0.04)
        .clamp(0.84, 0.95);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: (craze * 0.65 + (1.0 - trowel_arc) * 0.18).clamp(0.0, 1.0),
    }
}

fn sample_dark_timber(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let planks = scaled_freq(2, tile);
    // Offset by 0.5 plank so beam seams never sit on u = 0 / 1
    let u_grid = (u * planks as f32 + 0.5).rem_euclid(planks as f32);
    let plank_id = (u_grid.floor() as i32).rem_euclid(planks);
    let px = u_grid - u_grid.floor();
    let plank_edge = px.min(1.0 - px);
    let plank_seam = smoothstep(0.012, 0.048, plank_edge);

    // Periodic wood knots that swirl the surrounding oak growth rings
    let (knot_f1, _f2, _ke, knot_hash) = worley_periodic(
        u,
        v,
        scaled_freq(3, tile),
        scaled_freq(2, tile),
        0.72,
        seed ^ 0xa11,
    );
    let knot_mask = (1.0 - smoothstep(0.05, 0.26, knot_f1)) * smoothstep(0.42, 0.68, knot_hash);

    // Deep longitudinal wood-grain grooves stretched along V
    let grain_warp = fbm_periodic(
        u,
        v,
        scaled_freq(5, tile),
        scaled_freq(2, tile),
        3,
        seed ^ 0xa22,
    );
    let ring_phase = (u * scaled_freq(14, tile) as f32
        + grain_warp * 3.6
        + knot_mask * 2.4
        + hash01(plank_id, 0, seed ^ 0xa33) * 5.0)
        * std::f32::consts::TAU;
    let ring_wave = 0.5 + 0.5 * ring_phase.sin();
    let groove_sharp = (1.0 - ring_wave).powf(2.2);

    let fine_fiber = fbm_periodic(
        u,
        v,
        scaled_freq(32, tile),
        scaled_freq(4, tile),
        3,
        seed ^ 0xa44,
    );
    let adze_hew = fbm_periodic(
        u,
        v,
        scaled_freq(6, tile),
        scaled_freq(8, tile),
        2,
        seed ^ 0xa55,
    );

    let wood_h = 0.66 - groove_sharp * 0.26 + (fine_fiber - 0.5) * 0.14 + (adze_hew - 0.5) * 0.09
        - knot_mask * 0.16;
    let height = lerp(0.14, wood_h, plank_seam).clamp(0.06, 0.96);

    // Rough-hewn aged dark medieval oak (~[0.24, 0.16, 0.11] sRGB with warm grain highlights)
    let deep_groove = srgb3_to_linear([0.13, 0.085, 0.058]);
    let aged_oak = srgb3_to_linear([0.23, 0.155, 0.105]);
    let ridge_oak = srgb3_to_linear([0.33, 0.23, 0.155]);
    let knot_core = srgb3_to_linear([0.11, 0.072, 0.048]);

    let plank_var = 0.88 + 0.24 * hash01(plank_id, 1, seed ^ 0xa66);
    let grain_col = lerp3(
        lerp3(aged_oak, ridge_oak, ring_wave * 0.72 + fine_fiber * 0.28),
        deep_groove,
        groove_sharp * 0.65,
    );
    let with_knot = lerp3(grain_col, knot_core, knot_mask * 0.75);
    let tinted = [
        with_knot[0] * plank_var,
        with_knot[1] * plank_var,
        with_knot[2] * plank_var,
    ];
    let albedo = lerp3(srgb3_to_linear([0.08, 0.055, 0.040]), tinted, plank_seam);

    let roughness = (0.74 + groove_sharp * 0.12 + knot_mask * 0.06 + (1.0 - plank_seam) * 0.08)
        .clamp(0.72, 0.90);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - plank_seam) * 0.85 + groove_sharp * 0.45 + knot_mask * 0.30)
            .clamp(0.0, 1.0),
    }
}

fn sample_thatch_roof(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    // Strong downward-combed fibrous reed/straw strands along V
    let strand_warp = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(2, tile), 3, seed ^ 0xb11)
        - 0.5)
        * 0.035;
    let wu = (u + strand_warp).rem_euclid(1.0);

    let coarse_reeds = ridged_fbm_periodic(
        wu,
        v,
        scaled_freq(22, tile),
        scaled_freq(2, tile),
        3,
        seed ^ 0xb22,
    );
    let fine_straw = fbm_periodic(
        wu,
        v,
        scaled_freq(44, tile),
        scaled_freq(4, tile),
        3,
        seed ^ 0xb33,
    );

    // Overlapping bundled reed courses running horizontally with ragged fibrous edges
    let courses = scaled_freq(4, tile);
    let edge_jag = (fine_straw - 0.5) * 0.24 + (coarse_reeds - 0.5) * 0.16;
    let v_course = (v * courses as f32 + 0.5 + edge_jag).rem_euclid(courses as f32);
    let fy = v_course - v_course.floor();
    // Each bundle thickens toward its overhanging lower butt edge, then steps under next course
    let bundle_ramp = smoothstep(0.0, 0.82, fy) * (1.0 - smoothstep(0.84, 0.99, fy));
    let under_eave_shadow = smoothstep(0.82, 0.96, fy);

    // Weathered darker eaves streaks & moisture patches
    let weather_streak = fbm_periodic(
        u,
        v,
        scaled_freq(8, tile),
        scaled_freq(2, tile),
        4,
        seed ^ 0xb44,
    );
    let damp_streak = smoothstep(0.46, 0.82, weather_streak);

    let height = (0.24 + coarse_reeds * 0.36 + fine_straw * 0.20 + bundle_ramp * 0.24
        - under_eave_shadow * 0.18)
        .clamp(0.05, 0.98);

    // Thick layered golden-brown medieval straw thatch (~[0.64, 0.52, 0.31] sRGB)
    let dark_shadow = srgb3_to_linear([0.24, 0.18, 0.10]);
    let weathered_eave = srgb3_to_linear([0.44, 0.34, 0.20]);
    let golden_reed = srgb3_to_linear([0.65, 0.52, 0.30]);
    let sunlit_straw = srgb3_to_linear([0.78, 0.65, 0.39]);

    let strand_mix = (coarse_reeds * 0.55 + fine_straw * 0.45).clamp(0.0, 1.0);
    let base_straw = lerp3(golden_reed, sunlit_straw, smoothstep(0.45, 0.88, strand_mix));
    let weathered = lerp3(base_straw, weathered_eave, damp_streak * 0.52 + under_eave_shadow * 0.35);
    let albedo = lerp3(dark_shadow, weathered, smoothstep(0.18, 0.65, height));

    let roughness = (0.86 + (1.0 - coarse_reeds) * 0.06 + damp_streak * 0.04).clamp(0.86, 0.96);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - coarse_reeds) * 0.55 + under_eave_shadow * 0.55).clamp(0.0, 1.0),
    }
}

fn sample_slate_roof(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let rows = even_freq(6, tile);
    let cols = scaled_freq(4, tile);

    // Subtle hand-split warp so slate edges aren't sterile CAD lines
    let warp_u = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0xc11)
        - 0.5)
        * 0.012;
    let warp_v = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0xc22)
        - 0.5)
        * 0.010;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    // Shift by +0.5 row so horizontal lap ledges never sit directly on v = 0 / 1
    let y_grid = (wv * rows as f32 + 0.5).rem_euclid(rows as f32);
    let row = (y_grid.floor() as i32).rem_euclid(rows);
    let fy = y_grid - y_grid.floor();

    let stagger = if row % 2 == 1 { 0.75 } else { 0.25 }
        + (hash01(0, row, seed ^ 0xc33) - 0.5) * 0.08;
    let x_grid = (wu * cols as f32 + stagger).rem_euclid(cols as f32);
    let col = (x_grid.floor() as i32).rem_euclid(cols);
    let fx = x_grid - x_grid.floor();

    let tile_hue = hash01(col, row, seed ^ 0xc44);
    let tile_tilt = hash01(col, row, seed ^ 0xc55);

    // Crisp vertical tile gaps + overlapping horizontal shingle lap ledge
    let side_edge = fx.min(1.0 - fx);
    let side_mask = smoothstep(0.018, 0.065, side_edge);
    let lap_step = smoothstep(0.0, 0.07, fy) * (1.0 - smoothstep(0.89, 0.98, fy));
    let lap_ramp = 0.42 + 0.40 * smoothstep(0.04, 0.90, fy);

    let slate_cleave = fbm_periodic(
        u,
        v,
        scaled_freq(12, tile),
        scaled_freq(20, tile),
        3,
        seed ^ 0xc66,
    );
    let micro_grain = fbm_periodic(
        u,
        v,
        scaled_freq(28, tile),
        scaled_freq(28, tile),
        2,
        seed ^ 0xc77,
    );

    let tile_h = (lap_ramp + (tile_tilt - 0.5) * 0.09 + (slate_cleave - 0.5) * 0.08
        + (micro_grain - 0.5) * 0.03)
        .clamp(0.22, 0.98);
    let seam_mask = (side_mask * lap_step).clamp(0.0, 1.0);
    let height = lerp(0.12, tile_h, seam_mask).clamp(0.06, 0.98);

    // Dark blue-charcoal medieval slate (~[0.22, 0.25, 0.30] sRGB) + subtle olive moss in seams
    let deep_slate = srgb3_to_linear([0.17, 0.20, 0.26]);
    let blue_slate = srgb3_to_linear([0.23, 0.26, 0.32]);
    let weathered_slate = srgb3_to_linear([0.29, 0.31, 0.35]);
    let seam_dark = srgb3_to_linear([0.08, 0.09, 0.12]);
    let olive_moss = srgb3_to_linear([0.25, 0.32, 0.15]);

    let base_tile = if tile_hue < 0.55 {
        lerp3(deep_slate, blue_slate, tile_hue / 0.55)
    } else {
        lerp3(blue_slate, weathered_slate, (tile_hue - 0.55) / 0.45)
    };
    let face_mod = 0.86 + 0.26 * slate_cleave;
    let mut tile_col = [
        base_tile[0] * face_mod,
        base_tile[1] * face_mod,
        base_tile[2] * face_mod,
    ];

    let moss_noise = fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 3, seed ^ 0xc88);
    let near_seam = (1.0 - smoothstep(0.02, 0.16, side_edge)).max(1.0 - smoothstep(0.02, 0.18, fy));
    let moss = smoothstep(0.56, 0.84, moss_noise) * near_seam * 0.55;
    tile_col = lerp3(tile_col, olive_moss, moss);

    let albedo = lerp3(seam_dark, tile_col, seam_mask);
    let roughness = lerp(0.82, 0.62 + (1.0 - slate_cleave) * 0.14 + moss * 0.16, seam_mask)
        .clamp(0.60, 0.82);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - seam_mask) * 0.85 + (1.0 - smoothstep(0.0, 0.14, fy)) * 0.35)
            .clamp(0.0, 1.0),
    }
}

fn sample_fieldstone_wall(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let rows = even_freq(6, tile);
    let cols = scaled_freq(3, tile);

    // Hand-dressed rustic masonry warp
    let warp_u = (fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(5, tile), 3, seed ^ 0xd11)
        - 0.5)
        * 0.032;
    let warp_v = (fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(5, tile), 3, seed ^ 0xd22)
        - 0.5)
        * 0.028;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    // Offset courses by +0.5 so mortar beds never sit directly on v = 0 / 1
    let y_grid = (wv * rows as f32 + 0.5).rem_euclid(rows as f32);
    let row = (y_grid.floor() as i32).rem_euclid(rows);
    let fy = y_grid - y_grid.floor();

    let stagger = if row % 2 == 1 { 0.75 } else { 0.25 }
        + (hash01(0, row, seed ^ 0xd33) - 0.5) * 0.22;
    let x_grid = (wu * cols as f32 + stagger).rem_euclid(cols as f32);
    let col = (x_grid.floor() as i32).rem_euclid(cols);
    let fx = x_grid - x_grid.floor();

    let block_height_var = hash01(col, row, seed ^ 0xd44);
    let block_hue = hash01(col, row, seed ^ 0xd55);

    let dx_edge = fx.min(1.0 - fx) * (rows as f32 / cols as f32);
    let dy_edge = fy.min(1.0 - fy);
    let edge_dist = dx_edge.min(dy_edge);

    let mortar_w = 0.055;
    let bevel_w = 0.14;
    let stone_mask = smoothstep(mortar_w, mortar_w + bevel_w, edge_dist);

    let rock_macro = fbm_periodic(u, v, scaled_freq(8, tile), scaled_freq(8, tile), 4, seed ^ 0xd66);
    let rock_fine = fbm_periodic(u, v, scaled_freq(24, tile), scaled_freq(24, tile), 3, seed ^ 0xd77);
    let fracture = smoothstep(
        0.82,
        0.95,
        ridged_fbm_periodic(u, v, scaled_freq(7, tile), scaled_freq(7, tile), 3, seed ^ 0xd88),
    );

    let block_h = (0.70
        + (block_height_var - 0.5) * 0.18
        + (rock_macro - 0.5) * 0.16
        + (rock_fine - 0.5) * 0.08
        - fracture * 0.16)
        .clamp(0.28, 0.99);
    let mortar_h = 0.09 + rock_fine * 0.08;
    let height = lerp(mortar_h, block_h, stone_mask).clamp(0.05, 0.99);

    // Rugged warm grey-tan medieval fortress fieldstone (~[0.48, 0.45, 0.41] sRGB)
    let cool_granite = srgb3_to_linear([0.41, 0.42, 0.43]);
    let warm_fieldstone = srgb3_to_linear([0.50, 0.46, 0.40]);
    let buff_sandstone = srgb3_to_linear([0.57, 0.51, 0.42]);
    let dark_mortar = srgb3_to_linear([0.21, 0.19, 0.17]);

    let base_stone = if block_hue < 0.5 {
        lerp3(cool_granite, warm_fieldstone, block_hue * 2.0)
    } else {
        lerp3(warm_fieldstone, buff_sandstone, (block_hue - 0.5) * 2.0)
    };
    let surface_mod = 0.80 + 0.34 * rock_macro + 0.12 * (rock_fine - 0.5);
    let mut stone_col = [
        base_stone[0] * surface_mod,
        base_stone[1] * surface_mod,
        base_stone[2] * surface_mod,
    ];
    stone_col = lerp3(stone_col, dark_mortar, fracture * 0.55);

    let moss_patch = smoothstep(0.62, 0.88, rock_macro) * (1.0 - smoothstep(0.05, 0.24, edge_dist));
    stone_col = lerp3(stone_col, srgb3_to_linear([0.26, 0.33, 0.18]), moss_patch * 0.36);

    let albedo = lerp3(dark_mortar, stone_col, stone_mask);
    let roughness = lerp(0.94, 0.78 + (1.0 - rock_macro) * 0.12 + fracture * 0.08, stone_mask)
        .clamp(0.78, 0.94);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - stone_mask) * 0.92 + fracture * 0.35).clamp(0.0, 1.0),
    }
}

fn sample_rough_bark(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    // Organic braided vertical bark ridge domain warp
    let warp_u = (fbm_periodic(u, v, scaled_freq(4, tile), scaled_freq(2, tile), 3, seed ^ 0xe11)
        - 0.5)
        * 0.095;
    let warp_v = (fbm_periodic(u, v, scaled_freq(4, tile), scaled_freq(3, tile), 2, seed ^ 0xe22)
        - 0.5)
        * 0.04;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    // Deep vertical bark furrows & rugged ridge plates
    let ridges = ridged_fbm_periodic(
        wu,
        wv,
        scaled_freq(10, tile),
        scaled_freq(2, tile),
        4,
        seed ^ 0xe33,
    );
    let plate_breaks = fbm_periodic(
        wu,
        wv,
        scaled_freq(20, tile),
        scaled_freq(8, tile),
        3,
        seed ^ 0xe44,
    );
    let fine_grit = fbm_periodic(
        u,
        v,
        scaled_freq(32, tile),
        scaled_freq(12, tile),
        2,
        seed ^ 0xe55,
    );

    let fissure_mask = smoothstep(0.24, 0.68, ridges);
    let height = (0.10 + fissure_mask * 0.64 + (plate_breaks - 0.5) * 0.22
        + (fine_grit - 0.5) * 0.08)
        .clamp(0.05, 0.97);

    // Deeply fissured dark-brown oak/ash bark (~[0.26, 0.19, 0.13] sRGB) + moss flecks
    let deep_fissure = srgb3_to_linear([0.12, 0.085, 0.058]);
    let oak_bark = srgb3_to_linear([0.27, 0.195, 0.132]);
    let weathered_crest = srgb3_to_linear([0.37, 0.295, 0.215]);
    let bark_moss = srgb3_to_linear([0.19, 0.30, 0.13]);

    let bark_plate = lerp3(oak_bark, weathered_crest, smoothstep(0.45, 0.88, plate_breaks) * 0.65);
    let mut albedo = lerp3(deep_fissure, bark_plate, fissure_mask);

    let moss_noise = fbm_periodic(u, v, scaled_freq(5, tile), scaled_freq(4, tile), 3, seed ^ 0xe66);
    let moss = smoothstep(0.62, 0.86, moss_noise) * (1.0 - fissure_mask * 0.65);
    albedo = lerp3(albedo, bark_moss, moss * 0.52);

    let roughness = (0.86 + (1.0 - fissure_mask) * 0.08 + (1.0 - plate_breaks) * 0.04)
        .clamp(0.85, 0.96);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: ((1.0 - fissure_mask) * 0.85).clamp(0.0, 1.0),
    }
}

fn sample_leaf_canopy_emerald(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let warp_u = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0xf11)
        - 0.5)
        * 0.045;
    let warp_v = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0xf22)
        - 0.5)
        * 0.045;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    // Multi-scale overlapping broadleaf clusters for rich painterly normal relief
    let (f1_macro, _f2a, edge_a, hash_a) = worley_periodic(
        wu,
        wv,
        scaled_freq(8, tile),
        scaled_freq(8, tile),
        0.86,
        seed ^ 0xf33,
    );
    let (f1_leaf, _f2b, edge_b, hash_b) = worley_periodic(
        wu,
        wv,
        scaled_freq(16, tile),
        scaled_freq(16, tile),
        0.88,
        seed ^ 0xf44,
    );
    let leaf_detail = fbm_periodic(
        u,
        v,
        scaled_freq(28, tile),
        scaled_freq(28, tile),
        3,
        seed ^ 0xf55,
    );
    let dapple_sun = fbm_periodic(
        u,
        v,
        scaled_freq(4, tile),
        scaled_freq(4, tile),
        3,
        seed ^ 0xf66,
    );

    let dome_macro = (1.0 - (f1_macro * 1.15).clamp(0.0, 1.0)).powf(0.68);
    let dome_leaf = (1.0 - (f1_leaf * 1.15).clamp(0.0, 1.0)).powf(0.62);
    let pocket = (1.0 - smoothstep(0.02, 0.22, edge_a)) * 0.45
        + (1.0 - smoothstep(0.02, 0.20, edge_b)) * 0.55;

    let height = (0.14 + dome_macro * 0.42 + dome_leaf * 0.38 + (leaf_detail - 0.5) * 0.12
        - pocket * 0.16)
        .clamp(0.04, 0.99);

    // Deep forest green (~[0.14, 0.36, 0.12] sRGB) + sunlit olive-lime ([0.28, 0.50, 0.16] sRGB)
    let shadow_pocket = srgb3_to_linear([0.055, 0.15, 0.048]);
    let deep_forest = srgb3_to_linear([0.14, 0.36, 0.12]);
    let sunlit_olive = srgb3_to_linear([0.28, 0.50, 0.16]);
    let crown_tip = srgb3_to_linear([0.38, 0.58, 0.19]);

    let sun_factor = (0.35 * dapple_sun + 0.35 * hash_a + 0.30 * hash_b).clamp(0.0, 1.0);
    let leaf_base = lerp3(deep_forest, sunlit_olive, smoothstep(0.28, 0.78, sun_factor));
    let leaf_lit = lerp3(leaf_base, crown_tip, smoothstep(0.68, 0.96, dome_leaf * sun_factor) * 0.65);
    let albedo = lerp3(shadow_pocket, leaf_lit, smoothstep(0.18, 0.62, height));

    let roughness = (0.87 - dome_leaf * 0.13 + pocket * 0.06).clamp(0.72, 0.88);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: (pocket * 0.72 + (1.0 - dome_macro) * 0.25).clamp(0.0, 1.0),
    }
}

fn sample_leaf_canopy_autumn(u: f32, v: f32, tile: f32, seed: u32) -> SurfaceSample {
    let warp_u = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0x1011)
        - 0.5)
        * 0.045;
    let warp_v = (fbm_periodic(u, v, scaled_freq(6, tile), scaled_freq(6, tile), 2, seed ^ 0x1022)
        - 0.5)
        * 0.045;
    let wu = (u + warp_u).rem_euclid(1.0);
    let wv = (v + warp_v).rem_euclid(1.0);

    let (f1_macro, _f2a, edge_a, hash_a) = worley_periodic(
        wu,
        wv,
        scaled_freq(8, tile),
        scaled_freq(8, tile),
        0.86,
        seed ^ 0x1033,
    );
    let (f1_leaf, _f2b, edge_b, hash_b) = worley_periodic(
        wu,
        wv,
        scaled_freq(16, tile),
        scaled_freq(16, tile),
        0.88,
        seed ^ 0x1044,
    );
    let leaf_detail = fbm_periodic(
        u,
        v,
        scaled_freq(28, tile),
        scaled_freq(28, tile),
        3,
        seed ^ 0x1055,
    );
    let color_zone = fbm_periodic(
        u,
        v,
        scaled_freq(4, tile),
        scaled_freq(4, tile),
        3,
        seed ^ 0x1066,
    );

    let dome_macro = (1.0 - (f1_macro * 1.15).clamp(0.0, 1.0)).powf(0.68);
    let dome_leaf = (1.0 - (f1_leaf * 1.15).clamp(0.0, 1.0)).powf(0.62);
    let pocket = (1.0 - smoothstep(0.02, 0.22, edge_a)) * 0.45
        + (1.0 - smoothstep(0.02, 0.20, edge_b)) * 0.55;

    let height = (0.14 + dome_macro * 0.42 + dome_leaf * 0.38 + (leaf_detail - 0.5) * 0.12
        - pocket * 0.16)
        .clamp(0.04, 0.99);

    // Blazing autumn maple/oak: crimson, burnt orange, radiant amber-gold, deep shadow pockets
    let shadow_pocket = srgb3_to_linear([0.16, 0.038, 0.022]);
    let crimson = srgb3_to_linear([0.58, 0.10, 0.05]);
    let burnt_orange = srgb3_to_linear([0.74, 0.24, 0.06]);
    let amber_gold = srgb3_to_linear([0.86, 0.48, 0.08]);

    let palette_t = (0.42 * color_zone + 0.34 * hash_a + 0.24 * hash_b).clamp(0.0, 1.0);
    let leaf_col = if palette_t < 0.48 {
        lerp3(crimson, burnt_orange, palette_t / 0.48)
    } else {
        lerp3(burnt_orange, amber_gold, (palette_t - 0.48) / 0.52)
    };
    let albedo = lerp3(shadow_pocket, leaf_col, smoothstep(0.18, 0.62, height));

    let roughness = (0.87 - dome_leaf * 0.13 + pocket * 0.06).clamp(0.72, 0.88);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic: 0.0,
        emissive: [0.0; 3],
        cavity_bias: (pocket * 0.72 + (1.0 - dome_macro) * 0.25).clamp(0.0, 1.0),
    }
}

fn sample_warm_window_glow(
    u: f32,
    v: f32,
    tile: f32,
    seed: u32,
    emissive_tint: Option<[f32; 3]>,
) -> SurfaceSample {
    let grid_n = scaled_freq(2, tile) as f32;
    let ru = (u * grid_n).rem_euclid(1.0);
    let rv = (v * grid_n).rem_euclid(1.0);

    // Primary timber/iron mullion frame centered cleanly on cell boundaries (seamless across edges!)
    let du = ru.min(1.0 - ru);
    let dv = rv.min(1.0 - rv);
    let frame_dist = du.min(dv);
    let primary_bar = 1.0 - smoothstep(0.048, 0.072, frame_dist);

    // Medieval diamond dark-lead lattice cames inside every window pane
    let diag1 = ((ru + rv) * 2.0).rem_euclid(1.0);
    let diag2 = ((ru - rv) * 2.0).rem_euclid(1.0);
    let lead_dist = diag1.min(1.0 - diag1).min(diag2.min(1.0 - diag2));
    let lead_bar = 1.0 - smoothstep(0.038, 0.068, lead_dist);

    let mullion_mask = primary_bar.max(lead_bar * 0.92).clamp(0.0, 1.0);
    let glass_mask = (1.0 - mullion_mask).clamp(0.0, 1.0);

    // Gentle hand-blown crown glass ripple & cozy hearth glow variation
    let glass_ripple = fbm_periodic(
        u,
        v,
        scaled_freq(8, tile),
        scaled_freq(8, tile),
        3,
        seed ^ 0x1111,
    );
    let candle_flicker = fbm_periodic(
        u,
        v,
        scaled_freq(4, tile),
        scaled_freq(4, tile),
        2,
        seed ^ 0x1122,
    );

    let height = (0.26 + glass_ripple * 0.08 + lead_bar * 0.34 + primary_bar * 0.56).clamp(0.15, 0.96);

    let dark_frame = srgb3_to_linear([0.11, 0.085, 0.070]);
    let amber_glass = srgb3_to_linear([0.78, 0.54, 0.22]);
    let deep_amber = srgb3_to_linear([0.52, 0.31, 0.11]);
    let pane_vignette = smoothstep(0.05, 0.24, frame_dist) * smoothstep(0.04, 0.20, lead_dist);
    let glass_albedo = lerp3(deep_amber, amber_glass, 0.45 + 0.55 * pane_vignette);
    let albedo = lerp3(glass_albedo, dark_frame, mullion_mask);

    // Cozy warm lantern gold emissive strictly inside the glass panes (0.0 on mullions!)
    let glow_base = emissive_tint.unwrap_or([1.0, 0.66, 0.24]);
    let glow_core = if mullion_mask > 0.55 {
        0.0
    } else {
        glass_mask * glass_mask * (0.72 + 0.28 * candle_flicker) * (0.68 + 0.32 * pane_vignette)
    };
    let emissive = [
        glow_base[0] * glow_core,
        glow_base[1] * glow_core,
        glow_base[2] * glow_core,
    ];

    let roughness = lerp(0.22 + glass_ripple * 0.08, 0.80, mullion_mask).clamp(0.16, 0.88);
    let metallic = lerp(0.0, 0.18 * lead_bar, mullion_mask);

    SurfaceSample {
        height,
        albedo,
        roughness,
        metallic,
        emissive,
        cavity_bias: ((1.0 - pane_vignette) * glass_mask * 0.45).clamp(0.0, 1.0),
    }
}

/// Convert an explicit seamless height field (`[0, 1]`, row-major `size * size`) into a
/// tangent-space Sobel normal map (`[128, 128, 255]` = flat `+Z`).
fn height_to_sobel_normal(height: &[f32], size: u32, strength: f32) -> RgbaImage {
    let n = size as usize;
    let sample = |x: i32, y: i32| -> f32 {
        let wx = x.rem_euclid(size as i32) as usize;
        let wy = y.rem_euclid(size as i32) as usize;
        height[wy * n + wx]
    };

    let mut img = RgbaImage::new(size, size);
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            let tl = sample(x - 1, y - 1);
            let t = sample(x, y - 1);
            let tr = sample(x + 1, y - 1);
            let l = sample(x - 1, y);
            let r = sample(x + 1, y);
            let bl = sample(x - 1, y + 1);
            let b = sample(x, y + 1);
            let br = sample(x + 1, y + 1);

            let dx = (tr + 2.0 * r + br) - (tl + 2.0 * l + bl);
            let dy = (bl + 2.0 * b + br) - (tl + 2.0 * t + tr);

            let mut nx = -dx * strength;
            let mut ny = -dy * strength;
            let mut nz = 1.0_f32;
            let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
            nx *= inv_len;
            ny *= inv_len;
            nz = (nz * inv_len).max(0.05);

            // Re-normalize after nz floor to guarantee unit length
            let inv2 = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
            nx *= inv2;
            ny *= inv2;
            nz *= inv2;

            let rr = ((nx * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let gg = ((ny * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            let bb = ((nz * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
            img.put_pixel(x as u32, y as u32, Rgba([rr, gg, bb, 255]));
        }
    }
    img
}

/// Derive multi-ring cavity ambient occlusion solely from the explicit height field and
/// geometric crevice bias (zero shading baked from albedo brightness).
fn height_to_cavity_ao(height: &[f32], cavity_bias: &[f32], size: u32) -> Vec<u8> {
    let n = size as usize;
    let sample = |x: i32, y: i32| -> f32 {
        let wx = x.rem_euclid(size as i32) as usize;
        let wy = y.rem_euclid(size as i32) as usize;
        height[wy * n + wx]
    };
    let r2 = ((size as i32) / 64).clamp(2, 6);
    let mut out = vec![255u8; n * n];

    for y in 0..size as i32 {
        for x in 0..size as i32 {
            let idx = (y as usize) * n + (x as usize);
            let h0 = height[idx];

            // Ring 1 (immediate 4-neighbors) + Ring 2 (broader cavity bowl)
            let avg1 = 0.25
                * (sample(x - 1, y) + sample(x + 1, y) + sample(x, y - 1) + sample(x, y + 1));
            let avg2 = 0.25
                * (sample(x - r2, y)
                    + sample(x + r2, y)
                    + sample(x, y - r2)
                    + sample(x, y + r2));

            let local_depth = ((avg1 - h0).max(0.0) * 1.8 + (avg2 - h0).max(0.0) * 1.4).min(1.0);
            let macro_recess = (1.0 - h0).clamp(0.0, 1.0) * 0.22;
            let bias = cavity_bias[idx].clamp(0.0, 1.0) * 0.34;
            let ao = (1.0 - (local_depth * 0.55 + macro_recess + bias)).clamp(0.28, 1.0);
            out[idx] = linear_to_u8(ao);
        }
    }
    out
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)?;
    Ok(buf.into_inner())
}

/// Deterministically bake a full glTF 2.0 PBR texture set from a [`MatRecipe`].
///
/// Channel conventions:
/// - `albedo_png`: sRGB RGBA
/// - `normal_png`: linear tangent-space RGB (`[128, 128, 255]` = `+Z`), derived solely from
///   the explicit geometric height field via wrapping Sobel filter
/// - `metallic_roughness_png`: glTF 2.0 ORM layout (`R` = cavity AO, `G` = linear roughness,
///   `B` = linear metallic)
/// - `ao_png`: linear grayscale cavity AO (glTF reads `R` channel)
/// - `emissive_png`: optional sRGB emissive map (`Some` for `ObsidianRune`, `GlowingCoals`,
///   `WarmWindowGlow`, or when `emissive_tint` is explicitly specified)
pub fn bake_material(recipe: &MatRecipe) -> Result<PbrTextureSet> {
    if let Some(tint) = recipe.base_tint {
        ensure!(
            tint.iter().all(|v| v.is_finite() && *v >= 0.0),
            "base_tint must be finite and non-negative"
        );
    }
    if let Some(tint) = recipe.emissive_tint {
        ensure!(
            tint.iter().all(|v| v.is_finite() && *v >= 0.0),
            "emissive_tint must be finite and non-negative"
        );
    }
    if let Some(scale) = recipe.roughness_scale {
        ensure!(
            scale.is_finite() && scale >= 0.0,
            "roughness_scale must be finite and non-negative"
        );
    }
    if let Some(metal) = recipe.metallic_override {
        ensure!(
            metal.is_finite() && (0.0..=1.0).contains(&metal),
            "metallic_override must be finite within [0.0, 1.0]"
        );
    }
    if let Some(tile) = recipe.tile_scale {
        ensure!(
            tile.is_finite() && tile > 0.0,
            "tile_scale must be finite and positive"
        );
    }

    let size = recipe.size.clamp(MIN_TEXTURE_SIZE, MAX_TEXTURE_SIZE);
    let tile = recipe.tile_scale.unwrap_or(1.0).clamp(0.25, 16.0);
    let rough_scale = recipe.roughness_scale.unwrap_or(1.0);
    let base_tint = recipe.base_tint.unwrap_or([1.0, 1.0, 1.0]);
    let has_emissive = matches!(
        recipe.preset,
        MatPreset::ObsidianRune | MatPreset::GlowingCoals | MatPreset::WarmWindowGlow
    ) || recipe.emissive_tint.is_some();

    let count = (size as usize) * (size as usize);
    let mut height = vec![0.0_f32; count];
    let mut cavity_bias = vec![0.0_f32; count];
    let mut roughness_buf = vec![0u8; count];
    let mut metallic_buf = vec![0u8; count];
    let mut albedo_img = RgbaImage::new(size, size);
    let mut emissive_img = has_emissive.then(|| RgbaImage::new(size, size));

    let inv_size = 1.0 / size as f32;
    for y in 0..size {
        let v = (y as f32 + 0.5) * inv_size;
        for x in 0..size {
            let u = (x as f32 + 0.5) * inv_size;
            let mut s = match recipe.preset {
                MatPreset::DungeonFlagstone => sample_dungeon_flagstone(u, v, tile, recipe.seed),
                MatPreset::HammeredBronze => sample_hammered_bronze(u, v, tile, recipe.seed),
                MatPreset::ObsidianRune => {
                    sample_obsidian_rune(u, v, tile, recipe.seed, recipe.emissive_tint)
                }
                MatPreset::CharredOak => sample_charred_oak(u, v, tile, recipe.seed),
                MatPreset::GlowingCoals => {
                    sample_glowing_coals(u, v, tile, recipe.seed, recipe.emissive_tint)
                }
                MatPreset::WeatheredMarble => sample_weathered_marble(u, v, tile, recipe.seed),
                MatPreset::TudorPlaster => sample_tudor_plaster(u, v, tile, recipe.seed),
                MatPreset::DarkTimber => sample_dark_timber(u, v, tile, recipe.seed),
                MatPreset::ThatchRoof => sample_thatch_roof(u, v, tile, recipe.seed),
                MatPreset::SlateRoof => sample_slate_roof(u, v, tile, recipe.seed),
                MatPreset::FieldstoneWall => sample_fieldstone_wall(u, v, tile, recipe.seed),
                MatPreset::RoughBark => sample_rough_bark(u, v, tile, recipe.seed),
                MatPreset::LeafCanopyEmerald => sample_leaf_canopy_emerald(u, v, tile, recipe.seed),
                MatPreset::LeafCanopyAutumn => sample_leaf_canopy_autumn(u, v, tile, recipe.seed),
                MatPreset::WarmWindowGlow => {
                    sample_warm_window_glow(u, v, tile, recipe.seed, recipe.emissive_tint)
                }
            };

            // If a non-emissive preset explicitly requests an emissive_tint, illuminate crevices
            if !matches!(
                recipe.preset,
                MatPreset::ObsidianRune | MatPreset::GlowingCoals | MatPreset::WarmWindowGlow
            ) && let Some(tint) = recipe.emissive_tint
            {
                let mask = s.cavity_bias.clamp(0.0, 1.0);
                s.emissive = [tint[0] * mask, tint[1] * mask, tint[2] * mask];
            }

            let idx = (y as usize) * (size as usize) + (x as usize);
            height[idx] = s.height.clamp(0.0, 1.0);
            cavity_bias[idx] = s.cavity_bias.clamp(0.0, 1.0);

            let rough = (s.roughness * rough_scale).clamp(0.045, 1.0);
            let metal = recipe.metallic_override.unwrap_or(s.metallic).clamp(0.0, 1.0);
            roughness_buf[idx] = linear_to_u8(rough);
            metallic_buf[idx] = linear_to_u8(metal);

            albedo_img.put_pixel(
                x,
                y,
                Rgba([
                    linear_to_srgb_u8(s.albedo[0] * base_tint[0]),
                    linear_to_srgb_u8(s.albedo[1] * base_tint[1]),
                    linear_to_srgb_u8(s.albedo[2] * base_tint[2]),
                    255,
                ]),
            );

            if let Some(em_img) = &mut emissive_img {
                em_img.put_pixel(
                    x,
                    y,
                    Rgba([
                        linear_to_srgb_u8(s.emissive[0]),
                        linear_to_srgb_u8(s.emissive[1]),
                        linear_to_srgb_u8(s.emissive[2]),
                        255,
                    ]),
                );
            }
        }
    }

    // Normal strength scales modestly with resolution so physical relief stays consistent
    let preset_relief = match recipe.preset {
        MatPreset::DungeonFlagstone => 2.8,
        MatPreset::HammeredBronze => 2.1,
        MatPreset::ObsidianRune => 2.5,
        MatPreset::CharredOak => 2.6,
        MatPreset::GlowingCoals => 3.0,
        MatPreset::WeatheredMarble => 1.4,
        MatPreset::TudorPlaster => 1.5,
        MatPreset::DarkTimber => 2.6,
        MatPreset::ThatchRoof => 3.2,
        MatPreset::SlateRoof => 3.0,
        MatPreset::FieldstoneWall => 3.1,
        MatPreset::RoughBark => 3.2,
        MatPreset::LeafCanopyEmerald => 3.0,
        MatPreset::LeafCanopyAutumn => 3.0,
        MatPreset::WarmWindowGlow => 2.4,
    };
    let normal_strength = preset_relief * (size as f32 / 256.0).sqrt();
    let normal_img = height_to_sobel_normal(&height, size, normal_strength);
    let ao_vals = height_to_cavity_ao(&height, &cavity_bias, size);

    let mut ao_img = RgbaImage::new(size, size);
    let mut mr_img = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let idx = (y as usize) * (size as usize) + (x as usize);
            let ao = ao_vals[idx];
            ao_img.put_pixel(x, y, Rgba([ao, ao, ao, 255]));
            // glTF 2.0 Metallic-Roughness convention: G = roughness, B = metallic (R = AO)
            mr_img.put_pixel(x, y, Rgba([ao, roughness_buf[idx], metallic_buf[idx], 255]));
        }
    }

    let albedo_png = encode_png(&albedo_img)?;
    let normal_png = encode_png(&normal_img)?;
    let metallic_roughness_png = encode_png(&mr_img)?;
    let ao_png = encode_png(&ao_img)?;
    let emissive_png = match emissive_img {
        Some(img) => Some(encode_png(&img)?),
        None => None,
    };

    Ok(PbrTextureSet {
        albedo_png,
        normal_png,
        metallic_roughness_png,
        ao_png,
        emissive_png,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const ALL_PRESETS: [MatPreset; 15] = [
        MatPreset::DungeonFlagstone,
        MatPreset::HammeredBronze,
        MatPreset::ObsidianRune,
        MatPreset::CharredOak,
        MatPreset::GlowingCoals,
        MatPreset::WeatheredMarble,
        MatPreset::TudorPlaster,
        MatPreset::DarkTimber,
        MatPreset::ThatchRoof,
        MatPreset::SlateRoof,
        MatPreset::FieldstoneWall,
        MatPreset::RoughBark,
        MatPreset::LeafCanopyEmerald,
        MatPreset::LeafCanopyAutumn,
        MatPreset::WarmWindowGlow,
    ];

    #[test]
    fn all_presets_bake_deterministically_and_decode() {
        for (i, preset) in ALL_PRESETS.into_iter().enumerate() {
            let recipe = MatRecipe {
                preset,
                size: 64,
                seed: 42 + i as u32,
                base_tint: None,
                emissive_tint: None,
                roughness_scale: None,
                metallic_override: None,
                tile_scale: None,
            };
            let first = bake_material(&recipe).unwrap();
            let second = bake_material(&recipe).unwrap();
            assert_eq!(first, second, "preset {preset:?} must be deterministic");
            assert_eq!(first.size, 64);
            assert_eq!(
                Sha256::digest(&first.albedo_png),
                Sha256::digest(&second.albedo_png)
            );

            // Decode every PNG via model::image to verify engine compatibility
            for png in [
                &first.albedo_png,
                &first.normal_png,
                &first.metallic_roughness_png,
                &first.ao_png,
            ] {
                let img = crate::model::image(png).unwrap();
                assert_eq!((img.width, img.height), (64, 64));
            }
            if matches!(
                preset,
                MatPreset::ObsidianRune | MatPreset::GlowingCoals | MatPreset::WarmWindowGlow
            ) {
                let em = first
                    .emissive_png
                    .as_ref()
                    .expect("emissive preset must output emissive_png");
                let em_img = crate::model::image(em).unwrap();
                assert_eq!((em_img.width, em_img.height), (64, 64));
                assert!(
                    em_img
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|px| px[0] > 40 || px[1] > 40 || px[2] > 40),
                    "{preset:?} emissive map must have lit pixels"
                );
                assert!(
                    em_img
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|px| px[0] < 5 && px[1] < 5 && px[2] < 5),
                    "{preset:?} emissive map must have dark non-emissive regions"
                );
            } else {
                assert!(first.emissive_png.is_none());
            }
        }
    }

    #[test]
    fn normal_map_and_metallic_roughness_channels_match_gltf_spec() {
        // Flat height field produces exact tangent-space +Z [128, 128, 255]
        let flat = vec![0.5_f32; 16 * 16];
        let flat_n = height_to_sobel_normal(&flat, 16, 2.0);
        for px in flat_n.pixels() {
            assert_eq!(px.0, [128, 128, 255, 255]);
        }

        // HammeredBronze has high B (metallic) & moderate G (roughness)
        let bronze = bake_material(&MatRecipe {
            preset: MatPreset::HammeredBronze,
            size: 64,
            seed: 7,
            ..MatRecipe::new(MatPreset::HammeredBronze)
        })
        .unwrap();
        let bronze_n = crate::model::image(&bronze.normal_png).unwrap();
        for px in bronze_n.rgba.as_chunks::<4>().0 {
            assert!(px[2] >= 134, "tangent-space normal B must point +Z, got {}", px[2]);
        }
        let bronze_mr = crate::model::image(&bronze.metallic_roughness_png).unwrap();
        let avg_g: f32 = bronze_mr
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[1] as f32)
            .sum::<f32>()
            / (64.0 * 64.0);
        let avg_b: f32 = bronze_mr
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[2] as f32)
            .sum::<f32>()
            / (64.0 * 64.0);
        assert!(avg_b > 170.0, "bronze B (metallic) should be high, got {avg_b}");
        assert!(
            avg_g > 50.0 && avg_g < 150.0,
            "bronze G (roughness) should be moderate, got {avg_g}"
        );

        // DungeonFlagstone is dielectric (B == 0) and rough (high G)
        let stone = bake_material(&MatRecipe {
            preset: MatPreset::DungeonFlagstone,
            size: 64,
            seed: 9,
            ..MatRecipe::new(MatPreset::DungeonFlagstone)
        })
        .unwrap();
        let stone_mr = crate::model::image(&stone.metallic_roughness_png).unwrap();
        assert!(stone_mr.rgba.as_chunks::<4>().0.iter().all(|p| p[2] == 0));
        let stone_avg_g: f32 = stone_mr
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[1] as f32)
            .sum::<f32>()
            / (64.0 * 64.0);
        assert!(
            stone_avg_g > 180.0,
            "flagstone G (roughness) should be rough, got {stone_avg_g}"
        );
    }

    #[test]
    fn recipe_size_clamping_defaults_and_serde_roundtrip() {
        let json_str = r#"{"preset":"dungeon_flagstone"}"#;
        let parsed: MatRecipe = serde_json::from_str(json_str).unwrap();
        assert_eq!(parsed.size, 256);
        assert_eq!(parsed.preset, MatPreset::DungeonFlagstone);

        let pascal: MatRecipe = serde_json::from_str(r#"{"preset":"HammeredBronze","size":12}"#).unwrap();
        assert_eq!(pascal.preset, MatPreset::HammeredBronze);
        let baked_small = bake_material(&pascal).unwrap();
        assert_eq!(baked_small.size, 32);

        let baked_big = bake_material(&MatRecipe {
            size: 4096,
            ..MatRecipe::new(MatPreset::WeatheredMarble)
        })
        .unwrap();
        assert_eq!(baked_big.size, 1024);

        // Verify snake_case and CamelCase aliases for all 9 medieval village presets
        let medieval_cases = [
            (r#"{"preset":"tudor_plaster"}"#, r#"{"preset":"TudorPlaster"}"#, MatPreset::TudorPlaster),
            (r#"{"preset":"dark_timber"}"#, r#"{"preset":"DarkTimber"}"#, MatPreset::DarkTimber),
            (r#"{"preset":"thatch_roof"}"#, r#"{"preset":"ThatchRoof"}"#, MatPreset::ThatchRoof),
            (r#"{"preset":"slate_roof"}"#, r#"{"preset":"SlateRoof"}"#, MatPreset::SlateRoof),
            (r#"{"preset":"fieldstone_wall"}"#, r#"{"preset":"FieldstoneWall"}"#, MatPreset::FieldstoneWall),
            (r#"{"preset":"rough_bark"}"#, r#"{"preset":"RoughBark"}"#, MatPreset::RoughBark),
            (r#"{"preset":"leaf_canopy_emerald"}"#, r#"{"preset":"LeafCanopyEmerald"}"#, MatPreset::LeafCanopyEmerald),
            (r#"{"preset":"leaf_canopy_autumn"}"#, r#"{"preset":"LeafCanopyAutumn"}"#, MatPreset::LeafCanopyAutumn),
            (r#"{"preset":"warm_window_glow"}"#, r#"{"preset":"WarmWindowGlow"}"#, MatPreset::WarmWindowGlow),
        ];
        for (snake, camel, expected) in medieval_cases {
            let a: MatRecipe = serde_json::from_str(snake).unwrap();
            let b: MatRecipe = serde_json::from_str(camel).unwrap();
            assert_eq!(a.preset, expected);
            assert_eq!(b.preset, expected);
        }
    }

    #[test]
    fn baked_textures_tile_seamlessly_across_edges_for_all_presets() {
        let w = 128usize;
        for preset in ALL_PRESETS {
            let baked = bake_material(&MatRecipe {
                preset,
                size: w as u32,
                seed: 123,
                ..MatRecipe::new(preset)
            })
            .unwrap();
            let albedo = crate::model::image(&baked.albedo_png).unwrap();
            let px_luma = |x: usize, y: usize| -> f32 {
                let i = (y * w + x) * 4;
                0.299 * albedo.rgba[i] as f32
                    + 0.587 * albedo.rgba[i + 1] as f32
                    + 0.114 * albedo.rgba[i + 2] as f32
            };

            let mut h_seam = 0.0_f32;
            let mut h_inner = 0.0_f32;
            for y in 0..w {
                h_seam += (px_luma(0, y) - px_luma(w - 1, y)).abs();
                for x in 0..(w - 1) {
                    h_inner += (px_luma(x, y) - px_luma(x + 1, y)).abs();
                }
            }
            let h_seam_avg = h_seam / (w as f32);
            let h_inner_avg = h_inner / ((w * (w - 1)) as f32);

            let mut v_seam = 0.0_f32;
            let mut v_inner = 0.0_f32;
            for x in 0..w {
                v_seam += (px_luma(x, 0) - px_luma(x, w - 1)).abs();
                for y in 0..(w - 1) {
                    v_inner += (px_luma(x, y) - px_luma(x, y + 1)).abs();
                }
            }
            let v_seam_avg = v_seam / (w as f32);
            let v_inner_avg = v_inner / ((w * (w - 1)) as f32);

            assert!(
                h_seam_avg <= h_inner_avg * 2.2 + 2.0,
                "{preset:?} horizontal seam jump {h_seam_avg:.2} exceeds interior gradient {h_inner_avg:.2}"
            );
            assert!(
                v_seam_avg <= v_inner_avg * 2.2 + 2.0,
                "{preset:?} vertical seam jump {v_seam_avg:.2} exceeds interior gradient {v_inner_avg:.2}"
            );
        }
    }

    #[test]
    fn material_overrides_affect_metallic_roughness_and_emissive() {
        let recipe = MatRecipe {
            preset: MatPreset::DungeonFlagstone,
            size: 32,
            seed: 5,
            base_tint: Some([0.5, 0.5, 1.0]),
            emissive_tint: Some([0.2, 0.9, 0.4]),
            roughness_scale: Some(0.35),
            metallic_override: Some(0.75),
            tile_scale: Some(2.0),
        };
        let baked = bake_material(&recipe).unwrap();
        let mr = crate::model::image(&baked.metallic_roughness_png).unwrap();
        // Metallic override = 0.75 -> B channel ~191
        for px in mr.rgba.as_chunks::<4>().0 {
            assert!((px[2] as i32 - 191).abs() <= 1, "expected metallic ~191, got {}", px[2]);
        }
        // Emissive tint on non-emissive preset lights up cavities
        let em = baked.emissive_png.expect("explicit emissive_tint produces emissive_png");
        let em_img = crate::model::image(&em).unwrap();
        assert!(em_img.rgba.as_chunks::<4>().0.iter().any(|px| px[1] > 40));
    }
}
