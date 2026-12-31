//! CleanUpMap, the reset of the map at a round restart with the helpers it runs on every entity of
//! a class.

use gs_hooks::surface::{EngineApi, EntField, EventArgs};

use crate::actors::Actors;
use crate::consts::{FEV_GLOBAL, FEV_RELIABLE, FL_CLIENT};
use crate::entity::GameState;
use crate::fire::{fire_targets, util_remove};
use crate::kind::{Kind, UseType};
use crate::object_caps::{caps_of, FCAP_MUST_RELEASE, FCAP_MUST_RESET};
use crate::{
    airbox, ambient, armoury, beam, breakable, brush, buttons, chargers, doors, functrain, laser,
    light, movers, pushable, spark, sprite, tracktrain, trigger, trigger_misc, vehicle,
};

/// The classes that are restarted after UTIL_ResetEntities, in CleanUpMap's order.
const RESTART_ORDER: [&str; 27] = [
    "cycler_sprite",
    "light",
    "func_breakable",
    "func_door",
    "func_button",
    "func_rot_button",
    "env_render",
    "env_spark",
    "trigger_push",
    "func_water",
    "func_door_rotating",
    "func_tracktrain",
    "func_vehicle",
    "func_train",
    "armoury_entity",
    "ambient_generic",
    "env_sprite",
    "trigger_once",
    "func_wall_toggle",
    "func_healthcharger",
    "func_recharge",
    "trigger_hurt",
    "multisource",
    "env_beam",
    "env_laser",
    "trigger_auto",
    "trigger_multiple",
];

/// Every map entity goes back to how the map has it, then what the last round left is removed:
/// grenades and the planted C4, defuse kits, gibs, delayed uses, and the guns. Last, the decal
/// reset event goes out to every client. `decal_reset` is the index of `events/decal_reset.sc`.
pub(crate) fn clean_up_map(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    decal_reset: u16,
) {
    let hooks = actors.hooks;
    hooks.clean_up_map.dispatch(&mut (), eng, |_, eng| {
        clean_up_map_port(state, actors, eng, decal_reset)
    });
}

fn clean_up_map_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    decal_reset: u16,
) {
    restart_other(state, actors, eng, "multi_manager");
    reset_entities(state, actors, eng);
    for class in RESTART_ORDER {
        restart_other(state, actors, eng, class);
    }
    remove_other(state, eng, "grenade");
    crate::thighpack::remove_dropped(state, eng);
    remove_other(state, eng, "gib");
    remove_other(state, eng, "DelayedUse");
    crate::weaponbox::remove_guns(state, eng, actors.hooks);
    eng.playback_event(
        FEV_GLOBAL | FEV_RELIABLE,
        None,
        decal_reset,
        0.0,
        EventArgs::default(),
    );
}

/// Each entity of `class` is restarted, and then the map's `game_entity_restart` is used with
/// it as the activator. The search goes on from the entity just handled, so what that use
/// removed is not restarted and what it made further on is.
pub(crate) fn restart_other(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    class: &str,
) {
    let mut last = None;
    while let Some(ent) = eng.find_entity_by_string(last, EntField::ClassName, class) {
        last = Some(ent);
        restart(state, actors, eng, ent, class);
        fire_entity_restart(state, actors, eng, ent);
    }
}

/// `FireTargets("game_entity_restart", pEntity, nullptr, USE_TOGGLE, 0.0)`: `ent`, a map
/// entity or a player, has been put back for the new round.
pub(super) fn fire_entity_restart(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    fire_targets(
        state,
        actors,
        eng,
        "game_entity_restart",
        Some(ent),
        None,
        UseType::Toggle,
    );
}

/// In edict order, an entity with FCAP_MUST_RELEASE is removed and one with FCAP_MUST_RESET is
/// restarted. Players are left out.
pub(crate) fn reset_entities(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
) {
    for ent in state.kept() {
        let Some(own) = eng.ent(ent).map(|v| v.flags & FL_CLIENT != 0) else {
            continue;
        };
        if crate::questions::is_player(actors.hooks, eng, ent, own) {
            continue;
        }
        let caps = caps_of(actors.hooks, state, eng, ent);
        if caps & FCAP_MUST_RELEASE != 0 {
            util_remove(state, eng, ent);
        } else if caps & FCAP_MUST_RESET != 0 {
            let class = match state.kind(ent) {
                Some(Kind::FuncPushable) => "func_pushable",
                Some(Kind::FuncRotating) => "func_rotating",
                Some(Kind::Armoury) => "item_airbox",
                kind => unreachable!("{kind:?} has FCAP_MUST_RESET and no restart"),
            };
            restart(state, actors, eng, ent, class);
        }
    }
}

/// Every entity of `class` is removed. The count limit is the code that was replaced.
pub(crate) fn remove_other(state: &mut GameState, eng: &mut dyn EngineApi, class: &str) {
    let mut last = None;
    while let Some(ent) = eng.find_entity_by_string(last, EntField::ClassName, class) {
        last = Some(ent);
        util_remove(state, eng, ent);
    }
}

/// The Restart of one entity of `class`: the classes of CleanUpMap and the three that
/// UTIL_ResetEntities restarts.
fn restart(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    class: &str,
) {
    let hooks = actors.hooks;
    hooks
        .entity_restart
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            restart_port(actors.hooks, state, actors, eng, ent, class)
        });
}

fn restart_port(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    class: &str,
) {
    match class {
        "multi_manager" => trigger::multi_manager_restart(state, eng, ent),
        "func_rotating" => movers::rotating_restart(state, eng, ent),
        "func_pushable" => pushable::pushable_restart(state, eng, ent),
        "cycler_sprite" => sprite::cycler_sprite_restart(state, eng, ent),
        "light" => light::light_restart(state, eng, ent),
        "func_breakable" => breakable::breakable_restart(state, eng, ent),
        "func_door" | "func_water" => doors::door_restart(state, actors, eng, ent),
        "func_button" => buttons::button_restart(state, actors, eng, ent),
        "func_rot_button" => buttons::rot_button_restart(state, eng, ent),
        "env_render" => trigger::env_render_restart(state, eng, ent),
        "env_spark" => spark::env_spark_restart(state, eng, ent),
        "trigger_push" => trigger_misc::trigger_push_restart(eng, ent),
        "func_door_rotating" => doors::rot_door_restart(state, actors, eng, ent),
        "func_tracktrain" => tracktrain::tracktrain_restart(state, eng, ent),
        "func_vehicle" => vehicle::vehicle_restart(state, eng, ent),
        "func_train" => functrain::train_restart(hooks, state, eng, ent),
        "armoury_entity" => armoury::armoury_restart(state, eng, actors.rules, ent),
        "item_airbox" => airbox::airbox_restart(state, eng, actors.rules, ent),
        "ambient_generic" => ambient::ambient_restart(state, eng, ent),
        "env_sprite" => sprite::env_sprite_restart(state, eng, ent),
        "trigger_once" => trigger::trigger_once_restart(state, eng, ent),
        "func_wall_toggle" => brush::func_wall_toggle_restart(eng, ent),
        "func_healthcharger" | "func_recharge" => chargers::charger_restart(state, eng, ent),
        "trigger_hurt" => trigger::trigger_hurt_restart(state, eng, ent),
        "multisource" => trigger::multisource_restart(state, eng, ent),
        "env_beam" => beam::env_beam_restart(state, eng, ent),
        "env_laser" => laser::env_laser_restart(state, eng, ent),
        "trigger_auto" => trigger::auto_restart(eng, ent),
        "trigger_multiple" => trigger::trigger_multiple_restart(state, eng, ent),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
