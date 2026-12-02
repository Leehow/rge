//! Growth-rule tree species for the client (P-8, docs/08 §8.3g): resolves world-file species to
//! [`TreeParams`], dresses them with the scanned bark and leaf / needle atlases, and builds per
//! variant the LOD chain `[full, reduced cards, crown proxy, impostor]`. Meshes are cached per
//! process; impostor atlases are baked on the CPU from LOD0 and cached on disk by content hash
//! (`target/world-cache/impostors/`).
use crate::world_scatter::ScatterGroup;
use agf_assets::{
    impostor::cached_bake,
    pbr_library::Library,
    tree_gen::{self, LeafAtlas},
    tree_growth::{self, CardLayout, GrowthMaterials, TreeParams, TreeStats},
    world::{TreeLodDesc, TreesDesc},
};
use agf_core::mesh::{Image, Material, Mesh};
use agf_wb_impostor::{BAKE_VERSION, ImpostorSettings, impostor_mesh};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

/// Composited leaf-cluster card size (texels).
const CARD_SIZE: u32 = 512;

/// Distance LOD settings (from `trees.lod`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeLod {
    /// Ends of mesh LOD 0, 1, 2; the impostor draws beyond the last.
    pub distances_m: [f32; 3],
    pub cull_m: f32,
    pub fade_m: f32,
    pub impostor: ImpostorSettings,
}
impl Default for TreeLod {
    fn default() -> Self {
        Self::from_desc(&TreeLodDesc::default())
    }
}
impl TreeLod {
    pub fn from_desc(d: &TreeLodDesc) -> Self {
        Self {
            distances_m: d.distances_m.map(|v| v as f32),
            cull_m: d.cull_m as f32,
            fade_m: d.impostor.fade_m as f32,
            impostor: ImpostorSettings { frames: d.impostor.frames, frame_px: d.impostor.frame_px },
        }
    }
    /// `ScatterGroup::switch_m` for the 4-level chain.
    pub fn switch_m(&self) -> Vec<f32> {
        vec![self.distances_m[0], self.distances_m[1], self.distances_m[2], self.cull_m]
    }
}

pub struct SpeciesVariant {
    /// `[LOD0, LOD1, crown proxy, impostor]`.
    pub lods: Vec<Arc<Mesh>>,
    pub stats: [TreeStats; 3],
    pub seed: u64,
    /// The impostor came from the disk cache.
    pub impostor_cached: bool,
}

pub struct Species {
    pub id: String,
    pub params: TreeParams,
    pub variants: Vec<SpeciesVariant>,
    pub lod: TreeLod,
    pub build_ms: f64,
    pub bake_ms: f64,
}

impl std::fmt::Debug for Species {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Species").field("id", &self.id).field("variants", &self.variants.len()).finish()
    }
}

impl Species {
    /// One scatter group per variant with the species' switch distances and cross-fade.
    pub fn groups(&self) -> Vec<ScatterGroup> {
        self.groups_with(self.lod.switch_m())
    }
    pub fn groups_with(&self, switch_m: Vec<f32>) -> Vec<ScatterGroup> {
        self.variants
            .iter()
            .enumerate()
            .map(|(idx, v)| ScatterGroup {
                lods: v.lods.clone(),
                switch_m: switch_m.clone(),
                fade_last_m: self.lod.fade_m,
                label: Some(format!("tree:{}#{idx}", self.id)),
                is_tree: true,
            })
            .collect()
    }
    pub fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "variants": self.variants.iter().map(|v| serde_json::json!({
                "seed": v.seed,
                "nodes": v.stats[0].nodes,
                "tips": v.stats[0].tips,
                "cards_per_lod": [v.stats[0].cards, v.stats[1].cards, v.stats[2].cards],
                "triangles_per_lod": v.stats.iter().map(|s| s.bark_triangles + s.leaf_triangles).chain([2]).collect::<Vec<_>>(),
                "impostor_cached": v.impostor_cached,
            })).collect::<Vec<_>>(),
            "build_ms": (self.build_ms * 10.0).round() / 10.0,
            "impostor_bake_ms": (self.bake_ms * 10.0).round() / 10.0,
        })
    }
}

/// Species `id` from the world's `trees.species`, else a built-in preset of that name.
pub fn resolve_params(trees: Option<&TreesDesc>, id: &str) -> Result<TreeParams> {
    let id = trees.map_or(id, |t| t.seasonal(id));
    if let Some(v) = trees.and_then(|t| t.species.get(id)) {
        return TreeParams::from_value(v).with_context(|| format!("tree species `{id}`"));
    }
    TreeParams::preset(id).with_context(|| format!("unknown tree species `{id}` (not in trees.species, not a preset: {})", tree_growth::PRESETS.join(", ")))
}

fn bark_material(p: &TreeParams, pbr: Option<&Library>) -> Result<(Material, f32)> {
    if let Some(lib) = pbr
        && let Some(set) = lib.role(&p.bark.role, crate::scanned_materials::MATERIAL_TEXTURE_SIZE)?
    {
        return Ok((
            Material {
                texture: Some(Arc::clone(&set.albedo)),
                maps: [Some(Arc::clone(&set.normal)), Some(Arc::clone(&set.arm)), Some(Arc::clone(&set.arm)), None],
                metallic: 1.0,
                roughness: 1.0,
                ..Default::default()
            },
            set.world_size_m,
        ));
    }
    Ok((Material { base: [0.20, 0.15, 0.11, 1.0], metallic: 0.0, roughness: 0.9, ..Default::default() }, 1.0))
}

/// The variant's card texture: a composited leaf cluster (cluster layout) or the needle atlas.
fn card(p: &TreeParams, seed: u64, pbr: Option<&Library>) -> Result<(Arc<Image>, Option<Arc<Image>>)> {
    let f = &p.foliage;
    match f.layout {
        CardLayout::Cluster => {
            let set = match pbr {
                Some(lib) => lib.role(&f.atlas, 1024)?,
                None => None,
            };
            let atlas = set.as_ref().map(|s| LeafAtlas { image: &s.albedo, cols: f.atlas_grid[0], rows: f.atlas_grid[1], normal: Some(&s.normal) });
            let (albedo, normal) = tree_gen::leaf_card_maps(atlas.as_ref(), CARD_SIZE, f.leaves_per_card, seed, [96, 132, 64]);
            Ok((Arc::new(albedo), set.as_ref().map(|_| Arc::new(normal))))
        }
        CardLayout::Sprig => match pbr.map(|l| l.role(&f.atlas, 1024)).transpose()?.flatten() {
            Some(set) => Ok((Arc::clone(&set.albedo), Some(Arc::clone(&set.normal)))),
            None => Ok((Arc::new(tree_gen::needle_card(512, 160, seed, [60, 92, 52])), None)),
        },
    }
}

fn cache() -> &'static Mutex<HashMap<String, Arc<Species>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<Species>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Deterministic seed base for a species id.
fn id_seed(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

fn variant_seeds(id: &str, variants: u32) -> Vec<u64> {
    (0..variants.max(1) as usize)
        .map(|i| id_seed(id).wrapping_add(i as u64 * 7919))
        .collect()
}

/// Complete cache key covering all inputs that affect [`species_with`]: root/`base_dir`,
/// `cache_dir`, `id`, `season`, variant count + per-variant seeds, full `TreeParams`, exact
/// `TreeLod` bits, `agf_wb_impostor::BAKE_VERSION`, and PBR library manifest + role file hashes.
pub(crate) fn cache_key(
    id: &str,
    params: &TreeParams,
    variants: u32,
    lod: &TreeLod,
    pbr: Option<&Library>,
    base_dir: Option<&Path>,
    season: Option<&str>,
) -> Result<String> {
    let key = serde_json::json!({
        "base_dir": base_dir.map(crate::cache_check::canonical_path),
        "cache_dir": crate::cache_check::canonical_path(&crate::world_builder::cache_dir()),
        "id": id,
        "season": season,
        "variants": variants.max(1),
        "seeds": variant_seeds(id, variants),
        "params": serde_json::to_value(params)?,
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
        "pbr_manifest": pbr.map(Library::manifest_fingerprint),
        "pbr_bark": pbr.map(|l| l.role_fingerprint(&params.bark.role)),
        "pbr_foliage": pbr.map(|l| l.role_fingerprint(&params.foliage.atlas)),
    });
    Ok(key.to_string())
}

/// Build `variants` variants of species `id` directly without consulting or updating the cache.
pub(crate) fn build_species_uncached(
    id: &str,
    params: &TreeParams,
    variants: u32,
    lod: &TreeLod,
    pbr: Option<&Library>,
) -> Result<Arc<Species>> {
    let start = std::time::Instant::now();
    let bark = bark_material(params, pbr)?;
    let cache_dir = crate::world_builder::cache_dir().join("impostors");
    let mut bake_ms = 0.0;
    let mut out = Vec::new();
    // Heights vary a little per variant around the species height.
    const HEIGHT_MUL: [f32; 8] = [1.0, 0.9, 1.1, 0.95, 1.05, 0.85, 1.15, 1.0];
    for (i, seed) in variant_seeds(id, variants).into_iter().enumerate() {
        let mut p = params.clone();
        p.height_m *= HEIGHT_MUL[i % HEIGHT_MUL.len()];
        let (card, card_normal) = card(&p, seed, pbr)?;
        let mats = GrowthMaterials { bark: bark.0.clone(), bark_tile_m: bark.1, card, card_normal };
        let sk = tree_growth::skeleton(&p, seed);
        let built: Vec<_> = (0..tree_growth::MESH_LODS).map(|l| tree_growth::build_from(&sk, &p, seed, l, &mats)).collect();
        let stats = [built[0].stats, built[1].stats, built[2].stats];
        let mut lods: Vec<Arc<Mesh>> = built.into_iter().map(|b| Arc::new(b.mesh)).collect();
        let t = std::time::Instant::now();
        let (atlas, cached) = cached_bake(&lods[0], &lod.impostor, &cache_dir)?;
        bake_ms += t.elapsed().as_secs_f64() * 1000.0;
        lods.push(Arc::new(impostor_mesh(&atlas, lods[0].bounds)?));
        out.push(SpeciesVariant { lods, stats, seed, impostor_cached: cached });
    }
    Ok(Arc::new(Species {
        id: id.to_owned(),
        params: params.clone(),
        variants: out,
        lod: *lod,
        build_ms: start.elapsed().as_secs_f64() * 1000.0,
        bake_ms,
    }))
}

/// Build (or fetch) `variants` variants of species `id` with explicit PBR library, project root,
/// and season context.
pub(crate) fn species_with(
    id: &str,
    params: &TreeParams,
    variants: u32,
    lod: &TreeLod,
    pbr: Option<&Library>,
    base_dir: Option<&Path>,
    season: Option<&str>,
) -> Result<Arc<Species>> {
    let key = cache_key(id, params, variants, lod, pbr, base_dir, season)?;
    if let Some(s) = cache().lock().unwrap().get(&key) {
        return Ok(Arc::clone(s));
    }
    let s = build_species_uncached(id, params, variants, lod, pbr)?;
    let stored = crate::cache_check::insert_checked(
        cache(),
        "tree_species::species",
        key,
        s,
        |a, b| crate::cache_check::diff_species("species", a, b),
    );
    Ok(stored)
}

/// Build (or fetch) `variants` variants of species `id`.
pub fn species(id: &str, params: &TreeParams, variants: u32, lod: &TreeLod) -> Result<Arc<Species>> {
    let pbr = Library::current();
    species_with(id, params, variants, lod, pbr.as_deref(), None, None)
}

#[cfg(test)]
pub(crate) fn insert_for_test(key: String, value: Arc<Species>) -> Arc<Species> {
    crate::cache_check::insert_checked(
        cache(),
        "tree_species::species",
        key,
        value,
        |a, b| crate::cache_check::diff_species("species", a, b),
    )
}

/// Remove cached species entries matching `canon_base_dir` or `old_pbr_manifest_fp`.
pub(crate) fn invalidate_cache_matching(
    canon_base_dir: Option<&str>,
    old_pbr_manifest_fp: Option<&str>,
) -> usize {
    let mut guard = cache().lock().unwrap();
    let before = guard.len();
    guard.retain(|k, _| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(k) else {
            return true;
        };
        let base_hit = canon_base_dir.is_some_and(|b| v["base_dir"].as_str() == Some(b));
        let pbr_hit = old_pbr_manifest_fp.is_some_and(|fp| v["pbr_manifest"].as_str() == Some(fp));
        !(base_hit || pbr_hit)
    });
    before - guard.len()
}

/// Every built species (for reports).
pub fn built_species() -> Vec<Arc<Species>> {
    let mut v: Vec<Arc<Species>> = cache().lock().unwrap().values().cloned().collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}
