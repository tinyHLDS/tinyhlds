//! The registration handle `Plugin::load` receives. Every handler it installs
//! is wrapped for pause and timing, and its removal is recorded for `unload`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use gs_engine::log::Sink;
use gs_engine::spawn::{EngineHooks, GameHooks};
use gs_hooks::surface::{CvarHandle, EngineApi};
use gs_hooks::{CombatHooks, HookId, Priority, Status};

use crate::actions::{Actions, Hub};
use crate::clock::Timer;
use crate::ctl::Ctl;
use crate::jobs::JobPool;
use crate::plugin::PluginId;

/// Removes one handler from its chain when the plugin unloads.
pub(crate) type Remover<G> = Box<dyn FnOnce(&mut GameHooks<G>) + Send>;

/// Removes one Combat handler from the game's damage chains when the plugin unloads.
pub(crate) type CombatRemover = Box<dyn FnOnce(&mut CombatHooks) + Send>;

/// A client command handler: the engine, the edict that ran the command, and the
/// text after the command name.
pub(crate) type Command = Box<dyn Fn(&mut dyn EngineApi, u16, &str) -> Status<bool> + Send>;

/// Pauses one plugin from outside its handlers, such as a runtime that hit its
/// own deadline, and counts time for it. `PluginHost::resume` clears the pause.
#[derive(Clone, Default)]
pub struct PauseHandle(Arc<Ctl>);

impl PauseHandle {
    pub fn paused(&self) -> bool {
        self.0.paused()
    }

    pub fn pause(&self) {
        self.0.set_paused(true);
    }

    /// Counts the time of `run` as this plugin's, and not as that of a handler or
    /// callback around it: one plugin's code that another one calls.
    pub fn time<R>(&self, run: impl FnOnce() -> R) -> R {
        let timer = Timer::start();
        let result = run();
        self.0.charge_time(timer.stop());
        result
    }
}

/// What a plugin does with a slot picked on its menu: the player and the slot.
pub(crate) type MenuHandler = Box<dyn Fn(&mut dyn EngineApi, u16, u8) + Send>;

/// What a plugin registers through in `load`.
pub struct Registrar<'a, G: 'static> {
    pub(crate) hooks: &'a mut GameHooks<G>,
    /// The game's damage chains. None when the host was given none: a Combat hook then
    /// fails the load (`missing_combat`).
    pub(crate) combat: Option<&'a mut CombatHooks>,
    pub(crate) eng: &'a mut dyn EngineApi,
    pub(crate) id: PluginId,
    pub(crate) ctl: Arc<Ctl>,
    pub(crate) jobs: JobPool,
    pub(crate) log: Sink,
    pub(crate) removers: Vec<Remover<G>>,
    pub(crate) combat_removers: Vec<CombatRemover>,
    /// Set when the plugin registered a Combat hook with no `combat` to register it on.
    pub(crate) missing_combat: bool,
    pub(crate) commands: Vec<(String, Command)>,
    pub(crate) menus: Vec<MenuHandler>,
    pub(crate) cvars: Vec<CvarHandle>,
    pub(crate) hub: Arc<Hub>,
    /// What the hooks added now wait for (`only_while`).
    wanted: Option<Arc<AtomicBool>>,
}

/// Says whether a hook has nothing to do: its plugin is paused, or nothing wants it.
struct Gate {
    ctl: Arc<Ctl>,
    wanted: Option<Arc<AtomicBool>>,
}

impl Gate {
    fn shut(&self) -> bool {
        self.ctl.paused() || self.wanted.as_ref().is_some_and(|w| !w.load(Relaxed))
    }
}

impl<'a, G: 'static> Registrar<'a, G> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        hooks: &'a mut GameHooks<G>,
        combat: Option<&'a mut CombatHooks>,
        eng: &'a mut dyn EngineApi,
        id: PluginId,
        ctl: Arc<Ctl>,
        jobs: JobPool,
        log: Sink,
        hub: Arc<Hub>,
    ) -> Self {
        Registrar {
            hooks,
            combat,
            eng,
            id,
            ctl,
            jobs,
            log,
            removers: Vec::new(),
            combat_removers: Vec::new(),
            missing_combat: false,
            commands: Vec::new(),
            menus: Vec::new(),
            cvars: Vec::new(),
            hub,
            wanted: None,
        }
    }

    /// The hooks that `add` puts in run only while `wanted` is set, and cost next to nothing
    /// until then. For what a plugin may or may not use after its load.
    pub fn only_while(&mut self, wanted: &Arc<AtomicBool>, add: impl FnOnce(&mut Self)) {
        let outer = self.wanted.replace(Arc::clone(wanted));
        add(self);
        self.wanted = outer;
    }

    fn gate(&self) -> Gate {
        Gate {
            ctl: Arc::clone(&self.ctl),
            wanted: self.wanted.clone(),
        }
    }

    /// The plugin's id.
    pub fn id(&self) -> PluginId {
        self.id
    }

    /// The engine, for calls that load needs, such as `reg_user_msg`.
    pub fn eng(&mut self) -> &mut dyn EngineApi {
        &mut *self.eng
    }

    /// This plugin's actions and timers. Hand a clone to the handlers that use them.
    pub fn actions(&self) -> Actions {
        Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl))
    }

    /// The host's log sink. Messages go to the same place as the host's warnings.
    pub fn log(&self) -> Sink {
        Arc::clone(&self.log)
    }

    /// A handle that pauses this plugin.
    pub fn pause_handle(&self) -> PauseHandle {
        PauseHandle(Arc::clone(&self.ctl))
    }

    /// The job pool. Hand a clone to a handler that starts a job.
    pub fn jobs(&self) -> JobPool {
        self.jobs.clone()
    }

    /// Registers a client command `name`. The host calls `f` for a client command
    /// of that name, and for a `say /name` chat line. `Supercede(true)` consumes the
    /// command; `Ignored` lets the game run it.
    pub fn client_command(
        &mut self,
        name: &str,
        f: impl Fn(&mut dyn EngineApi, u16, &str) -> Status<bool> + Send + 'static,
    ) {
        let ctl = Arc::clone(&self.ctl);
        let stat = self.ctl.stat("client_command");
        let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
        self.commands.push((
            name.to_string(),
            Box::new(move |eng, ent, args| {
                if ctl.paused() {
                    return Status::Ignored;
                }
                let t = Timer::start();
                let _in = actions.enter();
                let s = f(eng, ent, args);
                ctl.charge(&stat, t.stop());
                s
            }),
        ));
    }

    /// Calls `f` with the player and the slot (1 to 10) when a client picks a slot of a
    /// menu this plugin showed with `show_menu`. The pick does not reach the game.
    /// Whether this host has the Combat and movement hooks; without them a plugin that
    /// adds one fails to load.
    pub fn has_combat(&self) -> bool {
        self.combat.is_some()
    }

    pub fn on_menu_select(&mut self, f: impl Fn(&mut dyn EngineApi, u16, u8) + Send + 'static) {
        let ctl = Arc::clone(&self.ctl);
        let stat = self.ctl.stat("menu_select");
        let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
        self.menus.push(Box::new(move |eng, ent, key| {
            if ctl.paused() {
                return;
            }
            let t = Timer::start();
            let _in = actions.enter();
            f(eng, ent, key);
            ctl.charge(&stat, t.stop());
        }));
    }

    /// Registers a cvar, and records it as this plugin's. A name already registered
    /// keeps its first cvar, as `EngineApi::cvar_register` does.
    pub fn cvar(&mut self, name: &str, default: &str, flags: u32) -> CvarHandle {
        let handle = self.eng.cvar_register(name, default, flags);
        self.cvars.push(handle);
        handle
    }
}

/// The `pre_<hook>` and `post_<hook>` methods of every hook `GameHooks` holds, from hooks.toml.
/// Each wraps the handler: a paused plugin returns `Ignored` without a call;
/// otherwise the call is timed into the plugin's budget and its hook total.
macro_rules! hook_sites {
    ($({ $field:ident $pre:ident $post:ident ($args:ty) ($ret:ty) })*) => {$(
        impl<G: 'static> Registrar<'_, G> {
            /// Adds a pre handler of this hook. See `gs_hooks` for the chain rules.
            pub fn $pre(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut G, &mut dyn EngineApi, &mut $args) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = self.hooks.$field.on_pre(priority, move |g, eng, a| {
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(g, eng, a);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.$field.remove(id);
                    }));
                id
            }

            /// Adds a post handler of this hook. It sees the args and the value so far.
            pub fn $post(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut G, &mut dyn EngineApi, &$args, &$ret) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = self.hooks.$field.on_post(priority, move |g, eng, a, r| {
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(g, eng, a, r);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.$field.remove(id);
                    }));
                id
            }
        }
    )*};
}

gs_hooks::game_dll_hooks!(hook_sites);

/// The `pre_<hook>` and `post_<hook>` methods of the Combat chains. Each wraps its handler as
/// `hook_sites!` does, with the engine and the args as the handler's inputs (a Combat chain
/// has no game state: `C` is `()`). With no `CombatHooks` to register on, the method adds
/// nothing, returns None and sets `missing_combat`, which fails the load.
macro_rules! combat_sites {
    ($({ $field:ident $pre:ident $post:ident ($args:ty) ($ret:ty) })*) => {$(
        impl<G: 'static> Registrar<'_, G> {
            /// Adds a pre handler of this Combat hook. See `gs_hooks` for the chain rules.
            pub fn $pre(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &mut $args) -> Status<$ret> + Send + 'static,
            ) -> Option<HookId> {
                let gate = self.gate();
                let Some(combat) = self.combat.as_deref_mut() else {
                    self.missing_combat = true;
                    return None;
                };
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = combat.$field.on_pre(priority, move |_, eng, a| {
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(eng, a);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.combat_removers
                    .push(Box::new(move |c: &mut CombatHooks| {
                        c.$field.remove(id);
                    }));
                Some(id)
            }

            /// Adds a post handler of this Combat hook. It sees the args and the value so far.
            pub fn $post(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &$args, &$ret) -> Status<$ret> + Send + 'static,
            ) -> Option<HookId> {
                let gate = self.gate();
                let Some(combat) = self.combat.as_deref_mut() else {
                    self.missing_combat = true;
                    return None;
                };
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = combat.$field.on_post(priority, move |_, eng, a, r| {
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(eng, a, r);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.combat_removers
                    .push(Box::new(move |c: &mut CombatHooks| {
                        c.$field.remove(id);
                    }));
                Some(id)
            }
        }
    )*};
}

gs_hooks::combat_hooks!(combat_sites);

/// The `pre_<hook>` and `post_<hook>` methods of the Movement chains, as `combat_sites!` makes
/// them. The handler gets the engine of the move; a movement run without one calls none.
macro_rules! movement_sites {
    ($({ $field:ident $pre:ident $post:ident ($args:ty) ($ret:ty) })*) => {$(
        impl<G: 'static> Registrar<'_, G> {
            /// Adds a pre handler of this Movement hook. See `gs_hooks` for the chain rules.
            pub fn $pre(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &mut $args) -> Status<$ret> + Send + 'static,
            ) -> Option<HookId> {
                let gate = self.gate();
                let Some(combat) = self.combat.as_deref_mut() else {
                    self.missing_combat = true;
                    return None;
                };
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = combat.movement.$field.on_pre(priority, move |_, host, a| {
                    let Some(eng) = host.engine() else {
                        return Status::Ignored;
                    };
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(eng, a);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.combat_removers
                    .push(Box::new(move |c: &mut CombatHooks| {
                        c.movement.$field.remove(id);
                    }));
                Some(id)
            }

            /// Adds a post handler of this Movement hook. It sees the args and the value so far.
            pub fn $post(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &$args, &$ret) -> Status<$ret> + Send + 'static,
            ) -> Option<HookId> {
                let gate = self.gate();
                let Some(combat) = self.combat.as_deref_mut() else {
                    self.missing_combat = true;
                    return None;
                };
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = combat.movement.$field.on_post(priority, move |_, host, a, r| {
                    let Some(eng) = host.engine() else {
                        return Status::Ignored;
                    };
                    if gate.shut() {
                        return Status::Ignored;
                    }
                    let t = Timer::start();
                    let _in = actions.enter();
                    let s = f(eng, a, r);
                    gate.ctl.charge(&stat, t.stop());
                    s
                });
                self.combat_removers
                    .push(Box::new(move |c: &mut CombatHooks| {
                        c.movement.$field.remove(id);
                    }));
                Some(id)
            }
        }
    )*};
}

gs_hooks::movement_hooks!(movement_sites);

/// The `pre_<hook>` and `post_<hook>` methods of the Net chains, the server's connection steps.
/// Each wraps its handler as `hook_sites!` does, with the engine and the args as inputs.
macro_rules! net_sites {
    ($({ $field:ident $pre:ident $post:ident ($args:ty) ($ret:ty) })*) => {$(
        impl<G: 'static> Registrar<'_, G> {
            /// Adds a pre handler of this hook of the engine's chains. It runs once the
            /// server has taken the change (`apply_edits`), after `load`.
            pub fn $pre(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &mut $args) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = HookId::reserve();
                self.hooks.engine_edits.push(Box::new(move |h: &mut EngineHooks| {
                    h.$field.on_pre_as(id, priority, move |_, eng, a| {
                        if gate.shut() {
                            return Status::Ignored;
                        }
                        let t = Timer::start();
                        let _in = actions.enter();
                        let s = f(eng, a);
                        gate.ctl.charge(&stat, t.stop());
                        s
                    });
                }));
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.engine_edits.push(Box::new(move |e: &mut EngineHooks| {
                            e.$field.remove(id);
                        }));
                    }));
                id
            }

            /// Adds a post handler of this hook. It sees the args and the value so far.
            pub fn $post(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut dyn EngineApi, &$args, &$ret) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = HookId::reserve();
                self.hooks.engine_edits.push(Box::new(move |h: &mut EngineHooks| {
                    h.$field.on_post_as(id, priority, move |_, eng, a, r| {
                        if gate.shut() {
                            return Status::Ignored;
                        }
                        let t = Timer::start();
                        let _in = actions.enter();
                        let s = f(eng, a, r);
                        gate.ctl.charge(&stat, t.stop());
                        s
                    });
                }));
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.engine_edits.push(Box::new(move |e: &mut EngineHooks| {
                            e.$field.remove(id);
                        }));
                    }));
                id
            }
        }
    )*};
}

gs_hooks::net_hooks!(net_sites);

impl<G: 'static> Registrar<'_, G> {
    /// Says that the add_to_full_pack handler `id` acts for `player` only, so that the
    /// packets of the other players are built as with no handler.
    pub fn pack_only(&mut self, id: HookId, player: u16) {
        let players = 1u32.checked_shl(u32::from(player).wrapping_sub(1));
        let players = players.unwrap_or(0);
        self.hooks
            .engine_edits
            .push(Box::new(move |h: &mut EngineHooks| {
                h.add_to_full_pack.limit(id, players);
            }));
    }
}

/// The `pre_<hook>` and `post_<hook>` methods of the chains of the user ids, whose handlers
/// get no engine.
macro_rules! ids_sites {
    ($({ $field:ident $pre:ident $post:ident $ret:ty })*) => {$(
        impl<G: 'static> Registrar<'_, G> {
            /// Adds a pre handler of this hook of the engine's chains, as `net_sites!` does.
            pub fn $pre(
                &mut self,
                priority: Priority,
                f: impl Fn(&mut gs_hooks::ids::$field::Args) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = HookId::reserve();
                self.hooks.engine_edits.push(Box::new(move |h: &mut EngineHooks| {
                    h.$field.on_pre_as(id, priority, move |_, a| {
                        if gate.shut() {
                            return Status::Ignored;
                        }
                        let t = Timer::start();
                        let _in = actions.enter();
                        let s = f(a);
                        gate.ctl.charge(&stat, t.stop());
                        s
                    });
                }));
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.engine_edits.push(Box::new(move |e: &mut EngineHooks| {
                            e.$field.remove(id);
                        }));
                    }));
                id
            }

            /// Adds a post handler of this hook. It sees the args and the value so far.
            pub fn $post(
                &mut self,
                priority: Priority,
                f: impl Fn(&gs_hooks::ids::$field::Args, &$ret) -> Status<$ret> + Send + 'static,
            ) -> HookId {
                let gate = self.gate();
                let stat = self.ctl.stat(stringify!($field));
                let actions = Actions::new(Arc::clone(&self.hub), self.id, Arc::clone(&self.ctl));
                let id = HookId::reserve();
                self.hooks.engine_edits.push(Box::new(move |h: &mut EngineHooks| {
                    h.$field.on_post_as(id, priority, move |_, a, r| {
                        if gate.shut() {
                            return Status::Ignored;
                        }
                        let t = Timer::start();
                        let _in = actions.enter();
                        let s = f(a, r);
                        gate.ctl.charge(&stat, t.stop());
                        s
                    });
                }));
                self.removers
                    .push(Box::new(move |h: &mut GameHooks<G>| {
                        h.engine_edits.push(Box::new(move |e: &mut EngineHooks| {
                            e.$field.remove(id);
                        }));
                    }));
                id
            }
        }
    )*};
}

ids_sites! {
    { get_id_string pre_get_id_string post_get_id_string String }
    { compare_user_id pre_compare_user_id post_compare_user_id bool }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_chain_of_limited_handlers_wants_only_their_players() {
        let mut hooks = gs_engine::spawn::EngineHooks::default();
        let chain = &mut hooks.add_to_full_pack;
        assert!(!chain.wants(1));
        let one = chain.on_post(gs_hooks::PRIORITY_DEFAULT, |_, _, _, _| {
            gs_hooks::Status::Ignored
        });
        chain.limit(one, 1 << 2);
        assert!(chain.wants(3) && !chain.wants(1) && !chain.wants(0) && !chain.wants(40));
        let all = chain.on_post(gs_hooks::PRIORITY_DEFAULT, |_, _, _, _| {
            gs_hooks::Status::Ignored
        });
        assert!(chain.wants(1));
        chain.remove(all);
        assert!(!chain.wants(1));
        chain.remove(one);
        assert!(!chain.wants(3));
    }
}
