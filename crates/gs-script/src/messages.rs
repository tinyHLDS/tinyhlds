//! The Rust side of `hl.on_message` and `hl.on_log`: the plugin's [`Tap`] and what
//! `messages.lua` needs of the engine. The listeners themselves are Lua.

use gs_proto::text::Text as _;
use std::ffi::{c_char, c_int, c_void, CStr};

use gs_hooks::surface::{EngineApi, MsgDest};
use gs_hooks::tap::Tap;
use luajit_sys::*;

use crate::act::{call, number};
use crate::vm::{HostState, Runtime};

/// What one plugin listens to.
#[derive(Default)]
pub(crate) struct Listening {
    /// The dispatcher of `messages.lua`.
    dispatch: Option<c_int>,
    kinds: [u64; 4],
    log: bool,
}

/// `core.tap(dispatch)`
unsafe extern "C-unwind" fn tap(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        lua_settop(l, 1);
        (*host).listening.dispatch = Some(luaL_ref(l, LUA_REGISTRYINDEX));
        Ok(0)
    })
}

/// `core.tap_set(kinds, log)`: the message numbers and whether log lines are wanted.
unsafe extern "C-unwind" fn tap_set(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        if lua_type(l, 1) != LUA_TTABLE {
            return Err("hl: a list of message numbers is expected".to_string());
        }
        let mut kinds = [0u64; 4];
        for i in 1..=256 {
            lua_rawgeti(l, 1, i);
            let n = number(l, -1);
            lua_pop(l, 1);
            let Some(n) = n else { break };
            let n = n as u8;
            kinds[usize::from(n >> 6)] |= 1 << (n & 63);
        }
        (*host).listening.kinds = kinds;
        (*host).listening.log = lua_toboolean(l, 2) != 0;
        if let Some(eng) = (*host).eng {
            if let Some(taps) = (*eng).taps() {
                let runtime: std::sync::Weak<dyn Tap> = (*host).runtime.clone();
                taps.add(runtime);
            }
        }
        Ok(0)
    })
}

/// `core.message(which)`: the number, name and size of the user message of a number or a
/// name, or nothing. A plugin takes only those it names: a table of all of them, made in
/// Lua, is most of a frame's budget.
unsafe extern "C-unwind" fn message(l: *mut lua_State) -> lua_Ret {
    call(l, |host, l| {
        let by_number = (lua_type(l, 1) == LUA_TNUMBER)
            .then(|| number(l, 1))
            .flatten();
        let mut len = 0;
        let by_name = match lua_type(l, 1) {
            LUA_TSTRING => {
                let p = lua_tolstring(l, 1, &mut len);
                std::slice::from_raw_parts(p as *const u8, len)
            }
            _ => &[],
        };
        let found = (*host).eng.and_then(|eng| {
            (*eng).find_user_msg(&|id, name| {
                by_number == Some(f64::from(id)) || name.raw() == by_name
            })
        });
        let Some((id, name, size)) = found else {
            return Ok(0);
        };
        lua_pushnumber(l, id.into());
        lua_pushlstring(l, name.as_ptr() as *const c_char, name.len());
        lua_pushnumber(l, size.into());
        Ok(3)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 3] =
    [(c"tap", tap), (c"tap_set", tap_set), (c"message", message)];

/// Runs `messages.lua` with `hl` and `core`.
///
/// SAFETY: `l` is open with `hl` global, and `host` is the box of its `HostState`.
pub(crate) unsafe fn prelude(
    l: *mut lua_State,
    host: *mut HostState,
    players: &[(&CStr, lua_CFunction)],
) -> bool {
    const SOURCE: &str = include_str!("messages.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_newtable(l);
    for &(name, f) in FUNCTIONS.iter().chain(players) {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    crate::fast::share(l);
    lua_pcall(l, 2, 0, 0) == 0
}

/// The name a listener gets for where a message goes, its entity and its place.
fn destination(dest: MsgDest) -> (&'static str, u16, Option<[f32; 3]>) {
    match dest {
        MsgDest::Broadcast => ("broadcast", 0, None),
        MsgDest::One(e) => ("one", e, None),
        MsgDest::OneUnreliable(e) => ("one_unreliable", e, None),
        MsgDest::All => ("all", 0, None),
        MsgDest::Init => ("init", 0, None),
        MsgDest::Pvs(o) => ("pvs", 0, Some(o)),
        MsgDest::Pas(o) => ("pas", 0, Some(o)),
        MsgDest::PvsReliable(o) => ("pvs_reliable", 0, Some(o)),
        MsgDest::PasReliable(o) => ("pas_reliable", 0, Some(o)),
        MsgDest::Spec => ("spectators", 0, None),
    }
}

/// What a listener call answers.
enum Answer {
    Pass,
    Stop,
    Change(Vec<u8>),
}

unsafe fn push_text(l: *mut lua_State, text: &[u8]) {
    lua_pushlstring(l, text.as_ptr() as *const c_char, text.len());
}

impl Runtime {
    /// Calls the dispatcher: false stops, a string is the new body.
    fn dispatch(
        &self,
        eng: &mut dyn EngineApi,
        push: impl FnOnce(*mut lua_State) -> c_int,
    ) -> Answer {
        let Some(rf) = self.host().listening.dispatch else {
            return Answer::Pass;
        };
        // SAFETY: the state is open, the original is of this state, and the values above `base` are
        // the results of the one call.
        unsafe {
            let l = self.l;
            let base = lua_gettop(l);
            lua_checkstack(l, 16);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            let nargs = push(l);
            let answer = match self.exec_plain(eng, nargs, 1) {
                Ok(()) => match lua_type(l, -1) {
                    LUA_TSTRING => {
                        let mut len = 0;
                        let p = lua_tolstring(l, -1, &mut len);
                        Answer::Change(std::slice::from_raw_parts(p as *const u8, len).to_vec())
                    }
                    LUA_TBOOLEAN => Answer::Stop,
                    _ => Answer::Pass,
                },
                Err(f) => {
                    self.fault("a message or log listener", f);
                    Answer::Pass
                }
            };
            lua_settop(l, base);
            answer
        }
    }

    /// The listeners of the names that are registered now.
    pub(crate) fn resolve_listeners(&self, eng: &mut dyn EngineApi) {
        self.dispatch(eng, |l| {
            // SAFETY: `dispatch` made room.
            unsafe { push_text(l, b"resolve") };
            1
        });
    }
}

impl Tap for Runtime {
    fn wants(&self, kind: u8) -> bool {
        let host = self.host();
        !host.pause.paused() && host.listening.kinds[usize::from(kind >> 6)] >> (kind & 63) & 1 != 0
    }

    fn wants_log(&self) -> bool {
        let host = self.host();
        !host.pause.paused() && host.listening.log
    }

    fn message(
        &self,
        eng: &mut dyn EngineApi,
        dest: MsgDest,
        kind: u8,
        body: &[u8],
        after: bool,
    ) -> Option<Option<Vec<u8>>> {
        let (name, ent, origin) = destination(dest);
        let answer = self.dispatch(eng, |l| {
            // SAFETY: `dispatch` made room for these values.
            unsafe {
                push_text(l, b"message");
                lua_pushnumber(l, kind.into());
                push_text(l, &name.raw());
                lua_pushnumber(l, ent.into());
                push_text(l, body);
                lua_pushboolean(l, c_int::from(after));
                for c in origin.unwrap_or_default() {
                    lua_pushnumber(l, c.into());
                }
                lua_pushboolean(l, c_int::from(origin.is_some()));
            }
            10
        });
        match answer {
            Answer::Pass => Some(None),
            Answer::Change(new) => Some(Some(new)),
            Answer::Stop => None,
        }
    }

    fn log(&self, eng: &mut dyn EngineApi, line: &[u8]) -> bool {
        let answer = self.dispatch(eng, |l| {
            // SAFETY: `dispatch` made room.
            unsafe {
                push_text(l, b"log");
                push_text(l, line);
            }
            2
        });
        matches!(answer, Answer::Stop)
    }
}
