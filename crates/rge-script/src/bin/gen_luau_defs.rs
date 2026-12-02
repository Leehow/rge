//! Emit or check `scripts/types/rge.d.luau` and `scripts/types/rge_gen.d.luau` from Rust declarations.
//!
//! Usage:
//! - `cargo run -p rge-script --bin gen_luau_defs` (writes `rge.d.luau` and `rge_gen.d.luau`)
//! - `cargo run -p rge-script --bin gen_luau_defs -- --check` (exits non-zero if either is out of date)
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

fn sync_def(path: &Path, generated: &str, source_hint: &str, check_only: bool) -> Result<()> {
    if check_only {
        let existing = std::fs::read_to_string(path)
            .with_context(|| format!("read {}", path.display()))?;
        if existing != generated {
            bail!(
                "{} is out of date with {source_hint}; run `cargo run -p rge-script --bin gen_luau_defs`",
                path.display()
            );
        }
        println!("ok: {} is up to date ({} bytes)", path.display(), generated.len());
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, generated).with_context(|| format!("write {}", path.display()))?;
    println!("wrote {} ({} bytes)", path.display(), generated.len());
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check_only = args.iter().any(|a| a == "--check");
    let explicit_out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let rge_defs = rge_script::generate_luau_defs();
    if let Some(out_path) = explicit_out {
        return sync_def(
            &out_path,
            &rge_defs,
            "crates/rge-script/src/api_schema.rs",
            check_only,
        );
    }

    let types_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/types");
    sync_def(
        &types_dir.join("rge.d.luau"),
        &rge_defs,
        "crates/rge-script/src/api_schema.rs",
        check_only,
    )?;
    sync_def(
        &types_dir.join("rge_gen.d.luau"),
        &rge_script::generate_gen_luau_defs(),
        "crates/rge-script/src/gen_host.rs",
        check_only,
    )?;
    Ok(())
}
