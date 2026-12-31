//! The radio: what a player says to its team, the three menus and the aliases it says it with, and
//! `ignorerad`.

use gs_hooks::CombatHooks;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_nav::UNDEFINED_PLACE;

use super::{
    hud, is_dead, Ids, Menu, Msg, Player, FL_SPECTATOR, OBS_CHASE_FREE, OBS_CHASE_LOCKED,
    OBS_IN_EYE,
};
use crate::consts::{PITCH_NORM, SVC_TEMPENTITY, TE_PLAYERATTACHMENT};
use crate::decal::coord;
use crate::entity::GameState;
use crate::rules::is_free_for_all;
use crate::FL_DORMANT;

/// The height the icon is drawn at above the speaker, and its lifetime in tenths of a second.
const ICON_HEIGHT: f32 = 35.0;
const ICON_LIFE: i16 = 15;

/// The MENU_KEY bits of the keys 1 to 6 and 0, and of 1 to 9 and 0.
const KEYS_TO_6: i32 = 0x3f | hud::MENU_KEY_0;
const KEYS_TO_9: i32 = 0x1ff | hud::MENU_KEY_0;

/// A radio menu: the command that opens it, its text, and what its slots say from 1 on.
struct RadioMenu {
    menu: Menu,
    command: &'static str,
    text: &'static str,
    keys: i32,
    /// EVENT_START_RADIO_n, counted from EVENT_START_RADIO_1.
    event: i32,
    lines: &'static [Line],
}

/// What a slot says, and the command that says it without the menu.
struct Line {
    alias: &'static str,
    sentence: &'static str,
    verbose: &'static str,
}

const fn line(alias: &'static str, sentence: &'static str, verbose: &'static str) -> Line {
    Line {
        alias,
        sentence,
        verbose,
    }
}

/// What slot 1 of the third menu says half of the time.
const AFFIRMATIVE: Line = line("", "%!MRAD_AFFIRM", "#Affirmative");

static MENUS: [RadioMenu; 3] = [
    RadioMenu {
        menu: Menu::Radio1,
        command: "radio1",
        text: "#RadioA",
        keys: KEYS_TO_6,
        event: 0,
        lines: &[
            line("coverme", "%!MRAD_COVERME", "#Cover_me"),
            line("takepoint", "%!MRAD_TAKEPOINT", "#You_take_the_point"),
            line("holdpos", "%!MRAD_POSITION", "#Hold_this_position"),
            line("regroup", "%!MRAD_REGROUP", "#Regroup_team"),
            line("followme", "%!MRAD_FOLLOWME", "#Follow_me"),
            line("takingfire", "%!MRAD_HITASSIST", "#Taking_fire"),
        ],
    },
    RadioMenu {
        menu: Menu::Radio2,
        command: "radio2",
        text: "#RadioB",
        keys: KEYS_TO_6,
        event: 7,
        lines: &[
            line("go", "%!MRAD_GO", "#Go_go_go"),
            line("fallback", "%!MRAD_FALLBACK", "#Team_fall_back"),
            line("sticktog", "%!MRAD_STICKTOG", "#Stick_together_team"),
            line("getinpos", "%!MRAD_GETINPOS", "#Get_in_position_and_wait"),
            line("stormfront", "%!MRAD_STORMFRONT", "#Storm_the_front"),
            line("report", "%!MRAD_REPORTIN", "#Report_in_team"),
        ],
    },
    RadioMenu {
        menu: Menu::Radio3,
        command: "radio3",
        text: "#RadioC",
        keys: KEYS_TO_9,
        event: 14,
        lines: &[
            line("roger", "%!MRAD_ROGER", "#Roger_that"),
            line("enemyspot", "%!MRAD_ENEMYSPOT", "#Enemy_spotted"),
            line("needbackup", "%!MRAD_BACKUP", "#Need_backup"),
            line("sectorclear", "%!MRAD_CLEAR", "#Sector_clear"),
            line("inposition", "%!MRAD_INPOS", "#In_position"),
            line("reportingin", "%!MRAD_REPRTINGIN", "#Reporting_in"),
            line("getout", "%!MRAD_BLOW", "#Get_out_of_there"),
            line("negative", "%!MRAD_NEGATIVE", "#Negative"),
            line("enemydown", "%!MRAD_ENEMYDOWN", "#Enemy_down"),
        ],
    },
];

/// Runs `name` if it is `ignorerad`, which is also for the dead, or a radio menu of the living.
pub(crate) fn command(
    hooks: &gs_hooks::CombatHooks,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
) -> bool {
    let Some(player) = players.get_mut(&ent) else {
        return false;
    };
    if name == "ignorerad" {
        player.ignores_radio = !player.ignores_radio;
        let text = if player.ignores_radio {
            "#Ignore_Radio"
        } else {
            "#Accept_Radio"
        };
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, text);
        return true;
    }
    if is_dead(eng, ent) {
        return false;
    }
    if let Some(radio) = MENUS.iter().find(|radio| radio.command == name) {
        hud::show_menu(hooks, eng, ids, ent, radio.keys, -1, 0, radio.text);
        player.menu = radio.menu;
        return true;
    }
    // SmartRadio does nothing.
    name == "smartradio"
}

/// Says the line whose command `name` is. False if there is none.
pub(crate) fn alias_command(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
) -> bool {
    for radio in &MENUS {
        if let Some(i) = radio.lines.iter().position(|line| line.alias == name) {
            say(hooks, state, players, ids, eng, ent, radio, i as i32 + 1);
            return true;
        }
    }
    false
}

/// The `menuselect` of a player whose menu is `menu`. Returns false if that is no radio menu.
pub(crate) fn menu_select(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    (ent, menu): (u16, Menu),
    slot: i32,
) -> bool {
    let radio = MENUS.iter().find(|radio| radio.menu == menu);
    if let Some(radio) = radio {
        say(hooks, state, players, ids, eng, ent, radio, slot);
    }
    radio.is_some()
}

/// Says the line of a slot, and tells the bots. A slot without a line counts as a message too.
#[allow(clippy::too_many_arguments)]
fn say(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    ent: u16,
    radio: &RadioMenu,
    slot: i32,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if player.radio_time >= now || player.radio_messages <= 0 {
        return;
    }
    player.radio_messages -= 1;
    player.radio_time = now + eng.cvar_get_float(CvarRef::Name("mp_radio_timeout"));
    let index = usize::try_from(i64::from(slot) - 1).ok();
    if let Some(mut line) = index.and_then(|i| radio.lines.get(i)) {
        if line.alias == "roger" && eng.random_long(0, 1) != 0 {
            line = &AFFIRMATIVE;
        }
        let text = (line.sentence, Some(line.verbose));
        self::radio(hooks, state, players, ids, eng, ent, text, Voice::default());
    }
    let event = radio.event.saturating_add(slot);
    state.bots.on_radio(hooks, eng, players, ent, event);
}

/// How a sentence comes over the radio.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Voice {
    pub(crate) pitch: i32,
    /// The speaker gets an icon over its head.
    pub(crate) shows_icon: bool,
}

impl Default for Voice {
    fn default() -> Voice {
        Voice {
            pitch: PITCH_NORM,
            shows_icon: true,
        }
    }
}

/// player_radio: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn radio(
    hooks: &CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    sender: u16,
    (sentence, verbose): (&str, Option<&str>),
    voice: Voice,
) {
    hooks.player_radio.dispatch(
        &mut (),
        eng,
        sender,
        sentence,
        verbose,
        voice.pitch,
        voice.shows_icon,
        |_, eng, sender, sentence, verbose, pitch, shows_icon| {
            let voice = Voice { pitch, shows_icon };
            radio_port(
                hooks,
                state,
                players,
                ids,
                eng,
                sender,
                (sentence, verbose),
                voice,
            )
        },
    );
}

/// The player `sender` says a sentence to its team, with a line of text for `verbose`, and gets an
/// icon over its head. The dead of the team and who watches one of it hear it too.
#[allow(clippy::too_many_arguments)]
fn radio_port(
    hooks: &CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    sender: u16,
    (sentence, verbose): (&str, Option<&str>),
    voice: Voice,
) {
    let Some(from) = players.get(&sender) else {
        return;
    };
    let has_flag =
        |eng: &dyn EngineApi, ent, flag| eng.ent(ent).is_some_and(|v| v.flags & flag != 0);
    // Spectators don't say radio messages. Neither do dead guys, but dead bots do.
    let own = !has_flag(eng, sender, FL_SPECTATOR);
    if !crate::questions::is_player(hooks, eng, sender, own)
        || (is_dead(eng, sender) && !crate::questions::asked_bot(hooks, eng, sender, from))
    {
        return;
    }
    let text = verbose.map(|verbose| {
        let place = place_name(state, eng, sender).unwrap_or_default();
        let place = gs_proto::text::decode(place);
        let mut params = vec![from.netname.as_str()];
        let format = if place.is_empty() {
            "#Game_radio"
        } else if eng.cvar_get_float(CvarRef::Name("mp_chat_loc_fallback")) != 0.0 {
            "\x03%s1\x01 @ \x04%s2\x01 (RADIO): %s3"
        } else {
            "#Game_radio_location"
        };
        if !place.is_empty() {
            params.push(&place);
        }
        params.push(verbose);
        let index = sender.to_string();
        let strings: Vec<&str> = [format].into_iter().chain(params).collect();
        hud::text_msg_body(hud::HUD_PRINTRADIO, &index, &strings)
    });
    let mut audio = vec![sender as u8];
    audio.extend_from_slice(&sentence.raw());
    audio.push(0);
    audio.extend_from_slice(&(voice.pitch as i16).to_le_bytes());
    let show_icon =
        voice.shows_icon && eng.cvar_get_float(CvarRef::Name("mp_show_radioicon")) != 0.0;
    let mut icon = vec![TE_PLAYERATTACHMENT, sender as u8];
    icon.extend_from_slice(&coord(ICON_HEIGHT));
    icon.extend_from_slice(&state.radio_model.to_le_bytes());
    icon.extend_from_slice(&ICON_LIFE.to_le_bytes());

    let team = from.team_index();
    let is_alone = is_free_for_all(eng);
    let is_teammate = |ent: u16| {
        ent == sender || (!is_alone && players.get(&ent).is_some_and(|p| p.team_index() == team))
    };
    for (&dest, player) in players {
        if has_flag(eng, dest, FL_DORMANT) || player.ignores_radio {
            continue;
        }
        let own = !has_flag(eng, dest, FL_SPECTATOR);
        let hears = if !crate::questions::is_player(hooks, eng, dest, own) {
            let mode = eng.ent(dest).map_or(0, |v| v.iuser1);
            matches!(mode, OBS_CHASE_LOCKED | OBS_CHASE_FREE | OBS_IN_EYE)
                && player.observer_target.is_some_and(|target| {
                    !has_flag(eng, target, FL_DORMANT)
                        && !has_flag(eng, target, FL_SPECTATOR)
                        && is_teammate(target)
                })
        } else {
            is_teammate(dest)
        };
        if !hears {
            continue;
        }
        eng.message(MsgDest::One(dest), ids.get(Msg::SendAudio), &audio);
        if let Some(text) = &text {
            eng.message(MsgDest::One(dest), ids.get(Msg::TextMsg), text);
        }
        if show_icon {
            eng.message(MsgDest::One(dest), SVC_TEMPENTITY, &icon);
        }
    }
}

/// Whether the client `dest` hears that the bot `sender` speaks. The team does, also who ignores
/// the radio.
///
/// Of a spectator the original asks how the *speaker* watches, so almost none hears a bot. Where it
/// would crash, because the spectator has no target, nobody hears it.
pub(crate) fn is_heard_by(
    players: &BTreeMap<u16, Player>,
    eng: &dyn EngineApi,
    sender: u16,
    dest: u16,
) -> bool {
    let has_flag = |ent, flag| eng.ent(ent).is_some_and(|v| v.flags & flag != 0);
    let (Some(from), Some(to)) = (players.get(&sender), players.get(&dest)) else {
        return false;
    };
    if !has_flag(dest, FL_SPECTATOR) {
        return !has_flag(dest, FL_DORMANT) && to.team_index() == from.team_index();
    }
    let mode = eng.ent(sender).map_or(0, |v| v.iuser1);
    matches!(mode, OBS_CHASE_LOCKED | OBS_CHASE_FREE | OBS_IN_EYE)
        && from.observer_target.is_none()
        && to.observer_target.is_some_and(|target| {
            let watched = players.get(&target);
            !has_flag(target, FL_DORMANT)
                && watched.is_some_and(|p| p.team_index() == from.team_index())
        })
}

/// The name of the place where `ent` is, for its radio and team chat lines. None without
/// `mp_location_area_info` 2, or where the mesh knows no place.
pub(crate) fn place_name<'a>(
    state: &'a GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<&'a [u8]> {
    if eng.cvar_get_float(CvarRef::Name("mp_location_area_info")) < 2.0 {
        return None;
    }
    let bots = &state.bots;
    let origin = eng.ent(ent).map(|v| v.origin);
    let place = match origin {
        Some(origin) if bots.map.nav.is_valid() => bots.place_at(eng, origin),
        _ => UNDEFINED_PLACE,
    };
    bots.place_name(place)
}

#[cfg(test)]
mod tests;
