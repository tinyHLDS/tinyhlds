//! CKnife. Spawn and Deploy are ported, and so are the swing, the stab, the backstab and the
//! knife's idle, with the shield's branches.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, EventArgs, TraceResult};

use super::base;
use super::WeaponId;
use crate::actors::Actors;
use crate::combat::bullets::Bullet;
use crate::combat::trace_attack as attack;
use crate::combat::{blood, multidamage, texture};
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_WEAPON, DEAD_NO, DMG_BULLET, DMG_NEVERGIB, PITCH_NORM,
    VEC_DUCK_HULL_MAX, VEC_DUCK_HULL_MIN, VOL_NORM,
};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::multiplay::Rules;
use crate::pathtrack::{along, unrounded};
use crate::player::anim::{set_animation, Hit, PlayerAnim};
use crate::player::Player;
use crate::toggle::{length_2d_f64, length_f64};

/// FEV_NOTHOST: the event is not played back to the shooter.
#[allow(dead_code)] // Only weapon_animation reads it.
const FEV_NOTHOST: i32 = 1 << 0;
/// The knife_e animations.
const KNIFE_IDLE: i32 = 0;
const KNIFE_DRAW: i32 = 3;
const KNIFE_STABHIT: i32 = 4;
const KNIFE_STABMISS: i32 = 5;
const KNIFE_MIDATTACK1HIT: i32 = 6;
const KNIFE_MIDATTACK2HIT: i32 = 7;
/// The knife_shield_e animations.
const KNIFE_SHIELD_ATTACKHIT: i32 = 2;
const KNIFE_SHIELD_DRAW: i32 = 3;
const KNIFE_SHIELD_UP: i32 = 5;
const KNIFE_SHIELD_DOWN: i32 = 6;
/// The maximum speed of the knife (KNIFE_MAX_SPEED), and of the knife behind a raised shield
/// (KNIFE_MAX_SPEED_SHIELD).
const KNIFE_MAX_SPEED: f32 = 250.0;
const KNIFE_MAX_SPEED_SHIELD: f32 = 180.0;
/// The damage, reach and volumes.
const KNIFE_SWING_DAMAGE: f32 = 15.0;
const KNIFE_SWING_DAMAGE_FAST: f32 = 20.0;
const KNIFE_STAB_DAMAGE: f32 = 65.0;
const KNIFE_SWING_DISTANCE: f32 = 48.0;
const KNIFE_STAB_DISTANCE: f32 = 32.0;
const KNIFE_BACKSTAB_MULTIPLIER: f32 = 3.0;
const KNIFE_BODYHIT_VOLUME: f32 = 128.0;
const KNIFE_WALLHIT_VOLUME: f32 = 512.0;
/// head_hull: the hull of the swing's second trace.
const HEAD_HULL: i32 = 3;
/// UTIL_WeaponTimeBase under CLIENT_WEAPONS, which is 0.
const TIME_BASE: f32 = 0.0;
/// The body hit sounds, by the RANDOM_LONG(0, 3) switch.
const HIT_SOUNDS: [&str; 4] = [
    "weapons/knife_hit1.wav",
    "weapons/knife_hit2.wav",
    "weapons/knife_hit3.wav",
    "weapons/knife_hit4.wav",
];

/// The Precache, the model and the WEAPON_NOCLIP clip come from the base Spawn.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    base::spawn(game, eng, ent, WeaponId::Knife)
}

/// The deploy sound plays on the item channel. A shield owner draws the shield models with the
/// "shieldknife" extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    eng.emit_sound(
        ent,
        CHAN_ITEM,
        "weapons/knife_deploy1.wav",
        0.3,
        2.4,
        0,
        PITCH_NORM,
    );
    if let Some(w) = game.weapons.get_mut(item) {
        w.swing = 0;
    }
    base::begin_deploy(game, item, KNIFE_MAX_SPEED);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        base::Deployment {
            view: "models/shield/v_shield_knife.mdl",
            world: "models/shield/p_shield_knife.mdl",
            anim: KNIFE_SHIELD_DRAW,
            ext: "shieldknife",
            skiplocal: base::use_decrement(WeaponId::Knife),
        }
    } else {
        base::Deployment {
            view: "models/v_knife.mdl",
            world: "models/p_knife.mdl",
            anim: KNIFE_DRAW,
            ext: "knife",
            skiplocal: base::use_decrement(WeaponId::Knife),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

/// The player waits half a second before the next attack. It does not call the base Holster,
/// so the models stay (holster_active).
pub(crate) fn holster(player: &mut Player) {
    player.next_attack = TIME_BASE + 0.5;
}

/// The knife event plays the animation to the clients, FEV_NOTHOST, with the args of
/// PLAYBACK_EVENT_FULL (fparam1 0, fparam2 0, iparam1 the animation, iparam2 2, bparam1 3,
/// bparam2 4).
#[allow(dead_code)] // The original never calls it either.
pub(crate) fn weapon_animation(game: &GameState, eng: &mut dyn EngineApi, ent: u16, anim: i32) {
    let index = game.weapon_precache[WeaponId::Knife as usize].events[0];
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            origin: [0.0; 3],
            angles: [0.0; 3],
            fparam1: 0.0,
            fparam2: 0.0,
            iparam1: anim,
            iparam2: 2,
            bparam1: 3,
            bparam2: 4,
        },
    );
}

pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    swing(game, actors, eng, ent, item, true);
}

fn set_player_shield_anim(game: &GameState, actors: &mut Actors, ent: u16, item: u16) {
    if let Some(p) = actors.players.get_mut(&ent) {
        base::set_player_shield_anim(game, p, item, "shieldknife");
    }
}

fn reset_player_shield_anim(game: &GameState, actors: &mut Actors, ent: u16, item: u16) {
    if let Some(p) = actors.players.get_mut(&ent) {
        base::reset_player_shield_anim(game, p, item, "shieldknife");
    }
}

/// The knife's raise and lower: the lowered extension is "shieldknife", the speeds are the
/// knife's, and the next primary attack goes through GetNextAttackDelay(0.4) before the
/// secondary and the idle are set.
pub(crate) fn shield_secondary_fire(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !player.has_shield() {
        return false;
    }
    let toggle = base::ShieldToggle {
        up: KNIFE_SHIELD_UP,
        down: KNIFE_SHIELD_DOWN,
        lowered_ext: "shieldknife",
        lowered_speed: KNIFE_MAX_SPEED,
        raised_speed: KNIFE_MAX_SPEED_SHIELD,
    };
    base::toggle_shield(game, eng, rules, ent, player, item, &toggle, hooks);
    let primary = base::get_next_attack_delay(game, eng, item, 0.4);
    set_next_attacks(game, item, primary, TIME_BASE + 0.4);
    set_idle(game, item, TIME_BASE + 0.6);
    true
}

/// A shield owner raises or lowers the shield; else the stab runs.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        if shield_secondary_fire(game, eng, actors.rules, ent, p, item, actors.hooks) {
            return;
        }
    }
    stab(game, actors, eng, ent, item, true);
    if let Some(v) = eng.ent_mut(item) {
        v.nextthink = TIME_BASE + 0.35;
    }
}

/// A swing that is not the first of a click.
#[allow(dead_code)] // The original never calls it either.
pub(crate) fn swing_again(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    swing(game, actors, eng, ent, item, false);
}

/// Its body is DecalGunshot, which CS leaves empty, so nothing needs to call it.
#[allow(dead_code)]
pub(crate) fn smack() {}

/// The idle animation comes 20 seconds after the last one, and not while the shield is raised.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.time_weapon_idle > TIME_BASE {
        return;
    }
    if actors.players.get(&ent).is_some_and(|p| p.shield_drawn) {
        return;
    }
    w.time_weapon_idle = TIME_BASE + 20.0;
    base::send_weapon_anim(
        eng,
        ent,
        item,
        KNIFE_IDLE,
        base::use_decrement(WeaponId::Knife),
        actors.hooks,
    );
}

/// One thrust of the knife: the shooter's gun position `src`, the view's `forward`, the `end`
/// of the thrust (the hull's end when the hull hit), and the trace that ended it.
struct Thrust {
    ent: u16,
    src: [f32; 3],
    forward: [f32; 3],
    end: [f32; 3],
    tr: TraceResult,
}

/// The line, then the head hull, of CKnife::Swing and CKnife::Stab. The view is
/// UTIL_MakeVectors(v_angle), and the gun position is the origin plus the view offset.
fn thrust(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    distance: f32,
) -> Option<Thrust> {
    let v = eng.ent(ent)?;
    let [forward, _, _] = crate::make_vectors(v.v_angle);
    let src = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let src = questions::gun_position(hooks, eng, ent, src);
    let mut end = along(src, forward.map(f64::from), distance.into());
    let mut tr = eng.trace_line(src, end, 0, Some(ent));
    if tr.fraction >= 1.0 {
        tr = eng.trace_hull(src, end, 0, HEAD_HULL, Some(ent));
        if tr.fraction < 1.0 {
            // The world is a brush, and so is a hit with no entity: `!pHit` is true.
            if eng.ent(tr.hit).is_none() || questions::bsp_model(hooks, eng, tr.hit) {
                tr =
                    find_hull_intersection(eng, ent, src, tr, VEC_DUCK_HULL_MIN, VEC_DUCK_HULL_MAX);
            }
            end = tr.end_pos;
        }
    }
    Some(Thrust {
        ent,
        src,
        forward,
        end,
        tr,
    })
}

/// The box `mins`..`maxs` is traced from `src` to twice the reach of `tr`. A line through that
/// reach is the trace. Otherwise each corner of the box is traced, and the nearest hit is the
/// trace. `tr` stands when no corner hits.
fn find_hull_intersection(
    eng: &mut dyn EngineApi,
    ent: u16,
    src: [f32; 3],
    tr: TraceResult,
    mins: [f32; 3],
    maxs: [f32; 3],
) -> TraceResult {
    let hull_end = along(src, unrounded(tr.end_pos, src), 2.0);
    let line = eng.trace_line(src, hull_end, 0, Some(ent));
    if line.fraction < 1.0 {
        return line;
    }
    let minmax = [mins, maxs];
    let mut best = tr;
    let mut distance = 1e6_f32;
    for a in 0..2 {
        for b in 0..2 {
            for c in 0..2 {
                let end = [
                    hull_end[0] + minmax[a][0],
                    hull_end[1] + minmax[b][1],
                    hull_end[2] + minmax[c][2],
                ];
                let corner = eng.trace_line(src, end, 0, Some(ent));
                if corner.fraction < 1.0 {
                    let this = length_f64(unrounded(corner.end_pos, src));
                    if this < f64::from(distance) {
                        best = corner;
                        distance = this as f32;
                    }
                }
            }
        }
    }
    best
}

/// `first` is the swing of a click. The miss's animation, sound and timers run only then, and
/// the hit's run always. A shield owner plays KNIFE_SHIELD_ATTACKHIT with the longer timers, and
/// m_iSwing does not move.
fn swing(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    first: bool,
) {
    let Some(t) = thrust(actors.hooks, eng, ent, KNIFE_SWING_DISTANCE) else {
        return;
    };
    if t.tr.fraction >= 1.0 {
        if first {
            // The miss. m_iSwing picks the animation, unless the player has a shield.
            if has_shield(actors, ent) {
                base::send_weapon_anim(
                    eng,
                    ent,
                    item,
                    KNIFE_SHIELD_ATTACKHIT,
                    base::use_decrement(WeaponId::Knife),
                    actors.hooks,
                );
                let primary = base::get_next_attack_delay(game, eng, item, 1.0);
                set_next_attacks(game, item, primary, TIME_BASE + 1.2);
            } else {
                let anim = next_swing_anim(game, item);
                base::send_weapon_anim(
                    eng,
                    ent,
                    item,
                    anim,
                    base::use_decrement(WeaponId::Knife),
                    actors.hooks,
                );
                let primary = base::get_next_attack_delay(game, eng, item, 0.35);
                set_next_attacks(game, item, primary, TIME_BASE + 0.5);
            }
            set_idle(game, item, TIME_BASE + 2.0);
            // RANDOM_LONG(0, 1). A nonzero draw is slash1.
            let slash = if eng.random_long(0, 1) != 0 {
                "weapons/knife_slash1.wav"
            } else {
                "weapons/knife_slash2.wav"
            };
            eng.emit_sound(ent, CHAN_WEAPON, slash, VOL_NORM, ATTN_NORM, 0, 94);
            set_player_animation(game, eng, actors, ent);
        }
        return;
    }
    // The hit. The fast swing reads the primary attack after the 0.4 below is set, so a swing is 15
    // unless that value is below -0.4. A shield owner's blow is KNIFE_SHIELD_ATTACKHIT with the
    // longer timers.
    let primary = if has_shield(actors, ent) {
        base::send_weapon_anim(
            eng,
            ent,
            item,
            KNIFE_SHIELD_ATTACKHIT,
            base::use_decrement(WeaponId::Knife),
            actors.hooks,
        );
        let primary = base::get_next_attack_delay(game, eng, item, 1.0);
        set_next_attacks(game, item, primary, TIME_BASE + 1.2);
        primary
    } else {
        let anim = next_swing_anim(game, item);
        base::send_weapon_anim(
            eng,
            ent,
            item,
            anim,
            base::use_decrement(WeaponId::Knife),
            actors.hooks,
        );
        let primary = base::get_next_attack_delay(game, eng, item, 0.4);
        set_next_attacks(game, item, primary, TIME_BASE + 0.5);
        primary
    };
    set_idle(game, item, TIME_BASE + 2.0);
    let fast = primary + 0.4 < TIME_BASE;
    let damage = if fast {
        KNIFE_SWING_DAMAGE_FAST
    } else {
        KNIFE_SWING_DAMAGE
    };
    // SetPlayerShieldAnim before the attack animation.
    set_player_shield_anim(game, actors, ent, item);
    set_player_animation(game, eng, actors, ent);
    strike(game, actors, eng, &t, damage);
    blow_sounds(game, actors, eng, item, &t, false);
}

/// The thrust is shorter, and the blow is 65, tripled when the victim faces the same way as the
/// attacker (the backstab).
fn stab(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    first: bool,
) {
    let Some(t) = thrust(actors.hooks, eng, ent, KNIFE_STAB_DISTANCE) else {
        return;
    };
    if t.tr.fraction >= 1.0 {
        if first {
            base::send_weapon_anim(
                eng,
                ent,
                item,
                KNIFE_STABMISS,
                base::use_decrement(WeaponId::Knife),
                actors.hooks,
            );
            // The idle waits, so that the animation plays to its end.
            set_idle(game, item, TIME_BASE + 2.0);
            let primary = base::get_next_attack_delay(game, eng, item, 1.0);
            set_next_attacks(game, item, primary, TIME_BASE + 1.0);
            // RANDOM_LONG(0, 1). A nonzero draw is slash1.
            let slash = if eng.random_long(0, 1) != 0 {
                "weapons/knife_slash1.wav"
            } else {
                "weapons/knife_slash2.wav"
            };
            eng.emit_sound(ent, CHAN_WEAPON, slash, VOL_NORM, ATTN_NORM, 0, 94);
            set_player_animation(game, eng, actors, ent);
        }
        return;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        KNIFE_STABHIT,
        base::use_decrement(WeaponId::Knife),
        actors.hooks,
    );
    set_idle(game, item, TIME_BASE + 2.0);
    let primary = base::get_next_attack_delay(game, eng, item, 1.1);
    set_next_attacks(game, item, primary, TIME_BASE + 1.1);
    set_player_animation(game, eng, actors, ent);
    let mut damage = KNIFE_STAB_DAMAGE;
    let own = actors.players.contains_key(&t.tr.hit);
    if crate::questions::is_player(actors.hooks, eng, t.tr.hit, own) {
        let victim = eng.ent(t.tr.hit).map_or([0.0; 3], |v| v.angles);
        let [victim_forward, _, _] = crate::make_vectors(victim);
        if facing_alike(t.forward, victim_forward) {
            damage *= KNIFE_BACKSTAB_MULTIPLIER;
        }
    }
    // The blow goes along the attacker's view again, which also stays in gpGlobals.
    if let Some(v) = eng.ent(ent) {
        crate::make_vectors(v.v_angle);
    }
    strike(game, actors, eng, &t, damage);
    blow_sounds(game, actors, eng, item, &t, true);
}

/// The blow of a swing or a stab: TraceAttack on the entity the trace hit, then the damage is
/// applied. The blow is DMG_NEVERGIB | DMG_BULLET.
fn strike(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    t: &Thrust,
    damage: f32,
) {
    multidamage::clear(game, eng, actors.hooks);
    attack::trace_attack(
        game,
        actors,
        eng,
        t.tr.hit,
        &attack::Hit {
            attacker: t.ent,
            damage,
            dir: t.forward,
            tr: &t.tr,
            bits: DMG_NEVERGIB | DMG_BULLET,
        },
    );
    multidamage::apply(game, actors, eng, t.ent, t.ent);
}

/// `Classify != CLASS_NONE && != CLASS_MACHINE`: a player is CLASS_PLAYER and a hostage
/// CLASS_HUMAN_PASSIVE. A func_vehicle is CLASS_VEHICLE, which sounds like a wall, and every other
/// entity this port spawns is CLASS_NONE, so those two are the body hits.
pub(crate) fn is_body(
    game: &GameState,
    actors: &Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let own = if actors.players.contains_key(&ent) {
        questions::CLASS_PLAYER
    } else if game.kind(ent) == Some(Kind::Hostage) {
        questions::CLASS_HUMAN_PASSIVE
    } else {
        0
    };
    // CLASS_MACHINE is 1.
    !matches!(
        questions::classify(actors.hooks, eng, ent, own),
        0 | 1 | questions::CLASS_VEHICLE
    )
}

/// The sounds after the blow: the body's, then the wall's. A body hit that is not dead makes the
/// wall's volume 0.1 and queues the Smack think, and a wall plays its hitwall sound. `stab` picks
/// the stab's body sound, which is not random.
fn blow_sounds(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    item: u16,
    t: &Thrust,
    stab: bool,
) {
    let mut vol = 1.0_f32;
    let mut hit_world = true;
    if is_body(game, actors, eng, t.tr.hit) {
        if stab {
            eng.emit_sound(
                t.ent,
                CHAN_WEAPON,
                "weapons/knife_stab.wav",
                VOL_NORM,
                ATTN_NORM,
                0,
                PITCH_NORM,
            );
        } else {
            // RANDOM_LONG(0, 3), the body's hit sound.
            let pick = eng.random_long(0, 3).clamp(0, 3) as usize;
            eng.emit_sound(
                t.ent,
                CHAN_WEAPON,
                HIT_SOUNDS[pick],
                VOL_NORM,
                ATTN_NORM,
                0,
                PITCH_NORM,
            );
        }
        set_weapon_volume(actors, t.ent, KNIFE_BODYHIT_VOLUME as i32);
        let own = is_alive(eng, t.tr.hit);
        if !questions::is_alive(actors.hooks, eng, t.tr.hit, own) {
            return;
        }
        vol = 0.1;
        hit_world = false;
    }
    if hit_world {
        let far = along(t.src, unrounded(t.end, t.src), 2.0);
        texture::play_sound(game, eng, &t.tr, t.src, far, Bullet::PlayerCrowbar);
        // RANDOM_LONG(0, 1) > 1 can never hold, so the draw only keeps the random stream in step
        // with the original.
        let _ = eng.random_long(0, 1);
    }
    if !hit_world {
        // m_trHit is kept for the Smack think, whose body is empty in CS.
        if let Some(w) = game.weapons.get_mut(item) {
            w.think = base::Think::Smack;
        }
        if let Some(v) = eng.ent_mut(item) {
            v.nextthink = TIME_BASE + 0.2;
        }
        set_weapon_volume(actors, t.ent, (vol * KNIFE_WALLHIT_VOLUME) as i32);
        // ResetPlayerShieldAnim (stab).
        reset_player_shield_anim(game, actors, t.ent, item);
    } else {
        // RANDOM_LONG(0, 3) + 98 is the wall's pitch.
        let pitch = eng.random_long(0, 3) + 98;
        eng.emit_sound(
            t.ent,
            CHAN_ITEM,
            "weapons/knife_hitwall1.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            pitch,
        );
        let sparks = CvarRef::Handle(actors.rules.cvars.knife_wall_sparks);
        if eng.cvar_get_float(sparks) != 0.0 {
            blood::sparks(eng, t.tr.end_pos);
        }
    }
}

/// m_iSwing++ % 2: the animation of the swing, which alternates.
fn next_swing_anim(game: &mut GameState, item: u16) -> i32 {
    let Some(w) = game.weapons.get_mut(item) else {
        return KNIFE_MIDATTACK1HIT;
    };
    let n = w.swing;
    w.swing += 1;
    if n % 2 == 0 {
        KNIFE_MIDATTACK1HIT
    } else {
        KNIFE_MIDATTACK2HIT
    }
}

/// HasShield of the knife's owner.
fn has_shield(actors: &Actors, ent: u16) -> bool {
    actors.players.get(&ent).is_some_and(Player::has_shield)
}

/// Sets the knife's next primary and secondary attack times.
fn set_next_attacks(game: &mut GameState, item: u16, primary: f32, secondary: f32) {
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = primary;
        w.next_secondary_attack = secondary;
    }
}

/// Sets the knife's idle timer.
fn set_idle(game: &mut GameState, item: u16, time: f32) {
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = time;
    }
}

/// The owner's m_iWeaponVolume, the loudness the attack makes.
fn set_weapon_volume(actors: &mut Actors, ent: u16, volume: i32) {
    if let Some(p) = actors.players.get_mut(&ent) {
        p.weapon_volume = volume;
    }
}

/// CBasePlayer::SetAnimation(PLAYER_ATTACK1), through 14-15's set_animation.
fn set_player_animation(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    ent: u16,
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
            PlayerAnim::Attack1,
            &hit,
            actors.hooks,
        );
    }
}

/// IsAlive: DEAD_NO and health above 0.
fn is_alive(eng: &dyn EngineApi, victim: u16) -> bool {
    eng.ent(victim)
        .is_some_and(|v| v.deadflag == DEAD_NO && v.health > 0.0)
}

/// The backstab's test: the 2D unit view of the attacker and the 2D forward of the victim have a
/// dot product above 0.8, a float, with nothing rounded before the comparison. Vector2D::Normalize
/// leaves a zero vector, whose product is 0.
fn facing_alike(attacker: [f32; 3], victim: [f32; 3]) -> bool {
    let [ax, ay, _] = attacker.map(f64::from);
    let [vx, vy, _] = victim.map(f64::from);
    let len = length_2d_f64(attacker);
    len != 0.0 && ax * (1.0 / len) * vx + ay * (1.0 / len) * vy > f64::from(0.8_f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::double::{Double, TraceBlock};
    use crate::player::Team;

    /// The knife's item entity and the other player in the tests.
    const ITEM: u16 = 3;
    const VICTIM: u16 = 2;

    /// Player 1 holds a knife at ITEM, standing at the origin, eyes 28 up, facing +x (yaw 0).
    /// Player 2 is alive on the other team, at yaw `victim_yaw`.
    fn armed(victim_yaw: f32) -> (GameState, Double, Tables) {
        let mut game = GameState::default();
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        let v = eng.ent_mut(1).expect("the player");
        v.view_ofs = [0.0, 0.0, 28.0];
        eng.ent_mut(VICTIM).expect("the victim").angles = [0.0, victim_yaw, 0.0];
        crate::actors::living(&mut eng, VICTIM);
        let mut tables = Tables::with_players(&[1, VICTIM]);
        tables.players.get_mut(&1).expect("the player").team = Some(Team::CounterTerrorist);
        tables.players.get_mut(&VICTIM).expect("the victim").team = Some(Team::Terrorist);
        game.weapons.set(ITEM, base::Weapon::new(WeaponId::Knife));
        game.weapon_precache[WeaponId::Knife as usize].events = [21, 0];
        (game, eng, tables)
    }

    /// A trace block that ends the thrust at `end`, on entity `hit` at `fraction`.
    fn block(end: [f32; 3], hit: u16, fraction: f32) -> TraceBlock {
        TraceBlock {
            end: Some(end),
            hit,
            fraction,
            hitgroup: 2,
            normal: [0.0; 3],
            texture: None,
        }
    }

    /// One PrimaryAttack of player 1 with the knife.
    fn click_primary(game: &mut GameState, tables: &mut Tables, eng: &mut Double) {
        primary_attack(game, &mut tables.actors(), eng, 1, ITEM);
    }

    /// One SecondaryAttack of player 1 with the knife.
    fn click_secondary(game: &mut GameState, tables: &mut Tables, eng: &mut Double) {
        secondary_attack(game, &mut tables.actors(), eng, 1, ITEM);
    }

    /// The animation of player 1's weapon, the weaponanim SendWeaponAnim sets on the owner.
    /// The owner's SVC_WEAPONANIM is skipped under the engine's lw setting, so it is not read.
    fn weapon_anim(eng: &Double) -> i32 {
        eng.ent(1).expect("the player").weaponanim
    }

    /// Deploy resets m_iSwing before DefaultDeploy, so the next hit plays the first swing animation
    /// even if the weapon had swung before it was put away.
    #[test]
    fn deploying_the_knife_resets_the_next_swing_animation() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        game.weapons.get_mut(ITEM).expect("the knife").swing = 1;
        let player = tables.players.get_mut(&1).expect("the player");
        assert!(deploy(
            &mut game,
            &mut eng,
            1,
            player,
            ITEM,
            &Default::default()
        ));
        eng.trace_blocks.push(block([48.0, 0.0, 28.0], VICTIM, 0.6));

        click_primary(&mut game, &mut tables, &mut eng);

        assert_eq!(weapon_anim(&eng), KNIFE_MIDATTACK1HIT);
    }

    /// CKnife::Swing on a chest 30 units ahead: 15 comes off with no armor (the fast swing of:393
    /// is not reachable, see the swing), a body hit sound plays from RANDOM_LONG(0, 3), the swing
    /// counter moves on, and the first hit's animation is KNIFE_MIDATTACK1HIT (m_iSwing 0). The hit
    /// sets the next primary attack to 0.4.
    #[test]
    fn a_swing_at_the_chest_does_15_and_plays_a_body_hit() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        eng.trace_blocks.push(block([48.0, 0.0, 28.0], VICTIM, 0.6));
        click_primary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.ent(VICTIM).expect("the victim").health, 85.0);
        let hit = eng
            .sounds
            .iter()
            .find(|s| s.1 == CHAN_WEAPON)
            .expect("a body hit sound");
        assert!(HIT_SOUNDS.contains(&hit.2.as_str()));
        let w = game.weapons.get(ITEM).expect("the knife");
        assert_eq!(w.swing, 1);
        assert_eq!(w.next_primary_attack, 0.4);
        assert_eq!(weapon_anim(&eng), KNIFE_MIDATTACK1HIT);
    }

    /// A swing at a hostage (CLASS_HUMAN_PASSIVE, not CLASS_NONE) takes the body branch: a body hit
    /// sound plays and no hitwall sound does.
    #[test]
    fn a_swing_at_a_hostage_plays_the_body_hit_sound() {
        const HOSTAGE: u16 = 4;
        let (mut game, mut eng, mut tables) = armed(0.0);
        game.set_kind(HOSTAGE, Kind::Hostage);
        eng.ent_mut(HOSTAGE).expect("the hostage").health = 100.0;
        eng.trace_blocks
            .push(block([48.0, 0.0, 28.0], HOSTAGE, 0.6));
        click_primary(&mut game, &mut tables, &mut eng);
        let sounds: Vec<_> = eng.sounds.iter().filter(|s| s.1 == CHAN_WEAPON).collect();
        assert_eq!(sounds.len(), 1);
        assert!(HIT_SOUNDS.contains(&sounds[0].2.as_str()));
        assert!(eng
            .sounds
            .iter()
            .all(|s| s.2 != "weapons/knife_hitwall1.wav"));
    }

    /// CKnife::Stab from behind: the victim faces the attacker's way, so the 65 is tripled to 195
    /// and the health goes 100 - 195. The stab's animation is KNIFE_STABHIT and its next primary
    /// attack 1.1.
    #[test]
    fn a_stab_in_the_back_does_65_tripled() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        eng.trace_blocks.push(block([32.0, 0.0, 28.0], VICTIM, 0.5));
        click_secondary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.ent(VICTIM).expect("the victim").health, 100.0 - 195.0);
        assert_eq!(weapon_anim(&eng), KNIFE_STABHIT);
        assert_eq!(
            game.weapons
                .get(ITEM)
                .expect("the knife")
                .next_primary_attack,
            1.1
        );
    }

    /// The same stab from the front is the plain 65 (the dot product of is -1).
    #[test]
    fn a_stab_from_the_front_does_65() {
        let (mut game, mut eng, mut tables) = armed(180.0);
        eng.trace_blocks.push(block([32.0, 0.0, 28.0], VICTIM, 0.5));
        click_secondary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.ent(VICTIM).expect("the victim").health, 35.0);
        // The victim's vectors of the backstab test do not stay in gpGlobals.
        let view = eng.ent(1).expect("the player").v_angle;
        assert_eq!(
            crate::global_vectors(),
            gs_bsp::mathlib::angle_vectors(view)
        );
    }

    /// The dot product is compared with 0.8 before it is rounded: each of these two is on the other
    /// side of it in floats.
    #[test]
    fn the_backstab_cone_is_compared_unrounded() {
        assert!(!facing_alike(
            [0.88, 0.09, 0.0],
            [0.734_803_44, 0.678_280_1, 0.0]
        ));
        assert!(facing_alike(
            [0.77, 0.69, 0.0],
            [0.195_372_08, 0.980_729_2, 0.0]
        ));
    }

    /// A swing at a wall 40 units out (the trace reaches 48): the wall's hitwall sound plays on the
    /// item channel at pitch 98 to 101 (RANDOM_LONG(0, 3) + 98). The texture sound is silent in CS
    /// (PLAY_TEXTURE_SOUNDS), and a wall sets no Smack think.
    #[test]
    fn a_swing_at_a_wall_plays_the_hitwall_sound_and_no_think() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        eng.trace_blocks
            .push(block([48.0, 0.0, 28.0], 0, 40.0 / 48.0));
        click_primary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.sounds.len(), 1);
        let s = &eng.sounds[0];
        assert_eq!(s.1, CHAN_ITEM);
        assert_eq!(s.2, "weapons/knife_hitwall1.wav");
        assert!((98..=101).contains(&s.6));
        let w = game.weapons.get(ITEM).expect("the knife");
        assert_eq!(w.next_primary_attack, 0.4);
        assert_eq!(w.think, base::Think::None);
        assert_eq!(eng.ent(ITEM).expect("the knife").nextthink, 0.0);
    }

    /// A stab that hits holds the idle back for two seconds, as a swing does.
    #[test]
    fn a_stab_that_hits_holds_back_the_idle() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        eng.trace_blocks.push(block([32.0, 0.0, 28.0], VICTIM, 0.6));
        click_secondary(&mut game, &mut tables, &mut eng);
        let w = game.weapons.get(ITEM).expect("the knife");
        assert_eq!(w.time_weapon_idle, 2.0);
    }

    /// A func_vehicle is no body: it rings like a wall.
    #[test]
    fn a_vehicle_sounds_like_a_wall() {
        const CAR: u16 = 4;
        for stab in [false, true] {
            let (mut game, mut eng, mut tables) = armed(0.0);
            game.set_kind(CAR, Kind::FuncVehicle);
            let reach = if stab { 32.0 } else { 48.0 };
            eng.trace_blocks.push(block([reach, 0.0, 28.0], CAR, 0.6));
            if stab {
                click_secondary(&mut game, &mut tables, &mut eng);
            } else {
                click_primary(&mut game, &mut tables, &mut eng);
            }
            let heard: Vec<_> = eng.sounds.iter().map(|s| s.2.as_str()).collect();
            assert_eq!(heard, ["weapons/knife_hitwall1.wav"], "stab {stab}");
        }
    }

    /// mp_knife_wall_sparks adds a spark where the blade meets the wall, for the swing and the
    /// stab. It is off by default.
    #[test]
    fn a_wall_sparks_when_the_cvar_says_so() {
        for (value, stab) in [("0", false), ("1", false), ("1", true)] {
            let (mut game, mut eng, mut tables) = armed(0.0);
            let cvars = crate::multiplay::Cvars::register(&mut eng);
            tables.rules = crate::multiplay::Rules::new(&mut eng, cvars);
            eng.cvar_set_string(CvarRef::Name("mp_knife_wall_sparks"), value);
            let reach = if stab { 32.0 } else { 48.0 };
            eng.trace_blocks.push(block([reach, 0.0, 28.0], 0, 0.5));
            if stab {
                click_secondary(&mut game, &mut tables, &mut eng);
            } else {
                click_primary(&mut game, &mut tables, &mut eng);
            }
            // TE_SPARKS is 9.
            let sparks = eng.sent.iter().filter(|m| m.2.first() == Some(&9)).count();
            assert_eq!(sparks, usize::from(value == "1"), "{value}, stab {stab}");
        }
    }

    /// A swing at nothing: the miss's animation alternates with the swing counter,
    /// KNIFE_MIDATTACK1HIT then KNIFE_MIDATTACK2HIT. Each plays a slash on the weapon channel at
    /// pitch 94. The miss sets the next primary attack 0.35, the next secondary 0.5 and the idle 2.
    #[test]
    fn a_swing_at_nothing_is_a_miss_that_alternates_the_animation() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        click_primary(&mut game, &mut tables, &mut eng);
        assert_eq!(weapon_anim(&eng), KNIFE_MIDATTACK1HIT);
        click_primary(&mut game, &mut tables, &mut eng);
        assert_eq!(weapon_anim(&eng), KNIFE_MIDATTACK2HIT);
        assert_eq!(eng.sounds.len(), 2);
        for s in &eng.sounds {
            assert_eq!(s.1, CHAN_WEAPON);
            assert!(s.2.starts_with("weapons/knife_slash"));
            assert_eq!(s.6, 94);
        }
        let w = game.weapons.get(ITEM).expect("the knife");
        assert_eq!(w.swing, 2);
        assert_eq!(w.next_primary_attack, 0.35);
        assert_eq!(w.next_secondary_attack, 0.5);
        assert_eq!(w.time_weapon_idle, 2.0);
    }

    /// The target 50 units out misses the line, and the box's corners find it
    /// (FindHullIntersection). The line to twice the reach is clear. The corner at (80, 16, 10) is
    /// the one that hits, so it is the trace. Double's trace_hull cannot hit, so this calls the
    /// fallback directly.
    #[test]
    fn a_target_the_line_misses_is_found_by_the_hull_corners() {
        let mut eng = Double::new(16);
        eng.trace_blocks
            .push(block([80.0, 16.0, 10.0], VICTIM, 0.4));
        let miss = TraceResult {
            fraction: 1.0,
            end_pos: [48.0, 0.0, 28.0],
            ..TraceResult::default()
        };
        let found = find_hull_intersection(
            &mut eng,
            1,
            [0.0, 0.0, 28.0],
            miss,
            VEC_DUCK_HULL_MIN,
            VEC_DUCK_HULL_MAX,
        );
        assert_eq!(found.hit, VICTIM);
        assert_eq!(found.end_pos, [80.0, 16.0, 10.0]);
    }

    /// CKnife::WeaponAnimation: the event is FEV_NOTHOST, with the animation as iparam1 and the
    /// args 2, 3, 4.
    #[test]
    fn the_weapon_animation_event_carries_the_animation() {
        let (game, mut eng, _) = armed(0.0);
        weapon_animation(&game, &mut eng, 1, KNIFE_STABHIT);
        let e = eng.events.last().expect("an event");
        assert_eq!((e.0, e.1, e.2), (FEV_NOTHOST, Some(1), 21));
        assert_eq!(
            (e.4.iparam1, e.4.iparam2, e.4.bparam1, e.4.bparam2),
            (KNIFE_STABHIT, 2, 3, 4)
        );
    }

    /// A shield owner's attack2 is the shield's raise, not the stab, and a second one lowers it to
    /// the knife's "shieldknife".
    #[test]
    fn a_shield_owners_attack2_raises_the_shield_instead_of_stabbing() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        tables.players.get_mut(&1).expect("the player").owns_shield = true;
        tables.rules.freeze_period = false;
        eng.trace_blocks.push(block([32.0, 0.0, 28.0], VICTIM, 0.5));
        click_secondary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.ent(VICTIM).expect("the victim").health, 100.0);
        assert_eq!(weapon_anim(&eng), KNIFE_SHIELD_UP);
        let w = *game.weapons.get(ITEM).expect("the knife");
        assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN != 0);
        assert_eq!(w.max_speed, KNIFE_MAX_SPEED_SHIELD);
        assert_eq!(
            (
                w.next_primary_attack,
                w.next_secondary_attack,
                w.time_weapon_idle
            ),
            (0.4, 0.4, 0.6)
        );
        let p = &tables.players[&1];
        assert!(p.shield_drawn);
        assert_eq!(p.anim.anim_ext, "shielded");
        assert_eq!(eng.ent(1).expect("the player").maxspeed, 180.0);

        click_secondary(&mut game, &mut tables, &mut eng);
        assert_eq!(weapon_anim(&eng), KNIFE_SHIELD_DOWN);
        assert!(!tables.players[&1].shield_drawn);
        assert_eq!(tables.players[&1].anim.anim_ext, "shieldknife");
        assert_eq!(
            game.weapons.get(ITEM).expect("the knife").max_speed,
            KNIFE_MAX_SPEED
        );
    }

    /// A shield owner's swing plays KNIFE_SHIELD_ATTACKHIT with the 1.0 and 1.2 second timers, and
    /// m_iSwing does not move.
    #[test]
    fn a_shield_owners_swing_plays_the_shield_hit() {
        let (mut game, mut eng, mut tables) = armed(0.0);
        tables.players.get_mut(&1).expect("the player").owns_shield = true;
        eng.trace_blocks.push(block([48.0, 0.0, 28.0], VICTIM, 0.6));
        click_primary(&mut game, &mut tables, &mut eng);
        assert_eq!(eng.ent(VICTIM).expect("the victim").health, 85.0);
        assert_eq!(weapon_anim(&eng), KNIFE_SHIELD_ATTACKHIT);
        let w = game.weapons.get(ITEM).expect("the knife");
        assert_eq!(w.swing, 0);
        assert_eq!((w.next_primary_attack, w.next_secondary_attack), (1.0, 1.2));
        // SetPlayerShieldAnim with the shield down.
        assert_eq!(tables.players[&1].anim.anim_ext, "shieldknife");
    }
}
