//! Integration tests for `ARCH-M2b`: `rge-script` (`ScriptHost`) bridged into `agf-client::play`.
//!
//! Pure CPU tests (no window, no GPU) verifying:
//! 1. Full 94-second (2820 frames at 30 fps / 11280 sim ticks at 120 Hz) frame-by-frame alignment
//!    between `examples/scripts/castle_dragon_routine.luau` (with JSON routine explicitly removed)
//!    and `examples/worlds/castle-dragon.routine.json` inside `agf_client::play::Session`.
//! 2. Full bidirectional bridge: input, picking, entity spawn/move_to/despawn + procedural mesh,
//!    camera override, world fields + time_of_day, UI data/patches/toasts/actions, audio queue,
//!    and disk hot-reload with atomic rollback on syntax errors.
//! 3. Deterministic replay digest equality across two independent `Session` + `ScriptBridge` runs.
//! 4. End-to-end `agf_client::play::parse` + `inspect` with `--script` on `castle-demo.play.json`.
#![cfg(feature = "script")]

use agf_assets::mesh_gen::{build_glb, preset_brazier, preset_gothic_pillar};
use agf_client::outdoor_world::TimeOfDay;
use agf_client::play::config::PlayConfig;
use agf_client::play::script_bridge::{ScriptBridge, cpu_frame_summary};
use agf_client::play::session::Session;
use agf_core::play::input::{InputRecording, RECORDING_SCHEMA, RawInput};
use glam::Vec3;
use rge_script::ReloadOutcome;
use rge_ui::UiAction;
use serde_json::json;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Build a self-contained, fast-loading synthetic play directory with real procedural GLB actors
/// (`dragon` with `castle-dragon.routine.json` and `hero`) and `dragon_orbit` / `dragon_chase`
/// cameras, so tests exercise the full `Session::load` + `build_actors` pipeline without relying
/// on external Tripo GLB packs.
fn build_synthetic_play_fixture(tmp: &Path) -> (PlayConfig, PathBuf) {
    let root = repo_root();
    let dragon_glb = build_glb(&preset_brazier(2.0)).expect("build dragon proxy glb");
    let hero_glb = build_glb(&preset_gothic_pillar(1.8)).expect("build hero proxy glb");
    std::fs::write(tmp.join("dragon.glb"), &dragon_glb.glb_bytes).unwrap();
    std::fs::write(tmp.join("hero.glb"), &hero_glb.glb_bytes).unwrap();
    std::fs::copy(
        root.join("examples/worlds/castle-dragon.routine.json"),
        tmp.join("castle-dragon.routine.json"),
    )
    .unwrap();
    std::fs::copy(
        root.join("examples/play/castle-demo.input.json"),
        tmp.join("input.json"),
    )
    .unwrap();

    let world = json!({
        "schema": "agf-world/0.1",
        "id": "synthetic-castle-dragon",
        "terrain": { "size_m": 256, "resolution": 65, "seed": 1 },
        "actors": [
            {
                "id": "dragon",
                "model": "dragon.glb",
                "position": [34.5, 20.6, -18.5],
                "size_m": 16.0,
                "pivot": "base",
                "routine": "castle-dragon.routine.json"
            },
            {
                "id": "hero",
                "model": "hero.glb",
                "position": [12.0, 0.0, -34.0],
                "size_m": 1.8,
                "pivot": "base"
            }
        ],
        "cameras": [
            {
                "name": "castle_road",
                "eye": [4.0, 14.0, 40.0],
                "target": [33.0, 22.0, -17.0],
                "fov_deg": 45.0,
                "time_of_day": 12.0
            },
            {
                "name": "dragon_orbit",
                "eye": [0.0, 60.0, 80.0],
                "target": [34.5, 20.0, -18.5],
                "fov_deg": 40.0,
                "time_of_day": 12.0,
                "rig": {
                    "kind": "orbit",
                    "actor": "dragon",
                    "distance_m": 45.0,
                    "height_m": 8.0,
                    "orbit_deg_s": 6.0
                }
            },
            {
                "name": "dragon_chase",
                "eye": [0.0, 60.0, 80.0],
                "target": [34.5, 20.0, -18.5],
                "fov_deg": 40.0,
                "time_of_day": 12.0,
                "rig": {
                    "kind": "chase",
                    "actor": "dragon",
                    "height_m": 7.0,
                    "look_ahead_s": 0.5
                }
            }
        ]
    });
    std::fs::write(
        tmp.join("world.json"),
        serde_json::to_vec_pretty(&world).unwrap(),
    )
    .unwrap();

    let play = json!({
        "schema": "agf-play/0.1",
        "world": "world.json",
        "input_map": "input.json",
        "hero": {
            "actor": "hero",
            "spawn": [12.0, -34.0],
            "yaw_deg": 55.0,
            "look_at_actor": "dragon",
            "look_at_range_m": 400.0
        },
        "camera_modes": {
            "follow": ["dragon_chase", "dragon_orbit"],
            "cinematic": ["castle_road"]
        },
        "collision": {
            "region": [-80.0, -80.0, 80.0, 80.0]
        }
    });
    let play_path = tmp.join("test.play.json");
    std::fs::write(&play_path, serde_json::to_vec_pretty(&play).unwrap()).unwrap();
    PlayConfig::load(&play_path).expect("load synthetic play config")
}

fn max_mat4_diff(a: [f32; 16], b: [f32; 16]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max)
}

#[test]
fn castle_dragon_script_aligns_with_json_routine_in_play_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_play_fixture(tmp.path());

    let mut json_session =
        Session::load(cfg.clone(), &play_dir, None, &|_| {}).expect("load json session");
    let mut script_session =
        Session::load(cfg, &play_dir, None, &|_| {}).expect("load script session");

    // Strip the JSON routine from `script_session`'s dragon actor so ONLY the Luau script can
    // drive it.
    let dragon_idx = script_session
        .dragon_actor_index()
        .expect("dragon actor loaded");
    script_session.bundle.world.actors[dragon_idx].routine = None;
    assert!(script_session.bundle.world.actors[dragon_idx].routine.is_none());

    let script_path = repo_root().join("examples/scripts/castle_dragon_routine.luau");
    let mut bridge =
        ScriptBridge::new(&mut script_session, &[script_path], 7).expect("attach script bridge");

    // Step across the entire 94-second loop at 30 fps (4 ticks per frame at 120 Hz = 2820 frames).
    let tick_hz = json_session.sim.controller.params.tick_hz;
    let ticks_per_frame = (tick_hz / 30.0).round() as u32;
    assert_eq!(ticks_per_frame, 4);
    let total_frames = 94 * 30;
    let dt_frame = ticks_per_frame as f32 / tick_hz;
    let viewport = [1280, 720];

    let mut max_pos_err = 0.0f32;
    let mut max_centre_err = 0.0f32;
    let mut max_matrix_err = 0.0f32;
    let mut max_orbit_eye_err = 0.0f32;
    let mut max_chase_eye_err = 0.0f32;
    let mut max_chase_target_err = 0.0f32;
    let chase_idx = json_session
        .cameras
        .iter()
        .position(|c| c.name == "dragon_chase")
        .unwrap();
    let mut states_seen = std::collections::BTreeSet::new();

    for frame in 1..=total_frames {
        json_session.advance_ticks(ticks_per_frame);
        bridge.advance_fixed(&mut script_session, ticks_per_frame, None);
        bridge
            .step(&mut script_session, dt_frame, [0.0, 0.0], viewport, false)
            .expect("script step");

        let t = json_session.world_t();
        assert!((t - script_session.world_t()).abs() < 1e-6);

        let a_json = &json_session.bundle.world.actors[dragon_idx];
        let a_scr = &script_session.bundle.world.actors[dragon_idx];
        assert!(a_scr.script_override().is_some(), "frame {frame}: script override missing");

        let pos_err = Vec3::from(a_json.position(t)).distance(Vec3::from(a_scr.position(t)));
        let cen_err = Vec3::from(a_json.centre(t)).distance(Vec3::from(a_scr.centre(t)));
        let sh_json = json_session.bundle.world.scene.shapes[a_json.shape_index]
            .placement
            .model
            .to_cols_array();
        let sh_scr = script_session.bundle.world.scene.shapes[a_scr.shape_index]
            .placement
            .model
            .to_cols_array();
        let mat_err = max_mat4_diff(sh_json, sh_scr);

        max_pos_err = max_pos_err.max(pos_err);
        max_centre_err = max_centre_err.max(cen_err);
        max_matrix_err = max_matrix_err.max(mat_err);

        assert!(
            pos_err < 1e-3,
            "frame {frame} (t={t:.3}s): dragon position diff {pos_err:.6} m"
        );
        assert!(
            cen_err < 1e-3,
            "frame {frame} (t={t:.3}s): dragon centre diff {cen_err:.6} m"
        );
        assert!(
            mat_err < 1e-3,
            "frame {frame} (t={t:.3}s): dragon scene model matrix diff {mat_err:.6}"
        );

        let st_json = json_session.dragon_state().expect("json dragon_state").0;
        let st_scr = script_session.dragon_state().expect("script dragon_state").0;
        assert_eq!(st_json, st_scr, "frame {frame} (t={t:.3}s): state mismatch");
        states_seen.insert(st_scr.clone());

        // Sample each second and near all segment boundaries, including the 94 s wrap.
        if frame % 30 <= 1 || frame % 30 == 29 {
            let j = json_session.cameras[chase_idx].at_time(
                json_session.world(),
                t,
                json_session.aspect,
            );
            let s = script_session.cameras[chase_idx].at_time(
                script_session.world(),
                t,
                script_session.aspect,
            );
            let eye_err = Vec3::from(j.eye).distance(Vec3::from(s.eye));
            let target_err = Vec3::from(j.target).distance(Vec3::from(s.target));
            max_chase_eye_err = max_chase_eye_err.max(eye_err);
            max_chase_target_err = max_chase_target_err.max(target_err);
            assert!(
                eye_err < 1e-2 && target_err < 1e-2 && j.fov_y_rad == s.fov_y_rad,
                "frame {frame} (t={t:.3}s): dragon_chase diff eye={eye_err:.5} target={target_err:.5}"
            );
        }

        // Check dragon_orbit follow camera and hero look-at every 30 frames (once per second).
        if frame % 30 == 0 {
            let orbit_idx = json_session
                .cameras
                .iter()
                .position(|c| c.name == "dragon_orbit")
                .unwrap();
            let c_json = json_session.cameras[orbit_idx].at_time(
                &json_session.bundle.world,
                t,
                json_session.aspect,
            );
            let c_scr = script_session.cameras[orbit_idx].at_time(
                &script_session.bundle.world,
                t,
                script_session.aspect,
            );
            let eye_err = Vec3::from(c_json.eye).distance(Vec3::from(c_scr.eye));
            let tgt_err = Vec3::from(c_json.target).distance(Vec3::from(c_scr.target));
            max_orbit_eye_err = max_orbit_eye_err.max(eye_err);
            assert!(
                eye_err < 1e-2 && tgt_err < 1e-2,
                "frame {frame} (t={t:.3}s): dragon_orbit diff eye={eye_err:.5} tgt={tgt_err:.5}"
            );
            assert_eq!(
                json_session.current_look_target().is_some(),
                script_session.current_look_target().is_some(),
                "frame {frame}: look-at presence mismatch"
            );
            if let (Some(lj), Some(ls)) = (
                json_session.current_look_target(),
                script_session.current_look_target(),
            ) {
                assert!(lj.distance(ls) < 1e-3, "frame {frame}: look-at target diff");
            }
        }
    }

    for expected in ["perch", "takeoff", "flap", "glide", "dive", "land"] {
        assert!(
            states_seen.contains(expected),
            "expected state `{expected}` in {states_seen:?}"
        );
    }
    assert!(
        script_session
            .script_audio
            .iter()
            .any(|e| e.clip_id.as_deref() == Some("dragon_takeoff")),
        "missing takeoff audio cue"
    );
    assert!(
        script_session
            .script_audio
            .iter()
            .any(|e| e.clip_id.as_deref() == Some("dragon_dive_whoosh")),
        "missing dive audio cue"
    );
    assert!(
        script_session
            .script_audio
            .iter()
            .any(|e| e.clip_id.as_deref() == Some("dragon_land_flare")),
        "missing land audio cue"
    );

    println!(
        "ARCH-M2b alignment PASS over {total_frames} frames (94s): max_pos_err={max_pos_err:.6}m max_centre_err={max_centre_err:.6}m max_matrix_err={max_matrix_err:.6} max_orbit_eye_err={max_orbit_eye_err:.6}m max_chase_eye_err={max_chase_eye_err:.6}m max_chase_target_err={max_chase_target_err:.6}m"
    );
}

#[test]
fn script_bridge_covers_input_picking_camera_world_ui_audio_and_hot_reload() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_play_fixture(tmp.path());
    let mut session = Session::load(cfg, &play_dir, None, &|_| {}).expect("load session");
    let initial_shapes = session.bundle.world.scene.shapes.len();

    let script_v1 = r#"
--!strict
local rge = require("@rge")

local M = {
    state = {
        frames = 0,
        saw_run = false,
        saw_jump_pressed = false,
        saw_ui_action = false,
        saw_pointer_x = 0,
        saw_ground_pick = false,
        obelisk_id = "",
        reload_count = 0,
    },
    on_init = function(st)
        local mesh = rge.geom.preset_mesh("obelisk", 2.0)
        st.obelisk_id = rge.entity.spawn({
            id = "script_obelisk",
            model = mesh.handle,
            position = { 2.0, 0.0, 2.0 },
        })
        rge.entity.move_to(st.obelisk_id, { 12.0, 0.0, 2.0 }, 10.0)
        rge.camera.set("director", {
            eye = { 0.0, 12.0, 25.0 },
            target = { 2.0, 2.0, 2.0 },
            fov_deg = 50.0,
        })
        rge.world.set("/clouds/coverage", 0.77)
        rge.world.set_time_of_day(18.0)
        rge.ui.set_data("hud.mode", "director")
        rge.ui.set_text("banner", "Script Active")
        rge.ui.set_visible("minimap", false)
        rge.ui.toast("Luau bridge online", 2.5)
        rge.ui.emit_action("stats_btn", "toggle_stats")
        rge.audio.set_bus_volume("sfx", 0.75)
        rge.audio.play("chime", { bus = "sfx", volume = 0.6 })
        rge.log.info("bridge v1 initialized")
    end,
    on_reload = function(old_state)
        old_state.reload_count = (old_state.reload_count or 0) + 1
        rge.ui.set_data("hud.mode", "director_v2")
        return old_state
    end,
    on_frame = function(_dt_s, _time_s, st)
        st.frames += 1
        if rge.input.held("run") then
            st.saw_run = true
        end
        if rge.input.pressed("jump") then
            st.saw_jump_pressed = true
        end
        local ptr = rge.input.pointer()
        st.saw_pointer_x = ptr[1]
        if rge.input.pick_ground(640, 360) ~= nil then
            st.saw_ground_pick = true
        end
        local actions = rge.ui.poll_actions()
        if #actions > 0 then
            st.saw_ui_action = true
        end
    end,
}
return M
"#;
    let script_path = tmp.path().join("bridge_test.luau");
    std::fs::write(&script_path, script_v1).unwrap();

    let mut bridge = ScriptBridge::new(&mut session, &[script_path.clone()], 99).unwrap();

    // Verify on_init synced procedural mesh, camera, world fields, UI, audio, and logs.
    assert_eq!(session.bundle.world.scene.shapes.len(), initial_shapes + 1);
    assert_eq!(session.mode_label(), "script:director");
    let (eye, tgt, fov) = session.camera();
    assert!((eye - Vec3::new(0.0, 12.0, 25.0)).length() < 1e-4);
    assert!((tgt - Vec3::new(2.0, 2.0, 2.0)).length() < 1e-4);
    assert!((fov.to_degrees() - 50.0).abs() < 1e-4);
    assert!((session.bundle.world.clouds.coverage - 0.77).abs() < 1e-4);
    assert_eq!(session.bundle.world.time_of_day, TimeOfDay::GoldenHour);
    assert_eq!(session.script_world_revision, 1);
    assert_eq!(session.script_ui.data.get("hud.mode"), Some(&json!("director")));
    assert_eq!(
        session.script_ui.text_overrides.get("banner").map(String::as_str),
        Some("Script Active")
    );
    assert_eq!(session.script_ui.visibility_overrides.get("minimap"), Some(&false));
    assert!(session.show_stats, "ui.emit_action('toggle_stats') should flip show_stats");
    assert_eq!(session.script_ui.toasts.len(), 1);
    assert!(session.script_audio.iter().any(|e| e.clip_id.as_deref() == Some("chime")));
    assert!(session.diagnostics.iter().any(|d| d.contains("bridge v1 initialized")));

    // The explicit pose owner takes precedence; C cannot secretly advance the Play director.
    session.push(RawInput::Key {
        code: "KeyC".into(),
        down: true,
    });

    // Feed real RawInput + incoming UiAction + pointer coordinates and step 120 ticks (1.0 s).
    session.push(RawInput::Key { code: "ShiftLeft".into(), down: true });
    session.push(RawInput::Key { code: "Space".into(), down: true });
    bridge.push_ui_actions([UiAction::Click {
        id: "confirm".into(),
        action: Some("ok".into()),
    }]);
    let dt_tick = session.tick_s();
    for _ in 0..120 {
        bridge.advance_fixed(&mut session, 1, None);
        bridge
            .step(&mut session, dt_tick, [640.0, 360.0], [1280, 720], false)
            .unwrap();
    }

    assert_eq!(session.mode, agf_client::play::session::CamMode::Player);
    assert_eq!(session.mode_label(), "script:director");
    let st = bridge.host.module_state_json("bridge_test").unwrap();
    assert_eq!(st["frames"], json!(120));
    assert_eq!(st["saw_run"], json!(true));
    assert_eq!(st["saw_jump_pressed"], json!(true));
    assert_eq!(st["saw_ui_action"], json!(true));
    assert_eq!(st["saw_pointer_x"].as_f64(), Some(640.0));
    assert_eq!(st["saw_ground_pick"], json!(true));
    // move_to moved script_obelisk from x=2 to x=12 over 1.0s at 10 m/s.
    let obelisk = bridge.host.state().entities.get("script_obelisk").unwrap().clone();
    assert!(
        (obelisk.transform.position[0] - 12.0).abs() < 1e-3,
        "obelisk x={}",
        obelisk.transform.position[0]
    );

    // Hot-reload v2 on disk: preserves `frames == 120` and increments `reload_count`.
    let script_v2 = script_v1.replace("bridge v1 initialized", "bridge v2");
    std::fs::write(&script_path, script_v2).unwrap();
    let outcomes = bridge.poll_hot_reload(&mut session);
    assert!(
        matches!(
            outcomes.as_slice(),
            [ReloadOutcome::Reloaded {
                version: 2,
                called_on_reload: true,
                ..
            }]
        ),
        "unexpected reload outcomes: {outcomes:?}"
    );
    let st2 = bridge.host.module_state_json("bridge_test").unwrap();
    assert_eq!(st2["frames"], json!(120));
    assert_eq!(st2["reload_count"], json!(1));
    assert_eq!(
        session.script_ui.data.get("hud.mode"),
        Some(&json!("director_v2"))
    );

    // Write broken syntax -> atomic rollback keeps v2 alive and session keeps stepping.
    std::fs::write(&script_path, "return { broken = ( ").unwrap();
    let rolled = bridge.poll_hot_reload(&mut session);
    assert!(
        matches!(
            rolled.as_slice(),
            [ReloadOutcome::RolledBack { version: 2, .. }]
        ),
        "expected rollback, got {rolled:?}"
    );
    session.advance_ticks(1);
    bridge
        .step(&mut session, dt_tick, [640.0, 360.0], [1280, 720], false)
        .unwrap();
    let st3 = bridge.host.module_state_json("bridge_test").unwrap();
    assert_eq!(st3["frames"], json!(121));
}

#[test]
fn script_bridge_replay_is_deterministic() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_play_fixture(tmp.path());

    let script_src = r#"
--!strict
local rge = require("@rge")
local M = {
    state = { acc = 0.0 },
    on_init = function(_st)
        rge.entity.spawn({ id = "marker", position = { 0, 5, 0 } })
    end,
    on_frame = function(_dt_s, _time_s, st)
        local mv = rge.input.move_xy()
        local jitter = rge.rng.range(-0.25, 0.25)
        st.acc += mv[1] + mv[2] + jitter
        rge.entity.set_transform("marker", { st.acc, 5.0, mv[2] * 3.0 })
        rge.ui.set_data("acc", math.floor(st.acc * 1000))
    end,
}
return M
"#;
    let script_path = tmp.path().join("det.luau");
    std::fs::write(&script_path, script_src).unwrap();

    let rec = InputRecording {
        schema: RECORDING_SCHEMA.into(),
        tick_hz: 120.0,
        events: vec![
            (0, RawInput::Key { code: "KeyW".into(), down: true }),
            (30, RawInput::Key { code: "KeyD".into(), down: true }),
            (90, RawInput::Key { code: "KeyW".into(), down: false }),
            (120, RawInput::Key { code: "KeyD".into(), down: false }),
        ],
        tail_ticks: 60,
    };

    let run_once = || {
        let mut s = Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
        let mut b = ScriptBridge::new(&mut s, &[script_path.clone()], 2026).unwrap();
        let dt_tick = s.tick_s();
        for _ in 0..rec.length_ticks() {
            s.advance_replay(1, &rec);
            b.step(&mut s, dt_tick, [100.0, 200.0], [1280, 720], false)
                .unwrap();
        }
        cpu_frame_summary(&s, Some(&b))
    };

    let a = run_once();
    let b = run_once();
    assert_eq!(a["digest_sha256"], b["digest_sha256"]);
    assert_eq!(a, b);
    assert!(a["script"]["rng_draws"].as_u64().unwrap() == rec.length_ticks());
}

#[test]
fn play_inspect_cli_script_vs_json_alignment() {
    let tmp = tempfile::tempdir().unwrap();
    let (_cfg, _play_dir) = build_synthetic_play_fixture(tmp.path());
    let play_file = tmp.path().join("test.play.json");
    let script_file = repo_root().join("examples/scripts/castle_dragon_routine.luau");
    let out_json = tmp.path().join("inspect-json.json");
    let out_script = tmp.path().join("inspect-script.json");
    let replay = repo_root().join("examples/play/dragon-chase-30s.input.json");

    let json_opts = agf_client::play::parse(&[
        play_file.to_string_lossy().into_owned(),
        "--inspect".into(),
        "--replay".into(),
        replay.to_string_lossy().into_owned(),
        "--ticks".into(),
        "3600".into(),
        "--out".into(),
        out_json.to_string_lossy().into_owned(),
    ])
    .expect("parse json inspect opts");
    let json_report = agf_client::play::inspect(&json_opts).expect("inspect json routine");

    let script_opts = agf_client::play::parse(&[
        play_file.to_string_lossy().into_owned(),
        "--inspect".into(),
        "--replay".into(),
        replay.to_string_lossy().into_owned(),
        "--ticks".into(),
        "3600".into(),
        "--script".into(),
        script_file.to_string_lossy().into_owned(),
        "--script-seed".into(),
        "7".into(),
        "--out".into(),
        out_script.to_string_lossy().into_owned(),
    ])
    .expect("parse script inspect opts");
    let script_report = agf_client::play::inspect(&script_opts).expect("inspect script routine");

    assert!(out_json.is_file() && out_script.is_file());
    assert!(json_report.get("capture").is_none() && script_report.get("capture").is_none());
    assert_eq!(json_report["world"], "synthetic-castle-dragon");
    assert_eq!(script_report["world"], "synthetic-castle-dragon");
    assert_eq!(script_report["cpu_summary"]["tick"], json!(3600));
    assert_eq!(script_report["cpu_summary"]["dragon_state"], json!("flap"));
    assert_eq!(
        script_report["scripts"]["castle_dragon_routine"]["state"]["active_state"],
        json!("flap")
    );

    let cj = &json_report["cpu_summary"]["active_camera"];
    let cs = &script_report["cpu_summary"]["active_camera"];
    assert_eq!(cj["mode"], "follow:dragon_chase");
    assert_eq!(cs["mode"], "follow:dragon_chase");
    let vec3 = |v: &serde_json::Value| {
        Vec3::from_array(std::array::from_fn(|i| v[i].as_f64().unwrap() as f32))
    };
    for field in ["eye", "target"] {
        let diff = vec3(&cj[field]).distance(vec3(&cs[field]));
        assert!(diff < 1e-2, "inspect dragon_chase {field} diff {diff:.6} m");
    }
    assert_eq!(cj["fov_deg"], cs["fov_deg"]);

    let dj = &json_report["cpu_summary"]["actors"]["dragon"];
    let ds = &script_report["cpu_summary"]["actors"]["dragon"];
    assert_eq!(dj["source"], json!("routine"));
    assert_eq!(ds["source"], json!("script"));
    assert_eq!(dj["state"], ds["state"]);
    let pj: Vec<f32> = dj["position"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    let ps: Vec<f32> = ds["position"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    let dpos = Vec3::new(pj[0], pj[1], pj[2]).distance(Vec3::new(ps[0], ps[1], ps[2]));
    assert!(dpos < 1e-4, "inspect dragon position diff {dpos} m");
    let mj: [f32; 16] = dj["model_matrix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let ms: [f32; 16] = ds["model_matrix"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let dmat = max_mat4_diff(mj, ms);
    assert!(dmat < 1e-4, "inspect dragon model matrix diff {dmat}");
}

#[test]
fn script_bridge_day_night_set_hour_and_day_cycle() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, dir) = build_synthetic_play_fixture(tmp.path());
    let mut session = Session::load(cfg, &dir, None, &|_| {}).unwrap();

    let script = r#"
local M = {
    on_init = function()
        rge.world.set_hour(22.5)
        rge.world.set_day_cycle(240.0)
        return { observed_cycle = rge.world.day_cycle() }
    end,
    on_frame = function(_dt_s, _time_s, st)
        st.last_hour = rge.world.time_of_day()
    end,
}
return M
"#;
    let script_path = tmp.path().join("day_night_bridge.luau");
    std::fs::write(&script_path, script).unwrap();

    let mut bridge = ScriptBridge::new(&mut session, &[script_path], 7).unwrap();
    assert_eq!(session.bundle.world.time_of_day, TimeOfDay::Night);
    assert!((session.bundle.world.hour - 22.5).abs() < 1e-4);
    assert!(session.bundle.world.outdoor.sky.night_factor > 0.95);
    assert!(session.bundle.world.day_cycle.enabled);
    assert!((session.bundle.world.day_cycle.day_length_s - 240.0).abs() < 1e-4);

    // Step 10 seconds of simulation (240s per 24h => +1.0 hour, 22.5 -> 23.5).
    let dt = session.tick_s();
    let ticks = (10.0 / dt).round() as usize;
    for _ in 0..ticks {
        bridge.advance_fixed(&mut session, 1, None);
        bridge
            .step(&mut session, dt, [640.0, 360.0], [1280, 720], false)
            .unwrap();
    }
    assert!(
        (session.bundle.world.hour - 23.5).abs() < 0.05,
        "expected ~23.5h after 10s, got {}",
        session.bundle.world.hour
    );
    assert_eq!(session.bundle.world.time_of_day, TimeOfDay::Night);

    // Interactive play clock keys (`T` cycles presets, `[` / `]` scrub hour smoothly).
    session.bundle.world.set_day_cycle(0.0);
    session.push(RawInput::Key {
        code: "KeyT".into(),
        down: true,
    });
    session.advance_ticks(1);
    assert_eq!(session.bundle.world.time_of_day, TimeOfDay::MistyDawn);

    let before = session.bundle.world.hour;
    session.push(RawInput::Key {
        code: "BracketRight".into(),
        down: true,
    });
    session.push(RawInput::Key {
        code: "BracketRight".into(),
        down: false,
    });
    session.advance_ticks(1);
    assert!((session.bundle.world.hour - (before + 0.5)).abs() < 1e-3);
}
