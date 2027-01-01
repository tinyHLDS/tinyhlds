//! The manager's part of the rights: the hooks at a player's connect and name change, and
//! the verbs of `th` that players may type.

use std::fmt::Write as _;
use std::sync::Arc;

use gs_engine::spawn::GameHooks;
use gs_hooks::actions::Action;
use gs_hooks::game_dll::{client_command, client_connect, client_user_info_changed};
use gs_hooks::surface::EngineApi;
use gs_hooks::{Status, PRIORITY_DEFAULT};

use crate::cmds::{self, CONSOLE, SERVER};
use crate::manager::{Addon, Request};
use crate::rights::By;
use crate::settings;

const REFUSED: &str =
    "This name is protected. Set the password with setinfo, or take another name.";
/// The lines of one page of `th help`.
const PAGE: usize = 8;

/// Adds the hooks that serve every map: a protected name takes its password, and `th`
/// works for players.
pub(crate) fn install<G: 'static>(addon: &Arc<Addon>, hooks: &mut GameHooks<G>) {
    let own = Arc::clone(addon);
    hooks.client_connect.on_pre(
        PRIORITY_DEFAULT,
        move |_: &mut G, eng: &mut dyn EngineApi, a: &mut client_connect::Args<'_>| {
            gs_hooks::ended::forget();
            let password = eng.info_key_value(a.ent, &own.password_key());
            if !own.rights().refuses(a.name, &password) {
                return Status::Ignored;
            }
            cmds::reply(eng, a.ent, REFUSED);
            Status::Supercede(false)
        },
    );
    let own = Arc::clone(addon);
    hooks.client_user_info_changed.on_pre(
        PRIORITY_DEFAULT,
        move |_: &mut G, eng: &mut dyn EngineApi, a: &mut client_user_info_changed::Args<'_>| {
            gs_hooks::ended::forget();
            let value = |key: &str| {
                let mut words = a.info.split('\\').skip(1);
                while let (Some(k), Some(v)) = (words.next(), words.next()) {
                    if k == key {
                        return v;
                    }
                }
                ""
            };
            let password = value(&own.password_key());
            if eng.player_userid(a.ent) > 0 && own.rights().refuses(value("name"), password) {
                cmds::reply(eng, a.ent, REFUSED);
                let drop = Action::DropClient {
                    slot: a.ent.into(),
                    reason: REFUSED.to_string(),
                };
                if let Err(e) = eng.engine_call(&drop) {
                    own.error(&e);
                }
            }
            Status::Ignored
        },
    );
    let own = Arc::clone(addon);
    hooks.client_command.on_pre(
        PRIORITY_DEFAULT,
        move |_: &mut G, eng: &mut dyn EngineApi, a: &mut client_command::Args<'_>| {
            gs_hooks::ended::forget();
            let mut words = cmds::words(a.cmd);
            if !words.first().is_some_and(|w| w.eq_ignore_ascii_case("th")) {
                return Status::Ignored;
            }
            words.remove(0);
            let userid = eng.player_userid(a.ent);
            if own.spend(userid, eng.real_time()) {
                let request = Request::Client {
                    player: a.ent,
                    userid,
                    args: words,
                };
                if let Err(e) = own.request(request) {
                    cmds::reply(eng, a.ent, &e);
                }
            }
            Status::Supercede(true)
        },
    );
}

/// The right a player needs for `th <verb>`, which `commands.toml` changes as `th_<verb>`.
pub(crate) fn verb_right(addon: &Addon, verb: &str) -> String {
    let own = match verb {
        "help" => "",
        "who" => "kick",
        "cvars" => "cvar",
        _ => "config",
    };
    addon.command_right(&format!("th_{verb}"), own)
}

/// `th help [page]`: the commands that `player` may use.
pub(crate) fn help(
    addon: &Addon,
    mut eng: Option<&mut dyn EngineApi>,
    player: u16,
    page: Option<&str>,
) -> String {
    let place = if player == 0 { SERVER } else { CONSOLE };
    let mut list: Vec<_> = addon
        .commands()
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| c.places[place] || (player != 0 && c.places[cmds::CHAT]))
        .filter(|c| {
            let right = addon.command_right(&c.name, &c.right);
            eng.as_deref_mut()
                .is_none_or(|eng| cmds::allowed(addon, eng, player, &right))
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    let pages = list.len().div_ceil(PAGE).max(1);
    let page = page
        .and_then(|p| p.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, pages);
    let mut out = format!("commands, page {page} of {pages}\n");
    for c in list.iter().skip((page - 1) * PAGE).take(PAGE) {
        let chat = if c.places[place] { "" } else { "say /" };
        let line = format!("{chat}{} {}", c.name, c.usage);
        let _ = match c.help.as_str() {
            "" => writeln!(out, "{}", line.trim_end()),
            help => writeln!(out, "{}  - {help}", line.trim_end()),
        };
    }
    out
}

/// `th admins`: the entries in force, without their passwords.
pub(crate) fn admins(addon: &Addon) -> String {
    let mut out = String::from("admins\n");
    for e in addon.rights().entries() {
        let who = match &e.by {
            By::SteamId(id) => id.clone(),
            By::Ip(ip, bits) => format!("{ip}/{bits}"),
            By::Name(n) => format!("name {n:?}"),
            By::Tag(t) => format!("tag {t:?}"),
        };
        let group = match e.group.as_str() {
            "" => "-",
            g => g,
        };
        let can: Vec<&str> = e.rights.iter().map(String::as_str).collect();
        let _ = writeln!(out, "{who} {group} {}", can.join(","));
    }
    out
}

/// `th who`: the players and their rights.
pub(crate) fn who(addon: &Addon, eng: &mut dyn EngineApi) -> String {
    let mut out = String::from("userid name rights\n");
    for ent in 1..=eng.max_clients() {
        if eng.player_auth_id(ent).is_empty() || eng.player_userid(ent) <= 0 {
            continue;
        }
        let held = cmds::held(addon, eng, ent);
        let words: Vec<&str> = held.words().map(String::as_str).collect();
        let _ = writeln!(
            out,
            "#{} {} {}",
            eng.player_userid(ent),
            eng.info_key_value(ent, "name"),
            if words.is_empty() {
                "-".to_string()
            } else {
                words.join(",")
            }
        );
    }
    out
}

/// `th cvars <plugin>`: its settings, their values and limits.
pub(crate) fn cvars(addon: &Addon, eng: &dyn EngineApi, plugin: &str) -> String {
    let mut records = addon.cvars();
    records.retain(|(p, _)| *p == plugin);
    if records.is_empty() {
        return format!("{plugin} has no settings\n");
    }
    let mut out = String::new();
    for (_, r) in &records {
        let line = settings::line(eng, r);
        let _ = writeln!(out, "{line}");
    }
    out
}
