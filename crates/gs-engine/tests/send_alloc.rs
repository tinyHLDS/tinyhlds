//! Allocations per play tick do not grow with the entity count. This binary has its own
//! counting global allocator, so it counts every allocation the process makes while the
//! server runs: the sim thread, the build workers and the harness. Two servers on
//! de_dust2 are signed on the same way, one packing one player per packet and one packing
//! all 32, then each runs the same play ticks with clients that ack every frame. The
//! second writes 32 times as many entity records; the totals must match. Env-gated on
//! TINYHLDS_DE_DUST2; skipped when it is unset.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::Ack;

const WARM_TICKS: u32 = 20;
const TICKS: u32 = 100;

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

/// Signs on with `players` packed per packet, warms up, then returns the allocations made
/// by `TICKS` play ticks and the bytes those ticks sent.
fn play_allocations(game: &Path, file: &[u8], players: u16) -> (usize, usize) {
    let mut bench = common::sign_on(game, file, 1, players);
    bench.play(Ack::Delta);
    bench.run(WARM_TICKS);

    let before = ALLOCS.load(Ordering::Relaxed);
    let mut bytes = 0;
    for _ in 0..TICKS {
        bytes += bench.tick().1;
    }
    let after = ALLOCS.load(Ordering::Relaxed);
    (after - before, bytes)
}

#[test]
fn play_allocations_do_not_grow_with_entities() {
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

    let (one, one_bytes) = play_allocations(game, &file, 1);
    let (all, all_bytes) = play_allocations(game, &file, common::CLIENTS as u16);
    println!(
        "allocations over {TICKS} play ticks: 1 player per packet {one} ({one_bytes} bytes sent), \
         {} per packet {all} ({all_bytes} bytes sent)",
        common::CLIENTS
    );
    assert!(
        all_bytes > one_bytes * 4,
        "the larger run writes more records"
    );
    assert_eq!(
        one, all,
        "the play-tick allocation count changed with the entity count"
    );
}
