//! Asset resolution order as data (ADR-023; docs/12 §8, docs/05).
//!
//! The engine suggests no third-party sources: projects own their content. An agent asks for a
//! **role** (`tree:pine`, `prop:barrel`, `ground:flower`; vocabulary and requirements in
//! [`crate::asset_roles`]) and the engine resolves it over what is installed:
//!
//! | source       | what                                                                          |
//! |--------------|-------------------------------------------------------------------------------|
//! | `scanned`    | ready-made assets: the project's imports (`<project>/assets.lock.json` + `.assets/`), packs it installed (`agf-pack/0.1`, ADR-024) and the CC0 scans still bundled in `assets/` until A-MIGRATE |
//! | `generated`  | image/3D-provider output with `generated_from` provenance (`assets/generated`) |
//! | `procedural` | engine generators: growth-tree presets, grass tufts, prop recipes, building kits |
//!
//! [`Catalog::resolve`] walks the sources in the policy order (default: scanned, generated,
//! procedural — the most realistic installed source first). Within a source the requested role
//! is tried before the policy's `accept` substitutes, so a broadleaf scan only stands in for an
//! oak when the policy says so. Every call returns a [`Decision`] with the chosen candidates,
//! the reason, and what was skipped and why. A role no ready-made or generated asset fills
//! carries the [`crate::asset_roles::missing_message`] diagnostic: what is missing, what it must
//! satisfy, and the fallback used — without naming any source.
//!
//! The project policy `<project>/asset-policy.json` (schema `rge-asset-policy/0.1`) reorders or
//! forbids sources globally or per role, holds the licence allow-list (`allow_licenses`),
//! prefers or forbids candidate ids, and widens roles (`accept`, `also`). Resolution is pure:
//! the catalog is plain data and availability is a caller closure.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

pub const POLICY_SCHEMA: &str = "rge-asset-policy/0.1";

static POLICY_JSON_SCHEMA: std::sync::LazyLock<jsonschema::Validator> = std::sync::LazyLock::new(|| {
    let schema = serde_json::from_str(include_str!("../../../schemas/rge-asset-policy-v0.1.schema.json")).unwrap();
    jsonschema::options().build(&schema).expect("bundled asset policy schema")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Scanned,
    Generated,
    Procedural,
}
impl Source {
    pub const ALL: [Source; 3] = [Source::Scanned, Source::Generated, Source::Procedural];
    pub fn name(self) -> &'static str {
        match self {
            Source::Scanned => "scanned",
            Source::Generated => "generated",
            Source::Procedural => "procedural",
        }
    }
    pub fn parse(s: &str) -> Result<Source> {
        Ok(match s {
            "scanned" => Source::Scanned,
            "generated" => Source::Generated,
            "procedural" => Source::Procedural,
            other => bail!("unknown asset source `{other}` (known: scanned, generated, procedural)"),
        })
    }
}

/// Licence string of engine-generated (procedural) candidates: no third-party terms.
pub const ENGINE_LICENSE: &str = "engine-procedural";

/// One thing a library can supply for one or more roles.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    /// Id within its library (prop id, vegetation model id, `oak` preset, kit id).
    pub id: String,
    pub source: Source,
    /// `assets/props`, `assets/vegetation`, `assets/generated`, `engine:tree_growth`, ...
    pub library: String,
    pub roles: Vec<String>,
    pub tags: Vec<String>,
    pub name: String,
    pub license: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Bytes stored in the repository (0 for generators).
    pub bytes: u64,
    /// Triangles per LOD, nearest first, when stored (empty for generators: built at load).
    pub lod_triangles: Vec<u64>,
    /// Model-library id and node behind a scanned prop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_from: Option<Value>,
    /// Relative pick weight among candidates of one role.
    pub weight: f32,
    /// Files present (a locked project asset may be missing until fetched).
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Per-role override in a policy file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolePolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<Source>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbid_sources: Vec<Source>,
    /// Substitute roles tried (in order, after the role itself) within each source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
    /// Extra roles whose candidates join the chosen set from the same source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// Candidate ids to use first (only these, when any is available in the winning source).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prefer: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbid: Vec<String>,
    /// Trees: scale a scanned tree to the requested species height (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_height: Option<bool>,
}

/// `rge-asset-policy/0.1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default = "d_order")]
    pub order: Vec<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbid_sources: Vec<Source>,
    /// Licence allow-list for ready-made and generated candidates (empty: any declared licence).
    /// Procedural candidates carry no third-party licence and are always allowed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_licenses: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub roles: BTreeMap<String, RolePolicy>,
    /// Project-defined CC0 adapters in acquisition order; not an engine source catalogue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc0_sources: Vec<String>,
    /// Project-defined generation providers, tried after CC0 sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generators: Vec<String>,
}
fn d_order() -> Vec<Source> {
    Source::ALL.to_vec()
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            schema: POLICY_SCHEMA.into(),
            note: String::new(),
            order: d_order(),
            forbid_sources: Vec::new(),
            allow_licenses: Vec::new(),
            roles: BTreeMap::new(),
            cc0_sources: Vec::new(),
            generators: Vec::new(),
        }
    }
}

/// Result of resolving asset policy files along a world's `extends` chain.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPolicy {
    /// Effective policy after merging root-to-leaf along the `extends` chain.
    pub policy: Policy,
    /// Human-readable description of the policy source(s) (`<file>`, `<parent> -> <child>`, or
    /// `"default"`).
    pub source: String,
    /// Every policy file that contributed to `policy`, ordered root-to-leaf.
    pub files: Vec<PathBuf>,
    /// Every candidate policy file path along the chain (existing or absent), ordered
    /// root-to-leaf, so pack/cache watchers invalidate when any policy on the chain is edited,
    /// created, or deleted.
    pub watched_paths: Vec<PathBuf>,
    /// Deterministic SHA-256 hex fingerprint covering the resolved policy and every policy file on
    /// the chain captured at resolution time.
    pub fingerprint: String,
}

fn stable_path_key(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(cp) = std::fs::canonicalize(parent) {
            return cp.join(name);
        }
    }
    p.to_path_buf()
}

fn hash_file_bytes(h: &mut Sha256, bytes: Option<&[u8]>) {
    match bytes {
        Some(raw) => {
            h.update(b"file\0");
            h.update((raw.len() as u64).to_le_bytes());
            h.update(Sha256::digest(raw));
        }
        None => {
            h.update(b"absent\0");
        }
    }
}

/// Merge a child `rge-asset-policy/0.1` JSON object onto a parent policy JSON object.
/// Top-level fields present in `over` override the parent's; inside `roles`, same-named role
/// entries in `over` replace the parent's entry while other parent roles remain intact.
/// Omitted acquisition lists inherit; explicit empty lists clear the corresponding list.
fn merge_policy_json(base: &mut Value, over: Value) {
    let (Some(b), Some(o)) = (base.as_object_mut(), over.as_object()) else {
        *base = over;
        return;
    };
    for (k, v) in o {
        if k == "roles"
            && let Some(over_roles) = v.as_object()
        {
            let base_roles = b
                .entry("roles".to_owned())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Some(br) = base_roles.as_object_mut() {
                for (role, role_policy) in over_roles {
                    br.insert(role.clone(), role_policy.clone());
                }
            } else {
                *base_roles = v.clone();
            }
        } else {
            b.insert(k.clone(), v.clone());
        }
    }
}

fn compute_policy_fingerprint(
    source: &str,
    policy: &Policy,
    active_files: &[(PathBuf, Vec<u8>)],
    watched_paths: &[PathBuf],
) -> String {
    let mut active_raw_by_key: HashMap<PathBuf, &[u8]> = HashMap::with_capacity(active_files.len());
    let mut h = Sha256::new();
    h.update(b"asset-policy-chain/v1\0");
    h.update(source.as_bytes());
    h.update([0]);
    if let Ok(pb) = serde_json::to_vec(policy) {
        h.update(Sha256::digest(&pb));
    }
    h.update([0]);
    for (p, raw) in active_files {
        let key = stable_path_key(p);
        h.update(b"active:");
        h.update(key.to_string_lossy().as_bytes());
        h.update([0]);
        hash_file_bytes(&mut h, Some(raw));
        h.update([0]);
        active_raw_by_key.insert(key, raw.as_slice());
    }
    h.update(b"watched\0");
    for p in watched_paths {
        let key = stable_path_key(p);
        h.update(key.to_string_lossy().as_bytes());
        h.update([0]);
        if let Some(&raw) = active_raw_by_key.get(&key) {
            hash_file_bytes(&mut h, Some(raw));
        } else {
            let raw = std::fs::read(p).ok();
            hash_file_bytes(&mut h, raw.as_deref());
        }
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Policy {
    pub fn from_value(v: &Value) -> Result<Policy> {
        if let Err(e) = POLICY_JSON_SCHEMA.validate(v) {
            bail!("asset policy schema mismatch at {}: {e}", e.instance_path());
        }
        let p: Policy = serde_json::from_value(v.clone()).context("parse asset policy")?;
        ensure!(p.schema == POLICY_SCHEMA, "unsupported asset policy schema {}", p.schema);
        let dup = |o: &[Source]| (1..o.len()).any(|i| o[..i].contains(&o[i]));
        ensure!(!dup(&p.order), "asset policy order lists a source twice");
        for (role, r) in &p.roles {
            ensure!(role.contains(':'), "asset policy role `{role}` must be `<kind>:<name>`");
            if let Some(o) = &r.order {
                ensure!(!dup(o), "asset policy role `{role}` order lists a source twice");
            }
        }
        Ok(p)
    }

    fn load_validated_value(path: &Path) -> Result<(Value, Vec<u8>)> {
        let raw = std::fs::read(path).with_context(|| format!("read asset policy {}", path.display()))?;
        let v: Value = serde_json::from_slice(&raw).with_context(|| format!("parse asset policy {}", path.display()))?;
        Self::from_value(&v).with_context(|| format!("asset policy {}", path.display()))?;
        Ok((v, raw))
    }

    pub fn load(path: &Path) -> Result<Policy> {
        let (v, _) = Self::load_validated_value(path)?;
        Self::from_value(&v).with_context(|| format!("asset policy {}", path.display()))
    }

    /// All candidate policy file paths along a world's `extends` chain (`(dir, world_id)` ordered
    /// root-to-leaf), honoring `AGF_ASSET_POLICY` when set.
    pub fn watched_paths_for_chain(chain: &[(PathBuf, String)]) -> Vec<PathBuf> {
        if let Ok(v) = std::env::var("AGF_ASSET_POLICY")
            && !v.is_empty()
        {
            return if v == "default" { Vec::new() } else { vec![PathBuf::from(v)] };
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (dir, world_id) in chain {
            if !world_id.is_empty() {
                let specific = dir.join(format!("{world_id}.asset-policy.json"));
                if seen.insert(stable_path_key(&specific)) {
                    out.push(specific);
                }
            }
            let fallback = dir.join("asset-policy.json");
            if seen.insert(stable_path_key(&fallback)) {
                out.push(fallback);
            }
        }
        out
    }

    /// Resolve and merge asset policies along a world's `extends` chain (`(dir, world_id)` ordered
    /// root-to-leaf): `AGF_ASSET_POLICY` overrides everything; otherwise each link loads
    /// `<dir>/<world_id>.asset-policy.json` (or `<dir>/asset-policy.json` when that directory has
    /// no world-specific policy on the chain), and later (child) policies override same-named
    /// entries of earlier (parent) policies.
    pub fn for_world_chain(chain: &[(PathBuf, String)]) -> Result<ResolvedPolicy> {
        if let Ok(v) = std::env::var("AGF_ASSET_POLICY")
            && !v.is_empty()
        {
            if v == "default" {
                let policy = Policy::default();
                let source = "default (AGF_ASSET_POLICY)".to_owned();
                let fingerprint = compute_policy_fingerprint(&source, &policy, &[], &[]);
                return Ok(ResolvedPolicy {
                    policy,
                    source,
                    files: Vec::new(),
                    watched_paths: Vec::new(),
                    fingerprint,
                });
            }
            let p = PathBuf::from(&v);
            let (val, raw) = Self::load_validated_value(&p)?;
            let policy = Self::from_value(&val).with_context(|| format!("asset policy {}", p.display()))?;
            let files = vec![p.clone()];
            let watched_paths = vec![p.clone()];
            let fingerprint = compute_policy_fingerprint(&v, &policy, &[(p, raw)], &watched_paths);
            return Ok(ResolvedPolicy {
                policy,
                source: v,
                files,
                watched_paths,
                fingerprint,
            });
        }

        let watched_paths = Self::watched_paths_for_chain(chain);
        let mut dirs_with_specific: HashSet<PathBuf> = HashSet::new();
        for (dir, world_id) in chain {
            if !world_id.is_empty() && dir.join(format!("{world_id}.asset-policy.json")).is_file() {
                dirs_with_specific.insert(stable_path_key(dir));
            }
        }

        let mut files = Vec::new();
        let mut seen = HashSet::new();
        for (dir, world_id) in chain {
            if !world_id.is_empty() {
                let specific = dir.join(format!("{world_id}.asset-policy.json"));
                if specific.is_file() {
                    if seen.insert(stable_path_key(&specific)) {
                        files.push(specific);
                    }
                    continue;
                }
            }
            if !dirs_with_specific.contains(&stable_path_key(dir)) {
                let fallback = dir.join("asset-policy.json");
                if fallback.is_file() && seen.insert(stable_path_key(&fallback)) {
                    files.push(fallback);
                }
            }
        }

        if files.is_empty() {
            let policy = Policy::default();
            let source = "default".to_owned();
            let fingerprint = compute_policy_fingerprint(&source, &policy, &[], &watched_paths);
            return Ok(ResolvedPolicy {
                policy,
                source,
                files,
                watched_paths,
                fingerprint,
            });
        }

        let mut merged: Option<Value> = None;
        let mut loaded_bytes: Vec<(PathBuf, Vec<u8>)> = Vec::with_capacity(files.len());
        for p in &files {
            let (val, raw) = Self::load_validated_value(p)?;
            loaded_bytes.push((p.clone(), raw));
            match &mut merged {
                Some(acc) => merge_policy_json(acc, val),
                None => merged = Some(val),
            }
        }
        let policy = Self::from_value(merged.as_ref().expect("non-empty policy files"))
            .context("merged asset policy chain")?;
        let source = if files.len() == 1 {
            files[0].display().to_string()
        } else {
            files
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(" -> ")
        };
        let fingerprint = compute_policy_fingerprint(&source, &policy, &loaded_bytes, &watched_paths);
        Ok(ResolvedPolicy {
            policy,
            source,
            files,
            watched_paths,
            fingerprint,
        })
    }

    /// Resolve the effective policy for `desc` (walking `desc.extends_chain` when loaded from disk,
    /// or falling back to `(dir, &desc.id)` when decoded from raw bytes).
    pub fn for_world_desc(dir: &Path, desc: &crate::world::WorldDesc) -> Result<ResolvedPolicy> {
        Self::for_world_chain(&desc.policy_chain(dir))
    }

    /// Deterministic live fingerprint of every policy file along `chain` (for PACKFP / hot-reload
    /// watchers). Covers both valid policies and error states so editing, creating, or deleting
    /// any policy file on the chain invalidates cached packs.
    pub fn fingerprint_chain(chain: &[(PathBuf, String)]) -> String {
        match Self::for_world_chain(chain) {
            Ok(resolved) => resolved.fingerprint,
            Err(e) => {
                let mut h = Sha256::new();
                h.update(b"asset-policy-chain/v1-err\0");
                h.update(format!("{e:#}").as_bytes());
                h.update([0]);
                for p in Self::watched_paths_for_chain(chain) {
                    h.update(stable_path_key(&p).to_string_lossy().as_bytes());
                    h.update([0]);
                    let raw = std::fs::read(&p).ok();
                    hash_file_bytes(&mut h, raw.as_deref());
                    h.update([0]);
                }
                h.finalize().iter().map(|b| format!("{b:02x}")).collect()
            }
        }
    }

    /// The policy for a project: `AGF_ASSET_POLICY` (a file path, or `default`), else
    /// `<dir>/<world_id>.asset-policy.json`, else `<dir>/asset-policy.json`, else the default.
    /// Returns the policy and where it came from.
    pub fn for_world(dir: &Path, world_id: &str) -> Result<(Policy, String)> {
        let resolved = Self::for_world_chain(&[(dir.to_path_buf(), world_id.to_owned())])?;
        Ok((resolved.policy, resolved.source))
    }

    fn role(&self, role: &str) -> RolePolicy {
        self.roles.get(role).cloned().unwrap_or_default()
    }

    /// Effective source order for `role` with forbidden sources removed.
    pub fn order_for(&self, role: &str) -> Vec<Source> {
        let r = self.role(role);
        r.order
            .clone()
            .unwrap_or_else(|| self.order.clone())
            .into_iter()
            .filter(|s| !self.forbid_sources.contains(s) && !r.forbid_sources.contains(s))
            .collect()
    }

    pub fn license_allowed(&self, c: &Candidate) -> bool {
        c.source == Source::Procedural || self.allow_licenses.is_empty() || self.allow_licenses.contains(&c.license)
    }

    pub fn match_height(&self, role: &str) -> bool {
        self.role(role).match_height.unwrap_or(true)
    }

    /// Acquisition metadata for agents, separate from installed candidate resolution.
    pub fn acquire_order(&self) -> Value {
        let note = if self.cc0_sources.is_empty() && self.generators.is_empty() {
            "the project policy names no sources: ask, or set cc0_sources/generators"
        } else {
            "search cc0_sources in order (agf assets search --kind ...); generate only what none of them has"
        };
        json!({"cc0_sources": self.cc0_sources, "generators": self.generators, "then": "procedural", "note": note})
    }
}

/// Why a candidate was not used.
#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub id: String,
    pub source: Source,
    pub reason: String,
}

/// The outcome of resolving one role.
#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub role: String,
    /// Chosen source; `None` when nothing resolves.
    pub source: Option<Source>,
    /// The role that matched (the request or an `accept` substitute).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_role: Option<String>,
    pub chosen: Vec<String>,
    pub reason: String,
    pub order: Vec<Source>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Skipped>,
    /// `missing: <role> — would need generation or purchase (...)` when no scanned or generated
    /// candidate serves the role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

/// All candidates of all libraries.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Catalog {
    pub candidates: Vec<Candidate>,
    /// Libraries that were absent or invalid, with the reason (search still works).
    pub notes: Vec<String>,
}

impl Catalog {
    /// Candidates of `source` that carry `role`.
    pub fn for_role<'a>(&'a self, role: &'a str, source: Source) -> impl Iterator<Item = &'a Candidate> + 'a {
        self.candidates.iter().filter(move |c| c.source == source && c.roles.iter().any(|r| r == role))
    }

    pub fn get(&self, source: Source, id: &str) -> Option<&Candidate> {
        self.candidates.iter().find(|c| c.source == source && c.id == id)
    }

    /// Resolve `role` under `policy`. `available(c)` reports whether a candidate can actually be
    /// built (files load); unavailable candidates are skipped with the error as the reason.
    pub fn resolve(&self, role: &str, policy: &Policy, available: impl Fn(&Candidate) -> Result<()>) -> Decision {
        let rp = policy.role(role);
        let order = policy.order_for(role);
        let mut roles = vec![role.to_owned()];
        roles.extend(rp.accept.iter().cloned());
        let mut skipped = Vec::new();
        let mut chosen: Option<(Source, String, Vec<String>, String)> = None;
        'outer: for &src in &order {
            for (k, r) in roles.iter().enumerate() {
                let mut ok: Vec<&Candidate> = Vec::new();
                for c in self.for_role(r, src) {
                    if rp.forbid.contains(&c.id) {
                        skipped.push(Skipped { id: c.id.clone(), source: src, reason: "forbidden by policy (roles.forbid)".into() });
                    } else if !policy.license_allowed(c) {
                        skipped.push(Skipped { id: c.id.clone(), source: src, reason: format!("licence `{}` not in project allow-list [{}]", c.license, policy.allow_licenses.join(", ")) });
                    } else if !c.installed {
                        skipped.push(Skipped { id: c.id.clone(), source: src, reason: format!("locked but not installed: {}", c.note.as_deref().unwrap_or("files missing")) });
                    } else if let Err(e) = available(c) {
                        skipped.push(Skipped { id: c.id.clone(), source: src, reason: format!("unavailable: {e:#}") });
                    } else {
                        ok.push(c);
                    }
                }
                if ok.is_empty() {
                    continue;
                }
                let preferred: Vec<&Candidate> = ok.iter().copied().filter(|c| rp.prefer.contains(&c.id)).collect();
                let mut ids: Vec<String> = if preferred.is_empty() { ok.iter() } else { preferred.iter() }.map(|c| c.id.clone()).collect();
                for extra in &rp.also {
                    for c in self.for_role(extra, src) {
                        if !ids.contains(&c.id) && !rp.forbid.contains(&c.id) && available(c).is_ok() {
                            ids.push(c.id.clone());
                        }
                    }
                }
                let why = if k == 0 {
                    format!("first source in order {} with a candidate for `{role}`", names(&order))
                } else {
                    format!("no `{role}` candidate in {}; policy accepts `{r}`", src.name())
                };
                let why = if preferred.is_empty() { why } else { format!("{why}; policy prefers {}", ids.join(", ")) };
                chosen = Some((src, r.clone(), ids, why));
                break 'outer;
            }
        }
        // A forbidden or licence-filtered ready-made asset is a policy choice, not a gap: the
        // diagnostic fires only when nothing ready-made or generated is installed for the role.
        let installed = |s: Source| self.for_role(role, s).next().is_some();
        let has_real = installed(Source::Scanned) || installed(Source::Generated);
        let forbidden: Vec<&str> = Source::ALL.iter().filter(|s| !order.contains(s)).map(|s| s.name()).collect();
        match chosen {
            Some((src, matched, ids, mut reason)) => {
                if !forbidden.is_empty() {
                    reason = format!("{reason}; forbidden: {}", forbidden.join(", "));
                }
                let missing = (!has_real && src == Source::Procedural).then(|| {
                    crate::asset_roles::missing_message(role, &policy.allow_licenses, Some(&format!("procedural `{}`", ids.join("`, `"))))
                });
                Decision { role: role.into(), source: Some(src), matched_role: Some(matched), chosen: ids, reason, order, skipped, missing }
            }
            None => Decision {
                role: role.into(),
                source: None,
                matched_role: None,
                chosen: Vec::new(),
                reason: format!("no candidate in order {}{}", names(&order), if forbidden.is_empty() { String::new() } else { format!(" (forbidden: {})", forbidden.join(", ")) }),
                order,
                skipped,
                missing: Some(crate::asset_roles::missing_message(role, &policy.allow_licenses, None)),
            },
        }
    }

    /// Candidates matching every whitespace-separated term of `query` (case-insensitive) against
    /// id, name, roles and tags; a term with `:` must equal a role or be a role prefix
    /// (`tree:` lists every tree). Sorted by source order, then id.
    pub fn search(&self, query: &str, source: Option<Source>) -> Vec<&Candidate> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut out: Vec<&Candidate> = self
            .candidates
            .iter()
            .filter(|c| source.is_none_or(|s| c.source == s))
            .filter(|c| {
                terms.iter().all(|t| {
                    if t.contains(':') {
                        return c.roles.iter().any(|r| r == t || (t.ends_with(':') && r.starts_with(t.as_str())));
                    }
                    c.id.to_lowercase().contains(t.as_str())
                        || c.name.to_lowercase().contains(t.as_str())
                        || c.roles.iter().chain(&c.tags).any(|r| r.to_lowercase().contains(t.as_str()))
                })
            })
            .collect();
        out.sort_by(|a, b| (a.source, &a.id).cmp(&(b.source, &b.id)));
        out
    }

    /// Every role any candidate serves, with the sources that hold it.
    pub fn roles(&self) -> BTreeMap<String, Vec<Source>> {
        let mut m: BTreeMap<String, Vec<Source>> = BTreeMap::new();
        for c in &self.candidates {
            for r in &c.roles {
                let e = m.entry(r.clone()).or_default();
                if !e.contains(&c.source) {
                    e.push(c.source);
                    e.sort();
                }
            }
        }
        m
    }

    /// Installed candidates for a project: its imports (if `project` has a lockfile), the
    /// bundled CC0 scans, generated models and the engine generators.
    pub fn open(project: Option<&crate::project_assets::ProjectAssets>) -> Catalog {
        let mut c = Catalog::default();
        if let Some(p) = project {
            c.add_project(p);
        }
        c.add_props(&crate::props::library_dir(), &crate::model_library::library_dir());
        c.add_generated(&generated_library_dir());
        c.add_engine_generators(&crate::tools_root().join("assets/kits"));
        c
    }

    /// The project's imported assets (ready-made, `scanned`). Locked-but-missing assets are
    /// listed with `installed: false` and resolve as unavailable with the fetch hint.
    pub fn add_project(&mut self, p: &crate::project_assets::ProjectAssets) {
        for (id, a) in &p.lock.assets {
            let e = &a.library;
            let tris = e.variants.first().map(|v| v.lods.iter().map(|l| l.triangles).collect()).unwrap_or_default();
            let missing = p.missing.get(id);
            self.candidates.push(Candidate {
                id: id.clone(),
                source: Source::Scanned,
                library: format!("project:{}", p.library.dir.display()),
                roles: p.roles_of(id),
                tags: e.tags.clone(),
                name: format!("{} ({} variant(s))", if e.name.is_empty() { id } else { &e.name }, e.variants.len().max(1)),
                license: a.license.clone(),
                author: (!a.author.is_empty()).then(|| a.author.clone()),
                source_url: Some(a.source.clone()),
                bytes: e.files.values().map(|f| f.bytes).sum(),
                lod_triangles: tris,
                model: None,
                generated_from: None,
                weight: 1.0,
                installed: missing.is_none(),
                note: missing.map(|m| format!("{m}; run `{}`", p.fetch_hint())),
            });
        }
        if !p.missing.is_empty() {
            self.notes.push(format!("{} locked asset(s) not installed; run `{}`", p.missing.len(), p.fetch_hint()));
        }
        // Installed packs: same ready-made tier as the project's own imports (ADR-024).
        for pack in &p.packs {
            for (id, a) in &pack.manifest.assets {
                let e = &a.library;
                let missing = pack.missing.get(id);
                self.candidates.push(Candidate {
                    id: id.clone(),
                    source: if a.generated_from.is_some() { Source::Generated } else { Source::Scanned },
                    library: pack.reference(),
                    roles: std::iter::once(a.role.clone()).chain(a.also_roles.iter().cloned()).collect(),
                    tags: a.tags.clone(),
                    name: format!("{id} ({} variant(s), {})", e.variants.len().max(1), pack.reference()),
                    license: a.license.clone(),
                    author: (!a.author.is_empty()).then(|| a.author.clone()),
                    source_url: Some(a.source.clone()),
                    bytes: a.bytes,
                    lod_triangles: e.variants.first().map(|v| v.lods.iter().map(|l| l.triangles).collect()).unwrap_or_default(),
                    model: None,
                    generated_from: a.generated_from.clone(),
                    weight: 1.0,
                    installed: missing.is_none(),
                    note: missing.map(|m| format!("{m}; run `agf pack verify --project {}`", p.project.display())),
                });
            }
        }
        for (k, why) in &p.pack_problems {
            self.notes.push(format!("{k}: {why}"));
        }
    }

    /// Props: scanned (model-library) props are `scanned`, recipe/GLB props `procedural`; each
    /// tag `t` is role `prop:t`.
    pub fn add_props(&mut self, dir: &Path, models_dir: &Path) {
        let lib = match crate::props::PropLibrary::open(dir) {
            Ok(l) => l,
            Err(e) => {
                self.notes.push(format!("prop library {} unavailable: {e:#}", dir.display()));
                return;
            }
        };
        let models = crate::model_library::load_manifest(models_dir).ok();
        for (id, p) in &lib.manifest.props {
            let roles = p.tags.iter().map(|t| format!("prop:{t}")).collect();
            let mut c = Candidate {
                id: id.clone(),
                source: Source::Procedural,
                library: "assets/props".into(),
                roles,
                tags: p.tags.clone(),
                name: id.clone(),
                license: ENGINE_LICENSE.into(),
                author: None,
                source_url: None,
                bytes: 0,
                lod_triangles: Vec::new(),
                model: None,
                generated_from: None,
                weight: p.weight,
                installed: true,
                note: None,
            };
            match &p.source {
                crate::props::PropSourceEntry::Model { model, node } => {
                    c.source = Source::Scanned;
                    c.model = Some(match node {
                        Some(n) => format!("{model}#{n}"),
                        None => model.clone(),
                    });
                    match models.as_ref().and_then(|m| m.models.get(model)) {
                        Some(e) => {
                            c.license = e.license.clone();
                            c.author = Some(e.author.clone());
                            c.source_url = Some(e.source_url.clone());
                            c.bytes = e.files.values().map(|f| f.bytes).sum();
                            c.name = if e.name.is_empty() { model.clone() } else { e.name.clone() };
                            if let Some(n) = e.polycount {
                                // Runtime LODs are vertex-clustered to about 1, 1/4, 1/16 (lod.rs).
                                c.lod_triangles = vec![n, n / 4, n / 16];
                            }
                        }
                        None => c.license = "unknown (model missing from assets/models)".into(),
                    }
                }
                crate::props::PropSourceEntry::Glb { license, source_url, .. } => {
                    c.source = Source::Scanned;
                    c.license = license.clone();
                    c.source_url = Some(source_url.clone());
                }
                crate::props::PropSourceEntry::Recipe { recipe, .. } => {
                    c.name = format!("recipe {recipe}");
                    c.bytes = std::fs::metadata(dir.join(recipe)).map(|m| m.len()).unwrap_or(0);
                }
            }
            self.candidates.push(c);
        }
    }

    /// Generated models (`source: "generated"` with a `generated_from` provenance block). The
    /// manifest is read as plain JSON so this works with any generated-library revision; roles
    /// come from `roles` or else `prop:<tag>`.
    pub fn add_generated(&mut self, dir: &Path) {
        let path = dir.join("manifest.json");
        let Ok(raw) = std::fs::read(&path) else {
            self.notes.push(format!("generated library {} absent", dir.display()));
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&raw) else {
            self.notes.push(format!("generated library {} unreadable", path.display()));
            return;
        };
        let strs = |x: &Value| -> Vec<String> { x.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default() };
        for (id, e) in v["models"].as_object().into_iter().flatten() {
            if e["source"] != "generated" || e.get("generated_from").is_none_or(Value::is_null) {
                self.notes.push(format!("generated model {id}: no generated_from provenance; ignored"));
                continue;
            }
            let tags = strs(&e["tags"]);
            let mut roles = strs(&e["roles"]);
            if roles.is_empty() {
                roles = tags.iter().map(|t| format!("prop:{t}")).collect();
            }
            self.candidates.push(Candidate {
                id: id.clone(),
                source: Source::Generated,
                library: "assets/generated".into(),
                roles,
                tags,
                name: e["name"].as_str().unwrap_or(id).to_owned(),
                license: e["license"].as_str().unwrap_or("unknown").to_owned(),
                author: e["author"].as_str().map(str::to_owned),
                source_url: e["source_url"].as_str().map(str::to_owned),
                bytes: e["files"].as_object().map(|f| f.values().filter_map(|x| x["bytes"].as_u64()).sum()).unwrap_or(0),
                lod_triangles: e["polycount"].as_u64().map(|n| vec![n]).unwrap_or_default(),
                model: None,
                generated_from: Some(e["generated_from"].clone()),
                weight: 1.0,
                installed: true,
                note: None,
            });
        }
    }

    /// Engine generators: growth-tree presets, grass tufts, building kits.
    pub fn add_engine_generators(&mut self, kits_dir: &Path) {
        let engine = |id: &str, library: &str, roles: Vec<String>, tags: &[&str], name: String| Candidate {
            id: id.into(),
            source: Source::Procedural,
            library: library.into(),
            roles,
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            name,
            license: ENGINE_LICENSE.into(),
            author: None,
            source_url: None,
            bytes: 0,
            lod_triangles: Vec::new(),
            model: None,
            generated_from: None,
            weight: 1.0,
            installed: true,
            note: None,
        };
        for p in crate::tree_growth::PRESETS {
            let kind = if p == "pine" { "tree:conifer" } else { "tree:broadleaf" };
            let roles = vec![format!("tree:{p}"), kind.to_owned()];
            self.candidates.push(engine(p, "engine:tree_growth", roles, &["tree", "growth"], format!("growth-rule tree preset `{p}` (LOD x3 + impostor at load)")));
        }
        for (s, t) in [("meadow", "grass"), ("reed", "reed")] {
            self.candidates.push(engine(s, "engine:grass_cards", vec![format!("ground:{s}")], &[t, "ground_cover"], format!("grass tufts `{s}` composited from scanned blade atlases")));
        }
        if let Ok(rd) = std::fs::read_dir(kits_dir) {
            let mut kits: Vec<String> = rd
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| n.strip_suffix(".kit.json").map(str::to_owned))
                .collect();
            kits.sort();
            for k in kits {
                self.candidates.push(engine(&k, "assets/kits", vec![format!("building:{k}")], &["building", "kit"], format!("modular building kit `{k}` (rge-kit/0.1)")));
            }
        }
    }
}

/// Library of generated (image-to-3D) models; `AGF_GENERATED_LIBRARY` overrides
/// `<tools_root>/assets/generated` (same location as the generated-model branch uses).
pub fn generated_library_dir() -> std::path::PathBuf {
    match std::env::var("AGF_GENERATED_LIBRARY") {
        Ok(v) if !v.is_empty() => std::path::PathBuf::from(v),
        _ => crate::tools_root().join("assets/generated"),
    }
}

fn names(order: &[Source]) -> String {
    format!("[{}]", order.iter().map(|s| s.name()).collect::<Vec<_>>().join(", "))
}

/// A compact search row (what `agf assets search` prints).
pub fn search_row(c: &Candidate) -> Value {
    json!({
        "id": c.id,
        "source": c.source,
        "library": c.library,
        "roles": c.roles,
        "tags": c.tags,
        "name": c.name,
        "license": c.license,
        "author": c.author,
        "source_url": c.source_url,
        "bytes": c.bytes,
        "lod_triangles": c.lod_triangles,
        "model": c.model,
        "generated_from": c.generated_from,
        "installed": c.installed,
        "note": c.note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, source: Source, roles: &[&str], license: &str) -> Candidate {
        Candidate {
            id: id.into(),
            source,
            library: "test".into(),
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
            tags: Vec::new(),
            name: id.into(),
            license: license.into(),
            author: None,
            source_url: None,
            bytes: 0,
            lod_triangles: Vec::new(),
            model: None,
            generated_from: None,
            weight: 1.0,
            installed: true,
            note: None,
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            candidates: vec![
                cand("pine_scan", Source::Scanned, &["tree:pine", "tree:conifer"], "CC0-1.0"),
                cand("broadleaf_scan", Source::Scanned, &["tree:broadleaf"], "CC0-1.0"),
                cand("pine_gen", Source::Generated, &["tree:pine"], "Tencent Hunyuan community licence"),
                cand("oak_gen", Source::Generated, &["tree:oak"], "Tencent Hunyuan community licence"),
                cand("pine", Source::Procedural, &["tree:pine", "tree:conifer"], ENGINE_LICENSE),
                cand("oak", Source::Procedural, &["tree:oak", "tree:broadleaf"], ENGINE_LICENSE),
                cand("hay-recipe", Source::Procedural, &["prop:hay"], ENGINE_LICENSE),
            ],
            notes: Vec::new(),
        }
    }

    fn policy(v: Value) -> Policy {
        let mut v = v;
        v["schema"] = json!(POLICY_SCHEMA);
        Policy::from_value(&v).unwrap()
    }

    #[test]
    fn s01_acquisition_order_is_project_data() {
        let p = policy(json!({"cc0_sources": ["source_a", "source_b"], "generators": ["generator_a"]}));
        let a = p.acquire_order();
        assert_eq!(a["cc0_sources"], json!(["source_a", "source_b"]));
        assert_eq!(a["generators"], json!(["generator_a"]));
        assert_eq!(a["then"], "procedural");
        let defaults = Policy::default();
        assert!(defaults.cc0_sources.is_empty() && defaults.generators.is_empty());
        assert!(defaults.acquire_order()["note"].as_str().unwrap().contains("names no sources"));
        assert!(serde_json::to_value(defaults).unwrap().get("cc0_sources").is_none());
        for invalid in [
            json!({"cc0_sources": ["source_a", "source_a"]}),
            json!({"cc0_sources": ["Invalid Source"]}),
            json!({"generators": [""]}),
            json!({"unknown_field": []}),
        ] {
            let mut invalid = invalid;
            invalid["schema"] = json!(POLICY_SCHEMA);
            assert!(Policy::from_value(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn default_order_takes_the_most_realistic_source() {
        let c = catalog();
        let d = c.resolve("tree:pine", &Policy::default(), |_| Ok(()));
        assert_eq!((d.source, d.chosen.clone()), (Some(Source::Scanned), vec!["pine_scan".to_owned()]));
        assert!(d.missing.is_none());
        // Exact role before substitutes: no scanned oak, so the generated oak wins.
        let d = c.resolve("tree:oak", &Policy::default(), |_| Ok(()));
        assert_eq!(d.chosen, vec!["oak_gen"]);
        assert_eq!(d.matched_role.as_deref(), Some("tree:oak"));
    }

    #[test]
    fn policy_forbids_reorders_and_accepts_substitutes() {
        let c = catalog();
        // Forbid generated: oak falls to the procedural preset and is reported missing? No — a
        // generated oak exists, so it is a policy choice, not a library gap.
        let p = policy(json!({"forbid_sources": ["generated"]}));
        let d = c.resolve("tree:oak", &p, |_| Ok(()));
        assert_eq!((d.source, d.chosen.clone()), (Some(Source::Procedural), vec!["oak".to_owned()]));
        assert!(d.reason.contains("forbidden: generated"), "{}", d.reason);
        assert!(d.missing.is_none());
        // Prefer generated for one role.
        let p = policy(json!({"roles": {"tree:pine": {"order": ["generated", "scanned", "procedural"]}}}));
        assert_eq!(c.resolve("tree:pine", &p, |_| Ok(())).chosen, vec!["pine_gen"]);
        // A licence allow-list drops the generated (non-CC0) candidates but keeps procedural ones.
        let p = policy(json!({"allow_licenses": ["CC0-1.0"]}));
        let d = c.resolve("tree:oak", &p, |_| Ok(()));
        assert_eq!(d.chosen, vec!["oak"]);
        assert!(d.skipped.iter().any(|s| s.id == "oak_gen" && s.reason.contains("not in project allow-list")));
        assert!(d.missing.is_none(), "an installed but disallowed asset is a policy choice");
        // accept: a scanned broadleaf stands in for the oak before any generator.
        let p = policy(json!({"allow_licenses": ["CC0-1.0"], "roles": {"tree:oak": {"accept": ["tree:broadleaf"]}}}));
        let d = c.resolve("tree:oak", &p, |_| Ok(()));
        assert_eq!((d.source, d.chosen.clone(), d.matched_role.clone()), (Some(Source::Scanned), vec!["broadleaf_scan".to_owned()], Some("tree:broadleaf".to_owned())));
        // Forbid one id, prefer another.
        let p = policy(json!({"roles": {"tree:conifer": {"forbid": ["pine_scan"]}}}));
        let d = c.resolve("tree:conifer", &p, |_| Ok(()));
        assert_eq!(d.chosen, vec!["pine"]);
        let p = policy(json!({"roles": {"tree:pine": {"order": ["procedural"], "prefer": ["pine"]}}}));
        assert_eq!(c.resolve("tree:pine", &p, |_| Ok(())).chosen, vec!["pine"]);
    }

    #[test]
    fn unavailable_candidates_fall_through_with_reasons() {
        let c = catalog();
        let d = c.resolve("tree:pine", &Policy::default(), |c| if c.id == "pine_scan" { bail!("files missing") } else { Ok(()) });
        assert_eq!(d.chosen, vec!["pine_gen"]);
        assert!(d.skipped.iter().any(|s| s.id == "pine_scan" && s.reason.contains("files missing")));
    }

    #[test]
    fn missing_roles_get_a_generation_or_purchase_diagnostic() {
        let c = catalog();
        let d = c.resolve("prop:hay", &Policy::default(), |_| Ok(()));
        assert_eq!(d.source, Some(Source::Procedural));
        let m = d.missing.unwrap();
        assert!(m.starts_with("missing: prop:hay; needs gltf/glb with base_color"), "{m}");
        assert!(m.contains("using procedural `hay-recipe`"), "{m}");
        let d = c.resolve("prop:cart", &Policy::default(), |_| Ok(()));
        assert!(d.source.is_none() && d.chosen.is_empty());
        assert!(d.missing.unwrap().contains("nothing builds"));
        // A locked-but-uninstalled asset is skipped with the fetch hint.
        let mut c2 = c.clone();
        c2.candidates[0].installed = false;
        c2.candidates[0].note = Some("pine.gltf not installed; run `agf assets fetch --all --project p`".into());
        let d = c2.resolve("tree:pine", &Policy::default(), |_| Ok(()));
        assert_eq!(d.chosen, vec!["pine_gen"]);
        assert!(d.skipped[0].reason.contains("agf assets fetch --all"));
        // Forbidding every source that holds a role leaves it unresolved.
        let p = policy(json!({"order": ["scanned"]}));
        assert!(c.resolve("prop:hay", &p, |_| Ok(())).source.is_none());
    }

    #[test]
    fn policy_files_are_validated() {
        assert!(Policy::from_value(&json!({"schema": "rge-asset-policy/0.1", "order": ["scanned", "scanned"]})).is_err());
        assert!(Policy::from_value(&json!({"schema": "rge-asset-policy/0.1", "order": ["bought"]})).is_err());
        assert!(Policy::from_value(&json!({"schema": "rge-asset-policy/0.1", "roles": {"oak": {}}})).is_err());
        assert!(Policy::from_value(&json!({"schema": "rge-asset-policy/0.1", "unknown": 1})).is_err());
        assert!(Policy::from_value(&json!({"schema": "rge-asset-policy/0.1", "roles": {"tree:oak": {"accept": ["tree:broadleaf"], "match_height": false}}})).is_ok());
    }

    #[test]
    fn search_matches_roles_tags_and_keywords() {
        let c = catalog();
        let ids = |q: &str, s: Option<Source>| c.search(q, s).iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids("tree:pine", None), vec!["pine_scan", "pine_gen", "pine"]);
        assert_eq!(ids("tree:", Some(Source::Scanned)), vec!["broadleaf_scan", "pine_scan"]);
        assert_eq!(ids("conifer scan", None), vec!["pine_scan"]);
        assert!(ids("palm", None).is_empty());
    }

    #[test]
    fn default_catalog_lists_every_library() {
        let c = Catalog::open(None);
        let roles = c.roles();
        assert!(roles.contains_key("tree:oak"), "{:?}", c.notes);
        assert!(roles.contains_key("ground:meadow"));
        if crate::props::library_dir().join("manifest.json").is_file() {
            assert!(roles["prop:barrel"].contains(&Source::Scanned));
            assert!(roles["prop:hay"] == vec![Source::Procedural]);
        }
        // Every candidate with a stored licence is CC0 or engine-made in this repository.
        for x in c.candidates.iter().filter(|x| x.source != Source::Generated) {
            assert!(x.license == "CC0-1.0" || x.license == ENGINE_LICENSE, "{}: {}", x.id, x.license);
        }
    }

    #[test]
    fn castle_dragon_extends_rivervale_policy_and_pins_tree_oak_to_procedural() {
        let worlds = crate::tools_root().join("examples/worlds");
        assert!(
            worlds.join("castle-dragon.asset-policy.json").is_file(),
            "castle-dragon should have a minimal child sub-policy pinning tree:oak"
        );
        let desc = crate::world::load_world(worlds.join("castle-dragon.world.json")).unwrap();
        let resolved = Policy::for_world_desc(&worlds, &desc).unwrap();
        assert_eq!(resolved.files.len(), 2, "{:?}", resolved.files);
        assert!(resolved.files[0].ends_with("rivervale.asset-policy.json"), "{:?}", resolved.files);
        assert!(resolved.files[1].ends_with("castle-dragon.asset-policy.json"), "{:?}", resolved.files);
        assert!(
            resolved.source.contains("rivervale.asset-policy.json")
                && resolved.source.contains(" -> ")
                && resolved.source.ends_with("castle-dragon.asset-policy.json"),
            "{}",
            resolved.source
        );
        assert!(
            resolved.watched_paths.iter().any(|p| p.ends_with("rivervale.asset-policy.json"))
                && resolved.watched_paths.iter().any(|p| p.ends_with("castle-dragon.asset-policy.json")),
            "watched_paths should cover every link on the extends chain: {:?}",
            resolved.watched_paths
        );

        // Inherited fields from rivervale.asset-policy.json stay intact.
        assert_eq!(resolved.policy.allow_licenses, vec!["CC0-1.0"]);
        assert_eq!(resolved.policy.roles["prop:weed"].also, vec!["ground:flower"]);
        assert_eq!(resolved.policy.roles["prop:fern"].also, vec!["ground:moss"]);
        // Child sub-policy overrides tree:oak to procedural only (clearing parent's accept list).
        assert_eq!(resolved.policy.roles["tree:oak"].order, Some(vec![Source::Procedural]));
        assert!(resolved.policy.roles["tree:oak"].accept.is_empty());

        let d = catalog().resolve("tree:oak", &resolved.policy, |_| Ok(()));
        assert_eq!(d.source, Some(Source::Procedural), "castle-dragon tree:oak must stay pinned to procedural: {d:?}");
        assert_eq!(d.matched_role.as_deref(), Some("tree:oak"));
        assert_eq!(d.chosen, vec!["oak"]);
        assert_eq!(d.order, vec![Source::Procedural]);
        assert!(d.missing.is_none());

        // Transitive 3-level chain without a dedicated grandchild file: castle-demo -> castle-dragon -> rivervale.
        assert!(!worlds.join("castle-demo.asset-policy.json").exists());
        let demo = crate::world::load_world(worlds.join("castle-demo.world.json")).unwrap();
        let demo_resolved = Policy::for_world_desc(&worlds, &demo).unwrap();
        assert_eq!(demo_resolved.files.len(), 2, "{:?}", demo_resolved.files);
        assert!(demo_resolved.files[0].ends_with("rivervale.asset-policy.json"));
        assert!(demo_resolved.files[1].ends_with("castle-dragon.asset-policy.json"));
        assert!(
            demo_resolved.watched_paths.iter().any(|p| p.ends_with("castle-demo.asset-policy.json")),
            "watched_paths should include the grandchild candidate path: {:?}",
            demo_resolved.watched_paths
        );
        assert_eq!(demo_resolved.policy.allow_licenses, vec!["CC0-1.0"]);
        assert_eq!(demo_resolved.policy.roles["prop:weed"].also, vec!["ground:flower"]);
        assert_eq!(demo_resolved.policy.roles["prop:fern"].also, vec!["ground:moss"]);
        let d_demo = catalog().resolve("tree:oak", &demo_resolved.policy, |_| Ok(()));
        assert_eq!(d_demo.source, Some(Source::Procedural));
        assert_eq!(d_demo.chosen, vec!["oak"]);
    }

    #[test]
    fn child_world_without_dedicated_policy_inherits_parent_policy_and_resolves_tree_oak() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let rivervale_policy = crate::tools_root().join("examples/worlds/rivervale.asset-policy.json");
        std::fs::copy(&rivervale_policy, dir.join("parent.asset-policy.json")).unwrap();
        std::fs::write(
            dir.join("parent.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "parent",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 1}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("child.world.json"),
            json!({"extends": "parent.world.json", "id": "child"}).to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("grandchild.world.json"),
            json!({"extends": "child.world.json", "id": "grandchild"}).to_string(),
        )
        .unwrap();
        assert!(!dir.join("child.asset-policy.json").exists());
        assert!(!dir.join("grandchild.asset-policy.json").exists());

        let child_desc = crate::world::load_world(dir.join("child.world.json")).unwrap();
        let resolved = Policy::for_world_desc(dir, &child_desc).unwrap();
        assert_eq!(resolved.files.len(), 1);
        assert!(resolved.source.ends_with("parent.asset-policy.json"), "{}", resolved.source);
        assert!(
            resolved.watched_paths.iter().any(|p| p.ends_with("parent.asset-policy.json"))
                && resolved.watched_paths.iter().any(|p| p.ends_with("child.asset-policy.json")),
            "watched_paths should cover every link on the extends chain: {:?}",
            resolved.watched_paths
        );

        let d = catalog().resolve("tree:oak", &resolved.policy, |_| Ok(()));
        assert_eq!(d.source, Some(Source::Scanned), "child without dedicated policy must inherit parent oak rule: {d:?}");
        assert_eq!(d.matched_role.as_deref(), Some("tree:broadleaf"));
        assert_eq!(d.chosen, vec!["broadleaf_scan"]);
        assert!(d.missing.is_none());

        // Transitive 3-level inheritance with no dedicated child or grandchild policy files.
        let gc_desc = crate::world::load_world(dir.join("grandchild.world.json")).unwrap();
        let gc_resolved = Policy::for_world_desc(dir, &gc_desc).unwrap();
        assert_eq!(gc_resolved.files.len(), 1);
        assert!(gc_resolved.source.ends_with("parent.asset-policy.json"), "{}", gc_resolved.source);
        assert!(gc_resolved.watched_paths.iter().any(|p| p.ends_with("grandchild.asset-policy.json")));
        let d_gc = catalog().resolve("tree:oak", &gc_resolved.policy, |_| Ok(()));
        assert_eq!(d_gc.source, Some(Source::Scanned));
        assert_eq!(d_gc.chosen, vec!["broadleaf_scan"]);
    }

    #[test]
    fn child_policy_overrides_parent_same_named_entries_along_extends_chain() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();

        std::fs::write(
            root.join("gp.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "gp",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 1}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("parent.world.json"),
            json!({"extends": "gp.world.json", "id": "parent"}).to_string(),
        )
        .unwrap();
        std::fs::write(
            sub.join("child.world.json"),
            json!({"extends": "../parent.world.json", "id": "child"}).to_string(),
        )
        .unwrap();

        // Generic asset-policy.json in `root` must NOT clobber world-specific policies in `root`.
        std::fs::write(
            root.join("asset-policy.json"),
            json!({"schema": POLICY_SCHEMA, "order": ["procedural"]}).to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("gp.asset-policy.json"),
            json!({
                "schema": POLICY_SCHEMA,
                "allow_licenses": ["CC0-1.0"],
                "roles": {
                    "tree:oak": {"accept": ["tree:broadleaf"]},
                    "prop:weed": {"also": ["ground:flower"]},
                    "prop:fern": {"also": ["ground:moss"]}
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("parent.asset-policy.json"),
            json!({
                "schema": POLICY_SCHEMA,
                "roles": {
                    "prop:fern": {"order": ["procedural"]},
                    "tree:birch": {"accept": ["tree:broadleaf"]}
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            sub.join("child.asset-policy.json"),
            json!({
                "schema": POLICY_SCHEMA,
                "roles": {
                    "tree:oak": {"order": ["procedural"]}
                }
            })
            .to_string(),
        )
        .unwrap();

        let desc = crate::world::load_world(sub.join("child.world.json")).unwrap();
        let resolved = Policy::for_world_desc(&sub, &desc).unwrap();
        assert_eq!(resolved.files.len(), 3);
        assert!(resolved.files[0].ends_with("gp.asset-policy.json"));
        assert!(resolved.files[1].ends_with("parent.asset-policy.json"));
        assert!(resolved.files[2].ends_with("child.asset-policy.json"));
        assert_eq!(resolved.policy.order, Source::ALL.to_vec());
        assert_eq!(resolved.policy.allow_licenses, vec!["CC0-1.0"]);
        assert_eq!(resolved.policy.roles["prop:weed"].also, vec!["ground:flower"]);
        assert_eq!(resolved.policy.roles["prop:fern"].order, Some(vec![Source::Procedural]));
        assert!(resolved.policy.roles["prop:fern"].also.is_empty());
        assert_eq!(resolved.policy.roles["tree:birch"].accept, vec!["tree:broadleaf"]);
        assert_eq!(resolved.policy.roles["tree:oak"].order, Some(vec![Source::Procedural]));
        assert!(resolved.policy.roles["tree:oak"].accept.is_empty());

        let c = catalog();
        // Child overrode grandparent's `tree:oak` entry to procedural.
        let d_oak = c.resolve("tree:oak", &resolved.policy, |_| Ok(()));
        assert_eq!((d_oak.source, d_oak.chosen), (Some(Source::Procedural), vec!["oak".to_owned()]));
        // Parent's `tree:birch` entry was inherited untouched.
        let d_birch = c.resolve("tree:birch", &resolved.policy, |_| Ok(()));
        assert_eq!((d_birch.source, d_birch.chosen), (Some(Source::Scanned), vec!["broadleaf_scan".to_owned()]));

        // Child resetting a role with `{}` and overriding `allow_licenses` with `[]`.
        std::fs::write(
            sub.join("child.asset-policy.json"),
            json!({
                "schema": POLICY_SCHEMA,
                "allow_licenses": [],
                "roles": {
                    "tree:birch": {}
                }
            })
            .to_string(),
        )
        .unwrap();
        let resolved2 = Policy::for_world_desc(&sub, &desc).unwrap();
        assert!(resolved2.policy.allow_licenses.is_empty());
        assert!(resolved2.policy.roles["tree:birch"].accept.is_empty());
        assert_eq!(resolved2.policy.roles["tree:oak"].accept, vec!["tree:broadleaf"]);
    }

    #[test]
    fn changing_any_policy_file_on_chain_changes_fingerprint() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(
            dir.join("gp.world.json"),
            json!({"schema": "agf-world/0.1", "id": "gp", "terrain": {"size_m": 256, "resolution": 65, "seed": 1}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("parent.world.json"), json!({"extends": "gp.world.json", "id": "parent"}).to_string()).unwrap();
        std::fs::write(dir.join("child.world.json"), json!({"extends": "parent.world.json", "id": "child"}).to_string()).unwrap();

        let gp_policy = dir.join("gp.asset-policy.json");
        let parent_policy = dir.join("parent.asset-policy.json");
        let child_policy = dir.join("child.asset-policy.json");

        std::fs::write(&gp_policy, json!({"schema": POLICY_SCHEMA, "allow_licenses": ["CC0-1.0"]}).to_string()).unwrap();
        std::fs::write(&parent_policy, json!({"schema": POLICY_SCHEMA, "roles": {"tree:oak": {"accept": ["tree:broadleaf"]}}}).to_string()).unwrap();

        let desc = crate::world::load_world(dir.join("child.world.json")).unwrap();
        let chain = desc.policy_chain(dir);

        let fp0 = Policy::fingerprint_chain(&chain);
        assert_eq!(fp0, Policy::for_world_desc(dir, &desc).unwrap().fingerprint);

        // 1. Edit grandparent policy on chain.
        std::fs::write(&gp_policy, json!({"schema": POLICY_SCHEMA, "allow_licenses": ["CC0-1.0"], "note": "gp-v2"}).to_string()).unwrap();
        let fp1 = Policy::fingerprint_chain(&chain);
        assert_ne!(fp1, fp0, "editing grandparent policy must change fingerprint");

        // 2. Edit parent policy on chain.
        std::fs::write(&parent_policy, json!({"schema": POLICY_SCHEMA, "roles": {"tree:oak": {"accept": ["tree:broadleaf"], "match_height": false}}}).to_string()).unwrap();
        let fp2 = Policy::fingerprint_chain(&chain);
        assert_ne!(fp2, fp1, "editing parent policy must change fingerprint");

        // 3. Create child policy on chain.
        std::fs::write(&child_policy, json!({"schema": POLICY_SCHEMA, "note": "child-v1"}).to_string()).unwrap();
        let fp3 = Policy::fingerprint_chain(&chain);
        assert_ne!(fp3, fp2, "creating child policy must change fingerprint");

        // 4. Edit child policy on chain.
        std::fs::write(&child_policy, json!({"schema": POLICY_SCHEMA, "note": "child-v2"}).to_string()).unwrap();
        let fp4 = Policy::fingerprint_chain(&chain);
        assert_ne!(fp4, fp3, "editing child policy must change fingerprint");

        // 5. Delete child policy on chain.
        std::fs::remove_file(&child_policy).unwrap();
        let fp5 = Policy::fingerprint_chain(&chain);
        assert_ne!(fp5, fp4, "deleting child policy must change fingerprint");
        assert_eq!(fp5, fp2, "restoring chain state must restore deterministic fingerprint");
    }
}
