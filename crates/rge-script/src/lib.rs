//! `rge-script`: sandboxed Luau scripting host for RGE (API v0).
//!
//! Features:
//! - Luau VM (`mlua 0.12.3`, features `luau` + `vendored`) with explicit frozen whitelist globals,
//!   locked per-module environments, text-only chunk loading, memory limit, and per-tick step &
//!   event budgets.
//! - Complete API v0 (`rge.time`, `rge.input`, `rge.entity`, `rge.camera`, `rge.world`,
//!   `rge.geom`, `rge.ui`, `rge.audio`, `rge.log`, `rge.rng`, plus `rge.on_frame`, `rge.off_frame`,
//!   `rge.on_event`, `rge.off_event`, `rge.emit`, `rge.assert`, `rge.assert_eq`).
//! - Transactional hot reload (`{ state, on_reload(old_state) }`) with deep-cloned state snapshots,
//!   host-state rollback on errors, in-place callback ordering, and failed-hash polling dedup.
//! - Automatic strict Luau type definitions (`rge.d.luau`) emitted from Rust API declarations.
//! - Deterministic engine-seeded per-module forked RNG (`Xoshiro256**`) integrated with `agf-core`.
pub mod api_schema;
pub mod bindings;
pub mod gen_host;
pub mod module;
pub mod replay;
pub mod rng;
pub mod value;
pub mod world_state;

use crate::bindings::{CallbackRegistry, ModuleScopeGuard};
use crate::module::{
    LoadedModule, call_module_fn, load_module_source, module_state_json, poll_file_module,
    read_script_file, reload_module_source,
};
use crate::value::{json_to_lua, lua_to_json};
use crate::world_state::HostState;
use agf_core::play::input::InputFrame;
use agf_core::{Camera, Scene};
use anyhow::{Context, Result, anyhow, bail, ensure};
use mlua::chunk::ChunkMode;
use mlua::{Error as LuaError, Function, Lua, RegistryKey, Table, Value, VmState};
use rge_ui::UiAction;
use serde_json::Value as JsonValue;
use std::cell::{Ref, RefCell, RefMut};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use crate::api_schema::{API_VERSION, generate_luau_defs};
pub use crate::gen_host::{
    GEN_HOST_VERSION, GenHost, GenLimits, GenRuleTrace, LuauRuleRef, LuauRuleSource,
    MAX_SAFE_LUAU_INT, SCRIPT_API_VERSION, ScriptHostVersion, VM_ENGINE_TAG,
    checked_d3_exact_f32, generate_gen_luau_defs, is_exact_f32,
};
pub use crate::module::ReloadOutcome;
pub use crate::replay::{ReplayReport, ScriptReplaySession};
pub use crate::rng::ScriptRng;
pub use crate::world_state::{
    AnimPlaybackRequest, AudioCommand, CameraFollow, CameraPose, EntityAttachment, EntityRecord,
    EntityTransform, LogEntry, LogLevel, MoveToOrder, PickResult, ResourceLimits,
};

/// Resource limits and determinism parameters for a [`ScriptHost`].
#[derive(Clone, Debug)]
pub struct ScriptConfig {
    /// Engine RNG seed (matches `agf_core::Clock::seed`).
    pub seed: u64,
    /// Fixed simulation tick rate (Hz).
    pub tick_hz: f32,
    /// Hard Luau heap cap in bytes (`Lua::set_memory_limit`).
    pub memory_limit_bytes: usize,
    /// Total interrupt callback budget per tick or top-level host-to-script call (stops infinite loops).
    pub max_interrupt_steps: u64,
    /// Maximum total events dispatched in a single tick / `emit_event` drain.
    pub max_events_per_tick: usize,
    /// Maximum cascading event-dispatch passes in a single tick / `emit_event` drain.
    pub max_event_passes: usize,
    /// Native host resource ceilings (meshes, routines, entities, queues, callbacks).
    pub resource_limits: ResourceLimits,
}

impl Default for ScriptConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            tick_hz: 60.0,
            memory_limit_bytes: 32 * 1024 * 1024,
            max_interrupt_steps: 250_000,
            max_events_per_tick: 1_024,
            max_event_passes: 8,
            resource_limits: ResourceLimits::default(),
        }
    }
}

/// Sandboxed Luau script host owning a single Luau VM, isolated modules, and deterministic host state.
pub struct ScriptHost {
    lua: Lua,
    base_env_key: RegistryKey,
    host: Rc<RefCell<HostState>>,
    callbacks: Rc<RefCell<CallbackRegistry>>,
    modules: BTreeMap<String, LoadedModule>,
    step_counter: Arc<AtomicU64>,
    max_interrupt_steps: u64,
    max_events_per_tick: usize,
    max_event_passes: usize,
}

impl ScriptHost {
    /// Create a new sandboxed Luau host with API v0 installed and frozen.
    pub fn new(config: ScriptConfig) -> Result<Self> {
        ensure!(
            config.tick_hz.is_finite() && config.tick_hz > 0.0,
            "ScriptConfig::tick_hz must be finite and > 0 (got {})",
            config.tick_hz
        );
        let lua = Lua::new();
        let host = Rc::new(RefCell::new(HostState::with_limits(
            config.seed,
            config.tick_hz,
            config.resource_limits.clone(),
        )));
        let callbacks = Rc::new(RefCell::new(CallbackRegistry::new(
            config.resource_limits.max_callbacks,
        )));

        let base_env = bindings::install(&lua, Rc::clone(&host), Rc::clone(&callbacks))
            .map_err(|e| anyhow!("install rge API v0 bindings: {e}"))?;
        let base_env_key = lua
            .create_registry_value(base_env)
            .map_err(|e| anyhow!("store frozen base environment: {e}"))?;

        lua.sandbox(true)
            .map_err(|e| anyhow!("enable Luau sandbox: {e}"))?;

        lua.set_memory_limit(config.memory_limit_bytes)
            .map_err(|e| anyhow!("set Luau memory limit: {e}"))?;

        let step_counter = Arc::new(AtomicU64::new(0));
        let counter_ref = Arc::clone(&step_counter);
        let limit = config.max_interrupt_steps.max(1);
        lua.set_interrupt(move |_lua| {
            let n = counter_ref.fetch_add(1, Ordering::Relaxed) + 1;
            if n > limit {
                return Err(LuaError::RuntimeError(format!(
                    "SCRIPT_STEP_LIMIT: script exceeded {limit} interrupt steps"
                )));
            }
            Ok(VmState::Continue)
        });

        Ok(Self {
            lua,
            base_env_key,
            host,
            callbacks,
            modules: BTreeMap::new(),
            step_counter,
            max_interrupt_steps: limit,
            max_events_per_tick: config.max_events_per_tick.max(1),
            max_event_passes: config.max_event_passes.max(1),
        })
    }

    fn base_env(&self) -> Result<Table> {
        self.lua
            .registry_value(&self.base_env_key)
            .map_err(|e| anyhow!("lookup frozen base environment: {e}"))
    }

    fn reset_step_budget(&self) {
        self.step_counter.store(0, Ordering::Relaxed);
    }

    pub fn max_interrupt_steps(&self) -> u64 {
        self.max_interrupt_steps
    }

    /// Borrow the deterministic CPU host state immutably.
    pub fn state(&self) -> Ref<'_, HostState> {
        self.host.borrow()
    }

    /// Borrow the deterministic CPU host state mutably.
    pub fn state_mut(&self) -> RefMut<'_, HostState> {
        self.host.borrow_mut()
    }

    /// Supply the current tick's `InputFrame` (from `agf_core::play::input::InputMapper`).
    pub fn set_input_frame(&self, frame: InputFrame) {
        self.host.borrow_mut().input = frame;
    }

    /// Supply pointer coordinates (physical pixels) for `rge.input.pointer` / `pick_*`.
    pub fn set_pointer(&self, px: f32, py: f32) {
        if px.is_finite() && py.is_finite() {
            self.host.borrow_mut().pointer = [px, py];
        }
    }

    /// Attach a CPU `Camera` + `Scene` used by `rge.input.pick_world` and `rge.input.pick_ground`.
    pub fn set_pick_scene(&self, camera: Camera, scene: Scene) {
        self.host.borrow_mut().pick_scene = Some((camera, scene));
    }

    /// Deliver incoming `rge-ui` actions to be polled via `rge.ui.poll_actions()`.
    pub fn push_ui_actions(&self, actions: impl IntoIterator<Item = UiAction>) {
        self.host.borrow_mut().ui_actions_in.extend(actions);
    }

    /// Load a sandboxed Luau module from in-memory source code.
    /// If a module with the same `name` already exists, the old module stays intact if loading fails.
    pub fn load_module(&mut self, name: &str, source: &str) -> Result<()> {
        self.reset_step_budget();
        let base_env = self.base_env()?;
        let loaded = load_module_source(
            &self.lua,
            &base_env,
            &self.host,
            &self.callbacks,
            name,
            source,
            None,
        )?;
        if let Some(old) = self.modules.insert(name.to_string(), loaded) {
            let _ = self.lua.remove_registry_value(old.table_key);
            let _ = self.lua.remove_registry_value(old.state_key);
        }
        Ok(())
    }

    /// Load a sandboxed Luau module from a `.luau` file on disk (eligible for hot reload).
    pub fn load_file(&mut self, name: &str, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref().to_path_buf();
        let source = read_script_file(&path)?;
        self.reset_step_budget();
        let base_env = self.base_env()?;
        let loaded = load_module_source(
            &self.lua,
            &base_env,
            &self.host,
            &self.callbacks,
            name,
            &source,
            Some(path),
        )?;
        if let Some(old) = self.modules.insert(name.to_string(), loaded) {
            let _ = self.lua.remove_registry_value(old.table_key);
            let _ = self.lua.remove_registry_value(old.state_key);
        }
        Ok(())
    }

    /// Hot-reload a loaded module from new source text (`{ state, on_reload(old_state) }`).
    pub fn reload_module(&mut self, name: &str, new_source: &str) -> Result<ReloadOutcome> {
        self.reset_step_budget();
        let base_env = self.base_env()?;
        let existing = self
            .modules
            .get_mut(name)
            .with_context(|| format!("module `{name}` is not loaded"))?;
        Ok(reload_module_source(
            &self.lua,
            &base_env,
            &self.host,
            &self.callbacks,
            existing,
            new_source,
        ))
    }

    /// Poll all file-backed modules on disk and hot-reload any whose content changed.
    pub fn poll_hot_reload(&mut self) -> Vec<ReloadOutcome> {
        let Ok(base_env) = self.base_env() else {
            return Vec::new();
        };
        let mut outcomes = Vec::new();
        for existing in self.modules.values_mut() {
            self.step_counter.store(0, Ordering::Relaxed);
            let outcome = poll_file_module(
                &self.lua,
                &base_env,
                &self.host,
                &self.callbacks,
                existing,
            );
            if !matches!(outcome, ReloadOutcome::Unchanged) {
                outcomes.push(outcome);
            }
        }
        outcomes
    }

    /// Current live version number of a loaded module (starts at 1, increments on reload).
    pub fn module_version(&self, name: &str) -> Option<u64> {
        self.modules.get(name).map(|m| m.version)
    }

    /// Inspect a loaded module's `state` table as JSON.
    pub fn module_state_json(&self, name: &str) -> Result<JsonValue> {
        let m = self
            .modules
            .get(name)
            .with_context(|| format!("module `{name}` is not loaded"))?;
        module_state_json(&self.lua, m)
    }

    /// Call an exported function `fn_name` on module `name` with JSON arguments and return JSON.
    pub fn call_json(
        &self,
        module_name: &str,
        fn_name: &str,
        args: &[JsonValue],
    ) -> Result<JsonValue> {
        let m = self
            .modules
            .get(module_name)
            .with_context(|| format!("module `{module_name}` is not loaded"))?;
        self.reset_step_budget();
        let mut lua_args = Vec::with_capacity(args.len());
        for a in args {
            lua_args.push(
                json_to_lua(&self.lua, a)
                    .map_err(|e| anyhow!("convert arg for `{module_name}.{fn_name}`: {e}"))?,
            );
        }
        let ret = call_module_fn(&self.lua, &self.callbacks, m, fn_name, lua_args)?;
        lua_to_json(&ret).map_err(|e| anyhow!("convert return of `{module_name}.{fn_name}`: {e}"))
    }

    /// Evaluate a one-off Luau text expression in a fresh sandboxed environment (useful for REPL/tests).
    pub fn eval_sandboxed(&self, name: &str, source: &str) -> Result<JsonValue> {
        self.reset_step_budget();
        let base_env = self.base_env()?;
        let env = module::create_module_env(&self.lua, &base_env)
            .map_err(|e| anyhow!("create eval sandbox `{name}`: {e}"))?;
        let val = {
            let _guard = ModuleScopeGuard::enter(&self.callbacks, "<global>", "<global>", 0, false);
            self.lua
                .load(source)
                .set_mode(ChunkMode::Text)
                .set_name(format!("={name}"))
                .set_environment(env)
                .eval::<Value>()
                .map_err(|e| anyhow!("eval `{name}`: {e}"))?
        };
        lua_to_json(&val).map_err(|e| anyhow!("convert eval result `{name}`: {e}"))
    }

    /// Advance one fixed tick (`1 / tick_hz`), invoke `on_frame` callbacks & module `on_frame`
    /// methods, then drain and dispatch queued events under a single per-tick step & event budget.
    pub fn tick(&mut self) -> Result<()> {
        self.reset_step_budget();
        let (dt_s, time_s) = {
            let mut h = self.host.borrow_mut();
            h.step_tick();
            (h.dt_s, h.time_s)
        };
        self.dispatch_frame(dt_s, time_s)?;
        self.dispatch_pending_events()?;
        Ok(())
    }

    /// Advance one fixed tick at the caller's exact world time, as used by
    /// `agf_client::play::Session::world_t()` for routine sampling.
    pub fn tick_at(&mut self, time_s: f64) -> Result<()> {
        self.reset_step_budget();
        let dt_s = {
            let mut h = self.host.borrow_mut();
            h.step_tick_at(time_s)?;
            h.dt_s
        };
        self.dispatch_frame(dt_s, time_s)?;
        self.dispatch_pending_events()?;
        Ok(())
    }

    /// Advance by an explicit finite non-negative `dt_s`, invoke frame hooks, and dispatch queued
    /// events under a single per-tick step & event budget.
    pub fn step_dt(&mut self, dt_s: f64) -> Result<()> {
        self.reset_step_budget();
        let time_s = {
            let mut h = self.host.borrow_mut();
            h.step_dt(dt_s)?;
            h.time_s
        };
        self.dispatch_frame(dt_s, time_s)?;
        self.dispatch_pending_events()?;
        Ok(())
    }

    /// Queue an external event from the host and immediately dispatch it to subscribers.
    pub fn emit_event(&mut self, name: &str, payload: JsonValue) -> Result<()> {
        self.reset_step_budget();
        self.host
            .borrow_mut()
            .queue_event(name.to_string(), payload)?;
        self.dispatch_pending_events()
    }

    fn dispatch_frame(&self, dt_s: f64, time_s: f64) -> Result<()> {
        // 1. Registered `rge.on_frame` closures (copy handles before invoking so callbacks can
        //    safely register/unregister hooks without holding a RefCell borrow).
        let funcs: Vec<(u64, String, u64, Function)> = {
            let cb = self.callbacks.borrow();
            let mut out = Vec::with_capacity(cb.frame_hooks.len());
            for h in &cb.frame_hooks {
                let f: Function = self
                    .lua
                    .registry_value(&h.func)
                    .map_err(|e| anyhow!("lookup frame hook: {e}"))?;
                out.push((h.id, h.module.clone(), h.generation, f));
            }
            out
        };
        for (id, module, generation, f) in funcs {
            if !self.callbacks.borrow().has_frame_hook(id) {
                continue;
            }
            let _guard =
                ModuleScopeGuard::enter(&self.callbacks, &module, &module, generation, false);
            f.call::<()>((dt_s, time_s))
                .map_err(|e| anyhow!("on_frame hook in `{module}` failed: {e}"))?;
        }

        // 2. Module-level `on_frame(dt_s, time_s, state)` methods in deterministic BTreeMap order.
        for (name, m) in &self.modules {
            let tbl: Table = self
                .lua
                .registry_value(&m.table_key)
                .map_err(|e| anyhow!("lookup module `{name}`: {e}"))?;
            let _guard = ModuleScopeGuard::enter(&self.callbacks, name, name, m.version, false);
            if let Value::Function(f) = tbl
                .get::<Value>("on_frame")
                .map_err(|e| anyhow!("lookup module `{name}.on_frame`: {e}"))?
            {
                let st: Value = self
                    .lua
                    .registry_value(&m.state_key)
                    .map_err(|e| anyhow!("lookup state `{name}`: {e}"))?;
                f.call::<()>((dt_s, time_s, st))
                    .map_err(|e| anyhow!("module `{name}.on_frame` failed: {e}"))?;
            }
        }
        Ok(())
    }

    fn dispatch_pending_events(&self) -> Result<()> {
        let mut dispatched: usize = 0;
        let mut pass: usize = 0;
        let mut pass_remaining = self.host.borrow().pending_events.len();

        loop {
            if pass_remaining == 0 {
                let next_len = self.host.borrow().pending_events.len();
                if next_len == 0 {
                    return Ok(());
                }
                pass += 1;
                if pass >= self.max_event_passes {
                    bail!(
                        "SCRIPT_EVENT_LIMIT: pending events exceeded {} dispatch passes ({next_len} still pending)",
                        self.max_event_passes
                    );
                }
                pass_remaining = next_len;
            }

            if dispatched >= self.max_events_per_tick {
                let remaining = self.host.borrow().pending_events.len();
                bail!(
                    "SCRIPT_EVENT_LIMIT: exceeded max {} dispatched events in a single tick ({remaining} still pending)",
                    self.max_events_per_tick
                );
            }

            // Pop one event at a time so an error in a handler never silently discards subsequent
            // queued events (S2).
            let Some(ev) = self.host.borrow_mut().pending_events.pop_front() else {
                return Ok(());
            };
            pass_remaining -= 1;
            dispatched += 1;

            let hooks: Vec<(u64, String, u64, Function)> = {
                let cb = self.callbacks.borrow();
                let mut out = Vec::new();
                for h in &cb.event_hooks {
                    if h.event_name == ev.name || h.event_name == "*" {
                        let f: Function = self
                            .lua
                            .registry_value(&h.func)
                            .map_err(|e| anyhow!("lookup event hook: {e}"))?;
                        out.push((h.id, h.module.clone(), h.generation, f));
                    }
                }
                out
            };

            // Give each subscriber an independent Lua value converted from `ev.payload` (C2).
            for (id, module, generation, f) in hooks {
                if !self.callbacks.borrow().has_event_hook(id) {
                    continue;
                }
                let lua_payload = json_to_lua(&self.lua, &ev.payload)
                    .map_err(|e| anyhow!("convert event `{}` payload: {e}", ev.name))?;
                let _guard =
                    ModuleScopeGuard::enter(&self.callbacks, &module, &module, generation, false);
                f.call::<()>(lua_payload)
                    .map_err(|e| anyhow!("on_event `{}` in `{module}` failed: {e}", ev.name))?;
            }

            for (name, m) in &self.modules {
                let tbl: Table = self
                    .lua
                    .registry_value(&m.table_key)
                    .map_err(|e| anyhow!("lookup module `{name}`: {e}"))?;
                let _guard =
                    ModuleScopeGuard::enter(&self.callbacks, name, name, m.version, false);
                if let Value::Function(f) = tbl
                    .get::<Value>("on_event")
                    .map_err(|e| anyhow!("lookup module `{name}.on_event`: {e}"))?
                {
                    let st: Value = self
                        .lua
                        .registry_value(&m.state_key)
                        .map_err(|e| anyhow!("lookup state `{name}`: {e}"))?;
                    let lua_payload = json_to_lua(&self.lua, &ev.payload)
                        .map_err(|e| anyhow!("convert event `{}` payload: {e}", ev.name))?;
                    f.call::<()>((ev.name.as_str(), lua_payload, st))
                        .map_err(|e| anyhow!("module `{name}.on_event` failed: {e}"))?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytecode_chunks_are_rejected_by_text_mode() {
        let host = ScriptHost::new(ScriptConfig::default()).unwrap();
        let bc = mlua::chunk::Compiler::new().compile("return 42").unwrap();
        let base_env = host.base_env().unwrap();
        let env = module::create_module_env(&host.lua, &base_env).unwrap();
        let res = host
            .lua
            .load(bc.as_slice())
            .set_mode(ChunkMode::Text)
            .set_name("=bytecode_probe")
            .set_environment(env)
            .eval::<Value>();
        assert!(res.is_err(), "precompiled Luau bytecode must be rejected in Text mode");
    }
}
