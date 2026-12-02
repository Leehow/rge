//! Hot-reload and callback-ownership tests: `{ state, on_reload(old_state) }`, transactional
//! rollback (C1), RAII callback scoping / unregister / order stability / payload isolation (C2).
use rge_script::{LogLevel, ReloadOutcome, ScriptConfig, ScriptHost};
use rge_ui::UiAction;
use serde_json::json;

#[test]
fn hot_reload_preserves_state_and_rolls_back_on_error() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();

    let v1 = r#"
        local M = {
            state = { count = 0, label = "v1" },
        }
        function M.on_frame(_dt, _t, st)
            st.count += 1
        end
        function M.describe()
            return M.state.label .. ":" .. tostring(M.state.count)
        end
        return M
    "#;
    host.load_module("counter", v1).unwrap();
    for _ in 0..5 {
        host.tick().unwrap();
    }
    assert_eq!(host.module_version("counter"), Some(1));
    assert_eq!(host.call_json("counter", "describe", &[]).unwrap(), json!("v1:5"));

    // Valid reload with on_reload(old_state) migrating state.
    let v2 = r#"
        local M = {
            state = { count = 0, label = "v2", reloads = 0 },
        }
        function M.on_reload(old_state)
            return {
                count = old_state.count,
                label = "v2",
                reloads = (old_state.reloads or 0) + 1,
            }
        end
        function M.on_frame(_dt, _t, st)
            st.count += 2
        end
        function M.describe()
            return M.state.label .. ":" .. tostring(M.state.count) .. ":r" .. tostring(M.state.reloads)
        end
        return M
    "#;
    let out = host.reload_module("counter", v2).unwrap();
    match out {
        ReloadOutcome::Reloaded {
            version,
            elapsed_ms,
            called_on_reload,
            ..
        } => {
            assert_eq!(version, 2);
            assert!(called_on_reload);
            assert!(elapsed_ms < 1000.0, "hot reload took {elapsed_ms:.2} ms (>= 1s)");
        }
        other => panic!("expected Reloaded, got {other:?}"),
    }
    host.tick().unwrap();
    assert_eq!(host.call_json("counter", "describe", &[]).unwrap(), json!("v2:7:r1"));

    // Syntax error -> rollback, v2 and its state remain live!
    let bad_syntax = "local M = { state = { broken = } return M";
    let out_bad_syntax = host.reload_module("counter", bad_syntax).unwrap();
    assert!(matches!(out_bad_syntax, ReloadOutcome::RolledBack { version: 2, .. }));
    assert_eq!(host.module_version("counter"), Some(2));
    host.tick().unwrap();
    assert_eq!(host.call_json("counter", "describe", &[]).unwrap(), json!("v2:9:r1"));

    // Runtime error inside on_reload(old_state) -> rollback, v2 still intact!
    let bad_on_reload = r#"
        local M = { state = {} }
        function M.on_reload(_old)
            error("migration failure")
        end
        return M
    "#;
    let out_bad_migrate = host.reload_module("counter", bad_on_reload).unwrap();
    match out_bad_migrate {
        ReloadOutcome::RolledBack { version, error, .. } => {
            assert_eq!(version, 2);
            assert!(error.contains("migration failure"), "error: {error}");
        }
        other => panic!("expected RolledBack, got {other:?}"),
    }
    assert_eq!(host.call_json("counter", "describe", &[]).unwrap(), json!("v2:9:r1"));
}

#[test]
fn disk_file_hot_reload_detects_edit_under_one_second() {
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("live_mod.luau");
    std::fs::write(
        &script_path,
        r#"
        local M = { state = { ticks = 0 } }
        function M.on_frame(_dt, _t, st) st.ticks += 1 end
        function M.multiplier() return 1 end
        return M
        "#,
    )
    .unwrap();

    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.load_file("live_mod", &script_path).unwrap();
    host.tick().unwrap();
    host.tick().unwrap();
    assert_eq!(host.poll_hot_reload().len(), 0);
    assert_eq!(host.call_json("live_mod", "multiplier", &[]).unwrap(), json!(1));

    // Rewrite file on disk and poll.
    std::fs::write(
        &script_path,
        r#"
        local M = { state = { ticks = 0 } }
        function M.on_reload(old) return { ticks = old.ticks, migrated = true } end
        function M.on_frame(_dt, _t, st) st.ticks += 10 end
        function M.multiplier() return 10 end
        return M
        "#,
    )
    .unwrap();

    let outcomes = host.poll_hot_reload();
    assert_eq!(outcomes.len(), 1);
    match &outcomes[0] {
        ReloadOutcome::Reloaded {
            module,
            version,
            elapsed_ms,
            called_on_reload,
        } => {
            assert_eq!(module, "live_mod");
            assert_eq!(*version, 2);
            assert!(*called_on_reload);
            assert!(*elapsed_ms < 1000.0, "disk hot reload took {elapsed_ms:.2} ms");
        }
        other => panic!("expected Reloaded, got {other:?}"),
    }
    host.tick().unwrap();
    assert_eq!(host.call_json("live_mod", "multiplier", &[]).unwrap(), json!(10));
    let st = host.module_state_json("live_mod").unwrap();
    assert_eq!(st["ticks"], json!(12));
    assert_eq!(st["migrated"], json!(true));
}

#[test]
fn transactional_reload_rollback_leaves_nested_state_and_host_state_bit_identical() {
    let base_src = r#"
        local M = {
            state = {
                nested = { count = 1, tags = { "alpha" } },
                rolls = {},
            },
        }
        function M.on_init(_st)
            rge.entity.spawn({ id = "guard", position = { 1, 2, 3 }, state = "idle" })
            rge.world.set("/weather/rain", 0.25)
        end
        function M.on_frame(_dt, _t, st)
            st.nested.count += 1
            table.insert(st.rolls, rge.rng.int(1, 1000))
        end
        return M
    "#;

    let setup_host = || {
        let mut h = ScriptHost::new(ScriptConfig {
            seed: 777,
            tick_hz: 60.0,
            ..ScriptConfig::default()
        })
        .unwrap();
        h.load_module("tx_mod", base_src).unwrap();
        h.push_ui_actions([UiAction::Click {
            id: "btn_go".into(),
            action: Some("go".into()),
        }]);
        for _ in 0..3 {
            h.tick().unwrap();
        }
        h
    };

    let mut host_control = setup_host();
    let mut host_fail = setup_host();

    // Candidate reload performs wide side effects in BOTH top-level chunk and `on_reload` before throwing.
    let side_effect_boom = r#"
        rge.entity.spawn({ id = "rogue", position = { 9, 9, 9 } })
        rge.entity.set_transform("guard", { 99, 99, 99 })
        rge.world.set("/weather/rain", 0.99)
        rge.ui.set_text("lbl", "corrupted")
        rge.ui.toast("bad toast", 5.0)
        rge.audio.play("bad_sfx")
        rge.emit("bad_event", { x = 1 })
        rge.on_frame(function() error("staged hook should never survive") end)

        local M = { state = {} }
        function M.on_reload(old_state)
            -- Mutate nested old_state in-place, consume ui_actions_in, draw RNG, allocate routine, then fail.
            old_state.nested.count = 9999
            old_state.nested.tags[1] = "corrupted"
            local _acts = rge.ui.poll_actions()
            local _r1 = rge.rng.next_u32()
            local _r2 = math.random()
            rge.geom.compile_routine({
                anchors = { a = { position = { 0, 0, 0 } } },
                segments = { { state = "perch", duration_s = 1, at = "a" } },
            })
            error("boom after side effects")
        end
        return M
    "#;

    let out = host_fail.reload_module("tx_mod", side_effect_boom).unwrap();
    assert!(matches!(out, ReloadOutcome::RolledBack { version: 1, .. }));

    // Step both hosts identically for 2 more ticks and verify total bit-identical state.
    host_control.tick().unwrap();
    host_control.tick().unwrap();
    host_fail.tick().unwrap();
    host_fail.tick().unwrap();

    assert_eq!(
        host_fail.module_state_json("tx_mod").unwrap(),
        host_control.module_state_json("tx_mod").unwrap(),
        "nested old_state or RNG stream was corrupted by failed reload"
    );
    let sc = host_control.state();
    let sf = host_fail.state();
    assert_eq!(sf.entities, sc.entities);
    assert_eq!(sf.world_json, sc.world_json);
    assert_eq!(sf.world_revision, sc.world_revision);
    assert_eq!(sf.ui_actions_in.len(), sc.ui_actions_in.len());
    assert_eq!(sf.ui_patches, sc.ui_patches);
    assert_eq!(sf.ui_toasts, sc.ui_toasts);
    assert_eq!(sf.audio_commands, sc.audio_commands);
    assert_eq!(sf.routines.len(), sc.routines.len());
    assert_eq!(sf.emitted_events, sc.emitted_events);
    assert_eq!(sf.total_rng_draws(), sc.total_rng_draws());
}

#[test]
fn reload_accepts_nil_return_and_preserves_state_without_on_reload() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();

    // 1. Value::Nil return symmetry between load and reload.
    host.load_module(
        "nil_mod",
        r#"
        rge.on_frame(function()
            local n = rge.world.get("/nil_ticks") or 0
            rge.world.set("/nil_ticks", n + 1)
        end)
        "#,
    )
    .unwrap();
    host.tick().unwrap();
    assert_eq!(host.state().world_get("/nil_ticks").unwrap(), json!(1));

    let out = host
        .reload_module(
            "nil_mod",
            r#"
            rge.on_frame(function()
                local n = rge.world.get("/nil_ticks") or 0
                rge.world.set("/nil_ticks", n + 10)
            end)
            "#,
        )
        .unwrap();
    assert!(matches!(out, ReloadOutcome::Reloaded { version: 2, .. }));
    host.tick().unwrap();
    assert_eq!(host.state().world_get("/nil_ticks").unwrap(), json!(11));

    // 2. Module without `on_reload` preserves live runtime `old_state` even if new code defines default `state`.
    host.load_module(
        "no_migrate",
        r#"
        local M = { state = { count = 0 } }
        function M.on_frame(_dt, _t, st) st.count += 1 end
        return M
        "#,
    )
    .unwrap();
    for _ in 0..5 {
        host.tick().unwrap();
    }
    assert_eq!(host.module_state_json("no_migrate").unwrap()["count"], json!(5));

    let out2 = host
        .reload_module(
            "no_migrate",
            r#"
            local M = { state = { count = 0 } }
            function M.on_frame(_dt, _t, st) st.count += 100 end
            return M
            "#,
        )
        .unwrap();
    assert!(matches!(
        out2,
        ReloadOutcome::Reloaded {
            version: 2,
            called_on_reload: false,
            ..
        }
    ));
    host.tick().unwrap();
    assert_eq!(host.module_state_json("no_migrate").unwrap()["count"], json!(105));
}

#[test]
fn bad_file_polling_deduplicates_errors_without_log_storm() {
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("flaky.luau");
    std::fs::write(&script_path, "return { state = { ok = true } }").unwrap();

    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.load_file("flaky", &script_path).unwrap();

    // Write broken syntax once.
    std::fs::write(&script_path, "return { broken = ").unwrap();
    let first = host.poll_hot_reload();
    assert_eq!(first.len(), 1);
    assert!(matches!(first[0], ReloadOutcome::RolledBack { version: 1, .. }));
    let warn_count_after_first = host
        .state()
        .logs
        .iter()
        .filter(|l| l.level == LogLevel::Warn)
        .count();
    assert_eq!(warn_count_after_first, 1);

    // Polling repeatedly while file hash is unchanged produces zero outcomes and zero extra Warn logs.
    for _ in 0..5 {
        assert!(host.poll_hot_reload().is_empty());
    }
    let warn_count_after_polls = host
        .state()
        .logs
        .iter()
        .filter(|l| l.level == LogLevel::Warn)
        .count();
    assert_eq!(warn_count_after_polls, 1);

    // Fixing the file clears failed-hash dedup and reloads cleanly.
    std::fs::write(&script_path, "return { state = { ok = true, fixed = 1 } }").unwrap();
    let fixed = host.poll_hot_reload();
    assert_eq!(fixed.len(), 1);
    assert!(matches!(fixed[0], ReloadOutcome::Reloaded { version: 2, .. }));
}

#[test]
fn callback_ownership_raii_unregister_order_and_isolated_event_payloads() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();

    // Both modules register frame & event callbacks dynamically (at runtime inside call_json / on_frame),
    // verifying RAII ownership attribution, cross-module off_* denial, in-place reload order preservation,
    // and per-subscriber isolated event payloads (C2).
    host.load_module(
        "mod_a",
        r#"
        local M = { state = { hook_id = 0, ev_id = 0, seen = {} } }
        function M.register_runtime()
            M.state.hook_id = rge.on_frame(function()
                local ord = rge.world.get("/order") or {}
                table.insert(ord, "A_v1")
                rge.world.set("/order", ord)
            end)
            M.state.ev_id = rge.on_event("shared", function(payload)
                table.insert(M.state.seen, payload.tag)
                -- Try to poison payload for subsequent subscribers
                payload.tag = "poisoned_by_A"
            end)
            return M.state.hook_id
        end
        function M.unregister_self()
            return rge.off_frame(M.state.hook_id)
        end
        return M
        "#,
    )
    .unwrap();

    host.load_module(
        "mod_b",
        r#"
        local M = { state = { hook_id = 0, seen = {} } }
        function M.register_runtime()
            M.state.hook_id = rge.on_frame(function()
                local ord = rge.world.get("/order") or {}
                table.insert(ord, "B_v1")
                rge.world.set("/order", ord)
            end)
            rge.on_event("shared", function(payload)
                table.insert(M.state.seen, payload.tag)
            end)
            return M.state.hook_id
        end
        function M.try_kill_other(other_id)
            return rge.off_frame(other_id)
        end
        return M
        "#,
    )
    .unwrap();

    let a_hook_id = host.call_json("mod_a", "register_runtime", &[]).unwrap();
    let _b_hook_id = host.call_json("mod_b", "register_runtime", &[]).unwrap();

    // mod_b cannot unregister mod_a's callback!
    assert!(host.call_json("mod_b", "try_kill_other", &[a_hook_id]).is_err());

    // Emit event: mod_a mutates payload.tag, mod_b must still see original "orig".
    host.emit_event("shared", json!({ "tag": "orig" })).unwrap();
    assert_eq!(host.module_state_json("mod_a").unwrap()["seen"], json!(["orig"]));
    assert_eq!(host.module_state_json("mod_b").unwrap()["seen"], json!(["orig"]));

    // Tick 1: order is ["A_v1", "B_v1"].
    host.tick().unwrap();
    assert_eq!(host.state().world_get("/order").unwrap(), json!(["A_v1", "B_v1"]));

    // Reload mod_a: old runtime-registered hooks of mod_a must be removed (NOT leaked into <global>),
    // and mod_a's new hook must stay BEFORE mod_b (relative order preserved!).
    let out = host
        .reload_module(
            "mod_a",
            r#"
            local M = { state = {} }
            rge.on_frame(function()
                local ord = rge.world.get("/order") or {}
                table.insert(ord, "A_v2")
                rge.world.set("/order", ord)
            end)
            return M
            "#,
        )
        .unwrap();
    assert!(matches!(out, ReloadOutcome::Reloaded { version: 2, .. }));

    host.state_mut().world_set("/order", json!([])).unwrap();
    host.tick().unwrap();
    assert_eq!(
        host.state().world_get("/order").unwrap(),
        json!(["A_v2", "B_v1"]),
        "reloading mod_a must clear its runtime-registered v1 hook AND preserve [mod_a, mod_b] order"
    );

    // Reload mod_a again with a hook it explicitly unregisters itself via rge.off_frame.
    host.reload_module(
        "mod_a",
        r#"
        local M = { state = {} }
        local hook_id = rge.on_frame(function()
            local ord = rge.world.get("/order") or {}
            table.insert(ord, "A_v3")
            rge.world.set("/order", ord)
        end)
        function M.unreg()
            return rge.off_frame(hook_id)
        end
        return M
        "#,
    )
    .unwrap();
    assert_eq!(host.call_json("mod_a", "unreg", &[]).unwrap(), json!(true));
    assert_eq!(host.call_json("mod_a", "unreg", &[]).unwrap(), json!(false));
    host.state_mut().world_set("/order", json!([])).unwrap();
    host.tick().unwrap();
    assert_eq!(host.state().world_get("/order").unwrap(), json!(["B_v1"]));
}

#[test]
fn module_field_lookups_use_the_live_or_staged_callback_owner() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.load_module(
        "owner",
        r#"
        return setmetatable({}, {
            __index = function(_, key)
                if key == "register" then
                    local id = rge.on_frame(function() error("stale live hook") end)
                    return function() return id end
                end
            end,
        })
        "#,
    )
    .unwrap();
    let id = host.call_json("owner", "register", &[]).unwrap();
    let failed_load = host.load_module(
        "owner",
        r#"
        return setmetatable({}, {
            __index = function(_, key)
                if key == "on_init" then
                    rge.on_frame(function() error("stale init hook") end)
                    error("init lookup failed after registering")
                end
            end,
        })
        "#,
    );
    assert!(
        failed_load
            .unwrap_err()
            .to_string()
            .contains("init lookup failed after registering")
    );

    let out = host
        .reload_module(
            "owner",
            r#"
            return setmetatable({}, {
                __index = function(_, key)
                    if key == "on_reload" then
                        rge.on_frame(function() error("stale staged hook") end)
                        error("lookup failed after registering")
                    end
                end,
            })
            "#,
        )
        .unwrap();
    assert!(matches!(
        out,
        ReloadOutcome::RolledBack { ref error, .. } if error.contains("lookup failed after registering")
    ));

    let out = host
        .reload_module(
            "owner",
            r#"
            local id = rge.on_frame(function() end)
            return { latest_id = function() return id end }
            "#,
        )
        .unwrap();
    assert!(matches!(out, ReloadOutcome::Reloaded { version: 2, .. }));
    assert_eq!(
        host.call_json("owner", "latest_id", &[]).unwrap(),
        json!(id.as_u64().unwrap() + 1),
        "failed lookups must not consume callback IDs"
    );
    host.tick().unwrap();
}

#[test]
fn reload_rejects_old_state_closures_without_running_migration() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    host.load_module(
        "closure_state",
        r#"
        local st = { n = 1 }
        st.bump = function() st.n += 1 end
        return { state = st, read = function() return st.n end }
        "#,
    )
    .unwrap();

    let out = host
        .reload_module(
            "closure_state",
            r#"
            return {
                on_reload = function(st)
                    st.bump()
                    error("migration must not reach live state through an upvalue")
                end,
            }
            "#,
        )
        .unwrap();
    assert!(matches!(
        out,
        ReloadOutcome::RolledBack { ref error, .. } if error.contains("cannot snapshot Luau state value of type `function`")
    ));
    assert_eq!(host.module_version("closure_state"), Some(1));
    assert_eq!(host.call_json("closure_state", "read", &[]).unwrap(), json!(1));
}

#[test]
fn reload_replaces_interleaved_frame_and_event_slots_in_order() {
    let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
    let registration = |label: &str| {
        format!(
            r#"
            local function append(path)
                local order = rge.world.get(path) or {{}}
                table.insert(order, "{label}")
                rge.world.set(path, order)
            end
            rge.on_frame(function() append("/frame_order") end)
            rge.on_event("order", function() append("/event_order") end)
            "#,
        )
    };
    let a0 = registration("a0");
    let a1 = registration("a1");
    let a2 = registration("a2");
    host.load_module(
        "a",
        &format!(
            r#"{a0}
            return {{ later = function()
                {a1}
            end }}
            "#,
        ),
    )
    .unwrap();
    host.load_module("b", &registration("b")).unwrap();
    host.call_json("a", "later", &[]).unwrap();
    host.load_module("c", &registration("c")).unwrap();

    let reload = host
        .reload_module("a", &format!("do {a0} end\ndo {a1} end\ndo {a2} end"))
        .unwrap();
    assert!(matches!(reload, ReloadOutcome::Reloaded { version: 2, .. }));
    host.tick().unwrap();
    host.emit_event("order", json!({})).unwrap();
    for path in ["/frame_order", "/event_order"] {
        assert_eq!(
            host.state().world_get(path).unwrap(),
            json!(["a0", "b", "a1", "a2", "c"]),
            "{path}: replace each old slot and insert extras after the last one"
        );
    }
}
