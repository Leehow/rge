//! `agf pack ...` and `agf demo <world>`: asset packs (`agf-pack/0.1`, ADR-024).
//!
//! - `agf pack build <project-dir | list.json> [--out DIR|FILE.tar] [--id ID --version V
//!   --select a,b --visibility public|private]`: deterministic build into `<out>/<id>-<version>/`
//!   (default out: `AGF_PACK_DIR`); a `.tar` out also writes a deterministic archive.
//! - `agf pack add <dir | pack.json path | https URL of pack.json> --project DIR [--yes]`: shows
//!   the size, verifies every hash, records `pack:<id>@<version>` in the project lockfile. URL
//!   packs download into `<AGF_ASSET_CACHE>/packs/` only with `--yes`. Nothing installs packs
//!   implicitly.
//! - `agf pack verify (--project DIR | PACK_DIR)`: hash every pack file (and the project's own
//!   imports).
//! - `agf pack list [--project DIR]`: packs a project references, and packs under `AGF_PACK_DIR`.
//! - `agf demo rivervale [--out DIR] [--yes]`: check/install the packs and imports the example
//!   lockfile needs, then render the three hero shots.
use agf_assets::{
    asset_pack::{self, InstalledPack, PackList},
    project_assets::{LOCK_FILE, ProjectAssets},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn first_positional(args: &[String]) -> Option<&str> {
    let mut i = 0;
    while i < args.len() {
        if args[i].starts_with("--") {
            i += if ["--yes", "--json", "--no-render"].contains(&args[i].as_str()) { 1 } else { 2 };
        } else {
            return Some(&args[i]);
        }
    }
    None
}

fn pack_dir_default() -> Option<PathBuf> {
    std::env::var_os("AGF_PACK_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn cache_dir() -> PathBuf {
    match std::env::var("AGF_ASSET_CACHE") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Library/Caches/agf/assets"),
    }
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Deterministic ustar archive of `dir` (sorted paths, mtime 0, uid/gid 0, mode 0644/0755).
fn write_tar(dir: &Path, out: &Path) -> Result<u64> {
    fn walk(base: &Path, d: &Path, acc: &mut Vec<PathBuf>) -> Result<()> {
        let mut es: Vec<_> = std::fs::read_dir(d)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        es.sort();
        for e in es {
            if e.is_dir() {
                walk(base, &e, acc)?;
            } else {
                acc.push(e.strip_prefix(base)?.to_path_buf());
            }
        }
        Ok(())
    }
    let root = dir.file_name().context("pack dir name")?.to_string_lossy().into_owned();
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    let mut tar = Vec::new();
    for rel in files {
        let name = format!("{root}/{}", rel.to_string_lossy());
        ensure!(name.len() < 100, "path too long for ustar: {name}");
        let data = std::fs::read(dir.join(&rel))?;
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        let oct = |h: &mut [u8; 512], off: usize, len: usize, v: u64| {
            let s = format!("{v:0w$o}\0", w = len - 1);
            h[off..off + len].copy_from_slice(s.as_bytes());
        };
        oct(&mut h, 100, 8, 0o644);
        oct(&mut h, 108, 8, 0);
        oct(&mut h, 116, 8, 0);
        oct(&mut h, 124, 12, data.len() as u64);
        oct(&mut h, 136, 12, 0);
        h[148..156].copy_from_slice(b"        ");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: u64 = h.iter().map(|b| *b as u64).sum();
        let s = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(s.as_bytes());
        tar.extend_from_slice(&h);
        tar.extend_from_slice(&data);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
    }
    tar.resize(tar.len() + 1024, 0);
    std::fs::write(out, &tar)?;
    Ok(tar.len() as u64)
}

fn lock_set_pack(project: &Path, key: &str, value: Value) -> Result<()> {
    let p = project.join(LOCK_FILE);
    let mut lock: Value = if p.is_file() {
        serde_json::from_slice(&std::fs::read(&p)?)?
    } else {
        json!({"schema": agf_assets::project_assets::LOCK_SCHEMA, "asset_dir": ".assets", "assets": {}})
    };
    lock["packs"][key] = value;
    std::fs::write(&p, serde_json::to_string_pretty(&lock)? + "\n")?;
    Ok(())
}

fn download(url: &str, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let tmp = dest.with_extension("part");
    let st = std::process::Command::new("curl").args(["-fsSL", "--retry", "3", "-o"]).arg(&tmp).arg(url).status().context("run curl")?;
    ensure!(st.success(), "download failed: {url}");
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Install (record) a pack in a project. Returns the report.
pub fn add(source: &str, project: &Path, yes: bool) -> Result<Value> {
    let (dir, from) = if source.starts_with("https://") {
        ensure!(source.ends_with("/pack.json"), "a pack URL must point at its pack.json");
        let raw = {
            let tmp = tempfile::NamedTempFile::new()?;
            download(source, tmp.path())?;
            std::fs::read(tmp.path())?
        };
        let m: asset_pack::PackManifest = serde_json::from_slice(&raw).context("parse remote pack.json")?;
        let dir = cache_dir().join("packs").join(format!("{}-{}", m.id, m.version));
        let base = source.trim_end_matches("pack.json");
        let mut todo = Vec::new();
        for (id, a) in &m.assets {
            for (rel, f) in &a.library.files {
                let p = dir.join("assets").join(id).join(rel);
                if !p.is_file() {
                    todo.push((format!("{base}assets/{id}/{rel}"), p, f.bytes));
                }
            }
        }
        for (rel, f) in &m.data {
            let p = dir.join(rel);
            if !p.is_file() {
                todo.push((format!("{base}{rel}"), p, f.bytes));
            }
        }
        let mb = todo.iter().map(|t| t.2).sum::<u64>() as f64 / 1e6;
        eprintln!("agf pack add: {} {}: {} file(s), {mb:.1} MB to download", m.id, m.version, todo.len());
        if !todo.is_empty() && !yes {
            return Ok(json!({"status": "planned: rerun with --yes to download", "pack": format!("pack:{}@{}", m.id, m.version), "download_mb": mb, "files": todo.len()}));
        }
        for (url, p, _) in &todo {
            download(url, p)?;
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("pack.json"), &raw)?;
        for name in ["LICENSES.md"] {
            let _ = download(&format!("{base}{name}"), &dir.join(name));
        }
        (dir, source.to_owned())
    } else {
        let p = PathBuf::from(source);
        let dir = if p.is_dir() { p } else { p.parent().context("pack path")?.to_path_buf() };
        let dir = std::fs::canonicalize(&dir).with_context(|| format!("pack {}", dir.display()))?;
        (dir.clone(), dir.display().to_string())
    };
    let pack = InstalledPack::open(&dir)?;
    let (files, bytes, problems) = pack.verify();
    ensure!(problems.is_empty(), "pack {} failed verification: {}", pack.reference(), problems.join("; "));
    eprintln!("agf pack add: {} verified: {files} files, {:.1} MB", pack.reference(), bytes as f64 / 1e6);
    lock_set_pack(project, &pack.reference(), json!({"from": from, "path": dir, "pack_sha256": pack.manifest_sha256, "bytes": bytes}))?;
    Ok(json!({"status": "added", "pack": pack.reference(), "dir": dir, "files": files, "mb": (bytes as f64 / 1e5).round() / 10.0, "assets": pack.manifest.assets.len(), "lockfile": project.join(LOCK_FILE)}))
}

fn verify_project(project: &Path) -> Result<Value> {
    let p = ProjectAssets::open(project)?.with_context(|| format!("{} has no {LOCK_FILE}", project.display()))?;
    let mut rows = Vec::new();
    let mut ok = true;
    for pack in &p.packs {
        let (n, b, problems) = pack.verify();
        ok &= problems.is_empty();
        rows.push(json!({"pack": pack.reference(), "files": n, "mb": (b as f64 / 1e5).round() / 10.0, "problems": problems}));
    }
    for (k, why) in &p.pack_problems {
        ok = false;
        rows.push(json!({"pack": k, "problems": [why]}));
    }
    let mut own = Vec::new();
    for (id, e) in &p.library.manifest.models {
        if let Some(m) = p.missing.get(id) {
            own.push(format!("{id}: {m}"));
            continue;
        }
        for rel in e.files.keys() {
            if let Err(err) = p.library.read(id, rel) {
                own.push(format!("{id}/{rel}: {err:#}"));
            }
        }
    }
    ok &= own.is_empty();
    Ok(json!({"project": project, "verified": ok, "packs": rows, "project_assets": p.lock.assets.len(), "project_problems": own, "fetch": (!p.missing.is_empty()).then(|| p.fetch_hint())}))
}

fn run(args: &[String]) -> Result<Value> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match sub {
        "build" => {
            let input = first_positional(rest).context("agf pack build <project-dir | list.json>")?;
            let path = PathBuf::from(input);
            let (list, base): (PackList, PathBuf) = if path.is_file() {
                (serde_json::from_slice(&std::fs::read(&path)?).with_context(|| format!("parse {}", path.display()))?, path.parent().unwrap().to_path_buf())
            } else {
                let id = flag(rest, "--id").context("building from a project needs --id")?;
                let v = json!({
                    "schema": asset_pack::LIST_SCHEMA, "id": id, "version": flag(rest, "--version").unwrap_or("0.1.0"),
                    "visibility": flag(rest, "--visibility").unwrap_or("public"),
                    "from": [{"project": ".", "select": flag(rest, "--select").map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>()).unwrap_or_default()}],
                });
                (serde_json::from_value(v)?, path)
            };
            let out = flag(rest, "--out").map(PathBuf::from).or_else(pack_dir_default).context("--out DIR (or set AGF_PACK_DIR)")?;
            let (out_dir, tar) = if out.extension().is_some_and(|e| e == "tar") { (out.parent().unwrap().to_path_buf(), Some(out.clone())) } else { (out, None) };
            std::fs::create_dir_all(&out_dir)?;
            let r = asset_pack::build(&list, &base, &out_dir)?;
            let tar_bytes = tar.as_ref().map(|t| write_tar(&r.dir, t)).transpose()?;
            let pack_sha = sha_hex(&std::fs::read(r.dir.join(asset_pack::MANIFEST_FILE))?);
            Ok(json!({
                "pack": format!("pack:{}@{}", r.manifest.id, r.manifest.version), "dir": r.dir, "archive": tar, "archive_bytes": tar_bytes,
                "pack_sha256": pack_sha, "assets": r.manifest.assets.len(), "data_files": r.manifest.data.len(),
                "payload_mb": (r.manifest.totals["payload_bytes"].as_f64().unwrap_or(0.0) / 1e5).round() / 10.0,
                "roles": r.manifest.roles.keys().collect::<Vec<_>>(), "redistribution": r.manifest.redistribution, "licenses_md": r.dir.join("LICENSES.md"),
            }))
        }
        "add" => {
            let src = first_positional(rest).context("agf pack add <dir | pack.json | URL> --project DIR")?;
            let project = PathBuf::from(flag(rest, "--project").context("--project DIR")?);
            add(src, &project, has(rest, "--yes"))
        }
        "verify" => match flag(rest, "--project") {
            Some(p) => verify_project(Path::new(p)),
            None => {
                let dir = first_positional(rest).context("agf pack verify (--project DIR | PACK_DIR)")?;
                let p = InstalledPack::open(Path::new(dir))?;
                let (n, b, problems) = p.verify();
                Ok(json!({"pack": p.reference(), "verified": problems.is_empty(), "files": n, "mb": (b as f64 / 1e5).round() / 10.0, "problems": problems}))
            }
        },
        "list" => {
            let mut referenced = Vec::new();
            if let Some(p) = flag(rest, "--project") {
                let pa = ProjectAssets::open(Path::new(p))?.with_context(|| format!("{p} has no {LOCK_FILE}"))?;
                for k in &pa.packs {
                    referenced.push(json!({"pack": k.reference(), "dir": k.dir, "assets": k.manifest.assets.len(), "visibility": k.manifest.visibility, "missing": k.missing}));
                }
                for (k, why) in &pa.pack_problems {
                    referenced.push(json!({"pack": k, "problem": why}));
                }
            }
            let mut available = Vec::new();
            for root in pack_dir_default().into_iter().chain([cache_dir().join("packs")]) {
                let Ok(rd) = std::fs::read_dir(&root) else { continue };
                let mut ds: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("pack.json").is_file()).collect();
                ds.sort();
                for d in ds {
                    match InstalledPack::open(&d) {
                        Ok(k) => available.push(json!({"pack": k.reference(), "dir": d, "assets": k.manifest.assets.len(), "mb": (asset_pack::manifest_bytes(&k.manifest) as f64 / 1e5).round() / 10.0, "visibility": k.manifest.visibility})),
                        Err(e) => available.push(json!({"dir": d, "problem": format!("{e:#}")})),
                    }
                }
            }
            Ok(json!({"referenced": referenced, "available": available}))
        }
        other => bail!("unknown `agf pack {other}` (build, add, verify, list)"),
    }
}

pub fn cli(args: &[String]) -> (Value, i32) {
    let cmd = format!("pack.{}", args.first().map(String::as_str).unwrap_or(""));
    finish(&cmd, run(args))
}

fn finish(cmd: &str, r: Result<Value>) -> (Value, i32) {
    match r {
        Ok(Value::Object(mut m)) => {
            let ok = m.get("verified").and_then(Value::as_bool).unwrap_or(true);
            m.insert("schema_version".into(), json!("agf-tool/0.1"));
            m.insert("command".into(), json!(cmd));
            m.insert("ok".into(), json!(ok));
            (Value::Object(m), if ok { 0 } else { 7 })
        }
        Ok(v) => (v, 0),
        Err(e) => (json!({"schema_version": "agf-tool/0.1", "command": cmd, "ok": false, "errors": [{"code": "PACK_ERROR", "message": format!("{e:#}"), "retryable": false}]}), 2),
    }
}

/// `agf demo <world>`: the example project's packs and imports, then its hero shots.
#[cfg(feature = "graphics")]
pub fn demo(args: &[String]) -> (Value, i32) {
    finish("demo", (|| -> Result<Value> {
        let world = first_positional(args).unwrap_or("rivervale");
        let project = agf_assets::tools_root().join("examples/worlds");
        let world_file = project.join(format!("{world}.world.json"));
        ensure!(world_file.is_file(), "no example world `{world}`");
        let yes = has(args, "--yes");
        let mut steps = Vec::new();
        // 1. Packs the lockfile references: re-add from their recorded source when unavailable.
        if let Some(p) = ProjectAssets::open(&project)? {
            for (k, _) in p.pack_problems.clone() {
                let from = p.lock.packs[&k].from.clone();
                steps.push(json!({"pack": k, "add": add(&from, &project, yes)?}));
            }
            // 2. The project's own imports: reproduce them from the lockfile (plans downloads
            //    unless --yes).
            if !p.missing.is_empty() {
                let mut c = std::process::Command::new(std::env::current_exe()?);
                c.args(["assets", "fetch", "--all", "--project"]).arg(&project);
                if yes {
                    c.arg("--yes");
                }
                let st = c.status()?;
                steps.push(json!({"assets_fetch_exit": st.code()}));
            }
            let v = verify_project(&project)?;
            steps.push(json!({"verify": v["verified"], "packs": v["packs"]}));
        }
        if has(args, "--no-render") {
            return Ok(json!({"world": world, "steps": steps}));
        }
        // 3. Hero shots through the resolution order (installed packs/imports first).
        let out = flag(args, "--out").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join(format!("agf-demo-{world}")));
        let gate = agf_client::scene_gate::run(&[
            "--world".into(),
            world_file.display().to_string(),
            "--only".into(),
            "hero_alley,hero_castle,hero_lakeside".into(),
            "--no-ablation".into(),
            "--profile-frames".into(),
            "30".into(),
            "--out".into(),
            out.display().to_string(),
        ])?;
        Ok(json!({"world": world, "steps": steps, "out": out, "shots": gate["shots"].clone(), "asset_resolution_missing": gate["world"]["diagnostics"].clone()}))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_verifies_and_records_a_pack_then_resolution_sees_it() {
        let tmp = tempfile::tempdir().unwrap();
        // A pack built from a fixture project (CC0 asset), then added to a second project.
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join(".assets/crate_a")).unwrap();
        let gltf = br#"{"asset":{"version":"2.0"}}"#;
        std::fs::write(src.join(".assets/crate_a/crate_a.gltf"), gltf).unwrap();
        let lock = json!({"schema": "rge-project-assets/0.1", "assets": {"crate_a": {
            "role": "prop:crate", "license": "CC0-1.0", "source": "https://example.invalid/c", "imported": "t",
            "input": {"entry": "c.gltf", "files": {}}, "processing": {},
            "library": {"source": "project-import", "source_url": "https://example.invalid/c", "license": "CC0-1.0", "author": "f",
                "gltf": "crate_a.gltf", "tags": ["crate"], "files": {"crate_a.gltf": {"sha256": sha_hex(gltf), "bytes": gltf.len()}}}}}});
        std::fs::write(src.join(LOCK_FILE), lock.to_string()).unwrap();
        let out = tmp.path().join("packs");
        let (r, code) = cli(&["build".into(), src.display().to_string(), "--id".into(), "demo".into(), "--out".into(), out.join("demo.tar").display().to_string()]);
        assert_eq!(code, 0, "{r}");
        assert!(r["archive_bytes"].as_u64().unwrap() > 1024);
        let proj = tmp.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let (r, code) = cli(&["add".into(), r["dir"].as_str().unwrap().into(), "--project".into(), proj.display().to_string()]);
        assert_eq!(code, 0, "{r}");
        assert_eq!(r["pack"], "pack:demo@0.1.0");
        let pa = ProjectAssets::open(&proj).unwrap().unwrap();
        assert_eq!(pa.packs.len(), 1);
        let cat = agf_assets::asset_resolve::Catalog::open(Some(&pa));
        let d = cat.resolve("prop:crate", &agf_assets::asset_resolve::Policy::default(), |_| Ok(()));
        assert!(d.chosen.contains(&"crate_a".to_owned()), "{d:?}");
        let (v, code) = cli(&["verify".into(), "--project".into(), proj.display().to_string()]);
        assert_eq!(code, 0, "{v}");
        // A changed manifest is caught against the recorded hash.
        let pdir = PathBuf::from(pa.packs[0].dir.clone());
        let mut m: Value = serde_json::from_slice(&std::fs::read(pdir.join("pack.json")).unwrap()).unwrap();
        m["description"] = json!("edited");
        std::fs::write(pdir.join("pack.json"), m.to_string()).unwrap();
        let (v, code) = cli(&["verify".into(), "--project".into(), proj.display().to_string()]);
        assert_ne!(code, 0, "{v}");
        assert!(v.to_string().contains("changed since it was added"));
    }
}
