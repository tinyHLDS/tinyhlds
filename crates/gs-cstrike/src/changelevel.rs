//! CChangeLevel: the trigger that moves a single-player game to the next map.

use gs_hooks::surface::{AlertType, EngineApi, EntField};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::breakable::intersects;
use crate::consts::MOVETYPE_FOLLOW;
use crate::entity::{DelayFields, GameState, RulesMode};
use crate::factory::Keys;
use crate::kind::{Kind, UseType};
use crate::trigger_misc::MAX_MAPNAME_LENGTH;

/// SF_CHANGELEVEL_USEONLY.
pub(crate) const SF_CHANGELEVEL_USEONLY: i32 = 0x0002;

/// CChangeLevel's own fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ChangeLevel {
    pub(crate) map: String,
    pub(crate) landmark: String,
    /// m_changeTarget: none without the key.
    pub(crate) change_target: Option<String>,
    pub(crate) change_delay: f32,
    pub(crate) percent_of_players: f32,
}

/// A name of 32 bytes or more is told on the console and cut.
pub(crate) fn keys_of(eng: &mut dyn EngineApi, keys: &Keys) -> ChangeLevel {
    let mut out = ChangeLevel::default();
    for (k, v) in keys {
        let (slot, what) = match k.as_str() {
            "map" => (&mut out.map, "Map"),
            "landmark" => (&mut out.landmark, "Landmark"),
            "changetarget" => {
                out.change_target = Some(v.clone());
                continue;
            }
            "changedelay" => {
                out.change_delay = crate::entvars::atof(v);
                continue;
            }
            "percent_of_players" => {
                out.percent_of_players = crate::entvars::atof(v).clamp(0.0, 1.0);
                continue;
            }
            _ => continue,
        };
        if v.raw().len() >= MAX_MAPNAME_LENGTH {
            let text = format!("{what} name '{v}' too long (32 chars)\n");
            eng.alert_message(AlertType::Error, &text.raw());
        }
        *slot = gs_proto::text::cut(v, MAX_MAPNAME_LENGTH - 1).into_owned();
    }
    out
}

/// Only players, and only with enough of them inside when `percent_of_players` asks for it. The
/// original divides two integers, so that is all of them or none.
pub(crate) fn changelevel_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(percent) = state
        .changelevels
        .get(&ent)
        .filter(|_| {
            eng.ent(ent)
                .is_some_and(|v| v.spawnflags & SF_CHANGELEVEL_USEONLY == 0)
        })
        .map(|c| c.percent_of_players)
    else {
        return;
    };
    if !crate::questions::asked_player(actors.hooks, eng, other) {
        return;
    }
    if percent > 0.0 {
        let (inside, outside) = crate::maprules::count_players_in_brush_volume(
            state,
            actors,
            eng,
            true,
            ent,
            |_, _, _, _, _| {},
        );
        // With nobody alive the original divides by zero.
        let all = inside + outside;
        if all == 0 || percent > (inside / all) as f32 {
            return;
        }
    }
    change_level_now(state, actors, eng, ent, Some(other));
}

/// Spawn sets it on a trigger with a targetname.
pub(crate) fn changelevel_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if eng.ent(ent).is_some_and(|v| !v.targetname.is_empty()) {
        change_level_now(state, actors, eng, ent, activator);
    }
}

/// The engine puts `changelevel2` on the command buffer.
fn change_level_now(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    if state.rules_mode == RulesMode::Multiplayer {
        return;
    }
    let now = eng.time();
    let Some(change) = state.changelevels.get(&ent).cloned() else {
        return;
    };
    match eng.ent_mut(ent) {
        Some(v) if v.dmgtime != now => v.dmgtime = now,
        _ => return,
    }
    if !in_transition_volume(eng, 1, &change.landmark) {
        let text = format!(
            "Player isn't in the transition volume {}, aborting\n",
            change.landmark
        );
        eng.alert_message(AlertType::AiConsole, &text.raw());
        return;
    }
    if let Some(target) = &change.change_target {
        fire_and_die(state, eng, target, change.change_delay);
    }
    crate::fire::use_targets(state, actors, eng, ent, activator, UseType::Toggle);
    let spot = match find_landmark(eng, &change.landmark) {
        Some(_) => change.landmark.as_str(),
        None => "",
    };
    let text = format!("CHANGE LEVEL: {} {spot}\n", change.map);
    eng.alert_message(AlertType::Console, &text.raw());
    eng.change_level(&change.map, Some(spot));
}

/// The fireanddie of the changetarget, at the first player. Its Spawn sets no think; it fires once
/// it is restored on the next map.
fn fire_and_die(state: &mut GameState, eng: &mut dyn EngineApi, target: &str, delay: f32) {
    let Some(made) = eng.create_entity() else {
        return;
    };
    let origin = eng.ent(1).map_or([0.0; 3], |v| v.origin);
    if let Some(v) = eng.ent_mut(made) {
        v.classname = "fireanddie".into();
        v.target = target.to_string();
        v.origin = origin;
    }
    state.set_kind(made, Kind::FireAndDie);
    let fields = DelayFields {
        delay,
        killtarget: None,
    };
    state.delays.insert(made, fields);
}

/// The info_landmark of that targetname; without one, the original error line.
pub(crate) fn find_landmark(eng: &mut dyn EngineApi, name: &str) -> Option<u16> {
    let mut from = None;
    while let Some(e) = eng
        .find_entity_by_string(from, EntField::TargetName, name)
        .filter(|&e| e != 0 && !name.is_empty())
    {
        if eng.ent(e).is_some_and(|v| v.classname == "info_landmark") {
            return Some(e);
        }
        from = Some(e);
    }
    let text = format!("Can't find landmark {name}\n");
    eng.alert_message(AlertType::Error, &text.raw());
    None
}

/// An entity is in unless there are trigger_transitions of `volume`'s name and it touches
/// none. A follower goes by the entity it follows.
/// FCAP_FORCE_TRANSITION is for the caller to ask: of the two, only ChangeList meets a
/// CFireAndDie, which alone has it.
pub(crate) fn in_transition_volume(eng: &mut dyn EngineApi, ent: u16, volume: &str) -> bool {
    let ent = eng
        .ent(ent)
        .filter(|v| v.movetype == MOVETYPE_FOLLOW)
        .and_then(|v| v.aiment)
        .unwrap_or(ent);
    let Some(bounds) = eng.ent(ent).map(|v| (v.absmin, v.absmax)) else {
        return true;
    };
    let mut inside = true;
    let mut from = None;
    while let Some(e) = eng
        .find_entity_by_string(from, EntField::TargetName, volume)
        .filter(|&e| e != 0 && !volume.is_empty())
    {
        if let Some(v) = eng.ent(e).filter(|v| v.classname == "trigger_transition") {
            if intersects(v, bounds.0, bounds.1) {
                return true;
            }
            inside = false;
        }
        from = Some(e);
    }
    inside
}
