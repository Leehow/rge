//! Which source a binary was built from, so a report made by the wrong build is detectable.
//!
//! The executable's build script (agf-cli/build.rs) bakes `AGF_BUILD_COMMIT`, `AGF_BUILD_TREE` (git tree id of the
//! working tree that was compiled, including uncommitted and untracked files) and `AGF_BUILD_DIRTY`, and `main` calls
//! [`set`]. Libraries put [`json`] into every report they write (gate.json, capture metadata). A binary that never
//! called [`set`] (examples, tests) reports `"unstamped"`.
use serde_json::{Value, json};
use std::sync::OnceLock;

static STAMP: OnceLock<Value> = OnceLock::new();

pub fn set(commit: &str, tree: &str, dirty: &str) {
    let _ = STAMP.set(json!({"commit": commit, "tree": tree, "dirty": dirty == "1" || dirty == "true"}));
}

pub fn json() -> Value {
    STAMP.get().cloned().unwrap_or_else(|| json!("unstamped"))
}
