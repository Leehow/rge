//! Pure-CPU differential baseline tests for Play camera switching (ARCH-M3A A1).
//!
//! Exercises the real `Session` input path (`RawInput` -> `InputMapper` -> `PlayerSim` ->
//! `Session::after_step` -> `Session::present` / `camera()` / `pose()`) with no renderer or GPU.
//! Runs under both default features and `--features script`.

use agf_assets::mesh_gen::{build_glb, preset_brazier, preset_gothic_pillar};
use agf_client::play::camera_baseline::{
    CAMERA_BASELINE_SCHEMA, CameraBaselineTrace, PoseTolerance, TickEdge, diff_camera_baselines,
    record_live_dt_schedule, record_replay_fixed_step, record_replay_schedule,
};
use agf_client::play::config::PlayConfig;
use agf_client::play::session::{CamMode, Session};
use agf_core::play::input::{InputRecording, RawInput};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_baseline_recording() -> InputRecording {
    let path = repo_root().join("examples/play/camera-switch-baseline.input.json");
    let bytes = std::fs::read(&path).expect("read camera-switch-baseline.input.json");
    let rec: InputRecording = serde_json::from_slice(&bytes).expect("parse baseline recording");
    rec.validate().expect("validate baseline recording");
    rec
}

fn maybe_dump_trace(name: &str, trace: &CameraBaselineTrace) {
    if let Ok(raw) = std::env::var("AGF_WRITE_CAMERA_BASELINE_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let out_dir = if p.is_absolute() { p } else { repo_root().join(p) };
            std::fs::create_dir_all(&out_dir).expect("create baseline dump dir");
            let path = out_dir.join(format!("{name}.json"));
            std::fs::write(&path, serde_json::to_vec_pretty(trace).unwrap())
                .expect("write trace json");
        }
    }
}

/// Self-contained synthetic Play fixture matching `castle-demo.play.json`'s camera mode slots
/// (`2` follow cameras + `3` cinematic cameras) with procedural GLB actors and no external pack
/// dependency.
fn build_synthetic_camera_fixture(
    tmp: &Path,
    follow_modes: &[&str],
    cinematic_modes: &[&str],
) -> (PlayConfig, PathBuf) {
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
        "id": "synthetic-camera-baseline",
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
                "name": "cloud_top",
                "eye": [-60.0, 95.0, 70.0],
                "target": [18.0, 16.0, -10.0],
                "fov_deg": 42.0,
                "time_of_day": 12.0
            },
            {
                "name": "hero_castle",
                "eye": [18.0, 9.0, -48.0],
                "target": [30.0, 18.0, -15.0],
                "fov_deg": 50.0,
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
            "follow": follow_modes,
            "cinematic": cinematic_modes
        },
        "collision": {
            "region": [-80.0, -80.0, 80.0, 80.0]
        }
    });
    let play_path = tmp.join("camera-baseline.play.json");
    std::fs::write(&play_path, serde_json::to_vec_pretty(&play).unwrap()).unwrap();
    PlayConfig::load(&play_path).expect("load synthetic camera baseline config")
}

fn mixed_schedule() -> Vec<u32> {
    vec![
        0, 1, 0, 2, 0, 0, 3, 1, 2, 0, 1, 2, 0, 4, 0, 4, 4, 0, 4, 4, 4, 0, 4, 1, 0, 3, 2, 2, 0, 4,
        4, 0, 4, 4, 0,
    ]
}

#[test]
fn render_t_drives_live_camera_but_fixed_stepping_ignores_carry() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_camera_fixture(tmp.path(), &["dragon_orbit"], &[]);
    let mut session = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
    session.mode = CamMode::Follow(0);
    session.advance_ticks(120);
    let tick_s = session.tick_s();
    let world_t = session.world_t();
    assert_eq!(session.render_t(), world_t);

    session.advance(tick_s * 0.5);
    assert_eq!(session.sim.alpha(), 0.5);
    assert_eq!(session.world_t(), world_t);
    let render_t = session.render_t();
    assert!(world_t - tick_s < render_t && render_t < world_t);
    let camera = session.cameras.iter().find(|c| c.name == "dragon_orbit").unwrap();
    let sample = |t| camera.at_time(session.world(), t, session.aspect);
    let rendered = sample(render_t);
    let fixed = sample(world_t);
    assert_ne!(rendered.eye, fixed.eye);
    assert_eq!(session.camera().0.to_array(), rendered.eye);
    assert_eq!(session.camera().1.to_array(), rendered.target);

    session.advance_ticks(0);
    assert_eq!(session.sim.alpha(), 0.5);
    assert_eq!(session.render_t(), session.world_t());
    assert_eq!(session.camera().0.to_array(), fixed.eye);
    assert_eq!(session.camera().1.to_array(), fixed.target);
}

fn live_frames() -> Vec<(f32, Vec<RawInput>)> {
    vec![
        (
            0.002,
            vec![RawInput::Key {
                code: "KeyC".into(),
                down: true,
            }],
        ), // 0 ticks; KeyC queued
        (0.003, vec![]), // 0 ticks; carry=0.005 < 1/120
        (0.004, vec![]), // 1 tick (0->1); KeyC fires
        (
            0.002,
            vec![RawInput::Key {
                code: "KeyC".into(),
                down: false,
            }],
        ), // 0 ticks
        (
            0.025,
            vec![RawInput::Key {
                code: "KeyV".into(),
                down: true,
            }],
        ), // 3 ticks (1->4); Follow->Cinematic(0)
        (
            0.017,
            vec![RawInput::Key {
                code: "KeyV".into(),
                down: false,
            }],
        ), // 2 ticks (4->6)
        (
            0.017,
            vec![
                RawInput::Key {
                    code: "KeyC".into(),
                    down: true,
                },
                RawInput::Key {
                    code: "KeyV".into(),
                    down: true,
                },
            ],
        ), // 2 ticks (6->8); same-tick C+V from Cinematic(0) -> Cinematic(1) -> Player
    ]
}

#[test]
fn camera_baseline_full_cycle_and_repeat_determinism() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_camera_fixture(
        tmp.path(),
        &["dragon_chase", "dragon_orbit"],
        &["castle_road", "cloud_top", "hero_castle"],
    );
    let rec = load_baseline_recording();
    assert_eq!(rec.length_ticks(), 64);

    let run_fixed = |ticks_per_batch: u32| -> CameraBaselineTrace {
        let mut session =
            Session::load(cfg.clone(), &play_dir, None, &|_| {}).expect("load session");
        session.aspect = 16.0 / 9.0;
        record_replay_fixed_step(&mut session, &rec, ticks_per_batch)
    };

    // Repeatability: two independent Session instances produce bit-identical traces and digests.
    for ticks_per_batch in [1u32, 2, 4] {
        let a = run_fixed(ticks_per_batch);
        let b = run_fixed(ticks_per_batch);
        assert_eq!(a.schema, CAMERA_BASELINE_SCHEMA);
        assert_eq!(a.digest_sha256, b.digest_sha256, "fixed:{ticks_per_batch} digest mismatch");
        diff_camera_baselines(&a, &b, PoseTolerance::EXACT)
            .unwrap_or_else(|e| panic!("fixed:{ticks_per_batch} repeat diverged: {e}"));
        assert!(a.camera_diagnostics.is_empty());
        assert_eq!(a.resolved_follow, vec!["dragon_chase", "dragon_orbit"]);
        assert_eq!(a.resolved_cinematic, vec!["castle_road", "cloud_top", "hero_castle"]);
        for batch in &a.batches {
            assert!(batch.pose.is_finite(), "non-finite pose at batch {}", batch.batch_index);
        }
        maybe_dump_trace(&format!("synthetic-fixed{ticks_per_batch}"), &a);
    }

    // Verify exact transition sequence, active_camera_id, and camera_input handoff on fixed:1.
    let t1 = run_fixed(1);
    assert_eq!(t1.batches.len(), 64);

    // Tick 0: Player mode applies mouse look + wheel zoom.
    let b0 = &t1.batches[0];
    assert_eq!(b0.mode_before, "player");
    assert_eq!(b0.mode_after, "player");
    assert_eq!(b0.active_camera_id, "player");
    assert!(b0.camera_input_during_batch);
    assert!(b0.next_camera_input);
    let start_yaw = cfg.hero.yaw_deg.to_radians();
    let expected_turn_0 = -(40.0f32 * 0.15).to_radians();
    assert!(
        ((b0.player_orbit.yaw_rad - start_yaw) - expected_turn_0).abs() < 1e-4,
        "tick 0 mouse look should rotate player orbit yaw"
    );
    assert!(
        (b0.player_orbit.distance_m - 4.5).abs() < 1e-4,
        "tick 0 wheel zoom should shorten orbit distance from 5.0 to 4.5, got {}",
        b0.player_orbit.distance_m
    );

    // Exact expected mode transitions at key ticks (1-tick/batch).
    let expected_transitions: &[(usize, &str, &str, bool)] = &[
        (2, "follow:dragon_chase", "dragon_chase", false),
        (6, "follow:dragon_orbit", "dragon_orbit", false),
        (8, "player", "player", true),
        (12, "cinematic:castle_road", "castle_road", false),
        (16, "cinematic:cloud_top", "cloud_top", false),
        (20, "cinematic:hero_castle", "hero_castle", false),
        (24, "player", "player", true),
        (28, "follow:dragon_chase", "dragon_chase", false),
        (32, "cinematic:castle_road", "castle_road", false),
        (36, "player", "player", true),
        // Same-tick C+V at tick 40: BTreeSet order ["cycle_cinematic", "toggle_camera"]
        // takes Player -> Cinematic(0) -> Player within one after_step.
        (40, "player", "player", true),
        // Split-tick C(44) then V(45).
        (44, "follow:dragon_chase", "dragon_chase", false),
        (45, "cinematic:castle_road", "castle_road", false),
        // Held C across 48..51 fires only once at 48.
        (48, "player", "player", true),
        // Focus loss at 55 releases V, so re-press at 56 fires a fresh edge.
        (54, "cinematic:castle_road", "castle_road", false),
        (56, "cinematic:cloud_top", "cloud_top", false),
        (58, "player", "player", true),
    ];
    for &(tick, mode_after, cam_id, next_input) in expected_transitions {
        let b = &t1.batches[tick];
        assert_eq!(b.start_tick, tick as u64);
        assert_eq!(b.end_tick, tick as u64 + 1);
        assert_eq!(b.mode_after, mode_after, "tick {tick} mode_after mismatch");
        assert_eq!(b.active_camera_id, cam_id, "tick {tick} active_camera_id mismatch");
        assert_eq!(b.next_camera_input, next_input, "tick {tick} next_camera_input mismatch");
    }

    // Verify camera_input suppression on tick 3 (Follow) and tick 13 (Cinematic), and restoration
    // on tick 9 (Player).
    assert!(!t1.batches[3].camera_input_during_batch);
    assert_eq!(
        t1.batches[3].player_orbit.yaw_rad, t1.batches[2].player_orbit.yaw_rad,
        "tick 3 mouse look must be ignored in Follow mode"
    );
    assert!(t1.batches[9].camera_input_during_batch);
    let expected_turn_9 = (30.0f32 * 0.15).to_radians();
    assert!(
        ((t1.batches[9].player_orbit.yaw_rad - t1.batches[8].player_orbit.yaw_rad) - expected_turn_9)
            .abs()
            < 1e-4,
        "tick 9 mouse look must resume after returning to Player mode"
    );
    assert!(!t1.batches[13].camera_input_during_batch);
    assert_eq!(
        t1.batches[13].player_orbit.yaw_rad, t1.batches[12].player_orbit.yaw_rad,
        "tick 13 mouse look must be ignored in Cinematic mode"
    );

    // Held C across ticks 48..51 emits no edges on 49..51.
    assert_eq!(
        t1.batches[48].tick_edges,
        vec![TickEdge { tick: 48, action: "toggle_camera".into() }]
    );
    for t in 49..=51 {
        assert!(
            t1.batches[t].tick_edges.is_empty(),
            "held KeyC must not re-fire edge on tick {t}"
        );
    }

    // Distinct camera modes produce genuinely distinct eye positions (not degenerate poses).
    let distinct_modes: BTreeSet<&str> = t1.batches.iter().map(|b| b.mode_after.as_str()).collect();
    assert_eq!(distinct_modes.len(), 6, "expected 6 distinct camera modes: {distinct_modes:?}");
    let eye_player = t1.batches[0].camera.eye;
    let eye_chase = t1.batches[2].camera.eye;
    let eye_road = t1.batches[12].camera.eye;
    assert_ne!(eye_player, eye_chase);
    assert_ne!(eye_player, eye_road);
    assert_ne!(eye_chase, eye_road);

    println!(
        "ARCH-M3A A1 full-cycle PASS: fixed:1={} fixed:2={} fixed:4={}",
        &t1.digest_sha256[..16],
        &run_fixed(2).digest_sha256[..16],
        &run_fixed(4).digest_sha256[..16]
    );
}

#[test]
fn camera_baseline_same_tick_dual_key_zero_tick_and_frame_grouping() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_camera_fixture(
        tmp.path(),
        &["dragon_chase", "dragon_orbit"],
        &["castle_road", "cloud_top", "hero_castle"],
    );
    let rec = load_baseline_recording();

    let mut s1 = Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
    s1.aspect = 16.0 / 9.0;
    let t1 = record_replay_fixed_step(&mut s1, &rec, 1);

    let mut s2 = Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
    s2.aspect = 16.0 / 9.0;
    let t2 = record_replay_fixed_step(&mut s2, &rec, 2);

    // 1. Same-tick C+V at tick 40 preserves exact BTreeSet emission order in both groupings.
    assert_eq!(
        t1.batches[40].tick_edges,
        vec![
            TickEdge { tick: 40, action: "cycle_cinematic".into() },
            TickEdge { tick: 40, action: "toggle_camera".into() },
        ]
    );
    assert_eq!(t1.batches[40].mode_before, "player");
    assert_eq!(t1.batches[40].mode_after, "player");
    assert_eq!(t2.batches[20].tick_edges, t1.batches[40].tick_edges);
    assert_eq!(t2.batches[20].mode_after, "player");

    // 2. Batch-vs-tick contract (§4.2): at ticks 44..45 (C at 44, V + MouseMotion(45,0) at 45),
    // fixed:1 switches to Follow after tick 44 so tick 45 ignores mouse look, whereas fixed:2 runs
    // both ticks [44, 45] inside one batch with camera_input=true before after_step applies
    // ["toggle_camera", "cycle_cinematic"].
    assert_eq!(t1.batches[44].mode_after, "follow:dragon_chase");
    assert!(!t1.batches[45].camera_input_during_batch);
    assert_eq!(
        t1.batches[45].player_orbit.yaw_rad, t1.batches[44].player_orbit.yaw_rad,
        "fixed:1 must gate mouse look on tick 45"
    );

    let b2_22 = &t2.batches[22];
    assert_eq!((b2_22.start_tick, b2_22.end_tick), (44, 46));
    assert!(b2_22.camera_input_during_batch);
    assert_eq!(
        b2_22.tick_edges,
        vec![
            TickEdge { tick: 44, action: "toggle_camera".into() },
            TickEdge { tick: 45, action: "cycle_cinematic".into() },
        ]
    );
    assert_eq!(b2_22.mode_after, "cinematic:castle_road");
    let batch2_yaw_delta_45 =
        b2_22.player_orbit.yaw_rad - t2.batches[21].player_orbit.yaw_rad;
    let expected_turn_45 = -(45.0f32 * 0.15).to_radians();
    assert!(
        (batch2_yaw_delta_45 - expected_turn_45).abs() < 1e-4,
        "fixed:2 batch [44,46) keeps camera_input=true until after_step; delta={batch2_yaw_delta_45}"
    );
    // Likewise batch [2,4) in fixed:2 vs tick 3 in fixed:1.
    assert!(t2.batches[1].camera_input_during_batch);
    let batch2_yaw_delta_3 = t2.batches[1].player_orbit.yaw_rad - t2.batches[0].player_orbit.yaw_rad;
    let expected_turn_3 = -(60.0f32 * 0.15).to_radians();
    assert!((batch2_yaw_delta_3 - expected_turn_3).abs() < 1e-4);

    // 3. Mixed zero-tick + multi-tick replay schedule summing to 64 ticks.
    let mixed_schedule = mixed_schedule();
    assert_eq!(mixed_schedule.iter().sum::<u32>(), 64);

    let run_mixed = || {
        let mut s = Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        record_replay_schedule(&mut s, &rec, &mixed_schedule, "mixed:zero_and_multi")
    };
    let m_a = run_mixed();
    let m_b = run_mixed();
    assert_eq!(m_a.digest_sha256, m_b.digest_sha256);
    diff_camera_baselines(&m_a, &m_b, PoseTolerance::EXACT).unwrap();
    let zero_batches: Vec<_> = m_a.batches.iter().filter(|b| b.ticks_run == 0).collect();
    assert!(zero_batches.len() >= 8, "expected zero-tick batches");
    for zb in zero_batches {
        assert_eq!(zb.start_tick, zb.end_tick);
        assert!(zb.tick_edges.is_empty());
        assert!(zb.batch_applied_actions.is_empty());
        assert_eq!(zb.mode_before, zb.mode_after);
    }
    maybe_dump_trace("synthetic-mixed-zero-multi", &m_a);

    // 4. Live `Session::advance(dt)` accumulator path with sub-tick zero-tick frames and
    // multi-tick frames.
    let live_frames = live_frames();
    let run_live = || {
        let mut s = Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        record_live_dt_schedule(&mut s, &live_frames, "live_dt:subtick_and_multi")
    };
    let l_a = run_live();
    let l_b = run_live();
    assert_eq!(l_a.digest_sha256, l_b.digest_sha256);
    diff_camera_baselines(&l_a, &l_b, PoseTolerance::EXACT).unwrap();

    // Frame 0 & 1 ran 0 ticks: mode stays player, edges empty.
    assert_eq!(l_a.batches[0].ticks_run, 0);
    assert_eq!(l_a.batches[0].mode_after, "player");
    assert!(l_a.batches[0].tick_edges.is_empty());
    assert_eq!(l_a.batches[1].ticks_run, 0);
    assert_eq!(l_a.batches[1].mode_after, "player");
    // Frame 2 crosses 1 tick: queued KeyC executes at tick 0 -> follow:dragon_chase.
    assert_eq!(l_a.batches[2].ticks_run, 1);
    assert_eq!(
        l_a.batches[2].tick_edges,
        vec![TickEdge { tick: 0, action: "toggle_camera".into() }]
    );
    assert_eq!(l_a.batches[2].mode_after, "follow:dragon_chase");
    // Frame 4 runs 3 ticks: KeyV fires on tick 1 -> cinematic:castle_road.
    assert_eq!(l_a.batches[4].ticks_run, 3);
    assert_eq!(l_a.batches[4].mode_after, "cinematic:castle_road");
    // Frame 6 same-tick C+V from cinematic:castle_road -> cycle_cinematic(cloud_top) -> toggle_camera(player).
    assert_eq!(
        l_a.batches[6].tick_edges,
        vec![
            TickEdge { tick: 6, action: "cycle_cinematic".into() },
            TickEdge { tick: 6, action: "toggle_camera".into() },
        ]
    );
    assert_eq!(l_a.batches[6].mode_after, "player");
    maybe_dump_trace("synthetic-live-dt", &l_a);
}

#[test]
fn camera_baseline_missing_and_empty_cameras_negative_controls() {
    let rec = load_baseline_recording();

    // Case A: Partial missing cameras -> diagnostics emitted, valid cameras still cycle cleanly.
    {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(
            tmp.path(),
            &["missing_follow", "dragon_orbit"],
            &["missing_cine", "castle_road"],
        );
        let mut s = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        let trace = record_replay_fixed_step(&mut s, &rec, 1);
        assert_eq!(trace.resolved_follow, vec!["dragon_orbit"]);
        assert_eq!(trace.resolved_cinematic, vec!["castle_road"]);
        assert!(
            trace.camera_diagnostics.iter().any(|d| d.contains("missing_follow")),
            "expected missing_follow diagnostic: {:?}",
            trace.camera_diagnostics
        );
        assert!(
            trace.camera_diagnostics.iter().any(|d| d.contains("missing_cine")),
            "expected missing_cine diagnostic: {:?}",
            trace.camera_diagnostics
        );
        // With only 1 follow camera: C at tick 2 -> follow:dragon_orbit, C at tick 6 -> player!
        assert_eq!(trace.batches[2].mode_after, "follow:dragon_orbit");
        assert_eq!(trace.batches[6].mode_after, "player");
        maybe_dump_trace("negative-partial-missing", &trace);
    }

    // Case B: All follow cameras missing -> C from Player stays Player; V enters cinematic; C
    // from cinematic returns to Player.
    {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(
            tmp.path(),
            &["ghost_follow"],
            &["castle_road"],
        );
        let mut s = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        let trace = record_replay_fixed_step(&mut s, &rec, 1);
        assert!(trace.resolved_follow.is_empty());
        assert_eq!(trace.resolved_cinematic, vec!["castle_road"]);
        assert!(trace.camera_diagnostics.iter().any(|d| d.contains("ghost_follow")));
        // C at ticks 2, 6, 8 all stay in Player with camera_input=true.
        for t in [2usize, 3, 6, 8] {
            assert_eq!(trace.batches[t].mode_after, "player", "tick {t} should stay player");
            assert!(trace.batches[t].next_camera_input);
        }
        // V at tick 12 enters cinematic:castle_road; V at tick 16 wraps back to player.
        assert_eq!(trace.batches[12].mode_after, "cinematic:castle_road");
        assert_eq!(trace.batches[16].mode_after, "player");
        // V at tick 32 enters cinematic:castle_road, then C at tick 36 returns to player.
        assert_eq!(trace.batches[32].mode_after, "cinematic:castle_road");
        assert_eq!(trace.batches[36].mode_after, "player");
        maybe_dump_trace("negative-no-follow", &trace);
    }

    // Case C: All cinematic cameras missing -> V from Player stays Player, and V from Follow
    // stays in Follow (must NOT drop back to Player).
    {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(
            tmp.path(),
            &["dragon_chase"],
            &["ghost_cine"],
        );
        let mut s = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        let trace = record_replay_fixed_step(&mut s, &rec, 1);
        assert_eq!(trace.resolved_follow, vec!["dragon_chase"]);
        assert!(trace.resolved_cinematic.is_empty());
        assert!(trace.camera_diagnostics.iter().any(|d| d.contains("ghost_cine")));
        // C at tick 2 -> follow:dragon_chase; C at tick 6 -> player; C at tick 8 -> follow:dragon_chase.
        assert_eq!(trace.batches[2].mode_after, "follow:dragon_chase");
        assert_eq!(trace.batches[6].mode_after, "player");
        assert_eq!(trace.batches[8].mode_after, "follow:dragon_chase");
        // V at ticks 12, 16, 20, 24 while in follow:dragon_chase MUST remain follow:dragon_chase!
        for t in [12usize, 16, 20, 24] {
            assert_eq!(
                trace.batches[t].mode_after, "follow:dragon_chase",
                "missing cinematic list must preserve current Follow mode at tick {t}"
            );
        }
        // C at tick 28 returns to player, then V at tick 32 from Player must stay Player.
        assert_eq!(trace.batches[28].mode_after, "player");
        assert_eq!(trace.batches[32].mode_after, "player");
        maybe_dump_trace("negative-no-cinematic", &trace);
    }

    // Case D: No follow and no cinematic cameras configured at all -> every batch stays Player
    // with camera_input=true, while tick_edges still records every pressed C/V action.
    {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(tmp.path(), &[], &[]);
        let mut s = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
        s.aspect = 16.0 / 9.0;
        let trace = record_replay_fixed_step(&mut s, &rec, 1);
        assert!(trace.resolved_follow.is_empty());
        assert!(trace.resolved_cinematic.is_empty());
        assert!(trace.camera_diagnostics.is_empty());
        let mut total_edges = 0usize;
        for b in &trace.batches {
            assert_eq!(b.mode_after, "player", "batch {} must stay player", b.batch_index);
            assert_eq!(b.active_camera_id, "player");
            assert!(b.camera_input_during_batch);
            assert!(b.next_camera_input);
            total_edges += b.tick_edges.len();
        }
        assert!(total_edges >= 18, "expected real C/V edges recorded, got {total_edges}");
        maybe_dump_trace("negative-no-cameras", &trace);
    }
}

#[test]
fn camera_baseline_diff_detects_first_divergence() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, play_dir) = build_synthetic_camera_fixture(
        tmp.path(),
        &["dragon_chase", "dragon_orbit"],
        &["castle_road", "cloud_top", "hero_castle"],
    );
    let rec = load_baseline_recording();
    let mut s = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
    s.aspect = 16.0 / 9.0;
    let base = record_replay_fixed_step(&mut s, &rec, 1);

    // 1. Mutating an input edge reports exact batch and field.
    let mut bad_edge = base.clone();
    bad_edge.batches[2].tick_edges.clear();
    let div = diff_camera_baselines(&base, &bad_edge, PoseTolerance::DEFAULT).unwrap_err();
    assert_eq!(div.batch_index, Some(2));
    assert_eq!(div.field, "tick_edges");

    // 2. Mutating mode_after reports exact batch and field.
    let mut bad_mode = base.clone();
    bad_mode.batches[12].mode_after = "player".into();
    let div = diff_camera_baselines(&base, &bad_mode, PoseTolerance::DEFAULT).unwrap_err();
    assert_eq!(div.batch_index, Some(12));
    assert_eq!(div.field, "mode_after");

    // 3. Mutating camera_input_during_batch reports exact batch and field.
    let mut bad_input = base.clone();
    bad_input.batches[3].camera_input_during_batch = true;
    let div = diff_camera_baselines(&base, &bad_input, PoseTolerance::DEFAULT).unwrap_err();
    assert_eq!(div.batch_index, Some(3));
    assert_eq!(div.field, "camera_input_during_batch");

    // 4. Pose perturbation inside tolerance passes; outside tolerance fails at exact field.
    let mut tiny_pose = base.clone();
    tiny_pose.batches[6].pose.yaw_rad += 5e-6;
    assert!(diff_camera_baselines(&base, &tiny_pose, PoseTolerance::DEFAULT).is_ok());
    assert_eq!(
        diff_camera_baselines(&base, &tiny_pose, PoseTolerance::EXACT)
            .unwrap_err()
            .field,
        "pose.yaw_rad"
    );
    let mut big_pose = base.clone();
    big_pose.batches[6].pose.yaw_rad += 1e-3;
    let div = diff_camera_baselines(&base, &big_pose, PoseTolerance::DEFAULT).unwrap_err();
    assert_eq!(div.batch_index, Some(6));
    assert_eq!(div.field, "pose.yaw_rad");
}

#[cfg(feature = "script")]
mod scripted {
    use super::*;
    use agf_client::play::camera_baseline::{
        record_live_dt_schedule_with, record_replay_schedule_with,
    };
    use agf_client::play::script_bridge::ScriptBridge;
    use rge_script::ReloadOutcome;

    const VIEWPORT: [u32; 2] = [1280, 720];
    const FOLLOW: &[&str] = &["dragon_chase", "dragon_orbit"];
    const CINE: &[&str] = &["castle_road", "cloud_top", "hero_castle"];

    fn assert_a1(name: &str, legacy: &CameraBaselineTrace, scripted: &CameraBaselineTrace) {
        let baseline_path = repo_root()
            .join("docs/research/renders/arch-m3a/a1-baseline")
            .join(format!("{name}.json"));
        let frozen: CameraBaselineTrace =
            serde_json::from_slice(&std::fs::read(baseline_path).unwrap()).unwrap();
        diff_camera_baselines(&frozen, legacy, PoseTolerance::DEFAULT)
            .unwrap_or_else(|e| panic!("{name} legacy vs frozen: {e}"));
        diff_camera_baselines(legacy, scripted, PoseTolerance::EXACT)
            .unwrap_or_else(|e| panic!("{name} director vs legacy: {e}"));
        assert_eq!(legacy.digest_sha256, scripted.digest_sha256, "{name}");
        println!(
            "{name}: {} batches, {}",
            scripted.batches.len(),
            scripted.digest_sha256
        );
    }

    #[test]
    fn camera_director_matches_frozen_a1_for_replay_live_and_missing_choices() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(tmp.path(), FOLLOW, CINE);
        let load = || Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
        let rec = load_baseline_recording();

        let fixed = |n| vec![n; 64 / n as usize];
        for (name, label, schedule) in [
            ("synthetic-fixed1", "fixed:1", fixed(1)),
            ("synthetic-fixed2", "fixed:2", fixed(2)),
            ("synthetic-fixed4", "fixed:4", fixed(4)),
            (
                "synthetic-mixed-zero-multi",
                "mixed:zero_and_multi",
                mixed_schedule(),
            ),
        ] {
            let legacy = record_replay_schedule(&mut load(), &rec, &schedule, label);
            let mut session = load();
            let mut bridge = ScriptBridge::new(&mut session, &[], 7).unwrap();
            let scripted =
                record_replay_schedule_with(&mut session, &rec, &schedule, label, |s, n, rec| {
                    bridge.advance_fixed(s, n, Some(rec));
                    let dt = n as f32 * s.tick_s();
                    bridge.step(s, dt, [0.0; 2], VIEWPORT, false).unwrap();
                });
            assert_a1(name, &legacy, &scripted);
        }

        let frames = live_frames();
        let label = "live_dt:subtick_and_multi";
        let legacy = record_live_dt_schedule(&mut load(), &frames, label);
        let mut session = load();
        let mut bridge = ScriptBridge::new(&mut session, &[], 7).unwrap();
        let scripted = record_live_dt_schedule_with(&mut session, &frames, label, |s, dt| {
            bridge.advance(s, dt);
            bridge.step(s, dt, [0.0; 2], VIEWPORT, false).unwrap();
        });
        assert_a1("synthetic-live-dt", &legacy, &scripted);

        for (name, follow, cinematic) in [
            (
                "negative-partial-missing",
                &["missing_follow", "dragon_orbit"][..],
                &["missing_cine", "castle_road"][..],
            ),
            (
                "negative-no-follow",
                &["ghost_follow"][..],
                &["castle_road"][..],
            ),
            (
                "negative-no-cinematic",
                &["dragon_chase"][..],
                &["ghost_cine"][..],
            ),
            ("negative-no-cameras", &[][..], &[][..]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (cfg, play_dir) = build_synthetic_camera_fixture(tmp.path(), follow, cinematic);
            let load = || Session::load(cfg.clone(), &play_dir, None, &|_| {}).unwrap();
            let legacy = record_replay_schedule(&mut load(), &rec, &fixed(1), "fixed:1");
            let mut session = load();
            let bridge = ScriptBridge::new(&mut session, &[], 7).unwrap();
            let scripted = record_replay_schedule_with(
                &mut session,
                &rec,
                &fixed(1),
                "fixed:1",
                |s, n, rec| bridge.advance_fixed(s, n, Some(rec)),
            );
            assert_a1(name, &legacy, &scripted);
        }
    }

    #[test]
    fn camera_director_has_exclusive_batch_ownership_and_rolls_back_bad_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, play_dir) = build_synthetic_camera_fixture(tmp.path(), FOLLOW, CINE);
        let mut session = Session::load(cfg, &play_dir, None, &|_| {}).unwrap();
        let path = tmp.path().join("play_camera_director.luau");
        // Different policy from Rust: both C and V always choose the first cinematic camera.
        let alternate = r#"
            return { choose_camera = function(batch)
                if #batch.pressed == 0 then return batch.active end
                return { mode = "cinematic", slot = 1, id = batch.cinematic[1] }
            end }
        "#;
        std::fs::write(&path, alternate).unwrap();
        let mut bridge = ScriptBridge::new(&mut session, std::slice::from_ref(&path), 7).unwrap();
        let press = |s: &mut Session, b: &ScriptBridge, key: &str| {
            s.push(RawInput::Key {
                code: key.into(),
                down: true,
            });
            b.advance_fixed(s, 1, None);
            s.push(RawInput::Key {
                code: key.into(),
                down: false,
            });
            b.advance_fixed(s, 1, None);
        };
        press(&mut session, &bridge, "KeyC");
        assert_eq!(session.mode_label(), "cinematic:castle_road");
        assert!(!session.camera_input_enabled());

        // Syntax errors, callback validation failures, and missing export all retain v2.
        for bad in [
            "return { choose_camera = ( ",
            "return { choose_camera = function() error('broken director') end }",
            "return {}",
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(matches!(
                bridge.poll_hot_reload(&mut session).as_slice(),
                [ReloadOutcome::RolledBack { version: 2, .. }]
            ));
            press(&mut session, &bridge, "KeyV");
            assert_eq!(session.mode_label(), "cinematic:castle_road");
        }

        // Runtime failure and bogus ID after a valid probe cannot publish a cut.
        for bad_choice in [
            "error('input handler failed')",
            "return { mode = 'follow', slot = 1, id = 'ghost' }",
        ] {
            let source = format!(
                "return {{choose_camera = function(b) if #b.pressed == 0 then return b.active end {bad_choice} end}}"
            );
            std::fs::write(&path, source).unwrap();
            assert!(matches!(
                bridge.poll_hot_reload(&mut session).as_slice(),
                [ReloadOutcome::Reloaded { .. }]
            ));
            let before = session.camera();
            press(&mut session, &bridge, "KeyV");
            assert_eq!(session.camera(), before);
            assert_eq!(session.mode_label(), "cinematic:castle_road");
            assert!(
                session
                    .diagnostics
                    .last()
                    .unwrap()
                    .contains("kept active camera")
            );
        }

        std::fs::copy(
            repo_root().join("examples/scripts/play_camera_director.luau"),
            &path,
        )
        .unwrap();
        assert!(matches!(
            bridge.poll_hot_reload(&mut session).as_slice(),
            [ReloadOutcome::Reloaded { version: 5, .. }]
        ));
        press(&mut session, &bridge, "KeyV");
        assert_eq!(session.mode_label(), "cinematic:cloud_top");
    }
}
