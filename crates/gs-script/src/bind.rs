//! `hl.on_<hook>` and `hl.on_post_<hook>`, generated for every hook of hooks.toml whose
//! types are plain values.

use std::sync::Arc;

use gs_hooks::PRIORITY_DEFAULT;
use gs_mod::Registrar;
use luajit_sys::lua_State;

use crate::classes::Filter;
use crate::values::{Kind, LuaValue};
use crate::vm::{Frame, Runtime};

/// One `hl` registration function.
pub(crate) struct Binding {
    pub(crate) hook: &'static str,
    pub(crate) lua: &'static str,
    pub(crate) post: bool,
    pub(crate) args: &'static [&'static str],
}

fn kind_of<T: LuaValue>(_: &T) -> Kind {
    T::KIND
}

macro_rules! bindings {
    ($({ $field:ident $pre:ident $post:ident $on:literal $on_post:literal [$($arg:ident)*] [$($fixed:ident)*] })*) => {
        &[$(
            Binding { hook: stringify!($field), lua: $on, post: false, args: &[$(stringify!($arg)),*] },
            Binding { hook: stringify!($field), lua: $on_post, post: true, args: &[$(stringify!($arg)),*] },
        )*]
    };
}

pub(crate) const GAME: &[Binding] = gs_hooks::game_dll_lua_hooks!(bindings);
pub(crate) const COMBAT: &[Binding] = gs_hooks::combat_lua_hooks!(bindings);
pub(crate) const MOVEMENT: &[Binding] = gs_hooks::movement_lua_hooks!(bindings);
pub(crate) const NET: &[Binding] = gs_hooks::net_lua_hooks!(bindings);

/// Every binding, in the order `Pending::Hook` indexes them.
pub(crate) fn all() -> impl Iterator<Item = &'static Binding> {
    GAME.iter().chain(COMBAT).chain(MOVEMENT).chain(NET)
}

/// A handler closure. A game handler gets the game state first; a combat one does not.
macro_rules! handler {
    (game ($($p:ident)*) $body:block) => {
        move |_game, $($p),*| $body
    };
    (combat ($($p:ident)*) $body:block) => {
        move |$($p),*| $body
    };
    (movement ($($p:ident)*) $body:block) => {
        move |$($p),*| $body
    };
    (net ($($p:ident)*) $body:block) => {
        move |$($p),*| $body
    };
}

/// Whether an argument is a whole model file, megabytes at times. Such a one is not
/// pushed to the handler, which reads it with `hl.model_data` when it wants it.
fn is_model_file(hook: &str, arg: &str) -> bool {
    matches!(hook, "load_brush_model" | "load_studio_model") && arg == "data"
}

macro_rules! binder {
    ($name:ident, $g:tt, $({ $field:ident $pre:ident $post:ident $on:literal $on_post:literal [$($arg:ident)*] [$($fixed:ident)*] })*) => {
        #[allow(unused_variables, unused_mut, unused_assignments, unused_unsafe)]
        fn $name<G: 'static>(
            reg: &mut Registrar<'_, G>,
            rt: &Arc<Runtime>,
            rf: std::ffi::c_int,
            binding: &Binding,
            class: Option<Box<Filter>>,
        ) {
            $(if binding.hook == stringify!($field) {
                let rt = Arc::clone(rt);
                if binding.post {
                    let _ = reg.$post(PRIORITY_DEFAULT, handler!($g (eng a r) {
                        if let Some(f) = &class {
                            let mut subject = None;
                            let mut n = 0;
                            $(
                                if n == f.arg {
                                    subject = a.$arg.entity();
                                }
                                n += 1;
                            )*
                            if !f.passes(eng, subject) {
                                return gs_hooks::Status::Ignored;
                            }
                        }
                        let mut model = None;
                        $(if is_model_file(stringify!($field), stringify!($arg)) {
                            model = a.$arg.byte_slice();
                        })*
                        let push = |l: *mut lua_State| {
                            // SAFETY: `hook` calls this on its open state.
                            unsafe {
                                0 $(+ if is_model_file(stringify!($field), stringify!($arg)) {
                                    0
                                } else {
                                    a.$arg.push(l)
                                })* + r.push(l)
                            }
                        };
                        const NAMES: &[&str] = &[$(stringify!($arg)),*];
                        rt.lending(model, || rt.hook(eng, rf, push, NAMES.len() + 1, None, $on_post))
                    }));
                } else {
                    let _ = reg.$pre(PRIORITY_DEFAULT, handler!($g (eng a) {
                        if let Some(f) = &class {
                            let mut subject = None;
                            let mut n = 0;
                            $(
                                if n == f.arg {
                                    subject = a.$arg.entity();
                                }
                                n += 1;
                            )*
                            if !f.passes(eng, subject) {
                                return gs_hooks::Status::Ignored;
                            }
                        }
                        const NAMES: &[&str] = &[$(stringify!($arg)),*];
                        let mut frame = Frame::new(NAMES);
                        frame.fixed = &[$(stringify!($fixed)),*];
                        let mut n = 0;
                        $(frame.kinds[n] = kind_of(&a.$arg); n += 1;)*
                        let mut model = None;
                        $(if is_model_file(stringify!($field), stringify!($arg)) {
                            model = a.$arg.byte_slice();
                        })*
                        let push = |l: *mut lua_State| {
                            // SAFETY: `hook` calls this on its open state.
                            unsafe {
                                0 $(+ if is_model_file(stringify!($field), stringify!($arg)) {
                                    0
                                } else {
                                    a.$arg.push(l)
                                })*
                            }
                        };
                        let status = rt.lending(model, || {
                            rt.hook(eng, rf, push, NAMES.len(), Some(&raw mut frame), $on)
                        });
                        for (index, value) in frame.edits {
                            let mut n = 0;
                            $(
                                if index == n {
                                    if let Some(v) = LuaValue::take(value) {
                                        a.$arg = v;
                                    }
                                    continue;
                                }
                                n += 1;
                            )*
                        }
                        status
                    }));
                }
                return;
            })*
        }
    };
}

macro_rules! game_binder {
    ($($hooks:tt)*) => { binder!(bind_game, game, $($hooks)*); };
}
macro_rules! combat_binder {
    ($($hooks:tt)*) => { binder!(bind_combat, combat, $($hooks)*); };
}
macro_rules! movement_binder {
    ($($hooks:tt)*) => { binder!(bind_movement, movement, $($hooks)*); };
}
macro_rules! net_binder {
    ($($hooks:tt)*) => { binder!(bind_net, net, $($hooks)*); };
}
gs_hooks::movement_lua_hooks!(movement_binder);
gs_hooks::net_lua_hooks!(net_binder);
gs_hooks::game_dll_lua_hooks!(game_binder);
gs_hooks::combat_lua_hooks!(combat_binder);

/// Registers the handler `rf` on the hook of binding `index`.
pub(crate) fn bind<G: 'static>(
    reg: &mut Registrar<'_, G>,
    rt: &Arc<Runtime>,
    index: usize,
    rf: std::ffi::c_int,
    class: Option<Box<Filter>>,
) {
    if let Some(b) = GAME.get(index) {
        bind_game(reg, rt, rf, b, class);
    } else if let Some(b) = COMBAT.get(index - GAME.len()) {
        bind_combat(reg, rt, rf, b, class);
    } else if let Some(b) = MOVEMENT.get(index - GAME.len() - COMBAT.len()) {
        bind_movement(reg, rt, rf, b, class);
    } else if let Some(b) = NET.get(index - GAME.len() - COMBAT.len() - MOVEMENT.len()) {
        bind_net(reg, rt, rf, b, class);
    }
}
