//! SG550. Its Spawn, Deploy, SecondaryAttack (the zoom), PrimaryAttack, SG550Fire, Reload,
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
/// SG550_DAMAGE, SG550_RANGE_MODIFER, SG550_RELOAD, SG550_RELOAD_TIME, SG550_IDLE and SG550_DRAW,
const SG550_DAMAGE: i32 = 70;
const SG550_RANGE_MODIFER: f32 = 0.98;
const SG550_RELOAD: i32 = 3;
const SG550_RELOAD_TIME: f32 = 3.35;
const SG550_IDLE: i32 = 0;
const SG550_DRAW: i32 = 4;
/// SG550_MAX_SPEED and SG550_MAX_SPEED_ZOOM, which GetMaxSpeed returns.
const SG550_MAX_SPEED: f32 = 210.0;
const SG550_MAX_SPEED_ZOOM: f32 = 150.0;

/// The speed at field of view `fov`.
pub(crate) fn max_speed_at(fov: i32) -> f32 {
    if fov == DEFAULT_FOV {
        SG550_MAX_SPEED
    } else {
        SG550_MAX_SPEED_ZOOM
    }
}

/// The spread is taken from the accuracy in double: 0.45 * (1 - accuracy) in the air, 0.04 *
/// (1 - accuracy) ducking, and 0.05 * (1 - accuracy) else. Moving uses a fixed 0.15. Every shot
/// uses the 0.25 cycle.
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
        base::scaled(0.45, accuracy)
    } else if speed > 0.0 {
        0.15
    } else if flags & FL_DUCKING != 0 {
        base::scaled(0.04, accuracy)
    } else {
        base::scaled(0.05, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, 0.25);
}

/// The accuracy grows by 0.35 a second from the last shot (0.65 + 0.35 * dt, clamped to 0.98).
/// Unlike the g3sg1, there is no first-shot value: with no last-fire time the accuracy stays as
/// it was. The spread is 0.025 wider when unzoomed.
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
    if last_fire != 0.0 {
        let accuracy = base::regained(base::since(now, last_fire), 0.35, 0.65);
        if let Some(w) = game.weapons.get_mut(item) {
            w.accuracy = accuracy;
        }
    }
    if let Some(w) = game.weapons.get_mut(item) {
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

    // FireBullets3: 8192 units, penetration 2, the 5.56 round, and the pistol-style shot.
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
            damage: SG550_DAMAGE,
            range_modifier: SG550_RANGE_MODIFER,
            pistol: true,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, and both ints are the punch's x
    // (the original passes punchangle.x twice), then 5 and FALSE.
    let index = game.weapon_precache[WeaponId::Sg550 as usize].events[0];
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
            bparam1: 5,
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

/// The reload animation plays once the reload starts, and a zoomed rifle is set to 15 and zooms
/// back to 90 through SecondaryAttack. The accuracy is not reset here.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Sg550);
    if !base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        SG550_RELOAD,
        SG550_RELOAD_TIME,
    ) {
        return;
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
    let zoomed = eng.ent(ent).is_some_and(|v| v.fov != DEFAULT_FOV as f32);
    if zoomed {
        if let Some(p) = actors.players.get_mut(&ent) {
            p.hud.fov = 15;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = 15.0;
        }
        base::secondary_attack(game, actors, eng, ent, item);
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
        SG550_IDLE,
        base::use_decrement(WeaponId::Sg550),
        actors.hooks,
    );
}

/// The accuracy is 0.9 before DefaultDeploy runs, with "rifle" as the extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::set_accuracy(game, item, 0.9);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_sg550.mdl",
            world: "models/p_sg550.mdl",
            anim: SG550_DRAW,
            ext: "rifle",
            skiplocal: base::use_decrement(WeaponId::Sg550),
        },
        hooks,
    )
}

/// The model, the default give and the clip come from the base Spawn. The accuracy is
/// set here, and the last-fire time is the new row's zero.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Sg550);
    base::set_accuracy(game, ent, 0.9);
    spawned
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
            .expect("the sg550")
            .next_secondary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// The zoom steps 90 to 40, 40 to 15, and 15 back to 90, each with the zoom sound.
    #[test]
    fn the_zoom_steps_90_40_15_and_back_to_90() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg550", &Default::default());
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

    /// The GetMaxSpeed of the sg550 is 210 at 90 and 150 zoomed.
    #[test]
    fn the_sg550_max_speed_is_210_and_150_zoomed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg550", &Default::default());
        assert_eq!(base::max_speed_at(&game.state, item, 90), 210.0);
        assert_eq!(base::max_speed_at(&game.state, item, 40), 150.0);
    }

    /// A shot 0.5 seconds after one grows the accuracy to 0.5 * 0.35 + 0.65 = 0.825, and the event
    /// carries 5 and FALSE for its trailing ints.
    #[test]
    fn the_second_shot_0_5_seconds_later_has_accuracy_0_825() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg550", &Default::default());
        eng.set_time(1.0);
        press_attack(&mut game, &mut eng);
        game.state
            .weapons
            .get_mut(item)
            .expect("the sg550")
            .next_primary_attack = 0.0;
        eng.set_time(1.5);
        press_attack(&mut game, &mut eng);
        let second = game.state.weapons.get(item).expect("the sg550").accuracy;
        assert!(near(second, 0.825), "{second}");
        let (_, _, _, _, args) = eng.events[1];
        assert_eq!(
            args.iparam1, args.iparam2,
            "both ints are the punch's x (:162)"
        );
        assert_eq!(args.bparam1, 5);
        assert_eq!(args.bparam2, 0);
    }

    /// The shot waits the 0.25 cycle and the idle 1.8 seconds.
    #[test]
    fn a_shot_waits_0_25_seconds_and_the_idle_1_8() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_sg550", &Default::default());
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the sg550");
        assert!(
            near(w.next_primary_attack, 0.25),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.time_weapon_idle, 1.8), "{}", w.time_weapon_idle);
    }
}
