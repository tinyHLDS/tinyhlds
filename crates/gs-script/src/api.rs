//! The `hl` table: registration while the chunk loads, and host calls from hooks.
//!
//! Each C function runs its body under `catch_unwind`, so no Rust panic crosses into
//! Lua. A failure becomes a Lua error only after the body has dropped its values.

use gs_proto::text::Text as _;
use std::ffi::{c_char, c_int, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

use gs_engine::log::Level;
use gs_hooks::surface::{EngineApi, MsgDest};
use luajit_sys::*;

use crate::values::{self, Kind};
use crate::vm::{HostState, Pending};

/// `hl.BLOCK` and `hl.OVERRIDE` are the addresses of these, which no script can make.
pub(crate) static BLOCK: u8 = 0;
pub(crate) static OVERRIDE: u8 = 1;

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 13] = [
    (c"model_data", model_data),
    (c"set_arg", set_arg),
    (c"on_command", on_command),
    (c"on_menu_select", on_menu_select),
    (c"on_map_start", on_map_start),
    (c"time", time),
    (c"real_time", real_time),
    (c"host_frame_time", host_frame_time),
    (c"max_clients", max_clients),
    (c"classname", classname),
    (c"origin", origin),
    (c"say", say),
    (c"log", log),
];

/// Runs `body` with the host state of the `hl` function on the stack, and with an
/// entity number in place of every handle among the arguments.
///
/// SAFETY: `l` is a running state whose upvalue 1 is the `HostState` box.
pub(crate) unsafe fn guarded(
    l: *mut lua_State,
    body: impl FnOnce(&mut HostState, *mut lua_State) -> Result<c_int, String>,
) -> lua_Ret {
    guarded_raw(l, |host, l| {
        // SAFETY: `host` is the box, and `l` the running state.
        unsafe { crate::world::deref(host, l)? };
        body(host, l)
    })
}

/// [`guarded`] for a function that looks at handles itself. A returned error is raised
/// as a Lua error once the body is gone.
///
/// SAFETY: `l` is a running state whose upvalue 1 is the `HostState` box.
pub(crate) unsafe fn guarded_raw(
    l: *mut lua_State,
    body: impl FnOnce(&mut HostState, *mut lua_State) -> Result<c_int, String>,
) -> lua_Ret {
    let host = lua_touserdata(l, lua_upvalueindex(1)) as *mut HostState;
    guarded_by(l, || body(&mut *host, l))
}

/// Runs `body`, and raises its error or panic as a Lua error once it is gone.
///
/// SAFETY: `l` is a running state.
#[inline]
pub(crate) unsafe fn guarded_by(
    l: *mut lua_State,
    body: impl FnOnce() -> Result<c_int, String>,
) -> lua_Ret {
    let mut failed = None;
    // The count leaves `catch_unwind` as it is, and not in a `Result`: that one is written in
    // small pieces and read in large ones, for which the processor waits.
    let run = || match body() {
        Ok(n) => n as isize,
        Err(m) => {
            failed = Some(m);
            -1
        }
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(n) if n >= 0 => return n as lua_Ret,
        _ => {}
    }
    let msg = failed.unwrap_or_else(|| String::from("internal error in a host call"));
    crate::life::push_text(l, &msg);
    drop(msg);
    lua_error(l) as lua_Ret
}

/// The engine of the running hook, or an error outside one.
pub(crate) fn engine(host: &mut HostState) -> Result<&mut dyn EngineApi, String> {
    match host.eng {
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        Some(p) => Ok(unsafe { &mut *p }),
        None => Err("hl host calls work only inside a hook or callback".to_string()),
    }
}

/// The entity number at `idx`.
///
/// SAFETY: `l` is a running state.
unsafe fn arg_ent(l: *mut lua_State, idx: c_int) -> Result<u16, String> {
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum);
    if isnum == 0 || !(0.0..=65535.0).contains(&n) {
        return Err("hl: an entity number is expected".to_string());
    }
    Ok(n as u16)
}

/// The string at `idx`, borrowed from the state. The borrow ends before the state
/// can be popped or raised.
///
/// SAFETY: `l` is a running state and the string stays on the stack while the slice is used.
pub(crate) unsafe fn arg_bytes<'a>(l: *mut lua_State, idx: c_int) -> Result<&'a [u8], String> {
    let mut len = 0usize;
    let p = lua_tolstring(l, idx, &mut len);
    if p.is_null() {
        return Err("hl: a string is expected".to_string());
    }
    Ok(std::slice::from_raw_parts(p as *const u8, len))
}

/// Takes the function at `idx` into the registry. Returns its reference.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn handler_ref(
    l: *mut lua_State,
    idx: c_int,
    what: &str,
) -> Result<c_int, String> {
    if !lua_isfunction(l, idx) {
        return Err(format!("hl.{what} needs a function"));
    }
    lua_pushvalue(l, idx);
    Ok(luaL_ref(l, LUA_REGISTRYINDEX))
}

pub(crate) fn loading(host: &HostState, what: &str) -> Result<(), String> {
    if host.loading {
        Ok(())
    } else {
        Err(format!("hl.{what} is allowed only while the script loads"))
    }
}

/// Every generated `hl.on_<hook>`; upvalue 2 is its index in `bind::all`.
pub(crate) unsafe extern "C-unwind" fn on_hook(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        // SAFETY: `open_sandbox` made upvalue 2 a number.
        let index = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as usize;
        let what = crate::bind::all().nth(index).map_or("on_?", |b| b.lua);
        loading(host, what)?;
        let rf = handler_ref(l, 1, what)?;
        host.pending.push(Pending::Hook(index, rf, None));
        Ok(0)
    })
}

/// `hl.set_arg(name_or_index, value)`: edits an argument of the running before handler.
/// A vector takes three numbers.
unsafe extern "C-unwind" fn set_arg(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let Some(eng) = host.eng else {
            return Err("hl.set_arg works only inside a before handler".to_string());
        };
        // SAFETY: `Runtime::hook` holds the frame while the handler runs.
        let Some(frame) = host.frame.map(|frame| &mut *frame) else {
            return Err("hl.set_arg works only inside a before handler".to_string());
        };
        let index = if lua_type(l, 1) == LUA_TNUMBER {
            let n = lua_tonumberx(l, 1, std::ptr::null_mut());
            (n.fract() == 0.0 && n >= 1.0 && n <= frame.names.len() as f64).then(|| n as usize - 1)
        } else {
            let name = arg_bytes(l, 1)?;
            frame.names.iter().position(|a| a.raw() == name)
        };
        let Some(index) = index else {
            return Err("hl.set_arg: this hook has no such argument".to_string());
        };
        let (name, kind) = (frame.names[index], frame.kinds[index]);
        if kind == Kind::Str || frame.fixed.contains(&name) {
            return Err(format!("hl.set_arg: {name} cannot be changed"));
        }
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        let value =
            values::read(l, 2, kind, &mut *eng).map_err(|e| format!("hl.set_arg: {name}: {e}"))?;
        frame.edits.push((index, value));
        Ok(0)
    })
}

unsafe extern "C-unwind" fn on_command(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "on_command")?;
        let name = gs_proto::text::decode(arg_bytes(l, 1)?).into_owned();
        let rf = handler_ref(l, 2, "on_command")?;
        host.pending.push(Pending::Command(name, rf));
        Ok(0)
    })
}

unsafe extern "C-unwind" fn on_menu_select(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "on_menu_select")?;
        let rf = handler_ref(l, 1, "on_menu_select")?;
        host.pending.push(Pending::Menu(rf));
        Ok(0)
    })
}

unsafe extern "C-unwind" fn on_map_start(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "on_map_start")?;
        if host.map_start.is_some() {
            return Err("hl.on_map_start is already registered".to_string());
        }
        host.map_start = Some(handler_ref(l, 1, "on_map_start")?);
        Ok(0)
    })
}

unsafe extern "C-unwind" fn time(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let t = engine(host)?.time();
        lua_pushnumber(l, t as f64);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn real_time(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        lua_pushnumber(l, engine(host)?.real_time());
        Ok(1)
    })
}

unsafe extern "C-unwind" fn host_frame_time(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        lua_pushnumber(l, engine(host)?.host_frame_time());
        Ok(1)
    })
}

unsafe extern "C-unwind" fn max_clients(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let n = engine(host)?.max_clients();
        lua_pushnumber(l, n as f64);
        Ok(1)
    })
}

/// `hl.model_data()`: the model file of the running model-load handler, as a string.
unsafe extern "C-unwind" fn model_data(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let Some(data) = host.model else {
            return Err("hl.model_data works only inside a model-load handler".to_string());
        };
        // SAFETY: `model` is set only for the duration of one call, which holds the borrow.
        let data = unsafe { &*data };
        lua_pushlstring(l, data.as_ptr() as *const c_char, data.len());
        Ok(1)
    })
}

unsafe extern "C-unwind" fn classname(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let e = arg_ent(l, 1)?;
        let name = engine(host)?
            .ent(e)
            .map(|v| v.classname.as_str())
            .unwrap_or("");
        crate::life::push_text(l, name);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn origin(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let e = arg_ent(l, 1)?;
        let o = engine(host)?.ent(e).map(|v| v.origin).unwrap_or([0.0; 3]);
        for c in o {
            lua_pushnumber(l, c as f64);
        }
        Ok(3)
    })
}

/// The name of the format "%s1", which every client has.
const PLAIN_TEXT: &[u8] = b"#Spec_PlayerItem";
/// The most bytes of a line: a user message takes 192, and the sender, the format, the newline
/// and the two NULs are 20 of them.
const MOST_SAY: usize = 172;

unsafe extern "C-unwind" fn say(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let e = arg_ent(l, 1)?;
        let text = arg_bytes(l, 2)?;
        // The text is a parameter of the format, so that the client reads no `%` or `#` of it.
        let text = crate::tools::cut(text, MOST_SAY);
        let mut body = [b"\0", PLAIN_TEXT, b"\0"].concat();
        body.extend_from_slice(text);
        body.extend_from_slice(b"\n\0");
        let say_text = host.say_text;
        engine(host)?.message(MsgDest::One(e), say_text, &body);
        Ok(0)
    })
}

unsafe extern "C-unwind" fn log(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let text = gs_proto::text::decode(arg_bytes(l, 1)?).into_owned();
        (host.log)(
            Level::Info,
            &format!("tinyhlds: script {}: {text}", host.name),
        );
        Ok(0)
    })
}
