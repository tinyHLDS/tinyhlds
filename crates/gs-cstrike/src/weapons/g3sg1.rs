//! G3SG1. Its Spawn, Deploy, SecondaryAttack (the zoom), PrimaryAttack, G3SG1Fire, Reload,
//! WeaponIdle and GetMaxSpeed are ported here.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::kick;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::{self, FL_DUCKING};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{self, Hit, PlayerAnim};
use crate::player::{Player, DEFAULT_FOV, FL_ONGROUND};
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the shooter predicts the event, so the server does not send it back.
const FEV_NOTHOST: i32 = 1;
/// EF_MUZZLEFLASH.
const EF_MUZZLEFLASH: i32 = 2;
/// BIG_EXPLOSION_VOLUME and NORMAL_GUN_FLASH.
const BIG_EXPLOSION_VOLUME: i32 = 2048;
const NORMAL_GUN_FLASH: i32 = 256;
/// G3SG1_DAMAGE, G3SG1_RANGE_MODIFER, G3SG1_RELOAD, G3SG1_RELOAD_TIME, G3SG1_IDLE and G3SG1_DRAW,
const G3SG1_DAMAGE: i32 = 80;
const G3SG1_RANGE_MODIFER: f32 = 0.98;
const G3SG1_RELOAD: i32 = 3;
const G3SG1_RELOAD_TIME: f32 = 3.5;
const G3SG1_IDLE: i32 = 0;
const G3SG1_DRAW: i32 = 4;
/// G3SG1_MAX_SPEED and G3SG1_MAX_SPEED_ZOOM, which GetMaxSpeed returns.
const G3SG1_MAX_SPEED: f32 = 210.0;
const G3SG1_MAX_SPEED_ZOOM: f32 = 150.0;

/// The speed at field of view `fov`.
pub(crate) fn max_speed_at(fov: i32) -> f32 {
    if fov == DEFAULT_FOV {
        G3SG1_MAX_SPEED
    } else {
        G3SG1_MAX_SPEED_ZOOM
    }
}

/// The spread is a fixed table: 0.45 in the air, 0.15 moving, 0.035 ducking, and 0.055 else.
/// Every shot uses the 0.25 cycle.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some((flags, velocity)) = eng.ent(ent).map(|v| (v.flags, v.velocity)) else {
        return;
    };
    let speed = length_2d_f64(velocity);
    let spread = if flags & FL_ONGROUND == 0 {
        0.45
    } else if speed > 0.0 {
        0.15
    } else if flags & FL_DUCKING != 0 {
        0.035
    } else {
        0.055
    };
    fire(game, actors, eng, ent, item, spread, 0.25);
}

/// The accuracy is set before the clip check: a shot after the first one grows it by 0.3 a
/// second from the last shot (0.55 + 0.3 * dt, clamped to 0.98), and the first shot is 0.98. The
/// bullet's spread is (1 - accuracy) * spread, with the spread 0.025 wider when unzoomed.
fn fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    mut spread: f32,
    cycle: f32,
) {
    let Some(fov) = eng.ent(ent).map(|v| v.fov) else {
        return;
    };
    if fov == DEFAULT_FOV as f32 {
        // FlSpread += 0.025f, in float.
        spread += 0.025;
    }

    let now = eng.time();
    let Some(last_fire) = game.weapons.get(item).map(|w| w.last_fire) else {
        return;
    };
    let accuracy = if last_fire != 0.0 {
        base::regained(base::since(now, last_fire), 0.3, 0.55)
    } else {
        0.98
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.accuracy = accuracy;
        w.last_fire = now;
    }

    let Some((clip, fire_on_empty)) = game.weapons.get(item).map(|w| (w.clip, w.fire_on_empty))
    else {
        return;
    };
    if clip <= 0 {
        if fire_on_empty {
            base::play_empty_sound(game, eng, actors.hooks, ent, item);
            let next = base::get_next_attack_delay(game, eng, item, 0.2);
            if let Some(w) = game.weapons.get_mut(item) {
                w.next_primary_attack = next;
            }
        }
        game.bots
            .on_player_event(actors.hooks, eng, ent, Deed::FiredOnEmpty);
        return;
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.clip -= 1;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    // UTIL_MakeVectors(v_angle + punchangle).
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
    p.weapon_volume = BIG_EXPLOSION_VOLUME;
    p.weapon_flash = NORMAL_GUN_FLASH;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: the spread is (1 - accuracy) * spread in float, 8192 units, penetration 3, the
    // 7.62 round, and the pistol-style shot.
    let vec_ret = bullets::fire_bullets3(
        game,
        actors,
        eng,
        ent,
        ent,
        &Shot {
            src,
            dir: forward,
            spread: ((1.0 - f64::from(accuracy)) * f64::from(spread)) as f32,
            distance: 8192.0,
            penetration: 3,
            bullet: Bullet::Player762mm,
            damage: G3SG1_DAMAGE,
            range_modifier: G3SG1_RANGE_MODIFER,
            pistol: true,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, and both ints are the punch's x
    // (the original passes punchangle.x twice), then two FALSE.
    let index = game.weapon_precache[WeaponId::G3sg1 as usize].events[0];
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
            iparam2: base::event_int(punch[0], 100.0),
            bparam1: 0,
            bparam2: 0,
        },
    );

    // The next attacks wait for the cycle, and the idle waits 1.8 seconds.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
        w.next_secondary_attack = next;
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 1.8;
    }
    // The last round with no reserve calls SetSuitUpdate("!HEV_AMO0"), whose body is empty.
    let (clip, ammo_type) = game
        .weapons
        .get(item)
        .map_or((0, -1), |w| (w.clip, w.primary_ammo));
    if clip == 0 && base::owner_ammo(actors, ent, ammo_type) <= 0 {
        base::set_suit_update("!HEV_AMO0");
    }
    kick::auto_sniper_kick(game, eng, item, seed, actors.hooks);
}

/// The zoom steps 90 to 40, 40 to 15, and anything else back to 90. The max speed is refreshed,
/// the zoom sound plays, and the next zoom waits 0.3 seconds.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let fov = match actors.players.get(&ent).map(|p| p.hud.fov) {
        Some(90) => 40,
        Some(40) => 15,
        _ => 90,
    };
    if let Some(p) = actors.players.get_mut(&ent) {
        p.hud.fov = fov;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.fov = fov as f32;
    }
    base::reset_max_speed_at(game, actors, eng, ent, item);
    game.bots
        .on_player_event(actors.hooks, eng, ent, Deed::Zoomed);
    eng.emit_sound(
        ent,
        consts::CHAN_ITEM,
        "weapons/zoom.wav",
        0.2,
        2.4,
        0,
        consts::PITCH_NORM,
    );
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_secondary_attack = base::WEAPON_TIME_BASE + 0.3;
    }
}

/// The accuracy goes back to 0.2 once the reload starts, the reload animation plays, and a
/// zoomed rifle is set to 15 and zooms back to 90 through SecondaryAttack. The idle
/// then waits 1.2 seconds longer, for the model's 4.7 second reload animation.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::G3sg1);
    if !base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        G3SG1_RELOAD,
        G3SG1_RELOAD_TIME,
    ) {
        return;
    }
    base::set_accuracy(game, item, 0.2);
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
    let zoomed = eng.ent(ent).is_some_and(|v| v.fov != DEFAULT_FOV as f32);
    if zoomed {
        if let Some(p) = actors.players.get_mut(&ent) {
            p.hud.fov = 15;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = 15.0;
        }
        secondary_attack(game, actors, eng, ent, item);
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle += 1.2;
    }
}

/// The idle animation plays once the timer runs out, and only while a round is in the clip.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some((timer, clip)) = game.weapons.get(item).map(|w| (w.time_weapon_idle, w.clip)) else {
        return;
    };
    if timer > base::WEAPON_TIME_BASE || clip == 0 {
        return;
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 60.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        G3SG1_IDLE,
        base::use_decrement(WeaponId::G3sg1),
        actors.hooks,
    );
}

/// The accuracy is 0.2 before DefaultDeploy runs, with "mp5" as the extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::set_accuracy(game, item, 0.2);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_g3sg1.mdl",
            world: "models/p_g3sg1.mdl",
            anim: G3SG1_DRAW,
            ext: "mp5",
            skiplocal: base::use_decrement(WeaponId::G3sg1),
        },
        hooks,
    )
}

/// The model, the default give and the clip come from the base Spawn. The last-fire time of is the
/// new row's zero, so nothing else is set.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::G3sg1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// The secondary attack's button (IN_ATTACK2).
    const IN_ATTACK2: i32 = 1 << 11;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    /// One press of the zoom button, with the zoom gate cleared as the frame clock would have.
    fn press_zoom(game: &mut Game, eng: &mut Double, item: u16) {
        game.state
            .weapons
            .get_mut(item)
            .expect("the g3sg1")
            .next_secondary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// The deploy sets the accuracy to 0.2 before DefaultDeploy.
    #[test]
    fn the_deploy_sets_the_accuracy_to_0_2() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_g3sg1", &Default::default());
        assert!(near(
            game.state.weapons.get(item).expect("the g3sg1").accuracy,
            0.2
        ));
    }

    /// The zoom steps 90 to 40, 40 to 15, and 15 back to 90, each with the zoom sound.
    #[test]
    fn the_zoom_steps_90_40_15_and_back_to_90() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_g3sg1", &Default::default());
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 40);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 15);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 90);
        assert_eq!(eng.ent(1).expect("client 1").fov, 90.0);
        assert_eq!(
            eng.sounds
                .iter()
                .filter(|s| s.2 == "weapons/zoom.wav")
                .count(),
            3
        );
    }

    /// The GetMaxSpeed of the g3sg1 is 210 at 90 and 150 zoomed.
    #[test]
    fn the_g3sg1_max_speed_is_210_and_150_zoomed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_g3sg1", &Default::default());
        assert_eq!(base::max_speed_at(&game.state, item, 90), 210.0);
        assert_eq!(base::max_speed_at(&game.state, item, 15), 150.0);
    }

    /// The first shot has no last-fire time, so its accuracy is 0.98. A shot 0.5 seconds later
    /// grows it to 0.5 * 0.3 + 0.55 = 0.70, and the event carries the punch's x in both ints.
    #[test]
    fn the_second_shot_0_5_seconds_later_has_accuracy_0_7() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_g3sg1", &Default::default());
        eng.set_time(1.0);
        press_attack(&mut game, &mut eng);
        let first = game.state.weapons.get(item).expect("the g3sg1").accuracy;
        assert!(near(first, 0.98), "{first}");
        game.state
            .weapons
            .get_mut(item)
            .expect("the g3sg1")
            .next_primary_attack = 0.0;
        eng.set_time(1.5);
        press_attack(&mut game, &mut eng);
        let second = game.state.weapons.get(item).expect("the g3sg1").accuracy;
        assert!(near(second, 0.7), "{second}");
        let (_, _, _, _, args) = eng.events[1];
        assert_eq!(
            args.iparam1, args.iparam2,
            "both ints are the punch's x (:157)"
        );
        assert_eq!(args.bparam1, 0);
        assert_eq!(args.bparam2, 0);
    }

    /// The shot waits the 0.25 cycle and the idle 1.8 seconds.
    #[test]
    fn a_shot_waits_0_25_seconds_and_the_idle_1_8() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_g3sg1", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the g3sg1");
        assert!(
            near(w.next_primary_attack, 0.25),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.time_weapon_idle, 1.8), "{}", w.time_weapon_idle);
    }
}
