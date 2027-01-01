//! What a plugin's time is measured with.
//!
//! A frame's budget is wall time, so a plugin that sleeps or waits for a disk is seen. The
//! system can also take the CPU from the sim thread in the middle of a handler, and that
//! wait is not the plugin's. Linux counts it for each thread (`schedstat`, the second
//! number): the thread was ready to run and another one had the CPU. Reading it is a system
//! call, so it is read once in a frame, before the first handler, and a second time only
//! when a plugin is over its budget. A wait between the handlers of a frame is taken off
//! too. Where the system does not count it, nothing is taken off.
//!
//! A handler's time also leaves out the handlers that ran inside it (an action of one
//! plugin that runs the hook of another), which are timed for their own plugins.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gs_hooks::ended;

thread_local! {
    /// The wait counted before the first handler of this frame.
    static MARK: Cell<Option<Duration>> = const { Cell::new(None) };
    /// The nanoseconds of the handlers that ran inside the running one.
    static INNER: Cell<u64> = const { Cell::new(0) };
}

/// A point in time, to measure how long plugin code runs. Reading the system's clock costs
/// more than a short handler does, so this reads the processor's counter where that has
/// proven to run evenly (see [`Pace`]), and the system's clock otherwise.
#[derive(Clone, Copy, PartialEq)]
pub struct Moment(u64);

impl Moment {
    #[inline]
    pub fn now() -> Moment {
        #[cfg(target_arch = "x86_64")]
        if PACE.with(|pace| pace.rate.get()) != 0 {
            // SAFETY: every x86_64 processor has this counter.
            return Moment(unsafe { std::arch::x86_64::_rdtsc() } | COUNTER);
        }
        Moment::of_the_system()
    }

    #[cold]
    fn of_the_system() -> Moment {
        static BEGAN: OnceLock<Instant> = OnceLock::new();
        let began = *BEGAN.get_or_init(Instant::now);
        Moment(began.elapsed().as_nanos() as u64 & !COUNTER)
    }

    /// The nanoseconds from `earlier` to here. 0 for moments of two clocks: the clock
    /// changes only between frames.
    #[inline]
    pub fn nanos_since(self, earlier: Moment) -> u64 {
        let passed = self.0.saturating_sub(earlier.0);
        if (self.0 ^ earlier.0) & COUNTER != 0 {
            0
        } else if self.0 & COUNTER == 0 {
            passed
        } else {
            let rate = PACE.with(|pace| pace.rate.get());
            ((u128::from(passed) * u128::from(rate)) >> 32) as u64
        }
    }

    #[inline]
    pub fn since(self, earlier: Moment) -> Duration {
        Duration::from_nanos(self.nanos_since(earlier))
    }
}

/// Set in the moments of the processor's counter.
const COUNTER: u64 = 1;

/// Whether the processor's counter runs evenly. It is compared with the system's clock at the
/// end of each frame. It is used after [`TRUSTED`] frames that agree, and never again on this
/// thread once it was off: some old or moved virtual machines change its pace.
struct Pace {
    /// Nanoseconds for one step of the counter, times 2^32. 0 while the system's clock is
    /// used.
    rate: Cell<u64>,
    found: Cell<f64>,
    agreed: Cell<u32>,
    broken: Cell<bool>,
    last: Cell<Option<(u64, Instant)>>,
}

thread_local! {
    static PACE: Pace = const {
        Pace {
            rate: Cell::new(0),
            found: Cell::new(0.0),
            agreed: Cell::new(0),
            broken: Cell::new(false),
            last: Cell::new(None),
        }
    };
}

const TRUSTED: u32 = 8;
/// One nanosecond in `Pace::rate`.
const ONE: f64 = 4_294_967_296.0;
/// How far two measured paces may be apart.
const EVEN: f64 = 0.01;

impl Pace {
    /// Compares the clocks: the counter stands at `count` at `now`.
    fn check(&self, count: u64, now: Instant) {
        if self.broken.get() {
            return;
        }
        let Some((last_count, last)) = self.last.get() else {
            return self.last.set(Some((count, now)));
        };
        let passed = now.saturating_duration_since(last);
        // Too short to compare.
        if passed < Duration::from_micros(500) {
            return;
        }
        self.last.set(Some((count, now)));
        let pace = match count.checked_sub(last_count) {
            Some(steps) if steps > 0 => passed.as_nanos() as f64 / steps as f64,
            _ => f64::INFINITY,
        };
        let found = self.found.get();
        if (pace - found).abs() <= found * EVEN {
            self.agreed.set(self.agreed.get() + 1);
            if self.agreed.get() >= TRUSTED {
                self.rate.set((found * ONE) as u64);
            }
        } else if self.rate.get() != 0 || !pace.is_finite() {
            self.broken.set(true);
            self.rate.set(0);
        } else {
            self.agreed.set(0);
            self.found.set(pace);
        }
    }
}

/// Reads both clocks at the same time. None when the system took the thread in between.
#[cfg(target_arch = "x86_64")]
fn both() -> Option<(u64, Instant)> {
    // SAFETY: every x86_64 processor has this counter.
    let count = || unsafe { std::arch::x86_64::_rdtsc() };
    let before = count();
    let now = Instant::now();
    (count().wrapping_sub(before) < 10_000).then_some((before, now))
}

#[cfg(not(target_arch = "x86_64"))]
fn both() -> Option<(u64, Instant)> {
    None
}

/// The time of one handler or callback, in nanoseconds.
pub(crate) struct Timer {
    began: Moment,
    outer: u64,
}

impl Timer {
    #[inline]
    pub(crate) fn start() -> Timer {
        Timer::start_at(Moment::now())
    }

    /// The timer of a handler in a chain. It begins where the handler before it ended.
    #[inline]
    pub(crate) fn start_next() -> Timer {
        Timer::start_at(ended::take().map_or_else(Moment::now, Moment))
    }

    /// [`Timer::stop`] of the timer of [`Timer::start_next`].
    #[inline]
    pub(crate) fn stop_next(self) -> u64 {
        let now = Moment::now();
        ended::set(now.0);
        self.stop_at(now)
    }

    /// A timer that began at `began`, which the caller has just read.
    #[inline]
    pub(crate) fn start_at(began: Moment) -> Timer {
        if MARK.with(|mark| mark.get().is_none()) {
            MARK.with(|mark| mark.set(Some(run_wait().unwrap_or_default())));
        }
        Timer {
            outer: INNER.replace(0),
            began,
        }
    }

    /// The time since `start`, without the time of the timers in between.
    #[inline]
    pub(crate) fn stop(self) -> u64 {
        self.stop_at(Moment::now())
    }

    #[inline]
    pub(crate) fn stop_at(self, now: Moment) -> u64 {
        let all = now.nanos_since(self.began);
        let inner = INNER.replace(self.outer + all);
        all.saturating_sub(inner)
    }
}

/// How long this thread waited for a CPU since the first timer of the frame.
pub(crate) fn waited() -> Duration {
    match MARK.get() {
        Some(mark) => run_wait().map_or(Duration::ZERO, |now| now.saturating_sub(mark)),
        None => Duration::ZERO,
    }
}

/// Ends the frame: the next timer reads the wait again, and the clocks are compared. No
/// handler runs here.
pub(crate) fn end_frame() {
    if let Some((count, now)) = both() {
        PACE.with(|pace| pace.check(count, now));
    }
    MARK.set(None);
}

/// The time this thread has waited for a CPU, where the system tells it.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn run_wait() -> Option<Duration> {
    use std::fs::File;
    use std::os::unix::fs::FileExt;
    thread_local! {
        static STAT: Option<File> = File::open("/proc/thread-self/schedstat").ok();
    }
    STAT.with(|stat| {
        let mut text = [0u8; 64];
        let n = stat.as_ref()?.read_at(&mut text, 0).ok()?;
        let second = std::str::from_utf8(&text[..n]).ok()?.split(' ').nth(1)?;
        second.parse().ok().map(Duration::from_nanos)
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn run_wait() -> Option<Duration> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_leaves_out_the_timers_inside_it() {
        let outer = Timer::start();
        let middle = Timer::start();
        let inner = Timer::start();
        std::thread::sleep(Duration::from_millis(40));
        assert!(inner.stop() >= 40_000_000);
        assert!(middle.stop() < 20_000_000);
        let next = Timer::start();
        std::thread::sleep(Duration::from_millis(40));
        assert!(next.stop() >= 40_000_000);
        assert!(outer.stop() < 20_000_000);
    }

    /// Two handlers of a chain, with one clock read between them, each have their own time.
    /// One that is not timed is nobody's.
    #[test]
    fn a_handler_starts_where_the_one_before_ended() {
        gs_hooks::ended::forget();
        let wait = || std::thread::sleep(Duration::from_millis(40));
        let first = Timer::start_next();
        wait();
        assert!(first.stop_next() >= 40_000_000);
        let second = Timer::start_next();
        assert!(second.stop_next() < 20_000_000);
        gs_hooks::ended::forget();
        wait();
        let third = Timer::start_next();
        // A chain inside a handler.
        let inner = Timer::start_next();
        wait();
        assert!(inner.stop_next() >= 40_000_000);
        gs_hooks::ended::forget();
        assert!(third.stop_next() < 20_000_000);
        gs_hooks::ended::forget();
    }

    fn pace() -> Pace {
        Pace {
            rate: Cell::new(0),
            found: Cell::new(0.0),
            agreed: Cell::new(0),
            broken: Cell::new(false),
            last: Cell::new(None),
        }
    }

    /// Frames of 10 ms, in each of which the counter makes so many steps.
    fn frames(pace: &Pace, steps: &[u64]) {
        let (mut count, mut now) = pace.last.get().unwrap_or((5, Instant::now()));
        pace.check(count, now);
        for steps in steps {
            count = count.wrapping_add(*steps);
            now += Duration::from_millis(10);
            pace.check(count, now);
        }
    }

    #[test]
    fn an_even_counter_is_used_after_some_frames() {
        let p = pace();
        frames(&p, &[20_000_000; 8]);
        assert_eq!(p.rate.get(), 0, "too early");
        frames(&p, &[20_010_000, 19_990_000]);
        assert!(
            (p.rate.get() as f64 / ONE - 0.5).abs() < 0.001,
            "{}",
            p.rate.get()
        );
    }

    #[test]
    fn an_uneven_counter_is_never_used_again() {
        for wrong in [30_000_000, 0, 5u64.wrapping_sub(1_000_000)] {
            let p = pace();
            frames(&p, &[20_000_000; 20]);
            assert_ne!(p.rate.get(), 0);
            frames(&p, &[wrong]);
            assert_eq!(p.rate.get(), 0, "{wrong}");
            frames(&p, &[20_000_000; 50]);
            assert_eq!(p.rate.get(), 0, "{wrong}");
        }
        // One that changes from the start.
        let p = pace();
        frames(&p, &[20_000_000, 10_000_000].repeat(50));
        assert_eq!(p.rate.get(), 0);
    }

    #[test]
    fn both_clocks_measure_the_same_time() {
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(1));
            end_frame();
        }
        let (real, began) = (Instant::now(), Moment::now());
        std::thread::sleep(Duration::from_millis(50));
        let took = Moment::now().since(began).as_secs_f64();
        let real = real.elapsed().as_secs_f64();
        assert!((took / real - 1.0).abs() < 0.03, "{took} for {real}");
    }

    #[test]
    fn moments_of_two_clocks_are_no_time_apart() {
        assert_eq!(Moment(1_000_001).nanos_since(Moment(1_000)), 0);
        assert_eq!(Moment(1_000).nanos_since(Moment(5_000)), 0);
        assert_eq!(Moment(5_000).nanos_since(Moment(1_000)), 4_000);
    }
}
