//! End-to-end `HotWorld::reload_from_disk` and `ResidentSession` pack fingerprint tests.
//!
//! Covers all four process caches (`scanned_trees`, `prop_lods`, `tree_species`, `grass_groups`),
//! unchanged no-op reload (`RebuildTier::None`, no rebuild), same-content mtime touch (no rebuild),
//! and per-request resident session pack watching without explicit `reload`.
use agf_client::{
    cache_check,
    outdoor_world::RivervaleWorld,
    resident_session::ResidentSession,
    world_builder,
    world_digest::world_digest,
    world_hot::{HotWorld, PackFingerprintTable, RebuildTier},
};
use agf_core::mesh::Mesh;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
    _lock: MutexGuard<'static, ()>,
}

impl EnvGuard {
    fn set(vars: &[(&'static str, Option<&Path>)]) -> Self {
        let lock = env_lock();
        let mut saved = Vec::with_capacity(vars.len());
        for &(k, v) in vars {
            saved.push((k, std::env::var_os(k)));
            // SAFETY: serialized across this test binary by `env_lock()` and restored on Drop.
            unsafe {
                match v {
                    Some(p) => std::env::set_var(k, p),
                    None => std::env::remove_var(k),
                }
            }
        }
        Self { saved, _lock: lock }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: `env_lock()` is held until after this Drop body returns.
        unsafe {
            for (k, prev) in self.saved.iter().rev() {
                match prev {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}

fn write_solid_png(path: &Path, rgba: [u8; 4]) -> Result<String> {
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba));
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &buf)?;
    Ok(cache_check::sha256_hex(&buf))
}

fn write_test_pbr_pack(dir: &Path, rgba: [u8; 4]) -> Result<()> {
    let bark_sha = write_solid_png(&dir.join("test_bark/albedo.png"), rgba)?;
    let needles_sha = write_solid_png(&dir.join("test_needles/albedo.png"), rgba)?;
    let grass_sha = write_solid_png(&dir.join("test_grass/albedo.png"), rgba)?;
    let manifest = json!({
        "schema": "rge-pbr-library/0.1",
        "sets": {
            "test_bark": {
                "source": "fixture",
                "source_url": "https://example.invalid/bark",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["mat:rough_bark"],
                "files": {"albedo": {"path": "albedo.png", "sha256": bark_sha}}
            },
            "test_needles": {
                "source": "fixture",
                "source_url": "https://example.invalid/needles",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["leaf:needles"],
                "files": {"albedo": {"path": "albedo.png", "sha256": needles_sha}}
            },
            "test_grass": {
                "source": "fixture",
                "source_url": "https://example.invalid/grass",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["card:grass"],
                "files": {"albedo": {"path": "albedo.png", "sha256": grass_sha}}
            }
        }
    });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

fn write_test_prop_pack(dir: &Path, boulder_seed: u32) -> Result<()> {
    let recipe = json!({
        "schema": "agf-prop-recipe/0.1",
        "preset": "village_gen:boulder",
        "params": {"seed": boulder_seed}
    });
    let recipe_bytes = serde_json::to_vec_pretty(&recipe)?;
    let recipe_sha = cache_check::sha256_hex(&recipe_bytes);
    std::fs::create_dir_all(dir.join("recipes"))?;
    std::fs::write(dir.join("recipes/test_rock.json"), &recipe_bytes)?;
    let manifest = json!({
        "schema": "rge-prop-library/0.1",
        "props": {
            "test_rock": {
                "tags": ["rock"],
                "footprint_m": [2.0, 2.0],
                "source": {
                    "recipe": "recipes/test_rock.json",
                    "sha256": recipe_sha
                }
            }
        }
    });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

fn write_test_tree_pack(project_dir: &Path, pack_dir: &Path, bowl_radius: f32) -> Result<()> {
    let recipe = agf_assets::mesh_gen::preset_brazier(bowl_radius);
    let built = agf_assets::mesh_gen::build_glb(&recipe)?;
    let root_node = agf_assets::model::root_mesh_nodes(&built.glb_bytes)?
        .into_iter()
        .next()
        .context("generated test GLB has no root mesh node")?;
    let glb_sha = cache_check::sha256_hex(&built.glb_bytes);
    let asset_dir = pack_dir.join("assets/hero_pine");
    std::fs::create_dir_all(&asset_dir)?;
    std::fs::write(asset_dir.join("hero_pine.glb"), &built.glb_bytes)?;

    let pack_manifest = json!({
        "schema": agf_assets::asset_pack::PACK_SCHEMA,
        "id": "test-tree-pack",
        "version": "0.1.0",
        "description": "pack fingerprint e2e fixture",
        "visibility": "public",
        "compat": {
            "engine_min": agf_assets::asset_pack::engine_version(),
            "engine_max_exclusive": "99.0.0",
            "schemas": {
                "model_library": agf_assets::model_library::MANIFEST_SCHEMA
            }
        },
        "roles": {
            "tree:pine": ["hero_pine"]
        },
        "assets": {
            "hero_pine": {
                "role": "tree:pine",
                "also_roles": [],
                "tags": ["conifer"],
                "license": "CC0-1.0",
                "source": "https://example.invalid/hero_pine",
                "author": "fixture",
                "redistribution": "allowed",
                "bytes": built.glb_bytes.len(),
                "provenance": {},
                "library": {
                    "source": "project-import",
                    "source_url": "https://example.invalid/hero_pine",
                    "license": "CC0-1.0",
                    "author": "fixture",
                    "gltf": "hero_pine.glb",
                    "tags": ["conifer"],
                    "files": {
                        "hero_pine.glb": {
                            "sha256": glb_sha,
                            "bytes": built.glb_bytes.len()
                        }
                    },
                    "variants": [{
                        "name": "v0",
                        "lods": [{
                            "node": root_node,
                            "triangles": built.triangles
                        }]
                    }]
                }
            }
        },
        "data": {},
        "redistribution": {},
        "totals": {}
    });
    let pack_bytes = serde_json::to_vec_pretty(&pack_manifest)?;
    let pack_sha = cache_check::sha256_hex(&pack_bytes);
    std::fs::write(pack_dir.join("pack.json"), &pack_bytes)?;

    let lock = json!({
        "schema": agf_assets::project_assets::LOCK_SCHEMA,
        "assets": {},
        "packs": {
            "pack:test-tree-pack@0.1.0": {
                "from": pack_dir.to_string_lossy(),
                "path": pack_dir.to_string_lossy(),
                "pack_sha256": pack_sha,
                "bytes": pack_bytes.len()
            }
        }
    });
    std::fs::write(
        project_dir.join(agf_assets::project_assets::LOCK_FILE),
        serde_json::to_vec_pretty(&lock)?,
    )?;
    Ok(())
}

fn scatter_lods(world: &RivervaleWorld) -> Result<Vec<Arc<Mesh>>> {
    let layer = world.scatter.as_ref().context("world has no scatter layer")?;
    ensure!(!layer.groups.is_empty(), "scatter layer has no groups");
    ensure!(!layer.items.is_empty(), "scatter layer has no instances");
    Ok(layer
        .groups
        .iter()
        .flat_map(|g| g.lods.iter().cloned())
        .collect())
}

fn minimal_world(id: &str, scatter: Value) -> Value {
    json!({
        "schema": "agf-world/0.1",
        "id": id,
        "terrain": {
            "size_m": 256,
            "resolution": 65,
            "seed": 17,
            "base_height_m": 15,
            "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 12, "octaves": 3}],
            "water_level_m": 5
        },
        "trees": {
            "variants": 1,
            "lod": {
                "impostor": {"frames": 2, "frame_px": 16}
            }
        },
        "scatter": scatter,
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "cameras": [
            {"name": "main", "eye": [0, null, 40], "target": [0, 18, 0], "fov_deg": 50}
        ]
    })
}

fn assert_hot_matches_cold(hot: &HotWorld, cold: &world_builder::WorldBundle, label: &str) -> Result<()> {
    let hot_lods = scatter_lods(&hot.bundle.world)?;
    let cold_lods = scatter_lods(&cold.world)?;
    if let Some(diff) = cache_check::diff_mesh_vec(label, &hot_lods, &cold_lods) {
        panic!("{label}: reloaded meshes differ from cold build: {diff}");
    }
    let hot_digest = world_digest(&hot.bundle.world);
    let cold_digest = world_digest(&cold.world);
    assert_eq!(
        hot_digest["all"], cold_digest["all"],
        "{label}: world digest mismatch\nhot:  {hot_digest}\ncold: {cold_digest}"
    );
    Ok(())
}

#[test]
fn hot_world_reload_from_disk_invalidates_scanned_trees_pack() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let proj_dir = tmp.path().join("proj");
    let pack_dir = proj_dir.join("tree-pack");
    std::fs::create_dir_all(&proj_dir)?;
    write_test_tree_pack(&proj_dir, &pack_dir, 0.44)?;

    let world_path = proj_dir.join("scanned-trees.world.json");
    let world_json = minimal_world(
        "e2e-scanned-trees-pack",
        json!([{
            "id": "pines",
            "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
            "density_per_ha": 25,
            "region_m": [-60, -60, 60, 60],
            "constraints": {"min_distance_m": 5}
        }]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[("AGF_PBR_LIBRARY", None), ("AGF_PBR_OVERLAY", None)]);
    let mut hot = HotWorld::load_file(&world_path, None)?;
    let old_lods = scatter_lods(&hot.bundle.world)?;
    let w1 = old_lods[0].bounds[1][0] - old_lods[0].bounds[0][0];

    // Edit the installed tree pack in place; keep .world.json untouched.
    write_test_tree_pack(&proj_dir, &pack_dir, 0.95)?;

    let rep = hot.reload_from_disk()?;
    assert_eq!(rep.tier, RebuildTier::TerrainCached);
    assert_eq!(rep.terrain_cache_hit, Some(true));
    assert!(
        rep.changed_fields.iter().any(|f| f == "packs:test-tree-pack"),
        "expected packs:test-tree-pack in changed_fields, got {:?}",
        rep.changed_fields
    );

    let new_lods = scatter_lods(&hot.bundle.world)?;
    let w2 = new_lods[0].bounds[1][0] - new_lods[0].bounds[0][0];
    assert!(w2 > w1 * 1.2, "updated tree pack must widen bounds: w1={w1} w2={w2}");
    assert!(
        cache_check::diff_mesh_vec("scanned_trees_old_vs_new", &old_lods, &new_lods).is_some(),
        "scanned_trees meshes must change after in-place pack edit"
    );

    let cold = world_builder::build_world_file(&world_path, None)?;
    assert_hot_matches_cold(&hot, &cold, "scanned_trees")?;
    Ok(())
}

#[test]
fn hot_world_reload_from_disk_invalidates_prop_lods_pack() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let prop_dir = tmp.path().join("props");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::write(
        proj_dir.join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    write_test_prop_pack(&prop_dir, 7)?;

    let world_path = proj_dir.join("prop-lods.world.json");
    let world_json = minimal_world(
        "e2e-prop-lods-pack",
        json!([{
            "id": "rocks",
            "tags": ["rock"],
            "density_per_ha": 40,
            "region_m": [-50, -50, 50, 50],
            "constraints": {"min_distance_m": 4}
        }]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[
        ("AGF_PROP_LIBRARY", Some(&prop_dir)),
        ("AGF_PBR_LIBRARY", None),
        ("AGF_PBR_OVERLAY", None),
    ]);
    let mut hot = HotWorld::load_file(&world_path, None)?;
    let old_lods = scatter_lods(&hot.bundle.world)?;

    // Edit the prop pack recipe + manifest in place; keep .world.json untouched.
    write_test_prop_pack(&prop_dir, 19)?;

    let rep = hot.reload_from_disk()?;
    assert_eq!(rep.tier, RebuildTier::TerrainCached);
    assert_eq!(rep.terrain_cache_hit, Some(true));
    assert!(
        rep.changed_fields.iter().any(|f| f == "packs:props"),
        "expected packs:props in changed_fields, got {:?}",
        rep.changed_fields
    );

    let new_lods = scatter_lods(&hot.bundle.world)?;
    assert!(
        cache_check::diff_mesh_vec("prop_lods_old_vs_new", &old_lods, &new_lods).is_some(),
        "prop_lods meshes must change after in-place prop pack edit"
    );

    let cold = world_builder::build_world_file(&world_path, None)?;
    assert_hot_matches_cold(&hot, &cold, "prop_lods")?;
    Ok(())
}

#[test]
fn hot_world_reload_from_disk_invalidates_tree_species_pack() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pbr_dir = tmp.path().join("pbr");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::write(
        proj_dir.join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;

    let world_path = proj_dir.join("tree-species.world.json");
    let world_json = minimal_world(
        "e2e-tree-species-pack",
        json!([{
            "id": "pines",
            "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
            "density_per_ha": 25,
            "region_m": [-60, -60, 60, 60],
            "constraints": {"min_distance_m": 5}
        }]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[
        ("AGF_PBR_LIBRARY", Some(&pbr_dir)),
        ("AGF_PBR_OVERLAY", None),
    ]);
    let mut hot = HotWorld::load_file(&world_path, None)?;
    let old_lods = scatter_lods(&hot.bundle.world)?;

    write_test_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;

    let rep = hot.reload_from_disk()?;
    assert_eq!(rep.tier, RebuildTier::TerrainCached);
    assert_eq!(rep.terrain_cache_hit, Some(true));
    assert!(
        rep.changed_fields.iter().any(|f| f == "packs:pbr"),
        "expected packs:pbr in changed_fields, got {:?}",
        rep.changed_fields
    );

    let new_lods = scatter_lods(&hot.bundle.world)?;
    assert!(
        cache_check::diff_mesh_vec("tree_species_old_vs_new", &old_lods, &new_lods).is_some(),
        "tree_species meshes must change after in-place PBR pack edit"
    );

    let cold = world_builder::build_world_file(&world_path, None)?;
    assert_hot_matches_cold(&hot, &cold, "tree_species")?;
    Ok(())
}

#[test]
fn hot_world_reload_from_disk_invalidates_grass_groups_pack() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pbr_dir = tmp.path().join("pbr");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::write(
        proj_dir.join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;

    let world_path = proj_dir.join("grass-groups.world.json");
    let world_json = minimal_world(
        "e2e-grass-groups-pack",
        json!([{
            "id": "meadow",
            "source": {"generator": "grass", "params": {"species": "meadow"}},
            "density_per_ha": 80,
            "region_m": [-20, -20, 20, 20],
            "constraints": {"min_distance_m": 1.5}
        }]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[
        ("AGF_PBR_LIBRARY", Some(&pbr_dir)),
        ("AGF_PBR_OVERLAY", None),
    ]);
    let mut hot = HotWorld::load_file(&world_path, None)?;
    let old_lods = scatter_lods(&hot.bundle.world)?;

    write_test_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;

    let rep = hot.reload_from_disk()?;
    assert_eq!(rep.tier, RebuildTier::TerrainCached);
    assert_eq!(rep.terrain_cache_hit, Some(true));
    assert!(
        rep.changed_fields.iter().any(|f| f == "packs:pbr"),
        "expected packs:pbr in changed_fields, got {:?}",
        rep.changed_fields
    );

    let new_lods = scatter_lods(&hot.bundle.world)?;
    assert!(
        cache_check::diff_mesh_vec("grass_groups_old_vs_new", &old_lods, &new_lods).is_some(),
        "grass_groups meshes must change after in-place PBR pack edit"
    );

    let cold = world_builder::build_world_file(&world_path, None)?;
    assert_hot_matches_cold(&hot, &cold, "grass_groups")?;
    Ok(())
}

#[test]
fn hot_world_reload_from_disk_unchanged_packs_returns_none() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pbr_dir = tmp.path().join("pbr");
    let prop_dir = tmp.path().join("props");
    let proj_dir = tmp.path().join("proj");
    let pack_dir = proj_dir.join("tree-pack");
    std::fs::create_dir_all(&proj_dir)?;
    write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
    write_test_prop_pack(&prop_dir, 7)?;
    write_test_tree_pack(&proj_dir, &pack_dir, 0.44)?;

    let world_path = proj_dir.join("noop-packs.world.json");
    let world_json = minimal_world(
        "e2e-noop-packs",
        json!([
            {
                "id": "pines",
                "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
                "density_per_ha": 25,
                "region_m": [-60, -60, 60, 60],
                "constraints": {"min_distance_m": 5}
            },
            {
                "id": "rocks",
                "tags": ["rock"],
                "density_per_ha": 25,
                "region_m": [-40, -40, 40, 40],
                "constraints": {"min_distance_m": 4}
            }
        ]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[
        ("AGF_PBR_LIBRARY", Some(&pbr_dir)),
        ("AGF_PBR_OVERLAY", None),
        ("AGF_PROP_LIBRARY", Some(&prop_dir)),
    ]);
    let mut hot = HotWorld::load_file(&world_path, None)?;
    let old_shapes = Arc::clone(&hot.bundle.world.scene.shapes);
    let old_outdoor = Arc::clone(&hot.bundle.world.outdoor);

    // 1. Unchanged disk state -> RebuildTier::None, zero rebuild.
    let rep1 = hot.reload_from_disk()?;
    assert_eq!(rep1.tier, RebuildTier::None);
    assert!(rep1.changed_fields.is_empty(), "{:?}", rep1.changed_fields);
    assert_eq!(rep1.terrain_cache_hit, None);
    assert!(Arc::ptr_eq(&old_shapes, &hot.bundle.world.scene.shapes));
    assert!(Arc::ptr_eq(&old_outdoor, &hot.bundle.world.outdoor));

    // 2. Same-content rewrite (mtime bumped, identical bytes) -> lazy content hash still sees no change!
    std::thread::sleep(Duration::from_millis(120));
    let manifest_path = pbr_dir.join("manifest.json");
    let raw = std::fs::read(&manifest_path)?;
    std::fs::write(&manifest_path, &raw)?;
    let rep2 = hot.reload_from_disk()?;
    assert_eq!(rep2.tier, RebuildTier::None);
    assert!(rep2.changed_fields.is_empty(), "{:?}", rep2.changed_fields);
    assert!(Arc::ptr_eq(&old_shapes, &hot.bundle.world.scene.shapes));
    assert!(Arc::ptr_eq(&old_outdoor, &hot.bundle.world.outdoor));

    // 3. After RACY_MTIME_WINDOW passes, quick check stays pure size+mtime and returns None.
    std::thread::sleep(Duration::from_millis(120));
    let _ = hot.reload_from_disk()?;
    let check = hot.pack_fingerprints.check_changes();
    assert!(check.changed.is_empty());
    assert!(
        check.refreshed_table.is_none(),
        "steady-state quick check must perform stat-only check with no table rebuild"
    );
    Ok(())
}

#[test]
fn resident_session_watches_packs_on_every_request_and_reports_quick_check_cost() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pbr_dir = tmp.path().join("pbr");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::write(
        proj_dir.join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    write_test_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;

    let world_path = proj_dir.join("resident-pack-watch.world.json");
    let world_json = minimal_world(
        "resident-pack-watch",
        json!([{
            "id": "pines",
            "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
            "density_per_ha": 25,
            "region_m": [-60, -60, 60, 60],
            "constraints": {"min_distance_m": 5}
        }]),
    );
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    let _env = EnvGuard::set(&[
        ("AGF_PBR_LIBRARY", Some(&pbr_dir)),
        ("AGF_PBR_OVERLAY", None),
    ]);
    let mut sess = ResidentSession::new();
    let loaded = sess.dispatch("load_world", &json!({"path": world_path.to_str().unwrap()}))?;
    let digest_v1 = loaded["world_digest"].as_str().unwrap().to_owned();

    // Advance past racy window so steady-state requests exercise pure size+mtime quick checks.
    std::thread::sleep(Duration::from_millis(120));
    let _ = sess.dispatch("status", &json!({}))?;

    let mut samples_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let st = sess.dispatch("status", &json!({}))?;
        assert_eq!(st["pack_reloads_done"], 0);
        assert_eq!(st["world_digest"].as_str().unwrap(), digest_v1);
        samples_ms.push(st["last_pack_check_ms"].as_f64().unwrap());
    }
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let median_ms = samples_ms[samples_ms.len() / 2];

    // Edit PBR pack IN PLACE without calling `reload`!
    write_test_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;

    // Next request (`status`) automatically detects pack edit via quick check and rebuilds.
    let st_after = sess.dispatch("status", &json!({}))?;
    assert_eq!(st_after["pack_reloads_done"], 1);
    assert_eq!(st_after["pack_reload"]["tier"], "terrain_cached");
    assert_eq!(st_after["pack_reload"]["terrain_cache_hit"], true);
    let fields = st_after["pack_reload"]["changed_fields"]
        .as_array()
        .context("changed_fields array")?;
    assert!(
        fields.iter().any(|v| v.as_str() == Some("packs:pbr")),
        "expected packs:pbr in {fields:?}"
    );
    let digest_v2_res = st_after["world_digest"].as_str().unwrap().to_owned();
    assert_ne!(digest_v2_res, digest_v1);

    // Must match a cold build of the updated pack bit-for-bit.
    let cold = world_builder::build_world_file(&world_path, None)?;
    assert_eq!(digest_v2_res, world_digest(&cold.world)["all"].as_str().unwrap());

    // Subsequent request with unchanged v2 pack does NOT rebuild again.
    let st_steady = sess.dispatch("status", &json!({}))?;
    assert_eq!(st_steady["pack_reloads_done"], 1);
    assert!(st_steady.get("pack_reload").is_none());

    // A disk-world reload combines the JSON and pack changes in one check/rebuild.
    let mut updated_world = world_json.clone();
    updated_world["sky"]["sun_elevation_deg"] = json!(25);
    std::fs::write(&world_path, serde_json::to_vec_pretty(&updated_world)?)?;
    write_test_pbr_pack(&pbr_dir, [90, 35, 180, 255])?;
    let before = sess.status();
    let rel = sess.dispatch("reload", &json!({"world": true, "shaders": false}))?;
    assert_eq!(rel["world_reload"]["tier"], "terrain_cached");
    assert!(rel["pack_reload"].is_null());
    assert!(
        rel["world_reload"]["changed_fields"]
            .as_array()
            .context("reload changed_fields array")?
            .contains(&json!("packs:pbr"))
    );
    let after = sess.status();
    assert_eq!(
        after["pack_checks_done"],
        before["pack_checks_done"].as_u64().unwrap() + 1
    );
    assert_eq!(
        after["pack_reloads_done"],
        before["pack_reloads_done"].as_u64().unwrap() + 1
    );

    // An explicit reload with no changes still checks packs once, without a rebuild.
    let rel = sess.dispatch("reload", &json!({"world": true, "shaders": false}))?;
    assert_eq!(rel["world_reload"]["tier"], "none");
    assert_eq!(
        sess.status()["pack_checks_done"],
        after["pack_checks_done"].as_u64().unwrap() + 1
    );

    // Fail at camera loading, after scene_gate prepares the world but before it can use a GPU.
    let missing_cameras = tmp.path().join("missing.cameras.json");
    for (reload_world, color) in [(true, [30, 140, 200, 255]), (false, [210, 40, 90, 255])] {
        write_test_pbr_pack(&pbr_dir, color)?;
        let before = sess.status();
        let error = sess
            .dispatch(
                "scene_gate",
                &json!({"cameras_file": missing_cameras, "reload_world": reload_world}),
            )
            .expect_err("missing camera file should abort before reaching the GPU");
        assert!(error.to_string().contains("reading cameras file"), "{error:#}");
        // Read the status snapshot directly; dispatching status could reload the pack itself.
        let after = sess.status();
        assert_eq!(after["pack_checks_done"], before["pack_checks_done"].as_u64().unwrap() + 1);
        assert_eq!(after["pack_reloads_done"], before["pack_reloads_done"].as_u64().unwrap() + 1);
        assert_ne!(after["world_digest"], before["world_digest"]);
        let cold = world_builder::build_world_file(&world_path, None)?;
        assert_eq!(after["world_digest"], world_digest(&cold.world)["all"]);
    }

    // Benchmark pure stat-only quick check on the full default repository asset tables too.
    drop(_env);
    let _repo_lock = env_lock();
    let repo_worlds = agf_assets::tools_root().join("examples/worlds");
    let repo_table = PackFingerprintTable::capture(&repo_worlds, "rivervale");
    let repo_files = repo_table.tracked_file_count();
    let mut repo_ms = Vec::with_capacity(50);
    for _ in 0..50 {
        let out = repo_table.check_changes();
        repo_ms.push(out.quick_check_ms);
    }
    repo_ms.sort_by(|a, b| a.total_cmp(b));
    let repo_median_ms = repo_ms[repo_ms.len() / 2];
    let repo_mean_ms = repo_ms.iter().sum::<f64>() / repo_ms.len() as f64;
    eprintln!(
        "PACKFP quick-check stats: test_packs median={median_ms:.3} ms; repo_packs ({repo_files} files) median={repo_median_ms:.3} ms mean={repo_mean_ms:.3} ms max={:.3} ms",
        repo_ms.last().copied().unwrap_or(0.0)
    );
    Ok(())
}
