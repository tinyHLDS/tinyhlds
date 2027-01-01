//! The calls plugins make most, for code that LuaJIT has compiled.
//!
//! A classic Lua C function ends a compiled trace. `fast.lua` puts a small Lua function in
//! front of the ones here, which calls straight into this file through LuaJIT's FFI. It
//! does so only for plain arguments. Everything else, a handle, a wrong type, a missing
//! entity, goes to the C function behind it, so that each message exists once.
//!
//! The FFI library is given to `fast.lua` alone and is in no table a script can reach.
//!
//! Compiled code calls these without leaving its trace, so none of them may run script
//! code: a call that a plugin's hook could intercept asks [`EngineApi::is_plain`] first.

use std::ffi::{c_int, c_void, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

use gs_hooks::actions::Value;
use gs_hooks::gamedata::{self, Kind, Put};
use gs_hooks::surface::{CvarHandle, CvarRef, EngineApi, HostCall, MsgDest};
use gs_proto::text::Text as _;
use luajit_sys::*;

use crate::vm::HostState;

/// The most groups [`regex_match`] gives back.
const MAX_GROUPS: usize = 16;

/// The most entities [`near`] finds.
const MAX_NEAR: usize = 64;

/// How many plain values [`Plain`] holds.
pub(crate) const MAX_PLAIN: usize = 4;

/// The arguments of a call from another plugin, and then its results, where none is a
/// table or a handle: LuaJIT reads and writes them here without a call into its API.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Plain {
    /// -1 for values that are on the stack instead.
    pub(crate) count: c_int,
    /// See `KIND_NIL` and those after it.
    pub(crate) kinds: [c_int; MAX_PLAIN],
    pub(crate) numbers: [f64; MAX_PLAIN],
    pub(crate) texts: [*const u8; MAX_PLAIN],
    pub(crate) lens: [c_int; MAX_PLAIN],
}

impl Default for Plain {
    #[inline]
    fn default() -> Self {
        Plain {
            count: -1,
            kinds: [KIND_NIL; MAX_PLAIN],
            numbers: [0.0; MAX_PLAIN],
            texts: [std::ptr::null(); MAX_PLAIN],
            lens: [0; MAX_PLAIN],
        }
    }
}

impl Plain {
    /// Copies the values one by one: what was just written is read again in the same pieces,
    /// which the processor passes on at once.
    #[inline]
    pub(crate) fn copy_to(&self, to: &mut Plain) {
        to.count = self.count;
        for i in 0..MAX_PLAIN.min(self.count.max(0) as usize) {
            to.kinds[i] = self.kinds[i];
            if self.kinds[i] == KIND_NUMBER {
                to.numbers[i] = self.numbers[i];
            } else if self.kinds[i] == KIND_TEXT {
                (to.texts[i], to.lens[i]) = (self.texts[i], self.lens[i]);
            }
        }
    }
}

pub(crate) const KIND_NIL: c_int = 0;
pub(crate) const KIND_NUMBER: c_int = 1;
pub(crate) const KIND_FALSE: c_int = 2;
pub(crate) const KIND_TRUE: c_int = 3;
pub(crate) const KIND_TEXT: c_int = 4;

/// The longest text in [`Plain`].
pub(crate) const MAX_PLAIN_TEXT: usize = 1 << 18;

/// What a call gives back besides its one result. `fast.lua` declares the same struct.
#[repr(C)]
pub(crate) struct Out {
    pub(crate) plain: Plain,
    pub(crate) n: [f64; 12],
    text: *const u8,
    list: [u8; gamedata::MAX_CLIENTS],
    /// Where the groups of a match start and end, -1 for one that took no part.
    spans: [i32; 2 * MAX_GROUPS],
    ents: [u16; MAX_NEAR],
    /// Holds a text that is no part of the engine's data. Lua does not know of it.
    owned: Vec<u8>,
}

impl Default for Out {
    fn default() -> Self {
        Out {
            plain: Plain::default(),
            n: [0.0; 12],
            text: std::ptr::null(),
            list: [0; gamedata::MAX_CLIENTS],
            spans: [0; 2 * MAX_GROUPS],
            ents: [0; MAX_NEAR],
            owned: Vec::new(),
        }
    }
}

impl Out {
    fn vector(&mut self, at: usize, v: [f32; 3]) {
        for (to, c) in self.n[at..].iter_mut().zip(v) {
            *to = f64::from(c);
        }
    }

    /// Shows `text` to Lua, which copies it before its next call. Returns its length.
    fn text(&mut self, text: &str) -> Option<c_int> {
        let len = match text.raw() {
            std::borrow::Cow::Borrowed(bytes) => {
                self.text = bytes.as_ptr();
                bytes.len()
            }
            std::borrow::Cow::Owned(bytes) => {
                self.owned = bytes;
                self.text = self.owned.as_ptr();
                self.owned.len()
            }
        };
        c_int::try_from(len).ok()
    }
}

/// Runs `body` with the engine of the running call. `or` tells `fast.lua` to ask the C
/// function: with no engine, when `body` has no answer, and after a panic.
///
/// SAFETY: `host` is the box of a state that is running a call.
unsafe fn with<T>(
    host: *mut HostState,
    or: T,
    body: impl FnOnce(&mut dyn EngineApi, &mut Out) -> Option<T>,
) -> T {
    // SAFETY: `eng` is set only for the duration of one call, which holds the borrow, and
    // `out` is a part of the box that nothing else borrows.
    let (eng, out) = unsafe {
        let Some(eng) = (*host).eng else {
            return or;
        };
        (&mut *eng, &mut (*host).fast)
    };
    match catch_unwind(AssertUnwindSafe(|| body(eng, out))) {
        Ok(Some(v)) => v,
        _ => or,
    }
}

/// The bytes of a Lua string that `fast.lua` passed.
///
/// SAFETY: `text` has `len` bytes, and the caller holds the string.
unsafe fn bytes<'a>(text: *const u8, len: c_int) -> Option<&'a [u8]> {
    // SAFETY: as the function asks.
    Some(unsafe { std::slice::from_raw_parts(text, usize::try_from(len).ok()?) })
}

/// The entity number `n` is.
fn ent(n: f64) -> Option<u16> {
    let e = n as u16;
    (f64::from(e) == n).then_some(e)
}

/// The client number `n` is, 0 not among them.
fn client(eng: &dyn EngineApi, n: f64) -> Option<u16> {
    ent(n).filter(|&p| p != 0 && p <= eng.max_clients())
}

fn finite(v: [f64; 3]) -> Option<[f32; 3]> {
    let v = v.map(|c| c as f32);
    v.iter().all(|c| c.is_finite()).then_some(v)
}

unsafe extern "C" fn get_number(host: *mut HostState, e: f64, id: c_int) -> f64 {
    with(host, f64::NAN, |eng, _| {
        gamedata::get_number(eng, ent(e)?, id as usize)
    })
}

unsafe extern "C" fn get_vector(host: *mut HostState, e: f64, id: c_int) -> c_int {
    with(host, 0, |eng, out| {
        out.vector(0, gamedata::get_vector(eng, ent(e)?, id as usize)?);
        Some(1)
    })
}

unsafe extern "C" fn get_text(host: *mut HostState, e: f64, id: c_int) -> c_int {
    with(host, -1, |eng, out| {
        out.text(gamedata::get_text(eng, ent(e)?, id as usize)?)
    })
}

/// Writes a row that is no more than a value: one with a rule runs engine code that a
/// plugin may hook.
unsafe extern "C" fn set_number(host: *mut HostState, e: f64, id: c_int, n: f64) -> c_int {
    with(host, 0, |eng, _| {
        if let Put::Queue(write) = gamedata::put_number(eng, ent(e)?, id as usize, n)? {
            // The write of the game's data waits in the queue, so no script runs here.
            // SAFETY: the box lives as long as the state; this borrow ends here.
            let actions = unsafe { (*host).actions.as_ref() }?;
            actions.queue_write(write).then_some(())?;
        }
        Some(1)
    })
}

unsafe extern "C" fn set_vector(
    host: *mut HostState,
    e: f64,
    id: c_int,
    x: f64,
    y: f64,
    z: f64,
) -> c_int {
    with(host, 0, |eng, _| {
        let v = [x, y, z].map(|c| c as f32);
        gamedata::put_vector(eng, ent(e)?, id as usize, v).map(|()| 1)
    })
}

unsafe extern "C" fn rules_number(host: *mut HostState, id: c_int) -> f64 {
    with(host, f64::NAN, |eng, _| {
        match gamedata::rules_get(eng, id as usize).ok()? {
            Value::Num(n) => Some(f64::from(n)),
            Value::Int(n) => Some(f64::from(n)),
            _ => None,
        }
    })
}

unsafe extern "C" fn time(host: *mut HostState) -> f64 {
    with(host, f64::NAN, |eng, _| Some(f64::from(eng.time())))
}

unsafe extern "C" fn real_time(host: *mut HostState) -> f64 {
    with(host, f64::NAN, |eng, _| Some(eng.real_time()))
}

unsafe extern "C" fn host_frame_time(host: *mut HostState) -> f64 {
    with(host, f64::NAN, |eng, _| Some(eng.host_frame_time()))
}

unsafe extern "C" fn max_clients(host: *mut HostState) -> f64 {
    with(host, f64::NAN, |eng, _| Some(f64::from(eng.max_clients())))
}

unsafe extern "C" fn cvar(host: *mut HostState, handle: f64) -> f64 {
    with(host, f64::NAN, |eng, _| {
        let at = CvarRef::Handle(CvarHandle(handle as u32));
        Some(f64::from(eng.cvar_get_float(at)))
    })
}

unsafe extern "C" fn cvar_text(host: *mut HostState, handle: f64) -> c_int {
    with(host, -1, |eng, out| {
        out.text(eng.cvar_get_string(CvarRef::Handle(CvarHandle(handle as u32))))
    })
}

/// 1 or 0, and -1 for what the C function must look at.
unsafe extern "C" fn valid(host: *mut HostState, e: f64) -> c_int {
    with(host, -1, |eng, _| Some(eng.ent(ent(e)?).is_some().into()))
}

/// The number of a player's connection, 0 for no client, -1 for a number that is none.
unsafe extern "C" fn userid(host: *mut HostState, p: f64) -> c_int {
    with(host, -1, |eng, _| {
        Some(eng.player_userid(client(eng, p)?).max(0))
    })
}

unsafe extern "C" fn user_info(host: *mut HostState, p: f64, key: *const u8, len: c_int) -> c_int {
    with(host, -1, |eng, out| {
        let p = client(eng, p)?;
        // SAFETY: a Lua string of `len` bytes, which the caller holds.
        let value = eng.info_bytes(p, unsafe { bytes(key, len) }?)?;
        out.text = value.as_ptr();
        c_int::try_from(value.len()).ok()
    })
}

/// The players of `hl.players`: `alive` is 1 or 0, `team` the number of one, `connecting`
/// 1 to have those that are not in the game yet; -1 does not ask. Returns their count.
unsafe extern "C" fn players(
    host: *mut HostState,
    alive: c_int,
    team: c_int,
    connecting: c_int,
) -> c_int {
    with(host, -1, |eng, out| {
        let ask = gamedata::Players {
            alive: (alive != -1).then_some(alive == 1),
            team: (team != -1).then_some(team),
            connecting: connecting == 1,
        };
        Some(eng.players(&ask, &mut out.list) as c_int)
    })
}

/// The direction an entity's view points in.
unsafe extern "C" fn forward(host: *mut HostState, e: f64) -> c_int {
    with(host, 0, |eng, out| {
        let angles = eng.ent(ent(e)?)?.v_angle;
        finite(angles.map(f64::from))?;
        out.vector(0, gs_bsp::mathlib::angle_vectors(angles)[0]);
        Some(1)
    })
}

/// The first line of `hl.trace`. `ignore` is -1 for none.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn trace(
    host: *mut HostState,
    x: f64,
    y: f64,
    z: f64,
    to_x: f64,
    to_y: f64,
    to_z: f64,
    flags: c_int,
    ignore: f64,
) -> c_int {
    with(host, 0, |eng, out| {
        if !eng.is_plain(HostCall::TraceLine) {
            return None;
        }
        let (from, to) = (finite([x, y, z])?, finite([to_x, to_y, to_z])?);
        let ignore = if ignore == -1.0 {
            None
        } else {
            let e = ent(ignore)?;
            eng.ent(e)?;
            Some(e)
        };
        let t = eng.trace_line(from, to, flags, ignore);
        out.vector(0, t.end_pos);
        out.vector(3, t.plane_normal);
        out.n[6] = f64::from(t.fraction);
        out.n[7] = f64::from(t.plane_dist);
        out.n[8] = f64::from(t.hit);
        out.n[9] = f64::from(t.hitgroup);
        let bits = [t.start_solid, t.all_solid, t.in_open, t.in_water];
        out.n[10] = f64::from((0..4).map(|i| i32::from(bits[i]) << i).sum::<i32>());
        Some(1)
    })
}

/// The entities near a point, in `Out::ents`: their count, -1 for what `hl.find` must do.
unsafe extern "C" fn near(host: *mut HostState, x: f64, y: f64, z: f64, radius: f64) -> c_int {
    with(host, -1, |eng, out| {
        if !eng.is_plain(HostCall::Near) {
            return None;
        }
        let [radius, ..] = finite([radius, 0.0, 0.0])?;
        let found = eng.entities_in_sphere(0, finite([x, y, z])?, radius);
        out.ents.get_mut(..found.len())?.copy_from_slice(&found);
        c_int::try_from(found.len()).ok()
    })
}

/// How often the settings of the add-on were read.
unsafe extern "C" fn settings(host: *mut HostState) -> f64 {
    // SAFETY: the box lives as long as the state, and nothing changes `data` in a call.
    let data = unsafe { (*host).data.as_ref() };
    data.map_or(0.0, |d| f64::from(d.addon.settings_read()))
}

/// The contents of a point, 0 when the C function must say: no contents are 0.
unsafe extern "C" fn contents(host: *mut HostState, x: f64, y: f64, z: f64) -> c_int {
    with(host, 0, |eng, _| {
        if !eng.is_plain(HostCall::PointContents) {
            return None;
        }
        Some(eng.point_contents(finite([x, y, z])?))
    })
}

/// The bytes of the numbers `n` of a message, as `encode` of `messages.lua` makes them.
/// None for a number that does not fit.
fn encode(codes: &[u8], n: &[f64], out: &mut [u8]) -> Option<usize> {
    let mut len = 0;
    for (code, &v) in codes.iter().zip(n) {
        let (v, size, range) = match code {
            b'b' => (v, 1, 0.0..=255.0),
            b'c' => (v, 1, -128.0..=127.0),
            b's' => (v, 2, -32768.0..=65535.0),
            b'l' => (v, 4, -2147483648.0..=4294967295.0),
            b'e' => (v, 2, 0.0..=32767.0),
            b'C' => ((v * 8.0).floor(), 2, -32768.0..=65535.0),
            b'a' => (
                (v * 256.0 / 360.0).floor().rem_euclid(256.0),
                1,
                0.0..=255.0,
            ),
            _ => return None,
        };
        if !range.contains(&v) || v.fract() != 0.0 {
            return None;
        }
        out.get_mut(len..len + size)?
            .copy_from_slice(&(v as i64).to_le_bytes()[..size]);
        len += size;
    }
    Some(len)
}

/// Sends the user message `kind` of the numbers in `Out::n`, as `core.send` does without
/// options. `size` is that of the message, -1 for any. 1 when sent, 0 when `p` is gone, -1
/// for what `core.send` must do.
unsafe extern "C" fn message(
    host: *mut HostState,
    p: f64,
    kind: c_int,
    codes: *const u8,
    count: c_int,
    size: c_int,
) -> c_int {
    with(host, -1, |eng, out| {
        let kind = u8::try_from(kind).ok()?;
        if !eng.is_plain(HostCall::Message(kind)) {
            return None;
        }
        let dest = if p == 0.0 {
            MsgDest::All
        } else {
            MsgDest::One(client(eng, p)?)
        };
        // SAFETY: a Lua string of `count` bytes, which the caller holds.
        let codes = unsafe { bytes(codes, count) }?;
        let mut body = [0; 48];
        let len = encode(codes, out.n.get(..codes.len())?, &mut body)?;
        if size != -1 && usize::try_from(size) != Ok(len) {
            return None;
        }
        if let MsgDest::One(p) = dest {
            if eng.player_userid(p) <= 0 {
                return Some(0);
            }
        }
        eng.message(dest, kind, &body[..len]);
        Some(1)
    })
}

/// The match of a compiled expression in `text` from the byte `start`: the count of its
/// groups, with their places in `Out::spans`. 0 for no match, -1 for what the C function
/// must do.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn regex_match(
    host: *mut HostState,
    pattern: *const u8,
    pattern_len: c_int,
    flags: *const u8,
    flags_len: c_int,
    text: *const u8,
    len: c_int,
    start: f64,
) -> c_int {
    let run = || {
        // SAFETY: Lua strings of these lengths, which the caller holds.
        let (pattern, flags, text) = unsafe {
            (
                bytes(pattern, pattern_len)?,
                bytes(flags, flags_len)?,
                bytes(text, len)?,
            )
        };
        // SAFETY: two parts of the box that nothing else borrows during the call.
        let (regexes, out) = unsafe { (&mut (*host).regexes, &mut (*host).fast) };
        regexes.find(pattern, flags, text, start, &mut out.spans)
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Some(count)) => count as c_int,
        _ => -1,
    }
}

/// The functions `fast.lua` finds by name, as addresses.
fn functions() -> [(&'static CStr, *const c_void); 23] {
    [
        (c"get_number", get_number as *const c_void),
        (c"get_vector", get_vector as *const c_void),
        (c"get_text", get_text as *const c_void),
        (c"set_number", set_number as *const c_void),
        (c"set_vector", set_vector as *const c_void),
        (c"rules_number", rules_number as *const c_void),
        (c"time", time as *const c_void),
        (c"real_time", real_time as *const c_void),
        (c"host_frame_time", host_frame_time as *const c_void),
        (c"max_clients", max_clients as *const c_void),
        (c"cvar", cvar as *const c_void),
        (c"cvar_text", cvar_text as *const c_void),
        (c"valid", valid as *const c_void),
        (c"userid", userid as *const c_void),
        (c"user_info", user_info as *const c_void),
        (c"players", players as *const c_void),
        (c"forward", forward as *const c_void),
        (c"trace", trace as *const c_void),
        (c"contents", contents as *const c_void),
        (c"near", near as *const c_void),
        (c"settings", settings as *const c_void),
        (c"message", message as *const c_void),
        (c"regex_match", regex_match as *const c_void),
    ]
}

/// Pushes `{ [name] = id, [id] = id }` and `{ [id] = kind }` of the rows. The kinds are
/// those of `fast.lua`: an entity has two, as the engine's fields use -1 for none and the
/// game's data 0.
unsafe fn push_rows<'a>(
    l: *mut lua_State,
    rows: impl Iterator<Item = (usize, &'a str, Kind)>,
    none: impl Fn(usize) -> f64,
) {
    lua_newtable(l);
    lua_newtable(l);
    for (id, name, kind) in rows {
        lua_pushnumber(l, id as f64);
        lua_rawseti(l, -3, id as c_int);
        crate::life::push_text(l, name);
        lua_pushnumber(l, id as f64);
        lua_rawset(l, -4);
        let kind = match kind {
            Kind::Num | Kind::Int => 1.0,
            Kind::Vec3 => 2.0,
            Kind::Text => 3.0,
            Kind::Ent => none(id),
        };
        lua_pushnumber(l, kind);
        lua_rawseti(l, -2, id as c_int);
    }
}

/// Gives the table on top what `fast.lua` made for the other built-in files. They find it
/// missing without compiled code, and do without.
///
/// SAFETY: `l` is an open state with a table on top.
pub(crate) unsafe fn share(l: *mut lua_State) {
    lua_getfield(l, LUA_REGISTRYINDEX, c"gs_fast".as_ptr());
    if lua_type(l, -1) == LUA_TTABLE {
        for name in [
            c"quick_message",
            c"quick_match",
            c"quick_test",
            c"caller_of",
            c"firer_of",
            c"count",
            c"arg",
            c"answer",
            c"held",
        ] {
            lua_getfield(l, -1, name.as_ptr());
            lua_setfield(l, -3, name.as_ptr());
        }
    }
    lua_pop(l, 1);
}

/// Runs `fast.lua` over the functions of `hl` at `hl` and of `core` at `core`, two
/// absolute indexes. False leaves the message on the stack.
///
/// SAFETY: `l` is an open state, and `host` its box.
pub(crate) unsafe fn install(
    l: *mut lua_State,
    host: *mut HostState,
    hl: c_int,
    core: c_int,
) -> bool {
    const SOURCE: &str = include_str!("fast.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_pushvalue(l, hl);
    lua_pushvalue(l, core);
    lua_pushcfunction(l, luaopen_ffi);
    lua_pushlstring(l, c"ffi".as_ptr(), 3);
    lua_call(l, 1, 1);
    // LuaJIT uses a table of the library that only the library holds, so it must live as
    // long as the state, in the registry, which no script can reach.
    lua_pushvalue(l, -1);
    lua_setfield(l, LUA_REGISTRYINDEX, c"gs_ffi".as_ptr());
    lua_pushvalue(l, core);
    lua_setfield(l, LUA_REGISTRYINDEX, c"gs_fast".as_ptr());
    // `luaopen_ffi` leaves the library among the loaded ones.
    lua_getfield(l, LUA_REGISTRYINDEX, c"_LOADED".as_ptr());
    if lua_type(l, -1) == LUA_TTABLE {
        lua_pushnil(l);
        lua_setfield(l, -2, c"ffi".as_ptr());
    }
    lua_pop(l, 1);
    lua_pushlightuserdata(l, host.cast());
    lua_pushlightuserdata(l, std::ptr::addr_of_mut!((*host).fast).cast());
    // `table.new`, which LuaJIT keeps among the libraries to load.
    lua_getfield(l, LUA_REGISTRYINDEX, c"_PRELOAD".as_ptr());
    lua_getfield(l, -1, c"table.new".as_ptr());
    lua_call(l, 0, 1);
    lua_replace(l, -2);
    lua_newtable(l);
    for (name, f) in functions() {
        lua_pushlightuserdata(l, f.cast_mut());
        lua_setfield(l, -2, name.as_ptr());
    }
    let ids = [0, gamedata::PLAYER_BASE, gamedata::WEAPON_BASE];
    let rows = ids.into_iter().flat_map(|base| {
        (base..).map_while(|id| gamedata::describe(id).map(|(name, kind)| (id, name, kind)))
    });
    push_rows(
        l,
        rows,
        |id| {
            if id < gamedata::PLAYER_BASE {
                4.0
            } else {
                5.0
            }
        },
    );
    let rules = gamedata::RULES.iter().enumerate();
    push_rows(l, rules.map(|(id, r)| (id, r.name, r.kind)), |_| 5.0);
    lua_pcall(l, 11, 0, 0) == 0
}
