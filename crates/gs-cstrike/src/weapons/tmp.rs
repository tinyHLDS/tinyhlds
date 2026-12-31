//! CTMP. Its Spawn, Deploy, PrimaryAttack, TMPFire, Reload and WeaponIdle are ported here.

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
/// NORMAL_GUN_VOLUME. The tmp has no muzzle flash, so no DIM_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
/// TMP_DAMAGE, TMP_RANGE_MODIFER, TMP_RELOAD, TMP_RELOAD_TIME, the animations and TMP_MAX_SPEED.
const TMP_DAMAGE: i32 = 20;
const TMP_RANGE_MODIFER: f32 = 0.85;
const TMP_RELOAD: i32 = 1;
const TMP_RELOAD_TIME: f32 = 2.12;
const TMP_IDLE1: i32 = 0;
const TMP_DRAW: i32 = 2;
/// TMP_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const TMP_ACCURACY_DIVISOR: f32 = 200.0;
/// TMP_MAX_SPEED, which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 250.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.4f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired * shots_fired)
        / f64::from(TMP_ACCURACY_DIVISOR)
        + f64::from(0.55_f32)) as f32;
    if accuracy > 1.4 {
        1.4
    } else {
        accuracy
    }
}

/// In the air the spread is `0.25 * m_flAccuracy`, and on the ground `0.03 * m_flAccuracy`.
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
    let Some(flags) = eng.ent(ent).map(|v| v.flags) else {
        return;
    };
    let factor = if flags & FL_ONGROUND == 0 { 0.25 } else { 0.03 };
    fire(
        game,
        actors,
        eng,
        ent,
        item,
        base::spread_by(factor, accuracy),
        0.07,
    );
}

/// The fire bookkeeping runs on every call, the accuracy follows the cube of the shots, and an
/// empty clip only clicks.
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
    let seed = p.random_seed;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 1, the 9mm bullet.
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
            bullet: Bullet::Player9mm,
            damage: TMP_DAMAGE,
            range_modifier: TMP_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: bparam1 is 5, not a flag.
    let index = game.weapon_precache[WeaponId::Tmp as usize].events[0];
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
            up_base: 1.1,
            lateral_base: 0.5,
            up_modifier: 0.35,
            lateral_modifier: 0.045,
            up_max: 4.5,
            lateral_max: 3.5,
            direction_change: 6,
        }
    } else if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 0.8,
            lateral_base: 0.4,
            up_modifier: 0.2,
            lateral_modifier: 0.03,
            up_max: 3.0,
            lateral_max: 2.5,
            direction_change: 7,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.7,
            lateral_base: 0.35,
            up_modifier: 0.125,
            lateral_modifier: 0.025,
            up_max: 2.5,
            lateral_max: 2.0,
            direction_change: 10,
        }
    } else {
        Kick {
            up_base: 0.725,
            lateral_base: 0.375,
            up_modifier: 0.15,
            lateral_modifier: 0.025,
            up_max: 2.75,
            lateral_max: 2.25,
            direction_change: 9,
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
    let clip_size = game.registry.max_clip(WeaponId::Tmp);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        TMP_RELOAD,
        TMP_RELOAD_TIME,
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
        TMP_IDLE1,
        base::use_decrement(WeaponId::Tmp),
        actors.hooks,
    );
}

/// The accuracy is 0.2, the shots and the delay flag are cleared, then DefaultDeploy runs with
/// "onehanded" as the extension.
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
            view: "models/v_tmp.mdl",
            world: "models/p_tmp.mdl",
            anim: TMP_DRAW,
            ext: "onehanded",
            skiplocal: base::use_decrement(WeaponId::Tmp),
        },
        hooks,
    )
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy
/// and shots of are not set here: Deploy sets them before any shot.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::Tmp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand, IN_ATTACK};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' cube by the float 200.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 1.4f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.555_f32);
        assert_eq!(fire_accuracy(2), 0.59000003_f32);
        assert_eq!(fire_accuracy(5), 1.175_f32);
        assert_eq!(fire_accuracy(6), 1.4_f32);
    }

    /// The first shot leaves at Deploy's accuracy 0.2, so the spread is 0.03 x 0.2 = 0.006 on the
    /// ground. It takes one round, and the next attack waits the cycle 0.07.
    #[test]
    fn a_first_shot_spends_one_round_and_waits_0_07_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_tmp", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the tmp");
        assert_eq!(w.clip, 29);
        assert!(
            near(w.next_primary_attack, 0.07),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::Tmp as usize].events[0]
        );
        assert_eq!(args.bparam1, 5, "bparam1 is 5");
    }

    /// An empty tmp clicks with the rifle's dry fire and waits 0.2 seconds.
    #[test]
    fn an_empty_tmp_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_tmp", &Default::default());
        game.state.weapons.get_mut(item).expect("the tmp").clip = 0;
        eng.set_time(2.0);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);
        let dry = eng
            .sounds
            .iter()
            .filter(|s| s.2 == "weapons/dryfire_rifle.wav")
            .count();
        assert_eq!(dry, 1);
        assert!(eng.events.is_empty());
        let next = game
            .state
            .weapons
            .get(item)
            .expect("the tmp")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The GetMaxSpeed of the tmp is TMP_MAX_SPEED.
    #[test]
    fn the_tmp_max_speed_is_250() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_tmp", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 250.0);
    }
}
