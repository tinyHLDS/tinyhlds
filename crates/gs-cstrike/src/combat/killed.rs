//! Killed: what happens to a player whose health drops to 0 or below.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::bots::News;
use crate::combat::damage::HITGROUP_GENERIC;
use crate::combat::flash::screen_fade_body;
use crate::combat::trace_attack::HITGROUP_HEAD;
use crate::consts::{
    ATTN_NORM, CHAN_AUTO, CHAN_WEAPON, DAMAGE_NO, DEAD_DYING, EF_DIMLIGHT, EF_NODRAW, FL_ONGROUND,
    HITGROUP_SHIELD_DISABLED, IN_ATTACK, MOVETYPE_TOSS, PITCH_NORM, SOLID_NOT, VOL_NORM,
};
use crate::entity::GameState;
use crate::grenade;
use crate::multiplay::death;
use crate::player::anim::{forward_of, set_animation, Hit, PlayerAnim, Throw};
use crate::player::hint::{self, DHF_SPEC_DUCK};
use crate::player::hud;
use crate::player::usermsg::Msg;
use crate::player::{Joining, OBS_CHASE_FREE, OBS_NONE};
use crate::rules::score_state;
use crate::toggle::length_f64;
use crate::weaponbox;
use crate::weapons::WeaponId;

/// FADETOBLACK_STAY and FADETOBLACK_AT_DYING.
const FADETOBLACK_STAY: i32 = 1;
const FADETOBLACK_AT_DYING: i32 = 2;
/// FFADE_OUT and FFADE_STAYOUT.
const FFADE_OUT: u16 = 0x0001;
const FFADE_STAYOUT: u16 = 0x0004;

/// The gib choice CBaseMonster::KilledInflicted and CBaseEntity::Killed take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gib {
    Normal,
    Always,
    Never,
}

/// GIB_PLAYER_THRESHOLD: a player below this health is gibbed.
const GIB_PLAYER_THRESHOLD: f32 = -9000.0;

/// The `gib` a Combat `killed` hook sees: GIB_NORMAL 0, GIB_NEVER 1, GIB_ALWAYS 2 (the original
/// game).
fn gib_code(gib: Gib) -> i32 {
    match gib {
        Gib::Normal => 0,
        Gib::Never => 1,
        Gib::Always => 2,
    }
}

/// The Killed of `victim`: the Combat `killed` chain runs around `killed_port`, so a handler
/// sees the victim, the inflictor (None for the world) and the attacker, and a suicide
/// (`kill`, which passes no inflictor) runs it once too.
pub(crate) fn killed(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: Option<u16>,
    attacker: u16,
    gib: Gib,
) {
    let hooks = actors.hooks;
    crate::bots::body::killed(state, actors, eng, victim, attacker);
    hooks.killed.dispatch(
        &mut (),
        eng,
        victim,
        inflictor,
        attacker,
        gib_code(gib),
        |_, eng, victim, inflictor, attacker, gib| {
            killed_port(
                state,
                actors,
                eng,
                victim,
                inflictor,
                attacker,
                gib_from(gib),
            );
        },
    );
}

/// The `Gib` of a `gib` code a handler left in the args. An unknown code is GIB_NORMAL.
fn gib_from(code: i32) -> Gib {
    match code {
        1 => Gib::Never,
        2 => Gib::Always,
        _ => Gib::Normal,
    }
}

/// with the grenade switch of CBasePlayer::Killed around it. A held HE, flash or smoke grenade with
/// the attack button down and its ammo not zero is thrown from the eyes with a 1.5-second fuse,
/// through ThrowGrenade. The velocity is the player's angles, as the game passes pev->angles. Then
/// one grenade of the ammo goes and m_flStartThrow is cleared.
fn throw_held_grenade(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
) {
    let Some(player) = actors.players.get(&victim) else {
        return;
    };
    let Some(w) = player.active.and_then(|item| state.weapons.get(item)) else {
        return;
    };
    let (item, id) = (player.active, w.id);
    if w.owner.is_none()
        || !matches!(
            id,
            WeaponId::HeGrenade | WeaponId::Flashbang | WeaponId::SmokeGrenade
        )
    {
        return;
    }
    let index = item.map_or(-1, |item| {
        questions::primary_ammo_index(actors.hooks, eng, state, item)
    });
    let Some((button, origin, view_ofs, angles)) = eng
        .ent(victim)
        .map(|v| (v.button, v.origin, v.view_ofs, v.angles))
    else {
        return;
    };
    let slot = usize::try_from(index)
        .ok()
        .filter(|&i| i < player.ammo.len());
    let ammo = slot.map_or(0, |i| player.ammo[i]);
    if button & IN_ATTACK == 0 || ammo == 0 {
        return;
    }
    let team = player.team_index();
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let usevent = state.weapon_precache[id as usize].events[0];
    let Some(item_id) = item else {
        return;
    };
    let usevent = if id == WeaponId::Flashbang {
        0
    } else {
        usevent
    };
    grenade::throw_grenade(
        state,
        eng,
        actors.hooks,
        victim,
        item_id,
        src,
        angles,
        1.5,
        usevent,
        team,
    );
    if let (Some(player), Some(i)) = (actors.players.get_mut(&victim), slot) {
        player.ammo[i] -= 1;
    }
    if let Some(w) = item.and_then(|item| state.weapons.get_mut(item)) {
        w.start_throw = 0.0;
    }
}

/// For a player whose health is 0 or below. `inflictor` is pevInflictor, which is None where the
/// game passes a null one: CBasePlayer::Kill has none (KilledInflicted, sets g_pevLastInflictor
/// only for a hit). `attacker` is pevAttacker. The world is edict 0.
///
/// Not ported: the career block (its killer-has-shield lines, only feed TheCareerTasks, so a
/// multiplayer kill is the same with or without the killer's shield). CSoundEnt::InsertSound is
/// left out on purpose: nothing reads the sound pool, whose ActiveList is NOXREF.
fn killed_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: Option<u16>,
    attacker: u16,
    gib: Gib,
) {
    let ids = actors.ids;
    let Some(player) = actors.players.get_mut(&victim) else {
        return;
    };
    // m_canSwitchObserverModes = false.
    player.can_switch_observer_modes = false;
    if player.last_hit_group == HITGROUP_HEAD {
        player.anim.headshot_killed = true;
    }
    // pKiller of CCSBot::OnEvent: a player, or none
    let killer = Some(attacker).filter(|a| actors.players.contains_key(a));
    crate::bots::tell(state, actors, eng, News::PlayerDied { victim, killer });
    crate::hostage::death_event(state, actors, eng, victim, true);
    // A bomb death skips PlayerKilled (no DeathMsg, score or kill log).
    if !player_killed_by_bomb(actors, victim) {
        if actors.rules.is_multiplayer() {
            death::player_killed(state, actors, eng, victim, attacker, inflictor);
        } else {
            // CHalfLifeTraining::PlayerKilled only restores the victim's view and runs this
            // map target; it neither scores nor sends a DeathMsg.
            eng.set_view(victim, victim);
            crate::fire::fire_targets(
                state,
                actors,
                eng,
                "game_playerdie",
                Some(victim),
                Some(victim),
                crate::kind::UseType::Toggle,
            );
        }
    }

    crate::player::spawn::night_vision_off(eng, ids, victim, actors.players);
    // Those who watch the victim look for another target at once.
    for observer in actors.players.values_mut() {
        if observer.observer_target == Some(victim) {
            observer.next_follow_time = 0.0;
        }
    }
    // DetachTank. The sound pool entry is not reset (see above).
    crate::tank::detach_tank(
        state,
        actors.players,
        actors.rules,
        eng,
        victim,
        actors.hooks,
    );

    let Some(player) = actors.players.get_mut(&victim) else {
        return;
    };
    let hit = Hit {
        group: player.last_hit_group,
        killed_by_bomb: player.anim.killed_by_bomb,
        killed_by_grenade: player.anim.killed_by_grenade,
        blast_vector: player.anim.blast_vector,
        ..Hit::default()
    };
    set_animation(
        &mut state.bots,
        eng,
        &mut player.anim,
        victim,
        PlayerAnim::Die,
        &hit,
        actors.hooks,
    );
    let model_index = player.anim.model_index_player;
    let throw = player.anim.throw_direction;
    let blast = player.anim.blast_vector;
    throw_held_grenade(state, actors, eng, victim);
    if let Some(v) = eng.ent_mut(victim) {
        v.modelindex = model_index;
        v.deadflag = DEAD_DYING;
        v.movetype = MOVETYPE_TOSS;
        v.takedamage = DAMAGE_NO;
        v.gamestate = HITGROUP_SHIELD_DISABLED;
        v.flags &= !FL_ONGROUND;
        // FlashlightTurnOff's effect bit.
        v.effects &= !EF_DIMLIGHT;
    }
    // m_bShieldDrawn = false, between the gamestate and the flags.
    if let Some(player) = actors.players.get_mut(&victim) {
        player.shield_drawn = false;
    }

    // The game additions fade switch on (int)mp_fadetoblack: STAY fades the screen out and keeps it
    // out, AT_DYING chases the attacker and fades out, and any other value only chases. The fades
    // last the death sequence plus mp_dying_time.
    let mode = eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) as i32;
    let dying = f64::from(eng.cvar_get_float(CvarRef::Name("mp_dying_time")));
    let dying = (crate::player::anim::sequence_duration(eng, victim) + dying) as f32;
    if mode != FADETOBLACK_STAY {
        if let Some(v) = eng.ent_mut(victim) {
            v.iuser1 = OBS_CHASE_FREE;
            v.iuser2 = i32::from(victim);
            v.iuser3 = i32::from(attacker);
        }
        // m_hObserverTarget = UTIL_PlayerByIndexSafe(pev->iuser3). A non-player attacker
        // (world, entity) leaves the handle empty.
        let killer = actors.players.contains_key(&attacker).then_some(attacker);
        if let Some(player) = actors.players.get_mut(&victim) {
            player.observer_target = killer;
        }
        eng.message(MsgDest::One(victim), ids.get(Msg::ADStop), &[]);
    }
    if mode == FADETOBLACK_STAY || mode == FADETOBLACK_AT_DYING {
        let flags = if mode == FADETOBLACK_STAY {
            FFADE_OUT | FFADE_STAYOUT
        } else {
            FFADE_OUT
        };
        // UTIL_ScreenFadeWrite sends only to a client that is not a bot.
        if crate::questions::is_net_client(actors.hooks, eng, victim) {
            let body = screen_fade_body([0; 3], 0.8, dying, 255, flags);
            eng.message(MsgDest::One(victim), ids.get(Msg::ScreenFade), &body);
        }
    }

    // SetScoreboardAttributes: the victim's score state to every player.
    for (&viewer, receiver) in &*actors.players {
        let victim_state = actors.players.get(&victim).map_or(0, |p| {
            score_state(
                eng,
                (victim, p),
                (viewer, receiver.team_index()),
                actors.hooks,
            )
        });
        hud::score_attrib(eng, ids, MsgDest::One(viewer), victim, victim_state);
    }

    throw_body(eng, victim, attacker, throw, blast);
    if let Some(player) = actors.players.get_mut(&victim) {
        player.anim.throw_direction = Throw::Nothing;
        player.hud.client_health = 0;
        player.hud.fov = 0;
        player.hud.client_fov = 0;
    }
    if let Some(v) = eng.ent_mut(victim) {
        v.fov = 0.0;
    }
    eng.message(MsgDest::One(victim), ids.get(Msg::Health), &[0]);
    eng.message(
        MsgDest::One(victim),
        ids.get(Msg::CurWeapon),
        &[0, 0xff, 0xff],
    );
    eng.message(MsgDest::One(victim), ids.get(Msg::SetFOV), &[0]);

    if actors.rules.is_multiplayer() {
        actors
            .rules
            .check_win_conditions(eng, ids, actors.players, actors.hooks);
    } else {
        crate::multiplay::check_training_win_conditions(state, actors, eng);
    }
    if let Some(player) = actors.players.get_mut(&victim) {
        player.not_killed = false;
    }

    // The bomb drop, whose progress bar DropPlayerItem clears, or the defuser drop, where
    // RemoveDefuser ends the defusing.
    if actors.players.get(&victim).is_some_and(|p| p.has_c4) {
        weaponbox::drop_player_item(
            state,
            eng,
            ids,
            actors.rules,
            actors.players,
            victim,
            "weapon_c4",
            actors.hooks,
        );
    } else if actors.players.get(&victim).is_some_and(|p| p.has_defuser) {
        crate::thighpack::remove_defuser(eng, actors.players, ids, victim);
        let origin = eng.ent(victim).map_or([0.0; 3], |v| v.origin);
        crate::thighpack::spawn_defuser(state, eng, origin, Some(victim));
    }
    // BuyZoneIcon_Clear: the icon, then an open buy menu closes.
    crate::buy::buy_zone_icon_clear(eng, actors, victim);
    // OnKilled
    let delay = eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.forcerespawn));
    if let Some(player) = actors.players.get_mut(&victim) {
        if delay > 0.0 {
            player.respawn_at = Some(eng.time() + delay);
        }
        crate::player::protection::end(eng, ids, victim, player, actors.hooks);
    }

    let now = eng.time();
    let health = eng.ent(victim).map_or(0.0, |v| v.health);
    // SetThink(PlayerDeathThink), then the 0.1 s think, the solid clear, and the team-kill
    // punishment hint and reset.
    if let Some(player) = actors.players.get_mut(&victim) {
        player.death_think = true;
        if player.punished_for_tk {
            player.punished_for_tk = false;
            hint::hint_message_ex(
                actors.hooks,
                eng,
                victim,
                player,
                "#Hint_cannot_play_because_tk",
                hint::HINT_DURATION,
                true,
                true,
            );
        }
    }
    if let Some(v) = eng.ent_mut(victim) {
        v.nextthink = now + 0.1;
        v.solid = SOLID_NOT;
    }
    if should_gib(gib, health) {
        // The gib path: GibMonster with its sound, then the no-draw flag, with no second win
        // check and no death sound.
        eng.emit_sound(
            victim,
            CHAN_WEAPON,
            "common/bodysplat.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        crate::gib::gib_monster(actors.hooks, state, eng, victim);
        if let Some(v) = eng.ent_mut(victim) {
            v.effects |= EF_NODRAW;
        }
        return;
    }

    death_sound(eng, victim, actors.hooks);
    if let Some(v) = eng.ent_mut(victim) {
        v.angles[0] = 0.0;
        v.angles[2] = 0.0;
    }
    if let Some(player) = actors.players.get_mut(&victim) {
        if player.display_history & DHF_SPEC_DUCK == 0 {
            hint::hint_message_ex(
                actors.hooks,
                eng,
                victim,
                player,
                "#Spec_Duck",
                hint::HINT_DURATION,
                true,
                true,
            );
            player.display_history |= DHF_SPEC_DUCK;
        }
    }
}

/// GIB_ALWAYS gibs, and so does a health below
/// GIB_PLAYER_THRESHOLD unless the gib is GIB_NEVER.
fn should_gib(gib: Gib, health: f32) -> bool {
    match gib {
        Gib::Always => true,
        Gib::Never => false,
        Gib::Normal => health < GIB_PLAYER_THRESHOLD,
    }
}

/// The throw of a killed player: the velocity the throw direction gives, and no new facing.
fn throw_body(eng: &mut dyn EngineApi, victim: u16, attacker: u16, throw: Throw, blast: [f32; 3]) {
    if throw == Throw::Nothing {
        return;
    }
    let angles = eng.ent(victim).map_or([0.0; 3], |v| v.angles);
    let mut velocity = eng.ent(victim).map_or([0.0; 3], |v| v.velocity);
    let attacker_is_player = eng.ent(attacker).is_some_and(|a| a.classname == "player");
    let attacker_angles = eng.ent(attacker).map_or([0.0; 3], |a| a.angles);
    match throw {
        Throw::Forward => {
            let fwd = forward_of(angles);
            let speed = eng.random_float(100.0, 200.0);
            velocity = [
                (f64::from(fwd[0]) * speed) as f32,
                (f64::from(fwd[1]) * speed) as f32,
                eng.random_float(50.0, 100.0) as f32,
            ];
        }
        Throw::Backward => {
            let fwd = forward_of(angles);
            let speed = eng.random_float(-100.0, -200.0);
            velocity = [
                (f64::from(fwd[0]) * speed) as f32,
                (f64::from(fwd[1]) * speed) as f32,
                eng.random_float(50.0, 100.0) as f32,
            ];
        }
        Throw::HitVel => {
            if attacker_is_player {
                let fwd = forward_of(attacker_angles);
                let speed = eng.random_float(200.0, 300.0);
                velocity = [
                    (f64::from(fwd[0]) * speed) as f32,
                    (f64::from(fwd[1]) * speed) as f32,
                    eng.random_float(200.0, 300.0) as f32,
                ];
            }
        }
        Throw::HitVelMinusAirVel => {
            if attacker_is_player {
                let fwd = forward_of(attacker_angles);
                let speed = eng.random_float(200.0, 300.0);
                velocity = fwd.map(|c| (f64::from(c) * speed) as f32);
            }
        }
        // THROW_GRENADE, and THROW_BOMB: the blast vector scaled to its unit, then by 500 minus its
        // length (by a quarter of 2300 minus it for the bomb), and the z set from the length. The
        // x87 build keeps the inline Vector products in registers, so each component is rounded
        // once when it is stored (the bomb's velocities of a de_inferno trace, frame 4930, need
        // that).
        Throw::Grenade => {
            let len = length_f64(blast);
            velocity = blast.map(|c| (f64::from(c) * (1.0 / len) * (500.0 - len)) as f32);
            velocity[2] = ((350.0 - len) * 1.5) as f32;
        }
        Throw::Bomb => {
            let len = length_f64(blast);
            let scale = 2300.0 - len;
            velocity = blast.map(|c| (f64::from(c) * (1.0 / len) * scale * 0.25) as f32);
            velocity[2] = (scale / 2.75) as f32;
        }
        Throw::Nothing => {}
    }
    // The body does not turn to face the throw.
    if let Some(v) = eng.ent_mut(victim) {
        v.velocity = velocity;
    }
}

/// death_sound: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn death_sound(eng: &mut dyn EngineApi, ent: u16, hooks: &gs_hooks::CombatHooks) {
    hooks
        .death_sound
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            death_sound_port(eng, a_player)
        })
}

/// One of four death cries, picked by RANDOM_LONG(1, 4), on CHAN_AUTO so that it does not cut a
/// pain sound (the game fixes).
fn death_sound_port(eng: &mut dyn EngineApi, ent: u16) {
    let sample = match eng.random_long(1, 4) {
        1 => "player/die1.wav",
        2 => "player/die2.wav",
        3 => "player/die3.wav",
        _ => "player/death6.wav",
    };
    eng.emit_sound(ent, CHAN_AUTO, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// The suicide of player `ent`, which ClientKill calls. False, with nothing done, when the
/// player is observing (pev->iuser1 is not OBS_NONE) or is not joined. Otherwise the last hit
/// group is cleared, health is 0, and Killed runs with no inflictor and GIB_NEVER, so the death
/// message names the world. A VIP who kills itself makes m_iConsecutiveVIP 10, so the next
/// round picks another VIP.
pub(crate) fn kill(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    if eng.ent(ent).is_none_or(|v| v.iuser1 != OBS_NONE) {
        return false;
    }
    let Some(player) = actors.players.get_mut(&ent) else {
        return false;
    };
    if !matches!(player.joining, Joining::Joined) {
        return false;
    }
    player.last_hit_group = HITGROUP_GENERIC;
    if let Some(v) = eng.ent_mut(ent) {
        v.health = 0.0;
    }
    player.kill_stats.reset_all();
    killed(state, actors, eng, ent, None, ent, Gib::Never);
    actors.rules.vip_killed_self(ent);
    true
}

/// disappear: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn disappear(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .disappear
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            disappear_port(state, actors, eng, a_player)
        })
}

/// The VIP leaves through a safety zone: it is dying but not killed, so no death message, frag or
/// death count. The win check runs before m_bNotKilled is cleared. SetSuitUpdate is empty in CS.
fn disappear_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let ids = actors.ids;
    crate::tank::detach_tank(state, actors.players, actors.rules, eng, ent, actors.hooks);
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player.anim.sequence_finished = true;
    let model_index = player.anim.model_index_player;
    player.hud.client_health = 0;
    // SendFOV(0).
    player.hud.fov = 0;
    player.hud.client_fov = 0;
    if let Some(v) = eng.ent_mut(ent) {
        v.modelindex = model_index;
        v.view_ofs = [0.0, 0.0, -8.0];
        v.deadflag = DEAD_DYING;
        v.solid = SOLID_NOT;
        v.flags &= !FL_ONGROUND;
        v.effects &= !EF_DIMLIGHT;
        v.fov = 0.0;
    }
    eng.message(MsgDest::One(ent), ids.get(Msg::Health), &[0]);
    eng.message(MsgDest::One(ent), ids.get(Msg::CurWeapon), &[0, 0xff, 0xff]);
    eng.message(MsgDest::One(ent), ids.get(Msg::SetFOV), &[0]);

    actors
        .rules
        .check_win_conditions(eng, ids, actors.players, actors.hooks);
    if let Some(player) = actors.players.get_mut(&ent) {
        player.not_killed = false;
    }

    // The bomb drop, which ends the progress bar, or the defuser left as a kit.
    if actors.players.get(&ent).is_some_and(|p| p.has_c4) {
        weaponbox::drop_player_item(
            state,
            eng,
            ids,
            actors.rules,
            actors.players,
            ent,
            "weapon_c4",
            actors.hooks,
        );
    } else if actors.players.get(&ent).is_some_and(|p| p.has_defuser) {
        crate::thighpack::remove_defuser(eng, actors.players, ids, ent);
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        crate::thighpack::spawn_defuser(state, eng, origin, Some(ent));
    }
    // BuyZoneIcon_Clear: the icon, then an open buy menu closes.
    crate::buy::buy_zone_icon_clear(eng, actors, ent);

    // SetThink(PlayerDeathThink) with the 0.1 s think, then the angles.
    let now = eng.time();
    if let Some(player) = actors.players.get_mut(&ent) {
        player.death_think = true;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
        v.angles[0] = 0.0;
        v.angles[2] = 0.0;
    }
}

/// The name the death message shows. A player that kills another by hand shows its active
/// weapon, and one that killed itself so shows "world"; anything else shows the inflictor's
/// classname. A null inflictor (None) gives "world".
/// The first of the `weapon_`, `monster_` and `func_` prefixes is stripped, and "world" is the
/// default.
pub(crate) fn killer_weapon_name(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: Option<u16>,
    killer: u16,
) -> String {
    // Asked of a killer that is its own inflictor, after that test.
    let by_hand = inflictor == Some(killer) && killer != victim;
    let own = actors.players.contains_key(&killer)
        && eng
            .ent(killer)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    let by_player = by_hand && crate::questions::is_player(actors.hooks, eng, killer, own);
    let name = match inflictor {
        None => None,
        Some(inflictor)
            if inflictor == killer && killer == victim && actors.players.contains_key(&killer) =>
        {
            None
        }
        Some(inflictor) if by_player && inflictor == killer => actors
            .players
            .get(&killer)
            .and_then(|p| p.active)
            .and_then(|item| state.weapons.get(item))
            .and_then(|w| state.registry.info(w.id))
            .map(|info| info.name.to_string()),
        Some(inflictor) => eng.ent(inflictor).map(|v| v.classname.clone()),
    };
    let mut name = name.unwrap_or_else(|| "world".to_string());
    // Only the first matching prefix is cut.
    if let Some(rest) = ["weapon_", "monster_", "func_"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
    {
        name = rest.to_string();
    }
    name
}

/// `m_bKilledByBomb` of `victim`, set by the hit that killed it.
fn player_killed_by_bomb(actors: &Actors<'_>, victim: u16) -> bool {
    actors
        .players
        .get(&victim)
        .is_some_and(|p| p.anim.killed_by_bomb)
}
