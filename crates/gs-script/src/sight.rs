//! What a script sees and changes of the structs the engine and the game fill: what each
//! player is told about an object and about itself, a map's baselines and the results of
//! traces. A handler gets one stand-in table whose fields are read and written in place.

use gs_proto::text::Text as _;
use std::ffi::{c_char, c_int, c_void};
use std::sync::Arc;

use gs_hooks::surface::{ClientData, EngineApi, EntityState, TraceResult};
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::Registrar;
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded, guarded_raw, handler_ref, loading};
use crate::vm::{HostState, Pending, Runtime};

/// What the running handler's stand-in table shows.
pub(crate) enum Lent {
    /// `shown` is null for a baseline, which is always sent.
    State(*mut EntityState, *mut bool),
    Client(*mut ClientData),
    Trace(*mut TraceResult, TraceInput),
}

/// What a trace was asked for; a script only reads it.
#[derive(Clone, Copy)]
pub(crate) struct TraceInput {
    kind: &'static str,
    from: [f32; 3],
    to: [f32; 3],
    flags: i32,
    hull: i32,
    ignore: Option<u16>,
    ent: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    AddToFullPack,
    ClientData,
    Baseline,
    Trace,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Self::AddToFullPack => "on_add_to_full_pack",
            Self::ClientData => "on_client_data",
            Self::Baseline => "on_create_baseline",
            Self::Trace => "on_trace",
        }
    }

    /// The keys its filter table may have.
    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::AddToFullPack => &["player", "ent", "class"],
            Self::ClientData => &["player"],
            Self::Baseline => &["ent", "class"],
            Self::Trace => &["ent", "class", "kind"],
        }
    }
}

/// Which calls reach a handler; checked before Lua runs.
#[derive(Default)]
pub(crate) struct Filter {
    player: Option<u16>,
    ent: Option<u16>,
    class: Option<String>,
    kind: Option<String>,
}

impl Filter {
    fn passes(&self, eng: &dyn EngineApi, player: Option<u16>, ent: Option<u16>) -> bool {
        self.player.is_none_or(|p| player == Some(p))
            && self.ent.is_none_or(|e| ent == Some(e))
            && self.class.as_ref().is_none_or(|class| {
                ent.and_then(|e| eng.ent(e))
                    .is_some_and(|v| v.classname == *class)
            })
    }
}

/// One field of a lent struct.
enum Field<'a> {
    I32(&'a mut i32, i32, i32),
    /// An entity number; `-1` or `0` for none.
    Ent(&'a mut i32),
    I16(&'a mut i16),
    U8(&'a mut u8),
    Bool(&'a mut bool),
    F32(&'a mut f32),
    Vec3(&'a mut [f32; 3]),
    Bytes(&'a mut [u8]),
}

const ANY: (i32, i32) = (i32::MIN, i32::MAX);
/// The models a map can precache.
const MODELS: (i32, i32) = (0, 511);

macro_rules! fields {
    ($s:ident, $name:ident; $($key:literal => $field:expr),* $(,)?) => {
        match $name {
            $($key => Some($field),)*
            _ => None,
        }
    };
}

fn int(v: &mut i32) -> Field<'_> {
    Field::I32(v, ANY.0, ANY.1)
}

fn within(v: &mut i32, (low, high): (i32, i32)) -> Field<'_> {
    Field::I32(v, low, high)
}

fn state_field<'a>(s: &'a mut EntityState, name: &[u8]) -> Option<Field<'a>> {
    use Field::{Bool, Bytes, Ent, Vec3, F32, I16, U8};
    fields!(s, name;
        b"msg_time" => F32(&mut s.msg_time),
        b"messagenum" => int(&mut s.messagenum),
        b"origin" => Vec3(&mut s.origin),
        b"angles" => Vec3(&mut s.angles),
        b"modelindex" => within(&mut s.modelindex, MODELS),
        b"sequence" => within(&mut s.sequence, (0, 255)),
        b"frame" => F32(&mut s.frame),
        b"colormap" => int(&mut s.colormap),
        b"skin" => I16(&mut s.skin),
        b"solid" => I16(&mut s.solid),
        b"effects" => int(&mut s.effects),
        b"scale" => F32(&mut s.scale),
        b"eflags" => U8(&mut s.eflags),
        b"rendermode" => within(&mut s.rendermode, (0, 5)),
        b"renderamt" => within(&mut s.renderamt, (0, 255)),
        b"rendercolor" => Bytes(&mut s.rendercolor),
        b"renderfx" => within(&mut s.renderfx, (0, 255)),
        b"movetype" => within(&mut s.movetype, (0, 255)),
        b"animtime" => F32(&mut s.animtime),
        b"framerate" => F32(&mut s.framerate),
        b"body" => int(&mut s.body),
        b"controller" => Bytes(&mut s.controller),
        b"blending" => Bytes(&mut s.blending),
        b"velocity" => Vec3(&mut s.velocity),
        b"mins" => Vec3(&mut s.mins),
        b"maxs" => Vec3(&mut s.maxs),
        b"aiment" => Ent(&mut s.aiment),
        b"owner" => Ent(&mut s.owner),
        b"friction" => F32(&mut s.friction),
        b"gravity" => F32(&mut s.gravity),
        b"team" => int(&mut s.team),
        b"playerclass" => int(&mut s.playerclass),
        b"health" => int(&mut s.health),
        b"spectator" => Bool(&mut s.spectator),
        b"weaponmodel" => within(&mut s.weaponmodel, MODELS),
        b"gaitsequence" => within(&mut s.gaitsequence, (0, 255)),
        b"basevelocity" => Vec3(&mut s.basevelocity),
        b"usehull" => within(&mut s.usehull, (0, 3)),
        b"oldbuttons" => int(&mut s.oldbuttons),
        b"onground" => Ent(&mut s.onground),
        b"i_step_left" => int(&mut s.i_step_left),
        b"fall_velocity" => F32(&mut s.fall_velocity),
        b"fov" => F32(&mut s.fov),
        b"weaponanim" => within(&mut s.weaponanim, (0, 255)),
        b"startpos" => Vec3(&mut s.startpos),
        b"endpos" => Vec3(&mut s.endpos),
        b"impacttime" => F32(&mut s.impacttime),
        b"starttime" => F32(&mut s.starttime),
        b"iuser1" => int(&mut s.iuser1),
        b"iuser2" => int(&mut s.iuser2),
        b"iuser3" => int(&mut s.iuser3),
        b"iuser4" => int(&mut s.iuser4),
        b"fuser1" => F32(&mut s.fuser1),
        b"fuser2" => F32(&mut s.fuser2),
        b"fuser3" => F32(&mut s.fuser3),
        b"fuser4" => F32(&mut s.fuser4),
        b"vuser1" => Vec3(&mut s.vuser1),
        b"vuser2" => Vec3(&mut s.vuser2),
        b"vuser3" => Vec3(&mut s.vuser3),
        b"vuser4" => Vec3(&mut s.vuser4),
    )
}

fn client_field<'a>(c: &'a mut ClientData, name: &[u8]) -> Option<Field<'a>> {
    use Field::{Vec3, F32};
    fields!(c, name;
        b"origin" => Vec3(&mut c.origin),
        b"velocity" => Vec3(&mut c.velocity),
        b"viewmodel" => within(&mut c.viewmodel, MODELS),
        b"punchangle" => Vec3(&mut c.punchangle),
        b"flags" => int(&mut c.flags),
        b"waterlevel" => within(&mut c.waterlevel, (0, 3)),
        b"watertype" => int(&mut c.watertype),
        b"view_ofs" => Vec3(&mut c.view_ofs),
        b"health" => F32(&mut c.health),
        b"b_in_duck" => int(&mut c.b_in_duck),
        b"weapons" => int(&mut c.weapons),
        b"fl_time_step_sound" => int(&mut c.fl_time_step_sound),
        b"fl_duck_time" => int(&mut c.fl_duck_time),
        b"fl_swim_time" => int(&mut c.fl_swim_time),
        b"waterjumptime" => int(&mut c.waterjumptime),
        b"maxspeed" => F32(&mut c.maxspeed),
        b"fov" => F32(&mut c.fov),
        b"weaponanim" => within(&mut c.weaponanim, (0, 255)),
        b"m_i_id" => within(&mut c.m_i_id, (0, 63)),
        b"ammo_shells" => int(&mut c.ammo_shells),
        b"ammo_nails" => int(&mut c.ammo_nails),
        b"ammo_cells" => int(&mut c.ammo_cells),
        b"ammo_rockets" => int(&mut c.ammo_rockets),
        b"m_fl_next_attack" => F32(&mut c.m_fl_next_attack),
        b"tfstate" => int(&mut c.tfstate),
        b"pushmsec" => int(&mut c.pushmsec),
        b"deadflag" => int(&mut c.deadflag),
        b"iuser1" => int(&mut c.iuser1),
        b"iuser2" => int(&mut c.iuser2),
        b"iuser3" => int(&mut c.iuser3),
        b"iuser4" => int(&mut c.iuser4),
        b"fuser1" => F32(&mut c.fuser1),
        b"fuser2" => F32(&mut c.fuser2),
        b"fuser3" => F32(&mut c.fuser3),
        b"fuser4" => F32(&mut c.fuser4),
        b"vuser1" => Vec3(&mut c.vuser1),
        b"vuser2" => Vec3(&mut c.vuser2),
        b"vuser3" => Vec3(&mut c.vuser3),
        b"vuser4" => Vec3(&mut c.vuser4),
    )
}

fn trace_field<'a>(t: &'a mut TraceResult, name: &[u8]) -> Option<Field<'a>> {
    use Field::{Bool, Vec3, F32};
    fields!(t, name;
        b"fraction" => F32(&mut t.fraction),
        b"pos" => Vec3(&mut t.end_pos),
        b"normal" => Vec3(&mut t.plane_normal),
        b"dist" => F32(&mut t.plane_dist),
        b"hitgroup" => within(&mut t.hitgroup, (0, 8)),
        b"start_solid" => Bool(&mut t.start_solid),
        b"all_solid" => Bool(&mut t.all_solid),
        b"open" => Bool(&mut t.in_open),
        b"water" => Bool(&mut t.in_water),
    )
}

/// SAFETY: `l` is a running state with room for three slots.
unsafe fn push_field(l: *mut lua_State, field: Field<'_>) {
    match field {
        Field::I32(v, ..) | Field::Ent(v) => lua_pushnumber(l, f64::from(*v)),
        Field::I16(v) => lua_pushnumber(l, f64::from(*v)),
        Field::U8(v) => lua_pushnumber(l, f64::from(*v)),
        Field::Bool(v) => lua_pushboolean(l, c_int::from(*v)),
        Field::F32(v) => lua_pushnumber(l, f64::from(*v)),
        Field::Vec3(v) => push_list(l, v.iter().map(|&c| f64::from(c))),
        Field::Bytes(v) => push_list(l, v.iter().map(|&c| f64::from(c))),
    }
}

/// SAFETY: `l` is a running state with room for two slots.
unsafe fn push_list(l: *mut lua_State, items: impl Iterator<Item = f64>) {
    lua_createtable(l, 4, 0);
    for (i, n) in items.enumerate() {
        lua_pushnumber(l, n);
        lua_rawseti(l, -2, i as c_int + 1);
    }
}

/// The finite number at `idx`.
///
/// SAFETY: `l` is a running state.
unsafe fn finite(l: *mut lua_State, idx: c_int) -> Result<f64, String> {
    if lua_type(l, idx) != LUA_TNUMBER {
        return Err("a number is expected".to_string());
    }
    let n = lua_tonumberx(l, idx, std::ptr::null_mut());
    if !(n as f32).is_finite() {
        return Err("a finite number is expected".to_string());
    }
    Ok(n)
}

/// SAFETY: `l` is a running state.
unsafe fn whole(l: *mut lua_State, idx: c_int, low: i32, high: i32) -> Result<i32, String> {
    let n = finite(l, idx)?;
    if n.fract() != 0.0 || n < f64::from(low) || n > f64::from(high) {
        return Err(format!("a whole number from {low} to {high} is expected"));
    }
    Ok(n as i32)
}

/// The `count` numbers of the table at `idx`, each read by `item`.
///
/// SAFETY: `l` is a running state.
unsafe fn list<T>(
    l: *mut lua_State,
    idx: c_int,
    out: &mut [T],
    item: impl Fn(*mut lua_State) -> Result<T, String>,
) -> Result<(), String> {
    if lua_type(l, idx) != LUA_TTABLE {
        return Err(format!("a table of {} numbers is expected", out.len()));
    }
    for (i, slot) in out.iter_mut().enumerate() {
        lua_rawgeti(l, idx, i as c_int + 1);
        let value = item(l);
        lua_pop(l, 1);
        *slot = value?;
    }
    Ok(())
}

/// Writes the value at `idx` into the field. Nothing changes when it is refused.
///
/// SAFETY: `l` is a running state and `idx` an absolute index.
unsafe fn write_field(
    l: *mut lua_State,
    idx: c_int,
    eng: &dyn EngineApi,
    field: Field<'_>,
) -> Result<(), String> {
    match field {
        Field::I32(v, low, high) => *v = whole(l, idx, low, high)?,
        Field::Ent(v) => {
            let n = whole(l, idx, -1, i32::from(u16::MAX))?;
            if n > 0 && eng.ent(n as u16).is_none() {
                return Err(format!("there is no entity {n}"));
            }
            *v = n;
        }
        Field::I16(v) => *v = whole(l, idx, i16::MIN.into(), i16::MAX.into())? as i16,
        Field::U8(v) => *v = whole(l, idx, 0, 255)? as u8,
        Field::Bool(v) => {
            if lua_type(l, idx) != LUA_TBOOLEAN {
                return Err("true or false is expected".to_string());
            }
            *v = lua_toboolean(l, idx) != 0;
        }
        Field::F32(v) => *v = finite(l, idx)? as f32,
        Field::Vec3(v) => {
            let mut out = [0.0; 3];
            // SAFETY: as for this function.
            list(l, idx, &mut out, |l| unsafe {
                finite(l, -1).map(|n| n as f32)
            })?;
            *v = out;
        }
        Field::Bytes(v) => {
            let mut out = [0u8; 4];
            let n = v.len();
            // SAFETY: as for this function.
            list(l, idx, &mut out[..n], |l| unsafe {
                whole(l, -1, 0, 255).map(|b| b as u8)
            })?;
            v.copy_from_slice(&out[..n]);
        }
    }
    Ok(())
}

fn unknown(name: &[u8]) -> String {
    format!("hl: there is no field {}", gs_proto::text::decode(name))
}

const GONE: &str = "hl: this object is read and written only inside its handler";

/// `__index` of the stand-in.
unsafe extern "C-unwind" fn index(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let name = arg_bytes(l, 2)?.to_vec();
        match host.lent {
            None => return Err(GONE.to_string()),
            // SAFETY: each pointer is set only while its handler runs, to a value that the
            // running hook owns.
            Some(Lent::State(state, shown)) => match (name.as_slice(), shown.is_null()) {
                (b"shown", false) => lua_pushboolean(l, c_int::from(*shown)),
                (b"number", _) => lua_pushnumber(l, f64::from((*state).number)),
                (b"entity_type", _) => lua_pushnumber(l, f64::from((*state).entity_type)),
                _ => {
                    let field = state_field(&mut *state, &name);
                    push_field(l, field.ok_or_else(|| unknown(&name))?);
                }
            },
            // SAFETY: as above.
            Some(Lent::Client(data)) => {
                let field = client_field(&mut *data, &name);
                push_field(l, field.ok_or_else(|| unknown(&name))?);
            }
            // SAFETY: as above.
            Some(Lent::Trace(result, input)) => match name.as_slice() {
                b"kind" => {
                    lua_pushlstring(l, input.kind.as_ptr() as *const c_char, input.kind.len())
                }
                b"from" => push_list(l, input.from.iter().map(|&c| f64::from(c))),
                b"to" => push_list(l, input.to.iter().map(|&c| f64::from(c))),
                b"flags" => lua_pushnumber(l, f64::from(input.flags)),
                b"hull" => lua_pushnumber(l, f64::from(input.hull)),
                b"ignore" => push_opt(l, input.ignore),
                b"ent" => push_opt(l, input.ent),
                b"hit" => lua_pushnumber(l, f64::from((*result).hit)),
                _ => {
                    let field = trace_field(&mut *result, &name);
                    push_field(l, field.ok_or_else(|| unknown(&name))?);
                }
            },
        }
        Ok(1)
    })
}

/// SAFETY: `l` is a running state.
unsafe fn push_opt(l: *mut lua_State, n: Option<u16>) {
    match n {
        Some(n) => lua_pushnumber(l, f64::from(n)),
        None => lua_pushnil(l),
    }
}

/// `__newindex` of the stand-in. A handle given for an entity is taken as its number.
unsafe extern "C-unwind" fn newindex(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = arg_bytes(l, 2)?.to_vec();
        let done = match host.lent {
            None => return Err(GONE.to_string()),
            // SAFETY: as in `index`.
            Some(Lent::State(state, shown)) => match name.as_slice() {
                b"shown" if !shown.is_null() => {
                    write_field(l, 3, eng_of(host)?, Field::Bool(&mut *shown))
                }
                _ => {
                    let field = state_field(&mut *state, &name);
                    let field = field.ok_or_else(|| read_only(&name))?;
                    write_field(l, 3, eng_of(host)?, field)
                }
            },
            // SAFETY: as in `index`.
            Some(Lent::Client(data)) => {
                let field = client_field(&mut *data, &name).ok_or_else(|| read_only(&name))?;
                write_field(l, 3, eng_of(host)?, field)
            }
            // SAFETY: as in `index`.
            Some(Lent::Trace(result, _)) => match name.as_slice() {
                b"hit" => {
                    let n = whole(l, 3, 0, i32::from(u16::MAX))? as u16;
                    if n > 0 && eng_of(host)?.ent(n).is_none() {
                        return Err(format!("hl: there is no entity {n}"));
                    }
                    (*result).hit = n;
                    Ok(())
                }
                _ => {
                    let field = trace_field(&mut *result, &name).ok_or_else(|| read_only(&name))?;
                    write_field(l, 3, eng_of(host)?, field)
                }
            },
        };
        done.map_err(|e| format!("hl: {}: {e}", gs_proto::text::decode(&name)))?;
        Ok(0)
    })
}

fn eng_of(host: &mut HostState) -> Result<&dyn EngineApi, String> {
    engine(host).map(|e| &*e)
}

fn read_only(name: &[u8]) -> String {
    format!(
        "hl: {} is not a field a script writes",
        gs_proto::text::decode(name)
    )
}

/// Makes the stand-in table, once for each script.
///
/// SAFETY: `l` is a running state and `host` its box.
unsafe fn stand_in(host: *mut HostState, l: *mut lua_State) -> c_int {
    lua_createtable(l, 0, 0);
    lua_createtable(l, 0, 3);
    for (name, f) in [
        (c"__index", index as unsafe extern "C-unwind" fn(_) -> _),
        (c"__newindex", newindex),
    ] {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    // `getmetatable` shows this word, so a script cannot reach the two functions.
    lua_pushboolean(l, 0);
    lua_setfield(l, -2, c"__metatable".as_ptr());
    lua_setmetatable(l, -2);
    luaL_ref(l, LUA_REGISTRYINDEX)
}

/// `hl.<event>([filter,] handler)`.
unsafe fn register(l: *mut lua_State, event: Event) -> lua_Ret {
    let box_ptr = lua_touserdata(l, lua_upvalueindex(1)) as *mut HostState;
    guarded(l, |host, l| {
        let what = event.name();
        loading(host, what)?;
        let mut filter = Filter::default();
        let mut at = 1;
        if lua_type(l, 1) == LUA_TTABLE {
            read_filter(host, l, event, &mut filter)?;
            at = 2;
        }
        let rf = handler_ref(l, at, what)?;
        if host.stand_in.is_none() {
            host.stand_in = Some(stand_in(box_ptr, l));
        }
        host.pending
            .push(Pending::Sight(event, Box::new(filter), rf));
        Ok(0)
    })
}

/// SAFETY: `l` is a running state with the filter table at index 1.
unsafe fn read_filter(
    host: &mut HostState,
    l: *mut lua_State,
    event: Event,
    filter: &mut Filter,
) -> Result<(), String> {
    let what = event.name();
    lua_pushnil(l);
    while lua_next(l, 1) != 0 {
        // The key is read only when it is a string: `lua_tolstring` would change a number.
        let key = (lua_type(l, -2) == LUA_TSTRING)
            .then(|| arg_bytes(l, -2).map(<[u8]>::to_vec))
            .transpose()?
            .unwrap_or_default();
        if !event.keys().iter().any(|k| k.raw() == key) {
            return Err(format!(
                "hl.{what}: the filter keys are {}",
                event.keys().join(", ")
            ));
        }
        match key.as_slice() {
            b"player" => filter.player = Some(crate::world::ent_at(host, l, -1, what)?),
            b"ent" => filter.ent = Some(crate::world::ent_at(host, l, -1, what)?),
            b"class" => filter.class = Some(gs_proto::text::decode(arg_bytes(l, -1)?).into()),
            _ => filter.kind = Some(gs_proto::text::decode(arg_bytes(l, -1)?).into()),
        }
        lua_pop(l, 1);
    }
    let kinds = ["line", "hull", "model", "monster_hull"];
    if let Some(kind) = &filter.kind {
        if !kinds.contains(&kind.as_str()) {
            return Err(format!("hl.{what}: the kinds are {}", kinds.join(", ")));
        }
    }
    Ok(())
}

macro_rules! registrar {
    ($name:ident, $event:ident) => {
        unsafe extern "C-unwind" fn $name(l: *mut lua_State) -> lua_Ret {
            register(l, Event::$event)
        }
    };
}
registrar!(on_add_to_full_pack, AddToFullPack);
registrar!(on_client_data, ClientData);
registrar!(on_create_baseline, Baseline);
registrar!(on_trace, Trace);

pub(crate) const FUNCTIONS: [(&std::ffi::CStr, lua_CFunction); 4] = [
    (c"on_add_to_full_pack", on_add_to_full_pack),
    (c"on_client_data", on_client_data),
    (c"on_create_baseline", on_create_baseline),
    (c"on_trace", on_trace),
];

impl Runtime {
    /// Calls a handler with `ids` and the stand-in showing `lent`. True when it returned
    /// `hl.BLOCK`.
    fn show(
        &self,
        eng: &mut dyn EngineApi,
        rf: c_int,
        lent: Lent,
        ids: &[u16],
        what: &str,
    ) -> bool {
        let Some(table) = self.host().stand_in else {
            return false;
        };
        let outer = self.host().lent.replace(lent);
        let push = |l: *mut lua_State| {
            // SAFETY: `hook` calls this on its open state, with room for these values.
            unsafe {
                for &id in ids {
                    lua_pushnumber(l, f64::from(id));
                }
                lua_rawgeti(l, LUA_REGISTRYINDEX, table);
            }
            ids.len() as c_int + 1
        };
        let status = self.hook::<()>(eng, rf, push, ids.len() + 1, None, what);
        self.host().lent = outer;
        matches!(status, Status::Supercede(()))
    }
}

/// Puts the handler of one `hl.on_add_to_full_pack` and the like on its chains.
pub(crate) fn bind<G: 'static>(
    reg: &mut Registrar<'_, G>,
    rt: &Arc<Runtime>,
    event: Event,
    filter: Filter,
    rf: c_int,
) {
    let rt = Arc::clone(rt);
    let what = event.name();
    match event {
        Event::AddToFullPack => {
            let only = filter.player;
            let id = reg.post_add_to_full_pack(PRIORITY_DEFAULT, move |eng, a, ret| {
                if !filter.passes(eng, Some(a.player), Some(a.ent)) {
                    return Status::Ignored;
                }
                let mut new = *ret;
                let lent = Lent::State(&mut new.state, &mut new.shown);
                if rt.show(eng, rf, lent, &[a.player, a.ent], what) {
                    new.shown = false;
                }
                changed(*ret, new)
            });
            if let Some(player) = only {
                reg.pack_only(id, player);
            }
        }
        Event::ClientData => {
            reg.post_client_data(PRIORITY_DEFAULT, move |_, eng, a, ret| {
                if !filter.passes(eng, Some(a.ent), None) {
                    return Status::Ignored;
                }
                let mut new = *ret;
                rt.show(eng, rf, Lent::Client(&mut new), &[a.ent], what);
                changed(*ret, new)
            });
        }
        Event::Baseline => {
            reg.post_create_baseline(PRIORITY_DEFAULT, move |_, eng, a, ret| {
                let Ok(ent) = u16::try_from(a.eindex) else {
                    return Status::Ignored;
                };
                if !filter.passes(eng, None, Some(ent)) {
                    return Status::Ignored;
                }
                let mut new = *ret;
                let lent = Lent::State(&mut new, std::ptr::null_mut());
                rt.show(eng, rf, lent, &[ent], what);
                changed(*ret, new)
            });
        }
        Event::Trace => bind_traces(reg, &rt, Arc::new(filter), rf),
    }
}

fn changed<T: PartialEq>(old: T, new: T) -> Status<T> {
    if old == new {
        Status::Ignored
    } else {
        Status::Override(new)
    }
}

fn bind_traces<G: 'static>(
    reg: &mut Registrar<'_, G>,
    rt: &Arc<Runtime>,
    filter: Arc<Filter>,
    rf: c_int,
) {
    let traced = |rt: &Arc<Runtime>, filter: &Arc<Filter>| {
        let (rt, filter) = (Arc::clone(rt), Arc::clone(filter));
        move |eng: &mut dyn EngineApi, input: TraceInput, result: &TraceResult| {
            let who = input.ent.or(input.ignore);
            if filter.kind.as_ref().is_some_and(|k| k != input.kind)
                || !filter.passes(eng, None, who)
            {
                return Status::Ignored;
            }
            let mut new = *result;
            rt.show(eng, rf, Lent::Trace(&mut new, input), &[], "on_trace");
            changed(*result, new)
        }
    };
    let run = traced(rt, &filter);
    reg.post_trace_line(PRIORITY_DEFAULT, move |eng, a, ret| {
        let input = TraceInput {
            kind: "line",
            from: a.start,
            to: a.end,
            flags: a.flags,
            hull: 0,
            ignore: a.ignore,
            ent: None,
        };
        run(eng, input, ret)
    });
    let run = traced(rt, &filter);
    reg.post_trace_hull(PRIORITY_DEFAULT, move |eng, a, ret| {
        let input = TraceInput {
            kind: "hull",
            from: a.start,
            to: a.end,
            flags: a.flags,
            hull: a.hull,
            ignore: a.ignore,
            ent: None,
        };
        run(eng, input, ret)
    });
    let run = traced(rt, &filter);
    reg.post_trace_model(PRIORITY_DEFAULT, move |eng, a, ret| {
        let input = TraceInput {
            kind: "model",
            from: a.start,
            to: a.end,
            flags: 0,
            hull: a.hull,
            ignore: None,
            ent: Some(a.ent),
        };
        run(eng, input, ret)
    });
    let run = traced(rt, &filter);
    reg.post_trace_monster_hull(PRIORITY_DEFAULT, move |eng, a, ret| {
        let input = TraceInput {
            kind: "monster_hull",
            from: a.start,
            to: a.end,
            flags: a.flags,
            hull: 0,
            ignore: a.ignore,
            ent: Some(a.ent),
        };
        run(eng, input, ret)
    });
}
