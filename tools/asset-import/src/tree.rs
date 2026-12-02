//! Tree processing: foliage card baking (scanned twig/leaf geometry -> alpha cards sampling a
//! baked prototype atlas) and the wind hierarchy / canopy occlusion vertex data.
//!
//! Scanned trees model every twig (millions of triangles). Quadric simplification would melt
//! them into blobs, so foliage is re-expressed as cards, the way the engine's growth trees are:
//! 1. the foliage triangles are clustered on a grid whose cell size is searched per LOD so the
//!    card count fits the triangle budget;
//! 2. each cluster gets a card on its principal plane (area-weighted PCA), sized to the cluster's
//!    projected extent;
//! 3. a few representative clusters per LOD (prototypes) are rasterised into a shared atlas —
//!    orthographic, 2x2 supersampled, alpha-tested against the source texture (+ separate mask),
//!    with a tangent-space normal map — and every card samples the prototype whose aspect is
//!    closest.
//! Vertex `uv1` follows the engine's growth-tree convention (`tree_growth`): `uv1.x` canopy
//! occlusion (1 on bark), `uv1.y = pack_uv1y(trunk, branch, leaf, hue)`. Scans carry no
//! skeleton, so the weights are the documented fallback: trunk = (height / tree height)^2,
//! branch = distance from the trunk axis / crown radius, leaf = 1 on a card's outer edge.
use crate::reduce::{Geo, hash01};
use agf_assets::tree_growth::pack_uv1y;
use agf_core::mesh::Image;
use glam::{Vec2, Vec3};

pub struct FoliageTri {
    pub p: [Vec3; 3],
    pub uv: [[f32; 2]; 3],
    pub mat: u16,
}

pub struct FoliageMat {
    pub albedo: Image,
    pub normal: Option<Image>,
}

/// Tree frame measured from the scan.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub axis: Vec2,
    pub height: f32,
    pub crown_radius: f32,
    pub crown_base: f32,
}

impl Frame {
    pub fn measure(foliage: &[FoliageTri], height: f32) -> Frame {
        let mut sum = Vec2::ZERO;
        let mut n = 0.0;
        let mut ys: Vec<f32> = Vec::new();
        for (i, t) in foliage.iter().enumerate() {
            if i % 7 != 0 {
                continue;
            }
            let c = (t.p[0] + t.p[1] + t.p[2]) / 3.0;
            sum += Vec2::new(c.x, c.z);
            n += 1.0;
            ys.push(c.y);
        }
        let axis = if n > 0.0 { sum / n } else { Vec2::ZERO };
        let mut rs: Vec<f32> = foliage.iter().step_by(7).map(|t| (Vec2::new(t.p[0].x, t.p[0].z) - axis).length()).collect();
        rs.sort_by(f32::total_cmp);
        ys.sort_by(f32::total_cmp);
        let q = |v: &[f32], f: f32| if v.is_empty() { 0.0 } else { v[((v.len() - 1) as f32 * f) as usize] };
        Frame { axis, height, crown_radius: q(&rs, 0.95).max(0.3), crown_base: q(&ys, 0.03) }
    }

    pub fn radial(&self, p: Vec3) -> f32 {
        (Vec2::new(p.x, p.z) - self.axis).length()
    }

    /// `uv1` of a bark vertex.
    pub fn bark_uv1(&self, p: Vec3) -> [f32; 2] {
        let trunk = (p.y / self.height).clamp(0.0, 1.0).powi(2);
        let branch = (self.radial(p) / self.crown_radius).clamp(0.0, 1.0);
        [1.0, pack_uv1y(trunk, branch, 0.0, 0)]
    }

    /// `uv1` of a foliage vertex: canopy occlusion and wind weights.
    pub fn leaf_uv1(&self, p: Vec3, leaf: f32, hue: u32) -> [f32; 2] {
        let r = (self.radial(p) / self.crown_radius).clamp(0.0, 1.0);
        let h = ((p.y - self.crown_base) / (self.height - self.crown_base).max(0.5)).clamp(0.0, 1.0);
        let ao = (0.42 + 0.38 * r + 0.25 * h).clamp(0.4, 1.0);
        let trunk = (p.y / self.height).clamp(0.0, 1.0).powi(2);
        [ao, pack_uv1y(trunk, r, leaf, hue.clamp(1, 63))]
    }
}

/// Symmetric 3x3 eigen decomposition (Jacobi); eigenvectors sorted by descending eigenvalue.
fn eigen(m: [[f32; 3]; 3]) -> [Vec3; 3] {
    let mut a = m.map(|r| r.map(f64::from));
    let mut v = [[1.0f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..32 {
        let (mut p, mut q, mut big) = (0, 1, 0.0);
        for i in 0..3 {
            for j in i + 1..3 {
                if a[i][j].abs() > big {
                    big = a[i][j].abs();
                    p = i;
                    q = j;
                }
            }
        }
        if big < 1e-12 {
            break;
        }
        let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
        let t = if theta == 0.0 { 1.0 } else { t };
        let c = 1.0 / (t * t + 1.0).sqrt();
        let s = t * c;
        for k in 0..3 {
            let (akp, akq) = (a[k][p], a[k][q]);
            a[k][p] = c * akp - s * akq;
            a[k][q] = s * akp + c * akq;
        }
        for k in 0..3 {
            let (apk, aqk) = (a[p][k], a[q][k]);
            a[p][k] = c * apk - s * aqk;
            a[q][k] = s * apk + c * aqk;
        }
        for row in v.iter_mut() {
            let (vp, vq) = (row[p], row[q]);
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }
    let mut idx = [0, 1, 2];
    idx.sort_by(|&i, &j| a[j][j].total_cmp(&a[i][i]));
    idx.map(|i| Vec3::new(v[0][i] as f32, v[1][i] as f32, v[2][i] as f32).normalize_or(Vec3::Y))
}

struct Cluster {
    tris: Vec<u32>,
    centre: Vec3,
    axes: [Vec3; 3],
    /// Projected extent on axes 0 and 1: (min, max) each.
    ext: [[f32; 2]; 2],
    area: f32,
    /// Triangle area projected on the card plane over the card rectangle (overlaps counted, so
    /// clamped to 1): how much of the card the real foliage covers seen face-on.
    cover: f32,
}

fn tri_area(t: &FoliageTri) -> f32 {
    (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).length() * 0.5
}

/// Cluster `tris` on a grid of `cell` metres.
fn cluster(tris: &[FoliageTri], cell: f32, frame: &Frame) -> Vec<Cluster> {
    let key = |t: &FoliageTri| {
        let c = (t.p[0] + t.p[1] + t.p[2]) / 3.0 / cell;
        ((c.x.floor() as i64 + (1 << 20)) << 42) | ((c.y.floor() as i64 + (1 << 20)) << 21) | (c.z.floor() as i64 + (1 << 20))
    };
    let mut keyed: Vec<(i64, u32)> = tris.iter().enumerate().map(|(i, t)| (key(t), i as u32)).collect();
    keyed.sort_unstable();
    let mut out = Vec::new();
    let mut s = 0;
    while s < keyed.len() {
        let mut e = s;
        while e < keyed.len() && keyed[e].0 == keyed[s].0 {
            e += 1;
        }
        let ids: Vec<u32> = keyed[s..e].iter().map(|k| k.1).collect();
        s = e;
        let mut w = 0.0;
        let mut mean = Vec3::ZERO;
        for &i in &ids {
            let t = &tris[i as usize];
            let a = tri_area(t).max(1e-9);
            for p in t.p {
                mean += p * a;
                w += a;
            }
        }
        mean /= w;
        let mut cov = [[0.0f32; 3]; 3];
        for &i in &ids {
            let t = &tris[i as usize];
            let a = tri_area(t).max(1e-9);
            for p in t.p {
                let d = (p - mean).to_array();
                for r in 0..3 {
                    for c in 0..3 {
                        cov[r][c] += a * d[r] * d[c] / w;
                    }
                }
            }
        }
        let mut axes = eigen(cov);
        // Card front faces away from the trunk; card "up" points up where possible.
        let out_dir = {
            let r = Vec2::new(mean.x, mean.z) - frame.axis;
            if r.length() > 1e-3 { Vec3::new(r.x, 0.3 * r.length(), r.y).normalize() } else { Vec3::Y }
        };
        if axes[2].dot(out_dir) < 0.0 {
            axes[2] = -axes[2];
        }
        if axes[1].y < 0.0 {
            axes[1] = -axes[1];
        }
        axes[0] = axes[1].cross(axes[2]).normalize_or(axes[0]);
        let mut ext = [[f32::INFINITY, f32::NEG_INFINITY]; 2];
        let mut area = 0.0;
        let mut proj = 0.0;
        for &i in &ids {
            let t = &tris[i as usize];
            area += tri_area(t);
            let n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]);
            proj += 0.5 * n.dot(axes[2]).abs();
            for p in t.p {
                for k in 0..2 {
                    let x = (p - mean).dot(axes[k]);
                    ext[k][0] = ext[k][0].min(x);
                    ext[k][1] = ext[k][1].max(x);
                }
            }
        }
        let rect = ((ext[0][1] - ext[0][0]) * (ext[1][1] - ext[1][0])).max(1e-6);
        out.push(Cluster { tris: ids, centre: mean, axes, ext, area, cover: (proj / rect).min(1.0) });
    }
    out
}

fn sample(img: &Image, uv: [f32; 2]) -> [u8; 4] {
    let u = uv[0] - uv[0].floor();
    let v = uv[1] - uv[1].floor();
    let x = ((u * img.width as f32) as u32).min(img.width - 1);
    let y = ((v * img.height as f32) as u32).min(img.height - 1);
    let o = ((y * img.width + x) * 4) as usize;
    [img.rgba[o], img.rgba[o + 1], img.rgba[o + 2], img.rgba[o + 3]]
}

/// One prototype cell: content rectangle in atlas pixels and its aspect (width / height).
#[derive(Clone, Copy)]
struct Proto {
    rect: [f32; 4],
    aspect: f32,
    /// Mean alpha over the content rectangle.
    cover: f32,
}

/// Rasterise cluster `c` into the cell at (`cx`, `cy`) of size `cell` px of the atlases.
fn bake_proto(c: &Cluster, tris: &[FoliageTri], mats: &[FoliageMat], albedo: &mut Image, normal: &mut Image, cx: u32, cy: u32, cell: u32) -> Proto {
    let w = (c.ext[0][1] - c.ext[0][0]).max(1e-3);
    let h = (c.ext[1][1] - c.ext[1][0]).max(1e-3);
    let aspect = w / h;
    let pad = 2.0;
    let inner = cell as f32 - 2.0 * pad;
    let (cw, ch) = if aspect >= 1.0 { (inner, inner / aspect) } else { (inner * aspect, inner) };
    let x0 = cx as f32 + pad + (inner - cw) * 0.5;
    let y0 = cy as f32 + pad + (inner - ch) * 0.5;
    let ss = 2u32;
    let (gw, gh) = ((cw.ceil() as u32).max(1) * ss, (ch.ceil() as u32).max(1) * ss);
    let mut depth = vec![f32::NEG_INFINITY; (gw * gh) as usize];
    let mut col = vec![[0u8; 4]; (gw * gh) as usize];
    let mut nrm = vec![[128u8, 128, 255]; (gw * gh) as usize];
    let to_px = |p: Vec3| {
        let d = p - c.centre;
        let x = (d.dot(c.axes[0]) - c.ext[0][0]) / w * gw as f32;
        let y = (c.ext[1][1] - d.dot(c.axes[1])) / h * gh as f32;
        (Vec2::new(x, y), d.dot(c.axes[2]))
    };
    for &ti in &c.tris {
        let t = &tris[ti as usize];
        let m = &mats[t.mat as usize];
        let v: Vec<(Vec2, f32)> = t.p.iter().map(|p| to_px(*p)).collect();
        let mut fnrm = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize_or(c.axes[2]);
        if fnrm.dot(c.axes[2]) < 0.0 {
            fnrm = -fnrm;
        }
        let enc = |x: f32| ((x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let tn = [enc(fnrm.dot(c.axes[0])), enc(fnrm.dot(c.axes[1])), enc(fnrm.dot(c.axes[2]).max(0.2))];
        let lo = v.iter().fold(Vec2::splat(f32::INFINITY), |a, b| a.min(b.0)).floor().max(Vec2::ZERO);
        let hi = v.iter().fold(Vec2::splat(f32::NEG_INFINITY), |a, b| a.max(b.0)).ceil().min(Vec2::new(gw as f32 - 1.0, gh as f32 - 1.0));
        let (a, b, cc) = (v[0].0, v[1].0, v[2].0);
        let area = (b - a).perp_dot(cc - a);
        if area.abs() < 1e-9 {
            continue;
        }
        let mut y = lo.y;
        while y <= hi.y {
            let mut x = lo.x;
            while x <= hi.x {
                let p = Vec2::new(x + 0.5, y + 0.5);
                let w0 = (b - p).perp_dot(cc - p) / area;
                let w1 = (cc - p).perp_dot(a - p) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let z = w0 * v[0].1 + w1 * v[1].1 + w2 * v[2].1;
                    let i = (y as u32 * gw + x as u32) as usize;
                    if z > depth[i] {
                        let uv = [0, 1].map(|k| w0 * t.uv[0][k] + w1 * t.uv[1][k] + w2 * t.uv[2][k]);
                        let s = sample(&m.albedo, uv);
                        if s[3] >= 128 {
                            depth[i] = z;
                            col[i] = [s[0], s[1], s[2], 255];
                            nrm[i] = match &m.normal {
                                // Source normal maps are tangent-space of the twig; keep the face
                                // orientation and modulate by the map's deviation.
                                Some(nm) => {
                                    let n = sample(nm, uv);
                                    let dx = (n[0] as f32 - 128.0) / 255.0;
                                    let dy = (n[1] as f32 - 128.0) / 255.0;
                                    [(tn[0] as f32 + dx * 60.0).clamp(0.0, 255.0) as u8, (tn[1] as f32 + dy * 60.0).clamp(0.0, 255.0) as u8, tn[2]]
                                }
                                None => tn,
                            };
                        }
                    }
                }
                x += 1.0;
            }
            y += 1.0;
        }
    }
    // Box-filter the supersampled grid into the atlas: colour averages covered samples, alpha is
    // coverage.
    let (ow, oh) = (gw / ss, gh / ss);
    for oy in 0..oh {
        for ox in 0..ow {
            let mut acc = [0u32; 3];
            let mut nacc = [0u32; 3];
            let mut cov = 0u32;
            for sy in 0..ss {
                for sx in 0..ss {
                    let i = ((oy * ss + sy) * gw + ox * ss + sx) as usize;
                    if col[i][3] > 0 {
                        cov += 1;
                        for k in 0..3 {
                            acc[k] += col[i][k] as u32;
                            nacc[k] += nrm[i][k] as u32;
                        }
                    }
                }
            }
            let px = x0 as u32 + ox;
            let py = y0 as u32 + oy;
            if px >= albedo.width || py >= albedo.height {
                continue;
            }
            let o = ((py * albedo.width + px) * 4) as usize;
            if cov > 0 {
                for k in 0..3 {
                    albedo.rgba[o + k] = (acc[k] / cov) as u8;
                    normal.rgba[o + k] = (nacc[k] / cov) as u8;
                }
                // Any covered subsample makes the texel opaque: the renderer alpha-tests at 0.5 and
                // its mips do not preserve coverage, so soft edges would thin the needles away.
                albedo.rgba[o + 3] = 255;
                normal.rgba[o + 3] = 255;
            }
        }
    }
    let mut asum = 0u64;
    for oy in 0..oh {
        for ox in 0..ow {
            let (px, py) = (x0 as u32 + ox, y0 as u32 + oy);
            if px < albedo.width && py < albedo.height {
                asum += albedo.rgba[((py * albedo.width + px) * 4 + 3) as usize] as u64;
            }
        }
    }
    let cover = (asum as f32 / (255.0 * (ow * oh).max(1) as f32)).max(0.05);
    Proto { rect: [x0, y0, x0 + ow as f32, y0 + oh as f32], aspect: ow as f32 / oh.max(1) as f32, cover }
}

/// Spread colour into transparent texels so filtered alpha edges do not fringe dark.
pub fn bleed(img: &mut Image, passes: usize) {
    let (w, h) = (img.width as i64, img.height as i64);
    for _ in 0..passes {
        let src = img.rgba.clone();
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                if src[o + 3] > 0 || (src[o] | src[o + 1] | src[o + 2]) != 0 {
                    continue;
                }
                let mut acc = [0u32; 3];
                let mut n = 0;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    let q = ((ny * w + nx) * 4) as usize;
                    if src[q + 3] > 0 || (src[q] | src[q + 1] | src[q + 2]) != 0 {
                        for k in 0..3 {
                            acc[k] += src[q + k] as u32;
                        }
                        n += 1;
                    }
                }
                if n > 0 {
                    for k in 0..3 {
                        img.rgba[o + k] = (acc[k] / n) as u8;
                    }
                }
            }
        }
    }
}

pub struct CardResult {
    pub lods: Vec<Geo>,
    pub cell_m: Vec<f32>,
    pub clusters: Vec<usize>,
}

/// Per LOD (`targets[i]` triangles) build cards; prototypes go into `albedo`/`normal` atlases
/// (cells of `cell_px`, `protos[i]` cells for LOD i, consecutive from `first_cell`).
#[allow(clippy::too_many_arguments)]
pub fn bake_cards(
    tris: &[FoliageTri],
    mats: &[FoliageMat],
    frame: &Frame,
    targets: &[usize],
    protos: &[u32],
    albedo: &mut Image,
    normal: &mut Image,
    cell_px: u32,
    first_cell: u32,
    seed: u64,
) -> CardResult {
    let per_row = albedo.width / cell_px;
    let mut next_cell = first_cell;
    let mut res = CardResult { lods: Vec::new(), cell_m: Vec::new(), clusters: Vec::new() };
    // Start near sprig scale for the tree size; grow until the card count fits the budget.
    let mut cell = (frame.height / 120.0).max(0.04);
    let mut cap = usize::MAX;
    for (lod, &target) in targets.iter().enumerate() {
        // Each level at most about a third of the previous one.
        let target = target.min(cap).max(8);
        // Crossed pairs at every level: scanned foliage is volumetric, a single plane per
        // cluster reads sparse from most directions.
        let crossed = true;
        let tris_per_card = if crossed { 4 } else { 2 };
        let mut cl = cluster(tris, cell, frame);
        while cl.len() * tris_per_card > target {
            cell *= 1.15;
            cl = cluster(tris, cell, frame);
        }
        // Prototypes: clusters around the upper-middle of the size distribution.
        let mut order: Vec<usize> = (0..cl.len()).collect();
        order.sort_by(|&a, &b| cl[a].area.total_cmp(&cl[b].area).then(a.cmp(&b)));
        let n = protos[lod].max(1) as usize;
        let mut ps = Vec::new();
        for k in 0..n {
            let q = 0.45 + 0.5 * (k as f32 + 0.5) / n as f32;
            let c = &cl[order[((order.len() - 1) as f32 * q) as usize]];
            let (cx, cy) = ((next_cell % per_row) * cell_px, (next_cell / per_row) * cell_px);
            next_cell += 1;
            ps.push(bake_proto(c, tris, mats, albedo, normal, cx, cy, cell_px));
        }
        let (aw, ah) = (albedo.width as f32, albedo.height as f32);
        let mut g = Geo::default();
        for (ci, c) in cl.iter().enumerate() {
            let w = (c.ext[0][1] - c.ext[0][0]).max(0.02);
            let h = (c.ext[1][1] - c.ext[1][0]).max(0.02);
            let a = w / h;
            let jitter = hash01(seed ^ (ci as u64 * 31 + lod as u64 + 7));
            let pi = (0..ps.len())
                .min_by(|&i, &j| {
                    let s = |k: usize| (a.ln() - ps[k].aspect.ln()).abs() + 0.25 * hash01((jitter * 1e6) as u64 ^ k as u64);
                    s(i).total_cmp(&s(j))
                })
                .unwrap();
            let p = ps[pi];
            // Coverage match: the card shows as much leaf as the cluster does face-on.
            let area = w * h * (c.cover / p.cover).clamp(0.5, 4.0);
            let (cw, ch) = ((area * p.aspect).sqrt(), (area / p.aspect).sqrt());
            let mid = c.centre + c.axes[0] * ((c.ext[0][0] + c.ext[0][1]) * 0.5) + c.axes[1] * ((c.ext[1][0] + c.ext[1][1]) * 0.5);
            let hue = 1 + (hash01(seed ^ (ci as u64 + 1000)) * 62.0) as u32;
            let uvr = [p.rect[0] / aw, p.rect[1] / ah, p.rect[2] / aw, p.rect[3] / ah];
            let planes: &[(Vec3, Vec3)] = if crossed { &[(c.axes[0], c.axes[1]), (c.axes[0], c.axes[2])] } else { &[(c.axes[0], c.axes[1])] };
            let r_mid = frame.radial(mid);
            for &(ax, ay) in planes {
                let base = g.pos.len() as u32;
                let face = ax.cross(ay).normalize_or(Vec3::Y);
                for (sx, sy, u, v) in [(-0.5, -0.5, uvr[0], uvr[3]), (0.5, -0.5, uvr[2], uvr[3]), (0.5, 0.5, uvr[2], uvr[1]), (-0.5, 0.5, uvr[0], uvr[1])] {
                    let q = mid + ax * (sx * cw) + ay * (sy * ch);
                    let crown_c = Vec3::new(frame.axis.x, (frame.crown_base + frame.height) * 0.5, frame.axis.y);
                    let sph = (q - crown_c).normalize_or(Vec3::Y);
                    let f = if face.dot(sph) < 0.0 { -face } else { face };
                    g.pos.push(q);
                    g.nrm.push((f * 0.35 + sph * 0.65).normalize_or(Vec3::Y));
                    g.uv.push([u, v]);
                    let leaf = if frame.radial(q) > r_mid + 0.01 || sy > 0.0 { 1.0 } else { 0.35 };
                    g.uv1.push(frame.leaf_uv1(q, leaf, hue));
                }
                g.idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        cap = (g.tris() / 3).max(8);
        res.cell_m.push(cell);
        res.clusters.push(cl.len());
        res.lods.push(g);
        cell *= 1.6;
    }
    bleed(albedo, 6);
    res
}
