//! CM249: Spawn, Deploy, PrimaryAttack, M249Fire, Reload and WeaponIdle. The machine gun has no
//! SecondaryAttack (has_secondary_attack).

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
/// EF_MUZZLEFLASH (BIT(1)).
const EF_MUZZLEFLASH: i32 = 2;
/// NORMAL_GUN_VOLUME and BRIGHT_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
const BRIGHT_GUN_FLASH: i32 = 512;
/// M249_DAMAGE and M249_RANGE_MODIFER.
const M249_DAMAGE: i32 = 32;
const M249_RANGE_MODIFER: f32 = 0.97;
/// M249_RELOAD_TIME.
const M249_RELOAD_TIME: f32 = 4.7;
/// The m249 animations: M249_IDLE1, M249_RELOAD and M249_DRAW.
const M249_IDLE1: i32 = 0;
const M249_RELOAD: i32 = 3;
const M249_DRAW: i32 = 4;
/// M249_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const M249_ACCURACY_DIVISOR: f32 = 175.0;
/// M249_MAX_SPEED, which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 220.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 0.9f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired * shots_fired)
        / f64::from(M249_ACCURACY_DIVISOR)
        + f64::from(0.4_f32)) as f32;
    if accuracy > 0.9 {
        0.9
    } else {
        accuracy
    }
}

/// In the air the spread is `0.045 + 0.5 * m_flAccuracy`, moving over 140 units `0.045 + 0.095 *
/// m_flAccuracy`, and standing `0.03 * m_flAccuracy`.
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
    let speed = length_2d_f64(velocity);
    let spread = if flags & FL_ONGROUND == 0 {
        base::spread_plus(0.045, 0.5, accuracy)
    } else if speed > 140.0 {
        base::spread_plus(0.045, 0.095, accuracy)
    } else {
        base::spread_by(0.03, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, 0.1);
}

/// The shots counter rises and the accuracy follows it before the clip check, so an empty clip
/// still raises the accuracy and only clicks (the 0.2 s delay).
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

    // SetAnimation(PLAYER_ATTACK1), then UTIL_MakeVectors(v_angle + punchangle).
    let Some((v_angle, punch, origin, view_ofs)) = eng
        .ent(ent)
        .map(|v| (v.v_angle, v.punchangle, v.origin, v.view_ofs))
    else {
        return;
    };
    let angles = [0, 1, 2].map(|k| v_angle[k] + punch[k]);
    let [forward, right, up] = crate::make_vectors(angles);
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);
    let seed = match actors.players.get_mut(&ent) {
        Some(p) => {
            let hit = Hit {
                group: p.last_hit_group,
                ..Hit::default()
            };
            anim::set_animation(
                &mut game.bots,
                eng,
                &mut p.anim,
                ent,
                PlayerAnim::Attack1,
                &hit,
                actors.hooks,
            );
            p.random_seed
        }
        None => 0,
    };

    // FireBullets3: 8192 units, penetration 2, the 5.56 bullet, and the spread drawn from the
    // shared seed.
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
            penetration: 2,
            bullet: Bullet::Player556mm,
            damage: M249_DAMAGE,
            range_modifier: M249_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the punch is int(punch * 100), and the flags are FALSE.
    let index = game.weapon_precache[WeaponId::M249 as usize].events[0];
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            fparam1: vec_ret[0],
            fparam2: vec_ret[1],
            iparam1: base::event_int(punch[0], 100.0),
            iparam2: base::event_int(punch[1], 100.0),
            bparam1: 0,
            bparam2: 0,
            ..EventArgs::default()
        },
    );
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = NORMAL_GUN_VOLUME;
        p.weapon_flash = BRIGHT_GUN_FLASH;
    }

    // The next attacks wait for the cycle, and the idle waits 1.6 s.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 1.6;
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    // The kick ladder: airborne first, then moving, ducking, and standing.
    let kick = if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 1.8,
            lateral_base: 0.65,
            up_modifier: 0.45,
            lateral_modifier: 0.125,
            up_max: 5.0,
            lateral_max: 3.5,
            direction_change: 8,
        }
    } else if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 1.1,
            lateral_base: 0.5,
            up_modifier: 0.3,
            lateral_modifier: 0.06,
            up_max: 4.0,
            lateral_max: 3.0,
            direction_change: 8,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.75,
            lateral_base: 0.325,
            up_modifier: 0.25,
            lateral_modifier: 0.025,
            up_max: 3.5,
            lateral_max: 2.5,
            direction_change: 9,
        }
    } else {
        Kick {
            up_base: 0.8,
            lateral_base: 0.35,
            up_modifier: 0.3,
            lateral_modifier: 0.03,
            up_max: 3.75,
            lateral_max: 3.0,
            direction_change: 9,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

/// The accuracy (0.2), the delay flag and the shots are cleared when DefaultReload starts the
/// reload.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::M249);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        M249_RELOAD,
        M249_RELOAD_TIME,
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
            row.delay_fire = false;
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
        M249_IDLE1,
        base::use_decrement(WeaponId::M249),
        actors.hooks,
    );
}

/// The accuracy (0.2) and the shots are cleared, then DefaultDeploy runs with "m249" as the
/// extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::set_accuracy(game, item, 0.2);
    if let Some(row) = game.weapons.get_mut(item) {
        row.shots_fired = 0;
    }
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_m249.mdl",
            world: "models/p_m249.mdl",
            anim: M249_DRAW,
            ext: "m249",
            skiplocal: base::use_decrement(WeaponId::M249),
        },
        hooks,
    )
}

/// The base Spawn runs first, then the accuracy (0.2) and the shots (0) are set.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::M249);
    base::set_accuracy(game, ent, 0.2);
    if let Some(row) = game.weapons.get_mut(ent) {
        row.shots_fired = 0;
    }
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::info::item_info;
    use crate::weapons::smg_test::{set_556_reserve, smg_in_hand};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' cube by the float 175.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 0.9f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.4057143_f32);
        assert_eq!(fire_accuracy(2), 0.4457143_f32);
        assert_eq!(fire_accuracy(4), 0.7657143_f32);
        assert_eq!(fire_accuracy(5), 0.9_f32);
    }

    /// The standing spread is `0.03 * acc`, and the air and moving ones are the double literals
    /// `0.045 + 0.5 * acc` and `0.045 + 0.095 * acc`.
    #[test]
    fn the_spreads_are_the_double_literals_times_the_accuracy() {
        assert!(near(base::spread_by(0.03, 0.2), 0.006));
        assert!(near(base::spread_plus(0.045, 0.5, 0.2), 0.145));
        assert!(near(base::spread_plus(0.045, 0.095, 0.2), 0.064));
    }

    /// A shot spends a clip round, leaves the reserve alone, and waits the 0.1 cycle.
    #[test]
    fn a_shot_spends_a_clip_round_and_no_reserve() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m249", &Default::default());
        set_556_reserve(&mut game, 200);
        let before = game.state.weapons.get(item).expect("the m249").clip;
        crate::weapons::smg_test::press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the m249");
        assert_eq!(w.clip, before - 1);
        assert!(
            near(w.next_primary_attack, 0.1),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(game.players[&1].ammo_556nato, 200);
        assert_eq!(eng.events.len(), 1);
    }

    /// An empty m249 clicks once and waits 0.2 s.
    #[test]
    fn an_empty_m249_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m249", &Default::default());
        game.state.weapons.get_mut(item).expect("the m249").clip = 0;
        eng.set_time(2.0);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = crate::weapons::smg_test::IN_ATTACK;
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
            .expect("the m249")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The reload takes M249_RELOAD_TIME (4.7 s) and fills the clip from the 5.56 box reserve, and
    /// the accuracy and the shots are cleared.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_and_clears_the_accuracy() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m249", &Default::default());
        let max = item_info(WeaponId::M249).expect("the m249 info").max_clip;
        let ammo = game.state.registry.ammo_index(Some("556NatoBox")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 200;
        {
            let w = game.state.weapons.get_mut(item).expect("the m249");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = crate::weapons::smg_test::IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the m249").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the m249").in_reload && frames < 40 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(
            frames >= 9,
            "4.7 seconds is ten half-second frames, the first already run"
        );
        let w = game.state.weapons.get(item).expect("the m249");
        assert_eq!(w.clip, max);
        assert_eq!(w.accuracy, 0.2);
        assert_eq!(w.shots_fired, 0);
        assert_eq!(game.players[&1].ammo[ammo], 200 - max);
    }

    /// GetMaxSpeed is M249_MAX_SPEED, 220.
    #[test]
    fn the_m249_max_speed_is_220() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m249", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 220.0);
    }
}
