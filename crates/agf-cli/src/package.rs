//! Assemble a relocatable host player using the same project loader and importer.
use agf_assets::{Project, project::read_local};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn target() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}
fn put(base: &Path, name: &str, data: &[u8]) -> Result<()> {
    let file = base.join(name);
    fs::create_dir_all(file.parent().context("package path has no parent")?)?;
    fs::write(file, data)?;
    Ok(())
}
fn client() -> Result<PathBuf> {
    Ok(std::env::var_os("AGF_CLIENT_BIN")
        .map(PathBuf::from)
        .unwrap_or(
            std::env::current_exe()?
                .with_file_name(format!("agf-client{}", std::env::consts::EXE_SUFFIX)),
        ))
}
pub fn assemble(project_path: &Path, requested: &str, out: &Path, edition: &str) -> Result<Value> {
    ensure!(
        matches!(edition, "player" | "developer"),
        "unknown package edition {edition}"
    );
    let target = target();
    ensure!(
        requested == "host" || requested == target,
        "unsupported package target {requested}; available {target}"
    );
    let player = client()?;
    let actual = Command::new(&player)
        .arg("--build-info")
        .output()
        .context("missing player executable")?;
    ensure!(actual.status.success(), "cannot inspect player build");
    let build: Value = serde_json::from_slice(&actual.stdout)?;
    ensure!(
        build["target"] == target && build["version"] == env!("CARGO_PKG_VERSION"),
        "player build target or version mismatch"
    );
    let path = project_path.canonicalize()?;
    let root = path.parent().unwrap();
    let p = Project::load(&path)?;
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    ensure!(
        !out.exists() || (out.is_dir() && out.read_dir()?.next().is_none()),
        "output directory conflict"
    );
    let stage = tempfile::tempdir_in(parent)?;
    let content = stage.path().join("content");
    fs::create_dir(&content)?;
    put(&content, "project.agf.json", &fs::read(&path)?)?;
    for item in p.lock["files"]
        .as_array()
        .context("missing content file list")?
    {
        let name = item["path"].as_str().unwrap();
        let bytes = read_local(root, name)?;
        ensure!(
            item["sha256"] == format!("{:x}", Sha256::digest(&bytes)),
            "package source hash mismatch {name}"
        );
        put(&content, name, &bytes)?;
    }
    let snapshot = root.join("initial-view.json").try_exists()?;
    if snapshot {
        let raw = read_local(root, "initial-view.json")?;
        let envelope = agf_protocol::Envelope::decode(std::str::from_utf8(&raw)?)?;
        ensure!(
            envelope.kind == "view.snapshot",
            "invalid package initial view"
        );
        let mut replica = agf_core::replay::Replica::default();
        replica.apply(envelope)?;
        for mode in [agf_core::Mode::Map, agf_core::Mode::Diorama] {
            agf_client::projection::project(&p, replica.view(), mode, 0.)?;
        }
        put(&content, "initial-view.json", &raw)?;
    }
    let cooked = agf_assets::cook::publish(&content.join("project.agf.json"), None)?;
    ensure!(
        cooked["content_hash"] == p.lock["content_hash"],
        "package content hash mismatch"
    );
    let binary = format!("agf-client{}", std::env::consts::EXE_SUFFIX);
    fs::copy(&player, stage.path().join(&binary))?;
    put(
        stage.path(),
        "licenses/DroidSansFallback-NOTICE.txt",
        include_bytes!("../../../assets/fonts/NOTICE"),
    )?;
    let font: Value =
        serde_json::from_slice(include_bytes!("../../../assets/fonts/manifest.json"))?;
    let license_dir = root.join("LICENSES");
    if license_dir.is_dir() {
        for file in fs::read_dir(&license_dir)? {
            let entry = file?;
            if entry.file_type()?.is_file() {
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("invalid license filename"))?;
                let bytes = read_local(root, &format!("LICENSES/{name}"))?;
                put(stage.path(), &format!("licenses/{name}"), &bytes)?;
            }
        }
    }
    let mut artifacts = vec![
        binary.clone(),
        "content".into(),
        "licenses".into(),
        "package.json".into(),
    ];
    if edition == "developer" {
        let cli = format!("agf{}", std::env::consts::EXE_SUFFIX);
        fs::copy(std::env::current_exe()?, stage.path().join(&cli))?;
        artifacts.push(cli);
        artifacts.push("share/agf".into());
        let kit = stage.path().join("share/agf");
        let src = agf_assets::tools_root().canonicalize()?;
        // Include explicit development resources only. Content caches and source worktrees are not inputs.
        for name in [
            "schemas",
            "examples/content",
            "examples/valid",
            "examples/invalid",
            "examples/tests",
            "examples/archive-room",
            "tests/bench",
            "tests/runtime",
        ] {
            copy_tree(&src, &kit, name)?;
        }
        for name in [
            "README.md",
            "SPEC.md",
            "docs/05-agent-tooling.md",
            "docs/06-implementation.md",
            "docs/09-testing.md",
            "docs/10-test-contracts.md",
            "crates/agf-testkit/runner.py",
            "crates/agf-testkit/baseline.py",
            "crates/agf-testkit/image_compare.py",
            "crates/agf-testkit/requirements.txt",
            "tools/validate_test_specs.py",
            "tools/validate_contract.py",
            "tools/requirements.txt",
            "crates/agf-render/src/scene.wgsl",
            "crates/agf-render/src/abi.wgsl",
            "examples/content-lock.json",
            "examples/happy-path.trace.jsonl",
            "examples/happy-path.sse.txt",
            "examples/hall_backend.py",
        ] {
            put(&kit, name, &read_local(&src, name)?)?;
        }
    }
    let review = p
        .assets
        .iter()
        .filter(|(_, a)| {
            a["provenance"]["license"]
                .as_str()
                .is_some_and(|v| v.starts_with("LicenseRef-"))
        })
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let assets = p
        .assets
        .iter()
        .map(|(id, a)| json!({"asset_id":id,"source":a["source"],"provenance":a["provenance"]}))
        .collect::<Vec<_>>();
    let report = json!({"target":target,"build":build,"player":binary,"player_sha256":format!("sha256:{:x}",Sha256::digest(fs::read(&player)?)),"project":"content/project.agf.json",
        "content_hash":p.lock["content_hash"],"startup":if snapshot{"offline_snapshot"}else{"project_backend"},"assets":assets,"bundled_font":font,"edition":edition,"license_review_required":review,"artifacts":artifacts});
    put(
        stage.path(),
        "package.json",
        &serde_json::to_vec_pretty(&report)?,
    )?;
    if out.exists() {
        fs::remove_dir(out)?;
    }
    fs::rename(stage.path(), out)?;
    Ok(report)
}

fn copy_tree(root: &Path, out: &Path, name: &str) -> Result<()> {
    let dir = root.join(name).canonicalize()?;
    ensure!(
        dir.starts_with(root),
        "developer resource outside source tree"
    );
    for item in fs::read_dir(dir)? {
        let item = item?;
        let ty = item.file_type()?;
        let file = item
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid resource path"))?;
        if file.starts_with('.') || file == "__pycache__" {
            continue;
        }
        let rel = format!("{name}/{file}");
        if ty.is_dir() {
            copy_tree(root, out, &rel)?
        } else if ty.is_file() {
            put(out, &rel, &read_local(root, &rel)?)?;
        }
    }
    Ok(())
}
