//! `hl.field`, `hl.get`, `hl.set`, `hl.rules_get` and `hl.rules_set` over the rows of
//! [`gs_hooks::gamedata`].
//!
//! A field is its name, or the number `hl.field` gave for it, which skips the lookup.

use std::ffi::c_int;

use gs_hooks::actions::{Action, Kind as Arg, Value};
use gs_hooks::gamedata::{self, Kind};
use gs_hooks::surface::EngineApi;
use luajit_sys::*;

use crate::act::{call, number, value};
use crate::vm::HostState;

/// The field named or numbered at `idx`.
///
/// SAFETY: `l` is a running state.
unsafe fn field(l: *mut lua_State, idx: c_int) -> Result<usize, String> {
    if lua_type(l, idx) == LUA_TNUMBER {
        let n = number(l, idx).unwrap_or(-1.0);
        let id = n as usize;
        return if id as f64 == n && gamedata::describe(id).is_some() {
            Ok(id)
        } else {
            Err(format!("there is no field {n}"))
        };
    }
    if lua_type(l, idx) != LUA_TSTRING {
        return Err("a field name is expected".to_string());
    }
    let name = text(l, idx);
    gamedata::find(&name).ok_or_else(|| format!("there is no field {name}"))
}

/// The string at `idx`.
///
/// SAFETY: `l` is a running state and the value at `idx` a string.
unsafe fn text(l: *mut lua_State, idx: c_int) -> String {
    let mut len = 0usize;
    // SAFETY: Lua holds the `len` bytes while the value is on the stack.
    unsafe {
        let p = lua_tolstring(l, idx, &mut len);
        gs_proto::text::decode(std::slice::from_raw_parts(p as *const u8, len)).into_owned()
    }
}

/// The entity number at 1, and the engine of the running call.
///
/// SAFETY: `host` is the state's box and `l` a running state.
unsafe fn target<'a>(
    host: *mut HostState,
    l: *mut lua_State,
) -> Result<(&'a mut dyn EngineApi, u16), String> {
    // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
    let eng = unsafe { (*host).eng }.ok_or("works only inside a hook or callback")?;
    let ent = number(l, 1)
        .filter(|n| n.fract() == 0.0 && (0.0..=f64::from(u16::MAX)).contains(n))
        .ok_or("an entity number is expected")?;
    Ok((unsafe { &mut *eng }, ent as u16))
}

/// `hl.field(name)`: the number of a field, for `hl.get` and `hl.set`.
pub(crate) unsafe extern "C-unwind" fn find(l: *mut lua_State) -> lua_Ret {
    call(l, |_, l| {
        let id = field(l, 1).map_err(|e| format!("hl.field: {e}"))?;
        lua_pushnumber(l, id as f64);
        Ok(1)
    })
}

/// `hl.get(ent, field)`: a number, a string, three numbers for a vector, or an entity
/// number (nil for none).
pub(crate) unsafe extern "C-unwind" fn get(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let (eng, ent) = target(host, l).map_err(|e| format!("hl.get: {e}"))?;
        let id = field(l, 2).map_err(|e| format!("hl.get: {e}"))?;
        let value = gamedata::get(eng, ent, id).map_err(|e| format!("hl.get: {e}"))?;
        // Entity fields use -1 for none, the game's data 0.
        let none = if id < gamedata::PLAYER_BASE { -1 } else { 0 };
        let kind = gamedata::describe(id).map(|d| d.1);
        Ok(match value {
            Value::Int(n) if n == none && kind == Some(Kind::Ent) => {
                lua_pushnil(l);
                1
            }
            value => push(l, value),
        })
    })
}

/// Pushes `value` and answers how many values that is.
///
/// SAFETY: `l` is a running state.
unsafe fn push(l: *mut lua_State, value: Value) -> c_int {
    // SAFETY: the caller's state takes the few values.
    unsafe {
        match value {
            Value::Int(n) => {
                lua_pushnumber(l, f64::from(n));
                1
            }
            Value::Num(n) => {
                lua_pushnumber(l, f64::from(n));
                1
            }
            Value::Vec3(v) => {
                for c in v {
                    lua_pushnumber(l, f64::from(c));
                }
                3
            }
            Value::Text(t) => {
                crate::life::push_text(l, &t);
                1
            }
        }
    }
}

/// The new value of a row of `kind`, from the stack at 3 on.
///
/// SAFETY: `l` is a running state.
unsafe fn new_value(
    l: *mut lua_State,
    mut at: c_int,
    name: &str,
    kind: Kind,
) -> Result<Value, String> {
    let arg = match kind {
        Kind::Num => Arg::Num,
        Kind::Int => Arg::Int,
        Kind::Vec3 => Arg::Vec3,
        Kind::Text => Arg::Text,
        Kind::Ent => Arg::AnyEnt,
    };
    // SAFETY: the caller's state.
    unsafe {
        let new = if kind == Kind::Ent && lua_type(l, at) == LUA_TNIL {
            at += 1;
            Value::Int(-1)
        } else if arg == Arg::Int && lua_type(l, at) == LUA_TBOOLEAN {
            at += 1;
            Value::Int(lua_toboolean(l, at - 1))
        } else {
            value(l, &mut at, arg).ok_or_else(|| format!("bad value for {name}"))?
        };
        if lua_gettop(l) >= at {
            return Err("too many arguments".to_string());
        }
        Ok(new)
    }
}

/// Queues the write of the game's data.
///
/// SAFETY: `host` is the state's box.
unsafe fn queue(
    host: *mut HostState,
    eng: &mut dyn EngineApi,
    write: Option<Action>,
) -> Result<(), String> {
    let Some(write) = write else {
        return Ok(());
    };
    // SAFETY: the box lives as long as the state; this borrow ends here.
    let actions = unsafe { (*host).actions.clone() };
    let actions = actions.ok_or("works only inside a hook or callback")?;
    actions.run(eng, write).map(drop)
}

/// `hl.set(ent, field, value)`; a vector is three numbers, no entity is nil, a flag takes
/// true or false too.
pub(crate) unsafe extern "C-unwind" fn set(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let (eng, ent) = target(host, l).map_err(|e| format!("hl.set: {e}"))?;
        let id = field(l, 2).map_err(|e| format!("hl.set: {e}"))?;
        let (name, kind) = gamedata::describe(id).ok_or("hl.set: there is no field")?;
        let new = new_value(l, 3, name, kind).map_err(|e| format!("hl.set: {e}"))?;
        let write = gamedata::set(eng, ent, id, new).map_err(|e| format!("hl.set: {e}"))?;
        queue(host, eng, write).map_err(|e| format!("hl.set: {e}"))?;
        Ok(0)
    })
}

/// The rules value named at 1, and the engine of the running call.
///
/// SAFETY: `host` is the state's box and `l` a running state.
unsafe fn rule<'a>(
    host: *mut HostState,
    l: *mut lua_State,
) -> Result<(&'a mut dyn EngineApi, usize), String> {
    // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
    let eng = unsafe { (*host).eng }.ok_or("works only inside a hook or callback")?;
    if lua_type(l, 1) != LUA_TSTRING {
        return Err("a name is expected".to_string());
    }
    let name = text(l, 1);
    let id = gamedata::find_rule(&name).ok_or_else(|| format!("there is no value {name}"))?;
    Ok((unsafe { &mut *eng }, id))
}

/// `hl.rules_get(name)`: a value of the game's rules; an entity is nil for none.
pub(crate) unsafe extern "C-unwind" fn rules_get(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let (eng, id) = rule(host, l).map_err(|e| format!("hl.rules_get: {e}"))?;
        let value = gamedata::rules_get(eng, id).map_err(|e| format!("hl.rules_get: {e}"))?;
        Ok(match value {
            Value::Int(0) if gamedata::RULES[id].kind == Kind::Ent => {
                lua_pushnil(l);
                1
            }
            value => push(l, value),
        })
    })
}

/// `hl.rules_set(name, value)`.
pub(crate) unsafe extern "C-unwind" fn rules_set(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let (eng, id) = rule(host, l).map_err(|e| format!("hl.rules_set: {e}"))?;
        let row = &gamedata::RULES[id];
        let new = new_value(l, 2, row.name, row.kind).map_err(|e| format!("hl.rules_set: {e}"))?;
        let write = gamedata::rules_set(eng, id, new).map_err(|e| format!("hl.rules_set: {e}"))?;
        queue(host, eng, Some(write)).map_err(|e| format!("hl.rules_set: {e}"))?;
        Ok(0)
    })
}
