//! The C ABI called from Rust: null and garbage arguments give errors, not crashes, and
//! the log callback sees the errors.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tinyhlds_ffi::{
    tinyhlds_command, tinyhlds_start, tinyhlds_stop, tinyhlds_version, TinyHlds, TINYHLDS_ERR_NULL,
    TINYHLDS_ERR_STOPPED, TINYHLDS_LOG_ERROR, TINYHLDS_LOG_INFO, TINYHLDS_NOT_SUPPORTED,
    TINYHLDS_OK,
};

type Seen = Mutex<Vec<(i32, String)>>;

/// The callback's user pointer is a `&'static Seen`, so a message that arrives late from a
/// server thread still has somewhere to go.
extern "C" fn record(level: i32, msg: *const c_char, user: *mut c_void) {
    // SAFETY: `user` is the `&'static Seen` that start_with passes in.
    let seen = unsafe { &*(user as *const Seen) };
    let text = unsafe { CStr::from_ptr(msg) }
        .to_string_lossy()
        .into_owned();
    seen.lock().unwrap().push((level, text));
}

/// Starts with `json` and returns the handle (null on error) and the messages so far.
fn start_with(json: *const c_char) -> (*mut TinyHlds, Vec<(i32, String)>) {
    let seen: &'static Seen = Box::leak(Box::new(Mutex::new(Vec::new())));
    let user = seen as *const Seen as *mut c_void;
    let h = unsafe { tinyhlds_start(json, Some(record), user) };
    let msgs = seen.lock().unwrap().clone();
    (h, msgs)
}

#[test]
fn version_is_a_static_nul_terminated_string() {
    let v = unsafe { CStr::from_ptr(tinyhlds_version()) };
    assert_eq!(v.to_str().unwrap(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_null_config_is_an_error_and_is_logged() {
    let (h, msgs) = start_with(ptr::null());
    assert!(h.is_null());
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].0, TINYHLDS_LOG_ERROR);
    assert!(msgs[0].1.contains("null"), "{msgs:?}");
}

#[test]
fn garbage_configs_are_errors_and_are_logged() {
    let cases: [&[u8]; 5] = [
        b"not json\0",
        b"{\"game\": \"/nowhere\", \"map\": \"de_dust2\"\0",
        b"[1,2,3]\0",
        b"{\"game\": \"/nowhere\", \"map\": \"de_dust2\", \"port\": \"x\"}\0",
        b"\xff\xfe{\0",
    ];
    for bytes in cases {
        let (h, msgs) = start_with(bytes.as_ptr().cast());
        assert!(h.is_null(), "started from {bytes:?}");
        assert!(
            msgs.iter().any(|(l, _)| *l == TINYHLDS_LOG_ERROR),
            "no error logged for {bytes:?}: {msgs:?}"
        );
    }
}

#[test]
fn a_missing_game_folder_is_an_error_and_unknown_keys_are_logged() {
    let json =
        CString::new(r#"{"game": "/nowhere/cstrike", "map": "de_dust2", "extra": 1}"#).unwrap();
    let (h, msgs) = start_with(json.as_ptr());
    assert!(h.is_null());
    assert!(
        msgs.contains(&(
            TINYHLDS_LOG_INFO,
            "tinyhlds: config key extra ignored".to_string()
        )),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|(l, _)| *l == TINYHLDS_LOG_ERROR),
        "{msgs:?}"
    );
}

#[test]
fn null_handles_and_commands_are_errors() {
    let quit = CString::new("quit").unwrap();
    assert_eq!(
        unsafe { tinyhlds_command(ptr::null_mut(), ptr::null()) },
        TINYHLDS_ERR_NULL
    );
    assert_eq!(
        unsafe { tinyhlds_command(ptr::null_mut(), quit.as_ptr()) },
        TINYHLDS_ERR_NULL
    );
    // Stopping null does nothing.
    unsafe { tinyhlds_stop(ptr::null_mut()) };
}

/// Starts de_dust2 on a free port from `TINYHLDS_DE_DUST2`, or None when it is not set.
/// Returns the handle and the callback's record, which keeps filling while it runs.
fn start_dust2() -> Option<(*mut TinyHlds, &'static Seen)> {
    let Some(game) = std::env::var_os("TINYHLDS_DE_DUST2")
        .map(std::path::PathBuf::from)
        .and_then(|bsp| bsp.parent()?.parent().map(|g| g.to_path_buf()))
    else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return None;
    };
    let json = CString::new(format!(
        r#"{{"game": "{}", "map": "de_dust2", "port": 0}}"#,
        game.display()
    ))
    .unwrap();
    let seen: &'static Seen = Box::leak(Box::new(Mutex::new(Vec::new())));
    let user = seen as *const Seen as *mut c_void;
    let h = unsafe { tinyhlds_start(json.as_ptr(), Some(record), user) };
    assert!(!h.is_null(), "{:?}", seen.lock().unwrap());
    Some((h, seen))
}

/// Waits up to five seconds for `pred` to hold.
fn wait_for(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !pred() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn console_commands_reach_the_server_and_quit_stops_it() {
    let Some((h, seen)) = start_dust2() else {
        return;
    };
    let logged = |line: &str| {
        seen.lock()
            .unwrap()
            .iter()
            .any(|(l, m)| *l == TINYHLDS_LOG_INFO && m == line)
    };
    let set = CString::new("sv_gravity 432\n").unwrap();
    let get = CString::new("sv_gravity").unwrap();
    let garbage: &[u8] = b"\xff\xfe\0";
    let padded_quit = CString::new("  quit \n").unwrap();
    let after = CString::new("echo after").unwrap();
    unsafe {
        // A cvar set through the console is seen by the next query of it.
        assert_eq!(tinyhlds_command(h, set.as_ptr()), TINYHLDS_OK);
        assert_eq!(tinyhlds_command(h, get.as_ptr()), TINYHLDS_OK);
        wait_for("the sv_gravity reply", || {
            logged("\"sv_gravity\" is \"432\"")
        });
        assert_eq!(
            tinyhlds_command(h, garbage.as_ptr().cast()),
            TINYHLDS_NOT_SUPPORTED
        );
        // quit stops the server; once it has ended, commands say so.
        assert_eq!(tinyhlds_command(h, padded_quit.as_ptr()), TINYHLDS_OK);
        wait_for("the server to end", || {
            tinyhlds_command(h, after.as_ptr()) == TINYHLDS_ERR_STOPPED
        });
        tinyhlds_stop(h);
    }
}
