//! Lua script plugins on LuaJIT.
//!
//! A `ScriptPlugin` is one gs-mod plugin with one Lua state. Its handlers are registered
//! through the normal `Registrar` hooks, so the host's budgets and stats apply unchanged.
//! A call that runs past the script's deadline (5 ms by default) pauses the script.
//!
//! - `vm`: the state, the sandbox and the calls into it.
//! - `api`: the `hl` table.
//!
//! `luajit_sys::watchdog` is the deadline thread.

mod access;
mod act;
mod api;
mod bind;
mod cfg;
mod classes;
mod cmds;
mod constants;
mod data;
mod db;
mod extras;
mod fast;
mod files;
mod geo;
mod helpers;
mod hub;
mod json;
mod kit;
mod lang;
mod life;
mod logs;
mod manager;
mod messages;
mod msg;
mod net;
mod objects;
mod peers;
mod players;
#[cfg(test)]
mod reference;
mod rights;
mod saving;
mod settings;
mod sight;
#[cfg(feature = "database")]
mod sql_mysql;
#[cfg(feature = "database")]
mod sql_sqlite;
mod stats;
mod stats_hooks;
mod stats_lua;
mod store;
mod tools;
mod ui;
mod values;
mod vm;
mod web;
#[cfg(windows)]
mod win;
mod world;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gs_hooks::surface::EngineApi;
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::{Plugin, PluginInfo, Registrar};
use vm::{Pending, Runtime};

pub use manager::Addons;

/// The default deadline of one call into a script.
pub const DEFAULT_DEADLINE: Duration = Duration::from_millis(5);

/// A Lua script as a gs-mod plugin. Build it with `from_source` or `from_file`.
pub struct ScriptPlugin {
    name: &'static str,
    source: Vec<u8>,
    deadline: Duration,
    jit: bool,
    runtime: Option<Arc<Runtime>>,
    /// The chunk name, which errors show before the line.
    chunk: String,
    /// What a plugin of `addons/th` has, and where the manager finds its state.
    managed: Option<(Arc<manager::PluginData>, Arc<manager::Out>)>,
}

impl ScriptPlugin {
    /// A script named `name` with the given source. The source must be Lua text;
    /// a bytecode chunk is refused when the plugin loads.
    pub fn from_source(name: &str, source: impl AsRef<[u8]>) -> Self {
        ScriptPlugin {
            name: intern(name),
            source: source.as_ref().to_vec(),
            deadline: DEFAULT_DEADLINE,
            jit: true,
            runtime: None,
            chunk: name.to_string(),
            managed: None,
        }
    }

    /// The plugin of a folder of `addons/th/scripting`, whose entry file is `file`.
    pub(crate) fn managed(
        data: Arc<manager::PluginData>,
        out: Arc<manager::Out>,
        file: &str,
        source: Vec<u8>,
    ) -> Self {
        let mut plugin = ScriptPlugin::from_source(data.name, source);
        plugin.chunk = format!("@scripting/{}/{file}", data.name);
        plugin.managed = Some((data, out));
        plugin
    }

    /// A script named `name` read from `path`.
    pub fn from_file(name: &str, path: impl AsRef<Path>) -> std::io::Result<Self> {
        Ok(Self::from_source(name, std::fs::read(path)?))
    }

    /// Sets the deadline of one call into this script.
    pub fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// Turns the JIT off for this script, as `jit.off()` does. On by default.
    pub fn with_jit(mut self, on: bool) -> Self {
        self.jit = on;
        self
    }

    fn rt(&self) -> Option<&Runtime> {
        self.runtime.as_deref()
    }
}

/// A plugin name for `PluginInfo`, which holds `&'static str`. Each distinct name is
/// leaked once, so reloading a script does not grow the table.
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&known) = names.get(name) {
        return known;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(leaked);
    leaked
}

impl<G: 'static> Plugin<G> for ScriptPlugin {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: self.name,
            version: env!("CARGO_PKG_VERSION"),
            author: "script",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String> {
        let rt = Arc::new(Runtime::open(
            self.name,
            match &self.managed {
                Some((data, _)) => data.addon.sink(reg.log()),
                None => reg.log(),
            },
            reg.pause_handle(),
            self.deadline,
            self.jit,
        )?);
        if self.managed.is_some() {
            rt.long(Some(vm::EVENT_DEADLINE));
        }
        act::connect(&rt, reg.actions());
        if let Some((data, out)) = &self.managed {
            rt.manage(Arc::clone(data));
            out.set(Arc::clone(&rt));
        }
        let ran = rt.load_chunk(reg.eng(), &self.chunk, &self.source);
        // A plugin that stopped itself does not load, even when it caught the error.
        if let Some(reason) = rt.failed() {
            return Err(format!("{}: {reason}", self.name));
        }
        ran?;
        if rt.has_event(life::PRECACHE) {
            let rt = Arc::clone(&rt);
            // The world has spawned: the game has precached its own files.
            reg.post_spawn(PRIORITY_DEFAULT, move |_, eng, spawned, _| {
                if spawned.ent == 0 {
                    rt.event(eng, life::PRECACHE, &[]);
                }
                Status::Ignored
            });
        }
        if !rt.command_infos().is_empty() {
            let own = Arc::clone(&rt);
            reg.pre_client_command(PRIORITY_DEFAULT, move |_, eng, a| {
                match cmds::client_line(&own, eng, a.ent, a.cmd) {
                    true => Status::Supercede(true),
                    false => Status::Ignored,
                }
            });
            let own = Arc::clone(&rt);
            reg.pre_console_command(PRIORITY_DEFAULT, move |_, eng, a| {
                match cmds::server_line(&own, eng, a.args) {
                    true => Status::Supercede(true),
                    false => Status::Ignored,
                }
            });
        }
        players::hooks(reg, &rt.common());
        stats_hooks::bind(reg, &rt);
        objects::hooks(reg, &rt);
        ui::hooks(reg);
        let (keys, menus) = (rt.menu_keys(), Arc::clone(&rt));
        reg.on_menu_select(move |eng, ent, key| menus.menu_select(eng, keys, ent, key));
        for p in rt.take_pending() {
            match p {
                Pending::Hook(index, rf, class) => bind::bind(reg, &rt, index, rf, class),
                Pending::Sight(event, filter, rf) => sight::bind(reg, &rt, event, *filter, rf),
                Pending::Menu(rf) => {
                    let rt = Arc::clone(&rt);
                    reg.on_menu_select(move |eng, ent, key| rt.menu_select(eng, rf, ent, key));
                }
                Pending::Command(name, rf) => {
                    let rt = Arc::clone(&rt);
                    reg.client_command(&name, move |eng, ent, args| {
                        if rt.command(eng, rf, ent, args) {
                            Status::Supercede(true)
                        } else {
                            Status::Ignored
                        }
                    });
                }
            }
        }
        rt.long(None);
        self.runtime = Some(rt);
        Ok(())
    }

    fn map_start(&mut self, eng: &mut dyn EngineApi) {
        if let Some(rt) = self.rt() {
            rt.map_start(eng);
        }
    }
}
