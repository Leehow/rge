//! Luau side of the UI kit: a small sandboxed VM that runs the component library
//! (`crates/rge-ui/luau/kit.luau`), project component modules and `.ui.luau` screens.
//!
//! Rust keeps the primitives (layout, paint, theme, icons, lint); every component and screen
//! archetype is Luau, so UI changes are script edits that hot-reload without a rebuild.
//!
//! Sandbox: `Lua::sandbox(true)`, no `os`/`debug`/`loadstring`/`getfenv`/`setfenv`/
//! `collectgarbage`, text chunks only, a heap cap and an instruction budget per call. `require`
//! resolves `@kit` (the bundled library, or `$RGE_UI_KIT_DIR/kit.luau` when set, for editing the
//! kit itself live) and `./relative/module` paths inside the document's own folder.

use anyhow::{Context, Result, anyhow, bail};
use mlua::chunk::ChunkMode;
use mlua::serde::{de::Options as DeserializeOptions, ser::Options as SerializeOptions};
use mlua::{Function, Lua, LuaSerdeExt, Table, Value as LuaValue};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The bundled component library.
pub const KIT_SOURCE: &str = include_str!("../../luau/kit.luau");

const MEMORY_LIMIT: usize = 64 << 20;
const STEP_BUDGET: u64 = 20_000_000;

pub struct UiLua {
    lua: Lua,
    kit: Table,
    steps: Arc<AtomicU64>,
    /// Every file this VM read (screen, required modules, kit override) — for hot-reload watching.
    pub sources: Rc<RefCell<Vec<PathBuf>>>,
}

fn kit_override() -> Option<PathBuf> {
    let dir = std::env::var_os("RGE_UI_KIT_DIR")?;
    let p = PathBuf::from(dir).join("kit.luau");
    p.is_file().then_some(p)
}

impl UiLua {
    pub fn new(base_dir: &Path) -> Result<Self> {
        let lua = Lua::new();
        lua.set_memory_limit(MEMORY_LIMIT).map_err(|e| anyhow!("{e}"))?;
        let steps = Arc::new(AtomicU64::new(0));
        {
            let steps = Arc::clone(&steps);
            lua.set_interrupt(move |_| {
                if steps.fetch_add(1, Ordering::Relaxed) > STEP_BUDGET {
                    return Err(mlua::Error::RuntimeError("UI script step budget exceeded (infinite loop?)".into()));
                }
                Ok(mlua::VmState::Continue)
            });
        }
        let globals = lua.globals();
        for name in ["os", "debug", "loadstring", "getfenv", "setfenv", "collectgarbage", "gcinfo", "newproxy"] {
            globals.set(name, LuaValue::Nil).map_err(|e| anyhow!("{e}"))?;
        }
        let sources: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));
        let cache: Rc<RefCell<BTreeMap<String, LuaValue>>> = Rc::new(RefCell::new(BTreeMap::new()));
        let root = base_dir.canonicalize().unwrap_or_else(|_| base_dir.to_path_buf());
        {
            let sources = Rc::clone(&sources);
            let cache = Rc::clone(&cache);
            let root = root.clone();
            let require = lua
                .create_function(move |lua, target: String| {
                    if let Some(v) = cache.borrow().get(&target) {
                        return Ok(v.clone());
                    }
                    let (name, src) = if target == "@kit" || target == "kit" {
                        match kit_override() {
                            Some(p) => {
                                let s = std::fs::read_to_string(&p).map_err(mlua::Error::external)?;
                                sources.borrow_mut().push(p);
                                ("@kit".to_string(), s)
                            }
                            None => ("@kit".to_string(), KIT_SOURCE.to_string()),
                        }
                    } else {
                        let rel = target.trim_start_matches("./");
                        if rel.starts_with('@') || rel.contains("..") || Path::new(rel).is_absolute() {
                            return Err(mlua::Error::RuntimeError(format!(
                                "UI require only allows `@kit` and `./module` paths inside the document folder (got `{target}`)"
                            )));
                        }
                        let mut p = root.join(rel);
                        if p.extension().is_none() {
                            p.set_extension("luau");
                        }
                        let canon = p.canonicalize().map_err(|e| {
                            mlua::Error::RuntimeError(format!("UI require `{target}`: {e}"))
                        })?;
                        if !canon.starts_with(&root) {
                            return Err(mlua::Error::RuntimeError(format!("UI require `{target}` escapes the document folder")));
                        }
                        let s = std::fs::read_to_string(&canon).map_err(mlua::Error::external)?;
                        sources.borrow_mut().push(canon.clone());
                        (format!("@{}", canon.display()), s)
                    };
                    let v: LuaValue = lua.load(&src).set_name(name).set_mode(ChunkMode::Text).eval()?;
                    cache.borrow_mut().insert(target, v.clone());
                    Ok(v)
                })
                .map_err(|e| anyhow!("{e}"))?;
            globals.set("require", require).map_err(|e| anyhow!("{e}"))?;
        }
        lua.sandbox(true).map_err(|e| anyhow!("{e}"))?;
        let kit: Table = lua
            .load("return require('@kit')")
            .set_name("=kit-loader")
            .eval()
            .map_err(|e| anyhow!("load UI kit: {e}"))?;
        Ok(Self { lua, kit, steps, sources })
    }

    fn to_lua(&self, v: &Value) -> Result<LuaValue> {
        self.lua
            .to_value_with(v, SerializeOptions::new().serialize_none_to_null(false).serialize_unit_to_null(false))
            .map_err(|e| anyhow!("{e}"))
    }

    fn lua_to_json(&self, v: LuaValue) -> Result<Value> {
        let j: Value = self
            .lua
            .from_value_with(v, DeserializeOptions::new().deny_unsupported_types(false))
            .map_err(|e| anyhow!("UI script returned a value that is not plain data: {e}"))?;
        Ok(normalize_numbers(j))
    }

    fn reset_budget(&self) {
        self.steps.store(0, Ordering::Relaxed);
    }

    /// Run a `.ui.luau` screen file. It returns a document table, or a function returning one.
    pub fn run_screen(&self, path: &Path) -> Result<Value> {
        let src = std::fs::read_to_string(path).with_context(|| format!("read UI script {}", path.display()))?;
        self.sources.borrow_mut().push(path.to_path_buf());
        self.reset_budget();
        let v: LuaValue = self
            .lua
            .load(&src)
            .set_name(format!("@{}", path.display()))
            .set_mode(ChunkMode::Text)
            .eval()
            .map_err(|e| anyhow!("{e}"))?;
        let v = match v {
            LuaValue::Function(f) => f.call::<LuaValue>(()).map_err(|e| anyhow!("{e}"))?,
            other => other,
        };
        if !matches!(v, LuaValue::Table(_)) {
            bail!("{} must return a document table (`return kit.doc{{ root = ... }}`)", path.display());
        }
        self.lua_to_json(v)
    }

    /// Load project component modules (each may call `kit.define`).
    pub fn require_modules(&self, mods: &[String]) -> Result<()> {
        let require: Function = self.lua.globals().get("require").map_err(|e| anyhow!("{e}"))?;
        for m in mods {
            self.reset_budget();
            require.call::<LuaValue>(m.as_str()).map_err(|e| anyhow!("load UI module `{m}`: {e}"))?;
        }
        Ok(())
    }

    /// Expand every `use` node of a document into primitive nodes.
    pub fn expand_document(&self, doc: &Value, ornate: bool, kit_theme: bool) -> Result<Value> {
        let configure: Function = self.kit.get("configure").map_err(|e| anyhow!("{e}"))?;
        let cfg = self.lua.create_table().map_err(|e| anyhow!("{e}"))?;
        cfg.set("ornate", ornate).map_err(|e| anyhow!("{e}"))?;
        cfg.set("kit_theme", kit_theme).map_err(|e| anyhow!("{e}"))?;
        configure.call::<()>(cfg).map_err(|e| anyhow!("{e}"))?;
        let f: Function = self.kit.get("expand_document").map_err(|e| anyhow!("{e}"))?;
        self.reset_budget();
        let out = f.call::<LuaValue>(self.to_lua(doc)?).map_err(|e| anyhow!("{e}"))?;
        self.lua_to_json(out)
    }

    /// Names of all registered components (bundled + project-defined).
    pub fn names(&self) -> Result<Vec<String>> {
        let f: Function = self.kit.get("names").map_err(|e| anyhow!("{e}"))?;
        let t = f.call::<LuaValue>(()).map_err(|e| anyhow!("{e}"))?;
        let v = self.lua_to_json(t)?;
        Ok(v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default())
    }

    pub fn archetypes(&self) -> Result<Vec<String>> {
        let t: LuaValue = self.kit.get("ARCHETYPES").map_err(|e| anyhow!("{e}"))?;
        let v = self.lua_to_json(t)?;
        Ok(v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default())
    }
}

/// Luau numbers are doubles; integral values go back to JSON integers so `u16`/`i32` fields parse.
fn normalize_numbers(v: Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 9.0e15 && n.as_i64().is_none() && n.as_u64().is_none() => {
                Value::from(f as i64)
            }
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(normalize_numbers).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, normalize_numbers(v))).collect()),
        other => other,
    }
}
