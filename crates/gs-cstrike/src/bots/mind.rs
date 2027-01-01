//! The minds of the bots: one LuaJIT state for all bots of a level, which runs `lua/bots`.
//!
//! Rust calls a mind thirty times a second. The mind reads what its bot can know from the
//! `Senses`, writes what the bot does to the `Body`, and asks for anything heavier through the
//! functions of `host.rs`. All of it is memory that both sides see, so a think crosses the
//! border without a string, a table or a Lua stack.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::Arc;
use std::time::Duration;

use gs_hooks::surface::EngineApi;
use luajit_sys::watchdog::{self, Guard};
use luajit_sys::*;

use super::host::{Context, Host, HOST};
use super::senses::{Answer, Body, Ladder, Paths, Senses};
use super::voice::Unsaid;
use crate::actors::Actors;
use crate::entity::GameState;

/// The scripts, in the order they load. `<game>/bots/NAME` wins over the one built in.
const FILES: [(&str, &str); 22] = [
    ("mind.lua", include_str!("../../../../lua/bots/mind.lua")),
    ("move.lua", include_str!("../../../../lua/bots/move.lua")),
    ("look.lua", include_str!("../../../../lua/bots/look.lua")),
    (
        "weapons.lua",
        include_str!("../../../../lua/bots/weapons.lua"),
    ),
    ("nav.lua", include_str!("../../../../lua/bots/nav.lua")),
    (
        "ladder.lua",
        include_str!("../../../../lua/bots/ladder.lua"),
    ),
    ("path.lua", include_str!("../../../../lua/bots/path.lua")),
    (
        "states.lua",
        include_str!("../../../../lua/bots/states.lua"),
    ),
    (
        "scenario.lua",
        include_str!("../../../../lua/bots/scenario.lua"),
    ),
    ("hide.lua", include_str!("../../../../lua/bots/hide.lua")),
    ("bomb.lua", include_str!("../../../../lua/bots/bomb.lua")),
    (
        "chatter.lua",
        include_str!("../../../../lua/bots/chatter.lua"),
    ),
    ("radio.lua", include_str!("../../../../lua/bots/radio.lua")),
    (
        "follow.lua",
        include_str!("../../../../lua/bots/follow.lua"),
    ),
    (
        "hostage.lua",
        include_str!("../../../../lua/bots/hostage.lua"),
    ),
    ("idle.lua", include_str!("../../../../lua/bots/idle.lua")),
    ("buy.lua", include_str!("../../../../lua/bots/buy.lua")),
    ("hunt.lua", include_str!("../../../../lua/bots/hunt.lua")),
    (
        "move_to.lua",
        include_str!("../../../../lua/bots/move_to.lua"),
    ),
    (
        "investigate.lua",
        include_str!("../../../../lua/bots/investigate.lua"),
    ),
    (
        "attack.lua",
        include_str!("../../../../lua/bots/attack.lua"),
    ),
    ("think.lua", include_str!("../../../../lua/bots/think.lua")),
];

/// How long one think may take. It is there for a script that hangs, not for a slow one.
const DEADLINE: Duration = Duration::from_millis(100);
/// How late the deadline may fire.
const WATCHDOG_TICK: Duration = Duration::from_millis(25);
/// The Lua memory that may pile up before the collector runs, in KB. A think makes next to none.
const GARBAGE_LIMIT: c_int = 256;

/// The minds of a level.
#[derive(Default)]
pub(super) enum Minds {
    /// No bot has spawned yet.
    #[default]
    Unopened,
    Open(Box<Runtime>),
    /// A mind runs. What it does can tell another bot something, which that bot then misses.
    Running,
    /// The scripts did not load, so the bots of this level stand still.
    Failed,
}

/// What Rust asks of a mind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    /// The bot spawned.
    Spawn,
    /// A thirtieth of a second passed. Every third time the bot also decides (`full`).
    Think { full: bool },
    /// The full think without the upkeep, while the map is learned.
    Update,
    /// The bot ran into an entity.
    Touch(u16),
    /// The bot lives and hears that somebody planted the bomb.
    BombPlanted,
    /// The bot hears the enemy of the slot use a hostage.
    HostageUsed,
    /// Somebody died, as `events::death_news` packs it.
    PlayerDied(c_int),
    /// The enemy of the slot hurt the bot.
    Hurt(u16),
    /// The enemy of the bot fires or reloads, and the bot holds its knife.
    Rush,
    /// The bot is about to die.
    Killed,
}

impl Call {
    /// The function in the table `bots`.
    const NAMES: [&'static CStr; 9] = [
        c"spawn",
        c"think",
        c"touch",
        c"bomb_planted",
        c"hostage_used",
        c"player_died",
        c"hurt",
        c"rush",
        c"killed",
    ];

    fn parts(self) -> (usize, c_int) {
        match self {
            Call::Spawn => (0, 0),
            Call::Think { full } => (1, full.into()),
            Call::Update => (1, 2),
            Call::Touch(other) => (2, other.into()),
            Call::BombPlanted => (3, 0),
            Call::HostageUsed => (4, 0),
            Call::PlayerDied(news) => (5, news),
            Call::Hurt(attacker) => (6, attacker.into()),
            Call::Rush => (7, 0),
            Call::Killed => (8, 0),
        }
    }
}

pub(super) struct Runtime {
    lua: *mut lua_State,
    guard: Arc<Guard>,
    /// What the scripts hold pointers to. It stays in place until the state is closed.
    context: *mut Context,
    /// The functions of `Call::NAMES`, in the registry.
    entries: [c_int; Call::NAMES.len()],
    /// The bots whose mind failed. They stand still until the level ends.
    broken: Vec<u32>,
    /// The memory of the state after the last collection, in KB.
    settled: c_int,
    /// Whether a collection has begun and is not done.
    collecting: bool,
}

// SAFETY: the state, the context and the pointers in it belong to this runtime alone, and the
// game that owns it is only ever used by one thread at a time.
unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Drop for Runtime {
    fn drop(&mut self) {
        watchdog::unregister(&self.guard);
        self.guard.close();
        // SAFETY: nothing runs in the state, and both were made by `open`.
        unsafe {
            lua_close(self.lua);
            drop(Box::from_raw(self.context));
        }
    }
}

/// Runs the mind of the bot `ent`. Returns false when there is none to run, or when it failed.
pub(super) fn call(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    what: Call,
) -> bool {
    let mut runtime = match std::mem::replace(&mut state.bots.minds, Minds::Running) {
        Minds::Open(runtime) => runtime,
        Minds::Unopened => match Runtime::open(eng) {
            Ok(runtime) => Box::new(runtime),
            Err(error) => {
                report(eng, &error);
                state.bots.minds = Minds::Failed;
                return false;
            }
        },
        none => {
            state.bots.minds = none;
            return false;
        }
    };
    let ran = runtime.call(state, actors, eng, ent, what);
    // SAFETY: the context is the runtime's own, and the mind has returned.
    let panic = unsafe { &mut *runtime.context }.panic.take();
    state.bots.minds = Minds::Open(runtime);
    if let Some(panic) = panic {
        std::panic::resume_unwind(panic);
    }
    ran
}

fn report(eng: &mut dyn EngineApi, error: &str) {
    eng.server_print(&format!("ERROR: the bots' scripts failed: {error}\n"));
}

impl Minds {
    /// Collects the garbage of the scripts, if there is enough of it. The game calls this
    /// once a frame, after all bots.
    pub(super) fn collect(&mut self) {
        let Minds::Open(runtime) = self else {
            return;
        };
        // SAFETY: the state is open and nothing runs in it.
        unsafe {
            let garbage = lua_gc(runtime.lua, LUA_GCCOUNT, 0) - runtime.settled;
            // A cycle that has begun goes on to its end. One that waits as soon as it has freed a
            // little ends with new garbage in the place of the old, and `settled` creeps up.
            if garbage < GARBAGE_LIMIT && !runtime.collecting {
                return;
            }
            // Small steps, more of them the more garbage there is, so that the collector always
            // catches up. 1 says that the cycle is done.
            let steps = (garbage / GARBAGE_LIMIT).max(1);
            let done = (0..steps).any(|_| lua_gc(runtime.lua, LUA_GCSTEP, 0) == 1);
            runtime.collecting = !done;
            lua_gc(runtime.lua, LUA_GCSTOP, 0);
            if done {
                runtime.settled = lua_gc(runtime.lua, LUA_GCCOUNT, 0);
            }
        }
    }
}

impl Runtime {
    /// Makes the state and runs the scripts in it.
    fn open(eng: &mut dyn EngineApi) -> Result<Runtime, String> {
        // SAFETY: every call below is on the state made here, on this thread, and the stack
        // stays within the 20 slots that Lua always has.
        unsafe {
            let lua = luaL_newstate();
            if lua.is_null() {
                return Err("out of memory".to_string());
            }
            let guard = Arc::new(Guard::new(WATCHDOG_TICK));
            guard.open(lua);
            watchdog::register(&guard);
            let mut runtime = Runtime {
                lua,
                guard,
                context: Box::into_raw(Context::boxed()),
                entries: [LUA_NOREF; Call::NAMES.len()],
                broken: Vec::new(),
                settled: 0,
                collecting: false,
            };
            lua_pushlightuserdata(lua, Arc::as_ptr(&runtime.guard) as *mut c_void);
            lua_setfield(lua, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
            open_libraries(lua);
            runtime.push_shared();
            for (name, built_in) in FILES {
                let own = eng.load_file(&format!("bots/{name}"));
                let source = own.as_deref().unwrap_or(built_in.as_bytes()); // lossy: the program's own script
                runtime.load(name, source)?;
            }
            for (entry, name) in runtime.entries.iter_mut().zip(Call::NAMES) {
                lua_getfield(lua, 1, name.as_ptr());
                if !lua_isfunction(lua, -1) {
                    return Err(format!(
                        "no function {}",
                        gs_proto::text::decode(name.to_bytes())
                    ));
                }
                *entry = luaL_ref(lua, LUA_REGISTRYINDEX);
            }
            lua_settop(lua, 0);
            // From here on `Minds::collect` says when the collector runs.
            lua_gc(lua, LUA_GCCOLLECT, 0);
            lua_gc(lua, LUA_GCSTOP, 0);
            runtime.settled = lua_gc(lua, LUA_GCCOUNT, 0);
            Ok(runtime)
        }
    }

    /// Leaves at stack slot 1 the table that every script gets: the declarations and the
    /// addresses of what both sides share.
    unsafe fn push_shared(&self) {
        let context = self.context;
        let cdef = [
            Senses::cdef(),
            Body::cdef(),
            Answer::cdef(),
            Ladder::cdef(),
            Paths::cdef(),
            Unsaid::cdef(),
            Host::cdef(),
        ]
        .concat();
        lua_newtable(self.lua);
        push_text(self.lua, &cdef);
        lua_setfield(self.lua, 1, c"cdef".as_ptr());
        push_text(self.lua, &Host::NAMES.join(" "));
        lua_setfield(self.lua, 1, c"host_names".as_ptr());
        let pointers: [(&CStr, *const c_void); 8] = [
            (c"context", context as *const c_void),
            (c"host", &raw const HOST as *const c_void),
            (c"senses", &raw const (*context).senses as *const c_void),
            (c"body", &raw const (*context).body as *const c_void),
            (c"answer", &raw const (*context).answer as *const c_void),
            (c"ladder", &raw const (*context).ladder as *const c_void),
            (c"paths", &raw const (*context).paths as *const c_void),
            (c"unsaid", &raw const (*context).unsaid as *const c_void),
        ];
        for (name, pointer) in pointers {
            lua_pushlightuserdata(self.lua, pointer as *mut c_void);
            lua_setfield(self.lua, 1, name.as_ptr());
        }
    }

    unsafe fn load(&mut self, name: &str, source: &[u8]) -> Result<(), String> {
        let lua = self.lua;
        lua_pushcfunction(lua, traceback);
        let chunk = CString::new(format!("@bots/{name}")).unwrap_or_default();
        let text = source.as_ptr() as *const c_char;
        let status = luaL_loadbufferx(lua, text, source.len(), chunk.as_ptr(), c"t".as_ptr());
        if status != 0 {
            return Err(error_text(lua));
        }
        lua_pushvalue(lua, 1);
        let result = self.run(1);
        lua_settop(lua, 1);
        result
    }

    /// Calls the function below its `arguments` on the stack, which has `traceback` below it.
    unsafe fn run(&mut self, arguments: c_int) -> Result<(), String> {
        let handler = lua_gettop(self.lua) - arguments - 1;
        watchdog::arm(&self.guard, DEADLINE);
        let status = lua_pcall(self.lua, arguments, 0, handler);
        watchdog::disarm(&self.guard);
        if status == 0 {
            Ok(())
        } else {
            Err(error_text(self.lua))
        }
    }

    fn call(
        &mut self,
        state: &mut GameState,
        actors: &mut Actors<'_>,
        eng: &mut dyn EngineApi,
        ent: u16,
        what: Call,
    ) -> bool {
        let Some(bot) = actors.players.get(&ent).and_then(|p| p.bot.as_ref()) else {
            return false;
        };
        let id = bot.id;
        if self.broken.contains(&id) {
            return false;
        }
        // SAFETY: the context is this runtime's. No mind runs now, so nothing else uses it.
        let context = unsafe { &mut *self.context };
        if !context.enter(state, actors, eng, ent, what != Call::Think { full: false }) {
            return false;
        }
        let (entry, argument) = what.parts();
        // SAFETY: the state is open and the entries are functions of it. What the context
        // borrowed outlives the run.
        let result = unsafe {
            lua_pushcfunction(self.lua, traceback);
            lua_rawgeti(self.lua, LUA_REGISTRYINDEX, self.entries[entry]);
            lua_pushnumber(self.lua, argument.into());
            let result = self.run(1);
            lua_settop(self.lua, 0);
            result
        };
        // SAFETY: as above. The mind has returned.
        let context = unsafe { &mut *self.context };
        context.keep_body();
        context.leave();
        if let Err(error) = result {
            let player = actors.players.get_mut(&ent);
            if let Some(bot) = player.and_then(|p| p.bot.as_mut()) {
                bot.body.reset_command();
            }
            self.broken.push(id);
            report(eng, &error);
            return false;
        }
        true
    }
}

unsafe fn open_libraries(lua: *mut lua_State) {
    let libraries: [(lua_CFunction, &str); 7] = [
        (luaopen_base, ""),
        (luaopen_table, "table"),
        (luaopen_string, "string"),
        (luaopen_math, "math"),
        (luaopen_bit, "bit"),
        (luaopen_jit, "jit"),
        (luaopen_ffi, "ffi"),
    ];
    for (open, name) in libraries {
        lua_pushcfunction(lua, open);
        push_text(lua, name);
        lua_call(lua, 1, 1);
        if name == "ffi" {
            // It is no global of its own.
            lua_setglobal(lua, c"ffi".as_ptr());
        }
        lua_settop(lua, 0);
    }
    // Its handler runs without hooks, so the watchdog could not stop it.
    lua_pushnil(lua);
    lua_setglobal(lua, c"xpcall".as_ptr());
}

unsafe fn push_text(lua: *mut lua_State, text: &str) {
    let text = gs_proto::text::Text::raw(text);
    lua_pushlstring(lua, text.as_ptr() as *const c_char, text.len());
}

/// Adds the Lua call stack to an error.
unsafe extern "C-unwind" fn traceback(lua: *mut lua_State) -> lua_Ret {
    luaL_traceback(lua, lua, lua_tostring(lua, 1), 1);
    1
}

/// The error on top of the stack.
unsafe fn error_text(lua: *mut lua_State) -> String {
    let mut len = 0;
    let text = lua_tolstring(lua, -1, &mut len);
    if text.is_null() {
        return "no message".to_string();
    }
    let bytes = std::slice::from_raw_parts(text as *const u8, len);
    gs_proto::text::decode(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks LuaJIT about the declarations that mind.lua made.
    #[test]
    fn lua_and_rust_put_every_field_at_the_same_place() {
        let types = [
            ("Senses", std::mem::size_of::<Senses>(), Senses::offsets()),
            ("Body", std::mem::size_of::<Body>(), Body::offsets()),
            ("Answer", std::mem::size_of::<Answer>(), Answer::offsets()),
            ("Ladder", std::mem::size_of::<Ladder>(), Ladder::offsets()),
            ("Paths", std::mem::size_of::<Paths>(), Paths::offsets()),
            ("Unsaid", std::mem::size_of::<Unsaid>(), Unsaid::offsets()),
        ];
        let pointer = std::mem::size_of::<*const ()>();
        let functions = Host::NAMES.iter().enumerate();
        let host = functions.map(|(i, &name)| (name, i * pointer)).collect();
        let host = ("Host", std::mem::size_of::<Host>(), host);
        let mut script = String::new();
        for (name, size, offsets) in types.into_iter().chain([host]) {
            script += &format!("assert(ffi.sizeof('{name}') == {size}, '{name}')\n");
            for (field, offset) in offsets {
                script += &format!(
                    "assert(ffi.offsetof('{name}', '{field}') == {offset}, '{name}.{field}')\n"
                );
            }
        }
        let mut eng = crate::double::Double::new(4);
        let mut runtime = Runtime::open(&mut eng).expect("the scripts load");
        // SAFETY: the state is open, and nothing runs in it.
        unsafe {
            lua_settop(runtime.lua, 0);
            runtime.push_shared();
            runtime
                .load("layout.lua", script.as_bytes())
                .expect("the same layout");
        }
    }

    #[test]
    fn the_collector_keeps_up_with_the_garbage() {
        let mut eng = crate::double::Double::new(4);
        let runtime = Runtime::open(&mut eng).expect("the scripts load");
        let (lua, start) = (runtime.lua, runtime.settled);
        let mut minds = Minds::Open(Box::new(runtime));
        let mut most = 0;
        for _ in 0..50_000 {
            // SAFETY: `minds` keeps the state open, and nothing runs in it.
            unsafe {
                lua_createtable(lua, 50, 0);
                lua_settop(lua, 0);
                minds.collect();
                most = most.max(lua_gc(lua, LUA_GCCOUNT, 0));
            }
        }
        // Never more than the limit, what a cycle lets pile up while it runs, and some room.
        assert!(
            most < start + 3 * GARBAGE_LIMIT,
            "{start} KB grew to {most} KB"
        );
    }
}
