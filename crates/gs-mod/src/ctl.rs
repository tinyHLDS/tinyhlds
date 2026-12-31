//! Per-plugin control and accounting, shared by the plugin's handlers and the host.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Calls and time of one hook name for one plugin.
#[derive(Default)]
pub(crate) struct HookStat {
    ns: AtomicU64,
    calls: AtomicU64,
}

/// The paused flag and the timers of one plugin. Handlers charge into it on the
/// sim thread; the host reads and resets the frame counter.
#[derive(Default)]
pub(crate) struct Ctl {
    paused: AtomicBool,
    /// Time in the plugin's handlers and callbacks since the last `close_frame`.
    frame_ns: AtomicU64,
    /// The frame total `close_frame` last closed.
    last_ns: AtomicU64,
    total_ns: AtomicU64,
    hooks: Mutex<Vec<(&'static str, Arc<HookStat>)>>,
}

/// Adds to a counter that only the sim thread writes, so no locked instruction is needed.
#[inline]
fn add(counter: &AtomicU64, n: u64) {
    counter.store(counter.load(Relaxed).wrapping_add(n), Relaxed);
}

impl Ctl {
    #[inline]
    pub(crate) fn paused(&self) -> bool {
        self.paused.load(Relaxed)
    }

    pub(crate) fn set_paused(&self, on: bool) {
        self.paused.store(on, Relaxed);
    }

    /// Adds one handler call of hook `stat` that took `d`.
    #[inline]
    pub(crate) fn charge(&self, stat: &HookStat, d: Duration) {
        self.charge_time(d);
        add(&stat.ns, d.as_nanos() as u64);
        add(&stat.calls, 1);
    }

    /// Adds time spent in a plugin callback that is not a hook (map start, job completion).
    #[inline]
    pub(crate) fn charge_time(&self, d: Duration) {
        let ns = d.as_nanos() as u64;
        add(&self.frame_ns, ns);
        add(&self.total_ns, ns);
    }

    /// The statistics for hook `name`, created on first use.
    pub(crate) fn stat(&self, name: &'static str) -> Arc<HookStat> {
        let mut hooks = self.hooks.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, s)) = hooks.iter().find(|(n, _)| *n == name) {
            return Arc::clone(s);
        }
        let s = Arc::new(HookStat::default());
        hooks.push((name, Arc::clone(&s)));
        s
    }

    /// Closes the frame: returns its time and starts the next frame at zero.
    pub(crate) fn close_frame(&self) -> u64 {
        let ns = self.frame_ns.swap(0, Relaxed);
        self.last_ns.store(ns, Relaxed);
        ns
    }

    pub(crate) fn last_ns(&self) -> u64 {
        self.last_ns.load(Relaxed)
    }

    pub(crate) fn total_ns(&self) -> u64 {
        self.total_ns.load(Relaxed)
    }

    /// (name, calls, ns) for each hook the plugin registered, by name.
    pub(crate) fn hook_totals(&self) -> Vec<(&'static str, u64, u64)> {
        let hooks = self.hooks.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<_> = hooks
            .iter()
            .map(|(n, s)| (*n, s.calls.load(Relaxed), s.ns.load(Relaxed)))
            .collect();
        out.sort_by_key(|(n, _, _)| *n);
        out
    }
}
