//! Turns `agf-world/0.1` scatter rules into instanced shapes: resolves each rule's source (prop
//! library tags / asset ids, the tree generator), runs [`agf_wb_scatter::scatter`] against the
//! world's ground, buildings, roads and obstacles, and keeps the instances with their LOD chain
//! so the shapes can be rebuilt per camera (distance LOD + cull, equal meshes kept adjacent so
//! the renderer draws them as instanced batches).
use agf_assets::{
    model_library::{self, ModelLibrary},
    pbr_library::Library,
    props::{PropLibrary, PropMesh, PropSourceEntry},
    world::TreesDesc,
};
use agf_wb_scatter::{DensityMap, Instance, Obstacle, ScatterDesc, ScatterSource, ScatterWorld, Scatterer, Variant};
use agf_core::{Placement, Shape, mesh::Mesh};
use anyhow::{Context, Result, bail};
use glam::{Mat4, Quat, Vec3};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

/// One drawable variant: its LOD meshes (index 0 nearest).
#[derive(Clone)]
pub struct ScatterGroup {
    pub lods: Vec<Arc<Mesh>>,
    /// `lods[i]` is used while the camera is closer than `switch_m[i]`; beyond the last entry the
    /// instance is culled. Empty = always `lods[0]`, never culled.
    pub switch_m: Vec<f32>,
    /// > 0: the last LOD (an impostor) cross-fades in over this many metres before its switch
    /// distance, drawn together with the previous LOD (complementary dither via tint alpha).
    pub fade_last_m: f32,
    /// Optional human-readable asset identifier for tooling and budget lint (not hashed into digests).
    pub label: Option<String>,
    /// True when this group represents a tree species (growth-rule or scanned tree).
    pub is_tree: bool,
}

#[derive(Clone)]
pub struct ScatterItem {
    pub group: usize,
    pub model: Mat4,
    pub pos: Vec3,
    pub tint: [f32; 4],
}

/// All scattered instances of a world.
#[derive(Clone, Default)]
pub struct ScatterLayer {
    pub groups: Vec<ScatterGroup>,
    pub items: Vec<ScatterItem>,
}

impl ScatterLayer {
    /// Shapes for a camera at `eye` (`None`: coarsest LOD, nothing culled), grouped by mesh.
    pub fn shapes(&self, eye: Option<Vec3>) -> Vec<Shape> {
        let mut out: Vec<Shape> = Vec::with_capacity(self.items.len());
        let shape = |mesh: &Arc<Mesh>, it: &ScatterItem, alpha: f32| {
            let [min, max] = mesh.bounds;
            Shape {
                placement: Placement { mesh: Some(Arc::clone(mesh)), model: it.model, ..Default::default() },
                min,
                max,
                color: [it.tint[0], it.tint[1], it.tint[2], it.tint[3] * alpha],
                object: None,
                cell: None,
            }
        };
        for it in &self.items {
            let g = &self.groups[it.group];
            let n = g.lods.len();
            let (lod, d) = match eye {
                None => (n - 1, f32::INFINITY),
                Some(e) if !g.switch_m.is_empty() => {
                    let d = it.pos.distance(e);
                    match g.switch_m.iter().position(|s| d < *s) {
                        Some(i) => (i.min(n - 1), d),
                        None => continue,
                    }
                }
                Some(_) => (0, 0.0),
            };
            if g.fade_last_m > 0.0 && n >= 2 && lod == n - 2 && g.switch_m.len() >= n - 1 {
                let end = g.switch_m[n - 2];
                let t = ((d - (end - g.fade_last_m)) / g.fade_last_m).clamp(0.0, 1.0);
                if t > 0.0 {
                    out.push(shape(&g.lods[n - 2], it, 1.0 - t));
                    out.push(shape(&g.lods[n - 1], it, t));
                    continue;
                }
            }
            out.push(shape(&g.lods[lod], it, 1.0));
        }
        // Equal meshes adjacent (instanced batches), in a stable order: rank by first appearance
        // in the group/LOD lists, not by allocation address (which differs per process and made
        // the shape order of two identical builds differ).
        let mut rank: HashMap<usize, usize> = HashMap::new();
        for g in &self.groups {
            for m in &g.lods {
                let n = rank.len();
                rank.entry(Arc::as_ptr(m) as usize).or_insert(n);
            }
        }
        out.sort_by_key(|s| s.placement.mesh.as_ref().map_or(0, |m| rank.get(&(Arc::as_ptr(m) as usize)).map_or(usize::MAX, |r| r + 1)));
        out
    }

    /// Unify distinct `Arc<Mesh>` allocations in `self.groups` that have byte-for-byte identical
    /// content so instanced batching and [`Self::shapes`] order never depend on whether two rules
    /// received separate allocations from concurrent builds.
    pub fn dedup_equal_meshes(&mut self) {
        let mut ptr_hash: HashMap<usize, [u8; 32]> = HashMap::new();
        let mut by_hash: HashMap<[u8; 32], Vec<Arc<Mesh>>> = HashMap::new();
        for g in &mut self.groups {
            for m in &mut g.lods {
                let ptr = Arc::as_ptr(m) as usize;
                let h = *ptr_hash
                    .entry(ptr)
                    .or_insert_with(|| crate::cache_check::mesh_content_hash(m));
                let bucket = by_hash.entry(h).or_default();
                if let Some(existing) = bucket.iter().find(|e| {
                    Arc::ptr_eq(e, m)
                        || crate::cache_check::diff_mesh("scatter_dedup", e, m).is_none()
                }) {
                    if !Arc::ptr_eq(existing, m) {
                        *m = Arc::clone(existing);
                    }
                } else {
                    bucket.push(Arc::clone(m));
                }
            }
        }
    }
}

/// Decoded prop LOD chains (index 0 nearest), keyed by full input fingerprint.
fn prop_cache() -> &'static Mutex<HashMap<String, Vec<Arc<Mesh>>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<Arc<Mesh>>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn current_model_library_slot() -> &'static Mutex<Option<((String, String), Arc<ModelLibrary>)>> {
    static L: OnceLock<Mutex<Option<((String, String), Arc<ModelLibrary>)>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Drop the cached default model library so the next load re-opens from disk.
pub(crate) fn invalidate_current_model_library() {
    *current_model_library_slot().lock().unwrap() = None;
}

/// Current default scanned-model library, automatically reloading if `manifest.json` (or
/// `AGF_MODEL_LIBRARY`) changed on disk.
fn current_model_library() -> Option<Arc<ModelLibrary>> {
    let dir = model_library::library_dir();
    let raw = std::fs::read(dir.join("manifest.json")).ok()?;
    let key = (
        crate::cache_check::canonical_path(&dir),
        crate::cache_check::sha256_hex(&raw),
    );
    let slot = current_model_library_slot();
    if let Some((cached_key, cached_lib)) = slot.lock().unwrap().as_ref()
        && *cached_key == key
    {
        return Some(Arc::clone(cached_lib));
    }
    let lib = Arc::new(ModelLibrary::open(&dir).ok()?);
    *slot.lock().unwrap() = Some((key, Arc::clone(&lib)));
    Some(lib)
}

/// Build (or fetch) the mesh of library prop `id`, with scanned materials bound when the PBR
/// library is present.
pub fn prop_mesh(lib: &PropLibrary, id: &str) -> Result<Arc<Mesh>> {
    Ok(Arc::clone(&prop_lods(lib, id)?[0]))
}

const SCANNED_PRESET_ROLES: &[&str] = &[
    "mat:tudor_plaster",
    "mat:dark_timber",
    "mat:fieldstone_wall",
    "mat:slate_roof",
    "mat:thatch_roof",
    "mat:rough_bark",
    "mat:boulder",
];

fn recipe_scanned_roles(lib: &PropLibrary, recipe_rel: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(lib.dir.join(recipe_rel)) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut roles: Vec<String> = v
        .get("scanned")
        .and_then(Value::as_object)
        .map(|m| {
            m.values()
                .filter_map(|b| b.get("role").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    roles.sort();
    roles.dedup();
    roles
}

/// Complete cache key covering all inputs that affect [`prop_lods_with`]: root/`base_dir`, prop
/// library root + manifest + on-disk source file hashes, `id`, model library manifest + entry file
/// hashes (for `Model` props), and PBR library manifest + bound role hashes (for `Recipe` props).
pub(crate) fn prop_lods_cache_key(
    lib: &PropLibrary,
    id: &str,
    models: Option<&ModelLibrary>,
    pbr: Option<&Library>,
    base_dir: Option<&Path>,
) -> Result<String> {
    let prop_entry = lib.entry_fingerprint(id)?;
    let source_extra = match &lib.entry(id)?.source {
        PropSourceEntry::Model { model, node } => serde_json::json!({
            "kind": "model",
            "model": model,
            "node": node,
            "model_lib_dir": models.map(|m| crate::cache_check::canonical_path(&m.dir)),
            "model_entry": models.map(|m| m.entry_fingerprint(model).unwrap_or_else(|_| "missing".into())),
        }),
        PropSourceEntry::Recipe { recipe, .. } => {
            let mut roles: Vec<String> = SCANNED_PRESET_ROLES.iter().map(|s| (*s).to_owned()).collect();
            roles.extend(recipe_scanned_roles(lib, recipe));
            roles.sort();
            roles.dedup();
            let role_fps: Vec<(String, String)> = match pbr {
                Some(p) => roles.into_iter().map(|r| {
                    let fp = p.role_fingerprint(&r);
                    (r, fp)
                }).collect(),
                None => Vec::new(),
            };
            serde_json::json!({
                "kind": "recipe",
                "material_tex_size": crate::scanned_materials::MATERIAL_TEXTURE_SIZE,
                "pbr_manifest": pbr.map(Library::manifest_fingerprint),
                "pbr_roles": role_fps,
            })
        }
        PropSourceEntry::Glb { .. } => serde_json::json!({ "kind": "glb" }),
    };
    let key = serde_json::json!({
        "base_dir": base_dir.map(crate::cache_check::canonical_path),
        "prop_lib_dir": crate::cache_check::canonical_path(&lib.dir),
        "id": id,
        "prop_entry": prop_entry,
        "source_extra": source_extra,
    });
    Ok(key.to_string())
}

/// Build prop LOD chain directly without consulting or updating the cache.
pub(crate) fn build_prop_lods_uncached(
    lib: &PropLibrary,
    id: &str,
    models: Option<&ModelLibrary>,
    pbr: Option<&Library>,
) -> Result<Vec<Arc<Mesh>>> {
    let lods: Vec<Mesh> = match lib.load(id)? {
        PropMesh::Glb { bytes } => vec![agf_assets::model::load(&bytes, Some(0), |_| bail!("prop {id}: external GLB buffers are not supported"))?],
        PropMesh::Model { model, node } => {
            let models = models.context("scanned model library (assets/models) is missing or invalid")?;
            let mesh = models.load(&model, node.as_deref()).with_context(|| format!("prop {id}"))?;
            agf_wb_kit::lod::chain(mesh)
        }
        PropMesh::Recipe { recipe, scanned } => {
            let built = agf_assets::mesh_gen::build_glb(&recipe).with_context(|| format!("build prop {id}"))?;
            let mut mesh = agf_assets::model::load(&built.glb_bytes, Some(0), |_| bail!("unexpected external buffer"))?;
            crate::scanned_materials::apply_with(&recipe, &mut mesh, pbr)?;
            // build_glb emits one primitive per used material, in name order.
            let mut names: Vec<&String> = recipe.parts.iter().map(|p| &p.material).collect();
            names.sort();
            names.dedup();
            for (name, part) in names.into_iter().zip(&mut mesh.parts) {
                if recipe.parts.iter().any(|p| {
                    &p.material == name
                        && matches!(&p.shape, agf_assets::mesh_gen::ShapeOp::Cloth { .. })
                }) {
                    part.material.wind_sway = agf_core::mesh::WindSway::HangingCloth;
                }
                let Some(pbr) = pbr else { continue };
                let Some(b) = scanned.get(name) else { continue };
                let Some(set) = pbr.role(&b.role, crate::scanned_materials::MATERIAL_TEXTURE_SIZE)? else { continue };
                crate::scanned_materials::bind_part(part, &set, Arc::clone(&set.albedo), 1.0 / set.world_size_m);
                let a = part.material.base[3];
                part.material.base = [b.tint[0], b.tint[1], b.tint[2], a];
            }
            vec![mesh]
        }
    };
    Ok(lods.into_iter().map(Arc::new).collect())
}

/// LOD chain of library prop `id` with explicit model/PBR libraries and project root.
pub(crate) fn prop_lods_with(
    lib: &PropLibrary,
    id: &str,
    models: Option<&ModelLibrary>,
    pbr: Option<&Library>,
    base_dir: Option<&Path>,
) -> Result<Vec<Arc<Mesh>>> {
    let key = prop_lods_cache_key(lib, id, models, pbr, base_dir)?;
    if let Some(m) = prop_cache().lock().unwrap().get(&key) {
        return Ok(m.clone());
    }
    let lods = build_prop_lods_uncached(lib, id, models, pbr)?;
    let stored = crate::cache_check::insert_checked(
        prop_cache(),
        "world_scatter::prop_lods",
        key,
        lods,
        |a, b| crate::cache_check::diff_mesh_vec("prop_lods", a, b),
    );
    Ok(stored)
}

pub(crate) fn prop_lods_in(lib: &PropLibrary, id: &str, base_dir: Option<&Path>) -> Result<Vec<Arc<Mesh>>> {
    let models = current_model_library();
    let pbr = Library::current();
    prop_lods_with(lib, id, models.as_deref(), pbr.as_deref(), base_dir)
}

/// LOD chain of library prop `id`: scanned models get vertex-clustered LODs
/// ([`agf_wb_kit::lod::chain`]); recipes and GLBs are a single level.
pub fn prop_lods(lib: &PropLibrary, id: &str) -> Result<Vec<Arc<Mesh>>> {
    prop_lods_in(lib, id, None)
}

#[cfg(test)]
pub(crate) fn insert_prop_lods_for_test(key: String, value: Vec<Arc<Mesh>>) -> Vec<Arc<Mesh>> {
    crate::cache_check::insert_checked(
        prop_cache(),
        "world_scatter::prop_lods",
        key,
        value,
        |a, b| crate::cache_check::diff_mesh_vec("prop_lods", a, b),
    )
}

/// Shared cold/hot adapter; counts distinguish the CPU placements from installed mesh instances.
pub(crate) fn add_configured_river_stones(
    layer: &mut ScatterLayer,
    river: Option<&agf_wb_river::RiverChannel>,
    ground: impl Fn(f32, f32) -> f32,
) -> Result<Option<(usize, usize)>> {
    let Some(river) = river.filter(|r| r.has_stones()) else {
        return Ok(None);
    };
    let placements = river.place_stones(ground);
    Ok(Some((placements.len(), append_river_stones(layer, &placements)?)))
}

/// Append instanced rounded river boulders and shallow bed/shore cobbles & pebbles from the
/// built-in scanned prop library into `layer`. Returns the number of placed instances.
fn append_river_stones(
    layer: &mut ScatterLayer,
    placements: &[agf_wb_river::RiverStonePlacement],
) -> Result<usize> {
    if placements.is_empty() {
        return Ok(0);
    }
    let Ok(lib) = PropLibrary::open_default() else {
        return Ok(0);
    };
    const BOULDER_IDS: &[&str] = &[
        "scan-boulder-01",
        "scan-mossy-rock-01",
        "scan-mossy-rock-04",
        "scan-mossy-rock-07",
        "scan-mossy-rock-10",
    ];
    const PEBBLE_IDS: &[&str] = &[
        "scan-stone-07",
        "scan-mossy-rock-02",
        "scan-mossy-rock-03",
        "scan-mossy-rock-05",
        "scan-mossy-rock-06",
        "scan-mossy-rock-08",
        "scan-mossy-rock-09",
        "scan-mossy-rock-11",
        "scan-mossy-rock-12",
        "scan-mossy-rock-13",
    ];
    let mut load_groups = |ids: &[&str], switch_m: Vec<f32>| -> Vec<(usize, f32, f32)> {
        let mut out = Vec::new();
        for id in ids {
            if let Ok(lods) = prop_lods(&lib, id) {
                let [lo, hi] = lods[0].bounds;
                let h = (hi[1] - lo[1]).max(0.05);
                let gidx = layer.groups.len();
                layer.groups.push(ScatterGroup {
                    lods,
                    switch_m: switch_m.clone(),
                    fade_last_m: 0.0,
                    label: Some(format!("river_stone:{id}")),
                    is_tree: false,
                });
                out.push((gidx, lo[1], h));
            }
        }
        out
    };
    let boulders = load_groups(BOULDER_IDS, vec![60.0, 140.0, 260.0]);
    let pebbles = load_groups(PEBBLE_IDS, vec![35.0, 85.0, 160.0]);
    let mut placed = 0usize;
    for p in placements {
        let pool = if p.kind == 0 && !boulders.is_empty() {
            &boulders
        } else if !pebbles.is_empty() {
            &pebbles
        } else {
            &boulders
        };
        if pool.is_empty() {
            continue;
        }
        let (group, y_lo, raw_h) = pool[p.variant % pool.len()];
        let sy = p.height_m / raw_h;
        // Slightly broader in XZ than Y so stones read as water-worn rounded river cobbles.
        let sxz = sy * if p.kind == 0 { 1.18 } else { 1.32 };
        let rot = Quat::from_euler(glam::EulerRot::YXZ, p.yaw, p.tilt[0], p.tilt[1]);
        let y = p.pos[1] - y_lo * sy - p.height_m * p.sink_frac;
        let model = Mat4::from_scale_rotation_translation(
            Vec3::new(sxz, sy, sxz),
            rot,
            Vec3::new(p.pos[0], y, p.pos[2]),
        );
        layer.items.push(ScatterItem {
            group,
            model,
            pos: Vec3::from_array(p.pos),
            tint: p.tint,
        });
        placed += 1;
    }
    if placed > 0 {
        layer.dedup_equal_meshes();
    }
    Ok(placed)
}

/// Scanned props carrying any of `tags`, each at LOD `lod` (clamped to its chain), with their
/// pick weights. Empty when the prop or model library is unavailable (callers keep their
/// generated fallback).
pub fn scanned_meshes_for_tags(tags: &[&str], lod: usize) -> Vec<(Arc<Mesh>, f32)> {
    let Ok(lib) = PropLibrary::open_default() else { return Vec::new() };
    let tags: Vec<String> = tags.iter().map(|t| (*t).to_owned()).collect();
    lib.with_any_tag(&tags)
        .into_iter()
        .filter(|id| lib.is_scanned(id))
        .filter_map(|id| {
            let lods = prop_lods(&lib, id).ok()?;
            Some((Arc::clone(&lods[lod.min(lods.len() - 1)]), lib.entry(id).ok()?.weight))
        })
        .collect()
}

/// Ground footprint of prop `id`: the manifest value, or for scanned models 80% of the
/// imported bounds (scans have irregular outlines; neighbours may tuck in).
fn prop_footprint(lib: &PropLibrary, id: &str, mesh: &Mesh) -> Result<[f32; 2]> {
    if let Some(f) = lib.entry(id)?.footprint_m {
        return Ok(f);
    }
    let [lo, hi] = mesh.bounds;
    Ok([((hi[0] - lo[0]) * 0.8).max(0.05), ((hi[2] - lo[2]) * 0.8).max(0.05)])
}

fn grass_cache() -> &'static Mutex<HashMap<String, Vec<(Arc<Mesh>, f32)>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<(Arc<Mesh>, f32)>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn grass_specs(species: &str) -> Result<&'static [(u32, u32, f32, f32, f32, [f32; 3])]> {
    // (blades, stalks, lean, width m, height m, tint) per variant.
    match species {
        "meadow" => Ok(&[
            (34, 0, 0.5, 0.75, 0.42, [0.50, 0.56, 0.36]),
            (28, 3, 0.45, 0.7, 0.62, [0.56, 0.58, 0.38]),
            (40, 0, 0.6, 0.9, 0.34, [0.44, 0.52, 0.32]),
        ]),
        "reed" => Ok(&[
            (30, 2, 0.22, 0.6, 1.05, [0.52, 0.55, 0.36]),
            (26, 4, 0.28, 0.7, 0.85, [0.58, 0.56, 0.38]),
        ]),
        other => anyhow::bail!("grass species `{other}` has no implementation (known: meadow, reed)"),
    }
}

fn grass_variant_seeds(species: &str, count: usize) -> Vec<u64> {
    (0..count)
        .map(|i| 77 + i as u64 * 131 + species.len() as u64)
        .collect()
}

/// Complete cache key covering all inputs that affect [`grass_groups_with`]: root/`base_dir`,
/// `species`, per-variant seeds, PBR library manifest hash, and `card:grass` / `card:weeds`
/// content hashes.
pub(crate) fn grass_groups_cache_key(
    species: &str,
    pbr: &Library,
    base_dir: Option<&Path>,
) -> Result<String> {
    let specs = grass_specs(species)?;
    let key = serde_json::json!({
        "base_dir": base_dir.map(crate::cache_check::canonical_path),
        "species": species,
        "seeds": grass_variant_seeds(species, specs.len()),
        "pbr_manifest": pbr.manifest_fingerprint(),
        "card_grass": pbr.role_fingerprint("card:grass"),
        "card_weeds": pbr.role_fingerprint("card:weeds"),
    });
    Ok(key.to_string())
}

/// Build grass tuft variants directly without consulting or updating the cache.
pub(crate) fn build_grass_groups_uncached(
    species: &str,
    pbr: Option<&Library>,
) -> Result<Option<Vec<(Arc<Mesh>, f32)>>> {
    use agf_assets::grass_cards::{self, Atlas, STALK_CELLS, STRAND_CELLS};
    let Some(lib) = pbr else { return Ok(None) };
    let (Some(strands), weeds) = (lib.role("card:grass", 1024)?, lib.role("card:weeds", 1024)?) else {
        return Ok(None);
    };
    let blade = Atlas { albedo: &strands.albedo, normal: Some(&strands.normal), cells: &STRAND_CELLS };
    let stalk = weeds.as_ref().map(|w| Atlas { albedo: &w.albedo, normal: Some(&w.normal), cells: &STALK_CELLS });
    let specs = grass_specs(species)?;
    let seeds = grass_variant_seeds(species, specs.len());
    let out: Vec<(Arc<Mesh>, f32)> = specs
        .iter()
        .zip(seeds)
        .map(|(&(blades, stalks, lean, w, h, tint), seed)| {
            let maps = grass_cards::tuft_card(&blade, stalk.as_ref(), 512, blades, stalks, lean, seed);
            let mesh = grass_cards::tuft_mesh(grass_cards::tuft_material(&maps, tint), w, h, seed);
            (Arc::new(mesh), w * 0.45)
        })
        .collect();
    Ok(Some(out))
}

/// Grass tuft variants for `species` (`meadow` or `reed`) with explicit PBR library and project root.
pub(crate) fn grass_groups_with(
    species: &str,
    pbr: Option<&Library>,
    base_dir: Option<&Path>,
) -> Result<Option<Vec<(Arc<Mesh>, f32)>>> {
    let Some(lib) = pbr else { return Ok(None) };
    if lib.role_fingerprint("card:grass") == "none" {
        return Ok(None);
    }
    let key = grass_groups_cache_key(species, lib, base_dir)?;
    if let Some(v) = grass_cache().lock().unwrap().get(&key) {
        return Ok(Some(v.clone()));
    }
    let Some(out) = build_grass_groups_uncached(species, Some(lib))? else {
        return Ok(None);
    };
    let stored = crate::cache_check::insert_checked(
        grass_cache(),
        "world_scatter::grass_groups",
        key,
        out,
        |a, b| crate::cache_check::diff_grass_groups("grass_groups", a, b),
    );
    Ok(Some(stored))
}

/// Grass tuft variants for `species` (`meadow` or `reed`) composited from the scanned blade
/// atlases (`card:grass`, `card:weeds`); `None` when the atlases are absent.
fn grass_groups(species: &str, base_dir: Option<&Path>) -> Result<Option<Vec<(Arc<Mesh>, f32)>>> {
    let pbr = Library::current();
    grass_groups_with(species, pbr.as_deref(), base_dir)
}

/// Remove cached prop LOD entries matching `canon_base_dir`, `canon_prop_lib_dir`,
/// `canon_model_lib_dir`, or `old_pbr_manifest_fp`.
pub(crate) fn invalidate_prop_lods_matching(
    canon_base_dir: Option<&str>,
    canon_prop_lib_dir: Option<&str>,
    canon_model_lib_dir: Option<&str>,
    old_pbr_manifest_fp: Option<&str>,
) -> usize {
    let mut guard = prop_cache().lock().unwrap();
    let before = guard.len();
    guard.retain(|k, _| {
        let Ok(v) = serde_json::from_str::<Value>(k) else {
            return true;
        };
        let base_hit = canon_base_dir.is_some_and(|b| v["base_dir"].as_str() == Some(b));
        let prop_hit = canon_prop_lib_dir.is_some_and(|p| v["prop_lib_dir"].as_str() == Some(p));
        let model_hit = canon_model_lib_dir
            .is_some_and(|m| v["source_extra"]["model_lib_dir"].as_str() == Some(m));
        let pbr_hit = old_pbr_manifest_fp
            .is_some_and(|fp| v["source_extra"]["pbr_manifest"].as_str() == Some(fp));
        !(base_hit || prop_hit || model_hit || pbr_hit)
    });
    before - guard.len()
}

/// Remove cached grass group entries matching `canon_base_dir` or `old_pbr_manifest_fp`.
pub(crate) fn invalidate_grass_groups_matching(
    canon_base_dir: Option<&str>,
    old_pbr_manifest_fp: Option<&str>,
) -> usize {
    let mut guard = grass_cache().lock().unwrap();
    let before = guard.len();
    guard.retain(|k, _| {
        let Ok(v) = serde_json::from_str::<Value>(k) else {
            return true;
        };
        let base_hit = canon_base_dir.is_some_and(|b| v["base_dir"].as_str() == Some(b));
        let pbr_hit = old_pbr_manifest_fp.is_some_and(|fp| v["pbr_manifest"].as_str() == Some(fp));
        !(base_hit || pbr_hit)
    });
    before - guard.len()
}

#[cfg(test)]
pub(crate) fn insert_grass_groups_for_test(
    key: String,
    value: Vec<(Arc<Mesh>, f32)>,
) -> Vec<(Arc<Mesh>, f32)> {
    crate::cache_check::insert_checked(
        grass_cache(),
        "world_scatter::grass_groups",
        key,
        value,
        |a, b| crate::cache_check::diff_grass_groups("grass_groups", a, b),
    )
}

struct Resolved {
    variants: Vec<Variant>,
    groups: Vec<ScatterGroup>,
    tree: bool,
}

/// `lod_distances_m` as switch distances: entry i ends LOD i (clamped to the coarsest LOD) and
/// the last entry culls.
fn switch_distances(rule: &ScatterDesc) -> Vec<f32> {
    rule.lod_distances_m.iter().map(|v| *v as f32).collect()
}

/// Scatter variants and LOD groups for resolved picks.
fn from_picks(rule: &ScatterDesc, picks: Vec<crate::world_assets::Pick>) -> Result<Resolved> {
    if picks.is_empty() {
        bail!("no installed asset resolves for this rule");
    }
    let mut variants = Vec::new();
    let mut groups = Vec::new();
    for p in picks {
        let [lo, hi] = p.lods[0].bounds;
        let fp = p.footprint.unwrap_or([((hi[0] - lo[0]) * 0.8).max(0.05), ((hi[2] - lo[2]) * 0.8).max(0.05)]);
        variants.push(Variant { footprint: fp, weight: p.weight });
        groups.push(ScatterGroup {
            lods: p.lods,
            switch_m: switch_distances(rule),
            fade_last_m: 0.0,
            label: Some(format!("scatter:{}:{}", rule.id, p.id)),
            is_tree: false,
        });
    }
    Ok(Resolved { variants, groups, tree: false })
}

fn resolve(rule: &ScatterDesc, lib: Option<&PropLibrary>, trees: Option<&TreesDesc>, assets: &crate::world_assets::WorldAssets) -> Result<Resolved> {
    let prop_ids: Vec<String> = match (&rule.source, &rule.tags) {
        (Some(ScatterSource::Generator { generator, params }), _) if generator == "grass" => {
            let species = params.get("species").and_then(Value::as_str).unwrap_or("meadow");
            // Role `ground:<species>`: an imported ground cover wins over the tuft generator
            // when the policy order puts it first.
            let (_, picks) = assets.picks(&format!("scatter `{}`", rule.id), &format!("ground:{species}"), lib)?;
            if let Some(p) = picks {
                return from_picks(rule, p);
            }
            let Some(tufts) = grass_groups(species, Some(&assets.base_dir))? else {
                bail!("grass cards need the scanned blade atlases (card:grass) in assets/pbr");
            };
            let variants = tufts.iter().map(|(_, fp)| Variant { footprint: [*fp, *fp], weight: 1.0 }).collect();
            let groups = tufts
                .into_iter()
                .enumerate()
                .map(|(idx, (m, _))| ScatterGroup {
                    lods: vec![m],
                    switch_m: switch_distances(rule),
                    fade_last_m: 0.0,
                    label: Some(format!("scatter:{}:grass_{species}#{idx}", rule.id)),
                    is_tree: false,
                })
                .collect();
            return Ok(Resolved { variants, groups, tree: false });
        }
        (Some(ScatterSource::Generator { generator, params }), _) => {
            if generator != "tree" {
                bail!("generator `{generator}` has no implementation (known: tree, grass)");
            }
            // Growth-rule trees (P-8): species from `trees.species` or a preset; `conifer` is
            // the legacy name of the pine preset.
            let id = match params.get("species").and_then(Value::as_str).unwrap_or("pine") {
                "conifer" => "pine",
                other => other,
            };
            let tree_params = crate::tree_species::resolve_params(trees, id)?;
            let lod = trees.map(|t| crate::tree_species::TreeLod::from_desc(&t.lod)).unwrap_or_default();
            let n = params
                .get("variants")
                .and_then(Value::as_u64)
                .map(|v| v as u32)
                .or(trees.map(|t| t.variants))
                .unwrap_or(3);
            let sp = assets.tree_species(&format!("scatter `{}`", rule.id), trees, id, n, &lod)?;
            // A rule's own 4 distances (LOD0, LOD1, proxy, cull) override the world's; with any
            // other count its last entry still culls.
            let switch = match rule.lod_distances_m.len() {
                4 => switch_distances(rule),
                0 => lod.switch_m(),
                _ => {
                    let cull = *rule.lod_distances_m.last().unwrap() as f32;
                    let mut sw = lod.switch_m();
                    sw[3] = cull;
                    for v in sw.iter_mut().take(3) {
                        *v = v.min(cull);
                    }
                    sw
                }
            };
            let groups = sp.groups_with(switch);
            let fp = (tree_params.trunk_radius_m * 3.0).max(0.6);
            return Ok(Resolved { variants: vec![Variant { footprint: [fp, fp], weight: 1.0 }; groups.len()], groups, tree: true });
        }
        (Some(ScatterSource::Asset { asset }), _) => vec![asset.clone()],
        (None, tags) => {
            // Each tag is role `prop:<tag>`, resolved in the policy order (ready-made first;
            // recipes only for tags nothing ready-made fills). Picks of all tags are merged.
            let mut picks: Vec<crate::world_assets::Pick> = Vec::new();
            for t in tags {
                let (_, p) = assets.picks(&format!("scatter `{}` tag `{t}`", rule.id), &format!("prop:{t}"), lib)?;
                for p in p.unwrap_or_default() {
                    if !picks.iter().any(|q| q.id == p.id) {
                        picks.push(p);
                    }
                }
            }
            if picks.is_empty() {
                bail!("no installed asset carries any of the tags {tags:?}");
            }
            return from_picks(rule, picks);
        }
    };
    let lib = lib.context("prop library missing")?;
    let mut variants = Vec::new();
    let mut groups = Vec::new();
    for id in &prop_ids {
        let e = lib.entry(id)?;
        let lods = prop_lods_in(lib, id, Some(&assets.base_dir))?;
        variants.push(Variant { footprint: prop_footprint(lib, id, &lods[0])?, weight: e.weight });
        groups.push(ScatterGroup {
            lods,
            switch_m: switch_distances(rule),
            fade_last_m: 0.0,
            label: Some(format!("scatter:{}:{id}", rule.id)),
            is_tree: false,
        });
    }
    Ok(Resolved { variants, groups, tree: false })
}

fn load_density_map(rule: &ScatterDesc, base_dir: &Path) -> Result<Option<DensityMap>> {
    let Some(d) = &rule.density_map else { return Ok(None) };
    let path = base_dir.join(&d.path);
    let img = image::open(&path).with_context(|| format!("density map {}", path.display()))?.to_luma8();
    Ok(Some(DensityMap {
        width: img.width(),
        height: img.height(),
        values: img.into_raw(),
        rect: d.rect_m.map(|v| v as f32),
    }))
}

/// Deterministic per-instance hash in [0, 1).
fn hash01(i: usize, salt: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    (x & 0xffffff) as f32 / 16_777_216.0
}

/// Run every rule. Returns the layer, per-rule stats, and diagnostics for rules that could not
/// be built (the rest still are).
pub fn build_scatter(
    rules: &[ScatterDesc],
    world: ScatterWorld<'_>,
    world_seed: u64,
    base_dir: &Path,
    trees: Option<&TreesDesc>,
    assets: &crate::world_assets::WorldAssets,
) -> Result<(ScatterLayer, Value, Vec<String>)> {
    let lib = match PropLibrary::open_default() {
        Ok(l) => Some(l),
        Err(e) if rules.iter().any(|r| r.source.is_none()) => return Err(e),
        Err(_) => None,
    };
    let mut layer = ScatterLayer::default();
    let mut stats = serde_json::Map::new();
    let mut diagnostics = Vec::new();
    let mut scatterer = Scatterer::new(world);
    for rule in rules {
        let start = std::time::Instant::now();
        let resolved = match resolve(rule, lib.as_ref(), trees, assets) {
            Ok(r) => r,
            Err(e) => {
                diagnostics.push(format!("scatter `{}`: {e:#}; not built", rule.id));
                continue;
            }
        };
        let map = load_density_map(rule, base_dir)?;
        let instances: Vec<Instance> = scatterer.run(rule, &resolved.variants, map.as_ref(), world_seed)?;
        let base = layer.groups.len();
        layer.groups.extend(resolved.groups);
        let mut per_variant = vec![0usize; resolved.variants.len()];
        for (i, inst) in instances.iter().enumerate() {
            per_variant[inst.variant] += 1;
            let pos = Vec3::from(inst.pos);
            // Trees sink a little so the root flare meets sloped ground.
            let sink = if resolved.tree { 0.25 * inst.scale } else { 0.0 };
            let model = Mat4::from_translation(pos - Vec3::Y * sink)
                * Mat4::from_quat(Quat::from_array(inst.rotation))
                * Mat4::from_scale(Vec3::splat(inst.scale));
            let v = hash01(i, rule.id.len() as u32 * 131 + base as u32);
            let tint = if resolved.tree {
                [0.86 + v * 0.2, 0.9 + v * 0.16, 0.86 + v * 0.14, 1.0]
            } else {
                let g = 0.9 + v * 0.14;
                [g, g, g * 0.98, 1.0]
            };
            layer.items.push(ScatterItem { group: base + inst.variant, model, pos, tint });
        }
        stats.insert(
            rule.id.clone(),
            json!({"instances": instances.len(), "variants": per_variant, "rejected": scatterer.rejected, "ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0}),
        );
    }
    layer.dedup_equal_meshes();
    Ok((layer, Value::Object(stats), diagnostics))
}

/// Per-rule cached output for incremental scatter layer hot-edits.
#[derive(Clone)]
pub struct CachedScatterRule {
    pub rule: ScatterDesc,
    pub groups: Vec<ScatterGroup>,
    pub items: Vec<ScatterItem>,
    pub footprints: Vec<Obstacle>,
    pub bbox: Option<[f32; 4]>,
    pub stats: Value,
    pub diagnostic: Option<String>,
    pub group_base: usize,
    /// Fingerprint of project/pack/library inputs at build time so pack hot-edits invalidate reuse.
    pub asset_fingerprint: String,
}

#[derive(Clone, Default)]
pub struct ScatterRuleCache {
    pub rules: Vec<CachedScatterRule>,
}

fn footprints_bbox(footprints: &[Obstacle]) -> Option<[f32; 4]> {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for f in footprints {
        let r = f.half[0].hypot(f.half[1]);
        lo[0] = lo[0].min(f.center[0] - r);
        lo[1] = lo[1].min(f.center[1] - r);
        hi[0] = hi[0].max(f.center[0] + r);
        hi[1] = hi[1].max(f.center[1] + r);
    }
    (!footprints.is_empty()).then_some([lo[0], lo[1], hi[0], hi[1]])
}

fn rule_region(rule: &ScatterDesc, world_bounds: [f32; 4]) -> [f32; 4] {
    rule.region_m
        .map(|r| r.map(|v| v as f32))
        .unwrap_or(world_bounds)
}

fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

/// Summary of an incremental scatter rebuild.
#[derive(Clone, Debug, Default)]
pub struct IncrementalScatterReport {
    pub rebuilt: Vec<String>,
    pub reused: Vec<String>,
}

/// Returns `true` when `rule` is a grass generator scatter rule (`source.generator == "grass"`).
pub fn is_grass_scatter_rule(rule: &ScatterDesc) -> bool {
    matches!(
        &rule.source,
        Some(ScatterSource::Generator { generator, .. }) if generator == "grass"
    )
}

/// Returns `true` when `rule` should be skipped by the CPU/WBC scatter stage because opt-in GPU
/// compute scatter owns grass for this world or rule.
pub fn rule_skipped_for_gpu_scatter(rule: &ScatterDesc, world_gpu_scatter: bool) -> bool {
    is_grass_scatter_rule(rule) && (world_gpu_scatter || rule.gpu_scatter)
}

/// Deterministic scatter stage cache key recording both the rule definition and the opt-in
/// `gpu_scatter` switch (world-level and rule-level) so WBC/incremental scatter stages invalidate
/// cleanly when `gpu_scatter` toggles.
pub fn scatter_stage_cache_key(
    rule: &ScatterDesc,
    world_gpu_scatter: bool,
    world_seed: u64,
    asset_fp: &str,
) -> String {
    serde_json::json!({
        "rule": rule,
        "world_gpu_scatter": world_gpu_scatter,
        "rule_gpu_scatter": rule.gpu_scatter,
        "skipped_for_gpu_scatter": rule_skipped_for_gpu_scatter(rule, world_gpu_scatter),
        "world_seed": world_seed,
        "asset_fp": asset_fp,
    })
    .to_string()
}

/// Rebuild only changed scatter rules (plus any subsequent rule whose region overlaps a rebuilt
/// rule's old or new occupied bounds, preserving 100% cold-build determinism).
pub fn build_scatter_incremental(
    rules: &[ScatterDesc],
    world: ScatterWorld<'_>,
    world_seed: u64,
    base_dir: &Path,
    trees: Option<&TreesDesc>,
    assets: &crate::world_assets::WorldAssets,
    cache: &mut ScatterRuleCache,
) -> Result<(ScatterLayer, Value, Vec<String>, IncrementalScatterReport)> {
    build_scatter_incremental_with_options(
        rules,
        world,
        world_seed,
        base_dir,
        trees,
        assets,
        cache,
        false,
    )
}

/// [`build_scatter_incremental`] with explicit opt-in `gpu_scatter_grass` toggle.
///
/// When `gpu_scatter_grass` is `true` (or an individual grass rule sets `rule.gpu_scatter = true`),
/// the scatter stage skips CPU grass generation (`instances = 0`, `skipped = "gpu_scatter"`) and
/// records the switch in both `asset_fp` and each rule's stage key.
#[allow(clippy::too_many_arguments)]
pub fn build_scatter_incremental_with_options(
    rules: &[ScatterDesc],
    world: ScatterWorld<'_>,
    world_seed: u64,
    base_dir: &Path,
    trees: Option<&TreesDesc>,
    assets: &crate::world_assets::WorldAssets,
    cache: &mut ScatterRuleCache,
    gpu_scatter_grass: bool,
) -> Result<(ScatterLayer, Value, Vec<String>, IncrementalScatterReport)> {
    let lib = match PropLibrary::open_default() {
        Ok(l) => Some(l),
        Err(e) if rules.iter().any(|r| r.source.is_none()) => return Err(e),
        Err(_) => None,
    };
    let asset_fp = serde_json::json!({
        "world_assets": assets.fingerprint(),
        "props": lib.as_ref().map(PropLibrary::manifest_sha256),
        "pbr": Library::current().map(|l| l.manifest_fingerprint()),
        "models": current_model_library().map(|m| m.manifest_fingerprint()),
        "trees_season": trees.and_then(|t| t.season.as_deref()),
        "gpu_scatter_grass": gpu_scatter_grass,
    })
    .to_string();
    let world_bounds = world.bounds;
    let old_by_id: HashMap<String, CachedScatterRule> = cache
        .rules
        .iter()
        .cloned()
        .map(|c| (c.rule.id.clone(), c))
        .collect();
    let old_order: Vec<String> = cache.rules.iter().map(|c| c.rule.id.clone()).collect();

    let mut layer = ScatterLayer::default();
    let mut stats = serde_json::Map::new();
    let mut diagnostics = Vec::new();
    let mut report = IncrementalScatterReport::default();
    let mut next_cache = Vec::with_capacity(rules.len());
    let mut dirty_regions: Vec<[f32; 4]> = Vec::new();

    // If any old rule was removed or reordered ahead of remaining rules, mark its old bbox dirty.
    let new_ids: std::collections::HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
    for old in &cache.rules {
        if !new_ids.contains(old.rule.id.as_str())
            && let Some(bb) = old.bbox
        {
            dirty_regions.push(bb);
        }
    }

    let mut scatterer = Scatterer::new(world);
    for (idx, rule) in rules.iter().enumerate() {
        let base = layer.groups.len();
        let prev = old_by_id.get(&rule.id);
        let same_slot = old_order.get(idx).is_some_and(|id| id == &rule.id);
        let can_reuse = prev.is_some_and(|c| {
            c.rule == *rule
                && same_slot
                && c.group_base == base
                && c.asset_fingerprint == asset_fp
                && !dirty_regions
                    .iter()
                    .any(|&d| rects_overlap(d, rule_region(rule, world_bounds)))
        });

        if let (true, Some(cached)) = (can_reuse, prev) {
            if cached.diagnostic.is_none() {
                scatterer.seed_occupied(&cached.footprints);
                layer.groups.extend(cached.groups.iter().cloned());
                layer.items.extend(cached.items.iter().cloned());
                stats.insert(rule.id.clone(), cached.stats.clone());
            } else if let Some(diag) = &cached.diagnostic {
                diagnostics.push(diag.clone());
            }
            next_cache.push(cached.clone());
            report.reused.push(rule.id.clone());
            continue;
        }

        // Mark previous bbox dirty so any overlapping later rule sees the change.
        if let Some(old_bb) = prev.and_then(|c| c.bbox) {
            dirty_regions.push(old_bb);
        }

        if rule_skipped_for_gpu_scatter(rule, gpu_scatter_grass) {
            let stage_key = scatter_stage_cache_key(rule, gpu_scatter_grass, world_seed, &asset_fp);
            let rule_stat = json!({
                "instances": 0,
                "skipped": "gpu_scatter",
                "gpu_scatter": true,
                "stage_key_sha": crate::cache_check::sha256_hex(stage_key.as_bytes()),
            });
            stats.insert(rule.id.clone(), rule_stat.clone());
            next_cache.push(CachedScatterRule {
                rule: rule.clone(),
                groups: Vec::new(),
                items: Vec::new(),
                footprints: Vec::new(),
                bbox: None,
                stats: rule_stat,
                diagnostic: None,
                group_base: base,
                asset_fingerprint: asset_fp.clone(),
            });
            report.rebuilt.push(rule.id.clone());
            continue;
        }

        let start = std::time::Instant::now();
        let resolved = match resolve(rule, lib.as_ref(), trees, assets) {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("scatter `{}`: {e:#}; not built", rule.id);
                diagnostics.push(msg.clone());
                next_cache.push(CachedScatterRule {
                    rule: rule.clone(),
                    groups: Vec::new(),
                    items: Vec::new(),
                    footprints: Vec::new(),
                    bbox: None,
                    stats: Value::Null,
                    diagnostic: Some(msg),
                    group_base: base,
                    asset_fingerprint: asset_fp.clone(),
                });
                report.rebuilt.push(rule.id.clone());
                continue;
            }
        };
        let map = load_density_map(rule, base_dir)?;
        let instances: Vec<Instance> =
            scatterer.run(rule, &resolved.variants, map.as_ref(), world_seed)?;
        let footprints = Scatterer::footprints_for(rule, &resolved.variants, &instances);
        let bbox = footprints_bbox(&footprints);
        if let Some(bb) = bbox {
            dirty_regions.push(bb);
        }
        let rule_groups = resolved.groups;
        layer.groups.extend(rule_groups.iter().cloned());
        let mut per_variant = vec![0usize; resolved.variants.len()];
        let mut rule_items = Vec::with_capacity(instances.len());
        for (i, inst) in instances.iter().enumerate() {
            per_variant[inst.variant] += 1;
            let pos = Vec3::from(inst.pos);
            let sink = if resolved.tree { 0.25 * inst.scale } else { 0.0 };
            let model = Mat4::from_translation(pos - Vec3::Y * sink)
                * Mat4::from_quat(Quat::from_array(inst.rotation))
                * Mat4::from_scale(Vec3::splat(inst.scale));
            let v = hash01(i, rule.id.len() as u32 * 131 + base as u32);
            let tint = if resolved.tree {
                [0.86 + v * 0.2, 0.9 + v * 0.16, 0.86 + v * 0.14, 1.0]
            } else {
                let g = 0.9 + v * 0.14;
                [g, g, g * 0.98, 1.0]
            };
            let item = ScatterItem {
                group: base + inst.variant,
                model,
                pos,
                tint,
            };
            rule_items.push(item.clone());
            layer.items.push(item);
        }
        let rule_stat = json!({
            "instances": instances.len(),
            "variants": per_variant,
            "rejected": scatterer.rejected,
            "ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
        });
        stats.insert(rule.id.clone(), rule_stat.clone());
        next_cache.push(CachedScatterRule {
            rule: rule.clone(),
            groups: rule_groups,
            items: rule_items,
            footprints,
            bbox,
            stats: rule_stat,
            diagnostic: None,
            group_base: base,
            asset_fingerprint: asset_fp.clone(),
        });
        report.rebuilt.push(rule.id.clone());
    }
    cache.rules = next_cache;
    layer.dedup_equal_meshes();
    Ok((layer, Value::Object(stats), diagnostics, report))
}

#[cfg(test)]
mod gpu_scatter_stage_tests {
    use super::*;

    fn grass_rule(id: &str, rule_gpu: bool) -> ScatterDesc {
        serde_json::from_value(json!({
            "id": id,
            "source": {"generator": "grass", "params": {"species": "meadow"}},
            "density_per_100m2": 25,
            "region_m": [-20, -20, 20, 20],
            "gpu_scatter": rule_gpu,
        }))
        .unwrap()
    }

    fn pine_rule(id: &str) -> ScatterDesc {
        serde_json::from_value(json!({
            "id": id,
            "source": {"generator": "tree", "params": {"species": "pine"}},
            "density_per_ha": 40,
            "region_m": [-20, -20, 20, 20],
            "constraints": {"min_distance_m": 6},
        }))
        .unwrap()
    }

    #[test]
    fn wbc_scatter_stage_skips_grass_and_records_gpu_scatter_switch_in_stage_key() -> Result<()> {
        let g_off = grass_rule("meadow-grass", false);
        let g_on = grass_rule("meadow-grass", true);
        let pine = pine_rule("pines");

        assert!(is_grass_scatter_rule(&g_off));
        assert!(!is_grass_scatter_rule(&pine));
        assert!(!rule_skipped_for_gpu_scatter(&g_off, false));
        assert!(rule_skipped_for_gpu_scatter(&g_off, true));
        assert!(rule_skipped_for_gpu_scatter(&g_on, false));
        assert!(!rule_skipped_for_gpu_scatter(&pine, true));

        // Stage key MUST record both world-level and rule-level gpu_scatter switches.
        let k_off = scatter_stage_cache_key(&g_off, false, 17, "fp");
        let k_world_on = scatter_stage_cache_key(&g_off, true, 17, "fp");
        let k_rule_on = scatter_stage_cache_key(&g_on, false, 17, "fp");
        assert_ne!(k_off, k_world_on, "world gpu_scatter toggle must change scatter stage key");
        assert_ne!(k_off, k_rule_on, "rule gpu_scatter toggle must change scatter stage key");
        assert!(k_world_on.contains("\"skipped_for_gpu_scatter\":true"));
        assert!(k_off.contains("\"skipped_for_gpu_scatter\":false"));

        // Running the scatter stage with gpu_scatter_grass=true skips the grass rule completely
        // (zero CPU grass items, zero grass-card asset resolution error) while keeping pines.
        let tmp = tempfile::tempdir()?;
        let assets = crate::world_assets::WorldAssets::for_project(tmp.path(), "wbc-test")?;
        let flat = |_: f32, _: f32| 10.0f32;
        let make_sw = || ScatterWorld {
            height: &flat,
            bounds: [-30.0, -30.0, 30.0, 30.0],
            water_level: Some(0.0),
            layers: &[],
            buildings: &[],
            roads: &[],
            obstacles: &[],
        };
        let rules = vec![g_off.clone(), pine.clone()];
        let mut cache = ScatterRuleCache::default();
        let (layer_on, stats_on, diags_on, rep_on) = build_scatter_incremental_with_options(
            &rules,
            make_sw(),
            17,
            tmp.path(),
            None,
            &assets,
            &mut cache,
            true,
        )?;
        assert!(diags_on.is_empty(), "unexpected diagnostics: {diags_on:?}");
        assert_eq!(stats_on["meadow-grass"]["skipped"], json!("gpu_scatter"));
        assert_eq!(stats_on["meadow-grass"]["instances"], json!(0));
        assert_eq!(stats_on["meadow-grass"]["gpu_scatter"], json!(true));
        assert!(stats_on["meadow-grass"]["stage_key_sha"].as_str().is_some_and(|s| s.len() == 64));
        assert!(
            stats_on["pines"]["instances"].as_u64().unwrap_or(0) > 0,
            "non-grass rules must still scatter normally"
        );
        assert_eq!(rep_on.rebuilt, vec!["meadow-grass", "pines"]);
        let pine_count = layer_on.items.len();

        // Re-running with the same switch reuses both cached entries (skipped grass + pines).
        let (layer_reuse, _, _, rep_reuse) = build_scatter_incremental_with_options(
            &rules,
            make_sw(),
            17,
            tmp.path(),
            None,
            &assets,
            &mut cache,
            true,
        )?;
        assert_eq!(layer_reuse.items.len(), pine_count);
        assert_eq!(rep_reuse.reused, vec!["meadow-grass", "pines"]);

        // Toggling gpu_scatter_grass back to false invalidates the cached asset_fp so the
        // skipped entry is never reused as a CPU grass build.
        let (_, _, _, rep_toggled) = build_scatter_incremental_with_options(
            &rules,
            make_sw(),
            17,
            tmp.path(),
            None,
            &assets,
            &mut cache,
            false,
        )?;
        assert!(
            rep_toggled.rebuilt.iter().any(|id| id == "meadow-grass"),
            "toggling gpu_scatter off must invalidate cached skipped grass rule"
        );
        Ok(())
    }
}
