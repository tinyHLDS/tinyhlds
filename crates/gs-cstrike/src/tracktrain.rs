//! The func_tracktrain (CFuncTrackTrain): a brush that runs along a track of path_track nodes
//! (pathtrack.rs) and plays the train sounds.
//!
//! func_traincontrols (CFuncTrainControls) is here too: it sets a train's controls box.
//!
//! Partial port. Not ported: OverrideReset and NearestPath, which only
//! OverrideReset starts.
//!
//! Use with USE_SET divides by int(m_speed), which faults in the original when it is 0.
//! Tinyhlds takes a zero m_speed as a zero quotient.

use crate::actors::Actors;
use gs_bsp::mathlib::vector_angles;
use gs_bsp::x87::F80;
use gs_hooks::surface::{EngineApi, EntField, EntVars};

use crate::combat::multidamage;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_STATIC, DMG_CRUSH, FL_ALWAYSTHINK, FL_ONGROUND, MOVETYPE_NONE,
    MOVETYPE_PUSH, PITCH_NORM, SND_CHANGE_PITCH, SND_CHANGE_VOL, SOLID_BSP, SOLID_NOT,
};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, pop_name};
use crate::kind::{should_toggle, Kind, UseType};
use crate::pathtrack::{self, dot, SF_PATH_DISABLE_TRAIN, SF_PATH_FIREONCE};
use crate::plats;
use crate::trigger::last_value;

/// The spawnflags of a func_tracktrain.
const SF_TRACKTRAIN_NOPITCH: i32 = 1 << 0;
const SF_TRACKTRAIN_NOCONTROL: i32 = 1 << 1;
const SF_TRACKTRAIN_FORWARDONLY: i32 = 1 << 2;
const SF_TRACKTRAIN_PASSABLE: i32 = 1 << 3;
/// The pitch range of the train sound, and the speed it reaches the top at.
const TRAIN_STARTPITCH: f64 = 60.0;
const TRAIN_MAXPITCH: f64 = 200.0;
const TRAIN_MAXSPEED: f64 = 1000.0;
/// The speed a train with no speed key runs at (CFuncTrackTrain::Spawn).
const DEFAULT_SPEED: f32 = 165.0;

/// The think a train has set (SetThink).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrainThink {
    Find,
    Next,
    DeadEnd,
}

/// The fields a func_tracktrain keeps (CFuncTrackTrain).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct TrackTrain {
    /// m_ppath: the node the train is on or has last passed.
    pub(crate) path: Option<u16>,
    /// m_length: the wheel base, the distance the train looks ahead to set its angles.
    pub(crate) length: f32,
    /// m_height: how far the train's origin is above its track.
    pub(crate) height: f32,
    /// m_speed: the speed a Use runs the train at.
    pub(crate) base_speed: f32,
    /// m_dir: the direction a Use runs the train in, 1 or -1.
    pub(crate) dir: f32,
    /// m_startSpeed: the speed the train starts at when it finds its track.
    pub(crate) start_speed: f32,
    /// m_controlMins and m_controlMaxs: the box of the controls, in local space.
    pub(crate) control_mins: [f32; 3],
    pub(crate) control_maxs: [f32; 3],
    /// m_sounds: the sound set, 1 to 6, or 0 for none.
    pub(crate) sounds: i32,
    /// m_flVolume: the volume of the train sounds.
    pub(crate) volume: f32,
    /// m_flBank: how far the train banks into a turn.
    pub(crate) bank: f32,
    /// m_oldSpeed: the speed the train had when it stopped at a dead end.
    pub(crate) old_speed: f32,
    /// m_soundPlaying: the looping sound is on.
    pub(crate) sound_playing: bool,
    /// The think the train has set, if any.
    pub(crate) think: Option<TrainThink>,
}

/// The train `ent` is, when it is a func_tracktrain.
pub(crate) fn instance(state: &GameState, ent: u16) -> Option<u16> {
    Some(ent).filter(|e| state.trains.contains_key(e))
}

fn pos(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    eng.ent(ent).map_or([0.0; 3], |v| v.origin)
}

fn ltime(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.ltime)
}

fn set_speed(eng: &mut dyn EngineApi, ent: u16, to: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = to;
    }
}

fn set_velocity(eng: &mut dyn EngineApi, ent: u16, to: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = to;
    }
}

fn set_avelocity(eng: &mut dyn EngineApi, ent: u16, to: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.avelocity = to;
    }
}

fn set_think(state: &mut GameState, ent: u16, think: Option<TrainThink>) {
    if let Some(row) = state.trains.get_mut(&ent) {
        row.think = think;
    }
}

pub(crate) fn next_think(eng: &mut dyn EngineApi, ent: u16, at: f32, always: bool) {
    if let Some(v) = eng.ent_mut(ent) {
        if always {
            v.flags |= FL_ALWAYSTHINK;
        } else {
            v.flags &= !FL_ALWAYSTHINK;
        }
        v.nextthink = at;
    }
}

pub(crate) fn angle_mod(a: f32) -> f64 {
    let a = f64::from(a);
    if a < 0.0 {
        a + 360.0 * f64::from((a / 360.0) as i32 + 1)
    } else if a >= 360.0 {
        a - 360.0 * f64::from((a / 360.0) as i32)
    } else {
        a
    }
}

/// `value` turned toward `target` by `speed` at most, rounded as UTIL_AngleDistance takes it.
fn approach_angle(target: f32, value: f32, speed: f32) -> f32 {
    let (target, value) = (angle_mod(target), angle_mod(value));
    let speed = f64::from(speed).abs();
    let delta = turn(target - value);
    let to = if delta > speed {
        value + speed
    } else if delta < -speed {
        value - speed
    } else {
        target
    };
    to as f32
}

/// The turn `delta` the short way round, when it is not more than one circle off.
fn turn(delta: f64) -> f64 {
    if delta < -180.0 {
        delta + 360.0
    } else if delta > 180.0 {
        delta - 360.0
    } else {
        delta
    }
}

pub(crate) fn angle_distance(next: f32, cur: f32) -> f64 {
    turn(f64::from(next) - f64::from(cur))
}

pub(crate) fn fixup_angle(mut a: f64) -> f32 {
    while a < 0.0 {
        a += 360.0;
    }
    while a > 360.0 {
        a -= 360.0;
    }
    a as f32
}

pub(crate) fn fixup_angles(v: &mut [f32; 3]) {
    for a in v.iter_mut() {
        *a = fixup_angle(f64::from(*a));
    }
}

/// The train's own keys. The engine's keys (speed, target, spawnflags) are applied
/// to the entity before the class sees them.
fn key_values(keys: &Keys) -> TrackTrain {
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    TrackTrain {
        length: float("wheels"),
        height: float("height"),
        start_speed: float("startspeed"),
        sounds: last_value(keys, "sounds").map_or(0, atoi),
        // The key is a whole number of tenths, kept within 0 and 1.
        volume: last_value(keys, "volume").map_or(0.0, |s| {
            (f64::from(atoi(s)) * f64::from(0.1_f32)).clamp(0.0, 1.0) as f32
        }),
        bank: float("bank"),
        ..TrackTrain::default()
    }
}

pub(crate) fn func_tracktrain_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncTrackTrain);
    let mut row = key_values(keys);
    let Some((speed, flags)) = eng.ent(ent).map(|v| (v.speed, v.spawnflags)) else {
        return false;
    };
    row.base_speed = if speed == 0.0 { DEFAULT_SPEED } else { speed };
    row.dir = 1.0;
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = 0.0;
        v.velocity = [0.0; 3];
        v.avelocity = [0.0; 3];
        v.impulse = row.base_speed as i32;
        v.solid = if flags & SF_TRACKTRAIN_PASSABLE != 0 {
            SOLID_NOT
        } else {
            SOLID_BSP
        };
        v.movetype = MOVETYPE_PUSH;
    }
    let Some(model) = eng.ent(ent).map(|v| v.model.clone()) else {
        return false;
    };
    eng.set_model(ent, &model);
    let Some((mins, maxs, origin)) = eng.ent(ent).map(|v| (v.mins, v.maxs, v.origin)) else {
        return false;
    };
    eng.set_size(ent, mins, maxs);
    eng.set_origin(ent, origin);
    row.control_mins = mins;
    row.control_maxs = maxs;
    row.control_maxs[2] += 72.0;
    if let Some(v) = eng.ent_mut(ent) {
        v.oldorigin = origin;
    }
    // The train starts on the next frame, so its targets have spawned and activated.
    let now = ltime(eng, ent);
    next_think(eng, ent, now + 0.1, false);
    row.think = Some(TrainThink::Find);
    precache(&mut row, eng, ent);
    state.trains.insert(ent, row);
    true
}

fn precache(row: &mut TrackTrain, eng: &mut dyn EngineApi, ent: u16) {
    if row.volume == 0.0 {
        row.volume = 1.0;
    }
    let noise = match row.sounds {
        1 => "plats/ttrain1.wav",
        2 => "plats/ttrain2.wav",
        3 => "plats/ttrain3.wav",
        4 => "plats/ttrain4.wav",
        5 => "plats/ttrain6.wav",
        6 => "plats/ttrain7.wav",
        _ => "",
    };
    if !noise.is_empty() {
        eng.precache_sound(noise);
    }
    // pev->noise: the looping sound, empty for none.
    if let Some(v) = eng.ent_mut(ent) {
        v.noise = noise.to_string();
    }
    eng.precache_sound("plats/ttrain_brake1.wav");
    eng.precache_sound("plats/ttrain_start1.wav");
    eng.precache_event(1, "events/train.sc");
}

/// The train stops, is put back at its placed origin, and Find runs 0.1 s after ltime. The
/// two ALERT lines (the M_speed print and the no-target warning) are not ported.
pub(crate) fn tracktrain_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.trains.get_mut(&ent) else {
        return;
    };
    set_speed(eng, ent, 0.0);
    set_velocity(eng, ent, [0.0; 3]);
    set_avelocity(eng, ent, [0.0; 3]);
    row.dir = 1.0;
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.impulse = row.base_speed as i32;
    let placed = v.oldorigin;
    eng.set_origin(ent, placed);
    let now = ltime(eng, ent);
    next_think(eng, ent, now + 0.1, false);
    set_think(state, ent, Some(TrainThink::Find));
}

/// Finds the path_track named by the train's target, and puts the train on it.
fn find(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let found = eng
        .ent(ent)
        .map(|v| v.target.clone())
        .and_then(|t| eng.find_entity_by_string(None, EntField::TargetName, &t));
    let path = pathtrack::instance(state, found);
    if let Some(row) = state.trains.get_mut(&ent) {
        row.path = path;
    }
    let Some(node) = path else {
        return;
    };
    let Some(row) = state.trains.get(&ent) else {
        return;
    };
    let (height, wheels, start_speed) = (row.height, row.length, row.start_speed);
    let flags = eng.ent(ent).map_or(0, |v| v.spawnflags);

    let mut next_pos = pos(eng, node);
    let mut look = next_pos;
    let z = f64::from(next_pos[2]) + f64::from(height);
    next_pos[2] = z as f32;
    look[2] = (z - f64::from(height)) as f32;
    pathtrack::look_ahead(state, eng, node, &mut look, wheels, false);

    let mut angles = vector_angles(raised_from(look, height, next_pos));
    // The train actually points west.
    angles[1] += 180.0;
    if flags & SF_TRACKTRAIN_NOPITCH != 0 {
        angles[0] = 0.0;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
    }
    eng.set_origin(ent, next_pos);
    let now = ltime(eng, ent);
    next_think(eng, ent, now + 0.1, false);
    set_think(state, ent, Some(TrainThink::Next));
    set_speed(eng, ent, start_speed);
    update_sound(state, eng, ent);
}

/// `to`, put `height` higher, less `from`: the sum is not rounded on its way.
pub(crate) fn raised_from(to: [f32; 3], height: f32, from: [f32; 3]) -> [f32; 3] {
    let z = f64::from(to[2]) + f64::from(height) - f64::from(from[2]);
    [to[0] - from[0], to[1] - from[1], z as f32]
}

/// The loop stops by the sound message, which reaches every player, and not by the event.
fn stop_sound(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.trains.get_mut(&ent) else {
        return;
    };
    if row.sound_playing && eng.ent(ent).is_some_and(|v| !v.noise.is_empty()) {
        plats::with_noises(eng, ent, |eng, noise, _| {
            plats::stop(eng, ent, CHAN_STATIC, noise)
        });
        plats::emit(eng, ent, CHAN_ITEM, "plats/ttrain_brake1.wav", row.volume);
    }
    row.sound_playing = false;
}

/// A loop that is set to pitch 100 plays past its end on the client, so it gets 99.
fn update_sound(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some((speed, silent)) = eng.ent(ent).map(|v| (v.speed, v.noise.is_empty())) else {
        return;
    };
    let Some(row) = state.trains.get_mut(&ent) else {
        return;
    };
    if silent {
        return;
    }
    let range = TRAIN_MAXPITCH - TRAIN_STARTPITCH;
    let pitch = f64::from(speed).abs() * range / TRAIN_MAXSPEED + TRAIN_STARTPITCH;
    let pitch = match pitch.min(TRAIN_MAXPITCH) as i32 {
        PITCH_NORM => PITCH_NORM - 1,
        pitch => pitch,
    };
    let volume = row.volume;
    let flags = if row.sound_playing {
        SND_CHANGE_PITCH | SND_CHANGE_VOL
    } else {
        plats::emit(eng, ent, CHAN_ITEM, "plats/ttrain_start1.wav", volume);
        row.sound_playing = true;
        0
    };
    plats::with_noises(eng, ent, |eng, noise, _| {
        eng.emit_sound(ent, CHAN_STATIC, noise, volume, ATTN_NORM, flags, pitch)
    });
}

/// Moves the train's velocity toward the node it looks ahead to, sets its turn, and
/// passes a node when it reaches one. At a dead end it stops, and thinks DeadEnd later.
fn next(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    let Some(row) = state.trains.get(&ent) else {
        return;
    };
    let (path, height, wheels) = (row.path, row.height, row.length);
    if speed == 0.0 {
        stop_sound(state, eng, ent);
        return;
    }
    let Some(path) = path else {
        stop_sound(state, eng, ent);
        return;
    };

    update_sound(state, eng, ent);

    let origin = pos(eng, ent);
    let mut next_pos = origin;
    next_pos[2] -= height;
    let ahead = (F80::from(speed) * F80::from(0.1_f64)).to_f32();
    let pnext = pathtrack::look_ahead(state, eng, path, &mut next_pos, ahead, true);
    let z = f64::from(next_pos[2]) + f64::from(height);
    let per_second = |to: f64, from: f32| ((to - f64::from(from)) * 10.0) as f32;
    let velocity = [
        per_second(f64::from(next_pos[0]), origin[0]),
        per_second(f64::from(next_pos[1]), origin[1]),
        per_second(z, origin[2]),
    ];
    next_pos[2] = z as f32;
    set_velocity(eng, ent, velocity);

    let mut next_front = origin;
    next_front[2] -= height;
    let front_dist = if wheels > 0.0 { wheels } else { 100.0 };
    pathtrack::look_ahead(state, eng, path, &mut next_front, front_dist, false);

    let delta = raised_from(next_front, height, origin);
    let [pitch, yaw, roll] = vector_angles(delta).map(f64::from);
    // The train actually points west.
    let mut angles = [pitch, yaw + 180.0, roll].map(fixup_angle);

    let mut own = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    fixup_angles(&mut own);
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = own;
    }
    if pnext.is_none() || (delta[0] == 0.0 && delta[1] == 0.0) {
        angles = own;
    }

    let flags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    // vx is rounded when it waits for vy, which is not.
    let vx = if flags & SF_TRACKTRAIN_NOPITCH == 0 {
        angle_distance(angles[0], own[0]) as f32
    } else {
        0.0
    };
    let vy = angle_distance(angles[1], own[1]) * 10.0;
    let mut avel = eng.ent(ent).map_or([0.0; 3], |v| v.avelocity);
    avel[1] = vy as f32;
    avel[0] = vx * 10.0;
    let bank = state.trains.get(&ent).map_or(0.0, |r| r.bank);
    let roll = |to: f32, speed: f32| angle_distance(approach_angle(to, own[2], speed), own[2]);
    if bank != 0.0 {
        avel[2] = if vy < -5.0 {
            roll(-bank, bank * 2.0) as f32
        } else if vy > 5.0 {
            roll(bank, bank * 2.0) as f32
        } else {
            (roll(0.0, bank * 4.0) * 4.0) as f32
        };
    }
    set_avelocity(eng, ent, avel);

    if let Some(pnext) = pnext {
        if pnext != path {
            let pfire = if speed >= 0.0 { pnext } else { path };
            if let Some(row) = state.trains.get_mut(&ent) {
                row.path = Some(pnext);
            }
            pass_node(state, actors, eng, ent, pfire);
        }
        set_think(state, ent, Some(TrainThink::Next));
        let now = ltime(eng, ent);
        next_think(eng, ent, now + 0.5, true);
    } else {
        stop_sound(state, eng, ent);
        let velocity = pathtrack::unrounded(next_pos, origin);
        set_velocity(eng, ent, velocity.map(|c| c as f32));
        set_avelocity(eng, ent, [0.0; 3]);

        let distance = crate::toggle::length_f64(velocity);
        if let Some(row) = state.trains.get_mut(&ent) {
            row.old_speed = speed;
        }
        set_speed(eng, ent, 0.0);

        // Move on to the dead end.
        if distance > 0.0 {
            let speed = f64::from(speed);
            let rounded = |c: f64| f64::from(c as f32);
            let velocity = velocity.map(|c| (rounded(c) * (speed / distance)) as f32);
            set_velocity(eng, ent, velocity);
            set_think(state, ent, Some(TrainThink::DeadEnd));
            let at = f64::from(ltime(eng, ent)) + distance / speed;
            next_think(eng, ent, at as f32, false);
        } else {
            dead_end(state, actors, eng, ent);
        }
    }
}

/// Fires the string entvars field `field` of path node `node`. False when it is empty, or `node`
/// is not a path node.
fn fire_node(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    node: u16,
    field: fn(&EntVars) -> &String,
) -> bool {
    let mut name = pop_name(&mut state.names);
    if state.paths.contains_key(&node) {
        if let Some(v) = eng.ent(node) {
            name.push_str(field(v));
        }
    }
    let fires = !name.is_empty();
    if fires {
        let (by, how) = (Some(ent), UseType::Toggle);
        fire_targets(state, actors, eng, &name, by, by, how);
    }
    state.give_name(name);
    fires
}

/// The pass of path node `pfire` in Next: it fires the node's message, and a train under no control
/// takes the node's speed.
fn pass_node(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    pfire: u16,
) {
    let fire_flags = eng.ent(pfire).map_or(0, |v| v.spawnflags);
    if fire_node(state, actors, eng, ent, pfire, |v| &v.message)
        && fire_flags & SF_PATH_FIREONCE != 0
    {
        if let Some(v) = eng.ent_mut(pfire) {
            v.message.clear();
        }
    }
    if fire_flags & SF_PATH_DISABLE_TRAIN != 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags |= SF_TRACKTRAIN_NOCONTROL;
        }
    }
    let own_flags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    if own_flags & SF_TRACKTRAIN_NOCONTROL != 0 {
        // A node speed of 0 is uninitialised, so it is not copied.
        let node_speed = eng.ent(pfire).map_or(0.0, |v| v.speed);
        if node_speed != 0.0 {
            set_speed(eng, ent, node_speed);
        }
    }
}

/// Walks on to the last node of the track in the direction the train was going,
/// and fires that node's netname.
fn dead_end(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.trains.get(&ent) else {
        return;
    };
    let (path, old_speed) = (row.path, row.old_speed);
    let mut track = path;
    if let Some(start) = path {
        let mut t = start;
        if old_speed < 0.0 {
            while let Some(n) =
                pathtrack::valid_path(eng, pathtrack::get_previous(state, eng, t), true)
            {
                t = n;
            }
        } else {
            while let Some(n) = pathtrack::valid_path(eng, pathtrack::get_next(state, eng, t), true)
            {
                t = n;
            }
        }
        track = Some(t);
    }
    set_velocity(eng, ent, [0.0; 3]);
    set_avelocity(eng, ent, [0.0; 3]);

    if let Some(node) = track {
        fire_node(state, actors, eng, ent, node, |v| &v.netname);
    }
}

/// A toggle or on/off starts the train at its base speed, or stops it. USE_SET sets
/// the speed a quarter step from its current fraction of the base speed, by the value.
pub(crate) fn tracktrain_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(row) = state.trains.get(&ent) else {
        return;
    };
    let (base, dir, forward_only) = (
        row.base_speed,
        row.dir,
        eng.ent(ent)
            .is_some_and(|v| v.spawnflags & SF_TRACKTRAIN_FORWARDONLY != 0),
    );
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    match use_type {
        UseType::Set(value) => {
            // int(speed * 4) / int(m_speed), as the original divides; a zero base is a zero
            // quotient.
            let quotient = if base as i32 == 0 {
                0
            } else {
                ((speed * 4.0) as i32) / (base as i32)
            };
            // real_t delta stays double until m_speed * delta is stored.
            let mut delta = f64::from(quotient) * 0.25 + 0.25 * f64::from(value);
            delta = delta.clamp(-1.0, 1.0);
            if forward_only && delta < 0.0 {
                delta = 0.0;
            }
            set_speed(eng, ent, (f64::from(base) * delta) as f32);
            next(state, actors, eng, ent);
        }
        _ => {
            if !should_toggle(use_type, speed != 0.0) {
                return;
            }
            if speed == 0.0 {
                set_speed(eng, ent, base * dir);
                next(state, actors, eng, ent);
            } else {
                set_speed(eng, ent, 0.0);
                set_velocity(eng, ent, [0.0; 3]);
                set_avelocity(eng, ent, [0.0; 3]);
                stop_sound(state, eng, ent);
                set_think(state, ent, None);
            }
        }
    }
}

/// The blocker on the train is carried by it. Anything else is pushed away at the
/// train's dmg and takes it as damage.
pub(crate) fn tracktrain_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    pusher: u16,
    other: u16,
) {
    if !state.trains.contains_key(&pusher) {
        return;
    }
    let Some((speed, dmg, origin)) = eng.ent(pusher).map(|v| (v.speed, v.dmg, v.origin)) else {
        return;
    };
    let Some(v) = eng.ent_mut(other) else {
        return;
    };
    if v.flags & FL_ONGROUND != 0 && v.groundentity == Some(pusher) {
        if v.velocity[2] == 0.0 {
            v.velocity[2] = speed.abs().min(50.0);
        }
        return;
    }
    let away = pathtrack::unrounded(v.origin, origin);
    v.velocity = pathtrack::along([0.0; 3], pathtrack::direction(away), f64::from(dmg));
    plats::blocked_line(state, eng, pusher, other);
    if dmg > 0.0 {
        multidamage::take_damage(state, actors, eng, other, pusher, pusher, dmg, DMG_CRUSH);
    }
}

/// `test` stands in the train's controls box, in the train's local space. Any other entity takes
/// CBaseEntity::OnControls, which is FALSE.
pub(crate) fn on_controls(state: &GameState, eng: &dyn EngineApi, ent: u16, test: u16) -> bool {
    let Some(row) = state.trains.get(&ent) else {
        return false;
    };
    let test_origin = eng.ent(test).map_or([0.0; 3], |v| v.origin);
    let Some((flags, origin, angles)) = eng.ent(ent).map(|v| (v.spawnflags, v.origin, v.angles))
    else {
        return false;
    };
    if flags & SF_TRACKTRAIN_NOCONTROL != 0 {
        return false;
    }
    let offset = pathtrack::sub(test_origin, origin);
    let [forward, right, up] = crate::make_vectors(angles);
    let local = [dot(offset, forward), -dot(offset, right), dot(offset, up)];
    local
        .iter()
        .zip(&row.control_mins)
        .zip(&row.control_maxs)
        .all(|((l, lo), hi)| *l >= f64::from(*lo) && *l <= f64::from(*hi))
}

/// The think of a train, by the think it has set.
pub(crate) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.trains.get(&ent).and_then(|r| r.think) {
        None => {}
        Some(TrainThink::Find) => find(state, eng, ent),
        Some(TrainThink::Next) => next(state, actors, eng, ent),
        Some(TrainThink::DeadEnd) => dead_end(state, actors, eng, ent),
    }
}

/// The controls box, moved by the offset of the controls from the train's spawn origin.
fn set_controls(state: &mut GameState, eng: &dyn EngineApi, ent: u16, controls: u16) {
    let Some((origin, mins, maxs)) = eng.ent(controls).map(|v| (v.origin, v.mins, v.maxs)) else {
        return;
    };
    let placed = eng.ent(ent).map_or([0.0; 3], |v| v.oldorigin);
    let Some(row) = state.trains.get_mut(&ent) else {
        return;
    };
    let offset = pathtrack::unrounded(origin, placed);
    row.control_mins = pathtrack::along(mins, offset, 1.0);
    row.control_maxs = pathtrack::along(maxs, offset, 1.0);
}

/// The controls find their train on the first think, at once.
pub(crate) fn func_traincontrols_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    state.set_kind(ent, Kind::FuncTrainControls);
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    let Some((mins, maxs, origin)) = eng.ent(ent).map(|v| (v.mins, v.maxs, v.origin)) else {
        return false;
    };
    eng.set_size(ent, mins, maxs);
    eng.set_origin(ent, origin);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now;
    }
    true
}

/// The first func_tracktrain its target names takes its box as the controls,
/// and the controls entity is removed. With no such train it stays, and does
/// not think again.
pub(crate) fn train_controls_find(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let mut train = None;
    while let Some(found) = eng.find_entity_by_string(train, EntField::TargetName, &target) {
        train = Some(found);
        if eng
            .ent(found)
            .is_some_and(|v| v.classname == "func_tracktrain")
        {
            break;
        }
    }
    let Some(train) = train.filter(|&t| t != 0) else {
        return;
    };
    // The loop ends with a train or with none found after the last match.
    if !eng
        .ent(train)
        .is_some_and(|v| v.classname == "func_tracktrain")
    {
        return;
    }
    set_controls(state, eng, train, ent);
    crate::fire::util_remove(state, eng, ent);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::fire::use_entity;

    fn engine() -> Double {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        eng
    }

    /// A path_track named `name` at `origin` that targets `target`.
    fn node(
        state: &mut GameState,
        eng: &mut Double,
        name: &str,
        origin: [f32; 3],
        target: &str,
    ) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot exists");
        v.origin = origin;
        v.targetname = name.to_string();
        v.target = target.to_string();
        assert!(pathtrack::path_track_spawn(state, eng, e, &[]));
        e
    }

    /// The track a -> b -> c on the x axis, linked.
    fn track(state: &mut GameState, eng: &mut Double) -> [u16; 3] {
        let a = node(state, eng, "a", [0.0; 3], "b");
        let b = node(state, eng, "b", [100.0, 0.0, 0.0], "c");
        let c = node(state, eng, "c", [200.0, 0.0, 0.0], "");
        pathtrack::activate_all(state, eng);
        [a, b, c]
    }

    /// A train that targets `a`, with base speed `speed` and start speed `start`.
    /// It is spawned away from the track, so Find has to move it.
    fn train(state: &mut GameState, eng: &mut Double, speed: f32, start: f32) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot exists");
        v.target = "a".to_string();
        v.speed = speed;
        v.origin = [50.0, 30.0, 0.0];
        let keys = vec![("startspeed".to_string(), start.to_string())];
        assert!(func_tracktrain_spawn(state, eng, e, &keys));
        e
    }

    #[test]
    fn a_spawned_train_finds_its_start_node_and_thinks_next_in_a_tenth_of_a_second() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [a, _, _] = track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 100.0);
        let ltime = eng.ent(t).unwrap().ltime;

        assert_eq!(state.trains[&t].think, Some(TrainThink::Find));
        assert!((eng.ent(t).unwrap().nextthink - (ltime + 0.1)).abs() < 1e-4);

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );

        assert_eq!(state.trains[&t].path, Some(a));
        assert_eq!(eng.ent(t).unwrap().origin, [0.0, 0.0, 0.0]);
        assert_eq!(eng.ent(t).unwrap().speed, 100.0);
        assert_eq!(state.trains[&t].think, Some(TrainThink::Next));
    }

    /// CFuncTrackTrain::Blocked: what stands in the way is pushed off at the train's dmg and takes
    /// that damage; a rider on the train is not hurt.
    #[test]
    fn a_blocker_is_pushed_away_and_hurt_by_the_trains_dmg() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 100.0);
        let v = eng.ent_mut(t).expect("the train");
        (v.dmg, v.speed) = (20.0, 100.0);
        let origin = eng.ent(t).expect("the train").origin;
        let mut tables = crate::actors::Tables::with_players(&[5, 6]);
        for e in [5, 6] {
            crate::actors::living(&mut eng, e);
            let v = eng.ent_mut(e).expect("a player");
            v.origin = [origin[0] + 10.0, origin[1], origin[2]];
            v.velocity = [0.0; 3];
        }
        let rider = eng.ent_mut(6).expect("a player");
        rider.flags |= FL_ONGROUND;
        rider.groundentity = Some(t);

        let before = eng.ent(5).expect("a player").health;
        tracktrain_blocked(&mut state, &mut tables.actors(), &mut eng, t, 5);
        tracktrain_blocked(&mut state, &mut tables.actors(), &mut eng, t, 6);

        let hit = eng.ent(5).expect("a player");
        assert_eq!(hit.velocity, [20.0, 0.0, 0.0]);
        assert!(hit.health < before, "{} of {before}", hit.health);
        let rider = eng.ent(6).expect("a player");
        assert_eq!(rider.velocity, [0.0, 0.0, 50.0]);
        assert_eq!(rider.health, before);
    }

    /// The moving loop starts with the key's volume, at most 1, and is never set to pitch 100,
    /// which the client takes as the end of the pitch change.
    #[test]
    fn the_train_loop_has_the_clamped_volume_and_skips_pitch_100() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(t).expect("the slot exists");
        v.target = "a".to_string();
        let keys = vec![
            ("sounds".to_string(), "1".to_string()),
            ("volume".to_string(), "25".to_string()),
        ];
        assert!(func_tracktrain_spawn(&mut state, &mut eng, t, &keys));
        // 60 + 140 * 286 / 1000 is 100.04.
        eng.ent_mut(t).expect("the train").speed = 286.0;
        update_sound(&mut state, &mut eng, t);
        let (_, channel, _, volume, _, _, pitch) = eng.sounds.last().expect("a loop");
        assert_eq!((*channel, *volume, *pitch), (CHAN_STATIC, 1.0, 99));
    }

    #[test]
    fn next_moves_toward_the_next_node_at_its_speed() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 100.0);
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );

        // A tenth of a second at 100 is 10 units toward b, so 100 units a second.
        let v = eng.ent(t).unwrap();
        assert!((v.velocity[0] - 100.0).abs() < 1e-3);
        assert!(v.velocity[1].abs() < 1e-3 && v.velocity[2].abs() < 1e-3);
        let ltime = v.ltime;
        assert!((v.nextthink - (ltime + 0.5)).abs() < 1e-4);
        assert_eq!(state.trains[&t].think, Some(TrainThink::Next));
    }

    #[test]
    fn the_train_stops_at_the_dead_end_of_its_track() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [_, _, c] = track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 100.0);
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );

        let mut steps = 0;
        while eng.ent(t).unwrap().speed != 0.0 && steps < 200 {
            think(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                t,
            );
            // The engine moves the train by its velocity over the 0.1 s step.
            let v = eng.ent_mut(t).unwrap();
            v.origin = pathtrack::add(v.origin, pathtrack::scale(v.velocity, 0.1));
            steps += 1;
        }
        assert!(steps < 200, "the train never stopped");
        assert_eq!(state.trains[&t].path, Some(c));
        assert_eq!(eng.ent(t).unwrap().origin, [200.0, 0.0, 0.0]);

        let v = eng.ent(t).unwrap();
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.avelocity, [0.0; 3]);
        assert_eq!(state.trains[&t].old_speed, 100.0);
    }

    #[test]
    fn controls_use_the_engine_float_angle_vectors() {
        let mut state = GameState::default();
        let mut eng = engine();
        let train = eng.create_entity().expect("a slot");
        let test = eng.create_entity().expect("a slot");
        eng.ent_mut(train).unwrap().angles = [12.34567, 98.76543, -43.21098];
        eng.ent_mut(test).unwrap().origin = [100.0, 200.0, -300.0];
        state.trains.insert(
            train,
            TrackTrain {
                // The floats around the three local components under engine AngleVectors, so
                // the game-visible decision catches a math change.
                control_mins: [1131567473, 1117743291, 3280525859].map(f32::from_bits),
                control_maxs: [1131567475, 1117743293, 3280525857].map(f32::from_bits),
                ..TrackTrain::default()
            },
        );

        assert!(on_controls(&state, &eng, train, test));
    }

    #[test]
    fn use_starts_the_train_and_use_off_stops_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 0.0);
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );
        assert_eq!(eng.ent(t).unwrap().speed, 0.0);

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
            None,
            Some(t),
            UseType::Toggle,
        );
        assert_eq!(eng.ent(t).unwrap().speed, 100.0);
        assert!((eng.ent(t).unwrap().velocity[0] - 100.0).abs() < 1e-3);

        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
            None,
            Some(t),
            UseType::Off,
        );
        let v = eng.ent(t).unwrap();
        assert_eq!(v.speed, 0.0);
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(state.trains[&t].think, None);
    }

    /// CleanUpMap's restart of a moved train: it is put back at its placed origin, stopped, with
    /// its map speed as impulse, and Find runs 0.1 s on.
    #[test]
    fn a_moved_train_is_back_at_its_placed_origin_after_the_round_restart() {
        let mut state = GameState::default();
        let mut eng = engine();
        let t = train(&mut state, &mut eng, 200.0, 50.0);
        eng.ent_mut(t).expect("an edict").classname = "func_tracktrain".into();
        let v = eng.ent_mut(t).expect("an edict");
        v.origin = [300.0, 0.0, 0.0];
        v.speed = 120.0;
        v.velocity = [5.0, 0.0, 0.0];
        v.avelocity = [1.0, 0.0, 0.0];
        v.impulse = 0;
        v.ltime = 10.0;

        crate::multiplay::cleanup::clean_up_map(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            0,
        );

        let v = eng.ent(t).expect("an edict");
        assert_eq!(v.origin, [50.0, 30.0, 0.0]);
        assert_eq!(v.speed, 0.0);
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.avelocity, [0.0; 3]);
        assert_eq!(v.impulse, 200);
        assert!((v.nextthink - 10.1).abs() < 1e-4, "next {}", v.nextthink);
        assert_eq!(state.trains[&t].think, Some(TrainThink::Find));
    }

    /// The controls' step is double and the new speed is rounded once: at 12.5 of 50 a value of 0.2
    /// gives 15. In float steps it is 15.000001 (Use).
    #[test]
    fn the_controls_set_a_speed_rounded_once_from_double() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 50.0, 12.5);
        let mut tables = crate::actors::Tables::with_players(&[]);
        think(&mut state, &mut tables.actors(), &mut eng, t);
        let set = UseType::Set(0.2);
        use_entity(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            t,
            None,
            Some(t),
            set,
        );
        assert_eq!(eng.ent(t).unwrap().speed, 15.0);
    }

    /// The distance of a step is speed * 0.1 in double, so at 13 the train moves at 13. In float it
    /// moves at 13.000001 (Next).
    #[test]
    fn next_looks_ahead_by_a_double_tenth_of_the_speed() {
        let mut state = GameState::default();
        let mut eng = engine();
        track(&mut state, &mut eng);
        let t = train(&mut state, &mut eng, 100.0, 13.0);
        let mut tables = crate::actors::Tables::with_players(&[]);
        think(&mut state, &mut tables.actors(), &mut eng, t);
        think(&mut state, &mut tables.actors(), &mut eng, t);
        assert_eq!(eng.ent(t).unwrap().velocity, [13.0, 0.0, 0.0]);
    }
}
