//! The Lua side of what is kept and fetched: `hl.json`, `hl.file`, `hl.store` and
//! `hl.database`. The names are made by `saving.lua` over the functions here.

use gs_proto::text::Text as _;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;

use luajit_sys::*;

use crate::api::{arg_bytes, guarded_raw};
use crate::db::{self, Answered, Cell, Param, Request, Set};
use crate::files::{self, Handle, Mode, Op, Out, Target};
use crate::json;
use crate::life::managed;
use crate::manager::PluginData;
use crate::store::{self, Entry};
use crate::vm::HostState;

/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push_bytes(l: *mut lua_State, bytes: &[u8]) {
    lua_pushlstring(l, bytes.as_ptr() as *const c_char, bytes.len());
}

/// Pushes nil and `message`: how these functions say that they failed.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn failed(l: *mut lua_State, message: &str) -> c_int {
    lua_pushnil(l);
    push_bytes(l, &message.raw());
    2
}

unsafe extern "C-unwind" fn json_decode(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        Ok(match json::parse(arg_bytes(l, 1)?) {
            Ok(value) => {
                json::push(l, &value);
                1
            }
            Err(e) => failed(l, &e),
        })
    })
}

unsafe extern "C-unwind" fn json_valid(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        let parsed = json::parse(arg_bytes(l, 1)?);
        lua_pushboolean(l, c_int::from(parsed.is_ok()));
        Ok(match parsed {
            Ok(_) => 1,
            Err(e) => {
                push_bytes(l, &e.raw());
                2
            }
        })
    })
}

unsafe extern "C-unwind" fn json_encode(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        let pretty = lua_toboolean(l, 2) != 0;
        let value = match json::read(l, 1) {
            Ok(value) => value,
            Err(e) => return Ok(failed(l, &e)),
        };
        let text = if pretty {
            serde_json::to_string_pretty(&value)
        } else {
            serde_json::to_string(&value)
        }
        .map_err(|e| e.to_string())?;
        if text.len() > json::MAX_TEXT {
            return Ok(failed(l, "the value is too large"));
        }
        push_bytes(l, &text.raw());
        Ok(1)
    })
}

unsafe extern "C-unwind" fn json_array(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        if lua_type(l, 1) == LUA_TTABLE {
            lua_settop(l, 1);
        } else {
            lua_createtable(l, 0, 0);
        }
        json::mark(l);
        Ok(1)
    })
}

/// The argument at `idx` as text.
unsafe fn word(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    Ok(gs_proto::text::decode(arg_bytes(l, idx)?).into_owned())
}

unsafe fn whole(l: *mut lua_State, idx: c_int) -> Result<i64, String> {
    let mut ok = 0;
    let n = lua_tonumberx(l, idx, &mut ok);
    if ok == 0 || !n.is_finite() {
        return Err("hl: a number is expected".to_string());
    }
    Ok(n as i64)
}

/// What may wait for the disk: the load of the script and the events of a map start and
/// end. In a hook, a command, a timer or a callback it may not.
fn loading(host: &HostState, what: &str) -> Result<(), String> {
    match host.long {
        Some(_) => Ok(()),
        None => Err(format!(
            "{what} waits for the disk: while the game runs, give a callback"
        )),
    }
}

fn roots(data: &PluginData) -> files::Roots {
    let root = data.addon.root();
    files::Roots {
        data: root.join("data").join(data.name),
        scripting: data.dir.clone(),
        configs: root.join("configs"),
    }
}

unsafe fn push_out(l: *mut lua_State, out: Result<Out, String>) -> c_int {
    match out {
        Ok(Out::Done) => lua_pushboolean(l, 1),
        Ok(Out::Bytes(b)) => push_bytes(l, &b),
        Ok(Out::Number(n)) => lua_pushnumber(l, n),
        Ok(Out::Kind(Some(kind))) => push_bytes(l, &kind.raw()),
        Ok(Out::Kind(None)) => lua_pushboolean(l, 0),
        Ok(Out::Names(names)) => {
            lua_createtable(l, names.len() as c_int, 0);
            for (i, name) in names.iter().enumerate() {
                push_bytes(l, &name.raw());
                lua_rawseti(l, -2, i as c_int + 1);
            }
        }
        Err(e) => return failed(l, &e),
    }
    1
}

/// `file(op, path, second, done)`.
pub(crate) unsafe extern "C-unwind" fn file(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 4);
        let op = word(l, 1)?;
        let what = format!("hl.file.{op}");
        let data = managed(host, "file")?;
        let (addon, name, roots) = (Arc::clone(&data.addon), data.name, roots(data));
        let target = match Target::new(&roots, arg_bytes(l, 2)?) {
            Ok(target) => target,
            Err(e) => return Ok(failed(l, &e)),
        };
        let bytes = |l| arg_bytes(l, 3).map(<[u8]>::to_vec);
        let op = match op.as_str() {
            "read" => Op::Read,
            "write" => Op::Write(bytes(l)?),
            "append" => Op::Append(bytes(l)?),
            "delete" => Op::Delete,
            "rename" => match Target::new(&roots, arg_bytes(l, 3)?) {
                Ok(to) => Op::Rename(to),
                Err(e) => return Ok(failed(l, &e)),
            },
            "mkdir" => Op::Mkdir,
            "rmdir" => Op::Rmdir,
            "list" => Op::List,
            "exists" => Op::Exists,
            "size" => Op::Size,
            "time" => Op::Time,
            other => match crate::tools::Hash::named(&other.raw()) {
                Some(kind) => Op::Hash(kind),
                None => return Err("there is no such file operation".to_string()),
            },
        };
        let done = lua_isfunction(l, 4);
        let changes = op.changes();
        // A change goes after those already queued, so their order stays.
        let behind = changes && host.file_changes.load(SeqCst) > 0;
        if !done && !behind && host.long.is_some() {
            return Ok(push_out(l, files::run(&target, op, false)));
        }
        if !done && !changes {
            loading(host, &what)?;
        }
        let mut callback = None;
        let promise = if done {
            lua_pushvalue(l, 4);
            let rf = luaL_ref(l, LUA_REGISTRYINDEX);
            let asked = format!("{name}: {what} {}", target.shown);
            match addon.hub.promise(host.serial, rf, asked, &host.waiting) {
                Ok(p) => {
                    callback = Some(rf);
                    Some(p)
                }
                Err(e) => {
                    luaL_unref(l, LUA_REGISTRYINDEX, rf);
                    return Ok(failed(l, &e));
                }
            }
        } else {
            None
        };
        let queued = Arc::clone(&host.file_changes);
        if changes {
            if queued.load(SeqCst) >= crate::hub::MAX_WAITING {
                return Ok(failed(l, "too many changes to files wait"));
            }
            queued.fetch_add(1, SeqCst);
        }
        let log = Arc::clone(&addon);
        let sent = addon.hub.file_job(move || {
            let out = files::run(&target, op, true);
            if changes {
                queued.fetch_sub(1, SeqCst);
            }
            match promise {
                Some(promise) => promise.send(Box::new(move |l| {
                    // SAFETY: the sim thread calls this with the asking state.
                    unsafe { push_out(l, out) }
                })),
                None => {
                    if let Err(e) = out {
                        log.error(&format!("{name}: {e}"));
                    }
                }
            }
        });
        if let Err(e) = sent {
            if changes {
                host.file_changes.fetch_sub(1, SeqCst);
            }
            // The callback will never run, so nothing keeps it.
            if let Some(rf) = callback {
                luaL_unref(l, LUA_REGISTRYINDEX, rf);
            }
            return Ok(failed(l, &e));
        }
        lua_pushboolean(l, 1);
        Ok(1)
    })
}

/// `open(path, mode)`: the number of a handle.
unsafe extern "C-unwind" fn file_open(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        loading(host, "hl.file.open")?;
        let roots = roots(managed(host, "file")?);
        let mode = match if lua_type(l, 2) <= LUA_TNIL {
            "r".to_string()
        } else {
            word(l, 2)?.replace('b', "")
        }
        .as_str()
        {
            "r" => Mode::Read,
            "w" => Mode::Write,
            "a" => Mode::Append,
            "r+" => Mode::Update,
            "w+" => Mode::Truncate,
            _ => return Err("hl.file.open: a mode is r, w, a, r+ or w+".to_string()),
        };
        if host.files.len() >= files::MAX_HANDLES {
            return Ok(failed(l, "too many files are open"));
        }
        let handle = Target::new(&roots, arg_bytes(l, 1)?).and_then(|t| Handle::open(&t, mode));
        Ok(match handle {
            Ok(handle) => {
                host.next_file += 1;
                host.files.insert(host.next_file, handle);
                lua_pushnumber(l, f64::from(host.next_file));
                1
            }
            Err(e) => failed(l, &e),
        })
    })
}

/// `handle(op, number, a, b)`.
unsafe extern "C-unwind" fn file_handle(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 4);
        let op = word(l, 1)?;
        let id = whole(l, 2)? as u32;
        if op == "close" {
            // Also in a callback: a close waits for nothing.
            return Ok(match host.files.remove(&id).map(Handle::close) {
                Some(Ok(())) => {
                    lua_pushboolean(l, 1);
                    1
                }
                Some(Err(e)) => failed(l, &e),
                None => failed(l, "the file is closed"),
            });
        }
        loading(host, "a file handle")?;
        let Some(handle) = host.files.get_mut(&id) else {
            return Ok(failed(l, "the file is closed"));
        };
        let done = match op.as_str() {
            "read" => {
                let most = if lua_type(l, 3) <= LUA_TNIL {
                    files::MAX_READ as i64
                } else {
                    whole(l, 3)?.max(0)
                };
                handle.read(most as u64).map(|data| {
                    if data.is_empty() && most > 0 {
                        lua_pushnil(l);
                    } else {
                        push_bytes(l, &data);
                    }
                })
            }
            "line" => handle.line().map(|line| match line {
                Some(line) => push_bytes(l, &line),
                None => lua_pushnil(l),
            }),
            "write" => handle
                .write(arg_bytes(l, 3)?)
                .map(|()| lua_pushboolean(l, 1)),
            "seek" => handle
                .seek(&word(l, 3)?, whole(l, 4)?)
                .map(|at| lua_pushnumber(l, at as f64)),
            "eof" => handle
                .at_end()
                .map(|end| lua_pushboolean(l, c_int::from(end))),
            "flush" => handle.flush().map(|()| lua_pushboolean(l, 1)),
            _ => return Err("there is no such file operation".to_string()),
        };
        Ok(match done {
            Ok(()) => 1,
            Err(e) => failed(l, &e),
        })
    })
}

/// `pack(kind, numbers...)`.
unsafe extern "C-unwind" fn pack(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        let kind = word(l, 1)?;
        let mut out = Vec::new();
        for i in 2..=lua_gettop(l) {
            let mut ok = 0;
            let n = lua_tonumberx(l, i, &mut ok);
            if ok == 0 {
                return Err("hl.file.pack: a number is expected".to_string());
            }
            files::pack(&kind, n, &mut out)?;
        }
        files::number_size(&kind)?;
        push_bytes(l, &out);
        Ok(1)
    })
}

/// `unpack(kind, bytes, place, count)`: a list of numbers.
unsafe extern "C-unwind" fn unpack(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        let kind = word(l, 1)?;
        let size = files::number_size(&kind)?;
        let bytes = arg_bytes(l, 2)?;
        let from = whole(l, 3)?.max(1) as usize - 1;
        let bytes = bytes.get(from..).unwrap_or_default();
        let count = (whole(l, 4)?.max(0) as usize).min(bytes.len() / size);
        lua_createtable(l, count as c_int, 0);
        for i in 0..count {
            lua_pushnumber(l, files::unpack(&kind, &bytes[i * size..]));
            lua_rawseti(l, -2, i as c_int + 1);
        }
        Ok(1)
    })
}

/// The value at `idx` as a store keeps it.
unsafe fn kept(l: *mut lua_State, idx: c_int) -> Result<(u8, Vec<u8>), String> {
    Ok(match lua_type(l, idx) {
        LUA_TSTRING => (b's', arg_bytes(l, idx)?.to_vec()),
        LUA_TNUMBER => {
            let n = lua_tonumberx(l, idx, std::ptr::null_mut());
            (b'n', n.to_le_bytes().to_vec())
        }
        LUA_TBOOLEAN => (b'b', vec![u8::from(lua_toboolean(l, idx) != 0)]),
        LUA_TTABLE => {
            let value = json::read(l, idx)?;
            (b'j', serde_json::to_vec(&value).map_err(|e| e.to_string())?)
        }
        _ => return Err("a value is text, a number, a boolean or a table".to_string()),
    })
}

unsafe fn push_kept(l: *mut lua_State, entry: &Entry) {
    match entry.kind {
        b'n' => {
            let n = entry.value.get(..8).and_then(|b| b.try_into().ok());
            lua_pushnumber(l, n.map_or(0.0, f64::from_le_bytes));
        }
        b'b' => lua_pushboolean(l, c_int::from(entry.value.first() == Some(&1))),
        b'j' => match json::parse(&entry.value) {
            Ok(value) => json::push(l, &value),
            Err(_) => lua_pushnil(l),
        },
        _ => push_bytes(l, &entry.value),
    }
}

/// `store(op, name, a, b, c)`.
unsafe extern "C-unwind" fn store(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 5);
        let (op, name) = (word(l, 1)?, word(l, 2)?);
        let fail = |e: String| format!("hl.store: {e}");
        let data = managed(host, "store")?;
        let stores = &data.addon.hub.stores;
        let store = match stores.get(&name) {
            Some(store) => store,
            None => {
                loading(host, "opening a store").map_err(fail)?;
                let folder = data.addon.root().join("data").join(".store");
                let log = data.addon.host_log();
                stores.open(&folder, &name, &log).map_err(fail)?
            }
        };
        let key = |l| arg_bytes(l, 3).map_err(fail);
        let changed = match op.as_str() {
            "open" => return Ok(0),
            "get" => {
                return Ok(match store.get(key(l)?) {
                    Some(entry) => {
                        push_kept(l, &entry);
                        lua_pushnumber(l, entry.time as f64);
                        2
                    }
                    None => 0,
                })
            }
            "set" if lua_type(l, 4) <= LUA_TNIL => {
                store.remove(key(l)?);
                lua_pushboolean(l, 1);
                true
            }
            "set" => {
                let (kind, value) = kept(l, 4).map_err(fail)?;
                let time = if lua_toboolean(l, 5) != 0 {
                    0
                } else {
                    store::now()
                };
                let entry = Entry {
                    time,
                    kind,
                    value: value.into(),
                };
                if let Err(e) = store.set(key(l)?, entry) {
                    return Ok(failed(l, &e));
                }
                lua_pushboolean(l, 1);
                true
            }
            "remove" | "touch" => {
                let did = if op == "remove" {
                    store.remove(key(l)?)
                } else {
                    store.touch(key(l)?)
                };
                lua_pushboolean(l, c_int::from(did));
                did
            }
            "prune" => {
                let gone = store.prune(whole(l, 3)?);
                lua_pushnumber(l, gone as f64);
                gone > 0
            }
            "keys" => {
                let start = if lua_type(l, 3) <= LUA_TNIL {
                    Vec::new()
                } else {
                    key(l)?.to_vec()
                };
                let keys = store.keys(&start);
                lua_createtable(l, keys.len() as c_int, 0);
                for (i, k) in keys.iter().enumerate() {
                    push_bytes(l, k);
                    lua_rawseti(l, -2, i as c_int + 1);
                }
                return Ok(1);
            }
            _ => return Err("there is no such store operation".to_string()),
        };
        if changed {
            stores.changed();
        }
        Ok(1)
    })
}

/// The values of a query, from the list at `idx`; holes are NULL.
unsafe fn params(l: *mut lua_State, idx: c_int) -> Result<Vec<Param>, String> {
    let bad = || "the values are a list".to_string();
    match lua_type(l, idx) {
        t if t <= LUA_TNIL => return Ok(Vec::new()),
        LUA_TTABLE => {}
        _ => return Err(bad()),
    }
    let mut count = 0;
    lua_pushnil(l);
    while lua_next(l, idx) != 0 {
        lua_pop(l, 1);
        if lua_type(l, -1) != LUA_TNUMBER {
            return Err(bad());
        }
        let n = lua_tonumberx(l, -1, std::ptr::null_mut());
        if n.fract() != 0.0 || !(1.0..=db::MAX_PARAMS as f64).contains(&n) {
            return Err(bad());
        }
        count = count.max(n as c_int);
    }
    let mut out = Vec::with_capacity(count as usize);
    let mut size = 0;
    for i in 1..=count {
        lua_rawgeti(l, idx, i);
        let top = lua_gettop(l);
        out.push(match lua_type(l, top) {
            t if t <= LUA_TNIL => Param::Null,
            LUA_TBOOLEAN => Param::Bool(lua_toboolean(l, top) != 0),
            LUA_TNUMBER => {
                let n = lua_tonumberx(l, top, std::ptr::null_mut());
                if n.fract() == 0.0 && n.abs() < 9.0e15 {
                    Param::Int(n as i64)
                } else {
                    Param::Num(n)
                }
            }
            LUA_TSTRING => {
                let b = arg_bytes(l, top)?.to_vec();
                size += b.len();
                if size > db::MAX_SQL * 4 {
                    return Err("the values are too large".to_string());
                }
                Param::Bytes(b)
            }
            _ if json::is_null(l, top) => Param::Null,
            _ => return Err("a value is text, a number, a boolean or hl.json.null".to_string()),
        });
        lua_pop(l, 1);
    }
    Ok(out)
}

/// The query text at `idx`.
unsafe fn sql(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    if lua_type(l, idx) != LUA_TSTRING {
        return Err("a query is a text".to_string());
    }
    let bytes = arg_bytes(l, idx)?;
    if bytes.len() > db::MAX_SQL || bytes.contains(&0) {
        return Err("the query is too long or has a zero byte".to_string());
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| "a query is UTF-8".to_string())
}

/// The queries of a transaction: texts, or `{ text, values }`.
unsafe fn queries(l: *mut lua_State, idx: c_int) -> Result<Vec<(String, Vec<Param>)>, String> {
    if lua_type(l, idx) != LUA_TTABLE {
        return Err("a transaction is a list of queries".to_string());
    }
    let mut out = Vec::new();
    for i in 1..=db::MAX_STATEMENTS as c_int + 1 {
        lua_rawgeti(l, idx, i);
        let top = lua_gettop(l);
        match lua_type(l, top) {
            t if t <= LUA_TNIL => {
                lua_pop(l, 1);
                return Ok(out);
            }
            LUA_TTABLE => {
                lua_rawgeti(l, top, 1);
                lua_rawgeti(l, top, 2);
                out.push((sql(l, top + 1)?, params(l, top + 2)?));
            }
            _ => out.push((sql(l, top)?, Vec::new())),
        }
        lua_settop(l, top - 1);
    }
    Err("the transaction is too long".to_string())
}

unsafe fn push_cell(l: *mut lua_State, cell: &Cell) {
    match cell {
        Cell::Null => lua_pushnil(l),
        // A number of Lua holds whole numbers up to here exactly.
        Cell::Int(n) if n.unsigned_abs() <= 1 << 53 => lua_pushnumber(l, *n as f64),
        Cell::Int(n) => push_bytes(l, &n.to_string().raw()),
        Cell::Num(n) => lua_pushnumber(l, *n),
        Cell::Bytes(b) => push_bytes(l, b),
    }
}

/// The fields of one set, into the table on top.
unsafe fn fill_set(l: *mut lua_State, set: &Set) {
    lua_createtable(l, set.columns.len() as c_int, 0);
    json::mark(l);
    for (i, name) in set.columns.iter().enumerate() {
        push_bytes(l, &name.raw());
        lua_rawseti(l, -2, i as c_int + 1);
    }
    lua_setfield(l, -2, c"columns".as_ptr());
    lua_createtable(l, set.rows.len() as c_int, 0);
    json::mark(l);
    for (r, row) in set.rows.iter().enumerate() {
        lua_createtable(l, row.len() as c_int, row.len() as c_int);
        for (i, (cell, name)) in row.iter().zip(&set.columns).enumerate() {
            push_cell(l, cell);
            lua_rawseti(l, -2, i as c_int + 1);
            push_bytes(l, &name.raw());
            push_cell(l, cell);
            lua_rawset(l, -3);
        }
        lua_rawseti(l, -2, r as c_int + 1);
    }
    lua_setfield(l, -2, c"rows".as_ptr());
    lua_pushnumber(l, set.affected as f64);
    lua_setfield(l, -2, c"affected".as_ptr());
    push_cell(l, &Cell::Int(set.insert_id));
    lua_setfield(l, -2, c"insert_id".as_ptr());
}

/// The result of one query: its first set, and all of them in `sets`.
unsafe fn push_result(l: *mut lua_State, sets: &[Set]) {
    lua_checkstack(l, 16);
    lua_createtable(l, 0, 5);
    fill_set(l, sets.first().unwrap_or(&Set::default()));
    lua_createtable(l, sets.len() as c_int, 0);
    for (i, set) in sets.iter().enumerate() {
        lua_createtable(l, 0, 4);
        fill_set(l, set);
        lua_rawseti(l, -2, i as c_int + 1);
    }
    lua_setfield(l, -2, c"sets".as_ptr());
}

unsafe fn push_answer(l: *mut lua_State, answer: Answered, transaction: bool) -> c_int {
    match answer {
        Err(e) => return failed(l, &e),
        Ok(results) if transaction => {
            lua_createtable(l, results.len() as c_int, 0);
            for (i, sets) in results.iter().enumerate() {
                push_result(l, sets);
                lua_rawseti(l, -2, i as c_int + 1);
            }
        }
        Ok(results) => push_result(l, results.first().map_or(&[], Vec::as_slice)),
    }
    1
}

fn config(data: &PluginData, name: &str) -> Result<db::Config, String> {
    let doc = data.addon.doc("configs/databases.toml");
    db::Config::read(doc.as_ref(), name, &data.addon.root().join("data"))
}

/// `database(name)`: fails when the file has no such entry.
unsafe extern "C-unwind" fn database(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let data = managed(host, "database")?;
        config(data, &word(l, 1)?).map_err(|e| format!("hl.database: {e}"))?;
        Ok(0)
    })
}

/// `escape(name, text)`.
unsafe extern "C-unwind" fn escape(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let config = config(managed(host, "database")?, &word(l, 1)?)?;
        Ok(match config.escape(arg_bytes(l, 2)?) {
            Ok(text) => {
                push_bytes(l, &text);
                1
            }
            Err(e) => failed(l, &e),
        })
    })
}

/// `query(name, sql or list, values, done, transaction)`.
unsafe extern "C-unwind" fn query(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 5);
        let name = word(l, 1)?;
        let transaction = lua_toboolean(l, 5) != 0;
        let fail = |e: String| format!("database {name}: {e}");
        let data = managed(host, "database")?;
        let (addon, plugin) = (Arc::clone(&data.addon), data.name);
        let config = config(data, &name)?;
        let queries = if transaction {
            queries(l, 2).map_err(fail)?
        } else {
            vec![(sql(l, 2).map_err(fail)?, params(l, 3).map_err(fail)?)]
        };
        let request = Request {
            queries,
            transaction,
        };
        let mut callback = None;
        let promise = match lua_type(l, 4) {
            t if t <= LUA_TNIL => None,
            _ => {
                if !lua_isfunction(l, 4) {
                    return Err(fail("the callback is a function".to_string()));
                }
                lua_pushvalue(l, 4);
                let rf = luaL_ref(l, LUA_REGISTRYINDEX);
                let asked = format!("{plugin}: database {name}");
                match addon.hub.promise(host.serial, rf, asked, &host.waiting) {
                    Ok(p) => {
                        callback = Some(rf);
                        Some(p)
                    }
                    Err(e) => {
                        luaL_unref(l, LUA_REGISTRYINDEX, rf);
                        return Ok(failed(l, &e));
                    }
                }
            }
        };
        let (log, asked) = (Arc::clone(&addon), format!("{plugin}: database {name}"));
        let sent = addon.hub.database_job(&name, move |state| {
            let answer = state.run(config, &request);
            match promise {
                Some(promise) => promise.send(Box::new(move |l| {
                    // SAFETY: the sim thread calls this with the asking state.
                    unsafe { push_answer(l, answer, request.transaction) }
                })),
                None => {
                    if let Err(e) = answer {
                        log.error(&format!("{asked}: {e}"));
                    }
                }
            }
        });
        Ok(match sent {
            Ok(()) => {
                lua_pushboolean(l, 1);
                1
            }
            Err(e) => {
                if let Some(rf) = callback {
                    luaL_unref(l, LUA_REGISTRYINDEX, rf);
                }
                failed(l, &e)
            }
        })
    })
}

const CORE: [(&CStr, lua_CFunction); 13] = [
    (c"database", database),
    (c"escape", escape),
    (c"query", query),
    (c"store", store),
    (c"file", file),
    (c"file_open", file_open),
    (c"file_handle", file_handle),
    (c"pack", pack),
    (c"unpack", unpack),
    (c"json_decode", json_decode),
    (c"json_valid", json_valid),
    (c"json_encode", json_encode),
    (c"json_array", json_array),
];

/// Runs `saving.lua` with `hl` and the functions only it sees.
///
/// SAFETY: `l` is an open state with `hl`, and `host` is the box of its `HostState`.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    const SOURCE: &str = include_str!("saving.lua");
    json::open(l);
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_createtable(l, 0, CORE.len() as c_int);
    for (name, f) in CORE {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    json::push_null(l);
    lua_setfield(l, -2, c"null".as_ptr());
    lua_pcall(l, 2, 0, 0) == 0
}
