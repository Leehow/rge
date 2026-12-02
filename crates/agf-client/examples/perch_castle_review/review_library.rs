use agf_assets::model_library::{ModelLibrary, validate_manifest};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
};

pub(super) fn verify(
    path: &Path,
    expected: &str,
    required_model: Option<&str>,
) -> Result<(PathBuf, String)> {
    let path = path.canonicalize().with_context(|| {
        format!(
            "review model library is missing or unreadable: {}",
            path.display()
        )
    })?;
    let manifest_path = path.join("manifest.json");
    let bytes = std::fs::read(&manifest_path)
        .with_context(|| format!("read pinned review manifest {}", manifest_path.display()))?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    ensure!(
        hash == expected,
        "review model library SHA-256 mismatch for {}: expected {expected}, got {hash}",
        manifest_path.display()
    );
    // Check the same manifest bytes that supplied the pinned hash.
    let manifest = serde_json::from_slice(&bytes)
        .with_context(|| format!("parse pinned review manifest {}", manifest_path.display()))?;
    validate_manifest(&manifest, true).with_context(|| {
        format!(
            "validate pinned review manifest {}",
            manifest_path.display()
        )
    })?;
    let library = ModelLibrary::from_parts(path.clone(), manifest);
    if let Some(id) = required_model {
        let entry = library
            .entry(id)
            .with_context(|| format!("pinned review library is missing required model {id}"))?;
        // Fail before the world builder can turn a model load failure into a diagnostic.
        for file in entry.files.keys() {
            library.read(id, file).map_err(|err| {
                let missing = err
                    .chain()
                    .filter_map(|cause| cause.downcast_ref::<io::Error>())
                    .any(|cause| cause.kind() == io::ErrorKind::NotFound);
                let file_path = path.join(id).join(file);
                if missing {
                    err.context(format!(
                        "required review model file is missing: {}",
                        file_path.display()
                    ))
                } else {
                    err.context(format!(
                        "verify required review model file {}",
                        file_path.display()
                    ))
                }
            })?;
        }
    }
    Ok((path, hash))
}
