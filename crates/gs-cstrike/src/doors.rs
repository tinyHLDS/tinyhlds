//! CBaseDoor and CRotDoor: func_door, func_water, and func_door_rotating. A door moves between two
//! points, or turns between two angles, on the CBaseToggle movement in toggle.rs. It opens when
//! touched or used, waits, and closes again. A blocked door reverses.

use gs_hooks::surface::{EngineApi, EntField};

use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::multidamage;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_STATIC, DEAD_NO, DMG_CRUSH, DMG_GENERIC, MOVETYPE_PUSH, PITCH_NORM,
    SND_STOP, SOLID_BSP, SOLID_NOT, VOL_NORM,
};
use crate::entity::{EntRef, GameState};
use crate::entvars::{atof, atof_f64, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, use_targets};
use crate::kind::{Kind, UseType};
use crate::pathtrack::{along, unrounded};
use crate::player::time_damage;
use crate::toggle::{self, MoveDone, ToggleState, ToggleThink};
use crate::trigger::last_value;

/// The `spawnflags` of a door.
pub(crate) const SF_DOOR_START_OPEN: i32 = 1 << 0;
pub(crate) const SF_DOOR_ROTATE_BACKWARDS: i32 = 1 << 1;
pub(crate) const SF_DOOR_PASSABLE: i32 = 1 << 3;
pub(crate) const SF_DOOR_ROTATE_ONEWAY: i32 = 1 << 4;
pub(crate) const SF_DOOR_NO_AUTO_RETURN: i32 = 1 << 5;
pub(crate) const SF_DOOR_USE_ONLY: i32 = 1 << 8;
/// Only a player can touch the door open.
const SF_DOOR_TOUCH_ONLY_CLIENTS: i32 = 1 << 10;
pub(crate) const SF_DOOR_ROTATE_Z: i32 = 1 << 6;
pub(crate) const SF_DOOR_ROTATE_X: i32 = 1 << 7;
/// BIT(31): the door is a func_water, and is silent.
pub(crate) const SF_DOOR_ACTUALLY_WATER: i32 = i32::MIN;

/// The one key of CBaseDoor::KeyValue that sets an entvars field (`read_keys` takes the rest).
/// WaveHeight parses as double, multiplies by `1.0 / 8.0`, then rounds once into `pev->scale`.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key != "WaveHeight" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.scale = (atof_f64(value) * (1.0 / 8.0)) as f32;
    }
    true
}

/// DOOR_SOUNDWAIT: the wait before a lock sound plays again.
const DOOR_SOUNDWAIT: f32 = 3.0;
/// The least time between two Blocked calls that reverse a door.
const CHECK_BLOCKED_INTERVAL: f32 = 0.25;

/// locksound_t, the sounds and sentence groups a locked or unlocked door plays.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct LockSounds {
    pub(crate) locked: Option<String>,
    pub(crate) unlocked: Option<String>,
    pub(crate) locked_sentence: Option<String>,
    pub(crate) unlocked_sentence: Option<String>,
    /// flwaitSound: the time before which the next lock sound is not played.
    pub(crate) wait_sound: f32,
    pub(crate) wait_sentence: f32,
    pub(crate) locked_pick: i32,
    pub(crate) unlocked_pick: i32,
    pub(crate) locked_eof: bool,
    pub(crate) unlocked_eof: bool,
}

/// A door's fields, as CBaseDoor holds them. The wait, lip, and distance are the CBaseToggle
/// fields. Its `dmg` and `netname` are the entvars the map keys set.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Door {
    /// m_vecPosition1: the closed point of a linear door.
    pub(crate) pos1: [f32; 3],
    /// m_vecPosition2: the open point of a linear door.
    pub(crate) pos2: [f32; 3],
    /// m_vecAngle1: the closed angle of a rotating door.
    pub(crate) angle1: [f32; 3],
    /// m_vecAngle2: the open angle of a rotating door.
    pub(crate) angle2: [f32; 3],
    /// m_flLip: the lip left at the end of a linear move.
    pub(crate) lip: f32,
    /// m_flWait: the wait before the door returns. -1 never returns.
    pub(crate) wait: f32,
    /// m_flMoveDistance: the degrees a rotating door turns.
    pub(crate) distance: f32,
    /// m_bHealthValue: the health a player gets for opening the door.
    pub(crate) health_value: u8,
    /// m_bMoveSnd, retained to distinguish a real sample from common/null.wav.
    move_sound_index: u8,
    /// m_bStopSnd, retained to distinguish a real sample from common/null.wav.
    stop_sound_index: u8,
    pub(crate) locks: LockSounds,
    /// Whether the door has its touch. A door with `SF_DOOR_USE_ONLY` does not.
    pub(crate) touch: bool,
    /// m_lastBlockedTimestamp.
    pub(crate) last_blocked: f32,
}

/// CMomentaryDoor's independent fields.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MomentaryDoor {
    pub(crate) pos1: [f32; 3],
    pub(crate) pos2: [f32; 3],
    pub(crate) lip: f32,
}

/// The keys keep `movesnd` (a byte, m_bMoveSnd) and drop
/// `stopsnd` and `healthvalue`; Precache runs last.
pub(crate) fn momentary_door_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::MomentaryDoor);
    toggle::read_keys(state, ent, keys);
    let lip = last_value(keys, "lip").map_or(0.0, atof);
    let sound = last_value(keys, "movesnd").map_or(0, atoi) as u8;
    toggle::set_movedir(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_BSP;
    v.movetype = MOVETYPE_PUSH;
    let (origin, model) = (v.origin, v.model.clone());
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    if v.dmg == 0.0 {
        v.dmg = 2.0;
    }
    let Some(v) = eng.ent(ent) else { return false };
    let pos1 = v.origin;
    let mut row = MomentaryDoor {
        pos1,
        pos2: toggle::end_position(v, lip),
        lip,
    };
    if v.spawnflags & SF_DOOR_START_OPEN != 0 {
        eng.set_origin(ent, row.pos2);
        row.pos2 = row.pos1;
        row.pos1 = eng.ent(ent).map_or(pos1, |e| e.origin);
    }
    // CMomentaryDoor::Precache: noiseMoving only.
    let move_sound = if (1..=8).contains(&sound) {
        format!("doors/doormove{sound}.wav")
    } else {
        "common/null.wav".into()
    };
    if (1..=8).contains(&sound) {
        eng.precache_sound(&move_sound);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.noise1 = move_sound;
    }
    state.momentary_doors.insert(ent, row);
    true
}

/// Only USE_SET moves it: to the value's point between its ends, in 0.1 s. Its DoorMoveDone is `#if
/// 0` in the original, so the move ends with no callback.
pub(crate) fn momentary_door_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let UseType::Set(value) = use_type else {
        return;
    };
    let Some(row) = state.momentary_doors.get(&ent) else {
        return;
    };
    // Not f32::min: a NaN value stays NaN, as `if (value > 1.0f)` leaves it.
    let value = if value > 1.0 { 1.0 } else { value };
    let dest = along(row.pos1, unrounded(row.pos2, row.pos1), value.into());
    let Some(v) = eng.ent(ent) else { return };
    let delta = unrounded(dest, v.origin);
    // Vector::Length is real_t: the double length over 0.1f, rounded to float once.
    let speed = (toggle::length_f64(delta) / f64::from(0.1f32)) as f32;
    if speed == 0.0 {
        return;
    }
    if v.nextthink < v.ltime || v.nextthink == 0.0 {
        let noise = v.noise1.clone();
        eng.emit_sound(ent, CHAN_STATIC, &noise, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
    }
    toggle::linear_move(state, actors, eng, ent, dest, speed);
}

/// The table of button and door sounds.
/// Door locks use it, and so do the buttons.
pub(crate) fn button_sound(sound: i32) -> &'static str {
    match sound {
        0 => "common/null.wav",
        1 => "buttons/button1.wav",
        2 => "buttons/button2.wav",
        3 => "buttons/button3.wav",
        4 => "buttons/button4.wav",
        5 => "buttons/button5.wav",
        6 => "buttons/button6.wav",
        7 => "buttons/button7.wav",
        8 => "buttons/button8.wav",
        9 => "buttons/button9.wav",
        10 => "buttons/button10.wav",
        11 => "buttons/button11.wav",
        12 => "buttons/latchlocked1.wav",
        13 => "buttons/latchunlocked1.wav",
        14 => "buttons/lightswitch2.wav",
        21 => "buttons/lever1.wav",
        22 => "buttons/lever2.wav",
        23 => "buttons/lever3.wav",
        24 => "buttons/lever4.wav",
        25 => "buttons/lever5.wav",
        _ => "buttons/button9.wav",
    }
}

pub(crate) fn play_lock_sounds(
    sentences: &crate::sentences::SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    ls: &mut LockSounds,
    locked: bool,
    sound_wait: f32,
) {
    let time = eng.time();
    let (sample, sentence, eof, pick) = if locked {
        (
            ls.locked.clone(),
            ls.locked_sentence.clone(),
            ls.locked_eof,
            ls.locked_pick,
        )
    } else {
        (
            ls.unlocked.clone(),
            ls.unlocked_sentence.clone(),
            ls.unlocked_eof,
            ls.unlocked_pick,
        )
    };
    let play_sound = sample.is_some() && time > ls.wait_sound;
    let play_sentence = sentence.is_some() && !eof && time > ls.wait_sentence;
    if play_sound {
        eng.emit_sound(
            ent,
            CHAN_ITEM,
            sample.as_deref().unwrap_or_default(),
            if play_sentence { 0.25 } else { VOL_NORM },
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        ls.wait_sound = time + sound_wait;
    }
    if play_sentence {
        let next = crate::sentences::play_sequential(
            sentences,
            eng,
            ent,
            sentence.as_deref().unwrap_or_default(),
            0.85,
            ATTN_NORM,
            0,
            PITCH_NORM,
            pick,
        );
        if locked {
            ls.locked_eof = pick == next;
            ls.locked_pick = next;
            ls.unlocked_pick = 0;
        } else {
            ls.unlocked_eof = pick == next;
            ls.unlocked_pick = next;
            ls.locked_pick = 0;
        }
        ls.wait_sentence = time + 6.0;
    }
}

/// The move sound of a door, by its `movesnd` key. Sounds 1 to 10 are doormove1 to doormove10. Any
/// other value is common/null.wav.
fn move_sound_name(sound: u8) -> String {
    if (1..=10).contains(&sound) {
        format!("doors/doormove{sound}.wav")
    } else {
        "common/null.wav".to_string()
    }
}

/// The stop sound of a door, by its `stopsnd` key. Sounds 1 to 8 are
/// doorstop1 to doorstop8; any other value is common/null.wav.
fn stop_sound_name(sound: u8) -> String {
    if (1..=8).contains(&sound) {
        format!("doors/doorstop{sound}.wav")
    } else {
        "common/null.wav".to_string()
    }
}

/// `key_value` takes WaveHeight, and `skin` is an entvars key. The rest are read here, with
/// CBaseToggle::KeyValue. The master goes on the toggle row.
fn read_keys(state: &mut GameState, ent: u16, keys: &Keys) -> Door {
    let int = |name: &str| last_value(keys, name).map_or(0, atoi);
    let byte = |name: &str| int(name) as u8;
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let lock_sound = |name: &str| {
        let sound = byte(name);
        (sound != 0).then(|| button_sound(i32::from(sound)).to_string())
    };
    let move_sound_index = byte("movesnd");
    let stop_sound_index = byte("stopsnd");
    let sentence = |name: &str, groups: &[&str]| {
        byte(name)
            .checked_sub(1)
            .and_then(|i| groups.get(usize::from(i)))
            .map(|s| (*s).to_string())
    };
    toggle::read_keys(state, ent, keys);
    Door {
        lip: float("lip"),
        wait: float("wait"),
        distance: float("distance"),
        health_value: byte("healthvalue"),
        move_sound_index,
        stop_sound_index,
        locks: LockSounds {
            locked: lock_sound("locked_sound"),
            unlocked: lock_sound("unlocked_sound"),
            locked_sentence: sentence(
                "locked_sentence",
                &[
                    "NA", "ND", "NF", "NFIRE", "NCHEM", "NRAD", "NCON", "NH", "NG",
                ],
            ),
            unlocked_sentence: sentence(
                "unlocked_sentence",
                &["EA", "ED", "EF", "EFIRE", "ECHEM", "ERAD", "ECON", "EH"],
            ),
            wait_sound: 0.0,
            ..LockSounds::default()
        },
        ..Door::default()
    }
}

/// The names of the sounds and sentences are already in the row (`read_keys`).
fn precache(eng: &mut dyn EngineApi, ent: u16, door: &Door) {
    let moving = move_sound_name(door.move_sound_index);
    let arrived = stop_sound_name(door.stop_sound_index);
    let names = ((1..=10).contains(&door.move_sound_index))
        .then_some(&moving)
        .into_iter()
        .chain(((1..=8).contains(&door.stop_sound_index)).then_some(&arrived))
        .chain(door.locks.locked.iter())
        .chain(door.locks.unlocked.iter());
    for name in names {
        eng.precache_sound(name);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.noise1 = moving;
        v.noise2 = arrived;
    }
}

/// The toggle state of `ent`. A row that is not made yet reads as AtTop.
fn toggle_state(state: &GameState, ent: u16) -> ToggleState {
    state.toggles.get(&ent).map(|t| t.state).unwrap_or_default()
}

fn set_toggle_state(state: &mut GameState, ent: u16, to: ToggleState) {
    state.toggles.entry(ent).or_default().state = to;
}

/// pev->netname: the target a door fires when it opens or closes. None when the
/// map gave none.
fn netname(eng: &dyn EngineApi, ent: u16) -> Option<String> {
    eng.ent(ent)
        .map(|v| v.netname.clone())
        .filter(|n| !n.is_empty())
}

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

/// The entity that started the door's move, as `m_hActivator`.
fn activator_of(state: &GameState, eng: &dyn EngineApi, ent: u16) -> Option<u16> {
    state
        .toggles
        .get(&ent)
        .and_then(|t| t.activator)
        .and_then(|r| r.get(eng))
}

fn set_activator(state: &mut GameState, eng: &dyn EngineApi, ent: u16, activator: Option<u16>) {
    let r = activator.and_then(|a| EntRef::new(eng, a));
    state.toggles.entry(ent).or_default().activator = r;
}

fn set_touch(state: &mut GameState, ent: u16, touch: bool) {
    if let Some(door) = state.doors.get_mut(&ent) {
        door.touch = touch;
    }
}

/// A door plays its lock sound, with the door's own wait (fbutton FALSE).
fn play_door_lock_sound(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, locked: bool) {
    let GameState {
        sentences, doors, ..
    } = state;
    if let Some(door) = doors.get_mut(&ent) {
        play_lock_sounds(sentences, eng, ent, &mut door.locks, locked, DOOR_SOUNDWAIT);
    }
}

/// The door's moving sound, on CHAN_STATIC.
fn play_move_sound(eng: &mut dyn EngineApi, ent: u16) {
    let Some(noise) = eng.ent(ent).map(|v| v.noise1.clone()) else {
        return;
    };
    eng.emit_sound(ent, CHAN_STATIC, &noise, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// Stops the moving sound, the way the original does with STOP_SOUND.
fn stop_move_sound(eng: &mut dyn EngineApi, ent: u16) {
    let Some(noise) = eng.ent(ent).map(|v| v.noise1.clone()) else {
        return;
    };
    eng.emit_sound(ent, CHAN_STATIC, &noise, 0.0, 0.0, SND_STOP, PITCH_NORM);
}

/// The door stops its moving sound and plays its arrived sound.
fn play_arrived_sounds(eng: &mut dyn EngineApi, ent: u16) {
    stop_move_sound(eng, ent);
    let Some(noise) = eng.ent(ent).map(|v| v.noise2.clone()) else {
        return;
    };
    eng.emit_sound(ent, CHAN_STATIC, &noise, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// For a func_door and a func_water.
pub(crate) fn func_door_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncDoor);
    linear_door_spawn(state, eng, ent, keys)
}

/// A func_water is spawned as a func_door, with the same Spawn.
pub(crate) fn func_water_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncWater);
    linear_door_spawn(state, eng, ent, keys)
}

fn linear_door_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut door = read_keys(state, ent, keys);
    precache(eng, ent, &door);
    toggle::set_movedir(eng, ent);
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    let (skin, flags, origin, model) = (v.skin, v.spawnflags, v.origin, v.model.clone());
    if let Some(v) = eng.ent_mut(ent) {
        // Skin 0 is a normal door. Any other skin is special contents: a water.
        if skin == 0 {
            v.solid = if flags & SF_DOOR_PASSABLE != 0 {
                SOLID_NOT
            } else {
                SOLID_BSP
            };
        } else {
            v.solid = SOLID_NOT;
            v.spawnflags |= SF_DOOR_ACTUALLY_WATER;
        }
        v.movetype = MOVETYPE_PUSH;
    }
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        if v.speed == 0.0 {
            v.speed = 100.0;
        }
    }
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    door.pos1 = v.origin;
    door.pos2 = toggle::end_position(v, door.lip);
    if flags & SF_DOOR_START_OPEN != 0 {
        // Swap the points: the door is put at pos2, and it moves back to pos1.
        let open = door.pos2;
        eng.set_origin(ent, open);
        door.pos2 = door.pos1;
        door.pos1 = open;
    }
    door.touch = flags & SF_DOOR_USE_ONLY == 0;
    set_toggle_state(state, ent, ToggleState::AtBottom);
    state.doors.insert(ent, door);
    true
}

/// For func_door_rotating.
pub(crate) fn func_door_rotating_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncDoorRotating);
    let mut door = read_keys(state, ent, keys);
    precache(eng, ent, &door);
    toggle::axis_dir(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.spawnflags & SF_DOOR_ROTATE_BACKWARDS != 0 {
        v.movedir = v.movedir.map(|d| -d);
    }
    let flags = v.spawnflags;
    let movedir = v.movedir;
    let origin = v.origin;
    let model = v.model.clone();
    door.angle1 = v.angles;
    door.angle2 = [0, 1, 2].map(|i| v.angles[i] + movedir[i] * door.distance);
    v.solid = if flags & SF_DOOR_PASSABLE != 0 {
        SOLID_NOT
    } else {
        SOLID_BSP
    };
    v.movetype = MOVETYPE_PUSH;
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
    if flags & SF_DOOR_START_OPEN != 0 {
        let Some(v) = eng.ent_mut(ent) else {
            return false;
        };
        v.angles = door.angle2;
        v.movedir = v.movedir.map(|d| -d);
        std::mem::swap(&mut door.angle1, &mut door.angle2);
    }
    door.touch = flags & SF_DOOR_USE_ONLY == 0;
    set_toggle_state(state, ent, ToggleState::AtBottom);
    state.doors.insert(ent, door);
    true
}

/// A door that is not moving is opened or
/// closed by a use. The activator is kept for the door's targets.
pub(crate) fn door_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    set_activator(state, eng, ent, activator);
    let cur = toggle_state(state, ent);
    let no_auto_return = spawnflags(eng, ent) & SF_DOOR_NO_AUTO_RETURN != 0;
    if cur == ToggleState::AtBottom || (no_auto_return && cur == ToggleState::AtTop) {
        door_activate(state, actors, eng, ent);
    }
}

/// A player who touches a closed
/// door opens it. The touch is off until the door has moved.
pub(crate) fn door_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    // A door with no touch (a use-only door, or one that is moving) has none to run.
    if !state.doors.get(&ent).is_some_and(|d| d.touch) {
        return;
    }
    if spawnflags(eng, ent) & SF_DOOR_TOUCH_ONLY_CLIENTS != 0
        && !crate::questions::asked_player(actors.hooks, eng, other)
    {
        return;
    }
    let Some(v) = eng.ent(other) else {
        return;
    };
    // Dead players do not open doors.
    if v.deadflag != DEAD_NO {
        return;
    }
    let master = state.toggles.get(&ent).and_then(|t| t.master.as_deref());
    if master.is_some_and(|m| !toggle::master_triggered(state, actors.players, eng, m, Some(other)))
    {
        play_door_lock_sound(state, eng, ent, true);
    }
    // A door that is some other entity's target waits for that entity.
    let targeted = eng.ent(ent).is_some_and(|v| !v.targetname.is_empty());
    if targeted {
        play_door_lock_sound(state, eng, ent, true);
        return;
    }
    set_activator(state, eng, ent, Some(other));
    if door_activate(state, actors, eng, ent) {
        set_touch(state, ent, false);
    }
}

/// Returns whether the door
/// started to move. A door whose master is locked does not move.
pub(crate) fn door_activate(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    if toggle::is_locked_by_master(state, actors.players, eng, ent) {
        return false;
    }
    let no_auto_return = spawnflags(eng, ent) & SF_DOOR_NO_AUTO_RETURN != 0;
    if no_auto_return && toggle_state(state, ent) == ToggleState::AtTop {
        // The door should close.
        door_go_down(state, actors, eng, ent);
    } else {
        // A player that opens the door gets the `healthvalue` of the door.
        let health = state.doors.get(&ent).map_or(0, |d| d.health_value);
        if let Some(a) = activator_of(state, eng, ent) {
            let own = actors.players.contains_key(&a);
            let asked = crate::questions::is_player(actors.hooks, eng, a, own);
            if let Some(player) = actors.players.get_mut(&a).filter(|_| asked) {
                time_damage::take_health(
                    eng,
                    player,
                    a,
                    f32::from(health),
                    DMG_GENERIC,
                    actors.hooks,
                );
            }
        }
        play_door_lock_sound(state, eng, ent, false);
        door_go_up(state, actors, eng, ent);
    }
    true
}

/// The bots hear a player open or close the door.
fn tell_bots(state: &mut GameState, actors: &Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let activator = activator_of(state, eng, ent);
    let asked = activator.filter(|&a| {
        let own = actors.players.contains_key(&a);
        crate::questions::is_player(actors.hooks, eng, a, own) && own
    });
    if let Some(player) = asked {
        state
            .bots
            .on_player_event(actors.hooks, eng, player, Deed::UsedDoor);
    }
}

/// The door starts to its open
/// point, or turns to its open angle. A door that is reversing is silent.
pub(crate) fn door_go_up(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let cur = toggle_state(state, ent);
    let reversing = cur == ToggleState::GoingDown;
    if !reversing && spawnflags(eng, ent) & SF_DOOR_ACTUALLY_WATER == 0 {
        if cur != ToggleState::GoingUp {
            play_move_sound(eng, ent);
        }
        tell_bots(state, actors, eng, ent);
    }
    set_toggle_state(state, ent, ToggleState::GoingUp);
    state.toggles.entry(ent).or_default().move_done = MoveDone::DoorHitTop;
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    if state.kind(ent) == Some(Kind::FuncDoorRotating) {
        let sign = rotating_sign(state, eng, ent, reversing);
        let Some(door) = state.doors.get(&ent) else {
            return;
        };
        let dest = door.angle2.map(|a| a * sign);
        toggle::angular_move(state, actors, eng, ent, dest, speed);
    } else {
        let Some(door) = state.doors.get(&ent) else {
            return;
        };
        let dest = door.pos2;
        toggle::linear_move(state, actors, eng, ent, dest, speed);
    }
}

/// The turn direction of a rotating door: away from the activator, from which side of the door the
/// activator stands. A door with no activator, or a one-way door, turns the positive way.
fn rotating_sign(state: &GameState, eng: &dyn EngineApi, ent: u16, reversing: bool) -> f32 {
    let Some(activator) = activator_of(state, eng, ent) else {
        return 1.0;
    };
    let (Some(door), Some(act)) = (eng.ent(ent), eng.ent(activator)) else {
        return 1.0;
    };
    let flags = door.spawnflags;
    if flags & SF_DOOR_ROTATE_ONEWAY != 0 || door.movedir[1] == 0.0 {
        return 1.0;
    }
    // Nothing here is rounded.
    let xy = |v: [f32; 3]| (f64::from(v[0]), f64::from(v[1]));
    let ((ox, oy), (tx, ty)) = (xy(door.origin), xy(act.origin));
    let ((lo_x, lo_y), (hi_x, hi_y)) = (xy(door.mins), xy(door.maxs));
    let (lo_x, lo_y, hi_x, hi_y) = (lo_x + ox, lo_y + oy, hi_x + ox, hi_y + oy);
    let arm_x = tx - ox;
    let arm_y = ty - oy;
    let y_longer = arm_y.abs() > arm_x.abs();
    let pick = |yes: bool| if yes { 1.0 } else { -1.0 };
    let mut sign = if tx < lo_x {
        if ty < lo_y {
            if y_longer {
                pick(arm_y < 0.0)
            } else {
                pick(arm_x > 0.0)
            }
        } else if ty > hi_y {
            if y_longer {
                pick(arm_y < 0.0)
            } else {
                pick(arm_x < 0.0)
            }
        } else {
            pick(arm_y < 0.0)
        }
    } else if tx <= hi_x {
        if ty < lo_y {
            pick(arm_x > 0.0)
        } else if ty > hi_y {
            pick(arm_x < 0.0)
        } else {
            1.0
        }
    } else if ty < lo_y {
        if y_longer {
            pick(arm_y > 0.0)
        } else {
            pick(arm_x > 0.0)
        }
    } else if ty > hi_y {
        if y_longer {
            pick(arm_y > 0.0)
        } else {
            pick(arm_x < 0.0)
        }
    } else {
        pick(arm_y > 0.0)
    };
    if reversing {
        sign = -sign;
    }
    sign
}

/// The door is open. It waits its
/// wait and closes, unless it does not return or its wait is -1.
pub(crate) fn door_hit_top(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let flags = spawnflags(eng, ent);
    if flags & SF_DOOR_ACTUALLY_WATER == 0 {
        play_arrived_sounds(eng, ent);
    }
    set_toggle_state(state, ent, ToggleState::AtTop);
    if flags & SF_DOOR_NO_AUTO_RETURN != 0 {
        // A toggle door waits for another use. Its touch is back on.
        if flags & SF_DOOR_USE_ONLY == 0 {
            set_touch(state, ent, true);
        }
    } else {
        let wait = state.doors.get(&ent).map_or(0.0, |d| d.wait);
        let ltime = eng.ent(ent).map_or(0.0, |v| v.ltime);
        toggle::set_think(state, ent, Some(ToggleThink::DoorGoDown));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = if wait == -1.0 { -1.0 } else { ltime + wait };
        }
    }
    let activator = activator_of(state, eng, ent);
    let netname = netname(eng, ent);
    if let (Some(name), true) = (netname.as_deref(), flags & SF_DOOR_START_OPEN != 0) {
        fire_targets(
            state,
            actors,
            eng,
            name,
            activator,
            Some(ent),
            UseType::Toggle,
        );
    }
    use_targets(state, actors, eng, ent, activator, UseType::Toggle);
}

/// The door starts to its closed
/// point, or turns to its closed angle.
pub(crate) fn door_go_down(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let cur = toggle_state(state, ent);
    let reversing = cur == ToggleState::GoingUp;
    if !reversing && spawnflags(eng, ent) & SF_DOOR_ACTUALLY_WATER == 0 {
        if cur != ToggleState::GoingDown {
            play_move_sound(eng, ent);
        }
        tell_bots(state, actors, eng, ent);
    }
    set_toggle_state(state, ent, ToggleState::GoingDown);
    state.toggles.entry(ent).or_default().move_done = MoveDone::DoorHitBottom;
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    let Some(door) = state.doors.get(&ent) else {
        return;
    };
    if state.kind(ent) == Some(Kind::FuncDoorRotating) {
        let dest = door.angle1;
        toggle::angular_move(state, actors, eng, ent, dest, speed);
    } else {
        let dest = door.pos1;
        toggle::linear_move(state, actors, eng, ent, dest, speed);
    }
}

/// The func_door and func_water of CleanUpMap. The door is sent back down to its start, and
/// its touch is on unless it is a use-only door.
pub(crate) fn door_restart(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    toggle::set_movedir(eng, ent);
    set_toggle_state(state, ent, ToggleState::AtBottom);
    door_go_down(state, actors, eng, ent);
    let use_only = spawnflags(eng, ent) & SF_DOOR_USE_ONLY != 0;
    set_touch(state, ent, !use_only);
}

/// The rotating door's axis and speed are set as its spawn sets them. A door that starts open,
/// or one with no `netname`, is put at its first angle at once. A door with a `netname` turns
/// back to it, as its DoorHitBottom fires that target. Then the door goes down.
pub(crate) fn rot_door_restart(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    toggle::axis_dir(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        if v.spawnflags & SF_DOOR_ROTATE_BACKWARDS != 0 {
            v.movedir = v.movedir.map(|d| -d);
        }
        if v.speed == 0.0 {
            v.speed = 100.0;
        }
        let starts_open = v.spawnflags & SF_DOOR_START_OPEN != 0;
        if starts_open || v.netname.is_empty() {
            if let Some(door) = state.doors.get(&ent) {
                v.angles = door.angle1;
            }
        }
        if starts_open {
            v.movedir = v.movedir.map(|d| -d);
        }
    }
    set_toggle_state(state, ent, ToggleState::AtBottom);
    door_go_down(state, actors, eng, ent);
}

/// The door is closed. Its
/// touch is back on, unless it is a use-only door.
pub(crate) fn door_hit_bottom(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let flags = spawnflags(eng, ent);
    if flags & SF_DOOR_ACTUALLY_WATER == 0 {
        play_arrived_sounds(eng, ent);
    }
    set_toggle_state(state, ent, ToggleState::AtBottom);
    set_touch(state, ent, flags & SF_DOOR_USE_ONLY == 0);
    let activator = activator_of(state, eng, ent);
    use_targets(state, actors, eng, ent, activator, UseType::Toggle);
    let netname = netname(eng, ent);
    if let (Some(name), true) = (netname.as_deref(), flags & SF_DOOR_START_OPEN == 0) {
        fire_targets(
            state,
            actors,
            eng,
            name,
            activator,
            Some(ent),
            UseType::Toggle,
        );
    }
}

/// A blocked door hurts the blocker,
/// then reverses, unless its wait is -1. The doors with its targetname reverse
/// with it. Reversals within 0.25 s of the last one do nothing.
pub(crate) fn door_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    pusher: u16,
    other: u16,
) {
    if !state.doors.contains_key(&pusher) {
        return;
    }
    let dmg = eng.ent(pusher).map_or(0.0, |v| v.dmg);
    if dmg != 0.0 {
        multidamage::take_damage(state, actors, eng, other, pusher, pusher, dmg, DMG_CRUSH);
    }

    let time = eng.time();
    let Some(door) = state.doors.get_mut(&pusher) else {
        return;
    };
    if time - door.last_blocked < CHECK_BLOCKED_INTERVAL {
        return;
    }
    door.last_blocked = time;
    let wait = door.wait;
    // A door with a negative wait would never come back if blocked, so it squashes the blocker to
    // death instead.
    if wait >= 0.0 {
        if toggle_state(state, pusher) == ToggleState::GoingDown {
            door_go_up(state, actors, eng, pusher);
        } else {
            door_go_down(state, actors, eng, pusher);
        }
    }

    // Block all door pieces with the same targetname too.
    let Some(name) = eng
        .ent(pusher)
        .map(|v| v.targetname.clone())
        .filter(|n| !n.is_empty())
    else {
        return;
    };
    let mut cur = None;
    while let Some(next) = eng.find_entity_by_string(cur, EntField::TargetName, &name) {
        cur = Some(next);
        if next == pusher || !is_a_door(state, next) {
            continue;
        }
        let Some(other_wait) = state.doors.get(&next).map(|d| d.wait) else {
            continue;
        };
        if other_wait < 0.0 {
            continue;
        }
        let (Some(p), Some(o)) = (eng.ent(pusher), eng.ent(next)) else {
            continue;
        };
        let (pusher_velocity, pusher_origin, pusher_angles) = (p.velocity, p.origin, p.angles);
        // The original compares both velocities with the pusher's velocity, as it does. When the
        // pieces move together, each is realigned and stopped.
        let moving_together = o.velocity == pusher_velocity && o.avelocity == pusher_velocity;
        if moving_together {
            if state.kind(next) == Some(Kind::FuncDoor) {
                eng.set_origin(next, pusher_origin);
                if let Some(o) = eng.ent_mut(next) {
                    o.velocity = [0.0; 3];
                }
            } else if let Some(o) = eng.ent_mut(next) {
                o.angles = pusher_angles;
                o.avelocity = [0.0; 3];
            }
        }
        if spawnflags(eng, pusher) & SF_DOOR_ACTUALLY_WATER == 0 {
            stop_move_sound(eng, pusher);
        }
        if toggle_state(state, next) == ToggleState::GoingDown {
            door_go_up(state, actors, eng, next);
        } else {
            door_go_down(state, actors, eng, next);
        }
    }
}

fn is_a_door(state: &GameState, ent: u16) -> bool {
    matches!(
        state.kind(ent),
        Some(Kind::FuncDoor | Kind::FuncDoorRotating)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::consts::SOLID_BSP;
    use crate::double::Double;
    use crate::entity::MultiSource;
    use crate::toggle::think;
    use gs_hooks::surface::GameDll;

    /// An engine whose clock is past the start, so a door's wait is not 0.
    fn engine() -> Double {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        eng
    }

    /// The keys of a door, as the map gives them.
    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// A brush of `size` at `origin` facing `angles`, spawned at time 10.
    /// Its model supplies the bounds, as SET_MODEL does for a brush entity.
    fn brush(eng: &mut Double, origin: [f32; 3], size: [f32; 3], angles: [f32; 3]) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let model = format!("*test{e}");
        {
            let v = eng.ent_mut(e).expect("the slot exists");
            v.origin = origin;
            v.model = model.clone();
            v.angles = angles;
            v.ltime = 10.0;
        }
        eng.brush_bounds.insert(model, ([0.0; 3], size));
        e
    }

    /// A door that opens along +Z: 72 units tall, a lip of 8, so it moves 62.
    fn up_door(state: &mut GameState, eng: &mut Double, pairs: &[(&str, &str)]) -> u16 {
        let e = brush(eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0, -1.0, 0.0]);
        let keys = kv(pairs);
        assert!(func_door_spawn(state, eng, e, &keys));
        e
    }

    fn state_of(state: &GameState, e: u16) -> Option<ToggleState> {
        state.toggles.get(&e).map(|t| t.state)
    }

    /// The spawn geometry: pos2 is the origin moved by the size less the 2 units the engine adds,
    /// less the lip.
    #[test]
    fn a_door_spawns_closed_with_its_open_point_the_size_less_the_lip() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = up_door(&mut state, &mut eng, &[("lip", "8")]);
        let d = state.doors.get(&e).expect("the door row");
        assert_eq!(d.pos1, [0.0; 3]);
        assert_eq!(d.pos2, [0.0, 0.0, 62.0]);
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert!(d.touch);
        let v = eng.ent(e).expect("door");
        assert_eq!(v.solid, SOLID_BSP);
        assert_eq!(v.speed, 100.0);
    }

    /// When both are ready, PlayLockSounds emits the latch and its next locked sentence; the latch
    /// is quietened so the sentence remains audible.
    #[test]
    fn a_locked_door_plays_its_sound_quietly_with_its_sentence() {
        let mut eng = engine();
        eng.files
            .insert("sound/sentences.txt".to_string(), b"NA0 text\n".to_vec());
        let mut state = GameState::default();
        crate::sentences::init(&mut state.sentences, &mut eng);
        let mut locks = LockSounds {
            locked: Some("buttons/latchlocked1.wav".to_string()),
            locked_sentence: Some("NA".to_string()),
            ..LockSounds::default()
        };
        play_lock_sounds(
            &state.sentences,
            &mut eng,
            4,
            &mut locks,
            true,
            DOOR_SOUNDWAIT,
        );
        assert_eq!(eng.sounds.len(), 2);
        assert_eq!(eng.sounds[0].3, 0.25);
    }

    /// The terms in a linear door's travel stay float, but the original adds them and subtracts the
    /// lip in double before storing the result.
    #[test]
    fn an_angled_door_uses_double_precision_to_add_its_travel_terms() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(
            &mut eng,
            [3.25, -4.5, 7.75],
            [32.3, 64.7, 10.0],
            [0.0, 45.0, 0.0],
        );
        assert!(func_door_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "4.3")])
        ));

        let lip = state.doors.get(&e).expect("door row").lip;
        let v = eng.ent(e).expect("door");
        let travel = (f64::from((v.movedir[0] * (v.size[0] - 2.0)).abs())
            + f64::from((v.movedir[1] * (v.size[1] - 2.0)).abs())
            + f64::from((v.movedir[2] * (v.size[2] - 2.0)).abs())
            - f64::from(lip)) as f32;
        let expected = [0, 1, 2].map(|i| v.origin[i] + v.movedir[i] * travel);
        assert_eq!(state.doors.get(&e).expect("door row").pos2, expected);
    }

    /// A use opens the door: it rises at 100 for 0.62 s, the move sound plays, and the end of the
    /// rise plays the stop sound and starts the wait. The wait then closes it.
    #[test]
    fn a_used_door_opens_waits_and_closes_with_its_sounds() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = up_door(
            &mut state,
            &mut eng,
            &[
                ("lip", "8"),
                ("wait", "3"),
                ("movesnd", "1"),
                ("stopsnd", "1"),
            ],
        );
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
        let v = eng.ent(e).expect("door");
        assert_eq!(v.velocity, [0.0, 0.0, 100.0]);
        assert!((v.nextthink - 10.62).abs() < 1e-4);
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.1 == CHAN_STATIC && s.2 == "doors/doormove1.wav" && s.5 == 0));

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtTop));
        assert_eq!(eng.ent(e).expect("door").origin, [0.0, 0.0, 62.0]);
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.2 == "doors/doormove1.wav" && s.5 == SND_STOP));
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.2 == "doors/doorstop1.wav" && s.5 == 0));
        assert_eq!(eng.ent(e).expect("door").nextthink, 13.0);

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingDown));
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert_eq!(eng.ent(e).expect("door").origin, [0.0; 3]);
    }

    /// Door sound ids outside their tables select common/null.wav. The original still emits it for
    /// the move, its stop, and its arrival; STOP_SOUND has zero volume and attenuation.
    #[test]
    fn a_door_with_null_sounds_emits_and_stops_the_null_sample_without_precaching_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = up_door(
            &mut state,
            &mut eng,
            &[("lip", "8"), ("movesnd", "256"), ("stopsnd", "255")],
        );
        assert!(
            !eng.precached_sounds.iter().any(|s| s == "common/null.wav"),
            "only real table entries are precached"
        );

        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert!(eng.sounds.iter().any(|s| {
            s.0 == e
                && s.1 == CHAN_STATIC
                && s.2 == "common/null.wav"
                && s.3 == VOL_NORM
                && s.4 == ATTN_NORM
                && s.5 == 0
        }));

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert!(eng.sounds.iter().any(|s| {
            s.0 == e
                && s.1 == CHAN_STATIC
                && s.2 == "common/null.wav"
                && s.3 == 0.0
                && s.4 == 0.0
                && s.5 == SND_STOP
        }));
        assert!(eng.sounds.iter().any(|s| {
            s.0 == e
                && s.1 == CHAN_STATIC
                && s.2 == "common/null.wav"
                && s.3 == VOL_NORM
                && s.4 == ATTN_NORM
                && s.5 == 0
        }));
    }

    /// Door sound keys are bytes, so 257 selects the first move and stop table entries.
    #[test]
    fn door_sound_ids_wrap_to_the_first_table_entries() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = up_door(
            &mut state,
            &mut eng,
            &[("lip", "8"), ("movesnd", "257"), ("stopsnd", "257")],
        );
        assert!(eng
            .precached_sounds
            .iter()
            .any(|s| s == "doors/doormove1.wav"));
        assert!(eng
            .precached_sounds
            .iter()
            .any(|s| s == "doors/doorstop1.wav"));

        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.2 == "doors/doormove1.wav" && s.5 == 0));

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.2 == "doors/doorstop1.wav" && s.5 == 0));
    }

    /// A player who touches a closed door opens it. A use-only door has no touch, so the same touch
    /// does nothing.
    #[test]
    fn a_player_touch_opens_a_door_but_a_use_only_door_has_no_touch() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let player = eng.create_entity().expect("a slot");
        let e = up_door(&mut state, &mut eng, &[("lip", "8")]);
        door_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            player,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));

        let mut state = GameState::default();
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("door").spawnflags = SF_DOOR_USE_ONLY;
        assert!(func_door_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "8")])
        ));
        assert!(!state.doors.get(&e).expect("row").touch);
        door_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            player,
        );
        assert_ne!(state_of(&state, e), Some(ToggleState::GoingUp));
    }

    /// A door whose master is locked does not move, and a touch plays its locked sound.
    #[test]
    fn a_door_with_a_locked_master_plays_its_locked_sound_and_stays_shut() {
        let mut state = GameState::default();
        let mut eng = engine();
        let player = eng.create_entity().expect("a slot");
        let m = eng.create_entity().expect("a slot");
        eng.ent_mut(m).expect("master").targetname = "gate".to_string();
        state.set_kind(m, Kind::MultiSource);
        state.multisources.insert(
            m,
            MultiSource {
                entities: Vec::new(),
                triggered: vec![true, false],
                globalstate: None,
            },
        );
        let e = up_door(
            &mut state,
            &mut eng,
            &[("lip", "8"), ("master", "gate"), ("locked_sound", "257")],
        );
        door_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            player,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert_eq!(eng.ent(e).expect("door").velocity, [0.0; 3]);
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.1 == CHAN_ITEM && s.2 == "buttons/button1.wav"));
    }

    /// A blocked door reverses. A second block within 0.25 s does nothing, and a block after that
    /// reverses it again.
    #[test]
    fn a_blocked_door_reverses_and_a_second_block_in_a_quarter_second_does_not() {
        let mut state = GameState::default();
        let mut eng = engine();
        let blocker = eng.create_entity().expect("a slot");
        let e = up_door(&mut state, &mut eng, &[("lip", "8"), ("wait", "3")]);
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        // Blocked mid-travel, as a brush is when it meets something.
        eng.set_origin(e, [0.0, 0.0, 30.0]);

        door_blocked(
            &mut state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            blocker,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingDown));
        assert_eq!(eng.ent(e).expect("door").velocity, [0.0, 0.0, -100.0]);

        eng.set_time(10.1);
        door_blocked(
            &mut state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            blocker,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingDown));

        eng.set_time(10.5);
        door_blocked(
            &mut state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            blocker,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
    }

    /// Doors with one targetname reverse together: a block on one turns the other too.
    #[test]
    fn doors_with_one_targetname_reverse_together_when_one_is_blocked() {
        let mut state = GameState::default();
        let mut eng = engine();
        let blocker = eng.create_entity().expect("a slot");
        let a = up_door(&mut state, &mut eng, &[("lip", "8"), ("wait", "3")]);
        let b = up_door(&mut state, &mut eng, &[("lip", "8"), ("wait", "3")]);
        eng.ent_mut(a).expect("a").targetname = "pair".to_string();
        eng.ent_mut(b).expect("b").targetname = "pair".to_string();
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            a,
            None,
        );
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            b,
            None,
        );
        eng.set_origin(a, [0.0, 0.0, 30.0]);
        eng.set_origin(b, [0.0, 0.0, 30.0]);

        door_blocked(
            &mut state,
            &mut Tables::with_players(&[]).actors(),
            &mut eng,
            a,
            blocker,
        );
        assert_eq!(state_of(&state, a), Some(ToggleState::GoingDown));
        assert_eq!(state_of(&state, b), Some(ToggleState::GoingDown));
    }

    /// A start-open door is put at its open point, and the points swap.
    #[test]
    fn a_start_open_door_is_put_at_its_open_point() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("door").spawnflags = SF_DOOR_START_OPEN;
        assert!(func_door_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "8")])
        ));
        let d = state.doors.get(&e).expect("row");
        assert_eq!(eng.ent(e).expect("door").origin, [0.0, 0.0, 62.0]);
        assert_eq!(d.pos1, [0.0, 0.0, 62.0]);
        assert_eq!(d.pos2, [0.0; 3]);
    }

    /// A func_water is silent: its skin marks it as water, and it plays no move sound.
    #[test]
    fn a_func_water_is_silent_as_it_moves() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("water").skin = 1;
        assert!(func_water_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "8"), ("movesnd", "1")])
        ));
        assert_eq!(state.kind(e), Some(Kind::FuncWater));
        assert_eq!(eng.ent(e).expect("water").solid, SOLID_NOT);
        assert_ne!(
            eng.ent(e).expect("water").spawnflags & SF_DOOR_ACTUALLY_WATER,
            0
        );
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert!(eng.sounds.is_empty());
    }

    #[test]
    fn door_and_water_waveheight_write_scale_as_their_key_arrives() {
        let mut game = crate::Game::default();
        let mut eng = Double::new(16);
        let door = eng.create_entity().expect("door");
        for (key, value) in [
            ("classname", "func_door"),
            ("scale", "7"),
            ("WaveHeight", "1e39"),
        ] {
            game.key_value(&mut eng, door, key, value);
        }
        assert!(game.spawn(&mut eng, door));
        assert_eq!(
            eng.ent(door).expect("door").scale,
            (atof_f64("1e39") * (1.0 / 8.0)) as f32
        );
        assert!(eng.ent(door).expect("door").scale.is_finite());

        let water = eng.create_entity().expect("water");
        for (key, value) in [("classname", "func_water"), ("WaveHeight", "-7.5")] {
            game.key_value(&mut eng, water, key, value);
        }
        assert!(game.spawn(&mut eng, water));
        assert_eq!(eng.ent(water).expect("water").scale, -0.9375);

        let later_scale = eng.create_entity().expect("door");
        for (key, value) in [
            ("classname", "func_door"),
            ("WaveHeight", "16"),
            ("scale", "3"),
        ] {
            game.key_value(&mut eng, later_scale, key, value);
        }
        assert!(game.spawn(&mut eng, later_scale));
        assert_eq!(eng.ent(later_scale).expect("door").scale, 3.0);
    }

    /// A rotating door turns from angle1 to angle2 about its Y axis by its distance at its speed.
    #[test]
    fn a_rotating_door_turns_its_distance_at_its_speed() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0; 3]);
        let keys = kv(&[("distance", "90"), ("wait", "3")]);
        assert!(func_door_rotating_spawn(&mut state, &mut eng, e, &keys));
        assert_eq!(state.kind(e), Some(Kind::FuncDoorRotating));
        assert_eq!(state.doors.get(&e).expect("row").angle2, [0.0, 90.0, 0.0]);

        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        let v = eng.ent(e).expect("door");
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
        assert!((v.avelocity[1] - 100.0).abs() < 1e-3);
        assert!((v.nextthink - 10.9).abs() < 1e-4);

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("door").angles, [0.0, 90.0, 0.0]);
        assert_eq!(state_of(&state, e), Some(ToggleState::AtTop));
    }

    /// A door raised by a use is sent back down to its start at its restart, and a use-only door
    /// stays without its touch.
    #[test]
    fn a_door_restart_sends_a_raised_door_back_to_its_start() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = up_door(&mut state, &mut eng, &[("lip", "8"), ("wait", "3")]);
        let only = up_door(&mut state, &mut eng, &[("lip", "8")]);
        eng.ent_mut(only).expect("door").spawnflags = SF_DOOR_USE_ONLY;
        door_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("door").origin, [0.0, 0.0, 62.0]);

        door_restart(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingDown));
        assert_eq!(eng.ent(e).expect("door").velocity, [0.0, 0.0, -100.0]);
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert_eq!(eng.ent(e).expect("door").origin, [0.0; 3]);
        assert!(state.doors.get(&e).expect("the door row").touch);

        door_restart(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            only,
        );
        assert!(!state.doors.get(&only).expect("the door row").touch);
    }

    /// CleanUpMap's restart of every kept entity.
    fn restart_map(state: &mut GameState, eng: &mut Double) {
        crate::multiplay::cleanup::clean_up_map(
            state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            eng,
            0,
        );
    }

    #[test]
    /// A rotating door that closes with a target is turned back to its first angle, and any other
    /// one is there at once.
    fn an_opened_rotating_door_is_closed_by_the_round_restart() {
        let mut eng = engine();
        let mut state = GameState::default();
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0; 3]);
        eng.ent_mut(e).expect("an edict").classname = "func_door_rotating".into();
        assert!(func_door_rotating_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));
        // The door stands open, at its top, at the angle of its open point.
        eng.ent_mut(e).expect("an edict").angles = [0.0, 90.0, 0.0];
        state.toggles.entry(e).or_default().state = ToggleState::AtTop;

        restart_map(&mut state, &mut eng);

        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert_eq!(eng.ent(e).expect("an edict").angles, [0.0; 3]);

        eng.ent_mut(e).expect("an edict").netname = "closed".into();
        eng.ent_mut(e).expect("an edict").angles = [0.0, 90.0, 0.0];
        state.toggles.entry(e).or_default().state = ToggleState::AtTop;

        restart_map(&mut state, &mut eng);

        assert_eq!(state_of(&state, e), Some(ToggleState::GoingDown));
        let v = eng.ent(e).expect("an edict");
        assert!(
            (v.avelocity[1] + 100.0).abs() < 1e-3,
            "it turns back at its speed of 100: {:?}",
            v.avelocity
        );
    }

    /// A door that starts open keeps its two angles, and a restart puts it at the open one at once.
    #[test]
    fn a_start_open_rotating_door_restarts_at_its_open_angle() {
        let mut eng = engine();
        let mut state = GameState::default();
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0; 3]);
        eng.ent_mut(e).expect("an edict").classname = "func_door_rotating".into();
        eng.ent_mut(e).expect("an edict").spawnflags = SF_DOOR_START_OPEN;
        assert!(func_door_rotating_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));
        let open = eng.ent(e).expect("the door").angles;
        assert_ne!(open, [0.0; 3]);
        let d = state.doors.get(&e).expect("the door row");
        assert_eq!((d.angle1, d.angle2), (open, [0.0; 3]));
        eng.ent_mut(e).expect("the door").angles = [0.0; 3];

        restart_map(&mut state, &mut eng);

        assert_eq!(eng.ent(e).expect("the door").angles, open);
        let d = state.doors.get(&e).expect("the door row");
        assert_eq!((d.angle1, d.angle2), (open, [0.0; 3]));
    }

    /// With the flag a pushed crate does not open the door, and a player does.
    #[test]
    fn a_door_for_players_only_does_not_open_for_a_crate() {
        let mut state = GameState::default();
        let mut eng = Double::new(40);
        let (player, crate_) = (20, 21);
        eng.ent_mut(player).expect("a player").flags |= crate::consts::FL_CLIENT;
        let e = up_door(&mut state, &mut eng, &[("lip", "8")]);
        eng.ent_mut(e).expect("door").spawnflags |= SF_DOOR_TOUCH_ONLY_CLIENTS;
        for (other, want) in [
            (crate_, ToggleState::AtBottom),
            (player, ToggleState::GoingUp),
        ] {
            door_touch(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                e,
                other,
            );
            assert_eq!(state_of(&state, e), Some(want));
        }
    }

    /// The way a door turns is chosen from the exact distances, so a player 10.9 and 10.2 units off
    /// its hinge is farther along y.
    #[test]
    fn a_rotating_door_turns_by_the_exact_place_of_the_player() {
        let mut state = GameState::default();
        let mut eng = Double::new(40);
        let door = eng.ent_mut(10).expect("a door");
        (door.mins, door.maxs) = ([-1.0; 3], [1.0; 3]);
        door.movedir = [0.0, 1.0, 0.0];
        eng.ent_mut(20).expect("a player").origin = [-10.2, -10.9, 0.0];
        set_activator(&mut state, &eng, 10, Some(20));
        assert_eq!(rotating_sign(&state, &eng, 10, false), 1.0);
    }

    /// A start-open rotating door's down move goes to the angle it starts at.
    #[test]
    fn a_start_open_rotating_door_goes_back_to_its_open_angle() {
        let mut eng = engine();
        let mut state = GameState::default();
        let e = brush(&mut eng, [0.0; 3], [64.0, 64.0, 72.0], [0.0; 3]);
        eng.ent_mut(e).expect("an edict").spawnflags = SF_DOOR_START_OPEN;
        assert!(func_door_rotating_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90")])
        ));
        let open = eng.ent(e).expect("door").angles;
        assert_ne!(open, [0.0; 3]);
        eng.ent_mut(e).expect("door").angles = [0.0; 3];

        door_go_down(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("door").angles, open);
    }

    /// A momentary door's speed is the double length of its move over 0.1, rounded to float once
    /// (Vector::Length is real_t).
    #[test]
    fn a_momentary_door_takes_its_speed_from_the_double_length() {
        let mut eng = engine();
        let mut state = GameState::default();
        let e = brush(&mut eng, [0.0; 3], [37.3, 51.9, 23.7], [-31.0, 37.0, 0.0]);
        assert!(momentary_door_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "3.3")])
        ));
        let mut misses = 0;
        for i in 1..40 {
            let value = i as f32 * 0.0247;
            let row = &state.momentary_doors[&e];
            let v = eng.ent(e).expect("door");
            let wide = f64::from;
            let dest: [f32; 3] = std::array::from_fn(|k| {
                let way = wide(row.pos2[k]) - wide(row.pos1[k]);
                (wide(row.pos1[k]) + wide(value) * way) as f32
            });
            let delta: [f64; 3] = std::array::from_fn(|k| wide(dest[k]) - wide(v.origin[k]));
            let speed = (toggle::length_f64(delta) / f64::from(0.1f32)) as f32;
            let travel = toggle::length_f64(delta) / f64::from(speed);
            let want = delta.map(|d| (d * (1.0 / travel)) as f32);
            momentary_door_use(
                &mut state,
                &mut Tables::with_players(&[]).actors(),
                &mut eng,
                e,
                UseType::Set(value),
            );
            if eng.ent(e).expect("door").velocity != want {
                misses += 1;
            }
            eng.ent_mut(e).expect("door").nextthink = 0.0;
        }
        assert_eq!(misses, 0);
    }
}
