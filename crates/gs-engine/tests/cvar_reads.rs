//! A float read by name and a float read by handle do not allocate.

use gs_engine::cvars::Cvars;
use gs_hooks::surface::{fcvar, CvarRef};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::Instant;

struct Counting;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations_during(f: impl FnOnce()) -> usize {
    let before = ALLOCS.with(Cell::get);
    f();
    ALLOCS.with(Cell::get) - before
}

#[test]
fn float_reads_by_name_and_by_handle_allocate_nothing() {
    let mut c = Cvars::new();
    let h = c.register("sv_gravity", "800", fcvar::SERVER);
    c.register("sv_stopspeed", "100", 0);
    c.register("sv_maxspeed", "320", 0);
    let mut sum = 0.0f32;
    let n = allocations_during(|| {
        for _ in 0..1000 {
            sum += c.float(CvarRef::Name("SV_GRAVITY"));
            sum += c.float(CvarRef::Name("sv_maxspeed"));
            sum += c.float(CvarRef::Handle(h));
        }
    });
    assert_eq!(n, 0);
    assert!(sum > 0.0);
}

/// Median over five timed runs of `N` reads each, after a warm-up, in nanoseconds per read.
fn ns_per_read(mut read: impl FnMut() -> f32) -> f64 {
    const N: u32 = 10_000_000;
    let mut sink = 0.0f32;
    for _ in 0..1_000_000 {
        sink += black_box(read());
    }
    let mut runs: Vec<f64> = (0..5)
        .map(|_| {
            let started = Instant::now();
            for _ in 0..N {
                sink += black_box(read());
            }
            started.elapsed().as_nanos() as f64 / f64::from(N)
        })
        .collect();
    black_box(sink);
    runs.sort_by(f64::total_cmp);
    runs[2]
}

/// Prints what a float read costs, by name and by handle, against an empty loop.
/// Run in release: `cargo test --release -p gs-engine --test cvar_reads -- --ignored --nocapture`.
#[test]
#[ignore = "perf measurement, run in release with --ignored --nocapture"]
fn float_read_cost() {
    let c = Cvars::engine();
    let h = c.find("sv_gravity").expect("an engine cvar");
    let by_name = ns_per_read(|| c.float(CvarRef::Name(black_box("sv_gravity"))));
    let by_handle = ns_per_read(|| c.float(CvarRef::Handle(black_box(h))));
    let floor = ns_per_read(|| black_box(0.0));
    println!(
        "cvar float read, median of 5 x 10M reads: by name {by_name:.2} ns, by handle {by_handle:.2} ns, empty loop {floor:.2} ns"
    );
}

/// Median over five timed runs of `N` alternating `Cvar_DirectSet_internal` string writes,
/// after a warm-up, in nanoseconds per write.
fn ns_per_set(mut set: impl FnMut()) -> f64 {
    const N: u32 = 1_000_000;
    for _ in 0..100_000 {
        set();
    }
    let mut runs: Vec<f64> = (0..5)
        .map(|_| {
            let started = Instant::now();
            for _ in 0..N {
                set();
            }
            started.elapsed().as_nanos() as f64 / f64::from(N)
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[2]
}

/// Prints the cost of a normal changed `Cvar_DirectSet_internal` write. Run in release with
/// `cargo test --release -p gs-engine --test cvar_reads -- --ignored --nocapture`.
#[test]
#[ignore = "perf measurement, run in release with --ignored --nocapture"]
fn string_set_cost() {
    let mut c = Cvars::new();
    let h = c.register("set_cost", "first", 0);
    let mut next = false;
    let ns = ns_per_set(|| {
        next = !next;
        let value = if next { "first" } else { "second" };
        black_box(c.set_string(CvarRef::Handle(h), value));
    });
    println!("cvar string set, median of 5 x 1M changed writes: {ns:.2} ns");
}
