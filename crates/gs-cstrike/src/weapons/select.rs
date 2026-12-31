//! The weapon selection of the `use`, `weapon_*` and `lastinv` client commands:
//! CBasePlayer::SelectItem, SelectLastItem and GetItemByName.

use std::collections::BTreeMap;

use gs_hooks::surface::EngineApi;

use super::base;
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::player::spawn::reset_max_speed;
use crate::player::Player;

/// PRIMARY_WEAPON_SLOT and KNIFE_SLOT: the first and last slots that SelectLastItem's fallback
/// scans.
const PRIMARY_WEAPON_SLOT: usize = 1;
const KNIFE_SLOT: usize = 3;

/// The held item whose classname is `name`, in ForEachItem's order: slots 0 to 5, each slot's
/// list by its `next`. None when no held item has it.
pub(crate) fn get_item_by_name(
    game: &GameState,
    eng: &dyn EngineApi,
    player: &Player,
    name: &str,
) -> Option<u16> {
    for head in player.items {
        let mut cur = head;
        while let Some(item) = cur {
            let Some(row) = game.weapons.get(item) else {
                break;
            };
            if eng.ent(item).is_some_and(|v| v.classname == name) {
                return Some(item);
            }
            cur = row.next;
        }
    }
    None
}

/// CanHolster of the active item is TRUE for every item, so its check passes. ResetAutoaim is not
/// called: m_vecAutoAim stays zero in CS, so it sets nothing. The new item's WPNSTATE_SHIELD_DRAWN
/// and the shield draw state are cleared here. The item's UpdateItemInfo is empty for these
/// weapons.
pub(crate) fn select_item(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    // The CanHolster test.
    if player
        .active
        .is_some_and(|a| !base::can_holster(eng, hooks, a))
    {
        return;
    }
    let Some(item) = get_item_by_name(game, &*eng, player, name) else {
        return;
    };
    if player.active == Some(item) {
        return;
    }
    if !base::can_deploy(game, eng, player, item, hooks) {
        return;
    }

    base::holster_active(game, eng, rules, ent, player, hooks);
    player.last = player.active;
    player.active = Some(item);
    // The new item's shield bit and the shield lower, and the crosshair is drawn back.
    if let Some(w) = game.weapons.get_mut(item) {
        w.weapon_state &= !base::WPNSTATE_SHIELD_DRAWN;
    }
    player.shield_drawn = false;
    player.update_shield_crosshair(true);
    base::deploy(game, eng, ent, player, item, hooks);
    player.active_max_speed = Some(base::hooked_max_speed(
        game,
        eng,
        hooks,
        item,
        crate::player::DEFAULT_FOV,
    ));
    reset_max_speed(eng, ent, player, rules, hooks);
}

/// ResetAutoaim is
/// not called, as in select_item. UpdateItemInfo is empty for these weapons.
pub(crate) fn select_last_item(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    // The CanHolster test.
    if player
        .active
        .is_some_and(|a| !base::can_holster(eng, hooks, a))
    {
        return;
    }
    if player.last.is_none() || player.last == player.active {
        // The fallback: the head of each slot from the primary to the knife that is not the active
        // item. The last item stays as it was when none is.
        for slot in PRIMARY_WEAPON_SLOT..=KNIFE_SLOT {
            if let Some(head) = player.items[slot] {
                if Some(head) != player.active {
                    player.last = Some(head);
                    break;
                }
            }
        }
    }
    let Some(last) = player.last else {
        return;
    };
    if Some(last) == player.active {
        return;
    }
    if !base::can_deploy(game, eng, player, last, hooks) {
        return;
    }

    base::holster_active(game, eng, rules, ent, player, hooks);
    // The shield lowers when the player holds one, with the outgoing item's shield bit.
    if player.has_shield() {
        if let Some(w) = player.active.and_then(|item| game.weapons.get_mut(item)) {
            w.weapon_state &= !base::WPNSTATE_SHIELD_DRAWN;
        }
        player.shield_drawn = false;
    }
    std::mem::swap(&mut player.active, &mut player.last);
    if let Some(item) = player.active {
        base::deploy(game, eng, ent, player, item, hooks);
        player.active_max_speed = Some(base::hooked_max_speed(
            game,
            eng,
            hooks,
            item,
            crate::player::DEFAULT_FOV,
        ));
    }
    player.update_shield_crosshair(true);
    reset_max_speed(eng, ent, player, rules, hooks);
}
