//! Scout. Its Spawn, Deploy, SecondaryAttack (the zoom), PrimaryAttack, SCOUTFire, Reload,
//! WeaponIdle and GetMaxSpeed are ported here.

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
/// BIG_EXPLOSION_VOLUME and NORMAL_GUN_FLASH.
const BIG_EXPLOSION_VOLUME: i32 = 2048;
const NORMAL_GUN_FLASH: i32 = 256;
/// SCOUT_DAMAGE, SCOUT_RANGE_MODIFER, SCOUT_RELOAD, SCOUT_RELOAD_TIME, SCOUT_IDLE and SCOUT_DRAW,
const SCOUT_DAMAGE: i32 = 75;
const SCOUT_RANGE_MODIFER: f32 = 0.98;
const SCOUT_RELOAD: i32 = 3;
const SCOUT_RELOAD_TIME: f32 = 2.0;
const SCOUT_IDLE: i32 = 0;
const SCOUT_DRAW: i32 = 4;
/// SCOUT_MAX_SPEED and SCOUT_MAX_SPEED_ZOOM, which GetMaxSpeed returns.
const SCOUT_MAX_SPEED: f32 = 260.0;
const SCOUT_MAX_SPEED_ZOOM: f32 = 220.0;

/// The speed at field of view `fov`.
pub(crate) fn max_speed_at(fov: i32) -> f32 {
    if fov == DEFAULT_FOV {
        SCOUT_MAX_SPEED
    } else {
        SCOUT_MAX_SPEED_ZOOM
    }
}

/// The spread is a fixed table: 0.2 in the air, 0.075 running fast, 0 ducking, and 0.007 else.
/// Every shot uses the 1.25 cycle.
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
        0.2
    } else if speed > 170.0 {
        0.075
    } else if flags & FL_DUCKING != 0 {
        0.0
    } else {
        0.007
    };
    fire(game, actors, eng, ent, item, spread, 1.25);
}

/// A zoomed scout drops its zoom for the shot (m_iFOV only, not pev->fov) and remembers it for
/// the resume. An unzoomed one diverts the bullet by 0.025 more.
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
    } else {
        // FlSpread += 0.025f, in float.
        spread += 0.025;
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
    // The shell is thrown 0.56 seconds on, in float.
    p.eject_brass = eng.time() + 0.56;
    p.weapon_volume = BIG_EXPLOSION_VOLUME;
    p.weapon_flash = NORMAL_GUN_FLASH;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: 8192 units, penetration 3, the 7.62 round, and the pistol-style shot.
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
            bullet: Bullet::Player762mm,
            damage: SCOUT_DAMAGE,
            range_modifier: SCOUT_RANGE_MODIFER,
            pistol: true,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the origin is zero, the angles are the player's (pev->angles), the
    // direction is scaled by 1000, and both ints are the punch's x (the original passes x twice).
    let index = game.weapon_precache[WeaponId::Scout as usize].events[0];
    let (angles, punch) = eng
        .ent(ent)
        .map_or(([0.0; 3], [0.0; 3]), |v| (v.angles, v.punchangle));
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            origin: [0.0; 3],
            angles,
            fparam1: vec_ret[0] * 1000.0,
            fparam2: vec_ret[1] * 1000.0,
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
    // KickBack(2.0, 0.0, ...): the punch's x drops by 2 and nothing else moves.
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= 2.0;
    }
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
    game.bots
        .on_player_event(actors.hooks, eng, ent, Deed::Zoomed);
    base::reset_max_speed_at(game, actors, eng, ent, item);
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

/// A zoomed scout is set to 15 and zooms back to 90 through SecondaryAttack, and then the reload
/// animation plays.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Scout);
    if !base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        SCOUT_RELOAD,
        SCOUT_RELOAD_TIME,
    ) {
        return;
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
        SCOUT_IDLE,
        base::use_decrement(WeaponId::Scout),
        actors.hooks,
    );
}

/// After DefaultDeploy the next attack waits 1.25 seconds (the player's next attack too), and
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
            view: "models/v_scout.mdl",
            world: "models/p_scout.mdl",
            anim: SCOUT_DRAW,
            ext: "rifle",
            skiplocal: base::use_decrement(WeaponId::Scout),
        },
        hooks,
    );
    if deployed {
        let next = base::get_next_attack_delay(game, eng, item, 1.25);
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
    base::spawn(game, eng, ent, WeaponId::Scout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::smg_test::{press_attack, smg_in_hand, IN_RELOAD};
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// The secondary attack's button (IN_ATTACK2).
    const IN_ATTACK2: i32 = 1 << 11;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// One press of the zoom button, with the zoom gate cleared as the frame clock would have.
    fn press_zoom(game: &mut Game, eng: &mut Double, item: u16) {
        game.state
            .weapons
            .get_mut(item)
            .expect("the scout")
            .next_secondary_attack = 0.0;
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// The deploy waits 1.25 seconds before the first shot and 1.0 second before a zoom.
    #[test]
    fn the_deploy_waits_1_25_seconds_before_the_first_shot() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        let w = game.state.weapons.get(item).expect("the scout");
        assert!(
            near(w.next_primary_attack, 1.25),
            "{}",
            w.next_primary_attack
        );
        assert!(
            near(w.next_secondary_attack, 1.0),
            "{}",
            w.next_secondary_attack
        );
    }

    /// The zoom steps 90 to 40, 40 to 15, and 15 back to 90, each with the zoom sound.
    #[test]
    fn the_zoom_steps_90_40_15_and_back_to_90() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 40);
        assert_eq!(eng.ent(1).expect("client 1").fov, 40.0);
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

    /// The GetMaxSpeed of the scout is 260 at 90 and 220 zoomed.
    #[test]
    fn the_scout_max_speed_is_260_and_220_zoomed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        assert_eq!(base::max_speed_at(&game.state, item, 90), 260.0);
        assert_eq!(base::max_speed_at(&game.state, item, 40), 220.0);
        assert_eq!(base::max_speed_at(&game.state, item, 15), 220.0);
    }

    /// A zoomed shot drops the zoom for the shot and resumes it later, with the event's angles
    /// taken from the player.
    #[test]
    fn a_zoomed_shot_drops_the_zoom_and_keeps_pev_fov() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        press_zoom(&mut game, &mut eng, item);
        eng.set_time(2.0);
        game.state
            .weapons
            .get_mut(item)
            .expect("the scout")
            .next_primary_attack = 0.0;
        press_attack(&mut game, &mut eng);
        assert_eq!(game.players[&1].hud.fov, 90);
        assert!(game.players[&1].resume_zoom);
        assert_eq!(game.players[&1].last_zoom, 40);
        assert_eq!(
            eng.ent(1).expect("client 1").fov,
            40.0,
            "pev->fov is not set (:124-128)"
        );
    }

    /// A standing shot waits 1.25 seconds, kicks the punch by 2.0, and uses the scout event with
    /// both ints as the punch's x.
    #[test]
    fn a_standing_shot_waits_1_25_seconds_and_kicks_2_degrees() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        game.state
            .weapons
            .get_mut(item)
            .expect("the scout")
            .next_primary_attack = 0.0;
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the scout");
        assert_eq!(w.clip, 9);
        assert!(
            near(w.next_primary_attack, 1.25),
            "{}",
            w.next_primary_attack
        );
        assert!(near(eng.ent(1).expect("client 1").punchangle[0], -2.0));
        assert_eq!(eng.events.len(), 1);
        let (_, _, _, _, args) = eng.events[0];
        assert_eq!(
            args.iparam1, args.iparam2,
            "both ints are the punch's x (:165)"
        );
    }

    /// The reload takes the 2.0 seconds of SCOUT_RELOAD_TIME and returns the zoom to 90 first.
    #[test]
    fn a_reload_while_zoomed_returns_the_zoom_to_90() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_scout", &Default::default());
        press_zoom(&mut game, &mut eng, item);
        press_zoom(&mut game, &mut eng, item);
        assert_eq!(game.players[&1].hud.fov, 15);
        let ammo = game.state.registry.ammo_index(Some("762Nato")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 20;
        {
            let w = game.state.weapons.get_mut(item).expect("the scout");
            w.clip = 0;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert_eq!(
            game.players[&1].hud.fov, 90,
            "the zoom went back to 90 (:199-203)"
        );
        assert_eq!(eng.ent(1).expect("client 1").fov, 90.0);
        assert!(game.state.weapons.get(item).expect("the scout").in_reload);
    }
}
