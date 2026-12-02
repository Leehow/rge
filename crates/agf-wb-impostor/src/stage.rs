//! Pure WBC `impostor` stage entry (docs/research/wbc-stage-keys.md §4.3).
//!
//! One LOD0 mesh plus [`crate::ImpostorSettings`] in, one atlas and its content key out.
//! No file IO: the caller in `agf-assets` still owns `cached_bake`.

use crate::raster::{ImpostorAtlas, ImpostorSettings, bake, bake_key};
use agf_geom::mesh::Mesh;
use serde::{Deserialize, Serialize};

/// Pure input for one impostor block. `mesh` is the normalised LOD0 the bake already reads.
#[derive(Debug, Serialize, Deserialize)]
pub struct ImpostorBakeInput {
    pub mesh: Mesh,
    pub settings: ImpostorSettings,
}

/// Atlas plus the key `cached_bake` uses for its file name.
pub struct ImpostorBakeOutput {
    pub atlas: ImpostorAtlas,
    pub key: String,
}

/// Bake `input` on the CPU. Thread count does not change the atlas: frames are sorted
/// back into hemi-oct order before sky occlusion.
pub fn run_impostor_bake(input: &ImpostorBakeInput) -> ImpostorBakeOutput {
    let atlas = bake(&input.mesh, &input.settings);
    let key = bake_key(&input.mesh, &input.settings);
    ImpostorBakeOutput { atlas, key }
}
