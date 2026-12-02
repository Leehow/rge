//! Hot-reload classification, CPU state parity, and GPU hot==cold parity tests for `render.shadows`.
//!
//! - CPU test `render_shadows_diff_is_uniform_not_noop`: verifies every wired `render.shadows.*` leaf
//!   field classifies as `RebuildTier::UniformOnly` (never `RebuildTier::None`, `"render"` reported)
//!   and that `HotWorld` hot-edit + hot-clear produce `WorldLook` and `Realism` states identical to
//!   a cold `world_builder::build_world`.
//! - GPU test `render_shadows_hot_edit_matches_cold_start_gpu` (`#[ignore]`): verifies on a
//!   real `ResidentSession` that hot-editing `render.shadows` produces bit-for-bit identical
//!   RGBA pixels to a cold start with the same world JSON, actually changes pixels vs default
//!   off, and restores bit-for-bit identical pixels when cleared. It also compares an
//!   angle-only hot edit with a cold start. Set `AGF_HOT_RELOAD_EVIDENCE_DIR=<dir>`
//!   to retain the PNGs and `soft_shadows_hot_reload.json`.
use agf_client::resident_session::ResidentSession;
use agf_client::world_builder;
use agf_client::world_hot::{HotWorld, RebuildTier, classify_world_diff};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::PathBuf;

fn shadow_test_world() -> Value {
    json!({
        "schema": "agf-world/0.1",
        "id": "shadow-soft-hot-parity",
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
                "id": "shadow-pines",
                "source": {"generator": "tree", "params": {"species": "pine"}},
                "density_per_ha": 55,
                "region_m": [-28, -18, 28, 22],
                "constraints": {"min_distance_m": 5}
            }
        ],
        "sky": {"preset": "day", "sun_elevation_deg": 28, "sun_azimuth_deg": 55},
        "cameras": [
            {"name": "cam0", "eye": [0, null, 38], "target": [0, 14, 0], "fov_deg": 50}
        ]
    })
}

fn shadow_override_json() -> Value {
    json!({
        "enabled": true,
        "sun_angular_diameter_deg": 2.5,
        "max_blocker_distance_m": 60.0,
        "min_filter_texels": 1.0,
        "max_filter_texels": 24.0,
        "cascade_blend": 0.18,
        "shadow_distance_m": 150.0,
        "far_terrain_shadows": true,
        "far_terrain_max_distance_m": 6000.0,
        "far_terrain_softness": 1.0,
        "contact_shadows": true,
        "contact_length_m": 0.55,
        "contact_thickness_m": 0.30,
        "contact_max_distance_m": 45.0
    })
}

#[test]
fn render_shadows_diff_is_uniform_not_noop() -> Result<()> {
    let base_val = shadow_test_world();
    let base = agf_assets::world::load_world_bytes(&serde_json::to_vec(&base_val)?)?;

    let mut on_val = base_val.clone();
    on_val["render"] = json!({"shadows": shadow_override_json()});
    let on = agf_assets::world::load_world_bytes(&serde_json::to_vec(&on_val)?)?;

    let plan_on = classify_world_diff(&base, &on);
    assert_ne!(plan_on.tier, RebuildTier::None, "enabling render.shadows must not be NoOp");
    assert_eq!(plan_on.tier, RebuildTier::UniformOnly);
    assert!(plan_on.changed_fields.contains(&"render"));
    assert!(plan_on.uniform_fields_changed);

    let mut tweaked_val = on_val.clone();
    tweaked_val["render"]["shadows"]["sun_angular_diameter_deg"] = json!(0.533);
    let tweaked = agf_assets::world::load_world_bytes(&serde_json::to_vec(&tweaked_val)?)?;
    let plan_tweak = classify_world_diff(&on, &tweaked);
    assert_ne!(plan_tweak.tier, RebuildTier::None, "tuning render.shadows must not be NoOp");
    assert_eq!(plan_tweak.tier, RebuildTier::UniformOnly);
    assert!(plan_tweak.changed_fields.contains(&"render"));

    let plan_off = classify_world_diff(&on, &base);
    assert_ne!(plan_off.tier, RebuildTier::None, "clearing render.shadows must not be NoOp");
    assert_eq!(plan_off.tier, RebuildTier::UniformOnly);

    // Every wired `render.shadows.*` leaf must classify as UniformOnly (never NoOp).
    let mut empty_shadows_val = base_val.clone();
    empty_shadows_val["render"] = json!({"shadows": {}});
    let empty_shadows = agf_assets::world::load_world_bytes(&serde_json::to_vec(&empty_shadows_val)?)?;
    for (field, value) in [
        ("enabled", json!(true)),
        ("sun_angular_diameter_deg", json!(1.25)),
        ("max_blocker_distance_m", json!(80.0)),
        ("min_filter_texels", json!(1.5)),
        ("max_filter_texels", json!(20.0)),
        ("cascade_blend", json!(0.2)),
        ("shadow_distance_m", json!(180.0)),
        ("far_terrain_shadows", json!(true)),
        ("far_terrain_max_distance_m", json!(4500.0)),
        ("far_terrain_softness", json!(1.4)),
        ("contact_shadows", json!(true)),
        ("contact_length_m", json!(0.8)),
        ("contact_thickness_m", json!(0.25)),
        ("contact_max_distance_m", json!(35.0)),
    ] {
        let mut edited_val = empty_shadows_val.clone();
        edited_val["render"]["shadows"][field] = value;
        let edited = agf_assets::world::load_world_bytes(&serde_json::to_vec(&edited_val)?)?;
        let plan = classify_world_diff(&empty_shadows, &edited);
        assert_ne!(
            plan.tier,
            RebuildTier::None,
            "render.shadows.{field} change must not be NoOp"
        );
        assert_eq!(
            plan.tier,
            RebuildTier::UniformOnly,
            "render.shadows.{field} must classify as UniformOnly"
        );
        assert!(plan.changed_fields.contains(&"render"));
        assert!(plan.uniform_fields_changed);
    }

    // CPU hot==cold state parity: HotWorld uniform edit & clear match cold world_builder.
    let mut hot = HotWorld::from_desc(base.clone(), ".", None)?;
    let rep_on = hot.set_path("render.shadows", shadow_override_json())?;
    assert_eq!(rep_on.tier, RebuildTier::UniformOnly);
    let cold_on = world_builder::build_world(on.clone(), None)?;
    assert_eq!(hot.bundle.world.look, cold_on.world.look);
    assert_eq!(
        hot.bundle.world.lighting_ext.atmosphere.realism,
        cold_on.world.lighting_ext.atmosphere.realism
    );

    let rep_clear = hot.apply_merge_patch(json!({"render": {"shadows": Value::Null}}))?;
    assert_eq!(rep_clear.tier, RebuildTier::UniformOnly);
    let cold_base = world_builder::build_world(base, None)?;
    assert_eq!(hot.bundle.world.look, cold_base.world.look);
    assert_eq!(
        hot.bundle.world.lighting_ext.atmosphere.realism,
        cold_base.world.lighting_ext.atmosphere.realism
    );
    Ok(())
}

#[test]
#[ignore = "GPU parity test: run on a GPU host with --release"]
fn render_shadows_hot_edit_matches_cold_start_gpu() -> Result<()> {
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
    let base_val = shadow_test_world();
    let base_path = tmp.path().join("base.world.json");
    std::fs::write(&base_path, serde_json::to_vec_pretty(&base_val)?)?;

    // 1. Resident baseline capture (render.shadows omitted -> legacy 3x3 PCF).
    let mut resident = ResidentSession::new();
    resident.dispatch(
        "load_world",
        &json!({"path": base_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_base = resident.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_dir.join("01_base.png").to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cap_base["gpu_ticket_held"], false);
    let base_hash = cap_base["pixel_sha256"].as_str().unwrap().to_owned();

    // 2. Hot-edit render.shadows on the resident session.
    let shadow_val = shadow_override_json();
    let hot_edit = resident.dispatch(
        "set",
        &json!({"path": "render.shadows", "value": shadow_val}),
    )?;
    assert_eq!(
        hot_edit["tier"].as_str(),
        Some("uniform_only"),
        "render.shadows hot edit must classify as uniform_only, got {hot_edit}"
    );
    let cap_hot = resident.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_dir.join("02_hot_shadows.png").to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cap_hot["gpu_ticket_held"], false);
    let hot_hash = cap_hot["pixel_sha256"].as_str().unwrap().to_owned();
    assert_ne!(
        hot_hash, base_hash,
        "enabling render.shadows via hot edit must visibly change rendered pixels"
    );

    // Keep PCSS enabled and every other setting fixed while changing just the angle.
    let angle = json!(0.533);
    let angle_edit = resident.dispatch(
        "set",
        &json!({"path": "render.shadows.sun_angular_diameter_deg", "value": angle}),
    )?;
    assert_eq!(angle_edit["tier"].as_str(), Some("uniform_only"), "{angle_edit}");
    let capture_angle = |session: &mut ResidentSession, filename: &str| -> Result<String> {
        let capture = session.dispatch(
            "capture",
            &json!({
                "camera": "cam0",
                "out": out_dir.join(filename).to_str().unwrap(),
                "size": [640, 360],
                "samples": 1,
                "warmup": 0
            }),
        )?;
        assert_eq!(capture["gpu_ticket_held"], false);
        Ok(capture["pixel_sha256"].as_str().context("missing capture hash")?.to_owned())
    };
    let hot_angle_hash = capture_angle(&mut resident, "05_hot_angle.png")?;
    assert_ne!(hot_angle_hash, hot_hash, "the angle-only edit must change pixels");

    // 3. Hot-clear render.shadows and verify exact restoration to baseline.
    let clear_edit = resident.dispatch(
        "set",
        &json!({"patch": {"render": {"shadows": Value::Null}}}),
    )?;
    assert_eq!(clear_edit["tier"].as_str(), Some("uniform_only"));
    let cap_restored = resident.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_dir.join("03_restored.png").to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cap_restored["gpu_ticket_held"], false);
    let restored_hash = cap_restored["pixel_sha256"].as_str().unwrap().to_owned();
    resident.release_gpu();
    drop(resident);
    assert_eq!(
        restored_hash, base_hash,
        "clearing render.shadows via hot edit must restore baseline pixels bit-for-bit"
    );

    // 4. Cold-start ResidentSession from JSON with render.shadows set from boot.
    let mut cold_val = base_val.clone();
    cold_val["render"] = json!({"shadows": shadow_val});
    let cold_path = tmp.path().join("cold_shadows.world.json");
    std::fs::write(&cold_path, serde_json::to_vec_pretty(&cold_val)?)?;
    let mut cold = ResidentSession::new();
    cold.dispatch(
        "load_world",
        &json!({"path": cold_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cap_cold = cold.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_dir.join("04_cold_shadows.png").to_str().unwrap(),
            "size": [640, 360],
            "samples": 1,
            "warmup": 0
        }),
    )?;
    assert_eq!(cap_cold["gpu_ticket_held"], false);
    let cold_hash = cap_cold["pixel_sha256"].as_str().unwrap().to_owned();
    cold.release_gpu();
    drop(cold);

    // 5. Cold-start with exactly the same angle-only change applied to the initial ON world.
    cold_val["render"]["shadows"]["sun_angular_diameter_deg"] = angle;
    let cold_angle_path = tmp.path().join("cold_angle.world.json");
    std::fs::write(&cold_angle_path, serde_json::to_vec_pretty(&cold_val)?)?;
    let mut cold_angle = ResidentSession::new();
    cold_angle.dispatch(
        "load_world",
        &json!({"path": cold_angle_path.to_str().unwrap(), "samples": 1}),
    )?;
    let cold_angle_hash = capture_angle(&mut cold_angle, "06_cold_angle.png")?;
    cold_angle.release_gpu();

    let summary = json!({
        "base_sha256": base_hash,
        "hot_shadows_sha256": hot_hash,
        "restored_sha256": restored_hash,
        "cold_shadows_sha256": cold_hash,
        "hot_equals_cold": hot_hash == cold_hash,
        "restored_equals_base": restored_hash == base_hash,
        "hot_changed_from_base": hot_hash != base_hash,
        "angle_only_tier": angle_edit["tier"],
        "hot_angle_sha256": hot_angle_hash,
        "cold_angle_sha256": cold_angle_hash,
        "hot_angle_equals_cold": hot_angle_hash == cold_angle_hash,
        "angle_edit_changed_pixels": hot_angle_hash != hot_hash,
        "adapter": cap_cold["adapter"],
        "dx12_shader_compiler": cap_cold["dx12_shader_compiler"],
    });
    std::fs::write(
        out_dir.join("soft_shadows_hot_reload.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;

    assert_eq!(
        hot_hash, cold_hash,
        "hot-edited render.shadows capture must be pixel-identical to cold start"
    );
    assert_eq!(
        hot_angle_hash, cold_angle_hash,
        "angle-only hot edit must be pixel-identical to cold start"
    );
    Ok(())
}
