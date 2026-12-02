//! Asset packs, `agf-pack/0.1` (ADR-024; docs/05 §5.6, docs/12 §8.6).
//!
//! A pack is a versioned directory of processed, engine-ready assets that any project can load
//! directly: LOD chains, impostor atlases, foliage atlases, and data such as tree-generator
//! presets. It is built from projects' imports (`agf pack build`), stored outside the engine
//! repository, and installed into a project only explicitly (`agf pack add`), which records
//! `pack:<id>@<version>` in the project lockfile. Installed pack assets resolve in the same
//! ready-made tier as the project's own imports.
//!
//! Layout: `<id>-<version>/pack.json` (manifest), `LICENSES.md` (generated licence summary with
//! required attributions), `assets/<asset>/<files>` (byte-identical copies of the processed
//! files), `data/<files>`. The manifest carries pack id and version, engine and schema
//! compatibility, per asset its roles, tags, size, every file's SHA-256, provenance (source URL
//! or generator + prompt, inputs and processing settings) and licence, plus the redistribution
//! verdict. Builds are deterministic: no timestamps, sorted keys, copied bytes.
//!
//! Redistribution gate (`assets/roles/redistribution.json`, exact ids, never inferred): the
//! declared licence — or, for generated assets, `generated_from.generator` — selects an entry;
//! an unknown id refuses the build. `excluded` assets are left out of public packs (allowed in
//! `--private` ones); `flagged` ones are included with the flag in the manifest and LICENSES.
use crate::{
    model_library::{MANIFEST_SCHEMA, ModelEntry, ModelLibrary, ModelManifest},
    project_assets::ProjectAssets,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub const PACK_SCHEMA: &str = "agf-pack/0.1";
pub const LIST_SCHEMA: &str = "agf-pack-list/0.1";
pub const MANIFEST_FILE: &str = "pack.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Compat {
    /// Engine versions `[min, max_exclusive)`.
    pub engine_min: String,
    pub engine_max_exclusive: String,
    /// Schemas the payload is written in.
    pub schemas: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackAsset {
    pub role: String,
    #[serde(default)]
    pub also_roles: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub license: String,
    pub source: String,
    #[serde(default)]
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_from: Option<Value>,
    /// `allowed`, or `flagged: <note>`.
    pub redistribution: String,
    pub bytes: u64,
    /// Inputs (URL/path + SHA-256) and processing settings, from the importing project's lock.
    pub provenance: Value,
    /// The processed model-library entry; files live under `assets/<id>/`.
    pub library: ModelEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataFile {
    pub kind: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackManifest {
    pub schema: String,
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// `public` or `private`.
    pub visibility: String,
    pub compat: Compat,
    /// Role -> asset ids filling it.
    pub roles: BTreeMap<String, Vec<String>>,
    pub assets: BTreeMap<String, PackAsset>,
    #[serde(default)]
    pub data: BTreeMap<String, DataFile>,
    /// Gate outcome: flags carried by included assets, assets left out (and why).
    pub redistribution: Value,
    pub totals: Value,
}

/// A pack recipe (`agf-pack-list/0.1`): which project imports and data go into a pack.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackList {
    pub schema: String,
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "d_public")]
    pub visibility: String,
    #[serde(default)]
    pub from: Vec<ListSource>,
    /// Built-in data sets: `tree-growth-presets`.
    #[serde(default)]
    pub data: Vec<String>,
}
fn d_public() -> String {
    "public".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListSource {
    /// Project directory (relative to the list file).
    pub project: String,
    /// Selectors: `tree:` (role prefix), `ground:flower` (role), `id:<asset>`, `tag:<tag>`;
    /// empty = everything the project imported.
    #[serde(default)]
    pub select: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LicenseClass {
    #[default]
    Redistributable,
    DemoOnly,
}

#[derive(Debug, Clone, Deserialize)]
struct GateEntry {
    #[serde(default)]
    class: LicenseClass,
    public: String,
    private: String,
    #[serde(default)]
    attribution: bool,
    #[serde(default)]
    flag: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct GateTable {
    schema: String,
    licenses: BTreeMap<String, GateEntry>,
    generators: BTreeMap<String, GateEntry>,
}

static GATE: LazyLock<GateTable> = LazyLock::new(|| {
    let t: GateTable = serde_json::from_str(include_str!("../../../assets/roles/redistribution.json")).expect("bundled redistribution table");
    assert_eq!(t.schema, "rge-redistribution/0.1");
    t
});

/// Gate verdict for one asset in a pack of `visibility`.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Allowed { attribution: bool },
    Flagged { attribution: bool, flag: String },
    Excluded { reason: String },
}

pub(crate) fn is_demo_only_license(license: &str) -> bool {
    GATE.licenses.get(license).is_some_and(|entry| entry.class == LicenseClass::DemoOnly)
}

#[cfg(test)]
pub(crate) fn demo_only_test_license() -> &'static str {
    GATE.licenses.iter().find(|(_, entry)| entry.class == LicenseClass::DemoOnly)
        .expect("table must declare a demo-only licence").0.as_str()
}

/// Apply the redistribution gate; an unknown licence or generator is an error.
pub fn gate(license: &str, generated_from: Option<&Value>, visibility: &str) -> Result<Verdict> {
    let (key, entry) = match generated_from.filter(|_| !is_demo_only_license(license)) {
        Some(g) => {
            let id = g["generator"].as_str().context("generated asset without `generated_from.generator`: unknown terms, refused")?;
            (format!("generator `{id}`"), GATE.generators.get(id).with_context(|| format!("generator `{id}` has no redistribution entry: unknown terms, refused"))?)
        }
        None => (format!("licence `{license}`"), GATE.licenses.get(license).with_context(|| format!("licence `{license}` is unknown to the redistribution gate: refused"))?),
    };
    let rule = if visibility == "private" { &entry.private } else { &entry.public };
    Ok(match rule.as_str() {
        "allowed" => Verdict::Allowed { attribution: entry.attribution },
        "flagged" => Verdict::Flagged { attribution: entry.attribution, flag: entry.flag.clone().unwrap_or_else(|| "generated asset".into()) },
        "excluded" => Verdict::Excluded { reason: format!("{key}: {} ({visibility} pack)", entry.flag.clone().unwrap_or_else(|| "not redistributable".into())) },
        "refused" => bail!("{key}: {} — refused in a {visibility} pack", entry.flag.clone().unwrap_or_else(|| "not redistributable".into())),
        other => bail!("redistribution table: bad rule `{other}` for {key}"),
    })
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn version_tuple(v: &str) -> Result<(u64, u64, u64)> {
    let p: Vec<u64> = v.split('.').map(|x| x.parse().with_context(|| format!("bad version `{v}`"))).collect::<Result<_>>()?;
    ensure!(p.len() == 3, "version `{v}` must be MAJOR.MINOR.PATCH");
    Ok((p[0], p[1], p[2]))
}

/// The running engine's version (workspace version).
pub fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub(crate) fn compat() -> Compat {
    let (ma, mi, _) = version_tuple(engine_version()).unwrap();
    let max = if ma == 0 { format!("0.{}.0", mi + 1) } else { format!("{}.0.0", ma + 1) };
    Compat {
        engine_min: engine_version().into(),
        engine_max_exclusive: max,
        schemas: BTreeMap::from([
            ("model_library".into(), MANIFEST_SCHEMA.into()),
            ("roles".into(), crate::asset_roles::ROLES_SCHEMA.into()),
            ("project_assets".into(), crate::project_assets::LOCK_SCHEMA.into()),
            ("world".into(), crate::world::WORLD_SCHEMA.into()),
        ]),
    }
}

fn selected(sel: &[String], id: &str, roles: &[String], tags: &[String]) -> bool {
    sel.is_empty()
        || sel.iter().any(|s| {
            if let Some(x) = s.strip_prefix("id:") {
                x == id
            } else if let Some(t) = s.strip_prefix("tag:") {
                tags.iter().any(|g| g == t)
            } else if s.ends_with(':') {
                roles.iter().any(|r| r.starts_with(s.as_str()))
            } else {
                roles.iter().any(|r| r == s)
            }
        })
}

pub struct BuildReport {
    pub dir: PathBuf,
    pub manifest: PackManifest,
    pub licenses_md: String,
}

/// Build the pack described by `list` (paths relative to `base`) into `<out>/<id>-<version>/`.
pub fn build(list: &PackList, base: &Path, out: &Path) -> Result<BuildReport> {
    ensure!(list.schema == LIST_SCHEMA, "unsupported pack list schema {}", list.schema);
    ensure!(list.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !list.id.is_empty(), "pack id must be [A-Za-z0-9_-]+");
    version_tuple(&list.version)?;
    ensure!(list.visibility == "public" || list.visibility == "private", "visibility must be public or private");
    let mut assets: BTreeMap<String, PackAsset> = BTreeMap::new();
    let mut payload: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut excluded = Vec::new();
    let mut flags = BTreeMap::new();
    let mut attributions: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    for src in &list.from {
        let dir = base.join(&src.project);
        let p = ProjectAssets::open(&dir)?.with_context(|| format!("{} has no assets.lock.json", dir.display()))?;
        for (id, a) in &p.lock.assets {
            let roles = p.roles_of(id);
            if !selected(&src.select, id, &roles, &a.library.tags) {
                continue;
            }
            ensure!(!assets.contains_key(id), "asset id `{id}` selected twice");
            if let Some(m) = p.missing.get(id) {
                bail!("asset `{id}` is not installed ({m}); run `{}` first", p.fetch_hint());
            }
            let generated = a.generated_from.clone();
            let verdict = gate(&a.license, generated.as_ref(), &list.visibility).with_context(|| format!("asset `{id}`"))?;
            let (redistribution, attribution) = match &verdict {
                Verdict::Excluded { reason } => {
                    excluded.push(json!({"id": id, "reason": reason}));
                    continue;
                }
                Verdict::Allowed { attribution } => ("allowed".to_owned(), *attribution),
                Verdict::Flagged { attribution, flag } => {
                    flags.insert(id.clone(), flag.clone());
                    (format!("flagged: {flag}"), *attribution)
                }
            };
            if attribution {
                attributions.insert(id.clone(), (a.author.clone(), a.source.clone(), a.license.clone()));
            }
            let mut bytes = 0;
            for rel in a.library.files.keys() {
                let b = p.library.read(id, rel)?;
                bytes += b.len() as u64;
                payload.insert(format!("assets/{id}/{rel}"), b);
            }
            assets.insert(
                id.clone(),
                PackAsset {
                    role: a.role.clone(),
                    also_roles: a.also_roles.clone(),
                    tags: a.library.tags.clone(),
                    license: a.license.clone(),
                    source: a.source.clone(),
                    author: a.author.clone(),
                    generated_from: generated,
                    redistribution,
                    bytes,
                    provenance: json!({"inputs": a.input.files, "alpha": a.input.alpha, "processing": a.processing}),
                    library: a.library.clone(),
                },
            );
        }
    }
    let mut data = BTreeMap::new();
    for d in &list.data {
        match d.as_str() {
            "tree-growth-presets" => {
                for name in crate::tree_growth::PRESETS {
                    let p = crate::tree_growth::TreeParams::preset(name).unwrap();
                    let b = serde_json::to_vec_pretty(&p)? ;
                    let rel = format!("data/tree-presets/{name}.json");
                    data.insert(rel.clone(), DataFile { kind: "tree-growth-preset (trees.species entry)".into(), sha256: sha_hex(&b), bytes: b.len() as u64 });
                    payload.insert(rel, b);
                }
            }
            other => bail!("unknown pack data set `{other}` (known: tree-growth-presets)"),
        }
    }
    ensure!(!assets.is_empty() || !data.is_empty(), "pack `{}` selects nothing", list.id);
    let mut roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, a) in &assets {
        for r in std::iter::once(&a.role).chain(&a.also_roles) {
            roles.entry(r.clone()).or_default().push(id.clone());
        }
    }
    let mut licenses: BTreeMap<String, usize> = BTreeMap::new();
    for a in assets.values() {
        *licenses.entry(a.license.clone()).or_default() += 1;
    }
    let total: u64 = payload.values().map(|b| b.len() as u64).sum();
    let manifest = PackManifest {
        schema: PACK_SCHEMA.into(),
        id: list.id.clone(),
        version: list.version.clone(),
        description: list.description.clone(),
        visibility: list.visibility.clone(),
        compat: compat(),
        roles,
        assets,
        data,
        redistribution: json!({"public_ok": list.visibility == "public", "licenses": licenses, "flagged": flags, "excluded": excluded}),
        totals: json!({"assets": 0, "files": payload.len(), "payload_bytes": total}),
    };
    let mut manifest = manifest;
    manifest.totals["assets"] = json!(manifest.assets.len());
    let licenses_md = licenses_md(&manifest, &attributions);
    let name = format!("{}-{}", list.id, list.version);
    let dest = out.join(&name);
    let tmp = out.join(format!(".tmp-{name}"));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    for (rel, b) in &payload {
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, b)?;
    }
    std::fs::write(tmp.join(MANIFEST_FILE), serde_json::to_string_pretty(&manifest)? + "\n")?;
    std::fs::write(tmp.join("LICENSES.md"), &licenses_md)?;
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(BuildReport { dir: dest, manifest, licenses_md })
}

fn licenses_md(m: &PackManifest, attributions: &BTreeMap<String, (String, String, String)>) -> String {
    let mut s = format!("# Licences — pack `{}` {}\n\nGenerated by `agf pack build` (agf-pack/0.1). Visibility: {}.\n\n", m.id, m.version, m.visibility);
    s += "| asset | role | licence | author | source | redistribution |\n|---|---|---|---|---|---|\n";
    for (id, a) in &m.assets {
        s += &format!("| {id} | {} | {} | {} | {} | {} |\n", a.role, a.license, a.author, a.source, a.redistribution);
    }
    s += "\n## Required attributions\n\n";
    if attributions.is_empty() {
        s += "None: every included asset is licensed without an attribution requirement (e.g. CC0-1.0). Crediting the authors above is still appreciated.\n";
    } else {
        for (id, (author, source, lic)) in attributions {
            s += &format!("- {id}: by {author}, {source}, licensed {lic}\n");
        }
    }
    if !m.data.is_empty() {
        s += "\n## Data\n\nEngine-authored data (tree-generator presets) under the engine's licence.\n";
    }
    if let Some(ex) = m.redistribution["excluded"].as_array().filter(|a| !a.is_empty()) {
        s += "\n## Left out by the redistribution gate\n\n";
        for e in ex {
            s += &format!("- {}: {}\n", e["id"].as_str().unwrap_or(""), e["reason"].as_str().unwrap_or(""));
        }
    }
    s
}

/// An opened pack directory.
pub struct InstalledPack {
    pub dir: PathBuf,
    pub manifest: PackManifest,
    /// Model library over `assets/` with the pack's entries.
    pub library: ModelLibrary,
    /// SHA-256 of `pack.json`.
    pub manifest_sha256: String,
    /// Assets with absent or wrongly sized files.
    pub missing: BTreeMap<String, String>,
}

impl InstalledPack {
    pub fn reference(&self) -> String {
        format!("pack:{}@{}", self.manifest.id, self.manifest.version)
    }

    pub fn open(dir: &Path) -> Result<InstalledPack> {
        let raw = std::fs::read(dir.join(MANIFEST_FILE)).with_context(|| format!("read {}/{MANIFEST_FILE}", dir.display()))?;
        let manifest: PackManifest = serde_json::from_slice(&raw).with_context(|| format!("parse {}/{MANIFEST_FILE}", dir.display()))?;
        ensure!(manifest.schema == PACK_SCHEMA, "unsupported pack schema {}", manifest.schema);
        let v = version_tuple(engine_version())?;
        ensure!(
            version_tuple(&manifest.compat.engine_min)? <= v && v < version_tuple(&manifest.compat.engine_max_exclusive)?,
            "pack {}@{} needs engine [{}, {}), this is {}",
            manifest.id,
            manifest.version,
            manifest.compat.engine_min,
            manifest.compat.engine_max_exclusive,
            engine_version()
        );
        for (k, want) in &manifest.compat.schemas {
            let have = compat().schemas.get(k).cloned();
            // Existing packs were built from 0.1 locks and need no repack or hash change.
            let legacy_lock = k == "project_assets" && want == crate::project_assets::LEGACY_LOCK_SCHEMA;
            ensure!(legacy_lock || have.as_deref() == Some(want.as_str()), "pack schema `{k}` = {want}, engine supports {have:?}");
        }
        for a in manifest.assets.values() {
            crate::asset_roles::parse_role(&a.role)?;
        }
        let mm = ModelManifest {
            schema: MANIFEST_SCHEMA.into(),
            models: manifest.assets.iter().map(|(id, a)| (id.clone(), a.library.clone())).collect(),
            shared: Default::default(),
            demo_only: false,
        };
        crate::model_library::validate_manifest(&mm, false)?;
        let assets_dir = dir.join("assets");
        let mut missing = BTreeMap::new();
        for (id, e) in &mm.models {
            for (rel, f) in &e.files {
                match std::fs::metadata(assets_dir.join(id).join(rel)) {
                    Ok(m) if m.len() == f.bytes => {}
                    _ => {
                        missing.insert(id.clone(), format!("{rel} absent or wrong size"));
                        break;
                    }
                }
            }
        }
        Ok(InstalledPack { dir: dir.to_path_buf(), manifest, library: ModelLibrary::from_parts(assets_dir, mm), manifest_sha256: sha_hex(&raw), missing })
    }

    /// Hash every file (assets and data). Returns (files checked, bytes, problems).
    pub fn verify(&self) -> (usize, u64, Vec<String>) {
        let (mut n, mut bytes, mut problems) = (0, 0, Vec::new());
        for (id, e) in &self.library.manifest.models {
            for rel in e.files.keys() {
                match self.library.read(id, rel) {
                    Ok(b) => {
                        n += 1;
                        bytes += b.len() as u64;
                    }
                    Err(err) => problems.push(format!("{id}/{rel}: {err:#}")),
                }
            }
        }
        for (rel, f) in &self.manifest.data {
            match std::fs::read(self.dir.join(rel)) {
                Ok(b) if sha_hex(&b) == f.sha256 => {
                    n += 1;
                    bytes += b.len() as u64;
                }
                Ok(_) => problems.push(format!("{rel}: ASSET_HASH_MISMATCH")),
                Err(e) => problems.push(format!("{rel}: {e}")),
            }
        }
        (n, bytes, problems)
    }
}

/// Sum of all payload bytes a manifest lists (for the size shown before an install).
pub fn manifest_bytes(m: &PackManifest) -> u64 {
    m.assets.values().flat_map(|a| a.library.files.values().map(|f| f.bytes)).sum::<u64>() + m.data.values().map(|d| d.bytes).sum::<u64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_follows_the_table_and_refuses_unknown_terms() {
        assert_eq!(gate("CC0-1.0", None, "public").unwrap(), Verdict::Allowed { attribution: false });
        assert!(matches!(gate("CC-BY-4.0", None, "public").unwrap(), Verdict::Allowed { attribution: true }));
        assert!(gate("Proprietary", None, "public").is_err());
        let g = |id: &str| json!({"generator": id, "prompt": "a cart"});
        assert!(matches!(gate("x", Some(&g("tripo")), "public").unwrap(), Verdict::Flagged { .. }));
        assert!(matches!(gate("x", Some(&g("codex-image")), "public").unwrap(), Verdict::Flagged { .. }));
        assert!(matches!(gate("x", Some(&g("hunyuan3d")), "public").unwrap(), Verdict::Excluded { .. }));
        assert!(matches!(gate("x", Some(&g("hunyuan3d")), "private").unwrap(), Verdict::Allowed { .. }));
        assert!(gate("x", Some(&g("someone-else")), "private").is_err());
        assert!(gate("x", Some(&json!({})), "public").is_err());
    }

    /// A fixture project with one installed asset whose bytes we write ourselves.
    fn fixture(dir: &Path, id: &str, license: &str, generated: Option<Value>) {
        let gltf = br#"{"asset":{"version":"2.0"}}"#;
        let sha: String = sha_hex(gltf);
        std::fs::create_dir_all(dir.join(format!(".assets/{id}"))).unwrap();
        std::fs::write(dir.join(format!(".assets/{id}/{id}.gltf")), gltf).unwrap();
        let lock_path = dir.join("assets.lock.json");
        let mut lock: Value = std::fs::read(&lock_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({"schema": crate::project_assets::LOCK_SCHEMA, "assets": {}}));
        lock["assets"][id] = json!({
            "role": "prop:crate", "also_roles": ["prop:container"], "license": license, "source": "https://example.invalid/x", "author": "fixture",
            "imported": "2026-11-25T00:00:00Z", "input": {"entry": "x.gltf", "files": {}}, "processing": {"tool": "fixture"}, "generated_from": generated,
            "library": {"source": "project-import", "source_url": "https://example.invalid/x", "license": license, "author": "fixture",
                "gltf": format!("{id}.gltf"), "tags": ["crate"], "files": {format!("{id}.gltf"): {"sha256": sha, "bytes": gltf.len()}}}
        });
        std::fs::write(lock_path, lock.to_string()).unwrap();
    }

    fn list(vis: &str) -> PackList {
        serde_json::from_value(json!({"schema": LIST_SCHEMA, "id": "test-pack", "version": "0.1.0", "visibility": vis, "from": [{"project": "proj", "select": ["prop:"]}], "data": ["tree-growth-presets"]})).unwrap()
    }

    #[test]
    fn s01_demo_assets_are_refused_publicly_and_left_out_privately() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        let license = demo_only_test_license();
        let generator = GATE.generators.keys().next().unwrap();
        fixture(&proj, "crate_cc0", "CC0-1.0", None);
        fixture(&proj, "crate_demo", license, Some(json!({"generator": generator})));
        let out = tmp.path().join("out");
        let err = build(&list("public"), tmp.path(), &out).err().expect("demo assets must refuse public build");
        assert!(format!("{err:#}").contains("refused in a public pack"), "{err:#}");
        assert!(!out.join("test-pack-0.1.0").exists());
        let private = build(&list("private"), tmp.path(), &out).unwrap();
        assert!(private.manifest.assets.contains_key("crate_cc0"));
        assert!(!private.manifest.assets.contains_key("crate_demo"));
        assert_eq!(private.manifest.redistribution["excluded"][0]["id"], "crate_demo");
    }

    #[test]
    fn build_is_deterministic_verifies_and_gates_generated_assets() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fixture(&proj, "crate_a", "CC0-1.0", None);
        fixture(&proj, "crate_gen", "Tencent Hunyuan community", Some(json!({"generator": "hunyuan3d", "prompt": "crate"})));
        let out = tmp.path().join("out");
        let r = build(&list("public"), tmp.path(), &out).unwrap();
        assert!(r.manifest.assets.contains_key("crate_a"));
        assert!(!r.manifest.assets.contains_key("crate_gen"), "hunyuan output left out of a public pack");
        assert_eq!(r.manifest.redistribution["excluded"][0]["id"], "crate_gen");
        assert_eq!(r.manifest.roles["prop:container"], vec!["crate_a"]);
        assert!(r.licenses_md.contains("Left out by the redistribution gate"));
        let first = std::fs::read(r.dir.join(MANIFEST_FILE)).unwrap();
        let r2 = build(&list("public"), tmp.path(), &out).unwrap();
        assert_eq!(first, std::fs::read(r2.dir.join(MANIFEST_FILE)).unwrap(), "deterministic manifest");
        // Open + verify; a tampered file is reported.
        let p = InstalledPack::open(&r2.dir).unwrap();
        assert_eq!(p.reference(), "pack:test-pack@0.1.0");
        let (n, _, problems) = p.verify();
        assert!(n >= 6 && problems.is_empty(), "{problems:?}");
        std::fs::write(r2.dir.join("assets/crate_a/crate_a.gltf"), b"{\"asset\":{\"version\":\"2.1\"}}").unwrap();
        assert!(InstalledPack::open(&r2.dir).unwrap().verify().2.iter().any(|e| e.contains("ASSET_HASH_MISMATCH")));
        // Private packs may carry it.
        let r3 = build(&list("private"), tmp.path(), &out).unwrap();
        assert!(r3.manifest.assets.contains_key("crate_gen"));
        // Unknown licence refuses the build.
        fixture(&proj, "crate_x", "All rights reserved", None);
        assert!(format!("{:#}", build(&list("public"), tmp.path(), &out).err().unwrap()).contains("unknown to the redistribution gate"));
    }
}
