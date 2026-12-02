//! Sandbox isolation, resource guard, authority boundary, and full API v0 coverage tests for `rge-script`.
use agf_core::play::input::InputFrame;
use agf_core::{Camera, Mode, Placement, Scene, Shape};
use rge_script::{AudioCommand, LogLevel, ResourceLimits, ScriptConfig, ScriptHost};
use rge_ui::{UiAction, UiPatch};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;

#[test]
fn sandbox_isolates_modules_freezes_globals_and_blocks_proxy_hijack() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();

    // Global libraries, `_G`, and `rge` table are read-only under the frozen whitelist base env.
    assert!(host.eval_sandboxed("mutate_math", "math.sin = function() return 0 end").is_err());
    assert!(host.eval_sandboxed("mutate_rge", "rge.time.now = function() return 99 end").is_err());
    assert!(host.eval_sandboxed("mutate_g", "_G.escape = 123").is_err());
    assert!(host.eval_sandboxed("rawset_g", "rawset(_G, 'escape', 123)").is_err());
    assert!(host.eval_sandboxed("randomseed", "math.randomseed(1)").is_err());
    assert_eq!(
        host.eval_sandboxed("require_rge", r#"local r = require("@rge"); return r.api_version"#)
            .unwrap(),
        json!("rge-script/0.1")
    );
    assert!(host.eval_sandboxed("require_escape", r#"return require("os")"#).is_err());

    // Dangerous & non-deterministic globals must be stripped from the whitelist (S1/C3).
    for forbidden in [
        "getfenv",
        "setfenv",
        "os",
        "debug",
        "gcinfo",
        "collectgarbage",
        "loadstring",
        "dofile",
        "loadfile",
        "newproxy",
    ] {
        let got = host
            .eval_sandboxed("check_stripped", &format!("return type({forbidden})"))
            .unwrap();
        assert_eq!(got, json!("nil"), "global `{forbidden}` must be stripped");
    }

    // UTF-8 bytecode headers are rejected by ChunkMode::Text (S1).
    assert!(host.eval_sandboxed("bc_v6", "\x06\x03\x00\x00").is_err());
    assert!(host.load_module("bc_mod", "\x04\x01\x00\x00").is_err());

    // Per-module global writes and local shadowing of `rge`/`math`/`require` never pollute another module (S1).
    host.load_module(
        "mod_a",
        r#"
        shared_leak = "from_a"
        -- Attempt direct and _G proxy hijacks
        local ok_g = pcall(function() _G.rge = { api_version = "hijacked" } end)
        local ok_m = pcall(function() _G.math = {} end)
        local ok_req = pcall(function() _G.require = function() return {} end end)
        rge.assert(not ok_g and not ok_m and not ok_req, "_G must stay readonly")
        -- Module-local shadowing stays isolated to mod_a's private env
        rge = { api_version = "shadowed_local" }
        math = { sin = function() return 999 end }
        require = function() return { api_version = "shadowed_req" } end
        return {
            state = {},
            read = function() return shared_leak end,
        }
        "#,
    )
    .unwrap();
    host.load_module(
        "mod_b",
        r#"
        return {
            state = {},
            read = function() return shared_leak end,
            verify_untouched = function()
                local req_rge = require("@rge")
                return {
                    api = rge.api_version,
                    req_api = req_rge.api_version,
                    sin0 = math.sin(0),
                }
            end,
        }
        "#,
    )
    .unwrap();
    assert_eq!(host.call_json("mod_a", "read", &[]).unwrap(), json!("from_a"));
    assert_eq!(host.call_json("mod_b", "read", &[]).unwrap(), json!(null));
    assert_eq!(
        host.call_json("mod_b", "verify_untouched", &[]).unwrap(),
        json!({ "api": "rge-script/0.1", "req_api": "rge-script/0.1", "sin0": 0 })
    );
}

#[test]
fn step_limit_stops_infinite_loop() {
    let cfg = ScriptConfig {
        max_interrupt_steps: 2_000,
        ..ScriptConfig::default()
    };
    let host = ScriptHost::new(cfg).unwrap();
    let err = host
        .eval_sandboxed("infinite_loop", "while true do end")
        .unwrap_err()
        .to_string();
    assert!(err.contains("SCRIPT_STEP_LIMIT"), "expected step limit error, got: {err}");
}

#[test]
fn memory_limit_stops_oom_without_hitting_step_limit() {
    // High step budget ensures OOM triggers Luau's memory limit specifically (S2).
    let cfg = ScriptConfig {
        memory_limit_bytes: 2 * 1024 * 1024,
        max_interrupt_steps: 1_000_000,
        ..ScriptConfig::default()
    };
    let host = ScriptHost::new(cfg).unwrap();
    let mem_err = host
        .eval_sandboxed(
            "oom",
            r#"
            local t = {}
            local s = string.rep("x", 65536)
            for i = 1, 200 do
                t[i] = s .. tostring(i)
            end
            return #t
            "#,
        )
        .unwrap_err()
        .to_string();
    assert!(
        mem_err.to_lowercase().contains("memory") && !mem_err.contains("SCRIPT_STEP_LIMIT"),
        "expected pure memory limit error, got: {mem_err}"
    );
}

#[test]
fn per_tick_step_budget_prevents_multi_callback_amplification() {
    let cfg = ScriptConfig {
        max_interrupt_steps: 1_500,
        ..ScriptConfig::default()
    };
    let mut host = ScriptHost::new(cfg).unwrap();
    // Register 10 callbacks each burning ~400 loop iterations: each passes alone, combined exceeds 1500.
    host.load_module(
        "amp",
        r#"
        for k = 1, 10 do
            rge.on_frame(function(_dt, _t)
                local s = 0
                for i = 1, 400 do
                    s += i
                end
            end)
        end
        return { state = {} }
        "#,
    )
    .unwrap();
    let err = host.tick().unwrap_err().to_string();
    assert!(
        err.contains("SCRIPT_STEP_LIMIT"),
        "expected per-tick step budget exhaustion across callbacks, got: {err}"
    );

    // The exact-clock bridge must enforce the same aggregate budget.
    let err = host.tick_at(0.125).unwrap_err().to_string();
    assert!(
        err.contains("SCRIPT_STEP_LIMIT"),
        "expected pinned tick budget exhaustion across callbacks, got: {err}"
    );
}

#[test]
fn event_dispatch_budget_errors_explicitly_and_preserves_queue_on_handler_error() {
    // Part A: cascading event storm exceeds max_event_passes -> explicit SCRIPT_EVENT_LIMIT error.
    let mut host = ScriptHost::new(ScriptConfig {
        max_event_passes: 4,
        max_events_per_tick: 100,
        ..ScriptConfig::default()
    })
    .unwrap();
    host.load_module(
        "storm",
        r#"
        rge.on_event("ping", function(p)
            rge.emit("ping", { n = (p.n or 0) + 1 })
        end)
        return { state = {} }
        "#,
    )
    .unwrap();
    let err = host
        .emit_event("ping", json!({ "n": 0 }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("SCRIPT_EVENT_LIMIT"), "got: {err}");

    // Part B: total events per tick cap -> explicit SCRIPT_EVENT_LIMIT error.
    let mut host2 = ScriptHost::new(ScriptConfig {
        max_event_passes: 8,
        max_events_per_tick: 3,
        ..ScriptConfig::default()
    })
    .unwrap();
    host2
        .load_module(
            "burst",
            r#"
            function emit_five()
                for i = 1, 5 do
                    rge.emit("e", { i = i })
                end
            end
            return { state = {}, emit_five = emit_five }
            "#,
        )
        .unwrap();
    host2.call_json("burst", "emit_five", &[]).unwrap();
    let err2 = host2.tick().unwrap_err().to_string();
    assert!(err2.contains("SCRIPT_EVENT_LIMIT"), "got: {err2}");

    // Part C: handler failure leaves subsequent queued events in pending_events instead of dropping them.
    let mut host3 = ScriptHost::new(ScriptConfig::default()).unwrap();
    host3
        .load_module(
            "fail_one",
            r#"
            rge.on_event("boom", function(_p)
                error("handler exploded")
            end)
            return { state = {} }
            "#,
        )
        .unwrap();
    {
        let mut st = host3.state_mut();
        st.queue_event("boom".into(), json!({})).unwrap();
        st.queue_event("survivor".into(), json!({ "keep": true }))
            .unwrap();
    }
    let err3 = host3.tick().unwrap_err().to_string();
    assert!(err3.contains("handler exploded"), "got: {err3}");
    assert_eq!(host3.state().pending_events.len(), 1);
    assert_eq!(host3.state().pending_events[0].name, "survivor");
}

#[test]
fn native_resource_limits_and_explicit_free_apis() {
    let cfg = ScriptConfig {
        resource_limits: ResourceLimits {
            max_meshes: 2,
            max_routines: 2,
            max_entities: 2,
            max_logs: 2,
            max_ui_patches: 2,
            max_audio_commands: 2,
            max_callbacks: 2,
            ..ResourceLimits::default()
        },
        ..ScriptConfig::default()
    };
    let mut host = ScriptHost::new(cfg).unwrap();

    // Mesh cap + free_mesh reclaims slot.
    let m1 = host
        .eval_sandboxed("m1", r#"return rge.geom.preset_mesh("brazier", 0.5).handle"#)
        .unwrap();
    let _m2 = host
        .eval_sandboxed("m2", r#"return rge.geom.preset_mesh("brazier", 0.5).handle"#)
        .unwrap();
    let m3_err = host
        .eval_sandboxed("m3", r#"return rge.geom.preset_mesh("brazier", 0.5).handle"#)
        .unwrap_err()
        .to_string();
    assert!(m3_err.contains("SCRIPT_RESOURCE_LIMIT"), "got: {m3_err}");
    let freed = host
        .eval_sandboxed(
            "free_m1",
            &format!(r#"return rge.geom.free_mesh("{}")"#, m1.as_str().unwrap()),
        )
        .unwrap();
    assert_eq!(freed, json!(true));
    assert!(host
        .eval_sandboxed("m3_ok", r#"return rge.geom.preset_mesh("brazier", 0.5).handle"#)
        .is_ok());

    // Routine cap + free_routine reclaims slot.
    let routine_src = r#"
        return rge.geom.compile_routine({
            anchors = { a = { position = { 0, 0, 0 } } },
            segments = { { state = "perch", duration_s = 2, at = "a" } },
        })
    "#;
    let r1 = host.eval_sandboxed("r1", routine_src).unwrap();
    let _r2 = host.eval_sandboxed("r2", routine_src).unwrap();
    let r3_err = host.eval_sandboxed("r3", routine_src).unwrap_err().to_string();
    assert!(r3_err.contains("SCRIPT_RESOURCE_LIMIT"), "got: {r3_err}");
    assert_eq!(
        host.eval_sandboxed(
            "free_r1",
            &format!(r#"return rge.geom.free_routine("{}")"#, r1.as_str().unwrap()),
        )
        .unwrap(),
        json!(true)
    );
    assert!(host.eval_sandboxed("r3_ok", routine_src).is_ok());

    // Entity, log, UI patch, audio, callback caps all return SCRIPT_RESOURCE_LIMIT.
    host.eval_sandboxed("e1", r#"rge.entity.spawn({ id = "a" })"#).unwrap();
    host.eval_sandboxed("e2", r#"rge.entity.spawn({ id = "b" })"#).unwrap();
    assert!(host
        .eval_sandboxed("e3", r#"rge.entity.spawn({ id = "c" })"#)
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    host.eval_sandboxed("l1", r#"rge.log.info("1"); rge.log.info("2")"#).unwrap();
    assert!(host
        .eval_sandboxed("l3", r#"rge.log.info("3")"#)
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    host.eval_sandboxed("u1", r#"rge.ui.set_text("a","1"); rge.ui.set_text("b","2")"#)
        .unwrap();
    assert!(host
        .eval_sandboxed("u3", r#"rge.ui.set_text("c","3")"#)
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    host.eval_sandboxed("a1", r#"rge.audio.play("x"); rge.audio.play("y")"#)
        .unwrap();
    assert!(host
        .eval_sandboxed("a3", r#"rge.audio.play("z")"#)
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    host.load_module(
        "cb_cap",
        r#"
        rge.on_frame(function() end)
        rge.on_frame(function() end)
        return { state = {} }
        "#,
    )
    .unwrap();
    assert!(host
        .eval_sandboxed("cb3", r#"rge.on_frame(function() end)"#)
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    // Deep JSON pointer (> 64 segments) and giant JSON node count (> 16384) rejected.
    let deep_ptr = "/a".repeat(65);
    assert!(host
        .eval_sandboxed("deep_ptr", &format!(r#"rge.world.set("{deep_ptr}", 1)"#))
        .unwrap_err()
        .to_string()
        .contains("SCRIPT_RESOURCE_LIMIT"));

    let giant_err = host
        .eval_sandboxed(
            "giant_json",
            r#"
            local t = {}
            for i = 1, 17000 do
                t[i] = i
            end
            rge.world.set("/big", t)
            "#,
        )
        .unwrap_err()
        .to_string();
    assert!(giant_err.contains("SCRIPT_RESOURCE_LIMIT"), "got: {giant_err}");
}

#[test]
fn all_float_entry_points_reject_nan_and_inf() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.eval_sandboxed(
        "setup",
        r#"
        rge.entity.spawn({ id = "hero", position = { 0, 0, 0 } })
        rge.camera.define_sequence("seq", {
            { t = 0, eye = { 0, 1, 2 }, target = { 0, 0, 0 } },
            { t = 2, eye = { 2, 1, 2 }, target = { 0, 0, 0 } },
        })
        "#,
    )
    .unwrap();
    let r_handle = host
        .eval_sandboxed(
            "setup_r",
            r#"
            return rge.geom.compile_routine({
                anchors = { a = { position = { 0, 0, 0 } } },
                segments = { { state = "perch", duration_s = 2, at = "a" } },
            })
            "#,
        )
        .unwrap();
    let rh = r_handle.as_str().unwrap();

    let bad_calls = vec![
        r#"rge.entity.spawn({ id = "bad1", position = { 0/0, 0, 0 } })"#.to_string(),
        r#"rge.entity.spawn({ id = "bad2", scale = 1/0 })"#.to_string(),
        r#"rge.entity.set_transform("hero", { 1/0, 0, 0 })"#.to_string(),
        r#"rge.entity.move_to("hero", { 0/0, 0, 0 }, 5)"#.to_string(),
        r#"rge.entity.move_to("hero", { 1, 0, 0 }, 1/0)"#.to_string(),
        r#"rge.entity.play_anim("hero", { clip = "run", speed = 0/0 })"#.to_string(),
        r#"rge.entity.play_anim("hero", { clip = "run", fade_s = 1/0 })"#.to_string(),
        r#"rge.entity.attach("hero", { socket = "r", model = "m", grip_scale = 0/0 })"#.to_string(),
        r#"rge.camera.set("c", { eye = { 0/0, 1, 2 }, target = { 0, 0, 0 } })"#.to_string(),
        r#"rge.camera.set("c", { eye = { 0, 1, 2 }, target = { 0, 0, 0 }, fov_deg = 1/0 })"#.to_string(),
        r#"rge.camera.lerp({ eye = {0,1,2}, target = {0,0,0} }, { eye = {1,1,2}, target = {0,0,0} }, 0/0)"#.to_string(),
        r#"rge.camera.follow({ kind = "orbit", actor = "hero", distance_m = 0/0 })"#.to_string(),
        r#"rge.camera.define_sequence("s2", { { t = 0/0, eye = {0,1,2}, target = {0,0,0} }, { t = 1, eye = {1,1,2}, target = {0,0,0} } })"#.to_string(),
        r#"rge.camera.sample_sequence("seq", 1/0)"#.to_string(),
        r#"rge.world.set_time_of_day(0/0)"#.to_string(),
        r#"rge.geom.preset_mesh("brazier", 0/0)"#.to_string(),
        r#"rge.geom.preset_mesh("brazier", -1.0)"#.to_string(),
        format!(r#"rge.geom.sample_routine("{rh}", 0/0)"#),
        r#"rge.geom.catmull_rom({0,0,0},{1,0,0},{2,0,0},{3,0,0}, 0/0)"#.to_string(),
        r#"rge.geom.distance({0/0,0,0}, {1,0,0})"#.to_string(),
        r#"rge.geom.lerp3({0,0,0}, {1,0,0}, 1/0)"#.to_string(),
        r#"rge.ui.toast("hi", 0/0)"#.to_string(),
        r#"rge.audio.play("sfx", { volume = 0/0 })"#.to_string(),
        r#"rge.audio.play("sfx", { pitch = 1/0 })"#.to_string(),
        r#"rge.audio.set_bus_volume("sfx", 0/0)"#.to_string(),
        r#"rge.rng.range(0/0, 1)"#.to_string(),
        r#"rge.rng.range(0, 1/0)"#.to_string(),
        r#"rge.input.pick_world(0/0, 0)"#.to_string(),
        r#"rge.input.pick_ground(0, 1/0)"#.to_string(),
    ];

    for (idx, code) in bad_calls.iter().enumerate() {
        assert!(
            host.eval_sandboxed(&format!("nan_{idx}"), code).is_err(),
            "expected non-finite rejection for case #{idx}: {code}"
        );
    }

    // Audio bus volume was not poisoned by NaN.
    assert!(host.state().audio_bus_volumes["sfx"].is_finite());

    // Host step_dt also rejects NaN, Inf, and negative dt.
    assert!(host.step_dt(f64::NAN).is_err());
    assert!(host.step_dt(f64::INFINITY).is_err());
    assert!(host.step_dt(-0.1).is_err());
}

#[test]
fn world_authority_protects_replica_and_forbids_root_overwrite() {
    let host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.state_mut().set_replica_view(json!({
        "semantic": { "door": "closed", "hp": 100 }
    }));

    assert_eq!(
        host.eval_sandboxed("read_rep", r#"return rge.world.get("/replica/semantic/door")"#)
            .unwrap(),
        json!("closed")
    );

    for bad_write in [
        r#"rge.world.set("/replica", { fake = true })"#,
        r#"rge.world.set("/replica/semantic/door", "open")"#,
        r#"rge.world.set("", { replica = { semantic = { door = "hacked" } } })"#,
        r#"rge.world.set("/", { replica = { semantic = { door = "hacked" } } })"#,
    ] {
        let err = host
            .eval_sandboxed("tamper", bad_write)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("SCRIPT_AUTHORITY_VIOLATION"),
            "expected authority violation for `{bad_write}`, got: {err}"
        );
    }

    // Authoritative replica view remains intact, while normal world fields remain writable.
    assert_eq!(
        host.eval_sandboxed("read_rep2", r#"return rge.world.get("/replica/semantic/door")"#)
            .unwrap(),
        json!("closed")
    );
    assert_eq!(
        host.eval_sandboxed("write_ok", r#"return rge.world.set("/clouds/coverage", 0.5)"#)
            .unwrap(),
        json!(1)
    );
}

#[test]
fn api_v0_covers_all_required_namespaces() {
    let mut host = ScriptHost::new(ScriptConfig {
        seed: 123,
        tick_hz: 60.0,
        ..ScriptConfig::default()
    })
    .unwrap();

    // Provide a real agf_core Camera + Scene for picking tests.
    let shape = Shape {
        placement: Placement::default(),
        min: [12.0, 0.0, 21.0],
        max: [14.0, 1.0, 23.0],
        color: [1.0; 4],
        object: Some("keep_door".into()),
        cell: Some([6, 10]),
    };
    let scene = Scene {
        visibility: None,
        bounds: [8.0, 16.0, 24.0, 32.0],
        shapes: Arc::from([shape]),
    };
    let cam = Camera::fit(scene.bounds, [224, 224], Mode::Diorama);
    let door_px = cam.project([13.0, 0.5, 22.0]);
    host.set_pick_scene(cam, scene);
    host.set_pointer(door_px[0], door_px[1]);

    // Provide InputFrame and incoming UiAction.
    host.set_input_frame(InputFrame {
        move_xy: [0.5, 0.8],
        look: [0.1, -0.05],
        zoom: 2.0,
        held: BTreeSet::from(["sprint".to_string()]),
        pressed: BTreeSet::from(["interact".to_string()]),
    });
    host.push_ui_actions([UiAction::Click {
        id: "btn_cast".into(),
        action: Some("spell.fire".into()),
    }]);

    host.load_module(
        "api_smoke",
        r#"
        local M = { state = { frames = 0, events = 0 } }

        rge.on_event("ping", function(payload)
            M.state.events += 1
            M.state.last_ping = payload.msg
        end)

        function M.on_init(st)
            rge.assert(rge.api_version == "rge-script/0.1", "api version mismatch")
            rge.log.info("init api_smoke")

            -- Input & picking
            rge.assert(rge.input.held("sprint"), "sprint held")
            rge.assert(rge.input.pressed("interact"), "interact pressed")
            local mv = rge.input.move_xy()
            rge.assert(mv[1] > 0.4 and mv[2] > 0.7, "move_xy")
            local hit = rge.input.pick_world()
            rge.assert(hit ~= nil and hit.object == "keep_door", "pick_world keep_door")
            local g = rge.input.pick_ground()
            rge.assert(g ~= nil, "pick_ground")

            -- Entities: spawn, transform, move_to, play_anim, attach, state
            local id = rge.entity.spawn({
                id = "hero",
                model = "knight.glb",
                position = { 0, 0, 0 },
                state = "idle",
            })
            rge.assert_eq(id, "hero")
            rge.entity.play_anim("hero", { clip = "walk", speed = 1.25, looping = true })
            rge.entity.attach("hero", { socket = "hand_r", model = "sword.glb" })
            rge.entity.move_to("hero", { 10, 0, 0 }, 20.0)

            -- Camera: set, lerp, follow, sequence
            local a = { eye = { 0, 10, 20 }, target = { 0, 0, 0 }, fov_deg = 40 }
            local b = { eye = { 10, 20, 30 }, target = { 2, 0, 0 }, fov_deg = 60 }
            local mid = rge.camera.lerp(a, b, 0.5)
            rge.assert_eq(mid.fov_deg, 50)
            rge.camera.set("main", mid)
            rge.camera.define_sequence("intro", {
                { t = 0, eye = { 0, 5, 10 }, target = { 0, 0, 0 }, focal_length_mm = 35 },
                { t = 2, eye = { 10, 5, 10 }, target = { 0, 0, 0 }, focal_length_mm = 55 },
            })
            local seq_pose = rge.camera.sample_sequence("intro", 1.0)
            rge.assert(seq_pose.eye[1] > 4.0 and seq_pose.eye[1] < 6.0, "camera sequence eye")
            rge.camera.follow({ kind = "orbit", actor = "hero", distance_m = 12, height_m = 4, orbit_deg_s = 30 })

            -- World read/write
            local rev = rge.world.set("/clouds/coverage", 0.65)
            rge.assert_eq(rev, 1)
            rge.assert(math.abs(rge.world.get("/clouds/coverage") - 0.65) < 1e-6, "world get")
            rge.world.set_time_of_day(16.5)
            rge.assert(math.abs(rge.world.time_of_day() - 16.5) < 1e-4, "time_of_day")

            -- Geometry kernel
            local mesh = rge.geom.preset_mesh("brazier", 0.6)
            rge.assert(
                mesh.triangles > 0 and string.sub(mesh.sha256, 1, 7) == "sha256:" and #mesh.sha256 == 71,
                "preset_mesh"
            )
            local p = rge.geom.catmull_rom({ 0, 0, 0 }, { 1, 0, 0 }, { 2, 0, 0 }, { 3, 0, 0 }, 0.5)
            rge.assert(math.abs(p[1] - 1.5) < 1e-6, "catmull_rom")
            rge.assert(math.abs(rge.geom.distance({ 0, 0, 0 }, { 3, 4, 0 }) - 5.0) < 1e-6, "distance")

            -- UI events
            local acts = rge.ui.poll_actions()
            rge.assert(#acts == 1 and acts[1].action == "spell.fire", "ui poll_actions")
            rge.ui.set_data("hud.hp", 95)
            rge.assert_eq(rge.ui.get_data("hud.hp"), 95)
            rge.ui.set_text("lbl_title", "Castle Watch")
            rge.ui.set_visible("panel_help", true)
            rge.ui.toast("Script Ready", 2.5)
            rge.ui.emit_action("btn_ready", "script.ready")

            -- Audio
            rge.audio.set_bus_volume("sfx", 0.75)
            rge.assert(math.abs(rge.audio.bus_volume("sfx") - 0.75) < 1e-6, "bus volume")
            local voice = rge.audio.play("horn_blast", { bus = "sfx", volume = 0.8 })
            rge.audio.stop(voice)

            -- RNG
            rge.assert_eq(rge.rng.seed(), 123)
            local r0 = rge.rng.next_f32()
            rge.assert(r0 >= 0.0 and r0 < 1.0, "rng range")

            rge.emit("ping", { msg = "hello" })
        end

        function M.on_frame(dt_s, time_s, st)
            st.frames += 1
            rge.assert(dt_s > 0 and time_s > 0, "frame timing")
        end

        return M
        "#,
    )
    .unwrap();

    // Run 30 ticks (0.5 s at 60 Hz): hero moves 20 m/s * 0.5 s = 10 m and reaches target (10, 0, 0).
    for _ in 0..30 {
        host.tick().unwrap();
    }

    let state_json = host.module_state_json("api_smoke").unwrap();
    assert_eq!(state_json["frames"], json!(30));
    assert_eq!(state_json["events"], json!(1));
    assert_eq!(state_json["last_ping"], json!("hello"));

    let st = host.state();
    let hero = st.entities.get("hero").unwrap();
    assert!((hero.transform.position[0] - 10.0).abs() < 1e-3);
    assert!(hero.move_to.is_none());
    assert_eq!(hero.anim.as_ref().unwrap().clip, "walk");
    assert!(hero.attachments.contains_key("hand_r"));
    assert_eq!(st.ui_patches.len(), 2);
    assert!(matches!(&st.ui_patches[0], UiPatch::SetText { id, .. } if id == "lbl_title"));
    assert_eq!(st.ui_toasts.len(), 1);
    assert_eq!(st.ui_actions_out.len(), 1);
    assert!(st.audio_commands.iter().any(|c| matches!(c, AudioCommand::Play { clip_id, .. } if clip_id == "horn_blast")));
    assert!(st.logs.iter().any(|l| l.level == LogLevel::Info && l.message == "init api_smoke"));
}
