//! The game rules of CHalfLifeMultiplay that the player code calls: the team select
//! of PlayerThink, the round state the HUD shows, and the scoreboard InitHUD sends a
//! joining player.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};

use crate::consts::FL_SPECTATOR;
use crate::decal::coord;
use crate::entity::GameState;
use crate::multiplay::{is_dormant, Rules};
use crate::player::hud::{
    self, show_vgui_menu, MENU_KEY_1, MENU_KEY_2, MENU_KEY_5, MENU_KEY_6, VGUI_MENU_TEAM,
};
use crate::player::join::{SLOT_CT, SLOT_RANDOM, SLOT_SPECT, SLOT_TERRORIST};
use crate::player::{is_dead, observer, Ids, Joining, Menu, Msg, Player};
use crate::weapons::base::{item_flags, shield_drawn, ITEM_FLAG_NOFIREUNDERWATER};
use crate::weapons::c4::{BOMB_FLAG_DROPPED, BOMB_FLAG_PLANTED};

/// `SCORE_STATUS_DEAD`.
const SCORE_STATUS_DEAD: u8 = 1 << 0;
/// `SCORE_STATUS_BOMB`.
const SCORE_STATUS_BOMB: u8 = 1 << 1;
/// `SCORE_STATUS_VIP`.
const SCORE_STATUS_VIP: u8 = 1 << 2;
/// `SCORE_STATUS_DEFKIT`.
const SCORE_STATUS_DEFKIT: u8 = 1 << 3;
/// `FADETOBLACK_STAY`.
pub(crate) const FADETOBLACK_STAY: f32 = 1.0;

pub(crate) fn is_free_for_all(eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0
}

/// Whether the player `receiver` sees the money or the health of `subject` on the scoreboard.
/// `mode` is mp_scoreboard_showmoney or mp_scoreboard_showhealth, the others are team indices.
/// Mode 0 hides the field, also of a player who has no team yet.
pub(crate) fn should_show(eng: &dyn EngineApi, mode: i32, subject: u8, receiver: u8) -> bool {
    if mode == 0 {
        return false;
    }
    if i32::from(subject) == mode {
        return true;
    }
    let is_teammate = || receiver == subject && !is_free_for_all(eng);
    match mode {
        3 => is_teammate(),
        4 => true,
        5 => receiver == 3 || is_teammate(),
        _ => false,
    }
}

/// The state of `ent` that player `dest`, of team `dest_team`, sees on its scoreboard: the dead
/// bit, the bomb bit, the VIP bit and the defuser bit. mp_scoreboard_showdefkit 0 hides the
/// defuser. An enemy that may not watch everyone sees neither the bomb nor the defuser.
pub(crate) fn score_state(
    eng: &mut dyn EngineApi,
    (ent, player): (u16, &Player),
    (dest, dest_team): (u16, u8),
    hooks: &gs_hooks::CombatHooks,
) -> u8 {
    let mut state = 0;
    if is_dead(eng, ent) {
        state |= SCORE_STATUS_DEAD;
    }
    if player.has_c4 {
        state |= SCORE_STATUS_BOMB;
    }
    if player.is_vip {
        state |= SCORE_STATUS_VIP;
    }
    if player.has_defuser && eng.cvar_get_float(CvarRef::Name("mp_scoreboard_showdefkit")) != 0.0 {
        state |= SCORE_STATUS_DEFKIT;
    }
    // PlayerRelationship takes who has not spawned yet for nobody's teammate (IsPlayer).
    let carried = SCORE_STATUS_BOMB | SCORE_STATUS_DEFKIT;
    if state & carried != 0
        && observer::get_force_camera(eng, dest, hooks) != observer::CAMERA_MODE_SPEC_ANYONE
        && dest != ent
        && (is_free_for_all(eng)
            || eng.ent(dest).is_some_and(|v| v.flags & FL_SPECTATOR != 0)
            || dest_team != player.team_index())
    {
        state &= !carried;
    }
    state
}

/// With no destination: the score state of `ent` goes to every player in the map. A dormant one,
/// which is leaving, gets none. One destination is `hud::score_attrib` with `score_state`.
pub(crate) fn broadcast_score(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(subject) = players.get(&ent) else {
        return;
    };
    for (&dest, receiver) in players {
        if !is_dormant(eng, dest) {
            let state = score_state(eng, (ent, subject), (dest, receiver.team_index()), hooks);
            hud::score_attrib(eng, ids, MsgDest::One(dest), ent, state);
        }
    }
}

/// `MAX_MOTD_CHUNK`: the most MOTD bytes in one message.
const MAX_MOTD_CHUNK: usize = 60;
/// `MAX_MOTD_LENGTH`: the MOTD bytes sent before the cut.
const MAX_MOTD_LENGTH: usize = 1536;

/// It sends the ServerName, then the `motdfile` in chunks. A missing file sends no MOTD
/// message. Each MOTD message is the flag byte (1 on the last chunk, else 0) and the chunk
/// as a string.
pub(crate) fn send_motd(eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    let to = MsgDest::One(ent);
    // LOAD_FILE_FOR_ME, read before the ServerName.
    let file = {
        let name = eng.cvar_get_string(CvarRef::Name("motdfile"));
        eng.load_file(name)
    };

    send_server_name(eng, ids, to);

    // The message of the day, chunk by chunk.
    for (last, chunk) in file.as_deref().map(motd_chunks).unwrap_or_default() {
        let mut body = vec![u8::from(last)];
        body.extend_from_slice(chunk);
        body.push(0);
        eng.message(to, ids.get(Msg::MOTD), &body);
    }
}

/// The ServerName message: the `hostname`.
pub(crate) fn send_server_name(eng: &mut dyn EngineApi, ids: &Ids, to: MsgDest) {
    let mut name = eng
        .cvar_get_string(CvarRef::Name("hostname"))
        .raw()
        .to_vec();
    name.push(0);
    eng.message(to, ids.get(Msg::ServerName), &name);
}

/// The chunks of the MOTD `file`, as (last, chunk) pairs, in the order the original's loop sends
/// them. A chunk is at most MAX_MOTD_CHUNK bytes and ends at a NUL. The loop stops once
/// `char_count` reaches MAX_MOTD_LENGTH, after the chunk that reaches it, so a long file is cut at
/// the first chunk boundary past the limit.
fn motd_chunks(file: &[u8]) -> Vec<(bool, &[u8])> {
    let mut out = Vec::new();
    // pFileList, the start of the next chunk, and char_count, the bytes copied so far.
    let mut at = 0;
    let mut char_count = 0;
    while at < file.len() && file[at] != 0 && char_count < MAX_MOTD_LENGTH {
        let end = (at + MAX_MOTD_CHUNK).min(file.len());
        let len = file[at..end]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(end - at);
        let chunk = &file[at..at + len];
        char_count += len;
        // Past the cut the original loop writes a NUL at pFileList, so this is the last chunk.
        let last = if char_count < MAX_MOTD_LENGTH {
            at = char_count;
            at >= file.len() || file[at] == 0
        } else {
            true
        };
        out.push((last, chunk));
    }
    out
}

/// It sends to the joining player `ent`, and the intermission message when the game is over.
pub(crate) fn init_hud(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &BTreeMap<u16, Player>,
    rules: &Rules,
    state: &GameState,
    hooks: &gs_hooks::CombatHooks,
) {
    // CHalfLifeTraining::InitHUD is empty.
    if !rules.is_multiplayer() {
        return;
    }
    let Some(me) = players.get(&ent) else {
        return;
    };
    let me_team = me.team_index();
    let to = MsgDest::One(ent);
    // The "entered the game" log line, 3407, with an empty team.
    let who = crate::log_name_id(eng, ent, &me.netname);
    crate::util_log_printf(eng, format!("\"{who}<>\" entered the game\n"));

    // UpdateGameMode: GameMode with the byte 1.
    eng.message(to, ids.get(Msg::GameMode), &[1]);
    // ViewMode, with no body, when sv_cheats is 0.
    if eng.cvar_get_float(CvarRef::Name("sv_cheats")) == 0.0 {
        eng.message(to, ids.get(Msg::ViewMode), &[]);
    }
    // The joining player's own ScoreInfo, which turns the scoreboard on.
    hud::score_info(eng, ids, to, ent, 0, 0, me_team as u16);
    // ShadowIdx, a long: g_iShadowSprite, the shadow model's index.
    let shadow = i32::from(state.shadow_model);
    eng.message(to, ids.get(Msg::ShadowIdx), &shadow.to_le_bytes());

    send_motd(eng, ids, ent);

    // The ScoreInfo of every player, the joining one included.
    for (&i, plr) in players {
        let (frags, deaths) = hud::frags_and_deaths(eng, players, i);
        hud::score_info(eng, ids, to, i, frags, deaths, plr.team_index() as u16);
    }

    // TeamScore, TERRORIST then CT.
    hud::team_score(eng, ids, to, "TERRORIST", rules.t_wins);
    hud::team_score(eng, ids, to, "CT", rules.ct_wins);

    // AllowSpec, 3468: the allow_spectators value as a byte.
    let spectators = eng.cvar_get_float(CvarRef::Name("allow_spectators")) as i32;
    eng.message(to, ids.get(Msg::AllowSpec), &[spectators as u8]);

    // ForceCam: mp_forcecamera, mp_forcechasecam, and fadetoblack == STAY.
    let force = eng.cvar_get_float(CvarRef::Name("mp_forcecamera")) != 0.0;
    let chase = eng.cvar_get_float(CvarRef::Name("mp_forcechasecam")) != 0.0;
    let fade = eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) == FADETOBLACK_STAY;
    eng.message(
        to,
        ids.get(Msg::ForceCam),
        &[u8::from(force), u8::from(chase), u8::from(fade)],
    );
    // SVC_INTERMISSION to a player who joins during the intermission.
    if rules.is_game_over() {
        eng.message(MsgDest::One(ent), crate::consts::SVC_INTERMISSION, &[]);
    }

    let show_money = eng.cvar_get_float(CvarRef::Name("mp_scoreboard_showmoney")) as i32;
    let show_health = eng.cvar_get_float(CvarRef::Name("mp_scoreboard_showhealth")) as i32;
    for (&i, plr) in players {
        // TeamInfo, then the player's ScoreAttrib (3488, 3496 with SetScoreAttrib).
        hud::team_info(eng, ids, to, i, plr.team_index());
        let score = score_state(eng, (i, plr), (ent, me_team), hooks);
        hud::score_attrib(eng, ids, to, i, score);
        // A dormant player has its health and money shown too.
        if i != ent {
            // Radar for a living player. The team check is BUILD_LATEST_FIXES, undefined.
            if !is_dead(eng, i) {
                let origin = eng.ent(i).map_or([0.0; 3], |v| v.origin);
                let mut body = vec![i as u8];
                for c in origin {
                    body.extend_from_slice(&coord(c));
                }
                eng.message(to, ids.get(Msg::Radar), &body);
            }
        }
        // The value, or -1 to hide it.
        let health = if should_show(&*eng, show_health, plr.team_index(), me_team) {
            plr.hud.client_health
        } else {
            -1
        };
        eng.message(to, ids.get(Msg::HealthInfo), &entity_long(i, health));
        let account = if should_show(&*eng, show_money, plr.team_index(), me_team) {
            plr.account
        } else {
            -1
        };
        eng.message(to, ids.get(Msg::Account), &entity_long(i, account));
    }
    // A dropped bomb, at the weapon_c4's place.
    if rules.bomb_dropped {
        if let Some(bomb) = eng.find_entity_by_string(None, EntField::ClassName, "weapon_c4") {
            let origin = eng.ent(bomb).map_or([0.0; 3], |v| v.origin);
            bomb_drop(eng, ids, to, origin, BOMB_FLAG_DROPPED);
        }
        return;
    }
    // A planted one, which also hides the round timer of the client.
    if let Some(bomb) = crate::bomb::planted_bomb(state) {
        let origin = eng.ent(bomb).map_or([0.0; 3], |v| v.origin);
        bomb_drop(eng, ids, to, origin, BOMB_FLAG_PLANTED);
        if rules.round_time() > 0 || rules.remaining(eng.time()) >= 1.0 {
            eng.message(to, ids.get(Msg::ShowTimer), &[]);
        } else {
            hide_timer(eng, ids, to);
        }
    }
}

/// The BombDrop message: a place, then BOMB_FLAG_DROPPED or BOMB_FLAG_PLANTED.
pub(crate) fn bomb_drop(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    to: MsgDest,
    origin: [f32; 3],
    flag: u8,
) {
    let mut body = [0; 7];
    for (bytes, axis) in body.as_chunks_mut::<2>().0.iter_mut().zip(origin) {
        *bytes = coord(axis);
    }
    body[6] = flag;
    eng.message(to, ids.get(Msg::BombDrop), &body);
}

/// The client hides its round timer when a bomb is planted, and forgets the place of the bomb
/// when it is picked up.
pub(crate) fn hide_timer(eng: &mut dyn EngineApi, ids: &Ids, to: MsgDest) {
    bomb_drop(eng, ids, to, [0.0; 3], BOMB_FLAG_PLANTED);
    eng.message(to, ids.get(Msg::BombPickup), &[]);
}

/// A message body of an entity index as a byte, then a long value.
pub(crate) fn entity_long(ent: u16, value: i32) -> [u8; 5] {
    let v = value.to_le_bytes();
    [ent as u8, v[0], v[1], v[2], v[3]]
}

/// The intermission buttons are `Rules::player_think_game_over`, which the caller runs first.
/// m_bCanShoot comes back on after the freeze period. It goes off while the player holds a raised
/// shield, or a gun that does not fire underwater while its eyes are under water.
///
/// A new player gets the team menu, or with humans_join_team its team. "any" and "SPEC" need
/// mp_auto_join_team as well. The slot that is returned is the one `join::auto_join` picks.
pub(crate) fn player_think(
    hooks: &gs_hooks::CombatHooks,
    player: &mut Player,
    game: &GameState,
    freeze_period: bool,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
) -> Option<i32> {
    if !player.can_shoot && !freeze_period {
        player.can_shoot = true;
    }
    if let Some(item) = player
        .active
        .filter(|&item| crate::questions::is_weapon(hooks, eng, item))
    {
        let dry_gun = game
            .weapons
            .get(item)
            .is_some_and(|w| item_flags(&game.registry, w.id) & ITEM_FLAG_NOFIREUNDERWATER != 0);
        if shield_drawn(game, item) || (dry_gun && eng.ent(ent).is_some_and(|v| v.waterlevel == 3))
        {
            player.can_shoot = false;
        }
    }
    if player.menu == Menu::ChooseTeam || player.joining != Joining::ShowTeamSelect {
        return None;
    }
    let choice = eng.cvar_get_string(CvarRef::Name("humans_join_team"));
    let pick = if choice.eq_ignore_ascii_case("T") {
        Some(SLOT_TERRORIST)
    } else if choice.eq_ignore_ascii_case("CT") {
        Some(SLOT_CT)
    } else if choice.eq_ignore_ascii_case("any") && auto_join_team(eng) {
        Some(SLOT_RANDOM)
    } else if choice.eq_ignore_ascii_case("SPEC") && auto_join_team(eng) {
        Some(SLOT_SPECT)
    } else {
        None
    };
    if pick.is_none() {
        team_menu(hooks, eng, ids, ent, player.vgui_menus);
    }
    player.menu = Menu::ChooseTeam;
    player.joining = Joining::PickingTeam;
    let human = pick.is_some()
        && !crate::questions::asked_bot(hooks, eng, ent, player)
        && eng
            .ent(ent)
            .is_some_and(|v| v.flags & crate::player::FL_FAKECLIENT == 0);
    pick.filter(|_| human)
}

/// `mp_auto_join_team`: a new player joins with no menu.
pub(crate) fn auto_join_team(eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("mp_auto_join_team")) != 0.0
}

/// The team menu of a new player, with the spectators when they are allowed.
pub(crate) fn team_menu(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    vgui: bool,
) {
    let keys = MENU_KEY_1 | MENU_KEY_2 | MENU_KEY_5;
    let (keys, text) = if eng.cvar_get_float(CvarRef::Name("allow_spectators")) == 0.0 {
        (keys, "#Team_Select")
    } else {
        (keys | MENU_KEY_6, "#Team_Select_Spect")
    };
    show_vgui_menu(hooks, eng, ids, ent, vgui, VGUI_MENU_TEAM, keys, text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::usermsg::link;
    use crate::player::Player;

    /// The MOTD messages `send_motd` sends to client 1 on a Double with `file` as motd.txt:
    /// the (flag, chunk length) of each, after the ServerName.
    fn motd_messages(file: Option<Vec<u8>>) -> Vec<(u8, usize)> {
        let mut eng = Double::new(8);
        eng.cvar_register("hostname", "Test Server", 0);
        eng.cvar_register("motdfile", "motd.txt", 0);
        if let Some(file) = file {
            eng.files.insert("motd.txt".into(), file);
        }
        let ids = link(&mut eng);
        send_motd(&mut eng, &ids, 1);
        let motd = ids.get(Msg::MOTD);
        eng.sent
            .iter()
            .filter(|(_, kind, _)| *kind == motd)
            .map(|(_, _, body)| (body[0], body.len() - 2))
            .collect()
    }

    #[test]
    fn a_130_byte_motd_sends_three_chunks_flagged_on_the_last() {
        assert_eq!(
            motd_messages(Some(vec![b'm'; 130])),
            vec![(0, 60), (0, 60), (1, 10)]
        );
    }

    #[test]
    fn no_motd_file_sends_no_motd_message() {
        assert_eq!(motd_messages(None), vec![]);
    }

    #[test]
    fn a_2000_byte_motd_is_cut_after_the_chunk_that_passes_1536() {
        // 25 chunks reach 1500 bytes, below the cut; the 26th reaches 1560 and is the last.
        let sent = motd_messages(Some(vec![b'm'; 2000]));
        assert_eq!(sent.len(), 26);
        assert_eq!(sent.iter().map(|(_, n)| n).sum::<usize>(), 1560);
        assert_eq!(sent.last(), Some(&(1, 60)));
        assert!(sent[..25].iter().all(|&(flag, n)| flag == 0 && n == 60));
    }

    #[test]
    fn a_nul_ends_the_motd_early() {
        let mut file = vec![b'a'; 70];
        file[10] = 0;
        assert_eq!(motd_chunks(&file), vec![(true, &file[..10])]);
    }

    #[test]
    fn a_vip_score_attrib_has_the_vip_bit() {
        let mut eng = Double::new(8);
        let player = Player {
            is_vip: true,
            ..Player::default()
        };
        assert_eq!(
            score_state(&mut eng, (1, &player), (2, 0), &Default::default()),
            SCORE_STATUS_VIP
        );
    }

    /// SetScoreAttrib.
    #[test]
    fn an_enemy_sees_who_carries_the_bomb_only_with_mp_forcecamera_0() {
        let mut eng = Double::new(8);
        eng.cvar_register("mp_forcecamera", "1", 0);
        let player = Player {
            team: Some(crate::player::Team::Terrorist),
            has_c4: true,
            ..Player::default()
        };
        let seen = |eng: &mut Double, dest, team| {
            score_state(eng, (1, &player), (dest, team), &Default::default())
        };
        assert_eq!(seen(&mut eng, 1, 1), SCORE_STATUS_BOMB);
        assert_eq!(seen(&mut eng, 2, 1), SCORE_STATUS_BOMB);
        assert_eq!(seen(&mut eng, 2, 2), 0);
        eng.cvar_set_string(CvarRef::Name("mp_forcecamera"), "0");
        assert_eq!(seen(&mut eng, 2, 2), SCORE_STATUS_BOMB);
    }
}
