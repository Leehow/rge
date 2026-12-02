//! GPU hot-edit == cold-start parity tests for `atmosphere.valley_fog` and
//! `atmosphere.scattering.sun_shafts` (including on/off toggles, pure numeric UniformOnly edits,
//! and structural steps/resolution rebuilds) across 1x and 4x MSAA.
//!
//! Marked `#[ignore]` so `--no-gpu` CPU runs skip it. Run on GPU host:
//!   cargo test -p agf-client --test volfog_hot_gpu -- --ignored --nocapture
use agf_client::resident_session::ResidentSession;
use anyhow::Result;
use serde_json::{Value, json};
use std::path::Path;

fn cold_capture_hash(world_json: &Value, dir: &Path, tag: &str, samples: u32) -> Result<String> {
    let world_path = dir.join(format!("cold_{tag}_{samples}x.world.json"));
    let out_path = dir.join(format!("cold_{tag}_{samples}x.png"));
    std::fs::write(&world_path, serde_json::to_vec_pretty(world_json)?)?;
    let mut cold = ResidentSession::new();
    cold.dispatch(
        "load_world",
        &json!({"path": world_path.to_str().unwrap(), "samples": samples}),
    )?;
    let cap = cold.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_path.to_str().unwrap(),
            "size": [320, 180],
            "samples": samples,
            "warmup": 0
        }),
    )?;
    let hash = cap["pixel_sha256"].as_str().unwrap().to_owned();
    cold.release_gpu();
    Ok(hash)
}

fn hot_capture_hash(res: &mut ResidentSession, dir: &Path, tag: &str, samples: u32) -> Result<String> {
    let out_path = dir.join(format!("hot_{tag}_{samples}x.png"));
    let cap = res.dispatch(
        "capture",
        &json!({
            "camera": "cam0",
            "out": out_path.to_str().unwrap(),
            "size": [320, 180],
            "samples": samples,
            "warmup": 0
        }),
    )?;
    Ok(cap["pixel_sha256"].as_str().unwrap().to_owned())
}

fn base_world_json() -> Value {
    json!({
        "schema": "agf-world/0.1",
        "id": "volfog-hot-parity",
        "terrain": {
            "size_m": 256,
            "resolution": 65,
            "seed": 42,
            "base_height_m": 12,
            "noise": [{"kind": "fbm", "frequency_per_km": 4, "amplitude_m": 14, "octaves": 3}],
            "water_level_m": 4
        },
        "sky": {"preset": "day", "sun_elevation_deg": 28},
        "cameras": [
            {"name": "cam0", "eye": [0, null, 70], "target": [0, 18, -40], "fov_deg": 48}
        ]
    })
}

#[test]
#[ignore = "GPU hot==cold parity test for atmosphere.valley_fog and atmosphere.scattering.sun_shafts"]
fn valley_fog_hot_edit_and_toggle_match_cold_start() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = base_world_json();
    let world_path = tmp.path().join("base_valley.world.json");
    std::fs::write(&world_path, serde_json::to_vec_pretty(&base)?)?;

    for samples in [1u32, 4u32] {
        let mut res = ResidentSession::new();
        res.dispatch(
            "load_world",
            &json!({"path": world_path.to_str().unwrap(), "samples": samples}),
        )?;
        let off_hash = hot_capture_hash(&mut res, tmp.path(), "valley_off", samples)?;

        // 1. Toggle valley_fog ON (structural -> terrain_cached) == cold start.
        let vf_on = json!({
            "enabled": true,
            "base_height_m": 20.0,
            "scale_height_m": 30.0,
            "extinction_per_m": 0.004,
            "start_m": 10.0,
            "anisotropy": 0.4
        });
        let r_on = res.dispatch(
            "set",
            &json!({"patch": {"atmosphere": {"valley_fog": &vf_on}}}),
        )?;
        assert_eq!(r_on["tier"], "terrain_cached");
        let hot_on = hot_capture_hash(&mut res, tmp.path(), "valley_on", samples)?;
        assert_ne!(hot_on, off_hash, "{samples}×: valley_fog ON must change pixels");

        let mut expected_on = base.clone();
        expected_on["atmosphere"] = json!({"valley_fog": vf_on});
        let cold_on = cold_capture_hash(&expected_on, tmp.path(), "valley_on", samples)?;
        assert_eq!(hot_on, cold_on, "{samples}×: valley_fog ON hot != cold");

        // 2. Pure numeric edit (extinction_per_m -> uniform_only) == cold start.
        let r_num = res.dispatch(
            "set",
            &json!({"path": "atmosphere.valley_fog.extinction_per_m", "value": 0.008}),
        )?;
        assert_eq!(r_num["tier"], "uniform_only");
        let hot_num = hot_capture_hash(&mut res, tmp.path(), "valley_num", samples)?;
        assert_ne!(hot_num, hot_on, "{samples}×: valley_fog numeric edit must change pixels");

        let mut expected_num = expected_on.clone();
        expected_num["atmosphere"]["valley_fog"]["extinction_per_m"] = json!(0.008);
        let cold_num = cold_capture_hash(&expected_num, tmp.path(), "valley_num", samples)?;
        assert_eq!(hot_num, cold_num, "{samples}×: valley_fog numeric hot != cold");

        // 3. Toggle OFF and compare with both the initial frame and an independent cold OFF.
        let r_off = res.dispatch(
            "set",
            &json!({"path": "atmosphere.valley_fog.enabled", "value": false}),
        )?;
        assert_eq!(r_off["tier"], "terrain_cached");
        let hot_back_off = hot_capture_hash(&mut res, tmp.path(), "valley_back_off", samples)?;
        assert_eq!(hot_back_off, off_hash, "{samples}×: valley_fog OFF toggle did not restore baseline");
        res.release_gpu();
        expected_num["atmosphere"]["valley_fog"]["enabled"] = json!(false);
        let cold_off = cold_capture_hash(&expected_num, tmp.path(), "valley_off", samples)?;
        assert_eq!(hot_back_off, cold_off, "{samples}×: valley_fog OFF hot != cold");
        eprintln!("{samples}× valley_fog hot==cold parity PASS (ON, numeric UniformOnly, OFF)");
    }
    Ok(())
}

#[test]
#[ignore = "GPU hot==cold parity test for atmosphere.valley_fog and atmosphere.scattering.sun_shafts"]
fn sun_shafts_hot_edit_and_toggle_match_cold_start() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = base_world_json();
    let world_path = tmp.path().join("base_shafts.world.json");
    std::fs::write(&world_path, serde_json::to_vec_pretty(&base)?)?;

    for samples in [1u32, 4u32] {
        let mut res = ResidentSession::new();
        res.dispatch(
            "load_world",
            &json!({"path": world_path.to_str().unwrap(), "samples": samples}),
        )?;
        let off_hash = hot_capture_hash(&mut res, tmp.path(), "shafts_off", samples)?;

        // 1. Toggle sun_shafts ON (structural -> terrain_cached) == cold start.
        let sh_on = json!({
            "enabled": true,
            "method": "world_space",
            "steps": 40,
            "resolution": "half",
            "absorption": 0.08,
            "scattering": 0.35,
            "density_factor": 0.012,
            "base_height_m": 0.0,
            "scale_height_m": 80.0,
            "max_distance_m": 140.0,
            "anisotropy": 0.5,
            "light_intensity": 1.5,
            "jitter": 1.0
        });
        let r_on = res.dispatch(
            "set",
            &json!({"patch": {"atmosphere": {"scattering": {"sun_shafts": &sh_on}}}}),
        )?;
        assert_eq!(r_on["tier"], "terrain_cached");
        let hot_on = hot_capture_hash(&mut res, tmp.path(), "shafts_on", samples)?;
        assert_ne!(hot_on, off_hash, "{samples}×: sun_shafts ON must change pixels");

        let mut expected_on = base.clone();
        expected_on["atmosphere"] = json!({"scattering": {"sun_shafts": sh_on}});
        let cold_on = cold_capture_hash(&expected_on, tmp.path(), "shafts_on", samples)?;
        assert_eq!(hot_on, cold_on, "{samples}×: sun_shafts ON hot != cold");

        // Exercise the actual OFF → half-res ON → OFF sequence before switching pipelines.
        let set_enabled = |res: &mut ResidentSession, enabled| {
            res.dispatch(
                "set",
                &json!({"path": "atmosphere.scattering.sun_shafts.enabled", "value": enabled}),
            )
        };
        assert_eq!(set_enabled(&mut res, false)?["tier"], "terrain_cached");
        let hot_half_off = hot_capture_hash(&mut res, tmp.path(), "shafts_half_off", samples)?;
        let mut expected_half_off = expected_on.clone();
        expected_half_off["atmosphere"]["scattering"]["sun_shafts"]["enabled"] = json!(false);
        let cold_half_off = cold_capture_hash(&expected_half_off, tmp.path(), "shafts_half_off", samples)?;
        assert_eq!(hot_half_off, cold_half_off, "{samples}×: half-res sun_shafts OFF hot != cold");
        assert_eq!(hot_half_off, off_hash, "{samples}×: half-res sun_shafts OFF did not restore baseline");
        assert_eq!(set_enabled(&mut res, true)?["tier"], "terrain_cached");
        let hot_back_on = hot_capture_hash(&mut res, tmp.path(), "shafts_back_on", samples)?;
        assert_eq!(hot_back_on, cold_on, "{samples}×: half-res sun_shafts ON changed after reuse");

        // 2. Pure numeric edit (light_intensity -> uniform_only) == cold start.
        let r_num = res.dispatch(
            "set",
            &json!({"path": "atmosphere.scattering.sun_shafts.light_intensity", "value": 3.0}),
        )?;
        assert_eq!(r_num["tier"], "uniform_only");
        let hot_num = hot_capture_hash(&mut res, tmp.path(), "shafts_num", samples)?;
        assert_ne!(hot_num, hot_on, "{samples}×: sun_shafts numeric edit must change pixels");

        let mut expected_num = expected_on.clone();
        expected_num["atmosphere"]["scattering"]["sun_shafts"]["light_intensity"] = json!(3.0);
        let cold_num = cold_capture_hash(&expected_num, tmp.path(), "shafts_num", samples)?;
        assert_eq!(hot_num, cold_num, "{samples}×: sun_shafts numeric hot != cold");

        // 3. Structural edit (steps + resolution -> terrain_cached) == cold start.
        let r_struct = res.dispatch(
            "set",
            &json!({
                "patch": {
                    "atmosphere": {
                        "scattering": {
                            "sun_shafts": {"steps": 64, "resolution": "full"}
                        }
                    }
                }
            }),
        )?;
        assert_eq!(r_struct["tier"], "terrain_cached");
        let hot_struct = hot_capture_hash(&mut res, tmp.path(), "shafts_struct", samples)?;

        let mut expected_struct = expected_num.clone();
        expected_struct["atmosphere"]["scattering"]["sun_shafts"]["steps"] = json!(64);
        expected_struct["atmosphere"]["scattering"]["sun_shafts"]["resolution"] = json!("full");
        let cold_struct = cold_capture_hash(&expected_struct, tmp.path(), "shafts_struct", samples)?;
        assert_eq!(hot_struct, cold_struct, "{samples}×: sun_shafts structural hot != cold");

        // 4. Toggle sun_shafts OFF (structural -> terrain_cached) == original OFF baseline.
        let r_off = set_enabled(&mut res, false)?;
        assert_eq!(r_off["tier"], "terrain_cached");
        let hot_back_off = hot_capture_hash(&mut res, tmp.path(), "shafts_back_off", samples)?;
        assert_eq!(hot_back_off, off_hash, "{samples}×: sun_shafts OFF toggle did not restore baseline");
        res.release_gpu();
        expected_struct["atmosphere"]["scattering"]["sun_shafts"]["enabled"] = json!(false);
        let cold_off = cold_capture_hash(&expected_struct, tmp.path(), "shafts_full_off", samples)?;
        assert_eq!(hot_back_off, cold_off, "{samples}×: full-res sun_shafts OFF hot != cold");
        eprintln!("{samples}× sun_shafts hot==cold parity PASS (ON, numeric UniformOnly, structural, OFF)");
    }
    Ok(())
}
