//! JSON to and from Lua values. An empty list and an empty object stay different:
//! the lists this module makes, and those of `hl.json.array`, are marked in a weak table.

use std::ffi::{c_char, c_int, c_void};

use luajit_sys::*;
use serde_json::{Map, Number, Value};

use crate::api::arg_bytes;

/// The nesting a value may have, so a table that holds itself ends with an error.
const MAX_DEPTH: usize = 100;
/// The largest text read or written.
pub(crate) const MAX_TEXT: usize = 4 << 20;
const MARKS: &std::ffi::CStr = c"gs_json_arrays";

/// Its address is `hl.json.null`.
pub(crate) static NULL: u8 = 0;

/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push_null(l: *mut lua_State) {
    lua_pushlightuserdata(l, &NULL as *const u8 as *mut c_void);
}

/// SAFETY: `l` is a running state and `idx` a value of it.
pub(crate) unsafe fn is_null(l: *mut lua_State, idx: c_int) -> bool {
    lua_type(l, idx) == LUA_TLIGHTUSERDATA
        && std::ptr::eq(lua_touserdata(l, idx) as *const u8, &NULL)
}

/// Makes the table of marked lists.
///
/// SAFETY: `l` is an open state.
pub(crate) unsafe fn open(l: *mut lua_State) {
    lua_createtable(l, 0, 0);
    lua_createtable(l, 0, 1);
    lua_pushlstring(l, c"k".as_ptr(), 1);
    lua_setfield(l, -2, c"__mode".as_ptr());
    lua_setmetatable(l, -2);
    lua_setfield(l, LUA_REGISTRYINDEX, MARKS.as_ptr());
}

/// Marks the table at the top of the stack as a list.
///
/// SAFETY: `l` is a running state with a table on top.
pub(crate) unsafe fn mark(l: *mut lua_State) {
    lua_getfield(l, LUA_REGISTRYINDEX, MARKS.as_ptr());
    lua_pushvalue(l, -2);
    lua_pushboolean(l, 1);
    lua_rawset(l, -3);
    lua_pop(l, 1);
}

unsafe fn marked(l: *mut lua_State, idx: c_int) -> bool {
    lua_getfield(l, LUA_REGISTRYINDEX, MARKS.as_ptr());
    lua_pushvalue(l, idx);
    lua_rawget(l, -2);
    let yes = lua_toboolean(l, -1) != 0;
    lua_pop(l, 2);
    yes
}

pub(crate) fn parse(text: &[u8]) -> Result<Value, String> {
    if text.len() > MAX_TEXT {
        return Err(format!("the text is larger than {} MiB", MAX_TEXT >> 20));
    }
    // The parser has its own depth limit of 128, and says line and column.
    let value: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    if depth(&value) > MAX_DEPTH {
        return Err(format!("nested deeper than {MAX_DEPTH}"));
    }
    Ok(value)
}

fn depth(v: &Value) -> usize {
    match v {
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        Value::Object(o) => 1 + o.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push(l: *mut lua_State, value: &Value) {
    lua_checkstack(l, 8);
    match value {
        Value::Null => push_null(l),
        Value::Bool(b) => lua_pushboolean(l, c_int::from(*b)),
        Value::Number(n) => lua_pushnumber(l, n.as_f64().unwrap_or(0.0)),
        Value::String(s) => lua_pushlstring(l, s.as_ptr() as *const c_char, s.len()),
        Value::Array(list) => {
            lua_createtable(l, list.len() as c_int, 0);
            mark(l);
            for (i, v) in list.iter().enumerate() {
                push(l, v);
                lua_rawseti(l, -2, i as c_int + 1);
            }
        }
        Value::Object(map) => {
            lua_createtable(l, 0, map.len() as c_int);
            for (k, v) in map {
                lua_pushlstring(l, k.as_ptr() as *const c_char, k.len());
                push(l, v);
                lua_rawset(l, -3);
            }
        }
    }
}

/// The value at `idx` as JSON. The error names the place, such as `$.a[2]`.
///
/// SAFETY: `l` is a running state and `idx` a value of it.
pub(crate) unsafe fn read(l: *mut lua_State, idx: c_int) -> Result<Value, String> {
    let mut budget = MAX_TEXT;
    let idx = if idx < 0 {
        lua_gettop(l) + idx + 1
    } else {
        idx
    };
    let mut at = String::from("$");
    let top = lua_gettop(l);
    let out = walk(l, idx, 0, &mut budget, &mut at);
    lua_settop(l, top);
    out.map_err(|e| format!("{e} at {at}"))
}

fn spend(budget: &mut usize, n: usize) -> Result<(), String> {
    *budget = budget.checked_sub(n).ok_or("the value is too large")?;
    Ok(())
}

unsafe fn string(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    String::from_utf8(arg_bytes(l, idx)?.to_vec()).map_err(|_| "a string is not UTF-8".to_string())
}

unsafe fn walk(
    l: *mut lua_State,
    idx: c_int,
    depth: usize,
    budget: &mut usize,
    at: &mut String,
) -> Result<Value, String> {
    spend(budget, 4)?;
    Ok(match lua_type(l, idx) {
        t if t <= LUA_TNIL => Value::Null,
        LUA_TBOOLEAN => Value::Bool(lua_toboolean(l, idx) != 0),
        LUA_TNUMBER => {
            let n = lua_tonumberx(l, idx, std::ptr::null_mut());
            if n.fract() == 0.0 && n.abs() < 9.0e15 {
                Value::Number(Number::from(n as i64))
            } else {
                Value::Number(Number::from_f64(n).ok_or("a number is not finite")?)
            }
        }
        LUA_TSTRING => {
            let s = string(l, idx)?;
            spend(budget, s.len())?;
            Value::String(s)
        }
        LUA_TLIGHTUSERDATA if is_null(l, idx) => Value::Null,
        LUA_TTABLE => {
            if depth >= MAX_DEPTH || lua_checkstack(l, 8) == 0 {
                return Err(format!("nested deeper than {MAX_DEPTH}"));
            }
            let (mut keys, mut most, mut named) = (0usize, 0usize, false);
            lua_pushnil(l);
            while lua_next(l, idx) != 0 {
                lua_pop(l, 1);
                spend(budget, 1)?;
                match lua_type(l, -1) {
                    LUA_TSTRING => named = true,
                    LUA_TNUMBER => {
                        let n = lua_tonumberx(l, -1, std::ptr::null_mut());
                        if n.fract() != 0.0 || !(1.0..=MAX_TEXT as f64).contains(&n) {
                            return Err("a number key is not a list place".to_string());
                        }
                        keys += 1;
                        most = most.max(n as usize);
                    }
                    _ => return Err("a key is not a string or a number".to_string()),
                }
            }
            if named && keys > 0 {
                return Err("a table has both names and list places".to_string());
            }
            if keys > 0 && keys != most {
                return Err("a list has holes; use hl.json.null".to_string());
            }
            if keys > 0 || (!named && marked(l, idx)) {
                let mut list = Vec::with_capacity(keys);
                for i in 1..=keys {
                    lua_rawgeti(l, idx, i as c_int);
                    let len = at.len();
                    at.push_str(&format!("[{i}]"));
                    let top = lua_gettop(l);
                    list.push(walk(l, top, depth + 1, budget, at)?);
                    at.truncate(len);
                    lua_pop(l, 1);
                }
                Value::Array(list)
            } else {
                let mut map = Map::new();
                lua_pushnil(l);
                while lua_next(l, idx) != 0 {
                    let top = lua_gettop(l);
                    let key = string(l, top - 1)?;
                    spend(budget, key.len())?;
                    let len = at.len();
                    at.push('.');
                    at.extend(key.chars().take(32));
                    map.insert(key, walk(l, top, depth + 1, budget, at)?);
                    at.truncate(len);
                    lua_pop(l, 1);
                }
                Value::Object(map)
            }
        }
        _ => return Err("a function or other value has no JSON form".to_string()),
    })
}
