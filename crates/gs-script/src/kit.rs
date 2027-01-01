//! Installs `kit.lua`, and what it needs of Rust: the numbers of models, what a model file
//! holds, the ways of the navigation mesh, and the named values of `constants.rs`.

use std::ffi::{c_int, c_void, CString};

use gs_hooks::surface::{EngineApi, EntField, TraceResult};
use gs_mod::Moment;
use gs_nav::{
    shortest_path_cost, LadderBox, NavErrorType, NavMesh, NavPath, NavPlayer, NavSearch, NavWorld,
    NoPhrases, Obstacle, PlaceNames, Traverse, Vec3, ATTR_CROUCH, ATTR_JUMP, BENEATH_LIMIT,
};
use luajit_sys::{watchdog, *};

use crate::api::{arg_bytes, engine, guarded};
use crate::vm::HostState;
use crate::world::{ent_at, model_of, push_vector, vector};

/// The mesh of one map, with what a search keeps between calls.
pub(crate) struct Ways {
    map: u32,
    mesh: Option<NavMesh>,
    search: NavSearch,
    path: NavPath,
}

/// SAFETY: `l` is an open state with `hl`, and `host` its box.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    const SOURCE: &str = include_str!("kit.lua");
    if !crate::vm::load_built_in(l, SOURCE) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    for (table, _, values) in crate::constants::TABLES {
        lua_createtable(l, 0, values.len() as c_int);
        for (name, value, _) in *values {
            lua_pushlstring(l, name.as_ptr().cast(), name.len());
            lua_pushnumber(l, *value as f64);
            lua_rawset(l, -3);
        }
        let Ok(table) = CString::new(*table) else {
            return false;
        };
        lua_setfield(l, -2, table.as_ptr());
    }
    lua_createtable(l, 0, 8);
    let wanted = [c"send", c"info"];
    let players = crate::players::FUNCTIONS.into_iter();
    let functions = players.filter(|(name, _)| wanted.contains(name)).chain([
        (c"model_index", model_index as lua_CFunction),
        (c"model_info", model_info),
        (c"path", path),
        (c"traceback", traceback),
    ]);
    for (name, f) in functions {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    lua_pcall(l, 2, 0, 0) == 0
}

/// `core.model_index(name)`: nil for a model that the map did not load.
unsafe extern "C-unwind" fn model_index(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = gs_proto::text::decode(arg_bytes(l, 1)?);
        match engine(host)?.model_index(&name) {
            0 => lua_pushnil(l),
            index => lua_pushnumber(l, f64::from(index)),
        }
        Ok(1)
    })
}

/// `core.traceback(thread, why)`: the error of a task with the lines it ran.
unsafe extern "C-unwind" fn traceback(l: *mut lua_State) -> lua_Ret {
    let thread = lua_tothread(l, 1);
    if !thread.is_null() {
        luaL_traceback(l, thread, lua_tolstring(l, 2, std::ptr::null_mut()), 0);
    }
    1
}

/// SAFETY: `l` is a running state with a table on top.
unsafe fn set(l: *mut lua_State, name: &std::ffi::CStr, n: f64) {
    lua_pushnumber(l, n);
    lua_setfield(l, -2, name.as_ptr());
}

/// `core.model_info(ent)`.
unsafe extern "C-unwind" fn model_info(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let ent = ent_at(host, l, 1, "model_info")?;
        let model = model_of(engine(host)?, ent, "model_info")?;
        lua_createtable(l, 0, 4);
        lua_createtable(l, model.num_sequences() as c_int, 0);
        for (i, s) in model.sequences().iter().enumerate() {
            lua_createtable(l, 0, 4);
            let label = s.label();
            lua_pushlstring(l, label.as_ptr().cast(), label.len());
            lua_setfield(l, -2, c"name".as_ptr());
            set(l, c"frames", s.numframes.into());
            set(l, c"fps", s.fps.into());
            let steps = f64::from(s.numframes.max(1) - 1);
            let fps = f64::from(s.fps);
            set(l, c"seconds", if fps > 0.0 { steps / fps } else { 0.0 });
            lua_rawseti(l, -2, i as c_int);
        }
        lua_setfield(l, -2, c"sequences".as_ptr());
        lua_createtable(l, model.num_bones() as c_int, 0);
        for (i, name) in model.bone_names().enumerate() {
            lua_pushlstring(l, name.as_ptr().cast(), name.len());
            lua_rawseti(l, -2, i as c_int);
        }
        lua_setfield(l, -2, c"bones".as_ptr());
        set(l, c"controllers", model.bone_controllers().len() as f64);
        set(l, c"hitboxes", model.num_hitboxes() as f64);
        Ok(1)
    })
}

/// `core.path(from, to)`: the points, and whether they end at `to`; nil and why not.
unsafe extern "C-unwind" fn path(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let (from, to) = (vector(l, 1, "path")?, vector(l, 2, "path")?);
        let map = host.map_serial;
        let mut kept = host.ways.take().filter(|w| w.map == map);
        let own = host.runtime.upgrade();
        let mut level = Level(engine(host)?);
        let ways = kept.get_or_insert_with(|| {
            let mut mesh = NavMesh::default();
            // The file is read once a map, and its time is not the plugin's.
            let (began, guard) = (Moment::now(), own.as_ref().map(|own| own.guard()));
            let guard = guard.filter(|guard| watchdog::suspend(guard));
            let read = mesh.load(&mut level);
            if let Some(guard) = guard {
                watchdog::resume(guard, Moment::now().nanos_since(began));
            }
            Box::new(Ways {
                map,
                mesh: matches!(read, NavErrorType::Ok).then_some(mesh),
                search: NavSearch::default(),
                path: NavPath::default(),
            })
        });
        let found = match &ways.mesh {
            None => Err("the map has no navigation file"),
            Some(mesh) => {
                let (search, path) = (&mut ways.search, &mut ways.path);
                let mut cost = |area, from| shortest_path_cost(mesh, area, from);
                path.compute(search, mesh, from, to, &mut cost, &mut level);
                let points = path.segments();
                let end = points.last().map(|p| p.area);
                // Two points are a straight line, which leads nowhere between two areas.
                let straight = points.len() == 2 && points[0].area != points[1].area;
                let whole = !straight && end.is_some() && mesh.area_at(to, BENEATH_LIMIT) == end;
                // A way that ends short still has `to` behind it, which nobody can walk to.
                let reached = points.len() - usize::from(!whole && end.is_some());
                if reached < 2 {
                    Err("there is no way")
                } else {
                    Ok((mesh, &points[..reached], whole))
                }
            }
        };
        match found {
            Err(why) => {
                lua_pushnil(l);
                lua_pushlstring(l, why.as_ptr().cast(), why.len());
            }
            Ok((mesh, points, whole)) => {
                lua_createtable(l, points.len() as c_int, 0);
                for (i, point) in points.iter().enumerate() {
                    push_vector(l, point.pos);
                    let ladder = match point.how {
                        Some(Traverse::LadderUp) => Some("up"),
                        Some(Traverse::LadderDown) => Some("down"),
                        _ => None,
                    };
                    if let Some(way) = ladder {
                        lua_pushlstring(l, way.as_ptr().cast(), way.len());
                        lua_setfield(l, -2, c"ladder".as_ptr());
                    }
                    let attributes = mesh[point.area].attributes;
                    for (bit, name) in [(ATTR_CROUCH, c"crouch"), (ATTR_JUMP, c"jump")] {
                        if attributes & bit != 0 {
                            lua_pushboolean(l, 1);
                            lua_setfield(l, -2, name.as_ptr());
                        }
                    }
                    lua_rawseti(l, -2, i as c_int + 1);
                }
                lua_pushboolean(l, c_int::from(whole));
            }
        }
        host.ways = kept;
        Ok(2)
    })
}

/// The map as the mesh sees it.
struct Level<'a>(&'a mut dyn EngineApi);

impl NavWorld for Level<'_> {
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        self.0.trace_line(start, end, flags, ignore)
    }

    fn obstacle(&mut self, entity: u16) -> Obstacle {
        match self.0.ent(entity) {
            Some(v) => match v.classname.as_str() {
                "func_door" | "func_door_rotating" => Obstacle::Door,
                "func_breakable" if v.takedamage == 1 => Obstacle::Breakable,
                _ => Obstacle::Other,
            },
            None => Obstacle::Other,
        }
    }

    fn ladders(&mut self) -> Vec<LadderBox> {
        let mut ladders = Vec::new();
        let mut last = None;
        loop {
            last = (self.0).find_entity_by_string(last, EntField::ClassName, "func_ladder");
            let Some((entity, v)) = last.and_then(|ent| Some((ent, self.0.ent(ent)?))) else {
                return ladders;
            };
            ladders.push(LadderBox {
                entity,
                abs_min: v.absmin,
                abs_max: v.absmax,
            });
        }
    }

    fn random_long(&mut self, low: i32, _: i32) -> i32 {
        // A plugin's question must not change the game's random numbers.
        low
    }

    fn map_name(&mut self) -> String {
        self.0.map_name().to_string()
    }

    fn load_file(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.load_file(&name.replace('\\', "/"))
    }

    fn file_size(&mut self, _: &str) -> i32 {
        // Only a warning to nobody depends on it, and the map is a big file to read.
        0
    }

    fn console_echo(&mut self, _: &str) {}
    fn alert_console(&mut self, _: &str) {}
    fn hint_to_all(&mut self, _: &str) {}

    fn bot_debug(&mut self) -> bool {
        false
    }

    fn phrases(&self) -> &dyn PlaceNames {
        &NoPhrases
    }

    fn closest_player(&mut self, _: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        None
    }

    fn closest_hostage(&mut self, _: Vec3) -> Option<(u16, f64)> {
        None
    }

    fn max_clients(&mut self) -> u16 {
        0
    }

    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        None
    }

    fn beam(&mut self, _: Vec3, _: Vec3, _: i32, _: [u8; 3]) {}
}
