//! The func_vehicle (CFuncVehicle): a brush car that a player standing in its controls box drives
//! with the move keys (player/train.rs), and func_vehiclecontrols (CFuncVehicleControls), which
//! sets that box.
//!
//! Partial port. Not ported: OverrideReset and NearestPath (only a save restore calls
//! OverrideReset), DeadEnd (no SetThink names it), most console ALERTs, and Save/Restore.
//!
//! Where tinyhlds sums in f64, the release build keeps the value on the x87 stack and rounds it
//! once, when it is stored.

use crate::questions;
use gs_bsp::mathlib::vector_angles;
use gs_bsp::x87::F80;
use gs_hooks::surface::{AlertType, CvarRef, EngineApi, EntField};

use crate::actors::Actors;
use crate::combat::{damage, multidamage};
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_STATIC, DMG_CRUSH, FL_ALWAYSTHINK, FL_ONGROUND, IGNORE_MONSTERS,
    MOVETYPE_NONE, MOVETYPE_PUSH, PITCH_NORM, SND_CHANGE_PITCH, SND_CHANGE_VOL, SOLID_BSP,
    SOLID_NOT,
};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::pathtrack::{self, add, dot, scale, sub, unrounded};
use crate::plats;
use crate::tracktrain::{self, angle_distance, fixup_angle, fixup_angles};
use crate::trigger::last_value;

/// The spawnflags a func_vehicle shares with func_tracktrain.
const SF_TRACKTRAIN_NOPITCH: i32 = 1 << 0;
const SF_TRACKTRAIN_NOCONTROL: i32 = 1 << 1;
const SF_TRACKTRAIN_PASSABLE: i32 = 1 << 3;
/// The pitch range of the engine sound, and the speed it reaches the top at.
const VEHICLE_STARTPITCH: f64 = 60.0;
const VEHICLE_MAXPITCH: f64 = 200.0;
const VEHICLE_MAXSPEED: f64 = 1500.0;
/// The speed a vehicle with no speed key has (CFuncVehicle::Spawn).
const DEFAULT_SPEED: f32 = 165.0;
/// The sample the engine plays when the sound starts with a set below 5.
const SOUND_BRAKE: &str = "plats/vehicle_brake1.wav";
/// The sample a driver that starts the engine plays.
const SOUND_IGNITION: &str = "plats/vehicle_ignition.wav";
/// The trace flag of `dont_ignore_monsters`.
const DONT_IGNORE_MONSTERS: i32 = 0;

/// A forward press adds `per * m_acceleration + step` to the fraction of the top speed, by the
/// first speed bound the vehicle is under (the steps of). At 800 or more it adds nothing.
#[allow(clippy::excessive_precision)]
const ACCELERATION: [(f32, f64, f64); 14] = [
    (0.0, 0.0005, 0.005000000000000000),
    (10.0, 0.0006, 0.002142857142857143),
    (20.0, 0.0007, 0.003333333333333334),
    (30.0, 0.0007, 0.004166666666666667),
    (45.0, 0.0007, 0.004000000000000000),
    (60.0, 0.0008, 0.003800000000000000),
    (80.0, 0.0008, 0.004500000000000000),
    (100.0, 0.0009, 0.004250000000000000),
    (150.0, 0.0008, 0.002666666666666667),
    (225.0, 0.0007, 0.002285714285714286),
    (300.0, 0.0006, 0.001875000000000000),
    (400.0, 0.0005, 0.001444444444444444),
    (550.0, 0.0005, 0.001200000000000000),
    (800.0, 0.0005, 0.000916666666666666),
];

/// The think a vehicle has set (SetThink).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VehicleThink {
    Find,
    Next,
}

/// The fields a func_vehicle keeps (CFuncVehicle). Each starts at zero, as the engine's zeroed
/// private data does.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Vehicle {
    /// m_length and m_width: the size of the box the corners are traced from.
    pub(crate) length: f32,
    pub(crate) width: f32,
    /// m_height: how far the origin is above its first path_track.
    pub(crate) height: f32,
    /// m_speed: the top speed.
    pub(crate) base_speed: f32,
    /// m_dir: the direction a toggle runs the vehicle in.
    pub(crate) dir: f32,
    /// m_startSpeed: the speed Find gives it.
    pub(crate) start_speed: f32,
    /// m_controlMins and m_controlMaxs: the box of the controls, in local space.
    pub(crate) control_mins: [f32; 3],
    pub(crate) control_maxs: [f32; 3],
    /// m_soundPlaying: the engine sound is on.
    pub(crate) sound_playing: bool,
    /// m_sounds: the sound set, 1 to 6.
    pub(crate) sounds: i32,
    /// m_acceleration: what a forward press adds per step, 1 to 10.
    pub(crate) acceleration: i32,
    /// m_flVolume: the volume of the sounds.
    pub(crate) volume: f32,
    /// m_iTurnAngle: the steering, -8 to 8.
    pub(crate) turn_angle: i32,
    /// m_flSteeringWheelDecay and m_flAcceleratorDecay: when the steering and the speed next
    /// fall back a step.
    pub(crate) steering_decay: f32,
    pub(crate) accelerator_decay: f32,
    /// m_flTurnStartTime: when a hard turn began, or -1.
    pub(crate) turn_start_time: f32,
    /// m_flLaunchTime: when the vehicle left the ground, or -1 on it. It starts at 0, so the
    /// first fall pulls as if it began at time 0.
    pub(crate) launch_time: f32,
    /// m_flCanTurnNow: the steering takes no turn press before this time.
    pub(crate) can_turn_now: f32,
    /// m_flUpdateSound: when Next next updates the sound.
    pub(crate) update_sound: f32,
    /// m_fEngineOn: a driver has started it.
    pub(crate) engine_on: bool,
    /// m_iCollisionCount: the walls it ran into head-on since the way ahead was last clear.
    pub(crate) collision_count: i32,
    /// m_pDriver: the player that holds the controls.
    pub(crate) driver: Option<u16>,
    /// m_usAdjustPitch: the index of events/vehicle.sc.
    pub(crate) adjust_pitch: u16,
    pub(crate) think: Option<VehicleThink>,
}

/// The six points Next traces from (m_vFrontLeft .. m_vBack), 16 units up from the corners.
struct Corners {
    front_left: [f32; 3],
    front_right: [f32; 3],
    front: [f32; 3],
    back_left: [f32; 3],
    back_right: [f32; 3],
    back: [f32; 3],
}

/// CrossProduct of two vectors, left on the x87 stack.
fn cross(a: [impl Into<f64>; 3], b: [impl Into<f64>; 3]) -> [f64; 3] {
    let (a, b) = (a.map(Into::into), b.map(Into::into));
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn ltime(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.ltime)
}

fn speed_of(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.speed)
}

fn set_speed(eng: &mut dyn EngineApi, ent: u16, to: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = to;
    }
}

/// pev->speed = 0 with the velocity and the turn zeroed.
fn halt(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = 0.0;
        v.velocity = [0.0; 3];
        v.avelocity = [0.0; 3];
    }
}

fn next_think(eng: &mut dyn EngineApi, ent: u16, at: f32, always: bool) {
    if let Some(v) = eng.ent_mut(ent) {
        if always {
            v.flags |= FL_ALWAYSTHINK;
        } else {
            v.flags &= !FL_ALWAYSTHINK;
        }
        v.nextthink = at;
    }
}

/// CLASS_VEHICLE: func_vehicle is the only one.
pub(crate) fn is_vehicle(state: &GameState, ent: u16) -> bool {
    state.vehicles.contains_key(&ent)
}

/// The vehicle's m_pDriver, None for no driver or no vehicle.
pub(crate) fn driver(state: &GameState, ent: u16) -> Option<u16> {
    state.vehicles.get(&ent).and_then(|r| r.driver)
}

/// Clears the vehicle's m_pDriver; a no-op when `ent` is not a vehicle.
pub(crate) fn clear_driver(state: &mut GameState, ent: u16) {
    if let Some(row) = state.vehicles.get_mut(&ent) {
        row.driver = None;
    }
}

/// `driver` turns the key: an engine that is off starts, with its sound.
pub(crate) fn start_engine(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, driver: u16) {
    let Some(row) = state.vehicles.get_mut(&ent) else {
        return;
    };
    if !row.engine_on {
        eng.emit_sound(
            driver,
            CHAN_ITEM,
            SOUND_IGNITION,
            0.8,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        row.engine_on = true;
        update_sound(row, eng, ent);
    }
    row.driver = Some(driver);
}

/// The driver gets out: below a speed of 50 the vehicle stops, and its engine too.
pub(crate) fn park(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.vehicles.get_mut(&ent) else {
        return;
    };
    row.driver = None;
    if speed_of(eng, ent).abs() < 50.0 {
        stop_sound(row, eng, ent);
        row.think = None;
        halt(eng, ent);
        row.engine_on = false;
    }
}

/// The engine's keys (speed, target, dmg) are in pev before the class sees them.
fn key_values(keys: &Keys) -> Vehicle {
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let acceleration = last_value(keys, "acceleration").map(|s| atoi(s).clamp(1, 10));
    Vehicle {
        length: float("length"),
        width: float("width"),
        height: float("height"),
        start_speed: float("startspeed"),
        sounds: last_value(keys, "sounds").map_or(0, atoi),
        // Whole tenths, from 0 to 1.
        volume: last_value(keys, "volume").map_or(0.0, |s| (atoi(s) as f32 * 0.1).clamp(0.0, 1.0)),
        acceleration: acceleration.unwrap_or(0),
        ..Vehicle::default()
    }
}

pub(crate) fn func_vehicle_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut row = key_values(keys);
    let Some((speed, flags)) = eng.ent(ent).map(|v| (v.speed, v.spawnflags)) else {
        return false;
    };
    state.set_kind(ent, Kind::FuncVehicle);
    row.base_speed = if speed == 0.0 { DEFAULT_SPEED } else { speed };
    if row.sounds == 0 {
        row.sounds = 3;
    }
    halt(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.impulse = row.base_speed as i32;
    }
    // The acceleration key is overwritten here.
    row.acceleration = 5;
    row.dir = 1.0;
    row.turn_start_time = -1.0;
    if let Some(v) = eng.ent_mut(ent) {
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
    // The placed origin, for the controls and Restart.
    if let Some(v) = eng.ent_mut(ent) {
        v.oldorigin = v.origin;
    }
    row.control_mins = mins;
    row.control_maxs = maxs;
    row.control_maxs[2] += 72.0;
    // m_fEngineOn and m_iCollisionCount are zero in a new row.
    let at = ltime(eng, ent) + 0.1;
    next_think(eng, ent, at, false);
    row.think = Some(VehicleThink::Find);
    precache(&mut row, eng, ent);
    state.vehicles.insert(ent, row);
    true
}

fn precache(row: &mut Vehicle, eng: &mut dyn EngineApi, ent: u16) {
    if row.volume == 0.0 {
        row.volume = 1.0;
    }
    let noise = match row.sounds {
        1 => "plats/vehicle1.wav",
        2 => "plats/vehicle2.wav",
        3 => "plats/vehicle3.wav",
        4 => "plats/vehicle4.wav",
        5 => "plats/vehicle6.wav",
        6 => "plats/vehicle7.wav",
        _ => "",
    };
    if !noise.is_empty() {
        eng.precache_sound(noise);
        // pev->noise: the key's value stays for the other sound sets.
        if let Some(v) = eng.ent_mut(ent) {
            v.noise = noise.to_string();
        }
    }
    eng.precache_sound(SOUND_BRAKE);
    eng.precache_sound("plats/vehicle_start1.wav");
    row.adjust_pitch = eng.precache_event(1, "events/vehicle.sc");
}

/// The vehicle stops, loses its driver and goes back to its placed origin, its engine sound
/// is stopped, and Find runs 0.1 s after ltime.
pub(crate) fn vehicle_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.vehicles.get_mut(&ent) else {
        return;
    };
    halt(eng, ent);
    let old_origin = eng.ent_mut(ent).map_or([0.0; 3], |v| {
        v.impulse = row.base_speed as i32;
        v.oldorigin
    });
    row.dir = 1.0;
    row.turn_start_time = -1.0;
    row.update_sound = -1.0;
    row.driver = None;
    row.engine_on = false;
    row.collision_count = 0;
    eng.set_origin(ent, old_origin);
    plats::with_noises(eng, ent, |eng, noise, _| {
        plats::stop(eng, ent, CHAN_STATIC, noise)
    });
    row.sound_playing = false;
    let at = ltime(eng, ent) + 0.1;
    next_think(eng, ent, at, false);
    row.think = Some(VehicleThink::Find);
}

/// Puts the vehicle on the path_track its target names, facing along the track. It starts at its
/// start speed when its engine is on.
fn find(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let found = eng
        .ent(ent)
        .map(|v| v.target.clone())
        .and_then(|t| eng.find_entity_by_string(None, EntField::TargetName, &t));
    // CPathTrack::Instance keeps only a path_track, so the classname test after it passes.
    let Some(node) = pathtrack::instance(state, found) else {
        return;
    };
    let Some(row) = state.vehicles.get(&ent) else {
        return;
    };
    let (height, length) = (row.height, row.length);
    let flags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    let mut next_pos = eng.ent(node).map_or([0.0; 3], |v| v.origin);
    let z = f64::from(next_pos[2]) + f64::from(height);
    let mut look = next_pos;
    look[2] = (z - f64::from(height)) as f32;
    next_pos[2] = z as f32;
    pathtrack::look_ahead(state, eng, node, &mut look, length, false);

    let mut angles = vector_angles(tracktrain::raised_from(look, height, next_pos));
    angles[1] += 180.0;
    if flags & SF_TRACKTRAIN_NOPITCH != 0 {
        angles[0] = 0.0;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
    }
    eng.set_origin(ent, next_pos);
    // pev->ltime + 0.1 is double, rounded once to the float argument.
    let at = (f64::from(ltime(eng, ent)) + 0.1) as f32;
    next_think(eng, ent, at, false);
    let Some(row) = state.vehicles.get_mut(&ent) else {
        return;
    };
    row.think = Some(VehicleThink::Next);
    if row.engine_on {
        set_speed(eng, ent, row.start_speed);
    }
}

fn stop_sound(row: &mut Vehicle, eng: &mut dyn EngineApi, ent: u16) {
    if row.sound_playing {
        plats::with_noises(eng, ent, |eng, noise, _| {
            if !noise.is_empty() {
                plats::stop(eng, ent, CHAN_STATIC, noise);
            }
        });
    }
    row.sound_playing = false;
}

/// The first call starts the engine sound (after the brake sample for a set below 5); later
/// calls change its pitch and volume.
fn update_sound(row: &mut Vehicle, eng: &mut dyn EngineApi, ent: u16) {
    let speed = f64::from(speed_of(eng, ent)).abs();
    let pitch =
        VEHICLE_STARTPITCH + speed * (VEHICLE_MAXPITCH - VEHICLE_STARTPITCH) / VEHICLE_MAXSPEED;
    // The client mixes a looping sound badly once its pitch comes back to 100.
    let pitch = match (pitch as f32).min(200.0) as i32 {
        PITCH_NORM => PITCH_NORM - 1,
        pitch => pitch,
    };
    plats::with_noises(eng, ent, |eng, noise, _| {
        if noise.is_empty() {
            return;
        }
        let flags = if row.sound_playing {
            SND_CHANGE_PITCH | SND_CHANGE_VOL
        } else {
            if row.sounds < 5 {
                eng.emit_sound(ent, CHAN_ITEM, SOUND_BRAKE, row.volume, ATTN_NORM, 0, 100);
            }
            row.sound_playing = true;
            0
        };
        eng.emit_sound(ent, CHAN_STATIC, noise, row.volume, ATTN_NORM, flags, pitch);
    });
}

/// A turn into a wall within 16 units flips the steering to the other side, and a hard turn
/// (past 4) or a medium one (past 2) cuts the speed a tenth of the top speed when over 98% or
/// 90% of it.
fn check_turning(
    row: &mut Vehicle,
    eng: &mut dyn EngineApi,
    ent: u16,
    c: &Corners,
    right: [f32; 3],
) {
    let speed = speed_of(eng, ent);
    let side = scale(right, 16.0);
    let hits = |eng: &mut dyn EngineApi, from: [f32; 3], to: [f32; 3]| {
        eng.trace_line(from, to, IGNORE_MONSTERS, Some(ent))
            .fraction
            != 1.0
    };
    if row.turn_angle < 0 {
        if speed > 0.0 {
            if hits(eng, c.front_right, sub(c.front_right, side)) {
                row.turn_angle = 1;
            }
        } else if speed < 0.0 && hits(eng, c.back_left, add(c.back_left, side)) {
            row.turn_angle = 1;
        }
    } else if row.turn_angle > 0 {
        if speed > 0.0 {
            if hits(eng, c.front_left, add(c.front_left, side)) {
                row.turn_angle = -1;
            }
        } else if speed < 0.0 && hits(eng, c.back_right, sub(c.back_right, side)) {
            row.turn_angle = -1;
        }
    }

    if speed <= 0.0 {
        return;
    }
    let now = eng.time();
    let top = f64::from(row.base_speed);
    let count = row.turn_angle.abs();
    let maxspeed = if count > 4 {
        if row.turn_start_time != -1.0 {
            let turn_time = now - row.turn_start_time;
            // The first test catches every time not before the start, so the later steps (0.95 at
            // 0.3 s, and on) never run.
            if turn_time >= 0.0 {
                top * 0.98
            } else {
                f64::from(turn_time)
            }
        } else {
            row.turn_start_time = now;
            top
        }
    } else {
        row.turn_start_time = -1.0;
        if count > 2 {
            top * 0.9
        } else {
            top
        }
    };
    // The release build rounds maxspeed to a float.
    if (maxspeed as f32) < speed {
        set_speed(eng, ent, (f64::from(speed) - top * 0.1) as f32);
    }
}

/// `pev->speed *= k` with a double `k`.
fn scale_speed(eng: &mut dyn EngineApi, ent: u16, k: f64) {
    // x87: an f64 product can land halfway between two floats (104.080582 * 0.99).
    let speed = F80::from(speed_of(eng, ent)) * k;
    set_speed(eng, ent, speed.to_f32());
}

/// The answer of CollisionDetection to a wall it traced: a wall it glances along (the test
/// of `glances`) becomes the flat surface, and the vehicle loses 1% of its speed; a wall too
/// steep to drive up (or a trace started in solid) turns the speed around, and the third one
/// with no clear way between them stops the vehicle; anything else is the surface it drives up.
fn hit_wall(
    row: &mut Vehicle,
    eng: &mut dyn EngineApi,
    ent: u16,
    surface: &mut [f32; 3],
    tr: &gs_hooks::surface::TraceResult,
    glances: bool,
    steep: f64,
) {
    let n = tr.plane_normal;
    if glances && n[2] < 0.1 {
        *surface = [n[0], n[1], 0.0];
        scale_speed(eng, ent, 0.99);
    } else if f64::from(n[2]) < steep || tr.start_solid {
        row.collision_count += 1;
        if row.collision_count >= 3 {
            halt(eng, ent);
        } else {
            scale_speed(eng, ent, -1.0);
        }
    } else {
        *surface = n;
    }
}

/// Traces 16 units ahead from the corners in the direction it moves (backward: back left, back
/// right, back; forward: front left, which hits monsters too, front right, front) and stops at
/// the first that hits. A clear way starts the count of the walls again.
fn collision_detection(
    hooks: &gs_hooks::CombatHooks,
    row: &mut Vehicle,
    eng: &mut dyn EngineApi,
    ent: u16,
    c: &Corners,
    forward: [f32; 3],
    surface: &mut [f32; 3],
) {
    let speed = speed_of(eng, ent);
    let (ahead, starts) = if speed < 0.0 {
        (
            scale(forward, 16.0),
            [
                (c.back_left, IGNORE_MONSTERS),
                (c.back_right, IGNORE_MONSTERS),
                (c.back, IGNORE_MONSTERS),
            ],
        )
    } else if speed > 0.0 {
        (
            scale(forward, -16.0),
            [
                (c.front_left, DONT_IGNORE_MONSTERS),
                (c.front_right, IGNORE_MONSTERS),
                (c.front, IGNORE_MONSTERS),
            ],
        )
    } else {
        return;
    };
    let hit = starts
        .iter()
        .enumerate()
        .find_map(|(i, &(from, monsters))| {
            let tr = eng.trace_line(from, add(from, ahead), monsters, Some(ent));
            (tr.fraction != 1.0).then_some((i, tr))
        });
    let Some((first, tr)) = hit else {
        row.collision_count = 0;
        return;
    };
    let facing = -dot(forward, tr.plane_normal);
    let glances = if speed < 0.0 {
        facing < f64::from(0.7_f32)
    } else {
        facing > f64::from(-0.7_f32)
    };
    let back_left = speed < 0.0 && first == 0;
    // The limit of the back left corner is a float.
    let steep = if back_left { f64::from(0.65_f32) } else { 0.65 };
    hit_wall(row, eng, ent, surface, &tr, glances, steep);
    // Only a func_vehicle is a CLASS_VEHICLE.
    let own = if eng
        .ent(tr.hit)
        .is_some_and(|v| v.classname == "func_vehicle")
    {
        questions::CLASS_VEHICLE
    } else {
        0
    };
    let other_vehicle = questions::classify(hooks, eng, tr.hit, own) == questions::CLASS_VEHICLE;
    if back_left && other_vehicle {
        eng.alert_message(AlertType::Console, b"I hit another vehicle\n");
    }
}

/// The ground under the origin, within the height plus 48, is the surface; water is flat.
fn terrain_following(eng: &mut dyn EngineApi, ent: u16, height: f32, surface: &mut [f32; 3]) {
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    let z = f64::from(origin[2]) - (f64::from(height) + 48.0);
    let end = [origin[0], origin[1], z as f32];
    let tr = eng.trace_line(origin, end, IGNORE_MONSTERS, Some(ent));
    if tr.fraction != 1.0 {
        *surface = tr.plane_normal;
    } else if tr.in_water {
        *surface = [0.0, 0.0, 1.0];
    }
}

/// One tenth of a second of driving: the steering and the speed decay toward rest; a stopped
/// vehicle only thinks again. A moving one turns toward the surface it is on, or falls.
fn next(hooks: &gs_hooks::CombatHooks, row: &mut Vehicle, eng: &mut dyn EngineApi, ent: u16) {
    let time = 0.1_f32;
    let now = eng.time();
    let Some((origin, angles)) = eng.ent(ent).map(|v| (v.origin, v.angles)) else {
        return;
    };
    let [f, r, u] = crate::make_vectors(angles);
    // `right` is stored as floats; `forward` and each corner's sum are not rounded on the way.
    let forward = f.map(|c| -f64::from(c) * (f64::from(row.length) * 0.5));
    let right = r.map(|c| f64::from((-f64::from(c) * (f64::from(row.width) * 0.5)) as f32));
    let corner = |along: f64, side: f64| -> [f32; 3] {
        std::array::from_fn(|i| {
            let up = f64::from(u[i]) * 16.0;
            (f64::from(origin[i]) + along * forward[i] + side * right[i] + up) as f32
        })
    };
    let corners = Corners {
        front_left: corner(1.0, -1.0),
        front_right: corner(1.0, 1.0),
        front: corner(1.0, 0.0),
        back_left: corner(-1.0, -1.0),
        back_right: corner(-1.0, 1.0),
        back: corner(-1.0, 0.0),
    };
    let mut surface = [0.0_f32; 3];

    check_turning(row, eng, ent, &corners, r);

    if row.steering_decay < now {
        row.steering_decay = now + 0.1;
        row.turn_angle -= row.turn_angle.signum();
    }
    if row.accelerator_decay < now {
        row.accelerator_decay = now + 0.1;
        let speed = speed_of(eng, ent);
        if speed < 0.0 {
            set_speed(eng, ent, (speed + 20.0).min(0.0));
        } else if speed > 0.0 {
            set_speed(eng, ent, (speed - 20.0).max(0.0));
        }
    }

    if speed_of(eng, ent) == 0.0 {
        row.turn_angle = 0;
        if let Some(v) = eng.ent_mut(ent) {
            v.avelocity = [0.0; 3];
            v.velocity = [0.0; 3];
        }
        if row.engine_on && !row.sound_playing {
            update_sound(row, eng, ent);
        }
        row.think = Some(VehicleThink::Next);
        let at = ltime(eng, ent) + time;
        next_think(eng, ent, at, true);
        return;
    }

    terrain_following(eng, ent, row.height, &mut surface);
    collision_detection(hooks, row, eng, ent, &corners, f, &mut surface);

    let mut gravity = [0.0_f32; 3];
    let direction;
    if surface != [0.0; 3] {
        let d = cross(surface, f);
        direction = cross(surface, d).map(|c| c as f32);
        let [pitch, yaw, _] = vector_angles(direction);
        let mut angle = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
        let pitch = fixup_angle(f64::from(pitch));
        let yaw = fixup_angle(f64::from(yaw) + 180.0 + f64::from(row.turn_angle));
        fixup_angles(&mut angle);
        // vx is rounded while it waits for vy. vy is not, so int(vy * 10) truncates a product
        // that a float would round up.
        let vx = f64::from(angle_distance(pitch, angle[0]) as f32).clamp(-10.0, 10.0);
        let vy = angle_distance(yaw, angle[1]).clamp(-10.0, 10.0);
        if let Some(v) = eng.ent_mut(ent) {
            v.avelocity[1] = ((vy * 10.0) as i32) as f32;
            v.avelocity[0] = ((vx * 10.0) as i32) as f32;
        }
        row.launch_time = -1.0;
    } else {
        if row.launch_time != -1.0 {
            let fall = (f64::from(now) - f64::from(row.launch_time)) * -35.0;
            gravity[2] = fall.max(-400.0) as f32;
        } else {
            row.launch_time = now;
            if let Some(v) = eng.ent_mut(ent) {
                v.velocity = scale(v.velocity, 1.5);
            }
        }
        direction = scale(f, -1.0);
    }

    if row.update_sound < now {
        update_sound(row, eng, ent);
        row.update_sound = now + 1.0;
    }

    let speed = speed_of(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = if surface != [0.0; 3] {
            pathtrack::direction(direction.map(f64::from)).map(|c| (c * f64::from(speed)) as f32)
        } else {
            add(v.velocity, gravity)
        };
    }
    row.think = Some(VehicleThink::Next);
    let at = ltime(eng, ent) + time;
    next_think(eng, ent, at, true);
}

/// What the brake takes off the fraction of the top speed the vehicle has.
fn brake_step(r: F80) -> f64 {
    if r > 0.0 {
        0.0125
    } else if r > -0.05 {
        0.0075
    } else if r > -0.1 {
        0.01
    } else if r > -0.15 {
        0.0125
    } else if r > -0.22 {
        0.01375
    } else if r > -0.3 {
        0.0175
    } else {
        0.0125
    }
}

/// A toggle starts the vehicle at its top speed or stops it. USE_SET is the driver's keys:
/// below 10 the value is the accelerator (above 0) or the brake (below 0), 20 steers left and
/// 30 right, at most one steering step each 0.05 s.
pub(crate) fn vehicle_use(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(row) = state.vehicles.get_mut(&ent) else {
        return;
    };
    let speed = speed_of(eng, ent);
    let UseType::Set(delta) = use_type else {
        if !should_toggle(use_type, speed != 0.0) {
            return;
        }
        if speed == 0.0 {
            set_speed(eng, ent, row.dir * row.base_speed);
            next(hooks, row, eng, ent);
        } else {
            halt(eng, ent);
            stop_sound(row, eng, ent);
            row.think = None;
        }
        return;
    };
    let now = eng.time();
    if delta < 10.0 {
        if delta < 0.0 && speed > 145.0 {
            stop_sound(row, eng, ent);
        }
        // x87: the sums keep their full width until the changed ratio is stored as a float, so a
        // brake that ends near zero keeps the same tiny rest.
        let mut ratio = F80::from(delta);
        if delta != 0.0 {
            ratio = F80::from(speed) / row.base_speed;
            if delta < 0.0 {
                ratio = F80::from((ratio - brake_step(ratio)).to_f32());
            } else if let Some(&(_, per, step)) =
                ACCELERATION.iter().find(|(bound, _, _)| speed < *bound)
            {
                let sum = F80::from(row.acceleration) * per + ratio + step;
                ratio = F80::from(sum.to_f32());
            }
        }
        let ratio = if ratio > 1.0 {
            F80::from(1.0)
        } else if ratio < -0.35 {
            F80::from(-0.35_f32)
        } else {
            ratio
        };
        set_speed(eng, ent, (ratio * row.base_speed).to_f32());
        next(hooks, row, eng, ent);
        row.accelerator_decay = now + 0.25;
    } else if row.can_turn_now < now {
        if delta == 20.0 {
            row.turn_angle = (row.turn_angle + 1).min(8);
            row.steering_decay = now + 0.075;
        } else if delta == 30.0 {
            row.turn_angle = (row.turn_angle - 1).max(-8);
            row.steering_decay = now + 0.075;
        }
        row.can_turn_now = now + 0.05;
    }
}

/// A blocker riding the vehicle moves with it. Anything else is thrown away at the vehicle's dmg
/// and 300 up, the vehicle loses 15% of its velocity, and the blocker takes 150 crush damage
/// when its origin is outside the box of the vehicle's two back corners. The damage is the
/// vehicle's own with `mp_legacy_vehicle_block`. Without it the driver is the attacker, and a
/// player is only hurt by a driver that may hurt him.
pub(crate) fn vehicle_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    pusher: u16,
    other: u16,
) {
    let Some(row) = state.vehicles.get(&pusher) else {
        return;
    };
    let (length, width, driver) = (row.length, row.width, row.driver);
    let Some((origin, velocity, dmg, angles, mins, maxs)) = eng
        .ent(pusher)
        .map(|v| (v.origin, v.velocity, v.dmg, v.angles, v.mins, v.maxs))
    else {
        return;
    };
    let Some((oflags, oground, oorigin)) =
        eng.ent(other).map(|v| (v.flags, v.groundentity, v.origin))
    else {
        return;
    };
    if oflags & FL_ONGROUND != 0 && oground == Some(pusher) {
        if let Some(v) = eng.ent_mut(other) {
            v.velocity = velocity;
        }
        return;
    }
    if let Some(v) = eng.ent_mut(other) {
        // The 300 is added before the z is rounded.
        let away = unrounded(oorigin, origin);
        v.velocity = pathtrack::pushed([0.0, 0.0, 300.0], away, dmg);
    }
    if let Some(v) = eng.ent_mut(pusher) {
        // Vector * float: 0.85 is passed as a float.
        v.velocity = scale(v.velocity, 0.85);
    }
    plats::blocked_line(state, eng, pusher, other);

    let [f, r, _] = crate::make_vectors(angles);
    let front_left = f.map(|c| -f64::from(c) * (f64::from(length) * 0.5));
    let front_right = r.map(|c| -f64::from(c) * (f64::from(width) * 0.5));
    let at = origin.map(f64::from);
    let outside = (0..2).any(|i| {
        let back_left = at[i] + front_left[i] - front_right[i];
        let back_right = at[i] - front_left[i] + front_right[i];
        let o = f64::from(oorigin[i]);
        o < back_left.min(back_right) || o > back_left.max(back_right)
    });
    let maxz = at[2] + 2.0 * (f64::from(mins[2]) - f64::from(maxs[2])).abs();
    if !outside && oorigin[2] >= origin[2] && f64::from(oorigin[2]) <= maxz {
        return;
    }
    let legacy = CvarRef::Handle(actors.rules.cvars.legacy_vehicle_block);
    let (mut inflictor, mut attacker) = (pusher, pusher);
    if eng.cvar_get_float(legacy) == 0.0 {
        if actors.players.contains_key(&other)
            && questions::classify(actors.hooks, eng, other, questions::CLASS_PLAYER)
                == questions::CLASS_PLAYER
        {
            // With no driver that may hurt him, the player is only thrown.
            let Some(driver) = driver.filter(|&d| damage::can_take_damage(actors, eng, other, d))
            else {
                return;
            };
            attacker = driver;
        } else if let Some(driver) = driver {
            if eng
                .ent(other)
                .is_some_and(|v| v.classname == "hostage_entity")
            {
                (inflictor, attacker) = (driver, driver);
            }
        }
    }
    multidamage::take_damage(
        state, actors, eng, other, inflictor, attacker, 150.0, DMG_CRUSH,
    );
}

/// `test` stands in the vehicle's controls box, in the vehicle's local space. False for any
/// other entity (CBaseEntity::OnControls).
pub(crate) fn on_controls(state: &GameState, eng: &dyn EngineApi, ent: u16, test: u16) -> bool {
    let Some(row) = state.vehicles.get(&ent) else {
        return false;
    };
    let test_origin = eng.ent(test).map_or([0.0; 3], |v| v.origin);
    let Some((flags, origin, angles)) = eng.ent(ent).map(|v| (v.spawnflags, v.origin, v.angles))
    else {
        return false;
    };
    let offset = sub(test_origin, origin);
    if flags & SF_TRACKTRAIN_NOCONTROL != 0 {
        return false;
    }
    let [forward, right, up] = crate::make_vectors(angles);
    let local = [dot(offset, forward), -dot(offset, right), dot(offset, up)];
    local
        .iter()
        .zip(&row.control_mins)
        .zip(&row.control_maxs)
        .all(|((l, lo), hi)| *l >= f64::from(*lo) && *l <= f64::from(*hi))
}

/// The think of a vehicle, by the think it has set.
pub(crate) fn think(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.vehicles.get(&ent).and_then(|r| r.think) {
        None => {}
        Some(VehicleThink::Find) => find(state, eng, ent),
        Some(VehicleThink::Next) => {
            if let Some(row) = state.vehicles.get_mut(&ent) {
                next(hooks, row, eng, ent);
            }
        }
    }
}

/// The controls find their vehicle on the first think, at once.
pub(crate) fn func_vehiclecontrols_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    state.set_kind(ent, Kind::FuncVehicleControls);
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

/// The first func_vehicle its target names takes its box, moved by the controls' offset from
/// the vehicle's placed origin, and the controls are removed. With no such vehicle they stay,
/// and do not think again.
pub(crate) fn vehicle_controls_find(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let mut found = None;
    while let Some(e) = eng.find_entity_by_string(found, EntField::TargetName, &target) {
        found = Some(e);
        if eng.ent(e).is_some_and(|v| v.classname == "func_vehicle") {
            break;
        }
    }
    let Some(vehicle) =
        found.filter(|&v| eng.ent(v).is_some_and(|v| v.classname == "func_vehicle"))
    else {
        return;
    };
    let Some((origin, mins, maxs)) = eng.ent(ent).map(|v| (v.origin, v.mins, v.maxs)) else {
        return;
    };
    let old_origin = eng.ent(vehicle).map_or([0.0; 3], |v| v.oldorigin);
    if let Some(row) = state.vehicles.get_mut(&vehicle) {
        let offset = unrounded(origin, old_origin);
        row.control_mins = pathtrack::along(mins, offset, 1.0);
        row.control_maxs = pathtrack::along(maxs, offset, 1.0);
    }
    crate::fire::util_remove(state, eng, ent);
}

#[cfg(test)]
mod tests;
