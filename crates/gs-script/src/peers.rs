//! What plugins do together: `hl.provide` and `hl.use`, `hl.event`, `hl.shared` and the
//! list of plugins. Each plugin has a Lua state of its own, so a value crosses from one
//! to the other as plain [`Data`].

use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::ffi::{c_int, c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gs_engine::log::Level;
use luajit_sys::watchdog;
use luajit_sys::*;

use crate::api::{arg_bytes, guarded_raw};
use crate::hub::lock;
use crate::saving::{failed, push_bytes};
use crate::vm::{Fault, HostState, Runtime, EVENT_DEADLINE};
use crate::world::{is_handle, REF_BASE};

/// How deep a value may be nested, and how large it may be.
const MAX_DEPTH: u8 = 16;
const MAX_NODES: usize = 10_000;
const MAX_BYTES: usize = 1 << 20;
/// How many calls between plugins may be inside each other.
const MAX_CALLS: usize = 8;
/// What one outer call may spend in other plugins, beside its own deadline.
const MAX_LENT: Duration = Duration::from_millis(50);
const MAX_LIBRARIES: usize = 16;
const MAX_FUNCTIONS: usize = 128;
const MAX_LISTENERS: usize = 256;
const MAX_SHARED: usize = 1024;
const MAX_SHARED_BYTES: usize = 16 * 1024;
const MAX_NAME: usize = 64;

/// The libraries a plugin offers: functions by name, as registry references of its state.
pub(crate) type Provided = BTreeMap<String, BTreeMap<String, c_int>>;

pub(crate) struct Listener {
    event: String,
    priority: f64,
    rf: c_int,
}

/// A value without its Lua state.
#[derive(Clone)]
pub(crate) enum Data {
    Nil,
    Bool(bool),
    Num(f64),
    Str(Vec<u8>),
    Table(Vec<(Data, Data)>),
    /// A marker such as `hl.json.null` or `hl.BLOCK`: the same address in every state.
    Light(usize),
    /// A handle of `hl.ref`, and whether it was made on the running map.
    Ref(u64, bool),
}

const MAP_BITS: u64 = 0x7f << 32;

struct Budget {
    nodes: usize,
    bytes: usize,
}

impl Budget {
    fn new(bytes: usize) -> Budget {
        Budget {
            nodes: MAX_NODES,
            bytes,
        }
    }
}

/// The value at `idx`, which is positive. `map` is the map count of the state.
///
/// SAFETY: `l` is a running state and `idx` a value of it.
unsafe fn read(
    l: *mut lua_State,
    idx: c_int,
    map: u32,
    depth: u8,
    left: &mut Budget,
) -> Result<Data, String> {
    let too_large = || "the value is too large to pass to another plugin".to_string();
    left.nodes = left.nodes.checked_sub(1).ok_or_else(too_large)?;
    Ok(match lua_type(l, idx) {
        LUA_TNIL => Data::Nil,
        LUA_TBOOLEAN => Data::Bool(lua_toboolean(l, idx) != 0),
        LUA_TNUMBER => Data::Num(lua_tonumberx(l, idx, std::ptr::null_mut())),
        LUA_TSTRING => {
            let bytes = arg_bytes(l, idx)?;
            left.bytes = left.bytes.checked_sub(bytes.len()).ok_or_else(too_large)?;
            Data::Str(bytes.to_vec())
        }
        LUA_TLIGHTUSERDATA => {
            let p = lua_touserdata(l, idx) as usize as u64;
            if is_handle(p) {
                Data::Ref(p, (p & MAP_BITS) >> 32 == u64::from(map & 0x7f))
            } else {
                Data::Light(p as usize)
            }
        }
        LUA_TTABLE => {
            if depth == 0 {
                return Err("the value is nested too deep, or holds itself".to_string());
            }
            if lua_checkstack(l, 4) == 0 {
                return Err("out of stack".to_string());
            }
            let base = lua_gettop(l);
            let mut pairs = Vec::new();
            lua_pushnil(l);
            while lua_next(l, idx) != 0 {
                let pair = read(l, base + 1, map, depth - 1, left)
                    .and_then(|k| Ok((k, read(l, base + 2, map, depth - 1, left)?)));
                match pair {
                    Ok(pair) if !matches!(pair.0, Data::Table(_)) => pairs.push(pair),
                    Ok(_) => {
                        lua_settop(l, base);
                        return Err("a table as a key cannot be passed".to_string());
                    }
                    Err(e) => {
                        lua_settop(l, base);
                        return Err(e);
                    }
                }
                lua_settop(l, base + 1);
            }
            Data::Table(pairs)
        }
        _ => return Err("only numbers, texts, booleans and tables of them can be passed".into()),
    })
}

/// SAFETY: `l` is a running state.
unsafe fn push(l: *mut lua_State, value: &Data, map: u32) {
    lua_checkstack(l, 4);
    match value {
        Data::Nil => lua_pushnil(l),
        Data::Bool(b) => lua_pushboolean(l, c_int::from(*b)),
        Data::Num(n) => lua_pushnumber(l, *n),
        Data::Str(s) => push_bytes(l, s),
        Data::Light(p) => lua_pushlightuserdata(l, *p as *mut c_void),
        Data::Ref(p, current) => {
            // A handle of this map stays one; an old one stays old.
            let map = if *current { map } else { map.wrapping_add(1) };
            let p = (p & !MAP_BITS) | u64::from(map & 0x7f) << 32 | REF_BASE;
            lua_pushlightuserdata(l, p as usize as *mut c_void);
        }
        Data::Table(pairs) => {
            lua_createtable(l, 0, 0);
            for (k, v) in pairs {
                push(l, k, map);
                push(l, v, map);
                lua_rawset(l, -3);
            }
        }
    }
}

/// The arguments from `first` to the top.
unsafe fn arguments(l: *mut lua_State, first: c_int, map: u32) -> Result<Vec<Data>, String> {
    let top = lua_gettop(l);
    let mut left = Budget::new(MAX_BYTES);
    (first..=top)
        .map(|i| read(l, i, map, MAX_DEPTH, &mut left))
        .collect()
}

/// A loaded plugin, as the others see it.
#[derive(Clone)]
pub(crate) struct Peer {
    pub(crate) name: String,
    pub(crate) rt: std::sync::Weak<Runtime>,
}

#[derive(Default)]
pub(crate) struct Peers {
    pub(crate) list: Mutex<Vec<Peer>>,
    /// The plugins that did not load, and why.
    pub(crate) failed: Mutex<BTreeMap<String, String>>,
    shared: Mutex<BTreeMap<String, Data>>,
    calls: AtomicUsize,
}

impl Peers {
    fn running(&self) -> Vec<(String, Arc<Runtime>)> {
        lock(&self.list)
            .iter()
            .filter_map(|p| Some((p.name.clone(), p.rt.upgrade()?)))
            .collect()
    }

    /// The plugin, other than `but`, that offers the library `lib`.
    pub(crate) fn provider(&self, lib: &str, but: &str) -> Option<(String, Arc<Runtime>)> {
        self.running()
            .into_iter()
            .find(|(name, rt)| name != but && rt.host().provided.contains_key(lib))
    }
}

struct Caller {
    name: &'static str,
    addon: Arc<crate::manager::Addon>,
    own: Arc<Runtime>,
    map: u32,
}

/// SAFETY: `host` is the box of the calling state. No borrow of it outlives this.
unsafe fn caller(host: *mut HostState, what: &str) -> Result<Caller, String> {
    let host = &*host;
    let data = crate::life::managed(host, what)?;
    Ok(Caller {
        name: data.name,
        addon: Arc::clone(&data.addon),
        own: host
            .runtime
            .upgrade()
            .ok_or_else(|| format!("hl.{what}: the plugin is stopping"))?,
        map: host.map_serial,
    })
}

/// Calls the function `rf` of `to` with `args`, on behalf of the state of `from`. The
/// deadline of `from` stands still meanwhile, and `to` runs under its own.
///
/// SAFETY: `from` is the box of the calling state, `l` the thread that runs it, and no
/// borrow of any state's box is held by the caller.
unsafe fn cross(
    from: *mut HostState,
    l: *mut lua_State,
    who: &Caller,
    to: &Runtime,
    rf: c_int,
    args: &[Data],
    what: &str,
) -> Result<Vec<Data>, String> {
    if (*from).lent_time > MAX_LENT {
        return Err(format!("{what}: too much time is spent in other plugins"));
    }
    let eng = (*from)
        .eng
        .ok_or_else(|| format!("{what}: works only inside a hook or callback"))?;
    let calls = &who.addon.peers.calls;
    if calls.load(SeqCst) >= MAX_CALLS {
        return Err(format!("{what}: plugins call each other too deep"));
    }
    calls.fetch_add(1, SeqCst);
    let began = Instant::now();
    let saved = watchdog::suspend(who.own.guard());
    let (outer_suspended, outer_out) = ((*from).suspended, (*from).out);
    ((*from).suspended, (*from).out) = (saved, Some(l));

    let same = std::ptr::eq(to, Arc::as_ptr(&who.own));
    // A state that is in the middle of a call of its own goes on on that thread.
    let t = match (to.host().eng, to.host().out) {
        (Some(_), Some(out)) => out,
        _ => to.l,
    };
    let long = to.host().long;
    if !same && (*from).long.is_some() {
        to.host().long = Some(EVENT_DEADLINE);
    }
    let base = lua_gettop(t);
    let map = to.host().map_serial;
    let result = if lua_checkstack(t, args.len() as c_int + 8) == 0 {
        Err(format!("{what}: out of stack"))
    } else {
        lua_rawgeti(t, LUA_REGISTRYINDEX, rf);
        args.iter().for_each(|a| push(t, a, map));
        let outer_frame = to.host().frame.take();
        let outer_caller = to.host().called_by.replace(who.name);
        let nargs = args.len() as c_int;
        // A frame's budget counts this for `to`. A call while the caller loads is not
        // in any frame.
        let ran = if (*from).loading {
            to.exec_on(t, &mut *eng, nargs, LUA_MULTRET)
        } else {
            let pause = to.host().pause.clone();
            pause.time(|| to.exec_on(t, &mut *eng, nargs, LUA_MULTRET))
        };
        to.host().frame = outer_frame;
        to.host().called_by = outer_caller;
        match ran {
            Ok(()) => {
                let mut left = Budget::new(MAX_BYTES);
                (base + 1..=lua_gettop(t))
                    .map(|i| read(t, i, map, MAX_DEPTH, &mut left))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("{what}: the answer: {e}"))
            }
            Err(fault) => {
                let said = match &fault {
                    Fault::Deadline => "it ran past its deadline and is paused".to_string(),
                    Fault::Error(m) => m.chars().take(512).collect(),
                };
                to.fault(what, fault);
                Err(format!("{what}: {said}"))
            }
        }
    };
    lua_settop(t, base);
    to.host().long = long;

    ((*from).suspended, (*from).out) = (outer_suspended, outer_out);
    if let Some(rest) = saved {
        watchdog::resume(who.own.guard(), l, rest);
    }
    calls.fetch_sub(1, SeqCst);
    (*from).lent_time += began.elapsed();
    result
}

/// Runs `body` with the box of the state, without holding a borrow of it: a call into
/// another plugin may come back here.
unsafe fn open(
    l: *mut lua_State,
    body: impl FnOnce(*mut HostState, *mut lua_State) -> Result<c_int, String>,
) -> lua_Ret {
    let host = lua_touserdata(l, lua_upvalueindex(1)) as *mut HostState;
    guarded_raw(l, |_, l| body(host, l))
}

fn name_of(bytes: &[u8], what: &str) -> Result<String, String> {
    match std::str::from_utf8(bytes) {
        Ok(s) if !s.is_empty() && s.len() <= MAX_NAME && !s.chars().any(char::is_control) => {
            Ok(s.to_string())
        }
        _ => Err(format!(
            "hl.{what}: a name of 1 to {MAX_NAME} bytes is expected"
        )),
    }
}

/// `provide(name, functions)`.
unsafe extern "C-unwind" fn provide(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        crate::life::managed(host, "provide")?;
        if !host.loading {
            return Err("hl.provide works only while the script loads".to_string());
        }
        let lib = name_of(arg_bytes(l, 1)?, "provide")?;
        if lua_type(l, 2) != LUA_TTABLE {
            return Err("hl.provide needs a table of functions".to_string());
        }
        let data = crate::life::managed(host, "provide")?;
        if let Some((other, _)) = data.addon.peers.provider(&lib, data.name) {
            return Err(format!("hl.provide: {other} already offers {lib}"));
        }
        if host.provided.len() >= MAX_LIBRARIES && !host.provided.contains_key(&lib) {
            return Err(format!("hl.provide: at most {MAX_LIBRARIES} libraries"));
        }
        let mut functions = BTreeMap::new();
        lua_settop(l, 2);
        lua_pushnil(l);
        while lua_next(l, 2) != 0 {
            if lua_type(l, 3) != LUA_TSTRING || !lua_isfunction(l, 4) {
                return Err("hl.provide takes functions by name".to_string());
            }
            if functions.len() >= MAX_FUNCTIONS {
                return Err(format!("hl.provide: at most {MAX_FUNCTIONS} functions"));
            }
            let name = name_of(arg_bytes(l, 3)?, "provide")?;
            functions.insert(name, luaL_ref(l, LUA_REGISTRYINDEX));
        }
        host.provided.insert(lib, functions);
        Ok(0)
    })
}

/// `use(name, optional)`: whether the library is there.
unsafe extern "C-unwind" fn use_library(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let data = crate::life::managed(host, "use")?;
        let lib = name_of(arg_bytes(l, 1)?, "use")?;
        let optional = lua_toboolean(l, 2) != 0;
        if data.addon.peers.provider(&lib, data.name).is_some() || host.provided.contains_key(&lib)
        {
            lua_pushboolean(l, 1);
            return Ok(1);
        }
        if optional {
            lua_pushboolean(l, 0);
            return Ok(1);
        }
        let message = format!("needs the library {lib}, which no running plugin offers");
        if host.loading {
            // The load is tried again once others are loaded.
            host.missing = vec![format!("the library {lib}")];
            return Err(message);
        }
        Ok(failed(l, &message))
    })
}

/// `call(library, function, ...)`: what the function returns.
unsafe extern "C-unwind" fn call(l: *mut lua_State) -> lua_Ret {
    open(l, |host, l| {
        let who = caller(host, "use")?;
        let lib = name_of(arg_bytes(l, 1)?, "use")?;
        let name = name_of(arg_bytes(l, 2)?, "use")?;
        let what = format!("hl.use {lib}.{name}");
        let (provider, rt) = match who.addon.peers.provider(&lib, who.name) {
            Some(found) => found,
            None if (*host).provided.contains_key(&lib) => {
                (who.name.to_string(), Arc::clone(&who.own))
            }
            None => return Err(format!("{what}: no running plugin offers {lib}")),
        };
        if rt.host().pause.paused() {
            return Err(format!("{what}: {provider} is paused"));
        }
        let Some(rf) = rt.host().provided[&lib].get(&name).copied() else {
            return Err(format!("{what}: {provider} has no such function"));
        };
        let args = arguments(l, 3, who.map).map_err(|e| format!("{what}: {e}"))?;
        let results = cross(host, l, &who, &rt, rf, &args, &what)?;
        if lua_checkstack(l, results.len() as c_int + 4) == 0 {
            return Err(format!("{what}: too many results"));
        }
        results.iter().for_each(|r| push(l, r, who.map));
        Ok(results.len() as c_int)
    })
}

/// `caller()`: the plugin whose library call or event is being served, or nil.
unsafe extern "C-unwind" fn caller_name(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        match host.called_by {
            Some(name) => push_bytes(l, &name.raw()),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `hear(event, priority, handler)`.
unsafe extern "C-unwind" fn hear(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        crate::life::managed(host, "on_event")?;
        if !host.loading {
            return Err("hl.on_event works only while the script loads".to_string());
        }
        let event = name_of(arg_bytes(l, 1)?, "on_event")?;
        let priority = lua_tonumberx(l, 2, std::ptr::null_mut());
        if !lua_isfunction(l, 3) {
            return Err("hl.on_event needs a function".to_string());
        }
        if host.hearing.len() >= MAX_LISTENERS {
            return Err(format!("hl.on_event: at most {MAX_LISTENERS} listeners"));
        }
        lua_settop(l, 3);
        host.hearing.push(Listener {
            event,
            priority,
            rf: luaL_ref(l, LUA_REGISTRYINDEX),
        });
        Ok(0)
    })
}

/// `fire(event, can_stop, ...)`: the answers, each with its plugin, and whether a
/// listener stopped the event.
unsafe extern "C-unwind" fn fire(l: *mut lua_State) -> lua_Ret {
    open(l, |host, l| {
        let who = caller(host, "event")?;
        let event = name_of(arg_bytes(l, 1)?, "event")?;
        let can_stop = lua_toboolean(l, 2) != 0;
        let args = arguments(l, 3, who.map).map_err(|e| format!("hl.event {event}: {e}"))?;
        let mut peers = who.addon.peers.running();
        // A plugin that is loading is not in the list yet, and hears itself.
        match peers.iter().position(|(n, _)| n == who.name) {
            Some(at) => peers[at].1 = Arc::clone(&who.own),
            None => peers.push((who.name.to_string(), Arc::clone(&who.own))),
        }
        let mut order = Vec::new();
        for (name, rt) in &peers {
            for h in rt.host().hearing.iter().filter(|h| h.event == event) {
                order.push((h.priority, name.clone(), Arc::clone(rt), h.rf));
            }
        }
        // The higher priority first; equal ones in the order of the plugins.
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut answers = Vec::new();
        let mut stopped = false;
        for (_, name, rt, rf) in order {
            if rt.host().pause.paused() {
                continue;
            }
            let what = format!("event {event} of {name}");
            let results = match cross(host, l, &who, &rt, rf, &args, &what) {
                Ok(results) => results,
                Err(e) => {
                    (rt.host().log)(Level::Error, &format!("tinyhlds: script {name}: {e}"));
                    continue;
                }
            };
            let mut results = results.into_iter();
            let mut value = results.next();
            if let Some(Data::Light(p)) = value {
                if p == &crate::api::BLOCK as *const u8 as usize {
                    stopped = can_stop;
                    value = results.next();
                }
            }
            if let Some(value) = value.filter(|v| !matches!(v, Data::Nil)) {
                answers.push((name, value));
            }
            if stopped {
                break;
            }
        }
        lua_checkstack(l, 8);
        lua_createtable(l, answers.len() as c_int, 0);
        for (i, (name, value)) in answers.iter().enumerate() {
            lua_createtable(l, 0, 2);
            push_bytes(l, &name.raw());
            lua_setfield(l, -2, c"plugin".as_ptr());
            push(l, value, who.map);
            lua_setfield(l, -2, c"value".as_ptr());
            lua_rawseti(l, -2, i as c_int + 1);
        }
        lua_pushboolean(l, c_int::from(stopped));
        Ok(2)
    })
}

/// `shared_get(name)`.
unsafe extern "C-unwind" fn shared_get(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let data = crate::life::managed(host, "shared")?;
        let name = name_of(arg_bytes(l, 1)?, "shared")?;
        let value = lock(&data.addon.peers.shared).get(&name).cloned();
        push(l, &value.unwrap_or(Data::Nil), host.map_serial);
        Ok(1)
    })
}

/// `shared_set(name, value)`.
unsafe extern "C-unwind" fn shared_set(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let data = crate::life::managed(host, "shared")?;
        let name = name_of(arg_bytes(l, 1)?, "shared")?;
        lua_settop(l, 2);
        let mut left = Budget::new(MAX_SHARED_BYTES);
        left.nodes = 1000;
        let value = read(l, 2, host.map_serial, MAX_DEPTH, &mut left)?;
        let mut shared = lock(&data.addon.peers.shared);
        if matches!(value, Data::Nil) {
            shared.remove(&name);
        } else if shared.len() >= MAX_SHARED && !shared.contains_key(&name) {
            return Err(format!("hl.shared: at most {MAX_SHARED} values"));
        } else {
            shared.insert(name, value);
        }
        Ok(0)
    })
}

/// `plugins()`: the plugins of addons/th.
unsafe extern "C-unwind" fn plugins(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let data = crate::life::managed(host, "plugins")?;
        let peers = data.addon.peers.running();
        let failed = lock(&data.addon.peers.failed).clone();
        lua_createtable(l, peers.len() as c_int, 0);
        let mut n = 0;
        let field = |l, key: &CStr, value: &str| {
            push_bytes(l, &value.raw());
            lua_setfield(l, -2, key.as_ptr());
        };
        for (name, rt) in &peers {
            // The caller's own state is borrowed here already.
            let other: &HostState = if name == data.name { &*host } else { rt.host() };
            n += 1;
            lua_createtable(l, 0, 6);
            field(l, c"name", name);
            field(l, c"title", &other.declared.title);
            field(l, c"version", &other.declared.version);
            field(l, c"author", &other.declared.author);
            let status = if other.pause.paused() {
                "paused"
            } else {
                "running"
            };
            field(l, c"status", status);
            lua_createtable(l, other.provided.len() as c_int, 0);
            for (i, lib) in other.provided.keys().enumerate() {
                push_bytes(l, &lib.raw());
                lua_rawseti(l, -2, i as c_int + 1);
            }
            lua_setfield(l, -2, c"provides".as_ptr());
            lua_rawseti(l, -2, n);
        }
        for (name, why) in &failed {
            n += 1;
            lua_createtable(l, 0, 3);
            field(l, c"name", name);
            field(l, c"status", "failed");
            field(l, c"error", why);
            lua_rawseti(l, -2, n);
        }
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 9] = [
    (c"provide", provide),
    (c"use", use_library),
    (c"call", call),
    (c"caller", caller_name),
    (c"hear", hear),
    (c"fire", fire),
    (c"shared_get", shared_get),
    (c"shared_set", shared_set),
    (c"plugins", plugins),
];
