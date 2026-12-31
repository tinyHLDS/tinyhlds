//! The classes that fire other entities: trigger_auto and trigger_relay, multi_manager,
//! multisource, and env_render, which copies render fields to its targets.

use crate::questions;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi, EntField, EntVars, MsgDest};

use crate::actors::Actors;
use crate::combat::multidamage;
use crate::consts::{
    ATTN_NORM, CHAN_VOICE, DAMAGE_NO, FL_CLIENT, FL_MONSTER, FL_SPECTATOR, MOVETYPE_NONE,
    PITCH_NORM, SOLID_NOT, SOLID_TRIGGER, VOL_NORM,
};
use crate::entity::{
    AutoTrigger, DelayFields, EntRef, GameState, GlobalState, HurtTrigger, MultiManager,
    MultiSource, MultiThink, MultiTrigger,
};
use crate::entvars::{atof, atoi, is_entvars_key};
use crate::factory::Keys;
use crate::fire::{fire_targets, pop_name, use_targets, util_remove};
use crate::kind::{Kind, UseType};
use crate::player::time_damage::{entity_take_health, take_health};
use crate::toggle;

/// SF_AUTO_NORESET: it fires once and no round restart brings it back.
const SF_AUTO_NORESET: i32 = 1 << 1;
/// SF_RELAY_FIREONCE (BIT(0)).
const SF_RELAY_FIREONCE: i32 = 1 << 0;
/// SF_MULTIMAN_THREAD (BIT(0)).
const SF_MULTIMAN_THREAD: i32 = 1 << 0;
/// SF_MULTIMAN_CLONE (BIT(31)).
const SF_MULTIMAN_CLONE: i32 = i32::MIN;
/// MAX_MM_TARGETS.
const MAX_MM_TARGETS: usize = 16;
/// MAX_MS_TARGETS.
const MAX_MS_TARGETS: usize = 32;
/// SF_MULTI_INIT (BIT(0)).
const SF_MULTI_INIT: i32 = 1 << 0;
/// SF_TRIGGER_ALLOWMONSTERS, SF_TRIGGER_NOCLIENTS and SF_TRIGGER_PUSHABLES.
const SF_TRIGGER_ALLOWMONSTERS: i32 = 1 << 0;
const SF_TRIGGER_NOCLIENTS: i32 = 1 << 1;
const SF_TRIGGER_PUSHABLES: i32 = 1 << 2;
/// SF_TRIGGER_NORESET: no round restart brings a used trigger_once back.
const SF_TRIGGER_NORESET: i32 = 1 << 6;
/// The m_flWait of a trigger_once, which says that a restart resets it.
const ONCE_WAIT: f32 = -2.0;
/// SF_TRIGGER_COUNTER_NOMESSAGE.
const SF_TRIGGER_COUNTER_NOMESSAGE: i32 = 1 << 0;
/// SF_TRIGGER_HURT_*.
const SF_TRIGGER_HURT_TARGETONCE: i32 = 1 << 0;
const SF_TRIGGER_HURT_START_OFF: i32 = 1 << 1;
const SF_TRIGGER_HURT_NO_CLIENTS: i32 = 1 << 3;
const SF_TRIGGER_HURT_CLIENTONLYFIRE: i32 = 1 << 4;
const SF_TRIGGER_HURT_CLIENTONLYTOUCH: i32 = 1 << 5;
/// DMG_RADIATION.
const DMG_RADIATION: i32 = 1 << 18;
/// SF_RENDER_MASK* (BIT(0) to BIT(3)).
const SF_RENDER_MASKFX: i32 = 1 << 0;
const SF_RENDER_MASKAMT: i32 = 1 << 1;
const SF_RENDER_MASKMODE: i32 = 1 << 2;
const SF_RENDER_MASKCOLOR: i32 = 1 << 3;

/// The last value of `name` in `keys`. A later key overwrites an earlier one in
/// KeyValue, so the last one is the one the class keeps.
pub(crate) fn last_value<'a>(keys: &'a Keys, name: &str) -> Option<&'a str> {
    keys.iter()
        .rev()
        .find(|(k, _)| k.as_str() == name)
        .map(|(_, v)| v.as_str())
}

/// `damage` writes `pev->dmg`, so it must happen in map order with the entvars `dmg` key.
/// `count` and `damagetype` have fields of their own: the Spawn of trigger_counter and
/// trigger_hurt, the only readers, takes them from the key list.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key != "damage" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.dmg = atof(value);
    }
    true
}

/// `triggerstate`: 0 is USE_OFF, 2 is USE_TOGGLE, anything else USE_ON. Without the key the class's
/// field stays 0, USE_OFF.
fn trigger_state(value: &str) -> UseType {
    match atoi(value) {
        0 => UseType::Off,
        2 => UseType::Toggle,
        _ => UseType::On,
    }
}

/// The `delay` and `killtarget` keys.
pub(crate) fn delay_fields(keys: &Keys) -> DelayFields {
    DelayFields {
        delay: last_value(keys, "delay").map_or(0.0, atof),
        killtarget: last_value(keys, "killtarget").map(str::to_string),
    }
}

/// Keeps the `delay` and `killtarget` keys of `ent` for its SUB_UseTargets, when it has one.
pub(crate) fn read_delay(game: &mut GameState, ent: u16, keys: &Keys) {
    let fields = delay_fields(keys);
    if fields != DelayFields::default() {
        game.delays.insert(ent, fields);
    }
}

/// Whether edict `ent` has the spawnflags bit `flag`.
fn has_flag(eng: &dyn EngineApi, ent: u16, flag: i32) -> bool {
    eng.ent(ent).is_some_and(|v| v.spawnflags & flag != 0)
}

/// The keys, with CBaseDelay's, then the first think 0.1 s on.
pub(crate) fn trigger_auto_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::AutoTrigger);
    game.auto_triggers.insert(
        ent,
        AutoTrigger {
            globalstate: last_value(keys, "globalstate").map(str::to_string),
            trigger_type: last_value(keys, "triggerstate").map_or(UseType::Off, trigger_state),
        },
    );
    game.delays.insert(ent, delay_fields(keys));
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
    true
}

/// It fires again 0.1 s into the round, unless SF_AUTO_NORESET is set.
pub(crate) fn auto_restart(eng: &mut dyn EngineApi, ent: u16) {
    let next = eng.time() + 0.1;
    if let Some(v) = eng.ent_mut(ent) {
        if v.spawnflags & SF_AUTO_NORESET == 0 {
            v.nextthink = next;
        }
    }
}

pub(crate) fn auto_think(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = game.auto_triggers.get(&ent) else {
        return;
    };
    if row
        .globalstate
        .as_deref()
        .is_some_and(|name| game.global_state.entity_get_state(name) != GlobalState::On)
    {
        return;
    }
    let trigger_type = row.trigger_type;
    use_targets(game, actors, eng, ent, Some(ent), trigger_type);
    if has_flag(eng, ent, SF_AUTO_NORESET) {
        util_remove(game, eng, ent);
    }
}

/// Its keys and CBaseDelay's; Spawn itself is empty.
pub(crate) fn trigger_relay_spawn(
    game: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerRelay);
    let trigger_type = last_value(keys, "triggerstate").map_or(UseType::Off, trigger_state);
    game.relays.insert(ent, trigger_type);
    game.delays.insert(ent, delay_fields(keys));
    true
}

/// The relay is its own activator.
pub(crate) fn trigger_relay_use(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(&trigger_type) = game.relays.get(&ent) else {
        return;
    };
    use_targets(game, actors, eng, ent, Some(ent), trigger_type);
    if has_flag(eng, ent, SF_RELAY_FIREONCE) {
        util_remove(game, eng, ent);
    }
}

/// Every key the entvars table did not take is a target, with its
/// value as the delay, up to MAX_MM_TARGETS. `wait` is handled and kept by nothing
/// here: it only matters to CBaseToggle, which Spawn does not read.
pub(crate) fn multi_manager_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut targets: Vec<(String, f32)> = Vec::new();
    for (k, v) in keys {
        if k == "wait" || is_entvars_key(k) || targets.len() >= MAX_MM_TARGETS {
            continue;
        }
        // UTIL_StripToken: the key up to a '#'.
        let name: String = k
            .split('#')
            .next()
            .unwrap_or("")
            .chars()
            .take(128)
            .collect();
        targets.push((name, atof(v)));
    }
    // The bubble sort of Spawn: a swap only for a strictly smaller delay, so
    // targets with equal delays keep their map order.
    for i in 1..targets.len() {
        let mut j = i;
        while j > 0 && targets[j].1 < targets[j - 1].1 {
            targets.swap(j, j - 1);
            j -= 1;
        }
    }
    game.set_kind(ent, Kind::MultiManager);
    game.multi_managers.insert(ent, MultiManager::new(targets));
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = 0;
    }
    true
}

impl MultiManager {
    /// A manager that is not running, with these targets.
    fn new(targets: Vec<(String, f32)>) -> Self {
        MultiManager {
            targets,
            ..MultiManager::default()
        }
    }

    /// Whether `name` is one of its targets.
    fn has_target(&self, name: &str) -> bool {
        self.targets.iter().any(|(n, _)| n == name)
    }
}

/// Partial port of CMultiManager::Use: the m_pfnUse that is set while the manager is idle
/// (SetUse(ManagerUse)). A busy manager has none, so a Use does nothing.
pub(crate) fn multi_manager_use(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(row) = game.multi_managers.get(&ent) else {
        return;
    };
    if row.busy {
        return;
    }
    manager_use(game, eng, ent, activator);
}

/// A running manager stops and can be used again; a running clone is removed.
pub(crate) fn multi_manager_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = game.multi_managers.get_mut(&ent) {
        row.busy = false;
        row.index = 0;
    }
    if has_flag(eng, ent, SF_MULTIMAN_CLONE) {
        util_remove(game, eng, ent);
    }
}

/// In a threaded manager the run goes to a clone, so a Use while a run is going starts another
/// clone.
fn manager_use(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, activator: Option<u16>) {
    let is_clone = has_flag(eng, ent, SF_MULTIMAN_CLONE);
    if has_flag(eng, ent, SF_MULTIMAN_THREAD) && !is_clone {
        if let Some(clone) = clone_manager(game, eng, ent) {
            manager_run(game, eng, clone, activator);
        }
        return;
    }
    manager_run(game, eng, ent, activator);
}

/// The body of ManagerUse after its clone check: the run starts now and the first think is at once.
fn manager_run(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, activator: Option<u16>) {
    let now = eng.time();
    let activator = activator.and_then(|a| EntRef::new(eng, a));
    let Some(row) = game.multi_managers.get_mut(&ent) else {
        return;
    };
    row.index = 0;
    row.start_time = now;
    row.activator = activator;
    row.busy = true;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now;
    }
}

/// The clone is a new edict with a
/// copy of the entvars and of the targets, and the clone flag set. The copied classname
/// is what the search by class finds at a round restart, as MAKE_STRING_CLASS makes it.
fn clone_manager(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) -> Option<u16> {
    let mut vars = eng.ent(ent)?.clone();
    let clone = eng.create_entity()?;
    vars.spawnflags |= SF_MULTIMAN_CLONE;
    *eng.ent_mut(clone)? = vars;
    game.set_kind(clone, Kind::MultiManager);
    let targets = game.multi_managers.get(&ent)?.targets.clone();
    game.multi_managers
        .insert(clone, MultiManager::new(targets));
    Some(clone)
}

/// Fires every target whose
/// delay has passed, in order, then either waits for the next one or finishes. A
/// clone is removed when it finishes.
pub(crate) fn multi_manager_think(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let now = eng.time();
    loop {
        let Some(row) = game.multi_managers.get_mut(&ent) else {
            return;
        };
        if !row.busy || row.index >= row.targets.len() {
            break;
        }
        let elapsed = now - row.start_time;
        if row.targets[row.index].1 > elapsed {
            break;
        }
        let mut name = pop_name(&mut game.names);
        name.push_str(&row.targets[row.index].0);
        row.index += 1;
        let activator = row.activator.and_then(|a| a.get(eng));
        fire_targets(
            game,
            actors,
            eng,
            &name,
            activator,
            Some(ent),
            UseType::Toggle,
        );
        game.give_name(name);
    }

    let Some(row) = game.multi_managers.get(&ent) else {
        return;
    };
    if !row.busy {
        return;
    }
    if row.index >= row.targets.len() {
        if has_flag(eng, ent, SF_MULTIMAN_CLONE) {
            util_remove(game, eng, ent);
            return;
        }
        // All targets fired: the manager is idle again (SetUse(ManagerUse)).
        if let Some(row) = game.multi_managers.get_mut(&ent) {
            row.busy = false;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = 0.0;
        }
    } else {
        let next = row.start_time + row.targets[row.index].1;
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = next;
        }
    }
}

/// Its `killtarget` is handled and ignored, as the original does.
pub(crate) fn multisource_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::MultiSource);
    game.multisources.insert(
        ent,
        MultiSource {
            globalstate: last_value(keys, "globalstate").map(str::to_string),
            ..MultiSource::default()
        },
    );
    multisource_init(eng, ent);
    true
}

/// The inputs are looked up 0.1 s on (Register), and until then it is not triggered.
fn multisource_init(eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = 0;
        v.movetype = 0;
        v.nextthink = now + 0.1;
        v.spawnflags |= SF_MULTI_INIT;
    }
}

/// Every input is off again, and Spawn looks them up once more.
pub(crate) fn multisource_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = game.multisources.get_mut(&ent) {
        row.triggered.fill(false);
    }
    multisource_init(eng, ent);
}

/// Finds the entities whose `target` is this multisource's name, then the multi_managers
/// that have that name as a target. Runs once, from the first think, and clears
/// SF_MULTI_INIT.
pub(crate) fn multisource_think(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if !has_flag(eng, ent, SF_MULTI_INIT) {
        return;
    }
    let Some(name) = eng.ent(ent).map(|v| v.targetname.clone()) else {
        return;
    };
    let mut entities: Vec<EntRef> = Vec::new();
    let mut last = None;
    while entities.len() < MAX_MS_TARGETS {
        let Some(e) = eng.find_entity_by_string(last, EntField::Target, &name) else {
            break;
        };
        entities.extend(EntRef::new(eng, e));
        last = Some(e);
    }
    let mut last = None;
    while entities.len() < MAX_MS_TARGETS {
        let Some(e) = eng.find_entity_by_string(last, EntField::ClassName, "multi_manager") else {
            break;
        };
        let has = game
            .multi_managers
            .get(&e)
            .is_some_and(|m| m.has_target(&name));
        if questions::has_target(hooks, eng, e, &name, has) {
            entities.extend(EntRef::new(eng, e));
        }
        last = Some(e);
    }
    if let Some(row) = game.multisources.get_mut(&ent) {
        // A use between the restart and this think keeps its input (m_rgTriggered).
        row.triggered.resize(entities.len(), false);
        row.entities = entities;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.spawnflags &= !SF_MULTI_INIT;
    }
}

/// Whether none of its inputs is still initialising, every input is on, and it has no
/// global state or that state is GLOBAL_ON.
pub(crate) fn multisource_is_triggered(
    row: &MultiSource,
    global_state: &crate::entity::GlobalStateTable,
    eng: &dyn EngineApi,
    ent: u16,
) -> bool {
    if has_flag(eng, ent, SF_MULTI_INIT) {
        return false;
    }
    row.triggered.iter().all(|&on| on)
        && row
            .globalstate
            .as_deref()
            .is_none_or(|name| global_state.entity_get_state(name) == GlobalState::On)
}

/// `caller` is the input that fired
/// it: its input toggles, and when every input is on the targets fire.
pub(crate) fn multisource_use(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    caller: Option<u16>,
) {
    let global_state = &game.global_state;
    let Some(row) = game.multisources.get_mut(&ent) else {
        return;
    };
    let position = {
        let eng: &dyn EngineApi = eng;
        row.entities.iter().position(|r| r.get(eng) == caller)
    };
    // CMultiSource's `i > m_iTotal` check misses the one-past-the-end value:
    // an unregistered caller therefore toggles its final input when one exists.
    if let Some(i) = position {
        row.triggered[i] = !row.triggered[i];
    } else {
        // With zero inputs the original flips m_rgTriggered[-1], an undefined out-of-bounds write
        // deliberately left unported here.
        if let Some(last) = row.triggered.last_mut() {
            *last = !*last;
        }
    }
    let own = multisource_is_triggered(row, global_state, eng, ent);
    let fire = questions::is_triggered(actors.hooks, eng, ent, caller, own);
    // With a global state the use is USE_ON.
    let use_type = if row.globalstate.is_some() {
        UseType::On
    } else {
        UseType::Toggle
    };
    if fire {
        use_targets(game, actors, eng, ent, None, use_type);
    }
}

/// Its render keys are entvars keys, applied before this.
pub(crate) fn env_render_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::EnvRender);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = 0;
    }
    true
}

/// The look of an entity that an env_render changes: the RenderGroup_t.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Look {
    fx: i32,
    amt: f32,
    mode: i32,
    color: [f32; 3],
}

impl Look {
    pub(crate) fn of(v: &EntVars) -> Self {
        Look {
            fx: v.renderfx,
            amt: v.renderamt,
            mode: v.rendermode,
            color: v.rendercolor,
        }
    }

    /// Puts this look on `v`, except for the fields that the env_render's `flags` mask off.
    pub(crate) fn put_on(self, v: &mut EntVars, flags: i32) {
        if flags & SF_RENDER_MASKFX == 0 {
            v.renderfx = self.fx;
        }
        if flags & SF_RENDER_MASKAMT == 0 {
            v.renderamt = self.amt;
        }
        if flags & SF_RENDER_MASKMODE == 0 {
            v.rendermode = self.mode;
        }
        if flags & SF_RENDER_MASKCOLOR == 0 {
            v.rendercolor = self.color;
        }
    }
}

/// Puts this entity's look on every entity whose targetname is its target. The look that a
/// target had before the first use is kept for the round restart.
pub(crate) fn env_render_use(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let look = eng.ent(ent).map(Look::of);
    each_render_target(game, eng, ent, |looks, e, v, flags| {
        looks.entry(e).or_insert_with(|| Look::of(v));
        if let Some(look) = look {
            look.put_on(v, flags);
        }
    });
}

/// Each target that a use changed gets its first look back. OnDestroy, which frees the kept
/// looks, is `GameState::forget`.
pub(crate) fn env_render_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    each_render_target(game, eng, ent, |looks, e, v, flags| {
        if let Some(look) = looks.get(&e) {
            look.put_on(v, flags);
        }
    });
}

/// Calls `change` for every entity whose targetname is the target of the env_render `ent`,
/// with the looks it kept, the entity and the env_render's spawnflags.
fn each_render_target(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    mut change: impl FnMut(&mut BTreeMap<u16, Look>, u16, &mut EntVars, i32),
) {
    let Some(src) = eng.ent(ent) else {
        return;
    };
    let flags = src.spawnflags;
    let mut target = pop_name(&mut game.names);
    target.push_str(&src.target);
    let looks = game.looks.entry(ent).or_default();
    let mut last = None;
    while !target.is_empty() {
        let Some(e) = eng.find_entity_by_string(last, EntField::TargetName, &target) else {
            break;
        };
        last = Some(e);
        let Some(v) = eng.ent_mut(e) else {
            break;
        };
        change(looks, e, v, flags);
    }
    game.give_name(target);
}

/// A key's value if the map set it to something: an empty value reads as no key. pev->noise and
/// pev->message as EntvarsKeyvalue stored them, escapes and all; None when the map gave none.
fn noise_and_message(eng: &dyn EngineApi, ent: u16) -> (Option<String>, Option<String>) {
    let pev = eng.ent(ent);
    let field = |s: Option<&String>| s.filter(|v| !v.is_empty()).cloned();
    (field(pev.map(|v| &v.noise)), field(pev.map(|v| &v.message)))
}

/// The movedir comes from the angles, which are then zeroed. The trigger is a
/// SOLID_TRIGGER that does not move, and it is placed at its origin, or given its
/// model. It is not drawn unless `showtriggers` is on.
pub(crate) fn init_trigger(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (angles, origin, model) = (v.angles, v.origin, v.model.clone());
    if angles != [0.0; 3] {
        toggle::set_movedir(eng, ent);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_TRIGGER;
        v.movetype = MOVETYPE_NONE;
    }
    if model.is_empty() {
        eng.set_origin(ent, origin);
    } else {
        eng.set_model(ent, &model);
    }
    if eng.cvar_get_float(CvarRef::Name("showtriggers")) == 0.0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= crate::consts::EF_NODRAW;
        }
    }
}

/// The keys are CBaseToggle's `wait` and `master`, CBaseDelay's `delay` and `killtarget`, and the
/// entvars keys `noise` and `message`, which Spawn reads from the entity. A wait of 0 becomes 0.2
/// s. The trigger is touchable.
pub(crate) fn trigger_multiple_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let wait = last_value(keys, "wait").map_or(0.0, atof);
    multiple_spawn(game, eng, ent, keys, wait);
    true
}

/// A trigger_multiple whose wait is -2, whatever its `wait` key: it fires once, then waits
/// for the next round, or is removed 0.1 s on with SF_TRIGGER_NORESET.
pub(crate) fn trigger_once_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    multiple_spawn(game, eng, ent, keys, ONCE_WAIT);
    true
}

/// The wait is over, and Spawn makes it touchable again.
pub(crate) fn trigger_multiple_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = -1.0;
    }
    trigger_once_restart(game, eng, ent);
}

/// Its wait is still -2, so what is left is CTriggerMultiple::Spawn.
pub(crate) fn trigger_once_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = game.multi_triggers.get_mut(&ent) {
        row.touchable = true;
    }
    init_trigger(eng, ent);
}

/// The body of CTriggerMultiple::Spawn with `wait` as m_flWait: a wait of 0 becomes 0.2 s.
fn multiple_spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, keys: &Keys, wait: f32) {
    game.set_kind(ent, Kind::TriggerMultiple);
    let (noise, message) = noise_and_message(eng, ent);
    game.multi_triggers.insert(
        ent,
        MultiTrigger {
            wait: if wait == 0.0 { 0.2 } else { wait },
            noise,
            message,
            touchable: true,
            think: MultiThink::None,
        },
    );
    toggle::read_keys(game, ent, keys);
    init_trigger(eng, ent);
}

/// m_flWait is -1, so the counter removes itself 0.1 s after it fires. Its `count` key
/// (CBaseTrigger::KeyValue) is m_cTriggersLeft, 2 when 0. It has no InitTrigger and no touch: it is
/// fired only by its Use, CounterUse. Its `wait` key is read by CBaseToggle and then overwritten.
pub(crate) fn trigger_counter_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerCounter);
    let (noise, message) = noise_and_message(eng, ent);
    game.multi_triggers.insert(
        ent,
        MultiTrigger {
            wait: -1.0,
            noise,
            message,
            touchable: false,
            think: MultiThink::None,
        },
    );
    let count = last_value(keys, "count").map_or(0, atoi);
    game.counters
        .insert(ent, if count == 0 { 2 } else { count });
    toggle::read_keys(game, ent, keys);
    true
}

/// Each Use counts one down; the one that reaches 0 activates the trigger with its
/// activator, and later ones do nothing. A player reads on the console how many are left,
/// unless SF_TRIGGER_COUNTER_NOMESSAGE is set.
pub(crate) fn counter_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(left) = state.counters.get_mut(&ent) else {
        return;
    };
    *left = left.wrapping_sub(1);
    let left = *left;
    if left < 0 {
        return;
    }
    let tell = activator
        .and_then(|a| eng.ent(a))
        .is_some_and(|v| v.classname == "player")
        && !has_flag(eng, ent, SF_TRIGGER_COUNTER_NOMESSAGE);
    if tell {
        let text: &[u8] = match left {
            0 => b"Sequence completed!",
            1 => b"Only 1 more to go...",
            2 => b"Only 2 more to go...",
            3 => b"Only 3 more to go...",
            _ => b"There are more to go...",
        };
        eng.alert_message(AlertType::Console, text);
    }
    if left != 0 {
        return;
    }
    activate_multi(state, actors, eng, ent, activator);
}

/// InitTrigger and nothing more: the rain and the snow are drawn by the client.
pub(crate) fn weather_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::Weather);
    init_trigger(eng, ent);
    true
}

/// The text goes to one player as the HudTextPro message: the string with its NUL,
/// then isHint, which is 0 for every caller here. The IsNetClient check is the
/// caller's.
pub(crate) fn show_message(state: &GameState, eng: &mut dyn EngineApi, player: u16, text: &str) {
    let mut body = text.raw().to_vec();
    body.extend_from_slice(&[0, 0]);
    eng.message(MsgDest::One(player), state.hud_text_pro, &body);
}

/// A client activates the trigger unless SF_TRIGGER_NOCLIENTS is set, a monster
/// does with SF_TRIGGER_ALLOWMONSTERS, and a func_pushable with SF_TRIGGER_PUSHABLES.
/// A trigger that has cleared its touch ignores every touch.
pub(crate) fn multi_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !state
        .multi_triggers
        .get(&ent)
        .is_some_and(|row| row.touchable)
    {
        return;
    }
    let Some(toucher) = eng.ent(other) else {
        return;
    };
    let (flags, pushable) = (toucher.flags, toucher.classname == "func_pushable");
    let spawnflags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    let client = flags & FL_CLIENT != 0 && spawnflags & SF_TRIGGER_NOCLIENTS == 0;
    let monster = flags & FL_MONSTER != 0 && spawnflags & SF_TRIGGER_ALLOWMONSTERS != 0;
    let pushable = spawnflags & SF_TRIGGER_PUSHABLES != 0 && pushable;
    if client || monster || pushable {
        activate_multi(state, actors, eng, ent, Some(other));
    }
}

/// CBasePlayer::IsPlayer: a client that is not a spectator. Every other class answers false.
pub(crate) fn is_player(eng: &dyn EngineApi, e: u16) -> bool {
    eng.ent(e)
        .is_some_and(|v| v.flags & FL_CLIENT != 0 && v.flags & FL_SPECTATOR == 0)
}

/// Does nothing while the wait runs, or while the master is locked. Otherwise it plays the noise,
/// fires the targets with the activator, and shows the message to a player. Then it waits `wait`
/// seconds (MultiWaitOver), or, for a wait of 0 or less, clears its touch and removes itself after
/// 0.1 s. A trigger_once without SF_TRIGGER_NORESET stays, for the next round. The trigger_secret
/// branch is not reached, as this class is never trigger_secret. The activator is None only for a
/// trigger_counter used with none, where the original's IsPlayer call would crash; tinyhlds shows
/// no message then.
fn activate_multi(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let now = eng.time();
    if eng.ent(ent).is_some_and(|v| v.nextthink > now) {
        return;
    }
    if let Some(master) = state.toggles.get(&ent).and_then(|t| t.master.clone()) {
        if !toggle::master_triggered(state, actors.players, eng, &master, activator) {
            return;
        }
    }
    let Some(row) = state.multi_triggers.get(&ent) else {
        return;
    };
    let (noise, message) = (row.noise.clone(), row.message.clone());
    if let Some(sample) = noise {
        eng.emit_sound(ent, CHAN_VOICE, &sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
    }
    use_targets(state, actors, eng, ent, activator, UseType::Toggle);
    if let Some(text) = message {
        // The message is tested first, and then who fired.
        let player = activator.filter(|&a| {
            let own = is_player(eng, a);
            crate::questions::is_player(actors.hooks, eng, a, own)
        });
        if let Some(player) = player {
            if crate::questions::is_net_client(actors.hooks, eng, player) {
                show_message(state, eng, player, &text);
            }
        }
    }
    let keeps = !has_flag(eng, ent, SF_TRIGGER_NORESET);
    let Some(row) = state.multi_triggers.get_mut(&ent) else {
        return;
    };
    let (think, delay) = if row.wait > 0.0 {
        (MultiThink::WaitOver, row.wait)
    } else {
        row.touchable = false;
        if keeps && row.wait == ONCE_WAIT {
            (MultiThink::None, 0.1)
        } else {
            (MultiThink::Remove, 0.1)
        }
    };
    row.think = think;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + delay;
    }
}

/// The think of a trigger_multiple: MultiWaitOver clears it, so the trigger can fire
/// again. The SUB_Remove that a wait of -1 sets removes the trigger.
pub(crate) fn multi_trigger_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.multi_triggers.get_mut(&ent) else {
        return;
    };
    let think = row.think;
    match think {
        MultiThink::None => {}
        MultiThink::WaitOver => row.think = MultiThink::None,
        MultiThink::Remove => util_remove(state, eng, ent),
    }
}

pub(crate) fn trigger_hurt_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerHurt);
    let damage_type = last_value(keys, "damagetype").map_or(0, atoi);
    game.hurt_triggers.insert(
        ent,
        HurtTrigger {
            damage: eng.ent(ent).map_or(0.0, |v| v.dmg),
            damage_type,
            ..HurtTrigger::default()
        },
    );
    game.delays.insert(ent, delay_fields(keys));
    trigger_hurt_start(game, eng, ent);
    true
}

/// Spawn again, with the box it has now: SET_MODEL would give it the model's.
pub(crate) fn trigger_hurt_restart(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some((mins, maxs)) = eng.ent(ent).map(|v| (v.mins, v.maxs)) else {
        return;
    };
    trigger_hurt_start(game, eng, ent);
    eng.set_size(ent, mins, maxs);
}

/// The body of CTriggerHurt::Spawn, which the Restart runs again.
fn trigger_hurt_start(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let named = eng.ent(ent).is_some_and(|v| !v.targetname.is_empty());
    let Some(row) = game.hurt_triggers.get_mut(&ent) else {
        return;
    };
    row.toggle_use = named;
    let damage_type = row.damage_type;
    init_trigger(eng, ent);
    if damage_type & DMG_RADIATION != 0 {
        let nextthink = crate::plus(eng.time(), eng.random_float(0.0, 0.5));
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = nextthink;
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        if v.spawnflags & SF_TRIGGER_HURT_START_OFF != 0 {
            v.solid = SOLID_NOT;
        }
    }
    set_origin_here(eng, ent);
}

pub(crate) fn radiation_think(
    state: &GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if state
        .hurt_triggers
        .get(&ent)
        .is_none_or(|row| row.damage_type & DMG_RADIATION == 0)
    {
        return;
    }
    let Some((origin, view_ofs, absmin, absmax)) = eng
        .ent(ent)
        .map(|v| (v.origin, v.view_ofs, v.absmin, v.absmax))
    else {
        return;
    };
    // The distance below is between the middles as they are before they are rounded.
    let middle =
        |lo: [f32; 3], hi: [f32; 3]| [0, 1, 2].map(|i| (f64::from(lo[i]) + f64::from(hi[i])) * 0.5);
    let center = middle(absmin, absmax);
    if let Some(v) = eng.ent_mut(ent) {
        v.origin = center.map(|c| c as f32);
        v.view_ofs = [0.0; 3];
    }
    let client = eng.find_client_in_pvs(ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.origin = origin;
        v.view_ofs = view_ofs;
    }
    if let Some(client) = client {
        if let Some((mins, maxs)) = eng.ent(client).map(|v| (v.absmin, v.absmax)) {
            let player = middle(mins, maxs);
            let [x, y, z] = [0, 1, 2].map(|i| center[i] - player[i]);
            let range = (x * x + y * y + z * z).sqrt();
            if let Some(player) = actors.players.get_mut(&client) {
                if f64::from(player.hud.geiger_range) >= range {
                    player.hud.geiger_range = range as f32;
                }
            }
        }
    }
    let nextthink = eng.time() + 0.25;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = nextthink;
    }
}

/// UTIL_SetOrigin of the trigger at its own origin: the link into the world after
/// its solid or its size changes.
fn set_origin_here(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(origin) = eng.ent(ent).map(|v| v.origin) {
        eng.set_origin(ent, origin);
    }
}

/// The bit of a player in `impulse`: entindex - 1, as the original BUGBUG has it (only the first 32
/// edicts have one; a later one has none).
fn player_bit(e: u16) -> u32 {
    1u32.checked_shl(u32::from(e).saturating_sub(1))
        .unwrap_or(0)
}

/// The toucher is hurt half of `damage` each time, once per 0.5 s. Only one hurt
/// per player per clock in multiplayer; training takes the original single-player branch. A
/// negative damage heals the toucher through TakeHealth. The target fires with USE_TOGGLE
/// and the activator, and SF_TRIGGER_HURT_TARGETONCE clears it.
pub(crate) fn hurt_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !state.hurt_triggers.contains_key(&ent) {
        return;
    }
    let Some(victim) = eng.ent(other) else {
        return;
    };
    if victim.takedamage == DAMAGE_NO {
        return;
    }
    let is_client = victim.flags & FL_CLIENT != 0;
    let spawnflags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    // Only clients may touch it, or none may.
    let asked_player =
        |eng: &mut dyn EngineApi| crate::questions::is_player(actors.hooks, eng, other, is_client);
    if spawnflags & SF_TRIGGER_HURT_CLIENTONLYTOUCH != 0 && !asked_player(eng) {
        return;
    }
    if spawnflags & SF_TRIGGER_HURT_NO_CLIENTS != 0 && asked_player(eng) {
        return;
    }
    let now = eng.time();
    let bit = player_bit(other) as i32;
    let Some(row) = state.hurt_triggers.get(&ent) else {
        return;
    };
    let (damage, damage_type) = (row.damage * 0.5, row.damage_type);
    // The clock is in the trigger's pev: dmgtime, pain_finished and the player bits in impulse.
    let Some((dmgtime, pain_finished)) = eng.ent(ent).map(|v| (v.dmgtime, v.pain_finished)) else {
        return;
    };
    if actors.rules.is_multiplayer() {
        if dmgtime > now {
            if now >= pain_finished {
                // A monster may not be hurt again yet, and a player only once per clock.
                if !asked_player(eng) {
                    return;
                }
                let Some(v) = eng.ent_mut(ent) else {
                    return;
                };
                if v.impulse & bit != 0 {
                    return;
                }
                v.impulse |= bit;
            }
        } else {
            // A new clock: every player is untouched, and this one is touched.
            if let Some(v) = eng.ent_mut(ent) {
                v.impulse = 0;
            }
            if asked_player(eng) {
                if let Some(v) = eng.ent_mut(ent) {
                    v.impulse |= bit;
                }
            }
        }
    } else if dmgtime > now && now >= pain_finished {
        // The original single-player branch of HurtTouch.
        return;
    }
    if damage < 0.0 {
        // The damage type bits of a hostage have no reader.
        if let Some(player) = actors.players.get_mut(&other) {
            take_health(eng, player, other, -damage, damage_type, actors.hooks);
        } else {
            entity_take_health(eng, other, -damage);
        }
    } else {
        multidamage::take_damage(state, actors, eng, other, ent, ent, damage, damage_type);
    }
    // The pain time and the next hurt time are stored after the hurt.
    if let Some(v) = eng.ent_mut(ent) {
        v.pain_finished = now;
        v.dmgtime = now + 0.5;
    }

    let target = eng.ent(ent).map_or(String::new(), |v| v.target.clone());
    if target.is_empty() {
        return;
    }
    if spawnflags & SF_TRIGGER_HURT_CLIENTONLYFIRE != 0
        && !crate::questions::is_player(actors.hooks, eng, other, is_client)
    {
        return;
    }
    use_targets(state, actors, eng, ent, Some(other), UseType::Toggle);
    if spawnflags & SF_TRIGGER_HURT_TARGETONCE != 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.target.clear();
        }
    }
}

/// A trigger with a targetname turns on and off when used: an off trigger becomes
/// SOLID_TRIGGER and raises force_retouch; an on one becomes SOLID_NOT.
pub(crate) fn hurt_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if !state
        .hurt_triggers
        .get(&ent)
        .is_some_and(|row| row.toggle_use)
    {
        return;
    }
    toggle_use(eng, ent);
}

/// CBaseTrigger::ToggleUse, for every class whose Use it is (trigger_hurt with a targetname,
/// trigger_push, and trigger_monsterjump with a targetname).
pub(crate) fn toggle_use(eng: &mut dyn EngineApi, ent: u16) {
    let mut turned_on = false;
    if let Some(v) = eng.ent_mut(ent) {
        if v.solid == SOLID_NOT {
            v.solid = SOLID_TRIGGER;
            turned_on = true;
        } else {
            v.solid = SOLID_NOT;
        }
    }
    if turned_on {
        eng.increment_force_retouch();
    }
    set_origin_here(eng, ent);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::consts::DAMAGE_YES;
    use crate::double::Double;
    use crate::fire::delayed_use_think;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// An entity that a fire reaches. Its use sends one TE_BSPDECAL message,
    /// which the tests count in `eng.sent`.
    fn target(eng: &mut Double, state: &mut GameState, e: u16, name: &str) {
        eng.ent_mut(e).expect("an edict").targetname = name.into();
        state.set_kind(e, Kind::InfoDecal { targeted: true });
    }

    /// The DelayedUse edict that a delayed fire created.
    fn delayed_edict(eng: &Double) -> u16 {
        (0..40)
            .find(|&e| eng.ent(e).is_some_and(|v| v.classname == "DelayedUse"))
            .expect("a DelayedUse edict")
    }

    /// env_rain and env_snow are solid triggers that stay hidden, and are kept.
    #[test]
    fn env_rain_and_env_snow_are_hidden_triggers_that_stay() {
        let mut eng = Double::new(8);
        let mut state = GameState::default();
        for (e, class) in [(1u16, "env_rain"), (2, "env_snow")] {
            let keys = pairs(&[("classname", class), ("origin", "10 20 30")]);
            assert!(weather_spawn(&mut state, &mut eng, e, &keys));
            let v = eng.ent(e).expect("an edict");
            assert_eq!(v.solid, SOLID_TRIGGER);
            assert_eq!(v.movetype, MOVETYPE_NONE);
            assert_ne!(v.effects & crate::consts::EF_NODRAW, 0);
            assert_eq!(state.kind(e), Some(Kind::Weather));
            assert!(!eng.removed.contains(&e));
        }
    }

    /// A relay fires its target after its delay, then, with SF_RELAY_FIREONCE, removes itself.
    /// CAutoTrigger::Think removes the trigger only with SF_AUTO_NORESET, spawnflag 2, so a round
    /// restart can fire the others again.
    #[test]
    fn an_auto_trigger_stays_unless_it_has_noreset() {
        let mut state = GameState::default();
        let mut eng = Double::new(8);
        for (ent, flags) in [(1, 1), (2, SF_AUTO_NORESET)] {
            eng.ent_mut(ent).expect("an edict").spawnflags = flags;
            assert!(trigger_auto_spawn(&mut state, &mut eng, ent, &Vec::new()));
            auto_think(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                ent,
            );
        }
        assert!(!eng.marked_for_removal(1));
        assert!(eng.marked_for_removal(2));
    }

    #[test]
    fn a_relay_fires_its_target_after_the_delay_then_fire_once_removes_it() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        target(&mut eng, &mut state, 12, "next");
        eng.ent_mut(9).expect("an edict").target = "next".into();
        trigger_relay_spawn(
            &mut state,
            &mut eng,
            9,
            &pairs(&[("triggerstate", "1"), ("delay", "2")]),
        );

        eng.set_time(1.0);
        trigger_relay_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
        );
        assert!(eng.sent.is_empty(), "the target waits for the delay");
        let dly = delayed_edict(&eng);
        assert_eq!(eng.ent(dly).expect("an edict").nextthink, 3.0);

        eng.set_time(3.0);
        delayed_use_think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            dly,
        );
        assert_eq!(eng.sent.len(), 1, "the target fired once");

        eng.ent_mut(9).expect("an edict").spawnflags = SF_RELAY_FIREONCE;
        trigger_relay_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
        );
        assert!(
            eng.marked_for_removal(9),
            "a fire-once relay marks itself for removal"
        );
    }

    /// The targets run in delay order, and a busy manager ignores a Use until its last target has
    /// fired.
    #[test]
    fn a_multi_manager_fires_in_delay_order_and_ignores_use_while_busy() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        target(&mut eng, &mut state, 12, "a");
        target(&mut eng, &mut state, 13, "b");
        let mm = 9;
        multi_manager_spawn(
            &mut state,
            &mut eng,
            mm,
            &pairs(&[("a", "0.5"), ("b", "0"), ("wait", "1"), ("target", "x")]),
        );
        assert_eq!(
            state.multi_managers[&mm].targets,
            vec![("b".to_string(), 0.0), ("a".to_string(), 0.5)],
            "sorted by delay, and the entvars key target is not a target"
        );

        eng.set_time(0.0);
        multi_manager_use(&mut state, &mut eng, mm, None);
        multi_manager_think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            mm,
        );
        assert_eq!(eng.sent.len(), 1, "b fires at once");
        assert_eq!(state.multi_managers[&mm].index, 1);

        eng.set_time(0.2);
        multi_manager_use(&mut state, &mut eng, mm, None);
        assert_eq!(
            state.multi_managers[&mm].index, 1,
            "a busy manager ignores the Use"
        );

        eng.set_time(0.5);
        multi_manager_think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            mm,
        );
        assert_eq!(eng.sent.len(), 2, "a fires at 0.5");
        assert!(!state.multi_managers[&mm].busy, "the manager is idle again");
    }

    /// A threaded manager runs a clone for each Use, even while one is running.
    /// Each clone fires the targets and removes itself when it finishes.
    #[test]
    fn a_threaded_multi_manager_runs_a_clone_for_each_use() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        target(&mut eng, &mut state, 12, "b");
        let mm = 9;
        multi_manager_spawn(&mut state, &mut eng, mm, &pairs(&[("b", "0")]));
        {
            let v = eng.ent_mut(mm).expect("an edict");
            v.classname = "multi_manager".into();
            v.spawnflags = SF_MULTIMAN_THREAD;
        }

        eng.set_time(0.0);
        multi_manager_use(&mut state, &mut eng, mm, None);
        multi_manager_use(&mut state, &mut eng, mm, None);
        let clones: Vec<u16> = state
            .multi_managers
            .keys()
            .copied()
            .filter(|&e| e != mm)
            .collect();
        assert_eq!(clones.len(), 2, "one clone per Use");
        for &c in &clones {
            assert_ne!(
                eng.ent(c).expect("an edict").spawnflags & SF_MULTIMAN_CLONE,
                0
            );
            multi_manager_think(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                c,
            );
        }
        assert_eq!(eng.sent.len(), 2, "each clone fired b");
        assert!(
            clones.iter().all(|&c| eng.marked_for_removal(c)),
            "clones mark themselves for removal"
        );
        assert!(!state.multi_managers[&mm].busy, "the original never runs");
    }

    /// A multisource fires its target only when every input is on. Its missed non-member check
    /// toggles the final input, as the original loop does.
    #[test]
    fn a_multisource_fires_only_when_all_its_inputs_are_on() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        target(&mut eng, &mut state, 12, "out");
        eng.ent_mut(20).expect("an edict").targetname = "ms".into();
        eng.ent_mut(20).expect("an edict").target = "out".into();
        eng.ent_mut(21).expect("an edict").target = "ms".into();
        eng.ent_mut(22).expect("an edict").target = "ms".into();
        multisource_spawn(&mut state, &mut eng, 20, &pairs(&[]));
        multisource_think(&Default::default(), &mut state, &mut eng, 20);
        assert_eq!(
            state.multisources[&20].entities.len(),
            2,
            "the two inputs register"
        );

        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(21),
        );
        assert!(eng.sent.is_empty(), "one input on is not enough");
        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(23),
        );
        assert_eq!(
            eng.sent.len(),
            1,
            "a non-member toggles the final input, so all inputs fire"
        );
        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(21),
        );
        assert_eq!(eng.sent.len(), 1, "a toggle off does not fire");
        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(21),
        );
        assert_eq!(eng.sent.len(), 2, "all on again fires again");
    }

    /// A multisource with a global state only fires after env_global has made that state GLOBAL_ON.
    #[test]
    fn a_multisource_globalstate_must_be_on_to_fire() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        target(&mut eng, &mut state, 12, "out");
        eng.ent_mut(20).expect("an edict").targetname = "ms".into();
        eng.ent_mut(20).expect("an edict").target = "out".into();
        eng.ent_mut(21).expect("an edict").target = "ms".into();
        eng.ent_mut(22).expect("an edict").target = "ms".into();
        multisource_spawn(&mut state, &mut eng, 20, &pairs(&[("globalstate", "gate")]));
        multisource_think(&Default::default(), &mut state, &mut eng, 20);
        state
            .global_state
            .entity_add("gate", "test", GlobalState::Off);

        for caller in [21, 22] {
            multisource_use(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                20,
                Some(caller),
            );
        }
        assert!(eng.sent.is_empty(), "GLOBAL_OFF keeps the targets quiet");

        state.global_state.entity_set_state("gate", GlobalState::On);
        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(22),
        );
        assert!(eng.sent.is_empty(), "the input is now off");
        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(22),
        );
        assert_eq!(eng.sent.len(), 1, "GLOBAL_ON lets the complete input fire");
    }

    /// env_render copies the render fields to its target, except the fields its
    /// spawnflags mask off (SF_RENDER_MASKFX).
    #[test]
    fn env_render_copies_render_fields_except_the_masked_ones() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        {
            let src = eng.ent_mut(30).expect("an edict");
            src.renderfx = 5;
            src.renderamt = 100.0;
            src.rendermode = 2;
            src.rendercolor = [1.0, 2.0, 3.0];
            src.spawnflags = SF_RENDER_MASKFX;
            src.target = "tgt".into();
        }
        eng.ent_mut(31).expect("an edict").targetname = "tgt".into();
        env_render_spawn(&mut state, &mut eng, 30, &pairs(&[]));

        env_render_use(&mut state, &mut eng, 30);
        let dst = eng.ent(31).expect("an edict");
        assert_eq!(dst.renderfx, 0, "the masked fx is not copied");
        assert_eq!(dst.renderamt, 100.0);
        assert_eq!(dst.rendermode, 2);
        assert_eq!(dst.rendercolor, [1.0, 2.0, 3.0]);
    }

    /// A client: the edict flag FL_CLIENT that a player has.
    fn player(eng: &mut Double, e: u16) {
        eng.ent_mut(e).expect("an edict").flags = FL_CLIENT;
    }

    /// A trigger_multiple (entity 9) with `keys`, whose target is entity 12. A fire
    /// sends one TE_BSPDECAL to the target, which the tests count.
    fn multi_trigger(eng: &mut Double, state: &mut GameState, keys: &[(&str, &str)]) {
        target(eng, state, 12, "out");
        eng.ent_mut(9).expect("an edict").target = "out".into();
        for (k, v) in keys {
            crate::entvars::apply(eng, 9, k, v);
        }
        trigger_multiple_spawn(state, eng, 9, &pairs(keys));
    }

    /// The wait of a trigger_multiple: a fire sets the next think at once, a touch inside it does
    /// nothing, and a touch after it fires again.
    #[test]
    fn a_trigger_multiple_fires_once_and_ignores_a_touch_inside_its_wait() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        multi_trigger(
            &mut eng,
            &mut state,
            &[("wait", "1"), ("noise", "buttons/bell1.wav")],
        );

        eng.set_time(0.0);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(eng.sent.len(), 1, "the first touch fires the target");
        assert_eq!(eng.sounds.len(), 1, "the noise plays on the fire");
        assert_eq!(eng.sounds[0].0, 9);
        assert_eq!(eng.sounds[0].1, CHAN_VOICE);
        assert_eq!(eng.sounds[0].2, "buttons/bell1.wav");
        assert_eq!(eng.ent(9).expect("an edict").nextthink, 1.0, "wait 1 s");

        eng.set_time(0.5);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(eng.sent.len(), 1, "a touch inside the wait does nothing");

        eng.set_time(1.5);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(eng.sent.len(), 2, "a touch after the wait fires again");
    }

    /// A wait of -1 fires once ever: the touch is cleared, and the trigger removes itself 0.1 s
    /// after the fire (the original branch).
    #[test]
    fn a_trigger_multiple_with_a_wait_of_minus_one_fires_once_ever() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        multi_trigger(&mut eng, &mut state, &[("wait", "-1")]);

        eng.set_time(0.0);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(eng.sent.len(), 1, "the first touch fires");
        assert!(!state.multi_triggers[&9].touchable, "the touch is cleared");

        eng.set_time(5.0);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(eng.sent.len(), 1, "no touch fires it again");

        eng.set_time(5.1);
        multi_trigger_think(&mut state, &mut eng, 9);
        assert!(
            eng.marked_for_removal(9),
            "the trigger marks itself for removal"
        );
    }

    /// A wait of 0 becomes 0.2 s, and only a client, or a monster with SF_TRIGGER_ALLOWMONSTERS,
    /// fires the trigger.
    #[test]
    fn a_trigger_multiple_default_wait_and_who_fires_it() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        multi_trigger(&mut eng, &mut state, &[]);
        assert_eq!(state.multi_triggers[&9].wait, 0.2);

        eng.ent_mut(31).expect("an edict").flags = FL_MONSTER;
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            31,
        );
        assert!(eng.sent.is_empty(), "a monster does not fire it");

        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_ALLOWMONSTERS;
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            31,
        );
        assert_eq!(eng.sent.len(), 1, "with SF_TRIGGER_ALLOWMONSTERS it does");
    }

    /// A locked master blocks the fire: UTIL_IsMasterTriggered is false while its multisource has
    /// an input off.
    #[test]
    fn a_locked_master_blocks_a_trigger_multiple() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        target(&mut eng, &mut state, 12, "out");
        eng.ent_mut(9).expect("an edict").target = "out".into();
        eng.ent_mut(20).expect("an edict").targetname = "ms".into();
        eng.ent_mut(21).expect("an edict").target = "ms".into();
        multisource_spawn(&mut state, &mut eng, 20, &pairs(&[]));
        multisource_think(&Default::default(), &mut state, &mut eng, 20);
        trigger_multiple_spawn(&mut state, &mut eng, 9, &pairs(&[("master", "ms")]));

        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert!(eng.sent.is_empty(), "the master is locked");

        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(21),
        );
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert_eq!(
            eng.sent.len(),
            1,
            "the master is triggered, so the fire runs"
        );
    }

    /// The message goes to the player who fired the trigger, as HudTextPro: the string with its
    /// NUL, then isHint 0.
    #[test]
    fn a_trigger_multiple_message_goes_to_the_player_who_fires_it() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        state.hud_text_pro = 77;
        player(&mut eng, 30);
        // DispatchKeyValue stores `message` in pev before the spawn reads it.
        crate::entvars::apply(&mut eng, 9, "message", "Hi");
        trigger_multiple_spawn(&mut state, &mut eng, 9, &pairs(&[("message", "Hi")]));

        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        let hud: Vec<_> = eng.sent.iter().filter(|(_, kind, _)| *kind == 77).collect();
        assert_eq!(hud.len(), 1);
        assert!(matches!(hud[0].0, MsgDest::One(30)));
        assert_eq!(hud[0].2, b"Hi\0\0".to_vec());
    }

    /// A trigger_hurt (entity 9) with `keys`. Its victims are living players (30 and 31).
    fn hurt_trigger(eng: &mut Double, state: &mut GameState, keys: &[(&str, &str)]) {
        for (key, value) in keys {
            if !crate::entvars::apply(eng, 9, key, value) {
                key_value(eng, 9, key, value);
            }
        }
        trigger_hurt_spawn(state, eng, 9, &pairs(keys));
        for e in [30, 31] {
            living(eng, e);
        }
    }

    /// One touch of the hurt trigger by `other`, with the players 30 and 31 in the tables.
    fn touch(state: &mut GameState, eng: &mut Double, other: u16) {
        hurt_touch(
            state,
            &mut Tables::with_players(&[30, 31]).actors(),
            eng,
            9,
            other,
        );
    }

    fn health(eng: &Double, e: u16) -> f32 {
        eng.ent(e).expect("an edict").health
    }

    /// The damage of each touch: half of `damage` per 0.5 s, and one hurt per player per clock. A
    /// second touch by the same player inside the 0.5 s does nothing; another player is hurt at
    /// once.
    #[test]
    fn a_trigger_hurt_damages_each_player_once_per_half_second() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        player(&mut eng, 31);
        hurt_trigger(
            &mut eng,
            &mut state,
            &[("damage", "20"), ("damagetype", "2")],
        );

        eng.set_time(0.0);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            health(&eng, 30),
            90.0,
            "half of 20 per second, at the first touch"
        );
        let v = eng.ent(9).expect("the trigger");
        assert_eq!(v.dmgtime, 0.5, "the next hurt is 0.5 s on, in pev->dmgtime");
        assert_eq!(
            v.pain_finished, 0.0,
            "pev->pain_finished is the time of the hurt"
        );
        assert_eq!(v.impulse, 1 << 29, "pev->impulse holds the player's bit");

        eng.set_time(0.2);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            health(&eng, 30),
            90.0,
            "the same player waits for the clock"
        );

        touch(&mut state, &mut eng, 31);
        assert_eq!(health(&eng, 31), 90.0, "the other player is hurt at once");

        eng.set_time(0.5);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            health(&eng, 30),
            90.0,
            "the clock runs on while the last hurt's 0.5 s has not passed"
        );

        eng.set_time(0.7);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            health(&eng, 30),
            80.0,
            "a new clock, 0.5 s after the last hurt, hurts the first player again"
        );
    }

    /// A second touch in the frame of the hurt does nothing.
    #[test]
    fn a_trigger_hurt_damages_a_player_once_in_one_frame() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        hurt_trigger(&mut eng, &mut state, &[("damage", "20")]);
        eng.set_time(3.0);
        touch(&mut state, &mut eng, 30);
        touch(&mut state, &mut eng, 30);
        assert_eq!(health(&eng, 30), 90.0);
    }

    /// A toucher that takes no damage is not hurt, and SF_TRIGGER_HURT_NO_CLIENTS keeps a player
    /// out.
    #[test]
    fn a_trigger_hurt_skips_what_takes_no_damage_and_a_player_with_no_clients() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        hurt_trigger(&mut eng, &mut state, &[("damage", "20")]);

        eng.ent_mut(30).expect("an edict").takedamage = DAMAGE_NO;
        touch(&mut state, &mut eng, 30);
        assert_eq!(health(&eng, 30), 100.0, "takedamage is no, so no damage");

        eng.ent_mut(30).expect("an edict").takedamage = DAMAGE_YES;
        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_HURT_NO_CLIENTS;
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            health(&eng, 30),
            100.0,
            "no clients, so a player is not hurt"
        );
    }

    /// A target fires on each hurt with USE_TOGGLE; SF_TRIGGER_HURT_TARGETONCE clears it after the
    /// first fire.
    #[test]
    fn a_trigger_hurt_fires_its_target_and_targetonce_clears_it() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        target(&mut eng, &mut state, 12, "out");
        hurt_trigger(&mut eng, &mut state, &[("damage", "20")]);
        eng.ent_mut(9).expect("an edict").target = "out".into();
        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_HURT_TARGETONCE;

        eng.set_time(0.0);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            eng.sent
                .iter()
                .filter(|(dest, _, _)| *dest != MsgDest::Spec)
                .count(),
            1,
            "the first hurt fires the target"
        );
        assert_eq!(
            eng.sent
                .iter()
                .filter(|(dest, _, _)| *dest == MsgDest::Spec)
                .count(),
            2,
            "the hurt also reports director and HLTV damage"
        );
        assert_eq!(
            eng.ent(9).expect("an edict").target,
            "",
            "targetonce clears it"
        );

        eng.set_time(0.5);
        touch(&mut state, &mut eng, 30);
        assert_eq!(
            eng.sent
                .iter()
                .filter(|(dest, _, _)| *dest != MsgDest::Spec)
                .count(),
            1,
            "a cleared target does not fire again"
        );
        assert_eq!(
            eng.sent
                .iter()
                .filter(|(dest, _, _)| *dest == MsgDest::Spec)
                .count(),
            4,
            "the next hurt still reports its director and HLTV damage"
        );
    }

    /// A trigger that starts off is SOLID_NOT, and a Use turns it on and off. A trigger without a
    /// targetname ignores a Use.
    #[test]
    fn a_start_off_trigger_hurt_is_toggled_by_its_use() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        eng.ent_mut(9).expect("an edict").targetname = "tog".into();
        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_HURT_START_OFF;
        trigger_hurt_spawn(&mut state, &mut eng, 9, &pairs(&[("damage", "20")]));
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_NOT);

        hurt_use(&mut state, &mut eng, 9);
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_TRIGGER);
        assert_eq!(
            eng.force_retouch, 1.0,
            "enabling asks the engine to retouch"
        );
        hurt_use(&mut state, &mut eng, 9);
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_NOT);
        assert_eq!(eng.force_retouch, 1.0, "disabling does not add a retouch");

        trigger_hurt_spawn(&mut state, &mut eng, 12, &pairs(&[]));
        hurt_use(&mut state, &mut eng, 12);
        assert_eq!(
            eng.ent(12).expect("an edict").solid,
            SOLID_TRIGGER,
            "no targetname, so the use does nothing and the trigger stays on"
        );
    }

    /// A radiation hurt trigger takes its spawn RANDOM_FLOAT before START_OFF;
    /// its think lowers the PVS player's geiger range and is due 0.25 s later.
    #[test]
    fn a_radiation_hurt_trigger_schedules_and_updates_the_geiger_range() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        eng.set_time(5.0);
        {
            let trigger = eng.ent_mut(9).expect("a trigger");
            trigger.spawnflags = SF_TRIGGER_HURT_START_OFF;
            trigger.origin = [7.0, 8.0, 9.0];
            trigger.view_ofs = [1.0, 2.0, 3.0];
            trigger.absmin = [0.0, 0.0, 0.0];
            trigger.absmax = [20.0, 20.0, 20.0];
        }
        let mut expected = eng.random.clone();
        let first_think = crate::plus(eng.time(), expected.random_float(0.0, 0.5));
        trigger_hurt_spawn(&mut state, &mut eng, 9, &pairs(&[("damagetype", "262144")]));
        assert_eq!(eng.ent(9).expect("a trigger").solid, SOLID_NOT);
        assert_eq!(eng.ent(9).expect("a trigger").nextthink, first_think);
        assert_eq!(
            eng.random.random_long(0, 1_000_000),
            expected.random_long(0, 1_000_000),
            "DMG_RADIATION takes exactly its one spawn random draw"
        );

        eng.pvs_client = Some(30);
        {
            let player = eng.ent_mut(30).expect("a PVS player");
            player.absmin = [60.0, 10.0, 10.0];
            player.absmax = [80.0, 30.0, 30.0];
        }
        let mut tables = Tables::with_players(&[30]);
        tables
            .players
            .get_mut(&30)
            .expect("a player")
            .hud
            .geiger_range = 1000.0;
        radiation_think(&state, &mut tables.actors(), &mut eng, 9);

        let range = toggle::length_f64([-60.0, -10.0, -10.0]) as f32;
        assert_eq!(tables.players[&30].hud.geiger_range, range);
        let trigger = eng.ent(9).expect("a trigger");
        assert_eq!(trigger.origin, [7.0, 8.0, 9.0]);
        assert_eq!(trigger.view_ofs, [1.0, 2.0, 3.0]);
        assert_eq!(trigger.nextthink, 5.25);

        {
            let player = eng.ent_mut(30).expect("a PVS player");
            player.absmin = [
                f32::from_bits(0x45f5_80f8),
                f32::from_bits(0x455a_b015),
                f32::from_bits(0x456c_bb2d),
            ];
            player.absmax = [
                f32::from_bits(0x45f5_90f8),
                f32::from_bits(0x455a_d015),
                f32::from_bits(0x456c_db2d),
            ];
        }
        tables
            .players
            .get_mut(&30)
            .expect("a player")
            .hud
            .geiger_range = 10_000.0;
        radiation_think(&state, &mut tables.actors(), &mut eng, 9);
        let range = toggle::length_f64([
            f32::from_bits(0xc5f5_38f8),
            f32::from_bits(0xc55a_2015),
            f32::from_bits(0xc56c_2b2d),
        ]) as f32;
        assert_eq!(
            tables.players[&30].hud.geiger_range, range,
            "the double range is rounded only when stored in m_flgeigerRange"
        );
    }

    /// trigger_once is a trigger_multiple with a wait of -2 whatever its `wait` key: it fires its
    /// target once, after its delay and only with its master triggered. With SF_TRIGGER_NORESET it
    /// then removes itself 0.1 s on.
    #[test]
    fn a_trigger_once_with_noreset_fires_its_target_once_and_is_removed() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        target(&mut eng, &mut state, 12, "out");
        eng.ent_mut(9).expect("an edict").target = "out".into();
        eng.ent_mut(20).expect("an edict").targetname = "ms".into();
        eng.ent_mut(21).expect("an edict").target = "ms".into();
        // Classnames keep the double's create_entity off these edicts.
        for (e, class) in [
            (9u16, "trigger_once"),
            (12, "infodecal"),
            (20, "multisource"),
        ] {
            eng.ent_mut(e).expect("an edict").classname = class.into();
        }
        eng.ent_mut(21).expect("an edict").classname = "func_button".into();
        multisource_spawn(&mut state, &mut eng, 20, &pairs(&[]));
        multisource_think(&Default::default(), &mut state, &mut eng, 20);
        let keys = pairs(&[("wait", "5"), ("delay", "2"), ("master", "ms")]);
        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_NORESET;
        assert!(trigger_once_spawn(&mut state, &mut eng, 9, &keys));
        assert_eq!(state.kind(9), Some(Kind::TriggerMultiple));
        assert_eq!(
            state.multi_triggers[&9].wait, -2.0,
            "the wait key is overwritten"
        );
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_TRIGGER);

        eng.set_time(1.0);
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert!(
            !(0..40).any(|e| eng.ent(e).is_some_and(|v| v.classname == "DelayedUse")),
            "the master is locked, so nothing fires"
        );

        multisource_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            20,
            Some(21),
        );
        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        assert!(eng.sent.is_empty(), "the target waits for the delay");
        let dly = delayed_edict(&eng);
        assert_eq!(eng.ent(dly).expect("an edict").nextthink, 3.0);
        assert_eq!(eng.ent(9).expect("an edict").nextthink, 1.1);
        assert!(!state.multi_triggers[&9].touchable);

        multi_touch(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            30,
        );
        eng.set_time(3.0);
        delayed_use_think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            dly,
        );
        assert_eq!(eng.sent.len(), 1, "the target fired once");
        multi_trigger_think(&mut state, &mut eng, 9);
        assert!(
            eng.marked_for_removal(9),
            "the trigger marks itself for removal"
        );
    }

    /// trigger_counter: `count` uses fire it (2 without the key), through the Use dispatch; it has
    /// no touch and no InitTrigger, and removes itself 0.1 s after it fires. A later Use counts
    /// below 0 and does nothing.
    #[test]
    fn a_trigger_counter_fires_on_its_count_th_use() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 30);
        target(&mut eng, &mut state, 12, "out");
        eng.ent_mut(9).expect("an edict").target = "out".into();
        assert!(trigger_counter_spawn(
            &mut state,
            &mut eng,
            9,
            &pairs(&[("count", "3")])
        ));
        assert_eq!(
            eng.ent(9).expect("an edict").solid,
            SOLID_NOT,
            "no InitTrigger"
        );
        eng.set_time(1.0);
        for _ in 0..2 {
            crate::fire::use_entity(
                &mut state,
                &mut crate::actors::Tables::with_players(&[]).actors(),
                &mut eng,
                9,
                Some(30),
                Some(30),
                UseType::Toggle,
            );
        }
        assert!(eng.sent.is_empty(), "two of three uses");
        crate::fire::use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            Some(30),
            Some(30),
            UseType::Toggle,
        );
        assert_eq!(eng.sent.len(), 1, "the third use fires");
        assert_eq!(eng.ent(9).expect("an edict").nextthink, 1.1);
        crate::fire::use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            Some(30),
            Some(30),
            UseType::Toggle,
        );
        assert_eq!(eng.sent.len(), 1, "a fourth use does nothing");
        assert_eq!(state.counters[&9], -1);
        eng.set_time(1.1);
        multi_trigger_think(&mut state, &mut eng, 9);
        assert!(eng.marked_for_removal(9));

        let mut state = GameState::default();
        trigger_counter_spawn(&mut state, &mut eng, 10, &pairs(&[]));
        assert_eq!(state.counters[&10], 2, "a count of 0 is 2");
    }
}
