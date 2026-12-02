// Bakes the source identity into `agf` (see agf_core::build_stamp). A remote lane that has no .git passes the values
// through the environment (lpc-run.sh computes them on the Mac); a local build asks git.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let o = Command::new("git").args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

fn main() {
    for v in ["AGF_BUILD_COMMIT", "AGF_BUILD_TREE", "AGF_BUILD_DIRTY"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    // Local builds: rerun when HEAD or the index moves (worktrees keep them under the common git dir).
    if let Some(d) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={d}/HEAD");
        println!("cargo:rerun-if-changed={d}/index");
    }
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let commit = env("AGF_BUILD_COMMIT").or_else(|| git(&["rev-parse", "HEAD"])).unwrap_or_else(|| "unknown".into());
    let dirty = env("AGF_BUILD_DIRTY")
        .or_else(|| git(&["status", "--porcelain"]).map(|s| if s.is_empty() { "0" } else { "1" }.into()))
        .unwrap_or_else(|| "unknown".into());
    let tree = env("AGF_BUILD_TREE").unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=AGF_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=AGF_BUILD_TREE={tree}");
    println!("cargo:rustc-env=AGF_BUILD_DIRTY={dirty}");
}
