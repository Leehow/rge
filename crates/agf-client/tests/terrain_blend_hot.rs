//! CPU + GPU tests for TERRAIN-BLEND 0001:
//! - Schema & semantic validation for new optional `layers[].rules` and `weathering.moss` fields.
//! - Exhaustive `classify_world_diff` check: changing any new field is never `RebuildTier::None`.
//! - CPU hot-edit vs cold-build state parity (`TerrainSurfaceRule` and `Weathering.moss`).
//! - GPU hot-uniform & hot-WGSL (`outdoor.wgsl` + `surface.wgsl`) == cold-start pixel parity
//!   (run on leehowpc with `--release --features shader-hot --test terrain_blend_hot -- --ignored`).

use agf_assets::world::load_world_bytes;
use agf_client::{
    resident_session::ResidentSession,
    world_builder,
    world_hot::{HotWorld, RebuildTier, classify_world_diff},
    world_surface,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::PathBuf;

fn base_world_json() -> Value {
    json!({
        "schema": "agf-world/0.1",
        "id": "terrain-blend-test",
        "terrain": {
            "size_m": 256,
            "resolution": 129,
            "seed": 7,
            "base_height_m": 8,
            "noise": [
                {"kind": "fbm", "frequency_per_km": 10, "amplitude_m": 28, "octaves": 3}
            ],
            "water_level_m": 2
        },
        "layers": [
            {"id": "meadow", "role": "terrain:grass"},
            {
                "id": "cliff",
                "role": "terrain:rock",
                "rules": {
                    "slope_deg": [35, 90],
                    "blend_m": 20
                }
            }
        ],
        "weathering": {
            "moss": {
                "strength": 0.58,
                "max_slope_deg": 55,
                "color": [0.068, 0.086, 0.021],
                "roughness": 0.92,
                "noise_scale_m": 4.5,
                "coverage": 0.44,
                "receivers": ["models", "terrain"]
            }
        },
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "cameras": [
            {"name": "knoll", "eye": [0, null, 58], "target": [0, 16, 0], "fov_deg": 42}
        ]
    })
}

fn parse_world(v: &Value) -> Result<agf_assets::world::WorldDesc> {
    let bytes = serde_json::to_vec(v)?;
    load_world_bytes(&bytes)
}

#[test]
fn terrain_blend_schema_validation_and_defaults() -> Result<()> {
    // 1. Omitted fields keep exact legacy defaults (0-px contract).
    let base = parse_world(&base_world_json())?;
    let cliff = &base.layers[1].rules;
    assert_eq!(cliff.slope_noise_deg, None);
    assert_eq!(cliff.noise_scale_m, None);
    assert_eq!(cliff.edge_softness, None);
    let moss_desc = base.weathering.as_ref().unwrap().moss.as_ref().unwrap();
    assert_eq!(moss_desc.slope_blend_deg, None);
    assert_eq!(moss_desc.slope_noise_deg, None);
    assert_eq!(moss_desc.edge_softness, None);

    let bundle_base = world_builder::build_world(base.clone(), None)?;
    let hf_base = bundle_base.world.outdoor.heightfield.as_ref().unwrap();
    assert_eq!(hf_base.surface.rock_slope_noise_deg, 0.0);
    assert_eq!(hf_base.surface.edge_softness, 0.18);
    assert!(!hf_base.surface.height_blend);
    let moss_base = world_surface::weathering(base.weathering.as_ref()).moss;
    assert_eq!(moss_base.full_up, 0.0);
    assert_eq!(moss_base.slope_noise_deg, 0.0);
    assert_eq!(moss_base.edge_softness, 0.18);

    // 2. Suggested 0118c values + blend_m up to 45 validate and populate renderer structs.
    let mut enhanced = base_world_json();
    enhanced["layers"][1]["rules"]["blend_m"] = json!(24);
    enhanced["layers"][1]["rules"]["slope_noise_deg"] = json!(10.0);
    enhanced["layers"][1]["rules"]["noise_scale_m"] = json!(6.5);
    enhanced["layers"][1]["rules"]["edge_softness"] = json!(0.55);
    enhanced["weathering"]["moss"]["slope_blend_deg"] = json!(24.0);
    enhanced["weathering"]["moss"]["slope_noise_deg"] = json!(10.0);
    enhanced["weathering"]["moss"]["edge_softness"] = json!(0.40);

    let desc_enh = parse_world(&enhanced)?;
    let bundle_enh = world_builder::build_world(desc_enh.clone(), None)?;
    let surf = bundle_enh.world.outdoor.heightfield.as_ref().unwrap().surface;
    assert!((surf.rock_normal_y[0] - 59.0f32.to_radians().cos()).abs() < 1e-5);
    assert!((surf.rock_normal_y[1] - 35.0f32.to_radians().cos()).abs() < 1e-5);
    assert_eq!(surf.rock_slope_noise_deg, 10.0);
    assert_eq!(surf.rock_noise_scale_m, 6.5);
    assert_eq!(surf.edge_softness, 0.55);
    assert!(surf.height_blend);

    let moss_enh = world_surface::weathering(desc_enh.weathering.as_ref()).moss;
    assert!((moss_enh.full_up - 31.0f32.to_radians().cos()).abs() < 1e-5);
    assert_eq!(moss_enh.slope_noise_deg, 10.0);
    assert_eq!(moss_enh.edge_softness, 0.40);

    // 3. blend_m up to 45 is respected (previously clamped at 20).
    let mut wide = base_world_json();
    wide["layers"][1]["rules"]["blend_m"] = json!(45);
    let b_wide = world_builder::build_world(parse_world(&wide)?, None)?;
    let ny_wide = b_wide.world.outdoor.heightfield.as_ref().unwrap().surface.rock_normal_y;
    assert!((ny_wide[0] - 80.0f32.to_radians().cos()).abs() < 1e-5);

    // 4. Existing `rules.noise` on `terrain:rock` wires cleanly with no ignored-noise diagnostic.
    let mut legacy_noise = base_world_json();
    legacy_noise["layers"][1]["rules"]["noise"] = json!({"frequency_per_km": 150.0, "threshold": 0.2});
    let b_noise = world_builder::build_world(parse_world(&legacy_noise)?, None)?;
    let s_noise = b_noise.world.outdoor.heightfield.as_ref().unwrap().surface;
    assert!(s_noise.rock_slope_noise_deg > 0.0);
    assert!(s_noise.height_blend);
    assert!(
        !b_noise
            .diagnostics
            .iter()
            .any(|d| d.contains("noise breakup is not applied")),
        "unexpected diagnostic: {:?}",
        b_noise.diagnostics
    );

    // 5. Out-of-range values are rejected by schema/validation.
    for (label, mutate) in [
        (
            "negative slope_noise_deg",
            Box::new(|v: &mut Value| v["layers"][1]["rules"]["slope_noise_deg"] = json!(-1.0))
                as Box<dyn Fn(&mut Value)>,
        ),
        (
            "excessive slope_noise_deg",
            Box::new(|v: &mut Value| v["layers"][1]["rules"]["slope_noise_deg"] = json!(60.0)),
        ),
        (
            "zero edge_softness",
            Box::new(|v: &mut Value| v["layers"][1]["rules"]["edge_softness"] = json!(0.0)),
        ),
        (
            "zero noise_scale_m",
            Box::new(|v: &mut Value| v["layers"][1]["rules"]["noise_scale_m"] = json!(0.0)),
        ),
        (
            "moss edge_softness > 1",
            Box::new(|v: &mut Value| v["weathering"]["moss"]["edge_softness"] = json!(1.5)),
        ),
        (
            "moss slope_blend_deg > 90",
            Box::new(|v: &mut Value| v["weathering"]["moss"]["slope_blend_deg"] = json!(100.0)),
        ),
    ] {
        let mut bad = base_world_json();
        mutate(&mut bad);
        assert!(parse_world(&bad).is_err(), "{label} must be rejected");
    }
    Ok(())
}

#[test]
fn terrain_blend_fields_never_noop_in_classify_world_diff() -> Result<()> {
    let base_v = base_world_json();
    let base = parse_world(&base_v)?;
    assert_eq!(classify_world_diff(&base, &base).tier, RebuildTier::None);

    let cases: [(&str, Box<dyn Fn(&mut Value)>); 7] = [
        (
            "layers[cliff].rules.blend_m",
            Box::new(|v| v["layers"][1]["rules"]["blend_m"] = json!(24)),
        ),
        (
            "layers[cliff].rules.slope_noise_deg",
            Box::new(|v| v["layers"][1]["rules"]["slope_noise_deg"] = json!(10.0)),
        ),
        (
            "layers[cliff].rules.noise_scale_m",
            Box::new(|v| v["layers"][1]["rules"]["noise_scale_m"] = json!(6.5)),
        ),
        (
            "layers[cliff].rules.edge_softness",
            Box::new(|v| v["layers"][1]["rules"]["edge_softness"] = json!(0.55)),
        ),
        (
            "weathering.moss.slope_blend_deg",
            Box::new(|v| v["weathering"]["moss"]["slope_blend_deg"] = json!(24.0)),
        ),
        (
            "weathering.moss.slope_noise_deg",
            Box::new(|v| v["weathering"]["moss"]["slope_noise_deg"] = json!(10.0)),
        ),
        (
            "weathering.moss.edge_softness",
            Box::new(|v| v["weathering"]["moss"]["edge_softness"] = json!(0.40)),
        ),
    ];

    for (name, mutate) in cases {
        let mut edited_v = base_world_json();
        mutate(&mut edited_v);
        let edited = parse_world(&edited_v)?;
        let plan = classify_world_diff(&base, &edited);
        assert_ne!(
            plan.tier,
            RebuildTier::None,
            "changing `{name}` must not classify as RebuildTier::None"
        );
        assert_eq!(
            plan.tier,
            RebuildTier::UniformOnly,
            "changing `{name}` should classify as UniformOnly (got {:?})",
            plan.tier
        );
    }
    Ok(())
}

#[test]
fn terrain_blend_hot_edit_matches_cold_build_state() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base_v = base_world_json();
    let mut hot = HotWorld::from_desc(parse_world(&base_v)?, tmp.path(), None)?;

    let mut edited_v = base_world_json();
    edited_v["layers"][1]["rules"]["blend_m"] = json!(24);
    edited_v["layers"][1]["rules"]["slope_noise_deg"] = json!(10.0);
    edited_v["layers"][1]["rules"]["noise_scale_m"] = json!(6.5);
    edited_v["layers"][1]["rules"]["edge_softness"] = json!(0.55);
    edited_v["weathering"]["moss"]["slope_blend_deg"] = json!(24.0);
    edited_v["weathering"]["moss"]["slope_noise_deg"] = json!(10.0);
    edited_v["weathering"]["moss"]["edge_softness"] = json!(0.40);

    let report = hot.apply_world_json(edited_v.clone())?;
    assert_eq!(report.tier, RebuildTier::UniformOnly);

    let cold = world_builder::build_world_in(parse_world(&edited_v)?, None, tmp.path())?;
    assert_eq!(
        hot.bundle.world.outdoor.heightfield.as_ref().unwrap().surface,
        cold.world.outdoor.heightfield.as_ref().unwrap().surface,
        "hot-edited TerrainSurfaceRule must equal cold-built TerrainSurfaceRule"
    );
    assert_eq!(
        hot.bundle.world.surface.weathering.moss,
        cold.world.surface.weathering.moss,
        "hot-edited Weathering.moss must equal cold-built Weathering.moss"
    );
    Ok(())
}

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
#[ignore = "GPU parity test: run with --release --features shader-hot --test terrain_blend_hot -- --ignored --nocapture"]
fn terrain_blend_hot_wgsl_and_uniform_parity_gpu() -> Result<()> {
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

    let base_v = base_world_json();
    let base_path = tmp.path().join("before.world.json");
    std::fs::write(&base_path, serde_json::to_vec_pretty(&base_v)?)?;

    let mut after_v = base_world_json();
    after_v["layers"][1]["rules"]["blend_m"] = json!(24);
    after_v["layers"][1]["rules"]["slope_noise_deg"] = json!(10.0);
    after_v["layers"][1]["rules"]["noise_scale_m"] = json!(6.5);
    after_v["layers"][1]["rules"]["edge_softness"] = json!(0.55);
    after_v["weathering"]["moss"]["slope_blend_deg"] = json!(24.0);
    after_v["weathering"]["moss"]["slope_noise_deg"] = json!(10.0);
    after_v["weathering"]["moss"]["edge_softness"] = json!(0.40);
    let after_path = tmp.path().join("after.world.json");
    std::fs::write(&after_path, serde_json::to_vec_pretty(&after_v)?)?;

    // 1. Resident session: capture BEFORE (legacy defaults).
    let mut res = ResidentSession::new();
    res.dispatch(
        "load_world",
        &json!({
            "path": base_path.to_str().unwrap(),
            "samples": 1,
            "shader_dir": shader_dir.to_str().unwrap()
        }),
    )?;
    let before_png = out_dir.join("01_before_legacy.png");
    let cap_before = res.dispatch(
        "capture",
        &json!({
            "camera": "knoll",
            "out": before_png.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    let before_hash = cap_before["pixel_sha256"].as_str().unwrap().to_owned();

    // 2. Hot-edit world JSON (layers + weathering.moss -> 0118c values).
    let patch_res = res.dispatch(
        "set",
        &json!({
            "patch": {
                "layers": after_v["layers"],
                "weathering": after_v["weathering"]
            }
        }),
    )?;
    assert_eq!(patch_res["tier"], "uniform_only");

    let hot_after_png = out_dir.join("02_hot_after_0118c.png");
    let cap_hot_after = res.dispatch(
        "capture",
        &json!({
            "camera": "knoll",
            "out": hot_after_png.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    let hot_after_hash = cap_hot_after["pixel_sha256"].as_str().unwrap().to_owned();
    assert_ne!(
        hot_after_hash, before_hash,
        "enabling terrain-blend + moss transition parameters must visibly change pixels"
    );

    // 3. Hot-edit outdoor.wgsl AND surface.wgsl -> reload -> capture.
    let outdoor_path = shader_dir.join("outdoor.wgsl");
    let orig_outdoor = std::fs::read_to_string(&outdoor_path)?;
    let mod_outdoor = orig_outdoor.replacen(
        "const HEIGHT_BLEND_WEIGHT: f32 = 0.45;",
        "const HEIGHT_BLEND_WEIGHT: f32 = 0.65;",
        1,
    );
    assert_ne!(mod_outdoor, orig_outdoor, "outdoor.wgsl replacement must match");
    std::fs::write(&outdoor_path, &mod_outdoor)?;

    let surface_path = shader_dir.join("surface.wgsl");
    let orig_surface = std::fs::read_to_string(&surface_path)?;
    let mod_surface = orig_surface.replacen(
        "let crevice = saturate(1.0 - ao) * 0.32",
        "let crevice = saturate(1.0 - ao) * 0.52",
        1,
    );
    assert_ne!(mod_surface, orig_surface, "surface.wgsl replacement must match");
    std::fs::write(&surface_path, &mod_surface)?;

    let reload = res.dispatch("reload", &json!({"world": false, "shaders": true}))?;
    assert_eq!(reload["ok"], true, "WGSL hot reload failed: {reload}");

    let hot_wgsl_png = out_dir.join("03_hot_wgsl_edited.png");
    let cap_hot_wgsl = res.dispatch(
        "capture",
        &json!({
            "camera": "knoll",
            "out": hot_wgsl_png.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": false
        }),
    )?;
    let hot_wgsl_hash = cap_hot_wgsl["pixel_sha256"].as_str().unwrap().to_owned();
    res.release_gpu();
    drop(res);

    // 4. Cold-start parity for uniform edit (original shaders, after.world.json).
    let cold_after_png = out_dir.join("04_cold_after_0118c.png");
    let mut cold_after = ResidentSession::new();
    cold_after.dispatch(
        "load_world",
        &json!({"path": after_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_cold_after = cold_after.dispatch(
        "capture",
        &json!({
            "camera": "knoll",
            "out": cold_after_png.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    let cold_after_hash = cap_cold_after["pixel_sha256"].as_str().unwrap().to_owned();
    assert_eq!(
        cold_after_hash, hot_after_hash,
        "hot terrain-blend uniform edit must be pixel-identical to cold start"
    );
    cold_after.release_gpu();
    drop(cold_after);

    // 5. Cold-start parity for WGSL edit (modified outdoor.wgsl + surface.wgsl, after.world.json).
    let cold_wgsl_png = out_dir.join("05_cold_wgsl_edited.png");
    let mut cold_wgsl = ResidentSession::new();
    cold_wgsl.dispatch(
        "load_world",
        &json!({
            "path": after_path.to_str().unwrap(),
            "samples": 1,
            "shader_dir": shader_dir.to_str().unwrap()
        }),
    )?;
    let cap_cold_wgsl = cold_wgsl.dispatch(
        "capture",
        &json!({
            "camera": "knoll",
            "out": cold_wgsl_png.to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0,
            "check_shaders": true
        }),
    )?;
    let cold_wgsl_hash = cap_cold_wgsl["pixel_sha256"].as_str().unwrap().to_owned();
    assert_eq!(
        cold_wgsl_hash, hot_wgsl_hash,
        "hot WGSL reload of outdoor.wgsl + surface.wgsl must be pixel-identical to cold start"
    );
    cold_wgsl.release_gpu();
    drop(cold_wgsl);

    std::fs::write(
        out_dir.join("terrain_blend_parity.json"),
        serde_json::to_vec_pretty(&json!({
            "ok": true,
            "before_sha256": before_hash,
            "hot_after_sha256": hot_after_hash,
            "cold_after_sha256": cold_after_hash,
            "uniform_hot_eq_cold": hot_after_hash == cold_after_hash,
            "hot_wgsl_sha256": hot_wgsl_hash,
            "cold_wgsl_sha256": cold_wgsl_hash,
            "wgsl_hot_eq_cold": hot_wgsl_hash == cold_wgsl_hash
        }))?,
    )?;
    Ok(())
}
