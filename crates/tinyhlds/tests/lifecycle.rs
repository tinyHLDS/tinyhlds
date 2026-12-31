//! Start and stop 100 times in one process. Nothing may be left behind: the live heap,
//! counted by this binary's allocator, the threads and the open fds in cycles 91 to 100 must
//! match those in cycles 11 to 20. RSS is printed, with a loose check for memory the
//! allocator does not see.
#![cfg(target_os = "linux")]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use tinyhlds::start;

/// The lowest live heap of a 10-cycle window is the same to the byte and to the allocation
/// from cycle 2 on. Single cycles read up to 6 allocations (12896 bytes) higher: rayon's
/// work queues free the records of ended worker threads through crossbeam-epoch, one to
/// four cycles late. Leaking one allocation per cycle raises every sample and adds 80.
const HEAP_ALLOCS_LIMIT: i64 = 4;
const HEAP_BYTES_LIMIT: i64 = 4 * 1024;
/// RSS after malloc_trim still moves by up to about 2 MB with no heap growth, from
/// fragmentation and the allocator's per-thread arenas.
const RSS_LIMIT_BYTES: i64 = 8 * 1024 * 1024;

/// The system allocator, counting the bytes and allocations live in this process.
struct Counting;

static LIVE_BYTES: AtomicI64 = AtomicI64::new(0);
static LIVE_ALLOCS: AtomicI64 = AtomicI64::new(0);

// SAFETY: every call goes to System with the caller's arguments; the counters only observe.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as i64, Relaxed);
            LIVE_ALLOCS.fetch_add(1, Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(layout);
        if !p.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as i64, Relaxed);
            LIVE_ALLOCS.fetch_add(1, Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
        LIVE_BYTES.fetch_sub(layout.size() as i64, Relaxed);
        LIVE_ALLOCS.fetch_sub(1, Relaxed);
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = System.realloc(p, layout, new_size);
        if !q.is_null() {
            LIVE_BYTES.fetch_add(new_size as i64 - layout.size() as i64, Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// What one start/stop cycle can leave behind.
#[derive(Debug, Clone, Copy)]
struct Usage {
    heap_bytes: i64,
    heap_allocs: i64,
    threads: i64,
    fds: i64,
}

fn threads() -> i64 {
    std::fs::read_to_string("/proc/self/status")
        .expect("read /proc/self/status")
        .lines()
        .find_map(|l| l.strip_prefix("Threads:"))
        .and_then(|n| n.trim().parse().ok())
        .expect("Threads: in /proc/self/status")
}

fn usage(threads_before: i64, heap_bytes: i64, heap_allocs: i64) -> Usage {
    // A joined thread can stay listed in /proc for a moment after the join returns, so
    // the count is given time to fall back. A thread that never ends keeps it up.
    let deadline = Instant::now() + Duration::from_secs(2);
    while threads() > threads_before && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    let threads = threads();
    let fds = std::fs::read_dir("/proc/self/fd")
        .expect("read /proc/self/fd")
        .count() as i64;
    Usage {
        heap_bytes,
        heap_allocs,
        threads,
        fds,
    }
}

/// Resident set size in bytes, from the second field of /proc/self/statm. On glibc the heap
/// is trimmed first, so memory that was freed but kept by malloc's arenas does not count as
/// growth: without it the same build measured from -19 MB to +6.7 MB between runs.
fn rss_bytes() -> i64 {
    extern "C" {
        fn sysconf(name: i32) -> i64;
        #[cfg(target_env = "gnu")]
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: malloc_trim only returns free heap pages to the OS; it has no preconditions.
    #[cfg(target_env = "gnu")]
    unsafe {
        malloc_trim(0);
    }
    const SC_PAGESIZE: i32 = 30; // _SC_PAGESIZE on glibc and musl
    let statm = std::fs::read_to_string("/proc/self/statm").expect("read /proc/self/statm");
    let pages: i64 = statm
        .split_whitespace()
        .nth(1)
        .and_then(|f| f.parse().ok())
        .expect("resident pages in statm");
    // SAFETY: sysconf with a valid name has no preconditions.
    pages * unsafe { sysconf(SC_PAGESIZE) }
}

#[test]
fn start_stop_100_times_leaves_nothing_behind() {
    let Some(game) = common::game_dir_or_skip("start_stop_100_times_leaves_nothing_behind") else {
        return;
    };
    let threads_before = threads();
    // The lowest live bytes, live allocations and RSS after each cycle of a window: a leak
    // raises every sample, while late frees and fragmentation raise only some, so the
    // minimum keeps the leak and drops the noise.
    let window_min = |first: usize, n: usize| {
        (first..first + n)
            .map(|i| {
                let running = start(common::dust2(game.clone(), 0), common::quiet())
                    .unwrap_or_else(|e| panic!("start failed on cycle {i}: {e}"));
                running
                    .stop()
                    .unwrap_or_else(|e| panic!("stop failed on cycle {i}: {e}"));
                (
                    LIVE_BYTES.load(Relaxed),
                    LIVE_ALLOCS.load(Relaxed),
                    rss_bytes(),
                )
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.min(b.2)))
            .expect("a non-empty window")
    };
    let window = |first: usize, n: usize| {
        let (heap_bytes, heap_allocs, rss) = window_min(first, n);
        (usage(threads_before, heap_bytes, heap_allocs), rss)
    };
    window(0, 10);
    let (early, early_rss) = window(10, 10);
    window(20, 70);
    let (late, late_rss) = window(90, 10);
    let rss_growth = late_rss - early_rss;
    eprintln!("cycles 11-20: {early:?}; cycles 91-100: {late:?}");
    eprintln!(
        "lowest rss in cycles 11-20: {early_rss} bytes; in cycles 91-100: {late_rss} bytes; growth: {rss_growth} bytes"
    );

    let allocs = late.heap_allocs - early.heap_allocs;
    let bytes = late.heap_bytes - early.heap_bytes;
    assert!(
        allocs <= HEAP_ALLOCS_LIMIT && bytes <= HEAP_BYTES_LIMIT,
        "the live heap grew by {allocs} allocations, {bytes} bytes over 80 start/stop cycles \
         (limits {HEAP_ALLOCS_LIMIT}, {HEAP_BYTES_LIMIT})"
    );
    assert_eq!(
        late.threads, threads_before,
        "threads left running after 100 start/stop cycles"
    );
    assert_eq!(
        late.fds, early.fds,
        "fds left open over 80 start/stop cycles"
    );
    assert!(
        rss_growth <= RSS_LIMIT_BYTES,
        "RSS grew by {rss_growth} bytes over 80 start/stop cycles (limit {RSS_LIMIT_BYTES})"
    );
}
