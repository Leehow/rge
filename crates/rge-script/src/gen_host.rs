//! Hermetic, stateless offline generation Luau host (`GenHost`).
//!
//! Boundary invariant (ARCH-M3B D2):
//! This module intentionally depends ONLY on what will move into `rge-script-core`
//! (`crate::rng`, `crate::value`, `mlua`, `serde`, `serde_json`, `sha2`, `anyhow`, `std`).
//! It has ZERO dependency on `agf-*`, `rge-ui`, `HostState`, `bindings`, `module`, or `api_schema`
//! so the later crate split is a pure file move.
//!
//! Security & determinism invariants (ARCH-M3B D3–D6):
//! - D3: Luau returns integer slots or discrete intent tags; all `f32`/`f64` geometry/placement
//!   math lives in Rust. `@rge_gen` exposes no float-rounding shim.
//! - D4: Luau never observes a raw `u64`. `ScriptRng` is built in Rust from the full `u64` seed,
//!   exposed via a `GenRng` userdata whose integer methods stay strictly within `±(2^53 - 1)` and
//!   whose float methods compute in Rust; inputs containing integers outside `±(2^53 - 1)` are
//!   rejected before entering the VM.
//! - D5: Only `require("@rge_gen")` is allowed; all other `require` targets fail. M2 hardening
//!   (`ChunkMode::Text`, `lua.sandbox(true)`, deterministic `tostring` / `string.format`, no
//!   `os`/`io`/`debug`/`coroutine`/`gcinfo`/`collectgarbage`/`getfenv`/`setfenv`/`loadstring`/
//!   `dofile`/`loadfile`/`newproxy`/`math.random`/`math.randomseed`/`rge`) stays enforced.
//! - D6: Every execution returns a [`GenRuleTrace`] carrying `rule_id`, `entrypoint`,
//!   `content_sha256`, `host_version`, `seed`, and `limits` for deterministic logging and future
//!   WBC stage key hashing.

use crate::rng::ScriptRng;
use crate::value::{MAX_JSON_BYTES, MAX_JSON_NODES, json_to_lua_with_limits, lua_to_json_with_limits};
use anyhow::{Result, anyhow, bail, ensure};
use mlua::chunk::ChunkMode;
use mlua::{
    Error as LuaError, Function, Lua, MultiValue, Result as LuaResult, Table, UserData,
    UserDataMethods, Value as LuaValue, VmState,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Offline generation host contract version (bump on any semantic change).
pub const GEN_HOST_VERSION: &str = "rge-script-gen/0.1";
/// Parent `rge-script` API schema version (kept in sync with `api_schema::API_VERSION`).
pub const SCRIPT_API_VERSION: &str = "rge-script/0.1";
/// Vendored Luau / `mlua` engine tag (must match `Cargo.lock`).
pub const VM_ENGINE_TAG: &str = "mlua-0.12.3-luau-vendored";
/// Maximum integer magnitude exactly representable in IEEE-754 `f64` (`2^53 - 1`).
pub const MAX_SAFE_LUAU_INT: i64 = (1_i64 << 53) - 1;

/// ARCH-M3B D3 exact-`f32` check: returns `true` iff `v` is finite and `(v as f32) as f64 == v`.
///
/// Floats returned from Luau must pass through author-given `f32` values unchanged without
/// Luau-side floating-point arithmetic; any value with extra `f64` precision fails this check.
#[inline]
pub fn is_exact_f32(v: f64) -> bool {
    v.is_finite() && ((v as f32) as f64) == v
}

/// Validate that a Luau-returned `f64` satisfies ARCH-M3B D3 `(v as f32) as f64 == v` and
/// narrow it to `f32`.
pub fn checked_d3_exact_f32(v: f64, field: &str) -> Result<f32> {
    ensure!(
        is_exact_f32(v),
        "D3 exact-f32 violation on `{field}`: value {v:?} fails `(v as f32) as f64 == v`"
    );
    Ok(v as f32)
}

const MIN_MEMORY_LIMIT_BYTES: usize = 64 * 1024;
const MAX_FREEZE_DEPTH: usize = 64;

/// Lowercase 64-character hex SHA-256 digest of raw bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Host version quadruple bound into every [`LuauRuleRef`] and [`GenRuleTrace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptHostVersion {
    pub gen_host_version: String,
    pub script_api_version: String,
    pub crate_version: String,
    pub vm_engine: String,
}

impl ScriptHostVersion {
    pub fn current() -> Self {
        Self {
            gen_host_version: GEN_HOST_VERSION.to_string(),
            script_api_version: SCRIPT_API_VERSION.to_string(),
            crate_version: env!("CARGO_PKG_VERSION").to_string(),
            vm_engine: VM_ENGINE_TAG.to_string(),
        }
    }
}

/// Content-addressed identity of a single offline generation Luau rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LuauRuleRef {
    /// Repo-relative logical identifier (e.g. `"scripts/gen/turntable_default.luau"` or
    /// `"builtin:turntable_default"`). Local absolute paths and `..` segments are rejected.
    pub rule_id: String,
    /// Exported Luau function name on the returned module table (e.g. `"plan_turntable"`).
    pub entrypoint: String,
    /// Lowercase 64-hex SHA-256 of the UTF-8 rule source bytes.
    pub content_sha256: String,
    /// Host version quadruple that executes this rule.
    pub host_version: ScriptHostVersion,
}

impl LuauRuleRef {
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.rule_id.is_empty(), "rule_id must not be empty");
        ensure!(
            !self.rule_id.starts_with('/')
                && !self.rule_id.contains('\\')
                && !self.rule_id.split('/').any(|seg| seg == ".."),
            "rule_id `{}` must be a safe repo-relative or logical identifier (no absolute paths or `..`)",
            self.rule_id
        );
        // Reject Windows drive-letter paths like `C:/...` while allowing logical `builtin:...` IDs.
        if let Some((prefix, _)) = self.rule_id.split_once(':') {
            ensure!(
                prefix.len() != 1 || !prefix.as_bytes()[0].is_ascii_alphabetic(),
                "rule_id `{}` must not be a drive-qualified path",
                self.rule_id
            );
        }
        ensure!(
            is_valid_luau_ident(&self.entrypoint),
            "entrypoint `{}` must be a valid ASCII Luau identifier",
            self.entrypoint
        );
        ensure!(
            self.content_sha256.len() == 64
                && self
                    .content_sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "content_sha256 must be 64 lowercase hex characters"
        );
        ensure!(
            !self.host_version.gen_host_version.is_empty(),
            "host_version.gen_host_version must not be empty"
        );
        Ok(())
    }
}

fn is_valid_luau_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// In-memory Luau rule source paired with its verified [`LuauRuleRef`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuauRuleSource {
    pub rule_ref: LuauRuleRef,
    pub source: Arc<str>,
}

impl LuauRuleSource {
    /// Construct a rule source from UTF-8 text, computing `content_sha256` and stamping the
    /// current [`ScriptHostVersion`].
    pub fn new(
        rule_id: impl Into<String>,
        entrypoint: impl Into<String>,
        source: impl Into<Arc<str>>,
    ) -> Result<Self> {
        let source = source.into();
        let rule_ref = LuauRuleRef {
            rule_id: rule_id.into(),
            entrypoint: entrypoint.into(),
            content_sha256: sha256_hex(source.as_bytes()),
            host_version: ScriptHostVersion::current(),
        };
        rule_ref.validate()?;
        Ok(Self { rule_ref, source })
    }

    /// Construct from an explicit [`LuauRuleRef`] and source text, failing if `content_sha256`
    /// does not match `sha256(source)`.
    pub fn from_parts(rule_ref: LuauRuleRef, source: impl Into<Arc<str>>) -> Result<Self> {
        let source = source.into();
        let s = Self { rule_ref, source };
        s.verify_digest()?;
        Ok(s)
    }

    /// Re-verify rule reference validity and `sha256(source) == content_sha256`.
    pub fn verify_digest(&self) -> Result<()> {
        self.rule_ref.validate()?;
        let actual = sha256_hex(self.source.as_bytes());
        ensure!(
            actual == self.rule_ref.content_sha256,
            "Luau rule `{}` digest mismatch: expected {}, got {actual}",
            self.rule_ref.rule_id,
            self.rule_ref.content_sha256
        );
        Ok(())
    }
}

/// Deterministic resource limits for an offline generation call (included in [`GenRuleTrace`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenLimits {
    pub memory_limit_bytes: usize,
    pub max_interrupt_steps: u64,
    pub max_output_nodes: usize,
    pub max_output_bytes: usize,
}

impl Default for GenLimits {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 16 * 1024 * 1024,
            max_interrupt_steps: 500_000,
            max_output_nodes: MAX_JSON_NODES,
            max_output_bytes: MAX_JSON_BYTES,
        }
    }
}

impl GenLimits {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.memory_limit_bytes >= MIN_MEMORY_LIMIT_BYTES,
            "GenLimits::memory_limit_bytes ({}) must be >= {MIN_MEMORY_LIMIT_BYTES}",
            self.memory_limit_bytes
        );
        ensure!(
            self.max_interrupt_steps >= 1,
            "GenLimits::max_interrupt_steps must be >= 1"
        );
        ensure!(
            self.max_output_nodes >= 1,
            "GenLimits::max_output_nodes must be >= 1"
        );
        ensure!(
            self.max_output_bytes >= 1,
            "GenLimits::max_output_bytes must be >= 1"
        );
        Ok(())
    }
}

/// Provenance trace logged by B1/B2 and ready to join future WBC stage keys (ARCH-M3B D6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenRuleTrace {
    pub rule: LuauRuleRef,
    pub seed: u64,
    pub limits: GenLimits,
}

impl GenRuleTrace {
    /// Compact deterministic log summary (no wall-clock time, no absolute paths).
    pub fn log_line(&self) -> String {
        format!(
            "rule_id={} entrypoint={} sha256={} host={} seed={}",
            self.rule.rule_id,
            self.rule.entrypoint,
            self.rule.content_sha256,
            self.rule.host_version.gen_host_version,
            self.seed,
        )
    }
}

/// Deterministic RNG userdata passed as the explicit 2nd argument to Luau generation rules.
///
/// Obeys ARCH-M3B D4: never exposes the raw `u64` seed; integer outputs are guaranteed strictly
/// within `-(2^53 - 1)..=(2^53 - 1)` and all floating-point range math is computed in Rust.
#[derive(Clone, Debug)]
struct GenRng(ScriptRng);

impl UserData for GenRng {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("next_u32", |_, this, ()| Ok(this.0.next_u32()));
        methods.add_method_mut("next_f32", |_, this, ()| Ok(f64::from(this.0.next_f32())));
        methods.add_method_mut("next_f64", |_, this, ()| Ok(this.0.next_f64()));
        methods.add_method_mut("range_f32", |_, this, (lo, hi): (f64, f64)| {
            if !lo.is_finite() || !hi.is_finite() {
                return Err(LuaError::RuntimeError(format!(
                    "GenRng:range_f32 requires finite bounds (got [{lo}, {hi}])"
                )));
            }
            let lo32 = lo as f32;
            let hi32 = hi as f32;
            if !lo32.is_finite() || !hi32.is_finite() {
                return Err(LuaError::RuntimeError(format!(
                    "GenRng:range_f32 bounds overflow f32 (got [{lo}, {hi}])"
                )));
            }
            if hi32 <= lo32 {
                return Ok(f64::from(lo32));
            }
            let u = this.0.next_f32();
            let span = hi32 - lo32;
            let val = if span.is_finite() {
                lo32 + span * u
            } else {
                lo32 * (1.0 - u) + hi32 * u
            };
            let clamped = if !val.is_finite() || val >= hi32 {
                lo32
            } else {
                val
            };
            Ok(f64::from(clamped))
        });
        methods.add_method_mut("range_f64", |_, this, (lo, hi): (f64, f64)| {
            if !lo.is_finite() || !hi.is_finite() {
                return Err(LuaError::RuntimeError(format!(
                    "GenRng:range_f64 requires finite bounds (got [{lo}, {hi}])"
                )));
            }
            Ok(this.0.range_f64(lo, hi))
        });
        methods.add_method_mut("int", |_, this, (lo, hi): (f64, f64)| {
            let lo_i = checked_safe_luau_int(lo, "GenRng:int lo")?;
            let hi_i = checked_safe_luau_int(hi, "GenRng:int hi")?;
            let drawn = this.0.int_range(lo_i, hi_i);
            debug_assert!(drawn.abs() <= MAX_SAFE_LUAU_INT);
            Ok(drawn)
        });
        methods.add_method("fork", |_, this, tag: String| Ok(GenRng(this.0.fork(&tag))));
    }
}

fn checked_safe_luau_int(v: f64, label: &str) -> LuaResult<i64> {
    if !v.is_finite() || v.fract() != 0.0 {
        return Err(LuaError::RuntimeError(format!(
            "{label} must be a finite integer (got {v})"
        )));
    }
    if v.abs() > (MAX_SAFE_LUAU_INT as f64) {
        return Err(LuaError::RuntimeError(format!(
            "{label} ({v}) exceeds exact Luau integer bound ±{MAX_SAFE_LUAU_INT} (2^53 - 1)"
        )));
    }
    Ok(v as i64)
}

/// Pure, stateless, hermetic offline generation Luau host.
///
/// Each [`GenHost::run_rule`] / [`GenHost::run_rule_traced`] invocation executes in a fresh,
/// isolated Luau VM with frozen stdlib, frozen module environment/exports, and a fresh
/// call-scoped `ScriptRng::from_seed(seed)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenHost {
    limits: GenLimits,
}

impl GenHost {
    pub fn new(limits: GenLimits) -> Result<Self> {
        limits.validate()?;
        Ok(Self { limits })
    }

    pub fn limits(&self) -> GenLimits {
        self.limits
    }

    /// Execute `rule.rule_ref.entrypoint(input, rng)` in a fresh hermetic sandbox and deserialize
    /// its tagged-union return value.
    pub fn run_rule<I, O>(&self, rule: &LuauRuleSource, seed: u64, input: &I) -> Result<O>
    where
        I: Serialize,
        O: DeserializeOwned,
    {
        let (out, _) = self.run_rule_traced(rule, seed, input)?;
        Ok(out)
    }

    /// Execute `rule` hermetically and return both the deserialized output and its [`GenRuleTrace`].
    pub fn run_rule_traced<I, O>(
        &self,
        rule: &LuauRuleSource,
        seed: u64,
        input: &I,
    ) -> Result<(O, GenRuleTrace)>
    where
        I: Serialize,
        O: DeserializeOwned,
    {
        rule.verify_digest()?;
        let expected_host = ScriptHostVersion::current();
        ensure!(
            rule.rule_ref.host_version == expected_host,
            "Luau rule `{}` host_version mismatch: rule expects {:?}, host is {:?}",
            rule.rule_ref.rule_id,
            rule.rule_ref.host_version,
            expected_host
        );

        let input_json = serde_json::to_value(input)
            .map_err(|e| anyhow!("serialize input for `{}`: {e}", rule.rule_ref.rule_id))?;
        validate_json_no_raw_u64(&input_json, "$")?;

        let lua = Lua::new();
        let base_env = install_gen_sandbox(&lua, self.limits)
            .map_err(|e| anyhow!("install GenHost sandbox: {e}"))?;

        lua.sandbox(true)
            .map_err(|e| anyhow!("enable Luau sandbox: {e}"))?;
        lua.set_memory_limit(self.limits.memory_limit_bytes)
            .map_err(|e| anyhow!("set GenHost memory limit: {e}"))?;

        let step_counter = Arc::new(AtomicU64::new(0));
        let counter_ref = Arc::clone(&step_counter);
        let max_steps = self.limits.max_interrupt_steps;
        lua.set_interrupt(move |_lua| {
            let n = counter_ref.fetch_add(1, Ordering::Relaxed) + 1;
            if n > max_steps {
                return Err(LuaError::RuntimeError(format!(
                    "GEN_STEP_LIMIT: rule exceeded {max_steps} interrupt steps"
                )));
            }
            Ok(VmState::Continue)
        });

        let env = create_isolated_env(&lua, &base_env)
            .map_err(|e| anyhow!("create isolated rule env: {e}"))?;

        // Load module top-level in ChunkMode::Text (rejects precompiled bytecode).
        // RNG is intentionally NOT exposed during top-level module evaluation.
        let chunk_fn = lua
            .load(rule.source.as_ref())
            .set_mode(ChunkMode::Text)
            .set_name(format!("@{}", rule.rule_ref.rule_id))
            .set_environment(env.clone())
            .into_function()
            .map_err(|e| anyhow!("compile Luau rule `{}`: {e}", rule.rule_ref.rule_id))?;

        let mod_val = chunk_fn
            .call::<LuaValue>(())
            .map_err(|e| anyhow!("evaluate Luau rule `{}`: {e}", rule.rule_ref.rule_id))?;
        let mod_tbl = match mod_val {
            LuaValue::Table(t) => t,
            other => bail!(
                "Luau rule `{}` must return a module table (got `{}`)",
                rule.rule_ref.rule_id,
                other.type_name()
            ),
        };

        // Freeze both module environment and returned module table graph so the entrypoint
        // cannot mutate module globals or module-level tables.
        let mut frozen = HashSet::new();
        freeze_table_recursive(&env, 0, &mut frozen)
            .map_err(|e| anyhow!("freeze rule env `{}`: {e}", rule.rule_ref.rule_id))?;
        freeze_table_recursive(&mod_tbl, 0, &mut frozen)
            .map_err(|e| anyhow!("freeze rule module `{}`: {e}", rule.rule_ref.rule_id))?;

        let entry_val: LuaValue = mod_tbl.get(rule.rule_ref.entrypoint.as_str()).map_err(|e| {
            anyhow!(
                "lookup entrypoint `{}` on rule `{}`: {e}",
                rule.rule_ref.entrypoint,
                rule.rule_ref.rule_id
            )
        })?;
        let entry_fn = match entry_val {
            LuaValue::Function(f) => f,
            other => bail!(
                "Luau rule `{}` missing function entrypoint `{}` (got `{}`)",
                rule.rule_ref.rule_id,
                rule.rule_ref.entrypoint,
                other.type_name()
            ),
        };

        let lua_input = json_to_lua_with_limits(
            &lua,
            &input_json,
            self.limits.max_output_nodes,
            self.limits.max_output_bytes,
        )
        .map_err(|e| anyhow!("convert input for `{}`: {e}", rule.rule_ref.rule_id))?;
        if let LuaValue::Table(ref t) = lua_input {
            let mut in_frozen = HashSet::new();
            freeze_table_recursive(t, 0, &mut in_frozen)
                .map_err(|e| anyhow!("freeze input for `{}`: {e}", rule.rule_ref.rule_id))?;
        }
        let rng_ud = lua
            .create_userdata(GenRng(ScriptRng::from_seed(seed)))
            .map_err(|e| anyhow!("create GenRng userdata: {e}"))?;

        let ret_val = entry_fn
            .call::<LuaValue>((lua_input, rng_ud))
            .map_err(|e| {
                anyhow!(
                    "Luau rule `{}.{}` failed: {e}",
                    rule.rule_ref.rule_id,
                    rule.rule_ref.entrypoint
                )
            })?;

        let out_json = lua_to_json_with_limits(
            &ret_val,
            self.limits.max_output_nodes,
            self.limits.max_output_bytes,
        )
        .map_err(|e| {
            anyhow!(
                "convert return of `{}.{}`: {e}",
                rule.rule_ref.rule_id,
                rule.rule_ref.entrypoint
            )
        })?;

        let output: O = serde_json::from_value(out_json).map_err(|e| {
            anyhow!(
                "deserialize return of `{}.{}`: {e}",
                rule.rule_ref.rule_id,
                rule.rule_ref.entrypoint
            )
        })?;

        let trace = GenRuleTrace {
            rule: rule.rule_ref.clone(),
            seed,
            limits: self.limits,
        };
        Ok((output, trace))
    }
}

fn validate_json_no_raw_u64(value: &JsonValue, path: &str) -> Result<()> {
    match value {
        JsonValue::Number(n) => {
            if let Some(u) = n.as_u64() {
                ensure!(
                    u <= MAX_SAFE_LUAU_INT as u64,
                    "input integer `{u}` at `{path}` exceeds exact Luau bound {MAX_SAFE_LUAU_INT} (D4: raw u64 must not cross into Luau)"
                );
            } else if let Some(i) = n.as_i64() {
                ensure!(
                    i.abs() <= MAX_SAFE_LUAU_INT,
                    "input integer `{i}` at `{path}` exceeds exact Luau bound ±{MAX_SAFE_LUAU_INT}"
                );
            }
            Ok(())
        }
        JsonValue::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                validate_json_no_raw_u64(item, &format!("{path}[{idx}]"))?;
            }
            Ok(())
        }
        JsonValue::Object(map) => {
            for (k, v) in map {
                validate_json_no_raw_u64(v, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        JsonValue::Null | JsonValue::Bool(_) | JsonValue::String(_) => Ok(()),
    }
}

fn create_isolated_env(lua: &Lua, base_env: &Table) -> LuaResult<Table> {
    let env = lua.create_table()?;
    let mt = lua.create_table()?;
    mt.set("__index", base_env.clone())?;
    mt.set("__metatable", "locked")?;
    mt.set_readonly(true);
    env.set_metatable(Some(mt))?;
    Ok(env)
}

fn freeze_table_recursive(
    tbl: &Table,
    depth: usize,
    visited: &mut HashSet<usize>,
) -> LuaResult<()> {
    if depth > MAX_FREEZE_DEPTH {
        return Err(LuaError::RuntimeError(format!(
            "table nesting depth exceeds freeze limit ({MAX_FREEZE_DEPTH})"
        )));
    }
    let ptr = tbl.to_pointer() as usize;
    if !visited.insert(ptr) {
        return Ok(());
    }
    for pair in tbl.clone().pairs::<LuaValue, LuaValue>() {
        let (k, v) = pair?;
        if let LuaValue::Table(kt) = k {
            freeze_table_recursive(&kt, depth + 1, visited)?;
        }
        if let LuaValue::Table(vt) = v {
            freeze_table_recursive(&vt, depth + 1, visited)?;
        }
    }
    tbl.set_readonly(true);
    Ok(())
}

fn install_gen_sandbox(lua: &Lua, limits: GenLimits) -> LuaResult<Table> {
    harden_deterministic_stdlib(lua)?;

    let globals = lua.globals();

    // Remove ambient randomness from `math` so all randomness goes through the explicit `rng` arg.
    let math_tbl: Table = globals.get("math")?;
    math_tbl.set("random", LuaValue::Nil)?;
    math_tbl.set("randomseed", LuaValue::Nil)?;

    // Build frozen `@rge_gen` stdlib table (D3/D5: no float-rounding shim, no runtime rge.* API).
    let rge_gen = lua.create_table()?;
    rge_gen.set("host_version", GEN_HOST_VERSION)?;
    rge_gen.set(
        "assert",
        lua.create_function(|_, (cond, msg): (LuaValue, Option<String>)| {
            let truthy = !matches!(cond, LuaValue::Nil | LuaValue::Boolean(false));
            if !truthy {
                return Err(LuaError::RuntimeError(format!(
                    "rge_gen.assert failed: {}",
                    msg.unwrap_or_else(|| "assertion failed".into())
                )));
            }
            Ok(())
        })?,
    )?;
    let max_nodes = limits.max_output_nodes;
    let max_bytes = limits.max_output_bytes;
    rge_gen.set(
        "assert_eq",
        lua.create_function(
            move |_, (actual, expected, msg): (LuaValue, LuaValue, Option<String>)| {
                let a = lua_to_json_with_limits(&actual, max_nodes, max_bytes)?;
                let b = lua_to_json_with_limits(&expected, max_nodes, max_bytes)?;
                if a != b {
                    return Err(LuaError::RuntimeError(format!(
                        "rge_gen.assert_eq failed{}: actual={a} expected={b}",
                        msg.map(|m| format!(" ({m})")).unwrap_or_default()
                    )));
                }
                Ok(())
            },
        )?,
    )?;
    rge_gen.set(
        "wrap_u32",
        lua.create_function(|_, x: f64| -> LuaResult<u32> {
            let xi = checked_safe_luau_int(x, "rge_gen.wrap_u32")?;
            Ok(xi.rem_euclid(1_i64 << 32) as u32)
        })?,
    )?;
    rge_gen.set_readonly(true);

    // D5: only `require("@rge_gen")` is permitted; any other module target errors.
    let require_fn = lua.create_function(move |_, target: String| match target.as_str() {
        "@rge_gen" => Ok(rge_gen.clone()),
        other => Err(LuaError::RuntimeError(format!(
            "GenHost require only allows `@rge_gen` (got `{other}`)"
        ))),
    })?;
    globals.set("require", require_fn)?;

    // Strip non-deterministic, runtime-host, and escape globals (D5 + M2 hardening).
    for forbidden in [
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
    ] {
        globals.set(forbidden, LuaValue::Nil)?;
    }

    // Build explicit minimal read-only whitelist base environment.
    let base_env = lua.create_table()?;
    for name in [
        "_VERSION",
        "assert",
        "error",
        "ipairs",
        "next",
        "pairs",
        "pcall",
        "xpcall",
        "rawequal",
        "rawget",
        "rawlen",
        "rawset",
        "select",
        "tonumber",
        "tostring",
        "type",
        "typeof",
        "unpack",
        "getmetatable",
        "setmetatable",
        "math",
        "string",
        "table",
        "bit32",
        "utf8",
        "vector",
        "buffer",
        "require",
    ] {
        let v: LuaValue = globals.get(name)?;
        if !matches!(v, LuaValue::Nil) {
            if let LuaValue::Table(ref t) = v {
                t.set_readonly(true);
            }
            base_env.set(name, v)?;
        }
    }
    base_env.set("_G", base_env.clone())?;
    base_env.set_readonly(true);
    Ok(base_env)
}

/// Deterministic `tostring` & `string.format` hardening (strips pointer addresses & rejects `%p`).
fn harden_deterministic_stdlib(lua: &Lua) -> LuaResult<()> {
    let globals = lua.globals();
    let orig_tostring: Function = globals.get("tostring")?;

    let orig_ts_for_global = orig_tostring.clone();
    globals.set(
        "tostring",
        lua.create_function(move |_, val: LuaValue| {
            deterministic_value_to_string(&orig_ts_for_global, &val)
        })?,
    )?;

    let string_tbl: Table = globals.get("string")?;
    let orig_format: Function = string_tbl.get("format")?;
    let orig_ts_for_fmt = orig_tostring;
    string_tbl.set(
        "format",
        lua.create_function(move |lua, mut args: MultiValue| -> LuaResult<String> {
            let Some(fmt_val) = args.pop_front() else {
                return Err(LuaError::RuntimeError(
                    "string.format requires a format string".into(),
                ));
            };
            let fmt_str = match &fmt_val {
                LuaValue::String(s) => s.to_str()?.to_string(),
                other => deterministic_value_to_string(&orig_ts_for_fmt, other)?,
            };
            let specs = parse_format_specifiers(&fmt_str)?;
            let mut sanitized = Vec::with_capacity(args.len() + 1);
            sanitized.push(LuaValue::String(lua.create_string(&fmt_str)?));
            for (idx, arg) in args.into_iter().enumerate() {
                let is_str_spec = matches!(specs.get(idx), Some('s') | Some('*'));
                let is_primitive = matches!(
                    arg,
                    LuaValue::Nil
                        | LuaValue::Boolean(_)
                        | LuaValue::Integer(_)
                        | LuaValue::Number(_)
                        | LuaValue::String(_)
                        | LuaValue::Vector(_)
                );
                if is_str_spec && !is_primitive {
                    let s = deterministic_value_to_string(&orig_ts_for_fmt, &arg)?;
                    sanitized.push(LuaValue::String(lua.create_string(&s)?));
                } else {
                    sanitized.push(arg);
                }
            }
            orig_format.call::<String>(MultiValue::from_vec(sanitized))
        })?,
    )?;

    Ok(())
}

fn deterministic_value_to_string(orig_tostring: &Function, val: &LuaValue) -> LuaResult<String> {
    match val {
        LuaValue::Nil
        | LuaValue::Boolean(_)
        | LuaValue::Integer(_)
        | LuaValue::Number(_)
        | LuaValue::String(_)
        | LuaValue::Vector(_) => orig_tostring.call::<String>(val.clone()),
        LuaValue::Table(t) => {
            if let Some(mt) = t.metatable()
                && let Ok(LuaValue::Function(f)) = mt.get::<LuaValue>("__tostring")
            {
                return f.call::<String>(t.clone());
            }
            Ok("table".to_string())
        }
        LuaValue::Function(_) => Ok("function".to_string()),
        LuaValue::Thread(_) => Ok("thread".to_string()),
        other => Ok(other.type_name().to_string()),
    }
}

fn parse_format_specifiers(fmt: &str) -> LuaResult<Vec<char>> {
    let bytes = fmt.as_bytes();
    let mut specs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'%' {
            i += 1;
            continue;
        }
        while i < bytes.len()
            && matches!(
                bytes[i],
                b'-' | b'+' | b' ' | b'#' | b'.' | b'0'..=b'9'
            )
        {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let spec = bytes[i] as char;
        if spec == 'p' {
            return Err(LuaError::RuntimeError(
                "string.format `%p` is disabled in deterministic sandbox".into(),
            ));
        }
        specs.push(spec);
        i += 1;
    }
    Ok(specs)
}

/// Emit `scripts/types/rge_gen.d.luau` matching the `@rge_gen` offline generation contract.
pub fn generate_gen_luau_defs() -> String {
    format!(
        r#"--!strict
-- AUTO-GENERATED by `rge-script` (`crates/rge-script/src/gen_host.rs`).
-- Schema: {GEN_HOST_VERSION} — DO NOT EDIT BY HAND.

--- Deterministic call-scoped PRNG passed as the 2nd argument to offline generation rules.
--- Never exposes the raw u64 seed; integer methods stay strictly within +-(2^53 - 1).
export type GenRng = {{
	--- Next uniform 32-bit unsigned integer in `[0, 2^32 - 1]`.
	next_u32: (self: GenRng) -> number,
	--- Next uniform float in `[0, 1)` computed in Rust (`f32` resolution).
	next_f32: (self: GenRng) -> number,
	--- Next uniform float in `[0, 1)` computed in Rust (`f64` resolution).
	next_f64: (self: GenRng) -> number,
	--- Uniform float in `[lo, hi)` computed in Rust (`f32` resolution).
	range_f32: (self: GenRng, lo: number, hi: number) -> number,
	--- Uniform float in `[lo, hi)` computed in Rust (`f64` resolution).
	range_f64: (self: GenRng, lo: number, hi: number) -> number,
	--- Uniform inclusive integer in `[lo, hi]`; bounds must be exact integers within `±(2^53 - 1)`.
	int: (self: GenRng, lo: number, hi: number) -> number,
	--- Derive a deterministic independent child stream tagged by `tag`.
	fork: (self: GenRng, tag: string) -> GenRng,
}}

--- Frozen pure helper library returned by `local rge_gen = require("@rge_gen")`.
export type RgeGenStd = {{
	host_version: string,
	--- Assert that `cond` is truthy; raises a deterministic Luau error with `message` otherwise.
	assert: (cond: any, message: string?) -> (),
	--- Assert structural equality between `actual` and `expected`.
	assert_eq: (actual: any, expected: any, message: string?) -> (),
	--- Exact modular u32 integer wrap into `[0, 2^32 - 1]`.
	wrap_u32: (x: number) -> number,
}}

--- Offline generation stdlib binding returned by `local rge_gen = require("@rge_gen")`.
return (nil :: any) :: RgeGenStd
"#
    )
}
