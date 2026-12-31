//! CMP5N. Its Spawn, Deploy, PrimaryAttack, MP5NFire, Reload and WeaponIdle are ported here.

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
/// MP5N_DAMAGE, MP5N_RANGE_MODIFER, MP5N_RELOAD, MP5N_RELOAD_TIME and MP5N_DRAW.
const MP5N_DAMAGE: i32 = 26;
const MP5N_RANGE_MODIFER: f32 = 0.84;
const MP5N_RELOAD: i32 = 1;
const MP5N_RELOAD_TIME: f32 = 2.63;
/// The animations of the mp5 (mp5n_e): MP5N_IDLE1 and MP5N_DRAW.
const MP5N_IDLE1: i32 = 0;
const MP5N_DRAW: i32 = 2;
/// MP5N_ACCURACY_DIVISOR: a float.
const MP5N_ACCURACY_DIVISOR: f32 = 220.1;
/// MP5N_MAX_SPEED, which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 250.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 0.75f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired) / f64::from(MP5N_ACCURACY_DIVISOR)
        + f64::from(0.45_f32)) as f32;
    if accuracy > 0.75 {
        0.75
    } else {
        accuracy
    }
}

/// In the air the spread is `0.2 * m_flAccuracy`, and on the ground `0.04 * m_flAccuracy`, both
/// in double (base::spread_by). The accuracy is the one before this shot.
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
    let factor = if flags & FL_ONGROUND == 0 { 0.2 } else { 0.04 };
    fire(
        game,
        actors,
        eng,
        ent,
        item,
        base::spread_by(factor, accuracy),
        0.075,
    );
}

/// The fire bookkeeping runs on every call: the shots counter rises, the accuracy follows the
/// count, and an empty clip only clicks.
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
    // SetAnimation(PLAYER_ATTACK1) and UTIL_MakeVectors(v_angle + punchangle).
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
    let seed = p.random_seed;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 1, the 9mm bullet, and a player's spread from its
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
            penetration: 1,
            bullet: Bullet::Player9mm,
            damage: MP5N_DAMAGE,
            range_modifier: MP5N_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, the punch its ints.
    let index = game.weapon_precache[WeaponId::Mp5n as usize].events[0];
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
            bparam1: 0,
            bparam2: 0,
        },
    );
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = NORMAL_GUN_VOLUME;
        p.weapon_flash = DIM_GUN_FLASH;
    }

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
            lateral_base: 0.475,
            up_modifier: 0.35,
            lateral_modifier: 0.0425,
            up_max: 5.0,
            lateral_max: 3.0,
            direction_change: 6,
        }
    } else if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 0.5,
            lateral_base: 0.275,
            up_modifier: 0.2,
            lateral_modifier: 0.03,
            up_max: 3.0,
            lateral_max: 2.0,
            direction_change: 10,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.225,
            lateral_base: 0.15,
            up_modifier: 0.1,
            lateral_modifier: 0.015,
            up_max: 2.0,
            lateral_max: 1.0,
            direction_change: 10,
        }
    } else {
        Kick {
            up_base: 0.25,
            lateral_base: 0.175,
            up_modifier: 0.125,
            lateral_modifier: 0.02,
            up_max: 2.25,
            lateral_max: 1.25,
            direction_change: 10,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

/// DefaultReload alone looks at the reserve.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Mp5n);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        MP5N_RELOAD,
        MP5N_RELOAD_TIME,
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
            row.accuracy = 0.0;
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
        MP5N_IDLE1,
        base::use_decrement(WeaponId::Mp5n),
        actors.hooks,
    );
}

/// The accuracy and the delay flag are cleared, then DefaultDeploy runs with "mp5" as the
/// extension. The shots counter is not reset here.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(row) = game.weapons.get_mut(item) {
        row.delay_fire = false;
    }
    base::set_accuracy(game, item, 0.0);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_mp5.mdl",
            world: "models/p_mp5.mdl",
            anim: MP5N_DRAW,
            ext: "mp5",
            skiplocal: base::use_decrement(WeaponId::Mp5n),
        },
        hooks,
    )
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy
/// and the delay flag of are not set here: Deploy sets them before any shot.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::Mp5n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand, IN_ATTACK, IN_RELOAD};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// The game divides the shots' square by the float 220.1f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 0.75f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.45454338_f32);
        assert_eq!(fire_accuracy(2), 0.46817353_f32);
        assert_eq!(fire_accuracy(5), 0.56358474_f32);
        assert_eq!(fire_accuracy(8), 0.7407769_f32);
        assert_eq!(fire_accuracy(9), 0.75_f32);
    }

    /// The spread is 0.04 x accuracy on the ground and 0.2 x accuracy in the air.
    #[test]
    fn the_spread_is_the_accuracy_times_the_state_factor() {
        assert!(near(base::spread_by(0.04, 0.75), 0.03));
        assert!(near(base::spread_by(0.2, 0.75), 0.15));
    }

    /// The first shot has accuracy 0 from Deploy, so its spread is zero and it goes straight. It
    /// takes one round, fires FEV_NOTHOST with the 9mm index, and waits the cycle 0.075. The
    /// standing kick lifts the view by up_base 0.25.
    #[test]
    fn a_first_shot_is_straight_and_spends_one_round() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_mp5navy", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the mp5");
        assert_eq!(w.clip, 29);
        assert!(
            near(w.next_primary_attack, 0.075),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, 0.454_543));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::Mp5n as usize].events[0]
        );
        // The event carries FireBullets3's returned spread offset, which is zero for a straight
        // shot.
        assert!(near(args.fparam1, 0.0), "{}", args.fparam1);
        assert!(near(args.fparam2, 0.0), "{}", args.fparam2);
        assert_eq!(args.bparam1, 0);
        assert!(eng.ent(1).expect("client 1").punchangle[0] < 0.0);
    }

    /// Ten shots 0.1 seconds apart (no decay between them) raise the accuracy to the clamp.
    #[test]
    fn ten_held_shots_reach_the_0_75_clamp() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_mp5navy", &Default::default());
        for i in 0..10 {
            eng.set_time(0.1 * i as f32);
            // The predicted attack gate needs next_primary_attack at 0 (as p228 does), since the
            // client's frametime decrement is not simulated here.
            game.state
                .weapons
                .get_mut(item)
                .expect("the mp5")
                .next_primary_attack = 0.0;
            press_attack(&mut game, &mut eng);
        }
        let w = game.state.weapons.get(item).expect("the mp5");
        assert_eq!(w.shots_fired, 10);
        assert_eq!(w.accuracy, 0.75);
    }

    /// An empty clip clicks with the rifle's dry fire and waits 0.2 seconds.
    #[test]
    fn an_empty_mp5_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_mp5navy", &Default::default());
        game.state.weapons.get_mut(item).expect("the mp5").clip = 0;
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
            .expect("the mp5")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The reload takes the 2.63 seconds of MP5N_RELOAD_TIME and fills the clip from the reserve,
    /// and the accuracy and the shots are cleared.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_and_clears_the_accuracy() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_mp5navy", &Default::default());
        let ammo = game.state.registry.ammo_index(Some("9mm")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 60;
        {
            let w = game.state.weapons.get_mut(item).expect("the mp5");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the mp5").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the mp5").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(
            frames >= 5,
            "2.63 seconds is more than five half-second frames"
        );
        let w = game.state.weapons.get(item).expect("the mp5");
        assert_eq!(w.clip, 30);
        assert_eq!(w.accuracy, 0.0);
        assert_eq!(w.shots_fired, 0);
        assert_eq!(game.players[&1].ammo[ammo], 30);
    }

    /// The GetMaxSpeed of the mp5 is MP5N_MAX_SPEED.
    #[test]
    fn the_mp5_max_speed_is_250() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_mp5navy", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 250.0);
    }
}
