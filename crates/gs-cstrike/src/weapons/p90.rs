//! CP90. Its Spawn, Deploy, PrimaryAttack, P90Fire, Reload, WeaponIdle and GetMaxSpeed are ported
//! here.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::kick::{self, Kick};
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::FL_DUCKING;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{self, Hit, PlayerAnim};
use crate::player::{Player, FL_ONGROUND};
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the shooter predicts the event, so the server does not send it back.
const FEV_NOTHOST: i32 = 1;
/// EF_MUZZLEFLASH.
const EF_MUZZLEFLASH: i32 = 2;
/// NORMAL_GUN_VOLUME and DIM_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
const DIM_GUN_FLASH: i32 = 128;
/// P90_DAMAGE, P90_RANGE_MODIFER, P90_RELOAD, P90_RELOAD_TIME and the animations.
const P90_DAMAGE: i32 = 21;
const P90_RANGE_MODIFER: f32 = 0.885;
const P90_RELOAD: i32 = 1;
const P90_RELOAD_TIME: f32 = 3.4;
const P90_IDLE1: i32 = 0;
const P90_DRAW: i32 = 2;
/// P90_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const P90_ACCURACY_DIVISOR: f32 = 175.0;
/// It returns P90_MAX_SPEED.
pub(crate) const MAX_SPEED: f32 = 245.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.0f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired) / f64::from(P90_ACCURACY_DIVISOR)
        + f64::from(0.45_f32)) as f32;
    if accuracy > 1.0 {
        1.0
    } else {
        accuracy
    }
}

/// In the air the spread is `0.3 * m_flAccuracy`. On the ground it is `0.115 * m_flAccuracy`
/// above 170 units a second of Length2D, and `0.045 * m_flAccuracy` otherwise.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(accuracy) = game.weapons.get(item).map(|w| w.accuracy) else {
        return;
    };
    let Some((flags, velocity)) = eng.ent(ent).map(|v| (v.flags, v.velocity)) else {
        return;
    };
    let factor = if flags & FL_ONGROUND == 0 {
        0.3
    } else if length_2d_f64(velocity) > 170.0 {
        0.115
    } else {
        0.045
    };
    fire(
        game,
        actors,
        eng,
        ent,
        item,
        base::spread_by(factor, accuracy),
        0.066,
    );
}

/// The fire bookkeeping runs on every call, the accuracy follows the square of the shots, and
/// an empty clip only clicks.
fn fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    cycle: f32,
) {
    let Some(row) = game.weapons.get_mut(item) else {
        return;
    };
    row.delay_fire = true;
    row.shots_fired += 1;
    row.accuracy = fire_accuracy(row.shots_fired);
    if row.clip <= 0 {
        if row.fire_on_empty {
            base::play_empty_sound(game, eng, actors.hooks, ent, item);
            let next = base::get_next_attack_delay(game, eng, item, 0.2);
            if let Some(row) = game.weapons.get_mut(item) {
                row.next_primary_attack = next;
            }
        }
        game.bots
            .on_player_event(actors.hooks, eng, ent, Deed::FiredOnEmpty);
        return;
    }
    row.clip -= 1;

    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    let Some((v_angle, punch, origin, view_ofs)) = eng
        .ent(ent)
        .map(|v| (v.v_angle, v.punchangle, v.origin, v.view_ofs))
    else {
        return;
    };
    let aim = [0, 1, 2].map(|k| v_angle[k] + punch[k]);
    let [forward, right, up] = crate::make_vectors(aim);
    let Some(p) = actors.players.get_mut(&ent) else {
        return;
    };
    anim::set_animation(
        &mut game.bots,
        eng,
        &mut p.anim,
        ent,
        PlayerAnim::Attack1,
        &Hit::default(),
        actors.hooks,
    );
    p.weapon_volume = NORMAL_GUN_VOLUME;
    p.weapon_flash = DIM_GUN_FLASH;
    let seed = p.random_seed;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 1, the 5.7mm bullet.
    let vec_ret = bullets::fire_bullets3(
        game,
        actors,
        eng,
        ent,
        ent,
        &Shot {
            src,
            dir: forward,
            spread,
            distance: 8192.0,
            penetration: 1,
            bullet: Bullet::Player57mm,
            damage: P90_DAMAGE,
            range_modifier: P90_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: bparam1 is 5, not a flag.
    let index = game.weapon_precache[WeaponId::P90 as usize].events[0];
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            origin: [0.0; 3],
            angles: [0.0; 3],
            fparam1: vec_ret[0],
            fparam2: vec_ret[1],
            iparam1: base::event_int(punch[0], 100.0),
            iparam2: base::event_int(punch[1], 100.0),
            bparam1: 5,
            bparam2: 0,
        },
    );

    // The next attacks wait for the cycle, the idle waits 2 seconds, and the kick is the state's
    // KickBack.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 2.0;
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    let kick = if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 0.9,
            lateral_base: 0.45,
            up_modifier: 0.35,
            lateral_modifier: 0.04,
            up_max: 5.25,
            lateral_max: 3.5,
            direction_change: 4,
        }
    } else if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 0.45,
            lateral_base: 0.3,
            up_modifier: 0.2,
            lateral_modifier: 0.0275,
            up_max: 4.0,
            lateral_max: 2.25,
            direction_change: 7,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.275,
            lateral_base: 0.2,
            up_modifier: 0.125,
            lateral_modifier: 0.02,
            up_max: 3.0,
            lateral_max: 1.0,
            direction_change: 9,
        }
    } else {
        Kick {
            up_base: 0.3,
            lateral_base: 0.225,
            up_modifier: 0.125,
            lateral_modifier: 0.02,
            up_max: 3.25,
            lateral_max: 1.25,
            direction_change: 8,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::P90);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        P90_RELOAD,
        P90_RELOAD_TIME,
    ) {
        if let Some(p) = actors.players.get_mut(&ent) {
            anim::set_animation(
                &mut game.bots,
                eng,
                &mut p.anim,
                ent,
                PlayerAnim::Reload,
                &Hit::default(),
                actors.hooks,
            );
        }
        if let Some(row) = game.weapons.get_mut(item) {
            row.accuracy = 0.2;
            row.shots_fired = 0;
        }
    }
}

/// `base::weapon_idle` makes the GetAutoaimVector call.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some(timer) = game.weapons.get(item).map(|w| w.time_weapon_idle) else {
        return;
    };
    if timer > 0.0 {
        return;
    }
    if let Some(row) = game.weapons.get_mut(item) {
        row.time_weapon_idle = 20.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        P90_IDLE1,
        base::use_decrement(WeaponId::P90),
        actors.hooks,
    );
}

/// The shots and the delay flag are cleared, the accuracy is 0.2, then DefaultDeploy runs with
/// "carbine" as the extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(row) = game.weapons.get_mut(item) {
        row.shots_fired = 0;
        row.delay_fire = false;
    }
    base::set_accuracy(game, item, 0.2);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_p90.mdl",
            world: "models/p_p90.mdl",
            anim: P90_DRAW,
            ext: "carbine",
            skiplocal: base::use_decrement(WeaponId::P90),
        },
        hooks,
    )
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy
/// and shots of are not set here: Deploy sets them before any shot.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::P90)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand};
    use crate::Game;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' square by the float 175.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 1.0f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.4557143_f32);
        assert_eq!(fire_accuracy(2), 0.47285712_f32);
        assert_eq!(fire_accuracy(5), 0.5928571_f32);
        assert_eq!(fire_accuracy(9), 0.9128571_f32);
        assert_eq!(fire_accuracy(10), 1.0_f32);
    }

    /// The first shot leaves at Deploy's accuracy 0.2, so the ground spread below 170 units a
    /// second is 0.045 x 0.2. It takes one round and waits the cycle 0.066.
    #[test]
    fn a_first_shot_spends_one_round_and_waits_0_066_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_p90", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the p90");
        assert_eq!(w.clip, 49);
        assert!(
            near(w.next_primary_attack, 0.066),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::P90 as usize].events[0]
        );
        assert_eq!(args.bparam1, 5, "bparam1 is 5");
    }

    /// The GetMaxSpeed of the p90 is P90_MAX_SPEED, 245.
    #[test]
    fn the_p90_max_speed_is_245() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_p90", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 245.0);
    }
}
