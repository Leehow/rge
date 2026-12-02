//! CPU proxy of the id/depth pass for the composition lint (docs/08 §8.3k).
//!
//! Rasterises every placed shape's triangles (alpha-tested foliage cards, ellipse-clipped
//! impostors) into a small class + depth buffer, then ray-marches the terrain (near field,
//! patch heights and far ring) and the water plane behind them. It is a ranking proxy for the
//! camera search, not a renderer: no shading, no wind, no grass. `agf scene-gate` measures the
//! same lint on the GPU frame.
use crate::scene_gate::GateCamera;
use crate::world_builder::WorldBundle;
use agf_assets::composition::{self, CompositionDesc, Frame, PixelClass};
use agf_core::{Shape, mesh::Material};
use glam::{Mat4, Vec3, Vec4};

/// Terrain heights cached on grids so the ray-march is cheap.
pub struct TerrainProxy {
    /// Fine grid over the patch / near centre.
    fine: Grid,
    near: Grid,
    far: Option<Grid>,
    pub water_level: f32,
    max_h: f32,
}

struct Grid {
    origin: [f32; 2],
    cell: f32,
    n: usize,
    h: Vec<f32>,
}

impl Grid {
    fn contains(&self, x: f32, z: f32) -> bool {
        let span = self.cell * (self.n - 1) as f32;
        x >= self.origin[0] && z >= self.origin[1] && x <= self.origin[0] + span && z <= self.origin[1] + span
    }
    fn at(&self, x: f32, z: f32) -> f32 {
        let fx = ((x - self.origin[0]) / self.cell).clamp(0.0, (self.n - 1) as f32 - 1e-3);
        let fz = ((z - self.origin[1]) / self.cell).clamp(0.0, (self.n - 1) as f32 - 1e-3);
        let (ix, iz) = (fx as usize, fz as usize);
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let i = iz * self.n + ix;
        let a = self.h[i] + (self.h[i + 1] - self.h[i]) * tx;
        let b = self.h[i + self.n] + (self.h[i + self.n + 1] - self.h[i + self.n]) * tx;
        a + (b - a) * tz
    }
}

impl TerrainProxy {
    /// `fine_rect` (`[x0, z0, x1, z1]`) is sampled at `fine_cell` from the exact ground.
    pub fn new(bundle: &WorldBundle, fine_rect: [f32; 4], fine_cell: f32) -> Self {
        let span = (fine_rect[2] - fine_rect[0]).max(fine_rect[3] - fine_rect[1]);
        let n = (span / fine_cell).ceil() as usize + 1;
        let mut h = Vec::with_capacity(n * n);
        for iz in 0..n {
            for ix in 0..n {
                h.push(bundle.ground(fine_rect[0] + ix as f32 * fine_cell, fine_rect[1] + iz as f32 * fine_cell));
            }
        }
        let fine = Grid { origin: [fine_rect[0], fine_rect[1]], cell: fine_cell, n, h };
        let near_hf = &bundle.near;
        let half = near_hf.size_m * 0.5;
        let near = Grid {
            origin: [-half, -half],
            cell: near_hf.cell_m(),
            n: near_hf.resolution as usize,
            h: near_hf.heights.iter().map(|v| v.max(bundle.water_level)).collect(),
        };
        let far = bundle.world.outdoor.heightfield.as_ref().and_then(|hf| hf.far_ring.as_ref()).map(|r| {
            let half = r.size_m * 0.5;
            Grid {
                origin: [-half, -half],
                cell: r.size_m / (r.resolution - 1) as f32,
                n: r.resolution as usize,
                h: r.heights.iter().map(|v| v.max(bundle.water_level)).collect(),
            }
        });
        let max_h = fine.h.iter().chain(&near.h).chain(far.iter().flat_map(|g| g.h.iter())).fold(f32::MIN, |a, b| a.max(*b));
        Self { fine, near, far, water_level: bundle.water_level, max_h }
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        if self.fine.contains(x, z) {
            self.fine.at(x, z)
        } else if self.near.contains(x, z) {
            self.near.at(x, z)
        } else if let Some(f) = self.far.as_ref().filter(|f| f.contains(x, z)) {
            f.at(x, z)
        } else {
            self.water_level
        }
    }

    /// First terrain/water hit along `dir` from `eye` within `max_t` metres.
    fn march(&self, eye: Vec3, dir: Vec3, max_t: f32) -> Option<(f32, PixelClass)> {
        let mut t = 0.3f32;
        let mut prev_t = t;
        while t < max_t {
            let p = eye + dir * t;
            if p.y > self.max_h && dir.y >= 0.0 {
                return None;
            }
            let g = self.height(p.x, p.z);
            if p.y <= g {
                // Refine between the last two samples.
                let (mut lo, mut hi) = (prev_t, t);
                for _ in 0..6 {
                    let mid = 0.5 * (lo + hi);
                    let q = eye + dir * mid;
                    if q.y <= self.height(q.x, q.z) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let q = eye + dir * hi;
                let class = if self.height(q.x, q.z) <= self.water_level + 1e-3 { PixelClass::Water } else { PixelClass::Terrain };
                return Some((hi, class));
            }
            prev_t = t;
            t += (t * 0.012).clamp(0.25, 60.0);
        }
        None
    }
}

/// Class of a shape for the lint (subject / anchor by object id, foliage by material).
fn shape_class(s: &Shape, desc: &CompositionDesc) -> PixelClass {
    if let Some(id) = &s.object {
        if composition::matches(&desc.anchor, id) {
            return PixelClass::Anchor;
        }
        if composition::matches(&desc.subject, id) {
            return PixelClass::Subject;
        }
    }
    match &s.placement.mesh {
        Some(m) if m.parts.iter().any(|p| p.material.foliage || p.material.impostor > 0) => PixelClass::Foliage,
        _ => PixelClass::Other,
    }
}

/// Camera matrices matching `GateCamera::pose_range(...).camera(...)` (look-at + perspective).
pub fn view_proj(cam: &GateCamera, size: [u32; 2], near: f32, far: f32) -> Mat4 {
    let view = Mat4::look_at_rh(Vec3::from(cam.eye), Vec3::from(cam.target), Vec3::Y);
    let proj = Mat4::perspective_rh(cam.fov_y_rad, size[0] as f32 / size[1] as f32, near, far);
    proj * view
}

/// Horizon line (eye level) as a fraction of the height from the top.
pub fn horizon_fraction(cam: &GateCamera) -> f64 {
    let d = (Vec3::from(cam.target) - Vec3::from(cam.eye)).normalize();
    let pitch = d.y.clamp(-1.0, 1.0).asin();
    // Eye-level points project at y_ndc = -tan(pitch) / tan(fov/2) (pitch up -> horizon low).
    let y_ndc = -(pitch.tan()) / (cam.fov_y_rad * 0.5).tan();
    (0.5 - 0.5 * y_ndc as f64).clamp(-1.0, 2.0)
}

struct Raster {
    w: usize,
    h: usize,
    depth: Vec<f32>,
    class: Vec<PixelClass>,
}

impl Raster {
    fn triangle(&mut self, s: [Vec4; 3], uv: [[f32; 2]; 3], class: PixelClass, mat: &Material, near: f32) {
        // Clip against the near plane (w >= near) in clip space.
        let inside = |v: &Vec4| v.w >= near;
        let n_in = s.iter().filter(|v| inside(v)).count();
        if n_in == 0 {
            return;
        }
        if n_in < 3 {
            let mut poly: Vec<(Vec4, [f32; 2])> = Vec::with_capacity(4);
            for i in 0..3 {
                let (a, b) = (s[i], s[(i + 1) % 3]);
                let (ua, ub) = (uv[i], uv[(i + 1) % 3]);
                if inside(&a) {
                    poly.push((a, ua));
                }
                if inside(&a) != inside(&b) {
                    let t = (near - a.w) / (b.w - a.w);
                    poly.push((a + (b - a) * t, [ua[0] + (ub[0] - ua[0]) * t, ua[1] + (ub[1] - ua[1]) * t]));
                }
            }
            for k in 1..poly.len().saturating_sub(1) {
                self.tri_clipped([poly[0].0, poly[k].0, poly[k + 1].0], [poly[0].1, poly[k].1, poly[k + 1].1], class, mat);
            }
            return;
        }
        self.tri_clipped(s, uv, class, mat);
    }

    fn tri_clipped(&mut self, s: [Vec4; 3], uv: [[f32; 2]; 3], class: PixelClass, mat: &Material) {
        let (w, h) = (self.w as f32, self.h as f32);
        let p: [[f32; 3]; 3] = s.map(|v| {
            let inv = 1.0 / v.w;
            [(v.x * inv * 0.5 + 0.5) * w, (0.5 - v.y * inv * 0.5) * h, inv]
        });
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-9 {
            return;
        }
        let x0 = p.iter().map(|v| v[0]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let x1 = p.iter().map(|v| v[0]).fold(f32::MIN, f32::max).ceil().min(w - 1.0) as i64;
        let y0 = p.iter().map(|v| v[1]).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
        let y1 = p.iter().map(|v| v[1]).fold(f32::MIN, f32::max).ceil().min(h - 1.0) as i64;
        if x0 > x1 || y0 > y1 {
            return;
        }
        // Alpha-test only vegetation cards (other materials may pack non-coverage data in alpha).
        let tex = mat.texture.as_ref().filter(|_| mat.foliage && mat.impostor == 0);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let e = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0]);
                let (b0, b1, b2) = (e(p[1], p[2]) / area, e(p[2], p[0]) / area, e(p[0], p[1]) / area);
                if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                    continue;
                }
                let inv_w = b0 * p[0][2] + b1 * p[1][2] + b2 * p[2][2];
                let d = 1.0 / inv_w.max(1e-9);
                let i = y as usize * self.w + x as usize;
                if d >= self.depth[i] {
                    continue;
                }
                if tex.is_some() || mat.impostor > 0 {
                    // Perspective-correct UV for the alpha test.
                    let f = [b0 * p[0][2] * d, b1 * p[1][2] * d, b2 * p[2][2] * d];
                    let u = f[0] * uv[0][0] + f[1] * uv[1][0] + f[2] * uv[2][0];
                    let v = f[0] * uv[0][1] + f[1] * uv[1][1] + f[2] * uv[2][1];
                    if mat.impostor > 0 {
                        // Impostor quads: keep the crown-shaped middle of the card.
                        let (cu, cv) = (u.fract() - 0.5, v.fract() - 0.45);
                        if cu * cu / 0.16 + cv * cv / 0.2 > 1.0 {
                            continue;
                        }
                    } else if let Some(t) = tex {
                        let tx = ((u.rem_euclid(1.0)) * t.width as f32) as usize % t.width.max(1) as usize;
                        let ty = ((v.rem_euclid(1.0)) * t.height as f32) as usize % t.height.max(1) as usize;
                        let a = t.rgba[(ty * t.width as usize + tx) * 4 + 3] as f32 / 255.0;
                        if a < mat.cutoff.max(0.5) {
                            continue;
                        }
                    }
                }
                self.depth[i] = d;
                self.class[i] = class;
            }
        }
    }
}

/// Rasterise one shape into `r` (coarse frustum cull, normalised mesh transform, alpha test).
fn draw_shape(r: &mut Raster, s: &Shape, vp: Mat4, clip: (f32, f32), class: PixelClass) {
    if s.color[3] <= 0.01 || s.placement.passthrough {
        return;
    }
    let model = s.placement.model;
    let mvp = vp * model;
    // Coarse cull by the transformed AABB.
    let corners: Vec<Vec4> = (0..8)
        .map(|k| {
            let c = Vec3::new(
                if k & 1 == 0 { s.min[0] } else { s.max[0] },
                if k & 2 == 0 { s.min[1] } else { s.max[1] },
                if k & 4 == 0 { s.min[2] } else { s.max[2] },
            );
            mvp * c.extend(1.0)
        })
        .collect();
    let out = |f: &dyn Fn(&Vec4) -> bool| corners.iter().all(f);
    if out(&|v| v.x > v.w) || out(&|v| v.x < -v.w) || out(&|v| v.y > v.w) || out(&|v| v.y < -v.w) || out(&|v| v.w < clip.0) {
        return;
    }
    match &s.placement.mesh {
        Some(mesh) => {
            // Mesh positions are normalised to the shape's [min, max] box (as in the
            // renderer's object transform).
            let lo = Vec3::from(s.min);
            let unit = mvp * Mat4::from_translation(lo) * Mat4::from_scale(Vec3::from(s.max) - lo);
            for part in &mesh.parts {
                if part.material.blend && !part.material.foliage {
                    continue;
                }
                let verts: Vec<Vec4> = part.vertices.iter().map(|v| unit * Vec3::from(v.position).extend(1.0)).collect();
                for t in part.indices.chunks_exact(3) {
                    let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                    let uv = [part.vertices[a].uv, part.vertices[b].uv, part.vertices[c].uv];
                    r.triangle([verts[a], verts[b], verts[c]], uv, class, &part.material, clip.0);
                }
            }
        }
        None => {
            let mat = Material::default();
            const F: [[usize; 4]; 6] = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
            for f in F {
                let uv = [[0.0; 2]; 3];
                r.triangle([corners[f[0]], corners[f[1]], corners[f[2]]], uv, class, &mat, clip.0);
                r.triangle([corners[f[0]], corners[f[2]], corners[f[3]]], uv, class, &mat, clip.0);
            }
        }
    }
}

/// Classify and depth-test the frame for `cam` (shapes, then terrain/water, then sky).
pub fn render(bundle: &WorldBundle, terrain: &TerrainProxy, cam: &GateCamera, desc: &CompositionDesc, size: [u32; 2], clip: (f32, f32)) -> Frame {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let vp = view_proj(cam, size, clip.0, clip.1);
    let mut r = Raster { w, h, depth: vec![f32::INFINITY; w * h], class: vec![PixelClass::Sky; w * h] };
    for s in bundle.world.scene.shapes.iter() {
        draw_shape(&mut r, s, vp, clip, shape_class(s, desc));
    }
    // Terrain and water behind the shapes.
    let inv = vp.inverse();
    let eye = Vec3::from(cam.eye);
    let fwd = (Vec3::from(cam.target) - eye).normalize();
    for y in 0..h {
        for x in 0..w {
            let ndc = [(x as f32 + 0.5) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / h as f32 * 2.0];
            let far_p = inv.project_point3(Vec3::new(ndc[0], ndc[1], 1.0));
            let dir = (far_p - eye).normalize();
            let i = y * w + x;
            // Depth buffer holds view-space depth; convert the cap to ray distance.
            let cos = dir.dot(fwd).max(1e-3);
            let cap = (r.depth[i] / cos).min(clip.1);
            if let Some((t, class)) = terrain.march(eye, dir, cap) {
                r.depth[i] = t * cos;
                r.class[i] = class;
            }
        }
    }
    Frame { width: size[0], height: size[1], class: r.class, depth: r.depth, luminance: None, horizon: horizon_fraction(cam) }
}

/// Per-element likeness on the proxy: each element's shapes are rasterised alone; pixels where
/// that depth reproduces the full frame's depth are visible. Reports the visible box (normalised,
/// top-left origin), its IoU with the reference box and the visible / unoccluded pixel ratio.
pub fn measure_elements(bundle: &WorldBundle, frame: &Frame, cam: &GateCamera, desc: &CompositionDesc, size: [u32; 2], clip: (f32, f32)) -> Vec<serde_json::Value> {
    let (w, h) = (size[0] as usize, size[1] as usize);
    let vp = view_proj(cam, size, clip.0, clip.1);
    desc.elements
        .iter()
        .map(|e| {
            let mut r = Raster { w, h, depth: vec![f32::INFINITY; w * h], class: vec![PixelClass::Sky; w * h] };
            for s in bundle.world.scene.shapes.iter() {
                if s.object.as_ref().is_some_and(|o| composition::matches(&e.ids, o)) {
                    draw_shape(&mut r, s, vp, clip, PixelClass::Subject);
                }
            }
            let (mut all, mut vis) = (0usize, 0usize);
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let d = r.depth[i];
                    if !d.is_finite() {
                        continue;
                    }
                    all += 1;
                    if d <= frame.depth[i] * 1.003 + 0.05 {
                        vis += 1;
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x + 1);
                        y1 = y1.max(y + 1);
                    }
                }
            }
            let b = e.box_;
            let got = (vis > 0).then(|| [x0 as f64 / w as f64, y0 as f64 / h as f64, x1 as f64 / w as f64, y1 as f64 / h as f64]);
            let iou = got.map_or(0.0, |g| {
                let ix = (g[2].min(b[2]) - g[0].max(b[0])).max(0.0);
                let iy = (g[3].min(b[3]) - g[1].max(b[1])).max(0.0);
                let inter = ix * iy;
                let uni = (g[2] - g[0]) * (g[3] - g[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
                if uni > 0.0 { inter / uni } else { 0.0 }
            });
            let visible = if all > 0 { vis as f64 / all as f64 } else { 0.0 };
            serde_json::json!({
                "name": e.name,
                "reference_box": b,
                "visible_box": got.map(|g| g.map(|v| (v * 1000.0).round() / 1000.0)),
                "iou": (iou * 1000.0).round() / 1000.0,
                "visible_fraction": (visible * 1000.0).round() / 1000.0,
                "pass": iou >= 0.5 && visible >= 0.6,
                "pixels": all,
            })
        })
        .collect()
}

/// Class colours for the proxy visualisation PNG.
pub fn class_image(f: &Frame) -> image::RgbImage {
    let mut img = image::RgbImage::new(f.width, f.height);
    for (i, p) in img.pixels_mut().enumerate() {
        let d = f.depth[i];
        let fade = if d.is_finite() { (1.0 - (d / 1500.0).min(1.0) * 0.6) as f64 } else { 1.0 };
        let c: [f64; 3] = match f.class[i] {
            PixelClass::Sky => [170.0, 200.0, 235.0],
            PixelClass::Terrain => [120.0, 110.0, 80.0],
            PixelClass::Subject => [220.0, 70.0, 60.0],
            PixelClass::Anchor => [240.0, 200.0, 40.0],
            PixelClass::Foliage => [50.0, 130.0, 50.0],
            PixelClass::Water => [60.0, 100.0, 170.0],
            PixelClass::Other => [150.0, 150.0, 150.0],
        };
        *p = image::Rgb(c.map(|v| (v * fade).clamp(0.0, 255.0) as u8));
    }
    img
}
