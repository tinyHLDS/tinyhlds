//! Hand-written declarations for the LuaJIT 2.1 C API that `gs-script` and `gs-cstrike` use,
//! and the watchdog that both run their scripts under. No bindgen: each function is declared
//! here by hand, and the C macros the host needs are Rust functions with the same names. The
//! library is built by `build.rs`.
//!
//! Every function is `extern "C-unwind"`, so a Rust panic that reaches it unwinds
//! instead of aborting. The host never lets a panic cross into Lua; see `gs-script`.
#![allow(non_snake_case, non_camel_case_types, clippy::missing_safety_doc)]

// A Lua error unwinds through the Rust frames of the host function that raised it.
#[cfg(panic = "abort")]
compile_error!("LuaJIT needs panic = \"unwind\": with \"abort\", any Lua error ends the process");

pub mod watchdog;
#[cfg(windows)]
mod win;

use std::os::raw::{c_char, c_double, c_int, c_void};

/// An opaque Lua state. Only pointers to it are used.
#[repr(C)]
pub struct lua_State {
    _private: [u8; 0],
}

/// An opaque activation record. Hooks receive a pointer and do not read it here.
#[repr(C)]
pub struct lua_Debug {
    _private: [u8; 0],
}

/// What a host function returns: the number of its results. C declares it `int`, but
/// LuaJIT's x86-64 VM reads the whole register, so the host fills the whole register.
pub type lua_Ret = isize;
pub type lua_CFunction = unsafe extern "C-unwind" fn(*mut lua_State) -> lua_Ret;
pub type lua_Writer =
    unsafe extern "C-unwind" fn(*mut lua_State, *const c_void, usize, *mut c_void) -> c_int;
pub type lua_Hook = unsafe extern "C-unwind" fn(*mut lua_State, *mut lua_Debug);

pub const LUA_REGISTRYINDEX: c_int = -10000;
pub const LUA_GLOBALSINDEX: c_int = -10002;
pub const LUA_MULTRET: c_int = -1;
pub const LUA_NOREF: c_int = -2;
pub const LUA_REFNIL: c_int = -1;

pub const LUA_TNIL: c_int = 0;
pub const LUA_TBOOLEAN: c_int = 1;
pub const LUA_TLIGHTUSERDATA: c_int = 2;
pub const LUA_TNUMBER: c_int = 3;
pub const LUA_TSTRING: c_int = 4;
pub const LUA_TTABLE: c_int = 5;
pub const LUA_TFUNCTION: c_int = 6;
pub const LUA_TUSERDATA: c_int = 7;

/// `lua_gc` requests.
pub const LUA_GCSTOP: c_int = 0;
pub const LUA_GCCOLLECT: c_int = 2;
pub const LUA_GCCOUNT: c_int = 3;
pub const LUA_GCSTEP: c_int = 5;
pub const LUA_GCSETPAUSE: c_int = 6;

pub const LUA_ERRRUN: c_int = 2;
pub const LUA_ERRSYNTAX: c_int = 3;
pub const LUA_ERRMEM: c_int = 4;
pub const LUA_ERRERR: c_int = 5;

/// `LUA_HOOKCOUNT` is 3, so a count hook is `1 << 3`.
pub const LUA_MASKCOUNT: c_int = 1 << 3;

/// `luaJIT_setmode` modes. `LUAJIT_MODE_ENGINE` is 0, so the engine switch is `ENGINE | OFF`.
pub const LUAJIT_MODE_ENGINE: c_int = 0;
/// A function and all that it defines.
pub const LUAJIT_MODE_ALLFUNC: c_int = 3;
pub const LUAJIT_MODE_OFF: c_int = 0x0000;
pub const LUAJIT_MODE_ON: c_int = 0x0100;

unsafe extern "C-unwind" {
    pub fn luaL_newstate() -> *mut lua_State;
    pub fn lua_close(l: *mut lua_State);

    pub fn lua_gettop(l: *mut lua_State) -> c_int;
    pub fn lua_checkstack(l: *mut lua_State, extra: c_int) -> c_int;
    pub fn lua_settop(l: *mut lua_State, idx: c_int);
    pub fn lua_pushvalue(l: *mut lua_State, idx: c_int);
    pub fn lua_type(l: *mut lua_State, idx: c_int) -> c_int;
    pub fn lua_toboolean(l: *mut lua_State, idx: c_int) -> c_int;
    pub fn lua_tolstring(l: *mut lua_State, idx: c_int, len: *mut usize) -> *const c_char;
    pub fn lua_tonumberx(l: *mut lua_State, idx: c_int, isnum: *mut c_int) -> c_double;
    pub fn lua_newuserdata(l: *mut lua_State, size: usize) -> *mut c_void;
    pub fn lua_setmetatable(l: *mut lua_State, idx: c_int) -> c_int;
    pub fn lua_touserdata(l: *mut lua_State, idx: c_int) -> *mut c_void;
    pub fn lua_tothread(l: *mut lua_State, idx: c_int) -> *mut lua_State;
    pub fn lua_pushnil(l: *mut lua_State);
    pub fn lua_next(l: *mut lua_State, idx: c_int) -> c_int;
    pub fn lua_rawset(l: *mut lua_State, idx: c_int);
    pub fn lua_replace(l: *mut lua_State, idx: c_int);
    pub fn lua_insert(l: *mut lua_State, idx: c_int);
    pub fn lua_pushnumber(l: *mut lua_State, n: c_double);
    pub fn lua_pushlstring(l: *mut lua_State, s: *const c_char, len: usize);
    pub fn lua_pushboolean(l: *mut lua_State, b: c_int);
    pub fn lua_pushcclosure(l: *mut lua_State, f: lua_CFunction, n: c_int);
    pub fn lua_pushlightuserdata(l: *mut lua_State, p: *mut c_void);
    pub fn lua_getfield(l: *mut lua_State, idx: c_int, k: *const c_char);
    pub fn lua_setfield(l: *mut lua_State, idx: c_int, k: *const c_char);
    pub fn lua_rawget(l: *mut lua_State, idx: c_int);
    pub fn lua_rawgeti(l: *mut lua_State, idx: c_int, n: c_int);
    pub fn lua_rawseti(l: *mut lua_State, idx: c_int, n: c_int);
    pub fn lua_createtable(l: *mut lua_State, narr: c_int, nrec: c_int);
    pub fn lua_call(l: *mut lua_State, nargs: c_int, nresults: c_int);
    pub fn lua_pcall(l: *mut lua_State, nargs: c_int, nresults: c_int, errfunc: c_int) -> c_int;
    pub fn lua_error(l: *mut lua_State) -> c_int;
    pub fn lua_sethook(l: *mut lua_State, f: Option<lua_Hook>, mask: c_int, count: c_int) -> c_int;

    pub fn lua_gc(l: *mut lua_State, what: c_int, data: c_int) -> c_int;

    pub fn luaL_traceback(l: *mut lua_State, of: *mut lua_State, msg: *const c_char, level: c_int);
    pub fn luaL_ref(l: *mut lua_State, t: c_int) -> c_int;
    pub fn luaL_unref(l: *mut lua_State, t: c_int, r: c_int);
    pub fn luaL_loadbufferx(
        l: *mut lua_State,
        buff: *const c_char,
        sz: usize,
        name: *const c_char,
        mode: *const c_char,
    ) -> c_int;
    /// Writes the bytecode of the function on the top of the stack, with its line numbers.
    pub fn lua_dump(l: *mut lua_State, writer: lua_Writer, data: *mut c_void) -> c_int;

    pub fn luaopen_base(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_table(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_string(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_math(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_bit(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_jit(l: *mut lua_State) -> lua_Ret;
    pub fn luaopen_ffi(l: *mut lua_State) -> lua_Ret;

    pub fn luaJIT_setmode(l: *mut lua_State, idx: c_int, mode: c_int) -> c_int;
    /// 0 when the call of the running C function is a statement, so that nobody takes its
    /// results (wanted.c).
    pub fn tinyhlds_results_wanted(l: *mut lua_State) -> c_int;
}

// The C macros, as functions.

pub unsafe fn lua_upvalueindex(i: c_int) -> c_int {
    LUA_GLOBALSINDEX - i
}

pub unsafe fn lua_pop(l: *mut lua_State, n: c_int) {
    lua_settop(l, -n - 1)
}

pub unsafe fn lua_pushcfunction(l: *mut lua_State, f: lua_CFunction) {
    lua_pushcclosure(l, f, 0)
}

pub unsafe fn lua_newtable(l: *mut lua_State) {
    lua_createtable(l, 0, 0)
}

pub unsafe fn lua_getglobal(l: *mut lua_State, name: *const c_char) {
    lua_getfield(l, LUA_GLOBALSINDEX, name)
}

pub unsafe fn lua_setglobal(l: *mut lua_State, name: *const c_char) {
    lua_setfield(l, LUA_GLOBALSINDEX, name)
}

pub unsafe fn lua_tostring(l: *mut lua_State, idx: c_int) -> *const c_char {
    lua_tolstring(l, idx, std::ptr::null_mut())
}

pub unsafe fn lua_isnil(l: *mut lua_State, idx: c_int) -> bool {
    lua_type(l, idx) == LUA_TNIL
}

pub unsafe fn lua_isfunction(l: *mut lua_State, idx: c_int) -> bool {
    lua_type(l, idx) == LUA_TFUNCTION
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// Raises a Lua error, and clears itself first so the error is raised once.
    unsafe extern "C-unwind" fn stop_hook(l: *mut lua_State, _ar: *mut lua_Debug) {
        lua_sethook(l, None, 0, 0);
        let msg = CString::new("stopped by hook").unwrap();
        lua_pushlstring(l, msg.as_ptr(), 15);
        lua_error(l);
    }

    unsafe fn open_std_libs(l: *mut lua_State) {
        // luaopen_jit runs jit_init; without it the JIT is never initialised and hot loops
        // stay in the interpreter, which would make the CHECKHOOK proof meaningless.
        let libs: [(lua_CFunction, &str); 6] = [
            (luaopen_base, ""),
            (luaopen_table, "table"),
            (luaopen_string, "string"),
            (luaopen_math, "math"),
            (luaopen_bit, "bit"),
            (luaopen_jit, "jit"),
        ];
        for (f, name) in libs {
            let name = CString::new(name).unwrap();
            lua_pushcfunction(l, f);
            lua_pushlstring(l, name.as_ptr(), name.as_bytes().len());
            lua_call(l, 1, 0);
        }
    }

    unsafe fn run(l: *mut lua_State, src: &str) -> c_int {
        let name = CString::new("test").unwrap();
        let mode = CString::new("t").unwrap();
        let st = luaL_loadbufferx(
            l,
            src.as_ptr() as *const c_char,
            src.len(),
            name.as_ptr(),
            mode.as_ptr(),
        );
        if st != 0 {
            return st;
        }
        lua_pcall(l, 0, 0, 0)
    }

    /// The define reached the C build: without `LUAJIT_ENABLE_CHECKHOOK` a trace compiled
    /// for a hot loop never looks at the hook mask, so a hook set from another thread
    /// does not stop it. With the define the hook stops the loop within milliseconds.
    /// The loop is warmed up first so that it runs as a compiled trace.
    #[test]
    fn checkhook_define_reaches_the_c_build_so_a_hook_stops_a_compiled_trace() {
        unsafe {
            let l = luaL_newstate();
            assert!(!l.is_null());
            open_std_libs(l);
            let warm = "function spin(n) local s = 0 for i = 1, n do s = s + i end return s end\n\
                        for _ = 1, 300 do spin(20000) end";
            assert_eq!(run(l, warm), 0, "warm-up runs");

            let started = Instant::now();
            let state = l as usize;
            let running = std::sync::Arc::new(AtomicBool::new(true));
            let flag = running.clone();
            let timer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                if flag.load(Ordering::SeqCst) {
                    lua_sethook(state as *mut lua_State, Some(stop_hook), LUA_MASKCOUNT, 1);
                }
            });

            let name = CString::new("spin").unwrap();
            lua_getglobal(l, name.as_ptr());
            lua_pushnumber(l, 1e10);
            let st = lua_pcall(l, 1, 1, 0);
            running.store(false, Ordering::SeqCst);
            timer.join().unwrap();
            let elapsed = started.elapsed();
            assert_eq!(
                st, LUA_ERRRUN,
                "the hook must stop the trace, not let it finish"
            );
            assert!(
                elapsed < Duration::from_secs(5),
                "stopped after {elapsed:?}"
            );
            lua_close(l);
        }
    }
}
