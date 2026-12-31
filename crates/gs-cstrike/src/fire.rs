//! Firing map entities: the Use dispatch on `Kind`, FireTargets, CBaseDelay::SUB_UseTargets with
//! its DelayedUse entity, and UTIL_Remove.
//!
//! pCaller is carried: multisource reads which input called it. The USE_TYPE
//! value is not: `value` is 0 on every path here.

use gs_hooks::surface::{AlertType, EngineApi, EntField};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::breakable;
use crate::brush;
use crate::buttons;
use crate::consts::{FL_KILLME, FL_SPECTATOR, SOLID_NOT};
use crate::decal;
use crate::doors;
use crate::entity::{EntRef, GameState, GlobalState, PendingUse};
use crate::env_global;
use crate::explode;
use crate::hostage;
use crate::kind::{Kind, UseType};
use crate::light;
use crate::movers;
use crate::pathtrack;
use crate::pushable;
use crate::sprite;
use crate::tracktrain;
use crate::trigger;

/// Takes a cleared name buffer from the pool, so a fire that reads a name while
/// it calls the game does not allocate once the pool has warmed up.
pub(crate) fn pop_name(pool: &mut Vec<String>) -> String {
    let mut name = pool.pop().unwrap_or_default();
    name.clear();
    name
}

/// A Use, through the `use_entity` chain.
pub(crate) fn use_entity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    caller: Option<u16>,
    use_type: UseType,
) {
    let (code, value) = match use_type {
        UseType::Off => (0, 0.0),
        UseType::On => (1, 0.0),
        UseType::Set(value) => (2, value),
        UseType::Toggle => (3, 0.0),
    };
    let hooks = actors.hooks;
    hooks.use_entity.dispatch(
        &mut (),
        eng,
        ent,
        activator,
        caller,
        code,
        value,
        |_, eng, ent, activator, caller, code, value| {
            // An edit that names no kind of Use changes nothing.
            let use_type = match code {
                0 => UseType::Off,
                1 => UseType::On,
                2 if value.is_finite() => UseType::Set(value),
                3 => UseType::Toggle,
                _ => use_type,
            };
            use_entity_port(state, actors, eng, ent, activator, caller, use_type);
        },
    );
}

/// The Use of each class, by `Kind`. Classes with no Use, and an infodecal with no targetname
/// (SetUse is not called for it), do nothing. `actors` is the players and rules a Use reads; every
/// caller has them, so the Use runs inside the fire as the original's does.
pub(crate) fn use_entity_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    caller: Option<u16>,
    use_type: UseType,
) {
    match state.kind(ent) {
        Some(Kind::Hostage) => {
            if let Some(activator) = activator {
                hostage::hostage_use(state, actors, eng, ent, activator);
            }
        }
        // Only the C4 is used (CGrenade::ObjectCaps).
        Some(Kind::Grenade) => crate::bomb::use_bomb(state, actors, eng, ent, activator),
        // The chargers resolve the activator's player from its entvars.
        Some(Kind::FuncHealthCharger) => {
            crate::chargers::health_charger_use(state, eng, ent, activator, actors.hooks);
        }
        Some(Kind::FuncRecharge) => {
            crate::chargers::recharge_use(state, actors.players, eng, ent, activator, actors.hooks);
        }
        Some(Kind::PlayerWeaponStrip) => {
            crate::player_ents::strip_use(state, actors, eng, ent, activator);
        }
        Some(Kind::FuncWall) => brush::func_wall_use(eng, ent, use_type),
        Some(Kind::FuncWallToggle) => brush::func_wall_toggle_use(eng, ent, use_type),
        Some(Kind::FuncBombTarget) => brush::bomb_target_use(state, actors, eng, ent),
        Some(Kind::Light) => light::light_use(state, eng, ent, use_type),
        // CGlow has no Use of its own, so it takes CSprite::Use.
        Some(Kind::EnvSprite | Kind::EnvGlow) => {
            sprite::env_sprite_use(state, eng, ent, use_type);
        }
        Some(Kind::CyclerSprite) => sprite::cycler_sprite_use(state, eng, ent),
        Some(Kind::InfoDecal { targeted: true }) => decal::trigger_decal(eng, ent),
        Some(Kind::TriggerRelay) => trigger::trigger_relay_use(state, actors, eng, ent),
        Some(Kind::TriggerChangeLevel) => {
            crate::changelevel::changelevel_use(state, actors, eng, ent, activator);
        }
        Some(Kind::TriggerEndSection { .. }) => {
            crate::trigger_misc::endsection_use(
                actors.hooks,
                state,
                actors.players,
                eng,
                ent,
                activator,
            );
        }
        Some(Kind::TriggerRandom) => {
            crate::trigger_random::trigger_random_use(state, actors, eng, ent, activator);
        }
        Some(Kind::MultiManager) => trigger::multi_manager_use(state, eng, ent, activator),
        Some(Kind::MultiSource) => trigger::multisource_use(state, actors, eng, ent, caller),
        Some(Kind::EnvRender) => trigger::env_render_use(state, eng, ent),
        Some(Kind::EnvGlobal) => env_global::env_global_use(state, eng, ent),
        Some(Kind::TriggerHurt) => trigger::hurt_use(state, eng, ent),
        Some(Kind::TriggerCounter) => trigger::counter_use(state, actors, eng, ent, activator),
        Some(Kind::TriggerPush | Kind::TriggerMonsterJump { toggled: true }) => {
            trigger::toggle_use(eng, ent);
        }
        Some(Kind::TriggerChangeTarget) => crate::trigger_misc::changetarget_use(state, eng, ent),
        Some(Kind::TriggerCamera) => {
            crate::trigger_misc::trigger_camera_use(state, actors, eng, ent, activator, use_type);
        }
        Some(Kind::TriggerCdAudio | Kind::TargetCdAudio) => {
            crate::trigger_misc::cdaudio_play(state, eng, ent, caller.unwrap_or(0));
        }
        Some(Kind::AmbientGeneric) => crate::ambient::ambient_use(state, eng, ent, use_type),
        Some(Kind::Breakable) => breakable::breakable_use(state, actors, eng, ent),
        Some(Kind::FuncPushable) => pushable::pushable_use(state, actors, eng, ent, activator),
        Some(Kind::EnvExplosion) => explode::explosion_use(state, actors, eng, ent),
        Some(Kind::EnvSpark | Kind::EnvDebris) => crate::spark::env_spark_use(state, eng, ent),
        Some(Kind::EnvBeam) => crate::beam::beam_use(state, eng, ent, use_type),
        Some(Kind::EnvLaser) => crate::laser::env_laser_use(state, eng, ent, use_type),
        Some(Kind::EnvBubbles) => crate::effects::env_bubbles_use(state, eng, ent, use_type),
        Some(Kind::EnvBombGlow) => crate::effects::env_bombglow_use(eng, ent, use_type),
        Some(Kind::TestEffect) => crate::effects::test_effect_use(state, eng, ent),
        Some(Kind::EnvBlood) => crate::effects::env_blood_use(state, actors, eng, ent, activator),
        Some(Kind::EnvShake) => crate::effects::env_shake_use(state, eng, ent),
        Some(Kind::EnvFade) => crate::effects::env_fade_use(state, actors, eng, ent, activator),
        Some(Kind::EnvMessage) => {
            crate::effects::env_message_use(state, actors, eng, ent, activator)
        }
        Some(Kind::EnvFunnel) => crate::effects::env_funnel_use(state, eng, ent),
        Some(Kind::EnvBeverage) => crate::effects::env_beverage_use(state, eng, ent),
        Some(Kind::GenericCycler) => crate::cycler::cycler_use(state, eng, ent),
        Some(Kind::Speaker) => crate::small_ents::speaker_use(state, eng, ent, use_type),
        Some(Kind::FuncMortarField) => {
            crate::small_ents::func_mortar_field_use(state, eng, ent, activator);
        }
        Some(Kind::PlayerLoadSaved) => {
            crate::small_ents::player_loadsaved_use(actors.hooks, state, eng, ent)
        }
        Some(Kind::GibShooter | Kind::EnvShooter) => crate::shooter::shooter_use(state, eng, ent),
        Some(Kind::FuncDoor | Kind::FuncWater | Kind::FuncDoorRotating) => {
            doors::door_use(state, actors, eng, ent, activator)
        }
        Some(Kind::FuncButton | Kind::FuncRotButton) => {
            buttons::button_use(state, actors, eng, ent, activator)
        }
        Some(Kind::MomentaryDoor) => doors::momentary_door_use(state, actors, eng, ent, use_type),
        Some(Kind::MomentaryRotButton) => {
            buttons::momentary_rot_button_use(state, actors, eng, ent)
        }
        Some(Kind::ButtonTarget) => {
            buttons::button_target_use(state, actors, eng, ent, activator, use_type)
        }
        Some(Kind::FuncRotating) => movers::rotating_use(state, eng, ent),
        Some(Kind::FuncPendulum) => movers::pendulum_use(state, eng, ent),
        Some(Kind::FuncConveyor) => movers::conveyor_use(eng, ent),
        Some(Kind::FuncTrackTrain) => tracktrain::tracktrain_use(state, actors, eng, ent, use_type),
        Some(Kind::FuncVehicle) => {
            crate::vehicle::vehicle_use(actors.hooks, state, eng, ent, use_type)
        }
        Some(Kind::PathTrack) => pathtrack::path_track_use(state, eng, ent, use_type),
        Some(
            Kind::GameScore
            | Kind::GameEnd
            | Kind::GameText
            | Kind::GameTeamMaster
            | Kind::GameTeamSet
            | Kind::GameZonePlayer
            | Kind::GamePlayerHurt
            | Kind::GameCounter
            | Kind::GameCounterSet
            | Kind::GamePlayerEquip
            | Kind::GamePlayerTeam,
        ) => crate::maprules::rule_use(state, actors, eng, ent, activator, use_type),
        Some(Kind::FuncPlat | Kind::FuncPlatRot) => {
            crate::plats::plat_use(state, actors, eng, ent, use_type)
        }
        Some(Kind::FuncTrackChange | Kind::FuncTrackAuto) => {
            crate::plats::track_change_use(state, actors, eng, ent, activator, use_type);
        }
        Some(Kind::FuncTrain) => crate::functrain::train_use(state, actors, eng, ent),
        Some(Kind::FuncGunTarget) => {
            crate::functrain::gun_target_use(state, actors, eng, ent, use_type)
        }
        Some(Kind::FuncTank) => crate::tank::tank_use(state, actors, eng, ent, activator, use_type),
        Some(Kind::FuncTankControls) => {
            crate::tank::controls_use(state, actors, eng, ent, activator, use_type);
        }
        Some(Kind::TriggerSetOrigin) => {
            crate::trigger_setorigin::use_entity(state, eng, ent, use_type);
        }
        Some(Kind::PointClientCommand) => {
            crate::point_command::client_use(
                actors.hooks,
                state,
                actors.players,
                eng,
                ent,
                activator,
            );
        }
        Some(Kind::PointServerCommand) => crate::point_command::server_use(state, eng, ent),
        _ => {}
    }
}

/// MAX_TARGET_RECURSION_LEVEL.
const MAX_TARGET_RECURSION_LEVEL: u32 = 128;

/// Uses every entity whose targetname is `name`,
/// in edict order. Each search starts after the last hit, so an entity that a Use
/// frees is skipped, and the next hit is the next edict. An entity that fires its own name
/// stops after MAX_TARGET_RECURSION_LEVEL levels.
pub(crate) fn fire_targets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    name: &str,
    activator: Option<u16>,
    caller: Option<u16>,
    use_type: UseType,
) {
    if name.is_empty() {
        return;
    }
    match caller {
        None => state.target_recursion = 0,
        Some(c) => {
            if let Some(v) = eng.ent(c).filter(|v| v.targetname == name) {
                let level = state.target_recursion;
                state.target_recursion += 1;
                if level > MAX_TARGET_RECURSION_LEVEL {
                    let text = format!(
                        "{} \"{name}\" triggered itself over {MAX_TARGET_RECURSION_LEVEL} times.\n",
                        v.classname
                    );
                    eng.alert_message(AlertType::Warning, &text.raw());
                    state.target_recursion = 0;
                    return;
                }
            }
        }
    }
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(last, EntField::TargetName, name) {
        last = Some(e);
        // Don't use dying ents.
        if eng.ent(e).is_some_and(|v| v.flags & FL_KILLME == 0) {
            use_entity(state, actors, eng, e, activator, caller, use_type);
            state.target_recursion = 0;
        }
    }
}

/// The engine's FL_KILLME pass releases the game-private row and frees the edict at the end of
/// its turn. The world, a player and an entity that is already going stay as they are.
pub(crate) fn util_remove(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if ent == 0
        || eng.ent(ent).is_none_or(|v| {
            v.flags & FL_KILLME != 0 || v.classname == "player" && v.flags & FL_SPECTATOR == 0
        })
    {
        return;
    }
    update_on_remove(state, eng, ent);
    crate::airbox::on_destroy(state, eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_NOT;
    v.flags |= FL_KILLME;
    v.targetname.clear();
}

/// The global name of an entity that goes is dead: no entity spawns with it any more.
pub(crate) fn update_on_remove(state: &mut GameState, eng: &dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent(ent).filter(|v| !v.globalname.is_empty()) {
        let globals = &mut state.global_state;
        globals.entity_set_state(&v.globalname, GlobalState::Dead);
    }
}

/// The edict is free at once. The engine does not tell the game (OnFreeEntPrivateData) about an
/// entity that the game itself frees, so its rows and its global name end here.
pub(crate) fn remove_entity(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    update_on_remove(state, eng, ent);
    crate::airbox::on_destroy(state, eng, ent);
    crate::point_command::on_destroy(state, eng, ent);
    state.forget(ent);
    eng.remove_entity(ent);
}

/// SetThink(SUB_Remove) with the think at `at`: the entity stays as it is until then.
pub(crate) fn remove_later(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, at: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = at;
        state.removing.insert(ent);
    }
}

/// A think that removes its entity: a health above 0 is set to 0 first, then REMOVE_ENTITY frees
/// the edict at once, which runs UpdateOnRemove.
pub(crate) fn sub_remove(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        if v.health > 0.0 {
            v.health = 0.0;
        }
    }
    remove_entity(state, eng, ent);
}

/// The killtarget loop of SUB_UseTargets: every entity whose targetname is `name` is removed, in
/// edict order.
fn kill_targets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    name: &str,
) {
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(last, EntField::TargetName, name) {
        crate::bots::before_brush_change(state, actors, eng, e);
        util_remove(state, eng, e);
        last = Some(e);
    }
}

/// Returns at once when the entity has neither a target nor a killtarget. With a delay, it creates
/// a DelayedUse entity that fires the targets later. Without one, it removes the killtarget's
/// entities and then fires the targets.
pub(crate) fn use_targets(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let delay = state.delays.get(&ent).map_or(0.0, |d| d.delay);
    let has_kill = state
        .delays
        .get(&ent)
        .is_some_and(|d| d.killtarget.is_some());
    let has_target = eng.ent(ent).is_some_and(|v| !v.target.is_empty());
    if !has_target && !has_kill {
        return;
    }

    if delay != 0.0 {
        // The DelayedUse is an edict from ED_Alloc, as GetClassPtr makes it. Its own delay is 0, so
        // it does not chain.
        let Some(temp) = eng.create_entity() else {
            return;
        };
        let owner = activator.filter(|&a| crate::questions::asked_player(actors.hooks, eng, a));
        let now = eng.time();
        let target = eng.ent(ent).map(|o| o.target.clone()).unwrap_or_default();
        let killtarget = state.delays.get(&ent).and_then(|d| d.killtarget.clone());
        // DelayThink reads its activator back from pev->owner, so a non-player activator is lost.
        let activator = owner.and_then(|a| EntRef::new(eng, a));
        if let Some(v) = eng.ent_mut(temp) {
            v.classname = "DelayedUse".into();
            v.nextthink = now + delay;
            // pev->button = int(useType): USE_OFF 0, USE_ON 1, USE_SET 2, USE_TOGGLE 3.
            v.button = match use_type {
                UseType::Off => 0,
                UseType::On => 1,
                UseType::Set(_) => 2,
                UseType::Toggle => 3,
            };
            v.target = target;
            v.owner = owner;
        }
        state.set_kind(temp, Kind::DelayedUse);
        state.pending.insert(
            temp,
            PendingUse {
                use_type,
                killtarget,
                activator,
            },
        );
        return;
    }

    // The names are copied into pooled buffers: the target lives in EntVars and
    // the killtarget in GameState, and both are read while the game is called.
    let mut kill = pop_name(&mut state.names);
    if let Some(k) = state.delays.get(&ent).and_then(|d| d.killtarget.as_deref()) {
        kill.push_str(k);
    }
    let mut fire = pop_name(&mut state.names);
    fire.push_str(eng.ent(ent).map_or("", |v| v.target.as_str()));
    if has_kill {
        kill_targets(state, actors, eng, &kill);
    }
    fire_targets(state, actors, eng, &fire, activator, Some(ent), use_type);
    state.give_name(kill);
    state.give_name(fire);
}

/// The DelayedUse fires its
/// killtarget and targets (SUB_UseTargets with m_flDelay 0), then frees itself.
pub(crate) fn delayed_use_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(pending) = state.pending.remove(&ent) else {
        util_remove(state, eng, ent);
        return;
    };
    let mut fire = pop_name(&mut state.names);
    fire.push_str(eng.ent(ent).map_or("", |v| v.target.as_str()));
    let activator = pending.activator.and_then(|a| a.get(eng));
    if let Some(kill) = &pending.killtarget {
        kill_targets(state, actors, eng, kill);
    }
    if !fire.is_empty() {
        fire_targets(
            state,
            actors,
            eng,
            &fire,
            activator,
            Some(ent),
            pending.use_type,
        );
    }
    state.give_name(fire);
    util_remove(state, eng, ent);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::entity::DelayFields;

    /// Gives edict `e` a targetname and a target, and makes it a fireable entity.
    fn named(eng: &mut Double, state: &mut GameState, e: u16, name: &str, target: &str) {
        let v = eng.ent_mut(e).expect("an edict");
        v.targetname = name.into();
        v.target = target.into();
        state.set_kind(e, Kind::InfoDecal { targeted: true });
    }

    /// A DelayedUse is an ED_Alloc edict after the players, with the delay as its
    /// think time. The fire waits for the think and then leaves the edict free.
    #[test]
    fn a_delayed_use_takes_the_first_free_slot_after_the_players() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        let mut tables = crate::actors::Tables::with_players(&[]);
        eng.set_time(10.0);
        eng.ent_mut(12).expect("an edict").target = "next".into();
        state.delays.insert(
            12,
            DelayFields {
                delay: 2.0,
                killtarget: None,
            },
        );

        use_targets(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            12,
            None,
            UseType::Toggle,
        );

        let temp = 9;
        let v = eng.ent(temp).expect("the DelayedUse");
        assert_eq!(v.classname, "DelayedUse");
        assert_eq!(v.nextthink, 12.0, "the think is delay seconds after now");
        assert_eq!(v.target, "next", "the DelayedUse fires the same targets");
        assert_eq!(v.button, 3, "pev->button holds USE_TOGGLE");
        assert_eq!(state.kind(temp), Some(Kind::DelayedUse));
        assert_eq!(
            state.pending.get(&temp),
            Some(&PendingUse {
                use_type: UseType::Toggle,
                killtarget: None,
                activator: None,
            })
        );
    }

    /// The delayed fire marks the killtarget entities and its DelayedUse for the engine's
    /// end-of-turn free.
    #[test]
    fn the_delayed_think_marks_its_killtargets_and_edict_for_removal() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        let mut tables = crate::actors::Tables::with_players(&[]);
        named(&mut eng, &mut state, 10, "doomed", "");
        named(&mut eng, &mut state, 11, "doomed", "");
        state.pending.insert(
            9,
            PendingUse {
                use_type: UseType::Toggle,
                killtarget: Some("doomed".into()),
                activator: None,
            },
        );
        eng.ent_mut(9).expect("an edict").classname = "DelayedUse".into();
        state.set_kind(9, Kind::DelayedUse);

        delayed_use_think(&mut state, &mut tables.actors(), &mut eng, 9);

        assert!(eng.removed.is_empty());
        for ent in [10, 11, 9] {
            let v = eng
                .ent(ent)
                .expect("the marked edict remains until physics");
            assert_eq!(v.solid, SOLID_NOT);
            assert_ne!(v.flags & FL_KILLME, 0);
            assert!(v.targetname.is_empty());
        }
        assert!(state.pending.is_empty());
        assert_eq!(state.kind(9), Some(Kind::DelayedUse));
    }

    /// UTIL_Remove changes the entvars visible to the rest of the current frame; it neither
    /// frees the edict nor forgets its private row before SV_Physics reaches it.
    #[test]
    fn util_remove_marks_the_live_edict_for_the_engine_pass() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        named(&mut eng, &mut state, 9, "doomed", "next");
        let v = eng.ent_mut(9).expect("an edict");
        v.solid = 2;

        util_remove(&mut state, &mut eng, 9);

        let v = eng.ent(9).expect("UTIL_Remove is deferred");
        assert_eq!(v.solid, SOLID_NOT);
        assert_ne!(v.flags & FL_KILLME, 0);
        assert!(v.targetname.is_empty());
        assert_eq!(state.kind(9), Some(Kind::InfoDecal { targeted: true }));
        assert!(eng.removed.is_empty());
    }

    /// Two entities with one targetname are both used: the second search starts
    /// after the first hit, so the entity named "other" is not used.
    #[test]
    fn fire_targets_uses_every_match_in_edict_order() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        let mut tables = crate::actors::Tables::with_players(&[]);
        named(&mut eng, &mut state, 5, "door", "");
        named(&mut eng, &mut state, 9, "door", "");
        named(&mut eng, &mut state, 7, "other", "");
        let before = eng.sent.len();

        fire_targets(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            "door",
            None,
            Some(9),
            UseType::Toggle,
        );

        assert_eq!(eng.sent.len() - before, 2, "one decal message per match");
    }
}
