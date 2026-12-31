//! CUSP, with its shield branches.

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
use crate::player::anim::{set_animation, Hit, PlayerAnim};
use crate::player::Player;
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the event is not played back to the shooter.
const FEV_NOTHOST: i32 = 1 << 0;
/// EF_MUZZLEFLASH (BIT(1)).
const EF_MUZZLEFLASH: i32 = 1 << 1;
/// BIG_EXPLOSION_VOLUME and DIM_GUN_FLASH.
const BIG_EXPLOSION_VOLUME: i32 = 2048;
const DIM_GUN_FLASH: i32 = 128;
/// USP_DAMAGE, USP_DAMAGE_SIL, USP_RANGE_MODIFER and USP_RELOAD_TIME. The damage is an int in
/// FireBullets3.
const USP_DAMAGE: i32 = 34;
const USP_DAMAGE_SIL: i32 = 30;
const USP_RANGE_MODIFER: f32 = 0.79;
const USP_RELOAD_TIME: f32 = 2.7;
/// USP_ADJUST_SIL_TIME.
const USP_ADJUST_SIL_TIME: f32 = 3.13;
/// The usp_e animations.
const USP_IDLE: i32 = 0;
const USP_RELOAD: i32 = 5;
const USP_ATTACH_SILENCER: i32 = 7;
const USP_UNSIL_IDLE: i32 = 8;
const USP_UNSIL_RELOAD: i32 = 13;
const USP_DETACH_SILENCER: i32 = 15;
/// The maximum speed of the USP (USP_MAX_SPEED).
const USP_MAX_SPEED: f32 = 250.0;
/// USP_DRAW: the draw of a silenced USP.
const USP_DRAW: i32 = 6;
/// USP_UNSIL_DRAW: the draw of an unsilenced USP.
const USP_UNSIL_DRAW: i32 = 14;
/// The usp_shield_e animations.
const SHIELD_RELOAD: i32 = 4;
const SHIELD_DRAW: i32 = 5;
const SHIELD_IDLE_UP: i32 = 6;
pub(crate) const SHIELD_UP: i32 = 7;
pub(crate) const SHIELD_DOWN: i32 = 8;

/// The shooter's gun position and the axes of UTIL_MakeVectors(v_angle + punchangle).
struct Aim {
    src: [f32; 3],
    forward: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
}

fn aim(hooks: &gs_hooks::CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> Option<Aim> {
    let v = eng.ent(ent)?;
    let angles = [0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]);
    let [forward, right, up] = crate::make_vectors(angles);
    // GetGunPosition: origin + view_ofs.
    let src = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let src = questions::gun_position(hooks, eng, ent, src);
    Some(Aim {
        src,
        forward,
        right,
        up,
    })
}

/// CBasePlayer::SetAnimation(PLAYER_ATTACK1) and PLAYER_RELOAD, through 14-15's set_animation.
fn player_animation(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    ent: u16,
    anim: PlayerAnim,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        let hit = Hit {
            group: p.last_hit_group,
            ..Hit::default()
        };
        set_animation(
            &mut game.bots,
            eng,
            &mut p.anim,
            ent,
            anim,
            &hit,
            actors.hooks,
        );
    }
}

/// The usp's max clip, iMaxClip(), from the item's info.
fn max_clip(game: &GameState) -> i32 {
    game.registry.max_clip(WeaponId::Usp)
}

/// Whether the USP's silencer is on (WPNSTATE_USP_SILENCED).
fn silenced(game: &GameState, item: u16) -> bool {
    game.weapons
        .get(item)
        .is_some_and(|w| w.weapon_state & base::WPNSTATE_USP_SILENCED != 0)
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy is
/// set here.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Usp);
    base::set_accuracy(game, ent, 0.92);
    spawned
}

/// One round. A single shot counts against m_iShotsFired, and the accuracy is worn down by the time
/// since the last shot. The cycle is shortened by 0.075.
fn usp_fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    cycle: f32,
) {
    let now = eng.time();
    let cycle = cycle - 0.075;
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    w.shots_fired += 1;
    if w.shots_fired > 1 {
        return;
    }
    // Mark the time of this shot and determine the accuracy from the last one.
    if w.last_fire != 0.0 {
        let since = base::since(now, w.last_fire);
        w.accuracy = base::worn(w.accuracy, since, (0.3, 0.275), (0.6, 0.92));
    }
    w.last_fire = now;
    if w.clip <= 0 {
        if w.fire_on_empty {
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

    let next = base::get_next_attack_delay(game, eng, item, cycle);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    w.next_primary_attack = next;
    w.next_secondary_attack = next;
    w.clip -= 1;
    let clip = w.clip;
    let silenced = w.weapon_state & base::WPNSTATE_USP_SILENCED != 0;
    // SetPlayerShieldAnim before the attack animation.
    if let Some(p) = actors.players.get_mut(&ent) {
        base::set_player_shield_anim(game, p, item, "shieldgun");
    }
    player_animation(game, eng, actors, ent, PlayerAnim::Attack1);
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = BIG_EXPLOSION_VOLUME;
        p.weapon_flash = DIM_GUN_FLASH;
    }
    if !silenced {
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= EF_MUZZLEFLASH;
        }
    }
    let Some(aim) = aim(actors.hooks, eng, ent) else {
        return;
    };
    let seed = actors.players.get(&ent).map_or(0, |p| p.random_seed);
    let shot = Shot {
        src: aim.src,
        dir: aim.forward,
        spread,
        distance: 4096.0,
        penetration: 1,
        bullet: Bullet::Player45acp,
        damage: if silenced { USP_DAMAGE_SIL } else { USP_DAMAGE },
        range_modifier: USP_RANGE_MODIFER,
        pistol: true,
        seed,
        right: aim.right,
        up: aim.up,
    };
    let dir = bullets::fire_bullets3(game, actors, eng, ent, ent, &shot);
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    let index = game.weapon_precache[WeaponId::Usp as usize].events[0];
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            fparam1: dir[0],
            fparam2: dir[1],
            iparam1: base::event_int(punch[0], 100.0),
            iparam2: 0,
            bparam1: i32::from(clip == 0),
            bparam2: i32::from(silenced),
            ..EventArgs::default()
        },
    );
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 2.0;
    }
    // KickBack(2.0, 0.0, ...): the punch's x drops by 2 and nothing else moves.
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= 2.0;
    }
    // ResetPlayerShieldAnim.
    if let Some(p) = actors.players.get_mut(&ent) {
        base::reset_player_shield_anim(game, p, item, "shieldgun");
    }
}

/// Four spreads by the state of the player (airborne, moving, ducking, standing) and whether
/// the silencer is on. Every cycle is 0.225 s.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(acc) = game.weapons.get(item).map(|w| w.accuracy) else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let airborne = v.flags & FL_ONGROUND == 0;
    let moving = length_2d_f64(v.velocity) > 0.0;
    let ducking = v.flags & FL_DUCKING != 0;
    let (k, cycle) = if silenced(game, item) {
        match (airborne, moving, ducking) {
            (true, _, _) => (1.3, 0.225),
            (false, true, _) => (0.25, 0.225),
            (false, false, true) => (0.125, 0.225),
            (false, false, false) => (0.15, 0.225),
        }
    } else {
        match (airborne, moving, ducking) {
            (true, _, _) => (1.2, 0.225),
            (false, true, _) => (0.225, 0.225),
            (false, false, true) => (0.08, 0.225),
            (false, false, false) => (0.1, 0.225),
        }
    };
    usp_fire(game, actors, eng, ent, item, base::scaled(k, acc), cycle);
}

/// A shield owner raises or lowers the shield (ShieldSecondaryFire). Else the silencer toggle:
/// the view animation of attaching or detaching it, the animation extension "onehanded", and the
/// timers of USP_ADJUST_SIL_TIME.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        if base::shield_secondary_fire(
            game,
            eng,
            actors.rules,
            ent,
            p,
            item,
            SHIELD_UP,
            SHIELD_DOWN,
            actors.hooks,
        ) {
            return;
        }
    }
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    let anim = if w.weapon_state & base::WPNSTATE_USP_SILENCED != 0 {
        w.weapon_state &= !base::WPNSTATE_USP_SILENCED;
        USP_DETACH_SILENCER
    } else {
        w.weapon_state |= base::WPNSTATE_USP_SILENCED;
        USP_ATTACH_SILENCER
    };
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim,
        base::use_decrement(WeaponId::Usp),
        actors.hooks,
    );
    if let Some(p) = actors.players.get_mut(&ent) {
        p.anim.anim_ext = "onehanded";
    }
    // m_flNextSecondaryAttack = m_flTimeWeaponIdle = UTIL_WeaponTimeBase() + USP_ADJUST_SIL_TIME.
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_secondary_attack = USP_ADJUST_SIL_TIME;
        w.time_weapon_idle = USP_ADJUST_SIL_TIME;
    }
    let next = base::get_next_attack_delay(game, eng, item, USP_ADJUST_SIL_TIME);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
    }
}

/// DefaultReload alone looks at the reserve. The animation is the shield's for a shield owner, else
/// it depends on the silencer. A reload that starts sets the accuracy to 0.92.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let has_shield = actors.players.get(&ent).is_some_and(Player::has_shield);
    let anim = if has_shield {
        SHIELD_RELOAD
    } else if silenced(game, item) {
        USP_RELOAD
    } else {
        USP_UNSIL_RELOAD
    };
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        max_clip(game),
        anim,
        USP_RELOAD_TIME,
    ) {
        player_animation(game, eng, actors, ent, PlayerAnim::Reload);
        if let Some(w) = game.weapons.get_mut(item) {
            w.accuracy = 0.92;
        }
    }
}

/// A shield owner waits 20 s and sends the raised shield's idle when it is up. Else the idle is
/// the silenced or unsilenced one, with the timer of 60 s. Nothing is drawn: the USP has no
/// random idle.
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
    if w.time_weapon_idle > 0.0 {
        return;
    }
    if actors.players.get(&ent).is_some_and(Player::has_shield) {
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = 20.0;
        }
        if base::shield_drawn(game, item) {
            base::send_weapon_anim(
                eng,
                ent,
                item,
                SHIELD_IDLE_UP,
                base::use_decrement(WeaponId::Usp),
                actors.hooks,
            );
        }
        return;
    }
    if w.clip == 0 {
        return;
    }
    // `(~m_iWeaponState & WPNSTATE_USP_SILENCED) ? USP_UNSIL_IDLE : USP_IDLE`.
    let anim = if w.weapon_state & base::WPNSTATE_USP_SILENCED == 0 {
        USP_UNSIL_IDLE
    } else {
        USP_IDLE
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 60.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim,
        base::use_decrement(WeaponId::Usp),
        actors.hooks,
    );
}

/// The draw animation depends on the silencer: USP_DRAW when it is on, USP_UNSIL_DRAW when it
/// is off. A shield owner's silencer comes off, and the shield models are drawn with
/// USP_SHIELD_DRAW and the "shieldgun" extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::begin_deploy(game, item, USP_MAX_SPEED);
    base::set_accuracy(game, item, 0.92);
    player.shield_drawn = false;
    if player.has_shield() {
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state &= !base::WPNSTATE_USP_SILENCED;
        }
        return base::default_deploy(
            game,
            eng,
            ent,
            player,
            item,
            &base::Deployment {
                view: "models/shield/v_shield_usp.mdl",
                world: "models/shield/p_shield_usp.mdl",
                anim: SHIELD_DRAW,
                ext: "shieldgun",
                skiplocal: base::use_decrement(WeaponId::Usp),
            },
            hooks,
        );
    }
    let anim = if silenced(game, item) {
        USP_DRAW
    } else {
        USP_UNSIL_DRAW
    };
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_usp.mdl",
            world: "models/p_usp.mdl",
            anim,
            ext: "onehanded",
            skiplocal: base::use_decrement(WeaponId::Usp),
        },
        hooks,
    )
}
