//! CBaseButton and CRotButton: func_button and func_rot_button. A button moves in, or turns, when
//! it is touched or used. It fires its targets when it arrives, waits, and moves back out. It is on
//! the CBaseToggle movement in toggle.rs, and its lock sounds are the door's (doors.rs).
use crate::actors::Actors;
use gs_hooks::surface::{EngineApi, EntField};

use crate::consts::{
    ATTN_NORM, CHAN_VOICE, DAMAGE_YES, MOVETYPE_PUSH, PITCH_NORM, SOLID_BSP, SOLID_NOT, VOL_NORM,
};
use crate::doors::{button_sound, play_lock_sounds, LockSounds};
use crate::entity::{EntRef, GameState};
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::{use_entity, use_targets};
use crate::kind::{Kind, UseType};
use crate::pathtrack::unrounded;
use crate::spark;
use crate::toggle::{self, length_f64, MoveDone, ToggleState, ToggleThink};
use crate::trigger::last_value;

/// The `spawnflags` of a button.
pub(crate) const SF_BUTTON_DONTMOVE: i32 = 1 << 0;
pub(crate) const SF_BUTTON_TOGGLE: i32 = 1 << 5;
pub(crate) const SF_BUTTON_SPARK_IF_OFF: i32 = 1 << 6;
pub(crate) const SF_BUTTON_TOUCH_ONLY: i32 = 1 << 8;
/// The `spawnflags` of a rotating button.
pub(crate) const SF_ROTBUTTON_NOTSOLID: i32 = 1 << 0;
pub(crate) const SF_ROTBUTTON_BACKWARDS: i32 = 1 << 1;

/// BUTTON_SOUNDWAIT: the least time between two lock sounds of a button.
const BUTTON_SOUNDWAIT: f32 = 0.5;
/// The speed of a button that has none.
const DEFAULT_SPEED: f32 = 40.0;
/// The spark sounds a sparking button precaches.
const SPARK_SOUNDS: [&str; 6] = [
    "buttons/spark1.wav",
    "buttons/spark2.wav",
    "buttons/spark3.wav",
    "buttons/spark4.wav",
    "buttons/spark5.wav",
    "buttons/spark6.wav",
];

/// A button's fields (CBaseButton and CRotButton). `wait`, `lip` and `distance`
/// are the CBaseToggle fields.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Button {
    /// m_vecPosition1: the home point of a sliding button.
    pub(crate) pos1: [f32; 3],
    /// m_vecPosition2: the pressed point of a sliding button.
    pub(crate) pos2: [f32; 3],
    /// m_vecSpawn: the angles the map gave a rotating button, for the round restart.
    pub(crate) spawn_angles: [f32; 3],
    /// m_vecAngle1: the home angle of a rotating button.
    pub(crate) angle1: [f32; 3],
    /// m_vecAngle2: the pressed angle of a rotating button.
    pub(crate) angle2: [f32; 3],
    /// m_flLip: the lip left at the end of a sliding move.
    pub(crate) lip: f32,
    /// m_flWait: the wait before the button comes back out. -1 never does.
    pub(crate) wait: f32,
    /// m_flMoveDistance: the degrees a rotating button turns.
    pub(crate) distance: f32,
    /// m_fStayPushed: the button stays in until it is used again (wait -1).
    pub(crate) stay_pushed: bool,
    /// m_fRotating: the button turns, and does not slide.
    pub(crate) rotating: bool,
    pub(crate) locks: LockSounds,
    /// Whether the Touch is set (SetTouch). A touch is off while the button moves.
    pub(crate) touch: bool,
}

/// CMomentaryRotButton's fields. Its sound is `pev->noise`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MomentaryRotButton {
    /// m_start and m_end: the angles at a value of 0 and of 1.
    pub(crate) start: [f32; 3],
    pub(crate) end: [f32; 3],
    /// m_flMoveDistance, made positive by Spawn.
    pub(crate) distance: f32,
    pub(crate) direction: i32,
    pub(crate) return_speed: f32,
    pub(crate) last_used: bool,
    /// The think that SetThink set.
    pub(crate) think: MomentaryThink,
}

/// The thinks of a momentary_rot_button: none, Off or Return.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MomentaryThink {
    #[default]
    None,
    Off,
    Return,
}

/// SF_MOMENTARY_DOOR.
pub(crate) const SF_MOMENTARY_DOOR: i32 = 1 << 0;
/// SF_PENDULUM_AUTO_RETURN.
const SF_PENDULUM_AUTO_RETURN: i32 = 1 << 4;

/// Its own keys are `returnspeed` and `sounds`; `distance` is CBaseToggle's.
pub(crate) fn momentary_rot_button_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::MomentaryRotButton);
    toggle::read_keys(state, ent, keys);
    let distance = last_value(keys, "distance").map_or(0.0, atof);
    let return_speed = last_value(keys, "returnspeed").map_or(0.0, atof);
    let sounds = last_value(keys, "sounds").map_or(0, atoi);
    toggle::axis_dir(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    let (angles, movedir) = (v.angles, v.movedir);
    let (start, end, direction, distance) = if distance < 0.0 {
        (
            std::array::from_fn(|i| angles[i] + movedir[i] * distance),
            angles,
            1,
            -distance,
        )
    } else {
        (
            angles,
            std::array::from_fn(|i| angles[i] + movedir[i] * distance),
            -1,
            distance,
        )
    };
    v.solid = if v.spawnflags & SF_MOMENTARY_DOOR != 0 {
        SOLID_BSP
    } else {
        SOLID_NOT
    };
    v.movetype = MOVETYPE_PUSH;
    let (origin, model) = (v.origin, v.model.clone());
    eng.set_origin(ent, origin);
    eng.set_model(ent, &model);
    let noise = button_sound(sounds);
    eng.precache_sound(noise);
    if let Some(v) = eng.ent_mut(ent) {
        v.noise = noise.to_string();
    }
    state.momentary_buttons.insert(
        ent,
        MomentaryRotButton {
            start,
            end,
            distance,
            direction,
            return_speed,
            ..MomentaryRotButton::default()
        },
    );
    true
}

/// The value is the turn from the start over the distance, kept in `pev->ideal_yaw`.
pub(crate) fn momentary_rot_button_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = state.momentary_buttons.get(&ent) else {
        return;
    };
    let Some(v) = eng.ent_mut(ent) else { return };
    v.ideal_yaw = toggle::axis_delta(v.spawnflags, v.angles, row.start) / row.distance;
    let value = v.ideal_yaw;
    momentary_update_all(state, eng, ent, value, true);
    momentary_update_target(state, actors, eng, ent, value);
}

/// Every momentary_rot_button whose target is this one's, itself too, is updated. An
/// empty target matches nothing (the engine search skips empty fields).
fn momentary_update_all(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    value: f32,
    start: bool,
) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let mut found = None;
    while let Some(other) = eng.find_entity_by_string(found, EntField::Target, &target) {
        found = Some(other);
        if state.kind(other) == Some(Kind::MomentaryRotButton) {
            if start {
                momentary_update_self(state, eng, other, value)
            } else {
                momentary_update_self_return(state, eng, other, value)
            }
        }
    }
}

/// Each entity named by the target is used with USE_SET and the value.
fn momentary_update_target(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    value: f32,
) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    if target.is_empty() {
        return;
    }
    let mut found = None;
    while let Some(other) = eng.find_entity_by_string(found, EntField::TargetName, &target) {
        found = Some(other);
        use_entity(
            state,
            actors,
            eng,
            other,
            Some(ent),
            Some(ent),
            UseType::Set(value),
        );
    }
}

/// The first use after a stop turns the other way and plays the sound, unless the
/// button is already at the end it turns to.
fn momentary_update_self(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, value: f32) {
    let Some(row) = state.momentary_buttons.get_mut(&ent) else {
        return;
    };
    let play = !row.last_used;
    if play {
        row.direction = -row.direction;
    }
    row.last_used = true;
    let Some(v) = eng.ent_mut(ent) else { return };
    v.nextthink = v.ltime + 0.1;
    if row.direction > 0 && value >= 1.0 {
        v.avelocity = [0.0; 3];
        v.angles = row.end;
        return;
    }
    if row.direction < 0 && value <= 0.0 {
        v.avelocity = [0.0; 3];
        v.angles = row.start;
        return;
    }
    if play {
        let noise = v.noise.clone();
        eng.emit_sound(ent, CHAN_VOICE, &noise, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
    }
    let Some(v) = eng.ent_mut(ent) else { return };
    if v.nextthink < v.ltime {
        v.nextthink = v.ltime + 0.1;
    } else {
        v.nextthink += 0.1;
    }
    let turn = row.direction as f32 * v.speed;
    v.avelocity = v.movedir.map(|x| turn * x);
    row.think = MomentaryThink::Off;
}

fn momentary_update_self_return(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    value: f32,
) {
    let Some(row) = state.momentary_buttons.get_mut(&ent) else {
        return;
    };
    let Some(v) = eng.ent_mut(ent) else { return };
    if value <= 0.0 {
        v.avelocity = [0.0; 3];
        v.angles = row.start;
        v.nextthink = -1.0;
        row.think = MomentaryThink::None;
    } else {
        v.avelocity = v.movedir.map(|x| -row.return_speed * x);
        v.nextthink = v.ltime + 0.1;
    }
}

/// The think of a momentary_rot_button, by its row.
pub(crate) fn momentary_rot_button_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = state.momentary_buttons.get_mut(&ent) else {
        return;
    };
    match row.think {
        MomentaryThink::None => {}
        MomentaryThink::Off => {
            let Some(v) = eng.ent_mut(ent) else { return };
            v.avelocity = [0.0; 3];
            row.last_used = false;
            if v.spawnflags & SF_PENDULUM_AUTO_RETURN != 0 && row.return_speed > 0.0 {
                row.think = MomentaryThink::Return;
                v.nextthink = v.ltime + 0.1;
                row.direction = -1;
            } else {
                row.think = MomentaryThink::None;
            }
        }
        MomentaryThink::Return => {
            let Some(v) = eng.ent(ent) else { return };
            let value = toggle::axis_delta(v.spawnflags, v.angles, row.start) / row.distance;
            momentary_update_all(state, eng, ent, value, false);
            if value > 0.0 {
                momentary_update_target(state, actors, eng, ent, value);
            }
        }
    }
}

/// SF_BTARGET_USE and SF_BTARGET_ON.
pub(crate) const SF_BTARGET_USE: i32 = 1 << 0;
const SF_BTARGET_ON: i32 = 1 << 1;

pub(crate) fn button_target_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::ButtonTarget);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.movetype = MOVETYPE_PUSH;
    v.solid = SOLID_BSP;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = DAMAGE_YES;
        if v.spawnflags & SF_BTARGET_ON != 0 {
            v.frame = 1.0;
        }
    }
    true
}

/// The frame flips, and the targets fire on or off by it through CBaseEntity's
/// SUB_UseTargets, which has no delay.
pub(crate) fn button_target_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let on = eng.ent(ent).is_some_and(|v| v.frame as i32 != 0);
    if !crate::kind::should_toggle(use_type, on) {
        return;
    }
    let now_on = if let Some(v) = eng.ent_mut(ent) {
        v.frame = 1.0 - v.frame;
        v.frame != 0.0
    } else {
        return;
    };
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    if target.is_empty() {
        return;
    }
    crate::fire::fire_targets(
        state,
        actors,
        eng,
        &target,
        activator,
        Some(ent),
        if now_on { UseType::On } else { UseType::Off },
    );
}

/// A hit toggles it like a use, with the attacker as the activator.
pub(crate) fn button_target_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    attacker: u16,
) {
    button_target_use(state, actors, eng, ent, Some(attacker), UseType::Toggle);
}

/// BUTTON_CODE: what a touch or a use of a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonCode {
    Nothing,
    Activate,
    Return,
}

/// with CBaseToggle::KeyValue for the wait, lip and distance. The sound of a `sounds` of 0 is the
/// null sound, which the original still plays.
fn read_keys(state: &mut GameState, ent: u16, keys: &Keys) -> Button {
    toggle::read_keys(state, ent, keys);
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let int = |name: &str| last_value(keys, name).map_or(0, atoi);
    let byte = |name: &str| int(name) as u8;
    // A lock sound of 0 is no lock sound.
    let lock_sound = |name: &str| {
        let sound = byte(name);
        (sound != 0).then(|| button_sound(i32::from(sound)).to_string())
    };
    let sentence = |name: &str, groups: &[&str]| {
        byte(name)
            .checked_sub(1)
            .and_then(|i| groups.get(usize::from(i)))
            .map(|s| (*s).to_string())
    };
    Button {
        lip: float("lip"),
        wait: float("wait"),
        distance: float("distance"),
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
        ..Button::default()
    }
}

/// With the noise that both Spawns set (kept in `pev->noise`): the sparks of a sparking
/// button, then its lock sounds.
fn precache(eng: &mut dyn EngineApi, ent: u16, keys: &Keys, button: &Button, spark: bool) {
    let noise = button_sound(last_value(keys, "sounds").map_or(0, atoi));
    eng.precache_sound(noise);
    if let Some(v) = eng.ent_mut(ent) {
        v.noise = noise.to_string();
    }
    if spark {
        for name in SPARK_SOUNDS {
            eng.precache_sound(name);
        }
    }
    for name in [
        button.locks.locked.as_deref(),
        button.locks.unlocked.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        eng.precache_sound(name);
    }
}

fn toggle_state(state: &GameState, ent: u16) -> ToggleState {
    state.toggles.get(&ent).map(|t| t.state).unwrap_or_default()
}

fn set_toggle_state(state: &mut GameState, ent: u16, to: ToggleState) {
    state.toggles.entry(ent).or_default().state = to;
}

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

fn speed_of(eng: &dyn EngineApi, ent: u16) -> f32 {
    eng.ent(ent).map_or(0.0, |v| v.speed)
}

/// The entity that started the button's move, as `m_hActivator`.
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
    if let Some(button) = state.buttons.get_mut(&ent) {
        button.touch = touch;
    }
}

/// The button's noise, on CHAN_VOICE.
fn emit_noise(eng: &mut dyn EngineApi, ent: u16) {
    let Some(noise) = eng.ent(ent).map(|v| v.noise.clone()) else {
        return;
    };
    eng.emit_sound(ent, CHAN_VOICE, &noise, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// Plays the button's lock sound, with the button's wait (fbutton TRUE).
fn play_button_lock_sound(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, locked: bool) {
    let GameState {
        sentences, buttons, ..
    } = state;
    if let Some(button) = buttons.get_mut(&ent) {
        play_lock_sounds(
            sentences,
            eng,
            ent,
            &mut button.locks,
            locked,
            BUTTON_SOUNDWAIT,
        );
    }
}

/// a button that slides. Its pressed point is its origin moved by the size less the 2 units the
/// engine adds, less the lip.
pub(crate) fn func_button_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncButton);
    let mut button = read_keys(state, ent, keys);
    toggle::set_movedir(eng, ent);
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    let (flags, model) = (v.spawnflags, v.model.clone());
    let spark = flags & SF_BUTTON_SPARK_IF_OFF != 0;
    precache(eng, ent, keys, &button, spark);

    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_PUSH;
        v.solid = SOLID_BSP;
    }
    eng.set_model(ent, &model);

    if let Some(v) = eng.ent_mut(ent) {
        if v.speed == 0.0 {
            v.speed = DEFAULT_SPEED;
        }
        // CBaseButton::Spawn: a button with health can be shot.
        if v.health > 0.0 {
            v.takedamage = DAMAGE_YES;
        }
    }
    if button.wait == 0.0 {
        button.wait = 1.0;
    }
    if button.lip == 0.0 {
        button.lip = 4.0;
    }

    let Some(v) = eng.ent(ent) else {
        return false;
    };
    button.pos1 = v.origin;
    button.pos2 = toggle::end_position(v, button.lip);
    let gap = unrounded(button.pos2, button.pos1);
    // A button that does not move, or is flagged not to, is pressed where it is.
    if length_f64(gap) < 1.0 || flags & SF_BUTTON_DONTMOVE != 0 {
        button.pos2 = button.pos1;
    }
    button.stay_pushed = button.wait == -1.0;
    button.rotating = false;
    button.touch = flags & SF_BUTTON_TOUCH_ONLY != 0;
    finish_spawn(state, eng, ent, button, spark);
    true
}

/// a button that turns about its axis. It does not call Precache, so its lock sounds are never set,
/// and it plays none.
pub(crate) fn func_rot_button_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::FuncRotButton);
    let mut button = read_keys(state, ent, keys);
    button.locks = LockSounds::default();
    if button.wait == 0.0 {
        button.wait = 1.0;
    }
    button.stay_pushed = button.wait == -1.0;
    button.rotating = true;
    button.spawn_angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    precache(eng, ent, keys, &button, false);
    finish_spawn(state, eng, ent, button, false);
    rot_button_start(state, eng, ent);
    true
}

/// The button is back at the angles of the map. What it was going to do next is still due, as
/// Spawn sets no think and leaves the turn and the frame alone.
pub(crate) fn rot_button_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(angles) = state.buttons.get(&ent).map(|b| b.spawn_angles) else {
        return;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
    }
    rot_button_start(state, eng, ent);
}

/// The part of CRotButton::Spawn that the Restart runs again: the axis, the body, and the two
/// angles from where the button stands.
fn rot_button_start(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    toggle::axis_dir(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if v.spawnflags & SF_ROTBUTTON_BACKWARDS != 0 {
        v.movedir = v.movedir.map(|d| -d);
    }
    v.movetype = MOVETYPE_PUSH;
    v.solid = if v.spawnflags & SF_ROTBUTTON_NOTSOLID != 0 {
        SOLID_NOT
    } else {
        SOLID_BSP
    };
    if v.speed == 0.0 {
        v.speed = DEFAULT_SPEED;
    }
    // CRotButton::Spawn: the same health check as CBaseButton::Spawn.
    if v.health > 0.0 {
        v.takedamage = DAMAGE_YES;
    }
    let (flags, movedir, angles, model) = (v.spawnflags, v.movedir, v.angles, v.model.clone());
    eng.set_model(ent, &model);
    set_toggle_state(state, ent, ToggleState::AtBottom);
    if let Some(button) = state.buttons.get_mut(&ent) {
        button.angle1 = angles;
        button.angle2 = std::array::from_fn(|i| angles[i] + movedir[i] * button.distance);
        button.touch = flags & SF_BUTTON_TOUCH_ONLY != 0;
    }
}

/// Stores the button's row and puts it at its bottom. A sparking button starts its spark think.
fn finish_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    button: Button,
    spark: bool,
) {
    set_toggle_state(state, ent, ToggleState::AtBottom);
    if spark {
        toggle::set_think(state, ent, Some(ToggleThink::ButtonSpark));
        // No hurry: the sparks start once everything else has spawned.
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now + 0.5;
        }
    }
    state.buttons.insert(ent, button);
}

/// A touch-only button has no Use. A button that is moving ignores a use, and a pressed one that is
/// not toggled ignores it too.
pub(crate) fn button_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if spawnflags(eng, ent) & SF_BUTTON_TOUCH_ONLY != 0 {
        return;
    }
    let cur = toggle_state(state, ent);
    if cur == ToggleState::GoingUp || cur == ToggleState::GoingDown {
        return;
    }
    set_activator(state, eng, ent, activator);
    if cur == ToggleState::AtTop {
        let Some(button) = state.buttons.get(&ent) else {
            return;
        };
        let stay = button.stay_pushed;
        if !stay && spawnflags(eng, ent) & SF_BUTTON_TOGGLE != 0 {
            emit_noise(eng, ent);
            button_return(state, actors, eng, ent);
        }
    } else {
        button_activate(state, actors, eng, ent);
    }
}

fn response_to_touch(state: &GameState, eng: &dyn EngineApi, ent: u16) -> ButtonCode {
    let cur = toggle_state(state, ent);
    let stay = state.buttons.get(&ent).is_some_and(|b| b.stay_pushed);
    let toggled = spawnflags(eng, ent) & SF_BUTTON_TOGGLE != 0;
    // Ignore touches if the button is moving, or pushed in and waiting to come out.
    if cur == ToggleState::GoingUp
        || cur == ToggleState::GoingDown
        || (cur == ToggleState::AtTop && !stay && !toggled)
    {
        return ButtonCode::Nothing;
    }
    if cur == ToggleState::AtTop {
        if toggled && !stay {
            return ButtonCode::Return;
        }
        return ButtonCode::Nothing;
    }
    ButtonCode::Activate
}

/// Only a player presses a
/// button by touch. A touch that is not set does nothing.
pub(crate) fn button_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !state.buttons.get(&ent).is_some_and(|b| b.touch) {
        return;
    }
    if !eng.ent(other).is_some_and(|v| v.classname == "player") {
        return;
    }
    set_activator(state, eng, ent, Some(other));
    let code = response_to_touch(state, eng, ent);
    if code == ButtonCode::Nothing {
        return;
    }
    if toggle::is_locked_by_master(state, actors.players, eng, ent) {
        play_button_lock_sound(state, eng, ent, true);
        return;
    }
    // The touch is off until the movement is finished.
    set_touch(state, ent, false);
    match code {
        ButtonCode::Return => {
            emit_noise(eng, ent);
            let activator = activator_of(state, eng, ent);
            use_targets(state, actors, eng, ent, activator, UseType::Toggle);
            button_return(state, actors, eng, ent);
        }
        ButtonCode::Activate => button_activate(state, actors, eng, ent),
        ButtonCode::Nothing => {}
    }
}

/// A shootable button acts exactly like the touch it would currently accept. The touch is cleared
/// even when the attacker is gone, and the original function returns FALSE whether it did work or
/// not.
pub(crate) fn button_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    attacker: u16,
) -> bool {
    let code = response_to_touch(state, eng, ent);
    if code == ButtonCode::Nothing {
        return false;
    }
    set_touch(state, ent, false);
    set_activator(state, eng, ent, Some(attacker));
    if activator_of(state, eng, ent).is_none() {
        return false;
    }
    match code {
        ButtonCode::Return => {
            emit_noise(eng, ent);
            if spawnflags(eng, ent) & SF_BUTTON_TOGGLE == 0 {
                let activator = activator_of(state, eng, ent);
                use_targets(state, actors, eng, ent, activator, UseType::Toggle);
            }
            button_return(state, actors, eng, ent);
        }
        ButtonCode::Activate => button_activate(state, actors, eng, ent),
        ButtonCode::Nothing => {}
    }
    false
}

/// The button starts to
/// its pressed point or angle. A locked button plays its locked sound instead.
fn button_activate(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    emit_noise(eng, ent);
    if toggle::is_locked_by_master(state, actors.players, eng, ent) {
        play_button_lock_sound(state, eng, ent, true);
        return;
    }
    play_button_lock_sound(state, eng, ent, false);

    set_toggle_state(state, ent, ToggleState::GoingUp);
    state.toggles.entry(ent).or_default().move_done = MoveDone::ButtonTriggerAndWait;
    let Some(button) = state.buttons.get(&ent) else {
        return;
    };
    let (rotating, pos2, angle2) = (button.rotating, button.pos2, button.angle2);
    let speed = speed_of(eng, ent);
    if rotating {
        toggle::angular_move(state, actors, eng, ent, angle2, speed);
    } else {
        toggle::linear_move(state, actors, eng, ent, pos2, speed);
    }
}

/// The button has reached
/// its pressed point: it fires its targets, and waits before it comes out.
pub(crate) fn trigger_and_wait(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if toggle::is_locked_by_master(state, actors.players, eng, ent) {
        return;
    }
    set_toggle_state(state, ent, ToggleState::AtTop);
    let Some(button) = state.buttons.get(&ent) else {
        return;
    };
    let (stay, touch_only) = (
        button.stay_pushed,
        spawnflags(eng, ent) & SF_BUTTON_TOUCH_ONLY != 0,
    );
    let toggled = spawnflags(eng, ent) & SF_BUTTON_TOGGLE != 0;

    // A button that stays in, or toggles, is used only: its touch comes back
    // only if it is a touch-only button.
    if stay || toggled {
        set_touch(state, ent, touch_only);
    } else {
        let wait = button.wait;
        let ltime = eng.ent(ent).map_or(0.0, |v| v.ltime);
        toggle::set_think(state, ent, Some(ToggleThink::ButtonReturn));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = ltime + wait;
        }
    }

    // The button shows its pressed texture.
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = 1.0;
    }
    let activator = activator_of(state, eng, ent);
    use_targets(state, actors, eng, ent, activator, UseType::Toggle);
}

/// the button starts to its
/// home point or angle. It shows its normal texture.
pub(crate) fn button_return(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    set_toggle_state(state, ent, ToggleState::GoingDown);
    state.toggles.entry(ent).or_default().move_done = MoveDone::ButtonBackHome;
    let Some(button) = state.buttons.get(&ent) else {
        return;
    };
    let (rotating, pos1, angle1) = (button.rotating, button.pos1, button.angle1);
    let speed = speed_of(eng, ent);
    if rotating {
        toggle::angular_move(state, actors, eng, ent, angle1, speed);
    } else {
        toggle::linear_move(state, actors, eng, ent, pos1, speed);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.frame = 0.0;
    }
}

/// The button goes back out, with no activator, so it fires nothing when it is home. One that
/// is home already is done at once.
pub(crate) fn button_restart(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if !state.buttons.contains_key(&ent) {
        return;
    }
    set_activator(state, eng, ent, None);
    toggle::set_movedir(eng, ent);
    button_return(state, actors, eng, ent);
    let touch_only = spawnflags(eng, ent) & SF_BUTTON_TOUCH_ONLY != 0;
    set_touch(state, ent, touch_only);
}

/// The button is home. If something set it off, a
/// toggled button fires its targets, and its target multisources are used. The
/// touch comes back, and a sparking button sparks again.
pub(crate) fn back_home(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    set_toggle_state(state, ent, ToggleState::AtBottom);
    let activator = activator_of(state, eng, ent);
    if activator.is_some() && spawnflags(eng, ent) & SF_BUTTON_TOGGLE != 0 {
        use_targets(state, actors, eng, ent, activator, UseType::Toggle);
    }

    // The multisources this button feeds are used, one at a time, as the original does.
    let target = eng
        .ent(ent)
        .map(|v| v.target.clone())
        .filter(|t| !t.is_empty() && activator.is_some());
    if let Some(target) = target {
        let mut last = None;
        while let Some(e) = eng.find_entity_by_string(last, EntField::TargetName, &target) {
            last = Some(e);
            if state.kind(e) == Some(Kind::MultiSource) {
                use_entity(state, actors, eng, e, activator, Some(ent), UseType::Toggle);
            }
        }
    }

    // Re-instate the touch, the movement cycle is complete.
    let touch_only = spawnflags(eng, ent) & SF_BUTTON_TOUCH_ONLY != 0;
    set_touch(state, ent, touch_only);

    if spawnflags(eng, ent) & SF_BUTTON_SPARK_IF_OFF != 0 {
        toggle::set_think(state, ent, Some(ToggleThink::ButtonSpark));
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now + 0.5;
        }
    }
}

/// The next spark is due 0.1 s plus an engine-random 0 to 1.5 s later. DoSpark uses the button's
/// mins as its location, just as the original caller does.
pub(crate) fn button_spark(eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let delay = eng.random_float(0.0, 1.5);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = (f64::from(now) + (0.1 + delay)) as f32;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let mins = v.mins;
    spark::do_spark(eng, ent, mins);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{CHAN_ITEM, DMG_BULLET};
    use crate::double::Double;
    use crate::entity::MultiSource;
    use crate::spark::TE_SPARKS;
    use crate::toggle::think;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::MsgDest;

    /// An engine whose clock is past the start, so a lock sound's wait is not 0.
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

    /// A brush of `size` at `origin` facing `angles`, spawned at time 10.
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

    /// A button that is pressed up along +Z, 16 units tall, with a lip of 4.
    fn up_button(state: &mut GameState, eng: &mut Double, pairs: &[(&str, &str)]) -> u16 {
        let e = brush(eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, -1.0, 0.0]);
        assert!(func_button_spawn(state, eng, e, &kv(pairs)));
        e
    }

    fn state_of(state: &GameState, e: u16) -> Option<ToggleState> {
        state.toggles.get(&e).map(|t| t.state)
    }

    /// A door that opens along +Z, with its move sound set: each start of its
    /// move is one CHAN_STATIC sound, so the sounds count its moves.
    fn target_door(state: &mut GameState, eng: &mut Double, name: &str) -> u16 {
        use crate::doors::func_door_spawn;
        let e = brush(eng, [100.0, 0.0, 0.0], [64.0, 64.0, 72.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("door").targetname = name.to_string();
        assert!(func_door_spawn(
            state,
            eng,
            e,
            &kv(&[("lip", "8"), ("movesnd", "1")])
        ));
        e
    }

    fn door_moves(eng: &Double, door: u16) -> usize {
        eng.sounds
            .iter()
            .filter(|s| s.0 == door && s.1 == crate::consts::CHAN_STATIC)
            .count()
    }

    /// A button 16 units tall with a lip of 4 slides 10 units up, at 40 a second; its wait defaults
    /// to 1 s.
    #[test]
    fn a_button_is_set_up_to_its_lip_with_the_default_wait_and_speed() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = up_button(&mut state, &mut eng, &[]);
        let b = state.buttons.get(&e).expect("button");
        assert_eq!(b.pos1, [0.0; 3]);
        assert_eq!(b.pos2, [0.0, 0.0, 10.0]);
        assert_eq!(b.wait, 1.0);
        assert_eq!(b.lip, 4.0);
        assert!(!b.stay_pushed);
        assert_eq!(eng.ent(e).expect("button").speed, 40.0);
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
    }

    /// The terms in a sliding button's travel stay float, but the original adds them and subtracts
    /// the lip in double before storing the result.
    #[test]
    fn an_angled_button_uses_double_precision_to_add_its_travel_terms() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(
            &mut eng,
            [3.25, -4.5, 7.75],
            [32.3, 64.7, 10.0],
            [0.0, 45.0, 0.0],
        );
        assert!(func_button_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("lip", "4.3")])
        ));

        let lip = state.buttons.get(&e).expect("button row").lip;
        let v = eng.ent(e).expect("button");
        let travel = (f64::from((v.movedir[0] * (v.size[0] - 2.0)).abs())
            + f64::from((v.movedir[1] * (v.size[1] - 2.0)).abs())
            + f64::from((v.movedir[2] * (v.size[2] - 2.0)).abs())
            - f64::from(lip)) as f32;
        let expected = [0, 1, 2].map(|i| v.origin[i] + v.movedir[i] * travel);
        assert_eq!(state.buttons.get(&e).expect("button row").pos2, expected);
    }

    /// A button with health takes damage, so it is shot rather than used by impulse, and a button
    /// with none keeps the impulse use (CBaseButton::Spawn, and ObjectCaps). The rotating button
    /// does the same.
    #[test]
    fn a_button_with_health_takes_damage_and_has_no_impulse_use() {
        use crate::consts::DAMAGE_NO;
        use crate::object_caps::{object_caps, FCAP_IMPULSE_USE};
        let mut state = GameState::default();
        let mut eng = engine();
        let shot = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(shot).expect("button").health = 10.0;
        assert!(func_button_spawn(&mut state, &mut eng, shot, &kv(&[])));
        assert_eq!(eng.ent(shot).expect("button").takedamage, DAMAGE_YES);
        assert_eq!(object_caps(&state, &eng, shot) & FCAP_IMPULSE_USE, 0);

        let plain = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, -1.0, 0.0]);
        assert!(func_button_spawn(&mut state, &mut eng, plain, &kv(&[])));
        assert_eq!(eng.ent(plain).expect("button").takedamage, DAMAGE_NO);
        assert_eq!(
            object_caps(&state, &eng, plain) & FCAP_IMPULSE_USE,
            FCAP_IMPULSE_USE
        );

        let rot = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, 0.0, 0.0]);
        eng.ent_mut(rot).expect("button").health = 10.0;
        assert!(func_rot_button_spawn(&mut state, &mut eng, rot, &kv(&[])));
        assert_eq!(eng.ent(rot).expect("button").takedamage, DAMAGE_YES);
    }

    /// A press moves the button up, and the arrival fires its target once. While it is pressed, a
    /// use does nothing, so the target is not fired again until the button is home.
    #[test]
    fn a_button_fires_its_target_once_per_press_and_not_again_before_it_returns() {
        let mut state = GameState::default();
        let mut eng = engine();
        let door = target_door(&mut state, &mut eng, "gate");
        let e = up_button(&mut state, &mut eng, &[("wait", "1")]);
        eng.ent_mut(e).expect("button").target = "gate".to_string();

        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
        assert_eq!(door_moves(&eng, door), 0);

        // The button arrives: it fires the door, which starts to open.
        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtTop));
        assert_eq!(door_moves(&eng, door), 1);

        // A second press while it is pressed does nothing.
        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtTop));
        assert_eq!(door_moves(&eng, door), 1);

        // The wait ends and the button comes home.
        eng.set_time(11.0);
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

        // A press on a home button starts it again.
        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
    }

    /// A button whose master is off plays its locked sound and does not move, so it fires nothing.
    #[test]
    fn a_button_locked_by_a_master_that_is_off_plays_its_locked_sound_and_fires_nothing() {
        let mut state = GameState::default();
        let mut eng = engine();
        let door = target_door(&mut state, &mut eng, "gate2");
        let m = brush(&mut eng, [0.0; 3], [0.0; 3], [0.0; 3]);
        eng.ent_mut(m).expect("master").targetname = "lock".to_string();
        state.set_kind(m, Kind::MultiSource);
        state.multisources.insert(
            m,
            MultiSource {
                entities: Vec::new(),
                triggered: vec![true, false],
                globalstate: None,
            },
        );
        let e = up_button(
            &mut state,
            &mut eng,
            &[("master", "lock"), ("locked_sound", "257"), ("wait", "1")],
        );
        eng.ent_mut(e).expect("button").target = "gate2".to_string();

        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
        assert_eq!(door_moves(&eng, door), 0);
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == e && s.1 == CHAN_ITEM && s.2 == "buttons/button1.wav"));
    }

    /// CBaseToggle::KeyValue hands `delay` and `killtarget` to CBaseDelay, so the targets of a
    /// pressed button, and of a door, wait in a DelayedUse.
    #[test]
    fn a_button_and_a_door_with_a_delay_fire_their_targets_later() {
        let keys = [("delay", "3"), ("killtarget", "wall"), ("wait", "1")];
        let mut state = GameState::default();
        let mut eng = engine();
        let button = up_button(&mut state, &mut eng, &keys);
        let door = brush(&mut eng, [100.0, 0.0, 0.0], [64.0; 3], [0.0, -1.0, 0.0]);
        assert!(crate::doors::func_door_spawn(
            &mut state,
            &mut eng,
            door,
            &kv(&keys)
        ));
        let mut tables = crate::actors::Tables::with_players(&[]);
        for ent in [button, door] {
            eng.ent_mut(ent).expect("brush").target = "lift".to_string();
            use_targets(
                &mut state,
                &mut tables.actors(),
                &mut eng,
                ent,
                None,
                UseType::Toggle,
            );
        }
        assert_eq!(state.pending.len(), 2);
        for (&temp, pending) in &state.pending {
            let v = eng.ent(temp).expect("the DelayedUse");
            assert_eq!(v.nextthink, eng.time() + 3.0);
            assert_eq!(v.target, "lift");
            assert_eq!(pending.killtarget.as_deref(), Some("wall"));
        }
    }

    /// A shot reaches CBaseButton::TakeDamage through the shared damage dispatch, so a shootable
    /// button begins its normal press and still reports FALSE.
    #[test]
    fn shooting_a_button_starts_its_press_but_reports_no_damage_taken() {
        let mut state = GameState::default();
        let mut eng = engine();
        let attacker = eng.create_entity().expect("an attacker");
        let e = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("button").health = 10.0;
        assert!(func_button_spawn(&mut state, &mut eng, e, &kv(&[])));

        let mut tables = crate::actors::Tables::with_players(&[]);
        assert!(!crate::combat::multidamage::take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            e,
            attacker,
            attacker,
            20.0,
            DMG_BULLET,
        ));
        assert_eq!(eng.ent(e).expect("button").velocity, [0.0, 0.0, 40.0]);
    }

    /// ButtonSpark takes its three random floats in original order: interval, then DoSpark's volume
    /// and sample. The spark is centered on mins plus half the brush size, rather than at the
    /// button's world origin.
    #[test]
    fn a_sparking_button_uses_the_engine_stream_and_its_brush_center() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(
            &mut eng,
            [100.0, 50.0, 25.0],
            [32.0, 16.0, 8.0],
            [0.0, -1.0, 0.0],
        );
        eng.ent_mut(e).expect("button").spawnflags = SF_BUTTON_SPARK_IF_OFF;
        assert!(func_button_spawn(&mut state, &mut eng, e, &kv(&[])));

        let mut original = EngineRandom::from_idum(-1);
        let next = (f64::from(eng.time()) + (0.1 + original.random_float(0.0, 1.5))) as f32;
        let volume = (original.random_float(0.25, 0.75) * f64::from(0.4_f32)) as f32;
        let sample = SPARK_SOUNDS[(original.random_float(0.0, 1.0) * 6.0) as usize].to_string();

        button_spark(&mut eng, e);

        assert_eq!(eng.ent(e).expect("button").nextthink, next);
        let (dest, kind, body) = eng.sent.last().expect("TE_SPARKS");
        assert_eq!(*dest, MsgDest::Pvs([16.0, 8.0, 4.0]));
        assert_eq!((*kind, body[0]), (crate::consts::SVC_TEMPENTITY, TE_SPARKS));
        let (_, channel, got_sample, got_volume, attenuation, flags, pitch) =
            eng.sounds.last().expect("spark sound");
        assert_eq!(*channel, CHAN_VOICE);
        assert_eq!(got_sample, &sample);
        assert_eq!(*got_volume, volume);
        assert_eq!((*attenuation, *flags, *pitch), (ATTN_NORM, 0, PITCH_NORM));
    }

    /// A touch-only button is pressed by a player's touch and by nothing else, and it has no use.
    #[test]
    fn a_touch_only_button_is_pressed_by_a_player_touch_and_not_by_anything_else() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [32.0, 32.0, 16.0], [0.0, -1.0, 0.0]);
        eng.ent_mut(e).expect("button").spawnflags = SF_BUTTON_TOUCH_ONLY;
        assert!(func_button_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("wait", "1")])
        ));

        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));

        let thing = eng.create_entity().expect("a slot");
        button_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            thing,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));

        let player = eng.create_entity().expect("a slot");
        eng.ent_mut(player).expect("player").classname = "player".to_string();
        button_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            player,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
    }

    /// A rotating button turns to its angle at its speed, and comes home.
    #[test]
    fn a_rotating_button_turns_its_distance_and_comes_home() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0, 8.0, 8.0], [0.0; 3]);
        eng.ent_mut(e).expect("button").speed = 45.0;
        assert!(func_rot_button_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90"), ("wait", "1")])
        ));
        assert_eq!(state.buttons.get(&e).expect("row").angle2, [0.0, 90.0, 0.0]);

        button_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            None,
        );
        assert_eq!(state_of(&state, e), Some(ToggleState::GoingUp));
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0, 45.0, 0.0]);

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        assert_eq!(eng.ent(e).expect("button").angles, [0.0, 90.0, 0.0]);
        assert_eq!(state_of(&state, e), Some(ToggleState::AtTop));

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
        assert_eq!(eng.ent(e).expect("button").angles, [0.0; 3]);
        assert_eq!(state_of(&state, e), Some(ToggleState::AtBottom));
    }

    /// SF_BTARGET_ON is bit 1 and SF_BTARGET_USE bit 0: the on flag starts the frame at 1, and the
    /// use flag adds the impulse use.
    #[test]
    fn a_button_target_starts_on_by_its_on_flag_and_is_used_by_its_use_flag() {
        use crate::object_caps::{object_caps, FCAP_IMPULSE_USE};
        let mut state = GameState::default();
        let mut eng = engine();
        let on = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        eng.ent_mut(on).expect("target").spawnflags = 2;
        assert!(button_target_spawn(&mut state, &mut eng, on, &kv(&[])));
        assert_eq!(eng.ent(on).expect("target").frame, 1.0);
        assert_eq!(object_caps(&state, &eng, on), 0);

        let usable = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        eng.ent_mut(usable).expect("target").spawnflags = 1;
        assert!(button_target_spawn(&mut state, &mut eng, usable, &kv(&[])));
        assert_eq!(eng.ent(usable).expect("target").frame, 0.0);
        assert_eq!(object_caps(&state, &eng, usable), FCAP_IMPULSE_USE);
    }

    /// A momentary_rot_button is used while the key is held, unless it is a door
    /// (CMomentaryRotButton::ObjectCaps).
    #[test]
    fn a_momentary_button_is_used_continuously_unless_it_is_a_door() {
        use crate::object_caps::{object_caps, FCAP_CONTINUOUS_USE};
        let mut state = GameState::default();
        let mut eng = engine();
        let held = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        assert!(momentary_rot_button_spawn(
            &mut state,
            &mut eng,
            held,
            &kv(&[("distance", "90")])
        ));
        assert_eq!(object_caps(&state, &eng, held), FCAP_CONTINUOUS_USE);

        let door = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        eng.ent_mut(door).expect("button").spawnflags = SF_MOMENTARY_DOOR;
        assert!(momentary_rot_button_spawn(
            &mut state,
            &mut eng,
            door,
            &kv(&[("distance", "90")])
        ));
        assert_eq!(object_caps(&state, &eng, door), 0);
    }

    /// A use that finds the button at its end stops it there before PlaySound, so no sound is made
    /// (CMomentaryRotButton::UpdateSelf).
    #[test]
    fn a_momentary_button_used_at_its_end_makes_no_sound() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        // UpdateAllButtons finds the button itself by its target.
        eng.ent_mut(e).expect("button").target = "door".into();
        assert!(momentary_rot_button_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90"), ("sounds", "1")])
        ));
        eng.ent_mut(e).expect("button").angles = [0.0, 90.0, 0.0];
        eng.sounds.clear();
        let mut tables = crate::actors::Tables::with_players(&[]);
        momentary_rot_button_use(&mut state, &mut tables.actors(), &mut eng, e);
        assert!(eng.sounds.is_empty(), "{:?}", eng.sounds);
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0; 3]);
        assert_eq!(eng.ent(e).expect("button").ideal_yaw, 1.0);
    }

    /// Off sets m_direction to -1 and the think to Return on an auto-return button; a use then
    /// turns it forward again and sets the think back to Off, so the next think stops it rather
    /// than returning it.
    #[test]
    fn a_momentary_button_used_while_returning_turns_forward_and_then_stops() {
        let mut state = GameState::default();
        let mut eng = engine();
        let e = brush(&mut eng, [0.0; 3], [8.0; 3], [0.0; 3]);
        eng.ent_mut(e).expect("button").spawnflags = SF_PENDULUM_AUTO_RETURN;
        eng.ent_mut(e).expect("button").target = "door".into();
        assert!(momentary_rot_button_spawn(
            &mut state,
            &mut eng,
            e,
            &kv(&[("distance", "90"), ("returnspeed", "50")])
        ));
        let mut tables = crate::actors::Tables::with_players(&[]);
        momentary_rot_button_use(&mut state, &mut tables.actors(), &mut eng, e);
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0, 100.0, 0.0]);
        // Off: the button stops and is due to return.
        momentary_rot_button_think(&mut state, &mut tables.actors(), &mut eng, e);
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0; 3]);
        assert_eq!(eng.ent(e).expect("button").nextthink, 10.1);

        eng.ent_mut(e).expect("button").angles = [0.0, 45.0, 0.0];
        momentary_rot_button_use(&mut state, &mut tables.actors(), &mut eng, e);
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0, 100.0, 0.0]);
        momentary_rot_button_think(&mut state, &mut tables.actors(), &mut eng, e);
        assert_eq!(eng.ent(e).expect("button").avelocity, [0.0; 3]);
    }
}
