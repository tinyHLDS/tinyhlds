//! AWP. Its Spawn, Deploy, SecondaryAttack (the zoom), PrimaryAttack, AWPFire, Reload, WeaponIdle
//! and GetMaxSpeed are ported here.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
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
/// AWP_DAMAGE, AWP_RANGE_MODIFER, AWP_RELOAD, AWP_RELOAD_TIME and AWP_DRAW.
const AWP_DAMAGE: i32 = 115;
const AWP_RANGE_MODIFER: f32 = 0.99;
const AWP_RELOAD: i32 = 4;
const AWP_RELOAD_TIME: f32 = 2.5;
const AWP_IDLE: i32 = 0;
const AWP_DRAW: i32 = 5;
/// AWP_MAX_SPEED and AWP_MAX_SPEED_ZOOM, which GetMaxSpeed returns.
const AWP_MAX_SPEED: f32 = 210.0;
const AWP_MAX_SPEED_ZOOM: f32 = 150.0;

/// The speed at field of view `fov`.
pub(crate) fn max_speed_at(fov: i32) -> f32 {
    if fov == DEFAULT_FOV {
        AWP_MAX_SPEED
    } else {
        AWP_MAX_SPEED_ZOOM
    }
}

/// The spread is a fixed table by the state of the player (no accuracy): 0.85 in the air, 0.25
/// running, 0.1 walking, 0.0 ducking, and 0.001 standing. Every shot uses the 1.45 cycle.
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
        0.85
    } else if speed > 140.0 {
        0.25
    } else if speed > 10.0 {
        0.1
    } else if flags & FL_DUCKING != 0 {
        0.0
    } else {
        0.001
    };
    fire(game, actors, eng, ent, item, spread, 1.45);
}

/// A zoomed awp resets its field of view to the default for the shot and remembers the zoom to
/// resume later (ItemPostFrame). An unzoomed one diverts the bullet by 0.08 more.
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
    if fov != DEFAULT_FOV as f32 {
        if let Some(p) = actors.players.get_mut(&ent) {
            p.resume_zoom = true;
            p.last_zoom = p.hud.fov;
            p.hud.fov = DEFAULT_FOV;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = DEFAULT_FOV as f32;
        }
    } else {
        // FlSpread += 0.08f, in float.
        spread += 0.08;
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
    // The shell is thrown 0.55 seconds on, in float.
    p.eject_brass = eng.time() + 0.55;
    p.weapon_volume = BIG_EXPLOSION_VOLUME;
    p.weapon_flash = NORMAL_GUN_FLASH;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 3, the.338 Magnum, and the pistol-style shot (the
    // `true` at the end of the call).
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
            penetration: 3,
            bullet: Bullet::Player338mag,
            damage: AWP_DAMAGE,
            range_modifier: AWP_RANGE_MODIFER,
            pistol: true,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the direction is the event's floats, and both ints are the punch's x
    // (the original passes punchangle.x twice), then two FALSE.
    let index = game.weapon_precache[WeaponId::Awp as usize].events[0];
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

    // The next attacks wait for the cycle, and the idle waits 2 seconds.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
        w.next_secondary_attack = next;
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 2.0;
    }
    // The last round with no reserve calls SetSuitUpdate("!HEV_AMO0"), whose body is empty.
    let (clip, ammo_type) = game
        .weapons
        .get(item)
        .map_or((0, -1), |w| (w.clip, w.primary_ammo));
    if clip == 0 && base::owner_ammo(actors, ent, ammo_type) <= 0 {
        base::set_suit_update("!HEV_AMO0");
    }
    // KickBack(2.0, 0.0, ...): the punch's x drops by 2 and nothing else moves.
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= 2.0;
    }
}

/// The zoom steps 90 to 40, 40 to 10, and anything else back to 90. Both field of view values
/// move together, the max speed is refreshed, the zoom sound plays, and the next zoom waits 0.3
/// seconds.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let fov = match actors.players.get(&ent).map(|p| p.hud.fov) {
        Some(90) => 40,
        Some(40) => 10,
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

/// The animation plays once the reload starts. A zoomed awp is then set to 10 and zooms back to
/// 90 through SecondaryAttack. DefaultReload alone looks at the reserve.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Awp);
    if !base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        AWP_RELOAD,
        AWP_RELOAD_TIME,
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
            p.hud.fov = 10;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.fov = 10.0;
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
        AWP_IDLE,
        base::use_decrement(WeaponId::Awp),
        actors.hooks,
    );
}

/// After DefaultDeploy the next attack waits 1.45 seconds (the player's next attack too), and
/// the next zoom waits 1.0 second.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let deployed = base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_awp.mdl",
            world: "models/p_awp.mdl",
            anim: AWP_DRAW,
            ext: "rifle",
            skiplocal: base::use_decrement(WeaponId::Awp),
        },
        hooks,
    );
    if deployed {
        let next = base::get_next_attack_delay(game, eng, item, 1.45);
        player.next_attack = next;
        if let Some(w) = game.weapons.get_mut(item) {
            w.next_primary_attack = next;
            w.next_secondary_attack = base::WEAPON_TIME_BASE + 1.0;
        }
    }
    deployed
}

/// The model, the default give and the clip come from the base Spawn, and nothing else is set.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::Awp)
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

    /// The awp in hand with its deploy's 1.45 wait cleared, as the frame clock would have
    /// cleared it by the time of the press.
    fn awp_in_hand(game: &mut Game, eng: &mut Double) -> u16 {
        let item = smg_in_hand(game, eng, "weapon_awp", &Default::default());
        let w = game.state.weapons.get_mut(item).expect("the awp");
        w.next_primary_attack = 0.0;
        w.next_secondary_attack = 0.0;
        item
    }

    /// One press of the zoom button, with the zoom gate cleared as the frame clock would have.
    fn press_zoom(game: &mut Game, eng: &mut Double, item: u16) {
        game.state
            .weapons
            .get_mut(item)
            .expect("the awp")
            .next_secondary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// The zoom steps 90 to 40, 40 to 10, and then 10 back to 90, each with the zoom sound and the
    /// engine's fov set with the player's.
    #[test]
    fn the_zoom_steps_90_40_10_and_back_to_90() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 40);
        assert_eq!(eng.ent(1).expect("client 1").fov, 40.0);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 10);
        assert_eq!(eng.ent(1).expect("client 1").fov, 10.0);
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

    /// The GetMaxSpeed of the awp is 210 at 90 and 150 zoomed.
    #[test]
    fn the_awp_max_speed_is_210_and_150_zoomed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        assert_eq!(base::max_speed_at(&game.state, item, 90), 210.0);
        assert_eq!(base::max_speed_at(&game.state, item, 40), 150.0);
        assert_eq!(base::max_speed_at(&game.state, item, 10), 150.0);
    }

    /// A standing unzoomed shot adds 0.001 + 0.08 to the spread, spends one round, waits the 1.45
    /// cycle, and kicks the punch's x by 2.0.
    #[test]
    fn a_standing_shot_waits_1_45_seconds_and_kicks_2_degrees() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the awp");
        assert_eq!(w.clip, 9);
        assert!(
            near(w.next_primary_attack, 1.45),
            "{}",
            w.next_primary_attack
        );
        assert!(near(eng.ent(1).expect("client 1").punchangle[0], -2.0));
        assert_eq!(eng.events.len(), 1);
        let (flags, _, _, _, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            args.iparam1, args.iparam2,
            "both ints are the punch's x (:181)"
        );
        assert_eq!(args.bparam1, 0);
        assert_eq!(args.bparam2, 0);
    }

    /// A zoomed shot drops the zoom for the shot and resumes it later, so the fov is back to 90
    /// straight after the shot, and the resume fov is 40.
    #[test]
    fn a_zoomed_shot_drops_the_zoom_and_remembers_it_for_resume() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 40);
        press_attack(&mut game, &mut eng);
        assert_eq!(game.players[&1].hud.fov, 90);
        assert_eq!(eng.ent(1).expect("client 1").fov, 90.0);
        assert!(game.players[&1].resume_zoom);
        assert_eq!(game.players[&1].last_zoom, 40);
    }

    /// The reload takes the 2.5 seconds of AWP_RELOAD_TIME and fills the 10-round clip from the
    /// reserve (.338 Magnum).
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        let ammo = game.state.registry.ammo_index(Some("338Magnum")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 20;
        {
            let w = game.state.weapons.get_mut(item).expect("the awp");
            w.clip = 0;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the awp").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the awp").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(
            frames >= 5,
            "2.5 seconds is more than four half-second frames"
        );
        assert_eq!(game.state.weapons.get(item).expect("the awp").clip, 10);
        assert_eq!(game.players[&1].ammo[ammo], 10);
    }

    /// An empty awp clicks and waits 0.2 seconds, and it fires no event.
    #[test]
    fn an_empty_awp_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = awp_in_hand(&mut game, &mut eng);
        game.state.weapons.get_mut(item).expect("the awp").clip = 0;
        eng.set_time(2.0);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);
        assert!(eng.events.is_empty());
        assert_eq!(
            eng.sounds
                .iter()
                .filter(|s| s.2 == "weapons/dryfire_rifle.wav")
                .count(),
            1
        );
    }
}
