//! Typed hook chains for engine and game calls, generated from `hooks.toml`.
//!
//! The one hook table is `hooks.toml` at the repo root. `build.rs` reads it,
//! lints the owner traits (see `surface.rs`) and writes one `Chain<C>` per
//! `[[hook]]` into the `engine` and `game_dll` modules below. The build fails
//! if a trait method has no entry, or if an entry's arguments or return type
//! differ from the trait. Later PRs add their calls to `hooks.toml`.
//!
//! # Shape
//!
//! For a hooked call `Owner::method(&mut self, a: A) -> R`, the generated
//! module is `owner::method` with:
//!
//! - `Args`: one public field per argument, named as in `hooks.toml`. A type
//!   that holds a borrow makes it `Args<'a>`, so `&str` becomes `&'a str`.
//! - `Chain<C>`: pre and post handler lists. `C` is the host state the
//!   handlers see as `&mut C`.
//! - `on_pre(priority, f)`: `f` is `Fn(&mut C, &mut Args) -> Status<R>`. It
//!   may edit the args.
//! - `on_post(priority, f)`: `f` is `Fn(&mut C, &Args, &R) -> Status<R>`. It
//!   sees the args the original got, and it may replace the value.
//! - `remove(id)`, `is_empty()`.
//! - `dispatch(cx, a, orig)`, which runs the chain around `orig`, a closure
//!   `FnOnce(&mut C, A) -> R` that is the original call. `orig` takes the
//!   arguments as separate parameters, so the call site reads
//!   `chain.dispatch(&mut state, a, |s, a| s.method_raw(a))`.
//!
//! `on_pre` and `on_post` return a `HookId`. Handlers are `Fn + Send + 'static`,
//! so a chain moves to the sim thread with its state. Generated code checks
//! that `Chain<C>` is `Send` whenever `C` is. A handler with state keeps it
//! behind `Cell`, `RefCell` or a lock, because handlers are `Fn`. Arguments
//! must be `Copy`: `Args` is built from them, and `orig` gets them again.
//!
//! The chain is a field next to the host state, not inside it. The host calls
//! `chain.dispatch(&mut state, a, ...)`, so the chain is borrowed shared while
//! the state is borrowed mutably.
//!
//! # Context
//!
//! An owner's `[[source]]` may name a context parameter with
//! `context = ["eng", "&mut dyn crate::surface::EngineApi"]`. It is the first
//! parameter after `&mut self`. The lint checks its name and type, and that
//! `[[hook]]` args do not repeat it. It is not in `Args`. Every pre handler,
//! post handler and the original receives it, as the parameter after `cx`:
//! `on_pre` takes `Fn(&mut C, &mut Ctx, &mut Args)`, `on_post` takes
//! `Fn(&mut C, &mut Ctx, &Args, &R)` and `orig` takes `FnOnce(&mut C, &mut Ctx,
//! A...)`. A handler reaches the call's engine state through it, as a Metamod
//! plugin calls `g_engfuncs`. `Engine` has no context.
//!
//! # Semantics
//!
//! Pre handlers follow Metamod's `META_RES` rules, as documented for Metamod
//! (`MRES_IGNORED`, `MRES_HANDLED`, `MRES_OVERRIDE`, `MRES_SUPERCEDE`). The
//! Metamod source is not in this repo's reference cache, so the rules were
//! written from its documentation and are checked by `tests/semantics.rs`.
//!
//! - Every pre handler runs, in order. Nothing stops the chain early.
//! - Each pre handler sees the edits made by the handlers before it. The
//!   original gets the args as left by the last pre handler.
//! - `Ignored` and `Handled` do not change the call. `Handled` exists for
//!   compatibility with Metamod's API and has the same effect as `Ignored`.
//! - The strongest status wins: `Supercede` over `Override` over the rest. At
//!   the same strength the later handler's value wins.
//! - `Override(v)`: the original still runs, its result is dropped, and the
//!   call returns `v`.
//! - `Supercede(v)`: the original does not run, and the call returns `v`.
//!
//! Post handlers run after the call, even when it was superseded. They run in
//! order, and each sees the args the original got and the value so far.
//! `Override(v)` and `Supercede(v)` replace that value with `v`. `Ignored` and
//! `Handled` keep it.
//!
//! Priorities follow the original engine (`HookChainPriority`): a higher value runs first, and
//! equal priorities run in registration order (`AbstractHookChainRegistry::addHook`). The original
//! engine's `callNext` and `callOriginal` correspond to `dispatch` with a handler that calls the
//! original, and `dispatch` does that for you.
//!
//! # Cost
//!
//! `dispatch` is `#[inline(always)]` and does three things in order. With no
//! handler it calls `orig` after one check and builds no `Args`. With exactly
//! one pre handler and no post handler it calls that handler inline, with no
//! loop and no merge. Any other chain goes to the out-of-line `run`. The
//! criterion bench in `benches/chain.rs` measures a direct call, an empty
//! chain and one native handler, each behind the same wrapper shape.
//!
//! The Lua bindings (gs-script) are made from the same hook table.

pub use generated::{combat, engine, game_dll, ids, movement, net, studio};

/// A server state that a `net` hook runs on: it holds the chains and can lend the engine.
/// The chains are read from the state for each phase, because the original may move them
/// (a level change).
pub trait NetState {
    fn net_hooks(&self) -> &net::Hooks<()>;
    /// Calls `f` once, with the chains and an engine view of this state.
    fn net_engine(&mut self, f: &mut dyn FnMut(&net::Hooks<()>, &mut dyn surface::EngineApi));
}

/// Hook order. Higher runs first; equal values run in registration order.
pub type Priority = u8;
/// Mirrors the original engine `HookChainPriority`.
pub const PRIORITY_UNINTERRUPTABLE: Priority = 255;
pub const PRIORITY_HIGH: Priority = 192;
pub const PRIORITY_DEFAULT: Priority = 128;
pub const PRIORITY_MEDIUM: Priority = 64;
pub const PRIORITY_LOW: Priority = 0;

/// Handle for removing a handler with `Chain::remove`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub struct HookId(u64);

impl HookId {
    /// An id no handler has, for one that is added later with `Chain::on_pre_as`.
    pub fn reserve() -> HookId {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        HookId(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// Marks a `net` chain as running until it is dropped, so that a handler which calls the
/// action it wraps gets the original and no second run of the chain.
#[doc(hidden)]
pub struct Running<'a>(&'a std::cell::Cell<bool>);

impl<'a> Running<'a> {
    pub fn enter(flag: &'a std::cell::Cell<bool>) -> Self {
        flag.set(true);
        Running(flag)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// The moment the handler before ended, in a clock of the one that times the handlers. With
/// several handlers on a call, the next one starts there, so that the clock is read once for
/// each and not twice. It is set only between two handlers of one chain.
pub mod ended {
    use std::cell::Cell;

    thread_local!(static ENDED: Cell<u64> = const { Cell::new(0) });

    /// Called when a chain has run its handlers, and first in a handler that is not timed.
    #[inline]
    pub fn forget() {
        ENDED.set(0);
    }

    /// Called last in a timed handler. `moment` is not 0.
    #[inline]
    pub fn set(moment: u64) {
        ENDED.set(moment);
    }

    /// Called first in a timed handler.
    #[inline]
    pub fn take() -> Option<u64> {
        Some(ENDED.replace(0)).filter(|&moment| moment != 0)
    }
}

/// What a handler returns. `R` is the hooked call's return type (`()` for void).
#[derive(Debug)]
pub enum Status<R> {
    /// No change.
    Ignored,
    /// No change in the call. Same effect as `Ignored`.
    Handled,
    /// The call returns this value; the original still runs.
    Override(R),
    /// The call returns this value; the original does not run.
    Supercede(R),
}

impl<R> Status<R> {
    /// Post-handler step: `Override` and `Supercede` replace the value.
    pub fn apply(self, ret: &mut R) {
        match self {
            Status::Override(v) | Status::Supercede(v) => *ret = v,
            Status::Ignored | Status::Handled => {}
        }
    }

    /// Merge order for pre handlers: `Ignored` and `Handled` are 0, `Override`
    /// is 1, `Supercede` is 2. A later status replaces the verdict when its rank
    /// is at least as high, so the strongest wins and equal ranks keep the later.
    #[doc(hidden)]
    #[inline(always)]
    pub fn rank(&self) -> u8 {
        match self {
            Status::Ignored | Status::Handled => 0,
            Status::Override(_) => 1,
            Status::Supercede(_) => 2,
        }
    }
}

/// Handlers in call order: priority high to low, then registration order.
#[doc(hidden)]
pub struct Slots<F> {
    items: Vec<(Priority, HookId, F)>,
}

impl<F> Default for Slots<F> {
    fn default() -> Self {
        Slots { items: Vec::new() }
    }
}

impl<F> Slots<F> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn insert(&mut self, priority: Priority, f: F) -> HookId {
        self.insert_as(HookId::reserve(), priority, f)
    }

    pub fn insert_as(&mut self, id: HookId, priority: Priority, f: F) -> HookId {
        let at = self.items.partition_point(|(p, _, _)| *p >= priority);
        self.items.insert(at, (priority, id, f));
        id
    }

    pub fn remove(&mut self, id: HookId) -> bool {
        match self.items.iter().position(|(_, i, _)| *i == id) {
            Some(at) => {
                self.items.remove(at);
                true
            }
            None => false,
        }
    }

    /// The only handler, when there is exactly one.
    #[inline(always)]
    pub fn single(&self) -> Option<&F> {
        match self.items.as_slice() {
            [(_, _, f)] => Some(f),
            _ => None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &F> {
        self.items.iter().map(|(_, _, f)| f)
    }
}

pub mod actions;
pub mod gamedata;
pub mod save;
pub mod shared_util;
pub mod surface;
pub mod tap;
pub use gs_proto::{info, msg, strtools, unicode};

/// The damage chains of the `Combat` source (`surface::Combat`). The game owns this table
/// and runs each chain around its own function, so a handler sees the call's arguments and may
/// change them. `C` is `()`: a handler gets the engine, and the game's state is captured by
/// the function the chain runs around.
#[derive(Default)]
pub struct CombatHooks {
    pub combat: combat::Hooks<()>,
    /// The pm_shared chains (`surface::Movement`), which the movement runs.
    pub movement: movement::Hooks<()>,
}

impl std::ops::Deref for CombatHooks {
    type Target = combat::Hooks<()>;

    fn deref(&self) -> &Self::Target {
        &self.combat
    }
}

impl std::ops::DerefMut for CombatHooks {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.combat
    }
}

mod generated {
    include!(concat!(env!("OUT_DIR"), "/hooks_gen.rs"));
}
