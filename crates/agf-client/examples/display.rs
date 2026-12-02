use anyhow::{Result, ensure};
use std::path::PathBuf;

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    ensure!(
        args.len() == 3,
        "usage: agf-display-probe PROJECT SNAPSHOT OUTPUT_DIRECTORY"
    );
    agf_client::window_test::display_lifecycle(&args[0], &args[1], &args[2])
}
