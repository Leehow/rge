//! `agf blender reference-render`: engine export -> Cycles ground truth -> comparison
//! (docs/12 §9.4).
//!
//! Spec (`agf-blender-job/0.1`) with an `engine` block:
//! `{"engine": {"world": W, "camera": C, "size": [w, h], "scene_gate_args": [...]}, "params": {...}}`.
//! Engine paths are relative to the repository root. The steps:
//! 1. `agf scene-gate --world W --only C --calibrate on --blender-export <out>/engine/export ...`
//!    renders the engine frame and writes `scene.glb`, `view.json` and the linear frames;
//! 2. the `reference-render` Blender job path-traces the same view (cached by content);
//! 3. `agf_client::blender_compare` writes the luminance table, difference map and shadow masks.
use crate::blender::{Flags, Host, JobSpec, RunOptions, run_job};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

pub fn run(flags: &Flags, host: Result<Host>) -> Result<Value> {
    let spec_path = flags.spec.clone().context("--spec job.json required")?;
    let raw: Value = serde_json::from_slice(&std::fs::read(&spec_path).with_context(|| format!("read {}", spec_path.display()))?)?;
    let root = agf_assets::tools_root();
    let rel = |p: &str| -> PathBuf {
        let p = PathBuf::from(p);
        if p.is_absolute() { p } else { root.join(p) }
    };
    let e = &raw["engine"];
    let world = e["world"].as_str().context("spec.engine.world")?;
    let camera = e["camera"].as_str().context("spec.engine.camera")?;
    let size: [u32; 2] = serde_json::from_value(e.get("size").cloned().unwrap_or(json!([1280, 720])))?;
    let out = flags.out.clone().unwrap_or_else(|| PathBuf::from("out/blender-reference"));
    let engine_dir = out.join("engine");
    let export_root = engine_dir.join("export");
    let mut args: Vec<String> = vec![
        "--world".into(),
        rel(world).display().to_string(),
        "--only".into(),
        camera.into(),
        "--size".into(),
        format!("{}x{}", size[0], size[1]),
        "--out".into(),
        engine_dir.display().to_string(),
        "--calibrate".into(),
        "on".into(),
        "--blender-export".into(),
        export_root.display().to_string(),
    ];
    for a in e["scene_gate_args"].as_array().into_iter().flatten() {
        let a = a.as_str().context("scene_gate_args: strings")?;
        // Repository-relative file arguments (e.g. a clouds file) resolve like the world path.
        args.push(if a.ends_with(".json") && !a.starts_with("--") { rel(a).display().to_string() } else { a.to_owned() });
    }
    let t0 = std::time::Instant::now();
    let gate = agf_client::scene_gate::run(&args).context("engine side (scene-gate)")?;
    let engine_s = t0.elapsed().as_secs_f64();
    let export = export_root.join(camera);

    let host = host?;
    let mut params = raw.get("params").cloned().unwrap_or(json!({}));
    params["size"] = json!(size);
    let spec = JobSpec {
        job: "reference-render".into(),
        params,
        inputs: [("scene.glb".to_owned(), export.join("scene.glb")), ("view.json".to_owned(), export.join("view.json"))].into_iter().collect(),
        raw: raw.clone(),
    };
    let cycles_dir = out.join("cycles");
    let run = run_job(&host, &spec, &RunOptions { any_version: flags.any_version, out: cycles_dir.clone(), use_cache: !flags.no_cache, gpu_wait: Duration::from_secs(flags.gpu_wait_s), project: flags.project.clone() })?;
    let cmp = agf_client::blender_compare::compare(&export, &cycles_dir, &out.join("compare"), &root)?;
    let shot = gate["shots"].as_array().and_then(|s| s.first()).cloned().unwrap_or(Value::Null);
    let report = json!({
        "job": "reference-render",
        "spec": spec_path.display().to_string(),
        "engine": {
            "dir": engine_dir.display().to_string(),
            "seconds": (engine_s * 10.0).round() / 10.0,
            "adapter": gate["adapter"],
            "render_profile": gate["render_profile"],
            "scene_gate_args": args,
            "lighting": shot["lighting"],
            "auto_exposure": shot["auto_exposure"],
        },
        "cycles": {"dir": cycles_dir.display().to_string(), "runner": run},
        "compare": cmp,
    });
    std::fs::write(out.join("reference-render.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}
