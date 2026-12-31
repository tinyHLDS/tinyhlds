//! The tactical shield in combat: whether a hit lands on the raised shield, and the ricochet
//! a shield hit makes.

use gs_hooks::surface::{EngineApi, TraceResult};

use crate::combat::blood::sparks;
use crate::combat::trace_attack::HITGROUP_SHIELD;
use crate::consts::{ATTN_NORM, CHAN_VOICE, PITCH_NORM, VOL_NORM};
use crate::entity::GameState;
use crate::player::Player;
use crate::weapons::WeaponId;

/// A player holding the C4, or with no shield, is never hit on the shield; otherwise the hit
/// is a shield hit when the trace's hit group is the shield. A hit beside a drawn shield leaves
/// the victim's vectors in gpGlobals, where a gib shooter reads them.
pub(crate) fn is_hitting_shield(
    game: &GameState,
    eng: &dyn EngineApi,
    victim: u16,
    player: &Player,
    tr: &TraceResult,
) -> bool {
    let holds_c4 = player
        .active
        .and_then(|item| game.weapons.get(item))
        .is_some_and(|row| row.id == WeaponId::C4);
    if holds_c4 || !player.has_shield() {
        return false;
    }
    if tr.hitgroup == HITGROUP_SHIELD {
        return true;
    }
    if player.shield_drawn {
        if let Some(v) = eng.ent(victim) {
            crate::make_vectors(v.angles);
        }
    }
    false
}

/// A metal ricochet on CHAN_VOICE (RANDOM_LONG(0, 1) picks the sample), sparks at the end of the
/// trace, then the kick of the view: up to 4 degrees in x and 5 in z, each a random share of the
/// damage. An angle that is already that large is left alone, and draws nothing.
pub(crate) fn hit_shield(eng: &mut dyn EngineApi, ent: u16, damage: f32, tr: &TraceResult) {
    let sample = if eng.random_long(0, 1) != 0 {
        "weapons/ric_metal-1.wav"
    } else {
        "weapons/ric_metal-2.wav"
    };
    eng.emit_sound(ent, CHAN_VOICE, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
    sparks(eng, tr.end_pos);
    for (axis, limit) in [(0, 4.0), (2, 5.0)] {
        let Some(punch) = eng.ent(ent).map(|v| v.punchangle[axis]) else {
            return;
        };
        if punch.abs() < limit {
            let limit = f64::from(limit);
            let kick = f64::from(damage) * eng.random_float(-0.15, 0.15);
            if let Some(v) = eng.ent_mut(ent) {
                v.punchangle[axis] = kick.clamp(-limit, limit) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use gs_engine::random::EngineRandom;

    /// A hit beside a drawn shield leaves the victim's vectors in gpGlobals; a shield hit, and a
    /// shield on the back, leave them alone.
    #[test]
    fn a_hit_beside_a_drawn_shield_leaves_the_victims_vectors() {
        let game = GameState::default();
        let mut eng = Double::new(16);
        eng.ent_mut(1).unwrap().angles = [0.0, 90.0, 0.0];
        let old = [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];
        let turned = gs_bsp::mathlib::angle_vectors([0.0, 90.0, 0.0]);
        for (drawn, hitgroup, want) in [
            (true, HITGROUP_SHIELD, old),
            (false, 1, old),
            (true, 1, turned),
        ] {
            crate::set_global_vectors(old);
            let player = Player {
                owns_shield: true,
                shield_drawn: drawn,
                ..Player::default()
            };
            let tr = TraceResult {
                hitgroup,
                ..TraceResult::default()
            };
            let hit = is_hitting_shield(&game, &eng, 1, &player, &tr);
            assert_eq!(hit, hitgroup == HITGROUP_SHIELD);
            assert_eq!(crate::global_vectors(), want, "{drawn} {hitgroup}");
        }
    }

    /// A shield hit: the ricochet, then each angle is kicked within its limit, and an angle past
    /// its limit keeps its value and takes no random number.
    #[test]
    fn a_shield_hit_kicks_only_the_angles_below_their_limit() {
        for (start, damage) in [
            ([0.0, 0.0, 0.0], 20.0_f32),
            ([0.0, 0.0, 0.0], 900.0),
            ([-4.0, 0.0, 4.9], 20.0),
            ([3.9, 0.0, -5.0], 20.0),
            ([4.0, 0.0, 5.0], 20.0),
        ] {
            let mut eng = Double::new(16);
            eng.random = EngineRandom::from_idum(-7);
            let mut original = eng.random.clone();
            eng.ent_mut(7).unwrap().punchangle = start;
            hit_shield(&mut eng, 7, damage, &TraceResult::default());

            let sample = if original.random_long(0, 1) != 0 {
                "weapons/ric_metal-1.wav"
            } else {
                "weapons/ric_metal-2.wav"
            };
            let mut want = start;
            if start[0].abs() < 4.0 {
                let kick = f64::from(damage) * original.random_float(-0.15, 0.15);
                want[0] = kick.clamp(-4.0, 4.0) as f32;
            }
            if start[2].abs() < 5.0 {
                let kick = f64::from(damage) * original.random_float(-0.15, 0.15);
                want[2] = kick.clamp(-5.0, 5.0) as f32;
            }
            assert_eq!(eng.ent(7).unwrap().punchangle, want, "from {start:?}");
            assert_eq!(eng.random.idum(), original.idum(), "draws from {start:?}");
            assert_eq!(
                eng.sounds,
                vec![(
                    7,
                    CHAN_VOICE,
                    sample.to_string(),
                    VOL_NORM,
                    ATTN_NORM,
                    0,
                    PITCH_NORM
                )]
            );
        }
    }
}
