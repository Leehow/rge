//! Hemi-octahedral impostors baked from a LOD0 mesh (P-8).
//!
//! The CPU bake lives in the pure `agf-wb-impostor` stage crate (WBC slice 5) and is
//! re-exported here. This module only keeps the disk cache: stage crates cannot touch
//! the filesystem.

pub use agf_wb_impostor::{
    bake, bake_key, frame_basis, frame_dir,
    hemi_oct_decode, hemi_oct_encode, hue_jitter, impostor_mesh, top_view,
};

#[deprecated(note = "moved to agf_wb_impostor::ImpostorAtlas; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ImpostorAtlas = agf_wb_impostor::ImpostorAtlas;

#[deprecated(note = "moved to agf_wb_impostor::ImpostorSettings; removed at WBC s6 or showcase S03, whichever comes first")]
pub type ImpostorSettings = agf_wb_impostor::ImpostorSettings;

#[deprecated(note = "moved to agf_wb_impostor::TopView; removed at WBC s6 or showcase S03, whichever comes first")]
pub type TopView = agf_wb_impostor::TopView;

#[deprecated(note = "moved to agf_wb_impostor::BAKE_VERSION; removed at WBC s6 or showcase S03, whichever comes first")]
pub const BAKE_VERSION: u32 = agf_wb_impostor::BAKE_VERSION;

use agf_geom::mesh::Mesh;
use agf_wb_impostor::{decode_atlas, encode_atlas};
use anyhow::{Context, Result};
use std::{fs, io::Write, path::Path};

/// [`agf_wb_impostor::bake`] through `<cache_dir>/<bake_key>.imp`; a missing or mismatching file is rebaked
/// and written atomically.
pub fn cached_bake(mesh: &Mesh, s: &agf_wb_impostor::ImpostorSettings, cache_dir: &Path) -> Result<(agf_wb_impostor::ImpostorAtlas, bool)> {
    let path = cache_dir.join(format!("{}.imp", agf_wb_impostor::bake_key(mesh, s)));
    if let Ok(bytes) = fs::read(&path)
        && let Some(a) = decode_atlas(&bytes, s)
    {
        return Ok((a, true));
    }
    let a = agf_wb_impostor::bake(mesh, s);
    fs::create_dir_all(cache_dir).with_context(|| format!("create {}", cache_dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(cache_dir)?;
    tmp.write_all(&encode_atlas(&a))?;
    if let Err(err) = tmp.persist(&path) {
        let mut settled = fs::read(&path).ok().and_then(|b| decode_atlas(&b, s)).is_some();
        for _ in 0..8 {
            if settled {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            settled = fs::read(&path).ok().and_then(|b| decode_atlas(&b, s)).is_some();
        }
        if !settled {
            return Err(err).with_context(|| format!("write {}", path.display()));
        }
    }
    Ok((a, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_geom::mesh::Material;
    use std::sync::Arc;

    fn tree() -> Mesh {
        let mats = crate::tree_growth::GrowthMaterials {
            bark: Material { base: [0.3, 0.25, 0.2, 1.0], ..Default::default() },
            bark_tile_m: 1.0,
            card: Arc::new(crate::tree_gen::leaf_card(None, 64, 10, 1, [60, 110, 40])),
            card_normal: None,
        };
        let p = crate::tree_growth::TreeParams::preset("oak").unwrap();
        crate::tree_growth::build(&p, 4, 0, &mats).mesh
    }

    #[test]
    fn bake_is_deterministic_cached_and_covers_the_crown() {
        let m = tree();
        let s = agf_wb_impostor::ImpostorSettings { frames: 4, frame_px: 32 };
        let a = agf_wb_impostor::bake(&m, &s);
        let b = agf_wb_impostor::bake(&m, &s);
        assert_eq!(a.albedo.rgba, b.albedo.rgba);
        assert_eq!(a.normal_depth.rgba, b.normal_depth.rgba);
        assert_eq!(a.albedo.width, 128);
        // Every frame shows the tree: 10..80 % coverage (sphere-framed, so never full).
        for j in 0..4 {
            for i in 0..4 {
                let mut cov = 0;
                for y in 0..32 {
                    for x in 0..32 {
                        let o = (((j * 32 + y) * 128 + i * 32 + x) * 4 + 3) as usize;
                        cov += u32::from(a.albedo.rgba[o] > 127);
                    }
                }
                let f = cov as f32 / 1024.0;
                assert!((0.08..0.8).contains(&f), "frame {i},{j} coverage {f}");
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let (c1, hit1) = cached_bake(&m, &s, tmp.path()).unwrap();
        let (c2, hit2) = cached_bake(&m, &s, tmp.path()).unwrap();
        assert!(!hit1 && hit2);
        assert_eq!(c1.albedo.rgba, c2.albedo.rgba);
        assert_eq!(c1.radius, c2.radius);
        // A different mesh has a different key.
        let other = crate::tree_growth::build(
            &crate::tree_growth::TreeParams::preset("birch").unwrap(),
            4,
            0,
            &crate::tree_growth::GrowthMaterials {
                bark: Material::default(),
                bark_tile_m: 1.0,
                card: Arc::new(crate::tree_gen::leaf_card(None, 64, 10, 1, [60, 110, 40])),
                card_normal: None,
            },
        )
        .mesh;
        assert_ne!(agf_wb_impostor::bake_key(&m, &s), agf_wb_impostor::bake_key(&other, &s));
        let im = agf_wb_impostor::impostor_mesh(&a, m.bounds).unwrap();
        assert_eq!(im.bounds, m.bounds);
        assert_eq!(im.parts[0].material.impostor, 4);
    }
}
