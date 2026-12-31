//! CM4A1: Spawn, Deploy, SecondaryAttack (the silencer), PrimaryAttack, M4A1Fire, Reload,
//! WeaponIdle and GetMaxSpeed.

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
/// WPNSTATE_M4A1_SILENCED (bit 2).
pub(crate) const WPNSTATE_M4A1_SILENCED: i32 = 1 << 2;
/// M4A1_DAMAGE, M4A1_DAMAGE_SIL, M4A1_RANGE_MODIFER, M4A1_RANGE_MODIFER_SIL and M4A1_RELOAD_TIME.
/// The damage is an int in FireBullets3.
const M4A1_DAMAGE: i32 = 32;
const M4A1_DAMAGE_SIL: i32 = 33;
const M4A1_RANGE_MODIFER: f32 = 0.97;
const M4A1_RANGE_MODIFER_SIL: f32 = 0.95;
const M4A1_RELOAD_TIME: f32 = 3.05;
/// The m4a1 animations.
const M4A1_IDLE: i32 = 0;
const M4A1_RELOAD: i32 = 4;
const M4A1_DRAW: i32 = 5;
const M4A1_ATTACH_SILENCER: i32 = 6;
const M4A1_UNSIL_IDLE: i32 = 7;
const M4A1_UNSIL_RELOAD: i32 = 11;
const M4A1_UNSIL_DRAW: i32 = 12;
const M4A1_DETACH_SILENCER: i32 = 13;
/// M4A1_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const M4A1_ACCURACY_DIVISOR: f32 = 220.0;
/// It returns M4A1_MAX_SPEED.
pub(crate) const MAX_SPEED: f32 = 230.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.0f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired * shots_fired)
        / f64::from(M4A1_ACCURACY_DIVISOR)
        + f64::from(0.3_f32)) as f32;
    if accuracy > 1.0 {
        1.0
    } else {
        accuracy
    }
}

fn is_silenced(game: &GameState, item: u16) -> bool {
    game.weapons
        .get(item)
        .is_some_and(|w| w.weapon_state & WPNSTATE_M4A1_SILENCED != 0)
}

/// The silencer only changes the ground spread: `0.025 * acc` silenced and `0.02 * acc` not. The
/// air and the moving spreads are the same either way.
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
    let silenced = is_silenced(game, item);
    let Some((flags, velocity)) = eng.ent(ent).map(|v| (v.flags, v.velocity)) else {
        return;
    };
    let speed = length_2d_f64(velocity);
    let spread = if flags & FL_ONGROUND == 0 {
        base::spread_plus(0.035, 0.4, accuracy)
    } else if speed > 140.0 {
        base::spread_plus(0.035, 0.07, accuracy)
    } else if silenced {
        base::spread_by(0.025, accuracy)
    } else {
        base::spread_by(0.02, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, silenced);
}

/// The silenced round is 33 damage at 0.95 and has no muzzle flash. The unsilenced one is 32 at
/// 0.97 and flashes. Both spend a round of the clip and none of the reserve.
fn fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    silenced: bool,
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

    // SetAnimation(PLAYER_ATTACK1) and UTIL_MakeVectors(v_angle + punchangle).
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
            p.weapon_volume = NORMAL_GUN_VOLUME;
            p.weapon_flash = BRIGHT_GUN_FLASH;
            p.random_seed
        }
        None => 0,
    };
    if !silenced {
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= EF_MUZZLEFLASH;
        }
    }

    let (damage, range_modifier) = if silenced {
        (M4A1_DAMAGE_SIL, M4A1_RANGE_MODIFER_SIL)
    } else {
        (M4A1_DAMAGE, M4A1_RANGE_MODIFER)
    };
    // FireBullets3: 8192 units, penetration 2, the 5.56 bullet.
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
            damage,
            range_modifier,
            pistol: false,
            seed,
            right,
            up,
        },
    );
    // PLAYBACK_EVENT_FULL: bparam1 is the silencer, and the punch is int(punch * 100).
    let index = game.weapon_precache[WeaponId::M4a1 as usize].events[0];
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
            bparam1: i32::from(silenced),
            bparam2: 0,
            ..EventArgs::default()
        },
    );

    // The next attacks wait for the 0.0875 cycle, the idle waits 1.5 s, and the kick is the state's
    // KickBack.
    let next = base::get_next_attack_delay(game, eng, item, 0.0875);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 1.5;
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    let kick = if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 1.0,
            lateral_base: 0.45,
            up_modifier: 0.28,
            lateral_modifier: 0.045,
            up_max: 3.75,
            lateral_max: 3.0,
            direction_change: 7,
        }
    } else if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 1.2,
            lateral_base: 0.5,
            up_modifier: 0.23,
            lateral_modifier: 0.15,
            up_max: 5.5,
            lateral_max: 3.5,
            direction_change: 6,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.6,
            lateral_base: 0.3,
            up_modifier: 0.2,
            lateral_modifier: 0.0125,
            up_max: 3.25,
            lateral_max: 2.0,
            direction_change: 7,
        }
    } else {
        Kick {
            up_base: 0.65,
            lateral_base: 0.35,
            up_modifier: 0.25,
            lateral_modifier: 0.015,
            up_max: 3.5,
            lateral_max: 2.25,
            direction_change: 7,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

/// The silencer toggle. Attaching or detaching plays its animation, and both set the timers to
/// 2 s: the idle, the next secondary, and the next primary (via GetNextAttackDelay).
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let anim = {
        let Some(w) = game.weapons.get_mut(item) else {
            return;
        };
        if w.weapon_state & WPNSTATE_M4A1_SILENCED != 0 {
            w.weapon_state &= !WPNSTATE_M4A1_SILENCED;
            M4A1_DETACH_SILENCER
        } else {
            w.weapon_state |= WPNSTATE_M4A1_SILENCED;
            M4A1_ATTACH_SILENCER
        }
    };
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim,
        base::use_decrement(WeaponId::M4a1),
        actors.hooks,
    );
    if let Some(p) = actors.players.get_mut(&ent) {
        p.anim.anim_ext = "rifle";
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 2.0;
        w.next_secondary_attack = 2.0;
    }
    let next = base::get_next_attack_delay(game, eng, item, 2.0);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
    }
}

/// DefaultReload alone looks at the reserve.
/// The silenced and unsilenced reloads are different animations.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let anim = if is_silenced(game, item) {
        M4A1_RELOAD
    } else {
        M4A1_UNSIL_RELOAD
    };
    let clip_size = game.registry.max_clip(WeaponId::M4a1);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        anim,
        M4A1_RELOAD_TIME,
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

/// The idle animation follows the silencer. `base::weapon_idle` makes the GetAutoaimVector call.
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
    let anim = if is_silenced(game, item) {
        M4A1_IDLE
    } else {
        M4A1_UNSIL_IDLE
    };
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim,
        base::use_decrement(WeaponId::M4a1),
        actors.hooks,
    );
}

/// The delay flag is set, the accuracy and the shots are cleared, and the draw animation is the
/// silenced one or the unsilenced one, with "rifle" as the extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let anim = if is_silenced(game, item) {
        M4A1_DRAW
    } else {
        M4A1_UNSIL_DRAW
    };
    if let Some(row) = game.weapons.get_mut(item) {
        row.delay_fire = true;
        row.shots_fired = 0;
    }
    base::set_accuracy(game, item, 0.2);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_m4a1.mdl",
            world: "models/p_m4a1.mdl",
            anim,
            ext: "rifle",
            skiplocal: base::use_decrement(WeaponId::M4a1),
        },
        hooks,
    )
}

/// The Precache, the model and the default give come from the base Spawn. The accuracy (0.2), the
/// shots (0) and the delay flag are set after it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::M4a1);
    base::set_accuracy(game, ent, 0.2);
    if let Some(row) = game.weapons.get_mut(ent) {
        row.shots_fired = 0;
        row.delay_fire = true;
    }
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::info::item_info;
    use crate::weapons::smg_test::{
        press_attack, set_556_reserve, smg_in_hand, IN_ATTACK, IN_RELOAD,
    };
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// IN_ATTACK2: the secondary attack, which toggles the silencer.
    const IN_ATTACK2: i32 = 1 << 11;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' cube by the float 220.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 1.0f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.30454546_f32);
        assert_eq!(fire_accuracy(2), 0.33636364_f32);
        assert_eq!(fire_accuracy(5), 0.8681818_f32);
        assert_eq!(fire_accuracy(6), 1.0_f32);
    }

    /// The first unsilenced shot is straight, spends one 5.56 from the clip and none from the
    /// reserve, flashes, waits the 0.0875 cycle, and sends bparam1 0.
    #[test]
    fn a_first_unsilenced_shot_flashes_and_spends_one_round_of_the_clip() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        set_556_reserve(&mut game, 60);
        let before = game.state.weapons.get(item).expect("the m4a1").clip;
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the m4a1");
        assert_eq!(w.clip, before - 1);
        assert!(
            near(w.next_primary_attack, 0.0875),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(game.players[&1].ammo_556nato, 60);
        assert_eq!(eng.events.len(), 1);
        let (flags, _, _, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(args.bparam1, 0);
        assert_eq!(
            eng.ent(1).expect("client 1").effects & EF_MUZZLEFLASH,
            EF_MUZZLEFLASH
        );
    }

    /// The silencer toggles on the secondary attack, with the attach animation, anim_ext "rifle"
    /// and the 2 s timers.
    #[test]
    fn the_secondary_attack_toggles_the_silencer_for_two_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(&mut eng, 1);
        let w = game.state.weapons.get(item).expect("the m4a1");
        assert_eq!(
            w.weapon_state & WPNSTATE_M4A1_SILENCED,
            WPNSTATE_M4A1_SILENCED
        );
        assert!(
            near(w.next_secondary_attack, 2.0),
            "{}",
            w.next_secondary_attack
        );
        assert!(near(w.time_weapon_idle, 2.0), "{}", w.time_weapon_idle);
        assert_eq!(game.players[&1].anim.anim_ext, "rifle");
    }

    /// A silenced shot is 33 damage with bparam1 1 and no muzzle flash.
    #[test]
    fn a_silenced_shot_sends_bparam1_and_no_muzzle_flash() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        game.state
            .weapons
            .get_mut(item)
            .expect("the m4a1")
            .weapon_state |= WPNSTATE_M4A1_SILENCED;
        game.state
            .weapons
            .get_mut(item)
            .expect("the m4a1")
            .next_primary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").effects = 0;
        press_attack(&mut game, &mut eng);
        assert_eq!(eng.events.len(), 1);
        assert_eq!(eng.events[0].4.bparam1, 1);
        assert_eq!(eng.ent(1).expect("client 1").effects & EF_MUZZLEFLASH, 0);
    }

    /// An empty clip clicks with the rifle's dry fire and waits 0.2 seconds.
    #[test]
    fn an_empty_m4a1_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        game.state.weapons.get_mut(item).expect("the m4a1").clip = 0;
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
            .expect("the m4a1")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The reload does nothing with no 5.56 in reserve.
    #[test]
    fn reload_with_no_reserve_does_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        set_556_reserve(&mut game, 0);
        game.state.weapons.get_mut(item).expect("the m4a1").clip = 5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert_eq!(game.state.weapons.get(item).expect("the m4a1").clip, 5);
        assert!(!game.state.weapons.get(item).expect("the m4a1").in_reload);
    }

    /// The reload fills the clip from the reserve and clears the accuracy and the shots.
    #[test]
    fn reload_with_reserve_fills_the_clip_and_clears_the_accuracy() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        let max = item_info(WeaponId::M4a1).expect("the m4a1 info").max_clip;
        set_556_reserve(&mut game, 60);
        {
            let w = game.state.weapons.get_mut(item).expect("the m4a1");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the m4a1").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(frames >= 6, "3.05 seconds is six half-second frames");
        let w = game.state.weapons.get(item).expect("the m4a1");
        assert_eq!(w.clip, max);
        assert_eq!(w.accuracy, 0.2);
        assert_eq!(w.shots_fired, 0);
    }

    /// GetMaxSpeed is M4A1_MAX_SPEED, 230.
    #[test]
    fn the_m4a1_max_speed_is_230() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_m4a1", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 230.0);
    }
}
