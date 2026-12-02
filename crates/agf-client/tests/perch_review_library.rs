#![cfg(feature = "review")]

#[path = "../examples/perch_castle_review/review_library.rs"]
mod review_library;

use agf_assets::model_library::MANIFEST_SCHEMA;
use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, io, path::PathBuf};
use tempfile::TempDir;

const MODEL: &str = "review_fixture";
const MESH: &str = "mesh.bin";
const ORIGINAL: &[u8] = b"mesh";
const CHANGED: &[u8] = b"Mesh";

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn fixture() -> Result<(TempDir, PathBuf, String)> {
    let dir = tempfile::tempdir()?;
    let model = dir.path().join(MODEL);
    fs::create_dir(&model)?;
    let gltf = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4,"uri":"mesh.bin"}]}"#;
    fs::write(model.join("model.gltf"), gltf)?;
    let mesh = model.join(MESH);
    fs::write(&mesh, ORIGINAL)?;
    let manifest = serde_json::to_vec(&json!({
        "schema": MANIFEST_SCHEMA,
        "models": {(MODEL): {
            "source": "fixture",
            "source_url": "https://example.invalid/review",
            "license": "CC0-1.0",
            "author": "fixture",
            "gltf": "model.gltf",
            "files": {
                "model.gltf": {"sha256": sha256(gltf), "bytes": gltf.len()},
                (MESH): {"sha256": sha256(ORIGINAL), "bytes": ORIGINAL.len()}
            }
        }}
    }))?;
    fs::write(dir.path().join("manifest.json"), &manifest)?;
    let pin = sha256(&manifest);
    let (_, verified_pin) = review_library::verify(dir.path(), &pin, Some(MODEL))?;
    assert_eq!(verified_pin, pin);
    Ok((dir, mesh, pin))
}

#[test]
fn perch_review_library_missing_mesh_fails_explicitly() -> Result<()> {
    let (dir, mesh, pin) = fixture()?;
    fs::remove_file(mesh)?;
    let error = review_library::verify(dir.path(), &pin, Some(MODEL))
        .expect_err("missing buffer must not pass review preflight");
    let message = format!("{error:#}");
    assert!(
        message.contains("required review model file is missing"),
        "{message}"
    );
    assert!(
        message.contains(&format!("read model {MODEL}/{MESH}")),
        "{message}"
    );
    assert!(
        error.chain().any(|cause| cause
            .downcast_ref::<io::Error>()
            .is_some_and(|err| err.kind() == io::ErrorKind::NotFound)),
        "{message}"
    );
    Ok(())
}

#[test]
fn perch_review_library_mesh_sha256_mismatch_fails_explicitly() -> Result<()> {
    let (dir, mesh, pin) = fixture()?;
    fs::write(mesh, CHANGED)?;
    let error = review_library::verify(dir.path(), &pin, Some(MODEL))
        .expect_err("altered buffer must not pass review preflight");
    let message = format!("{error:#}");
    assert!(
        message.contains(&format!("ASSET_HASH_MISMATCH: model {MODEL}/{MESH}")),
        "{message}"
    );
    assert!(message.contains(&sha256(ORIGINAL)), "{message}");
    assert!(message.contains(&sha256(CHANGED)), "{message}");
    Ok(())
}
