//! What ends a dedicated server in order: SIGINT, SIGTERM and [`ProgramStop`]; on Windows
//! Ctrl+C, Ctrl+Break, the close of the window, logoff and shutdown.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Asks the program to end, from any thread. Nothing can take it back, so the end of a map,
/// which the server keeps to itself, cannot hide it.
#[derive(Clone, Default, Debug)]
pub struct ProgramStop(Arc<AtomicBool>);

impl ProgramStop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Keeps SIGINT and SIGTERM from this thread and the threads it starts later, for
/// `on_signal`. Call it before any other thread starts.
#[cfg(unix)]
pub fn hold_signals() {
    // SAFETY: the set is a plain C struct that sigemptyset makes valid, and the calls only
    // use it while it lives.
    unsafe {
        libc::pthread_sigmask(libc::SIG_BLOCK, &stop_signals(), std::ptr::null_mut());
    }
}

/// Runs `stop` on its own thread at the first SIGINT or SIGTERM. Later ones are taken and do
/// nothing: the original's handler only sets its flag again.
#[cfg(unix)]
pub fn on_signal(stop: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let set = stop_signals();
        let mut stop = Some(stop);
        loop {
            let mut signal = 0;
            // SAFETY: `set` and `signal` outlive the calls that read and write them.
            if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
                // Never for this set. The signals then end the process as they would.
                // SAFETY: as above.
                unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) };
                loop {
                    std::thread::park();
                }
            }
            if let Some(stop) = stop.take() {
                stop();
            }
        }
    });
}

#[cfg(unix)]
fn stop_signals() -> libc::sigset_t {
    // SAFETY: sigemptyset writes the whole set, and the signal numbers are valid.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        set
    }
}

#[cfg(windows)]
pub fn hold_signals() {
    crate::win::hold_console_events();
}

/// Runs `stop` on its own thread at the first console event that ends a program.
#[cfg(windows)]
pub fn on_signal(stop: impl FnOnce() + Send + 'static) {
    crate::win::hold_console_events();
    std::thread::spawn(move || {
        crate::win::wait_for_console_event();
        stop();
    });
}
