//! CPU content validation, project resolution, and map coordinates.
pub mod project;
use anyhow::{Result, ensure};
pub use project::Project;
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
struct Bounds {
    min_u: f32,
    min_v: f32,
    max_u: f32,
    max_v: f32,
}
#[derive(Deserialize)]
struct Document {
    scene_id: String,
    bounds: Bounds,
    grid: Grid,
}
#[derive(Deserialize)]
struct Grid {
    cell_size: f32,
    origin: Point,
}
#[derive(Deserialize)]
struct Point {
    u: f32,
    v: f32,
}
pub struct Map {
    pub id: String,
    pub bounds: [f32; 4],
    pub origin: [f32; 2],
    pub cell_size: f32,
}
impl Map {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let v = serde_json::from_slice(bytes)?;
        project::validate(&v)?;
        Self::from_scene(&v)
    }
    pub fn from_scene(v: &Value) -> Result<Self> {
        ensure!(v["kind"] == "scene", "expected scene");
        let d: Document = serde_json::from_value(v.clone())?;
        let b = d.bounds;
        let g = d.grid;
        ensure!(
            b.min_u < b.max_u && b.min_v < b.max_v && g.cell_size > 0.,
            "invalid map bounds or grid"
        );
        Ok(Self {
            id: d.scene_id,
            bounds: [b.min_u, b.min_v, b.max_u, b.max_v],
            origin: [g.origin.u, g.origin.v],
            cell_size: g.cell_size,
        })
    }
    pub fn grid_range(&self) -> Result<([i32; 2], [i32; 2])> {
        let mut lo = [0; 2];
        let mut hi = [0; 2];
        for a in 0..2 {
            let l = ((self.bounds[a] - self.origin[a]) / self.cell_size).floor();
            let h = ((self.bounds[2 + a] - self.origin[a]) / self.cell_size).ceil();
            ensure!(
                l >= -16_777_216. && h <= 16_777_216. && h > l,
                "grid outside representable range"
            );
            lo[a] = l as i32;
            hi[a] = h as i32;
        }
        ensure!(
            i64::from(hi[0] - lo[0]) * i64::from(hi[1] - lo[1]) <= 1_000_000,
            "map exceeds cell budget"
        );
        Ok((lo, hi))
    }
}

pub mod model;
pub mod weather_masks;
pub mod model_library;
pub mod asset_roles;
pub mod budget;
pub mod asset_resolve;
pub mod project_assets;
pub mod asset_pack;
#[deprecated(note = "moved to agf_wb_kit::lod; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod lod;
pub mod light_rig;
pub mod hdri;
pub mod skinned_glb;
pub mod anim_glb;
pub mod actor_rig;

pub mod audio;
pub mod cook;
mod files;
pub mod inspect;
pub mod mat_gen;
pub mod mesh_gen;
pub mod pbr_library;
pub mod props;
#[deprecated(note = "moved to agf_wb_scatter::scatter; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod scatter;
pub mod surface;
pub mod tree_gen;
pub mod tree_growth;
pub mod impostor;
pub mod grass_cards;
pub mod recipe;
mod rig;
pub mod synth;
pub mod tiled;
pub mod ui_tools;
pub mod building_style;
pub mod arch_fortress;
pub mod arch_hero;
pub mod arch_kit;
pub mod arch_lint;
pub mod arch_massing;
pub mod arch_nav;
pub mod arch_openings;
pub mod arch_plan;
pub mod arch_silhouette;
pub mod arch_site;
pub mod arch_workflow;
pub mod compound;
pub mod compound_draw;
pub mod composition;
pub mod kit;
#[deprecated(note = "moved to agf_wb_kit::kit_build; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_build;
#[deprecated(note = "moved to agf_wb_kit::kit_frame; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_frame;
#[deprecated(note = "moved to agf_wb_kit::kit_gallery; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_gallery;
#[deprecated(note = "moved to agf_wb_kit::kit_masonry; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_masonry;
#[deprecated(note = "moved to agf_wb_kit::kit_mesh; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_mesh;
#[deprecated(note = "moved to agf_wb_kit::kit_openings; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_openings;
#[deprecated(note = "moved to agf_wb_kit::kit_roof; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_roof;
#[deprecated(note = "moved to agf_wb_kit::kit_texel; removed at WBC s6 or showcase S03, whichever comes first")]
pub mod kit_texel;
pub mod village_gen;
pub mod world;
pub mod world_cinematic;
pub mod forest;
pub mod forest_canopy;
pub mod ground;
pub mod terrain_gen;

static SOURCE_CHECKOUT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// A source-built executable can be relinked against a cached asset library
/// from a different checkout. Resolve development files from the executable's
/// own build, while keeping installed kits relocatable.
pub fn use_source_checkout(manifest_dir: &str) {
    let _ = SOURCE_CHECKOUT.set(std::path::Path::new(manifest_dir).join("../.."));
}

/// Installed developer distributions keep their fixtures relative to the CLI executable.
pub fn tools_root() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let installed = dir.join("share/agf");
        if installed
            .join("schemas/agf-test-v0.1.schema.json")
            .is_file()
        {
            return installed;
        }
    }
    SOURCE_CHECKOUT
        .get()
        .cloned()
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}
