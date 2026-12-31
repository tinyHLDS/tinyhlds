//! The `hl` functions of a plugin's life: `hl.plugin`, `hl.config`, its events,
//! precaching, the logs and `require`.

use gs_hooks::surface::EngineApi;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, CStr};

use gs_engine::log::Level;
use gs_hooks::surface::{AlertType, CvarRef, PrecacheKind};
use luajit_sys::*;

use crate::act;
use crate::api::{arg_bytes, engine, guarded, handler_ref, loading};
use crate::cfg::{self, Doc, Item, Val};
use crate::manager::Request;
use crate::vm::HostState;

/// The events a plugin can take, by their `hl` names.
pub(crate) const EVENTS: [&str; 7] = [
    "on_precache",
    "on_plugin_end",
    "on_plugin_pause",
    "on_plugin_unpause",
    "on_map_end",
    "on_configs_loaded",
    "on_config_changed",
];
pub(crate) const PRECACHE: usize = 0;
pub(crate) const END: usize = 1;
pub(crate) const PAUSE: usize = 2;
pub(crate) const UNPAUSE: usize = 3;
pub(crate) const MAP_END: usize = 4;
pub(crate) const CONFIGS: usize = 5;
pub(crate) const CHANGED: usize = 6;

/// The most settings of one plugin, and the most entries of one table.
const MAX_SETTINGS: usize = 128;
const MAX_ENTRIES: usize = 256;
/// The most log files of its own that one plugin writes to.
const MAX_LOGS: usize = 16;
const MAX_TEXT: usize = 1024;

/// What `hl.plugin` declared.
#[derive(Default, Clone)]
pub(crate) struct Declared {
    pub(crate) version: String,
    pub(crate) author: String,
    pub(crate) title: String,
    pub(crate) needs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
    Bool,
    Int,
    Num,
    Str,
    List(Box<Ty>),
    Table(Box<Ty>),
}

/// One setting `hl.config` declared.
pub(crate) struct Setting {
    pub(crate) key: String,
    ty: Ty,
    default: Val,
    min: Option<f64>,
    max: Option<f64>,
    choices: Vec<Val>,
    help: String,
}

impl Setting {
    /// The setting `spec` declares.
    fn new(key: &str, spec: &Val) -> Result<Setting, String> {
        let bad = |what: &str| format!("hl.config: {key}: {what}");
        let Val::Table(spec) = spec else {
            return Err(bad("needs a table with a default"));
        };
        for name in spec.keys() {
            if !["default", "type", "min", "max", "choices", "help"].contains(&name.as_str()) {
                return Err(bad(&format!("unknown field {name}")));
            }
        }
        let get = |name: &str| spec.get(name).map(|i| &i.value);
        let number = |name: &str| match get(name) {
            None => Ok(None),
            Some(Val::Int(i)) => Ok(Some(*i as f64)),
            Some(Val::Num(n)) => Ok(Some(*n)),
            Some(_) => Err(bad(&format!("{name} is a number"))),
        };
        let (min, max) = (number("min")?, number("max")?);
        let default = get("default")
            .ok_or_else(|| bad("needs a default"))?
            .clone();
        let wanted = match get("type") {
            None => None,
            Some(Val::Str(s)) => Some(s.as_str()),
            Some(_) => return Err(bad("type is a string")),
        };
        let fraction = [min, max].iter().flatten().any(|n| n.fract() != 0.0);
        let scalar = |v: Option<&Val>| match v {
            Some(Val::Bool(_)) => Ty::Bool,
            Some(Val::Int(_)) if !fraction => Ty::Int,
            Some(Val::Int(_) | Val::Num(_)) => Ty::Num,
            _ => Ty::Str,
        };
        let named = |name: &str| match name {
            "bool" => Some(Ty::Bool),
            "integer" => Some(Ty::Int),
            "number" => Some(Ty::Num),
            "string" => Some(Ty::Str),
            _ => None,
        };
        let ty = match (&default, wanted) {
            (Val::List(l), None | Some("list")) => Ty::List(Box::new(scalar(l.first()))),
            (Val::Table(t), None | Some("table")) => {
                Ty::Table(Box::new(scalar(t.values().next().map(|i| &i.value))))
            }
            // An empty Lua table is both an empty list and an empty table.
            (Val::List(l), Some("table")) if l.is_empty() => Ty::Table(Box::new(Ty::Str)),
            (v, None) => scalar(Some(v)),
            (_, Some(name)) => named(name)
                .ok_or_else(|| bad("type is bool, integer, number, string, list or table"))?,
        };
        let choices = match get("choices") {
            None => Vec::new(),
            Some(Val::List(l)) => l.clone(),
            Some(_) => return Err(bad("choices is a list")),
        };
        let help = match get("help") {
            None => String::new(),
            Some(Val::Str(s)) => s.clone(),
            Some(_) => return Err(bad("help is a string")),
        };
        let mut setting = Setting {
            key: key.to_string(),
            ty,
            default: Val::Bool(false),
            min,
            max,
            choices,
            help,
        };
        setting.default = match setting.check(&setting.ty, &default) {
            Some(v) => v,
            None => return Err(bad(&format!("the default must be {}", setting.allowed()))),
        };
        Ok(setting)
    }

    /// `value` as this setting holds it, when it is allowed.
    fn check(&self, ty: &Ty, value: &Val) -> Option<Val> {
        let inside = |n: f64| self.min.is_none_or(|m| n >= m) && self.max.is_none_or(|m| n <= m);
        let out = match (ty, value) {
            (Ty::Bool, Val::Bool(b)) => Val::Bool(*b),
            (Ty::Int, Val::Int(i)) if inside(*i as f64) => Val::Int(*i),
            (Ty::Num, Val::Int(i)) if inside(*i as f64) => Val::Num(*i as f64),
            (Ty::Num, Val::Num(n)) if inside(*n) => Val::Num(*n),
            (Ty::Str, Val::Str(s)) => Val::Str(s.clone()),
            (Ty::List(of), Val::List(l)) => {
                return l
                    .iter()
                    .map(|v| self.check(of, v))
                    .collect::<Option<_>>()
                    .map(Val::List)
            }
            (Ty::Table(_), Val::List(l)) if l.is_empty() => return Some(Val::Table(Doc::new())),
            (Ty::Table(of), Val::Table(t)) => {
                let mut out = Doc::new();
                for (k, item) in t {
                    let value = self.check(of, &item.value)?;
                    out.insert(k.clone(), Item { value, ..*item });
                }
                return Some(Val::Table(out));
            }
            _ => return None,
        };
        let chosen = self.choices.is_empty()
            || self.choices.iter().any(|c| match (c, &out) {
                (Val::Int(a), Val::Num(b)) => *a as f64 == *b,
                _ => *c == out,
            });
        chosen.then_some(out)
    }

    /// The values that are allowed, in words.
    fn allowed(&self) -> String {
        fn word(ty: &Ty) -> String {
            match ty {
                Ty::Bool => "true or false".to_string(),
                Ty::Int => "a whole number".to_string(),
                Ty::Num => "a number".to_string(),
                Ty::Str => "a string".to_string(),
                Ty::List(of) => format!("a list, each {}", word(of)),
                Ty::Table(of) => format!("a table, each value {}", word(of)),
            }
        }
        let mut out = word(&self.ty);
        if let Some(min) = self.min {
            out += &format!(", from {min}");
        }
        if let Some(max) = self.max {
            out += &format!(", up to {max}");
        }
        if !self.choices.is_empty() {
            let list: Vec<_> = self.choices.iter().map(cfg::render).collect();
            out += &format!(", one of {}", list.join(", "));
        }
        out
    }
}

/// The settings of one plugin and the table the script reads them from.
pub(crate) struct Config {
    pub(crate) table: c_int,
    pub(crate) settings: Vec<Setting>,
    pub(crate) values: Vec<Val>,
}

/// The value of each setting: the default, then each layer that has an allowed value.
/// `layers` are the files and what each holds for this plugin, the weakest first.
pub(crate) fn resolve(
    settings: &[Setting],
    layers: &[(String, Doc)],
    warn: &mut dyn FnMut(String),
) -> Vec<Val> {
    for (file, doc) in layers {
        for (key, item) in cfg::in_order(doc) {
            if !settings.iter().any(|s| s.key == *key) {
                warn(format!("{file}:{}: there is no setting {key}", item.line));
            }
        }
    }
    settings
        .iter()
        .map(|s| {
            let mut value = s.default.clone();
            for (file, doc) in layers {
                let Some(item) = doc.get(&s.key) else {
                    continue;
                };
                match s.check(&s.ty, &item.value) {
                    Some(v) => value = v,
                    None => {
                        value = s.default.clone();
                        warn(format!(
                            "{file}:{}: {} must be {}; the default is used",
                            item.line,
                            s.key,
                            s.allowed()
                        ));
                    }
                }
            }
            value
        })
        .collect()
}

/// The file of a plugin's settings as the first run writes it.
pub(crate) fn defaults_file(name: &str, settings: &[Setting]) -> String {
    let mut out = format!(
        "# The settings of the plugin {name}. A map's file in configs/maps/ wins over this one.\n"
    );
    for s in settings {
        out.push('\n');
        for line in s.help.lines() {
            out += &format!("# {line}\n");
        }
        out += &format!(
            "# {}; default {}\n",
            s.allowed(),
            cfg::render(&s.default).replace('\n', " ")
        );
        let key = if !s.key.is_empty()
            && s.key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            s.key.clone()
        } else {
            cfg::render(&Val::Str(s.key.clone()))
        };
        out += &format!("{key} = {}\n", cfg::render(&s.default));
    }
    out
}

/// The plain value at `idx`: tables are read raw, so no script code runs.
///
/// SAFETY: `l` is a running state and `idx` a stack index.
pub(crate) unsafe fn to_val(l: *mut lua_State, idx: c_int, depth: u8) -> Result<Val, String> {
    // `lua_next` below pushes, so the index must not move with the top.
    let idx = if idx < 0 {
        lua_gettop(l) + idx + 1
    } else {
        idx
    };
    Ok(match lua_type(l, idx) {
        LUA_TBOOLEAN => Val::Bool(lua_toboolean(l, idx) != 0),
        LUA_TNUMBER => {
            let n = lua_tonumberx(l, idx, std::ptr::null_mut());
            if n.fract() == 0.0 && n.abs() < 9.0e15 {
                Val::Int(n as i64)
            } else if n.is_finite() {
                Val::Num(n)
            } else {
                return Err("a number is not finite".to_string());
            }
        }
        LUA_TSTRING => Val::Str(gs_proto::text::decode(arg_bytes(l, idx)?).into_owned()),
        LUA_TTABLE if depth > 0 => {
            if lua_checkstack(l, 4) == 0 {
                return Err("out of stack".to_string());
            }
            let mut named = Doc::new();
            let mut numbered = BTreeMap::new();
            lua_pushnil(l);
            while lua_next(l, idx) != 0 {
                let top = lua_gettop(l);
                let value = to_val(l, top, depth - 1)?;
                match lua_type(l, top - 1) {
                    LUA_TSTRING => {
                        let key = gs_proto::text::decode(arg_bytes(l, top - 1)?).into_owned();
                        let at = named.len();
                        named.insert(key, Item { value, line: 0, at });
                    }
                    LUA_TNUMBER => {
                        let n = lua_tonumberx(l, top - 1, std::ptr::null_mut());
                        numbered.insert(n as i64, (n, value));
                    }
                    _ => return Err("a table key is a string or a number".to_string()),
                }
                if named.len() + numbered.len() > MAX_ENTRIES {
                    return Err(format!("a table holds at most {MAX_ENTRIES} entries"));
                }
                lua_pop(l, 1);
            }
            let in_a_row = numbered
                .values()
                .enumerate()
                .all(|(i, (n, _))| *n == (i + 1) as f64);
            if named.is_empty() && in_a_row {
                Val::List(numbered.into_values().map(|(_, v)| v).collect())
            } else if numbered.is_empty() {
                Val::Table(named)
            } else {
                return Err("a table is a list or has string keys".to_string());
            }
        }
        _ => return Err("a boolean, number, string or table is expected".to_string()),
    })
}

/// Pushes `value`. New tables have no metatable, so no script code runs.
///
/// SAFETY: `l` is an open state.
pub(crate) unsafe fn push(l: *mut lua_State, value: &Val) {
    lua_checkstack(l, 4);
    match value {
        Val::Bool(b) => lua_pushboolean(l, c_int::from(*b)),
        Val::Int(i) => lua_pushnumber(l, *i as f64),
        Val::Num(n) => lua_pushnumber(l, *n),
        Val::Str(s) => push_text(l, s),
        Val::List(list) => {
            lua_createtable(l, list.len() as c_int, 0);
            for (i, v) in list.iter().enumerate() {
                push(l, v);
                lua_rawseti(l, -2, i as c_int + 1);
            }
        }
        Val::Table(t) => push_table(l, t),
    }
}

unsafe fn push_table(l: *mut lua_State, doc: &Doc) {
    lua_createtable(l, 0, doc.len() as c_int);
    for (key, item) in doc {
        push_text(l, key);
        push(l, &item.value);
        lua_rawset(l, -3);
    }
}

/// One entry of a table that goes to a script.
pub(crate) fn item(key: &str, value: Val) -> (String, cfg::Item) {
    let item = cfg::Item {
        value,
        line: 0,
        at: 0,
    };
    (key.to_string(), item)
}

/// A text of the game, with its own bytes.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn push_text(l: *mut lua_State, s: &str) {
    let s = s.raw();
    lua_pushlstring(l, s.as_ptr() as *const c_char, s.len());
}

/// The text argument at `idx`, cut to a line's length.
unsafe fn text(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    let bytes = arg_bytes(l, idx)?;
    Ok(gs_proto::text::decode(&bytes[..bytes.len().min(MAX_TEXT)]).replace('\0', ""))
}

pub(crate) fn managed<'a>(
    host: &'a HostState,
    what: &str,
) -> Result<&'a crate::manager::PluginData, String> {
    host.data
        .as_deref()
        .ok_or_else(|| format!("hl.{what} works only for a plugin in addons/th/scripting"))
}

/// `hl.plugin{ name=, version=, author=, needs={...} }`.
unsafe extern "C-unwind" fn plugin(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "plugin")?;
        let Val::Table(t) = to_val(l, 1, 2)? else {
            return Err("hl.plugin needs a table".to_string());
        };
        let word = |key: &str| match t.get(key).map(|i| &i.value) {
            None => String::new(),
            Some(Val::Str(s)) => s.chars().filter(|c| !c.is_control()).take(64).collect(),
            Some(v) => cfg::render(v),
        };
        let needs = match t.get("needs").map(|i| &i.value) {
            None => Vec::new(),
            Some(Val::List(l)) => l
                .iter()
                .map(|v| match v {
                    Val::Str(s) => Ok(s.clone()),
                    _ => Err("hl.plugin: needs is a list of plugin names".to_string()),
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err("hl.plugin: needs is a list of plugin names".to_string()),
        };
        host.declared = Declared {
            title: word("name"),
            version: word("version"),
            author: word("author"),
            needs,
        };
        // A loose script has no other plugin to need.
        let missing = match &host.data {
            Some(data) => data.addon.missing(&host.declared.needs),
            None => host.declared.needs.clone(),
        };
        if let Some(first) = missing.first() {
            let message = format!("needs the plugin {first}, which is not loaded");
            host.missing = missing;
            return Err(message);
        }
        Ok(0)
    })
}

/// `hl.config{ key = { default=, min=, max=, choices=, help= } }`: the table of values.
unsafe extern "C-unwind" fn config(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "config")?;
        if host.config.is_some() {
            return Err("hl.config is called once".to_string());
        }
        let Val::Table(spec) = to_val(l, 1, 4)? else {
            return Err("hl.config needs a table of settings".to_string());
        };
        if spec.len() > MAX_SETTINGS {
            return Err(format!("hl.config: at most {MAX_SETTINGS} settings"));
        }
        // Lua tables have no order; the settings go by name.
        let settings = spec
            .iter()
            .map(|(key, item)| Setting::new(key, &item.value))
            .collect::<Result<Vec<_>, _>>()?;
        // A loose script has no file: the defaults are its values.
        let values = match &host.data {
            Some(data) => {
                data.addon
                    .write_defaults(data.name, || defaults_file(data.name, &settings));
                data.addon.values(data.name, &settings, &host.log)
            }
            None => resolve(&settings, &[], &mut |_| {}),
        };
        lua_createtable(l, 0, settings.len() as c_int);
        for (setting, value) in settings.iter().zip(&values) {
            push_text(l, &setting.key);
            push(l, value);
            lua_rawset(l, -3);
        }
        lua_pushvalue(l, -1);
        let table = luaL_ref(l, LUA_REGISTRYINDEX);
        host.config = Some(Config {
            table,
            settings,
            values,
        });
        Ok(1)
    })
}

/// Every `hl.on_<event>`; upvalue 2 is its index in [`EVENTS`].
unsafe extern "C-unwind" fn on_event(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        // SAFETY: `install` made upvalue 2 a number.
        let index = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as usize;
        let what = EVENTS[index.min(EVENTS.len() - 1)];
        loading(host, what)?;
        managed(host, what)?;
        if host.events[index].is_some() {
            return Err(format!("hl.{what} is already registered"));
        }
        host.events[index] = Some(handler_ref(l, 1, what)?);
        Ok(0)
    })
}

/// `hl.set_fail_state(reason)`: the plugin stops itself.
unsafe extern "C-unwind" fn set_fail_state(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let reason = text(l, 1)?;
        (host.log)(
            Level::Error,
            &format!("tinyhlds: script {} failed: {reason}", host.name),
        );
        host.failed = Some(reason.clone());
        if !host.loading {
            host.pause.pause();
        }
        Err(reason)
    })
}

/// `hl.precache_<kind>(path)`; upvalue 2 is the kind.
unsafe extern "C-unwind" fn precache(l: *mut lua_State) -> lua_Ret {
    act::call(l, |host, l| {
        // SAFETY: `install` made upvalue 2 a number.
        let kind = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) as u8;
        let path = text(l, 1)?;
        // SAFETY: the box lives as long as the state; these borrows end here.
        let (eng, precaching) = unsafe { ((*host).eng, (*host).precaching) };
        let (Some(eng), true) = (eng, precaching) else {
            return Err("precaching is possible only inside hl.on_precache".to_string());
        };
        let relative = !path.is_empty()
            && path.len() < 64
            && !path.starts_with(['/', '\\'])
            && !path.contains("..")
            && !path.contains(':')
            && path.bytes().all(|b| (b' '..0x7f).contains(&b));
        if !relative {
            return Err(format!(
                "hl.precache: {path} is not a file of the game folder"
            ));
        }
        let kind = [
            PrecacheKind::Model,
            PrecacheKind::Sound,
            PrecacheKind::Generic,
            PrecacheKind::Event,
        ][usize::from(kind.min(3))];
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        let eng = unsafe { &mut *eng };
        eng.precache_check(kind, &path)
            .map_err(|e| format!("hl.precache: {path}: {e}"))?;
        let index = match kind {
            PrecacheKind::Model => eng.precache_model(&path),
            PrecacheKind::Sound => eng.precache_sound(&path),
            PrecacheKind::Generic => eng.precache_generic(&path),
            PrecacheKind::Event => u32::from(eng.precache_event(1, &path)),
        };
        lua_pushnumber(l, f64::from(index));
        Ok(1)
    })
}

unsafe extern "C-unwind" fn server_print(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let mut line = text(l, 1)?;
        line.push('\n');
        engine(host)?.server_print(&line);
        Ok(0)
    })
}

unsafe extern "C-unwind" fn log_message(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let mut line = text(l, 1)?.replace(['\n', '\r'], " ");
        line.push('\n');
        engine(host)?.alert_message(AlertType::Logged, &line.raw());
        Ok(0)
    })
}

unsafe extern "C-unwind" fn log_error(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let line = text(l, 1)?;
        (host.log)(
            Level::Error,
            &format!("tinyhlds: script {}: {line}", host.name),
        );
        Ok(0)
    })
}

/// `hl.log_file(name, text)`: a line in `addons/th/logs/<name>.log`.
unsafe extern "C-unwind" fn log_file(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = text(l, 1)?;
        let line = text(l, 2)?;
        // A digit first would be a day's file.
        let plain = (1..=32).contains(&name.len())
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && !name.eq_ignore_ascii_case("errors")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !plain {
            return Err("hl.log_file: the name is 1 to 32 letters, digits, _ or -".to_string());
        }
        if !host.log_names.contains(&name) {
            if host.log_names.len() >= MAX_LOGS {
                return Err(format!("hl.log_file: at most {MAX_LOGS} files"));
            }
            host.log_names.insert(name.clone());
        }
        managed(host, "log_file")?.addon.log_line(&name, &line);
        Ok(0)
    })
}

unsafe extern "C-unwind" fn map_name(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = engine(host)?.map_name().to_string();
        push_text(l, &name);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn game_name(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        push_text(l, &managed(host, "game_name")?.addon.game);
        Ok(1)
    })
}

unsafe extern "C-unwind" fn is_map_valid(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = text(l, 1)?;
        let valid = map_word(&name) && engine(host)?.is_map_valid(&name);
        lua_pushboolean(l, c_int::from(valid));
        Ok(1)
    })
}

/// The most maps `hl.map_cycle` gives.
const MAX_CYCLE: usize = 512;

/// The maps of the file `mapcyclefile` names, in its order, as the game reads it: a map per
/// line, then the least and most players in quotes.
pub(crate) fn read_cycle(eng: &mut dyn EngineApi) -> Vec<(String, i64, i64)> {
    let file = eng
        .cvar_get_string(CvarRef::Name("mapcyclefile"))
        .to_string();
    let text = eng.load_file(&file).unwrap_or_default();
    gs_proto::text::decode(&text)
        .lines()
        .filter_map(cycle_line)
        .filter(|(map, ..)| map_word(map))
        .take(MAX_CYCLE)
        .collect()
}

/// `hl.map_cycle()`: the cycle as it was at the map's start, without the maps that cannot be
/// loaded. Only a plugin that asks pays for that look at the maps.
unsafe extern "C-unwind" fn map_cycle(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let mut entries = host.map_cycle.clone();
        let eng = engine(host)?;
        entries.retain(|(map, ..)| eng.is_map_valid(map));
        lua_createtable(l, entries.len() as c_int, 0);
        for (i, (map, min, max)) in entries.iter().enumerate() {
            lua_createtable(l, 0, 3);
            push_text(l, map);
            lua_setfield(l, -2, c"map".as_ptr());
            lua_pushnumber(l, *min as f64);
            lua_setfield(l, -2, c"min".as_ptr());
            lua_pushnumber(l, *max as f64);
            lua_setfield(l, -2, c"max".as_ptr());
            lua_rawseti(l, -2, (i + 1) as _);
        }
        Ok(1)
    })
}

/// A line of the map cycle: the map and its bounds of players, 0 for none.
fn cycle_line(line: &str) -> Option<(String, i64, i64)> {
    let line = line.split("//").next().unwrap_or_default().trim();
    let mut words = line.splitn(2, char::is_whitespace);
    let map = words.next().filter(|w| !w.is_empty())?.trim_matches('"');
    let rules: Vec<&str> = words
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches('"')
        .split('\\')
        .collect();
    let bound = |key: &str| {
        let at = rules.iter().position(|w| w.eq_ignore_ascii_case(key));
        let value = at.and_then(|i| rules.get(i + 1));
        value
            .and_then(|v| v.parse::<i64>().ok())
            .map_or(0, |n| n.clamp(0, 32))
    };
    Some((map.to_string(), bound("minplayers"), bound("maxplayers")))
}

/// Whether `name` can be a map name in a command.
pub(crate) fn map_word(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 64
        && name
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"\"';/\\:".contains(&b))
        && !name.contains("..")
}

/// `hl.change_level(map)`.
unsafe extern "C-unwind" fn change_level(l: *mut lua_State) -> lua_Ret {
    act::call(l, |host, l| {
        let name = text(l, 1)?;
        // SAFETY: the box lives as long as the state; this borrow ends here.
        let Some(eng) = (unsafe { (*host).eng }) else {
            return Err("hl.change_level works only inside a hook or callback".to_string());
        };
        // SAFETY: `eng` is set only for the duration of one call, which holds the borrow.
        let eng = unsafe { &mut *eng };
        if !map_word(&name) || !eng.is_map_valid(&name) {
            return Err(format!("hl.change_level: there is no map {name}"));
        }
        eng.server_command(&format!("changelevel {name}\n"));
        Ok(0)
    })
}

unsafe extern "C-unwind" fn get_localinfo(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let key = text(l, 1)?;
        let value = engine(host)?.localinfo_value(&key);
        push_text(l, &value);
        Ok(1)
    })
}

/// `hl.pause_plugin(name)` and `hl.unpause_plugin(name)`; upvalue 2 is 1 to pause.
unsafe extern "C-unwind" fn pause_plugin(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        // SAFETY: `install` made upvalue 2 a number.
        let pause = lua_tonumberx(l, lua_upvalueindex(2), std::ptr::null_mut()) != 0.0;
        let name = text(l, 1)?;
        let request = if pause {
            Request::Pause(name)
        } else {
            Request::Unpause(name)
        };
        managed(host, "pause_plugin")?.addon.request(request)?;
        Ok(0)
    })
}

/// `hl.dir(kind)`: a folder of the addon, from the game folder.
unsafe extern "C-unwind" fn dir(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let kind = text(l, 1)?;
        let name = managed(host, "dir")?.name;
        let path = match kind.as_str() {
            "base" => "addons/th".to_string(),
            "configs" | "data" | "logs" => format!("addons/th/{kind}"),
            "custom" => "addons/th/data".to_string(),
            "plugin" => format!("addons/th/scripting/{name}"),
            _ => return Err("hl.dir: base, configs, data, custom, logs or plugin".to_string()),
        };
        push_text(l, &path);
        Ok(1)
    })
}

/// `hl.read_toml(name)`: the table of `configs/plugins/<plugin>/<name>.toml`, or nil.
unsafe extern "C-unwind" fn read_toml(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = text(l, 1)?;
        let data = managed(host, "read_toml")?;
        let path = format!("configs/plugins/{}/{name}.toml", data.name);
        match data.addon.doc(&path) {
            Some(doc) => push_table(l, &doc),
            None => lua_pushnil(l),
        }
        Ok(1)
    })
}

/// `require`, run once per plugin with its loader as the argument.
const REQUIRE: &str = r#"
local load_module = ...
local error, pcall, type = error, pcall, type
local loaded = {}
function require(name)
  if type(name) ~= "string" then error("require needs a name", 2) end
  local value = loaded[name]
  if value == false then error("require: " .. name .. " requires itself", 2) end
  if value ~= nil then return value end
  local chunk = load_module(name)
  loaded[name] = false
  local ok, result = pcall(chunk, name)
  if not ok then loaded[name] = nil; error(result, 0) end
  if result == nil then result = true end
  loaded[name] = result
  return result
end
"#;

/// The largest script file `require` reads.
pub(crate) const MAX_SOURCE: u64 = 1 << 20;

/// The function of the module file of `name`, compiled and not run.
unsafe extern "C-unwind" fn load_module(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let name = text(l, 1)?;
        let data = managed(host, "require")?;
        let plain = name.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        });
        if !plain {
            return Err(format!(
                "require: {name} is not a name of a file of this plugin"
            ));
        }
        let relative = format!("{}.lua", name.replace('.', "/"));
        let missing = |_| format!("require: there is no {relative} in this plugin");
        let root = data.dir.canonicalize().map_err(missing)?;
        let path = root.join(&relative).canonicalize().map_err(missing)?;
        if !path.starts_with(&root) || !path.is_file() {
            return Err(format!("require: {relative} is not a file of this plugin"));
        }
        if path.metadata().map_err(missing)?.len() > MAX_SOURCE {
            return Err(format!("require: {relative} is too large"));
        }
        let source = std::fs::read(&path).map_err(missing)?;
        let chunk = std::ffi::CString::new(format!("@scripting/{}/{relative}", data.name))
            .unwrap_or_default();
        let status = luaL_loadbufferx(
            l,
            source.as_ptr() as *const c_char,
            source.len(),
            chunk.as_ptr(),
            c"t".as_ptr(),
        );
        if status != 0 {
            return Err(gs_proto::text::decode(arg_bytes(l, -1)?).into_owned());
        }
        Ok(1)
    })
}

/// Gives the state its `require`.
///
/// SAFETY: `l` is an open state and `host` is the box of its `HostState`.
pub(crate) unsafe fn install_require(l: *mut lua_State, host: *mut HostState) -> bool {
    let status = luaL_loadbufferx(
        l,
        REQUIRE.as_ptr() as *const c_char,
        REQUIRE.len(),
        c"@require".as_ptr(),
        c"t".as_ptr(),
    );
    if status != 0 {
        lua_pop(l, 1);
        return false;
    }
    lua_pushlightuserdata(l, host as *mut std::ffi::c_void);
    lua_pushcclosure(l, load_module, 1);
    let ran = lua_pcall(l, 1, 0, 0) == 0;
    if !ran {
        lua_pop(l, 1);
    }
    ran
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 14] = [
    (c"plugin", plugin),
    (c"config", config),
    (c"set_fail_state", set_fail_state),
    (c"server_print", server_print),
    (c"log_message", log_message),
    (c"log_error", log_error),
    (c"log_file", log_file),
    (c"map_name", map_name),
    (c"game_name", game_name),
    (c"is_map_valid", is_map_valid),
    (c"map_cycle", map_cycle),
    (c"change_level", change_level),
    (c"get_localinfo", get_localinfo),
    (c"dir", dir),
];

/// The functions with a number beside the host state, and `read_toml`.
pub(crate) const NUMBERED: [(&CStr, lua_CFunction, u8); 7] = [
    (c"precache_model", precache, 0),
    (c"precache_sound", precache, 1),
    (c"precache_generic", precache, 2),
    (c"precache_event", precache, 3),
    (c"pause_plugin", pause_plugin, 1),
    (c"unpause_plugin", pause_plugin, 0),
    (c"read_toml", read_toml, 0),
];

/// Adds these functions to the `hl` table on top of the stack.
///
/// SAFETY: `l` is an open state and `host` is the box of its `HostState`.
pub(crate) unsafe fn install(l: *mut lua_State, host: *mut HostState) {
    let user = host as *mut std::ffi::c_void;
    for (name, f) in FUNCTIONS {
        lua_pushlightuserdata(l, user);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    for (name, f, number) in NUMBERED {
        lua_pushlightuserdata(l, user);
        lua_pushnumber(l, f64::from(number));
        lua_pushcclosure(l, f, 2);
        lua_setfield(l, -2, name.as_ptr());
    }
    for (index, name) in EVENTS.iter().enumerate() {
        lua_pushlightuserdata(l, user);
        lua_pushnumber(l, index as f64);
        lua_pushcclosure(l, on_event, 2);
        let name = std::ffi::CString::new(*name).unwrap_or_default();
        lua_setfield(l, -2, name.as_ptr());
    }
}
