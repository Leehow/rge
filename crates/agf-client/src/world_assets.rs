//! Per-world asset resolution (ADR-023, docs/12 §8): the project's policy, imported assets and
//! the installed-candidate catalog, plus a log of every role decision for the build report.
//!
//! World content names roles, not files: tree species resolve as `tree:<preset>`, tag rules as
//! `prop:<tag>`, grass rules as `ground:<species>`. [`WorldAssets`] resolves each through
//! [`agf_assets::asset_resolve`] (project imports and bundled scans, then generated, then the
//! procedural generator) and builds the winner. The decisions — chosen source and ids, reason,
//! skipped candidates, and the `missing:` advice for unfilled roles — go into
//! `stats.asset_resolution` (gate.json `world`) and the world diagnostics.
use crate::{
    tree_species::{self, Species, TreeLod},
    world_scatter::prop_lods_in,
};
use agf_assets::{
    asset_resolve::{Candidate, Catalog, Decision, Policy, Source},
    project_assets::ProjectAssets,
    props::PropLibrary,
    world::{TreesDesc, WorldDesc},
};
use agf_core::mesh::Mesh;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub struct WorldAssets {
    pub base_dir: PathBuf,
    pub policy: Policy,
    pub policy_source: String,
    pub policy_files: Vec<PathBuf>,
    pub policy_watched_paths: Vec<PathBuf>,
    policy_fingerprint: String,
    pub project: Option<ProjectAssets>,
    pub catalog: Catalog,
    log: Mutex<Vec<(String, Decision)>>,
}

/// One drawable variant picked for a prop / ground-cover role.
pub struct Pick {
    pub id: String,
    pub source: Source,
    pub lods: Vec<Arc<Mesh>>,
    /// Ground footprint (`None`: 80% of the imported bounds).
    pub footprint: Option<[f32; 2]>,
    pub weight: f32,
}

impl WorldAssets {
    /// Policy and imports of the project at `dir` (the world file's directory) for a single world id.
    pub fn for_project(dir: &Path, world_id: &str) -> Result<WorldAssets> {
        Self::for_project_chain(dir, &[(dir.to_path_buf(), world_id.to_owned())])
    }

    /// Policy (resolved along `desc.extends_chain`) and imports of the project at `dir`.
    pub fn for_world(dir: &Path, desc: &WorldDesc) -> Result<WorldAssets> {
        Self::for_project_chain(dir, &desc.policy_chain(dir))
    }

    /// Policy (resolved along `chain`, ordered root-to-leaf) and imports of the project at `dir`.
    pub fn for_project_chain(dir: &Path, chain: &[(PathBuf, String)]) -> Result<WorldAssets> {
        let resolved = Policy::for_world_chain(chain)?;
        let project = ProjectAssets::open(dir)?;
        let catalog = Catalog::open(project.as_ref());
        Ok(WorldAssets {
            base_dir: dir.to_path_buf(),
            policy: resolved.policy,
            policy_source: resolved.source,
            policy_files: resolved.files,
            policy_watched_paths: resolved.watched_paths,
            policy_fingerprint: resolved.fingerprint,
            project,
            catalog,
            log: Mutex::new(Vec::new()),
        })
    }

    /// Fingerprint of every policy file along this world's `extends` chain captured at load time.
    pub fn policy_fingerprint(&self) -> &str {
        &self.policy_fingerprint
    }

    /// Deterministic fingerprint of this project's root, policy chain (every policy file and its
    /// contents), lockfile, and installed packs so incremental scatter caches invalidate whenever
    /// a pack, lockfile, or any policy file on the chain is edited.
    pub fn fingerprint(&self) -> String {
        let mut h = Sha256::new();
        h.update(crate::cache_check::canonical_path(&self.base_dir).as_bytes());
        h.update([0]);
        h.update(self.policy_fingerprint.as_bytes());
        h.update([0]);
        if let Ok(raw) = std::fs::read(self.base_dir.join(agf_assets::project_assets::LOCK_FILE)) {
            h.update(Sha256::digest(&raw));
        }
        h.update([0]);
        if let Some(p) = &self.project {
            h.update(p.library.manifest_fingerprint().as_bytes());
            h.update([0]);
            for pack in &p.packs {
                h.update(crate::cache_check::canonical_path(&pack.dir).as_bytes());
                h.update([0]);
                h.update(pack.manifest_sha256.as_bytes());
                h.update([0]);
                h.update(pack.library.manifest_fingerprint().as_bytes());
                h.update([0]);
            }
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn is_project(c: &Candidate) -> bool {
        c.library.starts_with("project:") || c.library.starts_with("pack:")
    }

    /// The model library holding candidate `c` (project imports or an installed pack).
    fn lib_of(&self, c: &Candidate) -> Result<&agf_assets::model_library::ModelLibrary> {
        self.project.as_ref().and_then(|p| p.library_for(&c.library)).with_context(|| format!("library {} not available", c.library))
    }

    fn record(&self, context: &str, d: &Decision) {
        self.log.lock().unwrap().push((context.to_owned(), d.clone()));
    }

    /// The decision log for the build report.
    pub fn report(&self) -> Value {
        let log = self.log.lock().unwrap();
        json!({
            "policy": self.policy_source,
            "policy_files": self.policy_files,
            "order": self.policy.order,
            "allow_licenses": self.policy.allow_licenses,
            "project": self.project.as_ref().map(|p| json!({
                "lockfile": p.project.join(agf_assets::project_assets::LOCK_FILE),
                "asset_dir": p.library.dir,
                "assets": p.lock.assets.len(),
                "missing": p.missing,
                "fetch": (!p.missing.is_empty()).then(|| p.fetch_hint()),
                "packs": p.packs.iter().map(|k| json!({"ref": k.reference(), "dir": k.dir, "assets": k.manifest.assets.len(), "missing": k.missing})).collect::<Vec<_>>(),
                "pack_problems": p.pack_problems,
            })),
            "catalog_notes": self.catalog.notes,
            "decisions": log.iter().map(|(ctx, d)| { let mut v = serde_json::to_value(d).unwrap(); v["context"] = json!(ctx); v }).collect::<Vec<_>>(),
        })
    }

    /// `missing:` lines (deduplicated) for the world diagnostics.
    pub fn diagnostics(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, d) in self.log.lock().unwrap().iter() {
            if let Some(m) = &d.missing
                && !out.contains(m)
            {
                out.push(m.clone());
            }
        }
        if let Some(p) = &self.project
            && !p.missing.is_empty()
        {
            out.push(format!("assets: {} locked asset(s) not installed ({}); run `{}`", p.missing.len(), p.missing.keys().cloned().collect::<Vec<_>>().join(", "), p.fetch_hint()));
        }
        if let Some(p) = &self.project {
            for (k, why) in &p.pack_problems {
                out.push(format!("assets: {k} unavailable: {why}"));
            }
        }
        out
    }

    /// Tree species `id` (`trees.species` entry or preset) for `context`, resolved as
    /// `tree:<preset>`.
    pub fn tree_species(&self, context: &str, trees: Option<&TreesDesc>, id: &str, variants: u32, lod: &TreeLod) -> Result<Arc<Species>> {
        let params = tree_species::resolve_params(trees, id)?;
        let sid = trees.map_or(id, |t| t.seasonal(id));
        let preset = trees.and_then(|t| t.species.get(sid)).and_then(|v| v["preset"].as_str()).unwrap_or(sid);
        let role = format!("tree:{preset}");
        let d = self.catalog.resolve(&role, &self.policy, |c| self.tree_available(c));
        self.record(&format!("{context} species `{id}`"), &d);
        let season = trees.and_then(|t| t.season.as_deref());
        match d.source {
            Some(Source::Scanned) => {
                // Chosen candidates may come from the project and from packs: group by library.
                let mut by_lib: Vec<(&agf_assets::model_library::ModelLibrary, Vec<String>)> = Vec::new();
                for cid in &d.chosen {
                    let c = self.catalog.candidates.iter().find(|c| &c.id == cid && c.source == Source::Scanned && Self::is_project(c)).context("chosen tree candidate vanished")?;
                    let lib = self.lib_of(c)?;
                    match by_lib.iter_mut().find(|(l, _)| std::ptr::eq(*l, lib)) {
                        Some((_, ids)) => ids.push(cid.clone()),
                        None => by_lib.push((lib, vec![cid.clone()])),
                    }
                }
                let (lib, ids) = by_lib.into_iter().next().context("no ready-made tree library")?;
                crate::scanned_trees::species_with(
                    lib,
                    &ids,
                    id,
                    &params,
                    self.policy.match_height(&role),
                    lod,
                    Some(&self.base_dir),
                    season,
                )
            }
            Some(Source::Procedural) => {
                let pbr = agf_assets::pbr_library::Library::current();
                tree_species::species_with(
                    id,
                    &params,
                    variants,
                    lod,
                    pbr.as_deref(),
                    Some(&self.base_dir),
                    season,
                )
            }
            Some(Source::Generated) => bail!("generated trees are not loadable on this branch"),
            None => bail!("{}", d.missing.unwrap_or_default()),
        }
    }

    /// Load a specific imported or installed-pack tree asset by id (e.g. `bl_oak_summer`,
    /// `fir_tree_01`, `pine_tree_01`, `fir_sapling_medium`), checking the project policy's licence
    /// allow-list and recording the decision in `report()`. Returns the stored LOD0 mesh of
    /// `variant` (default 0) at its true unscaled vertex dimensions.
    pub fn tree_asset(&self, context: &str, id: &str, variant: Option<usize>) -> Result<Arc<Mesh>> {
        let c = self
            .catalog
            .candidates
            .iter()
            .find(|c| c.id == id && c.source == Source::Scanned && Self::is_project(c))
            .with_context(|| format!("tree asset `{id}` not found in project imports or installed packs"))?;
        if !self.policy.license_allowed(c) {
            bail!("tree asset `{id}` licence `{}` is not allowed by project policy", c.license);
        }
        self.tree_available(c)?;
        let lib = self.lib_of(c)?;
        let e = lib.entry(id)?;
        let vi = variant.unwrap_or(0);
        let v = e.variants.get(vi).with_context(|| format!("tree asset `{id}` has no variant {vi} (available: {})", e.variants.len()))?;
        let lod0 = v.lods.first().with_context(|| format!("tree asset `{id}` variant {vi} has no LOD0"))?;
        let mesh = lib.load_stored(id, &lod0.node).with_context(|| format!("load tree asset `{id}` variant {} ({})", v.name, lod0.node))?;
        let role = c.roles.first().cloned().unwrap_or_else(|| "tree:conifer".into());
        self.record(
            &format!("{context} asset `{id}`#{vi}"),
            &Decision {
                role: role.clone(),
                source: Some(Source::Scanned),
                matched_role: Some(role),
                chosen: vec![id.to_owned()],
                reason: format!("explicit tree asset `{id}` variant {} from {}", v.name, c.library),
                order: vec![Source::Scanned],
                skipped: Vec::new(),
                missing: None,
            },
        );
        Ok(Arc::new(mesh))
    }

    fn tree_available(&self, c: &Candidate) -> Result<()> {
        match c.source {
            Source::Procedural => {
                if c.library == "engine:tree_growth" { Ok(()) } else { bail!("not a tree generator") }
            }
            Source::Scanned => {
                if !Self::is_project(c) {
                    bail!("only project imports and packs carry tree LOD chains");
                }
                let e = self.lib_of(c)?.entry(&c.id)?;
                if e.variants.is_empty() { bail!("not imported as a tree (no LOD variants)") } else { Ok(()) }
            }
            Source::Generated => bail!("generated trees are not loadable on this branch"),
        }
    }

    /// LOD meshes of each variant of imported asset `id` (grounded as stored).
    fn project_variants(&self, c: &Candidate) -> Result<Vec<Vec<Arc<Mesh>>>> {
        let lib = self.lib_of(c)?;
        let id = c.id.as_str();
        let e = lib.entry(id)?;
        if e.variants.is_empty() {
            return Ok(vec![vec![Arc::new(lib.load(id, None)?)]]);
        }
        e.variants.iter().map(|v| v.lods.iter().map(|l| lib.load_stored(id, &l.node).map(Arc::new)).collect()).collect()
    }

    fn pick_available(&self, c: &Candidate, lib: Option<&PropLibrary>) -> Result<()> {
        if Self::is_project(c) {
            self.lib_of(c)?.entry(&c.id)?;
            return Ok(());
        }
        match c.library.as_str() {
            "assets/props" => prop_lods_in(lib.context("prop library missing")?, &c.id, Some(&self.base_dir)).map(|_| ()),
            "engine:grass_cards" => Ok(()),
            other => bail!("library `{other}` cannot fill a scatter rule"),
        }
    }

    /// Resolve `role` for a scatter rule into drawable picks; `Ok(None)` when an engine generator
    /// (grass) won and the caller builds it.
    pub fn picks(&self, context: &str, role: &str, lib: Option<&PropLibrary>) -> Result<(Decision, Option<Vec<Pick>>)> {
        let d = self.catalog.resolve(role, &self.policy, |c| self.pick_available(c, lib));
        self.record(context, &d);
        let mut out = Vec::new();
        for id in &d.chosen {
            let Some(c) = self.catalog.candidates.iter().find(|c| &c.id == id && Some(c.source) == d.source) else { continue };
            if c.library == "engine:grass_cards" {
                return Ok((d, None));
            }
            if Self::is_project(c) {
                for (vi, lods) in self.project_variants(c)?.into_iter().enumerate() {
                    out.push(Pick { id: format!("{id}#{vi}"), source: c.source, lods, footprint: None, weight: 1.0 });
                }
            } else {
                let lib = lib.context("prop library missing")?;
                let e = lib.entry(id)?;
                out.push(Pick { id: id.clone(), source: c.source, lods: prop_lods_in(lib, id, Some(&self.base_dir))?, footprint: e.footprint_m, weight: e.weight });
            }
        }
        Ok((d, Some(out)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_with_uninstalled_tree(dir: &Path) {
        let lock = json!({
            "schema": agf_assets::project_assets::LOCK_SCHEMA,
            "assets": {"fixture_pine": {
                "role": "tree:pine", "license": "CC0-1.0", "source": "https://example.invalid/pine",
                "imported": "2026-11-25T00:00:00Z",
                "input": {"entry": "p.gltf", "files": {}},
                "processing": {"tool": "fixture"},
                "library": {"source": "project-import", "source_url": "https://example.invalid/pine", "license": "CC0-1.0",
                    "author": "fixture", "gltf": "fixture_pine.gltf", "tags": ["conifer"],
                    "files": {"fixture_pine.gltf": {"sha256": "00", "bytes": 10}},
                    "variants": [{"name": "a", "lods": [{"node": "v0_lod0", "triangles": 100}]}]}
            }}
        });
        std::fs::write(dir.join("assets.lock.json"), lock.to_string()).unwrap();
    }

    #[test]
    fn uninstalled_imports_fall_back_with_a_fetch_hint_and_the_decision_is_logged() {
        let tmp = tempfile::tempdir().unwrap();
        lock_with_uninstalled_tree(tmp.path());
        let a = WorldAssets::for_project(tmp.path(), "w").unwrap();
        let sp = a.tree_species("test slot", None, "pine", 1, &TreeLod::default()).unwrap();
        assert_eq!(sp.id, "pine", "procedural fallback");
        let r = a.report();
        let d = &r["decisions"][0];
        assert_eq!(d["role"], "tree:pine");
        assert_eq!(d["source"], "procedural");
        assert!(d["skipped"][0]["reason"].as_str().unwrap().contains("agf assets fetch --all"), "{d}");
        // The role has an (uninstalled) ready-made asset: not reported as a library gap, but the
        // missing files are.
        let diags = a.diagnostics();
        assert!(diags.iter().any(|x| x.contains("not installed") && x.contains("fixture_pine")), "{diags:?}");
        assert!(!diags.iter().any(|x| x.starts_with("missing: tree:pine")), "{diags:?}");
    }

    #[test]
    fn policy_order_and_licence_allow_list_drive_scatter_picks() {
        let tmp = tempfile::tempdir().unwrap();
        // Procedural only: tag `barrel` resolves to the recipe barrel even though scans exist.
        std::fs::write(tmp.path().join("asset-policy.json"), r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#).unwrap();
        let a = WorldAssets::for_project(tmp.path(), "w").unwrap();
        let lib = PropLibrary::open_default().ok();
        let (d, picks) = a.picks("rule", "prop:barrel", lib.as_ref()).unwrap();
        assert_eq!(d.source, Some(Source::Procedural));
        if lib.is_some() {
            assert!(picks.unwrap().iter().all(|p| p.source == Source::Procedural));
        }
        // An unfilled role reports what it needs and that nothing builds.
        let (d, _) = a.picks("rule", "prop:market_stall", lib.as_ref()).unwrap();
        assert!(d.missing.unwrap().starts_with("missing: prop:market_stall; needs"));
        assert!(a.report()["policy"].as_str().unwrap().ends_with("asset-policy.json"));
    }

    fn write_broadleaf_tree_pack(project_dir: &Path, pack_dir: &Path) -> Result<()> {
        let recipe = agf_assets::mesh_gen::preset_brazier(0.45);
        let built = agf_assets::mesh_gen::build_glb(&recipe)?;
        let root_node = agf_assets::model::root_mesh_nodes(&built.glb_bytes)?
            .into_iter()
            .next()
            .context("generated test GLB has no root mesh node")?;
        let glb_sha = crate::cache_check::sha256_hex(&built.glb_bytes);
        let asset_dir = pack_dir.join("assets/hero_broadleaf");
        std::fs::create_dir_all(&asset_dir)?;
        std::fs::write(asset_dir.join("hero_broadleaf.glb"), &built.glb_bytes)?;

        let pack_manifest = json!({
            "schema": agf_assets::asset_pack::PACK_SCHEMA,
            "id": "test-broadleaf-pack",
            "version": "0.1.0",
            "description": "broadleaf pack fixture for policy extends",
            "visibility": "public",
            "compat": {
                "engine_min": agf_assets::asset_pack::engine_version(),
                "engine_max_exclusive": "99.0.0",
                "schemas": {
                    "model_library": agf_assets::model_library::MANIFEST_SCHEMA
                }
            },
            "roles": {
                "tree:broadleaf": ["hero_broadleaf"]
            },
            "assets": {
                "hero_broadleaf": {
                    "role": "tree:broadleaf",
                    "also_roles": [],
                    "tags": ["broadleaf"],
                    "license": "CC0-1.0",
                    "source": "https://example.invalid/hero_broadleaf",
                    "author": "fixture",
                    "redistribution": "allowed",
                    "bytes": built.glb_bytes.len(),
                    "provenance": {},
                    "library": {
                        "source": "project-import",
                        "source_url": "https://example.invalid/hero_broadleaf",
                        "license": "CC0-1.0",
                        "author": "fixture",
                        "gltf": "hero_broadleaf.glb",
                        "tags": ["broadleaf"],
                        "files": {
                            "hero_broadleaf.glb": {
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
        let pack_sha = crate::cache_check::sha256_hex(&pack_bytes);
        std::fs::write(pack_dir.join("pack.json"), &pack_bytes)?;

        let lock = json!({
            "schema": agf_assets::project_assets::LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "pack:test-broadleaf-pack@0.1.0": {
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

    #[test]
    fn castle_dragon_without_dedicated_policy_does_not_fall_back_on_tree_oak() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let pack_dir = dir.join("pack");
        write_broadleaf_tree_pack(dir, &pack_dir)?;

        // Mirror rivervale -> castle-dragon with ONLY rivervale.asset-policy.json (no castle-dragon policy).
        let repo_policy = agf_assets::tools_root().join("examples/worlds/rivervale.asset-policy.json");
        std::fs::copy(&repo_policy, dir.join("rivervale.asset-policy.json"))?;
        std::fs::write(
            dir.join("rivervale.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "rivervale",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 1}
            })
            .to_string(),
        )?;
        std::fs::write(
            dir.join("castle-dragon.world.json"),
            json!({
                "extends": "rivervale.world.json",
                "id": "castle-dragon"
            })
            .to_string(),
        )?;
        assert!(!dir.join("castle-dragon.asset-policy.json").exists());

        let desc = agf_assets::world::load_world(dir.join("castle-dragon.world.json"))?;
        let assets = WorldAssets::for_world(dir, &desc)?;
        let lod = TreeLod {
            impostor: agf_wb_impostor::ImpostorSettings { frames: 2, frame_px: 16 },
            ..Default::default()
        };
        let sp = assets.tree_species("castle-dragon oak", None, "oak", 1, &lod)?;
        assert!(
            sp.id.contains("imported hero_broadleaf"),
            "castle-dragon tree:oak must use scanned broadleaf pack via rivervale policy, got {}",
            sp.id
        );
        let r = assets.report();
        assert!(r["policy"].as_str().unwrap().ends_with("rivervale.asset-policy.json"), "{r}");
        assert_eq!(r["decisions"][0]["role"], "tree:oak");
        assert_eq!(r["decisions"][0]["source"], "scanned");
        assert_eq!(r["decisions"][0]["matched_role"], "tree:broadleaf");
        assert!(
            !assets.diagnostics().iter().any(|m| m.starts_with("missing: tree:oak")),
            "{:?}",
            assets.diagnostics()
        );
        Ok(())
    }

    #[test]
    fn changing_any_policy_file_on_extends_chain_invalidates_world_assets_and_scatter_cache() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        std::fs::write(
            dir.join("gp.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "gp",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 1},
                "layers": [{"id": "meadow", "role": "terrain:grass"}],
                "scatter": [{
                    "id": "barrels",
                    "tags": ["barrel"],
                    "density_per_ha": 4.0
                }]
            })
            .to_string(),
        )?;
        std::fs::write(dir.join("parent.world.json"), json!({"extends": "gp.world.json", "id": "parent"}).to_string())?;
        std::fs::write(dir.join("child.world.json"), json!({"extends": "parent.world.json", "id": "child"}).to_string())?;

        let gp_policy = dir.join("gp.asset-policy.json");
        let parent_policy = dir.join("parent.asset-policy.json");
        let child_policy = dir.join("child.asset-policy.json");
        std::fs::write(&gp_policy, json!({"schema": "rge-asset-policy/0.1", "order": ["procedural"]}).to_string())?;
        std::fs::write(&parent_policy, json!({"schema": "rge-asset-policy/0.1", "roles": {"tree:oak": {"accept": ["tree:broadleaf"]}}}).to_string())?;

        let desc = agf_assets::world::load_world(dir.join("child.world.json"))?;
        let mut cache = crate::world_scatter::ScatterRuleCache::default();
        let height = |_x: f32, _z: f32| 5.0f32;
        let run_scatter = |assets: &WorldAssets, cache: &mut crate::world_scatter::ScatterRuleCache| {
            let sw = agf_wb_scatter::ScatterWorld {
                height: &height,
                bounds: [-40.0, -40.0, 40.0, 40.0],
                water_level: Some(0.0),
                layers: &desc.layers,
                buildings: &[],
                roads: &[],
                obstacles: &[],
            };
            crate::world_scatter::build_scatter_incremental(&desc.scatter, sw, 1, dir, None, assets, cache)
        };

        let a0 = WorldAssets::for_world(dir, &desc)?;
        let fp0 = a0.fingerprint();
        let (_, _, _, rep0) = run_scatter(&a0, &mut cache)?;
        assert_eq!(rep0.rebuilt, vec!["barrels"]);

        // Control: no policy edits -> same fingerprint and scatter rule is reused.
        let a0_again = WorldAssets::for_world(dir, &desc)?;
        assert_eq!(a0_again.fingerprint(), fp0);
        let (_, _, _, rep_reuse) = run_scatter(&a0_again, &mut cache)?;
        assert!(rep_reuse.rebuilt.is_empty());
        assert_eq!(rep_reuse.reused, vec!["barrels"]);

        // 1. Edit grandparent policy -> fingerprint changes and scatter cache invalidates.
        std::fs::write(&gp_policy, json!({"schema": "rge-asset-policy/0.1", "order": ["procedural"], "note": "gp-v2"}).to_string())?;
        let a1 = WorldAssets::for_world(dir, &desc)?;
        let fp1 = a1.fingerprint();
        assert_ne!(fp1, fp0);
        let (_, _, _, rep1) = run_scatter(&a1, &mut cache)?;
        assert_eq!(rep1.rebuilt, vec!["barrels"]);
        assert!(rep1.reused.is_empty());

        // 2. Edit parent policy -> fingerprint changes and scatter cache invalidates.
        std::fs::write(&parent_policy, json!({"schema": "rge-asset-policy/0.1", "roles": {"tree:oak": {"accept": ["tree:broadleaf"], "match_height": false}}}).to_string())?;
        let a2 = WorldAssets::for_world(dir, &desc)?;
        let fp2 = a2.fingerprint();
        assert_ne!(fp2, fp1);
        let (_, _, _, rep2) = run_scatter(&a2, &mut cache)?;
        assert_eq!(rep2.rebuilt, vec!["barrels"]);

        // 3. Create child policy -> fingerprint changes and scatter cache invalidates.
        std::fs::write(&child_policy, json!({"schema": "rge-asset-policy/0.1", "roles": {"prop:barrel": {"order": ["procedural"]}}}).to_string())?;
        let a3 = WorldAssets::for_world(dir, &desc)?;
        let fp3 = a3.fingerprint();
        assert_ne!(fp3, fp2);
        let (_, _, _, rep3) = run_scatter(&a3, &mut cache)?;
        assert_eq!(rep3.rebuilt, vec!["barrels"]);

        // 4. Delete child policy -> fingerprint changes and scatter cache invalidates.
        std::fs::remove_file(&child_policy)?;
        let a4 = WorldAssets::for_world(dir, &desc)?;
        let fp4 = a4.fingerprint();
        assert_ne!(fp4, fp3);
        assert_eq!(fp4, fp2);
        let (_, _, _, rep4) = run_scatter(&a4, &mut cache)?;
        assert_eq!(rep4.rebuilt, vec!["barrels"]);
        Ok(())
    }
}
