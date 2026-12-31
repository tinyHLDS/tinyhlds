//! CELITE. Its Spawn, Deploy, PrimaryAttack, Reload and WeaponIdle are ported here. CELITE has no
//! SecondaryAttack of its own: the base's is empty, so base.rs has no Elite arm for it and none is
//! ported.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::{FL_DUCKING, FL_ONGROUND};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::pathtrack::along;
use crate::player::anim::{self, Hit, PlayerAnim};
use crate::player::Player;
use crate::toggle::length_2d_f64;

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy is
/// set here.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Elite);
    base::set_accuracy(game, ent, 0.88);
    spawned
}

/// ELITE_DAMAGE: the base damage, 36.0 as FireBullets3 takes it.
const ELITE_DAMAGE: i32 = 36;
/// ELITE_RANGE_MODIFER: the damage kept per 500 units.
const ELITE_RANGE_MODIFER: f32 = 0.75;
/// ELITE_RELOAD_TIME.
const ELITE_RELOAD_TIME: f32 = 4.5;
/// ELITE_MAX_CLIP.
const ELITE_MAX_CLIP: i32 = 30;
/// The elite_e animations.
const ELITE_IDLE: i32 = 0;
const ELITE_IDLE_LEFTEMPTY: i32 = 1;
const ELITE_RELOAD: i32 = 14;
/// The maximum speed of the Elite (ELITE_MAX_SPEED), which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 250.0;
/// ELITE_DRAW: the draw animation.
const ELITE_DRAW: i32 = 15;
/// EF_MUZZLEFLASH: the muzzle flash light of the entity.
const EF_MUZZLEFLASH: i32 = 2;
/// FEV_NOTHOST: the flag CLIENT_WEAPONS gives the fire events.
const FEV_NOTHOST: i32 = 1;
/// DIM_GUN_FLASH: the muzzle flash the player's weapon_flash takes.
const DIM_GUN_FLASH: i32 = 128;
/// BIG_EXPLOSION_VOLUME: the noise the player's weapon_volume takes.
const BIG_EXPLOSION_VOLUME: i32 = 2048;

/// The spread depends on how the shooter moves: in the air, running, ducking, or standing.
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
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let flags = v.flags;
    let speed = length_2d_f64(v.velocity);
    let scale = if flags & FL_ONGROUND == 0 {
        1.3
    } else if speed > 0.0 {
        0.175
    } else if flags & FL_DUCKING != 0 {
        0.08
    } else {
        0.1
    };
    elite_fire(
        game,
        actors,
        eng,
        ent,
        item,
        base::scaled(scale, accuracy),
        0.2,
    );
}

/// The two hands fire in turn, the left one first. The bullet's spread is drawn by FireBullets3
/// from the player's shared seed, not from the engine stream.
fn elite_fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    cycle: f32,
) {
    // The Elite fires faster than its cycle.
    let cycle = cycle - 0.078;
    let now = eng.time();
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    // A second shot in one click does nothing.
    w.shots_fired += 1;
    if w.shots_fired > 1 {
        return;
    }
    // The time since the last shot moves the accuracy.
    let time_diff = now - w.last_fire;
    if w.last_fire != 0.0 {
        // flTimeDiff is stored in a float, unlike the time of the other pistols.
        w.accuracy = base::worn(w.accuracy, time_diff.into(), (0.325, 0.275), (0.55, 0.88));
    }
    w.last_fire = now;
    let (clip, fire_on_empty) = (w.clip, w.fire_on_empty);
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
    // Both timers take the same delay.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    w.next_primary_attack = next;
    w.next_secondary_attack = next;
    w.clip -= 1;
    let clip = w.clip;
    let left = w.weapon_state & base::WPNSTATE_ELITE_LEFT != 0;
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    player.weapon_volume = BIG_EXPLOSION_VOLUME;
    player.weapon_flash = DIM_GUN_FLASH;
    let seed = player.random_seed;

    let Some(v) = eng.ent(ent) else {
        return;
    };
    // UTIL_MakeVectors(v_angle + punchangle).
    let angles = [0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]);
    let [forward, right, up] = crate::make_vectors(angles);
    // GetGunPosition.
    let gun = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let gun = questions::gun_position(actors.hooks, eng, ent, gun);
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }

    let events = game.weapon_precache[WeaponId::Elite as usize].events;
    if left {
        // The left hand's shot starts 5 units left of the gun.
        let src = along(gun, right.map(f64::from), -5.0);
        let shot = fire_shot(src, forward, spread, seed, right, up);
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state &= !base::WPNSTATE_ELITE_LEFT;
        }
        player_anim(game, eng, actors, ent, PlayerAnim::Attack1);
        let dir = bullets::fire_bullets3(game, actors, eng, ent, ent, &shot);
        fire_event(eng, ent, events[0], time_diff, dir, clip);
    } else {
        // The right hand's shot starts 5 units right of the gun.
        let src = along(gun, right.map(f64::from), 5.0);
        let shot = fire_shot(src, forward, spread, seed, right, up);
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state |= base::WPNSTATE_ELITE_LEFT;
        }
        player_anim(game, eng, actors, ent, PlayerAnim::Attack2);
        let dir = bullets::fire_bullets3(game, actors, eng, ent, ent, &shot);
        fire_event(eng, ent, events[1], time_diff, dir, clip);
    }

    // UTIL_WeaponTimeBase is 0 under CLIENT_WEAPONS.
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 2.0;
    }
    // KickBack(2.0, 0.0, ...): the punch's x drops by 2 and nothing else moves.
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= 2.0;
    }
}

/// The shot of one hand, as ELITEFire passes FireBullets3. Its penetration is 1 and its bullet type
/// is BULLET_PLAYER_9MM, which is also 1: the two arguments are as the original gives them, in the
/// order it gives them.
fn fire_shot(
    src: [f32; 3],
    dir: [f32; 3],
    spread: f32,
    seed: u32,
    right: [f32; 3],
    up: [f32; 3],
) -> Shot {
    Shot {
        src,
        dir,
        spread,
        distance: 8192.0,
        penetration: 1,
        bullet: Bullet::Player9mm,
        damage: ELITE_DAMAGE,
        range_modifier: ELITE_RANGE_MODIFER,
        pistol: true,
        seed,
        right,
        up,
    }
}

/// The player's animation for a hand, SetAnimation with no hit.
fn player_anim(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    ent: u16,
    player_anim: PlayerAnim,
) {
    if let Some(player) = actors.players.get_mut(&ent) {
        anim::set_animation(
            &mut game.bots,
            eng,
            &mut player.anim,
            ent,
            player_anim,
            &Hit::default(),
            actors.hooks,
        );
    }
}

/// PLAYBACK_EVENT_FULL of a hand's fire event: the time since the last shot, the spread's x, the
/// spread's y in hundredths, and the clip left.
fn fire_event(
    eng: &mut dyn EngineApi,
    ent: u16,
    index: u16,
    time_diff: f32,
    dir: [f32; 3],
    clip: i32,
) {
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            origin: [0.0; 3],
            angles: [0.0; 3],
            fparam1: time_diff,
            fparam2: dir[0],
            iparam1: base::event_int(dir[1], 100.0),
            iparam2: clip,
            bparam1: 0,
            bparam2: 0,
        },
    );
}

/// DefaultReload alone looks at the reserve.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        ELITE_MAX_CLIP,
        ELITE_RELOAD,
        ELITE_RELOAD_TIME,
    ) {
        player_anim(game, eng, actors, ent, PlayerAnim::Reload);
        if let Some(w) = game.weapons.get_mut(item) {
            w.accuracy = 0.88;
        }
    }
}

/// The idle animation, once the last one has run out. `base::weapon_idle` makes the
/// GetAutoaimVector call.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };
    // UTIL_WeaponTimeBase() is 0 under CLIENT_WEAPONS.
    if w.time_weapon_idle > 0.0 || w.clip == 0 {
        return;
    }
    let anim_ = if w.clip == 1 {
        ELITE_IDLE_LEFTEMPTY
    } else {
        ELITE_IDLE
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 60.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim_,
        base::use_decrement(WeaponId::Elite),
        actors.hooks,
    );
}

/// The left-hand bit is set when the clip is even. The elite's max speed is the constant
/// MAX_SPEED, which GetMaxSpeed returns, so the Deploy does not set one.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(w) = game.weapons.get_mut(item) {
        if w.clip & 1 == 0 {
            w.weapon_state |= base::WPNSTATE_ELITE_LEFT;
        }
    }
    // m_flAccuracy.
    base::set_accuracy(game, item, 0.88);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_elite.mdl",
            world: "models/p_elite.mdl",
            anim: ELITE_DRAW,
            ext: "dualpistols",
            skiplocal: base::use_decrement(WeaponId::Elite),
        },
        hooks,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::double::{Double, TraceBlock};
    use crate::multiplay::Rules;
    use crate::player::Ids;

    /// The item entity of the elite in the tests.
    const ITEM: u16 = 2;

    /// A player at the origin, eyes 28 units up, on the ground or in the air, with an elite in
    /// hand. The clip is full and the accuracy is the deploy's 0.88. The left bit is set as the
    /// deploy sets it on an even clip.
    fn armed(flags: u32) -> (GameState, Double) {
        let mut game = GameState::default();
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        let v = eng.ent_mut(1).expect("the player");
        v.flags = flags;
        v.view_ofs = [0.0, 0.0, 28.0];
        let mut weapon = base::Weapon::new(WeaponId::Elite);
        weapon.clip = 30;
        weapon.accuracy = 0.88;
        weapon.weapon_state = base::WPNSTATE_ELITE_LEFT;
        game.weapons.set(ITEM, weapon);
        game.weapon_precache[WeaponId::Elite as usize].events = [11, 12];
        (game, eng)
    }

    /// One PrimaryAttack of player 1 with the elite at ITEM. The base's item_post_frame takes
    /// shots_fired back down between clicks, so each call here starts from a click's zero.
    fn fire(game: &mut GameState, eng: &mut Double) {
        game.weapons.get_mut(ITEM).expect("the elite").shots_fired = 0;
        let mut players = BTreeMap::from([(1, Player::default())]);
        let mut rules = Rules::default();
        let ids = Ids::default();
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &gs_hooks::CombatHooks::default(),
        };
        primary_attack(game, &mut actors, eng, 1, ITEM);
    }

    /// CELITE::ELITEFire: the hands fire in turn, the left first (the deploy's
    /// WPNSTATE_ELITE_LEFT). Each shot plays its hand's event (events 11 and 12, FEV_NOTHOST),
    /// spends one round, and sets the next attack 0.122 on (0.2 - 0.078). The shot sets the idle
    /// timer to 2.
    #[test]
    fn the_hands_fire_in_turn_with_their_own_events() {
        let (mut game, mut eng) = armed(FL_ONGROUND);
        for _ in 0..3 {
            fire(&mut game, &mut eng);
        }
        let indices: Vec<u16> = eng.events.iter().map(|e| e.2).collect();
        assert_eq!(indices, [11, 12, 11]);
        assert!(eng
            .events
            .iter()
            .all(|e| e.0 == FEV_NOTHOST && e.1 == Some(1)));
        let w = game.weapons.get(ITEM).expect("the elite");
        assert_eq!(w.clip, 27);
        assert!((w.next_primary_attack - 0.122).abs() < 1e-6);
        assert_eq!(w.time_weapon_idle, 2.0);
    }

    /// CELITE::ELITEFire: a shot 0.1 after the last one takes the accuracy down by (0.325 - 0.1) *
    /// 0.275, and its event reports the 0.1 gap as fparam1. The first shot has no last shot, so the
    /// accuracy is not moved.
    #[test]
    fn a_quick_second_shot_lowers_the_accuracy_and_reports_the_gap() {
        let (mut game, mut eng) = armed(FL_ONGROUND);
        fire(&mut game, &mut eng);
        assert_eq!(game.weapons.get(ITEM).expect("the elite").accuracy, 0.88);
        eng.set_time(10.1);
        fire(&mut game, &mut eng);
        let w = game.weapons.get(ITEM).expect("the elite");
        assert!((w.accuracy - (0.88 - 0.225 * 0.275)).abs() < 1e-4);
        let gap = eng.events[1].4.fparam1;
        assert!((gap - 0.1).abs() < 1e-4);
    }

    /// FireBullets3 through ELITEFire: the 9mm bullet hits the func_breakable in front of the
    /// shooter, and the breakable takes damage.
    #[test]
    fn the_bullet_damages_the_breakable_it_hits() {
        let (mut game, mut eng) = armed(FL_ONGROUND);
        eng.trace_blocks = vec![TraceBlock {
            end: None,
            hit: 5,
            fraction: 0.5,
            hitgroup: 0,
            normal: [-1.0, 0.0, 0.0],
            texture: None,
        }];
        eng.ent_mut(5).expect("the breakable").classname = "func_breakable".to_string();
        let keys = [("material", "1"), ("health", "100"), ("origin", "0 0 0")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec();
        crate::breakable::func_breakable_spawn(&mut game, &mut eng, 5, &keys);
        fire(&mut game, &mut eng);
        assert!(eng.ent(5).expect("the breakable").health < 100.0);
    }
}
