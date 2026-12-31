//! `hl.cvar` and the other calls on server settings, the question about a client's
//! setting, and the commands a script runs.

use std::ffi::{c_int, CStr};
use std::sync::Arc;

use gs_hooks::surface::{CvarHandle, CvarRef, EngineApi};
use luajit_sys::*;

use crate::api::{engine, guarded, handler_ref};
use crate::cfg::{self, Doc, Val};
use crate::cmds::{arg_player, arg_text};
use crate::life::{item, managed, push, push_text, to_val};
use crate::vm::{HostState, Runtime};

/// The most cvars one plugin creates.
const MAX_CVARS: usize = 512;
/// The most questions about clients' cvars that wait: of one plugin, and for one player.
const MAX_QUERIES: usize = 64;
const MAX_PLAYER_QUERIES: usize = 4;
/// The seconds a client has to answer.
const QUERY_SECONDS: f64 = 30.0;
/// The longest command a script runs.
const MAX_LINE: usize = 500;
const FCVAR_PROTECTED: u32 = 32;

/// A cvar a plugin created.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) name: String,
    pub(crate) default: String,
    pub(crate) help: String,
}

/// A question that waits for its answer.
pub(crate) struct Query {
    id: i32,
    player: u16,
    userid: i32,
    name: String,
    handler: c_int,
    until: f64,
}

fn cvar_name(name: &str) -> Result<&str, String> {
    let fits = (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b));
    fits.then_some(name)
        .ok_or_else(|| "hl: a cvar's name is letters, digits and _".to_string())
}

/// The value at `idx` as the text of a cvar.
///
/// SAFETY: `l` is a running state.
unsafe fn value_text(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    let text = match to_val(l, idx, 1)? {
        Val::Bool(b) => u8::from(b).to_string(),
        Val::Str(s) => s,
        v @ (Val::Int(_) | Val::Num(_)) => cfg::render(&v),
        _ => return Err("hl: a cvar takes a text, a number or a boolean".to_string()),
    };
    match text.contains('\0') || text.len() > 1024 {
        true => Err("hl: the value is too long".to_string()),
        false => Ok(text),
    }
}

/// The number at `idx`, or None for nil.
///
/// SAFETY: `l` is a running state.
unsafe fn bound(l: *mut lua_State, idx: c_int) -> Result<Option<f32>, String> {
    if lua_type(l, idx) <= LUA_TNIL {
        return Ok(None);
    }
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum) as f32;
    match isnum != 0 && n.is_finite() {
        true => Ok(Some(n)),
        false => Err("hl: a bound is a number".to_string()),
    }
}

/// The handle of the cvar method that runs: upvalue 2.
///
/// SAFETY: `l` runs a closure that `cvar` made.
unsafe fn handle_of(l: *mut lua_State) -> CvarRef<'static> {
    let n = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut());
    CvarRef::Handle(CvarHandle(n as u32))
}

unsafe extern "C-unwind" fn own_get(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let at = handle_of(l);
        push_text(l, engine(host)?.cvar_get_string(at));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn own_number(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let at = handle_of(l);
        lua_pushnumber(l, f64::from(engine(host)?.cvar_get_float(at)));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn own_bool(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let at = handle_of(l);
        lua_pushboolean(l, c_int::from(engine(host)?.cvar_get_float(at) != 0.0));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn own_set(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let at = handle_of(l);
        let value = value_text(l, 2)?;
        engine(host)?.cvar_set_string(at, &value);
        Ok(0)
    })
}

/// `hl.cvar{ name=, default=, min=, max=, help=, protected= }`.
unsafe extern "C-unwind" fn cvar(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let data = managed(host, "cvar")?;
        let (plugin, addon) = (data.name, Arc::clone(&data.addon));
        if lua_type(l, 1) != LUA_TTABLE {
            return Err("hl.cvar needs a table".to_string());
        }
        lua_getfield(l, 1, c"name".as_ptr());
        let name = arg_text(l, -1)?;
        cvar_name(&name)?;
        lua_getfield(l, 1, c"default".as_ptr());
        let default = value_text(l, -1)?;
        lua_getfield(l, 1, c"help".as_ptr());
        let help = match lua_type(l, -1) {
            LUA_TSTRING => arg_text(l, -1)?
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect(),
            _ => String::new(),
        };
        lua_getfield(l, 1, c"protected".as_ptr());
        let protected = lua_toboolean(l, -1) != 0;
        lua_getfield(l, 1, c"min".as_ptr());
        let min = bound(l, -1)?;
        lua_getfield(l, 1, c"max".as_ptr());
        let max = bound(l, -1)?;
        if min.zip(max).is_some_and(|(a, b)| a > b) {
            return Err(format!("hl.cvar: the min of {name} is above its max"));
        }
        let known = host.cvars.iter().any(|c| c.name == name);
        if !known && host.cvars.len() >= MAX_CVARS {
            return Err("hl.cvar: too many cvars".to_string());
        }
        let flags = if protected { FCVAR_PROTECTED } else { 0 };
        let eng = engine(host)?;
        let handle = eng.cvar_register(&name, &default, flags);
        if handle.0 == u32::MAX {
            return Err(format!("hl.cvar: {name} is a command"));
        }
        let at = CvarRef::Handle(handle);
        if protected {
            let flags = eng.cvar_flags(at).unwrap_or(0);
            eng.cvar_set_flags(at, flags | FCVAR_PROTECTED);
        }
        if min.is_some() || max.is_some() {
            eng.cvar_set_bounds(at, min, max);
        }
        if !known {
            let record = Record {
                name: name.clone(),
                default,
                help,
            };
            if !host.loading {
                addon.add_cvar(plugin, record.clone());
            }
            host.cvars.push(record);
        }
        // `fast.lua` reads the number of the new cvar here.
        host.fast.n[0] = f64::from(handle.0);
        lua_createtable(l, 0, 5);
        push_text(l, &name);
        lua_setfield(l, -2, c"name".as_ptr());
        let methods: [(&CStr, lua_CFunction); 4] = [
            (c"get", own_get),
            (c"number", own_number),
            (c"bool", own_bool),
            (c"set", own_set),
        ];
        let host = host as *mut HostState as *mut std::ffi::c_void;
        for (key, f) in methods {
            lua_pushlightuserdata(l, host);
            lua_pushnumber(l, f64::from(handle.0));
            lua_pushcclosure(l, f, 2);
            lua_setfield(l, -2, key.as_ptr());
        }
        Ok(1)
    })
}

/// Runs `body` with the engine and the name at argument 1.
unsafe fn named(
    l: *mut lua_State,
    body: impl FnOnce(&mut dyn EngineApi, CvarRef<'_>, *mut lua_State) -> Result<c_int, String>,
) -> lua_Ret {
    guarded(l, |host, l| {
        let name = arg_text(l, 1)?;
        body(engine(host)?, CvarRef::Name(&name), l)
    })
}

unsafe extern "C-unwind" fn get_cvar(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        match eng.cvar_flags(at) {
            Some(_) => push_text(l, eng.cvar_get_string(at)),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

unsafe extern "C-unwind" fn cvar_number(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        lua_pushnumber(l, f64::from(eng.cvar_get_float(at)));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn cvar_bool(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        lua_pushboolean(l, c_int::from(eng.cvar_get_float(at) != 0.0));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn set_cvar(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        let value = value_text(l, 2)?;
        let there = eng.cvar_flags(at).is_some();
        if there {
            eng.cvar_set_string(at, &value);
        }
        lua_pushboolean(l, c_int::from(there));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn cvar_exists(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        lua_pushboolean(l, c_int::from(eng.cvar_flags(at).is_some()));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn cvar_flags(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        match eng.cvar_flags(at) {
            Some(flags) => lua_pushnumber(l, f64::from(flags)),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

unsafe extern "C-unwind" fn set_cvar_flags(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        let flags = lua_tonumberx(l, 2, std::ptr::null_mut());
        eng.cvar_set_flags(at, flags as u32);
        Ok(0)
    })
}

unsafe extern "C-unwind" fn cvar_bounds(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        let (min, max) = eng.cvar_bounds(at);
        for bound in [min, max] {
            match bound {
                Some(n) => lua_pushnumber(l, f64::from(n)),
                None => lua_pushnil(l),
            }
        }
        Ok(2)
    })
}

unsafe extern "C-unwind" fn set_cvar_bounds(l: *mut lua_State) -> lua_Ret {
    named(l, |eng, at, l| {
        let (min, max) = (bound(l, 2)?, bound(l, 3)?);
        if min.zip(max).is_some_and(|(a, b)| a > b) {
            return Err("hl.set_cvar_bounds: the min is above the max".to_string());
        }
        eng.cvar_set_bounds(at, min, max);
        Ok(0)
    })
}

/// The values and limits of the cvars of `records`, for scripts and `th cvars`.
pub(crate) fn describe(eng: &dyn EngineApi, records: &[(&'static str, Record)]) -> Vec<Val> {
    records
        .iter()
        .map(|(plugin, r)| {
            let at = CvarRef::Name(&r.name);
            let (min, max) = eng.cvar_bounds(at);
            let mut doc = Doc::from([
                item("name", Val::Str(r.name.clone())),
                item("value", Val::Str(eng.cvar_get_string(at).to_string())),
                item("default", Val::Str(r.default.clone())),
                item("help", Val::Str(r.help.clone())),
                item("plugin", Val::Str(plugin.to_string())),
            ]);
            let bounds = [("min", min), ("max", max)];
            doc.extend(
                bounds
                    .into_iter()
                    .filter_map(|(key, b)| Some(item(key, Val::Num(f64::from(b?))))),
            );
            Val::Table(doc)
        })
        .collect()
}

/// One line of `th cvars`.
pub(crate) fn line(eng: &dyn EngineApi, record: &Record) -> String {
    let at = CvarRef::Name(&record.name);
    let (min, max) = eng.cvar_bounds(at);
    let value = match eng.cvar_flags(at) {
        Some(flags) if flags & FCVAR_PROTECTED != 0 => "***",
        _ => eng.cvar_get_string(at),
    };
    let mut out = format!(
        "{} = \"{value}\" (default \"{}\"",
        record.name, record.default
    );
    for (word, bound) in [("min", min), ("max", max)] {
        if let Some(bound) = bound {
            out.push_str(&format!(", {word} {bound}"));
        }
    }
    out.push(')');
    if !record.help.is_empty() {
        out.push_str("  - ");
        out.push_str(&record.help);
    }
    out
}

/// `hl.cvars([plugin])`: the cvars that plugins created.
unsafe extern "C-unwind" fn cvars(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let data = managed(host, "cvars")?;
        let (own, addon) = (data.name, Arc::clone(&data.addon));
        let wanted = match lua_type(l, 1) {
            t if t <= LUA_TNIL => None,
            _ => Some(arg_text(l, 1)?),
        };
        let mut records = addon.cvars();
        if host.loading {
            records.retain(|(p, _)| *p != own);
            records.extend(host.cvars.iter().map(|r| (own, r.clone())));
        }
        records.retain(|(p, _)| wanted.as_deref().is_none_or(|w| w == *p));
        push(l, &Val::List(describe(engine(host)?, &records)));
        Ok(1)
    })
}

/// `hl.query_cvar(player, name, fn)`: false when the player cannot be asked.
unsafe extern "C-unwind" fn query_cvar(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = arg_player(l, 1)?;
        let name = arg_text(l, 2)?;
        cvar_name(&name)?;
        if !lua_isfunction(l, 3) {
            return Err("hl.query_cvar needs a function".to_string());
        }
        let open = host.queries.iter().filter(|q| q.player == player).count();
        if open >= MAX_PLAYER_QUERIES || host.queries.len() >= MAX_QUERIES {
            lua_pushboolean(l, 0);
            return Ok(1);
        }
        let eng = engine(host)?;
        let userid = eng.player_userid(player);
        let until = eng.real_time() + QUERY_SECONDS;
        let Some(id) = eng.query_cvar(player, &name) else {
            lua_pushboolean(l, 0);
            return Ok(1);
        };
        let handler = handler_ref(l, 3, "query_cvar")?;
        host.queries.push(Query {
            id,
            player,
            userid,
            name,
            handler,
            until,
        });
        lua_pushboolean(l, 1);
        Ok(1)
    })
}

impl Runtime {
    /// Gives the answers to their handlers, and nil to those whose player left or took
    /// too long.
    pub(crate) fn answers(&self, eng: &mut dyn EngineApi, answers: &[(i32, String)]) {
        let now = eng.real_time();
        let mut done = Vec::new();
        self.host().queries.retain(|q| {
            let value = answers
                .iter()
                .find(|(id, _)| *id == q.id)
                .map(|(_, v)| v.clone());
            let gone = eng.player_userid(q.player) != q.userid || now > q.until;
            let over = value.is_some() || gone;
            if over {
                done.push((q.handler, q.player, q.name.clone(), value));
            }
            !over
        });
        for (handler, player, name, value) in done {
            self.run_answer(eng, handler, player, &name, value.as_deref());
        }
    }
}

/// A command of the words at `from` onward, each in quotes. The id of an account goes to the
/// commands of the id bans without them: the tokenizer splits it at its colons, and `banid`
/// and `removeid` read it from those parts only. Its form is checked first, so no other text
/// gets out of its quotes.
///
/// SAFETY: `l` is a running state.
unsafe fn command_line(l: *mut lua_State, from: c_int) -> Result<String, String> {
    let name = arg_text(l, from)?;
    let fits = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+-.".contains(&b));
    if !fits {
        return Err(format!("hl: {name:?} is no command's name"));
    }
    let of_ids = name.eq_ignore_ascii_case("banid") || name.eq_ignore_ascii_case("removeid");
    let mut out = name;
    for idx in from + 1..=lua_gettop(l) {
        let word = value_text(l, idx)?;
        if word.chars().any(|c| c.is_control() || c == ';' || c == '"') {
            return Err("hl: an argument takes no control character, ; or quote".to_string());
        }
        if of_ids && crate::rights::trusted_id(&word) {
            out.push(' ');
            out.push_str(&word);
        } else {
            out.push_str(" \"");
            out.push_str(&word);
            out.push('"');
        }
    }
    match out.len() > MAX_LINE {
        true => Err("hl: the command is too long".to_string()),
        false => Ok(out),
    }
}

/// `hl.server_command(name, ...)`.
unsafe extern "C-unwind" fn server_command(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let text = command_line(l, 1)? + "\n";
        engine(host)?.server_command(&text);
        Ok(0)
    })
}

/// `hl.server_exec()`.
unsafe extern "C-unwind" fn server_exec(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, _| {
        engine(host)?.server_execute();
        Ok(0)
    })
}

/// `hl.client_command(player, name, ...)`: the player's game runs it.
unsafe extern "C-unwind" fn client_command(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = arg_player(l, 1)?;
        let text = command_line(l, 2)? + "\n";
        let eng = engine(host)?;
        if player != 0 && eng.player_userid(player) > 0 {
            eng.stuff_cmd(player, &text);
        }
        Ok(0)
    })
}

/// `hl.fake_command(player, name, ...)`: as if the player had typed it.
unsafe extern "C-unwind" fn fake_command(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = arg_player(l, 1)?;
        let text = command_line(l, 2)?;
        let queued = player != 0 && engine(host)?.fake_command(player, &text);
        lua_pushboolean(l, c_int::from(queued));
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 16] = [
    (c"cvar", cvar),
    (c"get_cvar", get_cvar),
    (c"cvar_number", cvar_number),
    (c"cvar_bool", cvar_bool),
    (c"set_cvar", set_cvar),
    (c"cvar_exists", cvar_exists),
    (c"cvar_flags", cvar_flags),
    (c"set_cvar_flags", set_cvar_flags),
    (c"cvar_bounds", cvar_bounds),
    (c"set_cvar_bounds", set_cvar_bounds),
    (c"cvars", cvars),
    (c"query_cvar", query_cvar),
    (c"server_command", server_command),
    (c"server_exec", server_exec),
    (c"client_command", client_command),
    (c"fake_command", fake_command),
];
