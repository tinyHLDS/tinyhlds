//! One script's Lua state: the sandbox, the handler references, and the calls the sim
//! thread makes into the script. Every call runs under the watchdog deadline.

use gs_hooks::actions::CvarChange;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gs_engine::log::{Level, Sink};
use gs_hooks::surface::EngineApi;
use gs_hooks::Status;
use gs_mod::{Moment, PauseHandle};
use luajit_sys::watchdog::{self, Guard};
use luajit_sys::*;

use crate::cfg::Val;
use crate::manager::Addon;
use crate::manager::PluginData;
use crate::values::{self, Kind, LuaValue, Value};
use crate::{act, api, bind, data, life, msg};
use crate::{cmds, settings};

/// A handler registration made while the chunk loads. The host turns each one into
/// a gs-mod hook after the chunk has run.
pub(crate) enum Pending {
    /// The binding's index, the handler, and the class it is for.
    Hook(usize, c_int, Option<Box<crate::classes::Filter>>),
    /// `hl.on_add_to_full_pack` and the others of `sight`.
    Sight(crate::sight::Event, Box<crate::sight::Filter>, c_int),
    Command(String, c_int),
    Menu(c_int),
}

/// The state the host functions read. Boxed, so its address is stable for the
/// lifetime of the Lua state, and the `hl` functions reach it as an upvalue.
///
/// What each call reads or writes comes first: a server runs a handler once in a frame, and by
/// then its memory has left the processor's cache.
#[repr(C)]
pub(crate) struct HostState {
    /// The engine of the hook or callback that is running, set around each call.
    pub(crate) eng: Option<*mut (dyn EngineApi + 'static)>,
    /// Since when the deadline stands still, while this state waits for a call into a state.
    pub(crate) waits_since: Option<Moment>,
    /// The thread that made that call, which is the one to run on when it calls back.
    pub(crate) out: Option<*mut lua_State>,
    /// The time the running outer call has spent in other states.
    pub(crate) lent_ns: u64,
    /// The deadline of the running call, when it is not the script's own.
    pub(crate) long: Option<Duration>,
    /// The plugin whose call or event this state is serving, for `hl.caller`.
    pub(crate) called_by: Option<&'static str>,
    /// What a plugin of `addons/th` has; None for a loose script.
    pub(crate) data: Option<Arc<PluginData>>,
    pub(crate) runtime: act::Weak,
    pub(crate) pause: PauseHandle,
    /// True while the chunk runs; registration is allowed only then.
    pub(crate) loading: bool,
    /// The arguments `hl.set_arg` may edit, while a before handler runs.
    /// It lies on the stack of [`Runtime::hook`].
    pub(crate) frame: Option<*mut Frame>,
    /// Counts the map starts.
    pub(crate) map_serial: u32,
    /// What the calls of `fast.lua` give back.
    pub(crate) fast: crate::fast::Out,
    pub(crate) name: &'static str,
    pub(crate) log: Sink,
    /// The SayText id, read at each map start.
    pub(crate) say_text: u8,
    pub(crate) pending: Vec<Pending>,
    /// The switches of the class registrations, by handle.
    pub(crate) switches: Vec<Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) map_start: Option<c_int>,
    /// The model file of the running model-load handler, for `hl.model_data`.
    pub(crate) model: Option<*const [u8]>,
    /// What the stand-in table of a `sight` handler shows, while it runs, and that table.
    pub(crate) lent: Option<crate::sight::Lent>,
    pub(crate) stand_in: Option<c_int>,
    /// The script's actions and timers, the runtime its timers call, and their handlers.
    pub(crate) actions: Option<gs_mod::Actions>,
    pub(crate) timers: std::collections::HashMap<u32, c_int>,
    pub(crate) listeners: std::collections::HashMap<u32, c_int>,
    /// What `hl.on_message` and `hl.on_log` listen to.
    pub(crate) listening: crate::messages::Listening,
    /// Which state this is, among all that ever were: answers find it by this.
    pub(crate) serial: u64,
    /// The answers this state waits for, and the changes to files it queued.
    pub(crate) waiting: Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) file_changes: Arc<std::sync::atomic::AtomicUsize>,
    /// The files of `hl.file.open`, by number.
    pub(crate) files: std::collections::BTreeMap<u32, crate::files::Handle>,
    pub(crate) next_file: u32,
    /// The handlers of `life::EVENTS`.
    pub(crate) events: [Option<c_int>; life::EVENTS.len()],
    pub(crate) config: Option<life::Config>,
    pub(crate) declared: life::Declared,
    /// The needed plugins that were not loaded.
    pub(crate) missing: Vec<String>,
    /// The reason of `hl.set_fail_state`.
    pub(crate) failed: Option<String>,
    /// True while `on_precache` runs.
    pub(crate) precaching: bool,
    /// The log files `hl.log_file` wrote to.
    pub(crate) log_names: std::collections::BTreeSet<String>,
    /// What all plugins share about players.
    pub(crate) common: crate::players::Shared,
    /// The phrases of `addons/th/lang` and of the plugin's own folder.
    pub(crate) phrases: crate::lang::Phrases,
    /// The function of the prelude that a key of one of its menus goes to.
    pub(crate) menu_keys: c_int,
    /// The function of the prelude that runs when the plugin or its map ends.
    pub(crate) leaving: c_int,
    /// The same of `ui.lua`.
    pub(crate) ui_end: c_int,
    /// The same of `web.lua`.
    pub(crate) web_end: c_int,
    /// What `hl.map_cycle` gives: read at the map's start.
    pub(crate) map_cycle: Vec<(String, i64, i64)>,
    /// The callbacks of single objects (`hl.on_object`).
    pub(crate) objects: std::collections::BTreeMap<u16, crate::objects::Object>,
    pub(crate) objects_used: crate::objects::Used,
    /// The commands of `hl.command`, the cvars of `hl.cvar` and the open questions of
    /// `hl.query_cvar`.
    pub(crate) commands: Vec<Arc<cmds::Command>>,
    pub(crate) cvars: Vec<settings::Record>,
    pub(crate) queries: Vec<settings::Query>,
    /// What `hl.provide` and `hl.on_event` registered.
    pub(crate) provided: crate::peers::Provided,
    pub(crate) hearing: Vec<crate::peers::Listener>,
    pub(crate) found: crate::peers::Found,
    /// The sockets and requests of `hl.socket` and `hl.http`.
    pub(crate) net: crate::net::Open,
    /// The pages of `hl.web`.
    pub(crate) web: crate::web::Own,
    /// What `hl.path` read of the map.
    pub(crate) ways: Option<Box<crate::kit::Ways>>,
    /// The compiled expressions of `hl.regex`.
    pub(crate) regexes: crate::tools::Compiled,
    /// Set by `hl.stats()`: this plugin gets the hooks of the statistics.
    pub(crate) stats: Option<Box<crate::stats_lua::Use>>,
}

/// The most arguments a hook has (FireBullets3).
const MAX_ARGS: usize = 12;

/// The arguments of the running before handler, and the edits it asked for.
pub(crate) struct Frame {
    pub(crate) names: &'static [&'static str],
    pub(crate) kinds: [Kind; MAX_ARGS],
    /// The arguments hooks.toml marks fixed, which `hl.set_arg` refuses.
    pub(crate) fixed: &'static [&'static str],
    pub(crate) edits: Vec<(usize, Value)>,
}

impl Frame {
    pub(crate) fn new(names: &'static [&'static str]) -> Frame {
        Frame {
            names,
            kinds: [Kind::Unit; MAX_ARGS],
            fixed: &[],
            edits: Vec::new(),
        }
    }
}

fn next_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A failed call: the deadline stopped it, or a Lua error did.
pub(crate) enum Fault {
    Deadline,
    Error(String),
}

/// The deadline of the load and the events of a plugin of `addons/th`.
pub(crate) const EVENT_DEADLINE: Duration = Duration::from_millis(100);

/// How late a deadline may fire.
const WATCHDOG_TICK: Duration = Duration::from_millis(1);

/// Removed from the globals of every script. `jit` is opened only to start the JIT,
/// and is removed with the rest.
const REMOVED: [&std::ffi::CStr; 12] = [
    c"dofile",
    c"loadfile",
    c"load",
    c"loadstring",
    c"require",
    c"module",
    c"getfenv",
    c"setfenv",
    c"newproxy",
    c"collectgarbage",
    c"jit",
    // Its handler runs without hooks, so the watchdog could not stop it.
    c"xpcall",
];

/// A loaded script: its state, its deadline guard, and its host state.
pub(crate) struct Runtime {
    pub(crate) l: *mut lua_State,
    host: *mut HostState,
    guard: Arc<Guard>,
    deadline: Duration,
}

// SAFETY: the state is only touched on the sim thread, where gs-mod runs every handler and
// callback. The watchdog thread touches it only through `Guard`, under the guard's lock.
unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Runtime {
    /// A new sandboxed state with the `hl` table installed. `jit` false turns the JIT off.
    pub(crate) fn open(
        name: &'static str,
        log: Sink,
        pause: PauseHandle,
        deadline: Duration,
        jit: bool,
    ) -> Result<Runtime, String> {
        // SAFETY: plain C API calls on a state this function creates and owns.
        unsafe {
            let l = luaL_newstate();
            if l.is_null() {
                return Err(format!("{name}: out of memory"));
            }
            let host = Box::into_raw(Box::new(HostState {
                name,
                log,
                pause,
                eng: None,
                say_text: 0,
                loading: false,
                pending: Vec::new(),
                map_start: None,
                model: None,
                lent: None,
                stand_in: None,
                frame: None,
                actions: None,
                runtime: act::Weak::new(),
                timers: Default::default(),
                listeners: Default::default(),
                listening: Default::default(),
                data: None,
                serial: next_serial(),
                waiting: Default::default(),
                file_changes: Default::default(),
                files: Default::default(),
                next_file: 0,
                events: [None; life::EVENTS.len()],
                config: None,
                declared: Default::default(),
                missing: Vec::new(),
                failed: None,
                precaching: false,
                long: None,
                log_names: Default::default(),
                common: Default::default(),
                stats: None,
                map_serial: 0,
                map_cycle: Vec::new(),
                objects: Default::default(),
                objects_used: Default::default(),
                phrases: Default::default(),
                menu_keys: 0,
                leaving: 0,
                ui_end: 0,
                web_end: 0,
                commands: Vec::new(),
                cvars: Vec::new(),
                queries: Vec::new(),
                switches: Vec::new(),
                waits_since: None,
                out: None,
                lent_ns: 0,
                provided: Default::default(),
                hearing: Vec::new(),
                found: Default::default(),
                called_by: None,
                net: Default::default(),
                web: Default::default(),
                ways: None,
                regexes: Default::default(),
                fast: Default::default(),
            }));
            let guard = Arc::new(Guard::new(WATCHDOG_TICK));
            guard.open(l);
            watchdog::register(&guard);
            let rt = Runtime {
                l,
                host,
                guard,
                deadline,
            };
            lua_pushlightuserdata(l, Arc::as_ptr(&rt.guard) as *mut c_void);
            lua_setfield(l, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
            room_for_references(l);
            collect_by_size(l);
            open_sandbox(l, host);
            lua_createtable(l, 0, 0);
            lua_setfield(l, LUA_REGISTRYINDEX, c"gs_phrases".as_ptr());
            rt.prelude(jit)?;
            lua_settop(l, 0);
            if !jit {
                luaJIT_setmode(l, 0, LUAJIT_MODE_ENGINE | LUAJIT_MODE_OFF);
            }
            Ok(rt)
        }
    }

    /// Runs the chunk, which may register handlers. Text only: bytecode is refused.
    pub(crate) fn load_chunk(
        &self,
        eng: &mut dyn EngineApi,
        chunk: &str,
        src: &[u8],
    ) -> Result<(), String> {
        let name = self.host().name;
        let cname = CString::new(chunk).unwrap_or_default();
        // SAFETY: the state is open and only used here on the sim thread.
        unsafe {
            let st = luaL_loadbufferx(
                self.l,
                src.as_ptr() as *const c_char,
                src.len(),
                cname.as_ptr(),
                c"t".as_ptr(),
            );
            if st != 0 {
                let msg = error_text(self.l);
                return Err(format!("{name}: {msg}"));
            }
            self.host().loading = true;
            let r = self.exec(eng, 0, 0);
            self.host().loading = false;
            r.map_err(|f| match f {
                Fault::Deadline => format!("{name}: cpu deadline exceeded while loading"),
                Fault::Error(m) => format!("{name}: {m}"),
            })
        }
    }

    /// Makes this the state of a plugin of `addons/th`.
    pub(crate) fn manage(&self, data: Arc<PluginData>) {
        self.host().common = data.addon.players();
        let mut phrases = (*data.addon.shared_phrases()).clone();
        for e in crate::lang::read(&data.dir.join("lang"), &mut phrases) {
            (self.host().log)(Level::Error, &e);
        }
        self.host().phrases = phrases;
        self.host().data = Some(data);
        // SAFETY: the state is open and `host` is its box.
        if !unsafe { life::install_require(self.l, self.host) } {
            (self.host().log)(Level::Error, "tinyhlds: require is not available");
        }
    }

    pub(crate) fn menu_keys(&self) -> c_int {
        self.host().menu_keys
    }

    /// Runs `prelude.lua` with `hl` and the functions only it sees. The interpreter calls
    /// a C function faster than one of `fast.lua`, which is there for compiled code.
    ///
    /// SAFETY: the state is open and has `hl`.
    unsafe fn prelude(&self, jit: bool) -> Result<(), String> {
        const SOURCE: &str = include_str!("prelude.lua");
        let l = self.l;
        let failed = |l| format!("{}: {}", self.host().name, error_text(l));
        if !load_built_in(l, SOURCE) {
            return Err(failed(l));
        }
        lua_getglobal(l, c"hl".as_ptr());
        lua_createtable(l, 0, crate::players::FUNCTIONS.len() as c_int);
        for (name, f) in crate::players::FUNCTIONS {
            lua_pushlightuserdata(l, self.host as *mut c_void);
            lua_pushcclosure(l, f, 1);
            lua_setfield(l, -2, name.as_ptr());
        }
        crate::classes::open(l, self.host);
        let core = lua_gettop(l);
        if jit && !crate::fast::install(l, self.host, core - 1, core) {
            return Err(failed(l));
        }
        if lua_pcall(l, 2, 2, 0) != 0 {
            return Err(failed(l));
        }
        self.host().leaving = luaL_ref(l, LUA_REGISTRYINDEX);
        self.host().menu_keys = luaL_ref(l, LUA_REGISTRYINDEX);
        if !crate::messages::prelude(l, self.host, &crate::players::FUNCTIONS) {
            return Err(failed(l));
        }
        if !crate::saving::prelude(l, self.host) {
            return Err(failed(l));
        }
        if !crate::extras::prelude(l, self.host) {
            return Err(failed(l));
        }
        if !crate::kit::prelude(l, self.host) {
            return Err(failed(l));
        }
        if !crate::ui::prelude(l, self.host) {
            return Err(failed(l));
        }
        if !crate::web::prelude(l, self.host) {
            return Err(failed(l));
        }
        if !crate::stats_lua::prelude(l, self.host) {
            return Err(failed(l));
        }
        Ok(())
    }

    pub(crate) fn common(&self) -> crate::players::Shared {
        self.host().common.clone()
    }

    /// What the plugin declared, and what it found missing.
    pub(crate) fn declared(&self) -> life::Declared {
        self.host().declared.clone()
    }

    pub(crate) fn missing(&self) -> Vec<String> {
        self.host().missing.clone()
    }

    pub(crate) fn failed(&self) -> Option<String> {
        self.host().failed.clone()
    }

    pub(crate) fn long(&self, deadline: Option<Duration>) {
        self.host().long = deadline;
    }

    pub(crate) fn has_event(&self, event: usize) -> bool {
        self.host().events[event].is_some()
    }

    /// Calls the handler of `event`, when the plugin has one. An event may do the work
    /// of a map start, so its deadline is longer than a hook's.
    pub(crate) fn event(&self, eng: &mut dyn EngineApi, event: usize, args: &[&Val]) {
        if event == life::MAP_END || event == life::END {
            self.fire(eng, self.host().leaving, "hl.ban");
            self.fire(eng, self.host().ui_end, "hl.ui");
            self.fire(eng, self.host().web_end, "hl.web");
        }
        let Some(rf) = self.host().events[event] else {
            return;
        };
        let outer = self.host().long.replace(EVENT_DEADLINE);
        self.host().precaching = event == life::PRECACHE;
        self.hook::<()>(
            eng,
            rf,
            |l| {
                // SAFETY: the state is open and `hook` made room for a call's arguments.
                args.iter().for_each(|v| unsafe { life::push(l, v) });
                args.len() as c_int
            },
            args.len(),
            None,
            life::EVENTS[event],
        );
        self.host().precaching = false;
        self.host().long = outer;
    }

    /// Works the settings out again. Returns those that changed, with the new and the old
    /// value, after the plugin's table has the new ones.
    pub(crate) fn refresh_config(&self) -> Vec<(String, Val, Val)> {
        let host = self.host();
        let (Some(data), Some(config)) = (host.data.clone(), host.config.as_mut()) else {
            return Vec::new();
        };
        let values = data.addon.values(data.name, &config.settings, &host.log);
        let old = std::mem::replace(&mut config.values, values);
        let mut changed = Vec::new();
        // SAFETY: `table` is a reference of this open state; raw writes run no script code.
        unsafe {
            lua_rawgeti(self.l, LUA_REGISTRYINDEX, config.table);
            for ((setting, new), old) in config.settings.iter().zip(&config.values).zip(old) {
                if *new == old {
                    continue;
                }
                life::push_text(self.l, &setting.key);
                life::push(self.l, new);
                lua_rawset(self.l, -3);
                changed.push((setting.key.clone(), new.clone(), old));
            }
            lua_pop(self.l, 1);
        }
        changed
    }

    /// Sets what `hl`'s actions and timers use.
    pub(crate) fn connect(&self, actions: gs_mod::Actions, runtime: act::Weak) {
        let host = self.host();
        (host.actions, host.runtime) = (Some(actions), runtime);
    }

    /// The timer `id`, which fires once, has fired: frees its handler. Nothing when the
    /// handler cancelled it: its reference may belong to a newer timer by then.
    pub(crate) fn drop_timer(&self, id: u32) {
        if let Some(rf) = self.host().timers.remove(&id) {
            // SAFETY: `rf` is a reference of this open state that the map still held.
            unsafe { luaL_unref(self.l, LUA_REGISTRYINDEX, rf) };
        }
    }

    /// Takes the handlers the chunk registered.
    pub(crate) fn take_pending(&self) -> Vec<Pending> {
        std::mem::take(&mut self.host().pending)
    }

    /// The map started: reads the SayText id, then runs the map start handler.
    pub(crate) fn map_start(&self, eng: &mut dyn EngineApi) {
        self.host().say_text = eng.reg_user_msg("SayText", -1);
        self.host().map_serial += 1;
        self.resolve_listeners(eng);
        self.name_server_commands(eng);
        // A plugin of `addons/th` hears of the start from the manager, after its configs.
        if self.host().data.is_none() {
            self.started(eng);
        }
    }

    /// Gives the engine the names of the commands for the server console, so that
    /// `cmdlist` and Tab know them. The hook still runs them. The engine takes names only
    /// while a map loads.
    pub(crate) fn name_server_commands(&self, eng: &mut dyn EngineApi) {
        for info in self.command_infos() {
            if info.places[crate::cmds::SERVER] {
                eng.add_server_command(&info.name);
            }
        }
    }

    /// Runs the map start handler.
    pub(crate) fn started(&self, eng: &mut dyn EngineApi) {
        self.host().map_cycle = crate::life::read_cycle(eng);
        if let Some(rf) = self.host().map_start {
            let outer = self.host().long;
            if self.host().data.is_some() {
                self.host().long = Some(EVENT_DEADLINE);
            }
            self.fire(eng, rf, "on_map_start");
            self.host().long = outer;
        }
    }

    /// Calls handler `rf` with no arguments. A failure is logged; a deadline also pauses
    /// the script.
    pub(crate) fn fire(&self, eng: &mut dyn EngineApi, rf: c_int, what: &str) {
        self.hook::<()>(eng, rf, |_| 0, 0, None, what);
    }

    /// Calls a hook handler: `push` pushes its arguments and returns their count. Returns
    /// what the handler asked for and, for a before handler, its argument edits. A failed
    /// call asks for nothing and edits nothing.
    /// Runs `call` with `model` as what `hl.model_data` reads.
    pub(crate) fn lending<T>(&self, model: Option<&[u8]>, call: impl FnOnce() -> T) -> T {
        if model.is_none() && self.host().model.is_none() {
            return call();
        }
        let lent = model.map(|m| m as *const [u8]);
        let outer = std::mem::replace(&mut self.host().model, lent);
        let out = call();
        self.host().model = outer;
        out
    }

    pub(crate) fn hook<R: LuaValue>(
        &self,
        eng: &mut dyn EngineApi,
        rf: c_int,
        push: impl FnOnce(*mut lua_State) -> c_int,
        count: usize,
        frame: Option<*mut Frame>,
        what: &str,
    ) -> Status<R> {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state.
        unsafe {
            let host: *mut HostState = self.host;
            // Nearly every call: the state runs nothing and the handler answers nothing.
            if (*host).eng.is_none() && count <= 4 {
                lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
                let nargs = push(l);
                (*host).frame = frame;
                let ran = self.exec_idle(erase(eng), nargs);
                (*host).frame = None;
                if ran.is_ok() && lua_gettop(l) == 0 {
                    return Status::Ignored;
                }
                return self.replied(ran, 0, eng, frame, what);
            }
            let base = lua_gettop(l);
            // A hook with many vectors needs more than the stack keeps free.
            lua_checkstack(l, 4 * MAX_ARGS as c_int);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            let nargs = push(l);
            let outer = std::mem::replace(&mut self.host().frame, frame);
            let ran = self.exec(&mut *eng, nargs, LUA_MULTRET);
            self.host().frame = outer;
            self.replied(ran, base, eng, frame, what)
        }
    }

    /// What a handler that left its results above `base` answers.
    ///
    /// SAFETY: as for [`reply`], on the main thread of this state.
    unsafe fn replied<R: LuaValue>(
        &self,
        ran: Result<(), Fault>,
        base: c_int,
        eng: &mut dyn EngineApi,
        frame: Option<*mut Frame>,
        what: &str,
    ) -> Status<R> {
        let map = self.host().map_serial;
        let out = ran.and_then(|()| reply::<R>(self.l, base, eng, map, what).map_err(Fault::Error));
        lua_settop(self.l, base);
        out.unwrap_or_else(|f| {
            self.fault(what, f);
            if let Some(frame) = frame {
                (*frame).edits.clear();
            }
            Status::Ignored
        })
    }

    pub(crate) fn addon(&self) -> Option<Arc<Addon>> {
        self.host().data.as_ref().map(|d| Arc::clone(&d.addon))
    }

    /// The command of `hl.command` called `name` that takes `place`.
    pub(crate) fn command_named(&self, name: &str, place: usize) -> Option<Arc<cmds::Command>> {
        let commands = &self.host().commands;
        commands
            .iter()
            .find(|c| c.info.places[place] && c.info.name.eq_ignore_ascii_case(name))
            .cloned()
    }

    pub(crate) fn command_infos(&self) -> Vec<cmds::Info> {
        let commands = &self.host().commands;
        commands.iter().map(|c| c.info.clone()).collect()
    }

    pub(crate) fn cvar_records(&self) -> Vec<settings::Record> {
        self.host().cvars.clone()
    }

    /// Calls `run` of a command with the player, the arguments and the text after the name.
    /// True when it returned true.
    pub(crate) fn run_command(
        &self,
        eng: &mut dyn EngineApi,
        rf: c_int,
        player: u16,
        args: &[String],
        text: &str,
    ) -> bool {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state.
        unsafe {
            let base = lua_gettop(l);
            lua_checkstack(l, 8);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            lua_pushnumber(l, f64::from(player));
            let list = args.iter().map(|a| Val::Str(a.clone())).collect();
            life::push(l, &Val::List(list));
            life::push_text(l, text);
            let taken = match self.exec_plain(eng, 3, 1) {
                Ok(()) => lua_toboolean(l, -1) != 0,
                Err(f) => {
                    self.fault("command", f);
                    false
                }
            };
            lua_settop(l, base);
            taken
        }
    }

    /// Calls the handler of a `hl.query_cvar`, once, and drops it.
    pub(crate) fn run_answer(
        &self,
        eng: &mut dyn EngineApi,
        rf: c_int,
        player: u16,
        name: &str,
        value: Option<&str>,
    ) {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state.
        unsafe {
            let base = lua_gettop(l);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
            lua_pushnumber(l, f64::from(player));
            life::push_text(l, name);
            match value {
                Some(value) => life::push_text(l, value),
                None => lua_pushnil(l),
            }
            if let Err(f) = self.exec_plain(eng, 3, 0) {
                self.fault("cvar answer", f);
            }
            lua_settop(l, base);
        }
    }

    /// Calls a client command handler. True when the script handled the command.
    pub(crate) fn guard(&self) -> &Guard {
        &self.guard
    }

    pub(crate) fn serial(&self) -> u64 {
        self.host().serial
    }

    /// Calls a callback of a socket. Nothing when the script has closed it. A closed
    /// socket is forgotten first.
    pub(crate) fn socket_said(
        &self,
        eng: &mut dyn EngineApi,
        (id, event): (u32, usize),
        push: crate::hub::Push,
    ) {
        let l = self.l;
        let Some(rf) = self.host().net.sockets.get(&id).map(|s| s.callbacks[event]) else {
            return;
        };
        // SAFETY: the state is open; `rf` is a callback the socket still holds.
        unsafe {
            let base = lua_gettop(l);
            lua_checkstack(l, 8);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            if event == crate::net::CLOSED {
                crate::net::forget(self.host(), l, id);
            }
            let n = push(l);
            if let Err(f) = self.exec_plain(eng, n, 0) {
                self.fault("socket callback", f);
            }
            lua_settop(l, base);
        }
    }

    /// Ends what the script has open on the network.
    pub(crate) fn close_network(&self) {
        self.host().net.close();
    }

    /// Calls the callback of an answer, once.
    pub(crate) fn answer(&self, eng: &mut dyn EngineApi, rf: c_int, push: crate::hub::Push) {
        let l = self.l;
        // SAFETY: the state is open; `rf` is a reference of this state, whose serial the
        // answer carries.
        unsafe {
            let base = lua_gettop(l);
            lua_checkstack(l, 8);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
            let n = push(l);
            if let Err(f) = self.exec_plain(eng, n, 0) {
                self.fault("callback", f);
            }
            lua_settop(l, base);
        }
    }

    pub(crate) fn command(&self, eng: &mut dyn EngineApi, rf: c_int, ent: u16, args: &str) -> bool {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state.
        unsafe {
            let base = lua_gettop(l);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            lua_pushnumber(l, f64::from(ent));
            crate::life::push_text(l, args);
            let handled = match self.exec_plain(eng, 2, 1) {
                Ok(()) => lua_toboolean(l, -1) != 0,
                Err(f) => {
                    self.fault("client command", f);
                    false
                }
            };
            lua_settop(l, base);
            handled
        }
    }

    pub(crate) fn cvar_changed(&self, eng: &mut dyn EngineApi, rf: c_int, change: &CvarChange) {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state, and each
        // text is pushed with its own length.
        unsafe {
            let base = lua_gettop(l);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            for text in [&change.name, &change.old, &change.new] {
                crate::life::push_text(l, text);
            }
            if let Err(f) = self.exec_plain(eng, 3, 0) {
                self.fault("cvar listener", f);
            }
            lua_settop(l, base);
        }
    }

    pub(crate) fn menu_select(&self, eng: &mut dyn EngineApi, rf: c_int, ent: u16, key: u8) {
        let l = self.l;
        // SAFETY: the state is open; the handler reference was made by this state.
        unsafe {
            let base = lua_gettop(l);
            lua_rawgeti(l, LUA_REGISTRYINDEX, rf);
            lua_pushnumber(l, f64::from(ent));
            lua_pushnumber(l, f64::from(key));
            if let Err(f) = self.exec_plain(eng, 2, 0) {
                self.fault("menu select", f);
            }
            lua_settop(l, base);
        }
    }

    pub(crate) fn fault(&self, what: &str, f: Fault) {
        let host = self.host();
        match f {
            Fault::Deadline => {
                host.pause.pause();
                (host.log)(
                    Level::Error,
                    &format!(
                        "tinyhlds: script {} paused: {what} ran past its {} us deadline",
                        host.name,
                        host.long.unwrap_or(self.deadline).as_micros()
                    ),
                );
            }
            Fault::Error(msg) => {
                (host.log)(
                    Level::Error,
                    &format!("tinyhlds: script {} error in {what}: {msg}", host.name),
                );
            }
        }
    }

    /// [`Runtime::exec`] of a callback that is no before handler. It may run inside one,
    /// whose arguments `hl.set_arg` must not reach.
    ///
    /// SAFETY: as for `exec`.
    pub(crate) unsafe fn exec_plain(
        &self,
        eng: &mut dyn EngineApi,
        nargs: c_int,
        nres: c_int,
    ) -> Result<(), Fault> {
        let outer = self.host().frame.take();
        let ran = self.exec(eng, nargs, nres);
        self.host().frame = outer;
        ran
    }

    /// Runs the function below the `nargs` arguments on top of the stack under the
    /// deadline, with `eng` as the engine the host functions use. Replaces the function
    /// and its arguments with its results, or with nothing on a failure.
    ///
    /// SAFETY: the caller pushed the function and its arguments onto this state.
    unsafe fn exec(&self, eng: &mut dyn EngineApi, nargs: c_int, nres: c_int) -> Result<(), Fault> {
        self.exec_on(self.l, eng, nargs, nres)
    }

    /// [`Runtime::exec`] on the thread `l` of this state.
    ///
    /// SAFETY: as for `exec`, with `l` a thread of this state.
    pub(crate) unsafe fn exec_on(
        &self,
        l: *mut lua_State,
        eng: &mut dyn EngineApi,
        nargs: c_int,
        nres: c_int,
    ) -> Result<(), Fault> {
        crate::hub::assert_unlocked();
        let base = lua_gettop(l) - nargs - 1;
        // A call inside a call (an action ran a hook of this script) keeps the outer
        // call's deadline, and gives the outer call its engine back.
        let outer = self.host().eng.replace(erase(eng));
        // A state that waits for another one counts again while it is called back.
        let waits_since = self.host().waits_since.take();
        if outer.is_none() {
            self.host().lent_ns = 0;
            watchdog::arm(&self.guard, self.host().long.unwrap_or(self.deadline));
        } else if let Some(since) = waits_since {
            watchdog::resume(&self.guard, Moment::now().nanos_since(since));
        }
        let st = lua_pcall(l, nargs, nres, 0);
        let hit = outer.is_none() && watchdog::disarm(&self.guard);
        if outer.is_some() && waits_since.is_some() && watchdog::suspend(&self.guard) {
            self.host().waits_since = Some(Moment::now());
        }
        self.host().eng = outer;
        if st == 0 {
            return Ok(());
        }
        let fault = if hit {
            Fault::Deadline
        } else {
            Fault::Error(error_text(l))
        };
        lua_settop(l, base);
        Err(fault)
    }

    /// [`Runtime::exec_on`] on the main thread of a state that runs nothing, with all results.
    /// They are all that is on its stack.
    ///
    /// SAFETY: as there.
    #[inline]
    pub(crate) unsafe fn exec_idle(
        &self,
        eng: *mut dyn EngineApi,
        nargs: c_int,
    ) -> Result<(), Fault> {
        crate::hub::assert_unlocked();
        let host = self.host;
        debug_assert_eq!(lua_gettop(self.l), nargs + 1);
        (*host).eng = Some(eng);
        (*host).lent_ns = 0;
        watchdog::arm(&self.guard, (*host).long.unwrap_or(self.deadline));
        let status = lua_pcall(self.l, nargs, LUA_MULTRET, 0);
        let hit = watchdog::disarm(&self.guard);
        (*host).eng = None;
        if status == 0 {
            return Ok(());
        }
        let fault = if hit {
            Fault::Deadline
        } else {
            Fault::Error(error_text(self.l))
        };
        lua_settop(self.l, 0);
        Err(fault)
    }

    // The host box is reached through `&self` because the Lua functions hold the same
    // pointer. Only the sim thread calls this, and no borrow lives across a Lua call.
    #[allow(clippy::mut_from_ref)]
    pub(crate) fn host(&self) -> &mut HostState {
        // SAFETY: `host` is the box `open` made; it lives until `drop`.
        unsafe { &mut *self.host }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // Forget the state first, so the watchdog cannot touch it after it is closed.
        watchdog::unregister(&self.guard);
        // What others have found in this state is gone.
        if let Some(addon) = self.addon() {
            addon.peers.changed();
        }
        self.guard.close();
        // SAFETY: the state and its host box were created by `open` and are freed once here.
        unsafe {
            lua_close(self.l);
            drop(Box::from_raw(self.host));
        }
    }
}

/// What the results above `base` ask for: nothing, or `hl.BLOCK` or `hl.OVERRIDE` first
/// and then the result of the hook.
///
/// SAFETY: `l` is an open state whose values above `base` are one call's results.
unsafe fn reply<R: LuaValue>(
    l: *mut lua_State,
    base: c_int,
    eng: &mut dyn EngineApi,
    map: u32,
    what: &str,
) -> Result<Status<R>, String> {
    let n = lua_gettop(l) - base;
    if n == 0 || lua_type(l, base + 1) != LUA_TLIGHTUSERDATA {
        return Ok(Status::Ignored);
    }
    let tag = lua_touserdata(l, base + 1) as *const u8;
    let (block, word) = if std::ptr::eq(tag, &api::BLOCK) {
        (true, "BLOCK")
    } else if std::ptr::eq(tag, &api::OVERRIDE) {
        (false, "OVERRIDE")
    } else {
        return Ok(Status::Ignored);
    };
    // A result that may be nothing is nothing when the script gives none.
    if n < 2 && matches!(R::KIND, Kind::OptEnt | Kind::OptVec3) {
        lua_settop(l, base + 2);
    } else if R::KIND != Kind::Unit && n < 2 {
        return Err(format!(
            "{what}: hl.{word} needs a value: this hook has a result"
        ));
    }
    if matches!(R::KIND, Kind::Ent | Kind::OptEnt) {
        crate::world::deref_at(eng, map, l, base + 2).map_err(|e| format!("{what}: {e}"))?;
    }
    let value = values::read(l, base + 2, R::KIND, eng).map_err(|e| format!("{what}: {e}"))?;
    let Some(value) = R::take(value) else {
        return Err(format!("{what}: this result cannot be set"));
    };
    Ok(if block {
        Status::Supercede(value)
    } else {
        Status::Override(value)
    })
}

/// Erases the lifetime of an engine reference for the duration of one call. The
/// pointer is cleared before `exec` returns, so it never outlives the borrow.
fn erase(eng: &mut dyn EngineApi) -> *mut (dyn EngineApi + 'static) {
    let p: *mut (dyn EngineApi + '_) = eng;
    // SAFETY: a fat pointer's layout does not depend on the lifetime; the pointer is
    // dereferenced only while `exec` holds the borrow.
    unsafe { std::mem::transmute::<*mut (dyn EngineApi + '_), *mut (dyn EngineApi + 'static)>(p) }
}

/// Leaves the function of a script that every plugin gets on the stack, or an error and false.
/// The first plugin parses it, and the others take its bytecode: that is faster, and leaves
/// no garbage of a parser in each state.
///
/// SAFETY: `l` is an open state with room for one value.
pub(crate) unsafe fn load_built_in(l: *mut lua_State, source: &'static str) -> bool {
    type Parsed = (&'static str, Arc<[u8]>);
    static PARSED: Mutex<Vec<Parsed>> = Mutex::new(Vec::new());
    unsafe extern "C-unwind" fn write(
        _: *mut lua_State,
        part: *const c_void,
        len: usize,
        to: *mut c_void,
    ) -> c_int {
        // SAFETY: `to` is the vector below, and Lua hands over `len` bytes.
        unsafe {
            let part = std::slice::from_raw_parts(part.cast::<u8>(), len);
            (*to.cast::<Vec<u8>>()).extend_from_slice(part);
        }
        0
    }
    let load = |code: &[u8], mode: &CStr| {
        let start = code.as_ptr() as *const c_char;
        luaL_loadbufferx(l, start, code.len(), c"=hl".as_ptr(), mode.as_ptr()) == 0
    };
    let parsed = || PARSED.lock().unwrap_or_else(|e| e.into_inner());
    let known = parsed()
        .iter()
        .find(|(text, _)| std::ptr::eq(*text, source))
        .map(|(_, code)| Arc::clone(code));
    if let Some(code) = known {
        return load(&code, c"b");
    }
    // lossy: a built-in script
    if !load(source.as_bytes(), c"t") {
        return false;
    }
    let mut code = Vec::new();
    if lua_dump(l, write, (&raw mut code).cast()) == 0 {
        parsed().push((source, code.into()));
    }
    true
}

/// The message of the error on top of the stack, copied out.
///
/// SAFETY: the state is open and has an error value or a string on top.
unsafe fn error_text(l: *mut lua_State) -> String {
    let p = lua_tolstring(l, -1, std::ptr::null_mut());
    if p.is_null() {
        return "error with no message".to_string();
    }
    gs_proto::text::decode(std::ffi::CStr::from_ptr(p).to_bytes()).into_owned()
}

/// Makes the registry a list for the first functions that are kept there. They would be
/// found by hash otherwise, which each call of a handler does.
///
/// SAFETY: `l` is an open state.
unsafe fn room_for_references(l: *mut lua_State) {
    let refs = [(); 128].map(|()| {
        lua_pushboolean(l, 1);
        luaL_ref(l, LUA_REGISTRYINDEX)
    });
    for rf in refs.into_iter().rev() {
        luaL_unref(l, LUA_REGISTRYINDEX, rf);
    }
}

/// Lets the garbage of a small state grow to twice what the state uses before Lua collects
/// it, and that of a large one, as usual, to once.
///
/// SAFETY: `l` is an open state.
unsafe fn collect_by_size(l: *mut lua_State) {
    const SMALL_KB: c_int = 4096;
    /// Runs in each collection, as its object is garbage at once, and leaves the next object.
    unsafe extern "C-unwind" fn next(l: *mut lua_State) -> lua_Ret {
        let small = lua_gc(l, LUA_GCCOUNT, 0) < SMALL_KB;
        lua_gc(l, LUA_GCSETPAUSE, if small { 300 } else { 200 });
        lua_newuserdata(l, 1);
        lua_pushvalue(l, lua_upvalueindex(1));
        lua_setmetatable(l, -2);
        0
    }
    lua_newtable(l);
    lua_pushvalue(l, -1);
    lua_pushcclosure(l, next, 1);
    lua_setfield(l, -2, c"__gc".as_ptr());
    lua_getfield(l, -1, c"__gc".as_ptr());
    lua_call(l, 0, 0);
    lua_pop(l, 1);
}

/// Opens the sandbox libraries, removes what a script must not reach, and installs `hl`.
///
/// SAFETY: `l` is an open state and `host` is the box of its `HostState`.
unsafe fn open_sandbox(l: *mut lua_State, host: *mut HostState) {
    let libs: [(lua_CFunction, &str); 6] = [
        (luaopen_base, ""),
        (luaopen_table, "table"),
        (luaopen_string, "string"),
        (luaopen_math, "math"),
        (luaopen_bit, "bit"),
        (luaopen_jit, "jit"),
    ];
    for (f, name) in libs {
        lua_pushcfunction(l, f);
        lua_pushlstring(l, name.as_ptr() as *const c_char, name.len());
        lua_call(l, 1, 0);
    }
    for name in REMOVED {
        lua_pushnil(l);
        lua_setglobal(l, name.as_ptr());
    }
    lua_getglobal(l, c"string".as_ptr());
    lua_pushnil(l);
    lua_setfield(l, -2, c"dump".as_ptr());
    lua_pop(l, 1);

    lua_newtable(l);
    for (name, f) in api::FUNCTIONS {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    for (index, binding) in bind::all().enumerate() {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushnumber(l, index as f64);
        lua_pushcclosure(l, api::on_hook, 2);
        let name = CString::new(binding.lua).unwrap_or_default();
        lua_setfield(l, -2, name.as_ptr());
    }
    for (name, tag) in [(c"BLOCK", &api::BLOCK), (c"OVERRIDE", &api::OVERRIDE)] {
        lua_pushlightuserdata(l, tag as *const u8 as *mut c_void);
        lua_setfield(l, -2, name.as_ptr());
    }
    for (index, (name, _)) in gs_hooks::actions::ACTIONS.iter().enumerate() {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushnumber(l, index as f64);
        lua_pushcclosure(l, act::action, 2);
        let name = CString::new(*name).unwrap_or_default();
        lua_setfield(l, -2, name.as_ptr());
    }
    let timers: [(_, lua_CFunction); 9] = [
        (c"field", data::find),
        (c"get", data::get),
        (c"set", data::set),
        (c"rules_get", data::rules_get),
        (c"rules_set", data::rules_set),
        (c"timer", act::timer),
        (c"cancel_timer", act::cancel_timer),
        (c"add_cvar_listener", act::add_cvar_listener),
        (c"remove_cvar_listener", act::remove_cvar_listener),
    ];
    for (name, f) in timers {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    for (name, f) in cmds::FUNCTIONS
        .into_iter()
        .chain(settings::FUNCTIONS)
        .chain(crate::world::FUNCTIONS)
        .chain(crate::sight::FUNCTIONS)
        .chain(crate::helpers::FUNCTIONS)
        .chain(crate::objects::FUNCTIONS)
    {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    life::install(l, host);
    msg::install(l, host);
    lua_setglobal(l, c"hl".as_ptr());
}

#[cfg(test)]
mod nested_tests {
    use std::sync::Mutex;

    use gs_mod::testutil::MockEngine;

    use super::*;

    /// A command, a cvar listener and a menu callback can run while a before handler of
    /// the same script is open.
    #[test]
    fn a_nested_callback_cannot_edit_the_outer_hooks_arguments() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&lines);
        let sink: Sink = Arc::new(move |_, m: &str| out.lock().unwrap().push(m.to_string()));
        let rt = Runtime::open(
            "nested",
            sink,
            PauseHandle::default(),
            Duration::from_secs(1),
            true,
        )
        .expect("open");
        let mut eng = MockEngine::default();
        let src = b"local function try() hl.log(tostring((pcall(hl.set_arg, 'damage', 1)))) end
                    hl.on_command('a', try) hl.on_menu_select(try) hl.on_command('b', try)";
        rt.load_chunk(&mut eng, "nested", src).expect("load");
        let rfs: Vec<c_int> = rt
            .take_pending()
            .into_iter()
            .map(|p| match p {
                Pending::Command(_, rf)
                | Pending::Menu(rf)
                | Pending::Hook(_, rf, _)
                | Pending::Sight(_, _, rf) => rf,
            })
            .collect();
        let mut outer = Frame::new(&["damage"]);
        rt.host().frame = Some(&raw mut outer);
        rt.command(&mut eng, rfs[0], 1, "");
        rt.menu_select(&mut eng, rfs[1], 1, 1);
        let change = CvarChange {
            name: "x".into(),
            old: "0".into(),
            new: "1".into(),
        };
        rt.cvar_changed(&mut eng, rfs[2], &change);
        let said = "tinyhlds: script nested: false";
        assert_eq!(*lines.lock().unwrap(), [said, said, said]);
        let frame = rt.host().frame.take().expect("the outer frame");
        assert!(std::ptr::eq(frame, &raw const outer));
        assert!(outer.edits.is_empty());
    }
}
