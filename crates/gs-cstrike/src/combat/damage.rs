//! TakeDamage of a player: CBasePlayer::TakeDamage with the armor, the flinch and the pain it runs,
//! and the CBaseMonster::TakeDamage it ends in. The fall damage of PostThink is `fall_damage`
//! below.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, EntVars, MsgDest};

use crate::bots::events::Deed;

use crate::actors::Actors;
use crate::combat::killed::{self, Gib};
use crate::combat::trace_attack::{
    HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_LEFTARM, HITGROUP_LEFTLEG, HITGROUP_RIGHTARM,
    HITGROUP_RIGHTLEG, HITGROUP_SHIELD, HITGROUP_STOMACH,
};
use crate::consts::{
    ATTN_NORM, CHAN_VOICE, DAMAGE_NO, DMG_ALWAYSGIB, DMG_BLAST, DMG_BULLET, DMG_DROWN,
    DMG_EXPLOSION, DMG_FALL, DMG_NEVERGIB, DMG_PARALYZE, FL_DUCKING, FL_GODMODE, PITCH_NORM,
    VOL_NORM,
};
use crate::entity::GameState;
use crate::multiplay::death::{DRC_CMD_EVENT, SVC_DIRECTOR};
use crate::pathtrack::{direction, pushed, unit, unrounded};
use crate::player::anim::{set_animation, Hit as AnimHit, PlayerAnim};
use crate::player::hint::{self, DHF_FRIEND_INJURED};
use crate::player::hud::{text_msg_body, HUD_PRINTTALK};
use crate::player::usermsg::Msg;
use crate::player::{ArmorType, Player, FL_SPECTATOR};
use crate::rules::is_free_for_all;
use crate::toggle::length_f64;
use crate::weapons::WeaponId;

/// HITGROUP_GENERIC: a hit that names no body part.
pub(crate) const HITGROUP_GENERIC: i32 = 0;

/// ARMOR_RATIO and ARMOR_BONUS: the share of a hit the armor takes and the armor points one point
/// of damage costs.
const ARMOR_RATIO: f32 = 0.5;
const ARMOR_BONUS: f32 = 0.5;

/// MAX_PLAYER_SAFE_FALL_SPEED: the fall speed that does no damage.
pub(crate) const MAX_PLAYER_SAFE_FALL_SPEED: f32 = 500.0;

/// DAMAGE_FOR_FALL_SPEED: 100 damage over the speed between the safe and the fatal fall
/// (MAX_PLAYER_FATAL_FALL_SPEED, is 1100).
const DAMAGE_FOR_FALL_SPEED: f32 = 100.0 / (1100.0 - MAX_PLAYER_SAFE_FALL_SPEED);

/// The team attack warning is sent at most this often per attacker.
const TEAM_WARNING_INTERVAL: f32 = 0.6;

/// DRC_FLAG_FACEPLAYER.
const DRC_FLAG_FACEPLAYER: i32 = 1 << 7;

/// FlPlayerFallDamage under its chain: the damage is a float, as the caller stores it.
pub(crate) fn player_fall_damage(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    fall_velocity: f32,
) -> f32 {
    hooks
        .fplayer_fall_damage
        .dispatch(&mut (), eng, ent, |_, eng, _| {
            fall_damage(eng, fall_velocity) as f32
        })
}

/// The fall speed over the safe speed, scaled, or nothing with mp_falldamage 0.
pub(crate) fn fall_damage(eng: &dyn EngineApi, fall_velocity: f32) -> f64 {
    if eng.cvar_get_float(CvarRef::Name("mp_falldamage")) == 0.0 {
        return 0.0;
    }
    // The caller compares the product before it is rounded.
    let over = f64::from(fall_velocity) - f64::from(MAX_PLAYER_SAFE_FALL_SPEED);
    over * f64::from(DAMAGE_FOR_FALL_SPEED) * 1.25
}

/// `inflictor` and `attacker` are edict numbers; 0 is the null entity (eoNullEntity). Returns
/// whether the player took the damage.
///
/// The explosion and blast branch is `blast_take_damage`. The shield's armor ratio is applied here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn player_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    if !actors.players.contains_key(&victim) {
        return false;
    }
    // CCSBot::TakeDamage, which then calls this one
    crate::bots::body::take_damage(state, actors, eng, (victim, inflictor));
    crate::combat::multidamage::take_damage_chain(
        state, actors, eng, victim, inflictor, attacker, damage, bits,
    )
}

/// CBasePlayer::TakeDamage below its hook chain, for a victim that is a player.
#[allow(clippy::too_many_arguments)]
pub(crate) fn player_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    if eng.ent(victim).is_some_and(|v| v.flags & FL_GODMODE != 0) {
        return false;
    }
    let Some(player) = actors.players.get(&victim) else {
        return false;
    };
    // Asked before the protection test, as the original does.
    let protected = player.protection.is_active(eng.time());
    if (is_player(eng, actors, attacker) || bits & DMG_FALL != 0) && protected {
        return false;
    }
    let Some(player) = actors.players.get_mut(&victim) else {
        return false;
    };
    // A blast or a fall names no hit group.
    if bits & (DMG_EXPLOSION | DMG_BLAST | DMG_FALL) != 0 {
        player.last_hit_group = HITGROUP_GENERIC;
    } else if player.last_hit_group == HITGROUP_SHIELD && bits & DMG_BULLET != 0 {
        return false;
    }
    if bits & (DMG_EXPLOSION | DMG_BLAST) != 0 {
        return blast_take_damage(
            state, actors, eng, victim, inflictor, attacker, damage, bits,
        );
    }
    if !can_take_damage(actors, eng, victim, attacker)
        && eng.ent(inflictor).is_none_or(|v| v.classname != "grenade")
    {
        return false;
    }
    let own = is_alive(eng, victim);
    if !questions::is_alive(actors.hooks, eng, victim, own) {
        return false;
    }

    let mut damage = damage;
    let mut ratio = ARMOR_RATIO;
    if actors.players[&victim].is_vip {
        ratio *= 0.5;
    }
    let shield_ratio = if actors.players[&victim].has_shield() {
        0.2
    } else {
        0.0
    };
    // pAttack: the attacker when it is a player, and not the victim's own fall.
    let attack_by_player =
        is_player(eng, actors, attacker) && !(attacker == victim && bits & DMG_FALL != 0);
    // bTeamAttack: a teammate other than the victim.
    let mut team_attack = false;
    if attack_by_player {
        if is_teammate(eng, actors, victim, attacker) && attacker != victim {
            team_attack = true;
            injure_teammate_hint(eng, actors, attacker);
            warn_team_attack(eng, actors, victim, attacker);
            // the game additions: bullets hurt teammates less, and the damage to oneself is kept.
            let name = if bits & DMG_BULLET != 0 {
                "ff_damage_reduction_bullets"
            } else {
                "ff_damage_reduction_other"
            };
            damage *= ff_reduction(eng, name);
        }
        let active_item = actors.players[&attacker].active.is_some();
        let gun = active_gun(state, actors, attacker);
        if active_item {
            // The original adds the shield ratio for every active item, including one with no
            // gun-ratio switch case.
            ratio += shield_ratio;
            if let Some(multiplier) = gun.and_then(gun_ratio) {
                // The original constants are doubles: the product is double, stored back to float.
                ratio = (f64::from(ratio) * multiplier) as f32;
            }
        }
        let group = actors.players[&victim].last_hit_group;
        let ducking = eng.ent(victim).is_some_and(|v| v.flags & FL_DUCKING != 0);
        if !should_do_large_flinch(group, gun, ducking) {
            take_damage_impulse(eng, actors, victim, attacker, 0.0, 0.5);
            let line = if group == HITGROUP_HEAD { 60.0 } else { 20.0 };
            if let Some(player) = actors.players.get_mut(&victim) {
                player.anim.high_damage = damage > line;
            }
            flinch(state, eng, actors, victim, PlayerAnim::Flinch, group);
        } else {
            let speed = eng.ent(victim).map_or(0.0, |v| length_f64(v.velocity));
            if speed < 300.0 {
                let knockback = eng.cvar_get_float(CvarRef::Name("mp_knockback"));
                take_damage_impulse(eng, actors, victim, attacker, knockback, 0.65);
            }
            flinch(state, eng, actors, victim, PlayerAnim::LargeFlinch, group);
        }
    }

    // Armor doesn't protect against fall or drown damage.
    let (group, kevlar) = {
        let player = &actors.players[&victim];
        (player.last_hit_group, player.kevlar)
    };
    let armorvalue = eng.ent(victim).map_or(0.0, |v| v.armorvalue);
    // armorHit, the int LogAttack logs: the whole armor share when it runs out, else the int of the
    // old armor less the new.
    let mut armor_hit = 0;
    let armored =
        if bits & (DMG_DROWN | DMG_FALL) == 0 && armorvalue != 0.0 && is_armored(kevlar, group) {
            // flNew and flArmor stay in x87 registers: f64 until flDamage and the armor store.
            let mut new = f64::from(ratio) * f64::from(damage);
            let mut armor = (f64::from(damage) - new) * f64::from(ARMOR_BONUS);
            let remaining = if armor > f64::from(armorvalue) {
                armor_hit = armor as i32;
                armor = f64::from(armorvalue) * (1.0 / f64::from(ARMOR_BONUS));
                new = f64::from(damage) - armor;
                0.0
            } else {
                if armor < 0.0 {
                    armor = 1.0;
                }
                let remaining = f64::from(armorvalue) - armor;
                armor_hit = (f64::from(armorvalue as i32) - remaining) as i32;
                remaining as f32
            };
            damage = new as f32;
            if let Some(v) = eng.ent_mut(victim) {
                v.armorvalue = remaining;
            }
            if remaining <= 0.0 {
                if let Some(player) = actors.players.get_mut(&victim) {
                    player.kevlar = ArmorType::None;
                }
            }
            true
        } else {
            false
        };
    let kevlar_now = actors.players[&victim].kevlar;
    pain(eng, victim, kevlar_now, group, armored, actors.hooks);

    // The float damage goes to LogAttack's int parameters.
    if attack_by_player {
        let hit = Hit {
            team_attack,
            health_hit: damage as i32,
            armor_hit,
            damage,
        };
        log_attack(state, actors, eng, victim, inflictor, attacker, hit);
    }

    let took = monster_take_damage(
        state,
        actors,
        eng,
        victim,
        inflictor,
        attacker,
        damage as i32,
        bits,
    );

    if took {
        state.bots.on_player_event(
            actors.hooks,
            eng,
            victim,
            Deed::Silent {
                event: crate::bots::events::event::PLAYER_TOOK_DAMAGE,
                other: Some(attacker),
            },
        );
        if attack_by_player {
            record_damage(actors, eng, victim, attacker, damage, None);
        }
    }
    // The same countdown reset as the blast path.
    reset_time_based_countdown(actors, victim, bits);
    damage_spectator_messages(actors, eng, victim, inflictor);
    // Damage that only drowns on land shows no drown picture.
    let bits = match eng.ent(victim).map_or(0, |v| v.waterlevel) {
        0 => bits & !DMG_DROWN,
        _ => bits,
    };
    if let Some(player) = actors.players.get_mut(&victim) {
        player.hud.hud_damage = -1;
        // Unlike the blast branch, this returns only after this record.
        player.hud.damage_type |= bits;
    }
    took
}

/// The time-based countdown reset after a TakeDamage: each time-based type the damage carries
/// restarts its count.
fn reset_time_based_countdown(actors: &mut Actors<'_>, victim: u16, bits: i32) {
    if let Some(player) = actors.players.get_mut(&victim) {
        for (i, count) in player.time_based_damage.iter_mut().enumerate() {
            if bits & (DMG_PARALYZE << i) != 0 {
                *count = 0;
            }
        }
    }
}

/// Sends the damage event to the director, the target health to HLTV, and that health to every
/// player following the victim.
fn damage_spectator_messages(
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
) {
    let health = eng.ent(victim).map_or(0.0, |v| v.health).max(0.0) as i32;

    let mut director = [9, DRC_CMD_EVENT, 0, 0, 0, 0, 0, 0, 0, 0];
    director[2..4].copy_from_slice(&(victim as i16).to_le_bytes());
    director[4..6].copy_from_slice(&(inflictor as i16).to_le_bytes());
    director[6..].copy_from_slice(&5i32.to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &director);

    eng.message(
        MsgDest::Spec,
        actors.ids.get(Msg::HLTV),
        &[victim as u8, (health | DRC_FLAG_FACEPLAYER) as u8],
    );

    for (&observer, player) in actors.players.iter() {
        if player.observer_target == Some(victim) && eng.ent(observer).is_some() {
            eng.message(
                MsgDest::One(observer),
                actors.ids.get(Msg::SpecHealth),
                &[health as u8],
            );
        }
    }
}

/// The explosion and blast branch. A grenade's blast on a teammate does nothing unless
/// mp_friendlyfire is on, but a thrower still hurts itself. The armor takes its share by the
/// blast's own rule, which does not divide by ARMOR_BONUS when the armor runs out. A blast that
/// kills sets the bomb or grenade flag the death throw reads, then LogAttack writes the
/// mp_logdetail line.
#[allow(clippy::too_many_arguments)]
fn blast_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    // A dead player takes no blast.
    let own = is_alive(eng, victim);
    if !questions::is_alive(actors.hooks, eng, victim, own) {
        return false;
    }
    let mut damage = damage;

    // A grenade's blast on a teammate. With mp_friendlyfire off only the thrower is let through.
    // The team is the thrower's m_iTeam, kept by ShootTimed2. pAttack is set for a grenade only,
    // and bTeamAttack with mp_friendlyfire on.
    let mut attack_by_player = false;
    let mut team_attack = false;
    if bits & DMG_EXPLOSION != 0 && eng.ent(inflictor).is_some_and(|v| v.classname == "grenade") {
        attack_by_player = actors.players.contains_key(&attacker);
        if let Some(team) = state.grenades.get(&inflictor).map(|g| g.team) {
            let victim_team = actors.players[&victim].team_index();
            let friendly_fire = eng.cvar_get_float(CvarRef::Name("mp_friendlyfire")) != 0.0;
            // the game additions: no teammates in free for all, and the thrower's own blast and a
            // teammate's are scaled.
            let free_for_all = eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0;
            if !free_for_all && team == victim_team {
                if friendly_fire {
                    team_attack = true;
                    damage *= ff_reduction(
                        eng,
                        if attacker == victim {
                            "ff_damage_reduction_grenade_self"
                        } else {
                            "ff_damage_reduction_grenade"
                        },
                    );
                } else if attacker == victim {
                    damage *= ff_reduction(eng, "ff_damage_reduction_grenade_self");
                } else {
                    return false;
                }
            }
        }
    }

    // M_vBlastVector is the victim's origin minus the inflictor's, unless the inflictor is the null
    // entity.
    if inflictor != 0 {
        let blast = match (eng.ent(victim), eng.ent(inflictor)) {
            (Some(v), Some(i)) => Some([0, 1, 2].map(|k| v.origin[k] - i.origin[k])),
            _ => None,
        };
        if let (Some(blast), Some(player)) = (blast, actors.players.get_mut(&victim)) {
            player.anim.blast_vector = blast;
        }
    }

    // The armor takes its share. flNew and flArmor are real_t (float) locals that the x87 build
    // keeps in registers, so they stay in f64 until stored: flDamage (a float reference) and
    // pev->armorvalue round once. The armor runs out at the overflow branch.
    let group = actors.players[&victim].last_hit_group;
    let kevlar = actors.players[&victim].kevlar;
    let armorvalue = eng.ent(victim).map_or(0.0, |v| v.armorvalue);
    let armored = armorvalue != 0.0 && is_armored(kevlar, group);
    let mut armor_hit = 0;
    if armored {
        let ratio = if actors.players[&victim].is_vip {
            ARMOR_RATIO * 0.5
        } else {
            ARMOR_RATIO
        };
        let mut new = f64::from(ratio) * f64::from(damage);
        let mut armor = (f64::from(damage) - new) * f64::from(ARMOR_BONUS);
        let remaining = if armor > f64::from(armorvalue) {
            new = f64::from(damage) - f64::from(armorvalue);
            armor_hit = armor as i32;
            0.0
        } else {
            if armor < 0.0 {
                armor = 1.0;
            }
            let remaining = f64::from(armorvalue) - armor;
            armor_hit = (f64::from(armorvalue as i32) - remaining) as i32;
            remaining as f32
        };
        let new = new as f32;
        damage = new;
        if let Some(v) = eng.ent_mut(victim) {
            v.armorvalue = remaining;
        }
        if remaining <= 0.0 {
            if let Some(player) = actors.players.get_mut(&victim) {
                player.kevlar = ArmorType::None;
            }
        }
    }

    // The sound of the hit, armored or not.
    let kevlar_now = actors.players[&victim].kevlar;
    pain(eng, victim, kevlar_now, group, armored, actors.hooks);

    // A blow that leaves the player alive flinches and sounds again. One that kills sets the flag
    // the death throw reads (the bomb first).
    let health = eng.ent(victim).map_or(0.0, |v| v.health);
    if health > damage {
        flinch(state, eng, actors, victim, PlayerAnim::Flinch, group);
        pain(eng, victim, kevlar_now, group, false, actors.hooks);
    } else if let Some(player) = actors.players.get_mut(&victim) {
        if bits & DMG_BLAST != 0 {
            player.anim.killed_by_bomb = true;
        } else if bits & DMG_EXPLOSION != 0 {
            player.anim.killed_by_grenade = true;
        }
    }
    if attack_by_player {
        let hit = Hit {
            team_attack,
            health_hit: damage as i32,
            armor_hit,
            damage,
        };
        log_attack(state, actors, eng, victim, inflictor, attacker, hit);
    }

    // The int of the damage goes to CBaseMonster::TakeDamage, which kills at 0.
    let took = monster_take_damage(
        state,
        actors,
        eng,
        victim,
        inflictor,
        attacker,
        damage as i32,
        bits,
    );

    if took {
        state.bots.on_player_event(
            actors.hooks,
            eng,
            victim,
            Deed::Silent {
                event: crate::bots::events::event::PLAYER_TOOK_DAMAGE,
                other: Some(attacker),
            },
        );
        if attack_by_player {
            record_damage(actors, eng, victim, attacker, damage, None);
        }
    }
    // The time-based countdown of each type this damage carries restarts.
    reset_time_based_countdown(actors, victim, bits);
    damage_spectator_messages(actors, eng, victim, inflictor);
    took
}

/// The hit LogAttack logs: bTeamAttack, int(flDamage), armorHit, and the float damage the
/// new health is cut from.
struct Hit {
    team_attack: bool,
    health_hit: i32,
    armor_hit: i32,
    damage: f32,
}

/// The "attacked" log line of a player's hit on a player, with mp_logdetail's bit 1 for an
/// enemy and bit 2 for a teammate. The new health is the int of `pev->health - flDamage`, the
/// new armor the int of `pev->armorvalue`, both read before CBaseMonster::TakeDamage.
fn log_attack(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    hit: Hit,
) {
    let detail = eng.cvar_get_float(CvarRef::Name("mp_logdetail")) as i32;
    if detail == 0 {
        return;
    }
    let (Some(a), Some(v)) = (actors.players.get(&attacker), actors.players.get(&victim)) else {
        return;
    };
    let wanted = if hit.team_attack {
        LOG_TEAMMATEATTACK
    } else {
        LOG_ENEMYATTACK
    };
    if detail & wanted == 0 {
        return;
    }
    let (health, armor) = eng
        .ent(victim)
        .map_or((0.0, 0.0), |e| (e.health, e.armorvalue));
    let weapon = killed::killer_weapon_name(state, actors, eng, victim, Some(inflictor), attacker);
    let line = format!(
        "\"{}\" attacked \"{}\" with \"{weapon}\" (damage \"{}\") (damage_armor \"{}\") (health \"{}\") (armor \"{}\")\n",
        crate::log_player(eng, attacker, a),
        crate::log_player(eng, victim, v),
        hit.health_hit,
        hit.armor_hit,
        (f64::from(health) - f64::from(hit.damage)) as i32,
        armor as i32,
    );
    crate::util_log_printf(eng, line);
}

/// LOG_ENEMYATTACK and LOG_TEAMMATEATTACK: the mp_logdetail bits.
const LOG_ENEMYATTACK: i32 = 1;
const LOG_TEAMMATEATTACK: i32 = 2;

/// A teammate does no damage unless mp_friendlyfire is set; anyone else, and the victim itself, is fair game.
pub(crate) fn can_take_damage(
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
) -> bool {
    actors.hooks.fplayer_can_take_damage.dispatch(
        &mut (),
        eng,
        victim,
        attacker,
        |_, eng, victim, attacker| can_take_damage_port(actors, eng, victim, attacker),
    )
}

fn can_take_damage_port(
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
) -> bool {
    if !is_teammate(eng, actors, victim, attacker) {
        return true;
    }
    if eng.cvar_get_float(CvarRef::Name("mp_friendlyfire")) != 0.0 || attacker == victim {
        return true;
    }
    false
}

/// True for GR_TEAMMATE: the player itself, or a player of the same team when the game is not a
/// free for all. A spectator is no teammate as `attacker`.
pub(crate) fn is_teammate(
    eng: &mut dyn EngineApi,
    actors: &Actors<'_>,
    victim: u16,
    attacker: u16,
) -> bool {
    if victim == attacker {
        return true;
    }
    if is_free_for_all(eng) || !is_player(eng, actors, attacker) {
        return false;
    }
    match (actors.players.get(&victim), actors.players.get(&attacker)) {
        (Some(v), Some(a)) => v.team_index() == a.team_index(),
        _ => false,
    }
}

/// CBasePlayer::IsPlayer: a player that is not a spectator.
pub(crate) fn is_player(eng: &mut dyn EngineApi, actors: &Actors<'_>, ent: u16) -> bool {
    let own = actors.players.contains_key(&ent)
        && eng.ent(ent).is_some_and(|v| v.flags & FL_SPECTATOR == 0);
    questions::is_player(actors.hooks, eng, ent, own)
        // A claimed player with no player behind it would index no row.
        && actors.players.contains_key(&ent)
}

/// Notes `damage` of `attacker` on `victim` for the assist of a later kill, if the attacker is
/// a player. See `KillStats::record_damage`.
pub(crate) fn record_damage(
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
    damage: f32,
    flash: Option<(f32, f32)>,
) {
    if !is_player(eng, actors, attacker) {
        return;
    }
    let user_id = actors.players[&attacker].kill_stats.user_id;
    if let Some(player) = actors.players.get_mut(&victim) {
        let stats = &mut player.kill_stats;
        stats.record_damage((attacker, user_id), damage, flash);
    }
}

/// `clamp(cvar.value, 0, 1)` of a friendly fire damage reduction.
fn ff_reduction(eng: &dyn EngineApi, name: &str) -> f32 {
    eng.cvar_get_float(CvarRef::Name(name)).clamp(0.0, 1.0)
}

/// The gun the attacker holds, the weapon of its active item.
fn active_gun(state: &GameState, actors: &Actors<'_>, attacker: u16) -> Option<WeaponId> {
    let active = actors.players.get(&attacker)?.active?;
    state.weapons.get(active).map(|w| w.id)
}

/// The flRatio multiplier of a gun. Guns that are not listed keep the armor ratio as it is.
fn gun_ratio(id: WeaponId) -> Option<f64> {
    use WeaponId::{
        Ak47, Aug, Awp, Deagle, Elite, Famas, FiveSeven, G3sg1, Galil, Glock18, Knife, M4a1, Mac10,
        Scout, Sg550, Sg552, M249, P228, P90,
    };
    match id {
        Aug | M4a1 => Some(1.4),
        Awp => Some(1.95),
        G3sg1 => Some(1.65),
        Sg550 => Some(1.45),
        M249 => Some(1.5),
        Elite | Glock18 => Some(1.05),
        Deagle | FiveSeven | P90 => Some(1.5),
        Mac10 => Some(0.95),
        P228 => Some(1.25),
        Scout | Knife => Some(1.7),
        Famas | Sg552 => Some(1.4),
        Galil | Ak47 => Some(1.55),
        _ => Option::None,
    }
}

/// A ducking player, or a leg hit, flinches small.
fn should_do_large_flinch(group: i32, gun: Option<WeaponId>, ducking: bool) -> bool {
    if ducking {
        return false;
    }
    if group == HITGROUP_LEFTLEG || group == HITGROUP_RIGHTLEG {
        return false;
    }
    matches!(
        gun,
        Some(
            WeaponId::Scout
                | WeaponId::Aug
                | WeaponId::Sg550
                | WeaponId::Galil
                | WeaponId::Famas
                | WeaponId::Awp
                | WeaponId::M3
                | WeaponId::M4a1
                | WeaponId::G3sg1
                | WeaponId::Deagle
                | WeaponId::Sg552
                | WeaponId::Ak47
        )
    )
}

/// The armor that covers the hit group.
fn is_armored(kevlar: ArmorType, group: i32) -> bool {
    if kevlar == ArmorType::None {
        return false;
    }
    match group {
        HITGROUP_HEAD => kevlar == ArmorType::VestHelm,
        HITGROUP_GENERIC | HITGROUP_CHEST | HITGROUP_STOMACH | HITGROUP_LEFTARM
        | HITGROUP_RIGHTARM => true,
        _ => false,
    }
}

/// take_damage_impulse: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_damage_impulse(
    eng: &mut dyn EngineApi,
    actors: &mut Actors<'_>,
    victim: u16,
    attacker: u16,
    force: f32,
    velocity_modifier: f32,
) {
    let hooks = actors.hooks;
    hooks.take_damage_impulse.dispatch(
        &mut (),
        eng,
        victim,
        attacker,
        force,
        velocity_modifier,
        |_, eng, a_player, a_attacker, a_knockback, a_velocity_modifier| {
            take_damage_impulse_port(
                eng,
                actors,
                a_player,
                a_attacker,
                a_knockback,
                a_velocity_modifier,
            )
        },
    )
}

/// The victim is pushed away from the attacker by `force`, and its velocity modifier is set to `velocity_modifier`.
fn take_damage_impulse_port(
    eng: &mut dyn EngineApi,
    actors: &mut Actors<'_>,
    victim: u16,
    attacker: u16,
    force: f32,
    velocity_modifier: f32,
) {
    if force != 0.0 {
        let from = eng.ent(attacker).map_or([0.0; 3], |v| v.origin);
        if let Some(v) = eng.ent_mut(victim) {
            v.velocity = pushed(v.velocity, unrounded(v.origin, from), force);
        }
    }
    if velocity_modifier != 0.0 {
        if let Some(player) = actors.players.get_mut(&victim) {
            player.velocity_modifier = velocity_modifier;
        }
    }
}

/// SetAnimation of a flinch, with the hit group of the hit.
fn flinch(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    actors: &mut Actors<'_>,
    victim: u16,
    anim: PlayerAnim,
    group: i32,
) {
    if let Some(player) = actors.players.get_mut(&victim) {
        let hit = AnimHit {
            group,
            has_shield: player.has_shield(),
            ..AnimHit::default()
        };
        set_animation(
            &mut state.bots,
            eng,
            &mut player.anim,
            victim,
            anim,
            &hit,
            actors.hooks,
        );
    }
}

/// pain: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pain(
    eng: &mut dyn EngineApi,
    victim: u16,
    kevlar: ArmorType,
    group: i32,
    armored: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.pain.dispatch(
        &mut (),
        eng,
        victim,
        group,
        armored,
        |_, eng, a_player, a_hitgroup, a_has_armor| {
            pain_port(eng, a_player, kevlar, a_hitgroup, a_has_armor)
        },
    )
}

/// The sound of a hit. `armored` is whether the armor took part of the hit.
fn pain_port(eng: &mut dyn EngineApi, victim: u16, kevlar: ArmorType, group: i32, armored: bool) {
    let roll = eng.random_long(0, 2);
    if group == HITGROUP_HEAD {
        if kevlar == ArmorType::VestHelm {
            play(eng, victim, "player/bhit_helmet-1.wav");
            return;
        }
        let sample = match roll {
            0 => "player/headshot1.wav",
            1 => "player/headshot2.wav",
            _ => "player/headshot3.wav",
        };
        play(eng, victim, sample);
        return;
    }
    if group != HITGROUP_LEFTLEG && group != HITGROUP_RIGHTLEG && armored {
        play(eng, victim, "player/bhit_kevlar-1.wav");
        return;
    }
    let sample = match roll {
        0 => "player/bhit_flesh-1.wav",
        1 => "player/bhit_flesh-2.wav",
        _ => "player/bhit_flesh-3.wav",
    };
    play(eng, victim, sample);
}

/// EMIT_SOUND of a hit on the voice channel.
fn play(eng: &mut dyn EngineApi, ent: u16, sample: &str) {
    eng.emit_sound(ent, CHAN_VOICE, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// For a player: the damage-type record, the attack direction, the damage, and the kill at 0
/// health. The damage is the int the player's TakeDamage passes. The world (edict 0) that a fall
/// passes is FNullEnt, so it leaves the attack direction alone, but its pev is not null, so it
/// still becomes dmg_inflictor.
#[allow(clippy::too_many_arguments)]
fn monster_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    attacker: u16,
    damage: i32,
    bits: i32,
) -> bool {
    let take = damage as f32;
    let Some(v) = eng.ent(victim) else {
        return false;
    };
    if v.takedamage == DAMAGE_NO {
        return false;
    }
    if let Some(player) = actors.players.get_mut(&victim) {
        // Even a later lethal hit has its damage type recorded.
        player.hud.damage_type |= bits;
    }
    if let Some(dir) = attack_dir(actors.hooks, eng, victim, inflictor) {
        state.attack_dir = dir;
    }
    let Some(v) = eng.ent_mut(victim) else {
        return false;
    };
    v.dmg_inflictor = Some(inflictor);
    v.dmg_take += take;
    v.health -= take;
    if v.health > 0.0 {
        return true;
    }
    let gib = if bits & DMG_ALWAYSGIB != 0 {
        Gib::Always
    } else if bits & DMG_NEVERGIB != 0 {
        Gib::Never
    } else {
        Gib::Normal
    };
    killed::killed(state, actors, eng, victim, Some(inflictor), attacker, gib);
    false
}

/// g_vecAttackDir: the unit vector from the inflictor's centre, lowered by 10 units, to the
/// victim's centre. It is normalized twice, as the original Normalize calls do, and rounded once.
/// None for the world, which FNullEnt counts as null.
pub(crate) fn attack_dir(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
) -> Option<[f32; 3]> {
    if inflictor == 0 {
        return None;
    }
    let center =
        |v: &EntVars| std::array::from_fn::<f32, 3, _>(|i| (v.absmin[i] + v.absmax[i]) * 0.5);
    let inf = center(eng.ent(inflictor)?);
    let vic = center(eng.ent(victim)?);
    let inf = crate::questions::center(hooks, eng, inflictor, inf);
    let vic = crate::questions::center(hooks, eng, victim, vic);
    let mut way = unrounded(inf, vic);
    way[2] = f64::from(inf[2]) - 10.0 - f64::from(vic[2]);
    Some(unit(direction(way)))
}

/// Whether a player is alive: DEAD_NO and health above 0 (CBaseEntity::IsAlive).
fn is_alive(eng: &dyn EngineApi, victim: u16) -> bool {
    eng.ent(victim)
        .is_some_and(|v| v.deadflag == 0 && v.health > 0.0)
}

/// The "try not to injure teammates" hint: an attacker gets it once, for the first teammate that he
/// hurts.
fn injure_teammate_hint(eng: &mut dyn EngineApi, actors: &mut Actors<'_>, attacker: u16) {
    let Some(attack) = actors.players.get_mut(&attacker) else {
        return;
    };
    if attack.display_history & DHF_FRIEND_INJURED == 0 {
        attack.display_history |= DHF_FRIEND_INJURED;
        hint::hint_message(
            actors.hooks,
            eng,
            attacker,
            attack,
            "#Hint_try_not_to_injure_teammates",
        );
    }
}

/// The team attack warning: every teammate of the victim is told who hurt them, at most once per
/// interval per attacker.
fn warn_team_attack(eng: &mut dyn EngineApi, actors: &mut Actors<'_>, victim: u16, attacker: u16) {
    let now = eng.time();
    let Some(attack) = actors.players.get(&attacker) else {
        return;
    };
    let next = f64::from(attack.last_attacked_teammate) + f64::from(TEAM_WARNING_INTERVAL);
    if f64::from(now) <= next {
        return;
    }
    let name = attack.netname.clone();
    let Some(team) = actors.players.get(&victim).map(Player::team_index) else {
        return;
    };
    let body = text_msg_body(HUD_PRINTTALK, "#Game_teammate_attack", &[&name]);
    for (&ent, player) in actors.players.iter() {
        if player.team_index() == team {
            eng.message(MsgDest::One(ent), actors.ids.get(Msg::TextMsg), &body);
        }
    }
    if let Some(attack) = actors.players.get_mut(&attacker) {
        attack.last_attacked_teammate = now;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use gs_hooks::surface::MsgDest;

    use crate::consts::DMG_SLASH;

    use crate::actors::{living, Tables};
    use crate::double::Double;
    use crate::explode::radius_damage;
    use crate::grenade;
    use crate::player::anim::Throw;
    use crate::player::client_update;
    use crate::player::usermsg::link;
    use crate::player::{ArmorType, Team};
    use crate::weapons::{base::Weapon, WeaponId};

    #[test]
    fn a_fall_at_700_does_about_41_damage() {
        let mut eng = Double::new(1);
        eng.cvar_register("mp_falldamage", "1", 0);
        let damage = fall_damage(&eng, 700.0);
        assert!((damage - 41.666).abs() < 0.01, "got {damage}");
    }

    /// The constant 100/600 is a little over its decimal value, and the damage is compared before
    /// it is rounded: at 980 it is 100.000003, more than a full health.
    #[test]
    fn a_fall_at_980_is_more_than_a_full_health() {
        let mut eng = Double::new(1);
        eng.cvar_register("mp_falldamage", "1", 0);
        assert!(fall_damage(&eng, 980.0) > 100.0);
    }

    #[test]
    fn a_fall_at_the_safe_speed_does_nothing() {
        let mut eng = Double::new(1);
        eng.cvar_register("mp_falldamage", "1", 0);
        assert_eq!(fall_damage(&eng, 500.0), 0.0);
    }

    /// A hit of the original server: the push along x ends halfway between two floats, and the
    /// 80 bits of the direction put it below.
    #[test]
    fn a_push_is_rounded_once_from_80_bits() {
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[5, 8]);
        living(&mut eng, 5);
        living(&mut eng, 8);
        eng.ent_mut(5).expect("a player").origin[0] = f32::from_bits(0xc430_cfbf);
        let victim = eng.ent_mut(8).expect("a player");
        victim.origin[0] = f32::from_bits(0xc412_f793);
        victim.velocity[0] = f32::from_bits(0x4284_259b);
        take_damage_impulse(&mut eng, &mut tables.actors(), 8, 5, 170.0, 0.65);
        let velocity = eng.ent(8).expect("a player").velocity;
        assert_eq!(velocity[0].to_bits(), 0x436c_12cd);
        assert_eq!(velocity[1..], [0.0; 2]);
    }

    /// The attack direction is normalized twice and stored once, for a player and for an airtank.
    #[test]
    fn the_attack_direction_is_rounded_once() {
        let mut eng = Double::new(16);
        let v = eng.ent_mut(5).expect("the inflictor");
        (v.absmin, v.absmax) = ([214.06, -136.86, 177.28], [214.06, -136.86, 177.28]);
        let v = eng.ent_mut(8).expect("the victim");
        (v.absmin, v.absmax) = ([183.93, -265.41, -96.58], [183.93, -265.41, -96.58]);
        let want = [0x3dd1_233e, 0x3edf_1271, 0x3f64_eff5];
        assert_eq!(
            attack_dir(&Default::default(), &mut eng, 8, 5).map(|dir| dir.map(f32::to_bits)),
            Some(want)
        );

        let mut state = GameState::default();
        living(&mut eng, 8);
        let mut tables = Tables::with_players(&[]);
        crate::airtank::take_damage(&mut state, &mut tables.actors(), &mut eng, 8, 5, 5, 1.0);
        assert_eq!(state.attack_dir.map(f32::to_bits), want);

        // The 10 units lower are not rounded either.
        for (ent, at) in [(5, [1.5, 2.25, 3.3]), (8, [0.5, 2.0, -6.5])] {
            let v = eng.ent_mut(ent).expect("there");
            (v.absmin, v.absmax) = (at, at);
        }
        assert_eq!(
            attack_dir(&Default::default(), &mut eng, 8, 5).map(|dir| dir.map(f32::to_bits)),
            Some([0x3f73_cf3d, 0x3e73_cf3d, 0xbe43_0c34])
        );
    }

    /// A living player at `e` on `team`, in the tables and the engine.
    fn player_on(eng: &mut Double, tables: &mut Tables, e: u16, team: Team) {
        living(eng, e);
        tables.players.get_mut(&e).expect("a player").team = Some(team);
    }

    /// With `god` on nothing hurts: no health, armor, push or hit group changes.
    #[test]
    fn a_player_in_god_mode_takes_no_damage() {
        for bits in [DMG_BULLET, DMG_FALL, DMG_EXPLOSION, 0] {
            let mut state = GameState::default();
            let mut eng = Double::new(16);
            ff_cvars(&mut eng);
            let mut tables = Tables::with_players(&[1, 8]);
            player_on(&mut eng, &mut tables, 1, Team::Terrorist);
            player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
            let v = eng.ent_mut(8).expect("a player");
            v.flags |= FL_GODMODE;
            v.armorvalue = 100.0;
            let p = tables.players.get_mut(&8).expect("a player");
            p.kevlar = ArmorType::Vest;
            p.last_hit_group = HITGROUP_CHEST;
            eng.sent.clear();

            let actors = &mut tables.actors();
            let hurt = player_take_damage(&mut state, actors, &mut eng, 8, 1, 1, 34.0, bits);

            assert!(!hurt);
            let v = eng.ent(8).expect("a player");
            assert_eq!((v.health, v.armorvalue), (100.0, 100.0));
            assert_eq!(v.velocity, [0.0; 3]);
            assert_eq!(tables.players[&8].last_hit_group, HITGROUP_CHEST);
            assert_eq!(tables.players[&8].velocity_modifier, 1.0);
            assert!(eng.sent.is_empty() && eng.sounds.is_empty());
        }
    }

    /// A teammate's grenade hurts without mp_friendlyfire when the damage is no blast: the team
    /// check leaves it out.
    #[test]
    fn a_teammate_grenade_that_is_no_blast_passes_the_team_check() {
        for (classname, hurts) in [("grenade", true), ("weapon_ak47", false)] {
            let mut state = GameState::default();
            let mut eng = Double::new(16);
            ff_cvars(&mut eng);
            let mut tables = Tables::with_players(&[1, 8]);
            player_on(&mut eng, &mut tables, 1, Team::Terrorist);
            player_on(&mut eng, &mut tables, 8, Team::Terrorist);
            eng.ent_mut(9).expect("the inflictor").classname = classname.into();
            let actors = &mut tables.actors();
            let hurt = player_take_damage(&mut state, actors, &mut eng, 8, 9, 1, 40.0, 0);
            assert_eq!(hurt, hurts, "{classname}");
        }
    }

    /// A USP's 34 at the chest of a kevlar player: half is taken and the armor takes the other
    /// half, so 17 comes off the health and 8.5 off the armor.
    #[test]
    fn a_kevlar_chest_takes_half_the_damage_and_the_armor_takes_the_rest() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8]);
        living(&mut eng, 8);
        eng.ent_mut(8).expect("a player").armorvalue = 100.0;
        let p = tables.players.get_mut(&8).expect("a player");
        p.kevlar = ArmorType::Vest;
        p.last_hit_group = HITGROUP_CHEST;

        assert!(player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            1,
            1,
            34.0,
            DMG_BULLET
        ));
        assert_eq!(eng.ent(8).expect("a player").health, 83.0);
        assert_eq!(eng.ent(8).expect("a player").armorvalue, 91.5);
    }

    /// A VIP's armor ratio is halved before the chest-hit armor split, so a 34-damage USP hit takes
    /// 8.5 health and 12.75 armor.
    #[test]
    fn a_vip_chest_hit_has_the_halved_armor_ratio() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8]);
        living(&mut eng, 8);
        eng.ent_mut(8).expect("a player").armorvalue = 100.0;
        let player = tables.players.get_mut(&8).expect("a player");
        player.is_vip = true;
        player.kevlar = ArmorType::Vest;
        player.last_hit_group = HITGROUP_CHEST;

        assert!(player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            1,
            1,
            34.0,
            DMG_BULLET,
        ));
        assert_eq!(eng.ent(8).expect("a player").health, 92.0);
        assert_eq!(eng.ent(8).expect("a player").armorvalue, 87.25);
    }

    /// A headshot on a player with only a vest is not armored: all 34 come off.
    /// With the helmet the head is armored, and the armor takes its share.
    #[test]
    fn a_headshot_is_armored_only_by_a_helmet() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        living(&mut eng, 8);
        living(&mut eng, 9);
        eng.ent_mut(8).expect("a player").armorvalue = 100.0;
        eng.ent_mut(9).expect("a player").armorvalue = 100.0;
        let p = tables.players.get_mut(&8).expect("a player");
        p.kevlar = ArmorType::Vest;
        p.last_hit_group = HITGROUP_HEAD;
        let p = tables.players.get_mut(&9).expect("a player");
        p.kevlar = ArmorType::VestHelm;
        p.last_hit_group = HITGROUP_HEAD;

        player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            1,
            1,
            34.0,
            DMG_BULLET,
        );
        assert_eq!(eng.ent(8).expect("a player").health, 66.0);
        assert_eq!(eng.ent(8).expect("a player").armorvalue, 100.0);

        player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            9,
            1,
            1,
            34.0,
            DMG_BULLET,
        );
        assert_eq!(eng.ent(9).expect("a player").health, 83.0);
        assert_eq!(eng.ent(9).expect("a player").armorvalue, 91.5);
    }

    /// A shield owner takes 70 health damage from an active XM1014, which has no gun-ratio switch
    /// case. The shield's 0.2 ratio is still added before that switch.
    #[test]
    fn a_shielded_victim_adds_its_ratio_for_an_active_unlisted_weapon() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        eng.ent_mut(8).expect("victim").armorvalue = 100.0;
        let victim = tables.players.get_mut(&8).expect("victim");
        victim.owns_shield = true;
        victim.kevlar = ArmorType::Vest;
        victim.last_hit_group = HITGROUP_CHEST;
        tables.players.get_mut(&9).expect("attacker").active = Some(5);
        state.weapons.set(5, Weapon::new(WeaponId::Xm1014));

        assert!(player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            100.0,
            DMG_BULLET,
        ));

        assert_eq!(eng.ent(8).expect("victim").health, 30.0);
        assert_eq!(eng.ent(8).expect("victim").armorvalue, 85.0);
    }

    /// CBaseMonster::TakeDamage returns for DAMAGE_NO before recording a damage type, but the
    /// player's normal path records it before returning, without the drown bit when he stands in no
    /// water.
    #[test]
    fn a_damage_no_player_emits_a_damage_hud_message_with_its_damage_type() {
        assert_eq!(damage_type_of_the_unhurt_victim(3), DMG_DROWN);
        assert_eq!(damage_type_of_the_unhurt_victim(0), 0);
    }

    /// The damage type of the Damage message after drown damage to a victim with DAMAGE_NO.
    fn damage_type_of_the_unhurt_victim(waterlevel: i32) -> i32 {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        tables.ids = link(&mut eng);
        let damage_msg = tables.ids.get(Msg::Damage);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        eng.ent_mut(8).expect("victim").takedamage = DAMAGE_NO;
        eng.ent_mut(8).expect("victim").waterlevel = waterlevel;
        tables.players.get_mut(&8).expect("victim").hud.hud_damage = 0;

        assert!(!player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            20.0,
            DMG_DROWN,
        ));

        eng.sent.clear();
        let mut display_title = false;
        let mut victim = tables.players.remove(&8).expect("victim");
        client_update::send_changes(
            &Default::default(),
            &mut eng,
            &tables.ids,
            8,
            &mut victim,
            &mut state.weapons,
            &mut display_title,
        );
        tables.players.insert(8, victim);

        let damage = eng
            .sent
            .iter()
            .find(|(_, kind, _)| *kind == damage_msg)
            .expect("Damage message");
        i32::from_le_bytes(damage.2[2..6].try_into().expect("four bytes"))
    }

    /// A teammate does no damage unless mp_friendlyfire is set. With it set a bullet does
    /// ff_damage_reduction_bullets of the shot, 20 becoming 7.
    #[test]
    fn a_teammate_does_no_damage_without_friendly_fire_and_a_third_with_it() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        ff_cvars(&mut eng);
        let mut tables = Tables::with_players(&[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);

        let took = player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            20.0,
            DMG_BULLET,
        );
        assert!(!took);
        assert_eq!(eng.ent(8).expect("a player").health, 100.0);

        eng.cvar_register("mp_friendlyfire", "1", 0);
        player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            20.0,
            DMG_BULLET,
        );
        assert_eq!(eng.ent(8).expect("a player").health, 93.0);
    }

    /// With the game additions a teammate's hit that is not a bullet does ff_damage_reduction_other
    /// of it, and a player's own hit is not reduced.
    #[test]
    fn a_teammate_knife_does_a_quarter_and_damage_to_oneself_is_whole() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        ff_cvars(&mut eng);
        eng.cvar_register("mp_friendlyfire", "1", 0);
        let mut tables = Tables::with_players(&[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);

        for (attacker, want) in [(9, 95.0), (8, 75.0)] {
            player_take_damage(
                &mut state,
                &mut tables.actors(),
                &mut eng,
                8,
                attacker,
                attacker,
                20.0,
                DMG_SLASH,
            );
            assert_eq!(eng.ent(8).expect("a player").health, want);
        }
    }

    /// With mp_friendlyfire on a teammate's grenade does ff_damage_reduction_grenade of its blast
    /// and the thrower takes ff_damage_reduction_grenade_self of its own.
    #[test]
    fn a_teammate_grenade_does_a_quarter_with_friendly_fire() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        // Registered first, so it keeps this value.
        eng.cvar_register("ff_damage_reduction_grenade_self", "0.5", 0);
        ff_cvars(&mut eng);
        eng.cvar_register("mp_friendlyfire", "1", 0);
        let mut tables = Tables::with_players(&[8, 9]);
        blast_player(
            &mut eng,
            &mut tables,
            9,
            Team::CounterTerrorist,
            [50.0, 0.0, 0.0],
        );
        blast_player(
            &mut eng,
            &mut tables,
            8,
            Team::CounterTerrorist,
            [100.0, 0.0, 0.0],
        );

        he_explosion(&mut state, &mut eng, &mut tables, 9, 2, [0.0; 3]);

        let teammate = 100.0 - eng.ent(8).expect("a teammate").health;
        let thrower = 100.0 - eng.ent(9).expect("the thrower").health;
        assert_eq!((teammate, thrower), (17.0, 42.0));
    }

    #[test]
    fn the_leg_and_ducking_never_flinch_large() {
        assert!(!should_do_large_flinch(
            HITGROUP_LEFTLEG,
            Some(WeaponId::Awp),
            false
        ));
        assert!(!should_do_large_flinch(
            HITGROUP_CHEST,
            Some(WeaponId::Awp),
            true
        ));
        assert!(should_do_large_flinch(
            HITGROUP_CHEST,
            Some(WeaponId::Awp),
            false
        ));
    }

    /// A player standing still is pushed away by `mp_knockback`.
    #[test]
    fn a_large_flinch_pushes_by_mp_knockback() {
        for (value, push) in [("170", 170.0), ("50", 50.0), ("0", 0.0)] {
            let mut state = GameState::default();
            let mut eng = Double::new(16);
            eng.cvar_register("mp_knockback", value, 0);
            let mut tables = Tables::with_players(&[8, 9]);
            player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
            player_on(&mut eng, &mut tables, 9, Team::Terrorist);
            tables.players.get_mut(&8).expect("a player").last_hit_group = HITGROUP_CHEST;
            tables.players.get_mut(&9).expect("attacker").active = Some(5);
            state.weapons.set(5, Weapon::new(WeaponId::Awp));
            eng.ent_mut(9).expect("a player").origin[0] = -100.0;
            let actors = &mut tables.actors();
            player_take_damage(&mut state, actors, &mut eng, 8, 9, 9, 10.0, DMG_BULLET);
            let velocity = eng.ent(8).expect("a player").velocity;
            assert_eq!(velocity[0], push, "mp_knockback {value}");
            assert_eq!(tables.players[&8].velocity_modifier, 0.65);
        }
    }

    /// A head hit above 60 sets m_bHighDamage, which moves the roll of the death throw one up.
    #[test]
    fn a_hard_head_hit_moves_the_roll_of_the_death_throw() {
        let throw = |seed: i32, damage: f32| {
            let mut state = GameState::default();
            let mut eng = Double::new(16);
            let mut tables = Tables::with_players(&[8, 9]);
            player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
            player_on(&mut eng, &mut tables, 9, Team::Terrorist);
            eng.precache_model("models/player.mdl");
            eng.set_model(8, "models/player.mdl");
            eng.ent_mut(8).expect("a player").health = 50.0;
            tables.players.get_mut(&8).expect("a player").last_hit_group = HITGROUP_HEAD;
            // The victim looks along x and the attacker along y.
            let attacker = eng.ent_mut(9).expect("a player");
            attacker.classname = "player".to_string();
            attacker.angles[1] = 90.0;
            eng.random = gs_engine::random::EngineRandom::from_idum(-seed);
            let actors = &mut tables.actors();
            player_take_damage(&mut state, actors, &mut eng, 8, 9, 9, damage, DMG_BULLET);
            let velocity = eng.ent(8).expect("a player").velocity;
            match (velocity[0], velocity[1]) {
                (x, _) if x > 1.0 => Throw::Forward,
                (x, _) if x < -1.0 => Throw::Backward,
                (_, y) if y > 1.0 => Throw::HitVel,
                _ => Throw::Nothing,
            }
        };
        let mut pairs: Vec<_> = (1..200).map(|s| (throw(s, 59.0), throw(s, 61.0))).collect();
        pairs.sort_by_key(|p| format!("{p:?}"));
        pairs.dedup();
        assert_eq!(
            pairs,
            [
                (Throw::Backward, Throw::Backward),
                (Throw::Backward, Throw::Forward),
                (Throw::Forward, Throw::Forward),
                (Throw::Forward, Throw::HitVel),
                (Throw::HitVel, Throw::HitVel),
                (Throw::HitVel, Throw::Nothing),
                (Throw::Nothing, Throw::Backward),
                (Throw::Nothing, Throw::Nothing),
            ]
        );
    }

    /// The friendly fire damage reductions at their defaults.
    pub(crate) fn ff_cvars(eng: &mut Double) {
        eng.cvar_register("ff_damage_reduction_bullets", "0.35", 0);
        eng.cvar_register("ff_damage_reduction_grenade", "0.25", 0);
        eng.cvar_register("ff_damage_reduction_grenade_self", "1", 0);
        eng.cvar_register("ff_damage_reduction_other", "0.25", 0);
    }

    /// A player on `team` at `origin`. Spawn sets the classname and the box; no spawn runs here, so
    /// the test sets them by hand and the radius search finds the player.
    fn blast_player(eng: &mut Double, tables: &mut Tables, e: u16, team: Team, origin: [f32; 3]) {
        player_on(eng, tables, e, team);
        let v = eng.ent_mut(e).expect("a player");
        v.classname = "player".to_string();
        v.origin = origin;
        v.absmin = origin.map(|c| c - 16.0);
        v.absmax = origin.map(|c| c + 16.0);
    }

    /// An HE grenade thrown by `thrower` on team index `team` explodes at `at`: ShootTimed2 keeps
    /// the team, and Explode3 runs RadiusDamage with the thrower as the attacker.
    fn he_explosion(
        state: &mut GameState,
        eng: &mut Double,
        tables: &mut Tables,
        thrower: u16,
        team: u8,
        at: [f32; 3],
    ) {
        let grenade = grenade::shoot_timed2(
            state,
            eng,
            thrower,
            at,
            [0.0; 3],
            1.5,
            0,
            team,
            &Default::default(),
        )
        .expect("a grenade");
        let mut actors = tables.actors();
        radius_damage(
            state,
            &mut actors,
            eng,
            at,
            grenade,
            thrower,
            100.0,
            DMG_EXPLOSION,
        );
    }

    /// An HE blast 100 units from an unarmored enemy, through RadiusDamage: damage 100 over radius
    /// 350, with the falloff from the source raised one unit in z. The victim is 100 * sqrt(1 +
    /// 1/10000) off, so it takes 100 - 100.005 * 100 / 350 = 71.43, and the health takes the int,
    /// 71. Health 100 - 71 = 29.
    #[test]
    fn an_he_blast_100_units_away_takes_71_from_an_unarmored_enemy() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        // The team index is 2 for CT and 1 for T (player/mod.rs team_index); the thrower is a CT.
        blast_player(
            &mut eng,
            &mut tables,
            9,
            Team::CounterTerrorist,
            [5000.0; 3],
        );
        blast_player(&mut eng, &mut tables, 8, Team::Terrorist, [100.0, 0.0, 0.0]);

        he_explosion(&mut state, &mut eng, &mut tables, 9, 2, [0.0; 3]);

        assert_eq!(eng.ent(8).expect("a player").health, 29.0);
        assert_eq!(eng.ent(8).expect("a player").armorvalue, 0.0);
    }

    /// The same blast into a helmet with 100 armor. The 71.43 splits in the blast's own way: the
    /// armor takes (71.43 - 0.5 * 71.43) * 0.5 = 17.86, leaving 82.14, and the health takes the
    /// 35.71 that is left, as 35. Health 100 - 35 = 65.
    #[test]
    fn an_he_blast_into_a_helmet_takes_the_armor_share_first() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        blast_player(
            &mut eng,
            &mut tables,
            9,
            Team::CounterTerrorist,
            [5000.0; 3],
        );
        blast_player(&mut eng, &mut tables, 8, Team::Terrorist, [100.0, 0.0, 0.0]);
        eng.ent_mut(8).expect("a player").armorvalue = 100.0;
        tables.players.get_mut(&8).expect("a player").kevlar = ArmorType::VestHelm;

        he_explosion(&mut state, &mut eng, &mut tables, 9, 2, [0.0; 3]);

        assert_eq!(eng.ent(8).expect("a player").health, 65.0);
        let armor = eng.ent(8).expect("a player").armorvalue;
        assert!((armor - 82.14).abs() < 0.01, "got {armor}");
    }

    /// A CT's grenade with mp_friendlyfire 0 does nothing to the CT teammate 100 units away, but
    /// the thrower takes its own grenade's damage: 50 units away, 100 - 50.01
    /// * 100 / 350 = 85.71, taken as 85, so 100 - 85 = 15.
    #[test]
    fn a_teammate_takes_nothing_and_the_thrower_takes_its_own_blast() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        ff_cvars(&mut eng);
        let mut tables = Tables::with_players(&[8, 9]);
        blast_player(
            &mut eng,
            &mut tables,
            9,
            Team::CounterTerrorist,
            [50.0, 0.0, 0.0],
        );
        blast_player(
            &mut eng,
            &mut tables,
            8,
            Team::CounterTerrorist,
            [100.0, 0.0, 0.0],
        );

        he_explosion(&mut state, &mut eng, &mut tables, 9, 2, [0.0; 3]);

        assert_eq!(eng.ent(8).expect("a teammate").health, 100.0);
        assert_eq!(eng.ent(9).expect("the thrower").health, 15.0);
    }

    /// A blast that kills sets the grenade flag, and the death is credited to the thrower as the
    /// attacker. The DeathMsg names the grenade's classname (GetKillerWeaponName), and the thrower
    /// gets the frag.
    #[test]
    fn a_blast_that_kills_is_credited_to_the_thrower_as_grenade() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        blast_player(
            &mut eng,
            &mut tables,
            9,
            Team::CounterTerrorist,
            [5000.0; 3],
        );
        blast_player(&mut eng, &mut tables, 8, Team::Terrorist, [100.0, 0.0, 0.0]);
        eng.ent_mut(8).expect("a player").health = 20.0;

        he_explosion(&mut state, &mut eng, &mut tables, 9, 2, [0.0; 3]);

        let ids = tables.ids;
        assert_eq!(eng.ent(9).expect("the thrower").frags, 1.0);
        assert_eq!(tables.players[&8].deaths, 1);
        let death = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == ids.get(Msg::DeathMsg))
            .expect("DeathMsg");
        // Killer 9, victim 8, no rarity bit, and the name "grenade".
        assert_eq!(death.2, b"\x09\x08\x00grenade\x00".to_vec());
    }

    /// A blast sends director, HLTV, then each target observer's health after the hit. A stale
    /// player-table entry has no edict, so it gets nothing.
    #[test]
    fn a_blast_sends_director_hltv_and_target_observer_health_in_order() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9, 10, 16]);
        tables.ids = link(&mut eng);
        let hltv = tables.ids.get(Msg::HLTV);
        let spec_health = tables.ids.get(Msg::SpecHealth);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        living(&mut eng, 10);
        tables
            .players
            .get_mut(&10)
            .expect("observer")
            .observer_target = Some(8);
        tables
            .players
            .get_mut(&16)
            .expect("stale observer")
            .observer_target = Some(8);
        eng.ent_mut(8).expect("victim").health = 20.0;

        assert!(!player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            30.0,
            DMG_BLAST,
        ));

        let mut damage_director = vec![9, DRC_CMD_EVENT];
        damage_director.extend_from_slice(&8i16.to_le_bytes());
        damage_director.extend_from_slice(&9i16.to_le_bytes());
        damage_director.extend_from_slice(&5i32.to_le_bytes());
        assert_eq!(
            &eng.sent[eng.sent.len() - 3..],
            &[
                (MsgDest::Spec, SVC_DIRECTOR, damage_director),
                (MsgDest::Spec, hltv, vec![8, DRC_FLAG_FACEPLAYER as u8]),
                (MsgDest::One(10), spec_health, vec![0]),
            ],
        );
    }

    /// The blast branch records every bit in CBaseMonster::TakeDamage before its early return.
    /// Damage masks DMG_BLAST itself because it has no HUD art, but the accompanying DMG_DROWN
    /// reaches the client.
    #[test]
    fn a_blast_damage_update_keeps_its_visible_damage_type() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[8, 9]);
        tables.ids = link(&mut eng);
        let damage_msg = tables.ids.get(Msg::Damage);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);

        assert!(player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            9,
            9,
            20.0,
            DMG_BLAST | DMG_DROWN,
        ));

        eng.sent.clear();
        let mut display_title = false;
        let mut victim = tables.players.remove(&8).expect("victim");
        client_update::send_changes(
            &Default::default(),
            &mut eng,
            &tables.ids,
            8,
            &mut victim,
            &mut state.weapons,
            &mut display_title,
        );
        tables.players.insert(8, victim);

        let damage = eng
            .sent
            .iter()
            .find(|(_, kind, _)| *kind == damage_msg)
            .expect("Damage message");
        let mut expected = vec![0; 12];
        expected[1] = 20;
        expected[2..6].copy_from_slice(&DMG_DROWN.to_le_bytes());
        assert_eq!(damage.2, expected);
    }
}
