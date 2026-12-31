//! `trigger_setorigin`: a reference game add-on that places its targets once, or follows a named
//! entity from `EndFrame`.

use gs_bsp::mathlib::angle_vectors;
use gs_hooks::surface::{EngineApi, EntField};

use crate::consts::FL_ONGROUND;
use crate::entity::{EntRef, GameState};
use crate::entvars::{atoi, string_to_vector};
use crate::factory::Keys;
use crate::fire;
use crate::kind::{Kind, UseType};
use crate::trigger::last_value;

/// SF_SETORIGIN_CONST_UPDATE.
const SF_CONST_UPDATE: i32 = 1 << 0;
/// SF_SETORIGIN_REMOVEFIRE.
const SF_REMOVE_FIRE: i32 = 1 << 2;
/// SF_SETORIGIN_LOCK_OFFSETS.
const SF_LOCK_OFFSETS: i32 = 1 << 3;
/// SF_SETORIGIN_COPY_ANGLE_X through Z.
const SF_COPY_ANGLE: [i32; 3] = [1 << 4, 1 << 5, 1 << 6];
/// SF_SETORIGIN_COPY_AXIS_X through Z.
const SF_COPY_AXIS: [i32; 3] = [1 << 7, 1 << 8, 1 << 9];
/// SF_SETORIGIN_SKIP_INITIAL.
const SF_SKIP_INITIAL: i32 = 1 << 10;
/// MAX_SETORIGIN_ENTITIES.
const MAX_SETORIGIN_ENTITIES: usize = 64;

/// The `CTriggerSetOrigin` fields that survive from its KeyValue calls to its next use.
#[derive(Debug)]
pub(crate) struct TriggerSetOrigin {
    copy_pointer: Option<EntRef>,
    entities: [Option<EntRef>; MAX_SETORIGIN_ENTITIES],
    relative: [[f32; 3]; MAX_SETORIGIN_ENTITIES],
    offset: [f32; 3],
    angle_offset: [f32; 3],
    angle_invert: [bool; 3],
    entity_num: usize,
    copy_pointer_name: String,
    update_entities: bool,
    setup_entities: bool,
}

impl Default for TriggerSetOrigin {
    fn default() -> Self {
        Self {
            copy_pointer: None,
            entities: [None; MAX_SETORIGIN_ENTITIES],
            relative: [[0.0; 3]; MAX_SETORIGIN_ENTITIES],
            offset: [0.0; 3],
            angle_offset: [0.0; 3],
            angle_invert: [false; 3],
            entity_num: 0,
            copy_pointer_name: String::new(),
            update_entities: false,
            setup_entities: false,
        }
    }
}

fn flags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

fn force_copy(flags: i32) -> bool {
    SF_COPY_ANGLE
        .iter()
        .chain(SF_COPY_AXIS.iter())
        .all(|&flag| flags & flag == 0)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

/// CTriggerSetOrigin::KeyValue's `m_fRotate` branch. It writes spawnflags as the map is read, so a
/// later `spawnflags` entvar key can overwrite its bit as it does in the original.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, _value: &str) -> bool {
    if key != "m_fRotate" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.spawnflags |= SF_LOCK_OFFSETS;
    }
    true
}

pub(crate) fn trigger_setorigin_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut row = TriggerSetOrigin {
        copy_pointer_name: last_value(keys, "copypointer")
            .map(str::to_string)
            .unwrap_or_default(),
        offset: last_value(keys, "offset")
            .map(string_to_vector)
            .unwrap_or_default(),
        angle_offset: last_value(keys, "angleoffset")
            .map(string_to_vector)
            .unwrap_or_default(),
        angle_invert: ["invert_x", "invert_y", "invert_z"]
            .map(|name| last_value(keys, name).is_some_and(|value| atoi(value) != 0)),
        ..TriggerSetOrigin::default()
    };
    // KeyValue has already applied m_fRotate in map order.  Nothing in Spawn changes it.
    row.update_entities = false;
    row.setup_entities = false;
    let Some(handle) = EntRef::new(eng, ent) else {
        return false;
    };
    state.set_kind(ent, Kind::TriggerSetOrigin);
    state.set_origins.insert(ent, row);
    state.set_origin_manager.push(handle);
    true
}

pub(crate) fn use_entity(state: &mut GameState, eng: &dyn EngineApi, ent: u16, use_type: UseType) {
    let constant = flags(eng, ent) & SF_CONST_UPDATE != 0;
    let Some(row) = state.set_origins.get_mut(&ent) else {
        return;
    };
    if !constant {
        row.setup_entities = true;
        return;
    }
    match use_type {
        UseType::Off => row.update_entities = false,
        UseType::On => row.update_entities = true,
        UseType::Toggle => row.update_entities = !row.update_entities,
        UseType::Set(_) => {}
    }
    if row.update_entities {
        row.setup_entities = true;
    }
}

fn update_tick(row: &mut TriggerSetOrigin, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let setup = row.setup_entities;
    if setup {
        setup_entities(row, eng, ent);
    }
    if row.update_entities {
        update_known_entities(row, eng, ent);
    }
    setup && flags(eng, ent) & SF_REMOVE_FIRE != 0
}

fn setup_entities(row: &mut TriggerSetOrigin, eng: &mut dyn EngineApi, ent: u16) {
    let previous = row.copy_pointer;
    row.setup_entities = false;
    row.entity_num = 0;
    let start = row.copy_pointer.and_then(|handle| handle.get(eng));
    row.copy_pointer = eng
        .find_entity_by_string(start, EntField::TargetName, &row.copy_pointer_name)
        .and_then(|found| EntRef::new(eng, found));
    if row.copy_pointer.is_none() && previous.is_some_and(|handle| handle.get(eng).is_some()) {
        row.copy_pointer = previous;
    }

    let target_name = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    let mut found = None;
    while let Some(target) = eng.find_entity_by_string(found, EntField::TargetName, &target_name) {
        found = Some(target);
        let flags = flags(eng, ent);
        // The original dereferences m_hCopyPointer again for every target. A target can be that
        // pointer, or earlier targets can share its name and move it before this iteration.
        let source = row.copy_pointer.and_then(|handle| handle.get(eng));
        if let Some(source) = source {
            let Some((source_origin, source_angles)) =
                eng.ent(source).map(|v| (v.origin, v.angles))
            else {
                continue;
            };
            let force = force_copy(flags);
            if flags & SF_SKIP_INITIAL == 0 {
                let Some((mut origin, mut angles)) = eng.ent(target).map(|v| (v.origin, v.angles))
                else {
                    continue;
                };
                for i in 0..3 {
                    if force || flags & SF_COPY_AXIS[i] != 0 {
                        origin[i] = source_origin[i];
                    }
                    if flags & SF_COPY_ANGLE[i] != 0 {
                        angles[i] = source_angles[i];
                    }
                    if row.angle_invert[i] {
                        angles[i] = crate::tracktrain::angle_mod(-angles[i]) as f32;
                    }
                }
                origin = add(origin, row.offset);
                angles = add(angles, row.angle_offset);
                if let Some(v) = eng.ent_mut(target) {
                    v.origin = origin;
                    v.angles = angles;
                }
                eng.set_origin(target, origin);
            }
            // The original condition is `m_entityNum > 64`, so it has already placed this 65th
            // target. Its following array writes overflow; retain no row for it and stop safely.
            if row.entity_num == MAX_SETORIGIN_ENTITIES {
                break;
            }
            let Some(target_origin) = eng.ent(target).map(|v| v.origin) else {
                continue;
            };
            // Initial placement above may have moved the copy pointer itself. The original reads
            // its origin and angles again here, after the target move.
            let Some((source_origin, source_angles)) =
                eng.ent(source).map(|v| (v.origin, v.angles))
            else {
                continue;
            };
            row.entities[row.entity_num] = EntRef::new(eng, target);
            let axes = angle_vectors(source_angles);
            let offset = sub(target_origin, source_origin);
            // x87 keeps `forward + right + up` in registers and rounds only when this Vector
            // component is stored.
            row.relative[row.entity_num] = [0, 1, 2].map(|i| {
                (f64::from(offset[i])
                    * (f64::from(axes[0][i]) + f64::from(axes[1][i]) + f64::from(axes[2][i])))
                    as f32
            });
            row.entity_num += 1;
        } else {
            let Some((origin, angles)) = eng.ent(target).map(|v| (v.origin, v.angles)) else {
                continue;
            };
            let origin = add(origin, row.offset);
            let angles = add(angles, row.angle_offset);
            if let Some(v) = eng.ent_mut(target) {
                v.origin = origin;
                v.angles = angles;
            }
            // This surprising receiver is `pev` (the trigger), not pEntity->pev, in the original.
            eng.set_origin(ent, origin);
        }
    }
}

fn update_known_entities(row: &mut TriggerSetOrigin, eng: &mut dyn EngineApi, ent: u16) {
    let mut updated = false;
    for i in 0..MAX_SETORIGIN_ENTITIES {
        let Some(target) = row.entities[i].and_then(|handle| handle.get(eng)) else {
            row.entities[i] = None;
            continue;
        };
        // The original dereferences m_hCopyPointer for each row: an earlier target can itself be
        // the pointer and change the origin the next target reads.
        let Some(source) = row.copy_pointer.and_then(|handle| handle.get(eng)) else {
            row.update_entities = false;
            break;
        };
        let Some((source_origin, source_angles)) = eng.ent(source).map(|v| (v.origin, v.angles))
        else {
            row.update_entities = false;
            break;
        };
        let flags = flags(eng, ent);
        let force = force_copy(flags);
        let Some((mut origin, mut angles)) = eng.ent(target).map(|v| (v.origin, v.angles)) else {
            row.entities[i] = None;
            continue;
        };
        if flags & SF_LOCK_OFFSETS != 0 {
            let axes = angle_vectors(source_angles);
            // Each vecAxis Vector has stored its product, before vecCopy's four-term x87 sum.
            let scaled = [0, 1, 2].map(|axis| {
                if force || flags & SF_COPY_AXIS[axis] != 0 {
                    axes[axis].map(|component| row.relative[i][axis] * component)
                } else {
                    [0.0; 3]
                }
            });
            // x87 keeps `origin + x + y + z` in registers and rounds once at vecCopy's store.
            let copy = [0, 1, 2].map(|component| {
                (f64::from(source_origin[component])
                    + f64::from(scaled[0][component])
                    + f64::from(scaled[1][component])
                    + f64::from(scaled[2][component])) as f32
            });
            for axis in 0..3 {
                if force || flags & SF_COPY_AXIS[axis] != 0 {
                    origin[axis] = copy[axis];
                }
            }
        } else {
            for axis in 0..3 {
                if force || flags & SF_COPY_AXIS[axis] != 0 {
                    origin[axis] = source_origin[axis];
                }
            }
            origin = add(origin, row.offset);
        }
        for axis in 0..3 {
            if flags & SF_COPY_ANGLE[axis] != 0 {
                angles[axis] = crate::tracktrain::angle_mod(source_angles[axis]) as f32;
            }
            if row.angle_invert[axis] {
                angles[axis] = crate::tracktrain::angle_mod(-angles[axis]) as f32;
            }
        }
        angles = add(angles, row.angle_offset);
        if let Some(v) = eng.ent_mut(target) {
            v.origin = origin;
            v.angles = angles;
            v.groundentity = None;
            v.flags &= !FL_ONGROUND;
        }
        updated = true;
        eng.set_origin(target, origin);
    }
    if !updated {
        row.update_entities = false;
    }
}

/// The manager has no work and performs no allocation when a map has no trigger_setorigin.
pub(crate) fn end_frame(state: &mut GameState, eng: &mut dyn EngineApi) {
    let mut i = 0;
    while i < state.set_origin_manager.len() {
        let Some(ent) = state.set_origin_manager[i].get(eng) else {
            // CTriggerSetOriginManager::Update removes an invalid row and shifts later entries.
            state.set_origin_manager.remove(i);
            continue;
        };
        let remove = state
            .set_origins
            .get_mut(&ent)
            .is_some_and(|row| update_tick(row, eng, ent));
        if remove {
            fire::util_remove(state, eng, ent);
        }
        i += 1;
    }
}
