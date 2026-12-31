//! The `hl` calls on the world and its objects: handles, traces, searches, movement
//! helpers, model data and the player's view.

use std::ffi::{c_int, c_void, CStr};

use gs_hooks::actions::Value;
use gs_hooks::surface::{EngineApi, EntField, EntVars, TraceResult};
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded, guarded_raw};
use crate::vm::HostState;

/// A handle is a light userdata that no script can make: this number, plus the map,
/// the identity and the entity number. All of them lie in one LuaJIT pointer segment,
/// far from the server's own addresses.
pub(crate) const REF_BASE: u64 = 0x6A << 40;
const REF_SEGMENT: u32 = 39;

const FL_NOTARGET: u32 = 1 << 7;

/// What tells the object in slot `ent` from the one that had the slot before: the user
/// id of a player, the edict's serial else. None when there is no object.
pub(crate) fn identity(eng: &dyn EngineApi, ent: u16) -> Option<u32> {
    eng.ent(ent)?;
    if ent >= 1 && ent <= eng.max_clients() {
        return u32::try_from(eng.player_userid(ent)).ok();
    }
    eng.serial(ent)
}

fn handle(map: u32, identity: u32, ent: u16) -> u64 {
    REF_BASE | u64::from(map & 0x7f) << 32 | u64::from(identity & 0xffff) << 16 | u64::from(ent)
}

/// The handle of the object now in slot `ent`.
pub(crate) fn handle_in(eng: &dyn EngineApi, map: u32, ent: u16) -> Option<u64> {
    identity(eng, ent).map(|i| handle(map, i, ent))
}

pub(crate) fn handle_of(host: &mut HostState, ent: u16) -> Option<u64> {
    let map = host.map_serial;
    handle_in(engine(host).ok()?, map, ent)
}

pub(crate) fn is_handle(p: u64) -> bool {
    p >> REF_SEGMENT == REF_BASE >> REF_SEGMENT
}

/// The entity number of the handle `p`, when its object is still there.
fn resolve(host: &mut HostState, p: u64) -> Result<u16, String> {
    let (ent, map) = (p as u16, host.map_serial);
    let eng = engine(host)?;
    let now = identity(eng, ent).map(|i| handle(map, i, ent));
    if now == Some(p) {
        Ok(ent)
    } else {
        Err(format!("hl: the object {ent} of this handle is gone"))
    }
}

/// Puts the entity number in place of a handle at `idx`, for a value a handler gives back.
///
/// SAFETY: `l` is a running state and `idx` an absolute index in it.
pub(crate) unsafe fn deref_at(
    eng: &dyn EngineApi,
    map: u32,
    l: *mut lua_State,
    idx: c_int,
) -> Result<(), String> {
    if lua_type(l, idx) != LUA_TLIGHTUSERDATA {
        return Ok(());
    }
    let p = lua_touserdata(l, idx) as usize as u64;
    if !is_handle(p) {
        return Ok(());
    }
    let ent = p as u16;
    if handle_in(eng, map, ent) != Some(p) {
        return Err(format!("hl: the object {ent} of this handle is gone"));
    }
    lua_pushnumber(l, f64::from(ent));
    lua_replace(l, idx);
    Ok(())
}

/// Puts the entity number in place of every handle among the arguments, so that each
/// call takes a handle wherever it takes a number.
///
/// SAFETY: `host` is the state's box and `l` a running state.
pub(crate) unsafe fn deref(host: *mut HostState, l: *mut lua_State) -> Result<(), String> {
    for i in 1..=lua_gettop(l) {
        if lua_type(l, i) != LUA_TLIGHTUSERDATA {
            continue;
        }
        let p = lua_touserdata(l, i) as usize as u64;
        if is_handle(p) {
            // SAFETY: the box lives as long as the state; this borrow ends here.
            let ent = resolve(unsafe { &mut *host }, p)?;
            lua_pushnumber(l, f64::from(ent));
            lua_replace(l, i);
        }
    }
    Ok(())
}

/// The entity number at `idx`, from a number or a handle.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn ent_at(
    host: &mut HostState,
    l: *mut lua_State,
    idx: c_int,
    what: &str,
) -> Result<u16, String> {
    if lua_type(l, idx) == LUA_TLIGHTUSERDATA {
        let p = lua_touserdata(l, idx) as usize as u64;
        if is_handle(p) {
            return resolve(host, p);
        }
    }
    number(l, idx)
        .filter(|n| n.fract() == 0.0 && (0.0..=65535.0).contains(n))
        .map(|n| n as u16)
        .ok_or_else(|| format!("hl.{what}: an entity number is expected"))
}

/// SAFETY: `l` is a running state.
unsafe fn number(l: *mut lua_State, idx: c_int) -> Option<f64> {
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum);
    (isnum != 0).then_some(n)
}

/// The finite number at `idx`, as the engine keeps it.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn float(l: *mut lua_State, idx: c_int, what: &str) -> Result<f32, String> {
    number(l, idx)
        .map(|n| n as f32)
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("hl.{what}: a finite number is expected"))
}

/// The point `{x, y, z}` at `idx`.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn vector(l: *mut lua_State, idx: c_int, what: &str) -> Result<[f32; 3], String> {
    let bad = || format!("hl.{what}: a point {{x, y, z}} of finite numbers is expected");
    if lua_type(l, idx) != LUA_TTABLE {
        return Err(bad());
    }
    let at = if idx < 0 {
        lua_gettop(l) + idx + 1
    } else {
        idx
    };
    let mut out = [0.0; 3];
    for (i, c) in out.iter_mut().enumerate() {
        lua_rawgeti(l, at, i as c_int + 1);
        let n = float(l, -1, what).map_err(|_| bad());
        lua_pop(l, 1);
        *c = n?;
    }
    Ok(out)
}

/// Pushes `{x, y, z}`.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push_vector(l: *mut lua_State, v: [f32; 3]) {
    lua_createtable(l, 3, 0);
    for (i, c) in v.iter().enumerate() {
        lua_pushnumber(l, f64::from(*c));
        lua_rawseti(l, -2, i as c_int + 1);
    }
}

/// SAFETY: `l` is a running state.
unsafe fn push_str(l: *mut lua_State, s: &str) {
    crate::life::push_text(l, s);
}

/// Pushes `t[name]` of the table at `at`, read raw. False, and nothing, when it is nil.
///
/// SAFETY: `l` is a running state and `at` a table's absolute index.
pub(crate) unsafe fn field(l: *mut lua_State, at: c_int, name: &str) -> bool {
    push_str(l, name);
    lua_rawget(l, at);
    if lua_type(l, -1) == LUA_TNIL {
        lua_pop(l, 1);
        return false;
    }
    true
}

/// A number field of the result table on top.
///
/// SAFETY: `l` is a running state with a table on top.
unsafe fn set_number(l: *mut lua_State, name: &CStr, n: f64) {
    lua_pushnumber(l, n);
    lua_setfield(l, -2, name.as_ptr());
}

/// SAFETY: `l` is a running state with a table on top.
unsafe fn set_bool(l: *mut lua_State, name: &CStr, b: bool) {
    lua_pushboolean(l, c_int::from(b));
    lua_setfield(l, -2, name.as_ptr());
}

pub(crate) fn vars<'a>(
    eng: &'a dyn EngineApi,
    ent: u16,
    what: &str,
) -> Result<&'a EntVars, String> {
    eng.ent(ent)
        .ok_or_else(|| format!("hl.{what}: there is no entity {ent}"))
}

/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push_trace(l: *mut lua_State, t: &TraceResult) {
    lua_createtable(l, 0, 11);
    set_number(l, c"hit", f64::from(t.hit));
    set_number(l, c"fraction", f64::from(t.fraction));
    push_vector(l, t.end_pos);
    lua_setfield(l, -2, c"pos".as_ptr());
    push_vector(l, t.plane_normal);
    lua_setfield(l, -2, c"normal".as_ptr());
    set_number(l, c"dist", f64::from(t.plane_dist));
    set_number(l, c"hitgroup", f64::from(t.hitgroup));
    set_bool(l, c"start_solid", t.start_solid);
    set_bool(l, c"all_solid", t.all_solid);
    set_bool(l, c"open", t.in_open);
    set_bool(l, c"water", t.in_water);
}

/// `hl.ref(ent)`: a handle of the object now in slot `ent`.
unsafe extern "C-unwind" fn make(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "ref")?;
        let map = host.map_serial;
        let id = identity(engine(host)?, ent)
            .ok_or_else(|| format!("hl.ref: there is no entity {ent}"))?;
        lua_pushlightuserdata(l, handle(map, id, ent) as usize as *mut c_void);
        Ok(1)
    })
}

/// `hl.valid(ent_or_ref)`.
unsafe extern "C-unwind" fn valid(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        engine(host)?;
        let there = match ent_at(host, l, 1, "valid") {
            Ok(ent) => engine(host)?.ent(ent).is_some(),
            Err(_) => false,
        };
        lua_pushboolean(l, c_int::from(there));
        Ok(1)
    })
}

/// `hl.ent(ent_or_ref)`: the number; an error for a stale handle.
unsafe extern "C-unwind" fn ent_number(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "ent")?;
        lua_pushnumber(l, f64::from(ent));
        Ok(1)
    })
}

/// SAFETY: `l` is a running state and the value at `idx` names a hull.
unsafe fn hull(l: *mut lua_State, idx: c_int) -> Result<i32, String> {
    let n = if lua_type(l, idx) == LUA_TSTRING {
        match arg_bytes(l, idx)? {
            b"point" => Some(0),
            b"human" => Some(1),
            b"large" => Some(2),
            b"head" => Some(3),
            _ => None,
        }
    } else {
        number(l, idx)
            .filter(|n| n.fract() == 0.0 && (0.0..=3.0).contains(n))
            .map(|n| n as i32)
    };
    n.ok_or_else(|| "hl.trace: hull is point, human, large or head".to_string())
}

/// `hl.trace(from, to[, {hull=, ignore=, monsters=, glass=, model=, box=}])`.
unsafe extern "C-unwind" fn trace(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let from = vector(l, 1, "trace")?;
        let to = vector(l, 2, "trace")?;
        let (mut shape, mut ignore, mut model, mut as_box) = (None, None, None, None);
        let mut flags = 0;
        if lua_type(l, 3) == LUA_TTABLE {
            if field(l, 3, "hull") {
                shape = Some(hull(l, -1)?);
                lua_pop(l, 1);
            }
            for (name, slot) in [
                ("ignore", &mut ignore),
                ("model", &mut model),
                ("box", &mut as_box),
            ] {
                if field(l, 3, name) {
                    *slot = Some(ent_at(host, l, -1, "trace")?);
                    lua_pop(l, 1);
                }
            }
            for (name, bit) in [("monsters", 1), ("glass", 0x100)] {
                if field(l, 3, name) {
                    if lua_toboolean(l, -1) == 0 {
                        flags |= bit;
                    }
                    lua_pop(l, 1);
                }
            }
        } else if lua_gettop(l) >= 3 && lua_type(l, 3) != LUA_TNIL {
            return Err("hl.trace: the options are a table".to_string());
        }
        let eng = engine(host)?;
        for e in [ignore, model, as_box].into_iter().flatten() {
            vars(eng, e, "trace")?;
        }
        let out = match (model, as_box, shape) {
            (Some(m), _, shape) => eng.trace_model(from, to, shape.unwrap_or(0), m),
            (None, Some(b), _) => eng.trace_monster_hull(b, from, to, flags, ignore),
            (None, None, Some(h)) => eng.trace_hull(from, to, flags, h, ignore),
            (None, None, None) => eng.trace_line(from, to, flags, ignore),
        };
        push_trace(l, &out);
        Ok(1)
    })
}

/// `hl.last_trace()`: the engine's trace globals, as the last trace of the game left them.
unsafe extern "C-unwind" fn last_trace(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let t = engine(host)?.global_trace();
        push_trace(l, &t);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn point_contents(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let p = vector(l, 1, "point_contents")?;
        let contents = engine(host)?.point_contents(p);
        lua_pushnumber(l, f64::from(contents));
        Ok(1)
    })
}

fn eye(v: &EntVars) -> [f32; 3] {
    std::array::from_fn(|i| v.origin[i] + v.view_ofs[i])
}

/// `hl.visible(ent, ent_or_point)`: whether the eyes of `ent` see the target. Nothing
/// sees a target that is flagged as no target.
unsafe extern "C-unwind" fn visible(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let looker = ent_at(host, l, 1, "visible")?;
        let (target, point) = if lua_type(l, 2) == LUA_TTABLE {
            (None, Some(vector(l, 2, "visible")?))
        } else {
            (Some(ent_at(host, l, 2, "visible")?), None)
        };
        let eng = engine(host)?;
        let from = eye(vars(eng, looker, "visible")?);
        let (to, solid) = match target {
            None => (point.unwrap_or_default(), None),
            Some(t) => {
                let v = vars(eng, t, "visible")?;
                if v.flags & FL_NOTARGET != 0 {
                    lua_pushboolean(l, 0);
                    return Ok(1);
                }
                (eye(v), Some((t, v.solid)))
            }
        };
        // The target does not block the look at itself.
        if let Some(v) = solid.and_then(|(t, _)| eng.ent_mut(t)) {
            v.solid = 0;
        }
        let trace = eng.trace_line(from, to, 0, Some(looker));
        if let Some((t, was)) = solid {
            if let Some(v) = eng.ent_mut(t) {
                v.solid = was;
            }
        }
        let seen = !(trace.in_open && trace.in_water) && trace.fraction == 1.0;
        lua_pushboolean(l, c_int::from(seen));
        Ok(1)
    })
}

/// What `hl.find` asks for.
#[derive(Default)]
struct Query {
    class: Option<String>,
    targetname: Option<String>,
    target: Option<String>,
    model: Option<String>,
    owner: Option<u16>,
    near: Option<([f32; 3], f32)>,
    within: Option<([f32; 3], [f32; 3])>,
    after: u16,
}

impl Query {
    /// Whether `v` has all that was asked, past what the walk itself checked.
    fn fits(&self, v: &EntVars) -> bool {
        let same = |want: &Option<String>, have: &str| want.as_deref().is_none_or(|w| w == have);
        same(&self.class, &v.classname)
            && same(&self.targetname, &v.targetname)
            && same(&self.target, &v.target)
            && same(&self.model, &v.model)
            && self.owner.is_none_or(|o| v.owner == Some(o))
            && self.within.is_none_or(|(mins, maxs)| {
                (0..3).all(|i| v.absmin[i] <= maxs[i] && v.absmax[i] >= mins[i])
            })
    }

    /// The entities that fit, in the order of their numbers. One walk of the list: by the
    /// engine's radius search or string search when the query has one, so that order and
    /// edge cases are theirs.
    fn run(&self, eng: &mut dyn EngineApi) -> Vec<u16> {
        let mut out = Vec::new();
        let string = [
            (&self.class, EntField::ClassName),
            (&self.targetname, EntField::TargetName),
            (&self.target, EntField::Target),
        ]
        .into_iter()
        .find_map(|(want, field)| Some((want.as_deref()?, field)));
        let mut at = self.after;
        let mut keep = |eng: &mut dyn EngineApi, e: u16| {
            if eng.ent(e).is_some_and(|v| self.fits(v)) {
                out.push(e);
            }
        };
        if let Some((org, radius)) = self.near {
            while let Some(e) = eng.find_entity_in_sphere(Some(at), org, radius) {
                keep(eng, e);
                at = e;
            }
        } else if let Some((value, field)) = string {
            while let Some(e) = eng.find_entity_by_string(Some(at), field, value) {
                keep(eng, e);
                at = e;
            }
        } else {
            let end = u16::try_from(eng.entity_count().1).unwrap_or(u16::MAX);
            for e in at.saturating_add(1)..end {
                if eng.ent(e).is_some_and(|v| !v.classname.is_empty()) {
                    keep(eng, e);
                }
            }
        }
        out
    }
}

/// SAFETY: `l` is a running state with the query table at 1.
unsafe fn query(host: &mut HostState, l: *mut lua_State) -> Result<Query, String> {
    let mut q = Query::default();
    if lua_type(l, 1) != LUA_TTABLE {
        return Err("hl.find: a table is expected".to_string());
    }
    // A misspelt name would widen the search to every entity.
    lua_pushnil(l);
    while lua_next(l, 1) != 0 {
        lua_pop(l, 1);
        let known = lua_type(l, -1) == LUA_TSTRING
            && matches!(
                arg_bytes(l, -1)?,
                b"class"
                    | b"targetname"
                    | b"target"
                    | b"model"
                    | b"owner"
                    | b"near"
                    | b"radius"
                    | b"box"
                    | b"after"
            );
        if !known {
            return Err(
                "hl.find: it takes class, targetname, target, model, owner, near, \
                        radius, box and after"
                    .to_string(),
            );
        }
    }
    for (name, slot) in [
        ("class", &mut q.class),
        ("targetname", &mut q.targetname),
        ("target", &mut q.target),
        ("model", &mut q.model),
    ] {
        if field(l, 1, name) {
            *slot = Some(gs_proto::text::decode(arg_bytes(l, -1)?).into_owned());
            lua_pop(l, 1);
        }
    }
    if field(l, 1, "owner") {
        q.owner = Some(ent_at(host, l, -1, "find")?);
        lua_pop(l, 1);
    }
    if field(l, 1, "after") {
        q.after = ent_at(host, l, -1, "find")?;
        lua_pop(l, 1);
    }
    if field(l, 1, "near") {
        let org = if lua_type(l, -1) == LUA_TTABLE {
            vector(l, -1, "find")?
        } else {
            let e = ent_at(host, l, -1, "find")?;
            vars(engine(host)?, e, "find")?.origin
        };
        lua_pop(l, 1);
        if !field(l, 1, "radius") {
            return Err("hl.find: near needs a radius".to_string());
        }
        q.near = Some((org, float(l, -1, "find")?));
        lua_pop(l, 1);
    } else if field(l, 1, "radius") {
        return Err("hl.find: radius needs near".to_string());
    }
    if field(l, 1, "box") {
        if lua_type(l, -1) != LUA_TTABLE {
            return Err("hl.find: box is {mins, maxs}".to_string());
        }
        let at = lua_gettop(l);
        lua_rawgeti(l, at, 1);
        lua_rawgeti(l, at, 2);
        q.within = Some((vector(l, at + 1, "find")?, vector(l, at + 2, "find")?));
        lua_pop(l, 3);
    }
    Ok(q)
}

/// `hl.find(query)`: the entity numbers that fit, lowest first.
unsafe extern "C-unwind" fn find(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let q = query(host, l)?;
        let found = q.run(engine(host)?);
        lua_createtable(l, found.len() as c_int, 0);
        for (i, e) in found.iter().enumerate() {
            lua_pushnumber(l, f64::from(*e));
            lua_rawseti(l, -2, i as c_int + 1);
        }
        Ok(1)
    })
}

/// `hl.entity_count()`: the entities in use and the most there can be.
unsafe extern "C-unwind" fn entity_count(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let (used, most) = engine(host)?.entity_count();
        lua_pushnumber(l, used as f64);
        lua_pushnumber(l, most as f64);
        Ok(2)
    })
}

/// Queues the game's Touch for each trigger that a step ran into, in the engine's order.
/// The engine calls it inside the step; a script's call gets it at the queue's point.
///
/// # Safety
/// Called from inside one call of a script, as `engine` is.
pub(crate) unsafe fn queue_touches(
    host: &mut HostState,
    touched: Vec<(u16, u16)>,
) -> Result<(), String> {
    if touched.is_empty() {
        return Ok(());
    }
    let (Some(eng), Some(actions)) = (host.eng, host.actions.clone()) else {
        return Ok(());
    };
    for (trigger, ent) in touched {
        let values = vec![Value::Int(trigger.into()), Value::Int(ent.into())];
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        actions.run_named(unsafe { &mut *eng }, "call_touch", values)?;
    }
    Ok(())
}

/// `hl.walk_move(ent, yaw, dist)`.
unsafe extern "C-unwind" fn walk_move(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "walk_move")?;
        let yaw = float(l, 2, "walk_move")?;
        let dist = float(l, 3, "walk_move")?;
        let eng = engine(host)?;
        if ent <= eng.max_clients() {
            return Err("hl.walk_move: the world and players do not walk this way".to_string());
        }
        vars(eng, ent, "walk_move")?;
        let mut touched = Vec::new();
        let moved = eng.walk_move(ent, yaw, dist, 0, &mut touched);
        queue_touches(host, touched)?;
        lua_pushboolean(l, c_int::from(moved));
        Ok(1)
    })
}

/// `hl.on_floor(ent)`: whether all of its box stands on something.
unsafe extern "C-unwind" fn on_floor(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "on_floor")?;
        let eng = engine(host)?;
        vars(eng, ent, "on_floor")?;
        let stands = eng.check_bottom(ent);
        lua_pushboolean(l, c_int::from(stands));
        Ok(1)
    })
}

/// `hl.drop_to_floor(ent)`: 1 when it was put on the floor, 0 with no floor within 256
/// units, -1 inside something solid.
unsafe extern "C-unwind" fn drop_to_floor(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "drop_to_floor")?;
        let eng = engine(host)?;
        if ent == 0 {
            return Err("hl.drop_to_floor: the world does not move".to_string());
        }
        vars(eng, ent, "drop_to_floor")?;
        let done = eng.drop_to_floor(ent);
        lua_pushnumber(l, f64::from(done));
        Ok(1)
    })
}

/// `hl.global(name)`: a variable of the engine, read only.
unsafe extern "C-unwind" fn global(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = arg_bytes(l, 1)?;
        let eng = engine(host)?;
        match name {
            b"time" => lua_pushnumber(l, f64::from(eng.time())),
            b"frametime" => lua_pushnumber(l, f64::from(eng.frametime())),
            b"maxclients" => lua_pushnumber(l, f64::from(eng.max_clients())),
            b"maxentities" => lua_pushnumber(l, eng.entity_count().1 as f64),
            b"mapname" => push_str(l, eng.map_name()),
            b"v_forward" => push_vector(l, eng.v_forward()),
            // StartFrame makes it 1 in every frame.
            b"teamplay" => lua_pushnumber(l, 1.0),
            b"deathmatch" | b"coop" => {
                let cvar = match name {
                    b"deathmatch" => "deathmatch",
                    _ => "coop",
                };
                let value = eng.cvar_get_float(gs_hooks::surface::CvarRef::Name(cvar));
                lua_pushnumber(l, f64::from(value));
            }
            _ => return Err("hl.global: there is no such variable".to_string()),
        }
        Ok(1)
    })
}

/// `hl.angle_vectors(angles)`: forward, right and up, as the engine makes them.
unsafe extern "C-unwind" fn angle_vectors(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        let angles = vector(l, 1, "angle_vectors")?;
        for v in gs_bsp::mathlib::angle_vectors(angles) {
            push_vector(l, v);
        }
        Ok(3)
    })
}

/// `hl.vector_angles(direction)`: pitch, yaw and roll of a direction.
unsafe extern "C-unwind" fn vector_angles(l: *mut lua_State) -> lua_Ret {
    guarded(l, |_, l| {
        let direction = vector(l, 1, "vector_angles")?;
        push_vector(l, gs_bsp::mathlib::vector_angles(direction));
        Ok(1)
    })
}

/// The studio model of entity `ent`.
fn model_of(
    eng: &dyn EngineApi,
    ent: u16,
    what: &str,
) -> Result<std::sync::Arc<gs_studio::Model>, String> {
    let index = vars(eng, ent, what)?.modelindex;
    eng.studio_model(index)
        .ok_or_else(|| format!("hl.{what}: entity {ent} has no studio model"))
}

/// `hl.lookup_sequence(ent, label)`: the sequence's number, its frame rate and ground
/// speed; nil when the model has none of that name.
unsafe extern "C-unwind" fn lookup_sequence(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "lookup_sequence")?;
        let label = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
        let model = model_of(engine(host)?, ent, "lookup_sequence")?;
        let found = model
            .sequences()
            .iter()
            .enumerate()
            .find(|(_, s)| s.is_labelled(&label));
        let Some((index, s)) = found else {
            lua_pushnil(l);
            return Ok(1);
        };
        let [x, y, z] = s.linearmovement;
        let (rate, speed) = if s.numframes > 1 {
            let last = (s.numframes - 1) as f32;
            let len = (x * x + y * y + z * z).sqrt();
            (s.fps * 256.0 / last, len * s.fps / last)
        } else {
            (256.0, 0.0)
        };
        lua_pushnumber(l, index as f64);
        lua_pushnumber(l, f64::from(rate));
        lua_pushnumber(l, f64::from(speed));
        Ok(3)
    })
}

/// `hl.set_controller(ent, index, value)`: turns bone controller `index` (0 to 3, 4 is
/// the mouth) to `value` degrees or units, within the model's range.
unsafe extern "C-unwind" fn set_controller(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "set_controller")?;
        let index = number(l, 2)
            .filter(|n| n.fract() == 0.0 && (0.0..=4.0).contains(n))
            .ok_or("hl.set_controller: the controller is 0 to 4")? as usize;
        let value = float(l, 3, "set_controller")?;
        let eng = engine(host)?;
        let model = model_of(eng, ent, "set_controller")?;
        let v = eng.ent_mut(ent).ok_or("hl.set_controller: no entity")?;
        model.set_controller(&mut v.controller, &mut v.blending, index, value);
        Ok(0)
    })
}

/// `hl.model_bounds(ent[, sequence])`: mins and maxs that the model file names.
unsafe extern "C-unwind" fn model_bounds(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "model_bounds")?;
        let sequence = match lua_type(l, 2) {
            t if t == LUA_TNIL || lua_gettop(l) < 2 => None,
            _ => Some(
                number(l, 2)
                    .filter(|n| n.fract() == 0.0 && *n >= 0.0)
                    .ok_or("hl.model_bounds: the sequence is 0 or more")? as usize,
            ),
        };
        let model = model_of(engine(host)?, ent, "model_bounds")?;
        let (mins, maxs) = model
            .named_bounds(sequence)
            .ok_or("hl.model_bounds: the model has no such sequence")?;
        push_vector(l, mins);
        push_vector(l, maxs);
        Ok(2)
    })
}

/// `hl.decal_index(name)`: nil when there is no such decal.
unsafe extern "C-unwind" fn decal_index(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = gs_proto::text::decode(arg_bytes(l, 1)?).into_owned();
        match engine(host)?.decal_index(&name) {
            -1 => lua_pushnil(l),
            i => lua_pushnumber(l, f64::from(i)),
        }
        Ok(1)
    })
}

/// `hl.attach_view(player[, ent])`: the player looks from `ent`; with no entity, or the
/// player itself, from their own eyes again.
unsafe extern "C-unwind" fn attach_view(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = ent_at(host, l, 1, "attach_view")?;
        let target = if lua_gettop(l) < 2 || lua_type(l, 2) == LUA_TNIL {
            player
        } else {
            ent_at(host, l, 2, "attach_view")?
        };
        let eng = engine(host)?;
        if player == 0 || player > eng.max_clients() || eng.player_userid(player) < 0 {
            return Err("hl.attach_view: a connected player is expected".to_string());
        }
        vars(eng, target, "attach_view")?;
        eng.set_view(player, target);
        Ok(0)
    })
}

/// `hl.light_style(style, pattern)`: the light pattern of a style for everybody, kept
/// for those who join.
unsafe extern "C-unwind" fn light_style(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let style = number(l, 1)
            .filter(|n| n.fract() == 0.0 && (0.0..=63.0).contains(n))
            .ok_or("hl.light_style: a style of 0 to 63 is expected")? as u8;
        let pattern = arg_bytes(l, 2)?;
        if pattern.len() > 63 || !pattern.iter().all(u8::is_ascii_lowercase) {
            return Err("hl.light_style: a pattern is up to 63 letters a to z".to_string());
        }
        let pattern = gs_proto::text::decode(pattern).into_owned();
        engine(host)?.light_style(style, &pattern);
        Ok(0)
    })
}

/// `hl.cmd(player)`: the command whose CmdStart is running, nil at any other time.
unsafe extern "C-unwind" fn cmd(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = ent_at(host, l, 1, "cmd")?;
        let Some(&mut cmd) = engine(host)?.running_cmd(player) else {
            lua_pushnil(l);
            return Ok(1);
        };
        lua_createtable(l, 0, 7);
        let fields: [(&CStr, f64); 6] = [
            (c"buttons", cmd.buttons.into()),
            (c"impulse", cmd.impulse.into()),
            (c"forwardmove", cmd.forwardmove.into()),
            (c"sidemove", cmd.sidemove.into()),
            (c"upmove", cmd.upmove.into()),
            (c"msec", cmd.msec.into()),
        ];
        for (name, value) in fields {
            lua_pushnumber(l, value);
            lua_setfield(l, -2, name.as_ptr());
        }
        lua_createtable(l, 3, 0);
        for (i, a) in cmd.viewangles.iter().enumerate() {
            lua_pushnumber(l, f64::from(*a));
            lua_rawseti(l, -2, i as c_int + 1);
        }
        lua_setfield(l, -2, c"viewangles".as_ptr());
        Ok(1)
    })
}

/// `hl.set_cmd(player, field, value...)`: changes the command before the move runs on it.
unsafe extern "C-unwind" fn set_cmd(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = ent_at(host, l, 1, "set_cmd")?;
        let field = arg_bytes(l, 2)?.to_vec();
        let whole = |most: f64| {
            number(l, 3)
                .filter(|n| n.fract() == 0.0 && (0.0..=most).contains(n))
                .ok_or_else(|| format!("hl.set_cmd: a whole number from 0 to {most} is expected"))
        };
        let eng = engine(host)?;
        let cmd = eng
            .running_cmd(player)
            .ok_or("hl.set_cmd: it works inside on_cmd_start, for that player")?;
        match field.as_slice() {
            b"buttons" => cmd.buttons = whole(65535.0)? as u16,
            b"impulse" => cmd.impulse = whole(255.0)? as u8,
            b"forwardmove" => cmd.forwardmove = float(l, 3, "set_cmd")?,
            b"sidemove" => cmd.sidemove = float(l, 3, "set_cmd")?,
            b"upmove" => cmd.upmove = float(l, 3, "set_cmd")?,
            b"viewangles" => {
                let angles = [
                    float(l, 3, "set_cmd")?,
                    float(l, 4, "set_cmd")?,
                    float(l, 5, "set_cmd")?,
                ];
                cmd.viewangles = angles;
            }
            _ => {
                return Err("hl.set_cmd: the fields are buttons, impulse, forwardmove, \
                            sidemove, upmove and viewangles"
                    .to_string())
            }
        }
        Ok(0)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 25] = [
    (c"cmd", cmd),
    (c"set_cmd", set_cmd),
    (c"ref", make),
    (c"valid", valid),
    (c"ent", ent_number),
    (c"trace", trace),
    (c"last_trace", last_trace),
    (c"point_contents", point_contents),
    (c"visible", visible),
    (c"find", find),
    (c"entity_count", entity_count),
    (c"walk_move", walk_move),
    (c"on_floor", on_floor),
    (c"drop_to_floor", drop_to_floor),
    (c"global", global),
    (c"angle_vectors", angle_vectors),
    (c"vector_angles", vector_angles),
    (c"lookup_sequence", lookup_sequence),
    (c"set_controller", set_controller),
    (c"model_bounds", model_bounds),
    (c"decal_index", decal_index),
    (c"attach_view", attach_view),
    (c"light_style", light_style),
    (c"set_speak", crate::players::set_speak),
    (c"speak", crate::players::speak),
];
