//! PlayerDeathThink, the client-side corpse, the death cam, StartObserver up to observer mode, and
//! the player model in the userinfo.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::anim::studio_frame_advance;
use super::spawn;
use super::usermsg::{Ids, Msg};
use super::{
    observer, Joining, Menu, ModelName, Player, Team, DEAD_DEAD, DEAD_NO, DEAD_RESPAWNABLE,
    HIDEHUD_HEALTH, HIDEHUD_WEAPONS, OBS_NONE,
};
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::consts::{
    DAMAGE_NO, EF_NODRAW, EF_NOINTERP, FL_DUCKING, FL_ONGROUND, IN_SCORE, MOVETYPE_NONE, SOLID_NOT,
    SVC_TEMPENTITY, TE_KILLPLAYERATTACHMENTS,
};
use crate::decal::coord;
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::pathtrack::direction;
use crate::toggle::length_f64;
use crate::weapons::base;

/// `DEAD_DYING`, as the entity's deadflag reads it.
pub(crate) const DEAD_DYING: i32 = 1;

/// The position and view angles CBasePlayer::StartObserver receives together.
pub(crate) struct ObserverStart {
    pub(crate) origin: [f32; 3],
    pub(crate) angles: [f32; 3],
}

/// player_death_think: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn player_death_think(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .player_death_think
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            player_death_think_port(game, actors, eng, a_player)
        })
}

/// `CBasePlayer::PlayerDeathThink`: what a dying or dead player does each think. The slowdown on
/// the ground, the pack of the dead player's items into weaponboxes, the death animation, the
/// corpse and the death cam after mp_dying_time, the wait for a button before the respawn, and the
/// respawn itself, which mp_forcerespawn leaves to `player_respawn_think`.
fn player_death_think_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let ids = actors.ids;
    let time = eng.time();
    // JOINED return: a player still joining does not die.
    if !actors
        .players
        .get(&ent)
        .is_some_and(|p| p.joining == Joining::Joined)
    {
        return;
    }
    // The ground slowdown: the speed drops by 20 and the direction stays.
    if let Some(v) = eng.ent_mut(ent) {
        if v.flags & FL_ONGROUND != 0 {
            // Only the new velocity is rounded.
            let forward = length_f64(v.velocity) - 20.0;
            v.velocity = if forward <= 0.0 {
                [0.0; 3]
            } else {
                direction(v.velocity.map(f64::from)).map(|c| (c * forward) as f32)
            };
        }
    }
    // HasWeapons and PackDeadPlayerItems: a player with any item packs the guns and the ammo into
    // weaponboxes.
    if actors
        .players
        .get(&ent)
        .is_some_and(|p| p.items.iter().any(Option::is_some))
    {
        crate::weaponbox::pack_dead_player_items(game, actors, eng, ent);
    }
    // The pitch the client view left is cleared.
    if let Some(v) = eng.ent_mut(ent) {
        v.angles[0] = 0.0;
    }

    let (modelindex, deadflag) = eng
        .ent(ent)
        .map_or((0, DEAD_NO), |v| (v.modelindex, i32::from(v.deadflag)));
    // The death animation plays out first.
    if let Some(player) = actors.players.get_mut(&ent) {
        if modelindex != 0 && !player.anim.sequence_finished && deadflag == DEAD_DYING {
            studio_frame_advance(eng, &mut player.anim, ent);
            return;
        }
    }
    // The fall stops the body.
    if let Some(v) = eng.ent_mut(ent) {
        if v.movetype != MOVETYPE_NONE && v.flags & FL_ONGROUND != 0 {
            v.movetype = MOVETYPE_NONE;
        }
    }
    // The dying player is dead from now on, and the time of death is kept.
    let mut deadflag = deadflag;
    if deadflag == DEAD_DYING {
        if let Some(player) = actors.players.get_mut(&ent) {
            player.dead_time = time;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.deadflag = DEAD_DEAD as u8;
        }
        deadflag = DEAD_DEAD;
    }
    // StopAnimation and the no-interpolation flag.
    if let Some(v) = eng.ent_mut(ent) {
        v.framerate = 0.0;
        v.effects |= EF_NOINTERP;
    }
    let button = eng.ent(ent).map_or(0, |v| v.button);
    let any_button_down = button & !IN_SCORE != 0;

    // The corpse and the death cam, once mp_dying_time has passed. A player in observer mode has
    // already had both (PFLAG_OBSERVER), and one that goes to respawn leaves no corpse.
    // IsMultiplayer is true for this port, so that check is not made.
    let dead_time = actors.players.get(&ent).map_or(0.0, |p| p.dead_time);
    let observer_locked = actors.players.get(&ent).is_some_and(|p| p.observer_locked);
    let dying_time = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.dying_time));
    if actors.rules.is_multiplayer()
        && deadflag != DEAD_RESPAWNABLE
        && f64::from(time) > f64::from(dead_time) + f64::from(dying_time)
        && !observer_locked
    {
        spawn_client_side_corpse(actors.players, eng, ids, ent, dying_time);
        start_death_cam(
            game,
            actors.players,
            actors.rules,
            eng,
            ids,
            ent,
            actors.hooks,
        );
    }

    // The dead player on a team waits for a button to be released, then may respawn,
    let on_team = actors.players.get(&ent).is_some_and(|p| p.team.is_some());
    let forced = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.forcerespawn)) > 0.0;
    if deadflag == DEAD_DEAD && on_team {
        if any_button_down {
            return;
        }
        if actors
            .rules
            .fplayer_can_respawn(eng, ids, &*actors.players, ent, actors.hooks)
            && !forced
        {
            if let Some(v) = eng.ent_mut(ent) {
                v.deadflag = DEAD_RESPAWNABLE as u8;
            }
            if actors.rules.is_multiplayer() {
                actors
                    .rules
                    .check_win_conditions(eng, ids, actors.players, actors.hooks);
            }
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = time + 0.1;
        }
        return;
    }
    // The respawn of a respawnable player. One without a team that watches and one that still
    // picks a team or a look wait.
    let observes = eng.ent(ent).is_some_and(|v| v.iuser1 != OBS_NONE);
    let waits = (observes && !on_team) || actors.players.get(&ent).is_some_and(picks);
    if deadflag == DEAD_RESPAWNABLE && !forced && !waits {
        respawn(game, actors, eng, ent);
    }
}

/// The appearance menu is open, or the team menu is due.
fn picks(player: &Player) -> bool {
    player.menu == Menu::ChooseAppearance || player.joining == Joining::ShowTeamSelect
}

/// The Spawn of a dead player that comes back in the middle of a round.
fn respawn(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    if game.coop != 0 || game.map_start_deathmatch {
        spawn_dead(game, actors, eng, ent);
        return;
    }
    if eng.ent(ent).is_some_and(|v| v.deadflag > DEAD_NO as u8) {
        eng.server_command("reload\n");
    }
    release(eng, ent);
}

/// The Spawn of a dead player and what each of its callers does after it.
fn spawn_dead(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    spawn::spawn(
        eng,
        actors.ids,
        ent,
        actors.players,
        game,
        actors.rules,
        actors.hooks,
    );
    release(eng, ent);
}

/// What follows each respawn, also one that did not spawn.
fn release(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.button = 0;
        v.nextthink = -1.0;
    }
}

/// With mp_forcerespawn above 0 a dead player of a team comes back that many seconds after its
/// death, or after the moment it was found dead here.
pub(crate) fn player_respawn_think(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let deadflag = eng.ent(ent).map_or(0, |v| i32::from(v.deadflag));
    if deadflag < DEAD_DYING {
        return;
    }
    let delay = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.forcerespawn));
    let time = eng.time();
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    if player.team.is_none() || picks(player) {
        return;
    }
    match player.respawn_at {
        Some(at) if at > time => {}
        // Nobody but the cvar asks for a respawn here, so it is dropped when the cvar is 0 again.
        Some(_) if delay == 0.0 => player.respawn_at = None,
        // Spawn itself, not respawn: training comes back too.
        Some(_) => spawn_dead(game, actors, eng, ent),
        None if deadflag == DEAD_DEAD && delay > 0.0 => player.respawn_at = Some(time + delay),
        None => {}
    }
}

/// `DEATH_ANIMATION_TIME`: an mp_dying_time below it may end before the death animation does.
const DEATH_ANIMATION_TIME: f32 = 3.0;

/// The length of the death sequence under a short `dying_time`, else `dying_time` itself.
fn dying_animation_duration(eng: &dyn EngineApi, ent: u16, dying_time: f32) -> f64 {
    if dying_time < DEATH_ANIMATION_TIME {
        let sequence = super::anim::sequence_duration(eng, ent);
        if sequence > 0.0 {
            return sequence;
        }
    }
    f64::from(dying_time)
}

/// `CBasePlayer::SpawnClientSideCorpse`: the corpse message to every client, with the model from
/// the userinfo, the position in 1/128 units, the angles in coord form, the animation's time left,
/// the sequence, the body, the team and the entity index. A body that was torn to gibs leaves no
/// corpse, and neither does one that mp_forcerespawn brings back. The tutor's corpse hook is
/// skipped because tinyhlds has no tutor. After a short mp_dying_time the animation's time left is
/// the whole length of the death sequence, below zero, so the client does not play the end of the
/// animation again. m_canSwitchObserverModes is start_death_cam's.
fn spawn_client_side_corpse(
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    dying_time: f32,
) {
    let forced = eng.cvar_get_float(CvarRef::Name("mp_forcerespawn")) > 0.0;
    if forced || eng.ent(ent).is_some_and(|v| v.effects & EF_NODRAW != 0) {
        return;
    }
    let model = eng.info_key_value(ent, "model");
    let Some(v) = eng.ent(ent) else {
        return;
    };
    // timeDiff: the animation's end time from now, as a float.
    let mut time_diff = v.animtime - eng.time();
    if dying_time < DEATH_ANIMATION_TIME {
        let duration = -dying_animation_duration(eng, ent, dying_time);
        if duration < f64::from(time_diff) {
            time_diff = duration as f32;
        }
    }
    let (origin, angles, sequence, body) = (v.origin, v.angles, v.sequence, v.body);
    let team = players.get(&ent).map_or(0, |p| p.team_index());

    let mut body_bytes = Vec::new();
    body_bytes.extend_from_slice(&model.raw());
    body_bytes.push(0);
    for c in origin {
        body_bytes.extend_from_slice(&((c * 128.0) as i32).to_le_bytes());
    }
    for c in angles {
        body_bytes.extend_from_slice(&coord(c));
    }
    body_bytes.extend_from_slice(&((f64::from(time_diff) * 100.0) as i32).to_le_bytes());
    body_bytes.push(sequence as u8);
    body_bytes.push(body as u8);
    body_bytes.push(team);
    body_bytes.push(ent as u8);
    eng.message(MsgDest::All, ids.get(Msg::ClCorpse), &body_bytes);
}

/// `CBasePlayer::StartDeathCam`: a player with no view offset (not a standing or ducking body) gets
/// no death cam; the rest go to observer mode at their position and angles.
pub(crate) fn start_death_cam(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .start_death_cam
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            death_cam(game, players, rules, eng, ids, ent, hooks);
        })
}

fn death_cam(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if let Some(p) = players.get_mut(&ent) {
        p.can_switch_observer_modes = true;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    if v.view_ofs == [0.0; 3] {
        return;
    }
    let start = ObserverStart {
        origin: v.origin,
        angles: v.angles,
    };
    start_observer(game, players, rules, eng, ids, ent, start, false, hooks);
    game.bots.on_player_event(
        hooks,
        eng,
        ent,
        Deed::Silent {
            event: crate::bots::events::event::DEATH_CAMERA_START,
            other: None,
        },
    );
}

/// `CBasePlayer::StartObserver`, up to the observer mode: the death notice's attachment removal,
/// the holstered weapon, the HUD and the FOV, the observer flag, the hidden body, the observer
/// mode, and the spectator message. DetachTank is called by the callers that can hold a tank
/// (join.rs). The suit's voice, which Counter-Strike never plays, and the career branch are not
/// ported. Called by the death cam and by the spectator join paths (join.rs).
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_observer(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    start: ObserverStart,
    on_tank: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.start_observer.dispatch(
        &mut (),
        eng,
        ent,
        start.origin,
        start.angles,
        |_, eng, ent, origin, angles| {
            // StartObserver's DetachTank: the items are gone, so it only lets go.
            if on_tank {
                crate::tank::detach_tank(game, players, rules, eng, ent, hooks);
            }
            let start = ObserverStart { origin, angles };
            observe(game, players, rules, eng, ids, ent, start, hooks);
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn observe(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    start: ObserverStart,
    hooks: &gs_hooks::CombatHooks,
) {
    // MSG_PAS at pev->origin, the edict's origin before UTIL_SetOrigin below, not the origin
    // parameter.
    let current = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.message(
        MsgDest::Pas(current),
        SVC_TEMPENTITY,
        &[TE_KILLPLAYERATTACHMENTS, ent as u8],
    );
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    // m_pActiveItem->Holster, is the virtual Holster.
    if player.active.is_some() {
        base::holster_active(game, eng, rules, ent, player, hooks);
    }
    // CurWeapon with no weapon, and SendFOV(0).
    eng.message(MsgDest::One(ent), ids.get(Msg::CurWeapon), &[0, 0xff, 0xff]);
    player.hud.fov = 0;
    player.hud.client_fov = 0;
    eng.message(MsgDest::One(ent), ids.get(Msg::SetFOV), &[0]);
    player.hud.hide_hud = HIDEHUD_WEAPONS | HIDEHUD_HEALTH;
    player.observer_locked = true;
    if let Some(v) = eng.ent_mut(ent) {
        v.effects = EF_NODRAW;
        v.view_ofs = [0.0; 3];
        v.angles = start.angles;
        v.v_angle = start.angles;
        v.fixangle = 1;
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
        v.movetype = MOVETYPE_NONE;
        v.flags &= !FL_DUCKING;
        v.health = 1.0;
        v.iuser1 = OBS_NONE;
        v.fov = 0.0;
    }
    eng.set_origin(ent, start.origin);
    // The observer C4, defuser and weapon.
    player.observer_c4_state = 0;
    player.observer_has_defuser = false;
    player.observer_weapon = 0;
    // Find a player to watch.
    player.next_observer_input = 0.0;
    let last_mode = player.observer_last_mode;
    // Observer_SetMode(m_iObserverLastMode). The auto director start (CSGameRules->IsCareer) is the
    // career branch, not ported.
    observer::set_mode(players, eng, ids, ent, last_mode, hooks);
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    // ResetMaxSpeed.
    super::spawn::reset_max_speed(eng, ent, player, rules, hooks);
    // The spectator message to every client.
    eng.message(MsgDest::All, ids.get(Msg::Spectator), &[ent as u8, 1]);
}

/// set_user_info_model: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_client_user_info_model(
    eng: &mut dyn EngineApi,
    ent: u16,
    current: &str,
    name: Option<&str>,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.set_user_info_model.dispatch(
        &mut (),
        eng,
        ent,
        name.unwrap_or_default(),
        |_, eng, a_player, a_model| {
            set_client_user_info_model_port(
                eng,
                a_player,
                current,
                Some(a_model).filter(|m| !m.is_empty()),
            )
        },
    )
}

/// The userinfo's model is set to `name` when it differs. A missing name (the unassigned
/// appearance) changes nothing.
fn set_client_user_info_model_port(
    eng: &mut dyn EngineApi,
    ent: u16,
    current: &str,
    name: Option<&str>,
) {
    let Some(name) = name else {
        return;
    };
    if current != name {
        eng.set_client_key_value(ent, "model", name);
    }
}

/// The userinfo model name `SetPlayerModel` picks for a team and an appearance. An unassigned or
/// spectating player is `urban`, and a team's default is its first model (the bot and VIP lines are
/// not reached by this port).
pub(crate) fn player_model_name(team: Option<Team>, model: ModelName) -> &'static str {
    match team {
        Some(Team::CounterTerrorist) => match model {
            ModelName::Vip => "vip",
            ModelName::Gsg9 => "gsg9",
            ModelName::Gign => "gign",
            ModelName::Sas => "sas",
            _ => "urban",
        },
        Some(Team::Terrorist) => match model {
            ModelName::Leet => "leet",
            ModelName::Arctic => "arctic",
            ModelName::Guerilla => "guerilla",
            _ => "terror",
        },
        None => "urban",
    }
}

/// `SetPlayerModel`, as the userinfo side that ClientUserInfoChanged calls.
pub(crate) fn set_player_model(
    eng: &mut dyn EngineApi,
    ent: u16,
    current: &str,
    team: Option<Team>,
    model: ModelName,
    hooks: &gs_hooks::CombatHooks,
) {
    set_client_user_info_model(
        eng,
        ent,
        current,
        Some(player_model_name(team, model)),
        hooks,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::double::Double;

    /// A dead player slides 20 slower each think: the length, the direction and the product stay
    /// unrounded until the velocity is stored.
    #[test]
    fn a_dead_player_slides_on_with_one_rounding() {
        let mut game = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[1]);
        tables.players.get_mut(&1).expect("the player").joining = Joining::Joined;
        let v = eng.ent_mut(1).expect("the player");
        v.flags |= FL_ONGROUND;
        v.velocity = [193.42, -90.11, -18.74];
        player_death_think(&mut game, &mut tables.actors(), &mut eng, 1);
        assert_eq!(
            eng.ent(1).expect("the player").velocity.map(f32::to_bits),
            [0x432f_5c41, 0xc2a3_6492, 0xc187_ec06]
        );
    }

    /// respawn only calls Spawn while the map-start globals say coop or deathmatch. The
    /// single-player path instead queues a reload for a dead player.
    #[test]
    fn a_single_player_respawn_queues_reload_instead_of_spawning() {
        let mut game = GameState::default();
        let mut eng = Double::new(4);
        let mut tables = Tables::with_players(&[1]);
        let player = tables.players.get_mut(&1).expect("the player");
        player.joining = Joining::Joined;
        player.team = Some(Team::CounterTerrorist);
        eng.ent_mut(1).expect("the player").deadflag = DEAD_DEAD as u8;

        respawn(&mut game, &mut tables.actors(), &mut eng, 1);

        assert_eq!(eng.server_cmds, ["reload\n"]);
        assert_eq!(eng.ent(1).expect("the player").deadflag, DEAD_DEAD as u8);
        assert_eq!(eng.ent(1).expect("the player").nextthink, -1.0);
    }
}
