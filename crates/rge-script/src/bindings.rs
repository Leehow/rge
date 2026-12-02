//! Luau API v0 global bindings (`rge.*`), deterministic standard-library hardening, and
//! scoped callback ownership registry.
use crate::api_schema::API_VERSION;
use crate::value::{
    json_to_lua, lua_to_json, lua_to_vec3, lua_to_vec3_f64, vec2_to_lua, vec3_f64_to_lua,
    vec3_to_lua,
};
use crate::world_state::{
    AnimPlaybackRequest, AudioCommand, CameraFollow, CameraPose, EntityAttachment, EntityTransform,
    HostState, LogLevel, MoveToOrder,
};
use agf_assets::mesh_gen::{
    BuiltMesh, MeshRecipe, preset_arcane_obelisk, preset_brazier, preset_dungeon_floor_slab,
    preset_gothic_pillar,
};
use agf_assets::world_cinematic::{CameraKey, catmull_rom};
use agf_core::routine::{ROUTINE_SCHEMA, RoutineDesc, RoutinePose};
use mlua::{
    Error as LuaError, Function, Lua, MultiValue, RegistryKey, Result as LuaResult, Table, Value,
};
use rge_ui::{UiAction, UiPatch};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Active host-to-script execution scope tracked on a stack for RAII callback & RNG attribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveScope {
    pub logical_module: String,
    pub hook_owner: String,
    pub generation: u64,
    pub is_staging: bool,
}

impl Default for ActiveScope {
    fn default() -> Self {
        Self {
            logical_module: "<global>".to_string(),
            hook_owner: "<global>".to_string(),
            generation: 0,
            is_staging: false,
        }
    }
}

/// RAII scope guard that binds module identity and generation on entry and always restores on drop.
pub struct ModuleScopeGuard {
    callbacks: Rc<RefCell<CallbackRegistry>>,
}

impl ModuleScopeGuard {
    pub fn enter(
        callbacks: &Rc<RefCell<CallbackRegistry>>,
        logical_module: impl Into<String>,
        hook_owner: impl Into<String>,
        generation: u64,
        is_staging: bool,
    ) -> Self {
        callbacks.borrow_mut().scope_stack.push(ActiveScope {
            logical_module: logical_module.into(),
            hook_owner: hook_owner.into(),
            generation,
            is_staging,
        });
        Self {
            callbacks: Rc::clone(callbacks),
        }
    }
}

impl Drop for ModuleScopeGuard {
    fn drop(&mut self) {
        self.callbacks.borrow_mut().scope_stack.pop();
    }
}

/// Registered Luau callbacks (scoped by owning module name & generation with transactional staging).
pub struct CallbackRegistry {
    next_id: u64,
    max_callbacks: usize,
    scope_stack: Vec<ActiveScope>,
    pub frame_hooks: Vec<FrameHook>,
    pub event_hooks: Vec<EventHook>,
    staged_frame_hooks: Vec<FrameHook>,
    staged_event_hooks: Vec<EventHook>,
    staged_frame_removals: Vec<(String, u64)>,
    staged_event_removals: Vec<(String, u64)>,
}

impl Default for CallbackRegistry {
    fn default() -> Self {
        Self::new(512)
    }
}

pub struct FrameHook {
    pub id: u64,
    pub module: String,
    pub generation: u64,
    pub func: RegistryKey,
}

pub struct EventHook {
    pub id: u64,
    pub module: String,
    pub generation: u64,
    pub event_name: String,
    pub func: RegistryKey,
}

impl CallbackRegistry {
    pub fn new(max_callbacks: usize) -> Self {
        Self {
            next_id: 0,
            max_callbacks: max_callbacks.max(1),
            scope_stack: Vec::new(),
            frame_hooks: Vec::new(),
            event_hooks: Vec::new(),
            staged_frame_hooks: Vec::new(),
            staged_event_hooks: Vec::new(),
            staged_frame_removals: Vec::new(),
            staged_event_removals: Vec::new(),
        }
    }

    pub fn current_scope(&self) -> ActiveScope {
        self.scope_stack.last().cloned().unwrap_or_default()
    }

    pub fn current_logical_module(&self) -> String {
        self.scope_stack
            .last()
            .map(|s| s.logical_module.clone())
            .unwrap_or_else(|| "<global>".to_string())
    }

    fn total_callback_count(&self) -> usize {
        self.frame_hooks.len()
            + self.event_hooks.len()
            + self.staged_frame_hooks.len()
            + self.staged_event_hooks.len()
    }

    pub fn push_frame(&mut self, lua: &Lua, func: RegistryKey) -> Result<u64, String> {
        if self.total_callback_count() >= self.max_callbacks {
            let _ = lua.remove_registry_value(func);
            return Err(format!(
                "SCRIPT_RESOURCE_LIMIT: callback limit ({}) reached",
                self.max_callbacks
            ));
        }
        let id = self.next_id + 1;
        self.next_id = id;
        let scope = self.current_scope();
        let hook = FrameHook {
            id,
            module: scope.hook_owner,
            generation: scope.generation,
            func,
        };
        if scope.is_staging {
            self.staged_frame_hooks.push(hook);
        } else {
            self.frame_hooks.push(hook);
        }
        Ok(id)
    }

    pub fn push_event(
        &mut self,
        lua: &Lua,
        event_name: String,
        func: RegistryKey,
    ) -> Result<u64, String> {
        if self.total_callback_count() >= self.max_callbacks {
            let _ = lua.remove_registry_value(func);
            return Err(format!(
                "SCRIPT_RESOURCE_LIMIT: callback limit ({}) reached",
                self.max_callbacks
            ));
        }
        let id = self.next_id + 1;
        self.next_id = id;
        let scope = self.current_scope();
        let hook = EventHook {
            id,
            module: scope.hook_owner,
            generation: scope.generation,
            event_name,
            func,
        };
        if scope.is_staging {
            self.staged_event_hooks.push(hook);
        } else {
            self.event_hooks.push(hook);
        }
        Ok(id)
    }

    pub fn remove_frame(&mut self, lua: &Lua, id: u64) -> Result<bool, String> {
        let scope = self.current_scope();
        if scope.is_staging {
            if let Some(pos) = self
                .staged_frame_hooks
                .iter()
                .position(|h| h.id == id && h.module == scope.hook_owner)
            {
                let h = self.staged_frame_hooks.remove(pos);
                let _ = lua.remove_registry_value(h.func);
                return Ok(true);
            }
            if let Some(h) = self.frame_hooks.iter().find(|h| h.id == id) {
                if scope.logical_module != "<global>" && h.module != scope.logical_module {
                    return Err(format!(
                        "module `{}` cannot unregister frame callback {id} owned by `{}`",
                        scope.logical_module, h.module
                    ));
                }
                self.staged_frame_removals.push((scope.hook_owner, id));
                return Ok(true);
            }
            return Ok(false);
        }

        if let Some(pos) = self.frame_hooks.iter().position(|h| h.id == id) {
            if scope.logical_module != "<global>"
                && self.frame_hooks[pos].module != scope.logical_module
            {
                return Err(format!(
                    "module `{}` cannot unregister frame callback {id} owned by `{}`",
                    scope.logical_module, self.frame_hooks[pos].module
                ));
            }
            let h = self.frame_hooks.remove(pos);
            let _ = lua.remove_registry_value(h.func);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn remove_event(&mut self, lua: &Lua, id: u64) -> Result<bool, String> {
        let scope = self.current_scope();
        if scope.is_staging {
            if let Some(pos) = self
                .staged_event_hooks
                .iter()
                .position(|h| h.id == id && h.module == scope.hook_owner)
            {
                let h = self.staged_event_hooks.remove(pos);
                let _ = lua.remove_registry_value(h.func);
                return Ok(true);
            }
            if let Some(h) = self.event_hooks.iter().find(|h| h.id == id) {
                if scope.logical_module != "<global>" && h.module != scope.logical_module {
                    return Err(format!(
                        "module `{}` cannot unregister event callback {id} owned by `{}`",
                        scope.logical_module, h.module
                    ));
                }
                self.staged_event_removals.push((scope.hook_owner, id));
                return Ok(true);
            }
            return Ok(false);
        }

        if let Some(pos) = self.event_hooks.iter().position(|h| h.id == id) {
            if scope.logical_module != "<global>"
                && self.event_hooks[pos].module != scope.logical_module
            {
                return Err(format!(
                    "module `{}` cannot unregister event callback {id} owned by `{}`",
                    scope.logical_module, self.event_hooks[pos].module
                ));
            }
            let h = self.event_hooks.remove(pos);
            let _ = lua.remove_registry_value(h.func);
            return Ok(true);
        }
        Ok(false)
    }

    pub fn has_frame_hook(&self, id: u64) -> bool {
        self.frame_hooks.iter().any(|h| h.id == id)
    }

    pub fn has_event_hook(&self, id: u64) -> bool {
        self.event_hooks.iter().any(|h| h.id == id)
    }

    pub fn id_checkpoint(&self) -> u64 {
        self.next_id
    }

    /// Discard staged registrations, removals, and IDs for the failed synchronous transaction.
    pub fn discard_staging(&mut self, lua: &Lua, staging_tag: &str, id_checkpoint: u64) {
        self.next_id = id_checkpoint;
        let mut kept_frames = Vec::with_capacity(self.staged_frame_hooks.len());
        for h in self.staged_frame_hooks.drain(..) {
            if h.module == staging_tag {
                let _ = lua.remove_registry_value(h.func);
            } else {
                kept_frames.push(h);
            }
        }
        self.staged_frame_hooks = kept_frames;

        let mut kept_events = Vec::with_capacity(self.staged_event_hooks.len());
        for h in self.staged_event_hooks.drain(..) {
            if h.module == staging_tag {
                let _ = lua.remove_registry_value(h.func);
            } else {
                kept_events.push(h);
            }
        }
        self.staged_event_hooks = kept_events;

        self.staged_frame_removals
            .retain(|(tag, _)| tag != staging_tag);
        self.staged_event_removals
            .retain(|(tag, _)| tag != staging_tag);
    }

    /// Commit staged registrations for `staging_tag` into `live_module`, replacing the module's
    /// previous hooks slot by slot. Extra hooks go after the last old slot (or at the end
    /// when there were none), preserving the order of interleaved modules (C2).
    pub fn commit_staging(
        &mut self,
        lua: &Lua,
        live_module: &str,
        staging_tag: &str,
        new_generation: u64,
    ) {
        // 1. Frame hooks
        let mut deferred_frame_ids = BTreeSet::new();
        self.staged_frame_removals.retain(|(tag, id)| {
            if tag == staging_tag {
                deferred_frame_ids.insert(*id);
                false
            } else {
                true
            }
        });

        let mut promoted_frames = Vec::new();
        let mut remaining_staged_frames = Vec::with_capacity(self.staged_frame_hooks.len());
        for mut h in self.staged_frame_hooks.drain(..) {
            if h.module == staging_tag {
                h.module = live_module.to_string();
                h.generation = new_generation;
                promoted_frames.push(h);
            } else {
                remaining_staged_frames.push(h);
            }
        }
        self.staged_frame_hooks = remaining_staged_frames;

        let mut promoted = promoted_frames.into_iter();
        let mut last_slot = None;
        let mut kept_frames = Vec::new();
        for h in self.frame_hooks.drain(..) {
            if h.module == live_module {
                if let Some(replacement) = promoted.next() {
                    kept_frames.push(replacement);
                }
                last_slot = Some(kept_frames.len());
                let _ = lua.remove_registry_value(h.func);
            } else if deferred_frame_ids.contains(&h.id) {
                let _ = lua.remove_registry_value(h.func);
            } else {
                kept_frames.push(h);
            }
        }
        let insert_at = last_slot.unwrap_or(kept_frames.len());
        drop(kept_frames.splice(insert_at..insert_at, promoted));
        self.frame_hooks = kept_frames;

        // 2. Event hooks
        let mut deferred_event_ids = BTreeSet::new();
        self.staged_event_removals.retain(|(tag, id)| {
            if tag == staging_tag {
                deferred_event_ids.insert(*id);
                false
            } else {
                true
            }
        });

        let mut promoted_events = Vec::new();
        let mut remaining_staged_events = Vec::with_capacity(self.staged_event_hooks.len());
        for mut h in self.staged_event_hooks.drain(..) {
            if h.module == staging_tag {
                h.module = live_module.to_string();
                h.generation = new_generation;
                promoted_events.push(h);
            } else {
                remaining_staged_events.push(h);
            }
        }
        self.staged_event_hooks = remaining_staged_events;

        let mut promoted = promoted_events.into_iter();
        let mut last_slot = None;
        let mut kept_events = Vec::new();
        for h in self.event_hooks.drain(..) {
            if h.module == live_module {
                if let Some(replacement) = promoted.next() {
                    kept_events.push(replacement);
                }
                last_slot = Some(kept_events.len());
                let _ = lua.remove_registry_value(h.func);
            } else if deferred_event_ids.contains(&h.id) {
                let _ = lua.remove_registry_value(h.func);
            } else {
                kept_events.push(h);
            }
        }
        let insert_at = last_slot.unwrap_or(kept_events.len());
        drop(kept_events.splice(insert_at..insert_at, promoted));
        self.event_hooks = kept_events;
    }

    pub fn clear_module(&mut self, lua: &Lua, module: &str) {
        let mut kept_frames = Vec::with_capacity(self.frame_hooks.len());
        for hook in self.frame_hooks.drain(..) {
            if hook.module == module {
                let _ = lua.remove_registry_value(hook.func);
            } else {
                kept_frames.push(hook);
            }
        }
        self.frame_hooks = kept_frames;

        let mut kept_events = Vec::with_capacity(self.event_hooks.len());
        for hook in self.event_hooks.drain(..) {
            if hook.module == module {
                let _ = lua.remove_registry_value(hook.func);
            } else {
                kept_events.push(hook);
            }
        }
        self.event_hooks = kept_events;
    }
}

fn require_finite_f32(v: f32, field: &str) -> LuaResult<f32> {
    if !v.is_finite() {
        return Err(LuaError::RuntimeError(format!(
            "{field} must be finite (got {v})"
        )));
    }
    Ok(v)
}

fn require_finite_f64(v: f64, field: &str) -> LuaResult<f64> {
    if !v.is_finite() {
        return Err(LuaError::RuntimeError(format!(
            "{field} must be finite (got {v})"
        )));
    }
    Ok(v)
}

fn require_opt_finite_f64(v: Option<f64>, field: &str) -> LuaResult<Option<f64>> {
    match v {
        Some(x) => Ok(Some(require_finite_f64(x, field)?)),
        None => Ok(None),
    }
}

/// Install frozen read-only `rge` API v0 globals, deterministic standard-library wrappers
/// (`math.random`, `tostring`, `string.format`), strip non-deterministic/unsafe globals, and
/// return the frozen whitelist base table shared read-only by all per-module environments (S1/C3).
pub fn install(
    lua: &Lua,
    host: Rc<RefCell<HostState>>,
    callbacks: Rc<RefCell<CallbackRegistry>>,
) -> LuaResult<Table> {
    override_math_random(lua, Rc::clone(&host), Rc::clone(&callbacks))?;
    harden_deterministic_stdlib(lua)?;

    let rge = lua.create_table()?;
    rge.set("api_version", API_VERSION)?;

    // Top-level helpers: on_frame, off_frame, on_event, off_event, emit, assert, assert_eq
    {
        let cb = Rc::clone(&callbacks);
        rge.set(
            "on_frame",
            lua.create_function(move |lua, func: Function| {
                let key = lua.create_registry_value(func)?;
                match cb.borrow_mut().push_frame(lua, key) {
                    Ok(id) => Ok(id as f64),
                    Err(e) => Err(LuaError::RuntimeError(e)),
                }
            })?,
        )?;
    }
    {
        let cb = Rc::clone(&callbacks);
        rge.set(
            "off_frame",
            lua.create_function(move |lua, id: u64| {
                cb.borrow_mut()
                    .remove_frame(lua, id)
                    .map_err(LuaError::RuntimeError)
            })?,
        )?;
    }
    {
        let cb = Rc::clone(&callbacks);
        rge.set(
            "on_event",
            lua.create_function(move |lua, (name, func): (String, Function)| {
                let key = lua.create_registry_value(func)?;
                match cb.borrow_mut().push_event(lua, name, key) {
                    Ok(id) => Ok(id as f64),
                    Err(e) => Err(LuaError::RuntimeError(e)),
                }
            })?,
        )?;
    }
    {
        let cb = Rc::clone(&callbacks);
        rge.set(
            "off_event",
            lua.create_function(move |lua, id: u64| {
                cb.borrow_mut()
                    .remove_event(lua, id)
                    .map_err(LuaError::RuntimeError)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        rge.set(
            "emit",
            lua.create_function(move |_, (name, payload): (String, Option<Value>)| {
                let json_payload = match payload {
                    Some(v) => lua_to_json(&v)?,
                    None => serde_json::Value::Null,
                };
                st.borrow_mut()
                    .queue_event(name, json_payload)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    rge.set(
        "assert",
        lua.create_function(|_, (cond, msg): (Value, Option<String>)| {
            let truthy = !matches!(cond, Value::Nil | Value::Boolean(false));
            if !truthy {
                return Err(LuaError::RuntimeError(format!(
                    "rge.assert failed: {}",
                    msg.unwrap_or_else(|| "assertion failed".into())
                )));
            }
            Ok(())
        })?,
    )?;
    rge.set(
        "assert_eq",
        lua.create_function(|_, (actual, expected, msg): (Value, Value, Option<String>)| {
            let a = lua_to_json(&actual)?;
            let b = lua_to_json(&expected)?;
            if a != b {
                return Err(LuaError::RuntimeError(format!(
                    "rge.assert_eq failed{}: actual={a} expected={b}",
                    msg.map(|m| format!(" ({m})")).unwrap_or_default()
                )));
            }
            Ok(())
        })?,
    )?;

    rge.set("time", build_time_api(lua, Rc::clone(&host))?)?;
    rge.set("input", build_input_api(lua, Rc::clone(&host))?)?;
    rge.set("entity", build_entity_api(lua, Rc::clone(&host))?)?;
    rge.set("camera", build_camera_api(lua, Rc::clone(&host))?)?;
    rge.set("world", build_world_api(lua, Rc::clone(&host))?)?;
    rge.set("geom", build_geom_api(lua, Rc::clone(&host))?)?;
    rge.set("ui", build_ui_api(lua, Rc::clone(&host))?)?;
    rge.set("audio", build_audio_api(lua, Rc::clone(&host))?)?;
    rge.set("log", build_log_api(lua, Rc::clone(&host))?)?;
    rge.set(
        "rng",
        build_rng_api(lua, Rc::clone(&host), Rc::clone(&callbacks))?,
    )?;

    rge.set_readonly(true);

    let require_fn = lua.create_function(move |_, target: String| match target.as_str() {
        "@rge" | "rge" => Ok(rge.clone()),
        other => Err(LuaError::RuntimeError(format!(
            "sandboxed require only allows `@rge` (got `{other}`)"
        ))),
    })?;

    let globals = lua.globals();
    globals.set("rge", require_fn.call::<Table>("@rge")?)?;
    globals.set("require", require_fn)?;

    // Strip non-deterministic and environment-escape globals before sandbox freeze (S1/C3).
    for forbidden in [
        "os",
        "gcinfo",
        "collectgarbage",
        "getfenv",
        "setfenv",
        "debug",
        "loadstring",
        "dofile",
        "loadfile",
        "newproxy",
    ] {
        globals.set(forbidden, Value::Nil)?;
    }

    // Build an explicit minimal whitelist base environment and freeze it read-only (S1).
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
        "coroutine",
        "rge",
        "require",
    ] {
        let v: Value = globals.get(name)?;
        if !matches!(v, Value::Nil) {
            if let Value::Table(ref t) = v {
                t.set_readonly(true);
            }
            base_env.set(name, v)?;
        }
    }
    base_env.set("_G", base_env.clone())?;
    base_env.set_readonly(true);
    Ok(base_env)
}

/// Deterministic `tostring` & `string.format` hardening (C3): removes heap pointer addresses from
/// `tostring(tbl/fn)` and rejects `string.format("%p", ...)` (including string-method `:format`).
fn harden_deterministic_stdlib(lua: &Lua) -> LuaResult<()> {
    let globals = lua.globals();
    let orig_tostring: Function = globals.get("tostring")?;

    let orig_ts_for_global = orig_tostring.clone();
    globals.set(
        "tostring",
        lua.create_function(move |_, val: Value| {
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
                Value::String(s) => s.to_str()?.to_string(),
                other => deterministic_value_to_string(&orig_ts_for_fmt, other)?,
            };
            let specs = parse_format_specifiers(&fmt_str)?;
            let mut sanitized = Vec::with_capacity(args.len() + 1);
            sanitized.push(Value::String(lua.create_string(&fmt_str)?));
            for (idx, arg) in args.into_iter().enumerate() {
                let is_str_spec = matches!(specs.get(idx), Some('s') | Some('*'));
                let is_primitive = matches!(
                    arg,
                    Value::Nil
                        | Value::Boolean(_)
                        | Value::Integer(_)
                        | Value::Number(_)
                        | Value::String(_)
                        | Value::Vector(_)
                );
                if is_str_spec && !is_primitive {
                    let s = deterministic_value_to_string(&orig_ts_for_fmt, &arg)?;
                    sanitized.push(Value::String(lua.create_string(&s)?));
                } else {
                    sanitized.push(arg);
                }
            }
            orig_format.call::<String>(MultiValue::from_vec(sanitized))
        })?,
    )?;

    Ok(())
}

fn deterministic_value_to_string(orig_tostring: &Function, val: &Value) -> LuaResult<String> {
    match val {
        Value::Nil
        | Value::Boolean(_)
        | Value::Integer(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Vector(_) => orig_tostring.call::<String>(val.clone()),
        Value::Table(t) => {
            if let Some(mt) = t.metatable()
                && let Ok(Value::Function(f)) = mt.get::<Value>("__tostring")
            {
                return f.call::<String>(t.clone());
            }
            Ok("table".to_string())
        }
        Value::Function(_) => Ok("function".to_string()),
        Value::Thread(_) => Ok("thread".to_string()),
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
        // Skip flags, width, and precision digits.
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

/// Replace Luau's `math.random` and `math.randomseed` with the engine-seeded per-module forked
/// deterministic RNG so scripts cannot silently break replay determinism (C3).
fn override_math_random(
    lua: &Lua,
    host: Rc<RefCell<HostState>>,
    callbacks: Rc<RefCell<CallbackRegistry>>,
) -> LuaResult<()> {
    let math: Table = lua.globals().get("math")?;
    let st_rand = Rc::clone(&host);
    let cb_rand = Rc::clone(&callbacks);
    math.set(
        "random",
        lua.create_function(move |_, (a, b): (Option<i64>, Option<i64>)| {
            let module = cb_rand.borrow().current_logical_module();
            let mut h = st_rand.borrow_mut();
            let rng = h.rng_for_module(&module);
            match (a, b) {
                (None, None) => Ok(rng.next_f64()),
                (Some(upper), None) => {
                    if upper < 1 {
                        return Err(LuaError::RuntimeError(
                            "math.random(n): n must be >= 1".into(),
                        ));
                    }
                    Ok(rng.int_range(1, upper) as f64)
                }
                (Some(lo), Some(hi)) => {
                    if hi < lo {
                        return Err(LuaError::RuntimeError(
                            "math.random(lo, hi): interval is empty".into(),
                        ));
                    }
                    Ok(rng.int_range(lo, hi) as f64)
                }
                (None, Some(_)) => Err(LuaError::RuntimeError("invalid math.random args".into())),
            }
        })?,
    )?;
    math.set(
        "randomseed",
        lua.create_function(|_, _seed: Option<f64>| -> LuaResult<()> {
            Err(LuaError::RuntimeError(
                "math.randomseed is disabled in sandbox; RNG seed is owned by the engine clock"
                    .into(),
            ))
        })?,
    )?;
    Ok(())
}

fn build_time_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set("now", lua.create_function(move |_, ()| Ok(st.borrow().time_s))?)?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set("dt", lua.create_function(move |_, ()| Ok(st.borrow().dt_s))?)?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "tick",
            lua.create_function(move |_, ()| Ok(st.borrow().clock.tick as f64))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "frame",
            lua.create_function(move |_, ()| Ok(st.borrow().frame as f64))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "info",
            lua.create_function(move |lua, ()| {
                let h = st.borrow();
                let info = lua.create_table()?;
                info.set("tick", h.clock.tick as f64)?;
                info.set("seed", h.clock.seed as f64)?;
                info.set("tick_hz", f64::from(h.tick_hz))?;
                info.set("time_s", h.time_s)?;
                info.set("dt_s", h.dt_s)?;
                info.set("frame", h.frame as f64)?;
                Ok(info)
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_input_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "held",
            lua.create_function(move |_, action: String| Ok(st.borrow().input.holds(&action)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "pressed",
            lua.create_function(move |_, action: String| Ok(st.borrow().input.pressed(&action)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "move_xy",
            lua.create_function(move |lua, ()| vec2_to_lua(lua, st.borrow().input.move_xy))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "look",
            lua.create_function(move |lua, ()| vec2_to_lua(lua, st.borrow().input.look))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "zoom",
            lua.create_function(move |_, ()| Ok(f64::from(st.borrow().input.zoom)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "pointer",
            lua.create_function(move |lua, ()| vec2_to_lua(lua, st.borrow().pointer))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "pick_world",
            lua.create_function(move |lua, (px, py): (Option<f32>, Option<f32>)| {
                let h = st.borrow();
                let x = require_finite_f32(px.unwrap_or(h.pointer[0]), "pick_world.px")?;
                let y = require_finite_f32(py.unwrap_or(h.pointer[1]), "pick_world.py")?;
                let Some(hit) = h.pick_world(x, y) else {
                    return Ok(Value::Nil);
                };
                let out = lua.create_table()?;
                if let Some(obj) = hit.object {
                    out.set("object", obj)?;
                }
                if let Some(cell) = hit.cell {
                    let c = lua.create_table_with_capacity(2, 0)?;
                    c.raw_set(1, cell[0])?;
                    c.raw_set(2, cell[1])?;
                    out.set("cell", c)?;
                }
                out.set("min", vec3_to_lua(lua, hit.min)?)?;
                out.set("max", vec3_to_lua(lua, hit.max)?)?;
                Ok(Value::Table(out))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "pick_ground",
            lua.create_function(move |lua, (px, py): (Option<f32>, Option<f32>)| {
                let h = st.borrow();
                let x = require_finite_f32(px.unwrap_or(h.pointer[0]), "pick_ground.px")?;
                let y = require_finite_f32(py.unwrap_or(h.pointer[1]), "pick_ground.py")?;
                match h.pick_ground(x, y) {
                    Some(g) => Ok(Value::Table(vec2_to_lua(lua, g)?)),
                    None => Ok(Value::Nil),
                }
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_entity_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "spawn",
            lua.create_function(move |_, desc: Table| {
                let id: Option<String> = desc.get("id")?;
                let model: Option<String> = desc.get("model")?;
                let state: Option<String> = desc.get("state")?;
                let pos = match desc.get::<Value>("position")? {
                    Value::Nil => [0.0; 3],
                    v => lua_to_vec3(&v)?,
                };
                let rot = match desc.get::<Value>("rotation_deg")? {
                    Value::Nil => [0.0; 3],
                    v => lua_to_vec3(&v)?,
                };
                let scale = match desc.get::<Value>("scale")? {
                    Value::Nil => [1.0; 3],
                    Value::Number(n) => {
                        let s = require_finite_f32(n as f32, "entity.spawn.scale")?;
                        [s; 3]
                    }
                    Value::Integer(i) => {
                        let s = require_finite_f32(i as f32, "entity.spawn.scale")?;
                        [s; 3]
                    }
                    v => lua_to_vec3(&v)?,
                };
                let eid = st
                    .borrow_mut()
                    .spawn_entity(
                        id,
                        model,
                        EntityTransform {
                            position: pos,
                            rotation_deg: rot,
                            scale,
                        },
                        state,
                    )
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(eid)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "despawn",
            lua.create_function(move |_, id: String| {
                Ok(st.borrow_mut().entities.remove(&id).is_some())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "exists",
            lua.create_function(move |_, id: String| Ok(st.borrow().entities.contains_key(&id)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "list",
            lua.create_function(move |lua, ()| {
                let h = st.borrow();
                let list = lua.create_table_with_capacity(h.entities.len(), 0)?;
                for (i, id) in h.entities.keys().enumerate() {
                    list.raw_set(i + 1, id.as_str())?;
                }
                Ok(list)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "get_transform",
            lua.create_function(move |lua, id: String| {
                let h = st.borrow();
                let Some(ent) = h.entities.get(&id) else {
                    return Ok(Value::Nil);
                };
                let out = lua.create_table()?;
                out.set("position", vec3_to_lua(lua, ent.transform.position)?)?;
                out.set("rotation_deg", vec3_to_lua(lua, ent.transform.rotation_deg)?)?;
                out.set("scale", vec3_to_lua(lua, ent.transform.scale)?)?;
                Ok(Value::Table(out))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_transform",
            lua.create_function(
                move |_,
                      (id, pos, rot, scale): (
                    String,
                    Value,
                    Option<Value>,
                    Option<Value>,
                )| {
                    let position = lua_to_vec3(&pos)?;
                    let rotation = match rot {
                        Some(Value::Nil) | None => None,
                        Some(v) => Some(lua_to_vec3(&v)?),
                    };
                    let sc = match scale {
                        Some(Value::Nil) | None => None,
                        Some(Value::Number(n)) => {
                            let s = require_finite_f32(n as f32, "entity.set_transform.scale")?;
                            Some([s; 3])
                        }
                        Some(Value::Integer(i)) => {
                            let s = require_finite_f32(i as f32, "entity.set_transform.scale")?;
                            Some([s; 3])
                        }
                        Some(v) => Some(lua_to_vec3(&v)?),
                    };
                    let mut h = st.borrow_mut();
                    let ent = h.entities.get_mut(&id).ok_or_else(|| {
                        LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                    })?;
                    ent.transform.position = position;
                    if let Some(r) = rotation {
                        ent.transform.rotation_deg = r;
                    }
                    if let Some(s) = sc {
                        ent.transform.scale = s;
                    }
                    ent.move_to = None;
                    ent.routine_sample = None;
                    Ok(())
                },
            )?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_routine_pose",
            lua.create_function(move |lua, (id, handle, t): (String, String, f32)| {
                if !t.is_finite() {
                    return Err(LuaError::RuntimeError("routine time must be finite".into()));
                }
                let mut h = st.borrow_mut();
                let pose = h
                    .sample_routine(&handle, t)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                let world_time_s = h.time_s as f32;
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                let out = routine_pose_to_lua(lua, &pose)?;
                ent.transform.position = pose.position.to_array();
                ent.transform.rotation_deg = [pose.yaw, pose.pitch, pose.bank]
                    .map(|a| (f64::from(a) * (180.0 / std::f64::consts::PI)) as f32);
                ent.state = Some(pose.state);
                ent.move_to = None;
                ent.routine_sample = Some(crate::world_state::RoutineSample {
                    handle,
                    routine_time_s: t,
                    world_time_s,
                });
                Ok(out)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "move_to",
            lua.create_function(move |_, (id, target, speed_mps): (String, Value, f32)| {
                let speed_mps = require_finite_f32(speed_mps, "entity.move_to.speed_mps")?;
                if speed_mps < 0.0 {
                    return Err(LuaError::RuntimeError(
                        "move_to speed_mps must be finite and >= 0".into(),
                    ));
                }
                let tgt = lua_to_vec3(&target)?;
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                ent.routine_sample = None;
                ent.move_to = Some(MoveToOrder {
                    target: tgt,
                    speed_mps,
                });
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "play_anim",
            lua.create_function(move |_, (id, req): (String, Table)| {
                let clip: String = req.get("clip")?;
                let speed = require_finite_f32(
                    req.get::<Option<f32>>("speed")?.unwrap_or(1.0),
                    "entity.play_anim.speed",
                )?;
                let looping: bool = req.get::<Option<bool>>("looping")?.unwrap_or(true);
                let fade_s = require_finite_f32(
                    req.get::<Option<f32>>("fade_s")?.unwrap_or(0.2),
                    "entity.play_anim.fade_s",
                )?;
                if fade_s < 0.0 {
                    return Err(LuaError::RuntimeError(
                        "entity.play_anim.fade_s must be >= 0".into(),
                    ));
                }
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                ent.anim = Some(AnimPlaybackRequest {
                    clip,
                    speed,
                    looping,
                    fade_s,
                });
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "stop_anim",
            lua.create_function(move |_, id: String| {
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                ent.anim = None;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "attach",
            lua.create_function(move |_, (id, req): (String, Table)| {
                let socket: String = req.get("socket")?;
                let model: String = req.get("model")?;
                let grip_pos = match req.get::<Value>("grip_pos")? {
                    Value::Nil => [0.0; 3],
                    v => lua_to_vec3(&v)?,
                };
                let grip_rot_deg = match req.get::<Value>("grip_rot_deg")? {
                    Value::Nil => [0.0; 3],
                    v => lua_to_vec3(&v)?,
                };
                let grip_scale = require_finite_f32(
                    req.get::<Option<f32>>("grip_scale")?.unwrap_or(1.0),
                    "entity.attach.grip_scale",
                )?;
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                ent.attachments.insert(
                    socket.clone(),
                    EntityAttachment {
                        socket,
                        model,
                        grip_pos,
                        grip_rot_deg,
                        grip_scale,
                    },
                );
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "detach",
            lua.create_function(move |_, (id, socket): (String, String)| {
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                Ok(ent.attachments.remove(&socket).is_some())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_state",
            lua.create_function(move |_, (id, state): (String, String)| {
                let mut h = st.borrow_mut();
                let ent = h.entities.get_mut(&id).ok_or_else(|| {
                    LuaError::RuntimeError(format!("entity `{id}` does not exist"))
                })?;
                ent.state = Some(state);
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "get_state",
            lua.create_function(move |_, id: String| {
                let h = st.borrow();
                Ok(h.entities.get(&id).and_then(|e| e.state.clone()))
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn routine_pose_to_lua(lua: &Lua, pose: &RoutinePose) -> LuaResult<Table> {
    let out = lua.create_table()?;
    out.set("position", vec3_to_lua(lua, pose.position.to_array())?)?;
    out.set("yaw", f64::from(pose.yaw))?;
    out.set("pitch", f64::from(pose.pitch))?;
    out.set("bank", f64::from(pose.bank))?;
    out.set("speed", f64::from(pose.speed))?;
    out.set("segment", (pose.segment + 1) as i64)?;
    out.set("state", pose.state.as_str())?;
    out.set("state_time", f64::from(pose.state_time))?;
    out.set("state_u", f64::from(pose.state_u))?;
    Ok(out)
}

fn camera_pose_from_lua(tbl: &Table) -> LuaResult<CameraPose> {
    let eye = lua_to_vec3_f64(&tbl.get::<Value>("eye")?)?;
    let target = lua_to_vec3_f64(&tbl.get::<Value>("target")?)?;
    let fov_deg = require_opt_finite_f64(tbl.get("fov_deg")?, "camera.pose.fov_deg")?;
    let focal_length_mm = require_opt_finite_f64(
        tbl.get("focal_length_mm")?,
        "camera.pose.focal_length_mm",
    )?;
    let time_of_day = require_opt_finite_f64(tbl.get("time_of_day")?, "camera.pose.time_of_day")?;
    Ok(CameraPose {
        eye,
        target,
        fov_deg,
        focal_length_mm,
        time_of_day,
    })
}

fn camera_pose_to_lua(lua: &Lua, pose: &CameraPose) -> LuaResult<Table> {
    let out = lua.create_table()?;
    out.set("eye", vec3_f64_to_lua(lua, pose.eye)?)?;
    out.set("target", vec3_f64_to_lua(lua, pose.target)?)?;
    if let Some(v) = pose.fov_deg {
        out.set("fov_deg", v)?;
    }
    if let Some(v) = pose.focal_length_mm {
        out.set("focal_length_mm", v)?;
    }
    if let Some(v) = pose.time_of_day {
        out.set("time_of_day", v)?;
    }
    Ok(out)
}

fn build_camera_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "get",
            lua.create_function(move |lua, name: Option<String>| {
                let h = st.borrow();
                let pose = match name {
                    Some(n) => h.cameras.get(&n).cloned(),
                    None => h.active_camera_pose(),
                };
                match pose {
                    Some(p) => Ok(Value::Table(camera_pose_to_lua(lua, &p)?)),
                    None => Ok(Value::Nil),
                }
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set",
            lua.create_function(move |_, (name, pose_tbl): (String, Table)| {
                let pose = camera_pose_from_lua(&pose_tbl)?;
                let mut h = st.borrow_mut();
                h.cameras.insert(name.clone(), pose);
                h.active_camera = Some(name);
                Ok(())
            })?,
        )?;
    }
    tbl.set(
        "lerp",
        lua.create_function(|lua, (a_tbl, b_tbl, alpha): (Table, Table, f64)| {
            let alpha = require_finite_f64(alpha, "camera.lerp.alpha")?;
            let a = camera_pose_from_lua(&a_tbl)?;
            let b = camera_pose_from_lua(&b_tbl)?;
            camera_pose_to_lua(lua, &a.lerp(&b, alpha))
        })?,
    )?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "follow",
            lua.create_function(move |_, spec: Table| {
                let kind: String = spec.get("kind")?;
                if !matches!(kind.as_str(), "orbit" | "chase" | "track") {
                    return Err(LuaError::RuntimeError(format!(
                        "camera.follow kind `{kind}` must be orbit|chase|track"
                    )));
                }
                let actor: String = spec.get("actor")?;
                let distance_m = require_finite_f64(
                    spec.get::<Option<f64>>("distance_m")?.unwrap_or(20.0),
                    "camera.follow.distance_m",
                )?;
                let height_m = require_finite_f64(
                    spec.get::<Option<f64>>("height_m")?.unwrap_or(5.0),
                    "camera.follow.height_m",
                )?;
                let yaw_deg = require_finite_f64(
                    spec.get::<Option<f64>>("yaw_deg")?.unwrap_or(0.0),
                    "camera.follow.yaw_deg",
                )?;
                let orbit_deg_s = require_finite_f64(
                    spec.get::<Option<f64>>("orbit_deg_s")?.unwrap_or(0.0),
                    "camera.follow.orbit_deg_s",
                )?;
                let look_ahead_s = require_finite_f64(
                    spec.get::<Option<f64>>("look_ahead_s")?.unwrap_or(0.0),
                    "camera.follow.look_ahead_s",
                )?;
                let eye_m = match spec.get::<Value>("eye_m")? {
                    Value::Nil => None,
                    v => Some(lua_to_vec3_f64(&v)?),
                };
                let mut h = st.borrow_mut();
                h.camera_follow = Some(CameraFollow {
                    kind,
                    actor,
                    distance_m,
                    height_m,
                    yaw_deg,
                    orbit_deg_s,
                    look_ahead_s,
                    eye_m,
                });
                h.update_camera_follow();
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "clear_follow",
            lua.create_function(move |_, ()| {
                st.borrow_mut().camera_follow = None;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "define_sequence",
            lua.create_function(move |_, (name, keys_tbl): (String, Table)| {
                let mut keys = Vec::new();
                for entry in keys_tbl.sequence_values::<Table>() {
                    let k = entry?;
                    let t = require_finite_f64(k.get("t")?, "camera.define_sequence.key.t")?;
                    let eye = lua_to_vec3_f64(&k.get::<Value>("eye")?)?;
                    let target = lua_to_vec3_f64(&k.get::<Value>("target")?)?;
                    let focal_length_mm = require_opt_finite_f64(
                        k.get("focal_length_mm")?,
                        "camera.define_sequence.key.focal_length_mm",
                    )?;
                    let _fov_deg = require_opt_finite_f64(
                        k.get("fov_deg")?,
                        "camera.define_sequence.key.fov_deg",
                    )?;
                    keys.push(CameraKey {
                        t,
                        eye,
                        target,
                        focal_length_mm,
                        focus_distance_m: None,
                    });
                }
                st.borrow_mut()
                    .define_camera_sequence(name, keys)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "sample_sequence",
            lua.create_function(move |lua, (name, t): (String, f64)| {
                let t = require_finite_f64(t, "camera.sample_sequence.t")?;
                let pose = st
                    .borrow()
                    .sample_camera_sequence(&name, t)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                camera_pose_to_lua(lua, &pose)
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_world_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "get",
            lua.create_function(move |lua, pointer: String| {
                let v = st
                    .borrow()
                    .world_get(&pointer)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                json_to_lua(lua, &v)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set",
            lua.create_function(move |_, (pointer, val): (String, Value)| {
                let jv = lua_to_json(&val)?;
                let rev = st
                    .borrow_mut()
                    .world_set_from_script(&pointer, jv)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(rev as f64)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "revision",
            lua.create_function(move |_, ()| Ok(st.borrow().world_revision as f64))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "time_of_day",
            lua.create_function(move |_, ()| Ok(f64::from(st.borrow().time_of_day)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_time_of_day",
            lua.create_function(move |_, hours: f32| {
                let hours = require_finite_f32(hours, "world.set_time_of_day.hours")?;
                st.borrow_mut().time_of_day = hours.rem_euclid(24.0);
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_hour",
            lua.create_function(move |_, hours: f32| {
                let hours = require_finite_f32(hours, "world.set_hour.hours")?;
                st.borrow_mut().time_of_day = hours.rem_euclid(24.0);
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "day_cycle",
            lua.create_function(move |_, ()| Ok(f64::from(st.borrow().day_cycle_length_s)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_day_cycle",
            lua.create_function(move |_, day_length_s: f32| {
                let len = require_finite_f32(day_length_s, "world.set_day_cycle.day_length_s")?;
                if len < 0.0 {
                    return Err(LuaError::RuntimeError(
                        "world.set_day_cycle day_length_s must be >= 0".into(),
                    ));
                }
                st.borrow_mut().day_cycle_length_s = len;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "season",
            lua.create_function(move |_, ()| {
                let phase = st
                    .borrow()
                    .season_phase
                    .unwrap_or_else(|| agf_core::season::Season::Summer.phase());
                Ok(agf_core::season::Season::from_phase(phase).as_str().to_owned())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "season_phase",
            lua.create_function(move |_, ()| {
                let phase = st
                    .borrow()
                    .season_phase
                    .unwrap_or_else(|| agf_core::season::Season::Summer.phase());
                Ok(f64::from(phase))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_season",
            lua.create_function(move |_, name: String| {
                let season = agf_core::season::Season::parse(&name).ok_or_else(|| {
                    LuaError::RuntimeError(format!(
                        "world.set_season: unknown season `{name}` (expected spring|summer|autumn|winter)"
                    ))
                })?;
                st.borrow_mut().season_phase = Some(season.phase());
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_season_phase",
            lua.create_function(move |_, phase: f32| {
                let phase = require_finite_f32(phase, "world.set_season_phase.phase")?;
                st.borrow_mut().season_phase = Some(phase.rem_euclid(4.0));
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_season_cycle",
            lua.create_function(move |_, cycle_length_s: f32| {
                let cycle_length_s =
                    require_finite_f32(cycle_length_s, "world.set_season_cycle.cycle_length_s")?;
                if cycle_length_s < 0.0 {
                    return Err(LuaError::RuntimeError(
                        "world.set_season_cycle: cycle_length_s must be >= 0".into(),
                    ));
                }
                let mut h = st.borrow_mut();
                h.season_cycle_length_s = cycle_length_s;
                if cycle_length_s > 0.0 && h.season_phase.is_none() {
                    h.season_phase = Some(agf_core::season::Season::Spring.phase());
                }
                Ok(())
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_geom_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "build_mesh",
            lua.create_function(move |lua, recipe_val: Value| {
                let jv = lua_to_json(&recipe_val)?;
                let recipe: MeshRecipe = serde_json::from_value(jv)
                    .map_err(|e| LuaError::RuntimeError(format!("invalid MeshRecipe: {e}")))?;
                let (handle, built) = st
                    .borrow_mut()
                    .build_mesh(&recipe)
                    .map_err(|e| LuaError::RuntimeError(format!("build_mesh failed: {e:#}")))?;
                mesh_summary_to_lua(lua, &handle, &built)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "preset_mesh",
            lua.create_function(move |lua, (preset, size): (String, Option<f32>)| {
                let s = require_finite_f32(size.unwrap_or(1.0), "geom.preset_mesh.size")?;
                if s <= 0.0 {
                    return Err(LuaError::RuntimeError(
                        "geom.preset_mesh size must be > 0".into(),
                    ));
                }
                let recipe = match preset.as_str() {
                    "brazier" => preset_brazier(s),
                    "pillar" => preset_gothic_pillar(s.max(0.5)),
                    "obelisk" => preset_arcane_obelisk(s.max(0.5)),
                    "slab" => preset_dungeon_floor_slab(s.max(0.5), s.max(0.5)),
                    other => {
                        return Err(LuaError::RuntimeError(format!(
                            "unknown mesh preset `{other}` (expected brazier|pillar|obelisk|slab)"
                        )));
                    }
                };
                let (handle, built) = st
                    .borrow_mut()
                    .build_mesh(&recipe)
                    .map_err(|e| LuaError::RuntimeError(format!("preset_mesh failed: {e:#}")))?;
                mesh_summary_to_lua(lua, &handle, &built)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "free_mesh",
            lua.create_function(move |_, handle: String| Ok(st.borrow_mut().free_mesh(&handle)))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "compile_routine",
            lua.create_function(move |_, desc_val: Value| {
                let mut jv = lua_to_json(&desc_val)?;
                if let Some(obj) = jv.as_object_mut()
                    && !obj.contains_key("schema")
                {
                    obj.insert(
                        "schema".to_string(),
                        serde_json::Value::String(ROUTINE_SCHEMA.to_string()),
                    );
                }
                let desc: RoutineDesc = serde_json::from_value(jv)
                    .map_err(|e| LuaError::RuntimeError(format!("invalid RoutineDesc: {e}")))?;
                st.borrow_mut()
                    .compile_routine(desc)
                    .map_err(|e| LuaError::RuntimeError(format!("compile_routine failed: {e:#}")))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "free_routine",
            lua.create_function(move |_, handle: String| {
                Ok(st.borrow_mut().free_routine(&handle))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "sample_routine",
            lua.create_function(move |lua, (handle, t): (String, f32)| {
                let t = require_finite_f32(t, "geom.sample_routine.t")?;
                let pose = st
                    .borrow()
                    .sample_routine(&handle, t)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                routine_pose_to_lua(lua, &pose)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "routine_period",
            lua.create_function(move |_, handle: String| {
                let h = st.borrow();
                let r = h.routines.get(&handle).ok_or_else(|| {
                    LuaError::RuntimeError(format!("unknown routine handle `{handle}`"))
                })?;
                Ok(f64::from(r.period()))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "routine_timeline",
            lua.create_function(move |lua, handle: String| {
                let h = st.borrow();
                let r = h.routines.get(&handle).ok_or_else(|| {
                    LuaError::RuntimeError(format!("unknown routine handle `{handle}`"))
                })?;
                let tl = r.timeline();
                let out = lua.create_table_with_capacity(tl.len(), 0)?;
                for (i, (state, start_s, duration_s)) in tl.into_iter().enumerate() {
                    let row = lua.create_table()?;
                    row.set("state", state)?;
                    row.set("start_s", f64::from(start_s))?;
                    row.set("duration_s", f64::from(duration_s))?;
                    out.raw_set(i + 1, row)?;
                }
                Ok(out)
            })?,
        )?;
    }
    tbl.set(
        "catmull_rom",
        lua.create_function(
            |lua, (p0, p1, p2, p3, u): (Value, Value, Value, Value, f64)| {
                let u = require_finite_f64(u, "geom.catmull_rom.u")?;
                let pts = [
                    lua_to_vec3_f64(&p0)?,
                    lua_to_vec3_f64(&p1)?,
                    lua_to_vec3_f64(&p2)?,
                    lua_to_vec3_f64(&p3)?,
                ];
                vec3_f64_to_lua(lua, catmull_rom(pts, u))
            },
        )?,
    )?;
    tbl.set(
        "distance",
        lua.create_function(|_, (a, b): (Value, Value)| {
            let a = lua_to_vec3_f64(&a)?;
            let b = lua_to_vec3_f64(&b)?;
            let d =
                ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
            Ok(d)
        })?,
    )?;
    tbl.set(
        "lerp3",
        lua.create_function(|lua, (a, b, t): (Value, Value, f64)| {
            let t = require_finite_f64(t, "geom.lerp3.t")?;
            let a = lua_to_vec3_f64(&a)?;
            let b = lua_to_vec3_f64(&b)?;
            vec3_f64_to_lua(
                lua,
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                ],
            )
        })?,
    )?;
    tbl.set_readonly(true);
    Ok(tbl)
}

fn mesh_summary_to_lua(lua: &Lua, handle: &str, built: &BuiltMesh) -> LuaResult<Table> {
    let out = lua.create_table()?;
    out.set("handle", handle)?;
    out.set("sha256", built.sha256.as_str())?;
    out.set("triangles", built.triangles as f64)?;
    out.set("bounds_min", vec3_to_lua(lua, built.bounds_min)?)?;
    out.set("bounds_max", vec3_to_lua(lua, built.bounds_max)?)?;
    Ok(out)
}

fn build_ui_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_data",
            lua.create_function(move |_, (key, val): (String, Value)| {
                let jv = lua_to_json(&val)?;
                st.borrow_mut().ui_data.insert(key, jv);
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "get_data",
            lua.create_function(move |lua, key: String| {
                let v = st
                    .borrow()
                    .ui_data
                    .get(&key)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                json_to_lua(lua, &v)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_text",
            lua.create_function(move |_, (id, text): (String, String)| {
                st.borrow_mut()
                    .push_ui_patch(UiPatch::SetText { id, text })
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_visible",
            lua.create_function(move |_, (id, visible): (String, bool)| {
                st.borrow_mut()
                    .push_ui_patch(UiPatch::SetVisible { id, visible })
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "toast",
            lua.create_function(move |_, (text, duration_s): (String, Option<f32>)| {
                let d = require_finite_f32(duration_s.unwrap_or(3.0), "ui.toast.duration_s")?;
                st.borrow_mut()
                    .push_ui_toast(text, d)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "emit_action",
            lua.create_function(move |_, (id, action): (String, Option<String>)| {
                st.borrow_mut()
                    .push_ui_action_out(UiAction::Click { id, action })
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "poll_actions",
            lua.create_function(move |lua, ()| {
                let actions: Vec<UiAction> = st.borrow_mut().ui_actions_in.drain(..).collect();
                let list = lua.create_table_with_capacity(actions.len(), 0)?;
                for (i, a) in actions.iter().enumerate() {
                    let jv = serde_json::to_value(a).map_err(|e| {
                        LuaError::RuntimeError(format!("serialize UiAction: {e}"))
                    })?;
                    list.raw_set(i + 1, json_to_lua(lua, &jv)?)?;
                }
                Ok(list)
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_audio_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "play",
            lua.create_function(move |_, (clip_id, opts): (String, Option<Table>)| {
                let (bus, volume, pitch, looping, position) = match opts {
                    Some(t) => {
                        let bus = t
                            .get::<Option<String>>("bus")?
                            .unwrap_or_else(|| "sfx".to_string());
                        let volume = require_finite_f32(
                            t.get::<Option<f32>>("volume")?.unwrap_or(1.0),
                            "audio.play.volume",
                        )?;
                        let pitch = require_finite_f32(
                            t.get::<Option<f32>>("pitch")?.unwrap_or(1.0),
                            "audio.play.pitch",
                        )?;
                        let looping = t.get::<Option<bool>>("looping")?.unwrap_or(false);
                        let pos = match t.get::<Value>("position")? {
                            Value::Nil => None,
                            v => Some(lua_to_vec3(&v)?),
                        };
                        (bus, volume, pitch, looping, pos)
                    }
                    None => ("sfx".to_string(), 1.0, 1.0, false, None),
                };
                let handle = st
                    .borrow_mut()
                    .queue_audio_play(clip_id, bus, volume, pitch, looping, position)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(handle as f64)
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "stop",
            lua.create_function(move |_, handle: u64| {
                st.borrow_mut()
                    .push_audio_command(AudioCommand::Stop { handle })
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "set_bus_volume",
            lua.create_function(move |_, (bus, volume): (String, f32)| {
                let volume = require_finite_f32(volume, "audio.set_bus_volume.volume")?;
                let v = volume.clamp(0.0, 2.0);
                let mut h = st.borrow_mut();
                h.push_audio_command(AudioCommand::SetBusVolume {
                    bus: bus.clone(),
                    volume: v,
                })
                .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                h.audio_bus_volumes.insert(bus, v);
                Ok(())
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        tbl.set(
            "bus_volume",
            lua.create_function(move |_, bus: String| {
                Ok(f64::from(
                    st.borrow()
                        .audio_bus_volumes
                        .get(&bus)
                        .copied()
                        .unwrap_or(1.0),
                ))
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_log_api(lua: &Lua, host: Rc<RefCell<HostState>>) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    for (name, level) in [
        ("debug", LogLevel::Debug),
        ("info", LogLevel::Info),
        ("warn", LogLevel::Warn),
        ("error", LogLevel::Error),
    ] {
        let st = Rc::clone(&host);
        tbl.set(
            name,
            lua.create_function(move |_, msg: String| {
                st.borrow_mut()
                    .push_log(level, msg)
                    .map_err(|e| LuaError::RuntimeError(format!("{e:#}")))?;
                Ok(())
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}

fn build_rng_api(
    lua: &Lua,
    host: Rc<RefCell<HostState>>,
    callbacks: Rc<RefCell<CallbackRegistry>>,
) -> LuaResult<Table> {
    let tbl = lua.create_table()?;
    {
        let st = Rc::clone(&host);
        tbl.set(
            "seed",
            lua.create_function(move |_, ()| Ok(st.borrow().clock.seed as f64))?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        let cb = Rc::clone(&callbacks);
        tbl.set(
            "next_u32",
            lua.create_function(move |_, ()| {
                let module = cb.borrow().current_logical_module();
                Ok(f64::from(st.borrow_mut().rng_for_module(&module).next_u32()))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        let cb = Rc::clone(&callbacks);
        tbl.set(
            "next_f32",
            lua.create_function(move |_, ()| {
                let module = cb.borrow().current_logical_module();
                Ok(f64::from(st.borrow_mut().rng_for_module(&module).next_f32()))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        let cb = Rc::clone(&callbacks);
        tbl.set(
            "range",
            lua.create_function(move |_, (lo, hi): (f64, f64)| {
                let lo = require_finite_f64(lo, "rng.range.lo")?;
                let hi = require_finite_f64(hi, "rng.range.hi")?;
                let module = cb.borrow().current_logical_module();
                Ok(st.borrow_mut().rng_for_module(&module).range_f64(lo, hi))
            })?,
        )?;
    }
    {
        let st = Rc::clone(&host);
        let cb = Rc::clone(&callbacks);
        tbl.set(
            "int",
            lua.create_function(move |_, (lo, hi): (i64, i64)| {
                let module = cb.borrow().current_logical_module();
                Ok(st.borrow_mut().rng_for_module(&module).int_range(lo, hi) as f64)
            })?,
        )?;
    }
    tbl.set_readonly(true);
    Ok(tbl)
}
