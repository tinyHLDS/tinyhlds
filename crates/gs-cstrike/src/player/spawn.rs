//! The spawn of a player (CBasePlayer::Spawn), its round respawn and the max speed.

use crate::questions;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_hooks::CombatHooks;

use super::anim::{lookup_activity, push_blend, ACT_IDLE};
use super::death;
use super::impulse::WEAPON_SUIT_BIT;
use super::join::{fire_spawn_target, spawn_spot};
use super::{
    hud, put_spot, ArmorType, Ids, Joining, Menu, ModelName, Msg, Player, DEAD_NO, DEFAULT_FOV,
    FL_CLIENT, FL_PROXY, HIDEHUD_HEALTH, HIDEHUD_MONEY, HIDEHUD_TIMER, HIDEHUD_WEAPONS, OBS_NONE,
    SPAWN_HEALTH, VEC_VIEW,
};
use crate::bots::events::Deed;
use crate::combat::blood::BLOOD_COLOR_RED;
use crate::consts::{
    AIRTIME, CONTENTS_EMPTY, DAMAGE_AIM, HITGROUP_SHIELD_DISABLED, HITGROUP_SHIELD_ENABLED,
    ITBD_DROWN_RECOVER, MOVETYPE_WALK, SOLID_SLIDEBOX, SVC_ROOMTYPE,
};
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::rules;
use crate::weapons::ammo::reload_weapons;
use crate::weapons::{base, inventory, WeaponId};

/// The view model that Spawn gives back to a player who holds a sniper rifle and has none, such as
/// one who was at a mounted gun when the round ended.
fn restore_view_model(
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    players: &BTreeMap<u16, Player>,
) {
    let model = match players
        .get(&ent)
        .and_then(|p| state.weapons.get(p.active?))
        .map(|w| w.id)
    {
        Some(WeaponId::Awp) => "models/v_awp.mdl",
        Some(WeaponId::G3sg1) => "models/v_g3sg1.mdl",
        Some(WeaponId::Scout) => "models/v_scout.mdl",
        Some(WeaponId::Sg550) => "models/v_sg550.mdl",
        _ => return,
    };
    if let Some(v) = eng.ent_mut(ent).filter(|v| v.viewmodel.is_empty()) {
        v.viewmodel = model.to_string();
    }
}

/// The maxspeed of an observer, ResetMaxSpeed.
const OBSERVER_MAXSPEED: f32 = 900.0;
/// The maxspeed of a frozen player: the freeze time sets it to 1.
const FREEZE_MAXSPEED: f32 = 1.0;

/// ScreenFade, UTIL_ScreenFade(0, 0, 0, 0.001): a duration of 0.001 s as FixedUnsigned16 with scale
/// 4096, hold 0, flags 0 and black.
pub(super) const SPAWN_FADE: [u8; 10] = [4, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// player_spawn: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    hooks
        .player_spawn
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            spawn_port(eng, ids, a_player, players, state, rules, hooks)
        })
}

/// The placement and the spawn state of a joining player: the spot of its team, the entity fields
/// (classname, health, takedamage, solid, movetype, flags and the rest of the pev fields Spawn sets
/// on the original path), the room type, the HUD resets, the freeze and the spawn count, and the
/// max speed. Then PlayerSpawn, which is OnSpawnEquip, and the messages of the tail in original
/// order: BarTime, the scoreboard attributes, TeamInfo, Location, ScoreInfo, ScreenFade and
/// RoundTime. The join state is set by the caller (GetIntoGame). The Spawn of a client that has
/// just connected is in `Player::put_in_server`. The one engine draw of Spawn is
/// LookupActivity(ACT_IDLE), made after the spot is placed and before the rest of the spawn.
///
/// The members that nothing reads for a player are left out: m_fCamSwitch, m_iChaseTarget,
/// m_vRecentPath, m_iStepLeft, m_flFieldOfView, m_HackedGunPos, the sound list slot and the
/// sneaking time.
fn spawn_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    let training = !rules.is_multiplayer();
    let team = players.get(&ent).and_then(|p| p.team);
    if team.is_none() && !training {
        return;
    }
    // A player that still picks its team does not spawn.
    if players
        .get(&ent)
        .is_some_and(|p| p.just_connected && p.joining == Joining::PickingTeam)
    {
        return;
    }
    // `pev->flags &= FL_PROXY; pev->flags |= FL_CLIENT` keeps only the proxy bit of the edict's
    // flags, so it is read before the spot's put_spot writes them.
    let flags = eng.ent(ent).map_or(0, |v| v.flags & FL_PROXY) | FL_CLIENT;
    let not_killed = players.get(&ent).is_some_and(|p| p.not_killed);
    let owns_shield = players.get(&ent).is_some_and(|p| p.owns_shield);
    // The pev fields of Spawn in original order. MAKE_STRING_CLASS("player").
    let time = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.classname = "player".to_string();
        // pev->health = 100; UpdateClientData reads it back.
        v.health = SPAWN_HEALTH;
        // pev->armorvalue = 0 when not m_bNotKilled.
        if !not_killed {
            v.armorvalue = 0.0;
        }
        // pev->maxspeed = 1000.
        v.maxspeed = 1000.0;
        v.takedamage = DAMAGE_AIM;
        v.solid = SOLID_SLIDEBOX;
        v.movetype = MOVETYPE_WALK;
        // pev->max_health = pev->health.
        v.max_health = v.health;
        // pev->air_finished = gpGlobals->time + AIRTIME.
        v.air_finished = time + AIRTIME as f32;
        // pev->dmg = 2, and pev->effects = 0.
        v.dmg = 2.0;
        v.effects = 0;
        // pev->deadflag = DEAD_NO.
        v.deadflag = DEAD_NO as u8;
        // pev->dmg_take = 0 and pev->dmg_save = 0.
        v.dmg_take = 0.0;
        v.dmg_save = 0.0;
        v.watertype = CONTENTS_EMPTY;
        v.waterlevel = 0;
        v.basevelocity = [0.0; 3];
        // ResetStamina: fuser1, fuser2, fuser3 = 0.
        v.fuser1 = 0.0;
        v.fuser2 = 0.0;
        v.fuser3 = 0.0;
        // pev->friction = 1 and pev->gravity = 1.
        v.friction = 1.0;
        v.gravity = 1.0;
        // The shield gamestate: enabled when the player owns a shield.
        v.gamestate = if owns_shield {
            HITGROUP_SHIELD_ENABLED
        } else {
            HITGROUP_SHIELD_DISABLED
        };
        // pev->iuser1, iuser2, iuser3 = 0.
        v.iuser1 = 0;
        v.iuser2 = 0;
        v.iuser3 = 0;
    }
    announce_start(eng, ids, ent, players);
    // m_bHasC4 = false: a spawn never keeps the bomb.
    if let Some(p) = players.get_mut(&ent) {
        // m_bEscaped = false.
        p.escaped = false;
        p.has_c4 = false;
        // m_hObserverTarget = nullptr.
        p.observer_target = None;
        // m_progressStart = m_progressEnd = 0.
        p.progress_start = 0.0;
        p.progress_end = 0.0;
        // m_fLongJump = FALSE.
        p.long_jump = false;
        // m_pentCurBombTarget = nullptr.
        p.cur_bomb_target = None;
        // m_bIsDefusing = false.
        p.is_defusing = false;
        // m_bShieldDrawn = false.
        p.shield_drawn = false;
    }
    restore_view_model(state, eng, ent, players);
    if let Some(p) = players.get_mut(&ent) {
        reload_weapons(state, eng, &rules.cvars, p, hooks);
    }
    // pev->body = m_bHasDefuser ? 1: 0.
    let defuser = players.get(&ent).is_some_and(|p| p.has_defuser);
    if let Some(v) = eng.ent_mut(ent) {
        v.body = if defuser { 1 } else { 0 };
    }
    // A Spawn dismisses a displayed mission briefing after writing pev->body.
    if let Some(p) = players.get_mut(&ent).filter(|p| p.mission_briefing) {
        hud::reset_menu(eng, ids, ent, p);
        p.mission_briefing = false;
    }
    let radio_messages = eng.cvar_get_float(CvarRef::Name("mp_radio_maxinround")) as i32;
    // What the target of the spawn point gives has to stay, so this comes before the spot.
    if let Some(player) = players.get_mut(&ent) {
        // m_iLastZoom = DEFAULT_FOV.
        player.last_zoom = DEFAULT_FOV;
        // m_flIdleCheckTime = 0.
        player.idle_check_time = 0.0;
        player.radio_time = 0.0;
        player.radio_messages = radio_messages;
        player.allow_auto_follow_time = 0.0;
        player.current_kick_vote = 0;
        player.next_vote_time = 0.0;
        player.vote_command_time = -1.0;
        player.list_command_time = -1.0;
        player.command_times = Default::default();
        player.chat = Default::default();
        // m_bloodColor = BLOOD_COLOR_RED.
        player.blood_color = BLOOD_COLOR_RED;
        // No flash of the last life counts in the new one.
        player.blind_until_time = 0.0;
        player.blind_start_time = 0.0;
        player.blind_hold_time = 0.0;
        player.blind_fade_time = 0.0;
        player.blind_alpha = 0;
        // OnSpawn
        player.kill_stats.clear_damage();
        player.respawn_at = None;
        // m_bitsDamageType = 0. The time-based countdown of the recovery and the drowning counts.
        player.hud.damage_type = 0;
        player.time_based_damage[ITBD_DROWN_RECOVER] = 0;
        player.drown_damage = 0;
        player.drown_restored = 0;
        // The armor and the kevlar of a player that was not alive are NONE.
        if !not_killed {
            player.kevlar = ArmorType::None;
        }
        // m_bReceivesNoMoneyNextRound = false.
        player.receives_no_money_next_round = false;
        // m_bCanShoot = !IsFreezePeriod.
        player.can_shoot = !rules.freeze_period;
        // m_iNumSpawns++.
        player.num_spawns += 1;
        // InitStatusBar: the text goes again, the hold ends.
        player.sbar_disappear_delay = 0.0;
        player.sbar_string0 = "";
        // m_bJustKilledTeammate = false, and m_canSwitchObserverModes = true,
        player.just_killed_teammate = false;
        player.can_switch_observer_modes = true;
        // m_bKilledByBomb and m_bKilledByGrenade = false.
        player.anim.killed_by_bomb = false;
        player.anim.killed_by_grenade = false;
        // m_tmHandleSignals = 0: the signals are handled at the next PostThink.
        player.next_handle_signals = 0.0;
        // m_hintMessageQueue.Reset, and the round-clear display bits,
        player.hint_queue.reset();
        player.display_history &= !super::hint::DHM_ROUND_CLEAR;
        // m_iGaitsequence = 0 and the gait's frame, yaw, movement and origin, m_flLastFired = -15
        // and m_bHeadshotKilled = false, m_flVelocityModifier = 1, m_flNextDecalTime = 0 and
        // m_flFallVelocity = 0.
        player.anim.gaitsequence = 0;
        player.anim.gait_frame = 0.0;
        player.anim.gait_yaw = 0.0;
        player.anim.gait_movement = 0.0;
        player.anim.prev_gait_origin = [0.0; 3];
        // m_afPhysicsFlags = 0: the observer flag clears, so a new life can get its own corpse and
        // death cam.
        player.observer_locked = false;
        player.on_train = false;
        player.anim.last_fired = -15.0;
        player.anim.headshot_killed = false;
        player.velocity_modifier = 1.0;
        player.next_decal_time = 0.0;
        player.fall_velocity = 0.0;
        player.next_attack = 0.0;
        // Before the spot: the spot's target may kill the player, and the zeros Killed writes then
        // stay.
        player.hud.client_fov = 0;
        player.hud.fov = crate::player::DEFAULT_FOV;
    }
    // GetPlayerSpawnSpot places the player after the fields above, so the spot's link sees the
    // SOLID_SLIDEBOX box.
    let vip = players.get(&ent).is_some_and(|p| p.is_vip);
    let mut placed = false;
    let (spot, _) = spawn_spot(
        state,
        &mut crate::actors::Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks,
        },
        eng,
        ent,
        team,
        vip,
        |state, actors, eng, spot| {
            put_spot(eng, ent, *spot, flags, VEC_VIEW);
            fire_spawn_target(state, actors, eng, ent, spot);
            placed = true;
        },
    );
    // A stopped call leaves the player where it is; the rest of Spawn's writes happen.
    if !placed {
        put_spot(eng, ent, spot, flags, VEC_VIEW);
    }
    let index = eng.ent(ent).map_or(0, |v| v.modelindex);
    let model = eng.studio_model(index);
    // pev->sequence = LookupActivity(ACT_IDLE). This is the one engine draw of Spawn.
    let sequence = lookup_activity(eng, model.as_deref(), ACT_IDLE);
    if let Some(v) = eng.ent_mut(ent) {
        v.sequence = sequence;
    }
    let now = eng.time();
    {
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        // Spawn sets m_fInitHUD: UpdateClientData resets the HUD.
        player.init_hud = true;
        player.hud.spawn(now);
        player.hud.precache(eng, ent, hooks);
        player.hud.client_hide_hud = -1;
        // Read again: the target of the spawn point may have killed the player.
        if player.not_killed {
            player.ammo_last = [-1; 32];
        } else {
            player.ammo = [0; 32];
            player.has_primary = false;
            player.has_nightvision = false;
            player.hud.hide_hud |= HIDEHUD_WEAPONS;
            crate::buy::commands::send_item_status(eng, ids, ent, player);
        }
        // m_pLastItem, m_fWeapon and m_pClientActiveItem.
        player.last = None;
        player.fweapon = false;
        player.client_active = None;
        // m_modelIndexPlayer = pev->modelindex.
        player.anim.model_index_player = eng.ent(ent).map_or(0, |v| v.modelindex);
        // The first blend record, so the engine poses the player's hitboxes before PostThink.
        push_blend(eng, &player.anim, ent);
    }
    night_vision_off(eng, ids, ent, players);
    if training {
        let recurse = players
            .get_mut(&ent)
            .is_some_and(|player| rules.training_player_spawn(player, eng, ent));
        if recurse {
            {
                let actors = &mut crate::actors::Actors {
                    players: &mut *players,
                    rules: &mut *rules,
                    ids,
                    hooks,
                };
                inventory::touch_game_player_equip(state, actors, eng, ent);
            }
            // SetPlayerModel(false). The generic model was set by training_player_spawn before the
            // map's game_player_equip touches.
            let (team, model) = players
                .get(&ent)
                .map_or((None, ModelName::Unassigned), |p| (p.team, p.model));
            let current = eng.info_key_value(ent, "model");
            death::set_player_model(eng, ent, &current, team, model, hooks);
            // CHalfLifeTraining::PlayerSpawn calls the whole CBasePlayer::Spawn, not only its
            // equipment section.
            spawn(eng, ids, ent, players, state, rules, hooks);
            if let Some(player) = players.get_mut(&ent) {
                player.hud.hide_hud |=
                    HIDEHUD_WEAPONS | HIDEHUD_HEALTH | HIDEHUD_TIMER | HIDEHUD_MONEY;
            }
        }
    } else {
        player_spawn(eng, ids, ent, players, state, rules, hooks);
    }
    // Under both rules: a target of the inner training Spawn may have cleared it.
    if let Some(player) = players.get_mut(&ent) {
        player.not_killed = true;
    }
    // PlayerSpawn can change the team before the outer Spawn reaches its TeamInfo and ScoreInfo
    // tail.
    let team_index = players.get(&ent).map_or(0, Player::team_index);
    crate::weapons::c4::set_progress_bar_time(eng, players, ids, ent, 0);
    // ResetMaxSpeed. A survivor may still hold a weapon that was zoomed in.
    if let Some(player) = players.get_mut(&ent) {
        let active = player.active;
        player.active_max_speed = active.map(|item| {
            let fov = crate::player::DEFAULT_FOV;
            base::hooked_max_speed(state, eng, hooks, item, fov)
        });
        reset_max_speed(eng, ent, player, rules, hooks);
    }
    // The VIP's armor and its hint, shown dead or not and whatever `_ah` says.
    if let Some(player) = players.get_mut(&ent).filter(|p| p.is_vip) {
        player.kevlar = ArmorType::VestHelm;
        if let Some(v) = eng.ent_mut(ent) {
            v.armorvalue = 200.0;
        }
        super::hint::hint_message_ex(
            hooks,
            eng,
            ent,
            player,
            "#Hint_you_are_the_vip",
            super::hint::HINT_DURATION,
            true,
            true,
        );
    }
    // SetScoreboardAttributes: the player's score state to every player.
    for (&dest, receiver) in &*players {
        let score = players.get(&ent).map_or(0, |p| {
            rules::score_state(eng, (ent, p), (dest, receiver.team_index()), hooks)
        });
        hud::score_attrib(eng, ids, MsgDest::One(dest), ent, score);
    }
    // TeamInfo to everyone.
    hud::team_info(eng, ids, MsgDest::All, ent, team_index);
    // Then UpdateLocation
    if let Some(player) = players.get_mut(&ent) {
        player.location.clear();
    }
    super::location::update(eng, ids, &state.bots, players, ent, true);
    // ScoreInfo to everyone.
    let (frags, deaths) = hud::frags_and_deaths(eng, players, ent);
    hud::score_info(
        eng,
        ids,
        MsgDest::All,
        ent,
        frags,
        deaths,
        u16::from(team_index),
    );
    // The name asked for while dead goes to the userinfo. The engine leaves the netname as it is
    // until the next userinfo change.
    if let Some(name) = players.get_mut(&ent).and_then(|p| p.new_name.take()) {
        if eng.info_key_value(ent, "name") != name {
            eng.set_client_key_value(ent, "name", &name);
        }
    }
    // A bot gets none: CBot::IsNetClient. Its FL_FAKECLIENT comes back after this.
    if players.get(&ent).is_some_and(|p| p.bot.is_none()) {
        super::observer::send_screen_fade(eng, ids, ent, SPAWN_FADE);
    }
    // SyncRoundTimer.
    if let Some(player) = players.get_mut(&ent) {
        rules.sync_round_timer(eng, ids, &mut player.hud, ent, state);
    }
    state.bots.on_player_event(
        hooks,
        eng,
        ent,
        Deed::Silent {
            event: crate::bots::events::event::PLAYER_SPAWNED,
            other: None,
        },
    );
    let actors = &mut crate::actors::Actors {
        players,
        rules,
        ids,
        hooks,
    };
    if actors.players.get(&ent).is_some_and(|p| !p.just_connected) {
        crate::fire::fire_targets(
            state,
            actors,
            eng,
            "game_playerspawn",
            Some(ent),
            Some(ent),
            crate::kind::UseType::Toggle,
        );
    }
    // CBot::Spawn, which calls the one of the player first.
    crate::bots::body::spawn(state, actors, eng, ent);
}

/// The spawned player gets his equipment. A player that did not get into the game yet, and that
/// a new round spawns, gets none.
fn player_spawn(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    hooks
        .rules_player_spawn
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            player_spawn_port(eng, ids, ent, players, state, rules, hooks)
        });
}

fn player_spawn_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    if players.get(&ent).is_some_and(|p| p.just_connected) {
        return;
    }
    // PlayerSpawn sets the suit bit before OnSpawnEquip, which is what lets CheckSuitUpdate ping
    // the geiger counter.
    if let Some(v) = eng.ent_mut(ent) {
        v.weapons |= WEAPON_SUIT_BIT;
    }
    // The spawn takes the best weapon in hand, whatever the client's setting is.
    let auto_switch = players
        .get_mut(&ent)
        .map(|p| std::mem::replace(&mut p.auto_wep_switch, 1));
    // PlayerSpawn: OnSpawnEquip gives the default items to a player that was not alive. Its
    // RemoveAllItems sends the HUD block and the client data.
    {
        let actors = &mut crate::actors::Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks,
        };
        inventory::on_spawn_equip(state, actors, eng, ent);
    }
    // SetPlayerModel(false): the userinfo model follows the player's team and appearance.
    let (team, model) = players
        .get(&ent)
        .map_or((None, ModelName::Unassigned), |p| (p.team, p.model));
    let current = eng.info_key_value(ent, "model");
    death::set_player_model(eng, ent, &current, team, model, hooks);
    if let Some(player) = players.get_mut(&ent) {
        player.auto_wep_switch = auto_switch.unwrap_or(1);
        let immunity = eng.cvar_get_float(CvarRef::Name("mp_respawn_immunitytime"));
        if immunity > 0.0 {
            super::protection::set(eng, ids, ent, player, immunity, hooks);
        }
    }
    if rules.has_random_defusers(eng) {
        crate::thighpack::remove_defuser(eng, players, ids, ent);
    }
}

/// What Spawn sends before it places the player: the physics keys, the view, the hidden
/// observer icons and the room type.
pub(super) fn announce_start(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
) {
    eng.set_physics_key_value(ent, "slj", "0");
    eng.set_physics_key_value(ent, "hl", "1");
    eng.set_view(ent, ent);
    // The observer C4 and defuser icons are hidden and their state cleared.
    let (hide_c4, hide_defuser) = players.get_mut(&ent).map_or((false, false), |p| {
        let c4 = p.observer_c4_state != 0;
        let defuser = p.observer_has_defuser;
        p.observer_c4_state = 0;
        p.observer_has_defuser = false;
        (c4, defuser)
    });
    if hide_c4 {
        hud::status_icon_hide(eng, MsgDest::One(ent), ids, "c4");
    }
    if hide_defuser {
        hud::status_icon_hide(eng, MsgDest::One(ent), ids, "defuser");
    }
    // SVC_ROOMTYPE: the room_type cvar as an int, sent as a short.
    let room_type = eng.cvar_get_float(CvarRef::Name("room_type")) as i32 as i16;
    eng.message(MsgDest::One(ent), SVC_ROOMTYPE, &room_type.to_le_bytes());
}

/// The night vision goes off for the player that spawns or dies, and for those who watch it
/// in-eye.
pub(crate) fn night_vision_off(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
) {
    let kind = ids.get(Msg::NVGToggle);
    eng.message(MsgDest::One(ent), kind, &[0]);
    if let Some(p) = players.get_mut(&ent) {
        p.night_vision_on = false;
    }
    for (&idx, p) in players.iter_mut() {
        if super::observer::is_observing_player(eng, idx, ent) {
            eng.message(MsgDest::One(idx), kind, &[0]);
            p.night_vision_on = false;
        }
    }
}

/// round_respawn: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn round_respawn(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    hooks
        .round_respawn
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            round_respawn_port(eng, ids, a_player, players, state, rules, hooks)
        })
}

/// The player spawns again for the new round, unless it is in the appearance menu. A killer of
/// a teammate kills itself right after with mp_tkpunish.
fn round_respawn_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    players: &mut BTreeMap<u16, Player>,
    state: &mut GameState,
    rules: &mut Rules,
    hooks: &CombatHooks,
) {
    let tkpunish = eng.cvar_get_float(gs_hooks::surface::CvarRef::Name("mp_tkpunish")) != 0.0;
    if let Some(player) = players.get_mut(&ent) {
        player.can_switch_observer_modes = true;
        if player.just_killed_teammate && tkpunish {
            player.punished_for_tk = true;
            player.just_killed_teammate = false;
        }
    }
    let is_choosing = |p: &Player| p.menu == Menu::ChooseAppearance;
    if !players.get(&ent).is_some_and(is_choosing) {
        spawn(eng, ids, ent, players, state, rules, hooks);
        // The think is cleared after the respawn.
        if let Some(v) = eng.ent_mut(ent) {
            v.button = 0;
            v.nextthink = -1.0;
        }
    }
    // A grenade in hand is drawn again.
    if let Some(player) = players.get_mut(&ent) {
        let active = player.active;
        let grenade = active.filter(|&item| {
            state
                .weapons
                .get(item)
                .is_some_and(|w| questions::item_slot(hooks, eng, state, item, w.id) == 4)
        });
        if let Some(item) = grenade {
            inventory::switch_weapon(state, eng, rules, ent, player, item, hooks);
        }
        player.location.clear();
    }
    let punished = players.get(&ent).is_some_and(|p| p.punished_for_tk);
    if punished && eng.ent(ent).is_some_and(|v| v.health > 0.0) {
        let mut actors = crate::actors::Actors {
            players,
            rules,
            ids,
            hooks,
        };
        crate::combat::killed::kill(state, &mut actors, eng, ent);
    }
    // CCSBot::RoundRespawn.
    crate::bots::voice::end_voice_feedback(eng, ids, players, ent);
}

/// An edict that is no player slot gets the speed too, after a console line.
pub(crate) fn set_client_maxspeed(eng: &mut dyn EngineApi, ent: u16, speed: f32) {
    eng.set_client_maxspeed(ent, speed);
}

/// The maxspeed of a player with no item in hand: ResetMaxSpeed's default.
const NO_ITEM_MAXSPEED: f32 = 240.0;

/// An observer is 900, a frozen player 1, and otherwise
/// the GetMaxSpeed of the active item (240 with none); a VIP is 227.
pub(crate) fn reset_max_speed(
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &Player,
    rules: &Rules,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .reset_max_speed
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            max_speed_reset(eng, ent, player, rules);
        })
}

fn max_speed_reset(eng: &mut dyn EngineApi, ent: u16, player: &Player, rules: &Rules) {
    let maxspeed = if eng.ent(ent).is_some_and(|v| v.iuser1 != OBS_NONE) {
        OBSERVER_MAXSPEED
    } else if rules.is_multiplayer() && rules.freeze_period {
        FREEZE_MAXSPEED
    } else if player.is_vip {
        227.0
    } else {
        player.active_max_speed.unwrap_or(NO_ITEM_MAXSPEED)
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.maxspeed = maxspeed;
    }
}
