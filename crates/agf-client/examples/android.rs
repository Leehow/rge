//! Android NativeActivity host for the same offline and live players.
#![cfg(target_os = "android")]
use agf_client::{Mode, live_hall::LiveHall, snapshot::SnapshotPlayer};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{ffi::CString, fs, io::Read, path::Path};
use winit::platform::android::activity::AndroidApp;

fn run(app: AndroidApp, dir: &Path) -> Result<()> {
    let manager = app.asset_manager();
    let read = |name: &str| -> Result<Vec<u8>> {
        let mut file = manager
            .open(&CString::new(name)?)
            .with_context(|| format!("missing APK asset {name}"))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let root = dir.join("content");
    let entries: std::collections::BTreeMap<String, String> =
        serde_json::from_slice(&read("agf-files.json")?)?;
    for (name, digest) in entries {
        ensure!(
            !name.contains(['\\', ':'])
                && name
                    .split('/')
                    .all(|v| !v.is_empty() && v != ".." && v != "."),
            "invalid content path"
        );
        let dest = root.join(&name);
        if dest.is_file() && format!("{:x}", Sha256::digest(fs::read(&dest)?)) == digest {
            continue;
        }
        let bytes = read(&format!("content/{name}"))?;
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == digest,
            "asset hash mismatch {name}"
        );
        fs::create_dir_all(dest.parent().unwrap())?;
        let tmp = dest.with_extension("agf-part");
        fs::write(&tmp, bytes)?;
        fs::rename(tmp, dest)?;
    }
    let p = agf_assets::Project::load(&root.join("project.agf.json"))?;
    let proof = dir.join("proof");
    fs::create_dir_all(&proof)?;
    let connection = dir.join("agf-mobile-session.json");
    if connection.is_file() {
        let settings: Value = serde_json::from_slice(&fs::read(connection)?)?;
        let player = LiveHall::with_project(
            p,
            Mode::Map,
            settings["url"].as_str().context("missing URL")?,
            settings["token"].as_str().context("missing token")?,
        )?;
        agf_client::android_window(app, player, Mode::Map, proof)
    } else {
        let player = SnapshotPlayer::load(p, Mode::Map, Some(&root.join("initial-view.json")))?;
        agf_client::android_window(app, player, Mode::Map, proof)
    }
}
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let Some(dir) = app.internal_data_path() else {
        return;
    };
    if let Err(e) = run(app, &dir) {
        let _ = fs::write(dir.join("agf-error.txt"), format!("{e:#}"));
    }
}
