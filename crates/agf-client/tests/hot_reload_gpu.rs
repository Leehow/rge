//! GPU acceptance test suite for ARCH-M1 (shader hot reload, material uniform hot edit,
//! 10 consecutive resident captures without restart, and pixel-exact parity with cold restart).
//!
//! Marked `#[ignore]` so `--no-gpu` CPU test runs never touch the GPU. Run on leehowpc:
//!   cargo test -p agf-client --release --features shader-hot --test hot_reload_gpu -- --ignored --nocapture
//!
//! Set `AGF_HOT_RELOAD_EVIDENCE_DIR=<dir>` to retain rendered PNGs and `acceptance.json`.
use agf_client::resident_session::ResidentSession;
use anyhow::{Context, Result};
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

fn copy_shader_src(dst: &std::path::Path) -> Result<()> {
    let src = agf_assets::tools_root().join("crates/agf-render/src");
    std::fs::create_dir_all(dst)?;
    for &file in agf_render::shader_hot::ALL_SHADER_FILES {
        let p = src.join(file);
        if p.is_file() {
            std::fs::copy(&p, dst.join(file))?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "GPU acceptance suite: run with --features shader-hot on a GPU host"]
fn arch_m1_gpu_acceptance_shader_hot_material_hot_ten_captures_and_parity() -> Result<()> {
    assert!(
        agf_render::Renderer::shader_hot_enabled(),
        "run with --features shader-hot"
    );
    let tmp = tempfile::tempdir()?;
    let out_dir: PathBuf = match std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR") {
        Ok(d) if !d.trim().is_empty() => {
            let raw = PathBuf::from(d.trim());
            let p = if raw.is_absolute() {
                raw
            } else {
                agf_assets::tools_root().join(raw)
            };
            std::fs::create_dir_all(&p)
                .with_context(|| format!("create evidence dir {}", p.display()))?;
            p
        }
        _ => tmp.path().to_path_buf(),
    };
    let shader_dir = tmp.path().join("shaders");
    copy_shader_src(&shader_dir)?;

    // Self-contained deterministic world with procedural scatter meshes (for material uniform hot edits).
    let world_path = tmp.path().join("accept.world.json");
    let world_json = json!({
        "schema": "agf-world/0.1",
        "id": "arch-m1-accept",
        "terrain": {
            "size_m": 256,
            "resolution": 65,
            "seed": 42,
            "base_height_m": 12,
            "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 14, "octaves": 3}],
            "water_level_m": 4
        },
        "scatter": [
            {
                "id": "accept-pines",
                "source": {"generator": "tree", "params": {"species": "pine"}},
                "density_per_ha": 55,
                "region_m": [-28, -18, 28, 22],
                "constraints": {"min_distance_m": 5}
            }
        ],
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "water": {"reflection_strength": 0.8},
        "cameras": [
            {"name": "cam0", "eye": [0, null, 38], "target": [0, 14, 0], "fov_deg": 50},
            {"name": "cam1", "eye": [26, null, 28], "target": [0, 14, 0], "fov_deg": 48}
        ]
    });
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    // 1. Cold session baseline capture (for pixel-exact parity with resident shot 0).
    let cold_base_out = out_dir.join("01_cold_baseline.png");
    let mut cold = ResidentSession::new();
    cold.dispatch(
        "load_world",
        &json!({"path": world_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cold_cap = cold.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": cold_base_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cold_cap["gpu_ticket_held"], false);
    let cold_hash = cold_cap["pixel_sha256"].as_str().unwrap().to_owned();
    cold.release_gpu();
    drop(cold);

    // 2. Resident session: 10 consecutive captures without restart + baseline parity check on shot 0.
    let mut res = ResidentSession::new();
    res.dispatch(
        "load_world",
        &json!({
            "path": world_path.to_str().unwrap(),
            "samples": 1,
            "shader_dir": shader_dir.to_str().unwrap()
        }),
    )?;
    let mut ten_shot_ms = Vec::with_capacity(10);
    let mut ten_shot_hashes = Vec::with_capacity(10);
    for i in 0..10 {
        let cam = if i % 2 == 0 { "cam0" } else { "cam1" };
        let out = out_dir.join(format!("02_resident_shot_{i:02}_{cam}.png"));
        let t_shot = Instant::now();
        let cap = res.dispatch(
            "capture",
            &json!({
                "camera": cam,
                "out": out.to_str().unwrap(),
                "size": [640, 360],
                "samples": 1,
                "warmup": 0
            }),
        )?;
        let shot_ms = t_shot.elapsed().as_secs_f64() * 1000.0;
        ten_shot_ms.push((shot_ms * 10.0).round() / 10.0);
        assert_eq!(cap["ok"], true);
        assert_eq!(cap["gpu_ticket_held"], false, "idle session must not hold GPU ticket after shot {i}");
        assert!(out.is_file());
        let h = cap["pixel_sha256"].as_str().unwrap().to_owned();
        if i == 0 {
            assert!(
                cold_cap["pack_reload"].is_null() && cap["pack_reload"].is_null(),
                "unchanged packs must not reload before initial parity: cold={}, resident={}",
                cold_cap["pack_reload"],
                cap["pack_reload"],
            );
            assert_eq!(
                h, cold_hash,
                "resident capture 0 must be pixel-identical to cold restart on same compiler"
            );
        }
        ten_shot_hashes.push(h);
    }
    // Same camera across repeated shots in the resident session stays deterministic.
    assert_eq!(ten_shot_hashes[0], ten_shot_hashes[2]);
    assert_eq!(ten_shot_hashes[1], ten_shot_hashes[3]);
    eprintln!("ARCH-M1 10 consecutive captures without restart (ms): {ten_shot_ms:?}");

    // 3. Hot world-uniform edit (sky.sun_elevation_deg -> 15 deg) -> capture < 1 s + cold parity.
    let t_uni = Instant::now();
    let set_uni = res.dispatch(
        "set",
        &json!({"path": "sky.sun_elevation_deg", "value": 15.0}),
    )?;
    assert_eq!(set_uni["tier"], "uniform_only");
    assert_eq!(set_uni["gpu_ticket_held"], false);
    let out_uni = out_dir.join("03_hot_uniform_edit.png");
    let cap_uni = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_uni.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    let uni_s = t_uni.elapsed().as_secs_f64();
    let hot_uni_hash = cap_uni["pixel_sha256"].as_str().unwrap().to_owned();
    eprintln!("ARCH-M1 uniform hot-edit -> frame: {uni_s:.3} s");
    assert_eq!(cap_uni["gpu_ticket_held"], false);
    assert_ne!(hot_uni_hash, cold_hash, "sun elevation edit must change rendered pixels");
    assert!(uni_s < 1.0, "uniform hot-edit took {uni_s:.3} s (budget <1 s)");

    // Cold-restart parity for the hot-edited world JSON.
    let mut edited_world_json = world_json.clone();
    edited_world_json["sky"]["sun_elevation_deg"] = json!(15.0);
    let edited_world_path = tmp.path().join("accept_edited.world.json");
    std::fs::write(&edited_world_path, serde_json::to_vec_pretty(&edited_world_json)?)?;

    // 3b. Hot `render.auto_exposure` edit (UniformOnly) -> capture + cold-restart parity below.
    let auto_exposure_val = json!({
        "enabled": true,
        "key": 0.28,
        "min_ev": -2.0,
        "max_ev": 2.0,
        "low_fraction": 0.2,
        "high_fraction": 0.8,
        "instant": true
    });
    let t_auto_exp = Instant::now();
    let set_auto_exp = res.dispatch(
        "set",
        &json!({"path": "render.auto_exposure", "value": &auto_exposure_val}),
    )?;
    let auto_exp_tier = set_auto_exp["tier"].as_str().unwrap_or("").to_owned();
    assert_eq!(auto_exp_tier, "uniform_only");
    assert_eq!(set_auto_exp["gpu_ticket_held"], false);
    let out_auto_exp = out_dir.join("09_hot_auto_exposure_edit.png");
    let cap_auto_exp = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_auto_exp.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    let auto_exp_s = t_auto_exp.elapsed().as_secs_f64();
    let hot_auto_exp_hash = cap_auto_exp["pixel_sha256"].as_str().unwrap().to_owned();
    eprintln!("ARCH-M1 render.auto_exposure hot-edit -> frame: {auto_exp_s:.3} s");
    assert_eq!(cap_auto_exp["gpu_ticket_held"], false);
    assert_ne!(
        hot_auto_exp_hash, hot_uni_hash,
        "render.auto_exposure edit must change rendered pixels"
    );
    assert!(
        auto_exp_s < 1.0,
        "render.auto_exposure hot-edit took {auto_exp_s:.3} s (budget <1 s)"
    );
    let clear_auto_exp = res.dispatch("set", &json!({"patch": {"render": null}}))?;
    assert_eq!(clear_auto_exp["tier"], "uniform_only");
    assert_eq!(clear_auto_exp["gpu_ticket_held"], false);

    // 3c. Hot `render.temporal` edit (UniformOnly) -> capture + cold-restart parity below.
    let temporal_val = json!({
        "backend": "wgsl",
        "render_scale": 0.75,
        "sharpness": 0.45,
        "history_blend": 0.15,
        "warmup_frames": 8
    });
    let t_temporal = Instant::now();
    let set_temporal = res.dispatch(
        "set",
        &json!({"path": "render.temporal", "value": &temporal_val}),
    )?;
    let temporal_tier = set_temporal["tier"].as_str().unwrap_or("").to_owned();
    assert_eq!(temporal_tier, "uniform_only");
    assert_eq!(set_temporal["gpu_ticket_held"], false);
    let out_temporal = out_dir.join("10_hot_temporal_edit.png");
    let cap_temporal = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_temporal.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "check_shaders": false
        }),
    )?;
    let temporal_s = t_temporal.elapsed().as_secs_f64();
    let hot_temporal_hash = cap_temporal["pixel_sha256"].as_str().unwrap().to_owned();
    eprintln!("ARCH-M1 render.temporal hot-edit (8 warmup frames) -> frame: {temporal_s:.3} s");
    assert_eq!(cap_temporal["gpu_ticket_held"], false);
    assert_ne!(
        hot_temporal_hash, hot_uni_hash,
        "render.temporal edit must change rendered pixels"
    );
    let clear_temporal = res.dispatch("set", &json!({"patch": {"render": null}}))?;
    assert_eq!(clear_temporal["tier"], "uniform_only");
    assert_eq!(clear_temporal["gpu_ticket_held"], false);

    // 4. WGSL hot reload: broken shader preserves old pipeline; valid edit -> new frame < 5 s + cold parity.
    let post_wgsl = shader_dir.join("post.wgsl");
    let orig_post = std::fs::read_to_string(&post_wgsl)?;
    std::fs::write(&post_wgsl, "@fragment fn broken( -> vec4<f32> { }")?;
    let bad_reload = res.dispatch("reload", &json!({"world": false, "shaders": true}))?;
    assert_eq!(bad_reload["ok"], false, "broken WGSL must report error");
    assert_eq!(bad_reload["gpu_ticket_held"], false);

    // Capturing after a failed shader reload still succeeds using the preserved old pipeline.
    let out_kept = out_dir.join("04_hot_wgsl_broken_kept_old.png");
    let cap_kept = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_kept.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    assert_eq!(cap_kept["gpu_ticket_held"], false);
    assert_eq!(
        cap_kept["pixel_sha256"].as_str().unwrap(),
        hot_uni_hash,
        "failed WGSL reload must keep old pipeline intact"
    );

    // Valid modified post.wgsl -> measure edit -> new frame latency (< 5 s).
    let t_wgsl = Instant::now();
    let tinted_post = orig_post.replace(
        "return vec4f(display, 1.0);",
        "return vec4f(display * vec3f(1.0, 0.85, 0.85), 1.0);",
    );
    assert_ne!(tinted_post, orig_post, "post.wgsl tint replacement must match");
    std::fs::write(&post_wgsl, &tinted_post)?;
    let out_wgsl = out_dir.join("05_hot_wgsl_reloaded.png");
    let cap_wgsl = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_wgsl.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": true
        }),
    )?;
    let wgsl_s = t_wgsl.elapsed().as_secs_f64();
    let hot_wgsl_hash = cap_wgsl["pixel_sha256"].as_str().unwrap().to_owned();
    let wgsl_gen = cap_wgsl["pipeline_generation"].as_u64().unwrap();
    eprintln!("ARCH-M1 WGSL hot-reload -> frame: {wgsl_s:.3} s (gen={wgsl_gen})");
    assert_eq!(cap_wgsl["gpu_ticket_held"], false);
    assert!(wgsl_s < 5.0, "WGSL hot-reload took {wgsl_s:.3} s (budget <5 s)");
    assert!(wgsl_gen > 1, "pipeline_generation must increment on WGSL hot reload");
    assert_ne!(hot_wgsl_hash, hot_uni_hash, "valid WGSL edit must change output pixels");

    // 5. Material parameter uniform hot-edit (queue.write_buffer on mesh parts) -> capture < 1 s.
    let t_mat = Instant::now();
    let set_mat = res.dispatch(
        "set",
        &json!({
            "material": {
                "object": "*",
                "base_rgb": [0.92, 0.22, 0.14],
                "roughness": 0.22,
                "metallic": 0.65
            }
        }),
    )?;
    assert_eq!(set_mat["tier"], "material_uniform");
    assert_eq!(set_mat["gpu_ticket_held"], false);
    let materials_updated = set_mat["materials_updated"].as_u64().unwrap_or(0);
    assert!(materials_updated > 0, "material edit must match scatter tree meshes");
    let out_mat = out_dir.join("06_hot_material_edit.png");
    let cap_mat = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_mat.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    let mat_s = t_mat.elapsed().as_secs_f64();
    let hot_mat_hash = cap_mat["pixel_sha256"].as_str().unwrap().to_owned();
    eprintln!("ARCH-M1 material uniform hot-edit ({materials_updated} parts) -> frame: {mat_s:.3} s");
    assert_eq!(cap_mat["gpu_ticket_held"], false);
    assert_ne!(hot_mat_hash, hot_wgsl_hash, "material uniform hot-edit must change rendered pixels");
    assert!(mat_s < 1.0, "material uniform hot-edit took {mat_s:.3} s (budget <1 s)");

    // Release resident GPU before running fresh cold-restart parity sessions.
    res.release_gpu();
    drop(res);

    // 6. Cold-restart parity after world uniform edit (original shaders, edited world JSON).
    let cold_uni_out = out_dir.join("07_cold_restart_uniform.png");
    let mut cold_uni = ResidentSession::new();
    cold_uni.dispatch(
        "load_world",
        &json!({"path": edited_world_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_cold_uni = cold_uni.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": cold_uni_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    let cold_uni_hash = cap_cold_uni["pixel_sha256"].as_str().unwrap().to_owned();
    assert_eq!(
        cold_uni_hash, hot_uni_hash,
        "hot uniform-edited capture must be pixel-identical to cold restart of edited world"
    );
    cold_uni.release_gpu();
    drop(cold_uni);

    // 7. Cold-restart parity after WGSL hot reload (modified shader_dir + edited world JSON).
    let cold_wgsl_out = out_dir.join("08_cold_restart_wgsl.png");
    let mut cold_wgsl = ResidentSession::new();
    cold_wgsl.dispatch(
        "load_world",
        &json!({
            "path": edited_world_path.to_str().unwrap(),
            "samples": 1,
            "shader_dir": shader_dir.to_str().unwrap()
        }),
    )?;
    let cap_cold_wgsl = cold_wgsl.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": cold_wgsl_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": true
        }),
    )?;
    let cold_wgsl_hash = cap_cold_wgsl["pixel_sha256"].as_str().unwrap().to_owned();
    assert_eq!(
        cold_wgsl_hash, hot_wgsl_hash,
        "hot WGSL-reloaded capture must be pixel-identical to cold restart with modified WGSL"
    );
    cold_wgsl.release_gpu();
    drop(cold_wgsl);

    // 8. Cold-restart parity after `render.auto_exposure` hot edit.
    let mut auto_exp_world_json = edited_world_json.clone();
    auto_exp_world_json["render"] = json!({"auto_exposure": auto_exposure_val});
    let auto_exp_world_path = tmp.path().join("accept_auto_exposure.world.json");
    std::fs::write(
        &auto_exp_world_path,
        serde_json::to_vec_pretty(&auto_exp_world_json)?,
    )?;
    let cold_auto_exp_out = out_dir.join("11_cold_restart_auto_exposure.png");
    let mut cold_auto_exp = ResidentSession::new();
    cold_auto_exp.dispatch(
        "load_world",
        &json!({"path": auto_exp_world_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_cold_auto_exp = cold_auto_exp.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": cold_auto_exp_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cap_cold_auto_exp["gpu_ticket_held"], false);
    let cold_auto_exp_hash = cap_cold_auto_exp["pixel_sha256"].as_str().unwrap().to_owned();
    cold_auto_exp.release_gpu();
    drop(cold_auto_exp);

    // 9. Cold-restart parity after `render.temporal` hot edit.
    let mut temporal_world_json = edited_world_json.clone();
    temporal_world_json["render"] = json!({"temporal": temporal_val});
    let temporal_world_path = tmp.path().join("accept_temporal.world.json");
    std::fs::write(
        &temporal_world_path,
        serde_json::to_vec_pretty(&temporal_world_json)?,
    )?;
    let cold_temporal_out = out_dir.join("12_cold_restart_temporal.png");
    let mut cold_temporal = ResidentSession::new();
    cold_temporal.dispatch(
        "load_world",
        &json!({"path": temporal_world_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_cold_temporal = cold_temporal.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": cold_temporal_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1
        }),
    )?;
    assert_eq!(cap_cold_temporal["gpu_ticket_held"], false);
    let cold_temporal_hash = cap_cold_temporal["pixel_sha256"].as_str().unwrap().to_owned();
    cold_temporal.release_gpu();
    drop(cold_temporal);

    let auto_exp_exact = cold_auto_exp_hash == hot_auto_exp_hash;
    let temporal_exact = cold_temporal_hash == hot_temporal_hash;

    let summary = json!({
        "ok": auto_exp_exact && temporal_exact,
        "size": [640, 360],
        "cold_baseline_sha256": cold_hash,
        "resident_shot0_sha256": ten_shot_hashes[0],
        "baseline_parity_exact": ten_shot_hashes[0] == cold_hash,
        "ten_captures_count": ten_shot_ms.len(),
        "ten_captures_ms": ten_shot_ms,
        "uniform_hot_edit_s": (uni_s * 10000.0).round() / 10000.0,
        "uniform_hot_edit_budget_s": 1.0,
        "hot_uniform_sha256": hot_uni_hash,
        "cold_uniform_sha256": cold_uni_hash,
        "uniform_cold_parity_exact": cold_uni_hash == hot_uni_hash,
        "auto_exposure_tier": auto_exp_tier,
        "auto_exposure_hot_edit_s": (auto_exp_s * 10000.0).round() / 10000.0,
        "auto_exposure_changed_pixels": hot_auto_exp_hash != hot_uni_hash,
        "hot_auto_exposure_sha256": &hot_auto_exp_hash,
        "cold_auto_exposure_sha256": &cold_auto_exp_hash,
        "auto_exposure_cold_parity_exact": auto_exp_exact,
        "temporal_tier": temporal_tier,
        "temporal_hot_edit_s": (temporal_s * 10000.0).round() / 10000.0,
        "temporal_changed_pixels": hot_temporal_hash != hot_uni_hash,
        "hot_temporal_sha256": &hot_temporal_hash,
        "cold_temporal_sha256": &cold_temporal_hash,
        "temporal_cold_parity_exact": temporal_exact,
        "broken_wgsl_rejected": bad_reload["ok"] == false,
        "broken_wgsl_old_pipeline_exact": cap_kept["pixel_sha256"].as_str().unwrap() == hot_uni_hash,
        "wgsl_hot_reload_s": (wgsl_s * 10000.0).round() / 10000.0,
        "wgsl_hot_reload_budget_s": 5.0,
        "wgsl_pipeline_generation": wgsl_gen,
        "hot_wgsl_sha256": hot_wgsl_hash,
        "cold_wgsl_sha256": cold_wgsl_hash,
        "wgsl_cold_parity_exact": cold_wgsl_hash == hot_wgsl_hash,
        "material_hot_edit_s": (mat_s * 10000.0).round() / 10000.0,
        "material_hot_edit_budget_s": 1.0,
        "materials_updated": materials_updated,
        "hot_material_sha256": hot_mat_hash,
        "material_changed_pixels": hot_mat_hash != hot_wgsl_hash,
    });
    std::fs::write(
        out_dir.join("acceptance.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!("ARCH-M1 acceptance summary: {}", serde_json::to_string_pretty(&summary)?);
    assert_eq!(
        cold_auto_exp_hash, hot_auto_exp_hash,
        "hot render.auto_exposure capture must be pixel-identical to cold restart"
    );
    assert_eq!(
        cold_temporal_hash, hot_temporal_hash,
        "hot render.temporal capture must be pixel-identical to cold restart"
    );
    Ok(())
}

fn write_packfp_solid_png(path: &std::path::Path, rgba: [u8; 4]) -> Result<String> {
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba(rgba));
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &buf)?;
    Ok(agf_client::cache_check::sha256_hex(&buf))
}

fn write_packfp_pbr_pack(dir: &std::path::Path, rgba: [u8; 4]) -> Result<()> {
    let bark_sha = write_packfp_solid_png(&dir.join("test_bark/albedo.png"), rgba)?;
    let needles_sha = write_packfp_solid_png(&dir.join("test_needles/albedo.png"), rgba)?;
    let grass_sha = write_packfp_solid_png(&dir.join("test_grass/albedo.png"), rgba)?;
    let manifest = json!({
        "schema": "rge-pbr-library/0.1",
        "sets": {
            "test_bark": {
                "source": "fixture",
                "source_url": "https://example.invalid/bark",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["mat:rough_bark"],
                "files": {"albedo": {"path": "albedo.png", "sha256": bark_sha}}
            },
            "test_needles": {
                "source": "fixture",
                "source_url": "https://example.invalid/needles",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["leaf:needles"],
                "files": {"albedo": {"path": "albedo.png", "sha256": needles_sha}}
            },
            "test_grass": {
                "source": "fixture",
                "source_url": "https://example.invalid/grass",
                "license": "CC0-1.0",
                "world_size_m": 1.0,
                "roles": ["card:grass"],
                "files": {"albedo": {"path": "albedo.png", "sha256": grass_sha}}
            }
        }
    });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

fn write_packfp_prop_pack(dir: &std::path::Path, boulder_seed: u32) -> Result<()> {
    let recipe = json!({
        "schema": "agf-prop-recipe/0.1",
        "preset": "village_gen:boulder",
        "params": {"seed": boulder_seed}
    });
    let recipe_bytes = serde_json::to_vec_pretty(&recipe)?;
    let recipe_sha = agf_client::cache_check::sha256_hex(&recipe_bytes);
    std::fs::create_dir_all(dir.join("recipes"))?;
    std::fs::write(dir.join("recipes/test_rock.json"), &recipe_bytes)?;
    let manifest = json!({
        "schema": "rge-prop-library/0.1",
        "props": {
            "test_rock": {
                "tags": ["rock"],
                "footprint_m": [2.0, 2.0],
                "source": {
                    "recipe": "recipes/test_rock.json",
                    "sha256": recipe_sha
                }
            }
        }
    });
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

fn compare_png_pixels(a_path: &std::path::Path, b_path: &std::path::Path) -> Result<(usize, u8, f64)> {
    let a = image::open(a_path)
        .with_context(|| format!("open {}", a_path.display()))?
        .to_rgba8();
    let b = image::open(b_path)
        .with_context(|| format!("open {}", b_path.display()))?
        .to_rgba8();
    anyhow::ensure!(
        a.dimensions() == b.dimensions(),
        "image size mismatch: {:?} vs {:?}",
        a.dimensions(),
        b.dimensions()
    );
    let mut changed_pixels = 0usize;
    let mut max_abs = 0u8;
    let mut sum_abs = 0u64;
    let total_channels = (a.width() as u64) * (a.height() as u64) * 3;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let mut px_diff = false;
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            if d > 0 {
                px_diff = true;
                max_abs = max_abs.max(d);
                sum_abs += u64::from(d);
            }
        }
        if px_diff {
            changed_pixels += 1;
        }
    }
    let mean_abs = if total_channels > 0 {
        sum_abs as f64 / total_channels as f64
    } else {
        0.0
    };
    Ok((changed_pixels, max_abs, mean_abs))
}

#[test]
#[ignore = "requires a real GPU for resident sky HDRI readback"]
fn resident_sky_hdri_aba_matches_cold() -> Result<()> {
    use agf_assets::hdri::{HdriImage, encode_hdr};

    let tmp = tempfile::tempdir()?;
    let out_dir = std::env::var_os("AGF_HOT_RELOAD_EVIDENCE_DIR")
        .map(|dir| agf_assets::tools_root().join(dir))
        .unwrap_or_else(|| tmp.path().to_path_buf());
    std::fs::create_dir_all(&out_dir)?;
    // A small generated image keeps the test independent of downloaded HDRIs/private packs.
    let hdr = HdriImage {
        width: 16,
        height: 8,
        rgb: (0..128)
            .map(|i| if i / 16 < 4 { [0.65, 0.25, 0.12] } else { [0.04; 3] })
            .collect(),
    };
    std::fs::write(tmp.path().join("sky.hdr"), encode_hdr(&hdr))?;
    let b = json!({
        "schema": "agf-world/0.1",
        "id": "resident-sky-hdri",
        "terrain": {"size_m": 128, "resolution": 65, "seed": 42, "base_height_m": 12},
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "cameras": [{"name": "horizon", "eye": [0, 26, 38], "target": [0, 24, 0], "fov_deg": 50}]
    });
    let hdri = json!({"path": "sky.hdr", "align_sun": false, "ambient_tint": false});
    let mut a = b.clone();
    a["sky"]["hdri"] = hdri.clone();
    let path_a = tmp.path().join("a.world.json");
    let path_b = tmp.path().join("b.world.json");
    std::fs::write(&path_a, serde_json::to_vec(&a)?)?;
    std::fs::write(&path_b, serde_json::to_vec(&b)?)?;

    let capture = |session: &mut ResidentSession, name: &str| {
        session.dispatch(
            "capture",
            &json!({
                "camera": "horizon", "out": out_dir.join(format!("{name}.png")),
                "size": [320, 180], "samples": 1, "warmup": 0, "time_s": 4.0,
                "temporal": "off", "auto_exposure": false, "gi": false,
                "grade": false, "check_shaders": false
            }),
        )
    };
    for (path, name) in [(&path_a, "cold_a"), (&path_b, "cold_b")] {
        let mut cold = ResidentSession::new();
        cold.dispatch("load_world", &json!({"path": path, "samples": 1}))?;
        capture(&mut cold, name)?;
        cold.release_gpu();
    }

    let mut resident = ResidentSession::new();
    resident.dispatch("load_world", &json!({"path": path_a, "samples": 1}))?;
    let a1 = capture(&mut resident, "resident_a1")?;
    let off = resident.dispatch("set", &json!({"patch": {"sky": {"hdri": null}}}))?;
    assert_eq!(off["tier"], "uniform_only");
    assert_eq!(off["changed_fields"], json!(["sky"]));
    assert_eq!(resident.status()["renderer_active"], true);
    let b1 = capture(&mut resident, "resident_b")?;
    let on = resident.dispatch("set", &json!({"patch": {"sky": {"hdri": hdri}}}))?;
    assert_eq!(on["tier"], "uniform_only");
    assert_eq!(on["changed_fields"], json!(["sky"]));
    assert_eq!(resident.status()["renderer_active"], true);
    let a2 = capture(&mut resident, "resident_a2")?;
    assert_eq!(resident.status()["yield_count"], 0);
    for rep in [&b1, &a2] {
        assert_eq!(rep["rebuilt_after_yield"], false);
        assert_eq!(rep["pipeline_generation"], a1["pipeline_generation"]);
    }
    resident.release_gpu();

    let compare = |lhs: &str, rhs: &str| {
        compare_png_pixels(
            &out_dir.join(format!("{lhs}.png")),
            &out_dir.join(format!("{rhs}.png")),
        )
    };
    let state_delta = compare("cold_a", "cold_b")?.0;
    assert!(state_delta > 0, "fixture must visibly toggle the HDRI");
    let mut changed = serde_json::Map::new();
    for (live, cold) in [
        ("resident_a1", "cold_a"),
        ("resident_b", "cold_b"),
        ("resident_a2", "cold_a"),
    ] {
        let count = compare(live, cold)?.0;
        assert_eq!(count, 0, "{live} vs {cold}");
        changed.insert(live.into(), json!(count));
    }
    let evidence = json!({
        "backend": a2["backend"], "adapter": a2["adapter"], "size": a2["size"],
        "cold_a_vs_b_changed_px": state_delta, "resident_vs_cold_changed_px": changed,
        "resident_frames": [a1["pixel_sha256"], b1["pixel_sha256"], a2["pixel_sha256"]],
        "yield_count": 0
    });
    std::fs::write(out_dir.join("parity.json"), serde_json::to_vec_pretty(&evidence)?)?;
    eprintln!("{evidence}");
    Ok(())
}

#[test]
#[ignore = "subprocess helper invoked by arch_m1_pack_edit_resident_vs_fresh_process_zero_px"]
fn pack_edit_fresh_process_helper() -> Result<()> {
    let Ok(world_path) = std::env::var("AGF_PACKFP_CHILD_WORLD") else {
        return Ok(());
    };
    let out_path = std::env::var("AGF_PACKFP_CHILD_OUT")
        .context("AGF_PACKFP_CHILD_OUT missing for subprocess helper")?;
    let mut fresh = ResidentSession::new();
    fresh.dispatch("load_world", &json!({"path": world_path, "samples": 1}))?;
    let cap = fresh.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_path,
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    assert_eq!(cap["ok"], true);
    assert_eq!(cap["gpu_ticket_held"], false);
    fresh.release_gpu();
    Ok(())
}

#[test]
#[ignore = "GPU parity test: resident session after pack edit vs fresh process (0 px)"]
fn arch_m1_pack_edit_resident_vs_fresh_process_zero_px() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let out_dir: PathBuf = match std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR") {
        Ok(d) if !d.trim().is_empty() => {
            let raw = PathBuf::from(d.trim());
            let p = if raw.is_absolute() {
                raw
            } else {
                agf_assets::tools_root().join(raw)
            };
            std::fs::create_dir_all(&p)
                .with_context(|| format!("create evidence dir {}", p.display()))?;
            p
        }
        // Hosts whose job runner cannot pass environment variables (amax: direct `cargo test`
        // argv only) still keep the PNGs, comparison sheet and summary for `--pull`, under the
        // git-ignored `runs/` directory of the checkout.
        _ => {
            let p = agf_assets::tools_root().join("runs/arch-m1-packfp-gpu-parity");
            std::fs::create_dir_all(&p)
                .with_context(|| format!("create evidence dir {}", p.display()))?;
            p
        }
    };

    // Measure pure stat-only quick check cost against the repo's default packs first.
    let repo_worlds = agf_assets::tools_root().join("examples/worlds");
    let repo_table = agf_client::world_hot::PackFingerprintTable::capture(&repo_worlds, "rivervale");
    let repo_tracked_files = repo_table.tracked_file_count();
    let mut repo_check_ms = Vec::with_capacity(50);
    for _ in 0..50 {
        let out = repo_table.check_changes();
        repo_check_ms.push(out.quick_check_ms);
    }
    repo_check_ms.sort_by(|a, b| a.total_cmp(b));
    let repo_median_ms = repo_check_ms[repo_check_ms.len() / 2];
    let repo_mean_ms = repo_check_ms.iter().sum::<f64>() / repo_check_ms.len() as f64;
    let repo_max_ms = repo_check_ms.last().copied().unwrap_or(0.0);

    // Self-contained test packs (pack-free twin safe: zero dependency on private packs).
    let pbr_dir = tmp.path().join("test_pbr");
    let prop_dir = tmp.path().join("test_props");
    let proj_dir = tmp.path().join("proj");
    std::fs::create_dir_all(&proj_dir)?;
    std::fs::write(
        proj_dir.join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    write_packfp_pbr_pack(&pbr_dir, [40, 180, 60, 255])?;
    write_packfp_prop_pack(&prop_dir, 7)?;

    let world_path = proj_dir.join("packfp_parity.world.json");
    let world_json = json!({
        "schema": "agf-world/0.1",
        "id": "packfp-gpu-parity",
        "terrain": {
            "size_m": 256,
            "resolution": 65,
            "seed": 42,
            "base_height_m": 12,
            "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 14, "octaves": 3}],
            "water_level_m": 4
        },
        "trees": {
            "variants": 1,
            "lod": {
                "impostor": {"frames": 2, "frame_px": 16}
            }
        },
        "scatter": [
            {
                "id": "pines",
                "source": {"generator": "tree", "params": {"species": "pine", "variants": 1}},
                "density_per_ha": 55,
                "region_m": [-28, -18, 28, 22],
                "constraints": {"min_distance_m": 5}
            },
            {
                "id": "meadow",
                "source": {"generator": "grass", "params": {"species": "meadow"}},
                "density_per_ha": 120,
                "region_m": [-18, -12, 18, 18],
                "constraints": {"min_distance_m": 1.2}
            },
            {
                "id": "rocks",
                "tags": ["rock"],
                "density_per_ha": 45,
                "region_m": [-22, -14, 22, 18],
                "constraints": {"min_distance_m": 4}
            }
        ],
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "water": {"reflection_strength": 0.8},
        "cameras": [
            {"name": "cam0", "eye": [0, null, 34], "target": [0, 14, 0], "fov_deg": 50}
        ]
    });
    std::fs::write(&world_path, serde_json::to_vec_pretty(&world_json)?)?;

    // The test harness runs this alongside shader-hot parity. Only the child may
    // see these pack overrides; restoring process-wide vars afterward is too late.
    let repo_quick_check = json!({
        "tracked_files": repo_tracked_files,
        "median": repo_median_ms,
        "mean": (repo_mean_ms * 1000.0).round() / 1000.0,
        "max": repo_max_ms,
        "samples": repo_check_ms.len(),
    });
    let status = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "pack_edit_resident_process_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("AGF_PACKFP_RESIDENT_WORLD", &world_path)
        .env("AGF_PACKFP_RESIDENT_OUT", &out_dir)
        .env(
            "AGF_PACKFP_REPO_QUICK_CHECK",
            serde_json::to_string(&repo_quick_check)?,
        )
        .env("AGF_PBR_LIBRARY", &pbr_dir)
        .env_remove("AGF_PBR_OVERLAY")
        .env("AGF_PROP_LIBRARY", &prop_dir)
        .status()
        .context("spawn isolated resident pack-edit helper")?;
    anyhow::ensure!(status.success(), "resident pack-edit helper failed ({status})");
    Ok(())
}

#[test]
#[ignore = "subprocess helper invoked by arch_m1_pack_edit_resident_vs_fresh_process_zero_px"]
fn pack_edit_resident_process_helper() -> Result<()> {
    let Some(world_path) = std::env::var_os("AGF_PACKFP_RESIDENT_WORLD") else {
        return Ok(());
    };
    let world_path = PathBuf::from(world_path);
    let out_dir = PathBuf::from(
        std::env::var_os("AGF_PACKFP_RESIDENT_OUT").context("missing PACKFP resident output dir")?,
    );
    let pbr_dir = PathBuf::from(
        std::env::var_os("AGF_PBR_LIBRARY").context("missing PACKFP fixture PBR library")?,
    );
    let prop_dir = PathBuf::from(
        std::env::var_os("AGF_PROP_LIBRARY").context("missing PACKFP fixture prop library")?,
    );
    let repo_quick_check: serde_json::Value =
        serde_json::from_str(&std::env::var("AGF_PACKFP_REPO_QUICK_CHECK")?)?;

    // 1. Warm resident session: load v1 test packs and render v1 frame.
    let mut res = ResidentSession::new();
    res.dispatch(
        "load_world",
        &json!({"path": world_path.to_str().unwrap(), "samples": 1}),
    )?;
    let v1_out = out_dir.join("01_resident_v1.png");
    let cap_v1 = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": v1_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    assert_eq!(cap_v1["ok"], true);
    assert_eq!(cap_v1["gpu_ticket_held"], false);
    let v1_sha = cap_v1["pixel_sha256"].as_str().unwrap().to_owned();

    // Measure steady-state per-request quick pack check cost on the warm resident session.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let _ = res.dispatch("status", &json!({}))?;
    let mut test_pack_check_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let st = res.dispatch("status", &json!({}))?;
        assert_eq!(st["pack_reloads_done"], 0);
        test_pack_check_ms.push(st["last_pack_check_ms"].as_f64().unwrap());
    }
    test_pack_check_ms.sort_by(|a, b| a.total_cmp(b));
    let test_median_ms = test_pack_check_ms[test_pack_check_ms.len() / 2];
    let test_mean_ms = test_pack_check_ms.iter().sum::<f64>() / test_pack_check_ms.len() as f64;
    let test_max_ms = test_pack_check_ms.last().copied().unwrap_or(0.0);

    // 2. Edit BOTH test PBR pack and test prop pack IN PLACE; keep .world.json untouched!
    write_packfp_pbr_pack(&pbr_dir, [220, 170, 30, 255])?;
    write_packfp_prop_pack(&prop_dir, 19)?;

    // 3. Without calling `reload`, capture on the SAME warm resident session -> must auto-detect & rebuild.
    let v2_res_out = out_dir.join("02_resident_v2_after_pack_edit.png");
    let cap_v2 = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": v2_res_out.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    assert_eq!(cap_v2["ok"], true);
    assert_eq!(cap_v2["gpu_ticket_held"], false);
    assert_eq!(
        cap_v2["pack_reload"]["tier"], "terrain_cached",
        "resident capture after pack edit must auto-reload packs: {cap_v2}"
    );
    assert_eq!(cap_v2["pack_reload"]["terrain_cache_hit"], true);
    let changed_fields = cap_v2["pack_reload"]["changed_fields"]
        .as_array()
        .context("pack_reload.changed_fields")?;
    assert!(
        changed_fields.iter().any(|v| v.as_str() == Some("packs:pbr")),
        "expected packs:pbr in {changed_fields:?}"
    );
    assert!(
        changed_fields.iter().any(|v| v.as_str() == Some("packs:props")),
        "expected packs:props in {changed_fields:?}"
    );
    let v2_res_sha = cap_v2["pixel_sha256"].as_str().unwrap().to_owned();
    assert_ne!(
        v2_res_sha, v1_sha,
        "pack edit must visibly change the rendered frame"
    );

    // Release resident renderer & GPU ticket completely before spawning the fresh process.
    res.release_gpu();
    drop(res);

    // 4. Spawn a brand-new OS process against the exact same world + edited packs.
    let v2_fresh_out = out_dir.join("03_fresh_process_v2.png");
    let exe = std::env::current_exe().context("locate current test executable")?;
    let output = std::process::Command::new(&exe)
        .args([
            "--exact",
            "pack_edit_fresh_process_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("AGF_PACKFP_CHILD_WORLD", &world_path)
        .env("AGF_PACKFP_CHILD_OUT", &v2_fresh_out)
        .output()
        .context("spawn fresh process helper")?;
    anyhow::ensure!(
        output.status.success(),
        "fresh process helper failed ({}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    anyhow::ensure!(v2_fresh_out.is_file(), "fresh process did not write {}", v2_fresh_out.display());

    // 5. Pixel-by-pixel comparison: resident after pack edit vs fresh process MUST be 0 px!
    let (v1_vs_v2_px, v1_vs_v2_max, _) = compare_png_pixels(&v1_out, &v2_res_out)?;
    let (changed_pixels, max_abs, mean_abs) = compare_png_pixels(&v2_res_out, &v2_fresh_out)?;

    // Build a 3-panel comparison JPEG (v1 | resident v2 | fresh process v2) for visual review.
    let img_v1 = image::open(&v1_out)?.to_rgb8();
    let img_res = image::open(&v2_res_out)?.to_rgb8();
    let img_fresh = image::open(&v2_fresh_out)?.to_rgb8();
    let (w, h) = img_v1.dimensions();
    let mut sheet = image::RgbImage::new(w * 3, h);
    image::imageops::overlay(&mut sheet, &img_v1, 0, 0);
    image::imageops::overlay(&mut sheet, &img_res, w as i64, 0);
    image::imageops::overlay(&mut sheet, &img_fresh, (w * 2) as i64, 0);
    let comp_jpg = out_dir.join("pack_edit_comparison.jpg");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&comp_jpg)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 88).encode_image(&sheet)?;

    let summary = json!({
        "ok": changed_pixels == 0 && max_abs == 0 && v1_vs_v2_px > 0,
        "size": [640, 360],
        "adapter": cap_v2["adapter"],
        "resident_v1_sha256": v1_sha,
        "resident_v2_sha256": v2_res_sha,
        "v1_vs_v2_changed_pixels": v1_vs_v2_px,
        "v1_vs_v2_max_abs": v1_vs_v2_max,
        "resident_vs_fresh_changed_pixels": changed_pixels,
        "resident_vs_fresh_max_abs": max_abs,
        "resident_vs_fresh_mean_abs": mean_abs,
        "pack_reload_tier": cap_v2["pack_reload"]["tier"],
        "pack_reload_changed_fields": cap_v2["pack_reload"]["changed_fields"],
        "pack_reload_terrain_cache_hit": cap_v2["pack_reload"]["terrain_cache_hit"],
        "quick_check_test_packs_ms": {
            "median": test_median_ms,
            "mean": (test_mean_ms * 1000.0).round() / 1000.0,
            "max": test_max_ms,
            "samples": test_pack_check_ms.len(),
        },
        "quick_check_repo_packs_ms": repo_quick_check,
    });
    std::fs::write(
        out_dir.join("pack_fp_parity.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!(
        "ARCH-M1-PACKFP GPU parity summary: {}",
        serde_json::to_string_pretty(&summary)?
    );

    assert!(v1_vs_v2_px > 0, "v1 vs v2 must have visible pixel changes");
    assert_eq!(
        changed_pixels, 0,
        "resident session after pack edit must be 0 px vs fresh process (changed={changed_pixels}, max_abs={max_abs}, mean_abs={mean_abs})"
    );
    assert_eq!(max_abs, 0);
    Ok(())
}
