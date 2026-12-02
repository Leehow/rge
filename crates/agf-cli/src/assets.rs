//! `agf assets ...`: role-based asset discovery and import for agents (ADR-023, docs/05 §assets).
//!
//! - `agf assets search [QUERY...] [--project DIR] [--source scanned|generated|procedural]`:
//!   installed candidates (the project's imports, bundled scans, generated models, engine
//!   generators) matching every term against id, name, roles and tags; `tree:` lists every tree
//!   role. Rows: id, source, library, roles, tags, licence, author, source, bytes, LOD triangles,
//!   installed. The engine lists no third-party sources.
//! - `agf assets roles [ROLE]`: the role vocabulary and requirements (`assets/roles`).
//! - `agf assets resolve --world FILE`: dry resolution of every role the world uses, with the
//!   policy in force, chosen source and the `missing:` advice; no geometry is built.
//! - `agf assets search QUERY --kind texture|model|hdri [--project DIR | --from a,b]`
//!   (or `--live`), and `agf assets search --batch FILE`: delegate acquisition searches.
//! - `agf assets fetch SOURCE:ID --project DIR` (or `fetch --batch FILE`), and
//!   `agf assets pack-sets ...`: delegate acquisition without an engine network client.
//! - `agf assets lint-masks --input FILE`: check baked weather mask triangle density.
//!   These commands require a compatible external asset-import tool (`AGF_ASSET_IMPORT_BIN`
//!   or a binary next to `agf`).
//! - `agf assets import ...` / `agf assets fetch --all --project DIR` also support
//!   the legacy fallback, `cargo run --release` of the bundled import tool.
use agf_assets::{
    asset_resolve::{Catalog, Policy, Source, search_row},
    asset_roles,
    project_assets::ProjectAssets,
    world::WorldDesc,
};
use agf_wb_scatter::ScatterSource;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn positional(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--json" {
            i += 1;
        } else if args[i].starts_with("--") {
            i += 2;
        } else {
            out.push(args[i].clone());
            i += 1;
        }
    }
    out
}

/// Roles a world uses: (context, role).
pub fn world_roles(desc: &WorldDesc) -> Vec<(String, String)> {
    let preset = |id: &str| desc.trees.as_ref().and_then(|t| t.species.get(id)).and_then(|v| v["preset"].as_str()).unwrap_or(id).to_owned();
    let mut out = Vec::new();
    for p in &desc.patches {
        for (slot, id) in &p.trees {
            out.push((format!("patch tree slot `{slot}` species `{id}`"), format!("tree:{}", preset(id))));
        }
    }
    for r in &desc.scatter {
        match &r.source {
            Some(ScatterSource::Generator { generator, params }) if generator == "tree" => {
                let id = params.get("species").and_then(Value::as_str).unwrap_or("pine");
                let id = if id == "conifer" { "pine" } else { id };
                out.push((format!("scatter `{}` species `{id}`", r.id), format!("tree:{}", preset(id))));
            }
            Some(ScatterSource::Generator { generator, params }) if generator == "grass" => {
                out.push((format!("scatter `{}`", r.id), format!("ground:{}", params.get("species").and_then(Value::as_str).unwrap_or("meadow"))));
            }
            Some(_) => {}
            None => {
                for t in &r.tags {
                    out.push((format!("scatter `{}` tag `{t}`", r.id), format!("prop:{t}")));
                }
            }
        }
    }
    out
}

fn import_tool(require_external: bool) -> Result<std::process::Command> {
    if let Some(p) = std::env::var_os("AGF_ASSET_IMPORT_BIN") {
        return Ok(std::process::Command::new(p));
    }
    let side = std::env::current_exe()?.with_file_name(format!("asset-import{}", std::env::consts::EXE_SUFFIX));
    if side.is_file() {
        return Ok(std::process::Command::new(side));
    }
    if require_external {
        bail!("compatible external asset-import tool not found: set AGF_ASSET_IMPORT_BIN or install it next to agf");
    }
    let manifest = agf_assets::tools_root().join("tools/asset-import/Cargo.toml");
    if !manifest.is_file() {
        bail!("asset-import tool not found: set AGF_ASSET_IMPORT_BIN or build tools/asset-import");
    }
    let mut c = std::process::Command::new("cargo");
    c.args(["run", "--quiet", "--release", "--manifest-path"]).arg(manifest).arg("--");
    Ok(c)
}

fn delegate(sub: &str, rest: &[String], require_external: bool) -> Result<Value> {
    let mut command = import_tool(require_external)?;
    let status = command
        .arg(sub)
        .args(rest.iter().filter(|a| a.as_str() != "--json" && !(sub == "search" && a.as_str() == "--live")))
        .status()
        .with_context(|| format!("launch asset-import from {:?} for assets {sub}", command.get_program()))?;
    std::process::exit(status.code().unwrap_or(8));
}

fn run(args: &[String]) -> Result<Value> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    let project = flag(rest, "--project").map(PathBuf::from);
    match sub {
        "search" if rest.iter().any(|a| matches!(a.as_str(), "--kind" | "--live" | "--from" | "--batch")) => {
            delegate(sub, rest, true)
        }
        "search" => {
            let p = project.as_deref().map(ProjectAssets::open).transpose()?.flatten();
            let cat = Catalog::open(p.as_ref());
            let source = flag(rest, "--source").map(Source::parse).transpose()?;
            let q = positional(rest).join(" ");
            let rows: Vec<Value> = cat.search(&q, source).into_iter().map(search_row).collect();
            Ok(json!({"query": q, "project": project, "count": rows.len(), "results": rows, "notes": cat.notes}))
        }
        "roles" => {
            let t = asset_roles::table();
            match positional(rest).first() {
                Some(role) => Ok(json!({"role": role, "requirements": asset_roles::requirements(role)?, "needs": asset_roles::needs(role, &[])})),
                None => Ok(json!({"schema": asset_roles::ROLES_SCHEMA, "note": t.note, "kinds": t.kinds})),
            }
        }
        "resolve" => {
            let world = PathBuf::from(flag(rest, "--world").context("--world FILE")?);
            let desc = agf_assets::world::load_world(&world)?;
            let dir = world.parent().unwrap_or(Path::new("."));
            let resolved = Policy::for_world_desc(dir, &desc)?;
            let policy = resolved.policy;
            let from = resolved.source;
            let policy_files = resolved.files;
            let p = ProjectAssets::open(dir)?;
            let cat = Catalog::open(p.as_ref());
            let mut decisions = Vec::new();
            let mut missing: Vec<String> = Vec::new();
            for (ctx, role) in world_roles(&desc) {
                let tree = role.starts_with("tree:");
                let d = cat.resolve(&role, &policy, |c| {
                    let ok = match c.source {
                        Source::Procedural => (c.library == "engine:tree_growth") == tree,
                        Source::Scanned => !tree || !c.lod_triangles.is_empty() && (c.library.starts_with("project:") || c.library.starts_with("pack:")),
                        Source::Generated => !tree,
                    };
                    if ok { Ok(()) } else { bail!("cannot fill a {} role", if tree { "tree" } else { "scatter" }) }
                });
                if let Some(m) = &d.missing
                    && !missing.contains(m)
                {
                    missing.push(m.clone());
                }
                let mut v = serde_json::to_value(&d)?;
                v["context"] = json!(ctx);
                decisions.push(v);
            }
            Ok(json!({"world": world, "policy": from, "policy_files": policy_files, "acquire": policy.acquire_order(), "project_assets": p.as_ref().map(|p| p.lock.assets.len()), "decisions": decisions, "missing": missing, "note": "dry run: availability is checked from manifests; files are verified when the world is built"}))
        }
        "fetch" if rest.iter().any(|a| a == "--batch")
            || (!rest.iter().any(|a| a == "--all") && !positional(rest).is_empty()) =>
        {
            delegate(sub, rest, true)
        }
        "lint-masks" => {
            let input_arg = flag(rest, "--input").map(str::to_owned).or_else(|| positional(rest).into_iter().next()).context("--input FILE (glTF/GLB) is required")?;
            let path = PathBuf::from(&input_arg);
            let root = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
            let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            let height_ref: f32 = flag(rest, "--height-ref").map(|v| v.parse()).transpose().context("--height-ref must be a float in metres")?.unwrap_or(2.5);
            anyhow::ensure!(height_ref.is_finite() && height_ref > 0.0, "--height-ref must be finite and positive");
            let mut mesh = agf_assets::model::load_with(
                &bytes,
                &agf_assets::model::LoadOptions { weather_masks: Some(height_ref), ..Default::default() },
                |rel| agf_assets::project::read_local(&root, rel),
            )
            .with_context(|| format!("import {}", path.display()))?;
            let mut sampled_parts = 0usize;
            if let Some(img_path) = flag(rest, "--mask-image") {
                let img = agf_assets::model::image(&std::fs::read(img_path).with_context(|| format!("read {img_path}"))?)?;
                sampled_parts = agf_assets::weather_masks::sample_mask_image(&mut mesh, &img, height_ref);
            }
            let results = agf_assets::weather_masks::lint_strict(&mesh)?;
            anyhow::ensure!(!results.is_empty(), "NO_WEATHER_MASKS: {} has no masked parts (missing COLOR_0 and no --mask-image)", path.display());
            Ok(json!({
                "input": path,
                "max_edge_m_limit": agf_assets::weather_masks::MAX_EDGE_M,
                "sampled_from_image_parts": sampled_parts,
                "parts": results,
                "pass": true,
            }))
        }
        "pack-sets" => delegate(sub, rest, true),
        "import" | "fetch" => delegate(sub, rest, false),
        other => bail!("unknown `agf assets {other}` (search, roles, resolve, lint-masks, import, fetch, pack-sets)"),
    }
}

/// Entry point: returns (report, exit code).
pub fn cli(args: &[String]) -> (Value, i32) {
    let cmd = format!("assets.{}", args.first().map(String::as_str).unwrap_or(""));
    match run(args) {
        Ok(Value::Object(mut m)) => {
            m.insert("schema_version".into(), json!("agf-tool/0.1"));
            m.insert("command".into(), json!(cmd));
            m.insert("ok".into(), json!(true));
            (Value::Object(m), 0)
        }
        Ok(v) => (v, 0),
        Err(e) => (json!({"schema_version": "agf-tool/0.1", "command": cmd, "ok": false, "errors": [{"code": "ASSETS_ERROR", "message": format!("{e:#}"), "retryable": false}]}), 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_lists_installed_roles_and_rejects_unknown_subcommands() {
        let (r, code) = cli(&["search".into(), "tree:".into()]);
        assert_eq!(code, 0, "{r}");
        let rows = r["results"].as_array().unwrap();
        assert!(rows.iter().any(|x| x["id"] == "oak" && x["source"] == "procedural"), "{r}");
        assert!(rows.iter().all(|x| x["roles"].as_array().unwrap().iter().any(|t| t.as_str().unwrap().starts_with("tree:"))));
        let (r, code) = cli(&["search".into(), "barrel".into(), "--source".into(), "procedural".into()]);
        assert_eq!(code, 0);
        assert!(r["results"].as_array().unwrap().iter().all(|x| x["source"] == "procedural"));
        let (r, code) = cli(&["roles".into(), "tree:pine".into()]);
        assert_eq!(code, 0);
        assert!(r["needs"].as_str().unwrap().contains("≤60000 tris LOD0"));
        assert_eq!(cli(&["buy".into()]).1, 2);
    }

    #[test]
    fn resolve_reports_every_world_role_with_missing_advice() {
        let world = agf_assets::tools_root().join("examples/worlds/rivervale.world.json");
        let tmp = tempfile::tempdir().unwrap();
        // Copy the world alone (no project lockfile or policy next to it): default policy.
        let w = tmp.path().join("rivervale.world.json");
        std::fs::copy(&world, &w).unwrap();
        let (r, code) = cli(&["resolve".into(), "--world".into(), w.display().to_string()]);
        assert_eq!(code, 0, "{r}");
        assert_eq!(r["policy"], "default");
        assert_eq!(r["acquire"]["then"], "procedural");
        let ds = r["decisions"].as_array().unwrap();
        assert!(ds.iter().any(|d| d["role"] == "tree:oak" && d["source"] == "procedural"));
        assert!(ds.iter().any(|d| d["role"] == "prop:barrel" && d["source"] == "scanned"));
        let missing = r["missing"].as_array().unwrap();
        assert!(missing.iter().any(|m| m.as_str().unwrap().starts_with("missing: tree:oak; needs")), "{missing:?}");
        assert!(missing.iter().any(|m| m.as_str().unwrap().starts_with("missing: prop:hay; needs")));
    }

    #[test]
    fn resolve_merges_parent_and_child_policy_for_castle_dragon() {
        let world = agf_assets::tools_root().join("examples/worlds/castle-dragon.world.json");
        let (r, code) = cli(&["resolve".into(), "--world".into(), world.display().to_string()]);
        assert_eq!(code, 0, "{r}");
        let policy = r["policy"].as_str().unwrap();
        assert!(
            policy.contains("rivervale.asset-policy.json")
                && policy.contains(" -> ")
                && policy.ends_with("castle-dragon.asset-policy.json"),
            "castle-dragon should merge rivervale -> castle-dragon policies: {r}"
        );
        let files = r["policy_files"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{r}");
        assert!(files[0].as_str().unwrap().ends_with("rivervale.asset-policy.json"), "{r}");
        assert!(files[1].as_str().unwrap().ends_with("castle-dragon.asset-policy.json"), "{r}");
        let oaks: Vec<&Value> = r["decisions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["role"] == "tree:oak")
            .collect();
        assert!(!oaks.is_empty(), "{r}");
        for d in oaks {
            assert_eq!(d["source"], "procedural", "{d}");
            assert_eq!(d["chosen"], json!(["oak"]), "{d}");
            assert_eq!(d["order"], json!(["procedural"]), "{d}");
        }
    }

    #[test]
    fn s01_resolve_reports_policy_chain_and_inherited_or_cleared_acquisition() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let write = |name: &str, data: Value| std::fs::write(dir.join(name), data.to_string());
        write("parent.world.json", json!({
            "schema": "agf-world/0.1", "id": "parent",
            "terrain": {"size_m": 256, "resolution": 65, "seed": 1}
        }))?;
        write("child.world.json", json!({"extends": "parent.world.json", "id": "child"}))?;
        write("parent.asset-policy.json", json!({
            "schema": "rge-asset-policy/0.1", "cc0_sources": ["source_a", "source_b"],
            "generators": ["parent_generator"]
        }))?;
        let args = ["resolve".into(), "--world".into(), dir.join("child.world.json").display().to_string()];
        for (child, sources, generators) in [
            (json!({"generators": ["child_generator"]}), json!(["source_a", "source_b"]), json!(["child_generator"])),
            (json!({"cc0_sources": []}), json!([]), json!(["parent_generator"])),
            (json!({"generators": []}), json!(["source_a", "source_b"]), json!([])),
        ] {
            let mut child = child;
            child["schema"] = json!("rge-asset-policy/0.1");
            write("child.asset-policy.json", child)?;
            let (r, code) = cli(&args);
            assert_eq!(code, 0, "{r}");
            let files = r["policy_files"].as_array().unwrap();
            assert_eq!(files.len(), 2, "{r}");
            assert!(files[0].as_str().unwrap().ends_with("parent.asset-policy.json"), "{r}");
            assert!(files[1].as_str().unwrap().ends_with("child.asset-policy.json"), "{r}");
            assert_eq!(r["acquire"]["cc0_sources"], sources);
            assert_eq!(r["acquire"]["generators"], generators);
            assert_eq!(r["acquire"]["then"], "procedural");
        }
        Ok(())
    }

    #[test]
    fn resolve_inherits_parent_policy_without_dedicated_child_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(
            dir.join("parent.world.json"),
            json!({
                "schema": "agf-world/0.1",
                "id": "parent",
                "terrain": {"size_m": 256, "resolution": 65, "seed": 1},
                "scatter": [{
                    "id": "barrels",
                    "tags": ["barrel"],
                    "density_per_ha": 4.0
                }]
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
            dir.join("parent.asset-policy.json"),
            json!({
                "schema": "rge-asset-policy/0.1",
                "allow_licenses": ["CC0-1.0"],
                "roles": {
                    "prop:barrel": {"order": ["procedural"]}
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(!dir.join("child.asset-policy.json").exists());

        let (r, code) = cli(&["resolve".into(), "--world".into(), dir.join("child.world.json").display().to_string()]);
        assert_eq!(code, 0, "{r}");
        assert!(
            r["policy"].as_str().unwrap().ends_with("parent.asset-policy.json"),
            "child without dedicated policy should inherit parent.asset-policy.json: {r}"
        );
        let files = r["policy_files"].as_array().unwrap();
        assert_eq!(files.len(), 1, "{r}");
        assert!(files[0].as_str().unwrap().ends_with("parent.asset-policy.json"), "{r}");
        let ds = r["decisions"].as_array().unwrap();
        assert!(
            ds.iter().any(|d| d["role"] == "prop:barrel" && d["source"] == "procedural" && d["order"] == json!(["procedural"])),
            "inherited parent rule should govern child resolution: {r}"
        );
    }

    #[test]
    fn lint_masks_checks_dense_and_coarse_gltf_files() {
        let tmp = tempfile::tempdir().unwrap();
        let write_tri = |name: &str, size: f32| -> PathBuf {
            let mut bin = Vec::new();
            for p in [[0.0f32, 0.0, 0.0], [size, 0.0, 0.0], [0.0, size, 0.0]] {
                for c in p {
                    bin.extend_from_slice(&c.to_le_bytes());
                }
            }
            for c in [[0.5f32, 0.2, 1.0, 0.0]; 3] {
                for v in c {
                    bin.extend_from_slice(&v.to_le_bytes());
                }
            }
            let bin_name = format!("{name}.bin");
            std::fs::write(tmp.path().join(&bin_name), &bin).unwrap();
            let gltf = json!({
                "asset": {"version": "2.0"},
                "buffers": [{"uri": bin_name, "byteLength": bin.len()}],
                "bufferViews": [
                    {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                    {"buffer": 0, "byteOffset": 36, "byteLength": 48}
                ],
                "accessors": [
                    {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [size, size, 0]},
                    {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC4"}
                ],
                "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "COLOR_0": 1}}]}],
                "nodes": [{"mesh": 0}],
                "scenes": [{"nodes": [0]}]
            });
            let p = tmp.path().join(format!("{name}.gltf"));
            std::fs::write(&p, gltf.to_string()).unwrap();
            p
        };
        let dense = write_tri("dense", 0.5);
        let (r, code) = cli(&["lint-masks".into(), "--input".into(), dense.display().to_string()]);
        assert_eq!(code, 0, "{r}");
        assert_eq!(r["pass"], true);
        let coarse = write_tri("coarse", 1.0);
        let (r, code) = cli(&["lint-masks".into(), "--input".into(), coarse.display().to_string()]);
        assert_eq!(code, 2, "{r}");
        assert!(r["errors"][0]["message"].as_str().unwrap().contains("WEATHER_MASK_DENSITY_LINT_FAILED"), "{r}");
    }
}
