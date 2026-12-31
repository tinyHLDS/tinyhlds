//! Dynamic plugins over the C ABI.
//!
//! A `DynPlugin` opens a shared library with `dlopen`, checks its ABI, and runs
//! its `load` through the same `Registrar` a native plugin uses. Its hooks and
//! commands therefore get the host's budgets, stats, pause and unload unchanged.
//! Linux and Android only.
//!
//! A C plugin runs inside the server's process, so a crash in it takes the
//! server down. The host side never lets a Rust panic cross into C: every host
//! function runs under `guard`.
//!
//! Lifetimes: the library is closed when the `DynPlugin` drops. The host drops a
//! plugin only after `unload` has removed its handlers, so no C code runs from a
//! closed library.

use gs_hooks::actions::{Action, CvarChange};
use gs_proto::text::Text as _;
use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::{c_void, CStr, CString};
use std::mem::{size_of, transmute};
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use gs_engine::log::{Level, Sink};
use gs_hooks::actions::{Reply, Value, MAX_TEXT};
use gs_hooks::game_dll::{
    blocked, client_command, client_disconnect, client_kill, client_put_in_server, key_value,
    player_post_think, player_pre_think, server_activate, server_deactivate, spawn, start_frame,
    think, touch,
};
use gs_hooks::gamedata;
use gs_hooks::surface::{EngineApi, MsgDest};
use gs_hooks::{Status, PRIORITY_DEFAULT};
use tinyhlds_plugin_api as abi;
use tinyhlds_plugin_api::{
    ThArg, ThBuf, ThEng, ThPlugin, ThRegistrar, ThReply, ThStatus, ThStr, ThValue,
};

use crate::actions::Actions;
use crate::plugin::{Plugin, PluginInfo};
use crate::registrar::Registrar;

/// The C function types of the hook handlers, one per argument shape. Every one
/// takes the user pointer and the engine handle first, and the previous value last.
type FnUnit = unsafe extern "C" fn(*mut c_void, *mut ThEng, ThValue) -> ThStatus;
type FnEnt = unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, ThValue) -> ThStatus;
type FnPair = unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, u16, ThValue) -> ThStatus;
type FnKeyValue =
    unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, ThStr, ThStr, ThValue) -> ThStatus;
type FnActivate = unsafe extern "C" fn(*mut c_void, *mut ThEng, u8, ThValue) -> ThStatus;
type FnEntStr = unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, ThStr, ThValue) -> ThStatus;
type FnCommand = unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, ThStr) -> ThStatus;

/// The SayText id the host's `say` uses. It is set at each map start, as gs-script does.
static SAY_TEXT: AtomicU8 = AtomicU8::new(0);

/// Where the host's `log` writes. Set at each load, so it is the sink of the host.
static LOG: Mutex<Option<Sink>> = Mutex::new(None);

/// The table the C plugins call. It is static, so it outlives every plugin.
static HOST: abi::ThHost = abi::ThHost {
    size: size_of::<abi::ThHost>() as u32,
    abi: abi::TH_ABI_VERSION,
    log: h_log,
    time: h_time,
    max_clients: h_max_clients,
    classname: h_classname,
    origin: h_origin,
    say: h_say,
    hook: h_hook,
    command: h_command,
    action: h_action,
    timer_start: h_timer_start,
    timer_cancel: h_timer_cancel,
    on_menu: h_on_menu,
    cvar_listener_add: h_cvar_listener_add,
    cvar_listener_remove: h_cvar_listener_remove,
    data_find: h_data_find,
    data_get: h_data_get,
    data_set: h_data_set,
    rules_find: h_rules_find,
    rules_get: h_rules_get,
    rules_set: h_rules_set,
};

/// The C handler of a menu pick.
type FnMenu = unsafe extern "C" fn(*mut c_void, *mut ThEng, u16, u8);

/// The C handler of a timer.
type FnTimer = unsafe extern "C" fn(*mut c_void, *mut ThEng);

/// The C handler of a cvar change.
type FnCvar = unsafe extern "C" fn(*mut c_void, *mut ThEng, ThStr, ThStr, ThStr);

/// The longest action name `h_action` reads.
const MAX_NAME: usize = 64;

/// `len` bytes of text at `s`, copied.
///
/// SAFETY: `s.ptr` is null or points to `s.len` readable bytes.
unsafe fn copy_text(s: ThStr, max: usize, what: &str) -> Result<String, String> {
    if s.len > max {
        return Err(format!("{what}: at most {max} bytes are expected"));
    }
    if s.ptr.is_null() && s.len > 0 {
        return Err(format!("{what}: a null pointer with a length"));
    }
    Ok(gs_proto::text::decode(bytes(s)).into_owned())
}

/// Whether `p` is null or aligned for its type.
fn aligned<T>(p: *const T) -> bool {
    p.is_null() || (p as usize).is_multiple_of(std::mem::align_of::<T>())
}

/// Whether `buf` may be written with [`put_text`].
///
/// SAFETY: `buf` is null or points to a ThBuf.
unsafe fn buf_is_usable(buf: *const ThBuf) -> bool {
    aligned(buf) && (buf.is_null() || !(*buf).ptr.is_null() || (*buf).cap == 0)
}

/// Copies `text` to the buffer, cut at its capacity, and records its length.
///
/// SAFETY: `buf` passed [`buf_is_usable`], and `buf.ptr` has `buf.cap` writable bytes.
unsafe fn put_text(buf: *mut ThBuf, text: &str) {
    let Some(buf) = buf.as_mut() else {
        return;
    };
    let text = text.raw();
    let n = text.len().min(buf.cap);
    if n > 0 {
        std::ptr::copy(text.as_ptr(), buf.ptr, n);
    }
    buf.len = text.len();
}

/// The argument list of `h_action`, copied out of the plugin's memory.
///
/// SAFETY: `args` is null or points to `argc` ThArg whose texts are readable.
unsafe fn values(args: *const ThArg, argc: usize) -> Result<Vec<Value>, String> {
    if argc > abi::TH_MAX_ARGS {
        return Err(format!(
            "at most {} arguments are expected",
            abi::TH_MAX_ARGS
        ));
    }
    if argc == 0 {
        return Ok(Vec::new());
    }
    if args.is_null() || !aligned(args) {
        return Err("args: not a usable pointer".to_string());
    }
    std::slice::from_raw_parts(args, argc)
        .iter()
        .map(|a| match a.kind {
            abi::TH_ARG_INT => Ok(Value::Int(a.i)),
            abi::TH_ARG_NUM => Ok(Value::Num(a.num)),
            abi::TH_ARG_VEC3 => Ok(Value::Vec3(a.vec)),
            abi::TH_ARG_TEXT => copy_text(a.text, MAX_TEXT, "text").map(Value::Text),
            other => Err(format!("there is no argument kind {other}")),
        })
        .collect()
}

unsafe extern "C" fn h_action(
    eng: *mut ThEng,
    name: ThStr,
    args: *const ThArg,
    argc: usize,
    reply: *mut ThReply,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // Every output is checked first: an action that ran must be able to answer.
        // SAFETY: the plugin passes null or its own ThBuf and ThReply.
        let usable = unsafe {
            buf_is_usable(error)
                && aligned(reply)
                && (reply.is_null() || buf_is_usable(std::ptr::addr_of!((*reply).text)))
        };
        if !usable {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: `reply` passed the check above; `error` too, for each put_text.
        let fail = |code: i32, why: &str| unsafe {
            put_text(error, why);
            code
        };
        if let Some(reply) = unsafe { reply.as_mut() } {
            (reply.kind, reply.i, reply.text.len) = (abi::TH_REPLY_NONE, 0, 0);
        }
        // SAFETY: the handle is valid inside the callback that got it.
        let Some(eng) = (unsafe { eng_of(eng) }) else {
            return fail(abi::TH_ERR_ARG, "eng: a null pointer");
        };
        // SAFETY: the plugin's name and arguments are readable for this call.
        let read =
            unsafe { copy_text(name, MAX_NAME, "name").and_then(|n| Ok((n, values(args, argc)?))) };
        let (name, args) = match read {
            Ok(read) => read,
            Err(why) => return fail(abi::TH_ERR_ARG, &why),
        };
        let Some(actions) = Actions::current() else {
            return fail(abi::TH_ERR, "no plugin runs on this thread");
        };
        let answer = match actions.run_named(eng, &name, args) {
            Ok(answer) => answer,
            Err(why) => return fail(abi::TH_ERR, &why),
        };
        // SAFETY: `reply` and its buffer passed the check above.
        unsafe {
            put_text(error, "");
            if let Some(reply) = reply.as_mut() {
                match answer {
                    Reply::None => {}
                    Reply::Int(i) => (reply.kind, reply.i) = (abi::TH_REPLY_INT, i),
                    Reply::Text(text) => {
                        reply.kind = abi::TH_REPLY_TEXT;
                        put_text(&mut reply.text, &text);
                    }
                }
            }
        }
        abi::TH_OK
    })
}

unsafe extern "C" fn h_timer_start(
    delay: f32,
    repeat: u8,
    f: *const c_void,
    user: *mut c_void,
    id: *mut u32,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        if !unsafe { buf_is_usable(error) } || !aligned(id) || id.is_null() || f.is_null() {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: `id` is non-null and aligned.
        unsafe { *id = 0 };
        let Some(actions) = Actions::current() else {
            // SAFETY: `error` passed the check above.
            unsafe { put_text(error, "no plugin runs on this thread") };
            return abi::TH_ERR;
        };
        // SAFETY: the plugin gave `f` as a ThHandler_timer.
        let f: FnTimer = unsafe { transmute(f) };
        let user = user as usize;
        let run = Box::new(move |eng: &mut dyn EngineApi, _: &Actions| {
            // SAFETY: the host drops the timers of a plugin before it closes its library,
            // and the handle is valid for this call.
            with_eng(eng, |e| unsafe { f(user as *mut c_void, e) });
        });
        match actions.timer(delay, repeat != 0, run) {
            Ok(new) => {
                // SAFETY: `id` and `error` passed the checks above.
                unsafe {
                    *id = new;
                    put_text(error, "");
                }
                abi::TH_OK
            }
            Err(why) => {
                // SAFETY: `error` passed the check above.
                unsafe { put_text(error, &why) };
                abi::TH_ERR
            }
        }
    })
}

unsafe extern "C" fn h_timer_cancel(id: u32) -> i32 {
    guard(abi::TH_ERR, || {
        if Actions::current().is_some_and(|a| a.cancel_timer(id)) {
            abi::TH_OK
        } else {
            abi::TH_ERR
        }
    })
}

unsafe extern "C" fn h_cvar_listener_add(
    name: ThStr,
    f: *const c_void,
    user: *mut c_void,
    id: *mut u32,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        if !unsafe { buf_is_usable(error) } || !aligned(id) || id.is_null() || f.is_null() {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: `id` is non-null and aligned.
        unsafe { *id = 0 };
        // SAFETY: the plugin gives null or `len` readable bytes.
        let name = match unsafe { copy_text(name, MAX_NAME, "name") } {
            Ok(name) => name,
            Err(why) => {
                // SAFETY: `error` passed the check above.
                unsafe { put_text(error, &why) };
                return abi::TH_ERR_ARG;
            }
        };
        let Some(actions) = Actions::current() else {
            // SAFETY: `error` passed the check above.
            unsafe { put_text(error, "no plugin runs on this thread") };
            return abi::TH_ERR;
        };
        // SAFETY: the plugin gave `f` as a ThHandler_cvar.
        let f: FnCvar = unsafe { transmute(f) };
        let user = user as usize;
        let run = Box::new(
            move |eng: &mut dyn EngineApi, _: &Actions, change: &CvarChange| {
                let (name, old, new) = (lend(&change.name), lend(&change.old), lend(&change.new));
                // SAFETY: the host drops the listeners of a plugin before it closes its
                // library; the handle and the texts are valid for this call.
                with_eng(eng, |e| unsafe {
                    f(user as *mut c_void, e, name.th(), old.th(), new.th())
                });
            },
        );
        match actions.add_cvar_listener(&name, run) {
            Ok(new) => {
                // SAFETY: `id` and `error` passed the checks above.
                unsafe {
                    *id = new;
                    put_text(error, "");
                }
                abi::TH_OK
            }
            Err(why) => {
                // SAFETY: `error` passed the check above.
                unsafe { put_text(error, &why) };
                abi::TH_ERR
            }
        }
    })
}

unsafe extern "C" fn h_cvar_listener_remove(id: u32) -> i32 {
    guard(abi::TH_ERR, || {
        if Actions::current().is_some_and(|a| a.remove_cvar_listener(id)) {
            abi::TH_OK
        } else {
            abi::TH_ERR
        }
    })
}

unsafe extern "C" fn h_data_find(name: ThStr) -> i32 {
    guard(abi::TH_ERR_ARG, || {
        // SAFETY: the plugin's name is readable for this call.
        match unsafe { copy_text(name, MAX_NAME, "name") } {
            Ok(name) => gamedata::find(&name).map_or(abi::TH_ERR_ARG, |id| id as i32),
            Err(_) => abi::TH_ERR_ARG,
        }
    })
}

unsafe extern "C" fn h_data_get(
    eng: *mut ThEng,
    ent: u16,
    field: u32,
    out: *mut ThArg,
    text: *mut ThBuf,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        let usable = unsafe { buf_is_usable(error) && buf_is_usable(text) };
        if !usable || out.is_null() || !aligned(out) {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: the handle is valid inside the callback that got it.
        let Some(eng) = (unsafe { eng_of(eng) }) else {
            return abi::TH_ERR_ARG;
        };
        let value = match gamedata::get(eng, ent, field as usize) {
            Ok(value) => value,
            Err(why) => {
                // SAFETY: `error` passed the check above.
                unsafe { put_text(error, &why) };
                return abi::TH_ERR;
            }
        };
        let mut arg = ThArg {
            kind: abi::TH_ARG_INT,
            i: 0,
            num: 0.0,
            vec: [0.0; 3],
            text: th_of(b""),
        };
        match value {
            Value::Int(i) => arg.i = i,
            Value::Num(n) => (arg.kind, arg.num) = (abi::TH_ARG_NUM, n),
            Value::Vec3(v) => (arg.kind, arg.vec) = (abi::TH_ARG_VEC3, v),
            Value::Text(t) => {
                arg.kind = abi::TH_ARG_TEXT;
                // SAFETY: `text` passed the check above.
                unsafe {
                    put_text(text, &t);
                    if let Some(buf) = text.as_ref() {
                        arg.text = ThStr {
                            ptr: buf.ptr,
                            len: buf.len.min(buf.cap),
                        };
                    }
                }
            }
        }
        // SAFETY: `out` and `error` passed the checks above.
        unsafe {
            *out = arg;
            put_text(error, "");
        }
        abi::TH_OK
    })
}

unsafe extern "C" fn h_data_set(
    eng: *mut ThEng,
    ent: u16,
    field: u32,
    value: *const ThArg,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        if !unsafe { buf_is_usable(error) } || value.is_null() || !aligned(value) {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: the handle is valid inside the callback that got it, and `value` is
        // one readable ThArg.
        let (eng, value) = unsafe { (eng_of(eng), values(value, 1)) };
        let (Some(eng), Ok(Some(value))) = (eng, value.map(|mut v| v.pop())) else {
            return abi::TH_ERR_ARG;
        };
        let set =
            gamedata::set(eng, ent, field as usize, value).and_then(|write| queue(eng, write));
        // SAFETY: `error` passed the check above.
        unsafe { put_text(error, set.as_ref().err().map_or("", String::as_str)) };
        set.map_or(abi::TH_ERR, |()| abi::TH_OK)
    })
}

/// Queues the write of the game's data.
fn queue(eng: &mut dyn EngineApi, write: Option<Action>) -> Result<(), String> {
    let Some(write) = write else {
        return Ok(());
    };
    let actions = Actions::current().ok_or("works only inside a hook or callback")?;
    actions.run(eng, write).map(drop)
}

unsafe extern "C" fn h_rules_find(name: ThStr) -> i32 {
    guard(abi::TH_ERR_ARG, || {
        // SAFETY: the plugin's name is readable for this call.
        match unsafe { copy_text(name, MAX_NAME, "name") } {
            Ok(name) => gamedata::find_rule(&name).map_or(abi::TH_ERR_ARG, |id| id as i32),
            Err(_) => abi::TH_ERR_ARG,
        }
    })
}

unsafe extern "C" fn h_rules_get(
    eng: *mut ThEng,
    value: u32,
    out: *mut ThArg,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        if !unsafe { buf_is_usable(error) } || out.is_null() || !aligned(out) {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: the handle is valid inside the callback that got it.
        let Some(eng) = (unsafe { eng_of(eng) }) else {
            return abi::TH_ERR_ARG;
        };
        let got = gamedata::rules_get(eng, value as usize);
        // SAFETY: `error` passed the check above.
        unsafe { put_text(error, got.as_ref().err().map_or("", String::as_str)) };
        let Ok(got) = got else {
            return abi::TH_ERR;
        };
        let mut arg = ThArg {
            kind: abi::TH_ARG_INT,
            i: 0,
            num: 0.0,
            vec: [0.0; 3],
            text: th_of(b""),
        };
        match got {
            Value::Int(i) => arg.i = i,
            Value::Num(n) => (arg.kind, arg.num) = (abi::TH_ARG_NUM, n),
            // No rules value is of another type.
            Value::Vec3(_) | Value::Text(_) => {
                // SAFETY: `error` passed the check above.
                unsafe { put_text(error, "rules_get: the value is no number") };
                return abi::TH_ERR;
            }
        }
        // SAFETY: `out` passed the check above.
        unsafe { *out = arg };
        abi::TH_OK
    })
}

unsafe extern "C" fn h_rules_set(
    eng: *mut ThEng,
    id: u32,
    value: *const ThArg,
    error: *mut ThBuf,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the plugin passes null or its own ThBuf.
        if !unsafe { buf_is_usable(error) } || value.is_null() || !aligned(value) {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: the handle is valid inside the callback that got it, and `value` is
        // one readable ThArg.
        let (eng, value) = unsafe { (eng_of(eng), values(value, 1)) };
        let (Some(eng), Ok(Some(value))) = (eng, value.map(|mut v| v.pop())) else {
            return abi::TH_ERR_ARG;
        };
        let set =
            gamedata::rules_set(eng, id as usize, value).and_then(|write| queue(eng, Some(write)));
        // SAFETY: `error` passed the check above.
        unsafe { put_text(error, set.as_ref().err().map_or("", String::as_str)) };
        set.map_or(abi::TH_ERR, |()| abi::TH_OK)
    })
}

/// A native plugin that is a shared library built against `tinyhlds_plugin.h`.
pub struct DynPlugin {
    path: PathBuf,
    handle: *mut c_void,
    plugin: ThPlugin,
    info: PluginInfo,
    /// True once the plugin's `load` returned `TH_OK`. Only then `unload` runs.
    loaded: bool,
}

// SAFETY: the handle and the function pointers are used only by the host's sim
// thread, which owns every plugin. The library is closed on drop, on that thread.
unsafe impl Send for DynPlugin {}

impl DynPlugin {
    /// Opens the plugin at `path` and checks its ABI. Nothing is registered: the
    /// host runs the plugin's `load` when it loads the plugin.
    pub fn open(path: impl AsRef<Path>) -> Result<DynPlugin, String> {
        let path = path.as_ref().to_path_buf();
        let shown = path.display().to_string();
        // lossy: an OsStr, all kept
        let cpath = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| format!("{shown}: the path has a NUL byte"))?;
        // SAFETY: `cpath` is a valid C string. The handle is closed on every error path below.
        let handle = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Err(format!(
                "{shown}: not a loadable shared library: {}",
                dl_error()
            ));
        }
        // SAFETY: `handle` is a live library handle.
        let sym = unsafe { libc::dlsym(handle, c"th_plugin_entry".as_ptr()) };
        if sym.is_null() {
            close(handle);
            return Err(format!(
                "{shown}: no th_plugin_entry symbol: not a tinyhlds plugin"
            ));
        }
        // SAFETY: the symbol is the entry function, of the type the header gives it.
        let entry: abi::ThEntryFn = unsafe { transmute::<*mut c_void, abi::ThEntryFn>(sym) };
        // SAFETY: ThPlugin is plain data; zero means no function and empty strings.
        let mut out: ThPlugin = unsafe { std::mem::zeroed() };
        out.size = size_of::<ThPlugin>() as u32;
        // SAFETY: the host table is static, and `out` is a valid ThPlugin.
        let rc = unsafe { entry(abi::TH_ABI_VERSION, &HOST, &mut out) };
        if rc == abi::TH_ERR_ABI || out.abi != abi::TH_ABI_VERSION {
            close(handle);
            return Err(format!(
                "{shown}: plugin ABI {} does not match this server's ABI {}; \
                 rebuild the plugin against this server's include/tinyhlds_plugin.h",
                out.abi,
                abi::TH_ABI_VERSION
            ));
        }
        if rc != abi::TH_OK {
            close(handle);
            return Err(format!("{shown}: th_plugin_entry returned {rc}"));
        }
        if (out.size as usize) < size_of::<ThPlugin>() {
            close(handle);
            return Err(format!(
                "{shown}: ThPlugin is {} bytes, this server needs {}; rebuild the plugin",
                out.size,
                size_of::<ThPlugin>()
            ));
        }
        let info = PluginInfo {
            name: leak(out.name),
            version: leak(out.version),
            author: leak(out.author),
        };
        Ok(DynPlugin {
            path,
            handle,
            plugin: out,
            info,
            loaded: false,
        })
    }

    /// The file this plugin was opened from.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for DynPlugin {
    fn drop(&mut self) {
        close(self.handle);
    }
}

/// Closes a library handle. A null handle is a no-op.
fn close(handle: *mut c_void) {
    if !handle.is_null() {
        // SAFETY: the handle came from dlopen and is closed once.
        unsafe { libc::dlclose(handle) };
    }
}

/// The last `dlerror` text, or a placeholder when there is none.
fn dl_error() -> String {
    // SAFETY: dlerror returns a static C string or null.
    let p = unsafe { libc::dlerror() };
    if p.is_null() {
        return "unknown error".to_string();
    }
    // SAFETY: a non-null dlerror result is a NUL-terminated string.
    gs_proto::text::decode(unsafe { CStr::from_ptr(p) }.to_bytes()).into_owned()
}

/// The bytes of a ThStr. A null pointer with length zero is the empty string.
///
/// SAFETY: a non-empty ThStr points to `len` readable bytes that stay valid for `'a`.
unsafe fn bytes<'a>(s: ThStr) -> &'a [u8] {
    if s.len == 0 || s.ptr.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(s.ptr, s.len)
    }
}

/// A plugin's static string, copied into a leaked `&'static str` once per open.
fn leak(s: ThStr) -> &'static str {
    // SAFETY: the plugin's strings are static, so they stay valid while the library is open.
    let text = gs_proto::text::decode(unsafe { bytes(s) }).into_owned();
    Box::leak(text.into_boxed_str())
}

/// The bytes of a host string, lent to a plugin.
struct Lent<'a>(Cow<'a, [u8]>);

impl Lent<'_> {
    /// Valid only while `self` is.
    fn th(&self) -> ThStr {
        th_of(&self.0)
    }
}

fn lend(s: &str) -> Lent<'_> {
    Lent(s.raw())
}

fn th_of(bytes: &[u8]) -> ThStr {
    ThStr {
        ptr: bytes.as_ptr(),
        len: bytes.len(),
    }
}

/// Runs `f` with an engine handle for `eng`. The handle is valid only inside `f`.
fn with_eng<R>(eng: &mut dyn EngineApi, f: impl FnOnce(*mut ThEng) -> R) -> R {
    let mut cell: &mut dyn EngineApi = eng;
    f(&mut cell as *mut &mut dyn EngineApi as *mut ThEng)
}

/// The engine behind a handle the host passed to a C callback.
///
/// SAFETY: `p` is null or a handle from `with_eng` whose call is still running.
unsafe fn eng_of<'a>(p: *mut ThEng) -> Option<&'a mut dyn EngineApi> {
    if p.is_null() {
        None
    } else {
        Some(&mut **(p as *mut &mut dyn EngineApi))
    }
}

/// What the C registration functions call. `Registrar<G>` implements it, so the
/// table, which is not generic, can reach the game type's registrar.
trait LoadSink {
    fn c_hook(&mut self, id: u32, post: bool, f: *const c_void, user: *mut c_void) -> i32;
    fn c_command(&mut self, name: &str, f: *const c_void, user: *mut c_void) -> i32;
    fn c_menu(&mut self, f: *const c_void, user: *mut c_void) -> i32;
}

/// A C status as a Rust status, with the value read by `from`.
fn status<R>(s: ThStatus, from: impl FnOnce(ThValue) -> R) -> Status<R> {
    match s.kind {
        abi::TH_HANDLED => Status::Handled,
        abi::TH_OVERRIDE => Status::Override(from(s.value)),
        abi::TH_SUPERCEDE => Status::Supercede(from(s.value)),
        _ => Status::Ignored,
    }
}

fn zero() -> ThValue {
    ThValue { b: 0, u: 0 }
}

fn unit_of(_: ThValue) {}

fn bool_of(v: ThValue) -> bool {
    v.b != 0
}

impl<G: 'static> LoadSink for Registrar<'_, G> {
    fn c_hook(&mut self, id: u32, post: bool, f: *const c_void, user: *mut c_void) -> i32 {
        if f.is_null() {
            return abi::TH_ERR_ARG;
        }
        let user = user as usize;
        // SAFETY: each arm transmutes `f` to the handler type the header gives that
        // hook id; the plugin registered it for that id.
        unsafe {
            match id {
                abi::HOOK_THINK => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_think(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &think::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_think(PRIORITY_DEFAULT, move |_g, eng, a: &mut think::Args| {
                            status(
                                with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                unit_of,
                            )
                        });
                    }
                }
                abi::HOOK_START_FRAME => {
                    let f: FnUnit = transmute(f);
                    if post {
                        self.post_start_frame(
                            PRIORITY_DEFAULT,
                            move |_g, eng, _a: &start_frame::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_start_frame(
                            PRIORITY_DEFAULT,
                            move |_g, eng, _a: &mut start_frame::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_TOUCH => {
                    let f: FnPair = transmute(f);
                    if post {
                        self.post_touch(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &touch::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.touched, a.other, zero())
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_touch(PRIORITY_DEFAULT, move |_g, eng, a: &mut touch::Args| {
                            status(
                                with_eng(eng, |e| {
                                    f(user as *mut c_void, e, a.touched, a.other, zero())
                                }),
                                unit_of,
                            )
                        });
                    }
                }
                abi::HOOK_BLOCKED => {
                    let f: FnPair = transmute(f);
                    if post {
                        self.post_blocked(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &blocked::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.pusher, a.other, zero())
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_blocked(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut blocked::Args| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.pusher, a.other, zero())
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_KEY_VALUE => {
                    let f: FnKeyValue = transmute(f);
                    if post {
                        self.post_key_value(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &key_value::Args<'_>, _r: &()| {
                                status(
                                    with_eng(eng, |e| {
                                        f(
                                            user as *mut c_void,
                                            e,
                                            a.ent,
                                            lend(a.key).th(),
                                            lend(a.value).th(),
                                            zero(),
                                        )
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_key_value(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut key_value::Args<'_>| {
                                status(
                                    with_eng(eng, |e| {
                                        f(
                                            user as *mut c_void,
                                            e,
                                            a.ent,
                                            lend(a.key).th(),
                                            lend(a.value).th(),
                                            zero(),
                                        )
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_SPAWN => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_spawn(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &spawn::Args, _r: &bool| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    bool_of,
                                )
                            },
                        );
                    } else {
                        self.pre_spawn(PRIORITY_DEFAULT, move |_g, eng, a: &mut spawn::Args| {
                            status(
                                with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                bool_of,
                            )
                        });
                    }
                }
                abi::HOOK_SERVER_ACTIVATE => {
                    let f: FnActivate = transmute(f);
                    if post {
                        self.post_server_activate(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &server_activate::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.max_clients, zero())
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_server_activate(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut server_activate::Args| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.max_clients, zero())
                                    }),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_CLIENT_COMMAND => {
                    let f: FnEntStr = transmute(f);
                    if post {
                        self.post_client_command(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &client_command::Args<'_>, _r: &bool| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.ent, lend(a.cmd).th(), zero())
                                    }),
                                    bool_of,
                                )
                            },
                        );
                    } else {
                        self.pre_client_command(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut client_command::Args<'_>| {
                                status(
                                    with_eng(eng, |e| {
                                        f(user as *mut c_void, e, a.ent, lend(a.cmd).th(), zero())
                                    }),
                                    bool_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_CLIENT_PUT_IN_SERVER => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_client_put_in_server(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &client_put_in_server::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_client_put_in_server(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut client_put_in_server::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_CLIENT_DISCONNECT => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_client_disconnect(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &client_disconnect::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_client_disconnect(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut client_disconnect::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_SERVER_DEACTIVATE => {
                    let f: FnUnit = transmute(f);
                    if post {
                        self.post_server_deactivate(
                            PRIORITY_DEFAULT,
                            move |_g, eng, _a: &server_deactivate::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_server_deactivate(
                            PRIORITY_DEFAULT,
                            move |_g, eng, _a: &mut server_deactivate::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_PLAYER_PRE_THINK => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_player_pre_think(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &player_pre_think::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_player_pre_think(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut player_pre_think::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_PLAYER_POST_THINK => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_player_post_think(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &player_post_think::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_player_post_think(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut player_post_think::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                abi::HOOK_CLIENT_KILL => {
                    let f: FnEnt = transmute(f);
                    if post {
                        self.post_client_kill(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &client_kill::Args, _r: &()| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    } else {
                        self.pre_client_kill(
                            PRIORITY_DEFAULT,
                            move |_g, eng, a: &mut client_kill::Args| {
                                status(
                                    with_eng(eng, |e| f(user as *mut c_void, e, a.ent, zero())),
                                    unit_of,
                                )
                            },
                        );
                    }
                }
                _ => return abi::TH_ERR_ARG,
            }
        }
        abi::TH_OK
    }

    fn c_command(&mut self, name: &str, f: *const c_void, user: *mut c_void) -> i32 {
        if f.is_null() {
            return abi::TH_ERR_ARG;
        }
        let user = user as usize;
        // SAFETY: the plugin registered `f` as a ThHandler_command.
        let f: FnCommand = unsafe { transmute(f) };
        self.client_command(name, move |eng, ent, args| {
            // SAFETY: the C handler gets the ThStr for this call only.
            status(
                with_eng(eng, |e| unsafe {
                    f(user as *mut c_void, e, ent, lend(args).th())
                }),
                bool_of,
            )
        });
        abi::TH_OK
    }

    fn c_menu(&mut self, f: *const c_void, user: *mut c_void) -> i32 {
        if f.is_null() {
            return abi::TH_ERR_ARG;
        }
        let user = user as usize;
        // SAFETY: the plugin registered `f` as a ThHandler_menu.
        let f: FnMenu = unsafe { transmute(f) };
        self.on_menu_select(move |eng, ent, key| {
            // SAFETY: the engine handle is valid for this call.
            with_eng(eng, |e| unsafe { f(user as *mut c_void, e, ent, key) });
        });
        abi::TH_OK
    }
}

impl<G: 'static> Plugin<G> for DynPlugin {
    fn info(&self) -> PluginInfo {
        self.info
    }

    fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String> {
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(reg.log());
        let Some(load) = self.plugin.load else {
            return Ok(());
        };
        let mut cell: &mut dyn LoadSink = reg;
        // SAFETY: `cell` lives for the call, and the C side reaches the registrar
        // only through the host table's `hook` and `command`, during this call.
        let rc = unsafe {
            load(
                self.plugin.user,
                &mut cell as *mut &mut dyn LoadSink as *mut ThRegistrar,
            )
        };
        if rc != abi::TH_OK {
            return Err(format!("{}: load returned {rc}", self.info.name));
        }
        self.loaded = true;
        Ok(())
    }

    fn map_start(&mut self, eng: &mut dyn EngineApi) {
        // The same id gs-script's `say` uses: SayText with a variable size.
        SAY_TEXT.store(eng.reg_user_msg("SayText", -1), Ordering::Relaxed);
        if let Some(f) = self.plugin.map_start {
            let user = self.plugin.user;
            // SAFETY: the engine handle is valid for this call.
            with_eng(eng, |e| unsafe { f(user, e) });
        }
    }

    fn map_end(&mut self, eng: &mut dyn EngineApi) {
        if let Some(f) = self.plugin.map_end {
            let user = self.plugin.user;
            // SAFETY: the engine handle is valid for this call.
            with_eng(eng, |e| unsafe { f(user, e) });
        }
    }

    fn unload(&mut self) {
        if std::mem::take(&mut self.loaded) {
            if let Some(f) = self.plugin.unload {
                // SAFETY: the plugin is loaded and the library stays open until the
                // host has removed its handlers and dropped this plugin.
                unsafe { f(self.plugin.user) };
            }
        }
    }
}

/// The engine calls a C plugin makes. Each runs under `guard`, so a panic
/// never crosses into C.
fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// The registrar behind a handle the C plugin got in `load`.
///
/// SAFETY: `p` is null or the handle `load` received, and `load` is still running.
unsafe fn reg_of<'a>(p: *mut ThRegistrar) -> Option<&'a mut dyn LoadSink> {
    if p.is_null() {
        None
    } else {
        Some(&mut **(p as *mut &mut dyn LoadSink))
    }
}

unsafe extern "C" fn h_log(_eng: *mut ThEng, text: ThStr) {
    guard((), || {
        // SAFETY: the host passes a valid string for the duration of the call.
        let msg = gs_proto::text::decode(unsafe { bytes(text) }).into_owned();
        let sink = LOG.lock().ok().and_then(|g| g.clone());
        if let Some(sink) = sink {
            sink(Level::Info, &format!("tinyhlds: C plugin: {msg}"));
        }
    })
}

unsafe extern "C" fn h_time(eng: *mut ThEng) -> f32 {
    // SAFETY: the handle is valid inside the callback that got it.
    guard(0.0, || unsafe { eng_of(eng) }.map_or(0.0, |e| e.time()))
}

unsafe extern "C" fn h_max_clients(eng: *mut ThEng) -> u32 {
    // SAFETY: the handle is valid inside the callback that got it.
    guard(0, || {
        unsafe { eng_of(eng) }.map_or(0, |e| e.max_clients() as u32)
    })
}

unsafe extern "C" fn h_classname(eng: *mut ThEng, ent: u16) -> ThStr {
    thread_local! {
        /// A name whose bytes are not those of the engine's string.
        static NAME: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    let empty = th_of(b"");
    // SAFETY: the handle is valid inside the callback that got it. The string
    // borrows the engine's vars or `NAME`, so it is valid until the callback returns or
    // asks for the next name.
    guard(empty, || match unsafe { eng_of(eng) } {
        Some(e) => e.ent(ent).map_or(empty, |v| match v.classname.raw() {
            Cow::Borrowed(name) => th_of(name),
            Cow::Owned(name) => NAME.with_borrow_mut(|keep| {
                *keep = name;
                th_of(keep)
            }),
        }),
        None => empty,
    })
}

unsafe extern "C" fn h_origin(eng: *mut ThEng, ent: u16, out: *mut [f32; 3]) -> i32 {
    guard(abi::TH_ERR, || {
        if out.is_null() {
            return abi::TH_ERR_ARG;
        }
        // SAFETY: the handle is valid inside the callback; `out` is non-null.
        match unsafe { eng_of(eng) }.and_then(|e| e.ent(ent).map(|v| v.origin)) {
            Some(origin) => {
                unsafe { *out = origin };
                abi::TH_OK
            }
            None => {
                unsafe { *out = [0.0; 3] };
                abi::TH_ERR
            }
        }
    })
}

unsafe extern "C" fn h_say(eng: *mut ThEng, ent: u16, text: ThStr) {
    guard((), || {
        // SAFETY: the handle and the string are valid for this call.
        let (Some(e), text) = (unsafe { eng_of(eng) }, unsafe { bytes(text) }) else {
            return;
        };
        // The body the engine's chat code writes: sender, empty format, empty name, text, newline.
        let mut body = vec![0u8, 0, 0];
        body.extend_from_slice(text);
        body.extend_from_slice(b"\n\0");
        e.message(MsgDest::One(ent), SAY_TEXT.load(Ordering::Relaxed), &body);
    })
}

unsafe extern "C" fn h_hook(
    reg: *mut ThRegistrar,
    hook_id: u32,
    post: u8,
    f: *const c_void,
    user: *mut c_void,
) -> i32 {
    guard(abi::TH_ERR, || match unsafe { reg_of(reg) } {
        Some(sink) => sink.c_hook(hook_id, post != 0, f, user),
        None => abi::TH_ERR_ARG,
    })
}

unsafe extern "C" fn h_on_menu(reg: *mut ThRegistrar, f: *const c_void, user: *mut c_void) -> i32 {
    // SAFETY: `reg` is the handle of the load that is running.
    guard(abi::TH_ERR, || match unsafe { reg_of(reg) } {
        Some(sink) => sink.c_menu(f, user),
        None => abi::TH_ERR_ARG,
    })
}

unsafe extern "C" fn h_command(
    reg: *mut ThRegistrar,
    name: ThStr,
    f: *const c_void,
    user: *mut c_void,
) -> i32 {
    guard(abi::TH_ERR, || {
        // SAFETY: the name is valid for this call.
        let name = gs_proto::text::decode(unsafe { bytes(name) }).into_owned();
        match unsafe { reg_of(reg) } {
            Some(sink) => sink.c_command(&name, f, user),
            None => abi::TH_ERR_ARG,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::testutil::MockEngine;
    use crate::{HostConfig, PluginHost};
    use gs_engine::signon::FrameHost;
    use gs_engine::spawn::GameHooks;
    use gs_hooks::actions::{Action, Begin, Reply};
    use gs_hooks::surface::EntVars;

    /// Writes `src` as `name.c` in a fresh directory under target/, builds it as a
    /// shared library and returns its path. The directory is per test name.
    fn build_c(test: &str, name: &str, src: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/dynlib-tests")
            .join(test);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test dir");
        let c = dir.join(format!("{name}.c"));
        std::fs::write(&c, src).expect("write C source");
        let so = dir.join(format!("{name}.so"));
        let include = concat!(env!("CARGO_MANIFEST_DIR"), "/../../include");
        let status = std::process::Command::new("cc")
            .args(["-shared", "-fPIC", "-O2", "-I", include, "-o"])
            .arg(&so)
            .arg(&c)
            .status()
            .expect("run cc");
        assert!(status.success(), "cc failed for {name}");
        so
    }

    /// A plugin that answers its ABI with `abi` and exports no handlers.
    fn abi_plugin(abi_value: u32) -> String {
        format!(
            "#include \"tinyhlds_plugin.h\"\n\
             int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {{\n\
                 (void)abi; (void)host;\n\
                 out->size = sizeof(ThPlugin);\n\
                 out->abi = {abi_value};\n\
                 out->name = (ThStr){{(const uint8_t *)\"probe\", 5}};\n\
                 return TH_OK;\n\
             }}\n"
        )
    }

    #[test]
    fn an_abi_mismatch_is_refused_with_both_versions_and_the_file_name() {
        let so = build_c("abi_mismatch", "abi999", &abi_plugin(999));
        let err = DynPlugin::open(&so).err().expect("refused");
        assert!(err.contains("abi999.so"), "{err}");
        assert!(err.contains("plugin ABI 999"), "{err}");
        assert!(
            err.contains(&format!("server's ABI {}", abi::TH_ABI_VERSION)),
            "{err}"
        );
        assert!(err.contains("rebuild the plugin"), "{err}");
    }

    #[test]
    fn a_plugin_that_reports_err_abi_is_refused() {
        let src = "#include \"tinyhlds_plugin.h\"\n\
            int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {\n\
                (void)abi; (void)host; (void)out;\n\
                return TH_ERR_ABI;\n\
            }\n";
        let so = build_c("err_abi", "refuser", src);
        let err = DynPlugin::open(&so).err().expect("refused");
        assert!(err.contains("refuser.so"), "{err}");
        assert!(err.contains("rebuild the plugin"), "{err}");
    }

    #[test]
    fn a_library_without_the_entry_symbol_is_refused() {
        let so = build_c("no_entry", "plain", "int unrelated(void) { return 0; }\n");
        let err = DynPlugin::open(&so).err().expect("refused");
        assert!(err.contains("plain.so"), "{err}");
        assert!(err.contains("no th_plugin_entry symbol"), "{err}");
    }

    #[test]
    fn a_file_that_is_not_a_library_is_refused() {
        let dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/dynlib-tests/not_a_lib");
        std::fs::create_dir_all(&dir).expect("create test dir");
        let file = dir.join("notes.so");
        std::fs::write(&file, "this is text, not an ELF file\n").expect("write");
        let err = DynPlugin::open(&file).err().expect("refused");
        assert!(err.contains("notes.so"), "{err}");
        assert!(err.contains("not a loadable shared library"), "{err}");
    }

    #[test]
    fn every_c_hook_id_is_accepted_by_the_registrar() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        let ids = [
            abi::HOOK_THINK,
            abi::HOOK_START_FRAME,
            abi::HOOK_TOUCH,
            abi::HOOK_BLOCKED,
            abi::HOOK_KEY_VALUE,
            abi::HOOK_SPAWN,
            abi::HOOK_SERVER_ACTIVATE,
            abi::HOOK_CLIENT_COMMAND,
            abi::HOOK_CLIENT_PUT_IN_SERVER,
            abi::HOOK_CLIENT_DISCONNECT,
            abi::HOOK_SERVER_DEACTIVATE,
            abi::HOOK_PLAYER_PRE_THINK,
            abi::HOOK_PLAYER_POST_THINK,
            abi::HOOK_CLIENT_KILL,
        ];
        // A dummy handler: it is registered and never run.
        unsafe extern "C" fn never(_: *mut c_void, _: *mut ThEng, _: ThValue) -> ThStatus {
            ThStatus {
                kind: abi::TH_IGNORED,
                value: zero(),
            }
        }
        struct Probe {
            ids: Vec<u32>,
        }
        impl<G: 'static> Plugin<G> for Probe {
            fn info(&self) -> PluginInfo {
                PluginInfo {
                    name: "probe",
                    version: "0",
                    author: "test",
                }
            }
            fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String> {
                let cell: &mut dyn LoadSink = reg;
                for &id in &self.ids {
                    let rc = cell.c_hook(id, false, f_ptr(), std::ptr::null_mut());
                    if rc != abi::TH_OK {
                        return Err(format!("hook {id}: {rc}"));
                    }
                }
                if cell.c_hook(999, false, f_ptr(), std::ptr::null_mut()) != abi::TH_ERR_ARG {
                    return Err("an unknown id was accepted".to_string());
                }
                Ok(())
            }
        }
        fn f_ptr() -> *const c_void {
            never as *const c_void
        }
        host.load(
            Box::new(Probe { ids: ids.to_vec() }),
            &mut hooks,
            &mut eng,
            None,
        )
        .expect("every C hook id registers");
    }
    const PROBE_SRC: &str = "#include \"tinyhlds_plugin.h\"\n\
        static const ThHost *H;\n\
        static ThStatus on_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {\n\
            (void)user; (void)prev;\n\
            H->say(eng, ent, (ThStr){(const uint8_t *)\"hit\", 3});\n\
            return (ThStatus){TH_IGNORED, {false, 0}};\n\
        }\n\
        static int32_t load(void *user, ThRegistrar *reg) {\n\
            (void)user;\n\
            return H->hook(reg, TH_HOOK_THINK, false, (void *)on_think, NULL);\n\
        }\n\
        int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {\n\
            (void)abi;\n\
            H = host;\n\
            out->size = sizeof(ThPlugin);\n\
            out->abi = TH_ABI_VERSION;\n\
            out->name = (ThStr){(const uint8_t *)\"think-probe\", 11};\n\
            out->load = load;\n\
            return TH_OK;\n\
        }\n";

    /// Whether a library at `so` is still mapped in this process.
    fn library_is_open(so: &Path) -> bool {
        let cpath = CString::new(so.as_os_str().as_bytes()).expect("path");
        // SAFETY: RTLD_NOLOAD only finds a library that is already loaded; a found handle is closed here.
        let h = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
        close(h);
        !h.is_null()
    }

    #[test]
    fn unload_removes_every_handler_and_only_then_closes_the_library() {
        let so = build_c("unload", "probe", PROBE_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None, Some(1)],
            ..MockEngine::default()
        };
        let id = host
            .load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        host.map_start(&mut eng);
        let think = |hooks: &GameHooks<()>, eng: &mut MockEngine| {
            hooks.think.dispatch(&mut (), eng, 1, |_g, _eng, _ent| {});
        };
        think(&hooks, &mut eng);
        assert_eq!(eng.messages.len(), 1, "the C think handler answers once");

        assert!(host.unload(id, &mut hooks, None));
        think(&hooks, &mut eng);
        assert_eq!(eng.messages.len(), 1, "a handler ran after unload");
        assert!(
            !library_is_open(&so),
            "the library is still open after unload"
        );
    }

    const PRE_THINK_SRC: &str = "#include \"tinyhlds_plugin.h\"\n\
        static const ThHost *H;\n\
        static ThStatus on_pre_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {\n\
            (void)user; (void)prev;\n\
            H->say(eng, ent, (ThStr){(const uint8_t *)\"pre\", 3});\n\
            return (ThStatus){TH_IGNORED, {false, 0}};\n\
        }\n\
        static int32_t load(void *user, ThRegistrar *reg) {\n\
            (void)user;\n\
            return H->hook(reg, TH_HOOK_PLAYER_PRE_THINK, false, (void *)on_pre_think, NULL);\n\
        }\n\
        int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {\n\
            (void)abi;\n\
            H = host;\n\
            out->size = sizeof(ThPlugin);\n\
            out->abi = TH_ABI_VERSION;\n\
            out->name = (ThStr){(const uint8_t *)\"pre-think-probe\", 15};\n\
            out->load = load;\n\
            return TH_OK;\n\
        }\n";

    #[test]
    fn a_c_player_pre_think_handler_sees_the_entity() {
        let so = build_c("player_pre_think", "pre_probe", PRE_THINK_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine::default();
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        hooks
            .player_pre_think
            .dispatch(&mut (), &mut eng, 2, |_g, _eng, _ent| {});
        assert_eq!(
            eng.messages.len(),
            1,
            "the C pre-think handler answers once"
        );
        let (dest, _, body) = &eng.messages[0];
        assert!(matches!(dest, MsgDest::One(2)), "wrong entity: {dest:?}");
        assert!(body.ends_with(b"pre\n\0"), "wrong text: {body:?}");
    }

    /// Calls `action` and the timers with every kind of wrong pointer and length, and
    /// says the codes it got.
    const BAD_CALLS_SRC: &str = r#"
#include "tinyhlds_plugin.h"
#include <stdio.h>
static const ThHost *H;
#define STR(t) ((ThStr){(const uint8_t *)(t), sizeof(t) - 1})
static void on_timer(void *user, ThEng *eng) { (void)user; (void)eng; }
static ThStatus on_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {
    static char out[256];
    static uint8_t why[64], two[2], space[2 * sizeof(ThArg)];
    ThBuf error = {why, sizeof why, 0}, bad_buf = {NULL, 8, 0};
    ThReply reply = {9, 9, {two, sizeof two, 0}}, bad_reply = {0, 0, {NULL, 8, 0}};
    ThArg ok = {TH_ARG_TEXT, 0, 0, {0, 0, 0}, STR("hi")};
    ThArg kind = ok, null_text = ok, long_text = ok, latin = ok;
    ThArg argv[2] = {ok, {TH_ARG_INT, 0, 0, {0, 0, 0}, {NULL, 0}}};
    uint32_t id = 7;
    int n = 0;
    (void)user; (void)prev; (void)ent;
    kind.kind = 9;
    null_text.text.ptr = NULL;
    long_text.text.len = SIZE_MAX;
    latin.text = STR("\xff");
#define SAY(code) n += snprintf(out + n, sizeof out - (size_t)n, "%d ", (int)(code))
#define ACT(e, name, a, c, r, x) SAY(H->action(e, name, a, c, r, x))
    ACT(eng, STR("chat_all"), &ok, 1, NULL, NULL);
    ACT(eng, ((ThStr){NULL, 4}), &ok, 1, NULL, &error);
    ACT(eng, ((ThStr){why, SIZE_MAX}), &ok, 1, NULL, &error);
    ACT(eng, STR("chat_all"), &ok, TH_MAX_ARGS + 1, NULL, &error);
    ACT(eng, STR("chat_all"), NULL, 1, NULL, &error);
    ACT(eng, STR("chat_all"), (const ThArg *)(space + 1), 1, NULL, &error);
    ACT(eng, STR("chat_all"), &kind, 1, NULL, &error);
    ACT(eng, STR("chat_all"), &null_text, 1, NULL, &error);
    ACT(eng, STR("chat_all"), &long_text, 1, NULL, &error);
    ACT(eng, STR("chat_all"), &latin, 1, NULL, &error);
    ACT(eng, STR("chat_all"), &ok, 1, &bad_reply, &error);
    ACT(eng, STR("chat_all"), &ok, 1, NULL, &bad_buf);
    ACT(NULL, STR("chat_all"), &ok, 1, NULL, &error);
    ACT(eng, STR("fly"), NULL, 0, &reply, &error);
    SAY(reply.kind);
    SAY(error.len > 0);
    ACT(eng, STR("cmd_argv"), argv, 2, &reply, &error);
    SAY(reply.kind);
    SAY(reply.text.len);
    SAY(two[0] == 'h' && two[1] == 'e');
    SAY(H->timer_start(1, 0, NULL, NULL, &id, &error));
    SAY(H->timer_start(1, 0, (void *)on_timer, NULL, NULL, &error));
    SAY(H->timer_start(1, 0, (void *)on_timer, NULL, &id, &bad_buf));
    SAY(H->timer_start(0.0f / 0.0f, 0, (void *)on_timer, NULL, &id, &error));
    SAY(H->timer_start(0, 1, (void *)on_timer, NULL, &id, &error));
    SAY(id);
    SAY(H->timer_start(1, 0, (void *)on_timer, NULL, &id, &error));
    SAY(H->timer_cancel(id));
    SAY(H->timer_cancel(id));
    H->say(eng, 1, (ThStr){(const uint8_t *)out, (size_t)n});
    return (ThStatus){TH_IGNORED, {false, 0}};
}
static int32_t load(void *user, ThRegistrar *reg) {
    (void)user;
    return H->hook(reg, TH_HOOK_THINK, false, (void *)on_think, NULL);
}
int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {
    (void)abi;
    H = host;
    out->size = sizeof(ThPlugin);
    out->abi = TH_ABI_VERSION;
    out->name = STR("bad-calls");
    out->load = load;
    return TH_OK;
}
"#;

    #[test]
    fn a_wrong_pointer_or_length_is_refused_and_runs_nothing() {
        fn begin(eng: &mut dyn EngineApi, action: Action) -> Result<Begin, String> {
            if let Action::ChatAll { text } = &action {
                eng.message(MsgDest::All, 1, &text.raw());
                return Ok(Begin::Done(Reply::None));
            }
            Ok(Begin::Done(Reply::Text("hello".to_string())))
        }
        let so = build_c("bad_calls", "bad", BAD_CALLS_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        host.set_actions(begin);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None, Some(1)],
            ..MockEngine::default()
        };
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        hooks
            .think
            .dispatch(&mut (), &mut eng, 1, |_g, _eng, _ent| {});
        // The first call and the one with a byte 0xFF reached the game.
        assert_eq!(eng.messages.len(), 3, "{:?}", eng.messages);
        assert_eq!(eng.messages[1].2, b"\xff");
        let said = gs_proto::text::decode(&eng.messages[2].2);
        let codes: Vec<&str> = said.trim_matches(['\0', '\n']).split_whitespace().collect();
        assert_eq!(
            codes.join(" "),
            "0 -3 -3 -3 -3 -3 -3 -3 -3 0 -3 -3 -3 -1 0 1 0 2 5 1 -3 -3 -3 -1 -1 0 0 0 -1"
        );
    }

    /// Shows a menu from its think hook and says the slot picked on it.
    const CVAR_SRC: &str = r#"
#include <stdio.h>
#include "tinyhlds_plugin.h"
static const ThHost *H;
static uint32_t id;
#define STR(t) ((ThStr){(const uint8_t *)(t), sizeof(t) - 1})
static void on_change(void *user, ThEng *eng, ThStr name, ThStr old_value, ThStr new_value) {
    char text[64];
    int n = snprintf(text, sizeof(text), "%.*s/%.*s/%.*s", (int)name.len, name.ptr,
                     (int)old_value.len, old_value.ptr, (int)new_value.len, new_value.ptr);
    (void)user;
    H->say(eng, 0, (ThStr){(const uint8_t *)text, (size_t)n});
    H->cvar_listener_remove(id);
}
static int32_t load(void *user, ThRegistrar *reg) {
    uint8_t why[64];
    ThBuf error = {why, sizeof(why), 0};
    (void)user; (void)reg;
    if (H->cvar_listener_add(STR("mp_timelimit"), NULL, NULL, &id, &error) != TH_ERR_ARG) {
        return TH_ERR;
    }
    return H->cvar_listener_add(STR("mp_timelimit"), (void *)on_change, NULL, &id, &error);
}
int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {
    (void)abi;
    H = host;
    out->size = sizeof(ThPlugin);
    out->abi = TH_ABI_VERSION;
    out->name = STR("cvar");
    out->load = load;
    return TH_OK;
}
"#;

    /// Reads and writes entity fields from its think hook and says how it went.
    const DATA_SRC: &str = r#"
#include <stdio.h>
#include "tinyhlds_plugin.h"
static const ThHost *H;
#define STR(t) ((ThStr){(const uint8_t *)(t), sizeof(t) - 1})
static ThStatus on_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {
    uint8_t why[128], room[32];
    ThBuf error = {why, sizeof(why), 0};
    ThBuf text = {room, sizeof(room), 0};
    ThArg out;
    ThArg five = {TH_ARG_INT, 5, 0, {0, 0, 0}, {NULL, 0}};
    ThArg zero = {TH_ARG_INT, 0, 0, {0, 0, 0}, {NULL, 0}};
    int codes[8];
    char said[160];
    int n;
    (void)user; (void)prev;
    codes[0] = H->data_find(STR("health")) == TH_DATA_HEALTH;
    codes[1] = H->data_find(STR("nothing"));
    codes[2] = H->data_set(eng, ent, TH_DATA_HEALTH, &five, &error);
    codes[3] = H->data_set(eng, ent, TH_DATA_HEALTH, &zero, &error);
    codes[4] = H->data_set(eng, ent, TH_DATA_CLASSNAME, &five, NULL);
    codes[5] = H->data_get(eng, ent, TH_DATA_HEALTH, &out, NULL, &error);
    codes[6] = H->data_get(eng, ent, 100000, &out, NULL, NULL);
    codes[7] = H->data_get(eng, ent, TH_DATA_HEALTH, NULL, NULL, NULL);
    H->data_get(eng, ent, TH_DATA_HEALTH, &out, NULL, NULL);
    n = snprintf(said, sizeof(said), "%d %d %d %d %d %d %d %d %u %g ", codes[0], codes[1],
                 codes[2], codes[3], codes[4], codes[5], codes[6], codes[7], out.kind, out.num);
    H->data_get(eng, ent, TH_DATA_CLASSNAME, &out, &text, NULL);
    n += snprintf(said + n, sizeof(said) - n, "%u %.*s", out.kind, (int)out.text.len,
                  out.text.ptr);
    /* Player and rules data: a server without a game keeps none. */
    n += snprintf(said + n, sizeof(said) - n, " %d %d %d %d %d",
                  H->data_find(STR("money")) == TH_DATA_MONEY,
                  H->rules_find(STR("max_rounds")) == TH_RULE_MAX_ROUNDS,
                  H->data_get(eng, ent, TH_DATA_MONEY, &out, NULL, NULL),
                  H->rules_get(eng, TH_RULE_MAX_ROUNDS, &out, NULL),
                  H->rules_set(eng, TH_RULE_MAX_ROUNDS, &five, NULL));
    H->say(eng, ent, (ThStr){(const uint8_t *)said, (size_t)n});
    return (ThStatus){TH_IGNORED, {false, 0}};
}
static int32_t load(void *user, ThRegistrar *reg) {
    (void)user;
    return H->hook(reg, TH_HOOK_THINK, false, (void *)on_think, NULL);
}
int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {
    (void)abi;
    H = host;
    out->size = sizeof(ThPlugin);
    out->abi = TH_ABI_VERSION;
    out->name = STR("data");
    out->load = load;
    return TH_OK;
}
"#;

    #[test]
    fn a_c_plugin_reads_and_writes_entity_fields() {
        let so = build_c("data", "data", DATA_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let ent = EntVars {
            classname: "info_target".to_string(),
            ..Default::default()
        };
        let mut eng = MockEngine {
            serials: vec![None, Some(1)],
            ents: vec![None, Some(ent)],
            ..MockEngine::default()
        };
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        hooks
            .think
            .dispatch(&mut (), &mut eng, 1, |_g, _eng, _ent| {});
        assert_eq!(eng.ent(1).map(|v| v.health), Some(5.0));
        let said = gs_proto::text::decode(&eng.messages[0].2);
        assert_eq!(
            said.trim_matches(['\0', '\n']),
            "1 -3 0 -1 -1 0 -1 -3 1 5 3 info_target 1 1 -1 -1 -1"
        );
    }

    const MENU_SRC: &str = r#"
#include "tinyhlds_plugin.h"
static const ThHost *H;
#define STR(t) ((ThStr){(const uint8_t *)(t), sizeof(t) - 1})
static ThStatus on_think(void *user, ThEng *eng, uint16_t ent, ThValue prev) {
    ThArg args[4] = {{TH_ARG_INT, 1, 0, {0, 0, 0}, {NULL, 0}},
                     {TH_ARG_INT, 3, 0, {0, 0, 0}, {NULL, 0}},
                     {TH_ARG_INT, -1, 0, {0, 0, 0}, {NULL, 0}},
                     {TH_ARG_TEXT, 0, 0, {0, 0, 0}, STR("1. a")}};
    (void)user; (void)prev; (void)ent;
    H->action(eng, STR("show_menu"), args, 4, NULL, NULL);
    return (ThStatus){TH_IGNORED, {false, 0}};
}
static void on_menu(void *user, ThEng *eng, uint16_t ent, uint8_t key) {
    char text = (char)('0' + key);
    (void)user;
    H->say(eng, ent, (ThStr){(const uint8_t *)&text, 1});
}
static int32_t load(void *user, ThRegistrar *reg) {
    (void)user;
    if (H->on_menu(reg, NULL, NULL) != TH_ERR_ARG) {
        return TH_ERR;
    }
    if (H->on_menu(reg, (void *)on_menu, NULL) != TH_OK) {
        return TH_ERR;
    }
    return H->hook(reg, TH_HOOK_THINK, false, (void *)on_think, NULL);
}
int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {
    (void)abi;
    H = host;
    out->size = sizeof(ThPlugin);
    out->abi = TH_ABI_VERSION;
    out->name = STR("menu");
    out->load = load;
    return TH_OK;
}
"#;

    #[test]
    fn a_c_plugin_listens_to_a_cvar() {
        let so = build_c("cvar", "cvar", CVAR_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None],
            ents: vec![None],
            max_clients: 1,
            ..MockEngine::default()
        };
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        let watch = FrameHost::<()>::cvar_watch(&host).expect("a watch");
        assert!(watch.watches("mp_timelimit"));
        let change = CvarChange {
            name: "mp_timelimit".to_string(),
            old: "0".to_string(),
            new: "30".to_string(),
        };
        for _ in 0..2 {
            assert!(FrameHost::<()>::cvars_changed(
                &mut host,
                &mut eng,
                std::slice::from_ref(&change),
                0
            ));
        }
        // The handler says what it got, then removes itself.
        assert_eq!(eng.messages.len(), 1);
        let sent = &eng.messages[0].2;
        assert!(
            sent.windows(18).any(|w| w == b"mp_timelimit/0/30\n"),
            "{sent:?}"
        );
        assert!(!watch.watches("mp_timelimit"));
    }

    #[test]
    fn a_c_plugin_gets_the_slot_picked_on_its_menu() {
        let so = build_c("menu", "menu", MENU_SRC);
        let plugin = DynPlugin::open(&so).expect("open");
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        host.set_actions(|_, action| Ok(Begin::Queue(action, Reply::None)));
        host.set_menus(|_, _, _| true);
        let mut hooks = GameHooks::<()>::default();
        let mut eng = MockEngine {
            serials: vec![None, Some(1)],
            ents: vec![
                None,
                Some(EntVars {
                    classname: "player".to_string(),
                    ..EntVars::default()
                }),
            ],
            max_clients: 1,
            ..MockEngine::default()
        };
        host.load(Box::new(plugin), &mut hooks, &mut eng, None)
            .expect("load");
        hooks
            .think
            .dispatch(&mut (), &mut eng, 1, |_g, _eng, _ent| {});
        while FrameHost::<()>::next_action(&mut host).is_some() {
            FrameHost::<()>::end_action(&mut host, Ok(()));
        }
        let taken = hooks.client_command.dispatch(
            &mut (),
            &mut eng,
            1,
            "menuselect 1",
            |_g, _eng, _ent, _cmd| false,
        );
        assert!(taken, "the pick is superceded with true");
        assert_eq!(eng.messages.len(), 1);
        assert!(eng.messages[0].2.ends_with(b"1\n\0"));
    }
}
