//! The native plugin host.
//!
//! A plugin is a value that registers its handlers in `load`. The host owns
//! the plugins on the sim thread and keeps, for each one, the handles of the
//! hook chains it added to, so `unload` leaves no handler behind. Every
//! handler a plugin registers is wrapped: a paused plugin's handler is
//! skipped, and the others are timed into the plugin's per-frame budget.
//!
//! - `Plugin`, `PluginInfo`, `PluginId`: what a plugin is (`plugin.rs`).
//! - `Registrar`: what `Plugin::load` registers through (`registrar.rs`).
//! - `PluginHost`: loads, unloads, budgets, `list` and `stats` (`host.rs`).
//! - `Shared`: a plugin's state, locked by its handlers (`shared.rs`).
//! - `SideTable`: per-entity plugin data, keyed by edict and serial (`side.rs`).
//! - `JobPool`: worker threads for I/O; results come back through `pump`
//!   (`jobs.rs`).

mod actions;
#[cfg(test)]
mod bench;
mod clock;
mod ctl;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod dynlib;
mod host;
mod jobs;
mod plugin;
mod registrar;
mod shared;
mod side;
#[cfg(any(test, feature = "testing"))]
pub mod testutil;

pub use actions::{Actions, CvarFn, TimerFn, MAX_DEPTH};
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use dynlib::DynPlugin;
pub use gs_hooks::{HookId, Priority, Status};
pub use host::{Ctx, HostConfig, Manager, PluginHost};
pub use jobs::JobPool;
pub use plugin::{Plugin, PluginId, PluginInfo};
pub use registrar::{PauseHandle, Registrar};
pub use shared::Shared;
pub use side::SideTable;
