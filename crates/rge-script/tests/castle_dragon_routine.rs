//! Frame-by-frame alignment test between `examples/scripts/castle_dragon_routine.luau` and
//! `agf_core::routine::Routine::from_json(examples/worlds/castle-dragon.routine.json)`.
use agf_core::routine::Routine;
use rge_script::{ReloadOutcome, ScriptConfig, ScriptHost};
use serde_json::json;
use std::path::Path;

#[test]
fn castle_dragon_luau_routine_aligns_frame_by_frame_with_rust_routine() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let json_bytes = std::fs::read(root.join("examples/worlds/castle-dragon.routine.json")).unwrap();
    let reference = Routine::from_json(&json_bytes).unwrap();

    let script_path = root.join("examples/scripts/castle_dragon_routine.luau");
    let mut host = ScriptHost::new(ScriptConfig {
        seed: 7,
        tick_hz: 30.0,
        ..ScriptConfig::default()
    })
    .unwrap();
    host.load_file("castle_dragon", &script_path).unwrap();

    // 1. Period and timeline match identically.
    let period = host
        .call_json("castle_dragon", "period", &[])
        .unwrap()
        .as_f64()
        .unwrap() as f32;
    assert!((period - reference.period()).abs() < 1e-5, "{period} vs {}", reference.period());

    let ref_tl = reference.timeline();
    let script_tl = host.call_json("castle_dragon", "timeline", &[]).unwrap();
    let arr = script_tl.as_array().unwrap();
    assert_eq!(arr.len(), ref_tl.len());
    for (i, (ref_state, ref_start, ref_dur)) in ref_tl.iter().enumerate() {
        assert_eq!(arr[i]["state"].as_str().unwrap(), ref_state);
        assert!((arr[i]["start_s"].as_f64().unwrap() as f32 - *ref_start).abs() < 1e-5);
        assert!((arr[i]["duration_s"].as_f64().unwrap() as f32 - *ref_dur).abs() < 1e-5);
    }

    // 2. Frame-by-frame alignment across the entire 94-second loop at 30 fps (2820 frames)
    //    plus loop wrap check.
    let fps = 30.0f32;
    let total_frames = (reference.period() * fps).round() as usize;
    assert_eq!(total_frames, 2820);

    for frame in 0..=total_frames {
        let t = frame as f32 / fps;
        let expected = reference.sample(t);
        let got = host
            .call_json("castle_dragon", "sample", &[json!(f64::from(t))])
            .unwrap();

        let pos = got["position"].as_array().unwrap();
        let gx = pos[0].as_f64().unwrap() as f32;
        let gy = pos[1].as_f64().unwrap() as f32;
        let gz = pos[2].as_f64().unwrap() as f32;
        let dpos = (glam::Vec3::new(gx, gy, gz) - expected.position).length();
        assert!(dpos < 1e-4, "frame {frame} (t={t:.3}s): position diff {dpos}");

        let yaw = got["yaw"].as_f64().unwrap() as f32;
        let pitch = got["pitch"].as_f64().unwrap() as f32;
        let bank = got["bank"].as_f64().unwrap() as f32;
        let speed = got["speed"].as_f64().unwrap() as f32;
        let state_time = got["state_time"].as_f64().unwrap() as f32;
        let state_u = got["state_u"].as_f64().unwrap() as f32;

        assert!((yaw - expected.yaw).abs() < 1e-4, "frame {frame}: yaw {yaw} vs {}", expected.yaw);
        assert!((pitch - expected.pitch).abs() < 1e-4, "frame {frame}: pitch");
        assert!((bank - expected.bank).abs() < 1e-4, "frame {frame}: bank");
        assert!((speed - expected.speed).abs() < 1e-4, "frame {frame}: speed");
        assert_eq!(got["segment"].as_i64().unwrap() as usize, expected.segment + 1, "frame {frame}: segment");
        assert_eq!(got["state"].as_str().unwrap(), expected.state, "frame {frame}: state");
        assert!((state_time - expected.state_time).abs() < 1e-4, "frame {frame}: state_time");
        assert!((state_u - expected.state_u).abs() < 1e-4, "frame {frame}: state_u");
    }

    // 3. Stepping on_frame drives entity transforms, state transitions, audio cues, and hot reload.
    for _ in 0..900 {
        // 30 seconds at 30 Hz: perch (0..18s) -> takeoff (18..24s) -> flap (24..48s).
        host.tick().unwrap();
    }
    let st_before = host.module_state_json("castle_dragon").unwrap();
    assert_eq!(st_before["active_state"], json!("flap"));
    assert!(st_before["transitions"].as_u64().unwrap() >= 2);
    {
        let h = host.state();
        let dragon = h.entities.get("dragon").unwrap();
        assert_eq!(dragon.state.as_deref(), Some("flap"));
        let expected_30 = reference.sample(30.0);
        let d = (glam::Vec3::from(dragon.transform.position) - expected_30.position).length();
        assert!(d < 1e-3, "entity transform at t=30s drifted by {d} m");
        assert!(h.emitted_events.iter().any(|e| e.name == "dragon.state_changed"));
    }

    // Hot-reload mid-flight preserves orchestration counters, keeps alignment exact, and leaks 0 routines.
    let src = std::fs::read_to_string(&script_path).unwrap();
    let reload = host.reload_module("castle_dragon", &src).unwrap();
    assert!(matches!(
        reload,
        ReloadOutcome::Reloaded {
            version: 2,
            called_on_reload: true,
            ..
        }
    ));
    let reload2 = host.reload_module("castle_dragon", &src).unwrap();
    assert!(matches!(
        reload2,
        ReloadOutcome::Reloaded {
            version: 3,
            called_on_reload: true,
            ..
        }
    ));
    assert_eq!(
        host.state().routines.len(),
        1,
        "castle_dragon_routine on_reload must free old routine handle (no Arc<Routine> leak)"
    );
    let st_after = host.module_state_json("castle_dragon").unwrap();
    assert_eq!(st_after["reload_count"], json!(2));
    assert_eq!(st_after["transitions"], st_before["transitions"]);
}

#[test]
fn routine_pose_only_marks_the_latest_transform_writer() {
    let source = include_str!("../../../examples/scripts/castle_dragon_routine.luau");
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.load_module("dragon", source).unwrap();
    host.tick_at(30.0).unwrap();

    let original = host.state().entities["dragon"].clone();
    let sample = original.routine_sample.as_ref().unwrap();
    assert_eq!(sample.world_time_s, 30.0);
    assert_eq!(sample.routine_time_s, 30.0);
    assert!(host.state().routines.contains_key(&sample.handle));

    for code in [
        "rge.entity.set_routine_pose('dragon', 'invalid_handle', 4)",
        "rge.entity.set_routine_pose('dragon', 'invalid_handle', math.huge)",
    ] {
        let src = format!("local rge = require('@rge'); {code}; return true");
        assert!(host.eval_sandboxed("invalid pose", &src).is_err());
        assert_eq!(host.state().entities["dragon"], original);
    }

    for code in [
        "rge.entity.set_transform('dragon', {1, 2, 3})",
        "rge.entity.move_to('dragon', {1, 2, 3}, 10)",
        "rge.entity.despawn('dragon'); rge.entity.spawn({id = 'dragon'})",
    ] {
        let src = format!("local rge = require('@rge'); {code}; return true");
        host.eval_sandboxed("new transform writer", &src).unwrap();
        assert!(host.state().entities["dragon"].routine_sample.is_none());
        host.tick_at(30.0).unwrap();
        assert!(host.state().entities["dragon"].routine_sample.is_some());
    }
}
