//! CBasePlayer::WaterMove: the air, the drowning, the bubbles and the lava and slime of a player in
//! water. The game fixes sides are ported, as the original build has them (the IsAlive call, the
//! FL_INWATER test and the TakeDamage result test).

use gs_hooks::surface::EngineApi;

use crate::actors::Actors;
use crate::combat::damage::player_take_damage;
use crate::consts::{
    AIRTIME, ATTN_NORM, CHAN_BODY, CHAN_VOICE, CONTENTS_LAVA, CONTENTS_SLIME, DMG_ACID, DMG_BURN,
    DMG_DROWN, DMG_DROWNRECOVER, FL_INWATER, ITBD_DROWN_RECOVER, MOVETYPE_NOCLIP, MOVETYPE_NONE,
    PITCH_NORM, VOL_NORM,
};
use crate::entity::GameState;
use crate::weapons::base::since;

/// The world is the inflictor and the attacker of every hurt (VARS(eoNullEntity), passed as 0). A
/// drowning hurt that does not land ends the call.
pub(crate) fn water_move(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (movetype, waterlevel, watertype, flags) = (v.movetype, v.waterlevel, v.watertype, v.flags);
    // A player that does not move through the water does nothing.
    if movetype == MOVETYPE_NOCLIP || movetype == MOVETYPE_NONE {
        return;
    }
    // A player that is not alive (CBasePlayer::IsAlive) does nothing, the dying one included.
    // Written as C's test, so a NaN health is not alive.
    if !crate::questions::asked_alive(actors.hooks, eng, ent) {
        return;
    }
    if !actors.players.contains_key(&ent) {
        return;
    }
    let time = eng.time();

    if waterlevel != 3 {
        // Not underwater. The up-for-air sounds play only for a player that was in water. `time +
        // 9` stays in x87 precision for the compare.
        let air_finished = eng.ent(ent).map_or(0.0, |v| v.air_finished);
        let sample = if flags & FL_INWATER == 0 {
            None
        } else if air_finished < time {
            Some("player/pl_wade1.wav")
        } else if f64::from(air_finished) < f64::from(time) + 9.0 {
            Some("player/pl_wade2.wav")
        } else {
            None
        };
        if let Some(sample) = sample {
            eng.emit_sound(ent, CHAN_VOICE, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.air_finished = time + AIRTIME as f32;
            v.dmg = 2.0;
        }
        // If the drowning damage is not all given back, the recovery bit is set, and the time-based
        // countdown of the recovery restarts.
        if let Some(player) = actors.players.get_mut(&ent) {
            if player.drown_damage > player.drown_restored {
                player.time_based_damage[ITBD_DROWN_RECOVER] = 0;
                player.hud.damage_type |= DMG_DROWNRECOVER;
                player.hud.damage_type &= !DMG_DROWN;
            }
        }
    } else {
        // Fully under water. The recovery stops while under water.
        if let Some(player) = actors.players.get_mut(&ent) {
            player.time_based_damage[ITBD_DROWN_RECOVER] = 0;
            player.hud.damage_type &= !DMG_DROWNRECOVER;
        }
        let air_finished = eng.ent(ent).map_or(0.0, |v| v.air_finished);
        if time > air_finished {
            let pain_finished = eng.ent(ent).map_or(0.0, |v| v.pain_finished);
            if time > pain_finished {
                // One more point of drowning damage, to 5 at most.
                let mut dmg = eng.ent(ent).map_or(0.0, |v| v.dmg) + 1.0;
                if dmg > 5.0 {
                    dmg = 5.0;
                }
                if let Some(v) = eng.ent_mut(ent) {
                    v.dmg = dmg;
                }
                // A hurt that does not land ends the call.
                if !player_take_damage(state, actors, eng, ent, 0, 0, dmg, DMG_DROWN) {
                    return;
                }
                if let Some(v) = eng.ent_mut(ent) {
                    v.pain_finished = time + 1.0;
                }
                // The drowning damage is kept to give back on the next breath.
                if let Some(player) = actors.players.get_mut(&ent) {
                    player.drown_damage = (player.drown_damage as f32 + dmg) as i32;
                }
            }
        } else {
            // Out of air clears the drowning bits.
            if let Some(player) = actors.players.get_mut(&ent) {
                player.hud.damage_type &= !(DMG_DROWNRECOVER | DMG_DROWN);
            }
        }
    }

    // The waterlevel test and the FL_INWATER clear.
    let waterlevel = eng.ent(ent).map_or(0, |v| v.waterlevel);
    if waterlevel == 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.flags &= !FL_INWATER;
        }
        return;
    }

    // Bubbles. The air left, truncated toward zero.
    let air = since(eng.ent(ent).map_or(0.0, |v| v.air_finished), time) as i32;
    // The draws keep the original order and short-circuit: the first RANDOM_LONG, then the second
    // only when the first is 0, then the sample only when the bubbles come.
    if eng.random_long(0, 0x1f) == 0 && eng.random_long(0, AIRTIME - 1) >= air {
        let sample = match eng.random_long(0, 3) {
            0 => Some("player/pl_swim1.wav"),
            1 => Some("player/pl_swim2.wav"),
            2 => Some("player/pl_swim3.wav"),
            3 => Some("player/pl_swim4.wav"),
            _ => None,
        };
        if let Some(sample) = sample {
            eng.emit_sound(ent, CHAN_BODY, sample, 0.8, ATTN_NORM, 0, PITCH_NORM);
        }
    }

    if watertype == CONTENTS_LAVA {
        // Lava burns once dmgtime has passed.
        let dmgtime = eng.ent(ent).map_or(0.0, |v| v.dmgtime);
        if dmgtime < time {
            player_take_damage(
                state,
                actors,
                eng,
                ent,
                0,
                0,
                (waterlevel * 10) as f32,
                DMG_BURN,
            );
        }
    } else if watertype == CONTENTS_SLIME {
        // Slime hurts every frame and sets dmgtime a second ahead.
        if let Some(v) = eng.ent_mut(ent) {
            v.dmgtime = time + 1.0;
        }
        player_take_damage(
            state,
            actors,
            eng,
            ent,
            0,
            0,
            (waterlevel * 4) as f32,
            DMG_ACID,
        );
    }

    // The player is in water now, and its dmgtime clears on entry.
    if let Some(v) = eng.ent_mut(ent) {
        if v.flags & FL_INWATER == 0 {
            v.flags |= FL_INWATER;
            v.dmgtime = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::consts::{CONTENTS_LAVA, CONTENTS_SLIME, MOVETYPE_WALK};
    use crate::double::Double;

    /// A living player in water of `level` and `watertype`, already in the water (FL_INWATER),
    /// with `air_finished` as its air.
    fn swimmer(level: i32, watertype: i32, air_finished: f32) -> (Double, Tables) {
        let mut eng = Double::new(16);
        living(&mut eng, 8);
        let v = eng.ent_mut(8).expect("a player");
        v.max_health = 100.0;
        v.dmg = 2.0;
        v.movetype = MOVETYPE_WALK;
        v.waterlevel = level;
        v.watertype = watertype;
        v.flags = FL_INWATER;
        v.air_finished = air_finished;
        (eng, Tables::with_players(&[8]))
    }

    /// Drowning hurts one more each second, to 5 at most, and the damage adds up in m_idrowndmg.
    #[test]
    fn drowning_hurts_one_more_each_second_up_to_five() {
        let (mut eng, mut tables) = swimmer(3, 0, 0.0);
        let mut game = GameState::default();
        for (time, want) in [(10.0, 3.0), (11.5, 4.0), (13.0, 5.0), (14.5, 5.0)] {
            eng.set_time(time);
            water_move(&mut game, &mut tables.actors(), &mut eng, 8);
            assert_eq!(eng.ent(8).expect("a player").dmg, want, "at {time}");
        }
        assert_eq!(eng.ent(8).expect("a player").health, 83.0);
        assert_eq!(tables.players[&8].drown_damage, 17);
    }

    /// Surfacing after drowning sets the recovery bit, clears the drowning bit, and gives a new air
    /// supply and the 2 of dmg.
    #[test]
    fn surfacing_after_drowning_starts_the_recovery() {
        let (mut eng, mut tables) = swimmer(3, 0, 0.0);
        let mut game = GameState::default();
        eng.set_time(10.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_ne!(tables.players[&8].hud.damage_type & DMG_DROWN, 0);

        eng.ent_mut(8).expect("a player").waterlevel = 0;
        eng.set_time(11.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        let p = &tables.players[&8];
        assert_ne!(p.hud.damage_type & DMG_DROWNRECOVER, 0);
        assert_eq!(p.hud.damage_type & DMG_DROWN, 0);
        let v = eng.ent(8).expect("a player");
        assert_eq!(v.air_finished, 11.0 + AIRTIME as f32);
        assert_eq!(v.dmg, 2.0);
    }

    /// A dying player keeps its old air (IsAlive), and a player that was not in water gets its air
    /// without the up-for-air sound.
    #[test]
    fn only_a_living_player_breathes_and_only_a_wet_one_wades() {
        let (mut eng, mut tables) = swimmer(1, 0, 15.0);
        let mut game = GameState::default();
        eng.ent_mut(8).expect("a player").deadflag = 1;
        eng.set_time(10.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").air_finished, 15.0);

        // IsAlive's `health > 0.0f` is false for a NaN health.
        let v = eng.ent_mut(8).expect("a player");
        v.deadflag = 0;
        v.health = f32::NAN;
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").air_finished, 15.0);

        let v = eng.ent_mut(8).expect("a player");
        v.health = 100.0;
        v.flags = 0;
        v.waterlevel = 0;
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").air_finished, 22.0);
        assert!(eng.sounds.is_empty());
    }

    /// Slime hurts waterlevel * 4 on every call and sets dmgtime a second ahead.
    #[test]
    fn slime_hurts_four_a_level_every_frame() {
        let (mut eng, mut tables) = swimmer(2, CONTENTS_SLIME, 100.0);
        let mut game = GameState::default();
        eng.set_time(10.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 92.0);
        assert_eq!(eng.ent(8).expect("a player").dmgtime, 11.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 84.0);
    }

    /// Lava hurts waterlevel * 10 only once dmgtime has passed.
    #[test]
    fn lava_burns_ten_a_level_once_dmgtime_has_passed() {
        let (mut eng, mut tables) = swimmer(2, CONTENTS_LAVA, 100.0);
        let mut game = GameState::default();
        eng.ent_mut(8).expect("a player").dmgtime = 11.0;
        eng.set_time(10.0);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(
            eng.ent(8).expect("a player").health,
            100.0,
            "dmgtime is ahead"
        );
        eng.set_time(11.5);
        water_move(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 80.0);
    }
}
