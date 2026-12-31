//! Installs `extras.lua` over the functions of `tools`, `geo`, `net` and `peers`.

use std::ffi::{c_int, c_void};

use luajit_sys::*;

use crate::vm::HostState;

/// SAFETY: `l` is an open state with `hl`, and `host` its box.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    const SOURCE: &str = include_str!("extras.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_createtable(l, 0, 24);
    let functions = crate::tools::FUNCTIONS
        .iter()
        .chain(&crate::geo::FUNCTIONS)
        .chain(&crate::net::FUNCTIONS)
        .chain(&crate::peers::FUNCTIONS)
        .copied()
        .chain([(c"file", crate::saving::file as lua_CFunction)]);
    for (name, f) in functions {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1 as c_int);
        lua_setfield(l, -2, name.as_ptr());
    }
    crate::fast::share(l);
    lua_pcall(l, 2, 0, 0) == 0
}
