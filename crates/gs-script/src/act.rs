//! `hl.<action>` for every action of [`gs_hooks::actions`], and `hl.timer` and
//! `hl.cancel_timer`.
//!
//! These hold no borrow of the host state while the engine runs: an action can run a
//! hook of the same script.

use std::ffi::c_int;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

use gs_hooks::actions::{Kind, Reply, Value, ACTIONS};
use luajit_sys::*;

use crate::vm::HostState;

/// Runs `body` and raises its error as a Lua error, after the body dropped its values.
///
/// Nothing in `body` may run script code through the Lua API (a metamethod of
/// `lua_getfield` or `lua_gettable`, `lua_call`): a Lua error would cross `catch_unwind`,
/// which ends the server, and the code could reach the same object twice. Read tables raw.
///
/// SAFETY: `l` is a running state whose upvalue 1 is the `HostState` box.
pub(crate) unsafe fn call(
    l: *mut lua_State,
    body: impl FnOnce(*mut HostState, *mut lua_State) -> Result<c_int, String>,
) -> lua_Ret {
    let host = lua_touserdata(l, lua_upvalueindex(1)) as *mut HostState;
    let run = || {
        // SAFETY: `host` is the box, and `l` the running state.
        unsafe { crate::world::deref(host, l)? };
        body(host, l)
    };
    let msg: String = match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(n)) => return n as lua_Ret,
        Ok(Err(m)) => m,
        Err(_) => String::from("internal error in a host call"),
    };
    crate::life::push_text(l, &msg);
    drop(msg);
    lua_error(l) as lua_Ret
}

/// The number at `idx`, when it is one.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn number(l: *mut lua_State, idx: c_int) -> Option<f64> {
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum);
    (isnum != 0).then_some(n)
}

/// The argument of kind `kind` at `*at`, which moves past what it used. A vector is
/// three numbers.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn value(l: *mut lua_State, at: &mut c_int, kind: Kind) -> Option<Value> {
    let idx = *at;
    *at += 1;
    match kind {
        Kind::Text => {
            if lua_type(l, idx) != LUA_TSTRING && lua_type(l, idx) != LUA_TNUMBER {
                return None;
            }
            let mut len = 0usize;
            let p = lua_tolstring(l, idx, &mut len);
            let bytes = std::slice::from_raw_parts(p as *const u8, len);
            Some(Value::Text(gs_proto::text::decode(bytes).into_owned()))
        }
        Kind::Bool if lua_type(l, idx) == LUA_TBOOLEAN => {
            Some(Value::Int(c_int::from(lua_toboolean(l, idx) != 0)))
        }
        Kind::Vec3 => {
            *at += 2;
            let mut v = [0.0; 3];
            for (i, c) in v.iter_mut().enumerate() {
                *c = number(l, idx + i as c_int)? as f32;
            }
            Some(Value::Vec3(v))
        }
        Kind::Num => Some(Value::Num(number(l, idx)? as f32)),
        _ => {
            let n = number(l, idx)?;
            let whole = n.fract() == 0.0 && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX);
            whole.then_some(Value::Int(n as i32))
        }
    }
}

/// Every `hl.<action>`; upvalue 2 is its index in `ACTIONS`.
pub(crate) unsafe extern "C-unwind" fn action(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        // SAFETY: `open_sandbox` made upvalue 2 a number.
        let index = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as usize;
        let (name, params) = ACTIONS[index];
        let mut at = 1;
        let mut values = Vec::with_capacity(params.len());
        for (arg, kind) in params {
            let v = value(l, &mut at, *kind).ok_or_else(|| format!("{name}: bad {arg}"))?;
            values.push(v);
        }
        if lua_gettop(l) >= at {
            return Err(format!("{name}: too many arguments"));
        }
        // SAFETY: the box lives as long as the state; this borrow ends here.
        let (eng, actions) = unsafe { ((*host).eng, (*host).actions.clone()) };
        let (Some(eng), Some(actions)) = (eng, actions) else {
            return Err(format!("{name}: works only inside a hook or callback"));
        };
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        let reply = actions.run_named(unsafe { &mut *eng }, name, values)?;
        Ok(match reply {
            Reply::None => 0,
            Reply::Int(n) => {
                lua_pushnumber(l, f64::from(n));
                1
            }
            Reply::Text(t) => {
                crate::life::push_text(l, &t);
                1
            }
        })
    })
}

/// `hl.timer(delay, handler, repeat)`: returns the timer's id.
pub(crate) unsafe extern "C-unwind" fn timer(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let delay = number(l, 1).ok_or("hl.timer: a delay in seconds is expected")?;
        if !lua_isfunction(l, 2) {
            return Err("hl.timer needs a function".to_string());
        }
        let repeat = lua_toboolean(l, 3) != 0;
        // SAFETY: the box lives as long as the state; no engine call runs while borrowed.
        let host = unsafe { &mut *host };
        let (Some(actions), rt) = (host.actions.clone(), host.runtime.clone()) else {
            return Err("hl.timer: this server has no timers".to_string());
        };
        lua_pushvalue(l, 2);
        let rf = luaL_ref(l, LUA_REGISTRYINDEX);
        let id = Arc::new(AtomicU32::new(0));
        let own = Arc::clone(&id);
        let made = actions.timer(
            delay as f32,
            repeat,
            Box::new(move |eng, _| {
                if let Some(rt) = rt.upgrade() {
                    rt.fire(eng, rf, "timer");
                    if !repeat {
                        rt.drop_timer(own.load(Relaxed));
                    }
                }
            }),
        );
        match made {
            Ok(made) => {
                id.store(made, Relaxed);
                let id = made;
                host.timers.insert(id, rf);
                lua_pushnumber(l, f64::from(id));
                Ok(1)
            }
            Err(e) => {
                luaL_unref(l, LUA_REGISTRYINDEX, rf);
                Err(format!("hl.{e}"))
            }
        }
    })
}

/// `hl.cancel_timer(id)`: true when the script had that timer.
pub(crate) unsafe extern "C-unwind" fn cancel_timer(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let id = number(l, 1).ok_or("hl.cancel_timer: a timer id is expected")? as u32;
        // SAFETY: the box lives as long as the state; no engine call runs while borrowed.
        let host = unsafe { &mut *host };
        let rf = host.timers.remove(&id);
        if let Some(rf) = rf {
            if let Some(actions) = &host.actions {
                actions.cancel_timer(id);
            }
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
        }
        lua_pushboolean(l, c_int::from(rf.is_some()));
        Ok(1)
    })
}

/// `hl.add_cvar_listener(name, fn)`: `fn(name, old, new)` after each change of the cvar.
/// Returns the listener's id.
pub(crate) unsafe extern "C-unwind" fn add_cvar_listener(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let mut at = 1;
        let Some(Value::Text(name)) = value(l, &mut at, Kind::Text) else {
            return Err("hl.add_cvar_listener: a cvar name is expected".to_string());
        };
        if !lua_isfunction(l, 2) {
            return Err("hl.add_cvar_listener needs a function".to_string());
        }
        // SAFETY: the box lives as long as the state; no engine call runs while borrowed.
        let host = unsafe { &mut *host };
        let (Some(actions), rt) = (host.actions.clone(), host.runtime.clone()) else {
            return Err("hl.add_cvar_listener: this server has no listeners".to_string());
        };
        lua_pushvalue(l, 2);
        let rf = luaL_ref(l, LUA_REGISTRYINDEX);
        let made = actions.add_cvar_listener(
            &name,
            Box::new(move |eng, _, change| {
                if let Some(rt) = rt.upgrade() {
                    rt.cvar_changed(eng, rf, change);
                }
            }),
        );
        match made {
            Ok(id) => {
                host.listeners.insert(id, rf);
                lua_pushnumber(l, f64::from(id));
                Ok(1)
            }
            Err(e) => {
                luaL_unref(l, LUA_REGISTRYINDEX, rf);
                Err(format!("hl.{e}"))
            }
        }
    })
}

/// `hl.remove_cvar_listener(id)`: true when the script had that listener.
pub(crate) unsafe extern "C-unwind" fn remove_cvar_listener(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let id = number(l, 1).ok_or("hl.remove_cvar_listener: a listener id is expected")? as u32;
        // SAFETY: the box lives as long as the state; no engine call runs while borrowed.
        let host = unsafe { &mut *host };
        let rf = host.listeners.remove(&id);
        if let Some(rf) = rf {
            if let Some(actions) = &host.actions {
                actions.remove_cvar_listener(id);
            }
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
        }
        lua_pushboolean(l, c_int::from(rf.is_some()));
        Ok(1)
    })
}

/// The runtime a script's timers call back into.
pub(crate) type Weak = std::sync::Weak<crate::vm::Runtime>;

/// Gives `rt` what the functions of this module need.
pub(crate) fn connect(rt: &Arc<crate::vm::Runtime>, actions: gs_mod::Actions) {
    rt.connect(actions, Arc::downgrade(rt));
}
