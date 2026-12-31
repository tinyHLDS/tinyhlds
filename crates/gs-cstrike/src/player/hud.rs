//! The HUD user messages the player code sends.

use gs_hooks::CombatHooks;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::{Ids, Menu, Msg, Player};

/// `HUD_PRINTNOTIFY`.
pub(crate) const HUD_PRINTNOTIFY: u8 = 1;
/// `HUD_PRINTCENTER`.
pub(crate) const HUD_PRINTTALK: u8 = 3;
pub(crate) const HUD_PRINTCENTER: u8 = 4;
/// `HUD_PRINTCONSOLE`, the console destination of UTIL_ClientPrintAll.
pub(crate) const HUD_PRINTCONSOLE: u8 = 2;
/// `HUD_PRINTRADIO`, the radio line of Radio.
pub(crate) const HUD_PRINTRADIO: u8 = 5;
/// `STATUSICON_HIDE`.
pub(crate) const STATUSICON_HIDE: u8 = 0;
/// `STATUSICON_SHOW`.
pub(crate) const STATUSICON_SHOW: u8 = 1;
/// `STATUSICON_FLASH`.
pub(crate) const STATUSICON_FLASH: u8 = 2;
/// `VGUI_Menu_Team`, and the class menus of the two teams.
pub(crate) const VGUI_MENU_TEAM: i32 = 2;
pub(crate) const VGUI_MENU_CLASS_T: i32 = 26;
pub(crate) const VGUI_MENU_CLASS_CT: i32 = 27;
/// `VGUI_Menu_Buy_Item`. Menus past it always go as VGUIMenu messages.
const VGUI_MENU_BUY_ITEM: i32 = 34;
/// `MENU_KEY_0` to `MENU_KEY_6`.
pub(crate) const MENU_KEY_1: i32 = 1 << 0;
pub(crate) const MENU_KEY_2: i32 = 1 << 1;
pub(crate) const MENU_KEY_3: i32 = 1 << 2;
pub(crate) const MENU_KEY_4: i32 = 1 << 3;
pub(crate) const MENU_KEY_5: i32 = 1 << 4;
pub(crate) const MENU_KEY_6: i32 = 1 << 5;
pub(crate) const MENU_KEY_0: i32 = 1 << 9;

/// The ScreenFade body of UTIL_ScreenFade(player, black, 3, 3, 255, FFADE_OUT | FFADE_STAYOUT):
/// duration and hold 3 as FixedUnsigned16 (4096ths), flags 0x0001 | 0x0004, color 0, alpha 255.
pub(crate) const FADE_TO_BLACK: [u8; 10] = [0x00, 0x30, 0x00, 0x30, 5, 0, 0, 0, 0, 255];

/// The TextMsg body: the destination byte, then the message and its parameters, each a
/// null-terminated string. UTIL_ClientPrintAll and ClientPrint write only the non-null
/// parameters, so a message with no parameters is just the two strings it has.
pub(crate) fn text_msg_body(dest: u8, msg: &str, params: &[&str]) -> Vec<u8> {
    let mut body = vec![dest];
    for s in std::iter::once(msg).chain(params.iter().copied()) {
        body.extend_from_slice(&s.raw());
        body.push(0);
    }
    body
}

/// The team name `GetTeamName` gives a team index: 0 is the unassigned team a joining player is on
/// until it picks one.
pub(crate) fn team_name(team: u8) -> &'static str {
    match team {
        0 => "UNASSIGNED",
        1 => "TERRORIST",
        2 => "CT",
        _ => "SPECTATOR",
    }
}

/// Its TeamInfo send: the player's entity index and its team name. Spawn sends it to everyone;
/// InitHUD sends each player's to the joining one.
pub(crate) fn team_info(eng: &mut dyn EngineApi, ids: &Ids, dest: MsgDest, ent: u16, team: u8) {
    let mut body = vec![ent as u8];
    body.extend_from_slice(&team_name(team).raw());
    body.push(0);
    eng.message(dest, ids.get(Msg::TeamInfo), &body);
}

/// `GetTeam` and the wins of a team, sent as TeamScore: the name, then the wins as a short.
pub(crate) fn team_score(eng: &mut dyn EngineApi, ids: &Ids, dest: MsgDest, name: &str, wins: i32) {
    let mut body = name.raw().to_vec();
    body.push(0);
    body.extend_from_slice(&(wins as i16).to_le_bytes());
    eng.message(dest, ids.get(Msg::TeamScore), &body);
}

/// `ScoreAttrib`: the subject's entity index and its score state byte (`SCORE_STATUS_*`), sent to
/// `dest`.
pub(crate) fn score_attrib(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    dest: MsgDest,
    subject: u16,
    state: u8,
) {
    eng.message(dest, ids.get(Msg::ScoreAttrib), &[subject as u8, state]);
}

/// Its ScoreInfo send: the entity index, frags, deaths, a zero short, and the team index, all
/// shorts but the first byte.
pub(crate) fn score_info(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    dest: MsgDest,
    ent: u16,
    frags: i32,
    deaths: i32,
    team: u16,
) {
    let mut body = vec![ent as u8];
    body.extend_from_slice(&(frags as i16).to_le_bytes());
    body.extend_from_slice(&(deaths as i16).to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());
    body.extend_from_slice(&team.to_le_bytes());
    eng.message(dest, ids.get(Msg::ScoreInfo), &body);
}

/// The frags and deaths ScoreInfo carries for `ent`: the edict's frags and the player's deaths
/// (0 for an edict with no player row).
pub(crate) fn frags_and_deaths(
    eng: &dyn EngineApi,
    players: &BTreeMap<u16, Player>,
    ent: u16,
) -> (i32, i32) {
    let frags = eng.ent(ent).map_or(0, |v| v.frags as i32);
    (frags, players.get(&ent).map_or(0, |p| p.deaths))
}

/// The `#Game_connected` line every client sees when a player joins. A `%` of the name is a space
/// there.
pub(crate) fn connected_text(eng: &mut dyn EngineApi, ids: &Ids, name: &str) {
    let name = match name {
        "" => "<unconnected>".to_string(),
        name => name.replace('%', " "),
    };
    let body = text_msg_body(HUD_PRINTNOTIFY, "#Game_connected", &[&name]);
    eng.message(MsgDest::All, ids.get(Msg::TextMsg), &body);
}

/// A TextMsg to `ent` with the destination `dest` (HUD_PRINTCENTER
/// for the center text of the team menus). The messages with
/// parameters send a [`text_msg_body`] themselves.
pub(crate) fn client_print(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, dest: u8, msg: &str) {
    let body = text_msg_body(dest, msg, &[]);
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

/// A TextMsg to every client with the destination `dest`.
pub(crate) fn text_msg_all(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    dest: u8,
    msg: &str,
    params: &[&str],
) {
    let body = text_msg_body(dest, msg, params);
    eng.message(MsgDest::All, ids.get(Msg::TextMsg), &body);
}

/// The old text menu: the valid slots as a short, the display time as a char, the
/// need-more flag as a byte, then the menu text.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_menu(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    bits: i32,
    time: i32,
    need_more: u8,
    text: &str,
) {
    hooks.show_menu.dispatch(
        &mut (),
        eng,
        ent,
        bits,
        time,
        need_more,
        text,
        |_, eng, ent, bits, time, need_more, text| {
            show_menu_bytes(eng, ids, ent, bits, time, need_more, &text.raw())
        },
    );
}

/// ShowMenu with a raw byte string, for map text that need not be UTF-8.
fn show_menu_bytes(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    bits: i32,
    time: i32,
    need_more: u8,
    text: &[u8],
) {
    let mut body = Vec::with_capacity(5 + text.len());
    body.extend_from_slice(&(bits as i16).to_le_bytes());
    body.push(time as i8 as u8);
    body.push(need_more);
    body.extend_from_slice(text);
    body.push(0);
    eng.message(MsgDest::One(ent), ids.get(Msg::ShowMenu), &body);
}

/// The player has no menu now, and the empty ShowMenu closes the old one.
pub(crate) fn reset_menu(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, player: &mut Player) {
    player.menu = Menu::Off;
    show_menu_bytes(eng, ids, ent, 0, 0, 0, b"");
}

pub(crate) fn menu_print(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, text: &[u8]) {
    // MAX_BUFFER_MENU_BRIEFING. The portions are cut at bytes, as the original cuts them.
    const CHUNK: usize = 50;
    let mut rest = text;
    while rest.len() >= CHUNK {
        show_menu_bytes(eng, ids, ent, 0xffff, -1, 1, &rest[..CHUNK]);
        rest = &rest[CHUNK..];
    }
    show_menu_bytes(eng, ids, ent, 0xffff, -1, 0, rest);
}

/// show_vgui_menu: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_vgui_menu(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    vgui_menus: bool,
    menu: i32,
    bits: i32,
    old_menu: &str,
) {
    hooks.show_vgui_menu.dispatch(
        &mut (),
        eng,
        ent,
        menu,
        bits,
        old_menu,
        |_, eng, ent, menu, bits, old_menu| {
            show_vgui_menu_port(hooks, eng, ids, ent, vgui_menus, menu, bits, old_menu)
        },
    );
}

/// A client with VGUI menus (`_vgui_menus`, SetPrefsFromUserinfo) gets the VGUIMenu message: the
/// menu, the valid slots, time -1, then " ". Any other client gets the old ShowMenu with the same
/// slots and text, unless the menu is past the VGUI range. Its two skips are left out.
#[allow(clippy::too_many_arguments)]
fn show_vgui_menu_port(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    vgui_menus: bool,
    menu: i32,
    bits: i32,
    old_menu: &str,
) {
    if vgui_menus || menu > VGUI_MENU_BUY_ITEM {
        let mut body = vec![menu as u8];
        body.extend_from_slice(&(bits as i16).to_le_bytes());
        body.push(-1i8 as u8);
        body.push(0);
        body.extend_from_slice(b" \0");
        eng.message(MsgDest::One(ent), ids.get(Msg::VGUIMenu), &body);
    } else {
        show_menu(hooks, eng, ids, ent, bits, -1, 0, old_menu);
    }
}

/// The StatusIcon show of `name` with the colour `rgb`, to one client (BuyZoneIcon_Set; the icon
/// body is STATUSICON_SHOW, the name, then RGB).
pub(crate) fn status_icon_show(
    eng: &mut dyn EngineApi,
    dest: MsgDest,
    ids: &Ids,
    name: &str,
    rgb: [u8; 3],
) {
    status_icon_lit(eng, dest, ids, STATUSICON_SHOW, name, rgb);
}

/// The StatusIcon of `name` with the colour `rgb`, steady (STATUSICON_SHOW) or blinking
/// (STATUSICON_FLASH).
pub(crate) fn status_icon_lit(
    eng: &mut dyn EngineApi,
    dest: MsgDest,
    ids: &Ids,
    status: u8,
    name: &str,
    rgb: [u8; 3],
) {
    let mut body = vec![status];
    body.extend_from_slice(&name.raw());
    body.push(0);
    body.extend_from_slice(&rgb);
    eng.message(dest, ids.get(Msg::StatusIcon), &body);
}

/// The StatusIcon hide of `name`, to one client.
pub(crate) fn status_icon_hide(eng: &mut dyn EngineApi, dest: MsgDest, ids: &Ids, name: &str) {
    let mut body = vec![STATUSICON_HIDE];
    body.extend_from_slice(&name.raw());
    body.push(0);
    eng.message(dest, ids.get(Msg::StatusIcon), &body);
}

/// the ItemStatus byte with the item bits
/// (night vision BIT(0), defuser BIT(1)); the caller passes them.
pub(crate) fn item_status(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, bits: u8) {
    eng.message(MsgDest::One(ent), ids.get(Msg::ItemStatus), &[bits]);
}
