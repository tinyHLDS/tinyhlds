//! The terminal that the dedicated server's console is typed at: its modes, its width, and the
//! typed line that output must not run into.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

/// The line that the console holds before its newline, shared with whoever writes to the
/// terminal.
pub type TypedLine = Arc<Mutex<Vec<u8>>>;

/// Writes `text` to `out` without running into the typed line: the line is wiped, and comes
/// back after the text.
pub fn print(out: &mut impl Write, typed: &TypedLine, text: &[u8]) -> io::Result<()> {
    let typed = typed
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    out.write_all(&b"\x08 \x08".repeat(typed.len()))?;
    out.write_all(text)?;
    out.write_all(&typed)?;
    out.flush()
}

/// `text` as standard output and error can take it. A Windows console takes UTF-8 alone, and
/// refuses a whole write with another byte in it; a file or a pipe takes the bytes.
pub fn for_console(text: &[u8], is_console: bool) -> std::borrow::Cow<'_, [u8]> {
    if !cfg!(windows) || !is_console || std::str::from_utf8(text).is_ok() {
        return text.into();
    }
    // lossy: a Windows console refuses text that is not UTF-8, so only what it shows changes
    String::from_utf8_lossy(text)
        .into_owned()
        // lossy: the bytes of the text made above
        .into_bytes()
        .into()
}

#[cfg(unix)]
pub use unix::{block_background_reads, in_background, is_raw, restore, width, RawMode};

#[cfg(windows)]
pub use windows::{is_raw, restore, RawMode};

/// Windows edits the typed line itself and gives it at Enter, so the keys stay as they are.
#[cfg(windows)]
mod windows {
    /// Keeps a click in the console window from stopping the server, until this is dropped.
    pub struct RawMode(());

    impl RawMode {
        /// None when standard input is no console.
        pub fn enter() -> Option<RawMode> {
            crate::win::no_quick_edit().then_some(RawMode(()))
        }
    }

    impl Drop for RawMode {
        fn drop(&mut self) {
            restore();
        }
    }

    /// The console echoes the keys itself.
    pub fn is_raw() -> bool {
        false
    }

    pub fn restore() {
        crate::win::restore_console();
    }
}

#[cfg(unix)]
mod unix {
    use std::sync::OnceLock;

    /// The modes of standard input from before `RawMode`.
    static SAVED: OnceLock<libc::termios> = OnceLock::new();

    /// Standard input gives each key at once and shows none, until this is dropped. A way out
    /// of the process that drops nothing calls [`restore`].
    pub struct RawMode(());

    impl RawMode {
        /// None when standard input is no terminal; nothing has changed then.
        pub fn enter() -> Option<RawMode> {
            // SAFETY: termios is plain data that tcgetattr fills; it is read only when the
            // call says it did.
            let saved = unsafe {
                let mut modes: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(libc::STDIN_FILENO, &mut modes) != 0 {
                    return None;
                }
                modes
            };
            let saved = *SAVED.get_or_init(|| saved);
            let mut raw = saved;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            set_modes(&raw);
            // A signal that ends the process drops nothing.
            for signal in [libc::SIGHUP, libc::SIGQUIT] {
                restore_on(signal);
            }
            Some(RawMode(()))
        }
    }

    impl Drop for RawMode {
        fn drop(&mut self) {
            restore();
        }
    }

    /// Whether `RawMode` has taken the terminal.
    pub fn is_raw() -> bool {
        SAVED.get().is_some()
    }

    /// Gives the terminal back as it was, if `RawMode` took it. Safe in a signal handler.
    pub fn restore() {
        if let Some(saved) = SAVED.get() {
            set_modes(saved);
        }
    }

    /// Sets the modes from the background too, where the call would else stop the process.
    fn set_modes(modes: &libc::termios) {
        // SAFETY: the sets are plain data that sigemptyset makes valid, and every pointer is
        // to a value that lives through its call. Each call is safe in a signal handler.
        unsafe {
            let mut ttou: libc::sigset_t = std::mem::zeroed();
            let mut before: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut ttou);
            libc::sigaddset(&mut ttou, libc::SIGTTOU);
            libc::pthread_sigmask(libc::SIG_BLOCK, &ttou, &mut before);
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, modes);
            libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut());
        }
    }

    extern "C" fn restore_and_raise(signal: libc::c_int) {
        restore();
        // SAFETY: both calls are safe in a signal handler, and take numbers alone.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// Restores the terminal when `signal` ends the process. One that is ignored or already
    /// handled is left alone.
    fn restore_on(signal: libc::c_int) {
        let handler: extern "C" fn(libc::c_int) = restore_and_raise;
        // SAFETY: sigaction is plain data; the handler only makes calls that are safe there.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut old) != 0
                || old.sa_sigaction != libc::SIG_DFL
            {
                return;
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as libc::sighandler_t;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }

    /// The columns of the terminal at standard output, 80 where it has none.
    pub fn width() -> usize {
        // SAFETY: winsize is plain data that the ioctl fills; it stays zero when it fails.
        let columns = unsafe {
            let mut size: libc::winsize = std::mem::zeroed();
            libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size);
            size.ws_col
        };
        match columns {
            0 | 1 => 80,
            columns => usize::from(columns),
        }
    }

    /// Makes a read of this thread from a terminal fail, in place of stopping the process, when the
    /// process is in the background.
    pub fn block_background_reads() {
        // SAFETY: the set is plain data that sigemptyset makes valid, and lives through the
        // calls.
        unsafe {
            let mut ttin: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut ttin);
            libc::sigaddset(&mut ttin, libc::SIGTTIN);
            libc::pthread_sigmask(libc::SIG_BLOCK, &ttin, std::ptr::null_mut());
        }
    }

    /// Whether another process group has the terminal of standard input.
    pub fn in_background() -> bool {
        // SAFETY: both calls take and give numbers alone.
        unsafe {
            let front = libc::tcgetpgrp(libc::STDIN_FILENO);
            front >= 0 && front != libc::getpgrp()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_goes_under_the_typed_line() {
        let typed = TypedLine::default();
        let mut out = Vec::new();
        print(&mut out, &typed, b"one\n").unwrap();
        typed.lock().unwrap().extend_from_slice(b"st");
        print(&mut out, &typed, b"two\n").unwrap();
        assert_eq!(out, b"one\n\x08 \x08\x08 \x08two\nst");
    }
}
