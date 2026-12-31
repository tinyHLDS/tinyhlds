//! Cost of queued client events on a full server: 32 clients, each datagram build playing
//! 2 events (64 a tick), against the same server with no events. Each side runs 5 times on
//! de_dust2 and the medians are compared. Ignored by default and env-gated on
//! TINYHLDS_DE_DUST2; run with `--ignored --nocapture` in release.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{Ack, CLIENTS, PLAYED};

const RUNS: usize = 5;
const WARM_TICKS: u32 = 20;
const TICKS: u32 = 200;
const PLAYS_PER_CLIENT: u16 = 2;

/// Counts every allocation, including reallocations, and forwards to the system allocator.
struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to the system allocator with the same arguments.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

struct Run {
    tick: Duration,
    allocs: usize,
    played: usize,
}

/// Signs on, warms up, then times `TICKS` play ticks.
fn run(game: &Path, file: &[u8], playbacks: u16) -> Run {
    let mut bench = common::sign_on_playing(game, file, 1, CLIENTS as u16, playbacks);
    bench.play(Ack::Never);
    bench.run(WARM_TICKS);

    let played_before = PLAYED.load(Ordering::Relaxed);
    let allocs_before = ALLOCS.load(Ordering::Relaxed);
    let start = Instant::now();
    for _ in 0..TICKS {
        bench.tick();
    }
    let tick = start.elapsed() / TICKS;
    let allocs = ALLOCS.load(Ordering::Relaxed) - allocs_before;
    let played = PLAYED.load(Ordering::Relaxed) - played_before;
    Run {
        tick,
        allocs,
        played,
    }
}

fn median_by<T, K: Ord>(mut v: Vec<T>, key: impl Fn(&T) -> K) -> T {
    v.sort_by_key(|x| key(x));
    v.swap_remove(v.len() / 2)
}

#[test]
#[ignore = "perf measurement; run in release with --ignored --nocapture"]
fn events_per_tick_cost_on_a_full_server() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let game = path
        .parent()
        .and_then(Path::parent)
        .expect("game dir above maps/");

    let quiet: Vec<Run> = (0..RUNS).map(|_| run(game, &file, 0)).collect();
    let playing: Vec<Run> = (0..RUNS)
        .map(|_| run(game, &file, PLAYS_PER_CLIENT))
        .collect();

    let q = median_by(quiet, |r| r.tick);
    let p = median_by(playing, |r| r.tick);
    let per_tick = p.played as f64 / f64::from(TICKS);
    println!(
        "{CLIENTS} clients, {PLAYS_PER_CLIENT} plays each: {per_tick:.1} playbacks per tick \
         (median of {RUNS} runs of {TICKS} ticks)"
    );
    println!(
        "tick, median of run means: {:?} with no events, {:?} with events (+{:?})",
        q.tick,
        p.tick,
        p.tick.saturating_sub(q.tick)
    );
    println!(
        "allocations per tick: {} with no events, {} with events",
        q.allocs / TICKS as usize,
        p.allocs / TICKS as usize
    );
    assert!(p.played > 0, "the playing run played no events");
}
