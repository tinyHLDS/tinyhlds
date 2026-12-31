//! The plugin's end of the actions: run or queue one, and set timers.
//!
//! An action the game can run with the engine alone runs at once. One that needs the
//! game's state waits in a queue, which the server empties once a tick, after the
//! physics and before the messages of the tick go to the clients. An action whose hooks
//! ask for another action counts one level deeper, up to [`MAX_DEPTH`].

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use gs_hooks::actions::{Action, Begin, BeginFn, CvarChange, CvarWatch, Reply, Value, MAX_QUEUED};
use gs_hooks::surface::EngineApi;

use crate::clock;
use crate::ctl::Ctl;
use crate::plugin::PluginId;

/// How many actions may run inside one another.
pub const MAX_DEPTH: u8 = 4;
/// The most timers.
const MAX_TIMERS: usize = 1024;
const MAX_LISTENERS: usize = 1024;

/// What a timer calls, with the engine and the plugin's actions.
pub type TimerFn = Box<dyn FnMut(&mut dyn EngineApi, &Actions) + Send>;

/// What a cvar listener calls, with the engine, the plugin's actions and the change.
pub type CvarFn = Box<dyn FnMut(&mut dyn EngineApi, &Actions, &CvarChange) + Send>;

struct Listener {
    id: u32,
    who: Actions,
    name: String,
    /// None while it runs.
    run: Option<CvarFn>,
}

#[derive(Default)]
struct Listeners {
    list: Vec<Listener>,
    last_id: u32,
}

struct Queued {
    who: Actions,
    depth: u8,
    action: Action,
}

struct Timer {
    id: u32,
    who: Actions,
    due: f64,
    repeat: Option<f64>,
    /// None while it runs.
    run: Option<TimerFn>,
}

#[derive(Default)]
struct Timers {
    list: Vec<Timer>,
    last_id: u32,
    /// Game seconds since the host started, which a map change does not turn back.
    clock: f64,
    last_time: f64,
}

/// What all plugins of one host share.
#[derive(Default)]
pub(crate) struct Hub {
    pub(crate) begin: OnceLock<BeginFn>,
    queue: Mutex<VecDeque<Queued>>,
    depth: AtomicU8,
    /// Set while a plugin loads, when there is no game to act on.
    pub(crate) loading: AtomicBool,
    timers: Mutex<Timers>,
    listeners: Mutex<Listeners>,
    /// The names of `listeners`, which the engine reads.
    pub(crate) watch: Arc<CvarWatch>,
    /// The plugin menu last shown to a player: whose it is and its slot keys.
    menus: Mutex<BTreeMap<u16, (PluginId, i32)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One plugin's handle to the actions. A clone is the same plugin's.
#[derive(Clone)]
pub struct Actions {
    hub: Arc<Hub>,
    pub(crate) id: PluginId,
    pub(crate) ctl: Arc<Ctl>,
}

thread_local! {
    static CURRENT: Cell<*const Actions> = const { Cell::new(std::ptr::null()) };
}

/// Restores the previous plugin when a call of a plugin ends.
pub(crate) struct Entered<'a>(*const Actions, std::marker::PhantomData<&'a Actions>);

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

impl Actions {
    pub(crate) fn new(hub: Arc<Hub>, id: PluginId, ctl: Arc<Ctl>) -> Actions {
        Actions { hub, id, ctl }
    }

    /// Marks this plugin as the running one until the answer drops, for the C calls,
    /// which name no plugin.
    pub(crate) fn enter(&self) -> Entered<'_> {
        Entered(CURRENT.replace(self), std::marker::PhantomData)
    }

    /// The plugin whose code runs now on this thread.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) fn current() -> Option<Actions> {
        let p = CURRENT.get();
        // SAFETY: a non-null pointer is set by `enter`, whose guard borrows the handle
        // and clears the pointer before that borrow ends.
        unsafe { p.as_ref() }.cloned()
    }

    /// Runs or queues `action`. An error says which argument is wrong.
    pub fn run(&self, eng: &mut dyn EngineApi, action: Action) -> Result<Reply, String> {
        let name = action.name();
        let Some(begin) = self.hub.begin.get() else {
            return Err(format!("{name}: this server has no actions"));
        };
        if self.hub.loading.load(Relaxed) {
            return Err(format!("{name}: there is no game while plugins load"));
        }
        action.check(eng)?;
        let depth = self.hub.depth.load(Relaxed);
        if depth >= MAX_DEPTH {
            return Err(format!(
                "{name}: more than {MAX_DEPTH} actions inside one another"
            ));
        }
        if lock(&self.hub.queue).len() >= MAX_QUEUED {
            return Err(format!("{name}: too many actions are waiting"));
        }
        self.hub.depth.store(depth + 1, Relaxed);
        let begun = begin(eng, action);
        self.hub.depth.store(depth, Relaxed);
        Ok(match begun.map_err(|e| format!("{name}: {e}"))? {
            Begin::Done(reply) => reply,
            Begin::Queue(action, reply) => {
                lock(&self.hub.queue).push_back(Queued {
                    who: self.clone(),
                    depth: depth + 1,
                    action,
                });
                reply
            }
        })
    }

    /// [`Actions::run`] of the action `name`, for the C and Lua calls.
    pub fn run_named(
        &self,
        eng: &mut dyn EngineApi,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Reply, String> {
        self.run(eng, Action::from_values(name, args)?)
    }

    /// Calls `f` after `delay` game seconds, and every `delay` seconds again with
    /// `repeat`. At most once a tick. Gone when the plugin unloads. Returns its id.
    pub fn timer(&self, delay: f32, repeat: bool, f: TimerFn) -> Result<u32, String> {
        if !(delay.is_finite() && (0.0..=1.0e6).contains(&delay)) || repeat && delay <= 0.0 {
            return Err(format!("timer: {delay} is not a usable delay"));
        }
        let mut t = lock(&self.hub.timers);
        if t.list.len() >= MAX_TIMERS {
            return Err("timer: too many timers".to_string());
        }
        t.last_id = t.last_id.wrapping_add(1).max(1);
        let (id, due) = (t.last_id, t.clock + f64::from(delay));
        t.list.push(Timer {
            id,
            who: self.clone(),
            due,
            repeat: repeat.then_some(f64::from(delay)),
            run: Some(f),
        });
        Ok(id)
    }

    /// AddCvarListener: calls `f` for each change of the value of the cvar `name`, spelled
    /// as it is registered, at the queue point of a tick. Gone when the plugin unloads.
    /// Returns its id. A change that a listener makes is delivered at the same point, at
    /// most [`MAX_DEPTH`] deep.
    pub fn add_cvar_listener(&self, name: &str, f: CvarFn) -> Result<u32, String> {
        if name.is_empty() {
            return Err("add_cvar_listener: a cvar name is expected".to_string());
        }
        let mut l = lock(&self.hub.listeners);
        if l.list.len() >= MAX_LISTENERS {
            return Err("add_cvar_listener: too many listeners".to_string());
        }
        l.last_id = l.last_id.wrapping_add(1).max(1);
        let id = l.last_id;
        l.list.push(Listener {
            id,
            who: self.clone(),
            name: name.to_string(),
            run: Some(f),
        });
        self.hub.rewatch(&l);
        Ok(id)
    }

    /// RemoveCvarListener: stops the listener `id` of this plugin. False when it has none.
    pub fn remove_cvar_listener(&self, id: u32) -> bool {
        let mut l = lock(&self.hub.listeners);
        let before = l.list.len();
        l.list.retain(|x| x.id != id || x.who.id != self.id);
        self.hub.rewatch(&l);
        l.list.len() < before
    }

    /// Stops the timer `id` of this plugin. False when it has none.
    pub fn cancel_timer(&self, id: u32) -> bool {
        let mut t = lock(&self.hub.timers);
        let before = t.list.len();
        t.list.retain(|x| x.id != id || x.who.id != self.id);
        t.list.len() < before
    }
}

impl Hub {
    /// Runs the timers that are due at the engine's time.
    pub(crate) fn run_timers(&self, eng: &mut dyn EngineApi) {
        let now = f64::from(eng.time());
        let due: Vec<u32> = {
            let mut t = lock(&self.timers);
            if now > t.last_time {
                t.clock += now - t.last_time;
            }
            t.last_time = now;
            let clock = t.clock;
            t.list
                .iter()
                .filter(|x| x.due <= clock && !x.who.ctl.paused())
                .map(|x| x.id)
                .collect()
        };
        for id in due {
            let taken = lock(&self.timers)
                .list
                .iter_mut()
                .find(|x| x.id == id)
                .and_then(|x| x.run.take().map(|f| (f, x.who.clone())));
            let Some((mut f, who)) = taken else {
                continue;
            };
            let started = clock::Timer::start();
            {
                let _in = who.enter();
                f(eng, &who);
            }
            who.ctl.charge_time(started.stop());
            let mut t = lock(&self.timers);
            let clock = t.clock;
            // Gone when the timer cancelled itself.
            if let Some(at) = t.list.iter().position(|x| x.id == id) {
                match t.list[at].repeat {
                    Some(every) => {
                        t.list[at].due = clock + every;
                        t.list[at].run = Some(f);
                    }
                    None => {
                        t.list.remove(at);
                    }
                }
            }
        }
    }

    fn rewatch(&self, l: &Listeners) {
        self.watch
            .set(l.list.iter().map(|x| x.name.clone()).collect());
    }

    /// Runs the listeners of each change, in the order they were added. False, with no
    /// call, when `depth` is at [`MAX_DEPTH`].
    pub(crate) fn cvars_changed(
        &self,
        eng: &mut dyn EngineApi,
        changes: &[CvarChange],
        depth: u8,
    ) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        for change in changes {
            let ids: Vec<u32> = (lock(&self.listeners).list.iter())
                .filter(|x| x.name == change.name && !x.who.ctl.paused())
                .map(|x| x.id)
                .collect();
            for id in ids {
                let taken = (lock(&self.listeners).list.iter_mut())
                    .find(|x| x.id == id)
                    .and_then(|x| x.run.take().map(|f| (f, x.who.clone())));
                let Some((mut f, who)) = taken else {
                    continue;
                };
                // What the listener asks for counts one level deeper.
                self.depth.store(depth, Relaxed);
                let started = clock::Timer::start();
                {
                    let _in = who.enter();
                    f(eng, &who, change);
                }
                who.ctl.charge_time(started.stop());
                self.depth.store(0, Relaxed);
                // Gone when the listener removed itself.
                if let Some(x) = lock(&self.listeners).list.iter_mut().find(|x| x.id == id) {
                    x.run = Some(f);
                }
            }
        }
        true
    }

    /// The next waiting action of a plugin that runs, with its depth in force until
    /// [`Hub::end`].
    pub(crate) fn next(&self) -> Option<(Actions, Action)> {
        loop {
            let q = lock(&self.queue).pop_front()?;
            if !q.who.ctl.paused() {
                self.depth.store(q.depth, Relaxed);
                return Some((q.who, q.action));
            }
        }
    }

    pub(crate) fn end(&self) {
        self.depth.store(0, Relaxed);
    }

    /// Plugin `id` showed `player` a menu with the slot keys `keys`.
    pub(crate) fn menu_shown(&self, player: u16, id: PluginId, keys: i32) {
        lock(&self.menus).insert(player, (id, keys));
    }

    /// Whose menu of `player` takes the slot `key` (1 to 10), forgotten from now on.
    pub(crate) fn take_menu(&self, player: u16, key: u8) -> Option<PluginId> {
        let mut menus = lock(&self.menus);
        let (id, keys) = *menus.get(&player)?;
        if !(1..=10).contains(&key) || keys & (1 << (key - 1)) == 0 {
            return None;
        }
        menus.remove(&player);
        Some(id)
    }

    /// Forgets what plugin `id` still waits for.
    pub(crate) fn forget(&self, id: PluginId) {
        lock(&self.queue).retain(|q| q.who.id != id);
        lock(&self.timers).list.retain(|x| x.who.id != id);
        {
            let mut l = lock(&self.listeners);
            l.list.retain(|x| x.who.id != id);
            self.rewatch(&l);
        }
        lock(&self.menus).retain(|_, menu| menu.0 != id);
    }

    /// Forgets the waiting actions, whose entities are the old map's.
    pub(crate) fn clear_queue(&self) {
        lock(&self.queue).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::MockEngine;

    fn change(name: &str) -> CvarChange {
        CvarChange {
            name: name.to_string(),
            old: "0".to_string(),
            new: "1".to_string(),
        }
    }

    #[test]
    fn listeners_are_called_by_name_until_removed_paused_or_unloaded() {
        let hub = Arc::<Hub>::default();
        let plugin = |id| Actions::new(Arc::clone(&hub), PluginId(id), Arc::default());
        let (one, two) = (plugin(1), plugin(2));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let listen = |who: &Actions, tag: u8, name: &str| {
            let heard = Arc::clone(&heard);
            let f: CvarFn = Box::new(move |_, _, c| lock(&heard).push((tag, c.name.clone())));
            who.add_cvar_listener(name, f).expect("added")
        };
        let first = listen(&one, 1, "a");
        listen(&two, 2, "a");
        listen(&two, 3, "b");
        assert!(hub.watch.watches("a") && !hub.watch.watches("A"));
        let mut eng = MockEngine::default();
        let mut tags = |depth| {
            let ran = hub.cvars_changed(&mut eng, &[change("a")], depth);
            let tags: Vec<u8> = lock(&heard).drain(..).map(|h| h.0).collect();
            (ran, tags)
        };
        assert_eq!(tags(0), (true, vec![1, 2]));
        assert_eq!(tags(MAX_DEPTH), (false, vec![]));
        assert!(!two.remove_cvar_listener(first), "not its own");
        assert!(one.remove_cvar_listener(first));
        assert_eq!(tags(0), (true, vec![2]));
        two.ctl.set_paused(true);
        assert_eq!(tags(0), (true, vec![]));
        hub.forget(PluginId(2));
        assert!(!hub.watch.watches("a") && !hub.watch.watches("b"));
    }
}
