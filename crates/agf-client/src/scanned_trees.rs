//! Ready-made (imported) trees as growth-tree [`Species`] (ADR-023, docs/12 §8): each variant of
//! a project asset carries its stored LOD chain (`asset-import`: quadric wood, baked foliage
//! cards, wind `uv1`) and an offline-baked impostor. The result plugs into every place that
//! takes a species (patch tree slots, `generator: tree` scatter rules) with the same LOD switch
//! distances and impostor cross-fade, so swapping procedural for imported trees is a policy
//! decision, not a scene edit.
//!
//! The requested species height is honoured by scaling (policy `match_height`, default on); the
//! stored impostor is used when its settings match the world's, otherwise the LOD0 mesh is baked
//! through the P-8 cache like a generated tree.
use crate::tree_species::{Species, SpeciesVariant, TreeLod};
use agf_assets::{
    impostor::cached_bake,
    model_library::ModelLibrary,
    tree_growth::{TreeParams, TreeStats},
};
use agf_core::mesh::Mesh;
use agf_wb_impostor::{BAKE_VERSION, ImpostorAtlas, impostor_mesh};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

fn cache() -> &'static Mutex<HashMap<String, Arc<Species>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<Species>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn scale_bounds(m: &mut Mesh, s: f32) {
    for b in m.bounds.iter_mut() {
        for v in b.iter_mut() {
            *v *= s;
        }
    }
}

fn tris(m: &Mesh) -> usize {
    m.parts.iter().map(|p| p.indices.len() / 3).sum()
}

/// Complete cache key covering all inputs that affect [`species_with`]: root/`base_dir`,
/// library directory, manifest + pack content hash, live on-disk hashes of all listed model/shared
/// files, `ids`, `species_id`, `season`, full `TreeParams`, `match_height`, exact `TreeLod` bits,
/// and `agf_wb_impostor::BAKE_VERSION`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cache_key(
    lib: &ModelLibrary,
    ids: &[String],
    species_id: &str,
    params: &TreeParams,
    match_height: bool,
    lod: &TreeLod,
    base_dir: Option<&Path>,
    season: Option<&str>,
) -> Result<String> {
    let entries: Vec<String> = ids
        .iter()
        .map(|id| lib.entry_fingerprint(id))
        .collect::<Result<_>>()?;
    let key = serde_json::json!({
        "base_dir": base_dir.map(crate::cache_check::canonical_path),
        "lib_dir": crate::cache_check::canonical_path(&lib.dir),
        "cache_dir": crate::cache_check::canonical_path(&crate::world_builder::cache_dir()),
        "manifest": lib.manifest_fingerprint(),
        "ids": ids,
        "entries": entries,
        "species_id": species_id,
        "season": season,
        "params": serde_json::to_value(params)?,
        "match_height": match_height,
        "lod_bits": [
            lod.distances_m[0].to_bits(),
            lod.distances_m[1].to_bits(),
            lod.distances_m[2].to_bits(),
            lod.cull_m.to_bits(),
            lod.fade_m.to_bits(),
            lod.impostor.frames,
            lod.impostor.frame_px,
        ],
        "impostor_bake_version": BAKE_VERSION,
    });
    Ok(key.to_string())
}

/// Build imported-tree species directly without consulting or updating the cache.
pub(crate) fn build_species_uncached(
    lib: &ModelLibrary,
    ids: &[String],
    species_id: &str,
    params: &TreeParams,
    match_height: bool,
    lod: &TreeLod,
) -> Result<Arc<Species>> {
    let start = std::time::Instant::now();
    let mut bake_ms = 0.0;
    let mut variants = Vec::new();
    let cache_dir = crate::world_builder::cache_dir().join("impostors");
    for id in ids {
        let e = lib.entry(id)?;
        ensure!(!e.variants.is_empty(), "asset {id} has no stored LOD variants (not imported as a tree)");
        for (vi, v) in e.variants.iter().enumerate() {
            let mut meshes: Vec<Mesh> = v.lods.iter().map(|l| lib.load_stored(id, &l.node)).collect::<Result<_>>().with_context(|| format!("asset {id} variant {}", v.name))?;
            let h0 = meshes[0].bounds[1][1] - meshes[0].bounds[0][1];
            let s = if match_height && h0 > 0.1 { params.height_m / h0 } else { 1.0 };
            for m in &mut meshes {
                scale_bounds(m, s);
            }
            let stats_of = |m: &Mesh| {
                let (mut bark, mut leaf, mut cards) = (0, 0, 0);
                for p in &m.parts {
                    if p.material.foliage {
                        leaf += p.indices.len() / 3;
                        cards += p.indices.len() / 6;
                    } else {
                        bark += p.indices.len() / 3;
                    }
                }
                TreeStats { nodes: 0, tips: 0, cards, bark_triangles: bark, leaf_triangles: leaf }
            };
            let stats = [0, 1, 2].map(|i| stats_of(&meshes[i.min(meshes.len() - 1)]));
            // Exactly three mesh levels for the species LOD switch: repeat the coarsest if the
            // import kept fewer.
            while meshes.len() < 3 {
                let last = meshes.last().unwrap();
                meshes.push(Mesh {
                    rig: None,
                    parts: last.parts.iter().map(|p| agf_core::mesh::Part { weather_masks: p.weather_masks.clone(), vertices: p.vertices.clone(), indices: p.indices.clone(), material: p.material.clone() }).collect(),
                    bounds: last.bounds,
                    casts_shadow: last.casts_shadow,
                    shadow_lod: last.shadow_lod,
                    asset_category: last.asset_category,
                });
            }
            meshes.truncate(3);
            let t = std::time::Instant::now();
            let stored = v.impostor.as_ref().filter(|i| i.frames == lod.impostor.frames && i.frame_px == lod.impostor.frame_px && i.bake_version == BAKE_VERSION);
            let (atlas, cached) = match stored {
                Some(i) => {
                    let img = |rel: &str| -> Result<Arc<agf_core::mesh::Image>> { Ok(Arc::new(agf_assets::model::image(&lib.read(id, rel)?)?)) };
                    (
                        ImpostorAtlas { settings: lod.impostor, center: i.center.map(|c| c * s), radius: i.radius * s, albedo: img(&i.albedo)?, normal_depth: img(&i.normal_depth)? },
                        true,
                    )
                }
                None => cached_bake(&meshes[0], &lod.impostor, &cache_dir)?,
            };
            bake_ms += t.elapsed().as_secs_f64() * 1000.0;
            let mut lods: Vec<Arc<Mesh>> = meshes.into_iter().map(Arc::new).collect();
            let imp = impostor_mesh(&atlas, lods[0].bounds)?;
            lods.push(Arc::new(imp));
            debug_assert!(tris(&lods[0]) >= tris(&lods[1]));
            variants.push(SpeciesVariant { lods, stats, seed: vi as u64, impostor_cached: cached });
        }
    }
    ensure!(!variants.is_empty(), "no tree variants in {}", ids.join(", "));
    Ok(Arc::new(Species {
        id: format!("{species_id} <- imported {}", ids.join("+")),
        params: params.clone(),
        variants,
        lod: *lod,
        build_ms: start.elapsed().as_secs_f64() * 1000.0,
        bake_ms,
    }))
}

/// Species `species_id` built from imported assets `ids` of `lib` with explicit project root and
/// season context.
#[allow(clippy::too_many_arguments)]
pub(crate) fn species_with(
    lib: &ModelLibrary,
    ids: &[String],
    species_id: &str,
    params: &TreeParams,
    match_height: bool,
    lod: &TreeLod,
    base_dir: Option<&Path>,
    season: Option<&str>,
) -> Result<Arc<Species>> {
    let key = cache_key(lib, ids, species_id, params, match_height, lod, base_dir, season)?;
    if let Some(s) = cache().lock().unwrap().get(&key) {
        return Ok(Arc::clone(s));
    }
    let s = build_species_uncached(lib, ids, species_id, params, match_height, lod)?;
    let stored = crate::cache_check::insert_checked(
        cache(),
        "scanned_trees::species",
        key,
        s,
        |a, b| crate::cache_check::diff_species("species", a, b),
    );
    Ok(stored)
}

/// Species `species_id` built from the imported assets `ids` of `lib` (every variant of each).
pub fn species(lib: &ModelLibrary, ids: &[String], species_id: &str, params: &TreeParams, match_height: bool, lod: &TreeLod) -> Result<Arc<Species>> {
    species_with(lib, ids, species_id, params, match_height, lod, None, None)
}

#[cfg(test)]
pub(crate) fn insert_for_test(key: String, value: Arc<Species>) -> Arc<Species> {
    crate::cache_check::insert_checked(
        cache(),
        "scanned_trees::species",
        key,
        value,
        |a, b| crate::cache_check::diff_species("species", a, b),
    )
}

/// Remove cached scanned-tree entries matching `canon_base_dir`, `canon_lib_dir`, or
/// `old_manifest_fp`.
pub(crate) fn invalidate_cache_matching(
    canon_base_dir: Option<&str>,
    canon_lib_dir: Option<&str>,
    old_manifest_fp: Option<&str>,
) -> usize {
    let mut guard = cache().lock().unwrap();
    let before = guard.len();
    guard.retain(|k, _| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(k) else {
            return true;
        };
        let base_hit = canon_base_dir.is_some_and(|b| v["base_dir"].as_str() == Some(b));
        let lib_hit = canon_lib_dir.is_some_and(|l| v["lib_dir"].as_str() == Some(l));
        let manifest_hit = old_manifest_fp.is_some_and(|fp| v["manifest"].as_str() == Some(fp));
        !(base_hit || lib_hit || manifest_hit)
    });
    before - guard.len()
}

/// Every imported-tree species built in this process (reports and the tree ablation).
pub fn built() -> Vec<Arc<Species>> {
    let mut v: Vec<Arc<Species>> = cache().lock().unwrap().values().cloned().collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}
