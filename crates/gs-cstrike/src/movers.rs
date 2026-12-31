//! The moving brushes: func_rotating (CFuncRotating), func_pendulum (CPendulum) and func_conveyor
//! (CFuncConveyor). func_wall is in brush.rs.
//!
//! The damage a brush does to what it hits goes through multidamage::take_damage, which
//! hurts a player and every kind of object that can take damage.

use gs_hooks::surface::{EngineApi, EntVars};

use crate::actors::Actors;
use crate::brush::func_wall_spawn;
use crate::combat::multidamage;
use crate::consts::{
    ATTN_IDLE, ATTN_NONE, ATTN_NORM, ATTN_STATIC, CHAN_STATIC, CONTENTS_EMPTY, DAMAGE_NO,
    DMG_CRUSH, FL_CONVEYOR, MOVETYPE_PUSH, PITCH_NORM, SND_CHANGE_PITCH, SND_CHANGE_VOL, SND_STOP,
    SOLID_BSP, SOLID_NOT,
};
use crate::entity::GameState;
use crate::entvars::string_to_vector;
use crate::entvars::{atof, atof_f64, atoi};
use crate::factory::Keys;
use crate::fire::use_entity;
use crate::kind::{Kind, UseType};
use crate::pathtrack;
use crate::plus;
use crate::toggle::{self, length_f64};
use crate::trigger::last_value;
use gs_bsp::x87::F80;

/// The spawnflags of a rotating brush.
const SF_BRUSH_ROTATE_START_ON: i32 = 1 << 0;
const SF_BRUSH_ROTATE_BACKWARDS: i32 = 1 << 1;
const SF_BRUSH_ROTATE_Z_AXIS: i32 = 1 << 2;
const SF_BRUSH_ROTATE_X_AXIS: i32 = 1 << 3;
const SF_BRUSH_ACCDCC: i32 = 1 << 4;
const SF_BRUSH_HURT: i32 = 1 << 5;
const SF_BRUSH_ROTATE_NOT_SOLID: i32 = 1 << 6;
const SF_BRUSH_ROTATE_SMALLRADIUS: i32 = 1 << 7;
const SF_BRUSH_ROTATE_MEDIUMRADIUS: i32 = 1 << 8;
/// The fan sound's pitch range.
const MAX_FANPITCH: i32 = 100;
const MIN_FANPITCH: i32 = 30;
/// The spawnflags of a pendulum.
const SF_PENDULUM_START_ON: i32 = 1 << 0;
const SF_PENDULUM_PASSABLE: i32 = 1 << 3;
const SF_PENDULUM_AUTO_RETURN: i32 = 1 << 4;
/// The spawnflags of a conveyor.
const SF_CONVEYOR_VISUAL: i32 = 1 << 0;
const SF_CONVEYOR_NOTSOLID: i32 = 1 << 1;

/// The other keys of the class are read by Spawn. `spawnorigin` shares `pev->origin` with the entvars `origin` key, so it must run while the
/// map keys arrive rather than after Spawn has lost their order.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key != "spawnorigin" {
        return false;
    }
    let origin = string_to_vector(value);
    if origin != [0.0; 3] {
        if let Some(v) = eng.ent_mut(ent) {
            v.origin = origin;
        }
    }
    true
}

/// The think a moving brush has set (SetThink). `CallUseToggle` is SUB_CallUseToggle, which is a
/// Use of the brush itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoverThink {
    SpinUp,
    SpinDown,
    Rotate,
    CallUseToggle,
    Swing,
    Stop,
}

/// The fields of a func_rotating that its class keeps (CFuncRotating).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Rotating {
    /// m_flFanFriction: the share of the speed a spin gains or loses each step.
    pub(crate) fan_friction: f32,
    /// m_flVolume: the volume of the fan sound.
    pub(crate) volume: f32,
    /// m_flAttenuation: the attenuation of the fan sound, from the radius flags.
    pub(crate) attenuation: f32,
    /// m_pitch: the pitch a stopping sound is sent with, PITCH_NORM - 1.
    pub(crate) pitch: i32,
    /// m_angles: the angles the map gave it, which a round restart puts back.
    pub(crate) angles: [f32; 3],
    /// The think the brush has set, if any.
    pub(crate) think: Option<MoverThink>,
}

/// The fields of a func_pendulum that its class keeps (CPendulum). A pendulum with a distance of 0
/// keeps no row: the original returns from Spawn before it sets its Use, so it does nothing.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Pendulum {
    /// m_accel: the constant acceleration of the swing.
    pub(crate) accel: f32,
    /// m_maxSpeed: the speed the swing is capped at.
    pub(crate) max_speed: f32,
    /// m_time: the time of the last swing step.
    pub(crate) time: f32,
    /// m_damp: the damping per second, the damp key times 0.001.
    pub(crate) damp: f32,
    /// m_dampSpeed: the speed the damping leaves.
    pub(crate) damp_speed: f32,
    /// m_center: the angles at the middle of the swing.
    pub(crate) center: [f32; 3],
    /// m_start: the angles a stopped pendulum returns to.
    pub(crate) start: [f32; 3],
    /// The think the pendulum has set, if any.
    pub(crate) think: Option<MoverThink>,
}

/// The fan's step between thinks: the original spins it every 0.1 s.
const STEP: f32 = 0.1;

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

fn ltime(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.ltime)
}

fn set_nextthink(eng: &mut dyn EngineApi, ent: u16, at: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = at;
    }
}

fn avelocity(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    eng.ent(ent).map_or([0.0; 3], |v| v.avelocity)
}

fn set_avelocity(eng: &mut dyn EngineApi, ent: u16, to: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.avelocity = to;
    }
}

fn set_speed(eng: &mut dyn EngineApi, ent: u16, to: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = to;
    }
}

/// The think of a rotating brush or a pendulum, on whichever row the brush has.
fn set_think(state: &mut GameState, ent: u16, think: Option<MoverThink>) {
    if let Some(r) = state.rotating.get_mut(&ent) {
        r.think = think;
    } else if let Some(p) = state.pendulums.get_mut(&ent) {
        p.think = think;
    }
}

/// The first component of `v` that is not 0, as the original ternaries pick it.
fn first_nonzero(v: [f32; 3]) -> f32 {
    if v[0] != 0.0 {
        v[0]
    } else if v[1] != 0.0 {
        v[1]
    } else {
        v[2]
    }
}

/// C's `int(x)`, the truncation toward zero.
fn trunc(x: f32) -> i32 {
    x as i32
}

fn scale(v: [f32; 3], k: f32) -> [f32; 3] {
    v.map(|c| c * k)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

/// The middle of the absolute box, since a brush model's own origin is 0 0 0. It is
/// not rounded, as the original inlines it.
pub(crate) fn bmodel_origin(v: &EntVars) -> [f64; 3] {
    std::array::from_fn(|i| f64::from(v.absmin[i]) + f64::from(v.size[i]) * 0.5)
}

/// The fan sound of a rotating brush, for pev->noiseRunning: the message file when it has one, else the fan of its `sounds` key, else the
/// null sound. Only the message and the fans are precached.
fn fan_noise(eng: &mut dyn EngineApi, message: &str, sounds: i32) -> String {
    if !message.is_empty() {
        eng.precache_sound(message);
        return message.to_string();
    }
    match sounds {
        1..=5 => {
            let name = format!("fans/fan{sounds}.wav");
            eng.precache_sound(&name);
            name
        }
        _ => "common/null.wav".to_string(),
    }
}

/// Plays the fan sound of a rotating brush on CHAN_STATIC.
fn emit_fan(
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
) {
    if !state.rotating.contains_key(&ent) {
        return;
    }
    let Some(noise) = eng.ent(ent).map(|v| v.noise3.clone()) else {
        return;
    };
    eng.emit_sound(ent, CHAN_STATIC, &noise, volume, attenuation, flags, pitch);
}

/// The sound attenuation comes from the radius flags. Its `spawnorigin` was applied while the
/// map keys arrived.
pub(crate) fn func_rotating_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncRotating);
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let sounds = last_value(keys, "sounds").map_or(0, atoi);
    let mut row = Rotating {
        fan_friction: float("fanfriction") / 100.0,
        volume: (float("volume") / 10.0).clamp(0.0, 1.0),
        ..Rotating::default()
    };
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    let flags = v.spawnflags;
    row.angles = v.angles;

    // Spawn.
    row.pitch = PITCH_NORM - 1;
    if row.volume == 0.0 {
        row.volume = 1.0;
    }
    row.attenuation = if flags & SF_BRUSH_ROTATE_SMALLRADIUS != 0 {
        ATTN_IDLE
    } else if flags & SF_BRUSH_ROTATE_MEDIUMRADIUS != 0 {
        ATTN_STATIC
    } else {
        ATTN_NORM
    };
    if row.fan_friction == 0.0 {
        row.fan_friction = 1.0;
    }
    let movedir = if flags & SF_BRUSH_ROTATE_Z_AXIS != 0 {
        [0.0, 0.0, 1.0]
    } else if flags & SF_BRUSH_ROTATE_X_AXIS != 0 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let movedir = if flags & SF_BRUSH_ROTATE_BACKWARDS != 0 {
        scale(movedir, -1.0)
    } else {
        movedir
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.movedir = movedir;
    }
    place_rotating(eng, ent);

    let now = ltime(eng, ent);
    // The START_ON think is replaced by the SpinUp below when the fan is spinning.
    if flags & SF_BRUSH_ROTATE_START_ON != 0 {
        row.think = Some(MoverThink::CallUseToggle);
        set_nextthink(eng, ent, now + 1.5);
    }
    let message = eng.ent(ent).map(|v| v.message.clone()).unwrap_or_default();
    let noise = fan_noise(eng, &message, sounds);
    if let Some(v) = eng.ent_mut(ent) {
        v.noise3 = noise;
    }
    if avelocity(eng, ent) != [0.0; 3] {
        // A fan that was spinning restarts its sound after 1.5 s.
        row.think = Some(MoverThink::SpinUp);
        set_nextthink(eng, ent, now + 1.5);
    }
    state.rotating.insert(ent, row);
    true
}

/// What Spawn and Restart both do: the solid and the movetype, the link and the model, and a
/// speed of at least 0.
fn place_rotating(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.movetype = MOVETYPE_PUSH;
    if v.spawnflags & SF_BRUSH_ROTATE_NOT_SOLID != 0 {
        v.solid = SOLID_NOT;
        v.skin = CONTENTS_EMPTY;
    } else {
        v.solid = SOLID_BSP;
    }
    if v.speed <= 0.0 {
        v.speed = 0.0;
    }
    let (origin, model) = (v.origin, v.model.clone());
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
}

/// The fan stops where the map put it, with its sound off, and one that starts on is used 0.1 s
/// on. Another one keeps its think, so a fan that was spinning up goes on from standing still.
pub(crate) fn rotating_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.rotating.get(&ent) else {
        return;
    };
    let (angles, pitch) = (row.angles, row.pitch);
    emit_fan(state, eng, ent, 0.0, ATTN_NONE, SND_STOP, pitch);
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
        v.avelocity = [0.0; 3];
    }
    place_rotating(eng, ent);
    if spawnflags(eng, ent) & SF_BRUSH_ROTATE_START_ON != 0 {
        set_think(state, ent, Some(MoverThink::CallUseToggle));
        let now = ltime(eng, ent);
        set_nextthink(eng, ent, now + STEP);
    }
}

/// The fan's volume and
/// pitch follow how fast it spins against its speed.
fn ramp_pitch_vol(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.rotating.get(&ent) else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (avel, movedir, speed) = (v.avelocity, v.movedir, v.speed);
    // vecCur, vecFinal and fpct are real_t: double until fvol and fpitch store them.
    let cur = f64::from(first_nonzero(avel)).abs();
    let target = (f64::from(first_nonzero(movedir)) * f64::from(speed)).abs();
    let fpct = cur / target;
    let volume = (f64::from(row.volume) * fpct) as f32;
    let fpitch = (f64::from(MIN_FANPITCH) + f64::from(MAX_FANPITCH - MIN_FANPITCH) * fpct) as f32;
    let mut pitch = trunc(fpitch);
    if pitch == PITCH_NORM {
        pitch = PITCH_NORM - 1;
    }
    emit_fan(
        state,
        eng,
        ent,
        volume,
        row.attenuation,
        SND_CHANGE_PITCH | SND_CHANGE_VOL,
        pitch,
    );
}

/// The turn `avel` with `step` more along `movedir`, before it is stored.
fn spun(avel: [f32; 3], movedir: [f32; 3], step: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(movedir[i]) * step + f64::from(avel[i]))
}

/// Each 0.1 s the fan gains its
/// friction share of the speed, until it has the speed on every axis.
fn spin_up(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.rotating.get(&ent) else {
        return;
    };
    let (friction, attenuation, volume) = (row.fan_friction, row.attenuation, row.volume);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (movedir, speed) = (v.movedir, v.speed);
    let now = ltime(eng, ent);
    set_nextthink(eng, ent, plus(now, 0.1));
    let avel = spun(
        avelocity(eng, ent),
        movedir,
        f64::from(speed) * f64::from(friction),
    );
    set_avelocity(eng, ent, avel.map(|c| c as f32));

    let reached = (0..3).all(|i| avel[i].abs() >= (f64::from(movedir[i]) * f64::from(speed)).abs());
    if reached {
        set_avelocity(eng, ent, scale(movedir, speed));
        emit_fan(
            state,
            eng,
            ent,
            volume,
            attenuation,
            SND_CHANGE_PITCH | SND_CHANGE_VOL,
            MAX_FANPITCH,
        );
        set_think(state, ent, Some(MoverThink::Rotate));
        rotate(eng, ent);
    } else {
        ramp_pitch_vol(state, eng, ent);
    }
}

/// Each 0.1 s the fan loses its
/// friction share of the speed, until it stops.
fn spin_down(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.rotating.get(&ent) else {
        return;
    };
    let (friction, pitch) = (row.fan_friction, row.pitch);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (movedir, speed) = (v.movedir, v.speed);
    let now = ltime(eng, ent);
    set_nextthink(eng, ent, now + STEP);
    let avel = spun(
        avelocity(eng, ent),
        movedir,
        -f64::from(speed) * f64::from(friction),
    );
    set_avelocity(eng, ent, avel.map(|c| c as f32));

    let vecdir = first_nonzero(movedir);
    let stopped = (vecdir > 0.0 && avel.iter().all(|&c| c <= 0.0))
        || (vecdir < 0.0 && avel.iter().all(|&c| c >= 0.0));
    if stopped {
        set_avelocity(eng, ent, [0.0; 3]);
        emit_fan(state, eng, ent, 0.0, ATTN_NONE, SND_STOP, pitch);
        set_think(state, ent, Some(MoverThink::Rotate));
        rotate(eng, ent);
    } else {
        ramp_pitch_vol(state, eng, ent);
    }
}

/// A spinning or still fan waits
/// ten seconds before its next think.
fn rotate(eng: &mut dyn EngineApi, ent: u16) {
    let now = ltime(eng, ent);
    set_nextthink(eng, ent, now + 10.0);
}

/// A fan that spins
/// slows down on a use. A fan that does not spin starts: an accelerating fan
/// spins up, a plain brush turns at once.
pub(crate) fn rotating_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.rotating.get(&ent) else {
        return;
    };
    let (attenuation, volume) = (row.attenuation, row.volume);
    let flags = spawnflags(eng, ent);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (movedir, speed) = (v.movedir, v.speed);
    let now = ltime(eng, ent);
    let spinning = avelocity(eng, ent) != [0.0; 3];
    if spinning {
        set_think(state, ent, Some(MoverThink::SpinDown));
        set_nextthink(eng, ent, now + STEP);
    } else if flags & SF_BRUSH_ACCDCC != 0 {
        set_think(state, ent, Some(MoverThink::SpinUp));
        emit_fan(state, eng, ent, 0.01, attenuation, 0, MIN_FANPITCH);
        set_nextthink(eng, ent, plus(now, 0.1));
    } else {
        emit_fan(state, eng, ent, volume, attenuation, 0, MAX_FANPITCH);
        set_avelocity(eng, ent, scale(movedir, speed));
        set_think(state, ent, Some(MoverThink::Rotate));
        rotate(eng, ent);
    }
}

/// The blocker takes the
/// brush's dmg.
pub(crate) fn rotating_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !state.rotating.contains_key(&ent) {
        return;
    }
    // pev->dmg: the map's, or the last hurt touch's.
    let dmg = eng.ent(ent).map_or(0.0, |v| v.dmg);
    multidamage::take_damage(state, actors, eng, other, ent, ent, dmg, DMG_CRUSH);
}

/// Which SF_BRUSH_HURT
/// installs. It hurts what touches it by the spin: the damage is the spin's
/// speed over 10, and the toucher is pushed out from the brush's centre.
pub(crate) fn rotating_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if spawnflags(eng, ent) & SF_BRUSH_HURT == 0 {
        return;
    }
    let Some(target) = eng.ent(other) else {
        return;
    };
    if target.takedamage == DAMAGE_NO {
        return;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.dmg = (length_f64(v.avelocity) / 10.0) as f32;
    let dmg = v.dmg;
    hurt_and_push_out(state, actors, eng, ent, other, dmg);
}

/// The end of CFuncRotating::HurtTouch and CPendulum::Touch: `other` takes `dmg` and leaves the
/// brush's centre at that speed, rounded once.
fn hurt_and_push_out(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
    dmg: f32,
) {
    multidamage::take_damage(state, actors, eng, other, ent, ent, dmg, DMG_CRUSH);
    let Some(centre) = eng.ent(ent).map(bmodel_origin) else {
        return;
    };
    if let Some(v) = eng.ent_mut(other) {
        let way = std::array::from_fn(|i| f64::from(v.origin[i]) - centre[i]);
        v.velocity = pathtrack::direction(way).map(|c| (c * f64::from(dmg)) as f32);
    }
}

/// The think of a rotating brush or a pendulum (SetThink).
pub(crate) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let think = state
        .rotating
        .get(&ent)
        .and_then(|r| r.think)
        .or_else(|| state.pendulums.get(&ent).and_then(|p| p.think));
    match think {
        None => {}
        Some(MoverThink::CallUseToggle) => {
            use_entity(
                state,
                actors,
                eng,
                ent,
                Some(ent),
                Some(ent),
                UseType::Toggle,
            );
        }
        Some(MoverThink::SpinUp) => spin_up(state, eng, ent),
        Some(MoverThink::SpinDown) => spin_down(state, eng, ent),
        Some(MoverThink::Rotate) => rotate(eng, ent),
        Some(MoverThink::Swing) => swing(state, eng, ent),
        Some(MoverThink::Stop) => stop(state, eng, ent),
    }
}

/// A pendulum with no distance is left with no row, so its Use and rope do nothing.
pub(crate) fn func_pendulum_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncPendulum);
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let distance = float("distance");
    let damp = last_value(keys, "damp").map_or(0.0, |v| (atof_f64(v) * 0.001) as f32);

    toggle::axis_dir(eng, ent);
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    let (flags, origin, model) = (v.spawnflags, v.origin, v.model.clone());
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = if flags & SF_PENDULUM_PASSABLE != 0 {
            SOLID_NOT
        } else {
            SOLID_BSP
        };
        v.movetype = MOVETYPE_PUSH;
    }
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
    if distance == 0.0 {
        return true;
    }

    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    let speed = v.speed;
    let (angles, movedir) = (v.angles, v.movedir);
    let accel = (f64::from(speed) * f64::from(speed) / (2.0 * f64::from(distance.abs()))) as f32;
    let mut row = Pendulum {
        accel,
        max_speed: speed,
        damp,
        center: add(angles, scale(movedir, distance * 0.5)),
        start: angles,
        ..Pendulum::default()
    };
    if flags & SF_PENDULUM_START_ON != 0 {
        row.think = Some(MoverThink::CallUseToggle);
        let now = eng.time();
        set_nextthink(eng, ent, now + 0.1);
    }
    set_speed(eng, ent, 0.0);
    state.pendulums.insert(ent, row);
    true
}

/// A moving pendulum stops:
/// with auto return it swings back to its start, else it stops where it is.
/// A still one starts to swing.
pub(crate) fn pendulum_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(p) = state.pendulums.get(&ent) else {
        return;
    };
    let (max_speed, start) = (p.max_speed, p.start);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (speed, flags, angles, movedir) = (v.speed, v.spawnflags, v.angles, v.movedir);
    if speed != 0.0 {
        if flags & SF_PENDULUM_AUTO_RETURN != 0 {
            let delta = toggle::axis_delta(flags, angles, start);
            set_avelocity(eng, ent, scale(movedir, max_speed));
            let now = ltime(eng, ent);
            // real_t delta: the sum is double, rounded once.
            let next = f64::from(now) + f64::from(delta) / f64::from(max_speed);
            set_nextthink(eng, ent, next as f32);
            set_think(state, ent, Some(MoverThink::Stop));
        } else {
            set_speed(eng, ent, 0.0);
            set_think(state, ent, None);
            set_avelocity(eng, ent, [0.0; 3]);
        }
    } else {
        let now = ltime(eng, ent);
        set_nextthink(eng, ent, now + 0.1);
        let time = eng.time();
        set_think(state, ent, Some(MoverThink::Swing));
        if let Some(p) = state.pendulums.get_mut(&ent) {
            p.time = time;
            p.damp_speed = max_speed;
        }
    }
}

/// The pendulum is back at its start.
fn stop(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(start) = state.pendulums.get(&ent).map(|p| p.start) else {
        return;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = start;
    }
    set_speed(eng, ent, 0.0);
    set_think(state, ent, None);
    set_avelocity(eng, ent, [0.0; 3]);
}

/// A block restarts the swing's clock.
pub(crate) fn pendulum_blocked(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let time = eng.time();
    if let Some(p) = state.pendulums.get_mut(&ent) {
        p.time = time;
    }
}

/// Each 0.1 s the speed moves by the
/// acceleration toward the centre and is capped at the max speed. The damping
/// then slows it, and it stops at the centre when the damp speed drops below 30.
fn swing(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(p) = state.pendulums.get(&ent) else {
        return;
    };
    let (accel, max_speed, damp, center, last) = (p.accel, p.max_speed, p.damp, p.center, p.time);
    let mut damp_speed = p.damp_speed;
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (flags, angles, movedir, mut speed) = (v.spawnflags, v.angles, v.movedir, v.speed);

    let delta = toggle::axis_delta(flags, angles, center);
    let now = eng.time();
    let dt = now - last;
    if let Some(p) = state.pendulums.get_mut(&ent) {
        p.time = now;
    }
    if delta > 0.0 && accel > 0.0 {
        speed = (f64::from(speed) - f64::from(accel) * f64::from(dt)) as f32;
    } else {
        speed = (f64::from(speed) + f64::from(accel) * f64::from(dt)) as f32;
    }
    if speed > max_speed {
        speed = max_speed;
    } else if speed < -max_speed {
        speed = -max_speed;
    }
    set_speed(eng, ent, speed);
    set_avelocity(eng, ent, scale(movedir, speed));
    let next = ltime(eng, ent) + STEP;
    set_nextthink(eng, ent, next);

    if damp != 0.0 {
        let lost = f64::from(damp) * f64::from(damp_speed) * f64::from(dt);
        damp_speed = (f64::from(damp_speed) - lost) as f32;
        if let Some(p) = state.pendulums.get_mut(&ent) {
            p.damp_speed = damp_speed;
        }
        if damp_speed < 30.0 {
            if let Some(v) = eng.ent_mut(ent) {
                v.angles = center;
            }
            set_speed(eng, ent, 0.0);
            set_think(state, ent, None);
            set_avelocity(eng, ent, [0.0; 3]);
        } else if speed > damp_speed {
            set_speed(eng, ent, damp_speed);
        } else if speed < -damp_speed {
            set_speed(eng, ent, -damp_speed);
        }
    }
}

pub(crate) fn pendulum_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(pendulum) = eng.ent(ent) else {
        return;
    };
    if pendulum.dmg <= 0.0 {
        return;
    }
    let Some(target) = eng.ent(other) else {
        return;
    };
    if target.takedamage == DAMAGE_NO {
        return;
    }
    let damage = F80::from(pendulum.dmg) * pendulum.speed * 0.01;
    let damage = damage.to_f32().abs();
    hurt_and_push_out(state, actors, eng, ent, other, damage);
}

/// The speed is kept in the
/// rendercolor, the sign in red and the magnitude in 4 fraction bits, split over
/// green and blue, so the client can read it without a new field.
fn update_speed(eng: &mut dyn EngineApi, ent: u16, speed: f32) {
    let code = trunc(speed.abs() * 16.0);
    if let Some(v) = eng.ent_mut(ent) {
        v.rendercolor = [
            if speed < 0.0 { 1.0 } else { 0.0 },
            (code >> 8) as f32,
            (code & 0xFF) as f32,
        ];
    }
}

/// A conveyor is a wall with the
/// base velocity flag (unless it is visual only), a speed of 100 by default, and
/// no solid when it is flagged not solid.
pub(crate) fn func_conveyor_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    toggle::set_movedir(eng, ent);
    // CFuncWall::Spawn sets the kind to FuncWall, so the conveyor's kind is set after it.
    if !func_wall_spawn(state, eng, ent, keys) {
        return false;
    }
    state.set_kind(ent, Kind::FuncConveyor);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    let flags = v.spawnflags;
    if flags & SF_CONVEYOR_VISUAL == 0 {
        v.flags |= FL_CONVEYOR;
    }
    if flags & SF_CONVEYOR_NOTSOLID != 0 {
        v.solid = SOLID_NOT;
        v.skin = 0;
    }
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    let speed = v.speed;
    update_speed(eng, ent, speed);
    true
}

/// A use reverses the belt.
pub(crate) fn conveyor_use(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.speed = -v.speed;
    let speed = v.speed;
    update_speed(eng, ent, speed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::double::Double;

    /// An engine whose clock is past 0, as the think timers need.
    fn engine() -> Double {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        eng
    }

    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// A brush at `origin` with the given size, angles and spawnflags, timed at 10.
    fn brush(eng: &mut Double, origin: [f32; 3], size: [f32; 3], flags: i32) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot exists");
        v.origin = origin;
        v.size = size;
        v.ltime = 10.0;
        v.spawnflags = flags;
        e
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn last_sound(eng: &Double) -> (u16, i32, String, f32, f32, i32, i32) {
        eng.sounds.last().expect("a sound").clone()
    }

    fn fan_spawn(
        state: &mut GameState,
        eng: &mut Double,
        flags: i32,
        speed: f32,
        pairs: &[(&str, &str)],
    ) -> u16 {
        let e = brush(eng, [0.0; 3], [16.0; 3], flags);
        eng.ent_mut(e).expect("brush").speed = speed;
        for (key, value) in pairs {
            crate::entvars::apply(eng, e, key, value);
        }
        assert!(func_rotating_spawn(state, eng, e, &kv(pairs)));
        e
    }

    /// A conveyor's speed is 100 by default, and it is in the rendercolor as 1600 = 0x640: green 6,
    /// blue 64. A use reverses it.
    #[test]
    fn a_conveyor_flows_at_its_speed_and_a_use_reverses_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], 0);
        assert!(func_conveyor_spawn(&mut state, &mut eng, e, &kv(&[])));
        let v = eng.ent(e).expect("conveyor");
        assert_eq!(v.speed, 100.0);
        assert_eq!(v.flags & FL_CONVEYOR, FL_CONVEYOR);
        assert_eq!(v.rendercolor, [0.0, 6.0, 64.0]);
        assert_eq!(state.kind(e), Some(Kind::FuncConveyor));

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        let v = eng.ent(e).expect("conveyor");
        assert_eq!(v.speed, -100.0);
        assert_eq!(v.rendercolor, [1.0, 6.0, 64.0]);
    }

    /// A visual conveyor does not carry the base velocity.
    #[test]
    fn a_visual_conveyor_does_not_set_the_base_velocity_flag() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], SF_CONVEYOR_VISUAL);
        assert!(func_conveyor_spawn(&mut state, &mut eng, e, &kv(&[])));
        assert_eq!(eng.ent(e).expect("conveyor").flags & FL_CONVEYOR, 0);
    }

    /// A fan with `fanfriction` 25 gains a quarter of its speed each 0.1 s, and reaches 100 on the
    /// fourth step. Its sounds ramp with its spin (RampPitchVol).
    #[test]
    fn a_fan_spins_up_by_its_friction_each_step_and_down_on_a_second_use() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(
            &mut state,
            &mut eng,
            SF_BRUSH_ACCDCC,
            100.0,
            &[("fanfriction", "25"), ("sounds", "3")],
        );
        assert_eq!(eng.ent(e).expect("fan").movedir, [0.0, 1.0, 0.0]);
        assert_eq!(eng.ent(e).expect("fan").avelocity, [0.0; 3]);

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        let snd = last_sound(&eng);
        assert_eq!(
            (snd.0, snd.1, snd.2.as_str()),
            (e, CHAN_STATIC, "fans/fan3.wav")
        );
        assert_eq!((snd.3, snd.5, snd.6), (0.01, 0, MIN_FANPITCH));
        assert!(near(eng.ent(e).expect("fan").nextthink, 10.1));

        // Step 1: 25 a second, a quiet ramp to a quarter of the volume and pitch 47.
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert!(near(eng.ent(e).expect("fan").avelocity[1], 25.0));
        let snd = last_sound(&eng);
        assert!(near(snd.3, 0.25) && snd.6 == 47 && snd.5 == SND_CHANGE_PITCH | SND_CHANGE_VOL);

        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert!(near(eng.ent(e).expect("fan").avelocity[1], 75.0));

        // Step 4 reaches 100: the fan is at speed, and it sounds at MAX_FANPITCH.
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("fan").avelocity, [0.0, 100.0, 0.0]);
        let snd = last_sound(&eng);
        assert_eq!((snd.3, snd.6), (1.0, MAX_FANPITCH));
        assert!(near(eng.ent(e).expect("fan").nextthink, 20.0));

        // A second use spins it down: 75, 50, 25, 0, and the last step stops the sound.
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert!(near(eng.ent(e).expect("fan").avelocity[1], 75.0));
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("fan").avelocity, [0.0; 3]);
        let snd = last_sound(&eng);
        assert_eq!(
            (snd.1, snd.3, snd.4, snd.5, snd.6),
            (CHAN_STATIC, 0.0, ATTN_NONE, SND_STOP, 99)
        );
    }

    /// A plain brush turns at once on a use, and a use while it turns spins it
    /// down. Its fan sound is the null sound when no `sounds` key is set.
    #[test]
    fn a_plain_brush_turns_at_once_and_a_second_use_stops_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(&mut state, &mut eng, 0, 100.0, &[]);
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        assert_eq!(eng.ent(e).expect("brush").avelocity, [0.0, 100.0, 0.0]);
        let snd = last_sound(&eng);
        assert_eq!(
            (snd.2.as_str(), snd.3, snd.4, snd.5, snd.6),
            ("common/null.wav", 1.0, ATTN_NORM, 0, MAX_FANPITCH)
        );
        assert!(near(eng.ent(e).expect("brush").nextthink, 20.0));

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("brush").avelocity, [0.0; 3]);
    }

    /// A START_ON fan starts its use after its magic 1.5 s.
    #[test]
    fn a_start_on_fan_starts_after_its_magic_delay() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(&mut state, &mut eng, SF_BRUSH_ROTATE_START_ON, 100.0, &[]);
        assert!(near(eng.ent(e).expect("fan").nextthink, 11.5));
        eng.set_time(11.5);
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("fan").avelocity, [0.0, 100.0, 0.0]);
    }

    /// The blocker of a brush takes its dmg. A player with no armor takes all 50 of the crush.
    #[test]
    fn a_blocked_fan_hits_its_blocker_with_its_dmg() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(&mut state, &mut eng, 0, 100.0, &[("dmg", "50")]);
        let other = eng.create_entity().expect("a slot");
        living(&mut eng, other);
        let mut tables = Tables::with_players(&[other]);
        rotating_blocked(&mut state, &mut tables.actors(), &mut eng, e, other);
        assert_eq!(eng.ent(other).expect("blocker").health, 50.0);
    }

    /// A hurt fan hurts what touches it by its spin over 10, and pushes it away from its centre. A
    /// target that takes no damage is left.
    #[test]
    fn a_hurt_fan_hurts_what_touches_it_by_its_spin_and_pushes_it_out() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(&mut state, &mut eng, SF_BRUSH_HURT, 100.0, &[]);
        {
            let v = eng.ent_mut(e).expect("fan");
            v.avelocity = [0.0, 100.0, 0.0];
            v.absmin = [-8.0; 3];
            v.absmax = [8.0; 3];
        }
        let other = eng.create_entity().expect("a slot");
        living(&mut eng, other);
        eng.ent_mut(other).expect("target").origin = [0.0, 30.0, 0.0];
        let mut tables = Tables::with_players(&[other]);
        rotating_touch(&mut state, &mut tables.actors(), &mut eng, e, other);
        assert_eq!(eng.ent(other).expect("target").health, 90.0);
        assert_eq!(eng.ent(other).expect("target").velocity, [0.0, 10.0, 0.0]);

        eng.ent_mut(other).expect("target").takedamage = 0;
        rotating_touch(&mut state, &mut tables.actors(), &mut eng, e, other);
        assert_eq!(eng.ent(other).expect("target").health, 90.0);
    }

    /// The centre of the brush and the direction stay unrounded, and the damage and the velocity
    /// are each rounded once.
    #[test]
    fn a_hurt_fan_rounds_the_push_once() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = fan_spawn(&mut state, &mut eng, SF_BRUSH_HURT, 100.0, &[]);
        let v = eng.ent_mut(e).expect("fan");
        v.avelocity = [171.49, 165.41, 167.48];
        v.absmin = [-7.41, -11.92, 9.26];
        v.size = [40.01, 64.8, 41.1];
        let other = eng.create_entity().expect("a slot");
        living(&mut eng, other);
        eng.ent_mut(other).expect("target").origin = [-62.5, -8.5, 15.4];
        let mut tables = Tables::with_players(&[other]);
        rotating_touch(&mut state, &mut tables.actors(), &mut eng, e, other);
        assert_eq!(eng.ent(e).expect("fan").dmg.to_bits(), 0x41e8_fd49);
        assert_eq!(
            eng.ent(other).expect("target").velocity.map(f32::to_bits),
            [0xc1d5_f6a8, 0xc125_244f, 0xc0a4_3ae5]
        );
    }

    /// The same for a pendulum.
    #[test]
    fn a_pendulum_rounds_the_push_once() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], 0);
        let p = eng.ent_mut(e).expect("pendulum");
        p.dmg = 10.0;
        p.speed = -52.36;
        p.absmin = [16.48, -5.82, -6.36];
        p.size = [51.31, 16.31, 47.67];
        let other = eng.create_entity().expect("a slot");
        living(&mut eng, other);
        eng.ent_mut(other).expect("target").origin = [53.1, 64.9, -0.3];
        let mut tables = Tables::with_players(&[other]);
        pendulum_touch(&mut state, &mut tables.actors(), &mut eng, e, other);
        assert_eq!(
            eng.ent(other).expect("target").velocity.map(f32::to_bits),
            [0x3f5e_d4ba, 0x409e_ee52, 0xbfb4_9cab]
        );
    }

    /// Spawn with a distance of 90 and speed 100: the acceleration is 100 * 100 / (2 * 90), the
    /// centre is 45 along the axis.
    #[test]
    fn a_pendulum_is_set_up_from_its_distance_and_speed() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], 0);
        eng.ent_mut(e).expect("pendulum").speed = 100.0;
        assert!(func_pendulum_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));
        let p = state.pendulums.get(&e).expect("pendulum row");
        assert!(near(p.accel, 100.0 * 100.0 / 180.0));
        assert_eq!(
            (p.max_speed, p.start, p.center),
            (100.0, [0.0; 3], [0.0, 45.0, 0.0])
        );
        assert_eq!(eng.ent(e).expect("pendulum").speed, 0.0);

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        assert!(near(eng.ent(e).expect("pendulum").nextthink, 10.1));
    }

    /// A swing gains its acceleration toward the centre each step; a second use stops it.
    #[test]
    fn a_pendulum_swings_by_its_acceleration_and_a_second_use_stops_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], 0);
        eng.ent_mut(e).expect("pendulum").speed = 100.0;
        assert!(func_pendulum_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );

        // The first step: the angles are 45 short of the centre, so the speed grows.
        eng.set_time(10.1);
        super::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        let speed = eng.ent(e).expect("pendulum").speed;
        assert!(near(speed, 100.0 * 100.0 / 180.0 * 0.1), "speed {speed}");
        assert!(near(eng.ent(e).expect("pendulum").avelocity[1], speed));

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        let v = eng.ent(e).expect("pendulum");
        assert_eq!((v.speed, v.avelocity), (0.0, [0.0; 3]));
        assert_eq!(state.pendulums.get(&e).expect("row").think, None);
    }

    /// A pendulum with no distance has no row, so its use does nothing.
    #[test]
    fn a_pendulum_with_no_distance_does_nothing_on_use() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], 0);
        assert!(func_pendulum_spawn(&mut state, &mut eng, e, &kv(&[])));
        assert!(!state.pendulums.contains_key(&e));
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            Some(e),
            UseType::Toggle,
        );
        assert_eq!(eng.ent(e).expect("pendulum").nextthink, 0.0);
    }

    /// A pendulum's touch crushes a damageable entity and throws it away from the brush origin.
    #[test]
    fn a_pendulum_touch_crushes_and_throws_the_toucher() {
        const SPEED: f32 = 1.0;
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], 0);
        {
            let p = eng.ent_mut(e).expect("pendulum");
            p.dmg = 10.0;
            p.speed = -20.0;
        }
        assert!(func_pendulum_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));

        let p = eng.ent_mut(e).expect("pendulum");
        p.speed = -SPEED;
        p.absmin = [0.0; 3];
        p.size = [0.0; 3];

        let other = eng.create_entity().expect("a slot");
        {
            let p = eng.ent_mut(other).expect("other");
            p.takedamage = 1;
            p.origin = [3.0, 4.0, 0.0];
        }
        pendulum_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            other,
        );
        // dmg * speed * 0.01 is a double rounded once to float.
        let d = (f64::from(10.0 * SPEED) * 0.01) as f32;
        assert_ne!(
            d,
            10.0 * SPEED * 0.01_f32,
            "pick a speed where the roundings differ"
        );
        // The direction (0.6, 0.8) is not rounded before the product.
        let push = |way: f64| (way * (1.0 / 5.0) * f64::from(d)) as f32;
        assert_eq!(
            eng.ent(other).expect("other").velocity,
            [push(3.0), push(4.0), 0.0]
        );
    }

    /// The volume is a tenth of 16 / 30 in double, rounded once. In float steps it is 0x3d5a740f
    /// (RampPitchVol).
    #[test]
    fn a_fans_ramped_volume_is_rounded_once_from_double() {
        let mut state = GameState::default();
        let mut eng = engine();
        let pairs = [("volume", "1"), ("sounds", "3")];
        let e = fan_spawn(&mut state, &mut eng, SF_BRUSH_ACCDCC, 30.0, &pairs);
        eng.ent_mut(e).expect("fan").avelocity = [0.0, 16.0, 0.0];
        ramp_pitch_vol(&state, &mut eng, e);
        assert_eq!(last_sound(&eng).3.to_bits(), 0x3d5a_740e);
    }

    /// With auto return the time back to the start is the angle over the speed in double, added to
    /// ltime and rounded once. In float steps it ends one bit away, at 0x41308888 and 0x41377778
    /// (PendulumUse).
    #[test]
    fn a_pendulums_return_time_is_rounded_once_from_double() {
        for (angle, bits) in [(31.0, 0x4130_8889), (44.0, 0x4137_7777)] {
            let mut state = GameState::default();
            let mut eng = engine();
            let e = brush(&mut eng, [0.0; 3], [8.0; 3], SF_PENDULUM_AUTO_RETURN);
            eng.ent_mut(e).expect("pendulum").speed = 30.0;
            let k = kv(&[("distance", "90")]);
            assert!(func_pendulum_spawn(&mut state, &mut eng, e, &k));
            let v = eng.ent_mut(e).expect("pendulum");
            v.speed = 30.0;
            v.angles = [0.0, angle, 0.0];
            pendulum_use(&mut state, &mut eng, e);
            let next = eng.ent(e).expect("pendulum").nextthink;
            assert_eq!(next.to_bits(), bits, "{angle}");
        }
    }

    /// Each step of a fan is one sum, rounded when it is stored: three steps of 3% of 30 are 2.7,
    /// which rounded products miss by one unit.
    #[test]
    fn a_fan_gains_and_loses_its_speed_in_one_sum() {
        let mut state = GameState::default();
        let mut eng = engine();
        let pairs = [("fanfriction", "3")];
        let e = fan_spawn(&mut state, &mut eng, SF_BRUSH_ACCDCC, 30.0, &pairs);
        for _ in 0..3 {
            spin_up(&mut state, &mut eng, e);
        }
        let turn = |eng: &Double| eng.ent(e).expect("fan").avelocity[1].to_bits();
        assert_eq!(turn(&eng), 0x402c_cccd);
        for _ in 0..2 {
            spin_down(&mut state, &mut eng, e);
        }
        assert_eq!(turn(&eng), 0x3f66_6668);
    }
}
