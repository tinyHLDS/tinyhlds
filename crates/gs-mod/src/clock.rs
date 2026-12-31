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
use std::time::{Duration, Instant};

thread_local! {
    /// The wait counted before the first handler of this frame.
    static MARK: Cell<Option<Duration>> = const { Cell::new(None) };
    /// The time of the handlers that ran inside the running one.
    static INNER: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// The time of one handler or callback.
pub(crate) struct Timer {
    began: Instant,
    outer: Duration,
}

impl Timer {
    #[inline]
    pub(crate) fn start() -> Timer {
        Timer::start_at(Instant::now())
    }

    /// A timer that began at `began`, which the caller has just read.
    #[inline]
    pub(crate) fn start_at(began: Instant) -> Timer {
        MARK.with(|mark| {
            if mark.get().is_none() {
                mark.set(run_wait());
            }
        });
        Timer {
            outer: INNER.replace(Duration::ZERO),
            began,
        }
    }

    /// The time since `start`, without the time of the timers in between.
    #[inline]
    pub(crate) fn stop(self) -> Duration {
        self.stop_at(Instant::now())
    }

    #[inline]
    pub(crate) fn stop_at(self, now: Instant) -> Duration {
        let all = now.saturating_duration_since(self.began);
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

/// Ends the frame: the next timer reads the wait again.
pub(crate) fn end_frame() {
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
        assert!(inner.stop() >= Duration::from_millis(40));
        assert!(middle.stop() < Duration::from_millis(20));
        let next = Timer::start();
        std::thread::sleep(Duration::from_millis(40));
        assert!(next.stop() >= Duration::from_millis(40));
        assert!(outer.stop() < Duration::from_millis(20));
    }
}
