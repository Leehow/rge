//! Bidirectional conversion between `serde_json::Value` and `mlua::Value` plus bounded deep
//! cloning for transactional hot-reload state snapshots.
use mlua::{
    Error as LuaError, Integer as LuaInteger, Lua, Result as LuaResult, Table, Value as LuaValue,
};
use serde_json::{Map, Number, Value as JsonValue};
use std::collections::HashMap;

pub const MAX_DEPTH: usize = 64;
pub const MAX_JSON_NODES: usize = 16_384;
pub const MAX_JSON_BYTES: usize = 1024 * 1024;

struct ConversionBudget {
    nodes: usize,
    bytes: usize,
    max_nodes: usize,
    max_bytes: usize,
}

impl Default for ConversionBudget {
    fn default() -> Self {
        Self {
            nodes: 0,
            bytes: 0,
            max_nodes: MAX_JSON_NODES,
            max_bytes: MAX_JSON_BYTES,
        }
    }
}

impl ConversionBudget {
    fn with_limits(max_nodes: usize, max_bytes: usize) -> Self {
        Self {
            nodes: 0,
            bytes: 0,
            max_nodes: max_nodes.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    fn charge_node(&mut self) -> LuaResult<()> {
        self.nodes += 1;
        if self.nodes > self.max_nodes {
            return Err(LuaError::RuntimeError(format!(
                "SCRIPT_RESOURCE_LIMIT: value node count exceeds limit ({})",
                self.max_nodes
            )));
        }
        Ok(())
    }

    fn charge_bytes(&mut self, n: usize) -> LuaResult<()> {
        self.bytes = self.bytes.saturating_add(n);
        if self.bytes > self.max_bytes {
            return Err(LuaError::RuntimeError(format!(
                "SCRIPT_RESOURCE_LIMIT: value byte size exceeds limit ({})",
                self.max_bytes
            )));
        }
        Ok(())
    }
}

/// Convert a JSON value into a Luau value within depth, node-count, and byte limits.
pub fn json_to_lua(lua: &Lua, value: &JsonValue) -> LuaResult<LuaValue> {
    json_to_lua_with_limits(lua, value, MAX_JSON_NODES, MAX_JSON_BYTES)
}

/// Convert a JSON value into a Luau value with explicit node-count and byte ceilings.
pub fn json_to_lua_with_limits(
    lua: &Lua,
    value: &JsonValue,
    max_nodes: usize,
    max_bytes: usize,
) -> LuaResult<LuaValue> {
    let mut budget = ConversionBudget::with_limits(max_nodes, max_bytes);
    json_to_lua_depth(lua, value, 0, &mut budget)
}

fn json_to_lua_depth(
    lua: &Lua,
    value: &JsonValue,
    depth: usize,
    budget: &mut ConversionBudget,
) -> LuaResult<LuaValue> {
    if depth > MAX_DEPTH {
        return Err(LuaError::RuntimeError(format!(
            "value nesting depth exceeds limit ({MAX_DEPTH})"
        )));
    }
    budget.charge_node()?;
    match value {
        JsonValue::Null => Ok(LuaValue::Nil),
        JsonValue::Bool(b) => Ok(LuaValue::Boolean(*b)),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(LuaValue::Integer(LuaInteger::from(i)));
            }
            if let Some(u) = n.as_u64() {
                if let Ok(li) = LuaInteger::try_from(u) {
                    return Ok(LuaValue::Integer(li));
                }
                return Ok(LuaValue::Number(u as f64));
            }
            Ok(LuaValue::Number(n.as_f64().unwrap_or(0.0)))
        }
        JsonValue::String(s) => {
            budget.charge_bytes(s.len())?;
            Ok(LuaValue::String(lua.create_string(s)?))
        }
        JsonValue::Array(items) => {
            let tbl = lua.create_table_with_capacity(items.len(), 0)?;
            for (idx, item) in items.iter().enumerate() {
                tbl.raw_set(idx + 1, json_to_lua_depth(lua, item, depth + 1, budget)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
        JsonValue::Object(map) => {
            let tbl = lua.create_table_with_capacity(0, map.len())?;
            for (k, v) in map {
                budget.charge_bytes(k.len())?;
                tbl.raw_set(k.as_str(), json_to_lua_depth(lua, v, depth + 1, budget)?)?;
            }
            Ok(LuaValue::Table(tbl))
        }
    }
}

/// Convert a Luau value into a JSON value within depth, node-count, and byte limits.
pub fn lua_to_json(value: &LuaValue) -> LuaResult<JsonValue> {
    lua_to_json_with_limits(value, MAX_JSON_NODES, MAX_JSON_BYTES)
}

/// Convert a Luau value into a JSON value with explicit node-count and byte ceilings.
pub fn lua_to_json_with_limits(
    value: &LuaValue,
    max_nodes: usize,
    max_bytes: usize,
) -> LuaResult<JsonValue> {
    let mut budget = ConversionBudget::with_limits(max_nodes, max_bytes);
    lua_to_json_depth(value, 0, &mut budget)
}

fn lua_to_json_depth(
    value: &LuaValue,
    depth: usize,
    budget: &mut ConversionBudget,
) -> LuaResult<JsonValue> {
    if depth > MAX_DEPTH {
        return Err(LuaError::RuntimeError(format!(
            "table nesting depth exceeds limit ({MAX_DEPTH}) or contains cycle"
        )));
    }
    budget.charge_node()?;
    match value {
        LuaValue::Nil => Ok(JsonValue::Null),
        LuaValue::Boolean(b) => Ok(JsonValue::Bool(*b)),
        LuaValue::Integer(i) => Ok(JsonValue::Number(Number::from(*i))),
        LuaValue::Number(n) => {
            if !n.is_finite() {
                return Err(LuaError::RuntimeError(format!(
                    "non-finite number `{n}` cannot be converted to JSON"
                )));
            }
            // Preserve integral numbers as JSON integers when exact so schemas expecting ints match.
            if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                let i = *n as i64;
                if (i as f64) == *n {
                    return Ok(JsonValue::Number(Number::from(i)));
                }
            }
            Number::from_f64(*n)
                .map(JsonValue::Number)
                .ok_or_else(|| LuaError::RuntimeError(format!("invalid JSON number `{n}`")))
        }
        LuaValue::Vector(v) => {
            let comps = [v.x(), v.y(), v.z()];
            let mut out = Vec::with_capacity(3);
            for c in comps {
                if !c.is_finite() {
                    return Err(LuaError::RuntimeError(format!(
                        "non-finite vector component `{c}` cannot be converted to JSON"
                    )));
                }
                let num = Number::from_f64(f64::from(c)).ok_or_else(|| {
                    LuaError::RuntimeError(format!("invalid JSON vector component `{c}`"))
                })?;
                out.push(JsonValue::Number(num));
            }
            Ok(JsonValue::Array(out))
        }
        LuaValue::String(s) => {
            let st = s.to_str()?;
            budget.charge_bytes(st.len())?;
            Ok(JsonValue::String(st.to_string()))
        }
        LuaValue::Table(tbl) => table_to_json(tbl, depth + 1, budget),
        other => Err(LuaError::RuntimeError(format!(
            "cannot convert Luau value of type `{}` to JSON",
            other.type_name()
        ))),
    }
}

fn table_to_json(
    tbl: &Table,
    depth: usize,
    budget: &mut ConversionBudget,
) -> LuaResult<JsonValue> {
    let mut max_idx: usize = 0;
    let mut count: usize = 0;
    let mut is_array = true;

    for pair in tbl.clone().pairs::<LuaValue, LuaValue>() {
        let (k, _) = pair?;
        count += 1;
        if count > budget.max_nodes {
            return Err(LuaError::RuntimeError(format!(
                "SCRIPT_RESOURCE_LIMIT: table entry count exceeds limit ({})",
                budget.max_nodes
            )));
        }
        match k {
            LuaValue::Integer(i) if i >= 1 => {
                max_idx = max_idx.max(i as usize);
            }
            LuaValue::Number(n) if n >= 1.0 && n.fract() == 0.0 && n <= (usize::MAX as f64) => {
                max_idx = max_idx.max(n as usize);
            }
            _ => {
                is_array = false;
            }
        }
    }

    if count == 0 {
        // Empty table defaults to JSON object `{}`.
        return Ok(JsonValue::Object(Map::new()));
    }

    if is_array && max_idx == count {
        let mut arr = Vec::with_capacity(count);
        for i in 1..=count {
            let v: LuaValue = tbl.raw_get(i)?;
            arr.push(lua_to_json_depth(&v, depth, budget)?);
        }
        return Ok(JsonValue::Array(arr));
    }

    let mut map = Map::new();
    for pair in tbl.clone().pairs::<LuaValue, LuaValue>() {
        let (k, v) = pair?;
        let key = match k {
            LuaValue::String(s) => s.to_str()?.to_string(),
            LuaValue::Integer(i) => i.to_string(),
            LuaValue::Number(n) => {
                if !n.is_finite() {
                    return Err(LuaError::RuntimeError(format!(
                        "non-finite numeric table key `{n}` cannot be converted to JSON"
                    )));
                }
                n.to_string()
            }
            other => {
                return Err(LuaError::RuntimeError(format!(
                    "unsupported JSON object key type `{}`",
                    other.type_name()
                )));
            }
        };
        budget.charge_bytes(key.len())?;
        map.insert(key, lua_to_json_depth(&v, depth, budget)?);
    }
    Ok(JsonValue::Object(map))
}

/// Deep-clone a Luau value so `on_reload(old_state)` receives an isolated copy that cannot
/// corrupt the live module's `state` if migration mutates nested tables and then errors.
///
/// Unlike a lossy JSON round-trip, this preserves Luau table types, integer keys, empty tables,
/// sparse arrays and shared table references without mutating the source graph. Closures cannot
/// cross the migration boundary: their upvalues can still reference live state.
pub fn deep_clone_lua_value(lua: &Lua, value: &LuaValue) -> LuaResult<LuaValue> {
    let mut visited = HashMap::new();
    let mut budget = ConversionBudget::default();
    deep_clone_inner(lua, value, 0, &mut visited, &mut budget)
}

fn deep_clone_inner(
    lua: &Lua,
    value: &LuaValue,
    depth: usize,
    visited: &mut HashMap<usize, Table>,
    budget: &mut ConversionBudget,
) -> LuaResult<LuaValue> {
    if depth > MAX_DEPTH {
        return Err(LuaError::RuntimeError(format!(
            "state snapshot nesting depth exceeds limit ({MAX_DEPTH})"
        )));
    }
    budget.charge_node()?;
    match value {
        LuaValue::Nil
        | LuaValue::Boolean(_)
        | LuaValue::Integer(_)
        | LuaValue::Number(_)
        | LuaValue::Vector(_) => Ok(value.clone()),
        LuaValue::String(s) => {
            budget.charge_bytes(s.as_bytes().len())?;
            Ok(LuaValue::String(s.clone()))
        }
        LuaValue::Table(tbl) => {
            let ptr = tbl.to_pointer() as usize;
            if let Some(existing) = visited.get(&ptr) {
                return Ok(LuaValue::Table(existing.clone()));
            }
            let copy = lua.create_table()?;
            visited.insert(ptr, copy.clone());
            for pair in tbl.clone().pairs::<LuaValue, LuaValue>() {
                let (k, v) = pair?;
                let kc = deep_clone_inner(lua, &k, depth + 1, visited, budget)?;
                let vc = deep_clone_inner(lua, &v, depth + 1, visited, budget)?;
                copy.raw_set(kc, vc)?;
            }
            Ok(LuaValue::Table(copy))
        }
        other => Err(LuaError::RuntimeError(format!(
            "cannot snapshot Luau state value of type `{}`",
            other.type_name()
        ))),
    }
}

/// Extract a finite `[f32; 3]` from either a Luau `{x, y, z}` sequence,
/// `{x = .., y = .., z = ..}` table, or native Luau `Vector`.
pub fn lua_to_vec3(value: &LuaValue) -> LuaResult<[f32; 3]> {
    let raw = match value {
        LuaValue::Vector(v) => [v.x(), v.y(), v.z()],
        LuaValue::Table(t) => {
            let (x, y, z) =
                if let (Ok(x), Ok(y), Ok(z)) = (t.get::<f64>(1), t.get::<f64>(2), t.get::<f64>(3)) {
                    (x, y, z)
                } else {
                    let x: f64 = t.get("x")?;
                    let y: f64 = t.get("y")?;
                    let z: f64 = t.get("z")?;
                    (x, y, z)
                };
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return Err(LuaError::RuntimeError(format!(
                    "Vec3 components must be finite (got [{x}, {y}, {z}])"
                )));
            }
            [x as f32, y as f32, z as f32]
        }
        other => {
            return Err(LuaError::RuntimeError(format!(
                "expected Vec3 table or vector, got `{}`",
                other.type_name()
            )));
        }
    };
    if !raw[0].is_finite() || !raw[1].is_finite() || !raw[2].is_finite() {
        return Err(LuaError::RuntimeError(format!(
            "Vec3 f32 components must be finite (got [{}, {}, {}])",
            raw[0], raw[1], raw[2]
        )));
    }
    Ok(raw)
}

/// Extract a finite `[f64; 3]` from a Luau table or vector.
pub fn lua_to_vec3_f64(value: &LuaValue) -> LuaResult<[f64; 3]> {
    let out = match value {
        LuaValue::Vector(v) => [f64::from(v.x()), f64::from(v.y()), f64::from(v.z())],
        LuaValue::Table(t) => {
            if let (Ok(x), Ok(y), Ok(z)) = (t.get::<f64>(1), t.get::<f64>(2), t.get::<f64>(3)) {
                [x, y, z]
            } else {
                let x: f64 = t.get("x")?;
                let y: f64 = t.get("y")?;
                let z: f64 = t.get("z")?;
                [x, y, z]
            }
        }
        other => {
            return Err(LuaError::RuntimeError(format!(
                "expected Vec3 table or vector, got `{}`",
                other.type_name()
            )));
        }
    };
    if !out[0].is_finite() || !out[1].is_finite() || !out[2].is_finite() {
        return Err(LuaError::RuntimeError(format!(
            "Vec3 components must be finite (got [{}, {}, {}])",
            out[0], out[1], out[2]
        )));
    }
    Ok(out)
}

/// Construct a 3-element Luau array `{x, y, z}`.
pub fn vec3_to_lua(lua: &Lua, v: [f32; 3]) -> LuaResult<Table> {
    let t = lua.create_table_with_capacity(3, 0)?;
    t.raw_set(1, f64::from(v[0]))?;
    t.raw_set(2, f64::from(v[1]))?;
    t.raw_set(3, f64::from(v[2]))?;
    Ok(t)
}

/// Construct a 3-element Luau array `{x, y, z}` from `f64`.
pub fn vec3_f64_to_lua(lua: &Lua, v: [f64; 3]) -> LuaResult<Table> {
    let t = lua.create_table_with_capacity(3, 0)?;
    t.raw_set(1, v[0])?;
    t.raw_set(2, v[1])?;
    t.raw_set(3, v[2])?;
    Ok(t)
}

/// Construct a 2-element Luau array `{x, y}`.
pub fn vec2_to_lua(lua: &Lua, v: [f32; 2]) -> LuaResult<Table> {
    let t = lua.create_table_with_capacity(2, 0)?;
    t.raw_set(1, f64::from(v[0]))?;
    t.raw_set(2, f64::from(v[1]))?;
    Ok(t)
}
