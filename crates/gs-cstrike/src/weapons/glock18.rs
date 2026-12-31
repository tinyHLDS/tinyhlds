//! CGLOCK18 and CBasePlayerWeapon::FireRemaining, which both the glock's and the famas's bursts
//! use. The shield branches are here too.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::famas;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::{FL_DUCKING, FL_ONGROUND};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{set_animation, Hit, PlayerAnim};
use crate::player::hud::{client_print, HUD_PRINTCENTER};
use crate::player::Player;
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the event is not played back to the shooter.
const FEV_NOTHOST: i32 = 1 << 0;
/// EF_MUZZLEFLASH (BIT(1)).
const EF_MUZZLEFLASH: i32 = 1 << 1;
/// NORMAL_GUN_VOLUME and NORMAL_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
const NORMAL_GUN_FLASH: i32 = 256;
/// WPNSTATE_GLOCK18_BURST_MODE.
const WPNSTATE_GLOCK18_BURST_MODE: i32 = 1 << 1;
/// GLOCK18_DAMAGE, GLOCK18_RANGE_MODIFER and GLOCK18_RELOAD_TIME. The damage is an int in
/// FireBullets3, so it is 25 there.
const GLOCK18_DAMAGE: i32 = 25;
const GLOCK18_RANGE_MODIFER: f32 = 0.75;
const GLOCK18_RELOAD_TIME: f32 = 2.2;
/// The glock18_e animations.
const GLOCK18_IDLE1: i32 = 0;
const GLOCK18_IDLE2: i32 = 1;
const GLOCK18_IDLE3: i32 = 2;
const GLOCK18_RELOAD: i32 = 7;
const GLOCK18_RELOAD2: i32 = 12;
/// The maximum speed of the Glock 18 (GLOCK18_MAX_SPEED).
const GLOCK18_MAX_SPEED: f32 = 250.0;
/// GLOCK18_DRAW and GLOCK18_DRAW2: the two draw animations, picked at random.
const GLOCK18_DRAW: i32 = 8;
const GLOCK18_DRAW2: i32 = 11;
/// The glock18_shield_e animations.
const SHIELD_RELOAD: i32 = 4;
const SHIELD_DRAW: i32 = 5;
const SHIELD_IDLE_UP: i32 = 6;
pub(crate) const SHIELD_UP: i32 = 7;
pub(crate) const SHIELD_DOWN: i32 = 8;

/// The shot of one GLOCK18Fire call: the spread, the cycle time, and whether it is a burst.
struct Fire {
    spread: f32,
    cycle: f32,
    burst: bool,
}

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

/// The owner's shared seed, which the spread is drawn from (m_pPlayer->random_seed).
fn seed_of(actors: &Actors, ent: u16) -> u32 {
    actors.players.get(&ent).map_or(0, |p| p.random_seed)
}

/// CBasePlayer::SetAnimation(PLAYER_ATTACK1), the shooter's attack animation (14-15's).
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

/// The glock's max clip, iMaxClip(), from the item's info.
fn max_clip(game: &GameState) -> i32 {
    game.registry.max_clip(WeaponId::Glock18)
}

/// The next round of a burst. `glock` picks the glock branch (bIsGlock) or the famas branch (the
/// 5.56 rounds at m_fBurstSpread). A round costs the clip only.
pub(crate) fn fire_remaining(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    glock: bool,
) {
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    // `if (--m_iClip < 0)`: the clip is clamped and the burst ends with no round.
    w.clip -= 1;
    if w.clip < 0 {
        w.clip = 0;
        if glock {
            w.glock18_shots_fired = 3;
            w.glock18_shoot = 0.0;
        } else {
            w.famas_shots_fired = 3;
            w.famas_shoot = 0.0;
        }
        return;
    }
    let clip = w.clip;
    let burst_spread = w.burst_spread;
    let Some(aim) = aim(actors.hooks, eng, ent) else {
        return;
    };
    let seed = seed_of(actors, ent);
    let shot = if glock {
        Shot {
            src: aim.src,
            dir: aim.forward,
            spread: 0.05,
            distance: 8192.0,
            penetration: 1,
            bullet: Bullet::Player9mm,
            damage: GLOCK18_DAMAGE,
            range_modifier: 0.9,
            pistol: true,
            seed,
            right: aim.right,
            up: aim.up,
        }
    } else {
        // FireBullets3(..., m_fBurstSpread, 8192, 2, BULLET_PLAYER_556MM, FAMAS_DAMAGE, 0.96).
        Shot {
            src: aim.src,
            dir: aim.forward,
            spread: burst_spread,
            distance: 8192.0,
            penetration: 2,
            bullet: Bullet::Player556mm,
            damage: famas::DAMAGE,
            range_modifier: famas::RANGE_MODIFIER,
            pistol: false,
            seed,
            right: aim.right,
            up: aim.up,
        }
    };
    let dir = bullets::fire_bullets3(game, actors, eng, ent, ent, &shot);
    // The glock's event takes int(punch * 10000) and the famas's int(punch * 10000000).
    let (weapon, scale, bparam1) = if glock {
        (WeaponId::Glock18, 10000.0, i32::from(clip == 0))
    } else {
        (WeaponId::Famas, 10_000_000.0, 0)
    };
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    let index = game.weapon_precache[weapon as usize].events[0];
    let flags = if glock {
        FEV_NOTHOST
    } else {
        base::fire_event_flags(&game.registry, eng, ent, WeaponId::Famas)
    };
    eng.playback_event(
        flags,
        Some(ent),
        index,
        0.0,
        EventArgs {
            fparam1: dir[0],
            fparam2: dir[1],
            iparam1: base::event_int(punch[0], scale),
            iparam2: base::event_int(punch[1], scale),
            bparam1,
            bparam2: 0,
            ..EventArgs::default()
        },
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    attack_animation(game, eng, actors, ent);
    let now = eng.time();
    // `if (++shotsFired != 3)`: the burst has three rounds in all.
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    let (shots, shoot) = if glock {
        (&mut w.glock18_shots_fired, &mut w.glock18_shoot)
    } else {
        (&mut w.famas_shots_fired, &mut w.famas_shoot)
    };
    *shots += 1;
    *shoot = if *shots != 3 { now + 0.1 } else { 0.0 };
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy is
/// set here; the burst state starts at zero with the new row.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Glock18);
    base::set_accuracy(game, ent, 0.9);
    spawned
}

/// A burst (`bFireBurst`) resets its round count and schedules the next two rounds
/// (m_flGlock18Shoot). A single shot counts against m_iShotsFired and shortens the cycle by
/// 0.05. The accuracy is worn down by the time since the last shot.
fn glock18_fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    fire: Fire,
) {
    let now = eng.time();
    let mut cycle = fire.cycle;
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if fire.burst {
        w.glock18_shots_fired = 0;
    } else {
        w.shots_fired += 1;
        if w.shots_fired > 1 {
            return;
        }
        cycle -= 0.05;
    }
    // Mark the time of this shot and determine the accuracy from the last one.
    if w.last_fire != 0.0 {
        let since = base::since(now, w.last_fire);
        w.accuracy = base::worn(w.accuracy, since, (0.325, 0.275), (0.6, 0.9));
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
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = NORMAL_GUN_VOLUME;
        p.weapon_flash = NORMAL_GUN_FLASH;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    attack_animation(game, eng, actors, ent);
    let Some(aim) = aim(actors.hooks, eng, ent) else {
        return;
    };
    let seed = seed_of(actors, ent);
    let shot = Shot {
        src: aim.src,
        dir: aim.forward,
        spread: fire.spread,
        distance: 8192.0,
        penetration: 1,
        bullet: Bullet::Player9mm,
        damage: GLOCK18_DAMAGE,
        range_modifier: GLOCK18_RANGE_MODIFER,
        pistol: true,
        seed,
        right: aim.right,
        up: aim.up,
    };
    let dir = bullets::fire_bullets3(game, actors, eng, ent, ent, &shot);
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    let index = game.weapon_precache[WeaponId::Glock18 as usize].events[0];
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            fparam1: dir[0],
            fparam2: dir[1],
            iparam1: base::event_int(punch[0], 100.0),
            iparam2: base::event_int(punch[1], 100.0),
            bparam1: i32::from(clip == 0),
            bparam2: 0,
            ..EventArgs::default()
        },
    );
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    // The shot's idle is 2.5 s, and a burst schedules its next two rounds.
    w.time_weapon_idle = 2.5;
    if fire.burst {
        w.glock18_shots_fired += 1;
        w.glock18_shoot = now + 0.1;
    }
    // ResetPlayerShieldAnim.
    if let Some(p) = actors.players.get_mut(&ent) {
        base::reset_player_shield_anim(game, p, item, "shieldgun");
    }
}

/// Four spreads by the state of the player (airborne, moving, ducking, standing) and the
/// burst mode. The burst cycle is 0.5 s and the single cycle 0.2 s.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let airborne = v.flags & FL_ONGROUND == 0;
    let moving = length_2d_f64(v.velocity) > 0.0;
    let ducking = v.flags & FL_DUCKING != 0;
    let burst = w.weapon_state & WPNSTATE_GLOCK18_BURST_MODE != 0;
    let acc = w.accuracy;
    let (k, cycle) = match (burst, airborne, moving, ducking) {
        (true, true, _, _) => (1.2, 0.5),
        (true, false, true, _) => (0.185, 0.5),
        (true, false, false, true) => (0.095, 0.5),
        (true, false, false, false) => (0.3, 0.5),
        (false, true, _, _) => (1.0, 0.2),
        (false, false, true, _) => (0.165, 0.2),
        (false, false, false, true) => (0.075, 0.2),
        (false, false, false, false) => (0.1, 0.2),
    };
    glock18_fire(
        game,
        actors,
        eng,
        ent,
        item,
        Fire {
            spread: base::scaled(k, acc),
            cycle,
            burst,
        },
    );
}

/// A shield owner raises or lowers the shield (ShieldSecondaryFire). Else the burst toggle: the
/// center text names the mode it switches to.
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
    if w.weapon_state & WPNSTATE_GLOCK18_BURST_MODE != 0 {
        client_print(eng, actors.ids, ent, HUD_PRINTCENTER, "#Switch_To_SemiAuto");
        w.weapon_state &= !WPNSTATE_GLOCK18_BURST_MODE;
    } else {
        client_print(
            eng,
            actors.ids,
            ent,
            HUD_PRINTCENTER,
            "#Switch_To_BurstFire",
        );
        w.weapon_state |= WPNSTATE_GLOCK18_BURST_MODE;
    }
    // UTIL_WeaponTimeBase() is 0 under CLIENT_WEAPONS, so the timers are written relative.
    w.next_secondary_attack = 0.3;
}

/// DefaultReload alone looks at the reserve, after the draw below. A shield owner plays
/// GLOCK18_SHIELD_RELOAD with no draw; else the draw of GLOCK18_RELOAD or GLOCK18_RELOAD2 is
/// RANDOM_LONG(0, 1), drawn before DefaultReload. A reload that starts sets the accuracy to 0.9.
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
    } else if eng.random_long(0, 1) != 0 {
        GLOCK18_RELOAD
    } else {
        GLOCK18_RELOAD2
    };
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        max_clip(game),
        anim,
        GLOCK18_RELOAD_TIME,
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
                PlayerAnim::Reload,
                &hit,
                actors.hooks,
            );
        }
        if let Some(w) = game.weapons.get_mut(item) {
            w.accuracy = 0.9;
        }
    }
}

/// Once the idle time has passed and the clip is not empty, one of three idles is picked with
/// RANDOM_FLOAT(0, 1). A shield owner waits 20 s instead, with no draw, and sends the raised
/// shield's idle when it is up. `base::weapon_idle` makes the GetAutoaimVector call.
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
                base::use_decrement(WeaponId::Glock18),
                actors.hooks,
            );
        }
        return;
    }
    // Only idle if the slide is not back.
    if w.clip == 0 {
        return;
    }
    let flrand = eng.random_float(0.0, 1.0);
    let (anim, idle) = if flrand <= f64::from(0.3_f32) {
        (GLOCK18_IDLE3, 3.0625)
    } else if flrand <= f64::from(0.6_f32) {
        (GLOCK18_IDLE1, 3.75)
    } else {
        (GLOCK18_IDLE2, 2.5)
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = idle;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        anim,
        base::use_decrement(WeaponId::Glock18),
        actors.hooks,
    );
}

/// The draw animation is picked at random, RANDOM_LONG(0, 1). The burst round count and the
/// scheduled round are cleared. m_bBurstFire is written and never read, so it is not ported. A
/// shield owner's burst mode is cleared and the shield models are drawn with no draw of
/// RANDOM_LONG.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(w) = game.weapons.get_mut(item) {
        w.glock18_shots_fired = 0;
        w.glock18_shoot = 0.0;
    }
    base::begin_deploy(game, item, GLOCK18_MAX_SPEED);
    base::set_accuracy(game, item, 0.9);
    player.shield_drawn = false;
    if player.has_shield() {
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state &= !WPNSTATE_GLOCK18_BURST_MODE;
        }
        return base::default_deploy(
            game,
            eng,
            ent,
            player,
            item,
            &base::Deployment {
                view: "models/shield/v_shield_glock18.mdl",
                world: "models/shield/p_shield_glock18.mdl",
                anim: SHIELD_DRAW,
                ext: "shieldgun",
                skiplocal: base::use_decrement(WeaponId::Glock18),
            },
            hooks,
        );
    }
    let anim = if eng.random_long(0, 1) != 0 {
        GLOCK18_DRAW
    } else {
        GLOCK18_DRAW2
    };
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_glock18.mdl",
            world: "models/p_glock18.mdl",
            anim,
            ext: "onehanded",
            skiplocal: base::use_decrement(WeaponId::Glock18),
        },
        hooks,
    )
}
