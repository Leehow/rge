//! Hash-locked prop library (`assets/props/manifest.json`, schema `rge-prop-library/0.1`).
//!
//! Every prop has an id, selection `tags`, a local ground `footprint_m` (`[x, z]`, centred on the
//! origin, `+Z` = the prop's front, `+Y` up) and one source:
//! - `{"recipe": "recipes/x.json", "sha256": ...}`: an `agf-prop-recipe/0.1` file holding either a
//!   full `agf-mesh/0.1` [`MeshRecipe`] (`"mesh"`) or a reference to an engine generator preset
//!   (`"preset"` + `"params"`), plus optional scanned-material bindings (`"scanned"`);
//! - `{"glb": "models/x.glb", "sha256": ..., "source_url": ..., "license": "CC0-1.0"}`: an
//!   imported model.
//! - `{"model": "<id>", "node": "<piece>"}`: a scanned model from the model library
//!   ([`crate::model_library`], hash-locked per file there), optionally one named piece of a set.
//!   `footprint_m` may be omitted for these; it is then taken from the imported bounds.
//!
//! Scanned models are the default path: a scatter rule that selects by tag uses the recipe
//! props only for tags no scanned model carries (recipes stay as fallback and blockout).
//!
//! The bytes of every source file are verified against the manifest before use, exactly like the
//! PBR library ([`crate::pbr_library`]). Set `AGF_PROP_LIBRARY` to a directory to override the
//! default `<tools_root>/assets/props`.
use crate::{mesh_gen::MeshRecipe, village_gen};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const MANIFEST_SCHEMA: &str = "rge-prop-library/0.1";
pub const RECIPE_SCHEMA: &str = "agf-prop-recipe/0.1";

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum PropSourceEntry {
    Recipe {
        recipe: String,
        sha256: String,
    },
    Glb {
        glb: String,
        sha256: String,
        source_url: String,
        license: String,
    },
    Model {
        model: String,
        #[serde(default)]
        node: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropEntry {
    pub tags: Vec<String>,
    /// Ground footprint `[x, z]` in metres (local axes, centred on the origin). Required except
    /// for scanned models, whose footprint defaults to their imported bounds.
    #[serde(default)]
    pub footprint_m: Option<[f32; 2]>,
    #[serde(default = "d_up")]
    pub up_axis: String,
    /// Relative pick weight among props sharing a tag.
    #[serde(default = "d_weight")]
    pub weight: f32,
    pub source: PropSourceEntry,
}
fn d_up() -> String {
    "y".into()
}
fn d_weight() -> f32 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct PropManifest {
    pub schema: String,
    pub props: BTreeMap<String, PropEntry>,
}

/// Scanned-set binding for one recipe material: the PBR-library role and an albedo tint.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScannedBinding {
    pub role: String,
    #[serde(default = "d_tint")]
    pub tint: [f32; 3],
}
fn d_tint() -> [f32; 3] {
    [1.0; 3]
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeFile {
    schema: String,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    params: serde_json::Map<String, Value>,
    #[serde(default)]
    mesh: Option<MeshRecipe>,
    #[serde(default)]
    scanned: BTreeMap<String, ScannedBinding>,
}

/// A resolved, verified prop source.
#[derive(Debug, Clone)]
pub enum PropMesh {
    /// Built through [`crate::mesh_gen::build_glb`]; `scanned` maps recipe material names to
    /// library roles (applied by the client when the PBR library is present).
    Recipe { recipe: MeshRecipe, scanned: BTreeMap<String, ScannedBinding> },
    Glb { bytes: Vec<u8> },
    /// A scanned model from the model library (hashes verified when it is imported).
    Model { model: String, node: Option<String> },
}

pub fn library_dir() -> PathBuf {
    match std::env::var("AGF_PROP_LIBRARY") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => crate::tools_root().join("assets/props"),
    }
}

fn load_manifest_with_sha256(dir: &Path) -> Result<(PropManifest, String)> {
    let raw = std::fs::read(dir.join("manifest.json")).context("read prop manifest")?;
    let sha = hex(&Sha256::digest(&raw));
    let m: PropManifest = serde_json::from_slice(&raw).context("parse prop manifest")?;
    ensure!(m.schema == MANIFEST_SCHEMA, "unsupported prop manifest schema {}", m.schema);
    for (id, p) in &m.props {
        ensure!(!p.tags.is_empty(), "prop {id}: needs at least one tag");
        match (&p.footprint_m, &p.source) {
            (Some(f), _) => ensure!(f.iter().all(|v| v.is_finite() && *v > 0.0), "prop {id}: footprint_m must be positive"),
            (None, PropSourceEntry::Model { .. }) => {}
            (None, _) => bail!("prop {id}: footprint_m is required for recipe and GLB props"),
        }
        ensure!(p.up_axis == "y", "prop {id}: only up_axis \"y\" is supported");
        ensure!(p.weight.is_finite() && p.weight > 0.0, "prop {id}: weight must be positive");
        if let PropSourceEntry::Glb { license, source_url, .. } = &p.source {
            ensure!(license == "CC0-1.0", "prop {id}: only CC0-1.0 models are accepted");
            ensure!(source_url.starts_with("https://"), "prop {id}: source_url must be https");
        }
    }
    Ok((m, sha))
}

pub fn load_manifest(dir: &Path) -> Result<PropManifest> {
    load_manifest_with_sha256(dir).map(|(m, _)| m)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_verified(dir: &Path, id: &str, rel: &str, sha256: &str) -> Result<Vec<u8>> {
    ensure!(!rel.contains("..") && !rel.starts_with('/'), "prop {id}: source path escapes the library");
    let bytes = std::fs::read(dir.join(rel)).with_context(|| format!("read prop {id} source {rel}"))?;
    let digest = hex(&Sha256::digest(&bytes));
    ensure!(
        digest == sha256,
        "ASSET_HASH_MISMATCH: prop {id} source {rel} is {digest}, manifest locks {sha256}"
    );
    Ok(bytes)
}

fn param_u32(params: &serde_json::Map<String, Value>, key: &str, default: u32) -> Result<u32> {
    match params.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .with_context(|| format!("preset param `{key}` must be a u32")),
    }
}

/// Engine generator presets a recipe file may reference.
pub fn preset_recipe(name: &str, params: &serde_json::Map<String, Value>) -> Result<MeshRecipe> {
    Ok(match name {
        "village_gen:wooden_cart" => village_gen::preset_wooden_cart(),
        "village_gen:village_well" => village_gen::preset_village_well(),
        "village_gen:boulder" => village_gen::preset_boulder(param_u32(params, "seed", 7)?),
        "mesh_gen:brazier" => crate::mesh_gen::preset_brazier(
            params.get("bowl_radius").and_then(Value::as_f64).unwrap_or(0.44) as f32,
        ),
        other => bail!(
            "unknown prop preset `{other}` (known: village_gen:wooden_cart, village_gen:village_well, village_gen:boulder, mesh_gen:brazier)"
        ),
    })
}

/// Decode a verified `agf-prop-recipe/0.1` document.
pub fn parse_recipe(bytes: &[u8]) -> Result<PropMesh> {
    let f: RecipeFile = serde_json::from_slice(bytes).context("parse prop recipe")?;
    ensure!(f.schema == RECIPE_SCHEMA, "unsupported prop recipe schema {}", f.schema);
    let recipe = match (f.preset, f.mesh) {
        (Some(p), None) => preset_recipe(&p, &f.params)?,
        (None, Some(m)) => {
            ensure!(f.params.is_empty(), "params only apply to preset recipes");
            m
        }
        _ => bail!("a prop recipe needs exactly one of `preset` or `mesh`"),
    };
    for name in f.scanned.keys() {
        ensure!(recipe.materials.contains_key(name), "scanned binding for unknown material `{name}`");
    }
    Ok(PropMesh::Recipe { recipe, scanned: f.scanned })
}

/// A loaded prop library.
pub struct PropLibrary {
    pub dir: PathBuf,
    pub manifest: PropManifest,
    manifest_sha256: String,
}

impl PropLibrary {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let (manifest, manifest_sha256) =
            load_manifest_with_sha256(&dir).with_context(|| format!("prop library {}", dir.display()))?;
        Ok(Self { dir, manifest, manifest_sha256 })
    }

    pub fn open_default() -> Result<Self> {
        Self::open(library_dir())
    }

    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }

    /// Deterministic fingerprint of prop `id`, covering the canonical library directory, manifest
    /// content hash (loaded and live on-disk), entry metadata, and on-disk recipe/GLB bytes.
    pub fn entry_fingerprint(&self, id: &str) -> Result<String> {
        let e = self.entry(id)?;
        let canon = std::fs::canonicalize(&self.dir)
            .unwrap_or_else(|_| self.dir.clone())
            .to_string_lossy()
            .into_owned();
        let mut h = Sha256::new();
        h.update(canon.as_bytes());
        h.update([0]);
        h.update(self.manifest_sha256.as_bytes());
        h.update([0]);
        match std::fs::read(self.dir.join("manifest.json")) {
            Ok(raw) => h.update(Sha256::digest(&raw)),
            Err(_) => h.update(b"missing"),
        }
        h.update([0]);
        h.update(id.as_bytes());
        h.update([0]);
        for t in &e.tags {
            h.update(t.as_bytes());
            h.update([0]);
        }
        if let Some(fp) = e.footprint_m {
            h.update([1]);
            for v in fp {
                h.update(v.to_bits().to_le_bytes());
            }
        } else {
            h.update([0]);
        }
        h.update(e.up_axis.as_bytes());
        h.update([0]);
        h.update(e.weight.to_bits().to_le_bytes());
        match &e.source {
            PropSourceEntry::Recipe { recipe, sha256 } => {
                h.update(b"recipe\0");
                h.update(recipe.as_bytes());
                h.update([0]);
                h.update(sha256.as_bytes());
                h.update([0]);
                match std::fs::read(self.dir.join(recipe)) {
                    Ok(bytes) => {
                        h.update((bytes.len() as u64).to_le_bytes());
                        h.update(Sha256::digest(&bytes));
                    }
                    Err(_) => h.update(b"missing"),
                }
            }
            PropSourceEntry::Glb { glb, sha256, source_url, license } => {
                h.update(b"glb\0");
                h.update(glb.as_bytes());
                h.update([0]);
                h.update(sha256.as_bytes());
                h.update([0]);
                h.update(source_url.as_bytes());
                h.update([0]);
                h.update(license.as_bytes());
                h.update([0]);
                match std::fs::read(self.dir.join(glb)) {
                    Ok(bytes) => {
                        h.update((bytes.len() as u64).to_le_bytes());
                        h.update(Sha256::digest(&bytes));
                    }
                    Err(_) => h.update(b"missing"),
                }
            }
            PropSourceEntry::Model { model, node } => {
                h.update(b"model\0");
                h.update(model.as_bytes());
                h.update([0]);
                if let Some(n) = node {
                    h.update([1]);
                    h.update(n.as_bytes());
                } else {
                    h.update([0]);
                }
            }
        }
        Ok(hex(&h.finalize()))
    }

    pub fn entry(&self, id: &str) -> Result<&PropEntry> {
        self.manifest.props.get(id).with_context(|| format!("unknown prop `{id}`"))
    }

    /// Ids of props carrying any of `tags`, in manifest (sorted id) order.
    pub fn with_any_tag(&self, tags: &[String]) -> Vec<&str> {
        self.manifest
            .props
            .iter()
            .filter(|(_, p)| p.tags.iter().any(|t| tags.contains(t)))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// Verified source for `id`.
    pub fn load(&self, id: &str) -> Result<PropMesh> {
        let e = self.entry(id)?;
        match &e.source {
            PropSourceEntry::Recipe { recipe, sha256 } => {
                parse_recipe(&read_verified(&self.dir, id, recipe, sha256)?).with_context(|| format!("prop {id}"))
            }
            PropSourceEntry::Glb { glb, sha256, .. } => Ok(PropMesh::Glb { bytes: read_verified(&self.dir, id, glb, sha256)? }),
            PropSourceEntry::Model { model, node } => Ok(PropMesh::Model { model: model.clone(), node: node.clone() }),
        }
    }

    /// Whether `id` is a scanned (model-library) prop.
    pub fn is_scanned(&self, id: &str) -> bool {
        self.manifest.props.get(id).is_some_and(|p| matches!(p.source, PropSourceEntry::Model { .. }))
    }

    /// Props for a tag rule with scans preferred: every scanned prop carrying any of `tags`, plus
    /// the recipe/GLB props carrying at least one requested tag that no scanned prop covers.
    /// `scanned_ok` filters scanned props that are actually available (e.g. their files load).
    pub fn select_preferring_scans(&self, tags: &[String], scanned_ok: impl Fn(&str) -> bool) -> Vec<&str> {
        let ids = self.with_any_tag(tags);
        let scans: Vec<&str> = ids.iter().copied().filter(|id| self.is_scanned(id) && scanned_ok(id)).collect();
        let covered: Vec<&String> = tags
            .iter()
            .filter(|t| scans.iter().any(|id| self.manifest.props[*id].tags.contains(t)))
            .collect();
        ids.into_iter()
            .filter(|id| {
                if self.is_scanned(id) {
                    return scans.contains(id);
                }
                self.manifest.props[*id].tags.iter().any(|t| tags.contains(t) && !covered.contains(&t))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prop_is_hash_locked_and_builds_within_its_footprint() -> Result<()> {
        let lib = PropLibrary::open_default()?;
        assert!(lib.manifest.props.len() >= 15);
        for (id, entry) in &lib.manifest.props {
            let PropMesh::Recipe { recipe, .. } = lib.load(id)? else {
                continue;
            };
            let built = crate::mesh_gen::build_glb(&recipe).with_context(|| format!("build prop {id}"))?;
            assert!(built.triangles > 0, "{id}");
            let audit = crate::mesh_gen::audit_glb(&built.glb_bytes)?;
            assert_eq!(audit["valid"], serde_json::json!(true), "prop {id} GLB audit: {audit}");
            assert_eq!(audit["has_normals"], serde_json::json!(true), "prop {id} GLB audit: {audit}");
            // Declared footprint covers the built ground extent (20% slack for jittered parts).
            let ext = [built.bounds_max[0] - built.bounds_min[0], built.bounds_max[2] - built.bounds_min[2]];
            let fp = entry.footprint_m.expect("recipe footprint");
            for k in 0..2 {
                assert!(ext[k] <= fp[k] * 1.2 + 0.05, "prop {id}: built extent {ext:?} exceeds footprint {fp:?}");
            }
        }
        assert!(!lib.with_any_tag(&["cloth".into()]).is_empty());
        Ok(())
    }

    #[test]
    fn tampered_recipe_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("recipes")).unwrap();
        std::fs::write(tmp.path().join("recipes/a.json"), br#"{"schema":"agf-prop-recipe/0.1","preset":"village_gen:wooden_cart"}"#).unwrap();
        let manifest = serde_json::json!({
            "schema": MANIFEST_SCHEMA,
            "props": {"a": {"tags": ["cart"], "footprint_m": [2, 3], "source": {"recipe": "recipes/a.json", "sha256": "00".repeat(32)}}}
        });
        std::fs::write(tmp.path().join("manifest.json"), manifest.to_string()).unwrap();
        let lib = PropLibrary::open(tmp.path()).unwrap();
        let err = format!("{:#}", lib.load("a").unwrap_err());
        assert!(err.contains("ASSET_HASH_MISMATCH"), "{err}");
    }

    #[test]
    fn tag_rules_prefer_scans_and_keep_recipes_for_uncovered_tags() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = serde_json::json!({
            "schema": MANIFEST_SCHEMA,
            "props": {
                "barrel-recipe": {"tags": ["barrel"], "footprint_m": [1, 1], "source": {"recipe": "r.json", "sha256": "00"}},
                "hay-recipe": {"tags": ["hay"], "footprint_m": [1, 1], "source": {"recipe": "r.json", "sha256": "00"}},
                "barrel-scan": {"tags": ["barrel", "container"], "source": {"model": "wine_barrel_01"}},
                "sack-scan": {"tags": ["sack"], "source": {"model": "missing_bag", "node": "a"}}
            }
        });
        std::fs::write(tmp.path().join("manifest.json"), manifest.to_string()).unwrap();
        let lib = PropLibrary::open(tmp.path()).unwrap();
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(lib.select_preferring_scans(&tags(&["barrel", "hay"]), |_| true), vec!["barrel-scan", "hay-recipe"]);
        // An unavailable scan does not hide anything and is not selected.
        assert_eq!(lib.select_preferring_scans(&tags(&["sack"]), |id| id != "sack-scan"), Vec::<&str>::new());
        assert_eq!(lib.select_preferring_scans(&tags(&["barrel"]), |_| false), vec!["barrel-recipe"]);
        // Recipes still need a footprint.
        let bad = serde_json::json!({"schema": MANIFEST_SCHEMA, "props": {"x": {"tags": ["x"], "source": {"recipe": "r.json", "sha256": "00"}}}});
        std::fs::write(tmp.path().join("manifest.json"), bad.to_string()).unwrap();
        assert!(PropLibrary::open(tmp.path()).is_err());
    }

    #[test]
    fn recipe_documents_are_validated() {
        assert!(parse_recipe(br#"{"schema":"agf-prop-recipe/0.1","preset":"nope"}"#).is_err());
        assert!(parse_recipe(br#"{"schema":"agf-prop-recipe/0.1"}"#).is_err());
        let ok = parse_recipe(br#"{"schema":"agf-prop-recipe/0.1","preset":"village_gen:boulder","params":{"seed":3}}"#);
        assert!(matches!(ok, Ok(PropMesh::Recipe { .. })));
    }
}
