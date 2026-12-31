//! The stable C ABI of dynamic tinyhlds plugins.
//!
//! Everything here is `#[repr(C)]`, and no Rust type crosses the boundary. The
//! hook ids and the C header come from `hooks.toml` through `build.rs`. The
//! committed header is `include/tinyhlds_plugin.h`, and the test below keeps it
//! equal to the generated text.

use std::ffi::c_void;

include!(concat!(env!("OUT_DIR"), "/data_ids.rs"));
include!(concat!(env!("OUT_DIR"), "/hook_ids.rs"));

/// The ABI version. A plugin built for another version is refused.
pub const TH_ABI_VERSION: u32 = 2;

pub const TH_OK: i32 = 0;
pub const TH_ERR: i32 = -1;
pub const TH_ERR_ABI: i32 = -2;
pub const TH_ERR_ARG: i32 = -3;

/// `ThStatus.kind`: the values of `gs_hooks::Status`.
pub const TH_IGNORED: u32 = 0;
pub const TH_HANDLED: u32 = 1;
pub const TH_OVERRIDE: u32 = 2;
pub const TH_SUPERCEDE: u32 = 3;

/// `ThArg.kind`: which field of the argument is read.
pub const TH_ARG_INT: u32 = 0;
pub const TH_ARG_NUM: u32 = 1;
pub const TH_ARG_VEC3: u32 = 2;
pub const TH_ARG_TEXT: u32 = 3;

/// `ThReply.kind`: which field of the reply is set.
pub const TH_REPLY_NONE: u32 = 0;
pub const TH_REPLY_INT: u32 = 1;
pub const TH_REPLY_TEXT: u32 = 2;

/// The most arguments `ThHost.action` reads.
pub const TH_MAX_ARGS: usize = 16;

/// The generated C header, as the build wrote it.
pub const HEADER: &str = include_str!(concat!(env!("OUT_DIR"), "/tinyhlds_plugin.h"));

/// The symbol every plugin exports.
pub const ENTRY_SYMBOL: &str = "th_plugin_entry";

/// An opaque engine handle, valid only inside the callback that received it.
#[repr(C)]
pub struct ThEng {
    _private: [u8; 0],
}

/// An opaque registration handle, valid only inside `ThPlugin.load`.
#[repr(C)]
pub struct ThRegistrar {
    _private: [u8; 0],
}

/// A string that is never NUL-terminated.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThStr {
    pub ptr: *const u8,
    pub len: usize,
}

/// A handler's return value: a bool or a u32, as the hook's return type says.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThValue {
    /// 0 is false. A byte, so that any value of C code is defined.
    pub b: u8,
    pub u: u32,
}

/// What a handler returns: one of the `TH_*` kinds and a value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThStatus {
    pub kind: u32,
    pub value: ThValue,
}

/// One argument of an action.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThArg {
    pub kind: u32,
    pub i: i32,
    pub num: f32,
    pub vec: [f32; 3],
    pub text: ThStr,
}

/// A buffer of the plugin's that the server writes text to. `len` is the length of the
/// whole text, which is more than `cap` when the text did not fit.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThBuf {
    pub ptr: *mut u8,
    pub cap: usize,
    pub len: usize,
}

/// What an action answers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ThReply {
    pub kind: u32,
    pub i: i32,
    pub text: ThBuf,
}

/// The functions the host passes to `th_plugin_entry`.
#[repr(C)]
pub struct ThHost {
    pub size: u32,
    pub abi: u32,
    pub log: unsafe extern "C" fn(eng: *mut ThEng, text: ThStr),
    pub time: unsafe extern "C" fn(eng: *mut ThEng) -> f32,
    pub max_clients: unsafe extern "C" fn(eng: *mut ThEng) -> u32,
    pub classname: unsafe extern "C" fn(eng: *mut ThEng, ent: u16) -> ThStr,
    pub origin: unsafe extern "C" fn(eng: *mut ThEng, ent: u16, out: *mut [f32; 3]) -> i32,
    pub say: unsafe extern "C" fn(eng: *mut ThEng, ent: u16, text: ThStr),
    pub hook: unsafe extern "C" fn(
        reg: *mut ThRegistrar,
        hook_id: u32,
        post: u8,
        f: *const c_void,
        user: *mut c_void,
    ) -> i32,
    pub command: unsafe extern "C" fn(
        reg: *mut ThRegistrar,
        name: ThStr,
        f: *const c_void,
        user: *mut c_void,
    ) -> i32,
    pub action: unsafe extern "C" fn(
        eng: *mut ThEng,
        name: ThStr,
        args: *const ThArg,
        argc: usize,
        reply: *mut ThReply,
        error: *mut ThBuf,
    ) -> i32,
    pub timer_start: unsafe extern "C" fn(
        delay: f32,
        repeat: u8,
        f: *const c_void,
        user: *mut c_void,
        id: *mut u32,
        error: *mut ThBuf,
    ) -> i32,
    pub timer_cancel: unsafe extern "C" fn(id: u32) -> i32,
    pub on_menu:
        unsafe extern "C" fn(reg: *mut ThRegistrar, f: *const c_void, user: *mut c_void) -> i32,
    pub cvar_listener_add: unsafe extern "C" fn(
        name: ThStr,
        f: *const c_void,
        user: *mut c_void,
        id: *mut u32,
        error: *mut ThBuf,
    ) -> i32,
    pub cvar_listener_remove: unsafe extern "C" fn(id: u32) -> i32,
    pub data_find: unsafe extern "C" fn(name: ThStr) -> i32,
    pub data_get: unsafe extern "C" fn(
        eng: *mut ThEng,
        ent: u16,
        field: u32,
        out: *mut ThArg,
        text: *mut ThBuf,
        error: *mut ThBuf,
    ) -> i32,
    pub data_set: unsafe extern "C" fn(
        eng: *mut ThEng,
        ent: u16,
        field: u32,
        value: *const ThArg,
        error: *mut ThBuf,
    ) -> i32,
    pub rules_find: unsafe extern "C" fn(name: ThStr) -> i32,
    pub rules_get: unsafe extern "C" fn(
        eng: *mut ThEng,
        value: u32,
        out: *mut ThArg,
        error: *mut ThBuf,
    ) -> i32,
    pub rules_set: unsafe extern "C" fn(
        eng: *mut ThEng,
        value: u32,
        new: *const ThArg,
        error: *mut ThBuf,
    ) -> i32,
}

/// What a plugin exports. A `None` function pointer means "not provided".
#[repr(C)]
pub struct ThPlugin {
    pub size: u32,
    pub abi: u32,
    pub name: ThStr,
    pub version: ThStr,
    pub author: ThStr,
    pub user: *mut c_void,
    pub load: Option<unsafe extern "C" fn(user: *mut c_void, reg: *mut ThRegistrar) -> i32>,
    pub map_start: Option<unsafe extern "C" fn(user: *mut c_void, eng: *mut ThEng)>,
    pub map_end: Option<unsafe extern "C" fn(user: *mut c_void, eng: *mut ThEng)>,
    pub unload: Option<unsafe extern "C" fn(user: *mut c_void)>,
}

/// The type of `th_plugin_entry`.
pub type ThEntryFn = unsafe extern "C" fn(abi: u32, host: *const ThHost, out: *mut ThPlugin) -> i32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_up_to_date() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../include/tinyhlds_plugin.h"
        );
        if std::env::var_os("TH_UPDATE_HEADER").is_some() {
            std::fs::write(path, HEADER).expect("write include/tinyhlds_plugin.h");
        }
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == HEADER,
            "{path} differs from the header generated from hooks.toml; \
             run TH_UPDATE_HEADER=1 cargo test -p tinyhlds-plugin-api"
        );
    }

    #[test]
    fn header_lists_every_c_hook() {
        // Each hook id the table assigns has its #define and its handler typedef.
        for (id, name) in [
            (HOOK_THINK, "THINK"),
            (HOOK_START_FRAME, "START_FRAME"),
            (HOOK_TOUCH, "TOUCH"),
            (HOOK_BLOCKED, "BLOCKED"),
            (HOOK_KEY_VALUE, "KEY_VALUE"),
            (HOOK_SPAWN, "SPAWN"),
            (HOOK_SERVER_ACTIVATE, "SERVER_ACTIVATE"),
            (HOOK_CLIENT_COMMAND, "CLIENT_COMMAND"),
            (HOOK_CLIENT_PUT_IN_SERVER, "CLIENT_PUT_IN_SERVER"),
            (HOOK_CLIENT_DISCONNECT, "CLIENT_DISCONNECT"),
            (HOOK_SERVER_DEACTIVATE, "SERVER_DEACTIVATE"),
            (HOOK_PLAYER_PRE_THINK, "PLAYER_PRE_THINK"),
            (HOOK_PLAYER_POST_THINK, "PLAYER_POST_THINK"),
            (HOOK_CLIENT_KILL, "CLIENT_KILL"),
        ] {
            assert!(
                HEADER.contains(&format!("#define TH_HOOK_{name} {id}u")),
                "{name} is missing from the header"
            );
        }
        assert!(HEADER.contains("typedef ThStatus (*ThHandler_ClientCommand)("));
    }

    #[test]
    fn abi_structs_have_the_c_layout() {
        use std::mem::size_of;
        assert_eq!(size_of::<ThStr>(), 16);
        assert_eq!(size_of::<ThValue>(), 8);
        assert_eq!(size_of::<ThStatus>(), 12);
        assert_eq!(size_of::<ThArg>(), 40);
        assert_eq!(size_of::<ThBuf>(), 24);
        assert_eq!(size_of::<ThReply>(), 32);
    }
}
