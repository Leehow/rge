use agf_assets::world::load_world_bytes;
use agf_client::{
    resident_session::ResidentSession,
    world_builder,
    world_digest::world_digest,
    world_hot::{RebuildTier, classify_world_diff},
};
use anyhow::Result;
use serde_json::{Value, json};

fn fixture() -> Value {
    json!({
        "schema": "agf-world/0.1", "id": "river-fixture",
        "terrain": {
            "size_m": 128, "resolution": 129, "seed": 42, "base_height_m": 9.0,
            "river": {
                "centerline_m": [[-24.0, 0.0], [0.0, 0.0], [24.0, 0.0]],
                "level_m": 6.0, "half_width_m": 4.0, "depth_m": 2.0,
                "bank_width_m": 3.0, "flow_mps": 1.3, "flow_cues": false,
                "rapids": [[0.0, 0.0, 1.5]],
                "bank_vegetation": {"width_m": 2.0, "density_mul": 0.5, "height_mul": 0.6},
                "stones": {
                    "bank_spacing_m": 3.2, "bank_height_m": [0.65, 1.55],
                    "pebble_density_per_100m2": 28.0, "pebble_height_m": [0.14, 0.42], "seed": 106
                }
            }
        }
    })
}

#[test]
fn river_every_descriptor_edit_is_terrain_cached() -> Result<()> {
    let a = fixture();
    let base = load_world_bytes(&serde_json::to_vec(&a)?)?;
    for (path, value) in [
        ("centerline_m", json!([[-24.0, 0.0], [24.0, 0.0]])),
        ("centerline_m/1/0", json!(2.0)),
        ("centerline_m/1/1", json!(2.0)),
        ("level_m", json!(6.5)),
        ("half_width_m", json!(5.0)),
        ("depth_m", json!(2.5)),
        ("bank_width_m", json!(3.5)),
        ("flow_mps", json!(2.0)),
        ("flow_cues", json!(true)),
        ("rapids", json!([[0.0, 0.0, 1.5], [8.0, 0.0, 1.5]])),
        ("rapids", json!([])),
        ("rapids/0/0", json!(1.0)),
        ("rapids/0/1", json!(1.0)),
        ("rapids/0/2", json!(2.0)),
        ("bank_vegetation", Value::Null),
        ("bank_vegetation/width_m", json!(2.5)),
        ("bank_vegetation/density_mul", json!(0.4)),
        ("bank_vegetation/height_mul", json!(0.7)),
        ("stones", Value::Null),
        ("stones/bank_spacing_m", json!(3.5)),
        ("stones/bank_height_m/0", json!(0.8)),
        ("stones/bank_height_m/1", json!(1.7)),
        ("stones/pebble_density_per_100m2", json!(35.0)),
        ("stones/pebble_height_m/0", json!(0.20)),
        ("stones/pebble_height_m/1", json!(0.50)),
        ("stones/seed", json!(42)),
        ("", Value::Null),
    ] {
        let mut b = a.clone();
        let pointer = if path.is_empty() {
            "/terrain/river".to_owned()
        } else {
            format!("/terrain/river/{path}")
        };
        if value.is_null() {
            // An omitted optional property is valid in a world file; JSON null is not.
            let (parent, field) = pointer.rsplit_once('/').unwrap();
            let removed = b
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(removed.is_some(), "{pointer}");
        } else {
            *b.pointer_mut(&pointer).unwrap() = value;
        }
        let changed = load_world_bytes(&serde_json::to_vec(&b)?)?;
        for (from, to) in [(&base, &changed), (&changed, &base)] {
            let plan = classify_world_diff(from, to);
            assert_eq!(plan.tier, RebuildTier::TerrainCached, "{pointer}");
            assert_eq!(plan.changed_fields, ["terrain"], "{pointer}");
        }
    }
    let mut defaulted = a;
    let river = defaulted["terrain"]["river"].as_object_mut().unwrap();
    river.remove("flow_cues");
    river.insert("stones".into(), json!({}));
    let same = load_world_bytes(&serde_json::to_vec(&defaulted)?)?;
    assert_eq!(classify_world_diff(&base, &same).tier, RebuildTier::None);
    Ok(())
}

#[test]
fn river_resident_a_b_a_and_remove_restore_equal_cold() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let a = fixture();
    let mut b = a.clone();
    let br = &mut b["terrain"]["river"];
    br["centerline_m"][1][1] = json!(3.0);
    br["half_width_m"] = json!(5.0);
    br["flow_mps"] = json!(2.8);
    br["stones"]["seed"] = json!(42);
    let mut off = a.clone();
    off["terrain"].as_object_mut().unwrap().remove("river");

    let a_path = tmp.path().join("loaded.world.json");
    std::fs::write(&a_path, serde_json::to_vec(&a)?)?;
    let mut session = ResidentSession::new();
    let loaded = session.dispatch("load_world", &json!({"path": a_path}))?;
    let cold = |desc: &Value| -> Result<_> {
        // Independent world-bundle build, with the same world ID, file directory and options.
        let desc = load_world_bytes(&serde_json::to_vec(desc)?)?;
        world_builder::build_world_in(desc, None, tmp.path())
    };
    let a_cold = cold(&a)?;
    let b_cold = cold(&b)?;
    let off_cold = cold(&off)?;
    let ad = world_digest(&a_cold.world);
    let bd = world_digest(&b_cold.world);
    let od = world_digest(&off_cold.world);
    let wet = |w: &world_builder::WorldBundle| {
        w.world
            .outdoor
            .heightfield
            .as_ref()
            .unwrap()
            .river_wetness
            .as_ref()
            .map(|r| r.mask.clone())
    };
    assert_ne!(ad["outdoor"], bd["outdoor"]);
    assert_ne!(ad["all"], od["all"]);
    assert_ne!(wet(&a_cold), wet(&b_cold));
    assert!(wet(&off_cold).is_none());
    assert!(off_cold.world.outdoor.river_water.is_none());
    assert_ne!(
        a_cold.world.outdoor.river_water,
        b_cold.world.outdoor.river_water
    );
    assert!(
        a_cold.stats["scatter"]["river_stone_placements"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        b_cold.stats["scatter"]["river_stone_placements"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(loaded["world_digest"], ad["all"]);

    for (next, digest) in [(&b, &bd), (&a, &ad), (&off, &od), (&a, &ad)] {
        let report = if next == &off {
            session.dispatch("set", &json!({"patch": {"terrain": {"river": null}}}))?
        } else {
            session.dispatch(
                "set",
                &json!({"path": "terrain.river", "value": next["terrain"]["river"]}),
            )?
        };
        assert_eq!(report["tier"], "terrain_cached");
        assert_eq!(report["changed_fields"], json!(["terrain"]));
        assert_eq!(report["terrain_cache_hit"], true);
        let status = session.status();
        assert_eq!(status["world_digest"], digest["all"]);
        assert_eq!(status["gpu_ticket_held"], false);
    }
    Ok(())
}
