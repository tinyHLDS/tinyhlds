//! The callbacks of single objects (`hl.on_object`) and the cameras of `hl.set_view`.

use gs_proto::text::Text as _;
use std::ffi::{c_int, CStr};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};

use gs_hooks::surface::EngineApi;
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::Registrar;
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded, handler_ref};
use crate::vm::{HostState, Runtime};
use crate::world::{self, ent_at, field};

/// The most objects one script watches.
const MAX_OBJECTS: usize = 2048;
/// The callbacks an object can have, in the order of `Object::handlers`.
const KINDS: [&str; 4] = ["touch", "think", "blocked", "use"];
const TOUCH: usize = 0;
const THINK: usize = 1;
const BLOCKED: usize = 2;
const USE: usize = 3;
/// Kill the entity at the next physics frame.
const FL_KILLME: u32 = 1 << 30;

/// Set for the callbacks that some object of this script had once. The hooks of the others
/// have nothing to do.
pub(crate) type Used = [Arc<AtomicBool>; KINDS.len()];

/// Set once a script of this process made a camera: later script sets clear its marks.
static CAMERAS: LazyLock<Arc<AtomicBool>> = LazyLock::new(Default::default);

pub(crate) struct Object {
    /// The handle of the object that the callbacks were set on.
    handle: u64,
    handlers: [Option<c_int>; 4],
}

/// Lets go of the callbacks of `ent`.
///
/// SAFETY: `l` is the running state of `host`.
unsafe fn forget(host: &mut HostState, l: *mut lua_State, ent: u16) {
    if let Some(o) = host.objects.remove(&ent) {
        for rf in o.handlers.into_iter().flatten() {
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
        }
    }
}

/// `hl.on_object(ent, {touch=, think=, blocked=, use=})`; nil ends them.
unsafe extern "C-unwind" fn on_object(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "on_object")?;
        if lua_type(l, 2) == LUA_TNIL || lua_gettop(l) < 2 {
            forget(host, l, ent);
            return Ok(0);
        }
        if lua_type(l, 2) != LUA_TTABLE {
            return Err("hl.on_object: a table of functions is expected".to_string());
        }
        let handle = world::handle_of(host, ent)
            .ok_or_else(|| format!("hl.on_object: there is no entity {ent}"))?;
        // A misspelt name would be a callback that never runs.
        lua_pushnil(l);
        while lua_next(l, 2) != 0 {
            let function = lua_isfunction(l, -1);
            lua_pop(l, 1);
            let known = lua_type(l, -1) == LUA_TSTRING
                && KINDS.iter().any(|k| arg_bytes(l, -1) == Ok(&k.raw()));
            if !known || !function {
                return Err(
                    "hl.on_object: it takes the functions touch, think, blocked and use"
                        .to_string(),
                );
            }
        }
        forget(host, l, ent);
        if host.objects.len() >= MAX_OBJECTS {
            return Err(format!("hl.on_object: at most {MAX_OBJECTS} objects"));
        }
        let mut handlers = [None; 4];
        for ((kind, slot), used) in KINDS.iter().zip(&mut handlers).zip(&host.objects_used) {
            if field(l, 2, kind) {
                *slot = Some(handler_ref(l, lua_gettop(l), "on_object")?);
                used.store(true, Relaxed);
                lua_pop(l, 1);
            }
        }
        host.objects.insert(ent, Object { handle, handlers });
        Ok(0)
    })
}

impl Runtime {
    /// Runs the callback `kind` of the object `ent`, when it has one.
    fn object_event(
        &self,
        eng: &mut dyn EngineApi,
        ent: u16,
        kind: usize,
        others: &[Option<f64>],
    ) -> Status<()> {
        let host = self.host();
        let Some(object) = host.objects.get(&ent) else {
            return Status::Ignored;
        };
        if world::handle_in(eng, host.map_serial, ent) != Some(object.handle) {
            // SAFETY: the state is open.
            unsafe { forget(host, self.l, ent) };
            return Status::Ignored;
        }
        let Some(rf) = object.handlers[kind] else {
            return Status::Ignored;
        };
        let push = |l: *mut lua_State| {
            // SAFETY: `hook` calls this on its open state.
            unsafe {
                lua_pushnumber(l, f64::from(ent));
                for other in others {
                    match other {
                        Some(n) => lua_pushnumber(l, *n),
                        None => lua_pushnil(l),
                    }
                }
            }
            others.len() as c_int + 1
        };
        self.hook::<()>(eng, rf, push, others.len() + 1, None, "on_object")
    }
}

/// Moves the camera of `player`, when it has one (PlayerPostThink).
fn follow(eng: &mut dyn EngineApi, common: &crate::players::Shared, map: u32, player: u16) {
    let mut common = crate::players::lock(common);
    let Some(&(camera, mode)) = common.cameras.get(&player) else {
        // A mark left by a camera of an earlier map or script set.
        see_through(eng, player, false);
        return;
    };
    let cam = camera as u16;
    if world::handle_in(eng, map, cam) != Some(camera) {
        common.cameras.remove(&player);
        // A handler of the view or of its message may want the lock.
        drop(common);
        eng.set_view(player, player);
        see_through(eng, player, false);
        return;
    }
    drop(common);
    // A camera that stands where it is.
    if mode == 0 {
        return;
    }
    let Some(v) = eng.ent(player) else {
        return;
    };
    let from: [f32; 3] = std::array::from_fn(|i| v.origin[i] + v.view_ofs[i]);
    let mut angles = v.v_angle;
    let aim: [f32; 3] = std::array::from_fn(|i| v.v_angle[i] + v.punchangle[i]);
    let [forward, right, up] = gs_bsp::mathlib::angle_vectors(aim);
    let end: [f32; 3] = std::array::from_fn(|i| match mode {
        1 => from[i] - forward[i] * 128.0,
        2 => from[i] - (forward[i] * 32.0 - (right[i] * 15.0 + up[i] * 15.0)),
        _ if i == 2 => from[i] + 2048.0,
        _ => from[i],
    });
    // The view from above stops at monsters and players too.
    let trace = eng.trace_line(from, end, i32::from(mode != 3), Some(player));
    let mut at = trace.end_pos;
    if mode == 3 {
        at[2] -= 40.0;
        angles = [90.0, angles[1], 0.0];
    }
    eng.set_origin(cam, at);
    if let Some(c) = eng.ent_mut(cam) {
        c.angles = angles;
    }
}

/// Marks whether `player` is sent its own body see-through, as under a camera.
fn see_through(eng: &mut dyn EngineApi, player: u16, on: bool) {
    if let Some(taps) = eng.taps() {
        taps.set_see_through(player, on);
    }
}

/// The hooks that run the callbacks and move the cameras.
pub(crate) fn hooks<G: 'static>(reg: &mut Registrar<'_, G>, rt: &Arc<Runtime>) {
    let n = |e: u16| Some(f64::from(e));
    let used = rt.host().objects_used.clone();
    let r = Arc::clone(rt);
    reg.only_while(&used[TOUCH], |reg| {
        reg.pre_touch(PRIORITY_DEFAULT, move |_, eng, a| {
            r.object_event(eng, a.touched, TOUCH, &[n(a.other)])
        });
    });
    let r = Arc::clone(rt);
    reg.only_while(&used[THINK], |reg| {
        reg.pre_think(PRIORITY_DEFAULT, move |_, eng, a| {
            r.object_event(eng, a.ent, THINK, &[])
        });
    });
    let r = Arc::clone(rt);
    reg.only_while(&used[BLOCKED], |reg| {
        reg.pre_blocked(PRIORITY_DEFAULT, move |_, eng, a| {
            r.object_event(eng, a.pusher, BLOCKED, &[n(a.other)])
        });
    });
    let r = Arc::clone(rt);
    reg.pre_release_entity_private_data(PRIORITY_DEFAULT, move |_, _, a| {
        let host = r.host();
        // SAFETY: the state is open.
        unsafe { forget(host, r.l, a.ent) };
        Status::Ignored
    });
    if reg.has_combat() {
        let r = Arc::clone(rt);
        reg.only_while(&used[USE], |reg| {
            reg.pre_use_entity(PRIORITY_DEFAULT, move |eng, a| {
                let by = |e: Option<u16>| e.map(f64::from);
                let others = [
                    by(a.activator),
                    by(a.caller),
                    Some(f64::from(a.use_type)),
                    Some(f64::from(a.value)),
                ];
                r.object_event(eng, a.ent, USE, &others)
            });
        });
    }
    let common = rt.common();
    let r = Arc::clone(rt);
    reg.only_while(&CAMERAS, |reg| {
        reg.pre_player_post_think(PRIORITY_DEFAULT, move |_, eng, a| {
            let map = r.host().map_serial;
            follow(eng, &common, map, a.ent);
            Status::Ignored
        });
    });
    let common = rt.common();
    reg.pre_client_disconnect(PRIORITY_DEFAULT, move |_, eng, a| {
        if let Some((camera, _)) = crate::players::lock(&common).cameras.remove(&a.ent) {
            see_through(eng, a.ent, false);
            if let Some(v) = eng.ent_mut(camera as u16) {
                v.flags |= FL_KILLME;
            }
        }
        Status::Ignored
    });
}

/// `core.camera(player[, camera, mode])`: sets or ends the camera that follows the
/// player, and returns the one there was.
pub(crate) unsafe extern "C-unwind" fn camera(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = ent_at(host, l, 1, "set_view")?;
        let common = Arc::clone(&host.common);
        let next = match lua_gettop(l) {
            1 => None,
            _ => {
                let cam = ent_at(host, l, 2, "set_view")?;
                let mode = lua_tonumberx(l, 3, std::ptr::null_mut()) as u8;
                world::handle_of(host, cam).map(|h| (h, mode))
            }
        };
        let eng = engine(host)?;
        if player == 0 || player > eng.max_clients() || eng.player_userid(player) < 0 {
            return Err("hl.set_view: a connected player is expected".to_string());
        }
        if next.is_some() {
            CAMERAS.store(true, Relaxed);
        }
        let mut common = crate::players::lock(&common);
        let was = match next {
            Some(next) => common.cameras.insert(player, next),
            None => common.cameras.remove(&player),
        };
        see_through(eng, player, next.is_some());
        match was {
            Some((was, _)) if eng.ent(was as u16).is_some() => {
                lua_pushnumber(l, f64::from(was as u16))
            }
            _ => lua_pushnil(l),
        }
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 1] = [(c"on_object", on_object)];
