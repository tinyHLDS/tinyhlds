//! CSG552. Its Spawn, Deploy, SecondaryAttack (the zoom), PrimaryAttack, SG552Fire, Reload,
//! WeaponIdle and GetMaxSpeed are ported here.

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
use crate::player::{Player, DEFAULT_FOV, FL_ONGROUND};
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the shooter predicts the event, so the server does not send it back.
const FEV_NOTHOST: i32 = 1;
/// EF_MUZZLEFLASH.
const EF_MUZZLEFLASH: i32 = 2;
/// NORMAL_GUN_VOLUME and BRIGHT_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
const BRIGHT_GUN_FLASH: i32 = 512;
/// SG552_DAMAGE, SG552_RANGE_MODIFER, SG552_RELOAD, SG552_RELOAD_TIME, SG552_IDLE1 and SG552_DRAW.
/// The 33.0f damage reaches FireBullets3's int parameter as 33.
const SG552_DAMAGE: i32 = 33;
const SG552_RANGE_MODIFER: f32 = 0.955;
const SG552_RELOAD: i32 = 1;
const SG552_RELOAD_TIME: f32 = 3.0;
const SG552_IDLE1: i32 = 0;
const SG552_DRAW: i32 = 2;
/// SG552_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const SG552_ACCURACY_DIVISOR: f32 = 220.0;
/// SG552_MAX_SPEED and SG552_MAX_SPEED_ZOOM, which GetMaxSpeed returns at the default and the
/// zoomed field of view.
const MAX_SPEED: f32 = 235.0;
const MAX_SPEED_ZOOM: f32 = 200.0;

/// The speed at field of view `fov`: the unzoomed speed at the default FOV, and the zoomed one at
/// any other.
pub(crate) fn max_speed_at(fov: i32) -> f32 {
    if fov == DEFAULT_FOV {
        MAX_SPEED
    } else {
        MAX_SPEED_ZOOM
    }
}

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.0f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let cube = shots_fired
        .wrapping_mul(shots_fired)
        .wrapping_mul(shots_fired);
    let accuracy =
        (f64::from(cube) / f64::from(SG552_ACCURACY_DIVISOR) + f64::from(0.3_f32)) as f32;
    if accuracy > 1.0 {
        1.0
    } else {
        accuracy
    }
}

/// The spread is taken from the accuracy before this shot, in double (the double literals), and the
/// cycle is 0.0825 unzoomed and 0.135 zoomed.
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
    let Some((flags, velocity, fov)) = eng.ent(ent).map(|v| (v.flags, v.velocity, v.fov)) else {
        return;
    };
    let cycle: f32 = if fov == DEFAULT_FOV as f32 {
        0.0825
    } else {
        0.135
    };
    let speed = length_2d_f64(velocity);
    let spread = if flags & FL_ONGROUND == 0 {
        // 0.035 + (0.45 * m_flAccuracy)
        base::spread_plus(0.035, 0.45, accuracy)
    } else if speed > 140.0 {
        // 0.035 + (0.075 * m_flAccuracy)
        base::spread_plus(0.035, 0.075, accuracy)
    } else {
        // 0.02 * m_flAccuracy
        base::spread_by(0.02, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, cycle);
}

/// The fire bookkeeping runs on every call: the shots counter rises and the accuracy follows it,
/// and an empty clip only clicks.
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
    p.weapon_volume = NORMAL_GUN_VOLUME;
    p.weapon_flash = BRIGHT_GUN_FLASH;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 2, the 5.56 round, and a non-pistol spread from the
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
            damage: SG552_DAMAGE,
            range_modifier: SG552_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, the punch its ints, the first
    // trailing int is 5 (bparam1), and the second is FALSE.
    let index = game.weapon_precache[WeaponId::Sg552 as usize].events[0];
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
    // The last round with no reserve calls SetSuitUpdate("!HEV_AMO0"), whose body is empty.
    let (clip, ammo_type) = game
        .weapons
        .get(item)
        .map_or((0, -1), |w| (w.clip, w.primary_ammo));
    if clip == 0 && base::owner_ammo(actors, ent, ammo_type) <= 0 {
        base::set_suit_update("!HEV_AMO0");
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    let kick = if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 1.0,
            lateral_base: 0.45,
            up_modifier: 0.28,
            lateral_modifier: 0.04,
            up_max: 4.25,
            lateral_max: 2.5,
            direction_change: 7,
        }
    } else if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 1.25,
            lateral_base: 0.45,
            up_modifier: 0.22,
            lateral_modifier: 0.18,
            up_max: 6.0,
            lateral_max: 4.0,
            direction_change: 5,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.6,
            lateral_base: 0.35,
            up_modifier: 0.2,
            lateral_modifier: 0.0125,
            up_max: 3.7,
            lateral_max: 2.0,
            direction_change: 10,
        }
    } else {
        Kick {
            up_base: 0.625,
            lateral_base: 0.375,
            up_modifier: 0.25,
            lateral_modifier: 0.0125,
            up_max: 4.0,
            lateral_max: 2.25,
            direction_change: 9,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);
}

/// The zoom toggles between 55 (from the default) and 90, and the next zoom waits 0.3 seconds. The
/// player's speed follows the zoom. The sg552 plays no sound.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        let fov = if p.hud.fov == DEFAULT_FOV { 55 } else { 90 };
        p.hud.fov = fov;
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = fov as f32;
        }
    }
    game.bots
        .on_player_event(actors.hooks, eng, ent, Deed::Zoomed);
    base::reset_max_speed_at(game, actors, eng, ent, item);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_secondary_attack = base::WEAPON_TIME_BASE + 0.3;
    }
}

/// DefaultReload alone looks at the reserve. A reload that starts while zoomed zooms out first,
/// then sets the accuracy to 0.2.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Sg552);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        SG552_RELOAD,
        SG552_RELOAD_TIME,
    ) {
        let zoomed = actors
            .players
            .get(&ent)
            .is_some_and(|p| p.hud.fov != DEFAULT_FOV);
        if zoomed {
            base::secondary_attack(game, actors, eng, ent, item);
        }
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
    if timer > base::WEAPON_TIME_BASE {
        return;
    }
    if let Some(row) = game.weapons.get_mut(item) {
        row.time_weapon_idle = 20.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        SG552_IDLE1,
        base::use_decrement(WeaponId::Sg552),
        actors.hooks,
    );
}

/// The accuracy and the shots counter are cleared, then DefaultDeploy runs with "mp5" as the
/// extension. The shell flag (iShellOn) has no port yet.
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
            view: "models/v_sg552.mdl",
            world: "models/p_sg552.mdl",
            anim: SG552_DRAW,
            ext: "mp5",
            skiplocal: base::use_decrement(WeaponId::Sg552),
        },
        hooks,
    )
}

/// The model, the default give and the clip come from the base Spawn. The accuracy of is set here,
/// and the shots counter is already zero.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Sg552);
    base::set_accuracy(game, ent, 0.2);
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand, IN_ATTACK, IN_RELOAD};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// The secondary attack's button (IN_ATTACK2).
    const IN_ATTACK2: i32 = 1 << 11;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// One press and one release of IN_ATTACK2, with the zoom gate cleared as the frame clock
    /// would have cleared it.
    fn press_zoom(game: &mut Game, eng: &mut Double, item: u16) {
        game.state
            .weapons
            .get_mut(item)
            .expect("the sg552")
            .next_secondary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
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

    /// The first shot is at accuracy 0.2 from Deploy, so its spread is 0.02 x 0.2 on the ground. It
    /// uses one round and fires FEV_NOTHOST with the 5.56 index, and its next attack waits the
    /// unzoomed cycle 0.0825. The standing kick is 0.625.
    #[test]
    fn a_first_shot_spends_one_round_and_waits_the_unzoomed_cycle() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the sg552");
        assert_eq!(w.clip, 29);
        assert!(
            near(w.next_primary_attack, 0.0825),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::Sg552 as usize].events[0]
        );
        assert_eq!(args.bparam1, 5, "the trailing int of :161 is 5");
        assert_eq!(args.bparam2, 0);
        assert!(near(eng.ent(1).expect("client 1").punchangle[0], -0.625));
    }

    /// The zoom toggles 90 to 55 and back, with no zoom sound, and the player is slower while it
    /// looks through the scope.
    #[test]
    fn the_zoom_toggles_between_90_and_55_and_slows_the_player() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        game.rules.freeze_period = false;
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 55);
        assert_eq!(eng.ent(1).expect("client 1").fov, 55.0);
        assert_eq!(eng.ent(1).expect("client 1").maxspeed, 200.0);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 90);
        assert_eq!(eng.ent(1).expect("client 1").maxspeed, 235.0);
        assert!(eng.sounds.iter().all(|s| s.2 != "weapons/zoom.wav"));
    }

    /// Five held presses build the shots counter to 5 and the fifth accuracy.
    #[test]
    fn five_shots_take_the_fifth_accuracy() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        for i in 0..5 {
            eng.set_time(0.1 * i as f32);
            game.state
                .weapons
                .get_mut(item)
                .expect("the sg552")
                .next_primary_attack = 0.0;
            press_attack(&mut game, &mut eng);
        }
        let w = game.state.weapons.get(item).expect("the sg552");
        assert_eq!(w.shots_fired, 5);
        assert!(near(w.accuracy, fire_accuracy(5)), "{}", w.accuracy);
    }

    /// An empty sg552 clicks with the rifle's dry fire and waits 0.2 seconds.
    #[test]
    fn an_empty_sg552_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        game.state.weapons.get_mut(item).expect("the sg552").clip = 0;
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
            .expect("the sg552")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// The reload takes the 3.0 seconds of SG552_RELOAD_TIME and fills the 30-round clip from the
    /// reserve. The accuracy goes back to 0.2 and the shots to 0.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_and_resets_the_accuracy_to_0_2() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        let ammo = game.state.registry.ammo_index(Some("556Nato")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 60;
        {
            let w = game.state.weapons.get_mut(item).expect("the sg552");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the sg552").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the sg552").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(
            frames >= 6,
            "3.0 seconds is more than five half-second frames"
        );
        let w = game.state.weapons.get(item).expect("the sg552");
        assert_eq!(w.clip, 30);
        assert!(near(w.accuracy, 0.2), "{}", w.accuracy);
        assert_eq!(w.shots_fired, 0);
        assert_eq!(game.players[&1].ammo[ammo], 30);
    }

    /// The GetMaxSpeed of the sg552 unzoomed is SG552_MAX_SPEED, 235.
    #[test]
    fn the_sg552_max_speed_is_235() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg552", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 235.0);
    }
}
