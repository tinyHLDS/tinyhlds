//! CAK47: Spawn, Deploy, PrimaryAttack, AK47Fire, Reload and WeaponIdle. Its SecondaryAttack is
//! empty and is not dispatched: the AK47 has no secondary attack (has_secondary_attack).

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
/// AK47_DAMAGE, AK47_RANGE_MODIFER and AK47_RELOAD_TIME. The damage is an int in FireBullets3.
const AK47_DAMAGE: i32 = 36;
const AK47_RANGE_MODIFER: f32 = 0.98;
const AK47_RELOAD_TIME: f32 = 2.45;
/// The ak47 animations: AK47_IDLE1, AK47_RELOAD and AK47_DRAW.
const AK47_IDLE1: i32 = 0;
const AK47_RELOAD: i32 = 1;
const AK47_DRAW: i32 = 2;
/// AK47_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const AK47_ACCURACY_DIVISOR: f32 = 200.0;
/// AK47_MAX_SPEED, which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 221.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.25f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired * shots_fired)
        / f64::from(AK47_ACCURACY_DIVISOR)
        + f64::from(0.35_f32)) as f32;
    if accuracy > 1.25 {
        1.25
    } else {
        accuracy
    }
}

/// In the air the spread is `0.04 + 0.4 * m_flAccuracy`, moving over 140 units `0.04 + 0.07 *
/// m_flAccuracy`, and standing `0.0275 * m_flAccuracy`. The accuracy is the one before this shot.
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
        base::spread_plus(0.04, 0.4, accuracy)
    } else if speed > 140.0 {
        base::spread_plus(0.04, 0.07, accuracy)
    } else {
        base::spread_by(0.0275, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, 0.0955);
}

/// The fire bookkeeping runs on every call: the shots counter rises, the accuracy follows the
/// count, and an empty clip only clicks (the 0.2 s delay).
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

    // FireBullets3: 8192 units, penetration 2, the 7.62 bullet, and the spread drawn from the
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
            bullet: Bullet::Player762mm,
            damage: AK47_DAMAGE,
            range_modifier: AK47_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, the punch its ints (x100).
    let index = game.weapon_precache[WeaponId::Ak47 as usize].events[0];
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
            ..EventArgs::default()
        },
    );
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = NORMAL_GUN_VOLUME;
        p.weapon_flash = BRIGHT_GUN_FLASH;
    }

    // The next attacks wait for the cycle, the idle waits 1.9 s, and the kick is the state's
    // KickBack.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 1.9;
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    let kick = if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 1.5,
            lateral_base: 0.45,
            up_modifier: 0.225,
            lateral_modifier: 0.05,
            up_max: 6.5,
            lateral_max: 2.5,
            direction_change: 7,
        }
    } else if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 2.0,
            lateral_base: 1.0,
            up_modifier: 0.5,
            lateral_modifier: 0.35,
            up_max: 9.0,
            lateral_max: 6.0,
            direction_change: 5,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.9,
            lateral_base: 0.35,
            up_modifier: 0.15,
            lateral_modifier: 0.025,
            up_max: 5.5,
            lateral_max: 1.5,
            direction_change: 9,
        }
    } else {
        Kick {
            up_base: 1.0,
            lateral_base: 0.375,
            up_modifier: 0.175,
            lateral_modifier: 0.0375,
            up_max: 5.75,
            lateral_max: 1.75,
            direction_change: 8,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

/// The accuracy, the shots and the delay flag are cleared when DefaultReload starts the reload.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Ak47);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        AK47_RELOAD,
        AK47_RELOAD_TIME,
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
            row.delay_fire = false;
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
        AK47_IDLE1,
        base::use_decrement(WeaponId::Ak47),
        actors.hooks,
    );
}

/// The accuracy and the shots are cleared, then DefaultDeploy runs with "ak47" as the extension.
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
            view: "models/v_ak47.mdl",
            world: "models/p_ak47.mdl",
            anim: AK47_DRAW,
            ext: "ak47",
            skiplocal: base::use_decrement(WeaponId::Ak47),
        },
        hooks,
    )
}

/// The Precache, the model and the default give come from the base Spawn. The accuracy (0.2) and
/// the shots (0) are set after it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Ak47);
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
    use crate::weapons::smg_test::{press_attack, smg_in_hand, IN_ATTACK, IN_RELOAD};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' cube by the float 200.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 1.25f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.355_f32);
        assert_eq!(fire_accuracy(2), 0.39_f32);
        assert_eq!(fire_accuracy(5), 0.975_f32);
        assert_eq!(fire_accuracy(6), 1.25_f32);
    }

    /// The spreads are `0.04 + 0.4 * acc` in the air and `0.0275 * acc` on the ground.
    #[test]
    fn the_spreads_are_the_double_literals_times_the_accuracy() {
        assert!(near(base::spread_plus(0.04, 0.4, 0.35), 0.18));
        assert!(near(base::spread_plus(0.04, 0.07, 0.35), 0.0645));
        assert!(near(base::spread_by(0.0275, 0.35), 0.009_625));
    }

    /// The first shot is straight (accuracy 0 from Deploy gives spread 0), spends one round, waits
    /// the 0.0955 cycle, and kicks the standing view up by up_base 1.0.
    #[test]
    fn a_first_shot_spends_one_round_and_kicks_up() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        let before = game.state.weapons.get(item).expect("the ak47").clip;
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the ak47");
        assert_eq!(w.clip, before - 1);
        assert!(
            near(w.next_primary_attack, 0.0955),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::Ak47 as usize].events[0]
        );
        assert!(args.fparam1.abs() < 0.05, "{}", args.fparam1);
        assert_eq!(args.bparam1, 0);
        assert!(eng.ent(1).expect("client 1").punchangle[0] < 0.0);
    }

    /// Ten shots 0.1 seconds apart reach the 1.25 clamp at the sixth, and the vertical kick never
    /// passes up_max 5.75 nor the lateral kick lateral_max 1.75.
    #[test]
    fn ten_held_shots_clamp_the_accuracy_and_the_kick() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        for i in 0..10 {
            eng.set_time(0.1 * i as f32);
            game.state
                .weapons
                .get_mut(item)
                .expect("the ak47")
                .next_primary_attack = 0.0;
            press_attack(&mut game, &mut eng);
        }
        let w = game.state.weapons.get(item).expect("the ak47");
        assert_eq!(w.shots_fired, 10);
        assert_eq!(w.accuracy, 1.25);
        let punch = eng.ent(1).expect("client 1").punchangle;
        assert!(punch[0] >= -5.75, "{}", punch[0]);
        assert!(punch[1].abs() <= 1.75, "{}", punch[1]);
    }

    /// An empty clip clicks with the rifle's dry fire and waits 0.2 seconds (AK47Fire).
    #[test]
    fn an_empty_ak47_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        game.state.weapons.get_mut(item).expect("the ak47").clip = 0;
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
            .expect("the ak47")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The reload takes AK47_RELOAD_TIME (2.45 s) and fills the clip from the reserve, and the
    /// accuracy and the shots are cleared.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_and_clears_the_accuracy() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        let max = item_info(WeaponId::Ak47).expect("the ak47 info").max_clip;
        let ammo = game.state.registry.ammo_index(Some("762Nato")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 60;
        {
            let w = game.state.weapons.get_mut(item).expect("the ak47");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the ak47").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the ak47").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(frames >= 4, "2.45 seconds is four half-second frames");
        let w = game.state.weapons.get(item).expect("the ak47");
        assert_eq!(w.clip, max);
        assert_eq!(w.accuracy, 0.2);
        assert_eq!(w.shots_fired, 0);
        assert_eq!(game.players[&1].ammo[ammo], 60 - max);
    }

    /// GetMaxSpeed is AK47_MAX_SPEED, 221.
    #[test]
    fn the_ak47_max_speed_is_221() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 221.0);
    }
}
