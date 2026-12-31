//! The small classes, with spark_shower and the classes that spawn as a bare CBaseEntity (gib, and
//! bodyque): env_bubbles, env_bombglow, test_effect, env_blood, env_shake, env_fade, env_message,
//! env_funnel, env_beverage, item_sodacan and info_intermission. The beams are in beam.rs and
//! laser.rs, and the sprites in sprite.rs.
//!
//! The screen helpers UTIL_ScreenShake, UTIL_ScreenFadeAll and UTIL_ShowMessageAll are here too.
//! Their player loop is UTIL_PlayerByIndex over 1..=maxClients: a slot with a player's private data
//! that is not dormant (UTIL_IsValidPlayer). Tinyhlds takes a slot whose edict is a client
//! (FL_CLIENT). ClientPutInServer sets FL_CLIENT as it makes the player (Player::put_in_server),
//! and ClientDisconnect leaves only FL_DORMANT in the flags, so the two agree.

use crate::questions;
use gs_hooks::surface::{EngineApi, EntField, EntVars, MsgDest};

use crate::actors::Actors;
use crate::beam::random_dir;
use crate::beam::{beam_create, points_init};
use crate::combat::blood::{
    blood_decal_trace, blood_drips, blood_stream, random_blood_vector, sparks, BLOOD_COLOR_RED,
};
use crate::combat::flash::screen_fade_body;
use crate::consts::{
    ATTN_IDLE, ATTN_NONE, ATTN_NORM, ATTN_STATIC, CHAN_BODY, CHAN_VOICE, CHAN_WEAPON, DMG_GENERIC,
    EF_NODRAW, FL_CLIENT, FL_ONGROUND, FL_SPECTATOR, IGNORE_MONSTERS, MOVETYPE_BOUNCE,
    MOVETYPE_NONE, MOVETYPE_TOSS, PITCH_NORM, RENDER_TRANS_TEXTURE, SOLID_NOT, SOLID_TRIGGER,
    SVC_TEMPENTITY, VOL_NORM,
};
use crate::decal::coord;
use crate::entity::GameState;
use crate::entvars::{alloc_string, atof, atof_f64, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, util_remove};
use crate::kind::{should_toggle, Kind, UseType};
use crate::maprules::{c_int, fixed_unsigned16};
use crate::pathtrack::{along, direction, unit, unrounded};
use crate::player::time_damage::take_health;
use crate::player::FL_FAKECLIENT;
use crate::restrict;
use crate::toggle::{length_f64, set_movedir};
use gs_bsp::mathlib::vector_angles;

/// TE_LARGEFUNNEL and TE_FIZZ.
const TE_LARGEFUNNEL: u8 = 100;
const TE_FIZZ: u8 = 105;
/// kRenderGlow.
const RENDER_GLOW: i32 = 3;
/// BLOOD_COLOR_YELLOW.
const BLOOD_COLOR_YELLOW: i32 = 195;
/// FFADE_OUT and FFADE_MODULATE.
const FFADE_OUT: u16 = 0x0001;
const FFADE_MODULATE: u16 = 0x0002;

/// The spawnflags of the classes here.
const SF_BUBBLES_STARTOFF: i32 = 1 << 0;
const SF_SPRITE_ONCE: i32 = 1 << 1;
const SF_BLOOD_RANDOM: i32 = 1 << 0;
const SF_BLOOD_STREAM: i32 = 1 << 1;
const SF_BLOOD_PLAYER: i32 = 1 << 2;
const SF_BLOOD_DECAL: i32 = 1 << 3;
const SF_SHAKE_EVERYONE: i32 = 1 << 0;
const SF_FADE_IN: i32 = 1 << 0;
const SF_FADE_MODULATE: i32 = 1 << 1;
const SF_FADE_ONLYONE: i32 = 1 << 2;
const SF_MESSAGE_ONCE: i32 = 1 << 0;
const SF_MESSAGE_ALL: i32 = 1 << 1;
const SF_FUNNEL_REVERSE: i32 = 1 << 0;

const BUBBLE_MODEL: &str = "sprites/bubble.spr";
const BOMB_GLOW_MODEL: &str = "sprites/flare1.spr";
const BOMB_GLOW_BEEP: &str = "weapons/c4_beep1.wav";
const TEST_EFFECT_MODEL: &str = "sprites/lgtning.spr";
const FUNNEL_MODEL: &str = "sprites/flare6.spr";
const CAN_MODEL: &str = "models/can.mdl";
const CAN_SOUND: &str = "weapons/g_bounce3.wav";
const SHOWER_MODEL: &str = "models/grenade.mdl";

/// The fields of the classes here that are not in their entvars, by class.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fx {
    /// CBubbling: m_density, m_frequency, m_bubbleModel and m_state.
    Bubbles {
        density: i32,
        frequency: i32,
        model: u16,
        on: bool,
    },
    /// CBombGlow: m_lastTime, m_tmBeepPeriod and m_bSetModel.
    BombGlow {
        last_time: f32,
        period: f32,
        set_model: bool,
    },
    /// CTestEffect: whether its think is TestThink, m_flStartTime, and m_pBeam with
    /// m_flBeamTime, the beams it made and when.
    TestEffect {
        thinking: bool,
        start: f32,
        beams: Vec<(u16, f32)>,
    },
    /// CEnvFunnel: m_iSprite, and whether its think is SUB_Remove.
    Funnel { sprite: u16, removing: bool },
    /// CItemSoda: its think and whether its touch is CanTouch.
    Soda { think: SodaThink, touch: bool },
}

/// The think of an item_sodacan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SodaThink {
    None,
    Can,
    Remove,
}

/// The class's KeyValue, `f`, over the keys in map order. An entvars key was applied to pev
/// before spawn (entvars::apply); it is applied again in its place, so that when a class key
/// writes the same field (`current` and `speed`, `LaserTarget` and `message`) the last key in
/// the map wins, as it does when DispatchKeyValue sees them one by one.
pub(crate) fn each_key(
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
    mut f: impl FnMut(&mut EntVars, &str, &str),
) {
    for (key, value) in keys {
        if crate::entvars::apply(eng, ent, key, value) {
            continue;
        }
        if let Some(v) = eng.ent_mut(ent) {
            f(v, key, value);
        }
    }
}

fn set_nextthink(eng: &mut dyn EngineApi, ent: u16, when: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = when;
    }
}

/// CBaseEntity::IsPlayer of a CBasePlayer: a client that is not FL_SPECTATOR.
pub(crate) fn is_player(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.flags & FL_CLIENT != 0 && v.flags & FL_SPECTATOR == 0)
}

/// CBaseEntity::IsNetClient: a client that is not a bot.
pub(crate) fn is_net_client(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.flags & (FL_CLIENT | FL_FAKECLIENT) == FL_CLIENT)
}

fn is_client(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent).is_some_and(|v| v.flags & FL_CLIENT != 0)
}

/// [`is_player`] as a listener answers it.
fn asked_player(hooks: &gs_hooks::CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = is_player(eng, ent);
    questions::is_player(hooks, eng, ent, own)
}

/// The client slots UTIL_PlayerByIndex finds, in index order.
fn clients(eng: &dyn EngineApi) -> Vec<u16> {
    (1..=eng.max_clients())
        .filter(|&i| is_client(eng, i))
        .collect()
}

/// The [`clients`] that are not bots, which is who UTIL_ScreenFadeWrite and UTIL_ShowMessage write
/// to.
fn net_clients(hooks: &gs_hooks::CombatHooks, eng: &mut dyn EngineApi) -> Vec<u16> {
    (1..=eng.max_clients())
        .filter(|&i| questions::is_net_client(hooks, eng, i))
        .collect()
}

/// Every player on the ground within `radius` of `center` (any distance with no radius) gets the
/// ScreenShake message: the amplitude and the duration as FixedUnsigned16 in 4096ths and the
/// frequency in 256ths.
pub(crate) fn screen_shake(
    state: &GameState,
    eng: &mut dyn EngineApi,
    center: [f32; 3],
    amplitude: f32,
    frequency: f32,
    duration: f32,
    radius: f32,
) {
    let duration = fixed_unsigned16(duration, 4096.0);
    let frequency = fixed_unsigned16(frequency, 256.0);
    for i in clients(eng) {
        let Some(v) = eng.ent(i) else {
            continue;
        };
        if v.flags & FL_ONGROUND == 0 {
            continue;
        }
        let local = if radius > 0.0 {
            if length_f64(unrounded(center, v.origin)) < f64::from(radius) {
                amplitude
            } else {
                0.0
            }
        } else {
            amplitude
        };
        if local != 0.0 {
            let mut body = Vec::with_capacity(6);
            body.extend(fixed_unsigned16(local, 4096.0).to_le_bytes());
            body.extend(duration.to_le_bytes());
            body.extend(frequency.to_le_bytes());
            eng.message(MsgDest::One(i), state.screen_shake, &body);
        }
    }
}

/// The ScreenFade of UTIL_ScreenFadeBuild to every client but the bots.
pub(crate) fn screen_fade_all(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    body: [u8; 10],
) {
    for i in net_clients(hooks, eng) {
        eng.message(MsgDest::One(i), state.screen_fade, &body);
    }
}

/// The HudTextPro of UTIL_ShowMessage (trigger::show_message) to every client but the bots.
pub(crate) fn show_message_all(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    text: &str,
) {
    for i in net_clients(hooks, eng) {
        crate::trigger::show_message(state, eng, i, text);
    }
}

/// The current is kept in the color, as the
/// client reads it: its size split in two bytes, and 1 in blue when it runs backwards. The int
/// speed is the float speed cut to an int.
pub(crate) fn env_bubbles_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let (mut density, mut frequency) = (0, 0);
    each_key(eng, ent, keys, |v, key, value| match key {
        "density" => density = atoi(value),
        "frequency" => frequency = atoi(value),
        "current" => v.speed = atoi(value) as f32,
        _ => {}
    });
    let model = eng.precache_model(BUBBLE_MODEL) as u16;
    let name = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    eng.set_model(ent, &name);
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.renderamt = 0.0;
    v.rendermode = RENDER_TRANS_TEXTURE;
    let speed = if v.speed > 0.0 { v.speed } else { -v.speed } as i32;
    v.rendercolor = [
        (speed >> 8) as f32,
        (speed & 255) as f32,
        if v.speed < 0.0 { 1.0 } else { 0.0 },
    ];
    let on = v.spawnflags & SF_BUBBLES_STARTOFF == 0;
    if on {
        v.nextthink = now + 2.0;
    }
    state.set_kind(ent, Kind::EnvBubbles);
    state.fx.insert(
        ent,
        Fx::Bubbles {
            density,
            frequency,
            model,
            on,
        },
    );
    true
}

/// The state toggles, and the fizz starts in a tenth of a second or stops.
pub(crate) fn env_bubbles_use(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(Fx::Bubbles { on, .. }) = state.fx.get_mut(&ent) else {
        return;
    };
    if should_toggle(use_type, *on) {
        *on = !*on;
    }
    let when = if *on { eng.time() + 0.1 } else { 0.0 };
    set_nextthink(eng, ent, when);
}

/// A TE_FIZZ of the entity to the PAS of its brush's center (VecBModelOrigin), then the next in
/// half a second at a frequency over 19, else in 2.5 less a tenth of the frequency.
pub(crate) fn env_bubbles_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(&Fx::Bubbles {
        density,
        frequency,
        model,
        on: true,
    }) = state.fx.get(&ent)
    else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let center = [
        v.absmin[0] + v.size[0] * 0.5,
        v.absmin[1] + v.size[1] * 0.5,
        v.absmin[2] + v.size[2] * 0.5,
    ];
    let mut body = vec![TE_FIZZ];
    body.extend(ent.to_le_bytes());
    body.extend(model.to_le_bytes());
    body.push(density as u8);
    eng.message(MsgDest::Pas(center), SVC_TEMPENTITY, &body);
    let now = eng.time();
    let when = if frequency > 19 {
        now + 0.5
    } else {
        // One sum on the x87 stack.
        (f64::from(now) + 2.5 - f64::from(0.1_f32) * f64::from(frequency)) as f32
    };
    set_nextthink(eng, ent, when);
}

/// A red glow that beeps every 2 seconds, then 5% sooner each beep down to a tenth of a second.
/// Its model is set at its first think.
pub(crate) fn env_bombglow_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    eng.precache_model(BOMB_GLOW_MODEL);
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.effects = 0;
    v.frame = 0.0;
    v.nextthink = now + 0.05;
    v.rendermode = RENDER_GLOW;
    v.rendercolor = [255.0, 15.0, 15.0];
    v.renderamt = 100.0;
    v.renderfx = 0;
    state.set_kind(ent, Kind::EnvBombGlow);
    state.fx.insert(
        ent,
        Fx::BombGlow {
            last_time: now,
            period: 2.0,
            set_model: false,
        },
    );
    true
}

/// The glow is hidden but for the frame of a beep.
pub(crate) fn env_bombglow_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(Fx::BombGlow {
        last_time,
        period,
        set_model,
    }) = state.fx.get_mut(&ent)
    else {
        return;
    };
    if !*set_model {
        *set_model = true;
        eng.precache_model(BOMB_GLOW_MODEL);
        eng.set_model(ent, BOMB_GLOW_MODEL);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    let now = eng.time();
    if f64::from(now) > f64::from(*last_time) + f64::from(*period) {
        *period = (*period * 0.95).max(0.1);
        *last_time = now;
        if let Some(v) = eng.ent_mut(ent) {
            v.effects = 0;
        }
        eng.emit_sound(
            ent,
            CHAN_VOICE,
            BOMB_GLOW_BEEP,
            VOL_NORM,
            1.0,
            0,
            PITCH_NORM,
        );
    }
    set_nextthink(eng, ent, now + 0.05);
}

/// This is the use of env_bombglow: CBombGlow takes CSprite's Use. Its m_maxFrame is 0, so TurnOn
/// sets a think only for SF_SPRITE_ONCE, and the think that runs is CBombGlow::Think.
pub(crate) fn env_bombglow_use(eng: &mut dyn EngineApi, ent: u16, use_type: UseType) {
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let on = v.effects != EF_NODRAW;
    if !should_toggle(use_type, on) {
        return;
    }
    if on {
        v.effects = EF_NODRAW;
        v.nextthink = 0.0;
    } else {
        v.effects = 0;
        if v.spawnflags & SF_SPRITE_ONCE != 0 {
            v.nextthink = now;
        }
        v.frame = 0.0;
    }
}

pub(crate) fn test_effect_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    eng.precache_model(TEST_EFFECT_MODEL);
    state.set_kind(ent, Kind::TestEffect);
    state.fx.insert(
        ent,
        Fx::TestEffect {
            thinking: false,
            start: 0.0,
            beams: Vec::new(),
        },
    );
    true
}

pub(crate) fn test_effect_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let Some(Fx::TestEffect {
        thinking, start, ..
    }) = state.fx.get_mut(&ent)
    else {
        return;
    };
    *thinking = true;
    *start = now;
    set_nextthink(eng, ent, now + 0.1);
}

/// Each tenth of a second, up to 24 beams of 128 units from the entity in random directions
/// (z, then y, then x drawn), brightening over 3 seconds; then they are all removed.
pub(crate) fn test_effect_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(Fx::TestEffect {
        thinking: true,
        start,
        beams,
    }) = state.fx.get(&ent).cloned()
    else {
        return;
    };
    let mut beams = beams;
    let now = eng.time();
    let age = f64::from(now) - f64::from(start);
    if beams.len() < 24 {
        if let Some(beam) = beam_create(state, eng, TEST_EFFECT_MODEL, 100) {
            let src = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
            let end = along(src, direction(random_dir(eng)), 128.0);
            let tr = eng.trace_line(src, end, IGNORE_MONSTERS, Some(ent));
            points_init(eng, beam, src, tr.end_pos);
            if let Some(v) = eng.ent_mut(beam) {
                v.rendercolor = [255.0, 180.0, 100.0];
                v.scale = 100.0;
                v.animtime = 12.0;
            }
            beams.push((beam, now));
        }
    }
    let mut thinking = true;
    let mut start = start;
    if age < 3.0 {
        for &(beam, time) in &beams {
            let time = f64::from(time);
            let t = (f64::from(now) - time) / (3.0 + f64::from(start) - time);
            if let Some(v) = eng.ent_mut(beam) {
                v.renderamt = (255.0 * t) as i32 as f32;
            }
        }
        set_nextthink(eng, ent, now + 0.1);
    } else {
        for &(beam, _) in &beams {
            util_remove(state, eng, beam);
        }
        beams.clear();
        start = now;
        thinking = false;
    }
    state.fx.insert(
        ent,
        Fx::TestEffect {
            thinking,
            start,
            beams,
        },
    );
}

/// The key `color` 1 is yellow and any other red, in
/// pev->impulse (no key leaves it 0), and `amount` is pev->dmg.
pub(crate) fn env_blood_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    each_key(eng, ent, keys, |v, key, value| match key {
        "color" => {
            v.impulse = if atoi(value) == 1 {
                BLOOD_COLOR_YELLOW
            } else {
                BLOOD_COLOR_RED
            };
        }
        "amount" => v.dmg = atof(value),
        _ => {}
    });
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
        v.effects = 0;
        v.frame = 0.0;
    }
    set_movedir(eng, ent);
    state.set_kind(ent, Kind::EnvBlood);
    true
}

fn blood_direction(eng: &mut dyn EngineApi, ent: u16) -> [f32; 3] {
    let Some(v) = eng.ent(ent) else {
        return [0.0; 3];
    };
    if v.spawnflags & SF_BLOOD_RANDOM != 0 {
        return random_blood_vector(eng);
    }
    v.movedir
}

/// With SF_BLOOD_PLAYER, the eyes of the activator when it is a player, else of edict 1, moved
/// by up to 10 on each axis. `Vector(RANDOM_FLOAT, RANDOM_FLOAT, RANDOM_FLOAT)` is drawn z first,
/// as the i386 build evaluates the arguments right to left. INDEXENT(1) is never null, so the
/// three are always drawn; an edict the engine does not show falls back to the entity's origin.
fn blood_position(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) -> [f32; 3] {
    let Some(v) = eng.ent(ent) else {
        return [0.0; 3];
    };
    let origin = v.origin;
    if v.spawnflags & SF_BLOOD_PLAYER == 0 {
        return origin;
    }
    let player = match activator {
        Some(a) if asked_player(hooks, eng, a) => a,
        _ => 1,
    };
    // The first two draws are stored over the next call. Each sum is rounded once.
    let z = eng.random_float(-10.0, 10.0) as f32;
    let y = eng.random_float(-10.0, 10.0) as f32;
    let x = eng.random_float(-10.0, 10.0);
    let noise = [x, f64::from(y), f64::from(z)];
    eng.ent(player).map_or(origin, |p| {
        [0, 1, 2].map(|i| (f64::from(p.origin[i]) + f64::from(p.view_ofs[i]) + noise[i]) as f32)
    })
}

/// A stream (red blood is sent as color 70, so it reads violence_ablood) or drips, then with
/// SF_BLOOD_DECAL a decal at the end of a trace twice the amount long. The direction is drawn
/// before the position, and the decal draws both again.
pub(crate) fn env_blood_use(
    state: &mut GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (spawnflags, color, amount) = (v.spawnflags, v.impulse, v.dmg);
    let direction = blood_direction(eng, ent);
    let position = blood_position(actors.hooks, eng, ent, activator);
    if spawnflags & SF_BLOOD_STREAM != 0 {
        let stream_color = if color == BLOOD_COLOR_RED { 70 } else { color };
        blood_stream(eng, position, direction, stream_color, amount as i32);
    } else {
        blood_drips(
            state,
            eng,
            actors.rules.is_multiplayer(),
            position,
            color,
            amount as i32,
        );
    }
    if spawnflags & SF_BLOOD_DECAL != 0 {
        let forward = blood_direction(eng, ent);
        let start = blood_position(actors.hooks, eng, ent, activator);
        let end = along(start, forward.map(f64::from), f64::from(amount) * 2.0);
        let tr = eng.trace_line(start, end, IGNORE_MONSTERS, None);
        if tr.fraction != 1.0 {
            blood_decal_trace(actors.hooks, state, eng, &tr, color);
        }
    }
}

/// The keys are the amplitude in pev->scale, the frequency
/// in pev->dmg_save, the duration in pev->dmg_take and the radius in pev->dmg, which
/// SF_SHAKE_EVERYONE zeroes.
pub(crate) fn env_shake_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    each_key(eng, ent, keys, |v, key, value| match key {
        "amplitude" => v.scale = atof(value),
        "frequency" => v.dmg_save = atof(value),
        "duration" => v.dmg_take = atof(value),
        "radius" => v.dmg = atof(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.effects = 0;
    v.frame = 0.0;
    if v.spawnflags & SF_SHAKE_EVERYONE != 0 {
        v.dmg = 0.0;
    }
    state.set_kind(ent, Kind::EnvShake);
    true
}

pub(crate) fn env_shake_use(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (origin, amplitude, frequency, duration, radius) =
        (v.origin, v.scale, v.dmg_save, v.dmg_take, v.dmg);
    screen_shake(state, eng, origin, amplitude, frequency, duration, radius);
}

/// The keys are the duration in pev->dmg_take and the hold
/// in pev->dmg_save.
pub(crate) fn env_fade_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    each_key(eng, ent, keys, |v, key, value| match key {
        "duration" => v.dmg_take = atof(value),
        "holdtime" => v.dmg_save = atof(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.effects = 0;
    v.frame = 0.0;
    state.set_kind(ent, Kind::EnvFade);
    true
}

/// A fade out unless SF_FADE_IN, modulated with SF_FADE_MODULATE, in the render color and
/// amount, to the activator alone with SF_FADE_ONLYONE (when it is a client) or to every
/// client. Then the targets fire with USE_TOGGLE.
pub(crate) fn env_fade_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let spawnflags = v.spawnflags;
    let mut flags = 0;
    if spawnflags & SF_FADE_IN == 0 {
        flags |= FFADE_OUT;
    }
    if spawnflags & SF_FADE_MODULATE != 0 {
        flags |= FFADE_MODULATE;
    }
    let color = v.rendercolor.map(|c| c_int(c) as u8);
    let body = screen_fade_body(color, v.dmg_take, v.dmg_save, c_int(v.renderamt), flags);
    let target = v.target.clone();
    if spawnflags & SF_FADE_ONLYONE != 0 {
        if let Some(a) = activator.filter(|&a| questions::is_net_client(actors.hooks, eng, a)) {
            eng.message(MsgDest::One(a), state.screen_fade, &body);
        }
    } else {
        screen_fade_all(actors.hooks, state, eng, body);
    }
    fire_targets(
        state,
        actors,
        eng,
        &target,
        Some(ent),
        Some(ent),
        UseType::Toggle,
    );
}

/// The keys are the sound in pev->noise, a tenth of the
/// volume in pev->scale, and the attenuation choice in pev->impulse, which Spawn turns into
/// the attenuation in pev->speed and then zeroes. No volume is full volume.
pub(crate) fn env_message_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    each_key(eng, ent, keys, |v, key, value| match key {
        "messagesound" => v.noise = alloc_string(value),
        // Q_atof(...) * 0.1f is a double times (double)0.1f, rounded once into pev->scale.
        "messagevolume" => v.scale = (atof_f64(value) * f64::from(0.1f32)) as f32,
        "messageattenuation" => v.impulse = atoi(value),
        _ => {}
    });
    let noise = eng.ent(ent).map(|v| v.noise.clone()).unwrap_or_default();
    if !noise.is_empty() {
        eng.precache_sound(&noise);
    }
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.speed = match v.impulse {
        1 => ATTN_STATIC,
        2 => ATTN_NORM,
        3 => ATTN_NONE,
        _ => ATTN_IDLE,
    };
    v.impulse = 0;
    if v.scale <= 0.0 {
        v.scale = 1.0;
    }
    state.set_kind(ent, Kind::EnvMessage);
    true
}

/// The text to every client with SF_MESSAGE_ALL, else to the activator when it is a player, or to
/// edict 1. Then the sound, the removal with SF_MESSAGE_ONCE, and the targets with USE_TOGGLE. The
/// original's UTIL_Remove marks the entity FL_KILLME before its targets fire, so the targets see a
/// live activator and caller whose targetname has already been cleared.
pub(crate) fn env_message_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (text, noise) = (v.message.clone(), v.noise.clone());
    let (spawnflags, volume, attenuation, target) =
        (v.spawnflags, v.scale, v.speed, v.target.clone());
    if spawnflags & SF_MESSAGE_ALL != 0 {
        show_message_all(actors.hooks, state, eng, &text);
    } else {
        let player = match activator {
            Some(a) if asked_player(actors.hooks, eng, a) => a,
            _ => 1,
        };
        if questions::is_net_client(actors.hooks, eng, player) {
            crate::trigger::show_message(state, eng, player, &text);
        }
    }
    if !noise.is_empty() {
        eng.emit_sound(ent, CHAN_BODY, &noise, volume, attenuation, 0, PITCH_NORM);
    }
    if spawnflags & SF_MESSAGE_ONCE != 0 {
        util_remove(state, eng, ent);
    }
    fire_targets(
        state,
        actors,
        eng,
        &target,
        Some(ent),
        Some(ent),
        UseType::Toggle,
    );
}

pub(crate) fn env_funnel_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let sprite = eng.precache_model(FUNNEL_MODEL) as u16;
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.effects = EF_NODRAW;
    state.set_kind(ent, Kind::EnvFunnel);
    state.fx.insert(
        ent,
        Fx::Funnel {
            sprite,
            removing: false,
        },
    );
    true
}

/// A TE_LARGEFUNNEL to every client, reversed with SF_FUNNEL_REVERSE, then the funnel removes
/// itself at its next think.
pub(crate) fn env_funnel_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(Fx::Funnel { sprite, removing }) = state.fx.get_mut(&ent) else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let mut body = vec![TE_LARGEFUNNEL];
    for c in v.origin {
        body.extend(coord(c));
    }
    body.extend(sprite.to_le_bytes());
    let reverse: u16 = u16::from(v.spawnflags & SF_FUNNEL_REVERSE != 0);
    body.extend(reverse.to_le_bytes());
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
    *removing = true;
    let now = eng.time();
    set_nextthink(eng, ent, now);
}

/// The SUB_Remove think of an env_funnel that was used.
pub(crate) fn env_funnel_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(Fx::Funnel { removing: true, .. }) = state.fx.get(&ent) {
        util_remove(state, eng, ent);
    }
}

/// Precache takes the can's model and sound. No health is 10 cans.
pub(crate) fn env_beverage_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    eng.precache_model(CAN_MODEL);
    eng.precache_sound(CAN_SOUND);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.effects = EF_NODRAW;
    v.frags = 0.0;
    if v.health == 0.0 {
        v.health = 10.0;
    }
    state.set_kind(ent, Kind::EnvBeverage);
    true
}

/// While no can waits (pev->frags) and cans are left (pev->health), an item_sodacan owned by
/// the machine drops at its origin, in its skin or, with skin 6, a random one of 0 to 5.
pub(crate) fn env_beverage_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    if v.frags != 0.0 || v.health <= 0.0 {
        return;
    }
    let (origin, angles, skin) = (v.origin, v.angles, v.skin);
    if let Some(can) = item_sodacan_create(state, eng, origin, angles, ent) {
        let skin = if skin == 6 {
            eng.random_long(0, 5)
        } else {
            skin
        };
        if let Some(c) = eng.ent_mut(can) {
            c.skin = skin;
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.frags = 1.0;
        v.health -= 1.0;
    }
}

/// CBaseEntity::Create("item_sodacan"): the edict, its owner, origin and angles, then its Spawn.
fn item_sodacan_create(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    angles: [f32; 3],
    owner: u16,
) -> Option<u16> {
    let e = eng.create_entity()?;
    let v = eng.ent_mut(e)?;
    v.classname = "item_sodacan".to_string();
    v.owner = Some(owner);
    v.origin = origin;
    v.angles = angles;
    item_sodacan_spawn(state, eng, e, &[]);
    Some(e)
}

/// Precache is empty. The can falls with no size, and lands in half a second (CanThink).
pub(crate) fn item_sodacan_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_TOSS;
    }
    eng.set_model(ent, CAN_MODEL);
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    let now = eng.time();
    set_nextthink(eng, ent, now + 0.5);
    state.set_kind(ent, Kind::ItemSodacan);
    state.fx.insert(
        ent,
        Fx::Soda {
            think: SodaThink::Can,
            touch: false,
        },
    );
    true
}

/// The can sounds its landing and becomes a trigger a player picks up. A can that was taken
/// runs SUB_Remove instead.
pub(crate) fn item_sodacan_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(Fx::Soda { think, touch }) = state.fx.get_mut(&ent) else {
        return;
    };
    match *think {
        SodaThink::None => {}
        SodaThink::Remove => util_remove(state, eng, ent),
        SodaThink::Can => {
            eng.emit_sound(
                ent,
                CHAN_WEAPON,
                CAN_SOUND,
                VOL_NORM,
                ATTN_NORM,
                0,
                PITCH_NORM,
            );
            if let Some(v) = eng.ent_mut(ent) {
                v.solid = SOLID_TRIGGER;
            }
            eng.set_size(ent, [-8.0, -8.0, 0.0], [8.0, 8.0, 8.0]);
            *think = SodaThink::None;
            *touch = true;
        }
    }
}

/// A player who lacks health takes the can for 1 health. The machine may drop the next one,
/// and the can is hidden and removed at its next think.
pub(crate) fn item_sodacan_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(Fx::Soda { touch: true, .. }) = state.fx.get(&ent) else {
        return;
    };
    if !asked_player(actors.hooks, eng, other) {
        return;
    }
    let Some(player) = actors.players.get_mut(&other) else {
        return;
    };
    let kind = restrict::ITEM_TYPE_TOUCHED;
    if restrict::has_restrict_item(eng, other, restrict::ITEM_SODACAN, kind, actors.hooks) {
        return;
    }
    if !take_health(eng, player, other, 1.0, DMG_GENERIC, actors.hooks) {
        return;
    }
    let owner = eng.ent(ent).and_then(|v| v.owner);
    if let Some(o) = owner.and_then(|o| eng.ent_mut(o)) {
        o.frags = 0.0;
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
        v.effects = EF_NODRAW;
        v.nextthink = now;
    }
    state.fx.insert(
        ent,
        Fx::Soda {
            think: SodaThink::Remove,
            touch: false,
        },
    );
}

/// It looks at its target from its first think, 2 seconds on, once the targets have spawned.
pub(crate) fn info_intermission_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.effects = EF_NODRAW;
    v.v_angle = [0.0; 3];
    v.nextthink = now + 2.0;
    state.set_kind(ent, Kind::InfoIntermission);
    true
}

/// The view angles toward the first entity of the target's name, with the pitch negated.
pub(crate) fn info_intermission_think(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (origin, target) = (v.origin, v.target.clone());
    let Some(t) = eng.find_entity_by_string(None, EntField::TargetName, &target) else {
        return;
    };
    let Some(to) = eng.ent(t).map(|v| v.origin) else {
        return;
    };
    let mut angles = vector_angles(unit(unrounded(to, origin)));
    angles[0] = -angles[0];
    if let Some(v) = eng.ent_mut(ent) {
        v.v_angle = angles;
    }
}

/// CBaseEntity::Create("spark_shower"), as CEnvExplosion::Use and the grenades make one: at
/// `origin`, its angles the normal of the surface, then CShower::Spawn.
pub(crate) fn spark_shower_create(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    angles: [f32; 3],
) {
    let Some(e) = eng.create_entity() else {
        return;
    };
    if let Some(v) = eng.ent_mut(e) {
        v.classname = "spark_shower".to_string();
        v.owner = None;
        v.origin = origin;
        v.angles = angles;
    }
    spark_shower_spawn(state, eng, e, &[]);
}

/// The angles are the direction: the velocity is them times 200 to 300, spread by up to 100 on
/// x and y, and pushed 200 further up or down. It bounces at half gravity, unseen, and lasts
/// 0.5 to 1.5 (its speed, less a tenth each think).
pub(crate) fn spark_shower_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    // The draw stays unrounded in an x87 register: each product and each spread sum is
    // rounded once, at its store (de_inferno T frame 6895, a spark of a grenade).
    let k = eng.random_float(200.0, 300.0);
    let mut velocity = angles.map(|a| (k * f64::from(a)) as f32);
    for c in &mut velocity[..2] {
        *c = (eng.random_float(-100.0, 100.0) + f64::from(*c)) as f32;
    }
    if velocity[2] >= 0.0 {
        velocity[2] += 200.0;
    } else {
        velocity[2] -= 200.0;
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = velocity;
        v.movetype = MOVETYPE_BOUNCE;
        v.gravity = 0.5;
        v.nextthink = now + 0.1;
        v.solid = SOLID_NOT;
    }
    eng.set_model(ent, SHOWER_MODEL);
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    let speed = eng.random_float(0.5, 1.5) as f32;
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
        v.speed = speed;
        v.angles = [0.0; 3];
    }
    state.set_kind(ent, Kind::SparkShower);
    true
}

/// Sparks each tenth of a second until its speed runs out.
pub(crate) fn spark_shower_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    sparks(eng, origin);
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.speed -= 0.1;
    if v.speed > 0.0 {
        v.nextthink = now + 0.1;
        v.flags &= !FL_ONGROUND;
    } else {
        v.flags &= !FL_ONGROUND;
        util_remove(state, eng, ent);
    }
}

/// A bounce keeps a tenth of the velocity on the ground and 0.6 of it in the air, and a shower
/// that has nearly stopped on the flat ends at its next think.
/// Engine physics never calls it: the shower is SOLID_NOT, and SV_Impact touches only with a
/// solid first edict (gs-engine phys.rs). It is kept for a direct DispatchTouch.
pub(crate) fn spark_shower_touch(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let k = if v.flags & FL_ONGROUND != 0 { 0.1 } else { 0.6 };
    v.velocity = v.velocity.map(|c| c * k);
    let [x, y, _] = v.velocity.map(f64::from);
    if x * x + y * y < 10.0 {
        v.speed = 0.0;
    }
}

/// A class whose Spawn is CBaseEntity's, which does nothing: a map `gib` (CGib, has only the Spawn
/// that takes a model) and `bodyque` (CCorpse), which the original never makes itself
/// (CopyToBodyQue is compiled out).
pub(crate) fn gib_spawn(
    state: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::Gib);
    true
}

/// See `gib_spawn`: CCorpse.
pub(crate) fn bodyque_spawn(
    state: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::BodyQue);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{DAMAGE_AIM, TE_BLOODSPRITE, TE_BLOODSTREAM};
    use crate::double::{Double, TraceBlock};
    use crate::fire::use_entity;
    use crate::player::Player;
    use crate::spark::TE_SPARKS;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::GameDll;

    const SHAKE_ID: u8 = 97;
    const FADE_ID: u8 = 98;
    const HUD_ID: u8 = 77;

    fn game() -> Game {
        let mut game = Game::default();
        game.state.screen_shake = SHAKE_ID;
        game.state.screen_fade = FADE_ID;
        game.state.hud_text_pro = HUD_ID;
        game
    }

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    fn client(eng: &mut Double, ent: u16, origin: [f32; 3], on_ground: bool) {
        let v = eng.ent_mut(ent).expect("a client edict");
        v.flags |= FL_CLIENT;
        if on_ground {
            v.flags |= FL_ONGROUND;
        }
        v.origin = origin;
    }

    fn fire(
        game: &mut Game,
        eng: &mut Double,
        ent: u16,
        activator: Option<u16>,
        use_type: UseType,
    ) {
        let (state, mut actors) = game.split();
        use_entity(state, &mut actors, eng, ent, activator, Some(ent), use_type);
    }

    fn coords(v: [f32; 3]) -> Vec<u8> {
        v.into_iter().flat_map(coord).collect()
    }

    /// env_shake: the clients on the ground within the radius get a ScreenShake of the
    /// amplitude and duration in 4096ths and the frequency in 256ths; with SF_SHAKE_EVERYONE the
    /// radius is dropped and every client on the ground gets it.
    #[test]
    fn env_shake_shakes_the_clients_in_its_radius_or_all() {
        let keys = [
            ("classname", "env_shake"),
            ("origin", "0 0 0"),
            ("amplitude", "4"),
            ("frequency", "2.5"),
            ("duration", "1"),
            ("radius", "100"),
        ];
        let body = [0x00, 0x40, 0x00, 0x10, 0x80, 0x02].to_vec();
        for (flags, expected) in [("0", vec![1]), ("1", vec![1, 2])] {
            let mut game = game();
            let mut eng = Double::new(16);
            client(&mut eng, 1, [50.0, 0.0, 0.0], true);
            client(&mut eng, 2, [500.0, 0.0, 0.0], true);
            client(&mut eng, 3, [0.0, 0.0, 0.0], false);
            let mut keys = keys.to_vec();
            keys.push(("spawnflags", flags));
            assert!(spawn(&mut game, &mut eng, 12, &keys));
            fire(&mut game, &mut eng, 12, None, UseType::On);
            let sent: Vec<_> = expected
                .into_iter()
                .map(|c| (MsgDest::One(c), SHAKE_ID, body.clone()))
                .collect();
            assert_eq!(eng.sent, sent, "spawnflags {flags}");
        }
    }

    /// env_fade: a fade out of the render color and amount to every client, or with
    /// SF_FADE_ONLYONE to the activator alone (here a fade in, flags 0).
    #[test]
    fn env_fade_fades_every_client_or_the_activator() {
        let keys = [
            ("classname", "env_fade"),
            ("duration", "2"),
            ("holdtime", "1"),
            ("rendercolor", "255 0 0"),
            ("renderamt", "200"),
        ];
        let mut game = game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        client(&mut eng, 2, [0.0; 3], false);
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, Some(2), UseType::Toggle);
        let out = screen_fade_body([255, 0, 0], 2.0, 1.0, 200, FFADE_OUT).to_vec();
        assert_eq!(out, [0, 0x20, 0, 0x10, 1, 0, 255, 0, 0, 200]);
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(1), FADE_ID, out.clone()),
                (MsgDest::One(2), FADE_ID, out),
            ]
        );

        let mut game = self::game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        client(&mut eng, 2, [0.0; 3], false);
        let mut keys = keys.to_vec();
        keys.push(("spawnflags", "5"));
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, Some(2), UseType::Toggle);
        let fade_in = screen_fade_body([255, 0, 0], 2.0, 1.0, 200, 0).to_vec();
        assert_eq!(eng.sent, vec![(MsgDest::One(2), FADE_ID, fade_in)]);
    }

    /// A hold time too long for an int in 4096ths holds the fade not at all, as the original int
    /// does.
    #[test]
    fn an_env_fade_that_holds_for_a_week_does_not_hold() {
        let keys = [
            ("classname", "env_fade"),
            ("duration", "2"),
            ("holdtime", "604800"),
            ("renderamt", "200"),
        ];
        let mut game = game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, Some(1), UseType::Toggle);
        let body = vec![0, 0x20, 0, 0, 1, 0, 0, 0, 0, 200];
        assert_eq!(eng.sent, vec![(MsgDest::One(1), FADE_ID, body)]);
    }

    /// CBot::IsNetClient: a bot gets neither the fade nor the text for everyone.
    #[test]
    fn env_fade_and_env_message_leave_the_bots_out() {
        for (classname, flags, id) in [("env_fade", "0", FADE_ID), ("env_message", "2", HUD_ID)] {
            let mut game = game();
            let mut eng = Double::new(16);
            client(&mut eng, 1, [0.0; 3], false);
            client(&mut eng, 2, [0.0; 3], false);
            eng.ent_mut(1).expect("the bot").flags |= FL_FAKECLIENT;
            let keys = [
                ("classname", classname),
                ("message", "Hello"),
                ("spawnflags", flags),
            ];
            assert!(spawn(&mut game, &mut eng, 12, &keys));
            fire(&mut game, &mut eng, 12, None, UseType::Toggle);
            let to: Vec<_> = eng.sent.iter().map(|m| (m.0, m.1)).collect();
            assert_eq!(to, [(MsgDest::One(2), id)], "{classname}");
        }
    }

    /// env_message: the HudTextPro of UTIL_ShowMessage to the activator (or every client with
    /// SF_MESSAGE_ALL), then its sound at a tenth of the volume key and attenuation 1 (static).
    /// With SF_MESSAGE_ONCE it is removed.
    #[test]
    fn env_message_shows_its_text_and_plays_its_sound() {
        let keys = [
            ("classname", "env_message"),
            ("message", "Hello"),
            ("messagesound", "buttons/bell1.wav"),
            ("messagevolume", "5"),
            ("messageattenuation", "1"),
        ];
        let text = b"Hello\0\0".to_vec();
        let mut game = game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        client(&mut eng, 2, [0.0; 3], false);
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        assert!(eng
            .precached_sounds
            .contains(&"buttons/bell1.wav".to_string()));
        fire(&mut game, &mut eng, 12, Some(2), UseType::Toggle);
        assert_eq!(eng.sent, vec![(MsgDest::One(2), HUD_ID, text.clone())]);
        assert_eq!(
            eng.sounds,
            vec![(
                12,
                CHAN_BODY,
                "buttons/bell1.wav".to_string(),
                0.5,
                ATTN_STATIC,
                0,
                PITCH_NORM
            )]
        );
        assert!(eng.removed.is_empty());

        let mut game = self::game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        client(&mut eng, 2, [0.0; 3], false);
        let mut keys = keys.to_vec();
        keys.push(("spawnflags", "3"));
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(1), HUD_ID, text.clone()),
                (MsgDest::One(2), HUD_ID, text),
            ]
        );
        assert!(eng.marked_for_removal(12));
    }

    /// env_bombglow thinks every 0.05 s (CBombGlow::Think re-arms itself). The first think sets the
    /// model; the glow is hidden but at a beep, the first more than 2 s after spawn and the next
    /// 0.95 of that later.
    #[test]
    fn env_bombglow_beeps_at_a_shrinking_period() {
        let mut game = game();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        assert!(spawn(
            &mut game,
            &mut eng,
            12,
            &[("classname", "env_bombglow")]
        ));
        assert!(
            eng.models.contains(&BOMB_GLOW_MODEL.to_string()),
            "precached at the spawn, as a precache after it is an error"
        );
        assert_eq!(eng.ent(12).expect("the glow").nextthink, 1.05);
        let mut beeps = Vec::new();
        let mut thinks = 0;
        while beeps.len() < 2 {
            let now = eng.ent(12).expect("the glow").nextthink;
            eng.set_time(now);
            game.think(&mut eng, 12);
            thinks += 1;
            let v = eng.ent(12).expect("the glow");
            assert_eq!(v.model, BOMB_GLOW_MODEL);
            assert_eq!(v.nextthink, now + 0.05, "the think re-arms");
            if eng.sounds.len() > beeps.len() {
                assert_eq!(v.effects, 0, "drawn on a beep");
                beeps.push(now);
            } else {
                assert_eq!(v.effects, EF_NODRAW);
            }
        }
        assert!(thinks > 2);
        assert_eq!(
            eng.sounds[0],
            (
                12,
                CHAN_VOICE,
                BOMB_GLOW_BEEP.to_string(),
                VOL_NORM,
                1.0,
                0,
                PITCH_NORM
            )
        );
        assert!(beeps[0] > 3.0 && beeps[0] - 0.05 <= 3.0);
        let period = 2.0f32 * 0.95;
        assert!(beeps[1] > beeps[0] + period && beeps[1] - 0.05 <= beeps[0] + period);
    }

    /// An env_message with SF_MESSAGE_ONCE fires its targets while it is still in use (the original
    /// only marks it FL_KILLME): its target, another once-only message, is used and removed before
    /// it.
    #[test]
    fn env_message_once_fires_its_targets_before_it_goes() {
        let mut game = game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        let first = [
            ("classname", "env_message"),
            ("message", "One"),
            ("target", "next"),
            ("spawnflags", "1"),
        ];
        let second = [
            ("classname", "env_message"),
            ("targetname", "next"),
            ("message", "Two"),
            ("spawnflags", "1"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &first));
        assert!(spawn(&mut game, &mut eng, 13, &second));
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::One(1), HUD_ID, b"One\0\0".to_vec()),
                (MsgDest::One(1), HUD_ID, b"Two\0\0".to_vec()),
            ]
        );
        assert!(eng.marked_for_removal(12));
        assert!(eng.marked_for_removal(13));
    }

    /// CMessage marks itself before SUB_UseTargets. An env_render target therefore cannot find
    /// the live message by the targetname that UTIL_Remove just cleared.
    #[test]
    fn env_message_once_clears_its_targetname_before_firing_targets() {
        let mut game = game();
        let mut eng = Double::new(16);
        client(&mut eng, 1, [0.0; 3], false);
        assert!(spawn(
            &mut game,
            &mut eng,
            12,
            &[
                ("classname", "env_message"),
                ("message", "One"),
                ("targetname", "message"),
                ("target", "render"),
                ("spawnflags", "1"),
            ],
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            13,
            &[
                ("classname", "env_render"),
                ("targetname", "render"),
                ("target", "message"),
                ("renderamt", "99"),
            ],
        ));

        fire(&mut game, &mut eng, 12, None, UseType::Toggle);

        let message = eng.ent(12).expect("message remains live for this frame");
        assert!(message.targetname.is_empty());
        assert_eq!(
            message.renderamt, 0.0,
            "env_render found no cleared-name target"
        );
        assert!(eng.marked_for_removal(12));
    }

    /// messagevolume is Q_atof's double times (double)0.1f, rounded once: "1.1" is 0x3de147ae,
    /// where rounding 1.1 to a float first gives one ulp more.
    #[test]
    fn env_message_volume_is_rounded_once() {
        let keys = [("classname", "env_message"), ("messagevolume", "1.1")];
        let mut game = game();
        let mut eng = Double::new(16);
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        let scale = eng.ent(12).expect("the message").scale;
        assert_eq!(scale.to_bits(), 0x3de1_47ae);
    }

    /// env_blood with SF_BLOOD_RANDOM and SF_BLOOD_STREAM: the direction is drawn x, y, z
    /// (UTIL_RandomBloodVector), and the stream of red blood is sent as color 70, so
    /// violence_ablood decides it.
    #[test]
    fn env_blood_streams_in_a_random_direction() {
        let mut game = game();
        let mut eng = Double::new(16);
        eng.cvar_register("violence_ablood", "1", 0);
        eng.cvar_register("violence_hblood", "0", 0);
        let keys = [
            ("classname", "env_blood"),
            ("origin", "1 2 3"),
            ("color", "2"),
            ("amount", "100"),
            ("spawnflags", "3"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        let mut original = EngineRandom::from_idum(-1);
        let x = original.random_float(-1.0, 1.0) as f32;
        let y = original.random_float(-1.0, 1.0) as f32;
        let z = original.random_float(0.0, 1.0) as f32;
        let mut body = vec![TE_BLOODSTREAM];
        body.extend(coords([1.0, 2.0, 3.0]));
        body.extend(coords([x, y, z]));
        body.extend([70, 100]);
        assert_eq!(
            eng.sent,
            vec![(MsgDest::Pvs([1.0, 2.0, 3.0]), SVC_TEMPENTITY, body)]
        );
        assert_eq!(
            eng.random.random_long(0, 1 << 30),
            original.random_long(0, 1 << 30)
        );
    }

    /// env_blood with SF_BLOOD_PLAYER and no player activator bleeds at the eyes of edict 1,
    /// moved by draws taken z, y, x; the drips of yellow blood are 16 drops at most.
    #[test]
    fn env_blood_drips_at_the_eyes_of_the_first_player() {
        let mut game = game();
        let mut eng = Double::new(16);
        eng.cvar_register("violence_ablood", "1", 0);
        client(&mut eng, 1, [100.0, 0.0, 0.0], true);
        eng.ent_mut(1).expect("edict 1").view_ofs = [0.0, 0.0, 17.0];
        let keys = [
            ("classname", "env_blood"),
            ("color", "1"),
            ("amount", "100"),
            ("spawnflags", "4"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        let mut original = EngineRandom::from_idum(-1);
        let z = original.random_float(-10.0, 10.0) as f32;
        let y = original.random_float(-10.0, 10.0) as f32;
        let x = original.random_float(-10.0, 10.0);
        let at = [crate::plus(100.0, x), y, 17.0 + z];
        let mut body = vec![TE_BLOODSPRITE];
        body.extend(coords(at));
        body.extend(game.state.blood_spray_model.to_le_bytes());
        body.extend(game.state.blood_drop_model.to_le_bytes());
        body.extend([BLOOD_COLOR_YELLOW as u8, 16]);
        assert_eq!(eng.sent, vec![(MsgDest::Pvs(at), SVC_TEMPENTITY, body)]);
    }

    /// env_bubbles: the current is kept in the color, a think sends a TE_FIZZ to the PAS of
    /// its center and the next is 2.5 less a tenth of the frequency on; Use turns it off.
    #[test]
    fn env_bubbles_fizzes_while_on() {
        let mut game = game();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_bubbles"),
            ("model", "*1"),
            ("density", "5"),
            ("frequency", "10"),
            ("current", "300"),
        ];
        eng.set_time(1.0);
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        let v = eng.ent(12).expect("bubbles");
        assert_eq!(v.rendercolor, [1.0, 44.0, 0.0]);
        assert_eq!(v.nextthink, 3.0);
        let center = [0, 1, 2].map(|i| v.absmin[i] + v.size[i] * 0.5);
        let Some(&Fx::Bubbles { model, .. }) = game.state.fx.get(&12) else {
            panic!("no bubbles row");
        };
        assert_eq!(eng.models[usize::from(model)], BUBBLE_MODEL);
        eng.set_time(3.0);
        game.think(&mut eng, 12);
        let mut body = vec![TE_FIZZ];
        body.extend(12u16.to_le_bytes());
        body.extend(model.to_le_bytes());
        body.push(5);
        assert_eq!(eng.sent, vec![(MsgDest::Pas(center), SVC_TEMPENTITY, body)]);
        assert_eq!(
            eng.ent(12).expect("bubbles").nextthink,
            3.0 + 2.5 - 0.1 * 10.0
        );
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        assert_eq!(eng.ent(12).expect("bubbles").nextthink, 0.0);
    }

    /// env_funnel: a TE_LARGEFUNNEL to everyone, reversed by its flag, then it removes itself.
    #[test]
    fn env_funnel_sends_its_funnel_and_goes() {
        let mut game = game();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_funnel"),
            ("origin", "8 16 32"),
            ("spawnflags", "1"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        let sprite = eng
            .models
            .iter()
            .position(|m| m == FUNNEL_MODEL)
            .expect("the funnel sprite") as u16;
        let mut body = vec![TE_LARGEFUNNEL];
        body.extend(coords([8.0, 16.0, 32.0]));
        body.extend(sprite.to_le_bytes());
        body.extend(1u16.to_le_bytes());
        assert_eq!(eng.sent, vec![(MsgDest::Broadcast, SVC_TEMPENTITY, body)]);
        game.think(&mut eng, 12);
        assert!(eng.marked_for_removal(12));
    }

    /// spark_shower: the velocity is the direction times 200 to 300, spread on x and y and
    /// pushed 200 on; each think sparks at the origin until the 0.5 to 1.5 of its speed runs out
    /// a tenth at a time. A touch on the ground keeps a tenth of the velocity.
    #[test]
    fn spark_shower_sparks_until_its_speed_runs_out() {
        let mut game = game();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        spark_shower_create(&mut game.state, &mut eng, [1.0, 2.0, 3.0], [0.0, 0.0, 1.0]);
        let mut original = EngineRandom::from_idum(-1);
        let k = original.random_float(200.0, 300.0) as f32;
        let x = original.random_float(-100.0, 100.0) as f32;
        let y = original.random_float(-100.0, 100.0) as f32;
        let mut speed = original.random_float(0.5, 1.5) as f32;
        let shower = 9;
        let v = eng.ent(shower).expect("the shower");
        assert_eq!(v.classname, "spark_shower");
        assert_eq!(v.velocity, [x, y, k + 200.0]);
        assert_eq!(
            (v.movetype, v.gravity, v.speed),
            (MOVETYPE_BOUNCE, 0.5, speed)
        );
        assert_eq!(v.effects & EF_NODRAW, EF_NODRAW);
        assert_eq!(v.nextthink, 1.1);

        eng.ent_mut(shower).expect("the shower").flags |= FL_ONGROUND;
        game.touch(&mut eng, shower, 0);
        let v = eng.ent(shower).expect("the shower");
        assert_eq!(v.velocity, [x * 0.1, y * 0.1, (k + 200.0) * 0.1]);

        let mut thinks = 0;
        while !eng.marked_for_removal(shower) {
            game.think(&mut eng, shower);
            thinks += 1;
            assert!(thinks < 20);
        }
        let mut expected = 0;
        loop {
            expected += 1;
            speed -= 0.1;
            if speed <= 0.0 {
                break;
            }
        }
        assert_eq!(thinks, expected);
        let mut body = vec![TE_SPARKS];
        body.extend(coords([1.0, 2.0, 3.0]));
        let spark = (MsgDest::Pvs([1.0, 2.0, 3.0]), SVC_TEMPENTITY, body);
        assert_eq!(eng.sent, vec![spark; expected]);
    }

    /// CShower::Spawn keeps each draw unrounded in an x87 register: the product with the direction
    /// and the sum with the spread are rounded once, at the store.
    #[test]
    fn spark_shower_rounds_its_velocity_once() {
        let mut game = game();
        let mut eng = Double::new(16);
        let dir = [0.316_3, -0.731_7, 0.604_1];
        spark_shower_create(&mut game.state, &mut eng, [0.0; 3], dir);
        let mut original = EngineRandom::from_idum(-1);
        let k = original.random_float(200.0, 300.0);
        let x = original.random_float(-100.0, 100.0);
        let y = original.random_float(-100.0, 100.0);
        let wide = |d: f32, r: f64| {
            (
                (k * f64::from(d)) as f32,
                (r + f64::from((k * f64::from(d)) as f32)) as f32,
            )
        };
        let want = [
            wide(dir[0], x).1,
            wide(dir[1], y).1,
            (k * f64::from(dir[2])) as f32 + 200.0,
        ];
        let narrow = [
            (k as f32 * dir[0]) + x as f32,
            (k as f32 * dir[1]) + y as f32,
            k as f32 * dir[2] + 200.0,
        ];
        assert_ne!(
            want, narrow,
            "the direction must tell the two roundings apart"
        );
        assert_eq!(eng.ent(9).expect("the shower").velocity, want);
    }

    /// env_beverage drops an item_sodacan in a random skin for skin 6, and no other until it is
    /// taken. The can lands after half a second, and a hurt player who touches it takes 1 health;
    /// then the machine may drop the next, and the can is removed.
    #[test]
    fn env_beverage_drops_a_can_that_heals_on_touch() {
        let mut game = game();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_beverage"),
            ("origin", "5 5 5"),
            ("health", "2"),
            ("skin", "6"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        eng.set_time(1.0);
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        fire(&mut game, &mut eng, 12, None, UseType::Toggle);
        let can = 9;
        let mut original = EngineRandom::from_idum(-1);
        let v = eng.ent(can).expect("the can");
        assert_eq!(v.classname, "item_sodacan");
        assert_eq!(v.origin, [5.0, 5.0, 5.0]);
        assert_eq!(v.owner, Some(12));
        assert_eq!(v.skin, original.random_long(0, 5));
        assert_eq!(
            (v.movetype, v.solid, v.nextthink),
            (MOVETYPE_TOSS, SOLID_NOT, 1.5)
        );
        assert_eq!(game.state.kind(can), Some(Kind::ItemSodacan));
        let machine = eng.ent(12).expect("the machine");
        assert_eq!((machine.frags, machine.health), (1.0, 1.0));
        assert_eq!(eng.create_entity(), Some(10), "the second use made no can");

        client(&mut eng, 1, [0.0; 3], true);
        {
            let v = eng.ent_mut(1).expect("the player");
            v.takedamage = DAMAGE_AIM;
            v.health = 50.0;
            v.max_health = 100.0;
        }
        game.players.insert(1, Player::default());
        game.touch(&mut eng, can, 1);
        assert_eq!(
            eng.ent(1).expect("the player").health,
            50.0,
            "not landed yet"
        );

        eng.set_time(1.5);
        game.think(&mut eng, can);
        assert_eq!(
            eng.sounds,
            vec![(
                can,
                CHAN_WEAPON,
                CAN_SOUND.to_string(),
                VOL_NORM,
                ATTN_NORM,
                0,
                PITCH_NORM
            )]
        );
        assert_eq!(eng.ent(can).expect("the can").solid, SOLID_TRIGGER);
        eng.ent_mut(1).expect("the player").health = 100.0;
        game.touch(&mut eng, can, 1);
        assert_eq!(
            eng.ent(can).expect("the can").solid,
            SOLID_TRIGGER,
            "a healthy player leaves the can"
        );
        eng.ent_mut(1).expect("the player").health = 50.0;
        game.touch(&mut eng, can, 1);
        assert_eq!(eng.ent(1).expect("the player").health, 51.0);
        assert_eq!(eng.ent(12).expect("the machine").frags, 0.0);
        assert_eq!(eng.ent(can).expect("the can").effects, EF_NODRAW);
        game.think(&mut eng, can);
        assert!(eng.marked_for_removal(can));
    }

    /// info_intermission looks at its target from its first think, the pitch negated.
    #[test]
    fn info_intermission_looks_at_its_target() {
        let mut game = game();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "info_intermission"),
            ("origin", "0 0 0"),
            ("target", "view"),
        ];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        {
            let t = eng.ent_mut(13).expect("the target");
            t.targetname = "view".to_string();
            t.origin = [100.0, 0.0, 100.0];
        }
        game.think(&mut eng, 12);
        let mut expected = vector_angles(unit([100.0, 0.0, 100.0]));
        expected[0] = -expected[0];
        assert_eq!(eng.ent(12).expect("the camera").v_angle, expected);
    }

    /// The next fizz and the end of a blood trace are sums on the x87 stack, rounded once.
    #[test]
    fn bubbles_and_blood_round_their_sums_once() {
        let mut game = game();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let keys = [("classname", "env_bubbles"), ("frequency", "13")];
        assert!(spawn(&mut game, &mut eng, 12, &keys));
        game.think(&mut eng, 12);
        assert_eq!(
            eng.ent(12).expect("the bubbles").nextthink.to_bits(),
            2.2_f32.to_bits()
        );

        let keys = [
            ("classname", "env_blood"),
            ("origin", "-365.64 0 0"),
            ("amount", "200"),
            ("spawnflags", "8"),
        ];
        assert!(spawn(&mut game, &mut eng, 13, &keys));
        eng.ent_mut(13).expect("the blood").movedir = [0.6, 0.0, 0.0];
        eng.trace_once.push(TraceBlock {
            end: Some([-125.640_01, 0.0, 0.0]),
            ..TraceBlock::default()
        });
        fire(&mut game, &mut eng, 13, None, UseType::Toggle);
        assert!(
            eng.trace_once.is_empty(),
            "the trace of the decal ends there"
        );
    }
}
