//! Pure serializable builtin-patch and composite ground field data (WBC slice 2).
//!
//! Replaces `BuiltinPatch.height: fn(f32, f32) -> f32` and `&dyn Fn` ground callbacks with plain
//! data so stage inputs are `Serialize + DeserializeOwned` (docs/research/wbc-stage-keys.md R2).
use crate::{relief::ReliefDesc, rivervale};
use agf_geom::Heightfield;
use serde::{Deserialize, Serialize};

/// Metres the near field is sunk below an authored mesh terrain inside its rect (beyond an
/// exact-height margin at the edge), so the hidden heightfield never shadows the mesh.
pub const PATCH_SINK_M: f32 = 3.0;
/// Near-field cells along the inside of a patch rect that keep the exact patch height (the
/// chunked terrain's triangles that straddle the rect edge must not dip).
pub const PATCH_EXACT_CELLS: f32 = 8.0;

/// Known compiled-in authored ground patches (data-only identifier replacing a function pointer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuiltinPatchKind {
    RivervaleVillage,
}

impl BuiltinPatchKind {
    pub fn from_source(source: &str) -> Option<Self> {
        match source {
            "builtin:rivervale-village" => Some(Self::RivervaleVillage),
            _ => None,
        }
    }

    /// XZ rect covered by the patch's own triangle-mesh terrain and water.
    pub fn mesh_rect(self) -> [f32; 4] {
        match self {
            Self::RivervaleVillage => {
                let h = rivervale::WORLD_HALF;
                [-h, -h, h, h]
            }
        }
    }

    /// Exact ground height of the authored terrain (metres) before relief.
    pub fn height_at(self, x: f32, z: f32) -> f32 {
        match self {
            Self::RivervaleVillage => rivervale::height_at(x, z),
        }
    }
}

/// Active authored patch ground parameters (pure data; no client scene builder or fn pointers).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundPatch {
    pub kind: BuiltinPatchKind,
    pub rect: [f32; 4],
    pub blend: [f32; 2],
    pub relief: Vec<ReliefDesc>,
}

impl GroundPatch {
    /// The patch's exact ground including the world file's relief.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let h = self.kind.height_at(x, z);
        h + rivervale::relief_at(&self.relief, x, z, h)
    }

    pub fn outside_distance(&self, x: f32, z: f32) -> f32 {
        let [x0, z0, x1, z1] = self.rect;
        let dx = (x0 - x).max(x - x1).max(0.0);
        let dz = (z0 - z).max(z - z1).max(0.0);
        (dx * dx + dz * dz).sqrt()
    }

    pub fn inside_distance(&self, x: f32, z: f32) -> f32 {
        let [x0, z0, x1, z1] = self.rect;
        (x - x0).min(x1 - x).min(z - z0).min(z1 - z)
    }
}

/// Composite world ground: exact patch height inside the patch rect, near heightfield outside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundField {
    pub near: Heightfield,
    pub patch: Option<GroundPatch>,
}

impl GroundField {
    pub fn height(&self, x: f32, z: f32) -> f32 {
        match &self.patch {
            Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
            _ => self.near.height_at(x, z),
        }
    }
}
