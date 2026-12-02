//! Engine-seeded RNG determinism, `agf-core` replay integration, deterministic stdlib hardening,
//! and `rge.d.luau` sync checks.
use agf_core::play::input::{InputMap, InputRecording, RECORDING_SCHEMA, RawInput};
use agf_protocol::Envelope;
use rge_script::{ReloadOutcome, ScriptConfig, ScriptHost, ScriptReplaySession};
use serde_json::json;
use std::path::Path;

fn sample_input_map() -> InputMap {
    InputMap::from_json(
        br#"{
            "schema": "agf-input-map/0.1",
            "buttons": { "jump": ["key:Space"], "act": ["key:KeyE"] },
            "axes": {
                "move_x": ["-key:KeyA", "+key:KeyD"],
                "move_y": ["-key:KeyS", "+key:KeyW"]
            }
        }"#,
    )
    .unwrap()
}

fn sample_recording() -> InputRecording {
    InputRecording {
        schema: RECORDING_SCHEMA.into(),
        tick_hz: 60.0,
        events: vec![
            (0, RawInput::Key { code: "KeyW".into(), down: true }),
            (5, RawInput::Key { code: "Space".into(), down: true }),
            (6, RawInput::Key { code: "Space".into(), down: false }),
            (15, RawInput::Key { code: "KeyE".into(), down: true }),
            (16, RawInput::Key { code: "KeyE".into(), down: false }),
            (25, RawInput::Key { code: "KeyW".into(), down: false }),
        ],
        tail_ticks: 15,
    }
}

const REPLAY_SCRIPT: &str = r#"
local M = { state = { jumps = 0, rolls = {} } }

function M.on_init(st)
    rge.entity.spawn({ id = "scout", position = { 0, 0, 0 }, state = "idle" })
    rge.world.set("/session/seed", rge.rng.seed())
end

function M.on_frame(dt_s, _time_s, st)
    local mv = rge.input.move_xy()
    local tr = rge.entity.get_transform("scout")
    local nx = tr.position[1] + mv[1] * 4.0 * dt_s
    local nz = tr.position[3] + mv[2] * 4.0 * dt_s
    rge.entity.set_transform("scout", { nx, tr.position[2], nz })

    if rge.input.pressed("jump") then
        st.jumps += 1
        local roll = rge.rng.int(1, 20)
        local jitter = math.random()
        table.insert(st.rolls, roll)
        rge.emit("scout.jump", { roll = roll, jitter = jitter })
        rge.log.info("jump roll=" .. tostring(roll))
    end

    if rge.input.pressed("act") then
        local door_state = rge.world.get("/replica/semantic/entities_by_object/door-study/state")
        rge.entity.set_state("scout", "saw_" .. tostring(door_state))
    end
end

return M
"#;

fn run_replay(seed: u64) -> rge_script::ReplayReport {
    let mut session = ScriptReplaySession::new(seed, 60.0)
        .unwrap()
        .with_input_map(sample_input_map());

    // Feed real agf-core protocol trace into Replica so scripts observe committed facts.
    let trace = include_str!("../../../examples/happy-path.trace.jsonl");
    for (idx, line) in trace.lines().enumerate() {
        let env = Envelope::decode(line).unwrap();
        session.apply_envelope(env, (idx as u64) * 16).unwrap();
    }
    assert!(session.replica.ready);
    assert_eq!(session.replica.revision, Some(2));

    session.host.load_module("replay_scout", REPLAY_SCRIPT).unwrap();
    session.run_recording(&sample_recording()).unwrap()
}

#[test]
fn replay_with_agf_core_is_bit_identical_for_same_seed_and_diverges_for_different_seed() {
    let run_a = run_replay(42);
    let run_b = run_replay(42);
    let run_c = run_replay(99);

    assert_eq!(run_a.digest_sha256, run_b.digest_sha256);
    assert_eq!(run_a.snapshot, run_b.snapshot);
    assert_eq!(run_a.ticks, 40);
    assert_eq!(run_a.replica_revision, Some(2));
    assert!(run_a.replica_ready);
    assert_eq!(
        run_a.snapshot["entities"]["scout"]["state"],
        serde_json::json!("saw_open")
    );
    assert!(run_a.rng_draws >= 2);
    assert_ne!(run_a.digest_sha256, run_c.digest_sha256);

    // Directly compare emitted RNG payloads so divergence proves PRNG output changed, not just `seed`.
    assert_ne!(
        run_a.snapshot["emitted_events"],
        run_c.snapshot["emitted_events"],
        "different seeds must produce distinct RNG event payloads"
    );
}

#[test]
fn deterministic_stdlib_blocks_nondeterministic_apis_and_pointer_leaks() {
    let host = ScriptHost::new(ScriptConfig::default()).unwrap();

    // Non-deterministic stdlib APIs are absent.
    for expr in ["os", "gcinfo", "debug"] {
        assert_eq!(
            host.eval_sandboxed("nil_check", &format!("return type({expr})"))
                .unwrap(),
            json!("nil")
        );
    }

    // `tostring` never leaks raw heap pointer addresses (0x...) and respects `__tostring`.
    assert_eq!(
        host.eval_sandboxed("ts_tbl", "return tostring({})").unwrap(),
        json!("table")
    );
    assert_eq!(
        host.eval_sandboxed("ts_fn", "return tostring(function() end)")
            .unwrap(),
        json!("function")
    );
    assert_eq!(
        host.eval_sandboxed(
            "ts_mt",
            r#"local t = setmetatable({}, { __tostring = function() return "custom" end }); return tostring(t)"#
        )
        .unwrap(),
        json!("custom")
    );

    // `string.format("%p", ...)` and string-method `("%p"):format(...)` are rejected; `%s`/`%*` scrub pointers.
    assert!(host.eval_sandboxed("fmt_p", r#"return string.format("%p", {})"#).is_err());
    assert!(host.eval_sandboxed("fmt_p_method", r#"return ("%p"):format({})"#).is_err());
    assert_eq!(
        host.eval_sandboxed("fmt_s_tbl", r#"return string.format("%s:%d", {}, 7)"#)
            .unwrap(),
        json!("table:7")
    );
    assert_eq!(
        host.eval_sandboxed("fmt_star_fn", r#"return string.format("%*", function() end)"#)
            .unwrap(),
        json!("function")
    );

    // Extreme `rge.rng.range` does not overflow to Inf/NaN.
    let big = host
        .eval_sandboxed("rng_big", "return rge.rng.range(-1e308, 1e308)")
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(big.is_finite());
}

#[test]
fn per_module_forked_rng_isolates_streams_across_modules() {
    let run_pair = |extra_draws_in_a: usize| -> serde_json::Value {
        let mut host = ScriptHost::new(ScriptConfig {
            seed: 2026,
            ..ScriptConfig::default()
        })
        .unwrap();
        host.load_module(
            "mod_a",
            &format!(
                r#"
                local M = {{ state = {{}} }}
                function M.on_frame()
                    for _ = 1, {extra_draws_in_a} do
                        local _ = rge.rng.next_u32()
                        local _ = math.random()
                    end
                end
                return M
                "#
            ),
        )
        .unwrap();
        host.load_module(
            "mod_b",
            r#"
            local M = { state = { vals = {} } }
            function M.on_frame(_dt, _t, st)
                table.insert(st.vals, rge.rng.next_u32())
                table.insert(st.vals, math.random(1, 10000))
            end
            return M
            "#,
        )
        .unwrap();
        for _ in 0..5 {
            host.tick().unwrap();
        }
        host.module_state_json("mod_b").unwrap()
    };

    let b_quiet = run_pair(0);
    let b_noisy = run_pair(50);
    assert_eq!(
        b_quiet, b_noisy,
        "extra RNG draws in mod_a must never shift mod_b's forked RNG stream"
    );
}

#[test]
fn replay_with_mid_run_hot_reload_produces_bit_identical_digest() {
    let v1 = r#"
        local M = { state = { sum = 0 } }
        function M.on_frame(_dt, _t, st)
            st.sum += rge.rng.int(1, 10)
        end
        return M
    "#;
    let v2 = r#"
        local M = { state = { sum = 0 } }
        function M.on_reload(old)
            return { sum = old.sum + 100 }
        end
        function M.on_frame(_dt, _t, st)
            st.sum += rge.rng.int(1, 10)
        end
        return M
    "#;

    let run = |pause_before_reload: bool| -> rge_script::ReplayReport {
        let mut session = ScriptReplaySession::new(555, 60.0).unwrap();
        session.host.load_module("reloader", v1).unwrap();
        for _ in 0..10 {
            session.host.tick().unwrap();
        }
        if pause_before_reload {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let out = session.host.reload_module("reloader", v2).unwrap();
        assert!(matches!(out, ReloadOutcome::Reloaded { version: 2, .. }));
        for _ in 0..10 {
            session.host.tick().unwrap();
        }
        session.finalize().unwrap()
    };

    let r1 = run(false);
    let r2 = run(true);
    assert_eq!(
        r1.digest_sha256, r2.digest_sha256,
        "wall-clock reload timing must never leak into deterministic replay digest"
    );
    assert_eq!(r1.snapshot, r2.snapshot);
}

#[test]
fn mixed_step_dt_and_step_tick_clock_is_strictly_monotonic() {
    let mut host = ScriptHost::new(ScriptConfig {
        tick_hz: 60.0,
        ..ScriptConfig::default()
    })
    .unwrap();
    host.step_dt(0.25).unwrap();
    let t1 = host.state().time_s;
    host.tick().unwrap();
    let t2 = host.state().time_s;
    host.step_dt(0.10).unwrap();
    let t3 = host.state().time_s;
    host.tick().unwrap();
    let t4 = host.state().time_s;

    assert!((t1 - 0.25).abs() < 1e-12);
    assert!(t2 > t1 && (t2 - (0.25 + 1.0 / 60.0)).abs() < 1e-12);
    assert!(t3 > t2 && (t3 - (0.35 + 1.0 / 60.0)).abs() < 1e-12);
    assert!(t4 > t3 && (t4 - (0.35 + 2.0 / 60.0)).abs() < 1e-12);

    host.load_module(
        "clock",
        r#"
        return {
            state = {},
            on_frame = function(_, t, state) state.t = t end,
        }
        "#,
    )
    .unwrap();
    let pinned = f64::from(15.25_f32 + 1.0 / 120.0);
    host.tick_at(pinned).unwrap();
    assert_eq!(host.state().time_s.to_bits(), pinned.to_bits());
    let observed = host.module_state_json("clock").unwrap()["t"]
        .as_f64()
        .unwrap();
    assert_eq!(observed.to_bits(), pinned.to_bits());

    let tick = host.state().clock.tick;
    for invalid in [f64::NAN, f64::INFINITY, pinned - 1.0] {
        assert!(host.tick_at(invalid).is_err());
        assert_eq!(host.state().clock.tick, tick);
        assert_eq!(host.state().time_s.to_bits(), pinned.to_bits());
    }

    host.tick().unwrap();
    assert_eq!(host.state().time_s, pinned + 1.0 / 60.0);
    host.step_dt(0.125).unwrap();
    assert_eq!(host.state().time_s, (pinned + 0.125) + 1.0 / 60.0);
}

#[test]
fn replica_projection_stays_read_only_during_replay() {
    let mut session = ScriptReplaySession::new(42, 60.0).unwrap();
    let trace = include_str!("../../../examples/happy-path.trace.jsonl");
    for (idx, line) in trace.lines().enumerate() {
        let env = Envelope::decode(line).unwrap();
        session.apply_envelope(env, (idx as u64) * 16).unwrap();
    }

    assert!(session
        .host
        .eval_sandboxed(
            "tamper_replica",
            r#"rge.world.set("/replica/semantic/entities_by_object/door-study/state", "forged")"#
        )
        .is_err());
    assert!(session
        .host
        .eval_sandboxed("tamper_root", r#"rge.world.set("", {})"#)
        .is_err());

    let observed = session
        .host
        .eval_sandboxed(
            "observe",
            r#"return rge.world.get("/replica/semantic/entities_by_object/door-study/state")"#,
        )
        .unwrap();
    let expected = session.replica.inspect()["semantic"]["entities_by_object"]["door-study"]
        ["state"]
        .clone();
    assert_eq!(observed, expected);
    assert_eq!(observed, json!("open"));
}

#[test]
fn committed_rge_d_luau_matches_rust_api_schema() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/types/rge.d.luau");
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let generated = rge_script::generate_luau_defs();
    assert_eq!(
        committed, generated,
        "scripts/types/rge.d.luau is out of sync with crates/rge-script/src/api_schema.rs; run `cargo run -p rge-script --bin gen_luau_defs`"
    );
}

#[test]
fn world_season_luau_bindings_and_rollback() {
    let host = ScriptHost::new(ScriptConfig::default()).unwrap();
    assert_eq!(host.state().season_phase, None);
    assert_eq!(host.state().season_cycle_length_s, 0.0);

    let out = host
        .eval_sandboxed(
            "season_api",
            r#"
            rge.world.set_season("winter")
            local s1 = rge.world.season()
            local p1 = rge.world.season_phase()
            rge.world.set_season_phase(6.25)
            local s2 = rge.world.season()
            local p2 = rge.world.season_phase()
            rge.world.set_season_cycle(180)
            return { s1 = s1, p1 = p1, s2 = s2, p2 = p2 }
        "#,
        )
        .unwrap();
    assert_eq!(out["s1"], json!("winter"));
    assert!((out["p1"].as_f64().unwrap() - 3.0).abs() < 1e-5);
    assert_eq!(out["s2"], json!("autumn"));
    assert!((out["p2"].as_f64().unwrap() - 2.25).abs() < 1e-5);
    assert!((host.state().season_cycle_length_s - 180.0).abs() < 1e-5);

    // Invalid season name rejects cleanly and rolls back state.
    let snap = host.state().snapshot_tx();
    assert!(
        host.eval_sandboxed("bad_season", r#"rge.world.set_season("monsoon")"#)
            .is_err()
    );
    host.state_mut().restore_tx(snap);
    assert!((host.state().season_phase.unwrap() - 2.25).abs() < 1e-5);
}
