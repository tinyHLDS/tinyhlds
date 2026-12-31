//! The processor time of a thread on Windows, for the script watchdog.
//!
//! GetThreadTimes moves in steps of 15.6 ms, which is most of a deadline. The cycle count of
//! a thread is exact; it runs at the rate of the time stamp counter, which every x86_64
//! processor of the last fifteen years keeps constant, and which is measured once here.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};

// Not in every version of windows-sys under the same module.
#[link(name = "kernel32")]
extern "system" {
    fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> i32;
}

/// A handle of a thread, which another thread may read.
pub(crate) type Clock = usize;

struct Own(Clock);

impl Drop for Own {
    fn drop(&mut self) {
        // SAFETY: the handle was made by `duplicate` for this value alone.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as HANDLE) };
    }
}

fn duplicate() -> Option<Own> {
    let mut handle: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handles of the own process and thread are always valid, and
    // `handle` is writable.
    let ok = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentThread(),
            GetCurrentProcess(),
            &mut handle,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    (ok != 0).then_some(Own(handle as Clock))
}

/// The handle of this thread. It is closed when the thread ends; a guard is armed only while
/// its thread runs the script.
pub(crate) fn thread_clock() -> Option<Clock> {
    thread_local! {
        static OWN: Option<Own> = duplicate();
    }
    // The rate is measured before the first call that it times.
    rate()?;
    OWN.with(|own| own.as_ref().map(|own| own.0))
}

fn cycles(thread: Clock) -> Option<u64> {
    let mut count = 0;
    // SAFETY: `count` is writable; a handle that is gone is an error that the call returns.
    let ok = unsafe { QueryThreadCycleTime(thread as HANDLE, &mut count) };
    (ok != 0).then_some(count)
}

fn stamp() -> u64 {
    // SAFETY: every x86_64 processor has the instruction.
    #[cfg(target_arch = "x86_64")]
    return unsafe { std::arch::x86_64::_rdtsc() };
    #[cfg(not(target_arch = "x86_64"))]
    0
}

/// The cycles of one second, or None where they cannot be counted.
fn rate() -> Option<f64> {
    static RATE: OnceLock<Option<f64>> = OnceLock::new();
    *RATE.get_or_init(|| {
        // SAFETY: the pseudo handle of the own thread is always valid.
        cycles(unsafe { GetCurrentThread() } as Clock)?;
        let (from, began) = (stamp(), Instant::now());
        std::thread::sleep(Duration::from_millis(20));
        let rate = stamp().wrapping_sub(from) as f64 / began.elapsed().as_secs_f64();
        (rate > 1e8).then_some(rate)
    })
}

pub(crate) fn cpu_time(clock: Clock) -> Option<Duration> {
    let rate = rate()?;
    Some(Duration::from_secs_f64(cycles(clock)? as f64 / rate))
}
