//! The lifts: the keys and sounds of CBasePlatTrain, func_plat (CFuncPlat) and the CPlatTrigger it
//! spawns, func_platrot (CFuncPlatRot), func_trackchange (CFuncTrackChange) and
//! func_trackautochange (CFuncTrackAuto). They move on the CBaseToggle movement of toggle.rs.
//!
//! GoUp, GoDown, HitTop, HitBottom and UpdateAutoTargets are virtual in the original; here they are
//! dispatched by `Kind`. The toggle state is the toggle row's.
//!
//! Deviations from the original:
//! - The original dereferences null when a track change's tracks or train were not found (or a
//!   named track is not a path_track), or when Nearest finds a bad sequence; tinyhlds skips those
//!   steps.
//! - Most ALERT lines are not printed.
//!
//! Where tinyhlds sums in f64, the release build keeps the value on the x87 stack and rounds it
//! once, when it is stored.

use gs_proto::text::Text as _;
use std::fmt::Write;

use gs_hooks::surface::{AlertType, EngineApi, EntField};

use crate::actors::Actors;
use crate::combat::multidamage;
use crate::consts::{
    ATTN_NORM, CHAN_STATIC, CHAN_VOICE, CHAN_WEAPON, DMG_CRUSH, MOVETYPE_NONE, MOVETYPE_PUSH,
    PITCH_NORM, SND_STOP, SOLID_BSP, SOLID_TRIGGER, VOL_NORM,
};
use crate::entity::GameState;
use crate::entvars::atof;
use crate::factory::Keys;
use crate::fire::pop_name;
use crate::kind::{should_toggle, Kind, UseType};
use crate::pathtrack::{self, dot, unrounded, SF_PATH_DISABLED};
use crate::toggle::{self, length_2d_f64, set_think, MoveDone, ToggleState, ToggleThink};
use crate::tracktrain;
use crate::trigger::last_value;

/// SF_PLAT_TOGGLE: the lift is used, not called by stepping on it.
const SF_PLAT_TOGGLE: i32 = 1 << 0;
/// The spawnflags of a func_trackchange.
const SF_TRACK_STARTBOTTOM: i32 = 1 << 3;
const SF_TRACK_DONT_MOVE: i32 = 1 << 4;

/// The sound a silent plat plays (not precached).
const NULL_SOUND: &str = "common/null.wav";
/// The alarm of a func_trackchange that the train blocks.
const ALARM_SOUND: &str = "buttons/button11.wav";

/// TRAIN_CODE: how a train stands to a track change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TrainCode {
    #[default]
    Safe,
    Blocking,
    Following,
}

/// The fields of CFuncTrackChange. Only a track change has them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct TrackChange {
    /// m_trackTop and m_trackBottom: the nodes of the two tracks, once found.
    pub(crate) top: Option<u16>,
    pub(crate) bottom: Option<u16>,
    /// m_train: the func_tracktrain it carries, once found.
    pub(crate) train: Option<u16>,
    /// m_trackTopName, m_trackBottomName and m_trainName: the keys.
    pub(crate) top_name: String,
    pub(crate) bottom_name: String,
    pub(crate) train_name: String,
    /// m_code: how the train stood when the last move started.
    pub(crate) code: TrainCode,
    /// m_targetState: where a func_trackautochange is to go.
    pub(crate) target_state: ToggleState,
    /// m_use: a Use is taken (EnableUse and DisableUse).
    pub(crate) use_enabled: bool,
}

/// The fields of CBasePlatTrain, CFuncPlat and CFuncPlatRot.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plat {
    /// m_volume.
    pub(crate) volume: f32,
    /// m_flHeight: how far the plat goes down, or 0 for its height less 8.
    pub(crate) height: f32,
    /// m_flWait: the `wait` key, read by GetDelay only.
    pub(crate) wait: f32,
    /// m_vecPosition1 and m_vecPosition2: the top and the bottom.
    pub(crate) pos1: [f32; 3],
    pub(crate) pos2: [f32; 3],
    /// m_start and m_end: the angles at the bottom and at the top (func_platrot).
    pub(crate) start: [f32; 3],
    pub(crate) end: [f32; 3],
    /// The Use is PlatUse (SetUse in CFuncPlat::Spawn). A non-toggle plat clears it on use.
    pub(crate) use_on: bool,
    /// The track change fields.
    pub(crate) change: TrackChange,
}

/// The keys of CBasePlatTrain::KeyValue.
pub(crate) struct PlatKeys {
    pub(crate) wait: f32,
    pub(crate) height: f32,
    pub(crate) rotation: f32,
    pub(crate) move_snd: u8,
    pub(crate) stop_snd: u8,
    pub(crate) volume: f32,
}

/// `lip` is read by no plat or train, so it is not kept.
pub(crate) fn read_keys(keys: &Keys) -> PlatKeys {
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    // (byte)Q_atof: the float truncated to an int, then to its low byte.
    let byte = |name: &str| float(name) as i32 as u8;
    PlatKeys {
        wait: float("wait"),
        height: float("height"),
        rotation: float("rotation"),
        move_snd: byte("movesnd"),
        stop_snd: byte("stopsnd"),
        volume: float("volume").clamp(0.0, 1.0),
    }
}

/// Precaches the move and stop sounds by their index, and returns them as
/// pev->noise (moving) and pev->noise1 (arrived) of `ent`. An unknown index is
/// `common/null.wav`.
pub(crate) fn precache_sounds(eng: &mut dyn EngineApi, ent: u16, keys: &PlatKeys) {
    let moving = match keys.move_snd {
        1 => "plats/bigmove1.wav",
        2 => "plats/bigmove2.wav",
        3 => "plats/elevmove1.wav",
        4 => "plats/elevmove2.wav",
        5 => "plats/elevmove3.wav",
        6 => "plats/freightmove1.wav",
        7 => "plats/freightmove2.wav",
        8 => "plats/heavymove1.wav",
        9 => "plats/rackmove1.wav",
        10 => "plats/railmove1.wav",
        11 => "plats/squeekmove1.wav",
        12 => "plats/talkmove1.wav",
        13 => "plats/talkmove2.wav",
        _ => NULL_SOUND,
    };
    if moving != NULL_SOUND {
        eng.precache_sound(moving);
    }
    let arrived = match keys.stop_snd {
        1 => "plats/bigstop1.wav",
        2 => "plats/bigstop2.wav",
        3 => "plats/freightstop1.wav",
        4 => "plats/heavystop2.wav",
        5 => "plats/rackstop1.wav",
        6 => "plats/railstop1.wav",
        7 => "plats/squeekstop1.wav",
        8 => "plats/talkstop1.wav",
        _ => NULL_SOUND,
    };
    if arrived != NULL_SOUND {
        eng.precache_sound(arrived);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.noise = moving.to_string();
        v.noise1 = arrived.to_string();
    }
}

/// Calls `play` with pev->noise and pev->noise1 of `ent`, the moving and the arrived sound.
/// They are taken out of the entvars meanwhile, so that a sound played each frame costs no copy.
pub(crate) fn with_noises(
    eng: &mut dyn EngineApi,
    ent: u16,
    play: impl FnOnce(&mut dyn EngineApi, &str, &str),
) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let (noise, noise1) = (std::mem::take(&mut v.noise), std::mem::take(&mut v.noise1));
    play(eng, &noise, &noise1);
    if let Some(v) = eng.ent_mut(ent) {
        (v.noise, v.noise1) = (noise, noise1);
    }
}

/// The console line of the Blocked of a func_tracktrain and a func_vehicle.
pub(crate) fn blocked_line(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    pusher: u16,
    other: u16,
) {
    let mut line = pop_name(&mut state.names);
    if let (Some(p), Some(o)) = (eng.ent(pusher), eng.ent(other)) {
        let (name, by) = (&p.targetname, &o.classname);
        let _ = writeln!(line, "TRAIN({name}): Blocked by {by} (dmg:{:.2})", p.dmg);
    }
    eng.alert_message(AlertType::AiConsole, &line.raw());
    state.give_name(line);
}

/// EMIT_SOUND: at the volume and attenuation, normal pitch.
pub(crate) fn emit(eng: &mut dyn EngineApi, ent: u16, chan: i32, sample: &str, volume: f32) {
    eng.emit_sound(ent, chan, sample, volume, ATTN_NORM, 0, PITCH_NORM);
}

/// STOP_SOUND: volume and attenuation 0, SND_STOP.
pub(crate) fn stop(eng: &mut dyn EngineApi, ent: u16, chan: i32, sample: &str) {
    eng.emit_sound(ent, chan, sample, 0.0, 0.0, SND_STOP, PITCH_NORM);
}

fn toggle_state(state: &GameState, ent: u16) -> ToggleState {
    state.toggles.get(&ent).map(|t| t.state).unwrap_or_default()
}

fn set_toggle_state(state: &mut GameState, ent: u16, to: ToggleState) {
    state.toggles.entry(ent).or_default().state = to;
}

fn set_move_done(state: &mut GameState, ent: u16, done: MoveDone) {
    state.toggles.entry(ent).or_default().move_done = done;
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    pathtrack::sub(a, b)
}

/// The plat's `(speed, ltime, nextthink, spawnflags)`.
fn motion(eng: &dyn EngineApi, ent: u16) -> (f32, f32, f32, i32) {
    eng.ent(ent).map_or((0.0, 0.0, 0.0, 0), |v| {
        (v.speed, v.ltime, v.nextthink, v.spawnflags)
    })
}

fn is_track_change(state: &GameState, ent: u16) -> bool {
    matches!(
        state.kind(ent),
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto)
    )
}

/// CFuncPlat::IsTogglePlat; a track change is always one.
fn is_toggle_plat(state: &GameState, eng: &dyn EngineApi, ent: u16) -> bool {
    is_track_change(state, ent) || motion(eng, ent).3 & SF_PLAT_TOGGLE != 0
}

/// m_flTLength and m_flTWidth are set by the original and read by nothing, so they are not kept.
fn setup(eng: &mut dyn EngineApi, ent: u16, row: &mut Plat) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.angles = [0.0; 3];
    v.solid = SOLID_BSP;
    v.movetype = MOVETYPE_PUSH;
    let (origin, mins, maxs, model) = (v.origin, v.mins, v.maxs, v.model.clone());
    eng.set_origin(ent, origin);
    eng.set_size(ent, mins, maxs);
    eng.set_model(ent, &model);
    let size_z = eng.ent(ent).map_or(0.0, |v| v.size[2]);
    row.pos1 = origin;
    row.pos2 = origin;
    row.pos2[2] = if row.height != 0.0 {
        origin[2] - row.height
    } else {
        (f64::from(origin[2]) - f64::from(size_z) + 8.0) as f32
    };
    if let Some(v) = eng.ent_mut(ent) {
        if v.speed == 0.0 {
            v.speed = 150.0;
        }
    }
    if row.volume == 0.0 {
        row.volume = 0.85;
    }
}

/// The row of a plat from its keys, with the rotation on its toggle row
/// (m_vecFinalAngle.x).
fn new_plat(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &PlatKeys) -> Plat {
    state.toggles.entry(ent).or_default().final_angle[0] = keys.rotation;
    let _ = eng;
    Plat {
        volume: keys.volume,
        height: keys.height,
        wait: keys.wait,
        ..Plat::default()
    }
}

pub(crate) fn func_plat_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncPlat);
    plat_spawn(state, eng, ent, keys)
}

pub(crate) fn func_platrot_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncPlatRot);
    if !plat_spawn(state, eng, ent, keys) {
        return false;
    }
    setup_rotation(state, eng, ent);
    true
}

fn plat_spawn(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &Keys) -> bool {
    if eng.ent(ent).is_none() {
        return false;
    }
    let k = read_keys(keys);
    let mut row = new_plat(state, eng, ent, &k);
    setup(eng, ent, &mut row);
    precache_sounds(eng, ent, &k);
    state.plats.insert(ent, row);
    precache_trigger(state, eng, ent);
    let named = eng.ent(ent).is_some_and(|v| !v.targetname.is_empty());
    let Some(row) = state.plats.get_mut(&ent) else {
        return false;
    };
    if named {
        let pos1 = row.pos1;
        row.use_on = true;
        eng.set_origin(ent, pos1);
        set_toggle_state(state, ent, ToggleState::AtTop);
    } else {
        let pos2 = row.pos2;
        eng.set_origin(ent, pos2);
        set_toggle_state(state, ent, ToggleState::AtBottom);
    }
    true
}

/// After the sounds (`precache_sounds`), a plat that is not a toggle gets its trigger.
fn precache_trigger(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if !is_toggle_plat(state, eng, ent) {
        spawn_inside_trigger(state, eng, ent);
    }
}

/// A trigger box over the plat's top, from its bottom to 8 units above its
/// top. A plat 50 units wide or less gets a trigger 1 unit wide at its middle.
fn spawn_inside_trigger(state: &mut GameState, eng: &mut dyn EngineApi, plat: u16) {
    let Some(trigger) = eng.create_entity() else {
        return;
    };
    let Some((origin, mins, maxs, size)) =
        eng.ent(plat).map(|v| (v.origin, v.mins, v.maxs, v.size))
    else {
        return;
    };
    let (pos1, pos2) = state
        .plats
        .get(&plat)
        .map_or(([0.0; 3], [0.0; 3]), |r| (r.pos1, r.pos2));
    state.set_kind(trigger, Kind::PlatTrigger);
    state.plat_triggers.insert(trigger, plat);
    if let Some(v) = eng.ent_mut(trigger) {
        v.solid = SOLID_TRIGGER;
        v.movetype = MOVETYPE_NONE;
        v.origin = origin;
    }
    let mut tmin = [mins[0] + 25.0, mins[1] + 25.0, mins[2]];
    let mut tmax = [maxs[0] + 25.0, maxs[1] + 25.0, maxs[2] + 8.0];
    let rise = f64::from(pos1[2]) - f64::from(pos2[2]) + 8.0;
    tmin[2] = (f64::from(maxs[2]) + 8.0 - rise) as f32;
    for i in 0..2 {
        if size[i] <= 50.0 {
            let middle = (f64::from(mins[i]) + f64::from(maxs[i])) / 2.0;
            tmin[i] = middle as f32;
            tmax[i] = (middle + 1.0) as f32;
        }
    }
    eng.set_size(trigger, tmin, tmax);
}

/// A living player on a plat at the bottom sends it up. On a plat at the top
/// it holds the plat there for another second.
pub(crate) fn plat_trigger_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    trigger: u16,
    other: u16,
) {
    let Some(&plat) = state.plat_triggers.get(&trigger) else {
        return;
    };
    let Some(o) = eng.ent(other) else {
        return;
    };
    if o.classname != "player" {
        return;
    }
    if !crate::questions::asked_alive(actors.hooks, eng, other) {
        return;
    }
    match toggle_state(state, plat) {
        ToggleState::AtBottom => go_up(state, actors, eng, plat),
        ToggleState::AtTop => {
            if let Some(v) = eng.ent_mut(plat) {
                v.nextthink = v.ltime + 1.0;
            }
        }
        _ => {}
    }
}

/// The Use of a func_plat and a func_platrot.
///
/// A toggle plat goes the other way. Any other plat is used once, to come
/// down from the top where its targetname spawned it.
pub(crate) fn plat_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    if !state.plats.get(&ent).is_some_and(|r| r.use_on) {
        return;
    }
    let ts = toggle_state(state, ent);
    if is_toggle_plat(state, eng, ent) {
        if !should_toggle(use_type, ts == ToggleState::AtBottom) {
            return;
        }
        match ts {
            ToggleState::AtTop => go_down(state, actors, eng, ent),
            ToggleState::AtBottom => go_up(state, actors, eng, ent),
            _ => {}
        }
    } else {
        if let Some(row) = state.plats.get_mut(&ent) {
            row.use_on = false;
        }
        if ts == ToggleState::AtTop {
            go_down(state, actors, eng, ent);
        }
    }
}

/// The plat's moving sound on CHAN_STATIC.
fn play_moving(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = state.plats.get(&ent) {
        with_noises(eng, ent, |eng, noise, _| {
            emit(eng, ent, CHAN_STATIC, noise, row.volume)
        });
    }
}

fn plat_go_down(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    play_moving(state, eng, ent);
    set_toggle_state(state, ent, ToggleState::GoingDown);
    set_move_done(state, ent, MoveDone::PlatHitBottom);
    let dest = state.plats.get(&ent).map_or([0.0; 3], |r| r.pos2);
    let speed = motion(eng, ent).0;
    toggle::linear_move(state, actors, eng, ent, dest, speed);
}

fn plat_go_up(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    play_moving(state, eng, ent);
    set_toggle_state(state, ent, ToggleState::GoingUp);
    set_move_done(state, ent, MoveDone::PlatHitTop);
    let dest = state.plats.get(&ent).map_or([0.0; 3], |r| r.pos1);
    let speed = motion(eng, ent).0;
    toggle::linear_move(state, actors, eng, ent, dest, speed);
}

/// The arrival sounds: the moving sound stops, and the arrived sound plays on CHAN_WEAPON.
fn play_arrived(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = state.plats.get(&ent) {
        with_noises(eng, ent, |eng, noise, noise1| {
            stop(eng, ent, CHAN_STATIC, noise);
            emit(eng, ent, CHAN_WEAPON, noise1, row.volume);
        });
    }
}

fn plat_hit_bottom(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    play_arrived(state, eng, ent);
    set_toggle_state(state, ent, ToggleState::AtBottom);
}

/// A plat that is not a toggle goes down again 3 s later.
fn plat_hit_top(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    play_arrived(state, eng, ent);
    set_toggle_state(state, ent, ToggleState::AtTop);
    if !is_toggle_plat(state, eng, ent) {
        set_think(state, ent, Some(ToggleThink::PlatCallGoDown));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + 3.0;
        }
    }
}

/// The virtual GoDown of a plat, by its class.
///
/// A func_platrot also turns, in the time that the move takes.
pub(crate) fn go_down(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.kind(ent) {
        Some(Kind::FuncPlat) => plat_go_down(state, actors, eng, ent),
        Some(Kind::FuncPlatRot) => {
            plat_go_down(state, actors, eng, ent);
            let start = state.plats.get(&ent).map_or([0.0; 3], |r| r.start);
            let (_, ltime, nextthink, _) = motion(eng, ent);
            rot_move(eng, ent, start, nextthink - ltime);
        }
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto) => {
            track_change_go(state, actors, eng, ent, false)
        }
        _ => {}
    }
}

/// The virtual GoUp of a plat, by its class.
///
/// A func_platrot also turns, in the time that the move takes.
pub(crate) fn go_up(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.kind(ent) {
        Some(Kind::FuncPlat) => plat_go_up(state, actors, eng, ent),
        Some(Kind::FuncPlatRot) => {
            plat_go_up(state, actors, eng, ent);
            let end = state.plats.get(&ent).map_or([0.0; 3], |r| r.end);
            let (_, ltime, nextthink, _) = motion(eng, ent);
            rot_move(eng, ent, end, nextthink - ltime);
        }
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto) => {
            track_change_go(state, actors, eng, ent, true)
        }
        _ => {}
    }
}

/// The virtual HitTop of a plat, by its class.
pub(crate) fn hit_top(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.kind(ent) {
        Some(Kind::FuncPlat) => plat_hit_top(state, eng, ent),
        Some(Kind::FuncPlatRot) => platrot_hit(state, eng, ent, true),
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto) => {
            track_change_hit(state, actors, eng, ent, true)
        }
        _ => {}
    }
}

/// The virtual HitBottom of a plat, by its class.
pub(crate) fn hit_bottom(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.kind(ent) {
        Some(Kind::FuncPlat) => plat_hit_bottom(state, eng, ent),
        Some(Kind::FuncPlatRot) => platrot_hit(state, eng, ent, false),
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto) => {
            track_change_hit(state, actors, eng, ent, false);
        }
        _ => {}
    }
}

/// The plat's own hit, then the turn stops at the end or start angles.
fn platrot_hit(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, top: bool) {
    if top {
        plat_hit_top(state, eng, ent);
    } else {
        plat_hit_bottom(state, eng, ent);
    }
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let angles = if top { row.end } else { row.start };
    if let Some(v) = eng.ent_mut(ent) {
        v.avelocity = [0.0; 3];
        v.angles = angles;
    }
}

/// Turns the plat to `dest` in `time`. Under a tenth of a second the turn is
/// the whole delta per second, and the plat's think moves to a second later.
fn rot_move(eng: &mut dyn EngineApi, ent: u16, dest: [f32; 3], time: f32) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let delta = sub(dest, v.angles);
    if time >= 0.1 {
        v.avelocity = delta.map(|d| d / time);
    } else {
        v.avelocity = delta;
        v.nextthink = v.ltime + 1.0;
    }
}

fn setup_rotation(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let rotation = state.toggles.get(&ent).map_or(0.0, |t| t.final_angle[0]);
    let (start, end) = if rotation != 0.0 {
        toggle::axis_dir(eng, ent);
        let Some((angles, movedir)) = eng.ent(ent).map(|v| (v.angles, v.movedir)) else {
            return;
        };
        (
            angles,
            pathtrack::along(angles, movedir.map(f64::from), f64::from(rotation)),
        )
    } else {
        ([0.0; 3], [0.0; 3])
    };
    if let Some(row) = state.plats.get_mut(&ent) {
        row.start = start;
        row.end = end;
    }
    if let Some(v) = eng.ent_mut(ent) {
        if !v.targetname.is_empty() {
            v.angles = end;
        }
    }
}

/// The blocker takes 1 crush damage, and the plat goes back the way it came.
pub(crate) fn plat_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    multidamage::take_damage(state, actors, eng, other, ent, ent, 1.0, DMG_CRUSH);
    if state.plats.contains_key(&ent) {
        with_noises(eng, ent, |eng, noise, _| stop(eng, ent, CHAN_STATIC, noise));
    }
    match toggle_state(state, ent) {
        ToggleState::GoingUp => go_down(state, actors, eng, ent),
        ToggleState::GoingDown => go_up(state, actors, eng, ent),
        _ => {}
    }
}

pub(crate) fn func_trackchange_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncTrackChange);
    track_change_spawn(state, eng, ent, keys)
}

/// A func_trackautochange has the Spawn of CFuncTrackChange.
pub(crate) fn func_trackautochange_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncTrackAuto);
    track_change_spawn(state, eng, ent, keys)
}

fn track_change_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if eng.ent(ent).is_none() {
        return false;
    }
    let k = read_keys(keys);
    let mut row = new_plat(state, eng, ent, &k);
    row.change = track_change_keys(keys);
    setup(eng, ent, &mut row);
    let (flags, origin) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.spawnflags, v.origin));
    if flags & SF_TRACK_DONT_MOVE != 0 {
        row.pos2[2] = origin[2];
    }
    state.plats.insert(ent, row);
    setup_rotation(state, eng, ent);
    let Some(row) = state.plats.get_mut(&ent) else {
        return false;
    };
    let (pos, ts, angles) = if flags & SF_TRACK_STARTBOTTOM != 0 {
        row.change.target_state = ToggleState::AtTop;
        (row.pos2, ToggleState::AtBottom, row.start)
    } else {
        row.change.target_state = ToggleState::AtBottom;
        (row.pos1, ToggleState::AtTop, row.end)
    };
    row.change.use_enabled = true;
    eng.set_origin(ent, pos);
    set_toggle_state(state, ent, ts);
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
        v.nextthink = v.ltime + 2.0;
    }
    set_think(state, ent, Some(ToggleThink::TrackChangeFind));
    track_change_precache(eng, ent, &k);
    true
}

/// The names of the train and of the two tracks.
fn track_change_keys(keys: &Keys) -> TrackChange {
    let text = |name: &str| last_value(keys, name).unwrap_or("").to_string();
    TrackChange {
        train_name: text("train"),
        top_name: text("toptrack"),
        bottom_name: text("bottomtrack"),
        ..TrackChange::default()
    }
}

/// The alarm, then the plat's sounds. CFuncPlat::Precache and its trigger are skipped.
fn track_change_precache(eng: &mut dyn EngineApi, ent: u16, keys: &PlatKeys) {
    eng.precache_sound(ALARM_SOUND);
    precache_sounds(eng, ent, keys);
}

/// A found edict, as FNullEnt reads it: none for no edict and for the world.
fn by_targetname(eng: &mut dyn EngineApi, name: &str) -> Option<u16> {
    eng.find_entity_by_string(None, EntField::TargetName, name)
        .filter(|&e| e != 0)
}

/// Finds the two tracks and the train by name, takes the node of each track
/// nearest the plat's centre, and sets the tracks' disabled flags.
pub(crate) fn track_change_find(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    // No row means no track change; the rows guarded below always exist in the original.
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let names = [
        row.change.top_name.clone(),
        row.change.bottom_name.clone(),
        row.change.train_name.clone(),
    ];
    let Some(top) = by_targetname(eng, &names[0]) else {
        return;
    };
    let top = pathtrack::instance(state, Some(top));
    if let Some(row) = state.plats.get_mut(&ent) {
        row.change.top = top;
    }
    let Some(bottom) = by_targetname(eng, &names[1]) else {
        return;
    };
    let bottom = pathtrack::instance(state, Some(bottom));
    if let Some(row) = state.plats.get_mut(&ent) {
        row.change.bottom = bottom;
    }
    let Some(train) = by_targetname(eng, &names[2]) else {
        return;
    };
    let train = tracktrain::instance(state, train);
    if let Some(row) = state.plats.get_mut(&ent) {
        row.change.train = train;
    }
    if train.is_none() {
        return;
    }
    let center = eng.ent(ent).map_or([0.0; 3], |v| {
        [0, 1, 2].map(|i| (v.absmin[i] + v.absmax[i]) * 0.5)
    });
    let bottom = bottom.and_then(|b| pathtrack::nearest(state, eng, b, center));
    let top = top.and_then(|t| pathtrack::nearest(state, eng, t, center));
    if let Some(row) = state.plats.get_mut(&ent) {
        row.change.bottom = bottom;
        row.change.top = top;
    }
    let ts = toggle_state(state, ent);
    update_auto_targets(state, actors, eng, ent, ts);
    set_think(state, ent, None);
}

/// The train blocks a move when it is on, or next to, `current` and moving, or
/// stopped too near the plat to ride and too far to be clear of it.
fn evaluate_train(
    state: &GameState,
    eng: &dyn EngineApi,
    ent: u16,
    current: Option<u16>,
) -> TrainCode {
    let train = state.plats.get(&ent).and_then(|r| r.change.train);
    let (Some(current), Some(train)) = (current, train) else {
        return TrainCode::Safe;
    };
    // A found train always has its row and edict; the original would crash without them.
    let Some(row) = state.trains.get(&train) else {
        return TrainCode::Safe;
    };
    let (path, wheels) = (row.path, row.length);
    let (next, previous) = state
        .paths
        .get(&current)
        .map_or((None, None), |p| (p.next, p.previous));
    let on = path == Some(current)
        || (previous.is_some() && path == previous)
        || (next.is_some() && path == next);
    if !on {
        return TrainCode::Safe;
    }
    let Some(t) = eng.ent(train) else {
        return TrainCode::Safe;
    };
    if t.speed != 0.0 {
        return TrainCode::Blocking;
    }
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    // Compared unrounded.
    let length = length_2d_f64(unrounded(origin, t.origin));
    if length < f64::from(wheels) {
        TrainCode::Following
    } else if length > 150.0 + f64::from(wheels) {
        TrainCode::Safe
    } else {
        TrainCode::Blocking
    }
}

/// The transpose of the angles' basis, with right flipped to left. It stays in `gpGlobals`.
fn make_inv_vectors(angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let [mut f, r, mut u] = crate::make_vectors(angles);
    let mut r = r.map(|c| -c);
    std::mem::swap(&mut f[1], &mut r[0]);
    std::mem::swap(&mut f[2], &mut u[0]);
    std::mem::swap(&mut r[2], &mut u[1]);
    crate::set_global_vectors([f, r, u]);
    (f, r, u)
}

/// The train rides the plat: it takes the plat's velocities, thinks when the
/// plat's move ends, and adds the velocity that turns it about the plat.
fn update_train(state: &GameState, eng: &mut dyn EngineApi, ent: u16, dest: [f32; 3]) {
    let Some(train) = state.plats.get(&ent).and_then(|r| r.change.train) else {
        return;
    };
    let Some((velocity, avelocity, origin, angles, time)) = eng.ent(ent).map(|v| {
        (
            v.velocity,
            v.avelocity,
            v.origin,
            v.angles,
            f64::from(v.nextthink) - f64::from(v.ltime),
        )
    }) else {
        return;
    };
    let Some(train_ltime) = eng.ent_mut(train).map(|t| {
        t.velocity = velocity;
        t.avelocity = avelocity;
        t.ltime
    }) else {
        return;
    };
    let at = (f64::from(train_ltime) + time) as f32;
    tracktrain::next_think(eng, train, at, false);
    if time <= 0.0 {
        return;
    }
    let train_origin = eng.ent(train).map_or([0.0; 3], |v| v.origin);
    let offset = sub(train_origin, origin);
    let (f, r, u) = make_inv_vectors(sub(dest, angles));
    // `time` is stored as a float, 1.0 / time is not.
    let k = 1.0 / f64::from(time as f32);
    let local = [dot(offset, f), dot(offset, r), dot(offset, u)];
    if let Some(t) = eng.ent_mut(train) {
        t.velocity = std::array::from_fn(|i| {
            ((local[i] - f64::from(offset[i])) * k + f64::from(velocity[i])) as f32
        });
    }
}

/// No move while the train blocks. A plat that does not move only turns.
fn track_change_go(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    up: bool,
) {
    let Some(code) = state.plats.get(&ent).map(|r| r.change.code) else {
        return;
    };
    if code == TrainCode::Blocking {
        return;
    }
    let going = if up {
        ToggleState::GoingUp
    } else {
        ToggleState::GoingDown
    };
    update_auto_targets(state, actors, eng, ent, going);
    let Some((start, end)) = state.plats.get(&ent).map(|r| (r.start, r.end)) else {
        return;
    };
    let dest = if up { end } else { start };
    let done = if up {
        MoveDone::PlatHitTop
    } else {
        MoveDone::PlatHitBottom
    };
    let (speed, _, _, flags) = motion(eng, ent);
    if flags & SF_TRACK_DONT_MOVE != 0 {
        set_move_done(state, ent, done);
        set_toggle_state(state, ent, going);
        toggle::angular_move(state, actors, eng, ent, dest, speed);
    } else {
        if up {
            plat_go_up(state, actors, eng, ent);
        } else {
            plat_go_down(state, actors, eng, ent);
        }
        set_move_done(state, ent, done);
        let (_, ltime, nextthink, _) = motion(eng, ent);
        rot_move(eng, ent, dest, nextthink - ltime);
    }
    if code == TrainCode::Following {
        update_train(state, eng, ent, dest);
        if let Some(t) = state.plats.get(&ent).and_then(|r| r.change.train) {
            if let Some(row) = state.trains.get_mut(&t) {
                row.path = None;
            }
        }
    }
}

/// The virtual UpdateAutoTargets, by class.
fn update_auto_targets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    ts: ToggleState,
) {
    if state.kind(ent) == Some(Kind::FuncTrackAuto) {
        auto_update_targets(state, actors, eng, ent);
    } else {
        change_update_targets(state, eng, ent, ts);
    }
}

fn set_disabled(eng: &mut dyn EngineApi, node: u16, disabled: bool) {
    if let Some(v) = eng.ent_mut(node) {
        if disabled {
            v.spawnflags |= SF_PATH_DISABLED;
        } else {
            v.spawnflags &= !SF_PATH_DISABLED;
        }
    }
}

/// The track at the plat's end is enabled, the other disabled.
fn change_update_targets(state: &GameState, eng: &mut dyn EngineApi, ent: u16, ts: ToggleState) {
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let (Some(top), Some(bottom)) = (row.change.top, row.change.bottom) else {
        return;
    };
    set_disabled(eng, top, ts != ToggleState::AtTop);
    set_disabled(eng, bottom, ts != ToggleState::AtBottom);
}

/// The node after the track the plat is to go to is enabled, and the node
/// after the other is disabled. A train that follows and stands is started.
fn auto_update_targets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let (Some(top), Some(bottom)) = (row.change.top, row.change.bottom) else {
        return;
    };
    let (code, train) = (row.change.code, row.change.train);
    let (target, other) = if row.change.target_state == ToggleState::AtTop {
        (
            pathtrack::get_next(state, eng, top),
            pathtrack::get_next(state, eng, bottom),
        )
    } else {
        (
            pathtrack::get_next(state, eng, bottom),
            pathtrack::get_next(state, eng, top),
        )
    };
    if let Some(target) = target {
        set_disabled(eng, target, false);
        if let Some(train) = train {
            if code == TrainCode::Following && eng.ent(train).is_some_and(|v| v.speed == 0.0) {
                tracktrain::tracktrain_use(state, actors, eng, train, UseType::On);
            }
        }
    }
    if let Some(other) = other {
        set_disabled(eng, other, true);
    }
}

/// The Use of a func_trackchange and a func_trackautochange, by class.
///
/// A plat at one end goes to the other. It sounds its alarm and stays when the train is in the
/// way.
pub(crate) fn track_change_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    if state.kind(ent) == Some(Kind::FuncTrackAuto) {
        auto_use(state, actors, eng, ent, activator, use_type);
        return;
    }
    let ts = toggle_state(state, ent);
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let current = match ts {
        ToggleState::AtTop => row.change.top,
        ToggleState::AtBottom => row.change.bottom,
        _ => return,
    };
    let code = evaluate_train(state, eng, ent, current);
    let Some(row) = state.plats.get_mut(&ent) else {
        return;
    };
    row.change.code = code;
    if code == TrainCode::Blocking {
        emit(eng, ent, CHAN_VOICE, ALARM_SOUND, VOL_NORM);
        return;
    }
    row.change.use_enabled = false;
    if ts == ToggleState::AtTop {
        go_down(state, actors, eng, ent);
    } else {
        go_up(state, actors, eng, ent);
    }
}

/// Used by its train, the plat carries a following train to the other track.
/// Used by anything else, it flips the track it is to go to, unless the train
/// is on that track's next node.
fn auto_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let ts = toggle_state(state, ent);
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    if !row.change.use_enabled {
        return;
    }
    let mut target = match ts {
        ToggleState::AtTop => row.change.top,
        ToggleState::AtBottom => row.change.bottom,
        _ => None,
    };
    let (target_state, train) = (row.change.target_state, row.change.train);
    // The original would crash on a null pActivator.
    let by_train = activator
        .and_then(|a| eng.ent(a))
        .is_some_and(|v| v.classname == "func_tracktrain");
    if by_train {
        let code = evaluate_train(state, eng, ent, target);
        let Some(row) = state.plats.get_mut(&ent) else {
            return;
        };
        row.change.code = code;
        if code == TrainCode::Following && ts != target_state {
            row.change.use_enabled = false;
            if ts == ToggleState::AtTop {
                go_down(state, actors, eng, ent);
            } else {
                go_up(state, actors, eng, ent);
            }
        }
        return;
    }
    if let Some(t) = target {
        target = pathtrack::get_next(state, eng, t);
    }
    // The original reads m_train->m_ppath with no check and would crash with no train; the path is
    // none here.
    let train_path = train
        .and_then(|t| state.trains.get(&t))
        .and_then(|r| r.path);
    // ShouldToggle takes m_targetState as the BOOL: TS_AT_TOP is 0.
    if target.is_some()
        && train_path != target
        && should_toggle(use_type, target_state != ToggleState::AtTop)
    {
        if let Some(row) = state.plats.get_mut(&ent) {
            row.change.target_state = if target_state == ToggleState::AtTop {
                ToggleState::AtBottom
            } else {
                ToggleState::AtTop
            };
        }
    }
    auto_update_targets(state, actors, eng, ent);
}

/// The plat's own hit; a following train is put on the track at the plat; the
/// tracks' flags are set, and the plat takes a Use again.
fn track_change_hit(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    top: bool,
) {
    platrot_hit(state, eng, ent, top);
    let Some(row) = state.plats.get(&ent) else {
        return;
    };
    let track = if top {
        row.change.top
    } else {
        row.change.bottom
    };
    if row.change.code == TrainCode::Following {
        // CFuncTrackTrain::SetTrack: the node of the track nearest the train.
        if let (Some(train), Some(track)) = (row.change.train, track) {
            let origin = eng.ent(train).map_or([0.0; 3], |v| v.origin);
            let path = pathtrack::nearest(state, eng, track, origin);
            if let Some(t) = state.trains.get_mut(&train) {
                t.path = path;
            }
        }
    }
    set_think(state, ent, None);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = -1.0;
    }
    let ts = toggle_state(state, ent);
    update_auto_targets(state, actors, eng, ent, ts);
    if let Some(row) = state.plats.get_mut(&ent) {
        row.change.use_enabled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::consts::DAMAGE_YES;
    use crate::double::Double;

    fn engine() -> Double {
        let mut eng = Double::new(24);
        eng.set_time(10.0);
        eng
    }

    /// The keys of `e`, with the entvars ones applied to its pev first, as the
    /// spawn path does.
    fn keyed(eng: &mut Double, e: u16, kv: &[(&str, &str)]) -> Vec<(String, String)> {
        kv.iter()
            .map(|(k, v)| {
                crate::entvars::apply(eng, e, k, v);
                (k.to_string(), v.to_string())
            })
            .collect()
    }

    /// A brush at `origin`, 128 units square and 16 high.
    fn brush(eng: &mut Double, origin: [f32; 3]) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot");
        v.model = "*1".to_string();
        v.origin = origin;
        v.mins = [-64.0, -64.0, -8.0];
        v.maxs = [64.0, 64.0, 8.0];
        v.size = [128.0, 128.0, 16.0];
        e
    }

    fn state_of(state: &GameState, e: u16) -> ToggleState {
        state.toggles[&e].state
    }

    /// Runs the brush's think at its nextthink, as the engine does for a pusher.
    fn think_at_nextthink(state: &mut GameState, eng: &mut Double, e: u16) {
        let v = eng.ent_mut(e).expect("the brush");
        v.ltime = v.nextthink;
        toggle::think(
            state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            eng,
            e,
        );
    }

    /// A func_plat 92 units high with the bigmove1 and bigstop1 sounds, at its bottom.
    fn plat(state: &mut GameState, eng: &mut Double) -> u16 {
        let e = brush(eng, [0.0, 0.0, 100.0]);
        let k = keyed(
            eng,
            e,
            &[("height", "92"), ("movesnd", "1"), ("stopsnd", "1")],
        );
        assert!(func_plat_spawn(state, eng, e, &k));
        e
    }

    fn player(eng: &mut Double) -> u16 {
        let p = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(p).expect("the slot");
        v.classname = "player".to_string();
        v.health = 100.0;
        p
    }

    type Sound = (u16, i32, String, f32, f32, i32, i32);

    fn sound(e: u16, chan: i32, sample: &str, vol: f32, attn: f32, flags: i32) -> Sound {
        (e, chan, sample.to_string(), vol, attn, flags, PITCH_NORM)
    }

    /// A player on the trigger sends the plat at the bottom up at 150 with the move sound; at the
    /// top the move sound stops and the stop sound plays on CHAN_WEAPON; 3 s later it goes down
    /// again.
    #[test]
    fn a_plat_rises_when_a_player_steps_on_it_and_returns_after_the_wait() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = plat(&mut state, &mut eng);
        assert_eq!(
            eng.precached_sounds,
            vec![
                "plats/bigmove1.wav".to_string(),
                "plats/bigstop1.wav".to_string()
            ]
        );
        assert_eq!(eng.ent(e).unwrap().origin, [0.0, 0.0, 8.0]);
        assert_eq!(state_of(&state, e), ToggleState::AtBottom);
        let trigger = *state
            .plat_triggers
            .keys()
            .next()
            .expect("the plat's trigger");
        let t = eng.ent(trigger).unwrap();
        assert_eq!(
            (t.solid, t.mins, t.maxs),
            (SOLID_TRIGGER, [-39.0, -39.0, -84.0], [89.0, 89.0, 16.0])
        );

        let p = player(&mut eng);
        plat_trigger_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            trigger,
            p,
        );
        assert_eq!(state_of(&state, e), ToggleState::GoingUp);
        assert_eq!(eng.ent(e).unwrap().velocity, [0.0, 0.0, 150.0]);
        assert_eq!(
            eng.sounds,
            vec![sound(
                e,
                CHAN_STATIC,
                "plats/bigmove1.wav",
                0.85,
                ATTN_NORM,
                0
            )]
        );
        eng.sounds.clear();

        think_at_nextthink(&mut state, &mut eng, e);
        assert_eq!(state_of(&state, e), ToggleState::AtTop);
        assert_eq!(eng.ent(e).unwrap().origin, [0.0, 0.0, 100.0]);
        assert_eq!(
            eng.sounds,
            vec![
                sound(e, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(e, CHAN_WEAPON, "plats/bigstop1.wav", 0.85, ATTN_NORM, 0),
            ]
        );
        let v = eng.ent(e).unwrap();
        assert_eq!(v.nextthink, v.ltime + 3.0);
        eng.sounds.clear();

        // A player still on it holds it up another second.
        plat_trigger_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            trigger,
            p,
        );
        let v = eng.ent(e).unwrap();
        assert_eq!(v.nextthink, v.ltime + 1.0);

        think_at_nextthink(&mut state, &mut eng, e);
        assert_eq!(state_of(&state, e), ToggleState::GoingDown);
        assert_eq!(eng.ent(e).unwrap().velocity, [0.0, 0.0, -150.0]);
        think_at_nextthink(&mut state, &mut eng, e);
        assert_eq!(state_of(&state, e), ToggleState::AtBottom);
        assert_eq!(eng.ent(e).unwrap().origin, [0.0, 0.0, 8.0]);
    }

    /// The volume key is kept within 0 and 1, and a volume of 0 is the default of 0.85.
    #[test]
    fn the_volume_key_stays_within_the_full_volume() {
        for (key, volume) in [("2.5", 1.0), ("-0.5", 0.85), ("0.5", 0.5)] {
            let mut state = GameState::default();
            let mut eng = engine();
            let e = brush(&mut eng, [0.0, 0.0, 100.0]);
            let k = keyed(&mut eng, e, &[("movesnd", "1"), ("volume", key)]);
            assert!(func_plat_spawn(&mut state, &mut eng, e, &k));
            play_moving(&state, &mut eng, e);
            assert_eq!(eng.sounds.last().unwrap().3, volume, "volume {key}");
        }
    }

    /// A dead player does not call the plat.
    #[test]
    fn a_dead_player_does_not_call_the_plat() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = plat(&mut state, &mut eng);
        let trigger = *state
            .plat_triggers
            .keys()
            .next()
            .expect("the plat's trigger");
        let p = player(&mut eng);
        eng.ent_mut(p).unwrap().health = 0.0;
        plat_trigger_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            trigger,
            p,
        );
        assert_eq!(state_of(&state, e), ToggleState::AtBottom);
    }

    /// A blocked plat does 1 crush damage, stops its move sound and goes back.
    #[test]
    fn a_blocked_plat_hurts_the_blocker_and_reverses() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = plat(&mut state, &mut eng);
        let trigger = *state
            .plat_triggers
            .keys()
            .next()
            .expect("the plat's trigger");
        let p = player(&mut eng);
        plat_trigger_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            trigger,
            p,
        );
        let blocker = eng.create_entity().expect("a slot");
        crate::actors::living(&mut eng, blocker);
        assert_eq!(eng.ent(blocker).unwrap().takedamage, DAMAGE_YES);
        eng.set_origin(e, [0.0, 0.0, 50.0]);
        eng.sounds.clear();

        plat_blocked(
            &mut state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            blocker,
        );
        assert_eq!(eng.ent(blocker).unwrap().health, 99.0);
        assert_eq!(state_of(&state, e), ToggleState::GoingDown);
        assert_eq!(eng.ent(e).unwrap().velocity, [0.0, 0.0, -150.0]);
        assert_eq!(
            eng.sounds,
            vec![
                sound(e, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(e, CHAN_STATIC, "plats/bigmove1.wav", 0.85, ATTN_NORM, 0),
            ]
        );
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
        let v = eng.ent_mut(e).expect("the slot");
        v.origin = origin;
        v.targetname = name.to_string();
        v.target = target.to_string();
        assert!(pathtrack::path_track_spawn(state, eng, e, &[]));
        e
    }

    fn disabled(eng: &Double, node: u16) -> bool {
        eng.ent(node).unwrap().spawnflags & SF_PATH_DISABLED != 0
    }

    /// A func_trackchange at the top track lifts a stopped func_tracktrain standing on it down to
    /// the bottom track: the train rides with the plat's velocity, and at the bottom it is on the
    /// bottom track, which is enabled while the top one is disabled.
    #[test]
    fn a_trackchange_carries_a_tracktrain_between_tracks() {
        let mut state = GameState::default();
        let mut eng = engine();
        let top = node(&mut state, &mut eng, "top", [0.0, 0.0, 100.0], "topnext");
        node(&mut state, &mut eng, "topnext", [300.0, 0.0, 100.0], "");
        let bottom = node(&mut state, &mut eng, "bot", [0.0, 0.0, 0.0], "botnext");
        node(&mut state, &mut eng, "botnext", [300.0, 0.0, 0.0], "");
        pathtrack::activate_all(&mut state, &mut eng);

        let train = eng.create_entity().expect("a slot");
        {
            let v = eng.ent_mut(train).unwrap();
            v.classname = "func_tracktrain".to_string();
            v.targetname = "tr".to_string();
            v.target = "top".to_string();
        }
        let k = keyed(&mut eng, train, &[("wheels", "64")]);
        assert!(tracktrain::func_tracktrain_spawn(
            &mut state, &mut eng, train, &k
        ));
        tracktrain::think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            train,
        );
        assert_eq!(state.trains[&train].path, Some(top));

        let e = brush(&mut eng, [0.0, 0.0, 100.0]);
        {
            let v = eng.ent_mut(e).unwrap();
            v.targetname = "chg".to_string();
            v.absmin = [-64.0, -64.0, 92.0];
            v.absmax = [64.0, 64.0, 108.0];
        }
        let k = keyed(
            &mut eng,
            e,
            &[
                ("train", "tr"),
                ("toptrack", "top"),
                ("bottomtrack", "bot"),
                ("height", "100"),
                ("speed", "50"),
            ],
        );
        assert!(func_trackchange_spawn(&mut state, &mut eng, e, &k));
        assert_eq!(state_of(&state, e), ToggleState::AtTop);
        assert!(eng.precached_sounds.contains(&ALARM_SOUND.to_string()));
        assert_eq!(state.toggles[&e].think, Some(ToggleThink::TrackChangeFind));

        think_at_nextthink(&mut state, &mut eng, e);
        let change = &state.plats[&e].change;
        assert_eq!(
            (change.top, change.bottom, change.train),
            (Some(top), Some(bottom), Some(train))
        );
        assert!(!disabled(&eng, top));
        assert!(disabled(&eng, bottom));

        track_change_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            UseType::Toggle,
        );
        assert_eq!(state.plats[&e].change.code, TrainCode::Following);
        assert_eq!(state_of(&state, e), ToggleState::GoingDown);
        assert_eq!(eng.ent(e).unwrap().velocity, [0.0, 0.0, -50.0]);
        assert_eq!(eng.ent(train).unwrap().velocity, [0.0, 0.0, -50.0]);
        assert_eq!(state.trains[&train].path, None);
        assert!(disabled(&eng, top) && disabled(&eng, bottom));
        // A use while it moves does nothing.
        track_change_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            UseType::Toggle,
        );
        assert_eq!(state_of(&state, e), ToggleState::GoingDown);

        // The engine pushes the train down with the plat.
        let at = eng.ent(train).unwrap().origin;
        eng.set_origin(train, [at[0], at[1], at[2] - 100.0]);
        think_at_nextthink(&mut state, &mut eng, e);
        assert_eq!(state_of(&state, e), ToggleState::AtBottom);
        assert_eq!(eng.ent(e).unwrap().origin, [0.0, 0.0, 0.0]);
        assert_eq!(state.trains[&train].path, Some(bottom));
        assert!(disabled(&eng, top));
        assert!(!disabled(&eng, bottom));
        assert!(state.plats[&e].change.use_enabled);
    }

    /// The sums of UpdateTrain are rounded once, when the velocity is stored.
    #[test]
    fn trackchange_turn_uses_engine_float_angle_vectors_for_train_velocity() {
        let mut state = GameState::default();
        let mut eng = engine();
        let change = eng.create_entity().expect("a slot");
        let train = eng.create_entity().expect("a slot");
        {
            let v = eng.ent_mut(change).unwrap();
            v.nextthink = 4.0;
            v.velocity = [10.0, 20.0, 30.0];
            v.avelocity = [1.0, 2.0, 3.0];
            v.angles = [-12.34567, -98.76543, 43.21098];
        }
        eng.ent_mut(train).unwrap().origin = [100_000.0, 200_000.0, -300_000.0];
        state.plats.insert(
            change,
            Plat {
                change: TrackChange {
                    train: Some(train),
                    ..TrackChange::default()
                },
                ..Plat::default()
            },
        );

        update_train(&state, &mut eng, change, [0.0; 3]);
        let train = eng.ent(train).unwrap();
        assert_eq!(
            train.velocity.map(f32::to_bits),
            [3324845742, 3341120590, 3330672983]
        );
        assert_eq!(train.nextthink, 4.0);
        assert_eq!(train.avelocity, [1.0, 2.0, 3.0]);
    }

    /// A moving train on the plat's track blocks it: the use plays the alarm and the plat stays.
    #[test]
    fn a_moving_train_blocks_a_trackchange() {
        let mut state = GameState::default();
        let mut eng = engine();
        let top = node(&mut state, &mut eng, "top", [0.0, 0.0, 100.0], "");
        node(&mut state, &mut eng, "bot", [0.0, 0.0, 0.0], "");
        pathtrack::activate_all(&mut state, &mut eng);
        let train = eng.create_entity().expect("a slot");
        eng.ent_mut(train).unwrap().targetname = "tr".to_string();
        assert!(tracktrain::func_tracktrain_spawn(
            &mut state,
            &mut eng,
            train,
            &[]
        ));
        state.trains.get_mut(&train).unwrap().path = Some(top);
        eng.ent_mut(train).unwrap().speed = 20.0;
        let e = brush(&mut eng, [0.0, 0.0, 100.0]);
        let k = keyed(
            &mut eng,
            e,
            &[
                ("train", "tr"),
                ("toptrack", "top"),
                ("bottomtrack", "bot"),
                ("height", "100"),
            ],
        );
        assert!(func_trackchange_spawn(&mut state, &mut eng, e, &k));
        think_at_nextthink(&mut state, &mut eng, e);
        eng.sounds.clear();

        track_change_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
            UseType::Toggle,
        );
        assert_eq!(state_of(&state, e), ToggleState::AtTop);
        assert_eq!(
            eng.sounds,
            vec![sound(e, CHAN_VOICE, ALARM_SOUND, VOL_NORM, ATTN_NORM, 0)]
        );
    }

    /// EvaluateTrain compares the double distance with the wheels: this train is just nearer than
    /// its 20 units, so it rides. A float distance is 20, which blocks.
    #[test]
    fn a_train_just_inside_its_wheels_distance_rides_the_plat() {
        let mut state = GameState::default();
        let mut eng = engine();
        let top = node(&mut state, &mut eng, "top", [0.0; 3], "");
        let plat = brush(&mut eng, [0.0; 3]);
        let train = brush(&mut eng, [f32::from_bits(0x419f_ccc4), 1.0, 0.0]);
        let row = crate::tracktrain::TrackTrain {
            length: 20.0,
            path: Some(top),
            ..Default::default()
        };
        state.trains.insert(train, row);
        state.plats.entry(plat).or_default().change.train = Some(train);
        let code = evaluate_train(&state, &eng, plat, Some(top));
        assert_eq!(code, TrainCode::Following);
    }
}
