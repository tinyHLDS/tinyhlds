//! The view kick of the automatic weapons (CBasePlayerWeapon::KickBack), shared by the SMGs,
//! rifles, shotguns and the M249.

use gs_hooks::surface::EngineApi;

use crate::combat::random::shared_random_float;
use crate::entity::GameState;

/// The seven arguments of KickBack, in its order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kick {
    pub(crate) up_base: f32,
    pub(crate) lateral_base: f32,
    pub(crate) up_modifier: f32,
    pub(crate) lateral_modifier: f32,
    pub(crate) up_max: f32,
    pub(crate) lateral_max: f32,
    pub(crate) direction_change: i32,
}

/// The kick is the bases, grown by m_iShotsFired times the
/// modifiers after the first shot. The pitch moves only while it is above -up_max, and stops
/// there; the yaw moves the way m_iDirection points only while it is within lateral_max, and
/// stops there. A maximum of 0 has no bound. The RANDOM_LONG(0, direction_change) draw runs only
/// for a direction_change above 0, and a 0 flips the direction. The kick is not stored (x87), so
/// it is kept in f64, and the punch is rounded once.
pub(crate) fn kick_back(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    item: u16,
    k: &Kick,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.kick_back.dispatch(
        &mut (),
        eng,
        item,
        k.up_base,
        k.lateral_base,
        k.up_modifier,
        k.lateral_modifier,
        k.up_max,
        k.lateral_max,
        k.direction_change,
        |_,
         eng,
         item,
         up_base,
         lateral_base,
         up_modifier,
         lateral_modifier,
         up_max,
         lateral_max,
         direction_change| {
            let k = Kick {
                up_base,
                lateral_base,
                up_modifier,
                lateral_modifier,
                up_max,
                lateral_max,
                direction_change,
            };
            kick_back_port(game, eng, item, &k);
        },
    );
}

fn kick_back_port(game: &mut GameState, eng: &mut dyn EngineApi, item: u16, k: &Kick) {
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    let (mut up, mut lateral) = (f64::from(k.up_base), f64::from(k.lateral_base));
    if w.shots_fired > 1 {
        let shots = f64::from(w.shots_fired);
        up += shots * f64::from(k.up_modifier);
        lateral += shots * f64::from(k.lateral_modifier);
    }
    if let Some(v) = w.owner.and_then(|owner| eng.ent_mut(owner)) {
        let [x, y, _] = v.punchangle.map(f64::from);
        if k.up_max == 0.0 {
            v.punchangle[0] = (x - up) as f32;
        } else if v.punchangle[0] > -k.up_max {
            v.punchangle[0] = ((x - up) as f32).max(-k.up_max);
        }
        if k.lateral_max == 0.0 {
            let sign = if w.direction { 1.0 } else { -1.0 };
            v.punchangle[1] = (y + lateral * sign) as f32;
        } else if v.punchangle[1].abs() < k.lateral_max {
            v.punchangle[1] = if w.direction {
                ((y + lateral) as f32).min(k.lateral_max)
            } else {
                ((y - lateral) as f32).max(-k.lateral_max)
            };
        }
    }
    if k.direction_change > 0 && eng.random_long(0, k.direction_change) == 0 {
        w.direction = !w.direction;
    }
}

/// The kick of the g3sg1 and the sg550: the punch's x drops by a random 0.75 to 1.75 plus a quarter
/// of itself, and the y gains a random -0.75 to 0.25: UTIL_SharedRandomFloat(-0.75, 0.75) cuts the
/// width 1.5 to the integer 1. m_iDirection is set to 1. `seed` is the player's shared seed.
pub(crate) fn auto_sniper_kick(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    item: u16,
    seed: u32,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    w.direction = true;
    let punch = w
        .owner
        .and_then(|owner| eng.ent(owner))
        .map_or(0.0, |v| v.punchangle[0]);
    let kick = Kick {
        up_base: shared_random_float(seed.wrapping_add(4), 0.75, 1.75) + punch * 0.25,
        lateral_base: shared_random_float(seed.wrapping_add(5), -0.75, 0.75),
        up_modifier: 0.0,
        lateral_modifier: 0.0,
        up_max: 0.0,
        lateral_max: 0.0,
        direction_change: 0,
    };
    kick_back(game, eng, item, &kick, hooks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::base::Weapon;
    use crate::weapons::WeaponId;

    const ITEM: u16 = 9;
    const OWNER: u16 = 1;

    /// The MP5's standing kick.
    const MP5: Kick = Kick {
        up_base: 0.25,
        lateral_base: 0.175,
        up_modifier: 0.125,
        lateral_modifier: 0.02,
        up_max: 2.25,
        lateral_max: 1.25,
        direction_change: 10,
    };

    fn held(shots: i32, direction: bool) -> (GameState, Double) {
        let mut game = GameState::default();
        let mut w = Weapon::new(WeaponId::Mp5n);
        w.owner = Some(OWNER);
        w.shots_fired = shots;
        w.direction = direction;
        game.weapons.set(ITEM, w);
        (game, Double::new(16))
    }

    fn punch(eng: &Double) -> [f32; 3] {
        eng.ent(OWNER).expect("the owner").punchangle
    }

    /// The first shot kicks by the bases: up 0.25, and the yaw moves by 0.175 the way m_iDirection
    /// points.
    #[test]
    fn the_first_shot_kicks_by_the_bases() {
        let (mut game, mut eng) = held(1, true);
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(punch(&eng)[0], -0.25);
        assert_eq!(punch(&eng)[1], 0.175);

        let (mut game, mut eng) = held(1, false);
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(punch(&eng)[1], -0.175);
    }

    /// The fourth shot kicks by base + shots x modifier, rounded once into the punch: 0.25 + 4 x
    /// 0.125 and 0.175 + 4 x 0.02.
    #[test]
    fn later_shots_kick_by_the_shot_count() {
        let (mut game, mut eng) = held(4, true);
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(punch(&eng)[0], -(0.25 + 4.0 * f64::from(0.125f32)) as f32);
        assert_eq!(
            punch(&eng)[1],
            (f64::from(0.175f32) + 4.0 * f64::from(0.02f32)) as f32
        );
    }

    /// At 60 shots (60 x 0.125 + 0.25 = 7.75 up, 60 x 0.02 + 0.175 = 1.375 sideways) the pitch
    /// stops at -up_max and the yaw at lateral_max either way.
    #[test]
    fn the_kick_is_clamped_at_the_maxima() {
        let (mut game, mut eng) = held(60, true);
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(punch(&eng)[0], -2.25);
        assert_eq!(punch(&eng)[1], 1.25);

        let (mut game, mut eng) = held(60, false);
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(punch(&eng)[1], -1.25);
    }

    /// Each kick makes one engine RANDOM_LONG(0, direction_change) draw, and a 0 flips
    /// m_iDirection. With direction_change 0, as the shotguns pass, there is no draw and no flip.
    #[test]
    fn each_kick_draws_once_and_a_zero_flips_the_direction() {
        let (mut game, mut eng) = held(1, true);
        let mut expected = eng.random.clone();
        let flips = expected.random_long(0, 10) == 0;
        kick_back(&mut game, &mut eng, ITEM, &MP5, &Default::default());
        assert_eq!(format!("{:?}", eng.random), format!("{expected:?}"));
        let direction = game.weapons.get(ITEM).expect("the mp5").direction;
        assert_eq!(direction, !flips);

        let (mut game, mut eng) = held(1, true);
        let shotgun = Kick {
            direction_change: 0,
            ..MP5
        };
        let before = format!("{:?}", eng.random);
        kick_back(&mut game, &mut eng, ITEM, &shotgun, &Default::default());
        assert_eq!(format!("{:?}", eng.random), before);
        assert!(game.weapons.get(ITEM).expect("the mp5").direction);
    }
}
