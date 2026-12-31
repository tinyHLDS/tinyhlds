//! `hl.command`, the targets of a command, and the rights of players.

use gs_proto::text::Text as _;
use std::ffi::{c_int, CStr};
use std::sync::Arc;

use gs_hooks::gamedata;
use gs_hooks::surface::{EngineApi, MsgDest};
use luajit_sys::*;

use crate::api::{arg_bytes, engine, guarded, handler_ref, loading};
use crate::cfg::{Doc, Val};
use crate::life::{item, managed, push, push_text, to_val};
use crate::manager::Addon;
use crate::rights::{self, By, Held, Subject, IGNORE_IMMUNITY};
use crate::vm::{HostState, Runtime};

/// The most commands of one plugin.
const MAX_COMMANDS: usize = 128;
/// The most arguments of a command and the longest reply.
const MAX_ARGS: usize = 64;
const MAX_REPLY: usize = 1000;
const SVC_PRINT: u8 = 8;
/// Names that the engine or the script system takes.
const RESERVED: [&str; 4] = ["say", "say_team", "menuselect", "th"];

pub(crate) const CONSOLE: usize = 0;
pub(crate) const CHAT: usize = 1;
pub(crate) const SERVER: usize = 2;
const PLACES: [&str; 3] = ["console", "chat", "server"];

/// What a command is, for the help and for other scripts.
#[derive(Clone, Debug)]
pub(crate) struct Info {
    pub(crate) name: String,
    /// The right it needs, empty for everyone. `commands.toml` can change it.
    pub(crate) right: String,
    pub(crate) help: String,
    pub(crate) usage: String,
    pub(crate) places: [bool; 3],
}

pub(crate) struct Command {
    pub(crate) info: Info,
    /// Whether chat takes the name without `/` or `!`.
    plain: bool,
    args_min: usize,
    handler: c_int,
}

/// The words of `line`. Quotes hold words together; a quote with no end takes the rest.
pub(crate) fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() && out.len() < MAX_ARGS {
        let (word, after) = match rest.strip_prefix('"') {
            Some(q) => q.split_once('"').unwrap_or((q, "")),
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        out.push(word.to_string());
        rest = after.trim_start();
    }
    out
}

/// The server console's words with the ids it cut at `:` joined again.
fn joined(args: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = 0;
    for &word in args.iter().take(MAX_ARGS) {
        match out.last_mut() {
            Some(last) if open > 0 => {
                last.push_str(word);
                open -= 1;
            }
            _ => {
                let id = word.starts_with("STEAM_") || word.starts_with("VALVE_");
                open = if id && !word.contains(':') { 4 } else { 0 };
                out.push(word.to_string());
            }
        }
    }
    out
}

/// A line to the console of `player`, or to the server console for 0.
pub(crate) fn reply(eng: &mut dyn EngineApi, player: u16, text: &str) {
    let text = gs_proto::text::cut_whole(text, MAX_REPLY);
    let text = text.trim_end_matches('\n').replace('\0', "");
    if player == 0 {
        eng.server_print(&format!("{text}\n"));
    } else if eng.player_userid(player) > 0 {
        let body = format!("{text}\n\0");
        eng.message(MsgDest::One(player), SVC_PRINT, &body.raw());
    }
}

/// The rights of `player`, who is a client.
pub(crate) fn held(addon: &Addon, eng: &mut dyn EngineApi, player: u16) -> Held {
    let who = Subject::of(eng, player, &addon.password_key());
    addon.rights().held(&who)
}

/// Whether `player` has `right`. The server console has every one.
pub(crate) fn allowed(addon: &Addon, eng: &mut dyn EngineApi, player: u16, right: &str) -> bool {
    player == 0 || right.is_empty() || held(addon, eng, player).has(right)
}

/// Runs the command of `line`, typed by the client in `ent`. True when the line is spent.
pub(crate) fn client_line(rt: &Runtime, eng: &mut dyn EngineApi, ent: u16, line: &str) -> bool {
    let line = line.trim();
    let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    if !first.eq_ignore_ascii_case("say") && !first.eq_ignore_ascii_case("say_team") {
        let Some(command) = rt.command_named(first, CONSOLE) else {
            return false;
        };
        run(rt, eng, &command, ent, &words(rest), rest.trim(), false);
        return true;
    }
    let mut said = rest.trim();
    if let Some(inner) = said.strip_prefix('"') {
        said = inner.strip_suffix('"').unwrap_or(inner).trim();
    }
    let (marked, body) = match said.strip_prefix(['/', '!']) {
        Some(body) => (true, body),
        None => (false, said),
    };
    let (name, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    match rt.command_named(name, CHAT) {
        Some(command) if marked || command.plain => {
            run(rt, eng, &command, ent, &words(rest), rest.trim(), true)
        }
        _ => false,
    }
}

/// Runs the command typed on the server console. True when there is one.
pub(crate) fn server_line(rt: &Runtime, eng: &mut dyn EngineApi, args: &[&str]) -> bool {
    let Some(command) = args.first().and_then(|n| rt.command_named(n, SERVER)) else {
        return false;
    };
    let args = joined(&args[1..]);
    run(rt, eng, &command, 0, &args, &args.join(" "), false);
    true
}

fn run(
    rt: &Runtime,
    eng: &mut dyn EngineApi,
    command: &Command,
    player: u16,
    args: &[String],
    text: &str,
    chat: bool,
) -> bool {
    let Some(addon) = rt.addon() else {
        return false;
    };
    if player != 0 && !addon.spend(eng.player_userid(player), eng.real_time()) {
        return true;
    }
    let info = &command.info;
    let right = addon.command_right(&info.name, &info.right);
    if !allowed(&addon, eng, player, &right) {
        let text = crate::lang::server_text(
            &addon,
            eng,
            player,
            "th.no_access",
            "You have no access to that command.",
            "",
        );
        reply(eng, player, &text);
        return true;
    }
    if args.len() < command.args_min {
        let usage = format!("Usage: {} {}", info.name, info.usage);
        reply(eng, player, usage.trim_end());
        return true;
    }
    let hide = rt.run_command(eng, command.handler, player, args, text);
    hide || !chat
}

/// The client in edict `ent`, as a target.
struct Player {
    ent: u16,
    userid: i32,
    name: String,
    auth: String,
}

fn players(eng: &mut dyn EngineApi) -> Vec<Player> {
    (1..=eng.max_clients())
        .filter_map(|ent| {
            let auth = eng.player_auth_id(ent);
            (!auth.is_empty() && auth != "HLTV" && auth != "UNKNOWN").then(|| Player {
                ent,
                userid: eng.player_userid(ent),
                name: eng.info_key_value(ent, "name"),
                auth,
            })
        })
        .collect()
}

pub(crate) fn int_of(eng: &dyn EngineApi, ent: u16, field: &str) -> Option<i32> {
    match gamedata::get(eng, ent, gamedata::find(field)?) {
        Ok(gs_hooks::actions::Value::Int(n)) => Some(n),
        Ok(gs_hooks::actions::Value::Num(n)) => Some(n as i32),
        _ => None,
    }
}

fn alive(eng: &dyn EngineApi, ent: u16) -> bool {
    int_of(eng, ent, "deadflag") == Some(0) && int_of(eng, ent, "health").is_some_and(|h| h > 0)
}

#[derive(Default)]
pub(crate) struct Options {
    multiple: bool,
    alive: bool,
    dead: bool,
    no_bots: bool,
    ignore_immunity: bool,
    quiet: bool,
}

/// The players that `text` names for `admin`, or why there are none.
pub(crate) fn find_target(
    addon: &Addon,
    eng: &mut dyn EngineApi,
    admin: u16,
    text: &str,
    options: &Options,
) -> Result<Vec<u16>, String> {
    let say = |eng: &mut dyn EngineApi, key: &str, default: &str, arg: &str| {
        crate::lang::server_text(addon, eng, admin, key, default, arg)
    };
    let no_match = |eng: &mut dyn EngineApi| say(eng, "th.no_match", "No player matches.", "");
    let all = players(eng);
    let group = text.strip_prefix('@').map(str::to_ascii_lowercase);
    let mut found: Vec<&Player> = match group.as_deref() {
        Some(group) if options.multiple => {
            let team = |p: &Player| int_of(eng, p.ent, "player_team");
            let pick: Box<dyn Fn(&Player) -> bool> = match group {
                "all" => Box::new(|_| true),
                "t" => Box::new(move |p| team(p) == Some(1)),
                "ct" => Box::new(move |p| team(p) == Some(2)),
                "spec" => Box::new(move |p| team(p) == Some(3)),
                "alive" => Box::new(|p| alive(eng, p.ent)),
                "dead" => Box::new(|p| !alive(eng, p.ent)),
                "me" => Box::new(move |p| p.ent == admin),
                _ => return Err(say(eng, "th.no_group", "There is no group @{1}.", group)),
            };
            all.iter().filter(|p| pick(p)).collect()
        }
        Some(_) => return Err(say(eng, "th.one_player", "Name one player.", "")),
        None => {
            let by = |f: &dyn Fn(&Player) -> bool| all.iter().filter(|p| f(p)).collect::<Vec<_>>();
            if let Some(id) = text.strip_prefix('#') {
                let id = id.parse::<i32>().ok();
                by(&|p| Some(p.userid) == id)
            } else if text.starts_with("STEAM_") || text.starts_with("VALVE_") {
                by(&|p| p.auth == text)
            } else if text.is_empty() || text.parse::<std::net::Ipv4Addr>().is_ok() {
                // An address is not a name, though a player can take one as his name.
                Vec::new()
            } else {
                let wanted = text.to_lowercase();
                let exact = by(&|p| p.name.to_lowercase() == wanted);
                match exact.is_empty() {
                    true => by(&|p| p.name.to_lowercase().contains(&wanted)),
                    false => exact,
                }
            }
        }
    };
    let many = group.is_some();
    if found.is_empty() {
        return Err(no_match(eng));
    }
    if !many && found.len() > 1 {
        let names: Vec<String> = found
            .iter()
            .map(|p| format!("#{} {}", p.userid, p.name))
            .collect();
        return Err(say(
            eng,
            "th.many",
            "More than one player matches: {1}",
            &names.join(", "),
        ));
    }
    let may_pass =
        admin == 0 || options.ignore_immunity || { held(addon, eng, admin).has(IGNORE_IMMUNITY) };
    let mut why = no_match(eng);
    found.retain(|p| {
        if options.no_bots && p.auth == "BOT" {
            why = say(eng, "th.is_bot", "{1} is a bot.", &p.name);
            false
        } else if options.alive && !alive(eng, p.ent) {
            why = say(eng, "th.not_alive", "{1} is not alive.", &p.name);
            false
        } else if options.dead && alive(eng, p.ent) {
            why = say(eng, "th.not_dead", "{1} is not dead.", &p.name);
            false
        } else if !may_pass && p.ent != admin && held(addon, eng, p.ent).has("immunity") {
            why = say(eng, "th.immunity", "{1} has immunity.", &p.name);
            false
        } else {
            true
        }
    });
    match found.is_empty() {
        true => Err(why),
        false => Ok(found.iter().map(|p| p.ent).collect()),
    }
}

// The functions of `hl`.

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 12] = [
    (c"command", command),
    (c"commands", commands),
    (c"reply", hl_reply),
    (c"find_target", hl_find_target),
    (c"rights", hl_rights),
    (c"has_right", has_right),
    (c"add_right", add_right),
    (c"remove_right", remove_right),
    (c"admins", admins),
    (c"add_admin", add_admin),
    (c"clear_admins", clear_admins),
    (c"set_admin_source", set_admin_source),
];

/// The player number at `idx`: 0 is the server console.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn arg_player(l: *mut lua_State, idx: c_int) -> Result<u16, String> {
    let mut isnum = 0;
    let n = lua_tonumberx(l, idx, &mut isnum);
    if isnum == 0 || n.fract() != 0.0 || !(0.0..=32.0).contains(&n) {
        return Err("hl: a player number is expected".to_string());
    }
    Ok(n as u16)
}

/// The text at `idx`.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn arg_text(l: *mut lua_State, idx: c_int) -> Result<String, String> {
    Ok(gs_proto::text::decode(arg_bytes(l, idx)?).into_owned())
}

/// The table at `idx`, none when there is nothing.
///
/// SAFETY: `l` is a running state.
pub(crate) unsafe fn arg_table(
    l: *mut lua_State,
    idx: c_int,
    what: &str,
) -> Result<Option<Doc>, String> {
    if lua_type(l, idx) <= LUA_TNIL {
        return Ok(None);
    }
    match to_val(l, idx, 3)? {
        Val::Table(t) => Ok(Some(t)),
        Val::List(list) if list.is_empty() => Ok(Some(Doc::new())),
        _ => Err(format!("hl.{what} takes a table")),
    }
}

fn addon_of(host: &HostState, what: &str) -> Result<Arc<Addon>, String> {
    Ok(Arc::clone(&managed(host, what)?.addon))
}

/// `hl.command{ name=, right=, help=, usage=, places=, plain=, args_min=, run= }`.
unsafe extern "C-unwind" fn command(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        loading(host, "command")?;
        let data = managed(host, "command")?;
        let (plugin, addon) = (data.name, Arc::clone(&data.addon));
        if lua_type(l, 1) != LUA_TTABLE {
            return Err("hl.command needs a table".to_string());
        }
        let mut text = [const { String::new() }; 4];
        for (value, key) in text.iter_mut().zip([c"name", c"right", c"help", c"usage"]) {
            lua_getfield(l, 1, key.as_ptr());
            if lua_type(l, -1) == LUA_TSTRING {
                *value = arg_text(l, -1)?
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(128)
                    .collect();
            } else if lua_type(l, -1) != LUA_TNIL {
                return Err("hl.command: name, right, help and usage are texts".to_string());
            }
            lua_settop(l, -2);
        }
        let [name, right, help, usage] = text;
        let name = name.to_ascii_lowercase();
        let fits = (1..=32).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_+.-".contains(&b));
        if !fits || RESERVED.contains(&name.as_str()) {
            return Err(format!("hl.command: {name:?} cannot be a command's name"));
        }
        if !right.is_empty() && !rights::right_word(&right) {
            return Err("hl.command: a right is a word of a-z, 0-9 and _".to_string());
        }
        if host.commands.len() >= MAX_COMMANDS {
            return Err("hl.command: too many commands".to_string());
        }
        if host.commands.iter().any(|c| c.info.name == name) {
            return Err(format!("hl.command: {name} is registered twice"));
        }
        if let Some(other) = addon.owner_of(&name, plugin) {
            return Err(format!("hl.command: the plugin {other} has {name}"));
        }
        let mut places = [true; 3];
        lua_getfield(l, 1, c"places".as_ptr());
        if lua_type(l, -1) != LUA_TNIL {
            let Val::List(list) = to_val(l, -1, 2)? else {
                return Err("hl.command: places is a list".to_string());
            };
            places = [false; 3];
            for value in &list {
                let at = PLACES
                    .iter()
                    .position(|p| matches!(value, Val::Str(s) if s == p));
                places[at.ok_or("hl.command: a place is console, chat or server")?] = true;
            }
        }
        lua_getfield(l, 1, c"plain".as_ptr());
        let plain = lua_toboolean(l, -1) != 0;
        lua_getfield(l, 1, c"args_min".as_ptr());
        let args_min = lua_tonumberx(l, -1, std::ptr::null_mut()).clamp(0.0, 64.0) as usize;
        lua_getfield(l, 1, c"run".as_ptr());
        let handler = handler_ref(l, -1, "command: run")?;
        host.commands.push(Arc::new(Command {
            info: Info {
                name,
                right,
                help,
                usage,
                places,
            },
            plain,
            args_min,
            handler,
        }));
        Ok(0)
    })
}

/// `hl.commands([place])`: what is registered, with the right each needs now.
unsafe extern "C-unwind" fn commands(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, "commands")?;
        let place = match lua_type(l, 1) {
            t if t <= LUA_TNIL => None,
            _ => {
                let word = arg_text(l, 1)?;
                let at = PLACES.iter().position(|p| *p == word);
                Some(at.ok_or("hl.commands: a place is console, chat or server")?)
            }
        };
        let mut list = addon.commands();
        // Those of this plugin are not published while it loads.
        if host.loading {
            list.retain(|(plugin, _)| *plugin != host.name);
            list.extend(host.commands.iter().map(|c| (host.name, c.info.clone())));
        }
        let list = list
            .into_iter()
            .filter(|(_, c)| place.is_none_or(|p| c.places[p]))
            .map(|(plugin, c)| {
                let right = addon.command_right(&c.name, &c.right);
                Val::Table(Doc::from([
                    item("name", Val::Str(c.name)),
                    item("right", Val::Str(right)),
                    item("help", Val::Str(c.help)),
                    item("usage", Val::Str(c.usage)),
                    item("plugin", Val::Str(plugin.to_string())),
                ]))
            })
            .collect();
        push(l, &Val::List(list));
        Ok(1)
    })
}

/// `hl.reply(player, text)`.
unsafe extern "C-unwind" fn hl_reply(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let player = arg_player(l, 1)?;
        let text = arg_text(l, 2)?;
        reply(engine(host)?, player, &text);
        Ok(0)
    })
}

/// `hl.find_target(admin, text, options)`: the list of players, or nil and why.
unsafe extern "C-unwind" fn hl_find_target(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, "find_target")?;
        let admin = arg_player(l, 1)?;
        let text = arg_text(l, 2)?;
        let mut options = Options::default();
        for (key, item) in arg_table(l, 3, "find_target")?.unwrap_or_default() {
            let on = item.value == Val::Bool(true);
            match key.as_str() {
                "multiple" => options.multiple = on,
                "alive" => options.alive = on,
                "dead" => options.dead = on,
                "bots" => options.no_bots = !on,
                "ignore_immunity" => options.ignore_immunity = on,
                "quiet" => options.quiet = on,
                _ => return Err(format!("hl.find_target has no option {key}")),
            }
        }
        let eng = engine(host)?;
        match find_target(&addon, eng, admin, &text, &options) {
            Ok(found) => {
                let list = found.into_iter().map(|e| Val::Int(e.into())).collect();
                push(l, &Val::List(list));
                Ok(1)
            }
            Err(why) => {
                if !options.quiet {
                    reply(eng, admin, &why);
                }
                lua_pushnil(l);
                push_text(l, &why);
                Ok(2)
            }
        }
    })
}

/// `hl.rights(player)`: the words of a player's rights, in order.
unsafe extern "C-unwind" fn hl_rights(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, "rights")?;
        let player = arg_player(l, 1)?;
        let list = match player {
            0 => vec![Val::Str(rights::ALL.to_string())],
            _ => held(&addon, engine(host)?, player)
                .words()
                .map(|w| Val::Str(w.clone()))
                .collect(),
        };
        push(l, &Val::List(list));
        Ok(1)
    })
}

/// `hl.has_right(player, word)`.
unsafe extern "C-unwind" fn has_right(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, "has_right")?;
        let player = arg_player(l, 1)?;
        let word = arg_text(l, 2)?;
        let has = allowed(&addon, engine(host)?, player, &word);
        lua_pushboolean(l, c_int::from(has));
        Ok(1)
    })
}

unsafe fn grant(l: *mut lua_State, give: bool, what: &'static str) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, what)?;
        let player = arg_player(l, 1)?;
        let word = arg_text(l, 2)?;
        let eng = engine(host)?;
        let userid = eng.player_userid(player);
        if player == 0 || userid <= 0 {
            return Err(format!("hl.{what}: there is no such player"));
        }
        let online: Vec<i32> = (1..=eng.max_clients())
            .map(|e| eng.player_userid(e))
            .collect();
        addon
            .rights()
            .grant(userid, &word, give, |u| online.contains(&u))?;
        Ok(0)
    })
}

unsafe extern "C-unwind" fn add_right(l: *mut lua_State) -> lua_Ret {
    grant(l, true, "add_right")
}

unsafe extern "C-unwind" fn remove_right(l: *mut lua_State) -> lua_Ret {
    grant(l, false, "remove_right")
}

/// `hl.admins()`: the entries in force, without their passwords.
unsafe extern "C-unwind" fn admins(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let addon = addon_of(host, "admins")?;
        let list = addon
            .rights()
            .entries()
            .map(|e| {
                let (kind, value) = match &e.by {
                    By::SteamId(id) => ("steam_id", id.clone()),
                    By::Ip(ip, 32) => ("ip", ip.to_string()),
                    By::Ip(ip, bits) => ("ip", format!("{ip}/{bits}")),
                    By::Name(n) => ("player_name", n.clone()),
                    By::Tag(t) => ("tag", t.clone()),
                };
                let can = e.rights.iter().map(|w| Val::Str(w.clone())).collect();
                Val::Table(Doc::from([
                    item(kind, Val::Str(value)),
                    item("group", Val::Str(e.group.clone())),
                    item("can", Val::List(can)),
                    item("password", Val::Bool(e.has_password())),
                ]))
            })
            .collect();
        push(l, &Val::List(list));
        Ok(1)
    })
}

/// `hl.add_admin{ steam_id=, ip=, player_name=, tag=, password=, can= }`.
unsafe extern "C-unwind" fn add_admin(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let data = managed(host, "add_admin")?;
        let (plugin, addon) = (data.name, Arc::clone(&data.addon));
        let table = arg_table(l, 1, "add_admin")?.ok_or("hl.add_admin takes a table")?;
        let entry =
            rights::entry(&table, &Default::default()).map_err(|e| format!("hl.add_admin: {e}"))?;
        addon.rights().add(plugin, entry)?;
        Ok(0)
    })
}

/// `hl.clear_admins()`: takes back what this plugin added.
unsafe extern "C-unwind" fn clear_admins(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, _| {
        let data = managed(host, "clear_admins")?;
        data.addon.rights().clear(data.name);
        Ok(0)
    })
}

/// `hl.set_admin_source(list)`: these entries are in force in place of `admins.toml`;
/// nil brings the file back.
unsafe extern "C-unwind" fn set_admin_source(l: *mut lua_State) -> lua_Ret {
    guarded(l, |host, l| {
        let data = managed(host, "set_admin_source")?;
        let (plugin, addon) = (data.name, Arc::clone(&data.addon));
        let entries = match lua_type(l, 1) {
            t if t <= LUA_TNIL => None,
            _ => {
                let list = match to_val(l, 1, 4)? {
                    Val::List(list) => list,
                    Val::Table(t) if t.is_empty() => Vec::new(),
                    _ => return Err("hl.set_admin_source takes a list or nil".to_string()),
                };
                let mut entries = Vec::new();
                for value in &list {
                    let Val::Table(t) = value else {
                        return Err("hl.set_admin_source: an entry is a table".to_string());
                    };
                    // A row with an error is left out; the others still count.
                    match rights::entry(t, &Default::default()) {
                        Ok(e) => entries.push(e),
                        Err(e) => {
                            addon.error(&format!("{plugin}: an admin is left out: {e}"));
                        }
                    }
                }
                Some(entries)
            }
        };
        let with_file = match lua_type(l, 2) {
            t if t <= LUA_TNIL => false,
            _ => match to_val(l, 2, 1)? {
                Val::Table(t) if t.keys().all(|k| k == "with_file") => {
                    matches!(t.get("with_file").map(|i| &i.value), Some(Val::Bool(true)))
                }
                _ => return Err("hl.set_admin_source takes { with_file = true }".to_string()),
            },
        };
        addon.rights().set_source(plugin, entries, with_file)?;
        Ok(0)
    })
}
