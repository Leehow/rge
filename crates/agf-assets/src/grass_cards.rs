//! Grass and weed tufts built from scanned blade atlases (content side).
//!
//! A tuft card is composited from individual scanned blades / seed stalks (ambientCG
//! `Foliage006` strands, `Foliage002` seed heads): each stamp takes one atlas cell, scales it and
//! leans it from the card's bottom edge, carrying colour, opacity (alpha) and the atlas normal
//! (rotated with the stamp). The tuft mesh is three crossed vertical cards with their bases on
//! the ground, drawn as foliage (alpha-tested, double-sided, wind, transmission); `uv1.x` holds a
//! base-to-tip occlusion ramp the foliage shader reads.
use crate::tree_gen::{Rng, sample_bilinear};
use agf_core::mesh::{Image, Material, Mesh, Part, Vertex};
use glam::{Vec2, Vec3};
use std::sync::Arc;

/// Atlas cells holding one blade each, `[u0, v0, u1, v1]` with the blade base at `v1`.
pub const STRAND_CELLS: [[f32; 4]; 7] = [
    [0.06, 0.05, 0.12, 0.96],
    [0.20, 0.0, 0.25, 0.44],
    [0.37, 0.01, 0.42, 0.45],
    [0.52, 0.02, 0.56, 0.46],
    [0.21, 0.48, 0.27, 0.99],
    [0.38, 0.50, 0.42, 0.98],
    [0.50, 0.51, 0.56, 0.98],
];
/// Seed-head stalks in the weeds atlas.
pub const STALK_CELLS: [[f32; 4]; 4] = [
    [0.07, 0.12, 0.21, 0.98],
    [0.37, 0.09, 0.47, 0.97],
    [0.58, 0.11, 0.73, 0.95],
    [0.82, 0.07, 0.92, 0.95],
];

/// A scanned atlas: colour with opacity in alpha, optional tangent-space normal (OpenGL).
pub struct Atlas<'a> {
    pub albedo: &'a Image,
    pub normal: Option<&'a Image>,
    pub cells: &'a [[f32; 4]],
}

/// Composited card maps.
pub struct CardMaps {
    pub albedo: Image,
    pub normal: Image,
}

/// Composite a `size`x`size` tuft card: `blades` stamps from `blade_atlas`, then `stalks`
/// from `stalk_atlas`, all rooted along the bottom edge and leaning up to `lean` radians.
pub fn tuft_card(
    blade_atlas: &Atlas,
    stalk_atlas: Option<&Atlas>,
    size: u32,
    blades: u32,
    stalks: u32,
    lean: f32,
    seed: u64,
) -> CardMaps {
    let n = (size * size) as usize;
    let mut albedo = vec![0u8; n * 4];
    let mut normal: Vec<u8> = [128u8, 128, 255, 255].repeat(n);
    let mut rng = Rng::new(seed);
    let s = size as f32;
    let jobs: Vec<(&Atlas, f32)> = (0..blades)
        .map(|_| (blade_atlas, 1.0))
        .chain(stalk_atlas.into_iter().flat_map(|a| (0..stalks).map(move |_| (a, 1.05))))
        .collect();
    for (atlas, tall) in jobs {
        let cell = atlas.cells[(rng.next() % atlas.cells.len() as u64) as usize];
        let (aw, ah) = (atlas.albedo.width as f32, atlas.albedo.height as f32);
        let cw = (cell[2] - cell[0]) * aw;
        let ch = (cell[3] - cell[1]) * ah;
        let height = s * tall * rng.range(0.55, 0.98);
        let width = height * cw / ch;
        let a = rng.range(-lean, lean);
        let base = Vec2::new(s * 0.5 + rng.range(-0.22, 0.22) * s, s - 1.0);
        let up = Vec2::new(a.sin(), -a.cos());
        let right = Vec2::new(a.cos(), a.sin());
        let shade = rng.range(0.8, 1.1);
        let tip = base + up * height;
        let reach = width * 0.5 + 2.0;
        let (x0, x1) = (base.x.min(tip.x) - reach, base.x.max(tip.x) + reach);
        let (y0, y1) = (tip.y.min(base.y) - reach, base.y.max(tip.y) + reach);
        for y in (y0.max(0.0) as u32)..=(y1.min(s - 1.0) as u32) {
            for x in (x0.max(0.0) as u32)..=(x1.min(s - 1.0) as u32) {
                let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - base;
                let along = d.dot(up) / height;
                let across = d.dot(right) / width;
                if !(0.0..=1.0).contains(&along) || across.abs() > 0.5 {
                    continue;
                }
                let sx = (cell[0] + (across + 0.5) * (cell[2] - cell[0])) * aw;
                let sy = (cell[3] - along * (cell[3] - cell[1])) * ah;
                let c = sample_bilinear(atlas.albedo, sx, sy);
                let alpha = c[3] / 255.0;
                if alpha < 0.03 {
                    continue;
                }
                let o = ((y * size + x) * 4) as usize;
                for k in 0..3 {
                    let v = (c[k] * shade).min(255.0);
                    albedo[o + k] = (v * alpha + albedo[o + k] as f32 * (1.0 - alpha)) as u8;
                }
                albedo[o + 3] = albedo[o + 3].max((alpha * 255.0) as u8);
                if let Some(nm) = atlas.normal {
                    let t = sample_bilinear(nm, sx * nm.width as f32 / aw, sy * nm.height as f32 / ah);
                    let v = Vec2::new(t[0] / 127.5 - 1.0, t[1] / 127.5 - 1.0);
                    // The stamp turns the texture by `a` in the card plane; turn its normal with it.
                    let r = Vec2::new(v.x * a.cos() + v.y * a.sin(), -v.x * a.sin() + v.y * a.cos());
                    let enc = [r.x, r.y].map(|c| ((c + 1.0) * 127.5).clamp(0.0, 255.0));
                    for (k, e) in enc.into_iter().enumerate() {
                        normal[o + k] = (e * alpha + normal[o + k] as f32 * (1.0 - alpha)) as u8;
                    }
                    normal[o + 2] = (t[2] * alpha + normal[o + 2] as f32 * (1.0 - alpha)) as u8;
                }
            }
        }
    }
    bleed(&mut albedo, size);
    CardMaps { albedo: Image { width: size, height: size, rgba: albedo }, normal: Image { width: size, height: size, rgba: normal } }
}

/// Spread colour into fully transparent texels (a few passes) so filtered and mipmapped edges
/// do not pick up black.
pub fn bleed(rgba: &mut [u8], size: u32) {
    for _ in 0..6 {
        let src = rgba.to_vec();
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let o = ((y * size + x) * 4) as usize;
                if src[o + 3] > 0 || src[o..o + 3] != [0, 0, 0] {
                    continue;
                }
                for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                    let q = (((y as i32 + dy) as u32 * size + (x as i32 + dx) as u32) * 4) as usize;
                    if src[q..q + 3] != [0, 0, 0] {
                        rgba[o..o + 3].copy_from_slice(&src[q..q + 3]);
                        break;
                    }
                }
            }
        }
    }
}

/// Foliage material for a tuft card.
pub fn tuft_material(maps: &CardMaps, tint: [f32; 3]) -> Material {
    Material {
        texture: Some(Arc::new(Image { width: maps.albedo.width, height: maps.albedo.height, rgba: maps.albedo.rgba.clone() })),
        maps: [Some(Arc::new(Image { width: maps.normal.width, height: maps.normal.height, rgba: maps.normal.rgba.clone() })), None, None, None],
        base: [tint[0], tint[1], tint[2], 1.0],
        cutoff: 0.4,
        double_sided: true,
        foliage: true,
        wind_sway: agf_core::mesh::WindSway::GrassCard,
        metallic: 0.0,
        roughness: 0.62,
        ..Default::default()
    }
}

/// Three crossed vertical cards (`width_m` x `height_m`), bases on the ground at the origin,
/// leaning slightly outward. Returned in the engine's normalised mesh layout.
pub fn tuft_mesh(material: Material, width_m: f32, height_m: f32, seed: u64) -> Mesh {
    let mut rng = Rng::new(seed ^ 0x7f4a_7c15);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let phase = rng.range(0.0, std::f32::consts::PI);
    for k in 0..3 {
        let yaw = phase + k as f32 * std::f32::consts::PI / 3.0 + rng.range(-0.2, 0.2);
        let across = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let face = Vec3::new(-yaw.sin(), 0.0, yaw.cos());
        let lean = face * rng.range(-0.18, 0.18) * height_m;
        let w = width_m * rng.range(0.85, 1.1) * 0.5;
        let corners = [
            (-across * w, Vec2::new(0.0, 1.0), 0.45),
            (across * w, Vec2::new(1.0, 1.0), 0.45),
            (across * w + Vec3::Y * height_m + lean, Vec2::new(1.0, 0.0), 1.0),
            (-across * w + Vec3::Y * height_m + lean, Vec2::new(0.0, 0.0), 1.0),
        ];
        let base = vertices.len() as u32;
        // Shade as a soft volume: normals lean up so cards do not go black edge-on.
        let n = (face * 0.55 + Vec3::Y * 0.8).normalize();
        for (p, uv, ao) in corners {
            vertices.push(Vertex {
                position: p.to_array(),
                normal: n.to_array(),
                uv: uv.to_array(),
                tangent: across.extend(1.0).to_array(),
                uv1: [ao, 0.0],
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    crate::tree_gen::normalise_parts(vec![Part { weather_masks: None, vertices, indices, material }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atlas_image() -> Image {
        // One opaque vertical blade per cell column on a transparent background.
        let size = 64u32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        for y in 0..size {
            for x in 0..size {
                let o = ((y * size + x) * 4) as usize;
                if x % 16 > 5 && x % 16 < 10 {
                    rgba[o..o + 4].copy_from_slice(&[60, 140, 40, 255]);
                }
            }
        }
        Image { width: size, height: size, rgba }
    }

    #[test]
    fn tuft_card_has_cutout_coverage_rooted_at_the_bottom_and_a_normal_map() {
        let img = atlas_image();
        let nm = Image { width: 64, height: 64, rgba: [200u8, 128, 220, 255].repeat(64 * 64) };
        let cells = [[0.0, 0.0, 0.25, 1.0], [0.25, 0.0, 0.5, 1.0]];
        let atlas = Atlas { albedo: &img, normal: Some(&nm), cells: &cells };
        let card = tuft_card(&atlas, None, 128, 24, 0, 0.4, 5);
        let alpha = |x: u32, y: u32| card.albedo.rgba[((y * 128 + x) * 4 + 3) as usize];
        let row = |y: u32| (0..128).filter(|x| alpha(*x, y) > 128).count();
        assert!(row(120) > row(20), "denser at the root: {} vs {}", row(120), row(20));
        let covered = card.albedo.rgba.chunks(4).filter(|p| p[3] > 128).count() as f32 / (128.0 * 128.0);
        assert!((0.08..0.85).contains(&covered), "{covered}");
        assert!(card.albedo.rgba.chunks(4).any(|p| p[3] == 0));
        // Blade texels carry the (rotated) atlas normal; empty texels stay flat.
        assert!(card.normal.rgba.chunks(4).any(|p| p[0] > 150));
        assert_eq!(&card.normal.rgba[0..3], &[128, 128, 255]);
    }

    #[test]
    fn tuft_mesh_is_three_grounded_foliage_cards() {
        let img = atlas_image();
        let cells = [[0.0, 0.0, 0.25, 1.0]];
        let card = tuft_card(&Atlas { albedo: &img, normal: None, cells: &cells }, None, 64, 8, 0, 0.3, 1);
        let mesh = tuft_mesh(tuft_material(&card, [1.0; 3]), 0.6, 0.5, 3);
        assert_eq!(mesh.parts[0].indices.len(), 18);
        assert!(mesh.bounds[0][1].abs() < 1e-6 && (mesh.bounds[1][1] - 0.5).abs() < 1e-4);
        let m = &mesh.parts[0].material;
        assert!(m.foliage && m.double_sided && m.cutoff > 0.0 && m.maps[0].is_some());
    }
}
