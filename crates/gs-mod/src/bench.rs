//! The cost of one `touch` dispatch with no plugin, with one raw handler on the chain,
//! and with one plugin handler through the host's wrapper (pause check, timing, and a
//! `Shared` lock). Run in release, on its own:
//!
//! `cargo test -q --release -p gs-mod touch_dispatch_cost -- --ignored --nocapture`

use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use gs_engine::log::stderr_sink;
use gs_engine::spawn::GameHooks;
use gs_hooks::{Status, PRIORITY_DEFAULT};

use crate::plugin::{Plugin, PluginInfo};
use crate::registrar::Registrar;
use crate::shared::Shared;
use crate::testutil::MockEngine;
use crate::{HostConfig, PluginHost};

/// Dispatches per timed run.
const CALLS: u64 = 2_000_000;
/// Timed runs per configuration; the median is reported.
const RUNS: usize = 5;

/// A plugin whose touch handler locks its state and counts.
struct Counting {
    n: Shared<u64>,
}

impl Plugin<()> for Counting {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "counting",
            version: "1",
            author: "bench",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
        let n = self.n.clone();
        reg.pre_touch(PRIORITY_DEFAULT, move |_g, _eng, _a| {
            n.with(|v| *v += 1);
            Status::Ignored
        });
        Ok(())
    }
}

/// Nanoseconds per dispatch over one timed run.
// The dispatch returns unit; black_box on its inputs keeps the empty chain from
// being optimized away.
#[allow(clippy::unit_arg)]
fn run(hooks: &GameHooks<()>, eng: &mut MockEngine) -> f64 {
    let started = Instant::now();
    for i in 0..CALLS {
        std::hint::black_box(hooks.touch.dispatch(
            black_box(&mut ()),
            black_box(&mut *eng),
            black_box(1),
            black_box((i & 7) as u16),
            |_g, _eng, _t, _o| (),
        ));
    }
    started.elapsed().as_nanos() as f64 / CALLS as f64
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
    v[v.len() / 2]
}

#[test]
#[ignore = "perf: run in release with --ignored --nocapture"]
fn touch_dispatch_cost() {
    let mut eng = MockEngine::default();

    let none = GameHooks::<()>::default();

    let raw_count = Arc::new(AtomicU64::new(0));
    let mut raw = GameHooks::<()>::default();
    let c = Arc::clone(&raw_count);
    raw.touch.on_pre(PRIORITY_DEFAULT, move |_g, _eng, _a| {
        c.fetch_add(1, Ordering::Relaxed);
        Status::Ignored
    });

    let state = Shared::new(0u64);
    let mut wrapped = GameHooks::<()>::default();
    let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
    host.load(
        Box::new(Counting { n: state.clone() }),
        &mut wrapped,
        &mut eng,
        None,
    )
    .expect("load");

    for (name, hooks) in [
        ("no plugin", &none),
        ("one raw handler", &raw),
        ("one wrapped plugin handler", &wrapped),
    ] {
        let runs: Vec<f64> = (0..RUNS).map(|_| run(hooks, &mut eng)).collect();
        let min = runs.iter().copied().fold(f64::INFINITY, f64::min);
        let max = runs.iter().copied().fold(0.0, f64::max);
        let med = median(runs);
        println!(
            "touch dispatch, {name}: median {med:.1} ns (min {min:.1}, max {max:.1}) over {RUNS} runs of {CALLS}"
        );
    }
    assert_eq!(state.with(|n| *n) % CALLS, 0);
}
