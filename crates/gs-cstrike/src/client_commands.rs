//! The small commands of a player (InternalCommand).

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::buy::commands::giveable;
use crate::chat::IgnoreChat;
use crate::consts::{ATTN_NORM, CHAN_ITEM, PITCH_NORM};
use crate::entity::GameState;
use crate::multiplay::is_dormant;
use crate::player::client_update::force_client_dll_update;
use crate::player::hud::{self, HUD_PRINTCENTER, HUD_PRINTTALK};
use crate::player::observer::is_observing_player;
use crate::player::{Ids, Msg, Player};
use crate::weapons::ammo::give_ammo;
use crate::weapons::base::since;
use crate::weapons::inventory::give_named_item_ex;
use crate::weapons::item_info;

#[cfg(test)]
mod tests;

/// `m_flLastCommandTime`: from when on a command is read again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CommandTimes {
    full_update: f32,
    night_vision: f32,
    pub(crate) list_maps: f32,
    pub(crate) vote_map: f32,
}

impl CommandTimes {
    pub(crate) fn full_update(&self) -> f32 {
        self.full_update
    }
    pub(crate) fn night_vision(&self) -> f32 {
        self.night_vision
    }
}

/// The ClientPrint of one line for the chat of `ent`.
fn talk(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, text: &str, params: &[&str]) {
    let body = hud::text_msg_body(HUD_PRINTTALK, text, params);
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

/// `fullupdate`.
pub(crate) fn full_update(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let now = eng.time();
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    if now >= player.command_times.full_update {
        player.command_times.full_update = now + 0.6;
        force_client_dll_update(state, actors, eng, ent);
    }
}

/// `timeleft`. The map ends at `time_limit`.
pub(crate) fn time_left(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    time_limit: f32,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if now <= player.time_check_allowed as f32 {
        return;
    }
    player.time_check_allowed = (f64::from(now) + 1.0) as i32;
    if eng.cvar_get_float(CvarRef::Name("mp_timelimit")) == 0.0 {
        talk(eng, ids, ent, "#Game_no_timelimit", &[]);
        return;
    }
    let left = since(time_limit, now) as i32;
    let left = left.max(0);
    let minutes = (left / 60).to_string();
    let seconds = format!("{:02}", left % 60);
    talk(eng, ids, ent, "#Game_timelimit", &[&minutes, &seconds]);
}

/// `ignoremsg`: off for the enemies, then for everyone, then on again.
pub(crate) fn ignore_messages(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
) {
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    let (next, text) = match player.ignores_chat {
        IgnoreChat::None => (IgnoreChat::Enemy, "#Ignore_Broadcast_Messages"),
        IgnoreChat::Enemy => (IgnoreChat::Team, "#Ignore_Broadcast_Team_Messages"),
        IgnoreChat::Team => (IgnoreChat::None, "#Accept_All_Messages"),
    };
    player.ignores_chat = next;
    hud::client_print(eng, ids, ent, HUD_PRINTCENTER, text);
}

/// `nightvision`: the goggles of `ent` go on or off, for it and for those who watch through its
/// eyes.
pub(crate) fn night_vision(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if now < player.command_times.night_vision {
        return;
    }
    player.command_times.night_vision = now + 0.3;
    if !player.has_nightvision {
        return;
    }
    let on = !player.night_vision_on;
    let sound = if on {
        "items/nvg_on.wav"
    } else {
        "items/nvg_off.wav"
    };
    let toggle = |eng: &mut dyn EngineApi, ent: u16, player: &mut Player| {
        let volume = eng.random_float(0.92, 1.0) as f32;
        eng.emit_sound(ent, CHAN_ITEM, sound, volume, ATTN_NORM, 0, PITCH_NORM);
        let kind = ids.get(Msg::NVGToggle);
        eng.message(MsgDest::One(ent), kind, &[u8::from(on)]);
        player.night_vision_on = on;
    };
    toggle(eng, ent, player);
    for (&observer, player) in players.iter_mut() {
        if !is_dormant(eng, observer) && is_observing_player(eng, observer, ent) {
            toggle(eng, observer, player);
        }
    }
}

/// `give weapon_NAME`: with sv_cheats the weapon and all the ammo for it.
pub(crate) fn give(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
) {
    if eng.cvar_get_float(CvarRef::Name("sv_cheats")) == 0.0 || !name.starts_with("weapon_") {
        return;
    }
    let Some((entity, id)) = giveable(name) else {
        return;
    };
    let (ids, players) = (actors.ids, &mut *actors.players);
    give_named_item_ex(
        state,
        eng,
        ids,
        actors.rules,
        players,
        ent,
        entity,
        actors.hooks,
    );
    if let (Some(player), Some(info)) = (players.get_mut(&ent), id.and_then(item_info)) {
        let (count, ammo) = (info.max_ammo1, info.ammo1);
        give_ammo(
            &state.registry,
            eng,
            ids,
            ent,
            player,
            count,
            ammo,
            -1,
            actors.hooks,
        );
    }
}

/// `outputLevel`: the kinds of debug text and their bits.
const DEBUG_LEVELS: [(&str, u32); 6] = [
    ("bot", 1 << 0),
    ("career", 1 << 1),
    ("tutor", 1 << 2),
    ("stats", 1 << 3),
    ("hostage", 1 << 4),
    ("all", u32::MAX),
];

fn is_developer(eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("developer")) > 0.0
}

/// A line in the server console when `developer` is on.
pub(crate) fn dev_print(eng: &mut dyn EngineApi, text: std::fmt::Arguments<'_>) {
    if is_developer(eng) {
        eng.server_print(&text.to_string());
    }
}

/// `mp_debug`: `+NAME` and `-NAME` turn a kind of debug text on and off, NAME shows it, and
/// nothing shows them all.
pub(crate) fn debug(eng: &mut dyn EngineApi, flags: &mut u32, arg: &str) {
    if !is_developer(eng) {
        return;
    }
    let word = |flags: u32, bits: u32| if flags & bits != 0 { "on" } else { "off" };
    if arg.is_empty() {
        let mut text = String::from("mp_debug:\n");
        for (name, bits) in DEBUG_LEVELS {
            text += &format!("  {name}: {}\n", word(*flags, bits));
        }
        eng.server_print(&text);
        return;
    }
    let set = match arg.raw()[0] {
        b'+' => Some(true),
        b'-' => Some(false),
        _ => None,
    };
    let name = if set.is_some() { &arg[1..] } else { arg };
    let level = DEBUG_LEVELS.iter().find(|(known, _)| *known == name);
    let text = match (level, set) {
        (None, _) => format!("mp_debug: unknown variable '{name}'\n"),
        (Some(&(_, bits)), None) => format!("mp_debug: {name} is {}\n", word(*flags, bits)),
        (Some(&(_, bits)), Some(on)) => {
            *flags = if on { *flags | bits } else { *flags & !bits };
            let word = if on { "on" } else { "off" };
            format!("mp_debug: {name} is now {word}\n")
        }
    };
    eng.server_print(&text);
}
