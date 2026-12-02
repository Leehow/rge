//! CPU + GPU tests for `trees.foliage_lighting` world parsing, diff classification, and hot==cold parity.
use agf_assets::world::load_world_bytes;
use agf_client::{
    outdoor_world::TimeOfDay,
    world_builder::build_world,
    world_hot::{RebuildTier, classify_world_diff},
};
use anyhow::Result;
use serde_json::json;

fn minimal_world_json(foliage_lighting: Option<serde_json::Value>) -> serde_json::Value {
    let mut w = json!({
        "schema": "agf-world/0.1",
        "id": "foliage-light-test",
        "terrain": {
            "size_m": 256,
            "resolution": 65,
            "seed": 7,
            "base_height_m": 8,
            "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 6, "octaves": 2}],
            "water_level_m": 2
        },
        "sky": {"preset": "day", "sun_elevation_deg": 35},
        "cameras": [
            {"name": "cam0", "eye": [0, null, 24], "target": [0, 10, 0], "fov_deg": 45}
        ]
    });
    if let Some(fl) = foliage_lighting {
        w["trees"] = json!({"foliage_lighting": fl});
    }
    w
}

#[test]
fn trees_foliage_lighting_defaults_off_validates_and_is_not_noop_in_world_diff() -> Result<()> {
    let off_desc = load_world_bytes(&serde_json::to_vec(&minimal_world_json(None))?)?;
    let mut off_bundle = build_world(off_desc.clone(), None)?;
    assert!(!off_bundle.world.lighting_ext.atmosphere.foliage_lighting.enabled);

    let on_desc = load_world_bytes(&serde_json::to_vec(&minimal_world_json(Some(json!({
        "enabled": true,
        "transmission_strength": 2.4,
        "transmission_tint": [1.8, 1.35, 0.2],
        "canopy_sky_up_bias": 0.6
    }))))?)?;

    let plan = classify_world_diff(&off_desc, &on_desc);
    assert_eq!(plan.tier, RebuildTier::UniformOnly);
    assert_eq!(plan.changed_fields, ["trees.foliage_lighting"]);
    assert_eq!(classify_world_diff(&on_desc, &off_desc).tier, RebuildTier::UniformOnly);
    assert_eq!(classify_world_diff(&on_desc, &on_desc).tier, RebuildTier::None);

    let mut structural_desc = on_desc.clone();
    structural_desc.trees.as_mut().unwrap().variants += 1;
    let structural = classify_world_diff(&off_desc, &structural_desc);
    assert_eq!(structural.tier, RebuildTier::TerrainCached);
    assert!(structural.changed_fields.contains(&"trees"));

    let mut on_bundle = build_world(on_desc, None)?;
    assert!(on_bundle.world.lighting_ext.atmosphere.foliage_lighting.enabled);
    assert!((on_bundle.world.lighting_ext.atmosphere.foliage_lighting.transmission_strength - 2.4).abs() < 1e-6);
    assert!((on_bundle.world.lighting_ext.atmosphere.foliage_lighting.canopy_sky_up_bias - 0.6).abs() < 1e-6);

    // Switching time of day must preserve foliage_lighting on lighting_ext.atmosphere.
    on_bundle.world.set_time_of_day(TimeOfDay::GoldenHour);
    assert!(on_bundle.world.lighting_ext.atmosphere.foliage_lighting.enabled);
    assert!((on_bundle.world.lighting_ext.atmosphere.foliage_lighting.transmission_strength - 2.4).abs() < 1e-6);

    // Unchanged OFF world keeps disabled after time-of-day switch too.
    off_bundle.world.set_time_of_day(TimeOfDay::GoldenHour);
    assert!(!off_bundle.world.lighting_ext.atmosphere.foliage_lighting.enabled);

    // Invalid ranges rejected.
    let bad = minimal_world_json(Some(json!({"enabled": true, "transmission_distortion": 1.5})));
    assert!(load_world_bytes(&serde_json::to_vec(&bad)?).is_err());
    let bad2 = minimal_world_json(Some(json!({"enabled": true, "canopy_shell_power": 0.1})));
    assert!(load_world_bytes(&serde_json::to_vec(&bad2)?).is_err());
    Ok(())
}

#[test]
fn foliage_lighting_uniform_edit_keeps_world_geometry_resident() -> Result<()> {
    use agf_client::world_hot::HotWorld;
    use std::sync::Arc;

    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("base.world.json");
    std::fs::write(&path, serde_json::to_vec(&minimal_world_json(None))?)?;
    let mut hot = HotWorld::load_file(path, None)?;
    let outdoor = hot.bundle.world.outdoor.clone();
    let shapes = hot.bundle.world.scene.shapes.clone();
    let mut lighting = hot.bundle.world.lighting_ext.clone();

    for value in [json!({"enabled": true}), json!({"enabled": false}), json!(null)] {
        let enabled = value["enabled"].as_bool().unwrap_or_default();
        let report = hot.apply_merge_patch(json!({"trees": {"foliage_lighting": value}}))?;
        assert_eq!(report.tier, RebuildTier::UniformOnly);
        assert_eq!(report.changed_fields, ["trees.foliage_lighting"]);
        assert!(report.rebuilt_scatter_rules.is_empty());
        assert!(report.terrain_cache_hit.is_none());
        assert!(Arc::ptr_eq(&hot.bundle.world.outdoor, &outdoor));
        assert!(Arc::ptr_eq(&hot.bundle.world.scene.shapes, &shapes));
        let after = &hot.bundle.world.lighting_ext;
        assert_eq!(after.atmosphere.foliage_lighting.enabled, enabled);
        lighting.atmosphere.foliage_lighting = after.atmosphere.foliage_lighting;
        assert_eq!(&lighting, after);
    }
    Ok(())
}

#[test]
#[ignore = "GPU test: run on leehowpc to verify hot world edit == cold start pixels"]
fn foliage_lighting_hot_world_edit_matches_cold_start_pixels() -> Result<()> {
    use agf_client::resident_session::ResidentSession;

    let tmp = tempfile::tempdir()?;
    let mut base_json = minimal_world_json(None);
    base_json["scatter"] = json!([{
        "id": "oak-test",
        "source": {"generator": "tree", "params": {"species": "oak"}},
        "density_per_ha": 80,
        "region_m": [-16, -10, 16, 10],
        "constraints": {"min_distance_m": 6}
    }]);
    let base_path = tmp.path().join("base.world.json");
    std::fs::write(&base_path, serde_json::to_vec_pretty(&base_json)?)?;

    fn capture(
        session: &mut ResidentSession,
        out: &std::path::Path,
    ) -> Result<serde_json::Value> {
        let result = session.dispatch(
            "capture",
            &json!({
                "camera": "cam0",
                "out": out.to_str().unwrap(),
                "size": [320, 240],
                "samples": 1,
                "warmup": 0
            }),
        )?;
        let sha = result["pixel_sha256"].as_str().expect("capture pixel hash");
        assert_eq!(sha.len(), 64);
        Ok(result["pixel_sha256"].clone())
    }

    let mut hot = ResidentSession::new();
    hot.dispatch("load_world", &json!({"path": base_path.to_str().unwrap(), "samples": 1}))?;
    let initial_off = capture(&mut hot, &tmp.path().join("initial_off.png"))?;
    let mut captures = Vec::new();
    // Exercise both pipeline switches and a parameter-only edit while ON.
    for (name, value) in [
        ("on", json!({"enabled": true})),
        ("tuned", json!({"enabled": true, "transmission_strength": 6.0})),
        ("off", json!({"enabled": false})),
    ] {
        let report = hot.dispatch(
            "set",
            &json!({"path": "trees.foliage_lighting", "value": value}),
        )?;
        assert_eq!(report["tier"], "uniform_only");
        assert_eq!(report["changed_fields"], json!(["trees.foliage_lighting"]));
        let hash = capture(&mut hot, &tmp.path().join(format!("hot_{name}.png")))?;
        captures.push((name, value, hash));
    }
    hot.release_gpu();
    drop(hot);
    assert_ne!(initial_off, captures[0].2, "enabling foliage lighting must alter leaves");
    assert_ne!(captures[0].2, captures[1].2, "tuning transmission must reach the shader");
    assert_eq!(initial_off, captures[2].2, "disabling must restore the original pixels");

    for (name, value, hot_hash) in captures {
        let mut edited_json = base_json.clone();
        edited_json["trees"] = json!({"foliage_lighting": value});
        let edited_path = tmp.path().join(format!("{name}.world.json"));
        std::fs::write(&edited_path, serde_json::to_vec(&edited_json)?)?;
        let mut cold = ResidentSession::new();
        cold.dispatch("load_world", &json!({"path": edited_path.to_str().unwrap(), "samples": 1}))?;
        let cold_hash = capture(&mut cold, &tmp.path().join(format!("cold_{name}.png")))?;
        cold.release_gpu();
        assert_eq!(hot_hash, cold_hash, "hot/cold parity for foliage edit {name}");
    }
    Ok(())
}
