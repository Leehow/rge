//! Per-module sandboxing and transactional hot reload (`{ state, on_reload(old_state) }`).
use crate::bindings::{CallbackRegistry, ModuleScopeGuard};
use crate::value::{deep_clone_lua_value, lua_to_json};
use crate::world_state::{HostState, LogLevel};
use anyhow::{Context, Result, anyhow};
use mlua::chunk::ChunkMode;
use mlua::{Function, Lua, RegistryKey, Table, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

/// Outcome of attempting to hot-reload a loaded Luau module.
#[derive(Clone, Debug, PartialEq)]
pub enum ReloadOutcome {
    /// File unchanged (content hash matches live or previously failed hash).
    Unchanged,
    /// New version loaded and swapped in; previous state handed to `on_reload(old_state)`.
    Reloaded {
        module: String,
        version: u64,
        elapsed_ms: f64,
        called_on_reload: bool,
    },
    /// Reload failed (syntax error, runtime error, or `on_reload` error); old module & host state kept intact.
    RolledBack {
        module: String,
        version: u64,
        elapsed_ms: f64,
        error: String,
    },
}

/// Live record for one sandboxed Luau module.
pub struct LoadedModule {
    pub name: String,
    pub path: Option<PathBuf>,
    pub version: u64,
    pub content_sha256: String,
    pub last_mtime: Option<SystemTime>,
    pub last_failed_sha256: Option<String>,
    pub last_io_error: Option<String>,
    pub table_key: RegistryKey,
    pub state_key: RegistryKey,
}

/// Create a fresh per-module sandbox environment whose metatable proxies read-only lookups to the
/// frozen whitelist `base_env` (never the writable main-thread proxy) and locks `__metatable` (S1).
pub fn create_module_env(lua: &Lua, base_env: &Table) -> mlua::Result<Table> {
    let env = lua.create_table()?;
    let mt = lua.create_table()?;
    mt.set("__index", base_env.clone())?;
    mt.set("__metatable", "locked")?;
    mt.set_readonly(true);
    env.set_metatable(Some(mt))?;
    Ok(env)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Transactionally load a brand-new sandboxed module from text source.
///
/// Any syntax/runtime/OOM error restores `HostState`, discards staged hooks, and releases
/// partially allocated registry keys so failed loads leave zero residue (C1).
pub fn load_module_source(
    lua: &Lua,
    base_env: &Table,
    host: &Rc<RefCell<HostState>>,
    callbacks: &Rc<RefCell<CallbackRegistry>>,
    name: &str,
    source: &str,
    path: Option<PathBuf>,
) -> Result<LoadedModule> {
    let host_snap = host.borrow().snapshot_tx();
    let callback_id_checkpoint = callbacks.borrow().id_checkpoint();
    let staging_tag = format!("{name}#init");

    let attempt = (|| -> Result<(RegistryKey, RegistryKey)> {
        let env = create_module_env(lua, base_env)
            .map_err(|e| anyhow!("create sandbox env `{name}`: {e}"))?;

        // Table field access can run Luau metamethods as well as explicit callbacks.
        let _guard = ModuleScopeGuard::enter(callbacks, name, &staging_tag, 1, true);
        let func = lua
            .load(source)
            .set_mode(ChunkMode::Text)
            .set_name(format!("@{name}"))
            .set_environment(env)
            .into_function()
            .map_err(|e| anyhow!("compile module `{name}`: {e}"))?;
        let mod_val = func
            .call::<Value>(())
            .map_err(|e| anyhow!("load module `{name}`: {e}"))?;

        let mod_tbl = match mod_val {
            Value::Table(t) => t,
            Value::Nil => lua
                .create_table()
                .map_err(|e| anyhow!("allocate default module table `{name}`: {e}"))?,
            other => {
                return Err(anyhow!(
                    "module `{name}` must return a table (got `{}`)",
                    other.type_name()
                ));
            }
        };

        let state_val: Value = match mod_tbl.get::<Value>("state") {
            Ok(Value::Nil) => Value::Table(
                lua.create_table()
                    .map_err(|e| anyhow!("create default state table `{name}`: {e}"))?,
            ),
            Ok(v) => v,
            Err(e) => return Err(anyhow!("read initial state of `{name}`: {e}")),
        };
        mod_tbl
            .set("state", state_val.clone())
            .map_err(|e| anyhow!("bind initial state `{name}`: {e}"))?;

        if let Value::Function(on_init) = mod_tbl
            .get::<Value>("on_init")
            .map_err(|e| anyhow!("read on_init of `{name}`: {e}"))?
        {
            on_init
                .call::<()>(state_val.clone())
                .map_err(|e| anyhow!("module `{name}` on_init failed: {e}"))?;
        }

        let table_key = lua
            .create_registry_value(mod_tbl)
            .map_err(|e| anyhow!("store module table `{name}`: {e}"))?;
        let state_key = match lua.create_registry_value(state_val) {
            Ok(k) => k,
            Err(e) => {
                let _ = lua.remove_registry_value(table_key);
                return Err(anyhow!("store module state `{name}`: {e}"));
            }
        };
        Ok((table_key, state_key))
    })();

    let (table_key, state_key) = match attempt {
        Ok(keys) => keys,
        Err(err) => {
            callbacks
                .borrow_mut()
                .discard_staging(lua, &staging_tag, callback_id_checkpoint);
            host.borrow_mut().restore_tx(host_snap);
            return Err(err);
        }
    };

    callbacks
        .borrow_mut()
        .commit_staging(lua, name, &staging_tag, 1);

    let last_mtime = path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok());

    Ok(LoadedModule {
        name: name.to_string(),
        path,
        version: 1,
        content_sha256: sha256_hex(source.as_bytes()),
        last_mtime,
        last_failed_sha256: None,
        last_io_error: None,
        table_key,
        state_key,
    })
}

/// Atomically hot-reload an existing module from new text source.
///
/// Transactional guarantees (C1/C2/C3):
/// - Runs inside a fresh sandbox environment (`ChunkMode::Text`, staging callback owner).
/// - Hands a **deep-cloned** `old_state` snapshot to `on_reload(old_state)` so failed migrations
///   cannot corrupt the live module's nested tables.
/// - Snapshots all script-mutable `HostState` fields before execution and restores them atomically
///   on any failure (entities, world JSON, RNG streams, UI queues, routines, meshes, events, logs).
/// - Accepts `Value::Nil` return identically to `load_module_source`, and preserves `old_state`
///   when `on_reload` is omitted.
/// - Replaces the module's callbacks in-place at commit time so inter-module order is preserved.
/// - Never writes wall-clock `elapsed_ms` into deterministic `host.logs` (kept only on `ReloadOutcome`).
pub fn reload_module_source(
    lua: &Lua,
    base_env: &Table,
    host: &Rc<RefCell<HostState>>,
    callbacks: &Rc<RefCell<CallbackRegistry>>,
    existing: &mut LoadedModule,
    source: &str,
) -> ReloadOutcome {
    let t0 = Instant::now();
    let next_version = existing.version + 1;
    let staging_name = format!("{}#staging@{}", existing.name, next_version);
    let host_snap = host.borrow().snapshot_tx();
    let callback_id_checkpoint = callbacks.borrow().id_checkpoint();

    let attempt = (|| -> Result<(Table, Value, bool)> {
        let env = create_module_env(lua, base_env)
            .map_err(|e| anyhow!("create reload sandbox env `{}`: {e}", existing.name))?;

        let _guard = ModuleScopeGuard::enter(
            callbacks,
            &existing.name,
            &staging_name,
            next_version,
            true,
        );
        let func = lua
            .load(source)
            .set_mode(ChunkMode::Text)
            .set_name(format!("@{}@v{}", existing.name, next_version))
            .set_environment(env)
            .into_function()
            .map_err(|e| anyhow!("{e}"))?;
        let mod_val = func.call::<Value>(()).map_err(|e| anyhow!("{e}"))?;

        let new_tbl = match mod_val {
            Value::Table(t) => t,
            Value::Nil => lua
                .create_table()
                .map_err(|e| anyhow!("allocate default reload table `{}`: {e}", existing.name))?,
            other => {
                return Err(anyhow!(
                    "reloaded module `{}` must return a table or nil (got `{}`)",
                    existing.name,
                    other.type_name()
                ));
            }
        };

        let live_old_state: Value = lua
            .registry_value(&existing.state_key)
            .map_err(|e| anyhow!("read old state: {e}"))?;
        let old_state_snapshot = deep_clone_lua_value(lua, &live_old_state)
            .map_err(|e| anyhow!("snapshot old state: {e}"))?;

        let mut called_on_reload = false;
        let next_state: Value = match new_tbl.get::<Value>("on_reload") {
            Ok(Value::Function(on_reload)) => {
                called_on_reload = true;
                let ret = on_reload
                    .call::<Value>(old_state_snapshot.clone())
                    .map_err(|e| anyhow!("on_reload failed: {e}"))?;
                if matches!(ret, Value::Nil) {
                    old_state_snapshot
                } else {
                    ret
                }
            }
            // Preserve runtime state rather than the candidate's default.
            Ok(Value::Nil) => old_state_snapshot,
            Ok(other) => {
                return Err(anyhow!(
                    "module `{}` field `on_reload` must be a function (got `{}`)",
                    existing.name,
                    other.type_name()
                ));
            }
            Err(e) => return Err(anyhow!("read on_reload: {e}")),
        };

        let next_state = if matches!(next_state, Value::Nil) {
            match new_tbl
                .get::<Value>("state")
                .map_err(|e| anyhow!("read fallback state: {e}"))?
            {
                Value::Nil => Value::Table(
                    lua.create_table()
                        .map_err(|e| anyhow!("allocate fallback state: {e}"))?,
                ),
                state => state,
            }
        } else {
            next_state
        };

        new_tbl
            .set("state", next_state.clone())
            .map_err(|e| anyhow!("bind migrated state: {e}"))?;
        Ok((new_tbl, next_state, called_on_reload))
    })();

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    match attempt {
        Ok((new_tbl, next_state, called_on_reload)) => {
            let new_table_key = match lua.create_registry_value(new_tbl) {
                Ok(k) => k,
                Err(e) => {
                    callbacks
                        .borrow_mut()
                        .discard_staging(lua, &staging_name, callback_id_checkpoint);
                    host.borrow_mut().restore_tx(host_snap);
                    let err_str = format!("store reloaded module: {e}");
                    host.borrow_mut().push_host_log(
                        LogLevel::Warn,
                        format!(
                            "hot-reload rolled back for module `{}` (kept v{}): {err_str}",
                            existing.name, existing.version
                        ),
                    );
                    return ReloadOutcome::RolledBack {
                        module: existing.name.clone(),
                        version: existing.version,
                        elapsed_ms,
                        error: err_str,
                    };
                }
            };
            let new_state_key = match lua.create_registry_value(next_state) {
                Ok(k) => k,
                Err(e) => {
                    let _ = lua.remove_registry_value(new_table_key);
                    callbacks
                        .borrow_mut()
                        .discard_staging(lua, &staging_name, callback_id_checkpoint);
                    host.borrow_mut().restore_tx(host_snap);
                    let err_str = format!("store reloaded state: {e}");
                    host.borrow_mut().push_host_log(
                        LogLevel::Warn,
                        format!(
                            "hot-reload rolled back for module `{}` (kept v{}): {err_str}",
                            existing.name, existing.version
                        ),
                    );
                    return ReloadOutcome::RolledBack {
                        module: existing.name.clone(),
                        version: existing.version,
                        elapsed_ms,
                        error: err_str,
                    };
                }
            };

            // Commit point: promote staged callbacks in-place and swap live module keys.
            callbacks.borrow_mut().commit_staging(
                lua,
                &existing.name,
                &staging_name,
                next_version,
            );

            let old_table_key = std::mem::replace(&mut existing.table_key, new_table_key);
            let old_state_key = std::mem::replace(&mut existing.state_key, new_state_key);
            let _ = lua.remove_registry_value(old_table_key);
            let _ = lua.remove_registry_value(old_state_key);

            existing.version = next_version;
            existing.content_sha256 = sha256_hex(source.as_bytes());
            existing.last_failed_sha256 = None;
            existing.last_io_error = None;
            if let Some(p) = existing.path.as_deref() {
                existing.last_mtime = std::fs::metadata(p).ok().and_then(|m| m.modified().ok());
            }

            // Deterministic log entry: excludes wall-clock `elapsed_ms` so replay digests match (C3).
            host.borrow_mut().push_host_log(
                LogLevel::Info,
                format!(
                    "hot-reloaded module `{}` -> v{} (sha256={}, on_reload={})",
                    existing.name,
                    existing.version,
                    &existing.content_sha256[..12],
                    called_on_reload
                ),
            );
            ReloadOutcome::Reloaded {
                module: existing.name.clone(),
                version: existing.version,
                elapsed_ms,
                called_on_reload,
            }
        }
        Err(err) => {
            callbacks
                .borrow_mut()
                .discard_staging(lua, &staging_name, callback_id_checkpoint);
            host.borrow_mut().restore_tx(host_snap);
            let err_str = format!("{err:#}");
            host.borrow_mut().push_host_log(
                LogLevel::Warn,
                format!(
                    "hot-reload rolled back for module `{}` (kept v{}): {err_str}",
                    existing.name, existing.version
                ),
            );
            ReloadOutcome::RolledBack {
                module: existing.name.clone(),
                version: existing.version,
                elapsed_ms,
                error: err_str,
            }
        }
    }
}

/// Check a file-backed module on disk and hot-reload it if its content changed.
/// Deduplicates repeated polling of an unchanged failing file via `last_failed_sha256` (C1).
pub fn poll_file_module(
    lua: &Lua,
    base_env: &Table,
    host: &Rc<RefCell<HostState>>,
    callbacks: &Rc<RefCell<CallbackRegistry>>,
    existing: &mut LoadedModule,
) -> ReloadOutcome {
    let Some(path) = existing.path.clone() else {
        return ReloadOutcome::Unchanged;
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => {
            existing.last_io_error = None;
            b
        }
        Err(e) => {
            let err_msg = format!("read `{}`: {e}", path.display());
            if existing.last_io_error.as_deref() == Some(err_msg.as_str()) {
                return ReloadOutcome::Unchanged;
            }
            existing.last_io_error = Some(err_msg.clone());
            return ReloadOutcome::RolledBack {
                module: existing.name.clone(),
                version: existing.version,
                elapsed_ms: 0.0,
                error: err_msg,
            };
        }
    };
    let hash = sha256_hex(&bytes);
    if hash == existing.content_sha256 {
        existing.last_failed_sha256 = None;
        return ReloadOutcome::Unchanged;
    }
    if existing.last_failed_sha256.as_deref() == Some(hash.as_str()) {
        return ReloadOutcome::Unchanged;
    }
    let source = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => {
            existing.last_failed_sha256 = Some(hash);
            let err_msg = format!("non-UTF-8 script `{}`: {e}", path.display());
            host.borrow_mut().push_host_log(
                LogLevel::Warn,
                format!(
                    "hot-reload rolled back for module `{}` (kept v{}): {err_msg}",
                    existing.name, existing.version
                ),
            );
            return ReloadOutcome::RolledBack {
                module: existing.name.clone(),
                version: existing.version,
                elapsed_ms: 0.0,
                error: err_msg,
            };
        }
    };
    let outcome = reload_module_source(lua, base_env, host, callbacks, existing, &source);
    if matches!(outcome, ReloadOutcome::RolledBack { .. }) {
        existing.last_failed_sha256 = Some(hash);
    }
    outcome
}

/// Read the module's current `state` as JSON for inspection and replay hashing.
pub fn module_state_json(lua: &Lua, module: &LoadedModule) -> Result<serde_json::Value> {
    let val: Value = lua
        .registry_value(&module.state_key)
        .map_err(|e| anyhow!("fetch state `{}`: {e}", module.name))?;
    lua_to_json(&val).map_err(|e| anyhow!("convert state `{}` to JSON: {e}", module.name))
}

/// Invoke an exported function `fn_name(args...)` on a loaded module within its RAII owner scope.
pub fn call_module_fn(
    lua: &Lua,
    callbacks: &Rc<RefCell<CallbackRegistry>>,
    module: &LoadedModule,
    fn_name: &str,
    args: Vec<Value>,
) -> Result<Value> {
    let tbl: Table = lua
        .registry_value(&module.table_key)
        .map_err(|e| anyhow!("fetch module `{}`: {e}", module.name))?;
    let _guard = ModuleScopeGuard::enter(
        callbacks,
        &module.name,
        &module.name,
        module.version,
        false,
    );
    let func: Function = tbl
        .get(fn_name)
        .map_err(|e| anyhow!("module `{}` has no function `{fn_name}`: {e}", module.name))?;
    let multi = mlua::MultiValue::from_vec(args);
    func.call::<Value>(multi)
        .map_err(|e| anyhow!("call `{}.{fn_name}`: {e}", module.name))
}

pub fn read_script_file(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("read Luau script {}", path.display()))
}
