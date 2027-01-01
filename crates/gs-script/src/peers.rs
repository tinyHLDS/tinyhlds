//! What plugins do together: `hl.provide` and `hl.use`, `hl.event`, `hl.shared` and the
//! list of plugins. Each plugin has a Lua state of its own, so a value crosses from one
//! to the other as plain [`Data`].

use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::ffi::{c_int, c_void, CStr};
use std::mem::MaybeUninit;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};

use gs_engine::log::Level;
use gs_mod::Moment;
use luajit_sys::watchdog;
use luajit_sys::*;

use crate::api::{arg_bytes, guarded_by, guarded_raw};
use crate::fast::{
    Plain, KIND_FALSE, KIND_NIL, KIND_NUMBER, KIND_TEXT, KIND_TRUE, MAX_PLAIN, MAX_PLAIN_TEXT,
};
use crate::hub::lock;
use crate::manager::PluginData;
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
const MAX_LENT_NS: u64 = 50_000_000;
const MAX_LIBRARIES: usize = 16;
const MAX_FUNCTIONS: usize = 128;
const MAX_LISTENERS: usize = 256;
const MAX_SHARED: usize = 1024;
const MAX_SHARED_BYTES: usize = 16 * 1024;
const MAX_NAME: usize = 64;

/// The libraries a plugin offers: functions by name.
pub(crate) type Provided = BTreeMap<String, BTreeMap<String, Offered>>;

/// A function for other plugins, as registry references of its state.
#[derive(Clone, Copy)]
pub(crate) struct Offered {
    rf: c_int,
    /// The function of `serve.lua` in front of it, 0 without compiled code.
    quick: c_int,
}

impl Offered {
    /// Takes the function on top of the stack. The four values at `tools` are what
    /// `serve.lua` needs, or nil.
    ///
    /// SAFETY: `l` is a running state.
    unsafe fn new(l: *mut lua_State, tools: c_int) -> Result<Offered, String> {
        let mut quick = 0;
        if lua_isfunction(l, tools) {
            if lua_checkstack(l, 8) == 0 {
                return Err("out of stack".to_string());
            }
            let top = lua_gettop(l);
            if crate::vm::load_built_in(l, include_str!("serve.lua")) {
                lua_pushvalue(l, top);
                for i in 0..4 {
                    lua_pushvalue(l, tools + i);
                }
                if lua_pcall(l, 5, 1, 0) == 0 {
                    quick = luaL_ref(l, LUA_REGISTRYINDEX);
                }
            }
            lua_settop(l, top);
        }
        let rf = luaL_ref(l, LUA_REGISTRYINDEX);
        Ok(Offered { rf, quick })
    }
}

pub(crate) struct Listener {
    event: String,
    priority: f64,
    offered: Offered,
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

/// Copies the values of `from` from `first` to `last` onto `to` when none is a table or a
/// handle, which most are not. False, and nothing on `to`, otherwise.
///
/// SAFETY: both are running states, and `to` has room for the values.
#[inline]
unsafe fn copy(from: *mut lua_State, first: c_int, last: c_int, to: *mut lua_State) -> bool {
    let mut left = MAX_BYTES;
    for i in first..=last {
        match lua_type(from, i) {
            LUA_TNUMBER => lua_pushnumber(to, lua_tonumberx(from, i, std::ptr::null_mut())),
            LUA_TNIL => lua_pushnil(to),
            LUA_TBOOLEAN => lua_pushboolean(to, lua_toboolean(from, i)),
            LUA_TSTRING => {
                let mut n = 0;
                let p = lua_tolstring(from, i, &mut n);
                if n > left {
                    lua_settop(to, first - i - 1);
                    return false;
                }
                left -= n;
                lua_pushlstring(to, p, n);
            }
            _ => {
                lua_settop(to, first - i - 1);
                return false;
            }
        }
    }
    true
}

/// Copies the values, of any kind, to another state. `map` and `to_map` are the map counts
/// of the two.
///
/// SAFETY: as for [`copy`].
#[inline]
unsafe fn pass(
    from: *mut lua_State,
    first: c_int,
    last: c_int,
    map: u32,
    to: *mut lua_State,
    to_map: u32,
) -> Result<(), String> {
    if !copy(from, first, last, to) {
        Values::new(from, first, last, map)?.push(to, to_map);
    }
    Ok(())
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

    pub(crate) fn changed(&self) {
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

/// Where the listeners of the events a plugin fires are. A new event takes the place of
/// another one.
#[derive(Default)]
pub(crate) struct Found {
    /// By place, as many as [`PLACES`] once there is one.
    events: Vec<Option<Event>>,
    last: u64,
}

/// How many events [`Found`] keeps.
const PLACES: usize = 64;

/// What `Peers::changes` never is.
const NEVER: u64 = u64::MAX;

/// A function of another plugin, kept in the Lua function that calls it. It holds while
/// `Peers::changes` stands at `at`: a state that closes counts as a change, and none closes
/// while a script runs.
#[derive(Clone, Copy)]
struct Function {
    host: *mut HostState,
    at: u64,
    provider: &'static str,
    rt: *const Runtime,
    offered: Offered,
}

/// Where an event was in [`Found`], kept in the Lua function that fires it.
#[derive(Clone, Copy)]
struct Spot {
    host: *mut HostState,
    place: usize,
    id: u64,
}

struct Event {
    id: u64,
    at: u64,
    /// The higher priority first; equal ones in the order of the plugins.
    order: Rc<[Heard]>,
}

struct Heard {
    name: &'static str,
    /// Holds like that of [`Function`].
    rt: *const Runtime,
    offered: Offered,
}

struct Caller<'a> {
    data: &'a PluginData,
    peers: &'a Peers,
    own: &'a Runtime,
}

/// None when the state is no plugin's, or stops: see [`no_caller`].
///
/// SAFETY: `host` is the box of the calling state, whose runtime runs and so outlives the
/// call that asks. No borrow of the box outlives this.
#[inline]
unsafe fn caller<'a>(host: *mut HostState) -> Option<Caller<'a>> {
    let host = &*host;
    let data = &*Arc::as_ptr(host.data.as_ref()?);
    (host.runtime.strong_count() != 0).then(|| Caller {
        data,
        peers: &(*Arc::as_ptr(&data.addon)).peers,
        own: &*host.runtime.as_ptr(),
    })
}

/// SAFETY: as for [`caller`].
#[cold]
unsafe fn no_caller(host: *mut HostState, what: &str) -> String {
    match crate::life::managed(&*host, what) {
        Err(e) => e,
        Ok(_) => format!("hl.{what}: the plugin is stopping"),
    }
}

/// Calls the function `rf` of `to` with the `count` arguments that `give` pushes, on behalf
/// of the state of `from`, which runs on the thread `l`. Gives its results to `take`: their
/// thread, the first and the last. The deadline of `from` stands still meanwhile, and `to`
/// runs under its own. When both run on one thread, what `take` pushed stays above the
/// results.
///
/// SAFETY: `from` is the box of the calling state, `l` the thread that runs it, and no
/// borrow of any state's box is held by the caller.
#[inline]
#[allow(clippy::too_many_arguments)]
unsafe fn cross<T>(
    from: *mut HostState,
    l: *mut lua_State,
    who: &Caller<'_>,
    to: &Runtime,
    rf: c_int,
    count: c_int,
    give: impl FnOnce(*mut lua_State, u32) -> Result<(), String>,
    what: &dyn Fn() -> String,
    take: impl FnOnce(*mut lua_State, c_int, c_int) -> Result<T, String>,
) -> Result<T, String> {
    if (*from).lent_ns > MAX_LENT_NS {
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
    let began = Moment::now();
    let armed = watchdog::suspend(who.own.guard());
    let (outer_waits, outer_out) = ((*from).waits_since, (*from).out);
    ((*from).waits_since, (*from).out) = (armed.then_some(began), Some(l));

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
    let ready = if lua_checkstack(t, count + 8) == 0 {
        Err("out of stack".to_string())
    } else {
        lua_rawgeti(t, LUA_REGISTRYINDEX, rf);
        give(t, map)
    };
    let ran = if let Err(e) = ready {
        Err(format!("{}: {e}", what()))
    } else {
        let outer_frame = to.host().frame.take();
        let outer_caller = to.host().called_by.replace(who.data.name);
        let run = || to.exec_on(t, &mut *eng, count, LUA_MULTRET);
        // A frame's budget counts this for `to`. A call while the caller loads is not
        // in any frame.
        let ran = if (*from).loading {
            let ran = run();
            ended = Moment::now();
            ran
        } else {
            let pause: *const gs_mod::PauseHandle = &to.host().pause;
            let (ran, at) = (*pause).time(began, run);
            ended = at;
            ran
        };
        to.host().frame = outer_frame;
        to.host().called_by = outer_caller;
        ran.map_err(|fault| ended_badly(to, what(), fault))
    };
    to.host().long = long;

    // A callback into the caller ran on the caller's own time, and began the wait anew.
    let spent = ended.nanos_since(began);
    if let Some(since) = (*from).waits_since {
        let waited = if since == began {
            spent
        } else {
            ended.nanos_since(since)
        };
        watchdog::resume(who.own.guard(), waited);
    }
    ((*from).waits_since, (*from).out) = (outer_waits, outer_out);
    calls.store(depth, Relaxed);
    (*from).lent_ns += spent;
    let result = ran.and_then(|()| {
        take(t, base + 1, lua_gettop(t)).map_err(|e| format!("{}: the answer: {e}", what()))
    });
    if t != l || result.is_err() {
        lua_settop(t, base);
    }
    result
}

/// The arguments of `l` from `first` to `last`, at most [`MAX_PLAIN`], for a call through
/// memory. None when one is not plain. The texts belong to `l`.
///
/// SAFETY: `l` is a running state with values up to `last`.
#[inline]
unsafe fn plain(l: *mut lua_State, first: c_int, last: c_int, to: &mut Plain) -> bool {
    for (i, at) in (first..=last).enumerate() {
        to.kinds[i] = match lua_type(l, at) {
            LUA_TNUMBER => {
                to.numbers[i] = lua_tonumberx(l, at, std::ptr::null_mut());
                KIND_NUMBER
            }
            LUA_TNIL => KIND_NIL,
            LUA_TBOOLEAN if lua_toboolean(l, at) != 0 => KIND_TRUE,
            LUA_TBOOLEAN => KIND_FALSE,
            LUA_TSTRING => {
                let mut len = 0;
                to.texts[i] = lua_tolstring(l, at, &mut len) as *const u8;
                if len > MAX_PLAIN_TEXT {
                    return false;
                }
                to.lens[i] = len as c_int;
                KIND_TEXT
            }
            _ => return false,
        };
    }
    to.count = last - first + 1;
    true
}

/// Pushes the value `i` of `from`.
///
/// SAFETY: `l` is a running state with room for it, and the texts of `from` are alive.
#[inline]
unsafe fn push_plain(l: *mut lua_State, from: &Plain, i: usize) {
    match from.kinds[i] {
        KIND_NUMBER => lua_pushnumber(l, from.numbers[i]),
        KIND_TEXT => {
            lua_pushlstring(l, from.texts[i] as *const _, from.lens[i] as usize);
        }
        KIND_NIL => lua_pushnil(l),
        kind => lua_pushboolean(l, c_int::from(kind == KIND_TRUE)),
    }
}

/// Pushes the arguments that `fast.lua` left in memory. The stack has them otherwise.
///
/// SAFETY: `l` is a running state with room for them.
unsafe fn push_all(l: *mut lua_State, sent: &Plain) {
    for i in 0..sent.count.max(0) as usize {
        push_plain(l, sent, i);
    }
}

/// Copies the arguments to `to`, from `sent` or from the stack, where the first is at
/// `first`. False for others than a few plain ones.
///
/// SAFETY: as for [`plain`].
#[inline]
unsafe fn arguments(l: *mut lua_State, first: c_int, sent: &Plain, to: &mut Plain) -> bool {
    if sent.count >= 0 {
        sent.copy_to(to);
        return true;
    }
    let last = lua_gettop(l);
    last - first < MAX_PLAIN as c_int && plain(l, first, last, to)
}

/// What [`cross`] does, for plain arguments in memory and a plugin that runs nothing, which
/// most calls are: [`quick_ready`] says so. The results are in `Out::plain` of `to`, or on
/// its stack when the count there is -1.
///
/// SAFETY: as for [`cross`].
#[inline]
unsafe fn quick(
    from: *mut HostState,
    l: *mut lua_State,
    who: &Caller<'_>,
    to: &Runtime,
    rf: c_int,
    args: impl FnOnce(&mut Plain) -> bool,
) -> Option<Result<(), Fault>> {
    let host: *mut HostState = to.host();
    let (eng, calls) = ((*from).eng?, &who.peers.calls);
    let depth = calls.load(Relaxed);
    if rf == 0
        || (*host).eng.is_some()
        || (*from).loading
        || (*from).long.is_some()
        || (*from).lent_ns > MAX_LENT_NS
        || depth >= MAX_CALLS
        || !args(&mut (*host).fast.plain)
    {
        return None;
    }
    calls.store(depth + 1, Relaxed);
    let began = Moment::now();
    let armed = watchdog::suspend(who.own.guard());
    let (outer_waits, outer_out) = ((*from).waits_since, (*from).out);
    ((*from).waits_since, (*from).out) = (armed.then_some(began), Some(l));
    let outer_caller = (*host).called_by.replace(who.data.name);
    lua_rawgeti(to.l, LUA_REGISTRYINDEX, rf);
    let (ran, ended) = (*host).pause.time(began, || to.exec_idle(eng, 0));
    (*host).called_by = outer_caller;
    let spent = ended.nanos_since(began);
    if let Some(since) = (*from).waits_since {
        // As in `cross`.
        let waited = if since == began {
            spent
        } else {
            ended.nanos_since(since)
        };
        watchdog::resume(who.own.guard(), waited);
    }
    ((*from).waits_since, (*from).out) = (outer_waits, outer_out);
    calls.store(depth, Relaxed);
    (*from).lent_ns += spent;
    Some(ran)
}

/// Ends the running of `to` that failed, and says what went wrong in `what`.
#[cold]
fn ended_badly(to: &Runtime, what: String, fault: Fault) -> String {
    let said = match &fault {
        Fault::Deadline => "it ran past its deadline and is paused".to_string(),
        Fault::Error(m) => m.chars().take(512).collect(),
    };
    to.fault(&what, fault);
    format!("{what}: {said}")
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
        lua_settop(l, 6);
        lua_pushnil(l);
        while lua_next(l, 2) != 0 {
            if lua_type(l, 7) != LUA_TSTRING || !lua_isfunction(l, 8) {
                return Err("hl.provide takes functions by name".to_string());
            }
            if functions.len() >= MAX_FUNCTIONS {
                return Err(format!("hl.provide: at most {MAX_FUNCTIONS} functions"));
            }
            let name = name_of(arg_bytes(l, 7)?, "provide")?;
            functions.insert(name, Offered::new(l, 3)?);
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
#[cold]
unsafe fn find_function(
    host: *mut HostState,
    who: &Caller<'_>,
    lib: &[u8],
    name: &[u8],
) -> Result<Function, String> {
    let at = who.peers.changes.load(Relaxed);
    let (lib, name) = (name_of(lib, "use")?, name_of(name, "use")?);
    let (provider, rt) = match who.peers.provider(&lib, who.data.name) {
        Some(found) => found,
        None => match (*host).runtime.upgrade() {
            Some(own) if (*host).provided.contains_key(&lib) => (who.data.name, own),
            _ => {
                return Err(format!(
                    "hl.use {lib}.{name}: no running plugin offers {lib}"
                ))
            }
        },
    };
    let Some(offered) = rt.host().provided[&lib].get(&name).copied() else {
        // A paused plugin says so first.
        let why = if rt.host().pause.paused() {
            "is paused"
        } else {
            "has no such function"
        };
        return Err(format!("hl.use {lib}.{name}: {provider} {why}"));
    };
    Ok(Function {
        host,
        at,
        provider,
        rt: Arc::as_ptr(&rt),
        offered,
    })
}

/// `func(library, function)`: the Lua function that calls it.
unsafe extern "C-unwind" fn func(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let name = arg_bytes(l, 1).and_then(|_| arg_bytes(l, 2));
        name.map_err(|_| "hl.use: the name of a function is expected".to_string())?;
        lua_settop(l, 2);
        let kept = lua_newuserdata(l, size_of::<Function>()) as *mut Function;
        kept.write(Function {
            host,
            at: NEVER,
            provider: "",
            rt: std::ptr::null(),
            offered: Offered { rf: 0, quick: 0 },
        });
        lua_insert(l, 1);
        lua_pushcclosure(l, call, 3);
        Ok(1)
    })
}

/// `library.function(...)`: what the function returns. The upvalues are those of [`func`].
unsafe extern "C-unwind" fn call(l: *mut lua_State) -> lua_Ret {
    // A call into another plugin may come back here, so no borrow of the box is held.
    let kept = lua_touserdata(l, lua_upvalueindex(1)) as *mut Function;
    guarded_by(l, || {
        let host = (*kept).host;
        let Some(who) = caller(host) else {
            return Err(no_caller(host, "use"));
        };
        if (*kept).at != who.peers.changes.load(Relaxed) {
            let (lib, name) = called(l);
            *kept = find_function(host, &who, lib, name)?;
        }
        let rt = (*kept).rt;
        if (*rt).host().pause.paused() {
            return Err(format!("{}: {} is paused", call_of(l), (*kept).provider));
        }
        let sent = &raw const (*host).fast.plain;
        let ran = quick(host, l, &who, &*rt, (*kept).offered.quick, |to| {
            arguments(l, 1, &*sent, to)
        });
        if let Some(Ok(())) = ran {
            let answer = &(*rt).host().fast.plain;
            if answer.count >= 0 {
                for i in 0..answer.count as usize {
                    push_plain(l, answer, i);
                }
                return Ok(answer.count);
            }
        }
        call_fully(l, &who, *kept, ran)
    })
}

/// The library and the function that [`call`] calls.
///
/// SAFETY: as there.
unsafe fn called<'a>(l: *mut lua_State) -> (&'a [u8], &'a [u8]) {
    let name = |i| arg_bytes(l, lua_upvalueindex(i)).unwrap_or_default();
    (name(2), name(3))
}

/// The function that [`call`] calls, in a message.
///
/// SAFETY: as there.
unsafe fn call_of(l: *mut lua_State) -> String {
    let (lib, name) = called(l);
    format!("hl.use {}.{}", shown(lib), shown(name))
}

/// The rest of [`call`] after what [`quick`] gave, unless that was plain results. It is apart,
/// so that the usual case is short.
///
/// SAFETY: as there.
#[cold]
#[inline(never)]
unsafe fn call_fully(
    l: *mut lua_State,
    who: &Caller<'_>,
    to: Function,
    ran: Option<Result<(), Fault>>,
) -> Result<c_int, String> {
    let (host, rt) = (to.host, &*to.rt);
    let take = |t, first, last| {
        let count = last - first + 1;
        if lua_checkstack(l, count + 4) == 0 {
            return Err("too many results".to_string());
        }
        pass(t, first, last, rt.host().map_serial, l, (*host).map_serial)?;
        Ok(count)
    };
    match ran {
        None => {
            push_all(l, &(*host).fast.plain);
            let count = lua_gettop(l);
            let give = |t, map| pass(l, 1, count, (*host).map_serial, t, map);
            let what = || call_of(l);
            cross(host, l, who, rt, to.offered.rf, count, give, &what, take)
        }
        Some(Err(fault)) => Err(ended_badly(rt, call_of(l), fault)),
        Some(Ok(())) => {
            let taken = take(rt.l, 1, lua_gettop(rt.l));
            lua_settop(rt.l, 0);
            taken.map_err(|e| format!("{}: the answer: {e}", call_of(l)))
        }
    }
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
        lua_settop(l, 7);
        lua_pushvalue(l, 3);
        host.hearing.push(Listener {
            event,
            priority,
            offered: Offered::new(l, 4)?,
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
#[cold]
unsafe fn find_listeners(
    host: *mut HostState,
    who: &Caller<'_>,
    event: &[u8],
    spot: *mut Spot,
) -> Result<Rc<[Heard]>, String> {
    let at = who.peers.changes.load(Relaxed);
    let event = name_of(event, "event")?;
    let mut peers = who.peers.running();
    // A plugin that is loading is not in the list yet, and hears itself.
    if let Some(own) = (*host).runtime.upgrade() {
        match peers.iter_mut().find(|(name, _)| *name == who.data.name) {
            Some(peer) => peer.1 = own,
            None => peers.push((who.data.name, own)),
        }
    }
    let mut order = Vec::new();
    for (name, rt) in &peers {
        for h in rt.host().hearing.iter().filter(|h| h.event == event) {
            let rt = Arc::as_ptr(rt);
            order.push((
                h.priority,
                Heard {
                    name,
                    rt,
                    offered: h.offered,
                },
            ));
        }
    }
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    let order: Rc<[Heard]> = order.into_iter().map(|(_, heard)| heard).collect();
    let found = &mut (*host).found;
    found.last += 1;
    let id = found.last;
    // One that was found before keeps its place.
    if (*spot).id == 0 {
        (*spot).place = id as usize % PLACES;
    }
    (*spot).id = id;
    let kept = Event {
        id,
        at,
        order: Rc::clone(&order),
    };
    if found.events.is_empty() {
        found.events.resize_with(PLACES, || None);
    }
    found.events[(*spot).place] = Some(kept);
    Ok(order)
}

/// `caster(event, can_stop)`: the Lua function that fires the event.
unsafe extern "C-unwind" fn caster(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        arg_bytes(l, 1)?;
        lua_settop(l, 2);
        let spot = lua_newuserdata(l, size_of::<Spot>()) as *mut Spot;
        spot.write(Spot {
            host,
            place: 0,
            id: 0,
        });
        lua_insert(l, 1);
        lua_pushcclosure(l, fire, 3);
        Ok(1)
    })
}

/// `event:fire(...)`: the answers, each with its plugin, and whether a listener stopped the
/// event. The upvalues are those of [`caster`].
unsafe extern "C-unwind" fn fire(l: *mut lua_State) -> lua_Ret {
    let spot = lua_touserdata(l, lua_upvalueindex(1)) as *mut Spot;
    guarded_by(l, || {
        let host = (*spot).host;
        let Some(who) = caller(host) else {
            return Err(no_caller(host, "event"));
        };
        let sent = &raw const (*host).fast.plain;
        if (*sent).count < 0 && lua_type(l, 1) != LUA_TTABLE {
            return Err("hl.event: fire it with event:fire(...)".to_string());
        }
        let changes = who.peers.changes.load(Relaxed);
        let events = &(*host).found.events;
        let order = match events.get((*spot).place) {
            Some(Some(e)) if e.id == (*spot).id && e.at == changes => Rc::clone(&e.order),
            _ => find_listeners(host, &who, fired(l), spot)?,
        };
        // A lone listener takes the arguments from where they are. They are read once for
        // several, and before the first one.
        let mut args = MaybeUninit::<Plain>::uninit();
        let args = match (&*order, (*sent).count) {
            ([] | [_], 0..) => sent,
            _ => {
                let args = args.write(Plain::default());
                match arguments(l, 2, &*sent, args) {
                    true => &raw const *args,
                    false => return fire_fully(l, host, &who, &order),
                }
            }
        };
        // The last value on the stack, above which the answers are.
        let last = match (*sent).count {
            0.. => 0,
            _ => lua_gettop(l),
        };
        let mut answers = Answers::new(l, last);
        for heard in order.iter() {
            let rt = heard.rt;
            if (*rt).host().pause.paused() {
                continue;
            }
            let ran = quick(host, l, &who, &*rt, heard.offered.quick, |to| {
                (*args).copy_to(to);
                true
            });
            if let Some(Ok(())) = ran {
                let answer = &raw const (*rt).host().fast.plain;
                if (*answer).count >= 0 {
                    if (*answer).count > 0 && (*answer).kinds[0] != KIND_NIL {
                        answers.add(heard.name, || push_plain(l, &*answer, 0));
                    }
                    continue;
                }
            }
            let give = |t| push_all(t, &*args);
            heard_fully(host, &who, heard, ran, (*args).count, give, &mut answers);
            if answers.stopped {
                break;
            }
        }
        Ok(answers.give())
    })
}

/// The event that [`fire`] fires.
///
/// SAFETY: as there.
unsafe fn fired<'a>(l: *mut lua_State) -> &'a [u8] {
    arg_bytes(l, lua_upvalueindex(2)).unwrap_or_default()
}

/// The rest of [`fire`] with arguments that are not plain.
///
/// SAFETY: as there.
#[cold]
#[inline(never)]
unsafe fn fire_fully(
    l: *mut lua_State,
    host: *mut HostState,
    who: &Caller<'_>,
    order: &[Heard],
) -> Result<c_int, String> {
    let last = lua_gettop(l);
    let values = Values::new(l, 2, last, (*host).map_serial)
        .map_err(|e| format!("hl.event {}: {e}", shown(fired(l))))?;
    if lua_checkstack(l, 8) == 0 {
        return Err("out of stack".to_string());
    }
    let mut answers = Answers::new(l, last);
    for heard in order {
        if (*heard.rt).host().pause.paused() {
            continue;
        }
        let give = |t| values.push(t, (*heard.rt).host().map_serial);
        heard_fully(host, who, heard, None, last - 1, give, &mut answers);
        if answers.stopped {
            break;
        }
    }
    Ok(answers.give())
}

/// Ends the call of a listener after what [`quick`] gave, unless that was plain results.
/// With None it calls it with the `count` arguments that `give` pushes.
///
/// SAFETY: as for [`fire`].
#[cold]
#[inline(never)]
unsafe fn heard_fully(
    host: *mut HostState,
    who: &Caller<'_>,
    heard: &Heard,
    ran: Option<Result<(), Fault>>,
    count: c_int,
    give: impl FnOnce(*mut lua_State),
    answers: &mut Answers,
) {
    let (l, last) = (answers.l, answers.last);
    let rt = &*heard.rt;
    let what = || format!("event {} of {}", shown(fired(l)), heard.name);
    let mut take = |t, first, last| {
        let mut at = first;
        let stop = &crate::api::BLOCK as *const u8 as *mut c_void;
        if lua_type(t, at) == LUA_TLIGHTUSERDATA && lua_touserdata(t, at) == stop {
            answers.stopped = lua_toboolean(l, lua_upvalueindex(3)) != 0;
            at += 1;
        }
        if at > last || lua_type(t, at) == LUA_TNIL {
            return Ok(());
        }
        if lua_checkstack(l, 8) == 0 {
            return Err("out of stack".to_string());
        }
        let value = Values::new(t, at, at, rt.host().map_serial)?;
        answers.add(heard.name, || value.push(l, (*host).map_serial));
        Ok(())
    };
    let took = match ran {
        None => {
            let give = |t, _| {
                give(t);
                Ok(())
            };
            // The place of the table, as the results may come onto this thread.
            lua_settop(l, last + 1);
            let took = cross(host, l, who, rt, heard.offered.rf, count, give, &what, take);
            lua_settop(l, last + c_int::from(answers.count != 0));
            took
        }
        Some(Err(fault)) => Err(ended_badly(rt, what(), fault)),
        Some(Ok(())) => {
            let taken = take(rt.l, 1, lua_gettop(rt.l));
            lua_settop(rt.l, 0);
            taken.map_err(|e| format!("{}: the answer: {e}", what()))
        }
    };
    if let Err(e) = took {
        let log = &rt.host().log;
        log(
            Level::Error,
            &format!("tinyhlds: script {}: {e}", heard.name),
        );
    }
}

/// What the listeners of an event answered, in a table that is made for the first answer.
struct Answers {
    l: *mut lua_State,
    /// The table comes after this value of the stack.
    last: c_int,
    count: c_int,
    /// A listener answered `hl.BLOCK` and the event can be stopped.
    stopped: bool,
}

impl Answers {
    fn new(l: *mut lua_State, last: c_int) -> Answers {
        Answers {
            l,
            last,
            count: 0,
            stopped: false,
        }
    }

    /// Pushes what [`fire`] returns, and says how many values that is.
    ///
    /// SAFETY: as for [`Answers::add`].
    #[inline]
    unsafe fn give(self) -> c_int {
        if self.count == 0 {
            // A plain `event:fire()` has no use for an empty table.
            if !self.stopped && tinyhlds_results_wanted(self.l) == 0 {
                return 0;
            }
            lua_createtable(self.l, 0, 0);
        }
        lua_pushboolean(self.l, c_int::from(self.stopped));
        2
    }

    /// Adds the value that `value` pushes.
    ///
    /// SAFETY: `l` is a running state with room for eight values.
    unsafe fn add(&mut self, plugin: &str, value: impl FnOnce()) {
        let l = self.l;
        if self.count == 0 {
            lua_createtable(l, 1, 0);
            // With the results of a call on this thread, the place is already there.
            if lua_gettop(l) > self.last + 1 {
                lua_replace(l, self.last + 1);
            }
        }
        lua_createtable(l, 0, 2);
        push_bytes(l, &plugin.raw());
        lua_setfield(l, -2, c"plugin".as_ptr());
        value();
        lua_setfield(l, -2, c"value".as_ptr());
        self.count += 1;
        lua_rawseti(l, self.last + 1, self.count);
    }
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
    (c"func", func),
    (c"caller", caller_name),
    (c"hear", hear),
    (c"caster", caster),
    (c"shared_get", shared_get),
    (c"shared_set", shared_set),
    (c"plugins", plugins),
];
