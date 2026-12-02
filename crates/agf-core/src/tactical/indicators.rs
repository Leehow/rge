//! Ground indicators as draped geometry (contract §10.7): path ribbons, the selection ring,
//! range rings, area templates (circle, cone) and the jump arc, built on the CPU as small
//! meshes that follow the walkable surface. The renderer draws them in one soft-edged overlay
//! pass (`agf_render::tactical`): `uv.x` is metres along the strip (dashes, flow), `uv.y` runs
//! -1..1 across it (soft edges), or 0..1 from the centre for fills.
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Shader treatment of an overlay vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum OverlayStyle {
    /// Solid strip with soft edges.
    Ribbon = 0,
    /// Dashed strip (unreachable part of a path, beyond the movement budget).
    Dashed = 1,
    /// Filled area with a bright soft rim (`uv.y` = 0 centre .. 1 rim).
    Fill = 2,
    /// Thin ring (a strip around a circle).
    Ring = 3,
    /// Jump arc: a strip in the air with travelling dashes.
    Arc = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct OverlayVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    /// Display-referred (sRGB-encoded) RGBA, straight alpha.
    pub color: [f32; 4],
    pub style: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OverlayMesh {
    pub name: String,
    pub verts: Vec<OverlayVertex>,
    pub indices: Vec<u32>,
}
impl OverlayMesh {
    fn new(name: &str) -> Self {
        Self { name: name.into(), ..Default::default() }
    }
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// Colours (data; display-referred RGBA).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct IndicatorPalette {
    pub path_run: [f32; 4],
    pub path_walk: [f32; 4],
    pub path_beyond: [f32; 4],
    pub path_blocked: [f32; 4],
    pub selected_ring: [f32; 4],
    pub hover_ring: [f32; 4],
    pub range: [f32; 4],
    pub area_valid: [f32; 4],
    pub area_invalid: [f32; 4],
    pub arc_valid: [f32; 4],
    pub arc_invalid: [f32; 4],
    pub marker: [f32; 4],
    pub outline_selected: [f32; 4],
    pub outline_hover: [f32; 4],
    pub outline_highlight: [f32; 4],
    pub path_width_m: f32,
    pub ring_width_m: f32,
    /// Height above the surface (m).
    pub lift_m: f32,
}
impl Default for IndicatorPalette {
    fn default() -> Self {
        Self {
            path_run: [0.98, 0.86, 0.48, 0.9],
            path_walk: [0.72, 0.92, 0.98, 0.9],
            path_beyond: [0.95, 0.45, 0.35, 0.75],
            path_blocked: [0.95, 0.3, 0.25, 0.8],
            selected_ring: [0.98, 0.84, 0.4, 0.95],
            hover_ring: [0.95, 0.95, 0.95, 0.6],
            range: [0.55, 0.85, 1.0, 0.8],
            area_valid: [0.98, 0.7, 0.3, 0.7],
            area_invalid: [0.9, 0.25, 0.2, 0.65],
            arc_valid: [0.75, 0.95, 0.6, 0.9],
            arc_invalid: [0.95, 0.35, 0.3, 0.85],
            marker: [0.98, 0.9, 0.6, 0.95],
            outline_selected: [1.0, 0.82, 0.35, 1.0],
            outline_hover: [0.92, 0.96, 1.0, 0.85],
            outline_highlight: [0.55, 0.85, 1.0, 0.8],
            path_width_m: 0.22,
            ring_width_m: 0.07,
            lift_m: 0.04,
        }
    }
}

/// Surface height near a point (`hint.y` is a guess, e.g. the navmesh height).
pub type Drape<'a> = &'a dyn Fn(Vec3) -> f32;

fn densify(points: &[Vec3], step: f32) -> Vec<Vec3> {
    let mut out = Vec::new();
    for w in points.windows(2) {
        let n = ((w[0].distance(w[1]) / step).ceil() as usize).max(1);
        for k in 0..n {
            out.push(w[0].lerp(w[1], k as f32 / n as f32));
        }
    }
    if let Some(l) = points.last() {
        out.push(*l);
    }
    out
}

/// A strip of `width` along `points`, draped on the surface. `s0`: arc length at the first
/// point (dash continuity across split ribbons).
pub fn ribbon(name: &str, points: &[Vec3], width: f32, color: [f32; 4], style: OverlayStyle, drape: Drape, lift: f32, s0: f32) -> OverlayMesh {
    let mut m = OverlayMesh::new(name);
    let pts = densify(points, 0.25);
    if pts.len() < 2 {
        return m;
    }
    let mut s = s0;
    for i in 0..pts.len() {
        let p = pts[i];
        let a = pts[i.saturating_sub(1)];
        let b = pts[(i + 1).min(pts.len() - 1)];
        let t = Vec2::new(b.x - a.x, b.z - a.z).normalize_or(Vec2::X);
        let side = Vec2::new(-t.y, t.x) * (width * 0.5);
        if i > 0 {
            s += Vec2::new(p.x - pts[i - 1].x, p.z - pts[i - 1].z).length();
        }
        for (sgn, v) in [(-1.0f32, -1.0f32), (1.0, 1.0)] {
            let q = Vec3::new(p.x + side.x * sgn, p.y, p.z + side.y * sgn);
            let y = drape(q) + lift;
            m.verts.push(OverlayVertex { pos: [q.x, y, q.z], uv: [s, v], color, style: style as u32 });
        }
        if i + 1 < pts.len() {
            let k = (i * 2) as u32;
            m.indices.extend_from_slice(&[k, k + 1, k + 2, k + 1, k + 3, k + 2]);
        }
    }
    m
}

/// A ring of `radius` around `center`.
pub fn ring(name: &str, center: Vec3, radius: f32, width: f32, color: [f32; 4], drape: Drape, lift: f32) -> OverlayMesh {
    let n = ((radius * std::f32::consts::TAU / 0.2).ceil() as usize).clamp(24, 256);
    let mut m = OverlayMesh::new(name);
    for k in 0..=n {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        let d = Vec3::new(a.cos(), 0.0, a.sin());
        for (r, v) in [(radius - width * 0.5, -1.0), (radius + width * 0.5, 1.0)] {
            let q = center + d * r;
            let y = drape(q) + lift;
            m.verts.push(OverlayVertex { pos: [q.x, y, q.z], uv: [a * radius, v], color, style: OverlayStyle::Ring as u32 });
        }
        if k < n {
            let i = (k * 2) as u32;
            m.indices.extend_from_slice(&[i, i + 2, i + 1, i + 1, i + 2, i + 3]);
        }
    }
    m
}

/// A filled disc (circle area template).
pub fn disc(name: &str, center: Vec3, radius: f32, color: [f32; 4], drape: Drape, lift: f32) -> OverlayMesh {
    sector(name, center, Vec2::X, 360.0, radius, color, drape, lift)
}

/// A filled sector from `origin` along `dir` (cone template); 360° is a disc.
#[allow(clippy::too_many_arguments)]
pub fn sector(name: &str, origin: Vec3, dir: Vec2, angle_deg: f32, length: f32, color: [f32; 4], drape: Drape, lift: f32) -> OverlayMesh {
    let mut m = OverlayMesh::new(name);
    let rings = ((length / 0.35).ceil() as usize).clamp(3, 64);
    let arc = (angle_deg.clamp(1.0, 360.0)).to_radians();
    let seg = ((length * arc / 0.25).ceil() as usize).clamp(8, 256);
    let base = dir.normalize_or(Vec2::X);
    let a0 = base.y.atan2(base.x) - arc * 0.5;
    let style = OverlayStyle::Fill as u32;
    for r in 0..=rings {
        let rr = r as f32 / rings as f32;
        for k in 0..=seg {
            let a = a0 + arc * k as f32 / seg as f32;
            let q = origin + Vec3::new(a.cos(), 0.0, a.sin()) * (length * rr);
            let y = drape(q) + lift;
            // uv.y: 0 at the apex/centre, 1 on the rim; sides of a cone also count as rim.
            let side = if angle_deg < 359.0 { (1.0 - (k.min(seg - k) as f32 / 2.0)).clamp(0.0, 1.0) } else { 0.0 };
            m.verts.push(OverlayVertex { pos: [q.x, y, q.z], uv: [a * length, rr.max(side)], color, style });
        }
    }
    let w = (seg + 1) as u32;
    for r in 0..rings as u32 {
        for k in 0..seg as u32 {
            let i = r * w + k;
            m.indices.extend_from_slice(&[i, i + w, i + 1, i + 1, i + w, i + w + 1]);
        }
    }
    m
}

/// Jump arc from `a` to `b` peaking `apex_m` above the higher end: a strip that faces up.
pub fn jump_arc(name: &str, a: Vec3, b: Vec3, apex_m: f32, width: f32, color: [f32; 4]) -> (OverlayMesh, Vec<Vec3>) {
    let n = 32;
    let pts: Vec<Vec3> = (0..=n)
        .map(|k| {
            let u = k as f32 / n as f32;
            let p = a.lerp(b, u);
            p + Vec3::Y * (4.0 * apex_m * u * (1.0 - u))
        })
        .collect();
    // Height of the arc above any point of the strip, from its projection on a -> b.
    let ab = Vec2::new(b.x - a.x, b.z - a.z);
    let l2 = ab.length_squared().max(1e-6);
    let h = |q: Vec3| {
        let u = (Vec2::new(q.x - a.x, q.z - a.z).dot(ab) / l2).clamp(0.0, 1.0);
        a.y + (b.y - a.y) * u + 4.0 * apex_m * u * (1.0 - u)
    };
    let m = ribbon(name, &pts, width, color, OverlayStyle::Arc, &h, 0.0, 0.0);
    (m, pts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ribbon_drapes_and_counts() {
        let pts = [Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 2.0)];
        let slope = |p: Vec3| p.x * 0.5;
        let m = ribbon("p", &pts, 0.2, [1.0; 4], OverlayStyle::Ribbon, &slope, 0.05, 0.0);
        assert!(m.verts.len() >= 34 && m.indices.len() == (m.verts.len() / 2 - 1) * 6);
        for v in &m.verts {
            assert!((v.pos[1] - (v.pos[0] * 0.5 + 0.05)).abs() < 1e-5);
        }
        let last = m.verts.last().unwrap();
        assert!((last.uv[0] - 4.0).abs() < 1e-3, "{}", last.uv[0]);
    }

    #[test]
    fn arc_peaks_at_apex() {
        let (m, pts) = jump_arc("j", Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), 1.5, 0.15, [1.0; 4]);
        let top = pts.iter().map(|p| p.y).fold(0.0, f32::max);
        assert!((top - 1.5).abs() < 1e-3);
        assert!(m.verts.iter().any(|v| (v.pos[1] - 1.5).abs() < 0.05));
    }
}
