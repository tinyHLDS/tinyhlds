//! The tactical shield's player state and its ownership: HasShield, IsProtectedByShield, the
//! crosshair the shield draws, and GiveShield, RemoveShield and DropShield. The weapon_shield
//! entity is shield.rs at the crate root.

use crate::questions;
use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::{Ids, Msg, Player, HIDEHUD_CROSSHAIR};
use crate::actors::Actors;
use crate::consts::{HITGROUP_SHIELD_DISABLED, HITGROUP_SHIELD_ENABLED};
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::pathtrack::along;
use crate::player::anim::forward_of;
use crate::shield;
use crate::weapons::base::{
    deploy, holster_active, is_grenade, retire_weapon, secondary_attack, shield_secondary_attack,
};
use crate::weapons::WeaponId;

/// PRIMARY_WEAPON_SLOT.
const PRIMARY_WEAPON_SLOT: usize = 1;

impl Player {
    pub(crate) fn has_shield(&self) -> bool {
        self.owns_shield
    }

    /// The shield is owned and raised.
    pub(crate) fn is_protected_by_shield(&self) -> bool {
        self.has_shield() && self.shield_drawn
    }

    /// `draw` clears the HIDEHUD_CROSSHAIR bit of m_iHideHUD, otherwise it sets it.
    pub(crate) fn update_shield_crosshair(&mut self, draw: bool) {
        if draw {
            self.hud.hide_hud &= !HIDEHUD_CROSSHAIR;
        } else {
            self.hud.hide_hud |= HIDEHUD_CROSSHAIR;
        }
    }
}

/// `m_rgAmmo[pWeapon->m_iPrimaryAmmoType]`: the primary ammo the item draws on. An item with no
/// primary ammo type (-1 in the original, which indexes before m_rgAmmo) reads as 0 here.
fn primary_ammo(game: &GameState, player: &Player, item: u16) -> i32 {
    let Some(name) = game
        .weapons
        .get(item)
        .and_then(|w| game.registry.info(w.id))
        .and_then(|info| info.ammo1)
    else {
        return 0;
    };
    let index = game.registry.ammo_index(Some(name));
    if index < 0 {
        0
    } else {
        player.ammo[index as usize]
    }
}

/// The player owns the shield and has a primary weapon. When `deploy` is set and a weapon is
/// held, it is holstered when it has primary ammo and deployed again, and retired if its Deploy
/// fails. The gamestate comes first, as the C4's Deploy turns the shield's hitbox off. The client
/// then learns of the shield with a WeaponList and a WeapPickup.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_shield(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    deploy_weapon: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.give_shield.dispatch(
        &mut (),
        eng,
        ent,
        deploy_weapon,
        |_, eng, a_player, a_deploy| {
            give_shield_port(game, eng, ids, rules, a_player, player, a_deploy, hooks)
        },
    )
}

/// The body of give_shield, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn give_shield_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    deploy_weapon: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    player.owns_shield = true;
    player.has_primary = true;
    if let Some(v) = eng.ent_mut(ent) {
        v.gamestate = HITGROUP_SHIELD_ENABLED;
    }
    if let Some(item) = player.active {
        if deploy_weapon {
            if primary_ammo(game, player, item) > 0 {
                holster_active(game, eng, rules, ent, player, hooks);
            }
            if !deploy(game, eng, ent, player, item, hooks) {
                retire_weapon(game, eng, rules, ent, player, item, hooks);
            }
        }
    }
    // No ammo (-1 four times), slot, place, id and flags 0.
    let body = b"weapon_shieldgun\0\xff\xff\xff\xff\0\0\0\0";
    eng.message(MsgDest::One(ent), ids.get(Msg::WeaponList), body);
    eng.message(MsgDest::One(ent), ids.get(Msg::WeapPickup), &[0]);
}

/// A player who owns the shield loses it, his primary weapon flag with it unless he
/// holds a primary weapon, and the shield is lowered and its crosshair drawn back.
pub(crate) fn remove_shield(eng: &mut dyn EngineApi, ent: u16, player: &mut Player) {
    if !player.has_shield() {
        return;
    }
    player.owns_shield = false;
    if player.items[PRIMARY_WEAPON_SLOT].is_none() {
        player.has_primary = false;
    }
    player.shield_drawn = false;
    if let Some(v) = eng.ent_mut(ent) {
        v.gamestate = HITGROUP_SHIELD_DISABLED;
    }
    player.update_shield_crosshair(true);
}

/// The shield is gone for good and the item in hand is deployed without it. A raised shield makes
/// that item's SecondaryAttack run once more, now as one without a shield. CanHolster is TRUE for
/// every item. The return value is not ported: no caller here reads it.
pub(crate) fn take_shield(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let rules = &*actors.rules;
    let Some(player) = actors.players.get_mut(&ent).filter(|p| p.has_shield()) else {
        return;
    };
    let raised = player.is_protected_by_shield();
    remove_shield(eng, ent, player);
    let weapon = |&item: &u16| questions::is_weapon(actors.hooks, eng, item);
    let Some(item) = player.active.filter(weapon) else {
        return;
    };
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return;
    };
    if is_grenade(id) && primary_ammo(game, player, item) <= 0 {
        crate::weaponbox::get_next_best_weapon(game, eng, rules, ent, player, item, actors.hooks);
    }
    if (game.weapons.get(item)).is_some_and(|w| w.start_throw != 0.0) {
        holster_active(game, eng, rules, ent, player, actors.hooks);
    }
    if let Some(w) = game.weapons.get_mut(item).filter(|w| w.in_reload) {
        w.in_reload = false;
        player.next_attack = 0.0;
    }
    if raised {
        secondary_attack(game, actors, eng, ent, item);
    }
    if let Some(player) = actors.players.get_mut(&ent) {
        deploy(game, eng, ent, player, item, actors.hooks);
    }
}

/// Returns the shield thrown, or None when the player has none. A grenade in hand with no ammo left
/// is replaced by the next best weapon first, then the shield is lowered and removed, the held item
/// is deployed when `deploy` is set, and the shield is thrown from the player's origin along his
/// angles with the reload and the throw start cleared. A raised shield is lowered by the held
/// item's SecondaryAttack first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_shield(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    deploy_weapon: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.drop_shield.dispatch(
        &mut (),
        eng,
        ent,
        deploy_weapon,
        |_, eng, a_player, a_deploy| {
            drop_shield_port(game, eng, rules, players, a_player, a_deploy, hooks)
        },
    )
}

/// The body of drop_shield, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn drop_shield_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    deploy_weapon: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let player = players.get_mut(&ent)?;
    if !player.has_shield() {
        return None;
    }
    // The CanHolster test.
    if player
        .active
        .is_some_and(|a| !crate::weapons::base::can_holster(eng, hooks, a))
    {
        return None;
    }
    if let Some(item) = player.active {
        let id = game.weapons.get(item)?.id;
        let grenade = matches!(
            id,
            WeaponId::HeGrenade | WeaponId::Flashbang | WeaponId::SmokeGrenade
        );
        if grenade && primary_ammo(game, player, item) <= 0 {
            crate::weaponbox::get_next_best_weapon(game, eng, rules, ent, player, item, hooks);
        }
    }
    if let Some(item) = player.active {
        if game.weapons.get(item)?.start_throw != 0.0 {
            holster_active(game, eng, rules, ent, player, hooks);
        }
    }
    if let Some(item) = player.active {
        if let Some(w) = game.weapons.get_mut(item) {
            if w.in_reload {
                w.in_reload = false;
                player.next_attack = 0.0;
            }
        }
    }
    if let Some(item) = player.active {
        if player.is_protected_by_shield() {
            shield_secondary_attack(game, eng, rules, ent, player, item, hooks);
        }
    }
    player.shield_drawn = false;
    remove_shield(eng, ent, player);
    if deploy_weapon {
        if let Some(item) = player.active {
            deploy(game, eng, ent, player, item, hooks);
        }
    }
    let v = eng.ent(ent)?;
    let (origin, angles) = (v.origin, v.angles);
    // UTIL_MakeVectors(pev->angles), then the shield at v_forward * 10 with v_forward * 400.
    let forward = forward_of(angles);
    let at = along(origin, forward.map(f64::from), 10.0);
    let velocity = forward.map(|c| c * 400.0);
    shield::create_dropped(game, eng, ent, at, [0.0, angles[1], 0.0], velocity)
}
