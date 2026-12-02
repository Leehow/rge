//! Row-major terrain height grid (moved from `agf-assets::terrain_gen`, WBC slice 1).
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Heightfield {
    pub resolution: u32,
    pub size_m: f32,
    pub heights: Vec<f32>,
}

impl Heightfield {
    #[inline]
    pub fn cell_m(&self) -> f32 {
        self.size_m / (self.resolution - 1) as f32
    }

    /// Stored terrain height in metres at zero-based grid column `x` and row `z`.
    /// Indices must be within the grid. This lookup does not clamp or interpolate.
    /// Use [`Self::height_at`] for clamped, bilinear sampling at world coordinates in metres.
    #[inline]
    pub fn at(&self, x: usize, z: usize) -> f32 {
        self.heights[z * self.resolution as usize + x]
    }

    /// Bilinear height at world (x, z); positions outside the terrain clamp to the edge.
    #[inline]
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let max = (self.resolution - 1) as f32;
        let gx = ((x / self.size_m + 0.5) * max).clamp(0., max);
        let gz = ((z / self.size_m + 0.5) * max).clamp(0., max);
        let (x0, z0) = ((gx as usize).min(self.resolution as usize - 2), (gz as usize).min(self.resolution as usize - 2));
        let (u, v) = (gx - x0 as f32, gz - z0 as f32);
        let top = self.at(x0, z0) * (1. - u) + self.at(x0 + 1, z0) * u;
        let bot = self.at(x0, z0 + 1) * (1. - u) + self.at(x0 + 1, z0 + 1) * u;
        top * (1. - v) + bot * v
    }

    /// Unit surface normal (central differences over one cell).
    pub fn normal_at(&self, x: f32, z: f32) -> [f32; 3] {
        let e = self.cell_m();
        let dx = (self.height_at(x + e, z) - self.height_at(x - e, z)) / (2. * e);
        let dz = (self.height_at(x, z + e) - self.height_at(x, z - e)) / (2. * e);
        let len = (dx * dx + 1. + dz * dz).sqrt();
        [-dx / len, 1. / len, -dz / len]
    }

    pub fn slope_deg_at(&self, x: f32, z: f32) -> f32 {
        self.normal_at(x, z)[1].clamp(-1., 1.).acos().to_degrees()
    }

    pub fn content_hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.resolution.to_le_bytes());
        h.update(self.size_m.to_le_bytes());
        for v in &self.heights {
            h.update(v.to_le_bytes());
        }
        hex(&h.finalize())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
