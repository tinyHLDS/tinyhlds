//! C ABI for embedding tinyhlds in Android and iOS apps. The header is
//! `include/tinyhlds.h`; every function here is declared there.
//!
//! Panics are caught at each entry point. Build with `--profile release-ffi`: the
//! workspace release profile aborts on panic, which would skip the catch. Pointers are checked for null. A non-null
//! pointer must point at a live value (a NUL-terminated string for the `*const c_char`
//! arguments), and a `TinyHlds` handle is freed by `tinyhlds_stop` and must not be used
//! after that.

mod config;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

use tinyhlds::{start, Level, Log, Running};

/// The call succeeded.
pub const TINYHLDS_OK: c_int = 0;
/// The command was not sent: its text is not UTF-8.
pub const TINYHLDS_NOT_SUPPORTED: c_int = 1;
/// A required pointer was null.
pub const TINYHLDS_ERR_NULL: c_int = -1;
/// The call panicked inside the library. The handle is still valid.
pub const TINYHLDS_ERR_INTERNAL: c_int = -2;
/// The server has ended (after `quit`, or on an error), so the command was not run. The
/// handle is still valid and still needs `tinyhlds_stop`.
pub const TINYHLDS_ERR_STOPPED: c_int = -3;

/// `log_cb` level for normal output, including diagnostics.
pub const TINYHLDS_LOG_INFO: c_int = 0;
/// `log_cb` level for a failure.
pub const TINYHLDS_LOG_ERROR: c_int = 1;

/// The C callback type. It may be called from the server's threads, not only from the
/// thread that made the call, so it must be safe to call from any thread.
pub type TinyhldsLogFn = extern "C" fn(level: i32, msg: *const c_char, user: *mut c_void);

/// A running server. Opaque to C.
pub struct TinyHlds {
    running: Running,
    cb: Option<Callback>,
}

/// The C callback and its user pointer. The caller promises both are thread-safe.
#[derive(Clone, Copy)]
struct Callback {
    f: TinyhldsLogFn,
    user: *mut c_void,
}

// SAFETY: The C caller promises the callback and the user pointer are usable from any
// thread (see TinyhldsLogFn).
unsafe impl Send for Callback {}
// SAFETY: As above.
unsafe impl Sync for Callback {}

impl Callback {
    fn send(&self, level: Level, msg: &str) {
        let code = match level {
            Level::Info
            | Level::Redirected
            | Level::InfoOpen
            | Level::RedirectedOpen
            | Level::Diag => TINYHLDS_LOG_INFO,
            Level::Error => TINYHLDS_LOG_ERROR,
        };
        // A NUL inside the message would end the C string early, so write it as \0.
        let c = CString::new(msg.replace('\0', "\\0")).unwrap_or_default();
        (self.f)(code, c.as_ptr(), self.user);
    }
}

fn report(cb: Option<Callback>, level: Level, msg: &str) {
    if let Some(cb) = cb {
        cb.send(level, msg);
    }
}

fn sink(cb: Option<Callback>) -> Log {
    Box::new(move |level, msg| report(cb, level, msg))
}

/// Starts a server from the JSON config (see `config.rs` for the keys). Returns null on
/// error, after sending the error text to `log_cb` at `TINYHLDS_LOG_ERROR`. Messages
/// from the server go to `log_cb` until `tinyhlds_stop`.
///
/// # Safety
/// `config_json` must be null or a NUL-terminated string. `user` is passed back to
/// `log_cb` unchanged.
#[no_mangle]
pub unsafe extern "C" fn tinyhlds_start(
    config_json: *const c_char,
    log_cb: Option<TinyhldsLogFn>,
    user: *mut c_void,
) -> *mut TinyHlds {
    let cb = log_cb.map(|f| Callback { f, user });
    match catch_unwind(AssertUnwindSafe(|| start_inner(config_json, cb))) {
        Ok(Ok(handle)) => Box::into_raw(Box::new(handle)),
        Ok(Err(msg)) => {
            report(cb, Level::Error, &msg);
            ptr::null_mut()
        }
        Err(_) => {
            report(
                cb,
                Level::Error,
                "tinyhlds: internal error in tinyhlds_start",
            );
            ptr::null_mut()
        }
    }
}

fn start_inner(config_json: *const c_char, cb: Option<Callback>) -> Result<TinyHlds, String> {
    if config_json.is_null() {
        return Err("tinyhlds_start: config_json is null".into());
    }
    // SAFETY: The caller passes a NUL-terminated string (checked for null above).
    let text = unsafe { CStr::from_ptr(config_json) }
        .to_str()
        .map_err(|_| "tinyhlds_start: config_json is not UTF-8".to_string())?;
    let parsed = config::parse(text).map_err(|e| format!("tinyhlds: bad config: {e}"))?;
    for key in &parsed.unknown {
        report(
            cb,
            Level::Info,
            &format!("tinyhlds: config key {key} ignored"),
        );
    }
    let running = start(parsed.options, sink(cb))?;
    Ok(TinyHlds { running, cb })
}

/// Sends a console command line to a running server, the way a line of stdin reaches the
/// dedicated server's console. It runs on the server's next tick, and its output goes
/// to `log_cb` at `TINYHLDS_LOG_INFO`. `quit` (surrounding whitespace is ignored) asks the
/// server to stop at once; `tinyhlds_stop` must still be called to free the handle.
///
/// Returns `TINYHLDS_OK` once the line is queued (an unknown command is reported by the
/// console through `log_cb`, not here), `TINYHLDS_NOT_SUPPORTED` if `cmd` is not UTF-8,
/// `TINYHLDS_ERR_STOPPED` if the server has ended, `TINYHLDS_ERR_NULL` if `h` or `cmd` is
/// null, or `TINYHLDS_ERR_INTERNAL` on a panic.
///
/// # Safety
/// `h` must be null or a live handle from `tinyhlds_start`. `cmd` must be null or a
/// NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn tinyhlds_command(h: *mut TinyHlds, cmd: *const c_char) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        if h.is_null() || cmd.is_null() {
            return TINYHLDS_ERR_NULL;
        }
        // SAFETY: `h` is a live handle (see the contract above).
        let handle = unsafe { &*h };
        // SAFETY: `cmd` is a NUL-terminated string (see the contract above).
        let text = unsafe { CStr::from_ptr(cmd) }.to_str();
        let Ok(text) = text else {
            return TINYHLDS_NOT_SUPPORTED;
        };
        if text.trim() == "quit" {
            handle.running.request_stop();
            return TINYHLDS_OK;
        }
        match handle.running.send_console(text) {
            Ok(()) => TINYHLDS_OK,
            Err(_) => TINYHLDS_ERR_STOPPED,
        }
    }))
    .unwrap_or(TINYHLDS_ERR_INTERNAL)
}

/// Stops the server, waits for its threads, and frees the handle. Null is a no-op.
///
/// # Safety
/// `h` must be null or a live handle from `tinyhlds_start`, and not used after this call.
#[no_mangle]
pub unsafe extern "C" fn tinyhlds_stop(h: *mut TinyHlds) {
    if h.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `h` came from Box::into_raw in tinyhlds_start and is freed only here.
        let TinyHlds { running, cb } = *unsafe { Box::from_raw(h) };
        if let Err(msg) = running.stop() {
            report(cb, Level::Error, &msg);
        }
    }));
}

/// The version of this library, as a static NUL-terminated string. Do not free it.
#[no_mangle]
pub extern "C" fn tinyhlds_version() -> *const c_char {
    // lossy: the version of the program
    const VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();
    VERSION.as_ptr().cast()
}
