//! CBasePlayer::TakeHealth and CBasePlayer::CheckTimeBasedDamage, the health a player gets back and
//! the time-based damage it takes each 2 seconds.

use gs_hooks::surface::EngineApi;

use super::{Player, ITEM_ID_ANTIDOTE};
use crate::actors::Actors;
use crate::combat::damage::player_take_damage;
use crate::consts::{
    ACID_DURATION, DAMAGE_NO, DMG_GENERIC, DMG_PARALYZE, DMG_TIMEBASED, ITBD_ACID,
    ITBD_DROWN_RECOVER, ITBD_END, ITBD_NERVE_GAS, ITBD_PARALYZE, ITBD_POISON, ITBD_RADIATION,
    ITBD_SLOW_BURN, ITBD_SLOW_FREEZE, NERVEGAS_DURATION, PARALYZE_DURATION, POISON_DAMAGE,
    POISON_DURATION, RADIATION_DURATION, SLOWBURN_DURATION, SLOWFREEZE_DURATION,
};
use crate::entity::GameState;

/// take_health: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_health(
    eng: &mut dyn EngineApi,
    player: &mut Player,
    ent: u16,
    health: f32,
    bits: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks.take_health.dispatch(
        &mut (),
        eng,
        ent,
        health,
        bits,
        |_, eng, a_player, a_health, a_bits| {
            take_health_port(eng, player, a_player, a_health, a_bits)
        },
    )
}

/// Through CBaseEntity::TakeHealth. The bits the heal cures leave m_bitsDamageType, except the
/// time-based ones. Returns whether the player was healed.
fn take_health_port(
    eng: &mut dyn EngineApi,
    player: &mut Player,
    ent: u16,
    health: f32,
    bits: i32,
) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    // DAMAGE_NO heals nothing and clears nothing.
    if v.takedamage == DAMAGE_NO {
        return false;
    }
    // Clear the healed damage types (UNDONE: time-based damage stays).
    player.hud.damage_type &= !(bits & !DMG_TIMEBASED);
    entity_take_health(eng, ent, health)
}

/// An entity at max health is not healed; otherwise its health caps at max.
pub(crate) fn entity_take_health(eng: &mut dyn EngineApi, ent: u16, health: f32) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.takedamage == DAMAGE_NO {
        return false;
    }
    if v.health >= v.max_health {
        return false;
    }
    v.health += health;
    if v.health > v.max_health {
        v.health = v.max_health;
    }
    true
}

/// check_time_based_damage: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_time_based_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .check_time_based_damage
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            check_time_based_damage_port(state, actors, eng, a_player)
        })
}

/// Runs about every 2 seconds.
fn check_time_based_damage_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let time = eng.time();
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    // Nothing time-based is set.
    if player.hud.damage_type & DMG_TIMEBASED == 0 {
        return;
    }
    if (f64::from(time) - f64::from(player.tbd_prev)).abs() < 2.0 {
        return;
    }
    player.tbd_prev = time;

    for i in 0..ITBD_END {
        let bit = DMG_PARALYZE << i;
        if actors.players[&ent].hud.damage_type & bit == 0 {
            continue;
        }
        let duration = match i {
            ITBD_PARALYZE => PARALYZE_DURATION,
            ITBD_NERVE_GAS => NERVEGAS_DURATION,
            ITBD_POISON => {
                // The poison hurts the player, with itself as the attacker.
                player_take_damage(
                    state,
                    actors,
                    eng,
                    ent,
                    ent,
                    ent,
                    POISON_DAMAGE,
                    DMG_GENERIC,
                );
                POISON_DURATION
            }
            ITBD_RADIATION => RADIATION_DURATION,
            ITBD_DROWN_RECOVER => {
                // Give back at most 10 of the drowning damage per tick.
                if let Some(player) = actors.players.get_mut(&ent) {
                    if player.drown_damage > player.drown_restored {
                        let idif = (player.drown_damage - player.drown_restored).min(10);
                        take_health(eng, player, ent, idif as f32, DMG_GENERIC, actors.hooks);
                        player.drown_restored += idif;
                    }
                }
                // Up to 5*10 = 50 points back.
                4
            }
            ITBD_ACID => ACID_DURATION,
            ITBD_SLOW_BURN => SLOWBURN_DURATION,
            ITBD_SLOW_FREEZE => SLOWFREEZE_DURATION,
            _ => 0,
        };
        let Some(player) = actors.players.get_mut(&ent) else {
            return;
        };
        if player.time_based_damage[i] != 0 {
            // An antidote (item_antidote, items.rs) cures nerve gas or poison after a few ticks.
            // SetSuitUpdate is a no-op in CS.
            if ((i == ITBD_NERVE_GAS && player.time_based_damage[i] < NERVEGAS_DURATION)
                || (i == ITBD_POISON && player.time_based_damage[i] < POISON_DURATION))
                && player.rg_items[ITEM_ID_ANTIDOTE] != 0
            {
                player.time_based_damage[i] = 0;
                player.rg_items[ITEM_ID_ANTIDOTE] -= 1;
            }
            // Count down, and clear the bit when the count is done. A count the antidote zeroed is
            // done without the decrement.
            let count = player.time_based_damage[i].saturating_sub(1);
            player.time_based_damage[i] = count;
            if count == 0 {
                player.time_based_damage[i] = 0;
                player.hud.damage_type &= !bit;
            }
        } else {
            // The first tick of this damage type sets its duration.
            player.time_based_damage[i] = duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::consts::{DAMAGE_NO, DMG_DROWN, DMG_DROWNRECOVER};
    use crate::double::Double;

    /// TakeHealth heals up to max_health, heals nothing at max health, and heals nothing and clears
    /// nothing at DAMAGE_NO.
    #[test]
    fn take_health_caps_at_max_and_stops_at_damage_no() {
        let mut eng = Double::new(16);
        living(&mut eng, 8);
        eng.ent_mut(8).expect("a player").max_health = 100.0;
        eng.ent_mut(8).expect("a player").health = 90.0;
        let mut player = Player::default();
        assert!(take_health(
            &mut eng,
            &mut player,
            8,
            20.0,
            DMG_GENERIC,
            &Default::default()
        ));
        assert_eq!(eng.ent(8).expect("a player").health, 100.0);
        assert!(!take_health(
            &mut eng,
            &mut player,
            8,
            20.0,
            DMG_GENERIC,
            &Default::default()
        ));

        eng.ent_mut(8).expect("a player").health = 50.0;
        eng.ent_mut(8).expect("a player").takedamage = DAMAGE_NO;
        player.hud.damage_type = DMG_DROWN;
        assert!(!take_health(
            &mut eng,
            &mut player,
            8,
            20.0,
            DMG_DROWN,
            &Default::default()
        ));
        assert_eq!(eng.ent(8).expect("a player").health, 50.0);
        assert_ne!(player.hud.damage_type & DMG_DROWN, 0);
    }

    /// The drowning recovery gives back at most 10 every 2 seconds, and stops once every point of
    /// drowning damage is back.
    #[test]
    fn drowning_recovery_gives_back_ten_every_two_seconds_until_restored() {
        let mut eng = Double::new(16);
        living(&mut eng, 8);
        {
            let v = eng.ent_mut(8).expect("a player");
            v.health = 50.0;
            v.max_health = 100.0;
        }
        let mut tables = Tables::with_players(&[8]);
        {
            let p = tables.players.get_mut(&8).expect("a player");
            p.hud.damage_type = DMG_DROWNRECOVER;
            p.drown_damage = 25;
        }
        let mut game = GameState::default();
        for (time, want_health, want_restored) in [
            (10.0, 60.0, 10),
            (11.0, 60.0, 10),
            (12.0, 70.0, 20),
            (14.0, 75.0, 25),
            (16.0, 75.0, 25),
        ] {
            eng.set_time(time);
            check_time_based_damage(&mut game, &mut tables.actors(), &mut eng, 8);
            assert_eq!(
                eng.ent(8).expect("a player").health,
                want_health,
                "at {time}"
            );
            assert_eq!(
                tables.players[&8].drown_restored, want_restored,
                "at {time}"
            );
        }
    }
}
