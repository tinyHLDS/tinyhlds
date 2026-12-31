//! What plugins do together: `hl.provide` and `hl.use`, `hl.event`, `hl.shared` and the
//! list of plugins. Each plugin has a Lua state of its own, so a value crosses from one
//! to the other as plain [`Data`].

use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::ffi::{c_int, c_void, CStr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};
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

/// The values of `l` from `first` to `last`, on their way to another state. Only tables
/// are held here: the rest is copied from one stack to the other.
struct Values {
    l: *mut lua_State,
    first: c_int,
    last: c_int,
    map: u32,
    tables: Vec<Data>,
}

impl Values {
    /// Checks the values. They stay where they are until the last [`Values::push`].
    ///
    /// SAFETY: `l` is a running state with values up to `last`.
    unsafe fn new(
        l: *mut lua_State,
        first: c_int,
        last: c_int,
        map: u32,
    ) -> Result<Values, String> {
        let mut left = Budget::new(MAX_BYTES);
        let mut tables = Vec::new();
        for i in first..=last {
            match lua_type(l, i) {
                LUA_TNIL | LUA_TBOOLEAN | LUA_TNUMBER | LUA_TLIGHTUSERDATA => {}
                LUA_TTABLE => tables.push(read(l, i, map, MAX_DEPTH, &mut left)?),
                _ => {
                    read(l, i, map, 0, &mut left)?;
                }
            }
        }
        Ok(Values {
            l,
            first,
            last,
            map,
            tables,
        })
    }

    fn len(&self) -> c_int {
        (self.last - self.first + 1).max(0)
    }

    /// Pushes them onto `to`, whose map count is `map`.
    ///
    /// SAFETY: `to` is a running state with room for them, and the state of `new` has not
    /// left the function that the values are arguments or results of.
    unsafe fn push(&self, to: *mut lua_State, map: u32) {
        let mut tables = self.tables.iter();
        for i in self.first..=self.last {
            match lua_type(self.l, i) {
                LUA_TNIL => lua_pushnil(to),
                LUA_TBOOLEAN => lua_pushboolean(to, lua_toboolean(self.l, i)),
                LUA_TNUMBER => {
                    lua_pushnumber(to, lua_tonumberx(self.l, i, std::ptr::null_mut()));
                }
                LUA_TSTRING => {
                    let mut n = 0;
                    let p = lua_tolstring(self.l, i, &mut n);
                    lua_pushlstring(to, p, n);
                }
                LUA_TTABLE => push(to, tables.next().unwrap_or(&Data::Nil), map),
                _ => match read(self.l, i, self.map, 0, &mut Budget::new(0)) {
                    Ok(value) => push(to, &value, map),
                    Err(_) => lua_pushnil(to),
                },
            }
        }
    }
}

/// A loaded plugin, as the others see it.
#[derive(Clone)]
pub(crate) struct Peer {
    pub(crate) name: &'static str,
    pub(crate) rt: Weak<Runtime>,
}

#[derive(Default)]
pub(crate) struct Peers {
    list: Mutex<Vec<Peer>>,
    /// Counts the changes of the list, the libraries and the listeners. See [`Found`].
    changes: AtomicU64,
    /// The plugins that did not load, and why.
    pub(crate) failed: Mutex<BTreeMap<String, String>>,
    shared: Mutex<BTreeMap<String, Data>>,
    calls: AtomicUsize,
}

impl Peers {
    pub(crate) fn set(&self, list: Vec<Peer>) {
        *lock(&self.list) = list;
        self.changed();
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Relaxed);
    }

    fn running(&self) -> Vec<(&'static str, Arc<Runtime>)> {
        lock(&self.list)
            .iter()
            .filter_map(|p| Some((p.name, p.rt.upgrade()?)))
            .collect()
    }

    /// The plugin, other than `but`, that offers the library `lib`.
    pub(crate) fn provider(&self, lib: &str, but: &str) -> Option<(&'static str, Arc<Runtime>)> {
        self.running()
            .into_iter()
            .find(|(name, rt)| *name != but && rt.host().provided.contains_key(lib))
    }
}

/// Where the functions and listeners a plugin calls are. An entry holds while
/// `Peers::changes` stands still. A new name takes the place of another one.
#[derive(Default)]
pub(crate) struct Found {
    functions: BTreeMap<usize, Function>,
    events: BTreeMap<usize, Event>,
}

/// How many names each part of [`Found`] keeps. The address of the Lua string picks the
/// place, and the text is compared.
const PLACES: usize = 64;

fn place(text: &[u8]) -> usize {
    (text.as_ptr() as usize >> 4) % PLACES
}

struct Function {
    lib: String,
    name: String,
    at: u64,
    provider: &'static str,
    rt: Weak<Runtime>,
    rf: c_int,
}

struct Event {
    name: String,
    at: u64,
    /// The higher priority first; equal ones in the order of the plugins.
    order: Arc<[Heard]>,
}

struct Heard {
    name: &'static str,
    rt: Weak<Runtime>,
    rf: c_int,
}

struct Caller<'a> {
    name: &'static str,
    peers: &'a Peers,
    own: &'a Runtime,
    map: u32,
}

/// SAFETY: `host` is the box of the calling state, whose runtime runs and so outlives the
/// call that asks. No borrow of the box outlives this.
unsafe fn caller<'a>(host: *mut HostState, what: &str) -> Result<Caller<'a>, String> {
    let host = &*host;
    let data = crate::life::managed(host, what)?;
    if host.runtime.strong_count() == 0 {
        return Err(format!("hl.{what}: the plugin is stopping"));
    }
    Ok(Caller {
        name: data.name,
        peers: &(*Arc::as_ptr(&data.addon)).peers,
        own: &*host.runtime.as_ptr(),
        map: host.map_serial,
    })
}

/// Calls the function `rf` of `to` with `args`, on behalf of the state of `from`, and
/// gives its results to `take`. The deadline of `from` stands still meanwhile, and `to`
/// runs under its own. When both run on one thread, what `take` pushed stays above the
/// results.
///
/// SAFETY: `from` is the box of the calling state, `args.l` the thread that runs it, and
/// no borrow of any state's box is held by the caller.
unsafe fn cross<T>(
    from: *mut HostState,
    who: &Caller<'_>,
    to: &Runtime,
    rf: c_int,
    args: &Values,
    what: &dyn Fn() -> String,
    take: impl FnOnce(&Values) -> Result<T, String>,
) -> Result<T, String> {
    let l = args.l;
    if (*from).lent_time > MAX_LENT {
        return Err(format!(
            "{}: too much time is spent in other plugins",
            what()
        ));
    }
    let Some(eng) = (*from).eng else {
        return Err(format!("{}: works only inside a hook or callback", what()));
    };
    // Only the sim thread counts here.
    let calls = &who.peers.calls;
    let depth = calls.load(Relaxed);
    if depth >= MAX_CALLS {
        return Err(format!("{}: plugins call each other too deep", what()));
    }
    calls.store(depth + 1, Relaxed);
    let began = Instant::now();
    let armed = watchdog::suspend(who.own.guard(), began);
    let (outer_suspended, outer_out) = ((*from).suspended, (*from).out);
    ((*from).suspended, (*from).out) = (armed, Some(l));

    let same = std::ptr::eq(to, who.own);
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
    let mut ended = began;
    let ran = if lua_checkstack(t, args.len() + 8) == 0 {
        Err(format!("{}: out of stack", what()))
    } else {
        lua_rawgeti(t, LUA_REGISTRYINDEX, rf);
        args.push(t, map);
        let outer_frame = to.host().frame.take();
        let outer_caller = to.host().called_by.replace(who.name);
        let run = || to.exec_on(t, &mut *eng, args.len(), LUA_MULTRET);
        // A frame's budget counts this for `to`. A call while the caller loads is not
        // in any frame.
        let ran = if (*from).loading {
            let ran = run();
            ended = Instant::now();
            ran
        } else {
            let pause: *const gs_mod::PauseHandle = &to.host().pause;
            let (ran, at) = (*pause).time(began, run);
            ended = at;
            ran
        };
        to.host().frame = outer_frame;
        to.host().called_by = outer_caller;
        ran.map_err(|fault| {
            let what = what();
            let said = match &fault {
                Fault::Deadline => "it ran past its deadline and is paused".to_string(),
                Fault::Error(m) => m.chars().take(512).collect(),
            };
            to.fault(&what, fault);
            format!("{what}: {said}")
        })
    };
    to.host().long = long;

    ((*from).suspended, (*from).out) = (outer_suspended, outer_out);
    if armed {
        watchdog::resume(who.own.guard(), l, ended);
    }
    calls.store(depth, Relaxed);
    (*from).lent_time += ended.saturating_duration_since(began);
    let result = ran.and_then(|()| {
        Values::new(t, base + 1, lua_gettop(t), map)
            .and_then(|results| take(&results))
            .map_err(|e| format!("{}: the answer: {e}", what()))
    });
    if t != l || result.is_err() {
        lua_settop(t, base);
    }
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

/// A name in a message.
fn shown(name: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(name)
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
        data.addon.peers.changed();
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

/// Finds the function `name` of the library `lib` for the plugin `who`.
///
/// SAFETY: as for [`caller`], of the same state.
unsafe fn find_function(
    host: *mut HostState,
    who: &Caller<'_>,
    lib: &[u8],
    name: &[u8],
) -> Result<(&'static str, Arc<Runtime>, c_int), String> {
    let at = who.peers.changes.load(Relaxed);
    if let Some(f) = (*host).found.functions.get(&place(name)) {
        if f.at == at && f.name.as_bytes() == name && f.lib.as_bytes() == lib {
            if let Some(rt) = f.rt.upgrade() {
                return Ok((f.provider, rt, f.rf));
            }
        }
    }
    let at_place = place(name);
    let (lib, name) = (name_of(lib, "use")?, name_of(name, "use")?);
    let (provider, rt) = match who.peers.provider(&lib, who.name) {
        Some(found) => found,
        None => match (*host).runtime.upgrade() {
            Some(own) if (*host).provided.contains_key(&lib) => (who.name, own),
            _ => {
                return Err(format!(
                    "hl.use {lib}.{name}: no running plugin offers {lib}"
                ))
            }
        },
    };
    let Some(rf) = rt.host().provided[&lib].get(&name).copied() else {
        // A paused plugin says so first.
        let why = if rt.host().pause.paused() {
            "is paused"
        } else {
            "has no such function"
        };
        return Err(format!("hl.use {lib}.{name}: {provider} {why}"));
    };
    let function = Function {
        lib,
        name,
        at,
        provider,
        rt: Arc::downgrade(&rt),
        rf,
    };
    (*host).found.functions.insert(at_place, function);
    Ok((provider, rt, rf))
}

/// `call(library, function, ...)`: what the function returns.
unsafe extern "C-unwind" fn call(l: *mut lua_State) -> lua_Ret {
    open(l, |host, l| {
        let who = caller(host, "use")?;
        let (lib, name) = (arg_bytes(l, 1)?, arg_bytes(l, 2)?);
        let (provider, rt, rf) = find_function(host, &who, lib, name)?;
        let what = || format!("hl.use {}.{}", shown(lib), shown(name));
        if rt.host().pause.paused() {
            return Err(format!("{}: {provider} is paused", what()));
        }
        let args =
            Values::new(l, 3, lua_gettop(l), who.map).map_err(|e| format!("{}: {e}", what()))?;
        cross(host, &who, &rt, rf, &args, &what, |results| {
            if lua_checkstack(l, results.len() + 4) == 0 {
                return Err("too many results".to_string());
            }
            results.push(l, who.map);
            Ok(results.len())
        })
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
        crate::life::managed(host, "on_event")?
            .addon
            .peers
            .changed();
        Ok(0)
    })
}

/// The listeners of `event`, as the plugin `who` calls them.
///
/// SAFETY: as for [`caller`], of the same state.
unsafe fn find_listeners(
    host: *mut HostState,
    who: &Caller<'_>,
    event: &[u8],
) -> Result<Arc<[Heard]>, String> {
    let at = who.peers.changes.load(Relaxed);
    if let Some(e) = (*host).found.events.get(&place(event)) {
        if e.at == at && e.name.as_bytes() == event {
            return Ok(Arc::clone(&e.order));
        }
    }
    let at_place = place(event);
    let event = name_of(event, "event")?;
    let mut peers = who.peers.running();
    // A plugin that is loading is not in the list yet, and hears itself.
    if let Some(own) = (*host).runtime.upgrade() {
        match peers.iter_mut().find(|(name, _)| *name == who.name) {
            Some(peer) => peer.1 = own,
            None => peers.push((who.name, own)),
        }
    }
    let mut order = Vec::new();
    for (name, rt) in &peers {
        for h in rt.host().hearing.iter().filter(|h| h.event == event) {
            let rt = Arc::downgrade(rt);
            order.push((h.priority, Heard { name, rt, rf: h.rf }));
        }
    }
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    let order: Arc<[Heard]> = order.into_iter().map(|(_, heard)| heard).collect();
    let event = Event {
        name: event,
        at,
        order: Arc::clone(&order),
    };
    (*host).found.events.insert(at_place, event);
    Ok(order)
}

/// `fire(event, can_stop, ...)`: the answers, each with its plugin, and whether a
/// listener stopped the event.
unsafe extern "C-unwind" fn fire(l: *mut lua_State) -> lua_Ret {
    open(l, |host, l| {
        let who = caller(host, "event")?;
        let event = arg_bytes(l, 1)?;
        let can_stop = lua_toboolean(l, 2) != 0;
        let order = find_listeners(host, &who, event)?;
        let args = Values::new(l, 3, lua_gettop(l), who.map)
            .map_err(|e| format!("hl.event {}: {e}", shown(event)))?;
        if lua_checkstack(l, 8) == 0 {
            return Err("out of stack".to_string());
        }
        // The table of the answers takes this place when there is one.
        lua_pushnil(l);
        let answers = lua_gettop(l);
        let (mut count, mut stopped) = (0, false);
        for heard in order.iter() {
            let Some(rt) = heard.rt.upgrade() else {
                continue;
            };
            if rt.host().pause.paused() {
                continue;
            }
            let what = || format!("event {} of {}", shown(event), heard.name);
            let took = cross(host, &who, &rt, heard.rf, &args, &what, |results| {
                let mut at = results.first;
                let stop = &crate::api::BLOCK as *const u8 as *mut c_void;
                if lua_type(results.l, at) == LUA_TLIGHTUSERDATA
                    && lua_touserdata(results.l, at) == stop
                {
                    stopped = can_stop;
                    at += 1;
                }
                if at > results.last || lua_type(results.l, at) == LUA_TNIL {
                    return Ok(());
                }
                if lua_checkstack(l, 8) == 0 {
                    return Err("out of stack".to_string());
                }
                let value = Values::new(results.l, at, at, results.map)?;
                if count == 0 {
                    lua_createtable(l, 1, 0);
                    lua_replace(l, answers);
                }
                lua_createtable(l, 0, 2);
                push_bytes(l, &heard.name.raw());
                lua_setfield(l, -2, c"plugin".as_ptr());
                value.push(l, who.map);
                lua_setfield(l, -2, c"value".as_ptr());
                count += 1;
                lua_rawseti(l, answers, count);
                Ok(())
            });
            lua_settop(l, answers);
            if let Err(e) = took {
                let log = &rt.host().log;
                log(
                    Level::Error,
                    &format!("tinyhlds: script {}: {e}", heard.name),
                );
            }
            if stopped {
                break;
            }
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
            let other: &HostState = if *name == data.name {
                &*host
            } else {
                rt.host()
            };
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
