//! The brushes that walk a chain of path_corner entities: func_train (CFuncTrain) and
//! func_guntarget (CGunTarget), with path_corner (CPathCorner). They move on the CBaseToggle
//! movement of toggle.rs.
//!
//! Deviations from the original:
//! - pev->enemy and m_pevCurrentTarget are kept in the rows.
//! - The ALERT lines are not printed.

use crate::questions;
use gs_hooks::surface::{EngineApi, EntField};

use crate::actors::Actors;
use crate::combat::multidamage;
use crate::consts::{
    CHAN_STATIC, CHAN_VOICE, DAMAGE_AIM, DAMAGE_NO, DMG_CRUSH, EF_NOINTERP, FL_MONSTER,
    MOVETYPE_PUSH, SOLID_BSP, SOLID_NOT,
};
use crate::entity::GameState;
use crate::entvars::{atof, atoi};
use crate::factory::Keys;
use crate::fire::{fire_targets, pop_name};
use crate::kind::{should_toggle, Kind, UseType};
use crate::plats::{self, emit, stop};
use crate::toggle::{self, MoveDone, ToggleThink};
use crate::trigger::last_value;

/// SF_TRAIN_WAIT_RETRIGGER: the train waits for a use.
const SF_TRAIN_WAIT_RETRIGGER: i32 = 1 << 0;
/// SF_TRACKTRAIN_PASSABLE: the train is not solid.
const SF_TRACKTRAIN_PASSABLE: i32 = 1 << 3;
/// The spawnflags of a path_corner.
const SF_CORNER_TELEPORT: i32 = 1 << 1;
const SF_CORNER_FIREONCE: i32 = 1 << 2;
/// SF_GUNTARGET_START_ON.
const SF_GUNTARGET_START_ON: i32 = 1 << 0;

/// The fields of CFuncTrain and its CBasePlatTrain base.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FuncTrain {
    /// m_volume.
    pub(crate) volume: f32,
    /// m_flWait: the delay of the corner it stands at.
    pub(crate) wait: f32,
    /// m_sounds: kept, read by nothing.
    pub(crate) sounds: i32,
    /// pev->enemy: the corner it last left for.
    pub(crate) enemy: Option<u16>,
    /// m_pevCurrentTarget: the corner it goes to or stands at.
    pub(crate) current: Option<u16>,
    /// m_pevFirstTarget: the corner Activate placed it at.
    pub(crate) first: Option<u16>,
    /// m_vStartPosition: the origin it spawned at.
    pub(crate) start_position: [f32; 3],
    /// m_activated: Activate has placed it at its first corner.
    pub(crate) activated: bool,
    /// m_flActivateFinished: when Blocked hurts again.
    pub(crate) activate_finished: f32,
}

/// The fields of a path_corner.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Corner {
    /// m_flWait: how long a train stands here.
    pub(crate) wait: f32,
}

/// The fields of CGunTarget.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct GunTarget {
    /// m_on: never set (see `gun_target_use`).
    pub(crate) on: bool,
    /// m_hTargetEnt: the corner it goes to.
    pub(crate) target_ent: Option<u16>,
    /// m_flWait.
    pub(crate) wait: f32,
}

/// The first entity named by pev->target, or none for an empty target.
pub(crate) fn get_next_target(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<u16> {
    let next = hooks
        .next_target
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            next_target_port(eng, ent).unwrap_or(0)
        });
    Some(next).filter(|&e| e != 0 && eng.ent(e).is_some())
}

fn next_target_port(eng: &mut dyn EngineApi, ent: u16) -> Option<u16> {
    let target = eng.ent(ent).map(|v| v.target.clone())?;
    if target.is_empty() {
        return None;
    }
    eng.find_entity_by_string(None, EntField::TargetName, &target)
        .filter(|&e| e != 0)
}

/// The virtual GetDelay: m_flWait for a CBaseToggle and a path_corner, 0 for the rest. The
/// CBaseToggle classes whose port keeps no m_flWait (multi_manager, trigger_hurt, trigger_push and
/// the other CBaseTrigger classes but trigger_multiple, trigger_once and trigger_counter) give 0.
pub(crate) fn get_delay(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> f32 {
    hooks
        .toggle_delay
        .dispatch(&mut (), eng, ent, |_, _, ent| own_delay(state, ent))
}

fn own_delay(state: &GameState, ent: u16) -> f32 {
    let toggle = |w: Option<f32>| w.unwrap_or(0.0);
    match state.kind(ent) {
        Some(Kind::PathCorner) => toggle(state.corners.get(&ent).map(|c| c.wait)),
        Some(Kind::FuncTrain) => toggle(state.func_trains.get(&ent).map(|t| t.wait)),
        Some(Kind::FuncGunTarget) => toggle(state.gun_targets.get(&ent).map(|t| t.wait)),
        _ if state.plats.contains_key(&ent) => toggle(state.plats.get(&ent).map(|p| p.wait)),
        _ if state.doors.contains_key(&ent) => toggle(state.doors.get(&ent).map(|d| d.wait)),
        _ if state.buttons.contains_key(&ent) => toggle(state.buttons.get(&ent).map(|b| b.wait)),
        // trigger_multiple, trigger_once and trigger_counter.
        _ => toggle(state.multi_triggers.get(&ent).map(|t| t.wait)),
    }
}

/// The pass target of a corner: its pev->message, fired, and cleared from a fire-once corner. The
/// corner may be any entity.
pub(crate) fn fire_pass_target(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    corner: u16,
) {
    let mut name = pop_name(&mut state.names);
    let has_message = eng.ent_or_stale(corner).is_some_and(|v| {
        name.push_str(&v.message);
        !v.message.is_empty()
    });
    if !has_message {
        state.give_name(name);
        return;
    }
    fire_targets(
        state,
        actors,
        eng,
        &name,
        Some(ent),
        Some(ent),
        UseType::Toggle,
    );
    state.give_name(name);
    if eng
        .ent_or_stale(corner)
        .is_some_and(|v| v.spawnflags & SF_CORNER_FIREONCE != 0)
    {
        if let Some(v) = eng.ent_or_stale_mut(corner) {
            v.message.clear();
        }
    }
}

/// Where a brush stands at `corner`: the corner's origin less the brush's centre.
fn at_corner(eng: &dyn EngineApi, ent: u16, corner: u16) -> [f32; 3] {
    let origin = eng.ent(corner).map_or([0.0; 3], |v| v.origin);
    let (mins, maxs) = eng
        .ent(ent)
        .map_or(([0.0; 3], [0.0; 3]), |v| (v.mins, v.maxs));
    // Rounded once, when the sum is stored.
    std::array::from_fn(|i| {
        let centre = (f64::from(mins[i]) + f64::from(maxs[i])) * 0.5;
        (f64::from(origin[i]) - centre) as f32
    })
}

/// Spawn is empty; the keys are `wait` and the entvars `speed` and `message`.
pub(crate) fn path_corner_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if eng.ent(ent).is_none() {
        return false;
    }
    state.set_kind(ent, Kind::PathCorner);
    state.corners.insert(
        ent,
        Corner {
            wait: last_value(keys, "wait").map_or(0.0, atof),
        },
    );
    true
}

pub(crate) fn func_train_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if eng.ent(ent).is_none() {
        return false;
    }
    state.set_kind(ent, Kind::FuncTrain);
    let k = plats::read_keys(keys);
    state.toggles.entry(ent).or_default().final_angle[0] = k.rotation;
    let mut row = FuncTrain {
        volume: k.volume,
        wait: k.wait,
        sounds: last_value(keys, "sounds").map_or(0, atoi),
        ..FuncTrain::default()
    };
    plats::precache_sounds(eng, ent, &k);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    row.start_position = v.origin;
    if v.dmg == 0.0 {
        v.dmg = 2.0;
    }
    v.movetype = MOVETYPE_PUSH;
    v.solid = if v.spawnflags & SF_TRACKTRAIN_PASSABLE != 0 {
        SOLID_NOT
    } else {
        SOLID_BSP
    };
    let model = v.model.clone();
    eng.set_model(ent, &model);
    let Some((mins, maxs, origin)) = eng.ent(ent).map(|v| (v.mins, v.maxs, v.origin)) else {
        return false;
    };
    eng.set_size(ent, mins, maxs);
    eng.set_origin(ent, origin);
    let target = eng
        .ent(ent)
        .map(|v| v.target.clone())
        .and_then(|t| eng.find_entity_by_string(None, EntField::TargetName, &t));
    row.first = Some(target.unwrap_or(0));
    if row.volume == 0.0 {
        row.volume = 0.85;
    }
    state.func_trains.insert(ent, row);
    true
}

/// The blocker takes the train's crush damage, at most once in half a second.
pub(crate) fn train_blocked(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let now = eng.time();
    let Some(row) = state.func_trains.get_mut(&ent) else {
        return;
    };
    if now < row.activate_finished {
        return;
    }
    row.activate_finished = now + 0.5;
    let dmg = eng.ent(ent).map_or(0.0, |v| v.dmg);
    multidamage::take_damage(state, actors, eng, other, ent, ent, dmg, DMG_CRUSH);
}

/// The stop sounds of a train: the moving sound stops, the stop sound plays.
fn train_stop_sounds(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = state.func_trains.get(&ent) {
        plats::with_noises(eng, ent, |eng, noise, noise1| {
            stop(eng, ent, CHAN_STATIC, noise);
            emit(eng, ent, CHAN_VOICE, noise1, row.volume);
        });
    }
}

/// A waiting train goes on to its next corner. A moving one stops where it is
/// and is to go back to the corner it left for; its moving sound plays on.
pub(crate) fn train_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(flags) = eng.ent(ent).map(|v| v.spawnflags) else {
        return;
    };
    if flags & SF_TRAIN_WAIT_RETRIGGER != 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags &= !SF_TRAIN_WAIT_RETRIGGER;
        }
        train_next(state, actors, eng, ent);
        return;
    }
    let enemy = state.func_trains.get(&ent).and_then(|r| r.enemy);
    let back = enemy
        .and_then(|e| eng.ent_or_stale(e))
        .map(|v| v.targetname.clone());
    if let Some(v) = eng.ent_mut(ent) {
        v.spawnflags |= SF_TRAIN_WAIT_RETRIGGER;
        if let Some(back) = back {
            v.target = back;
        }
        v.nextthink = 0.0;
        v.velocity = [0.0; 3];
    }
    if let Some(row) = state.func_trains.get(&ent) {
        plats::with_noises(eng, ent, |eng, _, noise1| {
            emit(eng, ent, CHAN_VOICE, noise1, row.volume)
        });
    }
}

/// At a corner: its pass target fires. A corner or a train that waits for a
/// use stops the train; a corner wait holds it; else it goes on at once.
pub(crate) fn train_wait(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if let Some(current) = state.func_trains.get(&ent).and_then(|r| r.current) {
        fire_pass_target(state, actors, eng, ent, current);
        let corner_flags = eng.ent_or_stale(current).map_or(0, |v| v.spawnflags);
        let own = eng.ent(ent).map_or(0, |v| v.spawnflags);
        if (corner_flags | own) & SF_TRAIN_WAIT_RETRIGGER != 0 {
            if let Some(v) = eng.ent_mut(ent) {
                v.spawnflags |= SF_TRAIN_WAIT_RETRIGGER;
            }
            train_stop_sounds(state, eng, ent);
            if let Some(v) = eng.ent_mut(ent) {
                v.nextthink = 0.0;
            }
            return;
        }
    }
    let wait = state.func_trains.get(&ent).map_or(0.0, |r| r.wait);
    if wait != 0.0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + wait;
        }
        train_stop_sounds(state, eng, ent);
        toggle::set_think(state, ent, Some(ToggleThink::FuncTrainNext));
    } else {
        train_next(state, actors, eng, ent);
    }
}

/// Leaves for the corner pev->target names, at the speed of the corner it is
/// at (when set), and takes that corner's target and wait. A teleport corner
/// is reached at once.
pub(crate) fn train_next(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(targ) = get_next_target(actors.hooks, eng, ent) else {
        train_stop_sounds(state, eng, ent);
        return;
    };
    let next_target = eng.ent(targ).map(|v| v.target.clone()).unwrap_or_default();
    let wait = get_delay(actors.hooks, state, eng, targ);
    let current = state.func_trains.get(&ent).and_then(|r| r.current);
    let corner_speed = current
        .and_then(|c| eng.ent_or_stale(c))
        .map_or(0.0, |v| v.speed);
    if let Some(v) = eng.ent_mut(ent) {
        // The last target, kept in pev->message.
        v.message = std::mem::replace(&mut v.target, next_target);
        if current.is_some() && corner_speed != 0.0 {
            v.speed = corner_speed;
        }
    }
    let Some(row) = state.func_trains.get_mut(&ent) else {
        return;
    };
    row.wait = wait;
    row.current = Some(targ);
    row.enemy = Some(targ);
    let dest = at_corner(eng, ent, targ);
    if eng
        .ent(targ)
        .is_some_and(|v| v.spawnflags & SF_CORNER_TELEPORT != 0)
    {
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= EF_NOINTERP;
        }
        eng.set_origin(ent, dest);
        train_wait(state, actors, eng, ent);
        return;
    }
    if let Some(row) = state.func_trains.get(&ent) {
        plats::with_noises(eng, ent, |eng, noise, _| {
            stop(eng, ent, CHAN_STATIC, noise);
            emit(eng, ent, CHAN_STATIC, noise, row.volume);
        });
    }
    let speed = eng.ent_mut(ent).map_or(0.0, |v| {
        v.effects &= !EF_NOINTERP;
        v.speed
    });
    state.toggles.entry(ent).or_default().move_done = MoveDone::FuncTrainWait;
    toggle::linear_move(state, actors, eng, ent, dest, speed);
}

/// Puts the train at its first corner. A train with no targetname leaves a tenth of a second later;
/// a named one waits for a use. With no such corner the original reads the world's entvars, so the
/// world (edict 0) is the corner.
fn train_activate(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.func_trains.get_mut(&ent) else {
        return;
    };
    if row.activated {
        return;
    }
    row.activated = true;
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let targ = eng
        .find_entity_by_string(None, EntField::TargetName, &target)
        .unwrap_or(0);
    let next_target = eng.ent(targ).map(|v| v.target.clone()).unwrap_or_default();
    if let Some(row) = state.func_trains.get_mut(&ent) {
        row.current = Some(targ);
        row.first = Some(targ);
    }
    let dest = at_corner(eng, ent, targ);
    if let Some(v) = eng.ent_mut(ent) {
        v.target = next_target;
    }
    eng.set_origin(ent, dest);
    let named = eng.ent(ent).is_some_and(|v| !v.targetname.is_empty());
    if named {
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags |= SF_TRAIN_WAIT_RETRIGGER;
        }
    } else {
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + 0.1;
        }
        toggle::set_think(state, ent, Some(ToggleThink::FuncTrainNext));
    }
}

/// The Activate of every func_train and func_guntarget, in edict order (the
/// pass server_activate runs).
#[cfg(test)]
pub(crate) fn activate_all(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
) {
    for ent in state.kept() {
        activate(hooks, state, eng, ent);
    }
}

/// The Activate of one func_train or func_guntarget.
pub(crate) fn activate(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    match state.kind(ent) {
        Some(Kind::FuncTrain) => train_activate(state, eng, ent),
        Some(Kind::FuncGunTarget) => gun_target_activate(hooks, state, eng, ent),
        _ => {}
    }
}

/// The train stops where it is with its stop sound, goes back to its spawn origin and aims at
/// its first corner. Then Activate runs again, which places it there.
pub(crate) fn train_restart(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = state.func_trains.get_mut(&ent) else {
        return;
    };
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if v.speed == 0.0 {
        v.speed = 100.0;
    }
    if v.dmg == 0.0 {
        v.dmg = 2.0;
    }
    v.movetype = MOVETYPE_PUSH;
    v.velocity = [0.0; 3];
    row.current = row.first;
    eng.set_origin(ent, row.start_position);
    row.activated = false;
    if row.volume == 0.0 {
        row.volume = 0.85;
    }
    let target = row
        .first
        .and_then(|e| eng.ent_or_stale(e))
        .map(|v| v.targetname.clone());
    if let (Some(v), Some(target)) = (eng.ent_mut(ent), target) {
        v.target = target;
    }
    toggle::set_think(state, ent, None);
    train_stop_sounds(state, eng, ent);
    questions::activate(hooks, eng, ent, |eng, ent| train_activate(state, eng, ent));
}

/// CGunTarget has no KeyValue: `wait` is CBaseToggle's, `health` and
/// `message` are entvars.
pub(crate) fn func_guntarget_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if eng.ent(ent).is_none() {
        return false;
    }
    state.set_kind(ent, Kind::FuncGunTarget);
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
    v.takedamage = DAMAGE_NO;
    v.flags |= FL_MONSTER;
    v.max_health = v.health;
    let start_on = v.spawnflags & SF_GUNTARGET_START_ON != 0;
    if start_on {
        v.nextthink = v.ltime + 0.3;
    }
    state.gun_targets.insert(
        ent,
        GunTarget {
            wait: last_value(keys, "wait").map_or(0.0, atof),
            ..GunTarget::default()
        },
    );
    if start_on {
        toggle::set_think(state, ent, Some(ToggleThink::GunTargetStart));
    }
    true
}

fn gun_target_activate(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(targ) = get_next_target(hooks, eng, ent) else {
        return;
    };
    if let Some(row) = state.gun_targets.get_mut(&ent) {
        row.target_ent = Some(targ);
    }
    let dest = at_corner(eng, ent, targ);
    eng.set_origin(ent, dest);
}

pub(crate) fn gun_target_start(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    gun_target_use(state, actors, eng, ent, UseType::On);
}

pub(crate) fn gun_target_next(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    toggle::set_think(state, ent, None);
    let targ = get_next_target(actors.hooks, eng, ent);
    if let Some(row) = state.gun_targets.get_mut(&ent) {
        row.target_ent = targ;
    }
    let Some(targ) = targ else {
        gun_target_stop(eng, ent);
        return;
    };
    state.toggles.entry(ent).or_default().move_done = MoveDone::GunTargetWait;
    let dest = at_corner(eng, ent, targ);
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    toggle::linear_move(state, actors, eng, ent, dest, speed);
}

pub(crate) fn gun_target_wait(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let targ = state
        .gun_targets
        .get(&ent)
        .and_then(|r| r.target_ent)
        .filter(|&t| eng.ent(t).is_some());
    let Some(targ) = targ else {
        gun_target_stop(eng, ent);
        return;
    };
    fire_pass_target(state, actors, eng, ent, targ);
    let wait = get_delay(actors.hooks, state, eng, targ);
    let next_target = eng.ent(targ).map(|v| v.target.clone()).unwrap_or_default();
    if let Some(row) = state.gun_targets.get_mut(&ent) {
        row.wait = wait;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.target = next_target;
    }
    toggle::set_think(state, ent, Some(ToggleThink::GunTargetNext));
    if wait != 0.0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = v.ltime + wait;
        }
    } else {
        gun_target_next(state, actors, eng, ent);
    }
}

fn gun_target_stop(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
        v.nextthink = 0.0;
        v.takedamage = DAMAGE_NO;
    }
}

/// The target loses the damage from its health whatever its takedamage; at 0
/// it stops and fires its message. It never reports damage taken.
pub(crate) fn gun_target_take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    damage: f32,
) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.health > 0.0 {
        v.health -= damage;
        if v.health <= 0.0 {
            v.health = 0.0;
            // Stop does not touch pev->message.
            let message = v.message.clone();
            gun_target_stop(eng, ent);
            if !message.is_empty() {
                fire_targets(
                    state,
                    actors,
                    eng,
                    &message,
                    Some(ent),
                    Some(ent),
                    UseType::Toggle,
                );
            }
        }
    }
    false
}

/// The original never sets m_on, so every use that toggles starts the target again at full health
/// from its next corner.
pub(crate) fn gun_target_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(on) = state.gun_targets.get(&ent).map(|r| r.on) else {
        return;
    };
    if !should_toggle(use_type, on) {
        return;
    }
    if on {
        gun_target_stop(eng, ent);
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = DAMAGE_AIM;
    }
    let targ = get_next_target(actors.hooks, eng, ent);
    if let Some(row) = state.gun_targets.get_mut(&ent) {
        row.target_ent = targ;
    }
    if targ.is_none() {
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.health = v.max_health;
    }
    gun_target_next(state, actors, eng, ent);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{ATTN_NORM, CHAN_STATIC, PITCH_NORM, SND_STOP};
    use crate::double::Double;
    use crate::pathtrack::{self, SF_PATH_DISABLED};

    fn engine() -> Double {
        let mut eng = Double::new(24);
        eng.set_time(10.0);
        eng
    }

    fn keys(kv: &[(&str, &str)]) -> Vec<(String, String)> {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The keys of `e`, with the entvars ones applied to its pev first, as the
    /// spawn path does.
    fn keyed(eng: &mut Double, e: u16, kv: &[(&str, &str)]) -> Vec<(String, String)> {
        for (k, v) in kv {
            crate::entvars::apply(eng, e, k, v);
        }
        keys(kv)
    }

    fn corner(
        state: &mut GameState,
        eng: &mut Double,
        name: &str,
        origin: [f32; 3],
        target: &str,
        kv: &[(&str, &str)],
    ) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot");
        v.origin = origin;
        v.targetname = name.to_string();
        v.target = target.to_string();
        let kv = keyed(eng, e, kv);
        assert!(path_corner_spawn(state, eng, e, &kv));
        e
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

    type Sound = (u16, i32, String, f32, f32, i32, i32);

    fn sound(e: u16, chan: i32, sample: &str, vol: f32, attn: f32, flags: i32) -> Sound {
        (e, chan, sample.to_string(), vol, attn, flags, PITCH_NORM)
    }

    /// A func_train with no targetname starts at its first corner and walks the chain: it leaves at
    /// its own speed, fires the pass target of the corner it reaches, stands there for the corner's
    /// wait with the stop sounds, and leaves at that corner's speed.
    #[test]
    fn a_func_train_walks_a_path_corner_chain_with_speeds_waits_and_targets() {
        let mut state = GameState::default();
        let mut eng = engine();
        corner(&mut state, &mut eng, "c1", [0.0; 3], "c2", &[]);
        corner(
            &mut state,
            &mut eng,
            "c2",
            [100.0, 0.0, 0.0],
            "c3",
            &[("wait", "2"), ("speed", "50"), ("message", "fired")],
        );
        corner(&mut state, &mut eng, "c3", [100.0, 100.0, 0.0], "", &[]);
        let fired = eng.create_entity().expect("a slot");
        eng.ent_mut(fired).unwrap().targetname = "fired".to_string();
        assert!(pathtrack::path_track_spawn(
            &mut state,
            &mut eng,
            fired,
            &[]
        ));

        // The box comes from SET_MODEL, as on a map: the corners place its centre.
        eng.brush_bounds
            .insert("*1".to_string(), ([-8.0, -8.0, -8.0], [8.0, 8.0, 24.0]));
        let t = eng.create_entity().expect("a slot");
        {
            let v = eng.ent_mut(t).unwrap();
            v.model = "*1".to_string();
            v.origin = [500.0, 500.0, 500.0];
            v.target = "c1".to_string();
        }
        let k = keyed(
            &mut eng,
            t,
            &[("speed", "100"), ("movesnd", "1"), ("stopsnd", "1")],
        );
        assert!(func_train_spawn(&mut state, &mut eng, t, &k));
        assert_eq!(eng.ent(t).unwrap().dmg, 2.0);
        assert_eq!(eng.ent(t).unwrap().solid, SOLID_BSP);

        activate_all(&Default::default(), &mut state, &mut eng);
        let v = eng.ent(t).unwrap();
        assert_eq!(v.origin, [0.0, 0.0, -8.0]);
        assert_eq!(v.target, "c2");
        assert_eq!(v.nextthink, v.ltime + 0.1);

        think_at_nextthink(&mut state, &mut eng, t);
        let v = eng.ent(t).unwrap();
        assert_eq!(v.velocity, [100.0, 0.0, 0.0]);
        assert_eq!(v.target, "c3");
        assert_eq!(v.message, "c2", "the last target");
        assert_eq!(
            eng.sounds,
            vec![
                sound(t, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(t, CHAN_STATIC, "plats/bigmove1.wav", 0.85, ATTN_NORM, 0),
            ]
        );
        eng.sounds.clear();

        think_at_nextthink(&mut state, &mut eng, t);
        let v = eng.ent(t).unwrap();
        assert_eq!(v.origin, [100.0, 0.0, -8.0]);
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.nextthink, v.ltime + 2.0);
        assert_ne!(
            eng.ent(fired).unwrap().spawnflags & SF_PATH_DISABLED,
            0,
            "the corner's message fired"
        );
        assert_eq!(
            eng.sounds,
            vec![
                sound(t, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(t, CHAN_VOICE, "plats/bigstop1.wav", 0.85, ATTN_NORM, 0),
            ]
        );

        think_at_nextthink(&mut state, &mut eng, t);
        let v = eng.ent(t).unwrap();
        assert_eq!(v.speed, 50.0, "the speed of the corner it left");
        assert_eq!(v.velocity, [0.0, 50.0, 0.0]);

        // At the end of the chain it stops.
        eng.sounds.clear();
        think_at_nextthink(&mut state, &mut eng, t);
        assert_eq!(eng.ent(t).unwrap().origin, [100.0, 100.0, -8.0]);
        assert_eq!(
            eng.sounds,
            vec![
                sound(t, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(t, CHAN_VOICE, "plats/bigstop1.wav", 0.85, ATTN_NORM, 0),
            ]
        );
    }

    /// A trigger_multiple's GetDelay is its m_flWait; a class with no m_flWait gives 0.
    #[test]
    fn get_delay_reads_a_trigger_multiples_wait() {
        let mut state = GameState::default();
        state.multi_triggers.insert(
            3,
            crate::entity::MultiTrigger {
                wait: 0.2,
                ..Default::default()
            },
        );
        assert_eq!(own_delay(&state, 3), 0.2);
        assert_eq!(own_delay(&state, 4), 0.0);
    }

    /// A stopped train reads the targetname from its freed, not-yet-reused enemy edict.
    #[test]
    fn train_use_reads_a_freed_enemy_entvars() {
        let mut state = GameState::default();
        let mut eng = engine();
        let train = eng.create_entity().expect("train");
        let corner = eng.create_entity().expect("corner");
        eng.ent_mut(train).expect("train").spawnflags = 0;
        eng.ent_mut(corner).expect("corner").targetname = "last_corner".to_string();
        state.func_trains.insert(
            train,
            FuncTrain {
                enemy: Some(corner),
                ..FuncTrain::default()
            },
        );
        eng.remove_entity(corner);

        train_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            train,
        );

        assert_eq!(eng.ent(train).expect("train").target, "last_corner");
    }

    /// The pass target is the pev->message of whatever entity the train reaches, not only a
    /// path_corner's; a fire-once target loses it once fired.
    #[test]
    fn a_fire_once_target_of_any_class_loses_its_message_when_reached() {
        let mut state = GameState::default();
        let mut eng = engine();
        corner(&mut state, &mut eng, "c1", [0.0; 3], "x", &[]);
        let x = eng.create_entity().expect("a slot");
        {
            let v = eng.ent_mut(x).unwrap();
            v.targetname = "x".to_string();
            v.origin = [100.0, 0.0, 0.0];
            v.spawnflags = SF_CORNER_FIREONCE;
        }
        keyed(&mut eng, x, &[("message", "fired")]);
        let fired = eng.create_entity().expect("a slot");
        eng.ent_mut(fired).unwrap().targetname = "fired".to_string();
        assert!(pathtrack::path_track_spawn(
            &mut state,
            &mut eng,
            fired,
            &[]
        ));
        let t = eng.create_entity().expect("a slot");
        eng.ent_mut(t).unwrap().target = "c1".to_string();
        assert!(func_train_spawn(&mut state, &mut eng, t, &[]));
        activate_all(&Default::default(), &mut state, &mut eng);
        think_at_nextthink(&mut state, &mut eng, t);
        think_at_nextthink(&mut state, &mut eng, t);

        assert_eq!(eng.ent(t).unwrap().origin, [100.0, 0.0, 0.0]);
        assert_ne!(
            eng.ent(fired).unwrap().spawnflags & SF_PATH_DISABLED,
            0,
            "the target's message fired"
        );
        assert_eq!(
            eng.ent(x).unwrap().message,
            "",
            "a fire-once target clears it"
        );
    }

    /// A named train waits at its first corner for a use; a use while it moves stops it and points
    /// it back at the corner it left for.
    #[test]
    fn a_named_train_waits_for_a_use_and_a_second_use_stops_it() {
        let mut state = GameState::default();
        let mut eng = engine();
        corner(&mut state, &mut eng, "c1", [0.0; 3], "c2", &[]);
        corner(&mut state, &mut eng, "c2", [100.0, 0.0, 0.0], "", &[]);
        let t = eng.create_entity().expect("a slot");
        {
            let v = eng.ent_mut(t).unwrap();
            v.targetname = "tr".to_string();
            v.target = "c1".to_string();
        }
        assert!(func_train_spawn(&mut state, &mut eng, t, &[]));
        activate_all(&Default::default(), &mut state, &mut eng);
        assert_eq!(
            eng.ent(t).unwrap().spawnflags & SF_TRAIN_WAIT_RETRIGGER,
            SF_TRAIN_WAIT_RETRIGGER
        );

        train_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );
        assert_eq!(eng.ent(t).unwrap().velocity, [100.0, 0.0, 0.0]);
        assert_eq!(eng.ent(t).unwrap().spawnflags & SF_TRAIN_WAIT_RETRIGGER, 0);

        train_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            t,
        );
        let v = eng.ent(t).unwrap();
        assert_eq!((v.velocity, v.nextthink), ([0.0; 3], 0.0));
        assert_eq!(v.target, "c2");
    }

    /// A train that a new round catches between two corners stops with its stop sound, aims at
    /// its first corner again and leaves it a tenth of a second later, as on the first round.
    #[test]
    fn a_moving_train_starts_over_at_its_first_corner_in_a_new_round() {
        let mut state = GameState::default();
        let mut eng = engine();
        corner(&mut state, &mut eng, "c1", [0.0; 3], "c2", &[]);
        corner(&mut state, &mut eng, "c2", [100.0, 0.0, 0.0], "c3", &[]);
        corner(&mut state, &mut eng, "c3", [100.0, 100.0, 0.0], "", &[]);
        let t = eng.create_entity().expect("a slot");
        eng.ent_mut(t).unwrap().target = "c1".to_string();
        let k = keyed(&mut eng, t, &[("movesnd", "1"), ("stopsnd", "1")]);
        assert!(func_train_spawn(&mut state, &mut eng, t, &k));
        activate_all(&Default::default(), &mut state, &mut eng);
        think_at_nextthink(&mut state, &mut eng, t);
        let v = eng.ent(t).unwrap();
        assert_eq!(
            (v.velocity, v.target.as_str()),
            ([100.0, 0.0, 0.0], "c3"),
            "on its way to c2"
        );
        eng.ent_mut(t).unwrap().ltime = 0.6;
        eng.sounds.clear();

        train_restart(&Default::default(), &mut state, &mut eng, t);

        let v = eng.ent(t).unwrap();
        assert_eq!((v.velocity, v.origin), ([0.0; 3], [0.0; 3]));
        assert_eq!((v.target.as_str(), v.nextthink), ("c2", 0.6 + 0.1));
        assert_eq!(
            eng.sounds,
            [
                sound(t, CHAN_STATIC, "plats/bigmove1.wav", 0.0, 0.0, SND_STOP),
                sound(t, CHAN_VOICE, "plats/bigstop1.wav", 0.85, ATTN_NORM, 0),
            ]
        );
        think_at_nextthink(&mut state, &mut eng, t);
        let v = eng.ent(t).unwrap();
        assert_eq!((v.velocity, v.target.as_str()), ([100.0, 0.0, 0.0], "c3"));
    }
}
