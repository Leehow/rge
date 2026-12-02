//! Offscreen GPU replay capture sheet for `tactical-ui`.
//! Usage: `cargo run --release -p agf-client --example tactical_ui_sheet -- --out <dir>`
use anyhow::{Context, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    agf_assets::use_source_checkout(env!("CARGO_MANIFEST_DIR"));
    let mut out = PathBuf::from("runs/tactical-ui");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => {
                out = PathBuf::from(args.next().context("--out requires a directory path")?);
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }
    let report = agf_client::ui::tactical::capture_sheet::run(&out)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
