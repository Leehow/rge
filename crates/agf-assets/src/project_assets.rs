//! Project-owned imported assets (ADR-023): the project lockfile `<project>/assets.lock.json`
//! (schema `rge-project-assets/0.2`) and the installed files under `<project>/.assets/`
//! (gitignored; `asset_dir` in the lockfile or `AGF_PROJECT_ASSETS` overrides the location).
//! Relative pack paths use this same asset root.
//! [`ProjectAssets::open`] is the sole resolver for lockfile pack references, including hot reload.
//!
//! The lockfile is the project's record of what it imported and from where: per asset the role,
//! the licence and source **declared by the importing agent**, the input files with their URLs
//! (provenance) and SHA-256, the processing tool and settings, and the processed library entry
//! (`rge-model-library/0.1` shape, every output file hash-locked). The engine reads installed
//! files only through that entry, so a project builds only from bytes it locked. A lockfile
//! without files is reproduced with `agf assets fetch --all --project <dir>`; until then each
//! missing file is a diagnostic and the role falls back.
use crate::model_library::{MANIFEST_SCHEMA, ModelEntry, ModelLibrary, ModelManifest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub const LOCK_SCHEMA: &str = "rge-project-assets/0.2";
pub const LEGACY_LOCK_SCHEMA: &str = "rge-project-assets/0.1";
pub const LOCK_FILE: &str = "assets.lock.json";
const DEFAULT_ASSET_DIR: &str = ".assets";

/// One input file as fetched or copied by the importer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputFile {
    /// Where the importer got it (`https://...` or the local path it was given).
    pub from: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportInput {
    /// Entry glTF/GLB, relative to the staged input.
    pub entry: String,
    pub files: BTreeMap<String, InputFile>,
    /// Cut-out base-colour texture -> separate opacity mask (both input-relative).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub alpha: BTreeMap<String, String>,
}

/// One imported asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedAsset {
    /// The role it was imported for, and any further roles it fills.
    pub role: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_roles: Vec<String>,
    /// Licence id as declared by the importer (never inferred).
    pub license: String,
    /// Source page as declared by the importer.
    pub source: String,
    #[serde(default)]
    pub author: String,
    pub imported: String,
    pub input: ImportInput,
    /// Tool, version and settings that produced the processed files.
    pub processing: Value,
    /// Validation results against the role requirements at import time.
    #[serde(default)]
    pub validation: Value,
    /// The processed, hash-locked model-library entry (files under `<asset_dir>/<id>/`).
    pub library: ModelEntry,
    /// Generator provenance for generated assets (`generator`, model, prompt, seed, terms); its
    /// `generator` id selects the redistribution rule ([`crate::asset_pack::gate`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_from: Option<Value>,
}

/// A pack the project installed explicitly (`agf pack add`), keyed `pack:<id>@<version>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackRef {
    /// Source of the pack (asset-root-relative path, URL, or legacy local path).
    pub from: String,
    /// Installed directory relative to the asset root, or an exact machine-local path.
    pub path: String,
    /// SHA-256 of the pack's `pack.json` at install time.
    pub pack_sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Lockfile {
    pub schema: String,
    #[serde(default = "d_dir")]
    pub asset_dir: String,
    #[serde(default)]
    pub note: String,
    pub assets: BTreeMap<String, LockedAsset>,
    #[serde(default)]
    pub packs: BTreeMap<String, PackRef>,
    /// Provenance of fetched file sets (e.g. textures and HDRIs), keyed by source and ID.
    /// A PBR library manifest, not this metadata, binds sets to roles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sets: BTreeMap<String, Value>,
}
fn d_dir() -> String {
    DEFAULT_ASSET_DIR.into()
}

/// Installed asset root for a directory without a project lockfile.
pub fn default_asset_root(project: &Path) -> PathBuf {
    asset_root(project, DEFAULT_ASSET_DIR, std::env::var_os("AGF_PROJECT_ASSETS").as_deref())
}

fn asset_root(project: &Path, asset_dir: &str, override_root: Option<&std::ffi::OsStr>) -> PathBuf {
    match override_root {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => project.join(asset_dir),
    }
}

/// A project's lockfile and installed asset library.
pub struct ProjectAssets {
    pub project: PathBuf,
    pub lock: Lockfile,
    /// Model library over the installed files (dir = asset dir, manifest = lockfile entries).
    pub library: ModelLibrary,
    /// Locked assets whose files are absent or do not match (with the reason).
    pub missing: BTreeMap<String, String>,
    /// Installed packs the lockfile references (opened and size-checked).
    pub packs: Vec<crate::asset_pack::InstalledPack>,
    /// Referenced packs that could not be opened or do not match their recorded hash.
    pub pack_problems: BTreeMap<String, String>,
    /// Unresolved manifests and legacy primary manifests to watch for appearance or repair.
    pub pack_manifest_watches: BTreeSet<PathBuf>,
}

impl ProjectAssets {
    /// `None` when `project` has no lockfile.
    pub fn open(project: &Path) -> Result<Option<ProjectAssets>> {
        let pack_dir = Self::pack_root_override();
        Self::open_with_roots(
            project,
            std::env::var_os("AGF_PROJECT_ASSETS").as_deref(),
            pack_dir.as_deref(),
        )
    }

    fn open_with_roots(
        project: &Path,
        override_root: Option<&std::ffi::OsStr>,
        pack_dir: Option<&Path>,
    ) -> Result<Option<ProjectAssets>> {
        let path = project.join(LOCK_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let raw = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        let lock: Lockfile = serde_json::from_slice(&raw).with_context(|| format!("parse {}", path.display()))?;
        let legacy_lock = lock.schema == LEGACY_LOCK_SCHEMA;
        ensure!(legacy_lock || lock.schema == LOCK_SCHEMA,
            "{}: unsupported schema {}; use a reader for that version or migrate the lock to {LOCK_SCHEMA}",
            path.display(), lock.schema);
        let dir = asset_root(project, &lock.asset_dir, override_root);
        for (id, a) in &lock.assets {
            crate::asset_roles::parse_role(&a.role).with_context(|| format!("{}: asset {id}", path.display()))?;
            for r in &a.also_roles {
                crate::asset_roles::parse_role(r).with_context(|| format!("{}: asset {id}", path.display()))?;
            }
            ensure!(!a.license.trim().is_empty(), "{}: asset {id} has no declared licence", path.display());
            ensure!(!a.source.trim().is_empty(), "{}: asset {id} has no declared source", path.display());
        }
        let manifest = ModelManifest {
            schema: MANIFEST_SCHEMA.into(),
            models: lock.assets.iter().map(|(id, a)| (id.clone(), a.library.clone())).collect(),
            shared: Default::default(),
            demo_only: false,
        };
        crate::model_library::validate_manifest(&manifest, false).with_context(|| format!("{}", path.display()))?;
        let mut missing = BTreeMap::new();
        for (id, e) in &manifest.models {
            for (rel, f) in &e.files {
                let p = dir.join(id).join(rel);
                match std::fs::metadata(&p) {
                    Ok(m) if m.len() == f.bytes => {}
                    Ok(m) => {
                        missing.insert(id.clone(), format!("{rel}: {} bytes, lockfile says {}", m.len(), f.bytes));
                        break;
                    }
                    Err(_) => {
                        missing.insert(id.clone(), format!("{rel} not installed"));
                        break;
                    }
                }
            }
        }
        let mut packs = Vec::new();
        let mut pack_problems = BTreeMap::new();
        let mut pack_manifest_watches = BTreeSet::new();
        for (key, r) in &lock.packs {
            let p = Path::new(&r.path);
            // On Windows, joining a root-relative path (e.g. an old Mac path) keeps the
            // project's drive; a fully absolute path replaces it.
            let rooted = p.has_root();
            let recorded = if rooted { project.join(p) } else { dir.join(p) };
            let manifest = |dir: &Path| dir.join(crate::asset_pack::MANIFEST_FILE);
            let mut pdir = recorded.clone();
            // Only a genuinely absent manifest on an old machine-local reference can fall back.
            // A malformed, unreadable or mismatched manifest never selects a different pack.
            if legacy_lock && rooted
                && std::fs::symlink_metadata(manifest(&recorded)).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                && let (Some(name), Some(root)) = (p.file_name(), pack_dir)
            {
                let alt = root.join(name);
                let alt_manifest = manifest(&alt);
                if alt != recorded {
                    pack_manifest_watches.insert(manifest(&recorded));
                    if alt_manifest.is_file() {
                        pdir = alt;
                    } else {
                        pack_manifest_watches.insert(alt_manifest);
                    }
                }
            }
            let installed = crate::asset_pack::InstalledPack::open(&pdir).and_then(|ip| {
                ensure!(&ip.reference() == key, "{} holds {}", pdir.display(), ip.reference());
                ensure!(ip.manifest_sha256 == r.pack_sha256,
                    "{}/pack.json changed since it was added (sha256 {})", pdir.display(), ip.manifest_sha256);
                Ok(ip)
            });
            match installed {
                Ok(ip) => packs.push(ip),
                Err(e) => {
                    pack_manifest_watches.insert(manifest(&pdir));
                    let hint = format!("install the locked pack at {}, or intentionally update the lock with `agf pack add <source> --project \"{}\"`",
                        recorded.display(), project.display());
                    pack_problems.insert(key.clone(), format!("{e:#}; {hint}"));
                }
            }
        }
        Ok(Some(ProjectAssets { project: project.to_path_buf(), lock, library: ModelLibrary::from_parts(dir, manifest), missing, packs, pack_problems, pack_manifest_watches }))
    }

    /// The sole host override for the project lock's recorded pack paths.
    pub fn pack_root_override() -> Option<PathBuf> {
        std::env::var_os("AGF_PACK_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
    }

    /// Select an installed, lock-validated pack by exact reference, or by an unambiguous
    /// unversioned id. Count locked versions, not installed versions, to avoid host-dependent
    /// choices when only some of the locked packs are present.
    pub fn world_model_pack(&self, spec: &str) -> Result<&ModelLibrary> {
        let id = spec.strip_prefix("pack:").context("expected a pack: reference")?;
        let key = if id.contains('@') {
            spec
        } else {
            let mut versions = self.lock.packs.keys().filter(|k| {
                k.strip_prefix("pack:").and_then(|v| v.split_once('@')).is_some_and(|(name, _)| name == id)
            });
            let key = versions.next().with_context(|| format!("{spec} not in project lock"))?;
            ensure!(versions.next().is_none(), "{spec} has multiple locked versions; specify pack:<id>@<version>");
            key
        };
        ensure!(self.lock.packs.contains_key(key), "{key} not in project lock");
        self.packs.iter().find(|p| p.reference() == key).map(|p| &p.library).with_context(|| {
            self.pack_problems.get(key).map_or_else(|| format!("{key} not installed"), |why| format!("{key}: {why}"))
        })
    }

    /// The library holding asset `id`: the project's own imports, else an installed pack.
    pub fn library_with(&self, id: &str) -> Option<&ModelLibrary> {
        if self.library.manifest.models.contains_key(id) {
            return Some(&self.library);
        }
        self.packs.iter().find(|p| p.library.manifest.models.contains_key(id)).map(|p| &p.library)
    }

    /// The model library behind a catalog `library` name (`project:<dir>` or `pack:<id>@<v>`).
    pub fn library_for(&self, library: &str) -> Option<&ModelLibrary> {
        if library.starts_with("project:") {
            return Some(&self.library);
        }
        self.packs.iter().find(|p| p.reference() == library).map(|p| &p.library)
    }

    /// Every role an installed (or locked) asset fills.
    pub fn roles_of(&self, id: &str) -> Vec<String> {
        self.lock.assets.get(id).map(|a| std::iter::once(a.role.clone()).chain(a.also_roles.iter().cloned()).collect()).unwrap_or_default()
    }

    /// The fetch command that reproduces this project's assets.
    pub fn fetch_hint(&self) -> String {
        format!("agf assets fetch --all --project {}", self.project.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::Digest;

    fn write_lock(dir: &Path, files: Value) {
        let lock = json!({
            "schema": LOCK_SCHEMA,
            "assets": {"cube": {
                "role": "prop:crate", "license": "CC0-1.0", "source": "https://example.invalid/cube",
                "imported": "2026-11-25T00:00:00Z",
                "input": {"entry": "cube.gltf", "files": {}},
                "processing": {"tool": "test"},
                "library": {"source": "project-import", "source_url": "https://example.invalid/cube", "license": "CC0-1.0",
                    "author": "fixture", "gltf": "cube.gltf", "tags": ["crate"], "files": files}
            }}
        });
        std::fs::write(dir.join(LOCK_FILE), lock.to_string()).unwrap();
    }

    #[test]
    fn relative_packs_use_the_project_asset_root() {
        use crate::asset_pack::{MANIFEST_FILE, PACK_SCHEMA, engine_version};

        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let default_root = project.join(".assets");
        let override_root = tmp.path().join("override");
        let pack_path = "packs/tiny-0.1.0";
        let reference = "pack:tiny@0.1.0";
        let manifest = json!({
            "schema": PACK_SCHEMA, "id": "tiny", "version": "0.1.0", "visibility": "private",
            "compat": {"engine_min": engine_version(), "engine_max_exclusive": "999.0.0", "schemas": {}},
            "roles": {}, "assets": {}, "redistribution": {}, "totals": {}
        }).to_string();
        for root in [&default_root, &override_root] {
            let dir = root.join(pack_path);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(MANIFEST_FILE), &manifest).unwrap();
        }
        let sha: String = sha2::Sha256::digest(manifest.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let lock = json!({
            "schema": LOCK_SCHEMA, "assets": {}, "packs": {
                (reference): {"path": pack_path, "from": pack_path, "pack_sha256": sha, "bytes": 0}
            }
        });
        std::fs::write(project.join(LOCK_FILE), lock.to_string()).unwrap();

        // Pass the environment value through the same loader without mutating the process environment.
        for (value, expected) in [
            (None, &default_root),
            (Some(std::ffi::OsStr::new("")), &default_root),
            (Some(override_root.as_os_str()), &override_root),
        ] {
            let p = ProjectAssets::open_with_roots(&project, value, None).unwrap().unwrap();
            assert!(p.pack_problems.is_empty(), "{:?}", p.pack_problems);
            assert_eq!(&p.library.dir, expected);
            assert_eq!(p.packs.len(), 1);
            assert_eq!(p.packs[0].dir, expected.join(pack_path));
        }

        // A changed manifest in the override must be rejected even when the default copy is good.
        std::fs::write(override_root.join(pack_path).join(MANIFEST_FILE), format!("{manifest}\n")).unwrap();
        let p = ProjectAssets::open_with_roots(&project, Some(override_root.as_os_str()), None).unwrap().unwrap();
        assert!(p.packs.is_empty());
        assert!(p.pack_problems[reference].contains("changed since it was added"));

        let missing_root = tmp.path().join("missing");
        let pack_store = default_root.join("packs");
        let p = ProjectAssets::open_with_roots(&project, Some(missing_root.as_os_str()), Some(&pack_store)).unwrap().unwrap();
        assert!(p.packs.is_empty());
        assert!(p.pack_problems[reference].contains("install the locked pack"));
    }

    #[test]
    fn lockfile_without_installed_files_reports_them_missing() {
        let tmp = tempfile::tempdir().unwrap();
        write_lock(tmp.path(), json!({"cube.gltf": {"sha256": "00".repeat(32), "bytes": 2}}));
        let p = ProjectAssets::open_with_roots(tmp.path(), None, None).unwrap().unwrap();
        assert!(p.missing["cube"].contains("not installed"), "{:?}", p.missing);
        assert!(p.fetch_hint().contains("agf assets fetch --all"));
        // Installed with the locked bytes: present, and reads verify the hash.
        std::fs::create_dir_all(tmp.path().join(".assets/cube")).unwrap();
        std::fs::write(tmp.path().join(".assets/cube/cube.gltf"), b"{}").unwrap();
        let sha: String = sha2::Sha256::digest(b"{}").iter().map(|b| format!("{b:02x}")).collect();
        write_lock(tmp.path(), json!({"cube.gltf": {"sha256": sha, "bytes": 2}}));
        let p = ProjectAssets::open_with_roots(tmp.path(), None, None).unwrap().unwrap();
        assert!(p.missing.is_empty());
        assert_eq!(p.library.read("cube", "cube.gltf").unwrap(), b"{}");
        // Tampered bytes are rejected on read.
        std::fs::write(tmp.path().join(".assets/cube/cube.gltf"), b"[]").unwrap();
        assert!(format!("{:#}", p.library.read("cube", "cube.gltf").unwrap_err()).contains("ASSET_HASH_MISMATCH"));
    }

    #[test]
    fn lockfile_needs_declared_licence_and_a_known_role() {
        let tmp = tempfile::tempdir().unwrap();
        write_lock(tmp.path(), json!({}));
        let mut v: Value = serde_json::from_slice(&std::fs::read(tmp.path().join(LOCK_FILE)).unwrap()).unwrap();
        v["assets"]["cube"]["license"] = json!(" ");
        std::fs::write(tmp.path().join(LOCK_FILE), v.to_string()).unwrap();
        assert!(ProjectAssets::open(tmp.path()).is_err());
        v["assets"]["cube"]["license"] = json!("CC0-1.0");
        v["assets"]["cube"]["role"] = json!("vehicle:cart");
        std::fs::write(tmp.path().join(LOCK_FILE), v.to_string()).unwrap();
        assert!(ProjectAssets::open(tmp.path()).is_err());
        assert!(ProjectAssets::open(&tmp.path().join("nowhere")).unwrap().is_none());
    }

    #[test]
    fn example_project_lock_verifies_when_installed() {
        // The rivervale example's imports (ADR-023): the lockfile is in git, the files are not.
        // Without `agf assets fetch --all --project examples/worlds` this check is not run.
        let dir = crate::tools_root().join("examples/worlds");
        let Some(p) = ProjectAssets::open(&dir).unwrap() else { return };
        for (id, a) in &p.lock.assets {
            let req = crate::asset_roles::requirements(&a.role).unwrap();
            let bytes: u64 = a.library.files.values().map(|f| f.bytes).sum();
            assert!(bytes as f64 / 1e6 <= req.max_bytes_mb, "{id}: {bytes} bytes over the {} budget", a.role);
            for v in &a.library.variants {
                assert!(v.lods.windows(2).all(|w| w[1].triangles < w[0].triangles), "{id} {}", v.name);
                assert!(v.lods[0].triangles <= req.lod_triangles[0], "{id} LOD0 over budget");
            }
            assert!(a.input.files.values().all(|f| f.sha256.len() == 64), "{id}: input hashes");
            if p.missing.contains_key(id) {
                eprintln!("not_run: {id} not installed ({})", p.fetch_hint());
                continue;
            }
            for rel in a.library.files.keys() {
                p.library.read(id, rel).unwrap();
            }
        }
    }

    #[test]
    fn only_legacy_machine_local_lock_falls_back_to_pack_store() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let pack_root = tmp.path().join("packs");
        let pack_dir = pack_root.join("sample-0.1.0");
        std::fs::create_dir_all(&pack_dir)?;
        let mut compat = crate::asset_pack::compat();
        compat.schemas.insert("project_assets".into(), LEGACY_LOCK_SCHEMA.into());
        let raw = serde_json::to_vec(&json!({
            "schema": "agf-pack/0.1", "id": "sample", "version": "0.1.0",
            "visibility": "public", "compat": compat,
            "roles": {}, "assets": {}, "data": {}, "redistribution": {}, "totals": {}
        }))?;
        std::fs::write(pack_dir.join("pack.json"), &raw)?;
        let sha: String = sha2::Sha256::digest(&raw).iter().map(|b| format!("{b:02x}")).collect();
        let project = tmp.path().join("project");
        std::fs::create_dir(&project)?;
        let recorded_dir = project.join("recorded/sample-0.1.0");
        let recorded = recorded_dir.to_str().unwrap();
        let sets = BTreeMap::from([(
            "source_a:set".to_owned(),
            json!({"license": "CC0-1.0", "maps": {"diff": {"sha256": "fixture"}}}),
        )]);
        let mut lock = json!({
            "schema": LEGACY_LOCK_SCHEMA, "assets": {}, "sets": sets,
            "packs": {"pack:sample@0.1.0": {
                "path": recorded, "from": recorded, "pack_sha256": sha, "bytes": raw.len()
            }}
        });
        let write_lock = |lock: &Value| std::fs::write(project.join(LOCK_FILE), lock.to_string());
        write_lock(&lock)?;
        let open = |root| -> Result<ProjectAssets> { Ok(ProjectAssets::open_with_roots(&project, None, root)?.unwrap()) };

        let reference = "pack:sample@0.1.0";
        let no_store = open(None)?;
        assert!(no_store.packs.is_empty());
        assert!(no_store.pack_problems[reference].contains("install the locked pack"));
        let opened = open(Some(&pack_root))?;
        assert!(opened.pack_problems.is_empty(), "{:?}", opened.pack_problems);
        assert_eq!(opened.packs.len(), 1);
        assert_eq!(opened.packs[0].reference(), reference);
        assert_eq!(opened.packs[0].dir, pack_dir);
        assert_eq!(opened.pack_manifest_watches, BTreeSet::from([recorded_dir.join("pack.json")]));
        let lib = opened.world_model_pack("pack:sample@0.1.0")?;
        assert!(std::ptr::eq(lib, opened.world_model_pack("pack:sample")?));
        assert_eq!(lib.dir, pack_dir.join("assets"));
        assert!(opened.world_model_pack("pack:unlisted").is_err());
        assert_eq!(opened.lock.sets, sets);
        lock["packs"]["pack:sample@0.2.0"] = lock["packs"]["pack:sample@0.1.0"].clone();
        write_lock(&lock)?;
        let ambiguous = open(Some(&pack_root))?;
        assert!(ambiguous.world_model_pack("pack:sample").is_err());
        assert!(ambiguous.world_model_pack("pack:sample@0.1.0").is_ok());
        lock["packs"].as_object_mut().unwrap().remove("pack:sample@0.2.0");
        lock.as_object_mut().unwrap().remove("sets");
        write_lock(&lock)?;
        assert!(open(Some(&pack_root))?.lock.sets.is_empty());

        // New machine-local locks and portable locks of either version may not use the store.
        for (schema, path) in [
            (LOCK_SCHEMA, recorded),
            (LOCK_SCHEMA, "packs/sample-0.1.0"),
            (LEGACY_LOCK_SCHEMA, "packs/sample-0.1.0"),
        ] {
            let mut non_fallback = lock.clone();
            non_fallback["schema"] = json!(schema);
            non_fallback["packs"][reference]["path"] = json!(path);
            write_lock(&non_fallback)?;
            let opened = open(Some(&pack_root))?;
            let expected = if Path::new(path).has_root() { recorded_dir.clone() } else { project.join(".assets").join(path) };
            assert!(opened.packs.is_empty(), "{schema}: {path}");
            assert!(opened.pack_problems[reference].contains("install the locked pack"));
            assert!(opened.pack_problems[reference].contains(&expected.display().to_string()));
            assert_eq!(opened.pack_manifest_watches, BTreeSet::from([expected.join("pack.json")]));
        }

        let mut unsupported = lock.clone();
        unsupported["schema"] = json!("rge-project-assets/99.0");
        write_lock(&unsupported)?;
        let err = open(Some(&pack_root)).err().expect("unknown versions must not resolve");
        assert!(err.to_string().contains("migrate the lock"));
        write_lock(&lock)?;

        // A genuinely missing store copy is also watched for installation.
        let empty_store = tmp.path().join("empty-store");
        let opened = open(Some(&empty_store))?;
        assert!(opened.packs.is_empty());
        assert_eq!(opened.pack_manifest_watches, BTreeSet::from([
            recorded_dir.join("pack.json"), empty_store.join("sample-0.1.0/pack.json")
        ]));

        // An invalid recorded pack must not silently fall back to the valid store copy.
        std::fs::create_dir_all(&recorded_dir)?;
        let mut changed = raw.clone();
        changed.push(b' ');
        std::fs::write(recorded_dir.join("pack.json"), changed)?;
        let opened = open(Some(&pack_root))?;
        assert!(opened.packs.is_empty());
        assert!(opened.pack_problems[reference].contains("changed since it was added"));
        assert!(opened.pack_problems[reference].contains("install the locked pack"));
        assert!(opened.world_model_pack("pack:sample").is_err());
        let mut wrong_pack: Value = serde_json::from_slice(&raw)?;
        wrong_pack["id"] = json!("wrong");
        std::fs::write(recorded_dir.join("pack.json"), wrong_pack.to_string())?;
        let opened = open(Some(&pack_root))?;
        assert!(opened.packs.is_empty());
        assert!(opened.pack_problems[reference].contains("holds pack:wrong@0.1.0"));
        std::fs::write(recorded_dir.join("pack.json"), b"invalid JSON")?;
        let opened = open(Some(&pack_root))?;
        assert!(opened.packs.is_empty());
        assert!(opened.pack_problems[reference].contains("parse"));
        Ok(())
    }

    #[test]
    fn lod_chains_must_decrease() {
        let tmp = tempfile::tempdir().unwrap();
        write_lock(tmp.path(), json!({"cube.gltf": {"sha256": "00", "bytes": 2}}));
        let mut v: Value = serde_json::from_slice(&std::fs::read(tmp.path().join(LOCK_FILE)).unwrap()).unwrap();
        v["assets"]["cube"]["library"]["variants"] = json!([{"name": "a", "lods": [{"node": "l0", "triangles": 10}, {"node": "l1", "triangles": 10}]}]);
        std::fs::write(tmp.path().join(LOCK_FILE), v.to_string()).unwrap();
        assert!(format!("{:#}", ProjectAssets::open(tmp.path()).err().unwrap()).contains("must decrease"));
    }
}
