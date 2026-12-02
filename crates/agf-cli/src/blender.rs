//! `agf blender`: the Blender job runner (docs/12 §9, ADR-032).
//!
//! Blender is GPL software and only ever runs as a separate process. The engine talks to it
//! through this runner and files (glTF/GLB in, EXR/PFM/PNG + a JSON report out). Job scripts live
//! in `tools/blender-bridge/jobs/<job>.py` (GPL, their own licence file) and take
//! `--spec in/job.json --out out/`; nothing in the engine crates imports them.
//!
//! ```text
//! agf blender probe [--host FILE] [--blender EXE]
//! agf blender <job> --spec job.json [--out DIR] [--host FILE] [--blender EXE] [--project DIR]
//!                   [--no-cache] [--gpu-wait SECONDS]
//! ```
//!
//! - Host: `--blender EXE` (Blender on this machine) or a host file (`--host`, else
//!   `AGF_BLENDER_HOST`) with `{"mode": "local", "blender": ...}` or
//!   `{"mode": "ssh", "target": "user@addr", "ssh_options": [...], "blender": ..., "work_dir": ..., "os": "windows"|"posix"}`;
//!   `AGF_BLENDER` is the local executable.
//! - Cache: `sha256(runner version, job, canonical params, input hashes, script hash, Blender
//!   version string, device)` keys `<cache>/<key>/` (`AGF_BLENDER_CACHE`, else
//!   `AGF_ASSET_CACHE/blender`, else the user cache dir). A hit copies the stored outputs.
//! - GPU etiquette: the job waits while the worker's GPU is in use (`nvidia-smi`: >= 40 %
//!   utilisation or >= 60 % VRAM) and runs at below-normal priority.
//! - Provenance: with `--project DIR` the run is recorded under `tool_runs` in
//!   `<project>/assets.lock.json` (tool + version, script + hash, spec/input/output hashes).
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub const JOB_SCHEMA: &str = "agf-blender-job/0.1";
pub const RUNNER_VERSION: &str = "agf-blender-runner/0.1";
/// Job types the runner documents (docs/12 §9.5). Only `reference-render` exists today.
pub const PLANNED_JOBS: &[&str] = &["retarget-bake", "asset-prep", "pose-author", "scene-round-trip", "generators", "light-bake"];

/// The pinned Blender (`tools/blender-bridge/blender.json`): the one place the version lives.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub version: String,
    pub windows_exe: Option<PathBuf>,
    pub raw: Value,
}

impl Pin {
    pub fn from_json(v: &Value) -> Result<Self> {
        let version = v["version"].as_str().context("blender.json: version")?.to_owned();
        let w = &v["windows"];
        let windows_exe = match (w["install_root"].as_str(), w["dir_template"].as_str(), w["exe"].as_str()) {
            (Some(root), Some(dir), Some(exe)) => {
                Some(PathBuf::from(format!("{root}\\{}\\{exe}", dir.replace("{version}", &version))))
            }
            _ => None,
        };
        Ok(Self { version, windows_exe, raw: v.clone() })
    }

    pub fn load() -> Result<Self> {
        let p = bridge_root().join("blender.json");
        let v: Value = serde_json::from_slice(&std::fs::read(&p).with_context(|| format!("read {}", p.display()))?)?;
        Self::from_json(&v)
    }

    /// Executable of the pinned version on this machine (Windows install layout only).
    pub fn local_exe(&self) -> Result<PathBuf> {
        ensure!(cfg!(windows), "blender.json only knows the Windows install layout; pass --blender EXE on this OS");
        self.windows_exe.clone().context("blender.json: windows install paths missing")
    }
}

/// `Blender X.Y.Z` and the build hash from `blender --version` output (4.x prints
/// `Blender 4.5.17 LTS (hash 2f5ec98689b8 built ...)`; other builds print `build hash: ...` lines).
#[derive(Debug, Clone, PartialEq)]
pub struct BlenderVersion {
    pub line: String,
    pub version: String,
    pub build_hash: Option<String>,
}

pub fn parse_version(out: &str) -> Option<BlenderVersion> {
    let line = out.lines().map(str::trim).find(|l| l.starts_with("Blender "))?.to_owned();
    let version = line.split_whitespace().nth(1)?.trim_matches(|c: char| !c.is_ascii_digit() && c != '.').to_owned();
    if version.split('.').count() < 2 || !version.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let hex_word = |w: &str| {
        let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        (w.len() >= 7 && w.chars().all(|c| c.is_ascii_hexdigit())).then(|| w.to_owned())
    };
    let mut build_hash = None;
    for l in out.lines() {
        let l = l.trim();
        if let Some(rest) = l.strip_prefix("build hash:") {
            build_hash = hex_word(rest.trim());
        } else if let Some(i) = l.find("(hash ") {
            build_hash = l[i + 6..].split_whitespace().next().and_then(hex_word);
        }
        if build_hash.is_some() {
            break;
        }
    }
    Some(BlenderVersion { line, version, build_hash })
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn sha256_bytes(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut h = Sha256::new();
    let mut f = std::fs::File::open(p).with_context(|| format!("open {}", p.display()))?;
    std::io::copy(&mut f, &mut h)?;
    Ok(hex(&h.finalize()))
}

/// Content hash of a file, or of a directory (sorted `relative path NUL file hash LF` lines).
pub fn sha256_input(p: &Path) -> Result<String> {
    if !p.is_dir() {
        return sha256_file(p);
    }
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
        for e in std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
            let p = e?.path();
            if p.is_dir() {
                walk(base, &p, out)?;
            } else {
                out.push((p.strip_prefix(base)?.to_string_lossy().replace('\\', "/"), p));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(p, p, &mut files)?;
    files.sort();
    let mut h = Sha256::new();
    for (rel, f) in files {
        h.update(rel.as_bytes());
        h.update([0]);
        h.update(sha256_file(&f)?.as_bytes());
        h.update([b'\n']);
    }
    Ok(format!("dir:{}", hex(&h.finalize())))
}

/// JSON with object keys sorted at every level (the cache key must not depend on key order).
pub fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let sorted: BTreeMap<&String, Value> = m.iter().map(|(k, v)| (k, canonical(v))).collect();
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// Everything that decides a job's outputs.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheKeyParts {
    pub job: String,
    pub params: Value,
    /// Input name -> SHA-256 of its content (names are what the script sees).
    pub inputs: BTreeMap<String, String>,
    pub script_sha256: String,
    pub blender_version: String,
    pub device: String,
}

impl CacheKeyParts {
    pub fn key(&self) -> String {
        let mut h = Sha256::new();
        let doc = json!({
            "runner": RUNNER_VERSION,
            "job": self.job,
            "params": canonical(&self.params),
            "inputs": self.inputs,
            "script_sha256": self.script_sha256,
            "blender_version": self.blender_version,
            "device": self.device,
        });
        h.update(serde_json::to_vec(&doc).expect("json"));
        hex(&h.finalize())
    }
}

/// Where Blender runs.
#[derive(Debug, Clone)]
pub enum Host {
    Local { blender: PathBuf },
    Ssh { target: String, ssh_options: Vec<String>, blender: String, work_dir: String, windows: bool },
}

impl Host {
    pub fn from_json(v: &Value) -> Result<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Ok(match s("mode").as_deref() {
            Some("local") | None => Host::Local {
                blender: match s("blender") {
                    Some(b) => PathBuf::from(b),
                    None => Pin::load()?.local_exe()?,
                },
            },
            Some("ssh") => Host::Ssh {
                target: s("target").context("host: `target` missing")?,
                ssh_options: v.get("ssh_options").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
                blender: match s("blender") {
                    Some(b) => b,
                    None => Pin::load()?.windows_exe.context("host: no `blender` and blender.json has no Windows path")?.display().to_string(),
                },
                work_dir: s("work_dir").context("host: `work_dir` missing")?,
                windows: s("os").as_deref() == Some("windows"),
            },
            Some(other) => bail!("host mode `{other}` (local|ssh)"),
        })
    }

    pub fn describe(&self) -> Value {
        match self {
            Host::Local { blender } => json!({"mode": "local", "blender": blender.display().to_string()}),
            Host::Ssh { target, blender, work_dir, windows, .. } => {
                json!({"mode": "ssh", "target": target, "blender": blender, "work_dir": work_dir, "os": if *windows { "windows" } else { "posix" }})
            }
        }
    }

    fn ssh(&self, remote: &str) -> Result<std::process::Output> {
        let Host::Ssh { target, ssh_options, .. } = self else { bail!("not an ssh host") };
        Command::new("ssh")
            .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"])
            .args(ssh_options)
            .arg(target)
            .arg(remote)
            .output()
            .context("run ssh")
    }

    /// Run a short command on the worker and return stdout (used for version and GPU probes).
    fn capture(&self, program: &str, args: &[&str]) -> Result<String> {
        let out = match self {
            Host::Local { .. } => Command::new(program).args(args).output().with_context(|| format!("run {program}"))?,
            Host::Ssh { windows, .. } => {
                let line = std::iter::once(quote(program, *windows)).chain(args.iter().map(|a| quote(a, *windows))).collect::<Vec<_>>().join(" ");
                self.ssh(&line)?
            }
        };
        ensure!(out.status.success(), "{program} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        Ok(String::from_utf8_lossy(&out.stdout).replace('\r', ""))
    }

    fn blender_program(&self) -> String {
        match self {
            Host::Local { blender } => blender.display().to_string(),
            Host::Ssh { blender, .. } => blender.clone(),
        }
    }

    /// Version and build hash from `blender --version`.
    pub fn blender_version(&self) -> Result<BlenderVersion> {
        let out = self.capture(&self.blender_program(), &["-b", "--factory-startup", "--version"])?;
        parse_version(&out).context("no `Blender X.Y.Z` line in --version output")
    }

    /// `(utilisation %, used MiB, total MiB, name)` of the first GPU, if `nvidia-smi` answers.
    pub fn gpu(&self) -> Option<(u32, u32, u32, String)> {
        let out = self.capture("nvidia-smi", &["--query-gpu=utilization.gpu,memory.used,memory.total,name", "--format=csv,noheader,nounits"]).ok()?;
        parse_gpu_line(out.lines().next()?)
    }
}

pub fn parse_gpu_line(line: &str) -> Option<(u32, u32, u32, String)> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 4 {
        return None;
    }
    Some((f[0].parse().ok()?, f[1].parse().ok()?, f[2].parse().ok()?, f[3].to_owned()))
}

/// Busy by the same rule as the lane's GPU lock (>= 40 % utilisation or >= 60 % of VRAM).
pub fn gpu_busy(util: u32, used: u32, total: u32) -> bool {
    util >= 40 || (total > 0 && used as f64 >= total as f64 * 0.6)
}

fn quote(s: &str, windows: bool) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=\\,".contains(c)) {
        return s.to_owned();
    }
    if windows { format!("\"{}\"", s.replace('"', "\\\"")) } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// Resolve the host: `--blender`, then `--host FILE`, then `AGF_BLENDER_HOST`, then `AGF_BLENDER`.
pub fn resolve_host(blender: Option<&str>, host_file: Option<&str>) -> Result<Host> {
    if let Some(b) = blender {
        return Ok(Host::Local { blender: PathBuf::from(b) });
    }
    let file = host_file.map(str::to_owned).or_else(|| std::env::var("AGF_BLENDER_HOST").ok().filter(|s| !s.is_empty()));
    if let Some(f) = file {
        let v: Value = serde_json::from_slice(&std::fs::read(&f).with_context(|| format!("read host file {f}"))?).with_context(|| format!("parse host file {f}"))?;
        return Host::from_json(&v);
    }
    if let Ok(b) = std::env::var("AGF_BLENDER")
        && !b.is_empty()
    {
        return Ok(Host::Local { blender: PathBuf::from(b) });
    }
    match Pin::load().and_then(|p| p.local_exe()) {
        Ok(exe) if exe.is_file() => Ok(Host::Local { blender: exe }),
        _ => bail!("no Blender host: pass --blender EXE or --host FILE, set AGF_BLENDER / AGF_BLENDER_HOST, or install the pinned version (tools/blender-bridge/blender.json)"),
    }
}

/// Capability tier advertised to agents (docs/12 §7.1 style): `offline_dcc: blender | none`.
pub fn probe(host: Result<Host>) -> Value {
    let host = match host {
        Ok(h) => h,
        Err(e) => return json!({"capability": {"offline_dcc": "none"}, "reason": format!("{e:#}"), "jobs": jobs_json()}),
    };
    match host.blender_version() {
        Ok(v) => json!({
            "capability": {"offline_dcc": "blender"},
            "host": host.describe(),
            "blender_version": v.version,
            "build_hash": v.build_hash,
            "version_line": v.line,
            "pinned_version": Pin::load().ok().map(|p| p.version),
            "gpu": host.gpu().map(|(u, m, t, n)| json!({"name": n, "utilization_pct": u, "memory_used_mib": m, "memory_total_mib": t, "busy": gpu_busy(u, m, t)})),
            "jobs": jobs_json(),
        }),
        Err(e) => json!({"capability": {"offline_dcc": "none"}, "host": host.describe(), "reason": format!("Blender not reachable: {e:#}"), "jobs": jobs_json()}),
    }
}

fn jobs_json() -> Value {
    let dir = jobs_dir();
    let mut available: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".py")).map(str::to_owned)).filter(|n| !n.starts_with('_') && !n.starts_with("lib_")).collect())
        .unwrap_or_default();
    available.sort();
    json!({"available": available, "planned": PLANNED_JOBS, "dir": dir.display().to_string()})
}

pub fn bridge_root() -> PathBuf {
    agf_assets::tools_root().join("tools/blender-bridge")
}

/// Job scripts: `AGF_BLENDER_JOBS` (or `--jobs-dir`) when set, else `tools/blender-bridge/jobs`.
pub fn jobs_dir() -> PathBuf {
    match std::env::var("AGF_BLENDER_JOBS") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => bridge_root().join("jobs"),
    }
}

/// The job script plus every helper module next to it (`*.py`, staged together so a job can
/// `import` a sibling). The script hash covers all of them, sorted by name.
fn job_scripts(dir: &Path, job: &str) -> Result<(PathBuf, Vec<PathBuf>, String)> {
    let script = dir.join(format!("{job}.py"));
    ensure!(script.is_file(), "unknown job `{job}` (no {}); planned jobs: {}", script.display(), PLANNED_JOBS.join(", "));
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "py") && p.is_file())
        .collect();
    all.sort();
    let mut h = Sha256::new();
    h.update(sha256_file(&script)?.as_bytes());
    for p in &all {
        h.update(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_bytes());
        h.update([0]);
        h.update(sha256_file(p)?.as_bytes());
    }
    Ok((script, all, hex(&h.finalize())))
}

pub fn cache_root() -> PathBuf {
    if let Ok(v) = std::env::var("AGF_BLENDER_CACHE")
        && !v.is_empty()
    {
        return PathBuf::from(v);
    }
    if let Ok(v) = std::env::var("AGF_ASSET_CACHE")
        && !v.is_empty()
    {
        return PathBuf::from(v).join("blender");
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    if cfg!(target_os = "macos") { PathBuf::from(home).join("Library/Caches/agf/blender") } else { PathBuf::from(home).join(".cache/agf/blender") }
}

/// A parsed job spec with its inputs resolved against the spec file's directory.
#[derive(Debug, Clone)]
pub struct JobSpec {
    pub job: String,
    pub params: Value,
    pub inputs: BTreeMap<String, PathBuf>,
    pub raw: Value,
}

pub fn load_spec(job: &str, path: &Path) -> Result<JobSpec> {
    let raw: Value = serde_json::from_slice(&std::fs::read(path).with_context(|| format!("read spec {}", path.display()))?).with_context(|| format!("parse spec {}", path.display()))?;
    spec_from_value(job, raw, path.parent().unwrap_or(Path::new(".")))
}

/// Fields of the single-input spec form (`{"input": "x.glb", "input_map": "...", ...}`, as
/// written for `rig_repair`): when a spec has no `inputs`, these paths are staged as inputs and
/// rewritten to the staged names, so such scripts run unchanged.
pub const LEGACY_INPUT_FIELDS: &[&str] = &["input", "input_map"];

/// `in/job.json` as the script sees it: the whole spec (top-level fields kept), `inputs` mapped
/// to their staged names, legacy path fields rewritten to staged names, `params` as given.
pub fn staged_job_json(spec: &JobSpec) -> Value {
    let mut v = if spec.raw.is_object() { spec.raw.clone() } else { json!({}) };
    v["schema"] = json!(JOB_SCHEMA);
    v["job"] = json!(spec.job);
    v["params"] = spec.params.clone();
    v["inputs"] = Value::Object(spec.inputs.keys().map(|n| (n.clone(), json!(n))).collect());
    for f in LEGACY_INPUT_FIELDS {
        if let Some(p) = spec.raw.get(*f).and_then(Value::as_str) {
            let name = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if spec.inputs.contains_key(&name) {
                v[*f] = json!(name);
            }
        }
    }
    v
}

pub fn spec_from_value(job: &str, raw: Value, base: &Path) -> Result<JobSpec> {
    ensure!(raw["schema"] == JOB_SCHEMA, "spec schema must be {JOB_SCHEMA}");
    if let Some(j) = raw["job"].as_str() {
        ensure!(j == job, "spec is for job `{j}`, not `{job}`");
    }
    let mut inputs = BTreeMap::new();
    for (name, p) in raw["inputs"].as_object().into_iter().flatten() {
        ensure!(!name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != "..", "input name `{name}` must be a plain file name");
        let p = PathBuf::from(p.as_str().with_context(|| format!("input {name}: path string"))?);
        inputs.insert(name.clone(), if p.is_absolute() { p } else { base.join(p) });
    }
    if raw.get("inputs").is_none() {
        for f in LEGACY_INPUT_FIELDS {
            if let Some(p) = raw.get(*f).and_then(Value::as_str) {
                let path = PathBuf::from(p);
                let path = if path.is_absolute() { path } else { base.join(path) };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).context("legacy input name")?;
                inputs.insert(name, path);
            }
        }
    }
    Ok(JobSpec { job: job.to_owned(), params: raw.get("params").cloned().unwrap_or(json!({})), inputs, raw })
}

fn copy_dir(from: &Path, to: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    fn walk(base: &Path, dir: &Path, to: &Path, files: &mut Vec<String>) -> Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let rel = p.strip_prefix(base)?.to_path_buf();
            if e.file_type()?.is_dir() {
                std::fs::create_dir_all(to.join(&rel))?;
                walk(base, &p, to, files)?;
            } else {
                if let Some(parent) = to.join(&rel).parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&p, to.join(&rel))?;
                files.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }
    std::fs::create_dir_all(to)?;
    walk(from, from, to, &mut files)?;
    files.sort();
    Ok(files)
}

fn hash_outputs(dir: &Path, files: &[String]) -> Result<BTreeMap<String, String>> {
    files.iter().filter(|f| !f.starts_with("runner")).map(|f| Ok((f.clone(), sha256_file(&dir.join(f))?))).collect()
}

/// Options of one run.
pub struct RunOptions {
    pub out: PathBuf,
    /// Run a Blender whose version differs from the pin (install verification).
    pub any_version: bool,
    pub use_cache: bool,
    pub gpu_wait: Duration,
    pub project: Option<PathBuf>,
}

/// Run (or replay from cache) one job. Returns the runner report (also `<out>/runner.json`).
pub fn run_job(host: &Host, spec: &JobSpec, opts: &RunOptions) -> Result<Value> {
    let (script, helpers, script_sha) = job_scripts(&jobs_dir(), &spec.job)?;
    let mut input_hashes = BTreeMap::new();
    for (name, p) in &spec.inputs {
        input_hashes.insert(name.clone(), sha256_input(p).with_context(|| format!("input {name}"))?);
    }
    let bv = host.blender_version().with_context(|| format!("job `{}` needs Blender, which is not reachable (capability offline_dcc = none)", spec.job))?;
    let pinned = Pin::load().ok().map(|p| p.version);
    if !opts.any_version {
        ensure!(pinned.as_deref() == Some(bv.version.as_str()), "Blender {} on the host, pinned {:?} (tools/blender-bridge/blender.json); pass --any-version to run anyway", bv.version, pinned);
    }
    let blender_version = bv.line.clone();
    let device = spec.params.get("device").and_then(Value::as_str).unwrap_or("GPU").to_owned();
    let parts = CacheKeyParts { job: spec.job.clone(), params: spec.params.clone(), inputs: input_hashes.clone(), script_sha256: script_sha.clone(), blender_version: blender_version.clone(), device: device.clone() };
    let key = parts.key();
    let cache_dir = cache_root().join(&key);
    std::fs::create_dir_all(&opts.out)?;
    let t0 = Instant::now();
    let mut gpu_at_start = Value::Null;
    let mut waited_s = 0.0;
    let cached = opts.use_cache && cache_dir.join("report.json").is_file();
    let (files, log_tail) = if cached {
        (copy_dir(&cache_dir, &opts.out)?, String::new())
    } else {
        // GPU etiquette: wait while somebody else is using the card.
        if device == "GPU" {
            let start = Instant::now();
            loop {
                match host.gpu() {
                    Some((u, m, t, name)) => {
                        gpu_at_start = json!({"name": name, "utilization_pct": u, "memory_used_mib": m, "memory_total_mib": t});
                        if !gpu_busy(u, m, t) {
                            break;
                        }
                        ensure!(start.elapsed() < opts.gpu_wait, "GPU busy for {:.0} s ({u} %, {m}/{t} MiB): not starting the Blender job", start.elapsed().as_secs_f64());
                        eprintln!("agf blender: GPU busy ({u} %, {m}/{t} MiB), waiting");
                        std::thread::sleep(Duration::from_secs(15));
                    }
                    None => {
                        gpu_at_start = json!("nvidia-smi unavailable");
                        break;
                    }
                }
            }
            waited_s = start.elapsed().as_secs_f64();
        }
        let tmp = std::env::temp_dir().join(format!("agf-blender-{}", &key[..16]));
        let _ = std::fs::remove_dir_all(&tmp);
        let (ind, outd) = (tmp.join("in"), tmp.join("out"));
        std::fs::create_dir_all(&ind)?;
        std::fs::create_dir_all(&outd)?;
        for (name, p) in &spec.inputs {
            if p.is_dir() {
                copy_dir(p, &ind.join(name)).with_context(|| format!("stage input dir {name}"))?;
            } else {
                std::fs::copy(p, ind.join(name)).with_context(|| format!("stage input {name}"))?;
            }
        }
        let job_json = staged_job_json(spec);
        std::fs::write(ind.join("job.json"), serde_json::to_vec_pretty(&job_json)?)?;
        std::fs::copy(&script, tmp.join("job.py"))?;
        for h in &helpers {
            if let Some(name) = h.file_name()
                && h != &script
            {
                std::fs::copy(h, tmp.join(name))?;
            }
        }
        let log = execute(host, &tmp, &key)?;
        std::fs::write(outd.join("blender.log"), &log)?;
        ensure!(outd.join("report.json").is_file(), "job `{}` wrote no report.json; log tail:\n{}", spec.job, tail(&log, 40));
        // Cache (complete copy first, then the marker file last), then deliver.
        let staging = cache_root().join(format!("{key}.partial"));
        let _ = std::fs::remove_dir_all(&staging);
        copy_dir(&outd, &staging)?;
        let _ = std::fs::remove_dir_all(&cache_dir);
        std::fs::rename(&staging, &cache_dir)?;
        let files = copy_dir(&outd, &opts.out)?;
        let _ = std::fs::remove_dir_all(&tmp);
        (files, tail(&log, 12))
    };
    let outputs = hash_outputs(&opts.out, &files)?;
    let job_report: Value = serde_json::from_slice(&std::fs::read(opts.out.join("report.json"))?).unwrap_or(Value::Null);
    let report = json!({
        "schema": "agf-blender-run/0.1",
        "runner": RUNNER_VERSION,
        "job": spec.job,
        "cache_key": key,
        "cache": if cached { "hit" } else { "miss" },
        "cache_dir": cache_dir.display().to_string(),
        "tool": {"name": "Blender", "version": bv.version, "build_hash": bv.build_hash, "version_line": bv.line,
                 "pinned_version": pinned, "licence": "GPL-3.0-or-later (separate process, never linked)"},
        "script": {"path": format!("tools/blender-bridge/jobs/{}.py", spec.job), "sha256": script_sha,
                   "covers": helpers.iter().filter_map(|h| h.file_name().map(|n| n.to_string_lossy().into_owned())).collect::<Vec<_>>()},
        "spec_sha256": sha256_bytes(&serde_json::to_vec(&canonical(&spec.raw))?),
        "params": spec.params,
        "inputs": input_hashes,
        "outputs": outputs,
        "device": device,
        "host": host.describe(),
        "gpu_at_start": gpu_at_start,
        "gpu_wait_s": (waited_s * 10.0).round() / 10.0,
        "wall_s": (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        "job_ok": job_report.get("ok").cloned().unwrap_or(Value::Null),
        "log_tail": log_tail,
    });
    std::fs::write(opts.out.join("runner.json"), serde_json::to_vec_pretty(&report)?)?;
    if let Some(project) = &opts.project {
        record_provenance(project, &report)?;
    }
    Ok(report)
}

fn tail(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Blender command line for a staged job dir (`job.py`, `in/job.json`, `out/`).
pub fn blender_args(job_dir: &str, sep: char) -> Vec<String> {
    let p = |rel: &str| format!("{job_dir}{sep}{}", rel.replace('/', &sep.to_string()));
    vec![
        "-b".into(),
        "--factory-startup".into(),
        "-noaudio".into(),
        "--python-exit-code".into(),
        "3".into(),
        "--python".into(),
        p("job.py"),
        "--".into(),
        "--spec".into(),
        p("in/job.json"),
        "--out".into(),
        p("out"),
    ]
}

fn execute(host: &Host, tmp: &Path, key: &str) -> Result<String> {
    match host {
        Host::Local { blender } => {
            let sep = std::path::MAIN_SEPARATOR;
            let args = blender_args(&tmp.display().to_string(), sep);
            let mut cmd = if cfg!(unix) {
                let mut c = Command::new("nice");
                c.arg("-n").arg("10").arg(blender);
                c
            } else {
                Command::new(blender)
            };
            cmd.args(&args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
                cmd.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
            }
            let out = cmd.output().with_context(|| format!("start {}", blender.display()))?;
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            ensure!(out.status.success(), "Blender exited with {:?}; log tail:\n{}", out.status.code(), tail(&log, 40));
            Ok(log)
        }
        Host::Ssh { target, ssh_options, blender, work_dir, windows } => {
            let sep = if *windows { '\\' } else { '/' };
            let remote = format!("{}{sep}{}", work_dir.trim_end_matches(['/', '\\']), &key[..16]);
            let mk = if *windows {
                format!("if exist \"{remote}\" rmdir /s /q \"{remote}\" & mkdir \"{remote}\"")
            } else {
                format!("rm -rf '{remote}' && mkdir -p '{remote}'")
            };
            ensure!(host.ssh(&mk)?.status.success(), "create remote job dir {remote}");
            let scp = |from: &str, to: &str| -> Result<()> {
                let st = Command::new("scp").args(["-q", "-r", "-o", "BatchMode=yes"]).args(ssh_options).arg(from).arg(to).status()?;
                ensure!(st.success(), "scp {from} -> {to} failed");
                Ok(())
            };
            let remote_scp = remote.replace('\\', "/");
            scp(&tmp.join("job.py").display().to_string(), &format!("{target}:{remote_scp}/job.py"))?;
            for e in std::fs::read_dir(tmp)?.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("lib_") && n.ends_with(".py") {
                    scp(&e.path().display().to_string(), &format!("{target}:{remote_scp}/{n}"))?;
                }
            }
            scp(&tmp.join("in").display().to_string(), &format!("{target}:{remote_scp}/"))?;
            let mut line = String::new();
            let args = blender_args(&remote, sep);
            if *windows {
                // Below-normal priority; /b /wait keeps stdout on the ssh channel.
                line.push_str(&format!("mkdir \"{remote}\\out\" & start \"\" /belownormal /b /wait {}", quote(blender, true)));
            } else {
                line.push_str(&format!("mkdir -p '{remote}/out' && nice -n 10 {}", quote(blender, false)));
            }
            for a in &args {
                line.push(' ');
                line.push_str(&quote(a, *windows));
            }
            let out = host.ssh(&line)?;
            let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).replace('\r', "");
            ensure!(out.status.success(), "remote Blender exited with {:?}; log tail:\n{}", out.status.code(), tail(&log, 40));
            scp(&format!("{target}:{remote_scp}/out"), &tmp.display().to_string())?;
            let rm = if *windows { format!("rmdir /s /q \"{remote}\"") } else { format!("rm -rf '{remote}'") };
            let _ = host.ssh(&rm);
            Ok(log)
        }
    }
}

/// Expected SHA-256 for `file_name` in an official `blender-X.Y.Z.sha256` listing.
pub fn expected_sha256(listing: &str, file_name: &str) -> Option<String> {
    listing.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, f) = (it.next()?, it.next()?);
        (f.trim_start_matches('*') == file_name).then(|| h.to_ascii_lowercase())
    })
}

pub fn version_from_zip_name(name: &str) -> Option<String> {
    let v = name.strip_prefix("blender-")?.split('-').next()?;
    v.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).then(|| v.to_owned())
}

/// `agf blender install`: check an already-downloaded official zip against its `.sha256`,
/// unpack it next to the pinned install (never over it), and run the `install-verify` job with
/// the new build. Downloading is not done here (it needs the owner's approval on metered links).
pub fn install(flags: &Flags) -> Result<Value> {
    let zip = flags.zip.clone().context("--zip blender-X.Y.Z-windows-x64.zip required")?;
    let sha_file = flags.sha256_file.clone().context("--sha256 blender-X.Y.Z.sha256 required (the official listing)")?;
    let name = zip.file_name().and_then(|n| n.to_str()).context("zip file name")?.to_owned();
    let version = version_from_zip_name(&name).with_context(|| format!("cannot read a version from {name}"))?;
    let listing = std::fs::read_to_string(&sha_file).with_context(|| format!("read {}", sha_file.display()))?;
    let expected = expected_sha256(&listing, &name).with_context(|| format!("{name} is not listed in {}", sha_file.display()))?;
    let actual = sha256_file(&zip)?;
    ensure!(actual == expected, "SHA-256 mismatch for {name}: file {actual}, official {expected}; not installing");
    let pin = Pin::load()?;
    let dest = match &flags.dest {
        Some(d) => d.clone(),
        None => {
            let w = &pin.raw["windows"];
            let root = w["install_root"].as_str().context("blender.json windows.install_root")?;
            let dir = w["dir_template"].as_str().context("blender.json windows.dir_template")?.replace("{version}", &version);
            PathBuf::from(root).join(dir)
        }
    };
    let exe = dest.join(if cfg!(windows) { "blender.exe" } else { "blender" });
    let extracted = if exe.is_file() {
        "already present (not overwritten)"
    } else {
        ensure!(!dest.exists(), "{} exists without a Blender executable; remove it by hand first", dest.display());
        let parent = dest.parent().context("install dir parent")?;
        std::fs::create_dir_all(parent)?;
        // bsdtar (Windows 10+, macOS) reads zip archives; the official zip holds one top folder.
        let st = Command::new("tar").arg("-xf").arg(&zip).arg("-C").arg(parent).status().context("run tar")?;
        ensure!(st.success() && exe.is_file(), "unpacking {name} did not produce {}", exe.display());
        "unpacked"
    };
    let host = Host::Local { blender: exe.clone() };
    let bv = host.blender_version()?;
    ensure!(bv.version == version, "{} reports {}, zip name says {version}", exe.display(), bv.version);
    let spec = load_spec("install-verify", &flags.spec.clone().unwrap_or_else(|| bridge_root().join("specs/install-verify.json")))?;
    let out = flags.out.clone().unwrap_or_else(|| PathBuf::from(format!("out/blender-install-{version}")));
    let run = run_job(&host, &spec, &RunOptions { out, any_version: true, use_cache: false, gpu_wait: Duration::from_secs(flags.gpu_wait_s), project: None })?;
    let ok = run["job_ok"] == json!(true);
    Ok(json!({
        "zip": name,
        "sha256": {"expected": expected, "actual": actual, "match": true, "listing": sha_file.display().to_string()},
        "install_dir": dest.display().to_string(),
        "extracted": extracted,
        "blender": {"version": bv.version, "build_hash": bv.build_hash, "line": bv.line},
        "pinned_version": pin.version,
        "verify": run,
        "verified": ok,
        "adopt": if ok { format!("set \"version\": \"{version}\" in tools/blender-bridge/blender.json and rerun reference-render") } else { "do not adopt: see verify.outputs report.json checks".to_owned() },
    }))
}

/// Encode an image sequence to MP4 with Blender's bundled FFmpeg (job `encode-video`); used by
/// `agf capture` when no `ffmpeg` is on PATH. Returns the runner report; the MP4 lands at `mp4`.
pub fn encode_frames(frames: &Path, pattern: &str, fps: f64, mp4: &Path) -> Result<Value> {
    let host = resolve_host(None, None).context("job `encode-video` needs Blender (capability offline_dcc = none)")?;
    let spec = JobSpec {
        job: "encode-video".into(),
        params: json!({"fps": fps, "pattern": pattern, "codec": "H264", "quality": "HIGH", "output": "video.mp4", "device": "CPU"}),
        inputs: [("frames".to_owned(), frames.to_path_buf())].into_iter().collect(),
        raw: json!({"schema": JOB_SCHEMA, "job": "encode-video"}),
    };
    let tmp = mp4.with_extension("encode-video");
    let report = run_job(&host, &spec, &RunOptions { out: tmp.clone(), any_version: false, use_cache: true, gpu_wait: Duration::from_secs(0), project: None })?;
    std::fs::copy(tmp.join("video.mp4"), mp4).context("encode-video wrote no video.mp4")?;
    Ok(report)
}

/// Record a run under `tool_runs` in `<project>/assets.lock.json` (created if missing).
pub fn record_provenance(project: &Path, report: &Value) -> Result<()> {
    use agf_assets::project_assets::{LEGACY_LOCK_SCHEMA, LOCK_SCHEMA};

    let path = project.join("assets.lock.json");
    let mut lock: Value = if path.is_file() {
        serde_json::from_slice(&std::fs::read(&path)?).with_context(|| format!("parse {}", path.display()))?
    } else {
        json!({"schema": LOCK_SCHEMA, "asset_dir": ".assets", "assets": {}})
    };
    // Preserve the semantics of existing pack references when appending tool provenance.
    ensure!(lock["schema"] == LOCK_SCHEMA || lock["schema"] == LEGACY_LOCK_SCHEMA,
        "{}: unexpected schema; use a writer for that version or migrate the lock to {LOCK_SCHEMA}",
        path.display());
    let key = report["cache_key"].as_str().unwrap_or("");
    let id = format!("blender:{}:{}", report["job"].as_str().unwrap_or("?"), &key[..key.len().min(12)]);
    if !lock["tool_runs"].is_object() {
        lock["tool_runs"] = json!({});
    }
    lock["tool_runs"][&id] = json!({
        "tool": report["tool"]["name"],
        "tool_version": report["tool"]["version"],
        "tool_build_hash": report["tool"]["build_hash"],
        "runner": report["runner"],
        "job": report["job"],
        "script": report["script"],
        "spec_sha256": report["spec_sha256"],
        "inputs": report["inputs"],
        "outputs": report["outputs"],
        "cache_key": key,
        "device": report["device"],
        "host": report["host"]["mode"],
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&lock)?)?;
    Ok(())
}

/// Parse the common runner flags; returns (spec path, options, host flags, rest).
pub struct Flags {
    pub spec: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub host: Option<String>,
    pub blender: Option<String>,
    pub project: Option<PathBuf>,
    pub no_cache: bool,
    pub gpu_wait_s: u64,
    pub any_version: bool,
    pub zip: Option<PathBuf>,
    pub sha256_file: Option<PathBuf>,
    pub dest: Option<PathBuf>,
    pub jobs_dir: Option<PathBuf>,
    /// `--input NAME=PATH`: add or replace a staged input.
    pub inputs: Vec<(String, PathBuf)>,
}

pub fn parse_flags(args: &[String]) -> Result<Flags> {
    let mut f = Flags { spec: None, out: None, host: None, blender: None, project: None, no_cache: false, gpu_wait_s: 900, any_version: false, zip: None, sha256_file: None, dest: None, jobs_dir: None, inputs: Vec::new() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--spec" => f.spec = Some(PathBuf::from(next()?)),
            "--out" => f.out = Some(PathBuf::from(next()?)),
            "--host" => f.host = Some(next()?),
            "--blender" => f.blender = Some(next()?),
            "--project" => f.project = Some(PathBuf::from(next()?)),
            "--no-cache" => f.no_cache = true,
            "--any-version" => f.any_version = true,
            "--zip" => f.zip = Some(PathBuf::from(next()?)),
            "--sha256" => f.sha256_file = Some(PathBuf::from(next()?)),
            "--dest" => f.dest = Some(PathBuf::from(next()?)),
            "--jobs-dir" => f.jobs_dir = Some(PathBuf::from(next()?)),
            "--input" => {
                let v = next()?;
                let (n, p) = v.split_once('=').context("--input NAME=PATH")?;
                f.inputs.push((n.to_owned(), PathBuf::from(p)));
            }
            "--gpu-wait" => f.gpu_wait_s = next()?.parse()?,
            other => bail!("unknown flag `{other}`"),
        }
    }
    Ok(f)
}

pub fn usage() -> Value {
    json!({
        "usage": [
            "agf blender probe [--host FILE] [--blender EXE]",
            "agf blender <job> --spec job.json [--out DIR] [--host FILE] [--blender EXE] [--project DIR] [--no-cache] [--gpu-wait S] [--any-version]",
            "agf blender install --zip blender-X.Y.Z-windows-x64.zip --sha256 blender-X.Y.Z.sha256 [--dest DIR] --spec tools/blender-bridge/specs/install-verify.json [--out DIR]",
        ],
        "jobs": jobs_json(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s03_cli_blender_parses_input_overrides_and_hashes_staged_helpers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let entry = tmp.path().join("fixture.py");
        let helper = tmp.path().join("lib_fixture.py");
        std::fs::write(&entry, "import lib_fixture")?;
        std::fs::write(&helper, "x = 1")?;
        let (script, helpers, first) = job_scripts(tmp.path(), "fixture")?;
        assert_eq!(script, entry);
        assert!(helpers.contains(&helper));
        std::fs::write(&helper, "x = 2")?;
        assert_ne!(first, job_scripts(tmp.path(), "fixture")?.2);
        let flags = parse_flags(&["--input".into(), "terrain=ground.json".into(), "--gpu-wait".into(), "12".into()])?;
        assert_eq!(flags.inputs, vec![("terrain".into(), PathBuf::from("ground.json"))]);
        assert_eq!(flags.gpu_wait_s, 12);
        Ok(())
    }

    fn parts() -> CacheKeyParts {
        CacheKeyParts {
            job: "reference-render".into(),
            params: json!({"samples": 256, "size": [1280, 720], "sky": {"model": "physical", "air": 1.0}}),
            inputs: [("scene.glb".to_owned(), "aa".repeat(32)), ("view.json".to_owned(), "bb".repeat(32))].into_iter().collect(),
            script_sha256: "cc".repeat(32),
            blender_version: "Blender 4.5.3 LTS".into(),
            device: "GPU".into(),
        }
    }

    #[test]
    fn cache_key_ignores_param_key_order() {
        let mut b = parts();
        b.params = json!({"sky": {"air": 1.0, "model": "physical"}, "size": [1280, 720], "samples": 256});
        assert_eq!(parts().key(), b.key());
    }

    #[test]
    fn cache_key_changes_with_every_part() {
        let base = parts().key();
        let mut v = Vec::new();
        let mut p = parts();
        p.params["samples"] = json!(512);
        v.push(p);
        let mut p = parts();
        p.inputs.insert("scene.glb".into(), "ab".repeat(32));
        v.push(p);
        let mut p = parts();
        p.inputs.insert("extra.png".into(), "dd".repeat(32));
        v.push(p);
        let mut p = parts();
        p.script_sha256 = "cd".repeat(32);
        v.push(p);
        let mut p = parts();
        p.blender_version = "Blender 4.5.4 LTS".into();
        v.push(p);
        let mut p = parts();
        p.device = "CPU".into();
        v.push(p);
        let mut p = parts();
        p.job = "asset-prep".into();
        v.push(p);
        let mut p = parts();
        p.params["size"] = json!([720, 1280]);
        v.push(p);
        for (i, p) in v.iter().enumerate() {
            assert_ne!(p.key(), base, "variant {i} kept the key");
        }
    }

    #[test]
    fn spec_resolves_inputs_and_rejects_paths_as_names() {
        let base = Path::new("/w/specs");
        let s = spec_from_value("reference-render", json!({"schema": JOB_SCHEMA, "inputs": {"scene.glb": "../out/scene.glb"}, "params": {"samples": 8}}), base).unwrap();
        assert_eq!(s.inputs["scene.glb"], base.join("../out/scene.glb"));
        assert!(spec_from_value("x", json!({"schema": JOB_SCHEMA, "inputs": {"../evil": "a"}}), base).is_err());
        assert!(spec_from_value("x", json!({"schema": JOB_SCHEMA, "job": "y"}), base).is_err());
        assert!(spec_from_value("x", json!({"schema": "other"}), base).is_err());
    }

    #[test]
    fn legacy_single_input_spec_is_staged_and_rewritten() {
        let base = Path::new("/w/specs");
        let raw = json!({"schema": JOB_SCHEMA, "job": "rig_repair", "input": "wyvern_rig_4k.glb", "input_map": "../../../assets/rigs/w.skeleton.json", "pose": {"x": 1}});
        let s = spec_from_value("rig_repair", raw, base).unwrap();
        assert_eq!(s.inputs["wyvern_rig_4k.glb"], base.join("wyvern_rig_4k.glb"));
        assert_eq!(s.inputs["w.skeleton.json"], base.join("../../../assets/rigs/w.skeleton.json"));
        let staged = staged_job_json(&s);
        assert_eq!(staged["input"], "wyvern_rig_4k.glb");
        assert_eq!(staged["input_map"], "w.skeleton.json");
        assert_eq!(staged["pose"]["x"], 1);
    }

    #[test]
    fn gpu_line_and_busy_rule() {
        assert_eq!(parse_gpu_line("3, 1182, 16303, NVIDIA GeForce RTX 5080"), Some((3, 1182, 16303, "NVIDIA GeForce RTX 5080".into())));
        assert!(!gpu_busy(3, 1182, 16303));
        assert!(gpu_busy(55, 1182, 16303));
        assert!(gpu_busy(0, 10000, 16303));
    }

    #[test]
    fn blender_args_use_the_host_separator() {
        let a = blender_args("E:\\rge\\blender\\work\\k", '\\');
        assert!(a.contains(&"E:\\rge\\blender\\work\\k\\in\\job.json".to_owned()));
        assert_eq!(&a[..2], &["-b".to_owned(), "--factory-startup".to_owned()]);
    }

    #[test]
    fn provenance_is_added_without_touching_assets() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("assets.lock.json"), r#"{"schema":"rge-project-assets/0.1","asset_dir":".assets","assets":{"oak":{"x":1}},"packs":{}}"#).unwrap();
        let report = json!({"cache_key": "0123456789abcdef", "job": "reference-render", "tool": {"name": "Blender", "version": "4.5.17", "build_hash": "2f5ec98689b8"}, "script": {"sha256": "aa"}, "host": {"mode": "local"}});
        record_provenance(dir.path(), &report).unwrap();
        let lock: Value = serde_json::from_slice(&std::fs::read(dir.path().join("assets.lock.json")).unwrap()).unwrap();
        assert_eq!(lock["assets"]["oak"]["x"], 1);
        let run = &lock["tool_runs"]["blender:reference-render:0123456789ab"];
        assert_eq!(run["tool_version"], "4.5.17");
        assert_eq!(run["tool_build_hash"], "2f5ec98689b8");
    }

    #[test]
    fn version_and_hash_parse_from_both_output_forms() {
        let v = parse_version("Blender 4.5.17 LTS (hash 2f5ec98689b8 built 2026-11-24 01:33:45)\n").unwrap();
        assert_eq!((v.version.as_str(), v.build_hash.as_deref()), ("4.5.17", Some("2f5ec98689b8")));
        let v = parse_version("Blender 5.3.0\n\tbuild date: 2026-11-10\n\tbuild hash: 0123abcd4567\n").unwrap();
        assert_eq!((v.version.as_str(), v.build_hash.as_deref()), ("5.3.0", Some("0123abcd4567")));
        assert!(parse_version("Read prefs: ...\nno version here").is_none());
    }

    #[test]
    fn pin_builds_the_windows_path_from_the_version() {
        let p = Pin::from_json(&json!({"version": "5.3.0", "windows": {"install_root": "E:\\rge\\tools", "dir_template": "blender-{version}-windows-x64", "exe": "blender.exe"}})).unwrap();
        assert_eq!(p.windows_exe.unwrap(), PathBuf::from("E:\\rge\\tools\\blender-5.3.0-windows-x64\\blender.exe"));
        // The repository's pin parses.
        let raw: Value = serde_json::from_str(include_str!("../../../tools/blender-bridge/blender.json")).unwrap();
        assert!(Pin::from_json(&raw).unwrap().version.split('.').count() == 3);
    }

    #[test]
    fn directory_inputs_hash_by_content_and_names() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("00001.jpg"), b"x").unwrap();
        std::fs::write(a.join("sub/00002.jpg"), b"y").unwrap();
        let h1 = sha256_input(&a).unwrap();
        assert!(h1.starts_with("dir:"));
        std::fs::write(a.join("sub/00002.jpg"), b"z").unwrap();
        let h2 = sha256_input(&a).unwrap();
        assert_ne!(h1, h2);
        std::fs::rename(a.join("sub/00002.jpg"), a.join("sub/00003.jpg")).unwrap();
        assert_ne!(sha256_input(&a).unwrap(), h2);
    }

    #[test]
    fn sha256_file_lookup_by_name() {
        let text = "aaaa  blender-5.3.0-linux-x64.tar.xz\nBBBB1234  blender-5.3.0-windows-x64.zip\n";
        assert_eq!(expected_sha256(text, "blender-5.3.0-windows-x64.zip").as_deref(), Some("bbbb1234"));
        assert_eq!(expected_sha256(text, "blender-5.3.0-windows-x64.msi"), None);
        assert_eq!(version_from_zip_name("blender-5.2.5-windows-x64.zip").as_deref(), Some("5.2.5"));
    }
}
