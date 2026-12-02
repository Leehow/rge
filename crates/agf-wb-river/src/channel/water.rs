use super::{RiverChannel, smooth, stones::stone_hash};
use glam::Vec2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiverSurfaceVertex {
    pub pos: [f32; 3],
    pub depth: f32,
    /// Negative landward of the waterline.
    pub shore_dist: f32,
    pub flow: [f32; 2],
    pub directional_cues: bool,
    pub rapid: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RiverSurfaceMesh {
    pub vertices: Vec<RiverSurfaceVertex>,
    /// Indices are local to this ribbon.
    pub indices: Vec<u32>,
}

// Signed distances are measured in the local flow basis. The contact lobe rounds
// the V apex, while the arms spread and fade over ~3.6 obstacle radii so emergent
// stones read as local riffles rather than long artificial bars.
pub(super) fn stone_wake(along: f32, lateral: f32, radius: f32) -> f32 {
    let u = along / radius;
    let v = lateral.abs() / radius;
    let contact = 1.0 - smooth(0.20, 0.80, (u + 0.16).hypot(v));
    let arm = 1.0 - smooth(0.15, 0.44, (v - (0.20 + 0.22 * u)).abs());
    let envelope = smooth(-0.14, 0.35, u) * (1.0 - smooth(1.4, 3.6, u));
    contact.max(arm * envelope)
}

impl RiverChannel {
    pub fn surface_mesh(&self, ground: impl Fn(f32, f32) -> f32) -> RiverSurfaceMesh {
        let mut mesh = RiverSurfaceMesh::default();
        let vertices = &mut mesh.vertices;
        let indices = &mut mesh.indices;
        let level = self.desc.level_m;
        let width = self.desc.half_width_m;
        let across = (width.ceil() as u32).clamp(4, 32) * 2;
        let end = self.spine.len() - 1;
        let mut row = 0;
        for i in 0..=end {
            // Wet sand lip on the bank, 0.20–0.40 m past the waterline. shore_dist is
            // negative on that strip so flow_water_fs can shade it without touching water_fs.
            let band = 0.20
                + 0.20 * stone_hash((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x000A_11CE);
            let edge = width + band;
            let center = self.spine[i];
            let dir = (self.spine[(i + 1).min(end)] - self.spine[i.saturating_sub(1)])
                .normalize_or_zero();
            let side = Vec2::new(-dir.y, dir.x);
            let cap = 8i32;
            let (min, max) = if i == 0 {
                (-cap, 0)
            } else if i == end {
                (0, cap)
            } else {
                (0, 0)
            };
            for j in min..=max {
                let theta = j as f32 / cap as f32 * std::f32::consts::FRAC_PI_2;
                let center = center + dir * (edge * theta.sin());
                let span = edge * theta.cos().max(0.0);
                for k in 0..=across {
                    let offset = (2.0 * k as f32 / across as f32 - 1.0) * span;
                    let p = center + offset * side;
                    let rapid = self.desc.rapids.iter().fold(0.0_f32, |v, &[x, z, radius]| {
                        // Unbroken moving lace anchors to contact, and fans out downstream.
                        let rel = p - Vec2::new(x, z);
                        let along = rel.dot(dir);
                        let lateral = rel.dot(side);
                        let mask = if self.desc.flow_cues {
                            stone_wake(along, lateral, radius)
                        } else {
                            let stretch = if along > 0.0 { 2.8 } else { 1.0 };
                            let d = (along / stretch).hypot(lateral);
                            1.0 - smooth(radius * 0.2, radius, d)
                        };
                        v.max(mask)
                    });
                    vertices.push(RiverSurfaceVertex {
                        pos: [p.x, level, p.y],
                        depth: (level - ground(p.x, p.y)).max(0.0),
                        shore_dist: width - offset.abs(),
                        flow: (dir * self.desc.flow_mps).to_array(),
                        directional_cues: self.desc.flow_cues,
                        rapid,
                    });
                    if row > 0 && k < across {
                        let a = (row - 1) * (across + 1) + k;
                        let b = a + across + 1;
                        indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
                    }
                }
                row += 1;
            }
        }
        mesh
    }
}
