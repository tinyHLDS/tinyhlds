//! The plugin host: loads and unloads plugins on the sim thread, runs their
//! callbacks, enforces per-frame budgets, and prints `list` and `stats`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use gs_engine::log::{Level, Sink};
use gs_engine::signon::FrameHost;
use gs_engine::spawn::GameHooks;
use gs_hooks::actions::Action;
use gs_hooks::surface::{CvarHandle, EngineApi};
use gs_hooks::{CombatHooks, HookId, Status, PRIORITY_DEFAULT};

use crate::actions::{Actions, Hub};
use crate::clock::{self, Timer};
use crate::ctl::Ctl;
use crate::jobs::{Done, JobPool, Workers};
use crate::plugin::{Plugin, PluginId, PluginInfo};
use crate::registrar::{CombatRemover, Command, MenuHandler, Registrar, Remover};

/// Frames in a row over budget before a plugin is paused.
const OVER_BUDGET_LIMIT: u32 = 3;

/// The host's settings.
#[derive(Clone, Copy, Debug)]
pub struct HostConfig {
    /// Time a plugin may take in one frame, by default for each plugin.
    pub budget: Duration,
    /// Threads that run plugin jobs.
    pub job_workers: usize,
}

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            budget: Duration::from_micros(500),
            job_workers: 2,
        }
    }
}

/// One loaded plugin and what it holds.
struct Slot<G: 'static> {
    id: PluginId,
    info: PluginInfo,
    plugin: Box<dyn Plugin<G>>,
    ctl: Arc<Ctl>,
    removers: Vec<Remover<G>>,
    combat_removers: Vec<CombatRemover>,
    cvars: Vec<CvarHandle>,
    budget: Duration,
    /// Frames in a row over budget.
    over: u32,
}

type Table = BTreeMap<String, (PluginId, Command)>;

/// Closes the plugin menu of a player in the game; false when there is none at this
/// server time.
pub type MenuGate<G> = fn(&mut G, u16, f32) -> bool;

/// Removes the Combat handlers left pending by earlier unloads, when `combat` is given.
fn settle_pending(pending: &mut Vec<CombatRemover>, combat: Option<&mut CombatHooks>) {
    if let Some(c) = combat {
        for remove in pending.drain(..) {
            remove(c);
        }
    }
}

/// What a [`Manager`] works with when it may load and unload plugins.
pub struct Ctx<'a, G: 'static> {
    pub hooks: &'a mut GameHooks<G>,
    pub combat: Option<&'a mut CombatHooks>,
    pub eng: &'a mut dyn EngineApi,
}

/// The owner of a set of plugins: it decides which run, and tells them about the map.
pub trait Manager<G: 'static>: Send + 'static {
    /// `map` is about to be spawned.
    fn before_map(&mut self, host: &mut PluginHost<G>, map: &str, ctx: Ctx<'_, G>);
    /// Once a frame, at a point where no hook runs.
    fn frame(&mut self, host: &mut PluginHost<G>, ctx: Ctx<'_, G>);
    fn map_start(&mut self, host: &mut PluginHost<G>, eng: &mut dyn EngineApi);
    fn map_end(&mut self, host: &mut PluginHost<G>, eng: &mut dyn EngineApi);
    fn shutdown(&mut self, host: &mut PluginHost<G>, eng: &mut dyn EngineApi);
    /// The words after the manager's console command. Returns what it prints.
    fn command(
        &mut self,
        host: &mut PluginHost<G>,
        args: &[String],
        hooks: &mut GameHooks<G>,
    ) -> String;
}

/// The loaded native plugins, owned by the sim thread beside the game's hooks.
pub struct PluginHost<G: 'static> {
    slots: Vec<Slot<G>>,
    next: u16,
    /// Client commands by name. One pre handler on `client_command` serves all of them.
    table: Arc<Mutex<Table>>,
    command_hook: Option<HookId>,
    /// The `on_menu_select` handlers.
    menus: Arc<Mutex<Vec<(PluginId, MenuHandler)>>>,
    /// The game's answer to "is the plugin menu of this player still open", which closes it.
    menu_gate: Option<MenuGate<G>>,
    /// The player and slot keys of the `show_menu` the game runs now.
    opening: Option<(u16, i32)>,
    /// Combat handlers of plugins unloaded while no `CombatHooks` was given. They are
    /// removed at the next `load` or `unload` that is given one. Until then their plugin is
    /// paused, so they do nothing.
    pending_combat: Vec<CombatRemover>,
    hub: Arc<Hub>,
    /// The plugin and the name of the queued action the game runs now.
    running: Option<(PluginId, &'static str)>,
    jobs: JobPool,
    done: Receiver<Done>,
    /// Finished jobs whose frame has not yet ended: they wait for the next `pump`.
    held: Vec<Done>,
    log: Sink,
    config: HostConfig,
    manager: Option<Box<dyn Manager<G>>>,
    /// Last, so the plugins drop before their job threads are joined.
    _workers: Workers,
}

impl<G: 'static> PluginHost<G> {
    /// An empty host. Warnings and pauses go to `log`.
    pub fn new(config: HostConfig, log: Sink) -> Self {
        let (jobs, done, workers) = JobPool::start(config.job_workers);
        PluginHost {
            slots: Vec::new(),
            next: 0,
            table: Arc::new(Mutex::new(BTreeMap::new())),
            command_hook: None,
            menus: Arc::default(),
            menu_gate: None,
            opening: None,
            pending_combat: Vec::new(),
            hub: Arc::default(),
            running: None,
            jobs,
            done,
            held: Vec::new(),
            log,
            config,
            manager: None,
            _workers: workers,
        }
    }

    /// Turns the actions on, with the game's first step of them.
    pub fn set_actions(&mut self, begin: gs_hooks::actions::BeginFn) {
        let _ = self.hub.begin.set(begin);
    }

    /// Turns `on_menu_select` on. `take` closes the plugin menu of a player, and is
    /// false when the menu has run out or the game has shown another one since. Set this before plugins load.
    pub fn set_menus(&mut self, take: MenuGate<G>) {
        self.menu_gate = Some(take);
    }

    /// Sets the manager, which the server then calls.
    pub fn set_manager(&mut self, manager: Box<dyn Manager<G>>) {
        self.manager = Some(manager);
    }

    fn manage<R>(&mut self, f: impl FnOnce(&mut dyn Manager<G>, &mut Self) -> R) -> Option<R> {
        let mut manager = self.manager.take()?;
        let out = f(manager.as_mut(), self);
        self.manager = Some(manager);
        Some(out)
    }

    /// The time plugin `id` has used in all, in nanoseconds.
    pub fn used_ns(&self, id: PluginId) -> Option<u64> {
        self.slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.ctl.total_ns())
    }

    /// The job pool, for plugins that start jobs outside `load`.
    pub fn jobs(&self) -> JobPool {
        self.jobs.clone()
    }

    /// Loads `plugin`: runs its `load` against `hooks`, and keeps what it registered.
    /// On error nothing stays registered. Commands and cvars are registered through `eng`.
    /// Combat hooks register on `combat`; a plugin that registers one with `combat` None
    /// fails to load.
    pub fn load(
        &mut self,
        plugin: Box<dyn Plugin<G>>,
        hooks: &mut GameHooks<G>,
        eng: &mut dyn EngineApi,
        combat: Option<&mut CombatHooks>,
    ) -> Result<PluginId, String> {
        self.load_beside(plugin, None, hooks, eng, combat)
    }

    /// [`PluginHost::load`] of a plugin that may take the command names of `old`, which the
    /// caller unloads afterwards.
    pub fn load_beside(
        &mut self,
        mut plugin: Box<dyn Plugin<G>>,
        old: Option<PluginId>,
        hooks: &mut GameHooks<G>,
        eng: &mut dyn EngineApi,
        mut combat: Option<&mut CombatHooks>,
    ) -> Result<PluginId, String> {
        let info = plugin.info();
        if self.next == u16::MAX {
            return Err(format!("{}: too many plugins", info.name));
        }
        settle_pending(&mut self.pending_combat, combat.as_deref_mut());
        let id = PluginId(self.next);
        let ctl = Arc::new(Ctl::default());
        let mut reg = Registrar::new(
            &mut *hooks,
            combat.as_deref_mut(),
            &mut *eng,
            id,
            Arc::clone(&ctl),
            self.jobs.clone(),
            self.log.clone(),
            Arc::clone(&self.hub),
        );
        let actions = reg.actions();
        self.hub.loading.store(true, Relaxed);
        let loaded = {
            let _in = actions.enter();
            plugin.load(&mut reg)
        };
        self.hub.loading.store(false, Relaxed);
        let Registrar {
            removers,
            commands,
            menus,
            cvars,
            combat_removers,
            missing_combat,
            ..
        } = reg;
        let mut removers = removers;
        let mut combat_removers = combat_removers;
        let clash = {
            let table = self.lock_table();
            commands.iter().enumerate().find_map(|(i, (name, _))| {
                let taken = table
                    .get(name)
                    .is_some_and(|(owner, _)| Some(*owner) != old)
                    || commands[..i].iter().any(|(earlier, _)| earlier == name);
                taken.then(|| name.clone())
            })
        };
        let loaded = match (loaded, clash) {
            (Err(e), _) => Err(e),
            (Ok(()), _) if missing_combat => {
                Err("Combat hooks need the game's damage chains, which this host lacks".into())
            }
            (Ok(()), Some(name)) => Err(format!("client command {name} is already registered")),
            (Ok(()), None) => Ok(()),
        };
        if let Err(e) = loaded {
            self.hub.forget(id);
            plugin.unload();
            for remove in removers.drain(..) {
                remove(&mut *hooks);
            }
            if let Some(c) = combat {
                for remove in combat_removers.drain(..) {
                    remove(c);
                }
            }
            return Err(format!("{}: {e}", info.name));
        }
        if !commands.is_empty() || !menus.is_empty() {
            self.ensure_command_hook(hooks);
        }
        {
            let mut list = self.menus.lock().unwrap_or_else(|e| e.into_inner());
            list.extend(menus.into_iter().map(|f| (id, f)));
        }
        {
            let mut table = self.lock_table();
            for (name, handler) in commands {
                table.insert(name, (id, handler));
            }
        }
        self.next += 1;
        self.slots.push(Slot {
            id,
            info,
            plugin,
            ctl,
            removers,
            combat_removers,
            cvars,
            budget: self.config.budget,
            over: 0,
        });
        Ok(id)
    }

    /// Unloads plugin `id`: its `unload` runs, and every handler, command and pending
    /// job of it goes. Its Combat handlers go from `combat`, or wait in `pending_combat`
    /// when `combat` is None. False when no such plugin is loaded.
    pub fn unload(
        &mut self,
        id: PluginId,
        hooks: &mut GameHooks<G>,
        mut combat: Option<&mut CombatHooks>,
    ) -> bool {
        let Some(at) = self.slots.iter().position(|s| s.id == id) else {
            return false;
        };
        settle_pending(&mut self.pending_combat, combat.as_deref_mut());
        let mut slot = self.slots.remove(at);
        slot.ctl.set_paused(true);
        self.hub.forget(id);
        slot.plugin.unload();
        for remove in slot.removers.drain(..) {
            remove(&mut *hooks);
        }
        for remove in slot.combat_removers.drain(..) {
            match combat.as_deref_mut() {
                Some(c) => remove(c),
                None => self.pending_combat.push(remove),
            }
        }
        let no_menus = {
            let mut list = self.menus.lock().unwrap_or_else(|e| e.into_inner());
            list.retain(|(owner, _)| *owner != id);
            list.is_empty()
        };
        let no_commands = {
            let mut table = self.lock_table();
            table.retain(|_, (owner, _)| *owner != id);
            table.is_empty() && no_menus
        };
        if no_commands {
            if let Some(hook) = self.command_hook.take() {
                hooks.client_command.remove(hook);
            }
        }
        true
    }

    /// Pauses plugin `id` until `resume`. False when no such plugin is loaded.
    pub fn pause(&mut self, id: PluginId) -> bool {
        match self.slots.iter_mut().find(|s| s.id == id) {
            Some(slot) => {
                slot.ctl.set_paused(true);
                true
            }
            None => false,
        }
    }

    /// The loaded plugin with the number `n`, as `meta list` shows it.
    pub fn find(&self, n: u16) -> Option<PluginId> {
        self.slots.iter().map(|s| s.id).find(|id| id.get() == n)
    }

    /// Clears the pause of plugin `id` and its overrun count. False when no such plugin is loaded.
    pub fn resume(&mut self, id: PluginId) -> bool {
        match self.slots.iter_mut().find(|s| s.id == id) {
            Some(slot) => {
                slot.ctl.set_paused(false);
                slot.over = 0;
                true
            }
            None => false,
        }
    }

    /// Whether plugin `id` is paused. None when no such plugin is loaded.
    pub fn is_paused(&self, id: PluginId) -> Option<bool> {
        self.slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.ctl.paused())
    }

    /// The cvars plugin `id` registered.
    pub fn cvars(&self, id: PluginId) -> Option<&[CvarHandle]> {
        self.slots
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.cvars.as_slice())
    }

    /// Calls `map_start` of every running plugin.
    pub fn map_start(&mut self, eng: &mut dyn EngineApi) {
        for slot in &mut self.slots {
            if slot.ctl.paused() {
                continue;
            }
            let actions = Actions::new(Arc::clone(&self.hub), slot.id, Arc::clone(&slot.ctl));
            let t = Timer::start();
            let _in = actions.enter();
            slot.plugin.map_start(eng);
            slot.ctl.charge_time(t.stop());
        }
    }

    /// Calls `map_end` of every running plugin.
    pub fn map_end(&mut self, eng: &mut dyn EngineApi) {
        for slot in &mut self.slots {
            if slot.ctl.paused() {
                continue;
            }
            let actions = Actions::new(Arc::clone(&self.hub), slot.id, Arc::clone(&slot.ctl));
            let t = Timer::start();
            let _in = actions.enter();
            slot.plugin.map_end(eng);
            slot.ctl.charge_time(t.stop());
        }
    }

    /// Runs the completions of the jobs that finished in an earlier frame. A job
    /// submitted in this frame waits for the next `pump`. Completions of a paused
    /// or unloaded plugin are dropped.
    pub fn pump(&mut self, eng: &mut dyn EngineApi) {
        let frame = self.jobs.frame();
        let mut due = Vec::new();
        let waiting = std::mem::take(&mut self.held);
        for done in waiting.into_iter().chain(self.done.try_iter()) {
            if done.frame < frame {
                due.push(done);
            } else {
                self.held.push(done);
            }
        }
        for done in due {
            let Some(slot) = self.slots.iter().find(|s| s.id == done.plugin) else {
                continue;
            };
            if slot.ctl.paused() {
                continue;
            }
            let actions = Actions::new(Arc::clone(&self.hub), slot.id, Arc::clone(&slot.ctl));
            let t = Timer::start();
            let _in = actions.enter();
            (done.run)(eng);
            slot.ctl.charge_time(t.stop());
        }
    }

    /// Ends the frame. The time the sim thread waited for a CPU in it counts for no plugin.
    /// A plugin over its budget is warned; after `OVER_BUDGET_LIMIT`
    /// frames in a row it is paused. Then the job frame advances.
    pub fn end_frame(&mut self) {
        let mut waited = None;
        for slot in &mut self.slots {
            let ns = slot.ctl.close_frame();
            if slot.ctl.paused() {
                slot.over = 0;
                continue;
            }
            let budget = slot.budget.as_nanos() as u64;
            let ns = match ns > budget {
                true => {
                    let waited = *waited.get_or_insert_with(clock::waited);
                    ns.saturating_sub(waited.as_nanos() as u64)
                }
                false => ns,
            };
            if ns <= budget {
                slot.over = 0;
                continue;
            }
            slot.over += 1;
            (self.log)(
                Level::Error,
                &format!(
                    "tinyhlds: plugin {} over budget: {} us in a frame, budget {} us",
                    slot.info.name,
                    ns / 1000,
                    budget / 1000
                ),
            );
            if slot.over >= OVER_BUDGET_LIMIT {
                slot.ctl.set_paused(true);
                (self.log)(
                    Level::Error,
                    &format!(
                        "tinyhlds: plugin {} paused after {} frames over budget",
                        slot.info.name, slot.over
                    ),
                );
            }
        }
        clock::end_frame();
        self.jobs.advance();
    }

    /// The loaded plugins, one line each: id, name, version, author, and whether it runs.
    pub fn list(&self) -> String {
        if self.slots.is_empty() {
            return "no plugins loaded\n".to_string();
        }
        let mut out = String::new();
        for s in &self.slots {
            let status = if s.ctl.paused() { "paused" } else { "running" };
            let _ = writeln!(
                out,
                "#{} {} {} by {} {}",
                s.id.0, s.info.name, s.info.version, s.info.author, status
            );
        }
        out
    }

    /// Per plugin: its total and last frame's time, its budget, and per hook the calls and time.
    pub fn stats(&self) -> String {
        if self.slots.is_empty() {
            return "no plugins loaded\n".to_string();
        }
        let mut out = String::new();
        for s in &self.slots {
            let _ = writeln!(
                out,
                "#{} {} total {} us, last frame {} us, budget {} us",
                s.id.0,
                s.info.name,
                s.ctl.total_ns() / 1000,
                s.ctl.last_ns() / 1000,
                s.budget.as_micros()
            );
            for (hook, calls, ns) in s.ctl.hook_totals() {
                let _ = writeln!(out, "  {hook} calls {calls} time {} us", ns / 1000);
            }
        }
        out
    }

    fn lock_table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Installs the one pre handler that serves every client command, once.
    fn ensure_command_hook(&mut self, hooks: &mut GameHooks<G>) {
        if self.command_hook.is_some() {
            return;
        }
        let table = Arc::clone(&self.table);
        let menus = Arc::clone(&self.menus);
        let (hub, gate) = (Arc::clone(&self.hub), self.menu_gate);
        let hook = hooks.client_command.on_pre(
            PRIORITY_DEFAULT,
            move |g: &mut G,
                  eng: &mut dyn EngineApi,
                  a: &mut gs_hooks::game_dll::client_command::Args<'_>| {
                let Some((name, text)) = split_command(a.cmd) else {
                    return Status::Ignored;
                };
                let typed = split_word(a.cmd.trim()).0 == "menuselect";
                if let (Some(take), true) = (gate, typed) {
                    let key = text.trim().trim_matches('"').parse::<u8>().unwrap_or(0);
                    if let Some(owner) = hub.take_menu(a.ent, key) {
                        let menus = menus.lock().unwrap_or_else(|e| e.into_inner());
                        let mut mine = menus.iter().filter(|m| m.0 == owner).peekable();
                        if mine.peek().is_some() && take(g, a.ent, eng.time()) {
                            mine.for_each(|(_, f)| f(eng, a.ent, key));
                            return Status::Supercede(true);
                        }
                    }
                }
                let table = table.lock().unwrap_or_else(|e| e.into_inner());
                match table.get(name) {
                    Some((_, handler)) => handler(eng, a.ent, text),
                    None => Status::Ignored,
                }
            },
        );
        self.command_hook = Some(hook);
    }
}

impl<G: 'static> FrameHost<G> for PluginHost<G> {
    fn reads_data(&self) -> bool {
        !self.slots.is_empty()
    }

    fn pump(&mut self, eng: &mut dyn EngineApi) {
        PluginHost::pump(self, eng);
    }

    fn end_frame(&mut self) {
        PluginHost::end_frame(self);
    }

    fn run_timers(&mut self, eng: &mut dyn EngineApi) {
        self.hub.run_timers(eng);
    }

    fn cvar_watch(&self) -> Option<Arc<gs_hooks::actions::CvarWatch>> {
        Some(Arc::clone(&self.hub.watch))
    }

    fn cvars_changed(
        &mut self,
        eng: &mut dyn EngineApi,
        changes: &[gs_hooks::actions::CvarChange],
        depth: u8,
    ) -> bool {
        let ran = self.hub.cvars_changed(eng, changes, depth);
        if !ran {
            (self.log)(
                Level::Error,
                &format!(
                    "tinyhlds: cvar listeners: {} still changes after {depth} rounds",
                    changes[0].name
                ),
            );
        }
        ran
    }

    fn next_action(&mut self) -> Option<Action> {
        let (who, action) = self.hub.next()?;
        self.running = Some((who.id, action.name()));
        self.opening = match action {
            Action::ShowMenu { player, keys, .. } => Some((player, keys)),
            _ => None,
        };
        Some(action)
    }

    fn end_action(&mut self, ran: Result<(), String>) {
        self.hub.end();
        let Some((id, name)) = self.running.take() else {
            return;
        };
        if let (Some((player, keys)), Ok(())) = (self.opening.take(), &ran) {
            self.hub.menu_shown(player, id, keys);
        }
        if let Err(e) = ran {
            let plugin = self.slots.iter().find(|s| s.id == id);
            let plugin = plugin.map_or("?", |s| s.info.name);
            (self.log)(
                Level::Error,
                &format!("tinyhlds: plugin {plugin}: {name}: {e}"),
            );
        }
    }

    fn map_start(&mut self, eng: &mut dyn EngineApi) {
        self.hub.clear_queue();
        PluginHost::map_start(self, eng);
        self.manage(|m, host| m.map_start(host, eng));
    }

    fn map_end(&mut self, eng: &mut dyn EngineApi) {
        self.manage(|m, host| m.map_end(host, eng));
        PluginHost::map_end(self, eng);
    }

    fn shutdown(&mut self, eng: &mut dyn EngineApi) {
        self.manage(|m, host| m.shutdown(host, eng));
    }

    fn control(
        &mut self,
        map: Option<&str>,
        hooks: &mut GameHooks<G>,
        combat: Option<&mut CombatHooks>,
        eng: &mut dyn EngineApi,
    ) {
        self.manage(|m, host| {
            let ctx = Ctx { hooks, combat, eng };
            match map {
                Some(map) => m.before_map(host, map, ctx),
                None => m.frame(host, ctx),
            }
        });
    }

    fn settle_combat(&mut self, combat: &mut CombatHooks) {
        settle_pending(&mut self.pending_combat, Some(combat));
    }

    fn meta(&mut self, args: &[String], hooks: &mut GameHooks<G>) -> String {
        const USAGE: &str =
            "Usage: meta info | meta list | meta stats | meta pause <id> | meta resume <id> | meta unload <id>\n";
        if args.first().is_some_and(|w| w == "th") {
            return self
                .manage(|m, host| m.command(host, &args[1..], hooks))
                .unwrap_or_else(|| "no plugins loaded\n".to_string());
        }
        let Some(word) = args.first() else {
            return USAGE.to_string();
        };
        match word.as_str() {
            "list" => self.list(),
            "stats" => self.stats(),
            "pause" | "resume" | "unload" => {
                let id = args
                    .get(1)
                    .and_then(|s| s.parse::<u16>().ok())
                    .and_then(|n| self.find(n));
                let Some(id) = id else {
                    return format!("meta {word}: no such plugin, see meta list\n");
                };
                let (verb, done) = match word.as_str() {
                    "pause" => ("paused", self.pause(id)),
                    "resume" => ("resumed", self.resume(id)),
                    _ => ("unloaded", self.unload(id, hooks, None)),
                };
                if done {
                    format!("plugin #{} {verb}\n", id.get())
                } else {
                    format!("meta {word}: no such plugin, see meta list\n")
                }
            }
            _ => USAGE.to_string(),
        }
    }
}

/// Splits a client command into its name and the text after it. A `say` or
/// `say_team` line whose text starts with `/` names the command after the slash.
fn split_command(cmd: &str) -> Option<(&str, &str)> {
    let (verb, rest) = split_word(cmd.trim());
    if verb == "say" || verb == "say_team" {
        let text = rest.trim().trim_matches('"').trim();
        let (name, args) = split_word(text.strip_prefix('/')?);
        return (!name.is_empty()).then_some((name, args));
    }
    (!verb.is_empty()).then_some((verb, rest))
}

/// The first word of `s` and the trimmed rest.
fn split_word(s: &str) -> (&str, &str) {
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registrar::Registrar;
    use crate::shared::Shared;
    use crate::testutil::MockEngine;
    use gs_engine::log::stderr_sink;

    /// Counts the touches its pre handler sees.
    struct Touches {
        seen: Shared<u32>,
    }

    impl Plugin<()> for Touches {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "touches",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let seen = self.seen.clone();
            reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
                seen.with(|n| *n += 1);
                Status::Ignored
            });
            Ok(())
        }
    }

    fn dispatch_touch(hooks: &GameHooks<()>, eng: &mut MockEngine) {
        hooks
            .touch
            .dispatch(&mut (), eng, 1, 2, |_g, _eng, _t, _o| ());
    }

    #[test]
    fn touch_handler_sees_touches_and_unload_empties_the_chain() {
        let seen = Shared::new(0u32);
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let id = host
            .load(
                Box::new(Touches { seen: seen.clone() }),
                &mut hooks,
                &mut eng,
                None,
            )
            .expect("load");
        dispatch_touch(&hooks, &mut eng);
        dispatch_touch(&hooks, &mut eng);
        assert_eq!(seen.with(|n| *n), 2);

        assert!(host.unload(id, &mut hooks, None));
        assert!(hooks.touch.is_empty());
        dispatch_touch(&hooks, &mut eng);
        assert_eq!(seen.with(|n| *n), 2);
        assert!(
            !host.unload(id, &mut hooks, None),
            "a second unload finds nothing"
        );
    }

    /// Records the entity of each pre and post player_pre_think it sees.
    struct PreThinks {
        seen: Shared<Vec<(&'static str, u16)>>,
    }

    impl Plugin<()> for PreThinks {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "prethinks",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let seen = self.seen.clone();
            reg.pre_player_pre_think(PRIORITY_DEFAULT, move |_g, _eng, a| {
                seen.with(|v| v.push(("pre", a.ent)));
                Status::Ignored
            });
            let seen = self.seen.clone();
            reg.post_player_pre_think(PRIORITY_DEFAULT, move |_g, _eng, a, _r| {
                seen.with(|v| v.push(("post", a.ent)));
                Status::Ignored
            });
            Ok(())
        }
    }

    #[test]
    fn player_pre_think_pre_and_post_handlers_see_the_entity() {
        let seen = Shared::new(Vec::new());
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let id = host
            .load(
                Box::new(PreThinks { seen: seen.clone() }),
                &mut hooks,
                &mut eng,
                None,
            )
            .expect("load");
        hooks
            .player_pre_think
            .dispatch(&mut (), &mut eng, 7, |_g, _eng, _ent| {});
        assert_eq!(seen.with(|v| v.clone()), vec![("pre", 7), ("post", 7)]);

        assert!(host.unload(id, &mut hooks, None));
        assert!(hooks.player_pre_think.is_empty());
    }

    /// Records the entity of each pre and post client_kill it sees (GameDll::client_kill, the
    /// engine's `kill` command, Host_Kill_f).
    struct Kills {
        seen: Shared<Vec<(&'static str, u16)>>,
    }

    impl Plugin<()> for Kills {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "kills",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let seen = self.seen.clone();
            reg.pre_client_kill(PRIORITY_DEFAULT, move |_g, _eng, a| {
                seen.with(|v| v.push(("pre", a.ent)));
                Status::Ignored
            });
            let seen = self.seen.clone();
            reg.post_client_kill(PRIORITY_DEFAULT, move |_g, _eng, a, _r| {
                seen.with(|v| v.push(("post", a.ent)));
                Status::Ignored
            });
            Ok(())
        }
    }

    #[test]
    fn client_kill_pre_and_post_handlers_see_the_entity() {
        let seen = Shared::new(Vec::new());
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let id = host
            .load(
                Box::new(Kills { seen: seen.clone() }),
                &mut hooks,
                &mut eng,
                None,
            )
            .expect("load");
        hooks
            .client_kill
            .dispatch(&mut (), &mut eng, 3, |_g, _eng, _ent| {});
        assert_eq!(seen.with(|v| v.clone()), vec![("pre", 3), ("post", 3)]);

        assert!(host.unload(id, &mut hooks, None));
        assert!(hooks.client_kill.is_empty());
    }

    /// Records the (entity, args) of each `hello` it is called with, and consumes the command.
    struct Hello {
        calls: Shared<Vec<(u16, String)>>,
    }

    impl Plugin<()> for Hello {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "hello",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let calls = self.calls.clone();
            reg.client_command("hello", move |_eng, ent, args| {
                calls.with(|c| c.push((ent, args.to_string())));
                Status::Supercede(true)
            });
            Ok(())
        }
    }

    /// The client_command chain as the game runs it: the original answers false.
    fn dispatch_command(hooks: &GameHooks<()>, eng: &mut MockEngine, ent: u16, cmd: &str) -> bool {
        hooks
            .client_command
            .dispatch(&mut (), eng, ent, cmd, |_g, _eng, _ent, _cmd| false)
    }

    #[test]
    fn command_matches_plain_name_and_slash_say_and_unload_removes_it() {
        let calls = Shared::new(Vec::new());
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let id = host
            .load(
                Box::new(Hello {
                    calls: calls.clone(),
                }),
                &mut hooks,
                &mut eng,
                None,
            )
            .expect("load");

        assert!(dispatch_command(&hooks, &mut eng, 3, "hello"));
        assert!(dispatch_command(&hooks, &mut eng, 4, "say /hello there"));
        assert!(dispatch_command(&hooks, &mut eng, 5, "say_team \"/hello\""));
        assert!(!dispatch_command(&hooks, &mut eng, 6, "say hello"));
        assert!(!dispatch_command(&hooks, &mut eng, 7, "joinclass 1"));
        assert_eq!(
            calls.with(|c| c.clone()),
            vec![
                (3, String::new()),
                (4, "there".to_string()),
                (5, String::new()),
            ]
        );

        assert!(host.unload(id, &mut hooks, None));
        assert!(hooks.client_command.is_empty());
        assert!(!dispatch_command(&hooks, &mut eng, 3, "hello"));
        assert_eq!(calls.with(|c| c.len()), 3);
    }

    #[test]
    fn a_host_with_no_plugin_asks_for_no_game_data() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        assert!(!FrameHost::reads_data(&host));
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let calls = Shared::new(Vec::new());
        host.load(Box::new(Hello { calls }), &mut hooks, &mut eng, None)
            .expect("load");
        assert!(FrameHost::reads_data(&host));
    }

    #[test]
    fn a_second_plugin_cannot_take_a_command_name() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let first = Shared::new(Vec::new());
        host.load(
            Box::new(Hello {
                calls: first.clone(),
            }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load");
        let second = host.load(
            Box::new(Hello {
                calls: Shared::new(Vec::new()),
            }),
            &mut hooks,
            &mut eng,
            None,
        );
        assert!(second.is_err());
        assert!(dispatch_command(&hooks, &mut eng, 1, "hello"));
        assert_eq!(first.with(|c| c.len()), 1);
    }

    /// Its touch handler sleeps while `slow` is set, and counts its runs.
    struct Sleeper {
        slow: Shared<bool>,
        runs: Shared<u32>,
    }

    impl Plugin<()> for Sleeper {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "sleeper",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let (slow, runs) = (self.slow.clone(), self.runs.clone());
            reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
                runs.with(|n| *n += 1);
                if slow.with(|s| *s) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Status::Ignored
            });
            Ok(())
        }
    }

    /// One frame: one touch through the chain, then the frame ends.
    fn frame(
        host: &mut PluginHost<()>,
        hooks: &GameHooks<()>,
        eng: &mut MockEngine,
        slow: &Shared<bool>,
        slow_now: bool,
    ) {
        slow.with(|s| *s = slow_now);
        dispatch_touch(hooks, eng);
        host.end_frame();
    }

    /// Its touch handler runs for `work` of its thread's CPU time.
    #[cfg(target_os = "linux")]
    struct Burner {
        work: Duration,
    }

    #[cfg(target_os = "linux")]
    impl Plugin<()> for Burner {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "burner",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let work = self.work;
            reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
                let end = cpu_time() + work;
                while cpu_time() < end {
                    std::hint::spin_loop();
                }
                Status::Ignored
            });
            Ok(())
        }
    }

    #[cfg(target_os = "linux")]
    fn cpu_time() -> Duration {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call only writes to `t`.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }

    /// Runs three frames of a plugin that works for `work`, on a CPU that five other
    /// threads want too. Returns whether it was paused, and the lines logged.
    #[cfg(target_os = "linux")]
    fn frames_on_a_crowded_cpu(work: Duration, budget: Duration) -> (bool, Vec<String>) {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

        /// Keeps the calling thread on the CPU it is on.
        fn pin(cpu: usize) {
            // SAFETY: the set is a plain bit array, and the call reads it.
            let status = unsafe {
                let mut set: libc::cpu_set_t = std::mem::zeroed();
                libc::CPU_SET(cpu, &mut set);
                libc::sched_setaffinity(0, std::mem::size_of_val(&set), &set)
            };
            assert_eq!(status, 0, "set the CPU of a thread");
        }

        let logged = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink_log = Arc::clone(&logged);
        let sink: Sink = Arc::new(move |_level, msg: &str| {
            sink_log.lock().unwrap().push(msg.to_string());
        });
        let config = HostConfig {
            budget,
            job_workers: 1,
        };
        // On a thread of its own, as the pin stays with the thread.
        let paused = std::thread::spawn(move || {
            let mut host = PluginHost::<()>::new(config, sink);
            let mut hooks = GameHooks::<()>::default();
            let mut eng = MockEngine::default();
            let id = host
                .load(Box::new(Burner { work }), &mut hooks, &mut eng, None)
                .expect("load burner");
            // SAFETY: the call has no arguments.
            let cpu = unsafe { libc::sched_getcpu() } as usize;
            pin(cpu);
            let stop = Arc::new(AtomicBool::new(false));
            let others: Vec<_> = (0..5)
                .map(|_| {
                    let stop = Arc::clone(&stop);
                    std::thread::spawn(move || {
                        pin(cpu);
                        while !stop.load(SeqCst) {
                            std::hint::spin_loop();
                        }
                    })
                })
                .collect();
            for _ in 0..OVER_BUDGET_LIMIT {
                dispatch_touch(&hooks, &mut eng);
                host.end_frame();
            }
            stop.store(true, SeqCst);
            others.into_iter().for_each(|t| t.join().expect("joined"));
            host.is_paused(id) == Some(true)
        })
        .join()
        .expect("the frames ran");
        let lines = logged.lock().unwrap().clone();
        (paused, lines)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn time_waiting_for_a_cpu_is_not_the_plugins() {
        let (paused, lines) =
            frames_on_a_crowded_cpu(Duration::from_millis(10), Duration::from_millis(30));
        assert!(!paused && lines.is_empty(), "{lines:#?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_slow_plugin_on_a_crowded_cpu_is_still_warned_and_paused() {
        let (paused, lines) =
            frames_on_a_crowded_cpu(Duration::from_millis(40), Duration::from_millis(30));
        assert!(paused, "{lines:#?}");
        assert_eq!(
            lines.iter().filter(|l| l.contains("over budget:")).count(),
            3,
            "{lines:#?}"
        );
    }

    struct Waiter {
        wanted: Arc<std::sync::atomic::AtomicBool>,
        always: Shared<u32>,
        gated: Shared<u32>,
    }

    impl Plugin<()> for Waiter {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "waiter",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let (always, gated) = (self.always.clone(), self.gated.clone());
            reg.only_while(&self.wanted, |reg| {
                reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
                    gated.with(|n| *n += 1);
                    Status::Ignored
                });
            });
            reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
                always.with(|n| *n += 1);
                Status::Ignored
            });
            Ok(())
        }
    }

    #[test]
    fn a_hook_nothing_wants_yet_does_not_run() {
        let sink: Sink = Arc::new(|_level, _msg: &str| {});
        let mut host = PluginHost::<()>::new(HostConfig::default(), sink);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let wanted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (always, gated) = (Shared::new(0u32), Shared::new(0u32));
        let plugin = Waiter {
            wanted: Arc::clone(&wanted),
            always: always.clone(),
            gated: gated.clone(),
        };
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load waiter");
        dispatch_touch(&hooks, &mut eng);
        assert_eq!((always.with(|n| *n), gated.with(|n| *n)), (1, 0));
        wanted.store(true, std::sync::atomic::Ordering::Relaxed);
        dispatch_touch(&hooks, &mut eng);
        assert_eq!((always.with(|n| *n), gated.with(|n| *n)), (2, 1));
    }

    #[test]
    fn three_frames_over_budget_in_a_row_pause_one_plugin_and_others_still_run() {
        let logged = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink_log = Arc::clone(&logged);
        let sink: Sink = Arc::new(move |_level, msg: &str| {
            sink_log.lock().unwrap().push(msg.to_string());
        });
        let config = HostConfig {
            budget: Duration::from_millis(1),
            job_workers: 1,
        };
        let mut host = PluginHost::<()>::new(config, sink);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let slow = Shared::new(false);
        let runs = Shared::new(0u32);
        let seen = Shared::new(0u32);
        let sleeper = host
            .load(
                Box::new(Sleeper {
                    slow: slow.clone(),
                    runs: runs.clone(),
                }),
                &mut hooks,
                &mut eng,
                None,
            )
            .expect("load sleeper");
        host.load(
            Box::new(Touches { seen: seen.clone() }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load touches");

        // Over, over, under: the count starts again, so no pause yet.
        frame(&mut host, &hooks, &mut eng, &slow, true);
        frame(&mut host, &hooks, &mut eng, &slow, true);
        frame(&mut host, &hooks, &mut eng, &slow, false);
        frame(&mut host, &hooks, &mut eng, &slow, true);
        frame(&mut host, &hooks, &mut eng, &slow, true);
        assert_eq!(host.is_paused(sleeper), Some(false));

        // The third over-budget frame in a row pauses it.
        frame(&mut host, &hooks, &mut eng, &slow, true);
        assert_eq!(host.is_paused(sleeper), Some(true));
        assert_eq!(runs.with(|n| *n), 6);
        assert!(logged.lock().unwrap().iter().any(|m| m.contains("paused")));

        // Paused: its handler does not run, the other plugin's still does.
        frame(&mut host, &hooks, &mut eng, &slow, true);
        assert_eq!(runs.with(|n| *n), 6);
        assert_eq!(seen.with(|n| *n), 7);

        // Resumed: its handler runs again.
        assert!(host.resume(sleeper));
        assert_eq!(host.is_paused(sleeper), Some(false));
        frame(&mut host, &hooks, &mut eng, &slow, false);
        assert_eq!(runs.with(|n| *n), 7);
        assert_eq!(seen.with(|n| *n), 8);
    }

    /// Starts a job from its `job` command; the completion records the result.
    struct Jobs {
        done: Shared<Vec<u32>>,
    }

    impl Plugin<()> for Jobs {
        fn info(&self) -> PluginInfo {
            PluginInfo {
                name: "jobs",
                version: "1",
                author: "test",
            }
        }

        fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
            let done = self.done.clone();
            let jobs = reg.jobs();
            let id = reg.id();
            reg.client_command("job", move |_eng, _ent, _args| {
                let done = done.clone();
                jobs.submit(id, || 7u32, move |r, _eng| done.with(|v| v.push(r)));
                Status::Supercede(true)
            });
            Ok(())
        }
    }

    #[test]
    fn a_job_result_arrives_through_pump_on_a_later_frame() {
        let done = Shared::new(Vec::new());
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        host.load(
            Box::new(Jobs { done: done.clone() }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load");
        assert!(dispatch_command(&hooks, &mut eng, 1, "job"));

        // The worker finishes at once, but the result waits for the frame to end.
        for _ in 0..200 {
            host.pump(&mut eng);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(done.with(|v| v.is_empty()));

        host.end_frame();
        for _ in 0..5000 {
            if done.with(|v| !v.is_empty()) {
                break;
            }
            host.pump(&mut eng);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(done.with(|v| v.clone()), vec![7]);
    }

    #[test]
    fn dropping_the_host_waits_for_its_job_threads_even_with_a_pool_kept() {
        let host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let kept = host.jobs();
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&finished);
        kept.submit(
            PluginId(0),
            move || {
                std::thread::sleep(Duration::from_millis(50));
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            },
            |(), _eng| {},
        );
        drop(host);
        assert!(finished.load(std::sync::atomic::Ordering::SeqCst));
        // The pool a plugin kept outlives the host, but its jobs no longer run.
        kept.submit(PluginId(0), || unreachable!(), |(), _eng| {});
    }

    #[test]
    fn list_and_stats_describe_each_loaded_plugin() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        assert_eq!(host.list(), "no plugins loaded\n");
        assert_eq!(host.stats(), "no plugins loaded\n");

        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let seen = Shared::new(0u32);
        host.load(
            Box::new(Touches { seen: seen.clone() }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load touches");
        host.load(
            Box::new(Hello {
                calls: Shared::new(Vec::new()),
            }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load hello");
        assert_eq!(
            host.list(),
            "#0 touches 1 by test running\n#1 hello 1 by test running\n"
        );

        dispatch_touch(&hooks, &mut eng);
        assert!(dispatch_command(&hooks, &mut eng, 1, "hello"));
        let stats = host.stats();
        assert!(stats.contains("#0 touches total "), "{stats}");
        assert!(stats.contains("#1 hello total "), "{stats}");
        assert!(stats.contains("budget 500 us"), "{stats}");
        assert!(stats.contains("  touch calls 1 "), "{stats}");
        assert!(stats.contains("  client_command calls 1 "), "{stats}");
    }

    #[test]
    fn meta_pause_resume_and_unload_act_on_the_numbered_plugin() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        host.load(
            Box::new(Touches {
                seen: Shared::new(0u32),
            }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("load touches");
        let mut run = |words: &[&str]| {
            let words: Vec<String> = words.iter().map(|w| (*w).to_string()).collect();
            FrameHost::<()>::meta(&mut host, &words, &mut hooks)
        };

        assert!(run(&[]).starts_with("Usage: "));
        assert!(run(&["bogus"]).starts_with("Usage: "));
        assert_eq!(run(&["list"]), "#0 touches 1 by test running\n");
        assert!(run(&["stats"]).contains("#0 touches total "));
        assert_eq!(
            run(&["pause", "7"]),
            "meta pause: no such plugin, see meta list\n"
        );
        assert_eq!(
            run(&["pause"]),
            "meta pause: no such plugin, see meta list\n"
        );

        assert_eq!(run(&["pause", "0"]), "plugin #0 paused\n");
        assert_eq!(run(&["list"]), "#0 touches 1 by test paused\n");
        assert_eq!(run(&["resume", "0"]), "plugin #0 resumed\n");
        assert_eq!(run(&["list"]), "#0 touches 1 by test running\n");

        assert_eq!(run(&["unload", "0"]), "plugin #0 unloaded\n");
        assert_eq!(run(&["list"]), "no plugins loaded\n");
    }
}
