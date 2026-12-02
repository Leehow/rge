//! `agf --check-args <command...>` (or `AGF_CHECK_ARGS=1 agf <command...>`): validate a command line before it is
//! queued on a shared machine, without creating a GPU device or building a world. A lane runs this right after the
//! build so a mistyped option or a missing file fails in seconds instead of after hours in the GPU queue.
//! - scene-gate: full option parse (same parser as the real run), world/cameras files exist, `--only` and
//!   `--profile-cams` name cameras of that world;
//! - capture: full cinematic option parse (including repeatable `--segment NAME=CAMERA@START_S`) and world/camera/path
//!   existence when invoked for world capture, or legacy service option checks when `--project`/`--snapshot` is given;
//! - asset.preview / other service commands: option names are known to the service, required ones given;
//! - every command: each argument that is one word with spaces and starts with `--` is rejected (several options
//!   joined into one word by a shell), and each value of a path-like option must exist.
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::Path;

/// Options whose value is an input path that must exist (outputs are not checked).
const INPUT_PATH_OPTS: &[&str] = &[
    "--world", "--cameras", "--project", "--snapshot", "--spec", "--input", "--replay", "--bench", "--record-in",
    "--routine", "--play", "--source", "--ui", "--theme", "--recipe", "--script", "--budget",
];

pub fn run(args: &[String]) -> Result<Value> {
    let Some((cmd, rest)) = args.split_first() else { bail!("--check-args needs a command") };
    for a in args {
        if a.starts_with("--") && a.trim().contains(" --") {
            bail!("argument `{a}` holds several options in one word (shell quoting?); pass them as separate words");
        }
    }
    let mut it = rest.iter().peekable();
    while let Some(a) = it.next() {
        if INPUT_PATH_OPTS.contains(&a.as_str())
            && let Some(v) = it.peek()
            && !v.starts_with("--")
        {
            // `--bench walk` / `--replay acceptance` may name a built-in; only check values that look like paths.
            let looks_like_path =
                v.contains('/') || v.contains('\\') || v.ends_with(".json") || v.ends_with(".luau");
            if looks_like_path && !Path::new(v.as_str()).exists() {
                bail!("{a} {v}: file not found (relative to {})", std::env::current_dir()?.display());
            }
        }
    }
    let detail = match cmd.as_str() {
        #[cfg(feature = "graphics")]
        "bench" if rest.iter().any(|a| a == "--scene" || a == "--list-scenes") => {
            agf_client::perf_bench::check_args(rest)?
        }
        #[cfg(feature = "graphics")]
        "scene-gate" => agf_client::scene_gate::check_args(rest)?,
        #[cfg(feature = "graphics")]
        "capture" if !rest.iter().any(|a| matches!(a.as_str(), "--project" | "--snapshot")) => {
            agf_client::cinematic::check_args(rest)?
        }
        "capture" | "asset.preview" => {
            let (report, code) = crate::service::check(args);
            if code != 0 {
                bail!("{report}");
            }
            report
        }
        "asset-lint" => crate::asset_lint::check_args(rest)?,
        _ => json!({"ok": true, "command": cmd, "note": "generic checks only (joined options, input paths)"}),
    };
    Ok(json!({"check_args": "ok", "detail": detail}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_s(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[cfg(feature = "graphics")]
    #[test]
    fn capture_check_args_accepts_repeatable_segments_and_rejects_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let world_path = dir.path().join("tiny.world.json");
        let body = json!({
            "schema": "agf-world/0.1",
            "id": "tiny-capture-cli-check",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 7,
                "base_height_m": 10,
                "noise": [],
                "water_level_m": 2
            },
            "cameras": [
                {"name": "cam1", "eye": [0, 12, 20], "target": [0, 10, 0], "fov_deg": 50},
                {"name": "cam2", "eye": [20, 14, 20], "target": [0, 10, 0], "fov_deg": 45}
            ]
        });
        std::fs::write(&world_path, serde_json::to_vec(&body).unwrap()).unwrap();
        let w = world_path.display().to_string();

        let ok = run(&to_s(&[
            "capture",
            "--world", &w,
            "--segment", "a=cam1@0",
            "--segment", "b=cam2@8",
            "--frames", "24",
            "--fps", "24",
            "--mp4", "off",
        ]))
        .expect("repeatable --segment should pass --check-args");
        assert_eq!(ok["check_args"], "ok");
        assert_eq!(ok["detail"]["segments"].as_array().unwrap().len(), 2);

        let bad_syntax = run(&to_s(&["capture", "--world", &w, "--segment", "not_a_segment"]));
        assert!(bad_syntax.is_err(), "malformed --segment must fail");

        let bad_cam = run(&to_s(&["capture", "--world", &w, "--segment", "a=missing_cam@0"]));
        assert!(bad_cam.is_err(), "unknown segment camera must fail");
    }

    #[test]
    fn capture_check_args_preserves_legacy_service_mode() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let snap = dir.path().join("snap.json");
        std::fs::write(&snap, b"{}").unwrap();
        let out = dir.path().join("out.png");

        let ok = run(&to_s(&[
            "capture",
            "--project", &proj.display().to_string(),
            "--snapshot", &snap.display().to_string(),
            "--profile", "3d",
            "--camera", "main",
            "--out", &out.display().to_string(),
        ]))
        .expect("legacy service capture --project/--snapshot should still pass");
        assert_eq!(ok["check_args"], "ok");
    }

    #[test]
    fn asset_lint_check_args_accepts_valid_and_rejects_bad_tier_or_missing_target() {
        let ok = run(&to_s(&["asset-lint", "--all-worlds", "--tier", "T1"]))
            .expect("asset-lint --all-worlds --tier T1 should pass --check-args");
        assert_eq!(ok["check_args"], "ok");
        assert_eq!(ok["detail"]["tier"], "T1");
        assert!(ok["detail"]["worlds"].as_u64().unwrap() > 0);

        assert!(run(&to_s(&["asset-lint"])).is_err());
        assert!(run(&to_s(&["asset-lint", "--all-worlds", "--tier", "T9"])).is_err());
        assert!(run(&to_s(&["asset-lint", "--world", "does-not-exist.world.json"])).is_err());
    }
}
