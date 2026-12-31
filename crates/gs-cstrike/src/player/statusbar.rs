//! The aim-target status bar: the name and health of the player a client is looking at, sent as
//! StatusText and StatusValue messages.

use crate::questions;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_bsp::x87::F80;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::hint::{
    self, DHF_ENEMY_SEEN, DHF_FRIEND_SEEN, DHF_HOSTAGE_SEEN_FAR, DHF_HOSTAGE_SEEN_NEAR,
    HINT_DURATION,
};
use super::{Ids, Msg, Player, Team, FL_SPECTATOR, OBS_NONE};
use crate::bots::Smokes;
use crate::hostage::Hostage;
use crate::pathtrack::along;
use crate::rules::is_free_for_all;

/// `MAX_SPEC_ID_RANGE`: the spectator's longer aim trace.
const MAX_SPEC_ID_RANGE: f32 = 8192.0;

/// `SBAR_END`: the StatusValue slots are 1 to SBAR_END - 1.
pub(crate) const SBAR_END: usize = 4;
/// `SBAR_ID_TARGETTYPE` and its siblings.
pub(crate) const SBAR_ID_TARGETTYPE: usize = 1;
pub(crate) const SBAR_ID_TARGETNAME: usize = 2;
pub(crate) const SBAR_ID_TARGETHEALTH: usize = 3;
/// `SBAR_TARGETTYPE_TEAMMATE` and `SBAR_TARGETTYPE_ENEMY`.
const SBAR_TARGETTYPE_TEAMMATE: i32 = 1;
const SBAR_TARGETTYPE_ENEMY: i32 = 2;
const SBAR_TARGETTYPE_HOSTAGE: i32 = 3;

/// `PLAYERID_MODE_TEAMONLY` and `PLAYERID_MODE_OFF`, as the `mp_playerid` cvar's values (0 is
/// everyone).
const PLAYERID_MODE_TEAMONLY: f32 = 1.0;
const PLAYERID_MODE_OFF: f32 = 2.0;

/// `PlayerIdShowHealth`, as the whole part of mp_playerid_showhealth: whose health is shown. Any
/// other value shows it for everyone.
const PLAYERID_HIDE: i32 = 0;
const PLAYERID_TEAMMATES: i32 = 1;
const PLAYERID_ALL: i32 = 2;

/// `PlayerIdField`, as the whole part of mp_playerid_field: what is shown next to the name.
const PLAYERID_FIELD_NONE: i32 = 0;
const PLAYERID_FIELD_TEAM: i32 = 1;
const PLAYERID_FIELD_HEALTH: i32 = 2;
const PLAYERID_FIELD_BOTH: i32 = 3;

/// The status string of no target. In the others the client fills in `%c1`, `%p2`, `%h` and
/// `%i3`.
const STATUS_BLANK: &str = " ";
const STATUS_HOSTAGE: &str = "1 %c1  %h: %i3%%";

fn player_id_string(show_health: i32, field: i32, same_team: bool) -> &'static str {
    if show_health == PLAYERID_HIDE {
        return match field {
            PLAYERID_FIELD_NONE => "1 %p2",
            _ => "1 %c1: %p2",
        };
    }
    if show_health == PLAYERID_TEAMMATES && !same_team {
        return match field {
            PLAYERID_FIELD_TEAM | PLAYERID_FIELD_BOTH => "1 %c1: %p2",
            _ => "1 %p2",
        };
    }
    match field {
        PLAYERID_FIELD_TEAM => "1 %c1: %p2\n2 : %i3%%",
        PLAYERID_FIELD_HEALTH => "1 %p2\n2  %h: %i3%%",
        PLAYERID_FIELD_BOTH => "1 %c1: %p2\n2  %h: %i3%%",
        _ => "1 %p2\n2  : %i3%%",
    }
}

/// `int((pev->health / pev->max_health) * 100)`, which stays on the x87 stack until the cut.
fn health_percent(eng: &dyn EngineApi, target: u16) -> i32 {
    let (health, max_health) = eng
        .ent(target)
        .map_or((0.0, 0.0), |v| (v.health, v.max_health));
    let percent = (F80::from(health) / F80::from(max_health) * 100.0_f32).to_i64();
    i32::try_from(percent).unwrap_or(i32::MIN)
}

/// The interval between two status bar updates (`m_flNextSBarUpdateTime`).
const SBAR_UPDATE_INTERVAL: f32 = 0.2;
/// How long a target's values are held after the aim leaves it.
const SBAR_HOLD_TIME: f32 = 2.0;

/// `others` are the other players, which the aim trace can hit; `player` is not among them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_status_bar(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    others: &BTreeMap<u16, Player>,
    hostages: &BTreeMap<u16, Hostage>,
    smokes: &Smokes,
) {
    let Some(me) = eng.ent(ent) else {
        return;
    };
    let (v_angle, punch, origin, view_ofs, my_flags, observer) = (
        me.v_angle,
        me.punchangle,
        me.origin,
        me.view_ofs,
        me.flags,
        me.iuser1,
    );
    let now = eng.time();

    // UTIL_MakeVectors(pev->v_angle + pev->punchangle), EyePosition, and the aim trace.
    let angles = [
        v_angle[0] + punch[0],
        v_angle[1] + punch[1],
        v_angle[2] + punch[2],
    ];
    let [forward, _, _] = crate::make_vectors(angles);
    // A player sees as far as the engine's sv_zmax.
    let range = if my_flags & FL_SPECTATOR != 0 {
        MAX_SPEC_ID_RANGE
    } else {
        eng.cvar_get_float(CvarRef::Name("sv_zmax"))
    };
    let src = [
        origin[0] + view_ofs[0],
        origin[1] + view_ofs[1],
        origin[2] + view_ofs[2],
    ];
    let src = crate::questions::eye_position(hooks, eng, ent, src);
    let end = along(src, forward.map(f64::from), f64::from(range));
    let tr = eng.trace_line(src, end, 0, Some(ent));

    // The values this frame would send. Index 0 is unused, as in the original.
    let mut new = [0i32; SBAR_END];
    let mut sbuf0 = player.sbar_string0;

    if tr.fraction != 1.0 {
        // An aimed-at entity that is not one of the other players (a wall, a door) is
        // left alone: the string and the values stay as they were.
        if let Some(target) = others.get(&tr.hit) {
            let target_flags = eng.ent(tr.hit).map_or(0, |v| v.flags);
            // The target's pev->flags, not the mode, decides whether it is a player
            // (PlayerRelationship, IsPlayer).
            let same_team = !is_free_for_all(eng)
                && target_flags & FL_SPECTATOR == 0
                && player.team_index() == target.team_index();
            // A blinded player sees no target, and no one sees a target through a smoke cloud.
            let at = eng.ent(tr.hit).map_or(origin, |v| v.origin);
            if now >= player.blind_until_time && !smokes.block(now, origin, at) {
                new[SBAR_ID_TARGETNAME] = i32::from(tr.hit);
                new[SBAR_ID_TARGETTYPE] = if same_team {
                    SBAR_TARGETTYPE_TEAMMATE
                } else {
                    SBAR_TARGETTYPE_ENEMY
                };
                let mode = eng.cvar_get_float(CvarRef::Name("mp_playerid"));
                let show_health =
                    eng.cvar_get_float(CvarRef::Name("mp_playerid_showhealth")) as i32;
                let field = eng.cvar_get_float(CvarRef::Name("mp_playerid_field")) as i32;
                if same_team || observer != OBS_NONE {
                    sbuf0 = if mode != PLAYERID_MODE_OFF || observer != OBS_NONE {
                        player_id_string(show_health, field, same_team)
                    } else {
                        STATUS_BLANK
                    };
                    if show_health != PLAYERID_HIDE {
                        new[SBAR_ID_TARGETHEALTH] = health_percent(eng, tr.hit);
                    }
                    if player.display_history & DHF_FRIEND_SEEN == 0 && my_flags & FL_SPECTATOR == 0
                    {
                        player.display_history |= DHF_FRIEND_SEEN;
                        hint::hint_message(hooks, eng, ent, player, "#Hint_spotted_a_friend");
                    }
                } else {
                    sbuf0 = if mode != PLAYERID_MODE_TEAMONLY && mode != PLAYERID_MODE_OFF {
                        player_id_string(show_health, field, same_team)
                    } else {
                        STATUS_BLANK
                    };
                    if show_health == PLAYERID_ALL {
                        new[SBAR_ID_TARGETHEALTH] = health_percent(eng, tr.hit);
                    }
                    if player.display_history & DHF_ENEMY_SEEN == 0 {
                        player.display_history |= DHF_ENEMY_SEEN;
                        hint::hint_message(hooks, eng, ent, player, "#Hint_spotted_an_enemy");
                    }
                }
                player.sbar_disappear_delay = now + SBAR_HOLD_TIME;
            }
        } else if hostages.contains_key(&tr.hit)
            && questions::classify(hooks, eng, tr.hit, questions::CLASS_HUMAN_PASSIVE)
                == questions::CLASS_HUMAN_PASSIVE
        {
            // The CLASS_HUMAN_PASSIVE branch. The blindness gate of:8305 belongs to the player
            // branch only, so a blinded client still sees a hostage.
            let mode = eng.cvar_get_float(CvarRef::Name("mp_playerid"));
            sbuf0 = if mode != PLAYERID_MODE_OFF || observer != OBS_NONE {
                STATUS_HOSTAGE
            } else {
                STATUS_BLANK
            };
            new[SBAR_ID_TARGETTYPE] = SBAR_TARGETTYPE_HOSTAGE;
            new[SBAR_ID_TARGETHEALTH] = health_percent(eng, tr.hit);
            if player.display_history & DHF_HOSTAGE_SEEN_FAR == 0 && tr.fraction > 0.1 {
                player.display_history |= DHF_HOSTAGE_SEEN_FAR;
                // Only a T or a CT gets a hint; anyone else just sets the bit.
                let hint = match player.team {
                    Some(Team::Terrorist) => Some("#Hint_prevent_hostage_rescue"),
                    Some(Team::CounterTerrorist) => Some("#Hint_rescue_the_hostages"),
                    _ => None,
                };
                if let Some(hint) = hint {
                    hint::hint_message_ex(
                        hooks,
                        eng,
                        ent,
                        player,
                        hint,
                        HINT_DURATION,
                        true,
                        false,
                    );
                }
            } else if player.team == Some(Team::CounterTerrorist)
                && player.display_history & DHF_HOSTAGE_SEEN_NEAR == 0
                && tr.fraction <= 0.1
            {
                player.display_history |= DHF_HOSTAGE_SEEN_NEAR | DHF_HOSTAGE_SEEN_FAR;
                hint::hint_message(
                    hooks,
                    eng,
                    ent,
                    player,
                    "#Hint_press_use_so_hostage_will_follow",
                );
            }
            player.sbar_disappear_delay = now + SBAR_HOLD_TIME;
        }
    } else if player.sbar_disappear_delay > now {
        // Hold the last target's values for a short time after the aim leaves it.
        new[SBAR_ID_TARGETTYPE] = player.sbar_state[SBAR_ID_TARGETTYPE];
        new[SBAR_ID_TARGETNAME] = player.sbar_state[SBAR_ID_TARGETNAME];
        new[SBAR_ID_TARGETHEALTH] = player.sbar_state[SBAR_ID_TARGETHEALTH];
    }

    // StatusText goes out only when the string changes, and then every value is resent.
    let mut force = false;
    if sbuf0 != player.sbar_string0 {
        let mut body = vec![0u8];
        body.extend_from_slice(&sbuf0.raw());
        body.push(0);
        eng.message(MsgDest::One(ent), ids.get(Msg::StatusText), &body);
        player.sbar_string0 = sbuf0;
        force = true;
    }
    for i in 1..SBAR_END {
        if new[i] != player.sbar_state[i] || force {
            let mut body = vec![i as u8];
            body.extend_from_slice(&(new[i] as i16).to_le_bytes());
            eng.message(MsgDest::One(ent), ids.get(Msg::StatusValue), &body);
            player.sbar_state[i] = new[i];
        }
    }
}

/// The UpdateStatusBar gate in UpdateClientData: the bar is refreshed when `m_flNextSBarUpdateTime`
/// has passed, then 0.2 seconds ahead.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_status_bar_timed(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    others: &BTreeMap<u16, Player>,
    hostages: &BTreeMap<u16, Hostage>,
    smokes: &Smokes,
    hooks: &gs_hooks::CombatHooks,
) {
    let now = eng.time();
    if player.next_sbar_update_time < now {
        hooks
            .update_status_bar
            .dispatch(&mut (), eng, ent, |_, eng, ent| {
                update_status_bar(hooks, eng, ids, ent, player, others, hostages, smokes);
            });
        player.next_sbar_update_time = now + SBAR_UPDATE_INTERVAL;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::{Double, TraceBlock};
    use crate::player::{Team, FL_CLIENT, OBS_IN_EYE};

    const STATUS_TEAMMATE: &str = "1 %c1: %p2\n2  %h: %i3%%";
    const STATUS_ENEMY: &str = "1 %c1: %p2";

    /// Client 1 (a counter-terrorist, aiming at whatever `trace_blocks` gives) and its
    /// target client 2 (a terrorist when `same_team` is false, else a counter-terrorist).
    fn setup(eng: &mut Double, target_team: Team) -> (Player, BTreeMap<u16, Player>) {
        // The aiming client is alive, so its hints are queued (HintMessage).
        if let Some(v) = eng.ent_mut(1) {
            v.health = 100.0;
            v.flags |= FL_CLIENT;
        }
        if let Some(v) = eng.ent_mut(2) {
            v.health = 50.0;
            v.max_health = 100.0;
        }
        let me = Player {
            team: Some(Team::CounterTerrorist),
            ..Player::default()
        };
        let target = Player {
            team: Some(target_team),
            ..Player::default()
        };
        let mut others = BTreeMap::new();
        others.insert(2, target);
        (me, others)
    }

    /// The trace hits client 2 at half range (any end matches).
    fn aim_at(eng: &mut Double, hit: u16) {
        eng.trace_blocks = vec![TraceBlock {
            end: None,
            hit,
            fraction: 0.5,
            ..TraceBlock::default()
        }];
    }

    /// The body of a message as the client gets it: the kind is already split off.
    fn sent_bodies(eng: &Double, ids: &Ids, msg: Msg) -> Vec<Vec<u8>> {
        let kind = ids.get(msg);
        eng.sent
            .iter()
            .filter(|(_, k, _)| *k == kind)
            .map(|(_, _, b)| b.clone())
            .collect()
    }

    /// What client 1 gets when it aims at client 2 for the first time: the string, and the
    /// values of the type, the name and the health.
    fn first_look(eng: &mut Double, me: &mut Player, target: Team) -> (String, [i16; 3]) {
        let ids = crate::player::usermsg::link(eng);
        let (_, others) = setup(eng, target);
        aim_at(eng, 2);
        eng.set_time(1.0);
        let (hostages, smokes) = (BTreeMap::new(), Smokes::default());
        update_status_bar(
            &Default::default(),
            eng,
            &ids,
            1,
            me,
            &others,
            &hostages,
            &smokes,
        );
        let text = sent_bodies(eng, &ids, Msg::StatusText).remove(0);
        let text = String::from_utf8(text[1..text.len() - 1].to_vec()).unwrap();
        let values = sent_bodies(eng, &ids, Msg::StatusValue);
        let values = std::array::from_fn(|i| {
            assert_eq!(usize::from(values[i][0]), i + 1);
            i16::from_le_bytes([values[i][1], values[i][2]])
        });
        (text, values)
    }

    fn counter_terrorist() -> Player {
        Player {
            team: Some(Team::CounterTerrorist),
            ..Player::default()
        }
    }

    fn server() -> Double {
        let mut eng = Double::new(4);
        crate::multiplay::Cvars::register(&mut eng);
        eng
    }

    /// GetPlayerIdString, and the health values of 8324 and 8348: each row is
    /// mp_playerid_showhealth and mp_playerid_field, then the string and the health for a teammate
    /// and for an enemy.
    #[test]
    fn the_playerid_cvars_choose_the_text_and_the_health() {
        let rows = [
            ("0", "0", "1 %p2", 0, "1 %p2", 0),
            ("0", "1", "1 %c1: %p2", 0, "1 %c1: %p2", 0),
            ("0", "2", "1 %c1: %p2", 0, "1 %c1: %p2", 0),
            ("0", "3", "1 %c1: %p2", 0, "1 %c1: %p2", 0),
            ("1", "0", "1 %p2\n2  : %i3%%", 50, "1 %p2", 0),
            ("1", "1", "1 %c1: %p2\n2 : %i3%%", 50, "1 %c1: %p2", 0),
            ("1", "2", "1 %p2\n2  %h: %i3%%", 50, "1 %p2", 0),
            ("1", "3", STATUS_TEAMMATE, 50, "1 %c1: %p2", 0),
            ("2", "0", "1 %p2\n2  : %i3%%", 50, "1 %p2\n2  : %i3%%", 50),
            (
                "2",
                "1",
                "1 %c1: %p2\n2 : %i3%%",
                50,
                "1 %c1: %p2\n2 : %i3%%",
                50,
            ),
            (
                "2",
                "2",
                "1 %p2\n2  %h: %i3%%",
                50,
                "1 %p2\n2  %h: %i3%%",
                50,
            ),
            ("2", "3", STATUS_TEAMMATE, 50, STATUS_TEAMMATE, 50),
            // Any other number shows the health text to everyone, but not an enemy's health.
            ("3.5", "7", "1 %p2\n2  : %i3%%", 50, "1 %p2\n2  : %i3%%", 0),
        ];
        for (show, field, friend, friend_health, enemy, enemy_health) in rows {
            for (team, kind, text, health) in [
                (Team::CounterTerrorist, 1, friend, friend_health),
                (Team::Terrorist, 2, enemy, enemy_health),
            ] {
                let mut eng = server();
                eng.cvar_set_string(CvarRef::Name("mp_playerid_showhealth"), show);
                eng.cvar_set_string(CvarRef::Name("mp_playerid_field"), field);
                assert_eq!(
                    first_look(&mut eng, &mut counter_terrorist(), team),
                    (text.to_string(), [kind, 2, health]),
                    "showhealth {show}, field {field}, type {kind}"
                );
            }
        }
    }

    /// An observer gets an enemy's health as a value, but the text for an enemy, which does not
    /// show it.
    #[test]
    fn an_observer_of_an_enemy_gets_the_text_without_health() {
        let mut eng = server();
        eng.ent_mut(1).unwrap().iuser1 = OBS_IN_EYE;
        assert_eq!(
            first_look(&mut eng, &mut counter_terrorist(), Team::Terrorist),
            (STATUS_ENEMY.to_string(), [2, 2, 50])
        );
    }

    /// PlayerRelationship: no one has teammates in free for all.
    #[test]
    fn free_for_all_shows_a_teammate_as_an_enemy() {
        let mut eng = server();
        eng.cvar_set_string(CvarRef::Name("mp_freeforall"), "1");
        assert_eq!(
            first_look(&mut eng, &mut counter_terrorist(), Team::CounterTerrorist),
            (STATUS_ENEMY.to_string(), [2, 2, 0])
        );
    }

    /// The share of the health stays on the x87 stack until it is cut to a whole number, so a
    /// health just below 29 shows as 28. Rounded to a float on the way it would be 29.
    #[test]
    fn the_health_is_cut_from_the_unrounded_share() {
        let shown = |health: f32, max: f32| {
            let mut eng = Double::new(4);
            let v = eng.ent_mut(2).unwrap();
            (v.health, v.max_health) = (health, max);
            health_percent(&eng, 2)
        };
        assert_eq!(shown(29.0, 100.0), 29);
        assert_eq!(shown(28.999_998, 100.0), 28);
        assert_eq!(shown(0.0, 0.0), i32::MIN, "what FISTTP gives for a NaN");
    }

    /// Aiming at a teammate sends the teammate string and the name and health values. Looking at
    /// nothing holds the values for 2 seconds, then zeroes them. The string is never cleared, so it
    /// is not sent again.
    #[test]
    fn aim_at_teammate_then_nothing() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);

        aim_at(&mut eng, 2);
        eng.set_time(1.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        let mut text = vec![0u8];
        text.extend_from_slice(STATUS_TEAMMATE.as_bytes());
        text.push(0);
        assert_eq!(sent_bodies(&eng, &ids, Msg::StatusText), vec![text.clone()]);
        assert_eq!(
            sent_bodies(&eng, &ids, Msg::StatusValue),
            vec![vec![1, 1, 0], vec![2, 2, 0], vec![3, 50, 0]],
            "type 1 (teammate), name = entity 2, health 50 of 100"
        );

        // Unchanged: nothing more is sent.
        eng.sent.clear();
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        assert!(
            eng.sent.is_empty(),
            "nothing is sent while the values are unchanged"
        );

        // Aim leaves the target. Within the 2 seconds the values are held.
        eng.trace_blocks.clear();
        eng.set_time(2.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        assert!(eng.sent.is_empty(), "held values, no change");

        // After the hold the values go to zero, and the string stays.
        eng.set_time(3.5);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        assert!(sent_bodies(&eng, &ids, Msg::StatusText).is_empty());
        assert_eq!(
            sent_bodies(&eng, &ids, Msg::StatusValue),
            vec![vec![1, 0, 0], vec![2, 0, 0], vec![3, 0, 0]]
        );
    }

    /// A smoke cloud between the two hides the target.
    #[test]
    fn a_smoke_cloud_hides_the_target() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);
        eng.ent_mut(2).unwrap().origin = [600.0, 0.0, 0.0];
        aim_at(&mut eng, 2);
        eng.set_time(1.0);
        let mut smokes = Smokes::default();
        smokes.add(50, [300.0, 0.0, 0.0]);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &smokes,
        );
        assert!(eng.sent.is_empty());
    }

    /// With m_flDisplayHistory: the friend hint is queued once, the DHF_FRIEND_SEEN bit blocks a
    /// second one, and the queued hint is sent as HudTextArgs with isHint 1 and no args.
    #[test]
    fn friend_hint_shows_once() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);

        aim_at(&mut eng, 2);
        eng.set_time(1.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        eng.set_time(2.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        assert_eq!(me.hint_queue.queued(), 1, "the bit blocks the second hint");

        hint::update_queue(&Default::default(), &mut eng, &ids, 1, &mut me);
        let body = b"#Hint_spotted_a_friend\0\x01\x00".to_vec();
        assert_eq!(sent_bodies(&eng, &ids, Msg::HudTextArgs), vec![body]);
        assert!(me.display_history & DHF_FRIEND_SEEN != 0);
    }

    /// And PlayerRelationship: a spectator-flagged target is never a teammate, so it shows as an
    /// enemy with no health.
    #[test]
    fn a_spectator_target_is_shown_as_an_enemy() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);
        if let Some(v) = eng.ent_mut(2) {
            v.flags |= FL_SPECTATOR;
        }

        aim_at(&mut eng, 2);
        eng.set_time(1.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &BTreeMap::new(),
            &Smokes::default(),
        );
        let mut text = vec![0u8];
        text.extend_from_slice(STATUS_ENEMY.as_bytes());
        text.push(0);
        assert_eq!(sent_bodies(&eng, &ids, Msg::StatusText), vec![text]);
        assert_eq!(
            sent_bodies(&eng, &ids, Msg::StatusValue),
            vec![vec![1, 2, 0], vec![2, 2, 0], vec![3, 0, 0]],
            "type 2 (enemy), and the health slot is zero: the enemy branch sets no health, and \
             the string changed so every value goes out"
        );
    }

    /// A hostage under the crosshair has target type 3 and its health percentage; unlike a player
    /// it has no entity-name StatusValue.
    #[test]
    fn a_hostage_target_shows_its_health_and_hostage_type() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);
        let hostage = 3;
        let v = eng.ent_mut(hostage).expect("hostage edict");
        v.health = 25.0;
        v.max_health = 100.0;
        let mut hostages = BTreeMap::new();
        hostages.insert(hostage, Hostage::default());

        // A flashbang blinds only the player branch, not this one.
        me.blind_until_time = 5.0;

        aim_at(&mut eng, hostage);
        eng.set_time(1.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &hostages,
            &Smokes::default(),
        );

        assert_eq!(
            sent_bodies(&eng, &ids, Msg::StatusValue),
            vec![vec![1, 3, 0], vec![2, 0, 0], vec![3, 25, 0]]
        );
        assert!(me.display_history & DHF_HOSTAGE_SEEN_FAR != 0);
        assert_eq!(me.hint_queue.queued(), 1, "a CT gets the rescue hint");
    }

    /// A client on no team sets the far bit but gets no hostage hint.
    #[test]
    fn a_teamless_client_gets_no_hostage_hint() {
        let mut eng = server();
        let ids = crate::player::usermsg::link(&mut eng);
        let (mut me, others) = setup(&mut eng, Team::CounterTerrorist);
        me.team = None;
        let mut hostages = BTreeMap::new();
        hostages.insert(3, Hostage::default());

        aim_at(&mut eng, 3);
        eng.set_time(1.0);
        update_status_bar(
            &Default::default(),
            &mut eng,
            &ids,
            1,
            &mut me,
            &others,
            &hostages,
            &Smokes::default(),
        );

        assert!(me.display_history & DHF_HOSTAGE_SEEN_FAR != 0);
        assert_eq!(me.hint_queue.queued(), 0);
    }
}
