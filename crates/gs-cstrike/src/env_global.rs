//! env_global: a point entity that changes an entry of `gGlobalState` when another entity uses it.

use gs_hooks::surface::EngineApi;

use crate::entity::{GameState, GlobalState};
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::trigger::last_value;

/// SF_GLOBAL_SET: make the initial state on Spawn when absent.
const SF_GLOBAL_SET: i32 = 1 << 0;

/// The fields CEnvGlobal keeps after its KeyValue calls.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EnvGlobal {
    globalstate: String,
    trigger_mode: i32,
}

pub(crate) fn env_global_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let Some(globalstate) = last_value(keys, "globalstate") else {
        return false;
    };
    let trigger_mode = last_value(keys, "triggermode").map_or(0, atoi);
    let initial_state = last_value(keys, "initialstate").map_or(0, atoi);
    if eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_GLOBAL_SET != 0)
        && !game.global_state.entity_in_table(globalstate)
    {
        game.global_state.entity_add(
            globalstate,
            eng.map_name(),
            GlobalState::from_i32(initial_state),
        );
    }
    game.set_kind(ent, Kind::EnvGlobal);
    game.env_globals.insert(
        ent,
        EnvGlobal {
            globalstate: globalstate.to_string(),
            trigger_mode,
        },
    );
    true
}

pub(crate) fn env_global_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.env_globals.get(&ent) else {
        return;
    };
    let globalstate = row.globalstate.clone();
    let old_state = state.global_state.entity_get_state(&globalstate);
    let new_state = match row.trigger_mode {
        0 => GlobalState::Off,
        1 => GlobalState::On,
        2 => GlobalState::Dead,
        _ => match old_state {
            GlobalState::On => GlobalState::Off,
            GlobalState::Off => GlobalState::On,
            state => state,
        },
    };
    if state.global_state.entity_in_table(&globalstate) {
        state.global_state.entity_set_state(&globalstate, new_state);
    } else {
        state
            .global_state
            .entity_add(&globalstate, eng.map_name(), new_state);
    }
}
