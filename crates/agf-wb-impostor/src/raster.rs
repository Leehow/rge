//! Hemi-octahedral impostors baked from a LOD0 mesh (P-8).
//!
//! The bake is a deterministic CPU rasterisation (2x2 supersampled, alpha-tested like the GPU
//! foliage path) of the mesh from `frames x frames` view directions on the upper hemisphere,
//! laid out on a hemi-octahedral grid. Each frame is an orthographic view of the mesh's bounding
//! sphere (centre = bounds centre, radius = farthest vertex). Outputs:
//! - `albedo`: sRGB colour (material base, palette tint, per-cluster hue jitter and canopy
//!   occlusion baked in) with alpha = coverage;
//! - `normal_depth`: object-space normal (rgb, `n * 0.5 + 0.5`) and view depth in alpha
//!   (0 = front of the bounding sphere, 1 = back).
//!
//! Being CPU-only the bake does not depend on the GPU. `bake_key` hashes the mesh content and
//! the settings. The disk cache stays in `agf-assets`; this crate does not read or write files.
//! The renderer draws the atlas with `Material.impostor`.

use agf_geom::mesh::{Image, Material, Mesh, Part, Vertex};
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Bumped whenever the bake output for the same input changes.
pub const BAKE_VERSION: u32 = 2;
const MAGIC: &[u8; 8] = b"AGFIMP01";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpostorSettings {
    /// Frames per axis of the hemi-octahedral grid.
    pub frames: u32,
    /// Frame size in texels.
    pub frame_px: u32,
}
impl Default for ImpostorSettings {
    fn default() -> Self {
        Self { frames: 8, frame_px: 128 }
    }
}

#[derive(Clone, Debug)]
pub struct ImpostorAtlas {
    pub settings: ImpostorSettings,
    /// Bounding-sphere centre and radius in the mesh's metric space.
    pub center: [f32; 3],
    pub radius: f32,
    pub albedo: Arc<Image>,
    pub normal_depth: Arc<Image>,
}

/// Upper-hemisphere octahedral encoding: unit `d` (y >= 0) to `[-1, 1]^2`.
pub fn hemi_oct_encode(d: Vec3) -> Vec2 {
    let d = Vec3::new(d.x, d.y.max(0.0), d.z);
    let s = d.x.abs() + d.y + d.z.abs();
    let p = Vec2::new(d.x, d.z) / s.max(1e-6);
    Vec2::new(p.x + p.y, p.x - p.y)
}

/// Inverse of [`hemi_oct_encode`].
pub fn hemi_oct_decode(e: Vec2) -> Vec3 {
    let p = Vec2::new(e.x + e.y, e.x - e.y) * 0.5;
    let y = 1.0 - p.x.abs() - p.y.abs();
    Vec3::new(p.x, y, p.y).normalize()
}

/// View direction (from the tree toward the camera) of frame `(i, j)`.
pub fn frame_dir(frames: u32, i: u32, j: u32) -> Vec3 {
    let uv = Vec2::new((i as f32 + 0.5) / frames as f32, (j as f32 + 0.5) / frames as f32);
    hemi_oct_decode(uv * 2.0 - 1.0)
}

/// Billboard basis for a view direction `d` (shared with `impostor.wgsl`).
pub fn frame_basis(d: Vec3) -> (Vec3, Vec3) {
    let up_ref = if d.y.abs() < 0.999 { Vec3::Y } else { Vec3::Z };
    let right = up_ref.cross(d).normalize();
    (right, d.cross(right))
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Bilinear RGBA sample with wrap-around (UVs outside 0..1 repeat, like the material sampler).
fn sample(img: &Image, uv: Vec2) -> Vec4 {
    let u = uv.x - uv.x.floor();
    let v = uv.y - uv.y.floor();
    let x = u * img.width as f32 - 0.5;
    let y = v * img.height as f32 - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let w = img.width as i32;
    let h = img.height as i32;
    let px = |xx: i32, yy: i32| {
        let xx = xx.rem_euclid(w) as u32;
        let yy = yy.rem_euclid(h) as u32;
        let i = ((yy * img.width + xx) * 4) as usize;
        Vec4::new(img.rgba[i] as f32, img.rgba[i + 1] as f32, img.rgba[i + 2] as f32, img.rgba[i + 3] as f32) / 255.0
    };
    let (xi, yi) = (x0 as i32, y0 as i32);
    let top = px(xi, yi).lerp(px(xi + 1, yi), fx);
    let bot = px(xi, yi + 1).lerp(px(xi + 1, yi + 1), fx);
    top.lerp(bot, fy)
}

struct PreparedPart<'a> {
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uv: Vec<Vec2>,
    uv1: Vec<[f32; 2]>,
    indices: &'a [u32],
    material: &'a Material,
}

/// Per-cluster colour jitter, identical to the foliage vertex shader (`model.wgsl`).
pub fn hue_jitter(rgb: Vec3, code: u32) -> Vec3 {
    if code == 0 {
        return rgb;
    }
    let j = code as f32 / 32.0 - 1.0;
    rgb * (1.0 + 0.14 * j) * Vec3::new(1.0 + 0.05 * j, 1.0, 1.0 - 0.08 * j)
}

fn prepare(mesh: &Mesh) -> (Vec<PreparedPart<'_>>, Vec3, f32) {
    let lo = Vec3::from(mesh.bounds[0]);
    let ext = Vec3::from(mesh.bounds[1]) - lo;
    let safe = Vec3::select(ext.cmpgt(Vec3::splat(1e-6)), ext, Vec3::ONE);
    let center = lo + ext * 0.5;
    let mut radius: f32 = 1e-3;
    let parts: Vec<PreparedPart> = mesh
        .parts
        .iter()
        .filter(|p| !p.material.blend)
        .map(|p| {
            let pos: Vec<Vec3> = p.vertices.iter().map(|v| lo + Vec3::from(v.position) * ext).collect();
            for q in &pos {
                radius = radius.max(q.distance(center));
            }
            PreparedPart {
                nrm: p.vertices.iter().map(|v| (Vec3::from(v.normal) / safe).normalize_or(Vec3::Y)).collect(),
                uv: p.vertices.iter().map(|v| Vec2::from(v.uv)).collect(),
                uv1: p.vertices.iter().map(|v| v.uv1).collect(),
                pos,
                indices: &p.indices,
                material: &p.material,
            }
        })
        .collect();
    (parts, center, radius * 1.01)
}

/// Render one frame at `ss * px` and box-filter down to `px`. Returns `(albedo, normal_depth)`
/// rows of `px * px * 4` bytes.
fn render_frame(parts: &[PreparedPart], center: Vec3, radius: f32, d: Vec3, px: u32) -> (Vec<u8>, Vec<u8>) {
    const SS: u32 = 2;
    let n = px * SS;
    let (right, up) = frame_basis(d);
    let mut depth = vec![f32::INFINITY; (n * n) as usize];
    let mut color = vec![Vec3::ZERO; (n * n) as usize];
    let mut normal = vec![Vec3::ZERO; (n * n) as usize];
    let project = |q: Vec3| {
        let r = q - center;
        let x = (r.dot(right) / radius + 1.0) * 0.5 * n as f32;
        let y = (1.0 - r.dot(up) / radius) * 0.5 * n as f32;
        let z = 0.5 - r.dot(d) / (2.0 * radius);
        Vec3::new(x, y, z)
    };
    for part in parts {
        let m = part.material;
        let base = Vec4::from(m.base);
        let cutoff = if m.foliage { m.cutoff.max(0.0) } else { m.cutoff };
        let s: Vec<Vec3> = part.pos.iter().map(|q| project(*q)).collect();
        for tri in part.indices.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            let (pa, pb, pc) = (s[a], s[b], s[c]);
            let area = (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x);
            if area.abs() < 1e-9 {
                continue;
            }
            let front = area < 0.0;
            if !front && !m.double_sided {
                // Image y points down, so counter-clockwise model winding has negative area.
                continue;
            }
            let x0 = pa.x.min(pb.x).min(pc.x).floor().max(0.0) as i32;
            let x1 = pa.x.max(pb.x).max(pc.x).ceil().min(n as f32 - 1.0) as i32;
            let y0 = pa.y.min(pb.y).min(pc.y).floor().max(0.0) as i32;
            let y1 = pa.y.max(pb.y).max(pc.y).ceil().min(n as f32 - 1.0) as i32;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = ((pb.x - fx) * (pc.y - fy) - (pb.y - fy) * (pc.x - fx)) / area;
                    let w1 = ((pc.x - fx) * (pa.y - fy) - (pc.y - fy) * (pa.x - fx)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = pa.z * w0 + pb.z * w1 + pc.z * w2;
                    let i = (y as u32 * n + x as u32) as usize;
                    if z >= depth[i] {
                        continue;
                    }
                    let uv = part.uv[a] * w0 + part.uv[b] * w1 + part.uv[c] * w2;
                    let tex = match &m.texture {
                        Some(img) => sample(img, uv),
                        None => Vec4::ONE,
                    };
                    let alpha = tex.w * base.w;
                    if cutoff >= 0.0 && alpha < cutoff {
                        continue;
                    }
                    let mut rgb = Vec3::new(srgb_to_linear(tex.x), srgb_to_linear(tex.y), srgb_to_linear(tex.z)) * base.truncate();
                    let mut nn = (part.nrm[a] * w0 + part.nrm[b] * w1 + part.nrm[c] * w2).normalize_or(Vec3::Y);
                    if m.foliage {
                        let ao = part.uv1[a][0] * w0 + part.uv1[b][0] * w1 + part.uv1[c][0] * w2;
                        let packed = part.uv1[a][1];
                        let code = if packed >= 64.0 { (packed as u32) & 63 } else { 0 };
                        rgb = hue_jitter(rgb, code) * ao;
                    } else if !front {
                        nn = -nn;
                    }
                    depth[i] = z;
                    color[i] = rgb;
                    normal[i] = nn;
                }
            }
        }
    }
    let mut albedo = vec![0u8; (px * px * 4) as usize];
    let mut nd = vec![0u8; (px * px * 4) as usize];
    for y in 0..px {
        for x in 0..px {
            let (mut c, mut nn, mut z, mut cov) = (Vec3::ZERO, Vec3::ZERO, 0.0, 0.0);
            for sy in 0..SS {
                for sx in 0..SS {
                    let i = ((y * SS + sy) * n + x * SS + sx) as usize;
                    if depth[i].is_finite() {
                        c += color[i];
                        nn += normal[i];
                        z += depth[i];
                        cov += 1.0;
                    }
                }
            }
            let o = ((y * px + x) * 4) as usize;
            if cov > 0.0 {
                let c = c / cov;
                let nn = nn.normalize_or(Vec3::Y);
                albedo[o..o + 4].copy_from_slice(&[
                    (linear_to_srgb(c.x) * 255.0 + 0.5) as u8,
                    (linear_to_srgb(c.y) * 255.0 + 0.5) as u8,
                    (linear_to_srgb(c.z) * 255.0 + 0.5) as u8,
                    (cov / (SS * SS) as f32 * 255.0 + 0.5) as u8,
                ]);
                nd[o..o + 4].copy_from_slice(&[
                    ((nn.x * 0.5 + 0.5) * 255.0 + 0.5) as u8,
                    ((nn.y * 0.5 + 0.5) * 255.0 + 0.5) as u8,
                    ((nn.z * 0.5 + 0.5) * 255.0 + 0.5) as u8,
                    ((z / cov).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                ]);
            } else {
                // Empty texels: flat normal facing the viewer, far depth (filled by the bleed).
                let f = d * 0.5 + 0.5;
                nd[o..o + 4].copy_from_slice(&[(f.x * 255.0) as u8, (f.y * 255.0) as u8, (f.z * 255.0) as u8, 255]);
            }
        }
    }
    bleed(&mut albedo, &mut nd, px);
    (albedo, nd)
}

/// Copy colour and normal into transparent texels from covered neighbours (4 rings) so filtered
/// and mipped edges do not fringe dark.
fn bleed(albedo: &mut [u8], nd: &mut [u8], px: u32) {
    let mut filled: Vec<bool> = albedo.chunks(4).map(|p| p[3] > 0).collect();
    for _ in 0..4 {
        let prev = filled.clone();
        for y in 0..px as i32 {
            for x in 0..px as i32 {
                let i = (y as u32 * px + x as u32) as usize;
                if prev[i] {
                    continue;
                }
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= px as i32 || ny >= px as i32 {
                        continue;
                    }
                    let j = (ny as u32 * px + nx as u32) as usize;
                    if prev[j] {
                        albedo.copy_within(j * 4..j * 4 + 3, i * 4);
                        nd.copy_within(j * 4..j * 4 + 3, i * 4);
                        filled[i] = true;
                        break;
                    }
                }
            }
        }
    }
}

/// Atlas grid coordinates `(i, j)` and the frame's `(albedo, normal_depth)` buffers.
type RenderedFrame = ((u32, u32), (Vec<u8>, Vec<u8>));

/// Bake `mesh` (a normalised engine mesh in its metric `bounds`) into a hemi-octahedral atlas.
pub fn bake(mesh: &Mesh, s: &ImpostorSettings) -> ImpostorAtlas {
    let (parts, center, radius) = prepare(mesh);
    let k = s.frames.max(2);
    let px = s.frame_px.max(8);
    let size = k * px;
    let frames: Vec<(u32, u32)> = (0..k).flat_map(|j| (0..k).map(move |i| (i, j))).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let chunk = frames.len().div_ceil(threads);
    let rendered: Vec<RenderedFrame> = std::thread::scope(|scope| {
        let handles: Vec<_> = frames
            .chunks(chunk)
            .map(|list| {
                let parts = &parts;
                scope.spawn(move || {
                    list.iter().map(|&(i, j)| ((i, j), render_frame(parts, center, radius, frame_dir(k, i, j), px))).collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("impostor bake thread")).collect()
    });
    let mut rendered = rendered;
    rendered.sort_by_key(|((i, j), _)| (*j, *i));
    sky_occlusion(&mut rendered, center, radius, k, px);
    let mut albedo = vec![0u8; (size * size * 4) as usize];
    let mut nd = vec![0u8; (size * size * 4) as usize];
    for ((i, j), (a, n)) in rendered {
        for y in 0..px {
            let src = (y * px * 4) as usize..((y + 1) * px * 4) as usize;
            let dst = (((j * px + y) * size + i * px) * 4) as usize;
            albedo[dst..dst + (px * 4) as usize].copy_from_slice(&a[src.clone()]);
            nd[dst..dst + (px * 4) as usize].copy_from_slice(&n[src]);
        }
    }
    ImpostorAtlas {
        settings: ImpostorSettings { frames: k, frame_px: px },
        center: center.to_array(),
        radius,
        albedo: Arc::new(Image { width: size, height: size, rgba: albedo }),
        normal_depth: Arc::new(Image { width: size, height: size, rgba: nd }),
    }
}

/// A straight-down orthographic view of a mesh (the bake's rasteriser with view direction +Y),
/// used to stamp crowns into the forest canopy tiles (P-14). Image `x` runs along world `-X`,
/// image `y` along world `-Z`; texel `(u, v)` in `[0, 1]` sits at local
/// `X = (1 - 2u) r`, `Z = (1 - 2v) r` around the bounding-sphere centre.
#[derive(Clone, Debug)]
pub struct TopView {
    pub px: u32,
    /// Bounding-sphere centre (metric mesh space) and radius.
    pub center: [f32; 3],
    pub radius: f32,
    /// Bottom of the mesh bounds (the tree's ground level in mesh space).
    pub base_y: f32,
    /// sRGB colour, alpha = coverage (same encoding as the impostor atlas).
    pub albedo: Vec<u8>,
    /// Object-space normal (`n * 0.5 + 0.5`) and depth (0 = top of the sphere, 1 = bottom).
    pub normal_depth: Vec<u8>,
}

impl TopView {
    /// Height above the mesh base (m, unscaled) of a texel with stored depth byte `d`.
    pub fn height_at(&self, d: u8) -> f32 {
        self.center[1] - self.base_y + (0.5 - d as f32 / 255.0) * 2.0 * self.radius
    }
}

pub fn top_view(mesh: &Mesh, px: u32) -> TopView {
    let (parts, center, radius) = prepare(mesh);
    let (albedo, normal_depth) = render_frame(&parts, center, radius, Vec3::Y, px.max(8));
    TopView { px: px.max(8), center: center.to_array(), radius, base_y: mesh.bounds[0][1], albedo, normal_depth }
}

/// Darken each covered texel by its sky visibility, estimated from the bake's own depth maps:
/// the texel's surface point is projected into every frame (the upper hemisphere of view
/// directions) and counts as occluded there when it lies behind that frame's surface. This
/// stands in for the self-shadowing a mesh LOD gets from the shadow map inside its crown (the
/// impostor only casts and receives as a billboard); `AO_STRENGTH` keeps open faces at ~1.
fn sky_occlusion(frames: &mut [RenderedFrame], center: Vec3, radius: f32, k: u32, px: u32) {
    const AO_STRENGTH: f32 = 0.75;
    let dirs: Vec<(Vec3, Vec3, Vec3)> = frames
        .iter()
        .map(|((i, j), _)| {
            let d = frame_dir(k, *i, *j);
            let (r, u) = frame_basis(d);
            (d, r, u)
        })
        .collect();
    let depth = |f: usize, x: i32, y: i32| -> f32 {
        if x < 0 || y < 0 || x >= px as i32 || y >= px as i32 {
            return 1.0;
        }
        let o = ((y as u32 * px + x as u32) * 4) as usize;
        if frames[f].1.0[o + 3] == 0 { 1.0 } else { frames[f].1.1[o + 3] as f32 / 255.0 }
    };
    let eps = 4.0 / 255.0;
    let mut factors: Vec<Vec<f32>> = Vec::with_capacity(frames.len());
    for (f, (d, r, u)) in dirs.iter().enumerate() {
        let mut fac = vec![1.0f32; (px * px) as usize];
        for y in 0..px {
            for x in 0..px {
                let o = ((y * px + x) * 4) as usize;
                if frames[f].1.0[o + 3] == 0 {
                    continue;
                }
                let z = frames[f].1.1[o + 3] as f32 / 255.0;
                let sx = ((x as f32 + 0.5) / px as f32) * 2.0 - 1.0;
                let sy = 1.0 - ((y as f32 + 0.5) / px as f32) * 2.0;
                let q = center + (*r * sx + *u * sy) * radius + *d * (0.5 - z) * 2.0 * radius;
                let (mut vis, mut tot) = (0.0, 0.0);
                for (g, (dg, rg, ug)) in dirs.iter().enumerate() {
                    let w = dg.y.max(0.05);
                    let rel = q - center;
                    let gx = ((rel.dot(*rg) / radius + 1.0) * 0.5 * px as f32) as i32;
                    let gy = ((1.0 - rel.dot(*ug) / radius) * 0.5 * px as f32) as i32;
                    let gz = 0.5 - rel.dot(*dg) / (2.0 * radius);
                    tot += w;
                    if gz <= depth(g, gx, gy) + eps {
                        vis += w;
                    }
                }
                fac[(y * px + x) as usize] = 1.0 - AO_STRENGTH * (1.0 - vis / tot.max(1e-6));
            }
        }
        factors.push(fac);
    }
    for (f, fac) in factors.into_iter().enumerate() {
        let a = &mut frames[f].1.0;
        for (t, m) in fac.into_iter().enumerate() {
            if m < 1.0 {
                for c in 0..3 {
                    let v = srgb_to_linear(a[t * 4 + c] as f32 / 255.0) * m;
                    a[t * 4 + c] = (linear_to_srgb(v) * 255.0 + 0.5) as u8;
                }
            }
        }
    }
}

/// Content hash of everything the bake reads.
pub fn bake_key(mesh: &Mesh, s: &ImpostorSettings) -> String {
    let mut h = Sha256::new();
    h.update(BAKE_VERSION.to_le_bytes());
    h.update(s.frames.to_le_bytes());
    h.update(s.frame_px.to_le_bytes());
    for b in mesh.bounds.iter().flatten() {
        h.update(b.to_le_bytes());
    }
    let mut seen: Vec<*const Image> = Vec::new();
    for p in &mesh.parts {
        let m = &p.material;
        for f in m.base.iter().chain([m.cutoff].iter()) {
            h.update(f.to_le_bytes());
        }
        h.update([u8::from(m.foliage), u8::from(m.double_sided), u8::from(m.blend)]);
        if let Some(img) = &m.texture {
            h.update(img.width.to_le_bytes());
            h.update(img.height.to_le_bytes());
            // Textures are shared between parts; hash each pixel buffer once.
            if !seen.contains(&Arc::as_ptr(img)) {
                seen.push(Arc::as_ptr(img));
                h.update(&img.rgba);
            }
        }
        h.update((p.vertices.len() as u64).to_le_bytes());
        for v in &p.vertices {
            for f in v.position.iter().chain(&v.normal).chain(&v.uv).chain(&v.uv1) {
                h.update(f.to_le_bytes());
            }
        }
        for i in &p.indices {
            h.update(i.to_le_bytes());
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn encode_atlas(a: &ImpostorAtlas) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + a.albedo.rgba.len() * 2);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&BAKE_VERSION.to_le_bytes());
    b.extend_from_slice(&a.settings.frames.to_le_bytes());
    b.extend_from_slice(&a.settings.frame_px.to_le_bytes());
    for f in a.center.iter().chain([a.radius].iter()) {
        b.extend_from_slice(&f.to_le_bytes());
    }
    b.extend_from_slice(&a.albedo.width.to_le_bytes());
    b.extend_from_slice(&a.albedo.rgba);
    b.extend_from_slice(&a.normal_depth.rgba);
    b
}

pub fn decode_atlas(b: &[u8], s: &ImpostorSettings) -> Option<ImpostorAtlas> {
    let u32_at = |o: usize| b.get(o..o + 4).map(|c| u32::from_le_bytes(c.try_into().unwrap()));
    let f32_at = |o: usize| b.get(o..o + 4).map(|c| f32::from_le_bytes(c.try_into().unwrap()));
    if b.get(..8)? != MAGIC || u32_at(8)? != BAKE_VERSION || u32_at(12)? != s.frames || u32_at(16)? != s.frame_px {
        return None;
    }
    let center = [f32_at(20)?, f32_at(24)?, f32_at(28)?];
    let radius = f32_at(32)?;
    let size = u32_at(36)?;
    let n = (size * size * 4) as usize;
    if size != s.frames * s.frame_px || b.len() != 40 + 2 * n {
        return None;
    }
    Some(ImpostorAtlas {
        settings: *s,
        center,
        radius,
        albedo: Arc::new(Image { width: size, height: size, rgba: b[40..40 + n].to_vec() }),
        normal_depth: Arc::new(Image { width: size, height: size, rgba: b[40 + n..].to_vec() }),
    })
}

/// The impostor as a drawable mesh: one camera-facing quad (expanded in the vertex shader) whose
/// bounds equal `bounds` (the LOD0 bounds, so culling and placement match the mesh LODs).
/// `uv1.x` carries the bounding-sphere radius over the bounds' Y extent.
pub fn impostor_mesh(a: &ImpostorAtlas, bounds: [[f32; 3]; 2]) -> Result<Mesh> {
    let lo = Vec3::from(bounds[0]);
    let ext = Vec3::from(bounds[1]) - lo;
    ensure!(ext.min_element() > 1e-4, "impostor bounds are degenerate");
    let c = (Vec3::from(a.center) - lo) / ext;
    let vertices = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
        .iter()
        .map(|uv| Vertex {
            position: c.to_array(),
            normal: [0., 1., 0.],
            uv: *uv,
            tangent: [1., 0., 0., 1.],
            uv1: [a.radius / ext.y, 0.],
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        })
        .collect();
    Ok(Mesh {
        rig: None,
        parts: vec![Part {
            weather_masks: None,
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            material: Material {
                texture: Some(Arc::clone(&a.albedo)),
                maps: [Some(Arc::clone(&a.normal_depth)), None, None, None],
                base: [1.0; 4],
                cutoff: 0.45,
                double_sided: true,
                foliage: true,
                metallic: 0.0,
                roughness: 0.8,
                impostor: a.settings.frames,
                ..Default::default()
            },
        }],
        bounds,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hemi_octahedral_round_trip() {
        for j in 0..8 {
            for i in 0..8 {
                let d = frame_dir(8, i, j);
                assert!(d.y >= -1e-6 && (d.length() - 1.0).abs() < 1e-5);
                let e = (hemi_oct_encode(d) + 1.0) * 0.5 * 8.0;
                assert!((e.x - (i as f32 + 0.5)).abs() < 1e-3 && (e.y - (j as f32 + 0.5)).abs() < 1e-3, "{i},{j} -> {e}");
            }
        }
        let (r, u) = frame_basis(Vec3::new(0.3, 0.5, -0.8).normalize());
        assert!(r.dot(u).abs() < 1e-5 && r.y.abs() < 1e-5);
    }
}
