//! Hermeticity, sandbox hardening (D5), fixed-seed RNG safety (D4), resource bounds,
//! and Luau type-def sync tests for `rge_script::gen_host::GenHost`.

use rge_script::{
    API_VERSION, GEN_HOST_VERSION, GenHost, GenLimits, LuauRuleRef, LuauRuleSource,
    MAX_SAFE_LUAU_INT, SCRIPT_API_VERSION, ScriptHostVersion, generate_gen_luau_defs,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum DemoResult {
    Ok {
        host: String,
        slot: i64,
        wrapped: u32,
        u32_draw: u32,
        f32_draw: f64,
        f64_draw: f64,
        range_f32_draw: f64,
        forked_int: i64,
    },
    Reject {
        reason: String,
    },
}

#[test]
fn deterministic_fixed_seed_and_trace_metadata() {
    let host = GenHost::new(GenLimits::default()).unwrap();
    let rule = LuauRuleSource::new(
        "builtin:demo_rng",
        "plan_demo",
        r#"
local rge_gen = require("@rge_gen")
local M = {}
function M.plan_demo(input, rng)
    rge_gen.assert(rge_gen.host_version == "rge-script-gen/0.1", "host version")
    rge_gen.assert_eq(rge_gen.wrap_u32(4294967296), 0, "wrap_u32 mod 2^32")
    local child = rng:fork("slot")
    return {
        status = "ok",
        host = rge_gen.host_version,
        slot = input.base_slot + 1,
        wrapped = rge_gen.wrap_u32(input.seed32 + 10),
        u32_draw = rng:next_u32(),
        f32_draw = rng:next_f32(),
        f64_draw = rng:next_f64(),
        range_f32_draw = rng:range_f32(-4.0, 4.0),
        forked_int = child:int(1, 1000),
    }
end
return M
"#,
    )
    .unwrap();

    let input = json!({ "base_slot": 4, "seed32": 4294967290u64 });
    // Use a full 64-bit seed > 2^53 to verify Rust holds full u64 precision (D4).
    let seed_a: u64 = 0xDEAD_BEEF_CAFE_BABE;
    let seed_b: u64 = 0xDEAD_BEEF_CAFE_BABF;

    let (res_a1, trace_a1): (DemoResult, _) = host.run_rule_traced(&rule, seed_a, &input).unwrap();
    let (res_a2, trace_a2): (DemoResult, _) = host.run_rule_traced(&rule, seed_a, &input).unwrap();
    let (res_b, _): (DemoResult, _) = host.run_rule_traced(&rule, seed_b, &input).unwrap();

    assert_eq!(res_a1, res_a2);
    assert_eq!(trace_a1, trace_a2);
    assert_ne!(res_a1, res_b);
    assert_eq!(trace_a1.rule.rule_id, "builtin:demo_rng");
    assert_eq!(trace_a1.rule.entrypoint, "plan_demo");
    assert_eq!(trace_a1.rule.content_sha256.len(), 64);
    assert_eq!(trace_a1.rule.host_version.gen_host_version, GEN_HOST_VERSION);
    assert_eq!(trace_a1.seed, seed_a);
    assert!(trace_a1.log_line().contains(&trace_a1.rule.content_sha256));

    match res_a1 {
        DemoResult::Ok {
            slot,
            wrapped,
            f32_draw,
            f64_draw,
            range_f32_draw,
            forked_int,
            ..
        } => {
            assert_eq!(slot, 5);
            assert_eq!(wrapped, 4);
            assert!((0.0..1.0).contains(&f32_draw));
            assert!((0.0..1.0).contains(&f64_draw));
            assert!((-4.0..4.0).contains(&range_f32_draw));
            assert!((1..=1000).contains(&forked_int));
        }
        other => panic!("expected Ok, got {other:?}"),
    }
}

#[test]
fn d4_forbids_raw_u64_exposure_in_rng_and_inputs() {
    let host = GenHost::new(GenLimits::default()).unwrap();

    // 1. GenRng must not expose raw seed() method.
    let probe_seed = LuauRuleSource::new(
        "builtin:probe_seed",
        "run",
        r#"
local M = {}
function M.run(_input, rng)
    return { has_seed = rng.seed ~= nil }
end
return M
"#,
    )
    .unwrap();
    let err_or_val: Result<Value, _> = host.run_rule(&probe_seed, u64::MAX, &json!({}));
    // Indexing missing field on userdata either errors or returns nil -> false.
    if let Ok(v) = err_or_val {
        assert_eq!(v["has_seed"], json!(false));
    }

    // 2. GenRng:int rejects bounds exceeding 2^53 - 1.
    let big_int = LuauRuleSource::new(
        "builtin:big_int",
        "run",
        r#"
local M = {}
function M.run(_input, rng)
    return { v = rng:int(0, 9007199254740992) }
end
return M
"#,
    )
    .unwrap();
    let err = host
        .run_rule::<_, Value>(&big_int, 7, &json!({}))
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("2^53 - 1"),
        "expected 2^53-1 bound error, got: {err:#}"
    );

    // 3. Raw u64 > 2^53 - 1 in Rust input is rejected before reaching Luau.
    let passthrough = LuauRuleSource::new(
        "builtin:passthrough",
        "run",
        "local M = {} function M.run(i) return i end return M",
    )
    .unwrap();
    let raw_u64_input = json!({ "raw_seed": (MAX_SAFE_LUAU_INT as u64) + 1 });
    let err = host
        .run_rule::<_, Value>(&passthrough, 1, &raw_u64_input)
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("raw u64"),
        "expected D4 raw u64 rejection, got: {err:#}"
    );
}

#[test]
fn d5_sandbox_forbids_unsafe_globals_ambient_rng_and_arbitrary_require() {
    let host = GenHost::new(GenLimits::default()).unwrap();

    // Forbidden globals must all be nil.
    let probe = LuauRuleSource::new(
        "builtin:probe_globals",
        "run",
        r#"
local M = {}
function M.run(_input, _rng)
    return {
        os = os == nil,
        io = io == nil,
        debug = debug == nil,
        coroutine = coroutine == nil,
        gcinfo = gcinfo == nil,
        collectgarbage = collectgarbage == nil,
        getfenv = getfenv == nil,
        setfenv = setfenv == nil,
        loadstring = loadstring == nil,
        dofile = dofile == nil,
        loadfile = loadfile == nil,
        newproxy = newproxy == nil,
        rge = rge == nil,
        math_random = math.random == nil,
        math_randomseed = math.randomseed == nil,
        tostring_tbl = tostring({}),
    }
end
return M
"#,
    )
    .unwrap();
    let res: Value = host.run_rule(&probe, 1, &json!({})).unwrap();
    for key in [
        "os",
        "io",
        "debug",
        "coroutine",
        "gcinfo",
        "collectgarbage",
        "getfenv",
        "setfenv",
        "loadstring",
        "dofile",
        "loadfile",
        "newproxy",
        "rge",
        "math_random",
        "math_randomseed",
    ] {
        assert_eq!(res[key], json!(true), "expected `{key}` to be absent");
    }
    assert_eq!(res["tostring_tbl"], json!("table"));

    // Arbitrary require targets (including @rge and relative paths) must fail.
    for target in ["@rge", "rge", "os", "./helper", "../escape", "rge_gen"] {
        let src = format!(
            "local _ = require({target:?})\nlocal M = {{}}\nfunction M.run() return {{}} end\nreturn M"
        );
        let rule = LuauRuleSource::new("builtin:bad_req", "run", src).unwrap();
        let err = host.run_rule::<_, Value>(&rule, 1, &json!({})).unwrap_err();
        assert!(
            format!("{err:#}").contains("only allows `@rge_gen`"),
            "require({target:?}) should fail closed, got: {err:#}"
        );
    }

    // string.format("%p", ...) and string-method `:format` must be rejected.
    for expr in [r#"string.format("%p", {})"#, r#"("%p"):format({})"#] {
        let rule = LuauRuleSource::new(
            "builtin:fmt_p",
            "run",
            format!("local M = {{}} function M.run() return {{ s = {expr} }} end return M"),
        )
        .unwrap();
        assert!(
            host.run_rule::<_, Value>(&rule, 1, &json!({})).is_err(),
            "{expr} must be rejected"
        );
    }
}

#[test]
fn hermetic_module_freeze_and_digest_and_resource_guards() {
    let host = GenHost::new(GenLimits::default()).unwrap();

    // Mutating module table inside entrypoint must fail (frozen after load).
    let mut_mod = LuauRuleSource::new(
        "builtin:mut_mod",
        "run",
        r#"
local M = { cache = { count = 0 } }
function M.run()
    M.cache.count = M.cache.count + 1
    return { count = M.cache.count }
end
return M
"#,
    )
    .unwrap();
    assert!(
        host.run_rule::<_, Value>(&mut_mod, 1, &json!({})).is_err(),
        "mutating module table inside entrypoint must error"
    );

    // Mutating module global environment inside entrypoint must fail.
    let mut_env = LuauRuleSource::new(
        "builtin:mut_env",
        "run",
        r#"
local M = {}
function M.run()
    leaked_global = 123
    return { ok = true }
end
return M
"#,
    )
    .unwrap();
    assert!(
        host.run_rule::<_, Value>(&mut_env, 1, &json!({})).is_err(),
        "mutating module env inside entrypoint must error"
    );

    // Digest mismatch rejected.
    let bad_ref = LuauRuleRef {
        rule_id: "builtin:bad_digest".into(),
        entrypoint: "run".into(),
        content_sha256: "0".repeat(64),
        host_version: ScriptHostVersion::current(),
    };
    assert!(LuauRuleSource::from_parts(bad_ref, "return {}").is_err());

    // Absolute path in rule_id rejected.
    assert!(LuauRuleSource::new("/etc/passwd", "run", "return {}").is_err());
    assert!(LuauRuleSource::new("../escape.luau", "run", "return {}").is_err());

    // NaN / Inf return rejected.
    let nan_rule = LuauRuleSource::new(
        "builtin:nan",
        "run",
        "local M = {} function M.run() return { x = 0/0 } end return M",
    )
    .unwrap();
    assert!(host.run_rule::<_, Value>(&nan_rule, 1, &json!({})).is_err());

    // Step limit stops infinite loop.
    let tight = GenHost::new(GenLimits {
        max_interrupt_steps: 200,
        ..GenLimits::default()
    })
    .unwrap();
    let loop_rule = LuauRuleSource::new(
        "builtin:loop",
        "run",
        "local M = {} function M.run() while true do end end return M",
    )
    .unwrap();
    let err = tight
        .run_rule::<_, Value>(&loop_rule, 1, &json!({}))
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("GEN_STEP_LIMIT"),
        "expected GEN_STEP_LIMIT, got: {err:#}"
    );

    // Output node limit stops huge table returns.
    let tiny_nodes = GenHost::new(GenLimits {
        max_output_nodes: 16,
        ..GenLimits::default()
    })
    .unwrap();
    let big_tbl = LuauRuleSource::new(
        "builtin:big_tbl",
        "run",
        r#"
local M = {}
function M.run()
    local t = {}
    for i = 1, 64 do t[i] = i end
    return t
end
return M
"#,
    )
    .unwrap();
    let err = tiny_nodes
        .run_rule::<_, Value>(&big_tbl, 1, &json!({}))
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("SCRIPT_RESOURCE_LIMIT"),
        "expected SCRIPT_RESOURCE_LIMIT, got: {err:#}"
    );

    // Cross-call upvalue isolation: even a mutable local table cannot leak state across calls.
    let upvalue_rule = LuauRuleSource::new(
        "builtin:upvalue_counter",
        "run",
        r#"
local hidden = { count = 0 }
local M = {}
function M.run(_input, _rng)
    hidden.count = hidden.count + 1
    return { count = hidden.count }
end
return M
"#,
    )
    .unwrap();
    let first: Value = host.run_rule(&upvalue_rule, 9, &json!({})).unwrap();
    let second: Value = host.run_rule(&upvalue_rule, 9, &json!({})).unwrap();
    assert_eq!(first, json!({ "count": 1 }));
    assert_eq!(second, json!({ "count": 1 }));

    // Memory limit stops unbounded allocation inside a generation rule.
    let tight_mem = GenHost::new(GenLimits {
        memory_limit_bytes: 512 * 1024,
        ..GenLimits::default()
    })
    .unwrap();
    let alloc_rule = LuauRuleSource::new(
        "builtin:oom_rule",
        "run",
        r#"
local M = {}
function M.run()
    local s = "x"
    for _ = 1, 24 do s = s .. s end
    return { len = #s }
end
return M
"#,
    )
    .unwrap();
    assert!(
        tight_mem
            .run_rule::<_, Value>(&alloc_rule, 1, &json!({}))
            .is_err(),
        "unbounded allocation must trip GenLimits::memory_limit_bytes"
    );
}

#[test]
fn committed_rge_gen_d_luau_and_api_version_stay_in_sync() {
    assert_eq!(SCRIPT_API_VERSION, API_VERSION);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/types/rge_gen.d.luau");
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let generated = generate_gen_luau_defs();
    assert_eq!(
        committed, generated,
        "scripts/types/rge_gen.d.luau is out of sync with crates/rge-script/src/gen_host.rs"
    );
}
