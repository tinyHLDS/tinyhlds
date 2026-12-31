//! CXM1014: the auto shotgun. Each round is six buckshot pellets, and the reload loads one shell at
//! a time through DefaultShotgunReload, with two shell sounds.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::buckshot::{self, Cone, Volley};
use crate::combat::random::shared_random_long;
use crate::consts::FL_ONGROUND;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{set_animation, Hit, PlayerAnim};
use crate::player::Player;

/// EF_MUZZLEFLASH (BIT(1)).
const EF_MUZZLEFLASH: i32 = 1 << 1;
/// LOUD_GUN_VOLUME and BRIGHT_GUN_FLASH.
const LOUD_GUN_VOLUME: i32 = 1000;
const BRIGHT_GUN_FLASH: i32 = 512;
/// XM1014_CONE_VECTOR.
const CONE: [f32; 2] = [0.0725, 0.0725];
/// XM1014_MAX_SPEED.
pub(crate) const MAX_SPEED: f32 = 240.0;
/// The xm1014_e animations.
const XM1014_IDLE: i32 = 0;
const XM1014_RELOAD: i32 = 3;
const XM1014_PUMP: i32 = 4;
const XM1014_START_RELOAD: i32 = 5;
const XM1014_DRAW: i32 = 6;
/// The two shell sounds of the reload.
const RELOAD_SOUNDS: [&str; 2] = ["weapons/reload1.wav", "weapons/reload3.wav"];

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

/// The owner's shared seed (m_pPlayer->random_seed).
fn seed_of(actors: &Actors, ent: u16) -> u32 {
    actors.players.get(&ent).map_or(0, |p| p.random_seed)
}

/// CBasePlayer::SetAnimation(PLAYER_ATTACK1).
fn attack_animation(game: &mut GameState, eng: &mut dyn EngineApi, actors: &mut Actors, ent: u16) {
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
            PlayerAnim::Attack1,
            &hit,
            actors.hooks,
        );
    }
}

/// The xm1014's max clip, iMaxClip(), from the item's info.
fn max_clip(game: &GameState) -> i32 {
    game.registry.max_clip(WeaponId::Xm1014)
}

/// The Precache, the model, the default give and the clip come from the base Spawn.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::Xm1014)
}

pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::begin_deploy(game, item, MAX_SPEED);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_xm1014.mdl",
            world: "models/p_xm1014.mdl",
            anim: XM1014_DRAW,
            ext: "m249",
            skiplocal: base::use_decrement(WeaponId::Xm1014),
        },
        hooks,
    )
}

/// The base dry-fire click runs first, and then the flag is cleared, so the next click waits
/// for ResetEmptySound (WeaponIdle).
pub(crate) fn play_empty_sound(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    item: u16,
) {
    base::play_empty_sound(game, eng, hooks, ent, item);
    if let Some(w) = game.weapons.get_mut(item) {
        w.play_empty_sound = false;
    }
}

/// DefaultShotgunReload(XM1014_RELOAD, XM1014_START_RELOAD, 0.3, 0.55, the two shell sounds).
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::default_shotgun_reload(
        game,
        actors,
        eng,
        ent,
        item,
        XM1014_RELOAD,
        XM1014_START_RELOAD,
        0.3,
        0.55,
        &RELOAD_SOUNDS,
    );
}

/// An empty clip reloads, then clicks if the clip is still empty, and waits one attack delay (the
/// `#else` of BUILD_LATEST_FIXES). A round fires six buckshot pellets of 3048 units, then the
/// timers, and a punch from the shared seed. The event's fparam1 and fparam2 are m_vVecAiming,
/// which no code assigns, so they are zero. Its iparam1 is 7 and bparam1 is the empty clip. The
/// xm1014 sets no m_flEjectBrass: its shell comes from the client event alone.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(clip) = game.weapons.get(item).map(|w| w.clip) else {
        return;
    };
    if clip <= 0 {
        reload(game, actors, eng, ent, item);
        if game.weapons.get(item).is_some_and(|w| w.clip == 0) {
            play_empty_sound(game, eng, actors.hooks, ent, item);
        }
        game.bots
            .on_player_event(actors.hooks, eng, ent, Deed::FiredOnEmpty);
        let next = base::get_next_attack_delay(game, eng, item, 1.0);
        if let Some(w) = game.weapons.get_mut(item) {
            w.next_primary_attack = next;
        }
        return;
    }
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    w.clip -= 1;
    let clip = w.clip;
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = LOUD_GUN_VOLUME;
        p.weapon_flash = BRIGHT_GUN_FLASH;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    attack_animation(game, eng, actors, ent);
    let Some(aim) = aim(actors.hooks, eng, ent) else {
        return;
    };
    // FireBuckshots(6, vecSrc, vecAiming, vecCone, 3048.0f, 0, XM1014_DAMAGE, pev).
    let volley = Volley {
        pellets: 6,
        src: aim.src,
        cone: Cone {
            dir: aim.forward,
            right: aim.right,
            up: aim.up,
            spread: CONE,
        },
        distance: 3048.0,
    };
    buckshot::fire_buckshots(game, actors, eng, ent, &volley);
    // m_vVecAiming is zero, so fparam1 and fparam2 are zero and int(0 * 100) is zero.
    let index = game.weapon_precache[WeaponId::Xm1014 as usize].events[0];
    let flags = base::fire_event_flags(&game.registry, eng, ent, WeaponId::Xm1014);
    eng.playback_event(
        flags,
        Some(ent),
        index,
        0.0,
        EventArgs {
            iparam1: 7,
            bparam1: i32::from(clip == 0),
            ..EventArgs::default()
        },
    );

    // The last round with no reserve calls SetSuitUpdate("!HEV_AMO0"), whose body is empty.
    let ammo_type = game.weapons.get(item).map_or(-1, |w| w.primary_ammo);
    if clip == 0 && base::owner_ammo(actors, ent, ammo_type) <= 0 {
        base::set_suit_update("!HEV_AMO0");
    }

    let time_base = base::WEAPON_TIME_BASE;
    // The gun has no pump time.
    let next = base::get_next_attack_delay(game, eng, item, 0.25);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
        w.next_secondary_attack = time_base + 0.25;
        w.time_weapon_idle = if clip != 0 { time_base + 2.25 } else { 0.75 };
        w.in_special_reload = 0;
    }
    // The punch: the shared seed plus one, 3 to 5 on the ground and 7 to 10 in the air.
    let seed = seed_of(actors, ent).wrapping_add(1);
    let on_ground = eng.ent(ent).is_some_and(|v| v.flags & FL_ONGROUND != 0);
    let kick = if on_ground {
        shared_random_long(seed, 3, 5)
    } else {
        shared_random_long(seed, 7, 10)
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= kick as f32;
    }
}

/// The same structure as the m3's idle, with the xm1014's animations.
/// `base::weapon_idle` makes the GetAutoaimVector call.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let time_base = base::WEAPON_TIME_BASE;
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };
    if w.time_weapon_idle >= time_base {
        return;
    }
    let ammo = base::owner_ammo(actors, ent, w.primary_ammo);
    let skiplocal = base::use_decrement(WeaponId::Xm1014);
    if w.clip == 0 && w.in_special_reload == 0 && ammo != 0 {
        reload(game, actors, eng, ent, item);
    } else if w.in_special_reload != 0 {
        if w.clip != max_clip(game) && ammo != 0 {
            reload(game, actors, eng, ent, item);
        } else {
            base::send_weapon_anim(eng, ent, item, XM1014_PUMP, skiplocal, actors.hooks);
            if let Some(row) = game.weapons.get_mut(item) {
                row.in_special_reload = 0;
                row.time_weapon_idle = time_base + 1.5;
            }
        }
    } else {
        if let Some(row) = game.weapons.get_mut(item) {
            row.time_weapon_idle = time_base + 20.0;
        }
        base::send_weapon_anim(eng, ent, item, XM1014_IDLE, skiplocal, actors.hooks);
    }
}
