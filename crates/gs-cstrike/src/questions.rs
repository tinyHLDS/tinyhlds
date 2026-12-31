//! The questions a class answers about itself (CBaseEntity and CBasePlayerWeapon virtuals),
//! one function each, so that a listener's answer is what the game uses.

use gs_hooks::surface::EngineApi;
use gs_hooks::CombatHooks;

use crate::entity::GameState;
use crate::weapons::base::slot_of;
use crate::weapons::WeaponId;
use crate::weapons::MAX_AMMO_SLOTS;

/// An answer outside the ammo table is read as no ammo.
fn ammo_slot(index: i32) -> i32 {
    usize::try_from(index)
        .ok()
        .filter(|&i| i < MAX_AMMO_SLOTS)
        .map_or(-1, |_| index)
}

pub(crate) fn primary_ammo_index(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    game: &GameState,
    item: u16,
) -> i32 {
    ammo_slot(
        hooks
            .primary_ammo_index
            .dispatch(&mut (), eng, item, |_, _, item| {
                game.weapons.get(item).map_or(-1, |w| w.primary_ammo)
            }),
    )
}

pub(crate) fn secondary_ammo_index(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    game: &GameState,
    item: u16,
) -> i32 {
    ammo_slot(
        hooks
            .secondary_ammo_index
            .dispatch(&mut (), eng, item, |_, _, item| {
                game.weapons.get(item).map_or(-1, |w| w.secondary_ammo)
            }),
    )
}

/// The answer indexes the player's lists, so it stays inside them.
pub(crate) fn item_slot(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    game: &GameState,
    item: u16,
    id: WeaponId,
) -> usize {
    let slot = hooks.item_slot.dispatch(&mut (), eng, item, |_, _, _| {
        slot_of(&game.registry, id) as i32
    });
    slot.clamp(0, crate::weaponbox::MAX_ITEM_TYPES as i32 - 1) as usize
}

/// Every item of ours is one.
pub(crate) fn is_weapon(hooks: &CombatHooks, eng: &mut dyn EngineApi, item: u16) -> bool {
    hooks.is_weapon.dispatch(&mut (), eng, item, |_, _, _| true)
}

/// The world is a brush model whatever else it says.
pub(crate) fn bsp_model(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    hooks
        .bsp_model_question
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            ent == 0 || crate::entity::is_bsp_model(eng, ent)
        })
}

/// A player that is no bot.
pub(crate) fn is_net_client(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    hooks
        .is_net_client
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            crate::effects::is_net_client(eng, ent)
        })
}

/// IsNetClient of a player by the game's own rows, whatever its flags are.
pub(crate) fn is_net_player(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    own: bool,
) -> bool {
    hooks
        .is_net_client
        .dispatch(&mut (), eng, ent, |_, _, _| own)
}

/// IsTriggered of a master or a spawn spot, for `activator` (0 for none).
pub(crate) fn is_triggered(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    own: bool,
) -> bool {
    hooks
        .is_triggered
        .dispatch(&mut (), eng, ent, activator.unwrap_or(0), |_, _, _, _| own)
}

/// HasTarget: CBaseEntity has none, a multi_manager looks in its list.
pub(crate) fn has_target(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    target: &str,
    own: bool,
) -> bool {
    hooks
        .has_target
        .dispatch(&mut (), eng, ent, target, |_, _, _, _| own)
}

/// The second pass, which `port` does for the classes that have one.
pub(crate) fn activate(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    port: impl FnOnce(&mut dyn EngineApi, u16),
) {
    hooks
        .activate
        .dispatch(&mut (), eng, ent, |_, eng, ent| port(eng, ent));
}

/// SetObjectCollisionBox of a class that sets its own box.
pub(crate) fn object_collision_box(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    port: impl FnOnce(&mut dyn EngineApi, u16),
) {
    hooks
        .set_object_collision_box
        .dispatch(&mut (), eng, ent, |_, eng, ent| port(eng, ent));
}

/// The team's name. `own` is the team index, and the answer's name is read back
/// as one, with -1 for a name that is no team.
pub(crate) fn team_id(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16, own: i32) -> i32 {
    const NAMES: [&str; 4] = ["", "TERRORIST", "CT", "SPECTATOR"];
    let name = usize::try_from(own)
        .ok()
        .and_then(|i| NAMES.get(i))
        .copied()
        .unwrap_or("");
    let answer = hooks
        .team_id
        .dispatch(&mut (), eng, ent, |_, _, _| name.to_string());
    if answer.eq_ignore_ascii_case(name) {
        return own;
    }
    (1..NAMES.len())
        .find(|&i| answer.eq_ignore_ascii_case(NAMES[i]))
        .map_or(-1, |i| i as i32)
}

pub(crate) const CLASS_PLAYER: i32 = 2;
pub(crate) const CLASS_HUMAN_PASSIVE: i32 = 3;
pub(crate) const CLASS_VEHICLE: i32 = 14;

/// `own` is the class number that the caller knows the entity by.
pub(crate) fn classify(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16, own: i32) -> i32 {
    hooks.classify.dispatch(&mut (), eng, ent, |_, _, _| own)
}

/// The class number of a vehicle, or of another entity: 0.
pub(crate) fn ground_class(
    hooks: &CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> i32 {
    let own = if crate::vehicle::is_vehicle(state, ent) {
        CLASS_VEHICLE
    } else {
        0
    };
    classify(hooks, eng, ent, own)
}

/// The form with a place; `own` traces to it.
pub(crate) fn fvec_visible(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    place: [f32; 3],
    own: impl FnOnce(&mut dyn EngineApi) -> bool,
) -> bool {
    hooks
        .fvec_visible
        .dispatch(&mut (), eng, ent, place, |_, eng, _, _| own(eng))
}

/// `own` is the origin with the view offset.
pub(crate) fn gun_position(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    own: [f32; 3],
) -> [f32; 3] {
    let at = hooks
        .gun_position
        .dispatch(&mut (), eng, ent, |_, _, _| own);
    if at.iter().all(|v| v.is_finite()) {
        at
    } else {
        own
    }
}

/// `own` is DEAD_NO with health above 0.
pub(crate) fn is_alive(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16, own: bool) -> bool {
    hooks.is_alive.dispatch(&mut (), eng, ent, |_, _, _| own)
}

/// [`is_alive`] of an entity whose class keeps CBaseEntity's answer (a player's is the same):
/// DEAD_NO and health above 0.
pub(crate) fn asked_alive(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = eng
        .ent(ent)
        .is_some_and(|v| v.deadflag == crate::consts::DEAD_NO && v.health > 0.0);
    is_alive(hooks, eng, ent, own)
}

pub(crate) fn is_player(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16, own: bool) -> bool {
    hooks.is_player.dispatch(&mut (), eng, ent, |_, _, _| own)
}

/// [`is_player`] of an entity by its flags: a client that is not a spectator.
pub(crate) fn asked_player(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16) -> bool {
    let own = crate::trigger::is_player(eng, ent);
    is_player(hooks, eng, ent, own)
}

pub(crate) fn is_bot(hooks: &CombatHooks, eng: &mut dyn EngineApi, ent: u16, own: bool) -> bool {
    hooks.is_bot.dispatch(&mut (), eng, ent, |_, _, _| own)
}

/// [`is_bot`] of a player of the table: its own answer is whether it has a bot's mind.
pub(crate) fn asked_bot(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &crate::player::Player,
) -> bool {
    is_bot(hooks, eng, ent, player.bot.is_some())
}

/// `own` is the middle of the box. An answer that is not finite is refused.
pub(crate) fn center(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    own: [f32; 3],
) -> [f32; 3] {
    let at = hooks.center.dispatch(&mut (), eng, ent, |_, _, _| own);
    if at.iter().all(|v| v.is_finite()) {
        at
    } else {
        own
    }
}

/// `own` is the origin with the view offset.
pub(crate) fn eye_position(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    own: [f32; 3],
) -> [f32; 3] {
    let at = hooks
        .eye_position
        .dispatch(&mut (), eng, ent, |_, _, _| own);
    if at.iter().all(|v| v.is_finite()) {
        at
    } else {
        own
    }
}
