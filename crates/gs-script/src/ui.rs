//! Installs `ui.lua`, and the choice of who is sent an object.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};

use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::Registrar;
use luajit_sys::*;

use crate::api::{engine, guarded};
use crate::vm::HostState;
use crate::world::ent_at;

/// Set once a script chose who sees an object.
static CHOSEN: LazyLock<Arc<AtomicBool>> = LazyLock::new(Default::default);

/// SAFETY: `l` is an open state with `hl`, and `host` its box.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    const SOURCE: &str = include_str!("ui.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_createtable(l, 0, 4);
    let wanted = [c"info", c"map", c"camera"];
    let players = crate::players::FUNCTIONS.into_iter();
    let functions = players
        .filter(|(name, _)| wanted.contains(name))
        .chain([(c"only", only as lua_CFunction)]);
    for (name, f) in functions {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    if lua_pcall(l, 2, 1, 0) != 0 {
        return false;
    }
    (*host).ui_end = luaL_ref(l, LUA_REGISTRYINDEX);
    true
}

/// `core.only(ent, mask)`: a bit for each player who sees the object; 0 is everybody.
unsafe extern "C-unwind" fn only(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "show_only")?;
        let mask = lua_tonumberx(l, 2, std::ptr::null_mut()) as u64;
        let found = engine(host)?.ent_mut(ent).filter(|_| ent != 0);
        let v = found.ok_or_else(|| format!("hl.show_only: there is no object {ent}"))?;
        v.only_to = mask;
        if mask != 0 {
            CHOSEN.store(true, Relaxed);
        }
        Ok(0)
    })
}

/// The next player in a slot does not see what was for the one before.
pub(crate) fn hooks<G: 'static>(reg: &mut Registrar<'_, G>) {
    reg.only_while(&CHOSEN, |reg| {
        reg.pre_client_disconnect(PRIORITY_DEFAULT, |_, eng, a| {
            let bit = 1u64 << a.ent.min(63);
            for ent in 1..eng.entity_count().0.min(usize::from(u16::MAX)) as u16 {
                if let Some(v) = eng.ent_mut(ent).filter(|v| v.only_to & bit != 0) {
                    v.only_to &= !bit;
                }
            }
            Status::Ignored
        });
    });
}
