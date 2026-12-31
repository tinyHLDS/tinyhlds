//! A player's weapon inventory: the slot lists of held weapons, GiveNamedItem, AddPlayerItem,
//! RemovePlayerItem and RemoveAllItems. The lists are linked through each weapon's row
//! (`Weapon::next`), and the head of each slot is `Player::items`.

use super::info::Registry;
use crate::questions;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::shared_util::shared_parse;
use gs_hooks::surface::{AlertType, CvarHandle, CvarRef, EngineApi, MsgDest};

use super::alias::alias_to_weapon_id;
use super::ammo::{can_have_ammo, extract_ammo, extract_clip_ammo, give_ammo};
use super::base::{self, send_weapon_pickup, slot_of, Think, ITEM_FLAG_NOFIREUNDERWATER};
use super::info::{item_info, ItemInfo};
use super::WeaponId;
use crate::actors::Actors;
use crate::buy::commands::send_item_status;
use crate::consts::{FL_KILLME, HITGROUP_SHIELD_ENABLED, IN_ATTACK, IN_ATTACK2, SF_NORESPAWN};
use crate::entity::GameState;
use crate::factory;
use crate::fire;
use crate::kind::Kind;
use crate::multiplay::Rules;
use crate::player::client_update::update_client_data;
use crate::player::signals::set_bomb_icon_in;
use crate::player::spawn::reset_max_speed;
use crate::player::{is_dead, ArmorType, Ids, Player, Team, DEFAULT_FOV, HIDEHUD_WEAPONS};
use crate::restrict;

/// PRIMARY_WEAPON_SLOT: the slot of the primary weapons, which sets `m_bHasPrimary`.
const PRIMARY_WEAPON_SLOT: usize = 1;

/// WEAPON_SUIT: the bit of pev->weapons that the suit keeps.
const WEAPON_SUIT: u32 = 31;
/// WEAPON_ALLWEAPONS: every weapon bit but the suit's.
const WEAPON_ALLWEAPONS: i32 = !(1_i32 << WEAPON_SUIT);

/// The first weapon in the player's slot list with the id `id`. HasPlayerItem compares the
/// classname; one classname is one id.
fn find_held(game: &GameState, player: &Player, id: WeaponId, slot: usize) -> Option<u16> {
    let mut cur = player.items[slot];
    while let Some(held) = cur {
        let row = game.weapons.get(held)?;
        if row.id == id {
            return Some(held);
        }
        cur = row.next;
    }
    None
}

pub(crate) fn has_player_item(game: &GameState, player: &Player, id: WeaponId) -> bool {
    find_held(game, player, id, slot_of(&game.registry, id)).is_some()
}

/// HasPlayerItem for the weapon entity `item`, in the list its iItemSlot names.
pub(crate) fn has_item(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    game: &GameState,
    player: &Player,
    item: u16,
    id: WeaponId,
) -> bool {
    let slot = questions::item_slot(hooks, eng, game, item, id);
    find_held(game, player, id, slot).is_some()
}

/// CanHavePlayerItem of the weapon `item`, of the kind `id`, under its chain.
pub(crate) fn can_have_player_item(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &Player,
    item: u16,
    id: WeaponId,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .can_have_player_item
        .dispatch(&mut (), eng, ent, item, |_, eng, ent, _| {
            can_have_player_item_port(game, eng, ent, player, id, hooks)
        })
}

/// , for the player `ent`. A dead player
/// has no items, and a bot only those that the `bot_allow_` cvars allow. A weapon with ammo the player
/// is already full of is refused when the player holds one of it. A weapon with no ammo is
/// refused when the player holds one.
fn can_have_player_item_port(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &Player,
    id: WeaponId,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if is_dead(eng, ent) {
        return false;
    }
    if crate::questions::asked_bot(hooks, eng, ent, player)
        && !game.bots.is_weapon_useable(eng, id as i32)
    {
        return false;
    }
    // A cycler_weapon has no item info, so no ammo name.
    let ammo = game
        .registry
        .info(id)
        .map(|info| (info.ammo1, info.max_ammo1));
    match ammo {
        Some((Some(name), max)) => {
            let full = !can_have_ammo(&game.registry, player, name, max);
            if full && has_player_item(game, player, id) {
                return false;
            }
        }
        _ => {
            if has_player_item(game, player, id) {
                return false;
            }
        }
    }
    true
}

/// for the player `ent`. The item is spawned at the player's origin as a no-respawn entity, then
/// touched by the player: DispatchTouch runs the item's own touch, CItem::ItemTouch for an item_*,
/// which removes the no-respawn item, CBasePlayerAmmo::DefaultTouch for an ammo_*, and DefaultTouch
/// for a weapon. The edict is the item's, or None when none is free.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_named_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    classname: &str,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks
        .give_named_item
        .dispatch(&mut (), eng, ent, classname, |_, eng, ent, classname| {
            let item = create_and_give(game, eng, ids, rules, players, ent, classname, hooks);
            if item.is_none() {
                eng.alert_message(AlertType::Console, b"NULL Ent in GiveNamedItem!\n");
            }
            item
        })
}

/// The part that GiveNamedItem and GiveNamedItemEx share: all but the console line for an edict
/// that could not be made.
#[allow(clippy::too_many_arguments)]
fn create_and_give(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    classname: &str,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let item = factory::create_named(eng, classname)?;
    let origin = eng.ent(ent)?.origin;
    if let Some(v) = eng.ent_mut(item) {
        v.origin = origin;
        v.spawnflags |= SF_NORESPAWN;
    }
    let keys = [("classname".to_string(), classname.to_string())];
    if !factory::spawn(hooks, game, eng, item, &keys) {
        // GiveNamedItem ignores DispatchSpawn's return. The failed item's UTIL_Remove leaves its
        // edict for the engine's end-of-frame free pass; DispatchTouch then ignores it because it
        // has FL_KILLME.
        fire::util_remove(game, eng, item);
    }
    if eng.ent(item).is_some_and(|v| v.flags & FL_KILLME != 0) {
        return Some(item);
    }
    match game.kind(item) {
        Some(Kind::Item) => {
            crate::items::give_touch(game, rules, eng, ids, players, item, ent, hooks)
        }
        Some(Kind::Ammo) => {
            crate::ammo_entity::ammo_touch(game, eng, ids, players, item, ent, hooks)
        }
        Some(Kind::WeaponShield) => {
            crate::shield::touch(game, eng, ids, rules, players, item, ent, hooks);
        }
        _ => {
            base::take_touched(game, eng, ids, rules, players, item, ent, hooks);
        }
    }
    Some(item)
}

/// The player `ent` takes a copy of the weapon `source`, which stays where it is. The result is
/// None when he does not take it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_copy_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    source: u16,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let origin = eng.ent(ent)?.origin;
    let mut vars = eng.ent(source)?.clone();
    let classname = vars.classname.clone();
    let Some(copy) = factory::create_named(eng, &classname) else {
        let text = format!("NULL Ent in GiveCloneItem classname `{classname}`!\n");
        eng.alert_message(AlertType::Console, &text.raw());
        return None;
    };
    vars.origin = origin;
    vars.spawnflags |= SF_NORESPAWN;
    vars.owner = None;
    if let Some(v) = eng.ent_mut(copy) {
        *v = vars;
    }
    let keys = [("classname".to_string(), classname)];
    if factory::spawn(hooks, game, eng, copy, &keys) {
        base::take_touched(game, eng, ids, rules, players, copy, ent, hooks);
        if eng.ent(copy).and_then(|v| v.owner) == Some(ent) {
            return Some(copy);
        }
    }
    fire::util_remove(game, eng, copy);
    None
}

/// An item that the player does not take goes away, and the result is None.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_named_item_ex(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    classname: &str,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let Some(item) = create_and_give(game, eng, ids, rules, players, ent, classname, hooks) else {
        let text = format!("NULL Ent in GiveNamedItemEx classname `{classname}`!\n");
        eng.alert_message(AlertType::Console, &text.raw());
        return None;
    };
    if eng.ent(item).and_then(|v| v.owner) == Some(ent) {
        return Some(item);
    }
    // The flag comes first, so the UTIL_Remove that follows in the original does nothing.
    if let Some(v) = eng.ent_mut(item) {
        v.flags |= FL_KILLME;
    }
    None
}

/// The new copy `item` gives what it carries to `original`: its default ammo when it has one,
/// otherwise its clip. The result is true when the copy is to be removed.
#[allow(clippy::too_many_arguments)]
fn add_duplicate(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    item: u16,
    original: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let default_ammo = game.weapons.get(item).map_or(0, |w| w.default_ammo);
    if default_ammo != 0 {
        extract_ammo(game, eng, ids, ent, player, item, original, hooks)
    } else {
        // The result is GiveAmmo's int, which is -1 on failure, so any nonzero value counts.
        extract_clip_ammo(game, eng, ids, ent, player, item, hooks) != 0
    }
}

/// The second one is the end of the first. The weapon's bit goes into pev->weapons, its ammo slots are
/// looked up, AddWeapon takes the default ammo (ExtractAmmo on itself), and WeapPickup is sent.
fn add_to_player(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.owner = Some(ent);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.weapons |= 1 << (id as u8);
    }
    let info = game.registry.info(id);
    let ammo1 = info.and_then(|i| i.ammo1);
    let ammo2 = info.and_then(|i| i.ammo2);
    let primary = game.registry.ammo_index(ammo1);
    let secondary = game.registry.ammo_index(ammo2);
    if let Some(w) = game.weapons.get_mut(item) {
        if w.primary_ammo == 0 {
            w.primary_ammo = primary;
        }
        if w.secondary_ammo == 0 {
            w.secondary_ammo = secondary;
        }
    }
    // AddWeapon: ExtractAmmo(this), then TRUE.
    let added = hooks
        .add_weapon
        .dispatch(&mut (), eng, item, ent, |_, eng, item, _| {
            extract_ammo(game, eng, ids, ent, player, item, item, hooks);
            true
        });
    if added {
        send_weapon_pickup(eng, ids, ent, id);
    }
    added
}

/// , for the player `ent` taking `item`.
/// A held weapon of the same kind takes the copy's ammo, and the copy is removed. Otherwise
/// the item joins its slot list at the front, the primary slot sets `m_bHasPrimary`, a shield
/// owner's gamestate is set to HITGROUP_SHIELD_ENABLED, and the switch is skipped while the
/// shield is drawn.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_player_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .add_player_item
        .dispatch(&mut (), eng, ent, item, |_, eng, ent, item| {
            add_player_item_port(game, eng, ids, rules, ent, player, item, hooks)
        })
}

#[allow(clippy::too_many_arguments)]
fn add_player_item_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    let slot = questions::item_slot(hooks, eng, game, item, id);
    if let Some(held) = find_held(game, player, id, slot) {
        let take =
            hooks
                .item_add_duplicate
                .dispatch(&mut (), eng, held, item, |_, eng, held, item| {
                    add_duplicate(game, eng, ids, ent, player, item, held, hooks)
                });
        if take {
            player_got_weapon(eng, ent, item, hooks);
            // UpdateItemInfo is empty for every item, so the active item updates nothing.
            base::check_respawn(hooks, game, eng, item);
            base::drop_item(game, eng, hooks, item);
        }
        return false;
    }

    let added = hooks
        .item_add_to_player
        .dispatch(&mut (), eng, item, ent, |_, eng, item, ent| {
            add_to_player(game, eng, ids, ent, player, item, hooks)
        });
    if added {
        player_got_weapon(eng, ent, item, hooks);
        if slot == PRIMARY_WEAPON_SLOT {
            player.has_primary = true;
        }
        base::check_respawn(hooks, game, eng, item);
        if let Some(w) = game.weapons.get_mut(item) {
            w.next = player.items[slot];
        }
        player.items[slot] = Some(item);
        // A shield owner's gamestate is re-enabled.
        if player.has_shield() {
            if let Some(v) = eng.ent_mut(ent) {
                v.gamestate = HITGROUP_SHIELD_ENABLED;
            }
        }
        // A raised shield keeps the active item.
        if should_switch_weapon(game, eng, ent, player, item, hooks) && !player.shield_drawn {
            switch_weapon(game, eng, rules, ent, player, item, hooks);
        }
        player.hud.hide_hud &= !HIDEHUD_WEAPONS;
        return true;
    }
    false
}

fn weight(registry: &Registry, id: WeaponId) -> i32 {
    registry.info(id).map_or(0, |info| info.weight)
}

/// It does nothing; the chain is for plugins.
fn player_got_weapon(eng: &mut dyn EngineApi, ent: u16, item: u16, hooks: &gs_hooks::CombatHooks) {
    hooks
        .player_got_weapon
        .dispatch(&mut (), eng, ent, item, |_, _, _, _| {});
}

/// FShouldSwitchWeapon under its chain.
pub(crate) fn should_switch_weapon(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .should_switch_weapon
        .dispatch(&mut (), eng, ent, item, |_, eng, ent, item| {
            should_switch_weapon_port(game, eng, ent, player, item, hooks)
        })
}

/// Whether `player` takes the new `item` in hand. An item that cannot deploy never is. Otherwise
/// it replaces the active one when there is none, or when it is heavier and the client's
/// `_cl_autowepswitch` allows it. Under water only a weapon that fires there comes into the hand.
fn should_switch_weapon_port(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !base::can_deploy(game, eng, player, item, hooks) {
        return false;
    }
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    let active = player.active.and_then(|a| game.weapons.get(a));
    let Some(active) = active.map(|w| w.id) else {
        return true;
    };
    // The CanHolster test.
    if player
        .active
        .is_some_and(|a| !base::can_holster(eng, hooks, a))
    {
        return false;
    }
    let attacks = player.button_last & (IN_ATTACK | IN_ATTACK2) != 0;
    if player.auto_wep_switch == 0 || (player.auto_wep_switch == 2 && attacks) {
        return false;
    }
    if eng.ent(ent).is_some_and(|v| v.waterlevel == 3) {
        if base::item_flags(&game.registry, id) & ITEM_FLAG_NOFIREUNDERWATER != 0 {
            return false;
        }
        if base::item_flags(&game.registry, active) & ITEM_FLAG_NOFIREUNDERWATER != 0 {
            return true;
        }
    }
    weight(&game.registry, id) > weight(&game.registry, active)
}

/// An item that cannot deploy is refused, FALSE. Otherwise the active item holsters, the new item
/// becomes active and the old one becomes the last, then the new item deploys and ResetMaxSpeed
/// runs. ResetAutoaim comes first, and the shield crosshair is UpdateShieldCrosshair.
pub(crate) fn switch_weapon(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !base::can_deploy(game, eng, player, item, hooks) {
        return false;
    }
    base::reset_autoaim(player);
    base::holster_active(game, eng, rules, ent, player, hooks);
    let previous = player.active;
    player.active = Some(item);
    player.last = previous;
    base::deploy(game, eng, ent, player, item, hooks);
    // ResetMaxSpeed reads the new item's GetMaxSpeed, which the deploy has set.
    player.active_max_speed = Some(base::hooked_max_speed(
        game,
        eng,
        hooks,
        item,
        crate::player::DEFAULT_FOV,
    ));
    reset_max_speed(eng, ent, player, rules, hooks);
    // The shield's crosshair is drawn back when the player holds one.
    if player.has_shield() {
        player.update_shield_crosshair(true);
    }
    true
}

/// The shield is none here: GiveDefaultItems asks with the item's number, where the shield is 0.
fn is_primary(registry: &Registry, id: WeaponId) -> bool {
    slot_of(registry, id) == PRIMARY_WEAPON_SLOT
}

/// The items that the list in the cvar `list` names and `class` takes, in its order. A token is
/// an alias ("ak47") or the classname ("weapon_ak47"). Without a list the result is None.
fn default_items(
    eng: &mut dyn EngineApi,
    ent: u16,
    list: CvarHandle,
    class: fn(&Registry, WeaponId) -> bool,
    registry: &Registry,
    hooks: &gs_hooks::CombatHooks,
) -> Option<Vec<ItemInfo>> {
    let list = eng.cvar_get_string(CvarRef::Handle(list));
    if list.is_empty() {
        return None;
    }
    let (mut items, mut token) = (Vec::new(), Vec::new());
    let list = list.raw();
    let mut rest = shared_parse(&list, &mut token);
    while let Some(text) = rest {
        let name = gs_proto::text::decode(&token);
        let alias = alias_to_weapon_id(&name);
        let named = |info: &ItemInfo| match alias {
            0 => info.name.eq_ignore_ascii_case(&name),
            id => info.id as i32 == id,
        };
        let known = WeaponId::ALL.into_iter().filter_map(item_info).find(named);
        items.extend(known);
        rest = shared_parse(text, &mut token);
    }
    // HasRestrictItem comes before the class check.
    items.retain(|info: &ItemInfo| {
        let (id, kind) = (info.id as i32, restrict::ITEM_TYPE_EQUIPPED);
        !restrict::has_restrict_item(eng, ent, id, kind, hooks) && class(registry, info.id)
    });
    Some(items)
}

/// give_default_items: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_default_items(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
) {
    let hooks = actors.hooks;
    hooks
        .give_default_items
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            give_default_items_port(game, actors, eng, a_player, team)
        })
}

/// It is for the player `ent` of `team`. After RemoveAllItems(FALSE) come the knife, the pistols
/// and the guns with their ammo, then the grenades, as the cvars of the team say. A VIP gets one
/// clip in reserve per gun, everybody else two. With `mp_default_weapons_random` one pistol and one
/// gun of each list is given. When such a list names no gun, the original reads an unset pointer;
/// here nothing is given.
fn give_default_items_port(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
) {
    remove_all_items(game, actors, eng, ent, false);
    let Actors {
        players,
        rules,
        ids,
        hooks,
        ..
    } = actors;
    let hooks: &gs_hooks::CombatHooks = hooks;
    let cvars = &rules.cvars;
    let (knife, secondary, primary, grenades) = match team {
        Some(Team::CounterTerrorist) => (
            cvars.ct_give_player_knife,
            cvars.ct_default_weapons_secondary,
            cvars.ct_default_weapons_primary,
            cvars.ct_default_grenades,
        ),
        Some(Team::Terrorist) => (
            cvars.t_give_player_knife,
            cvars.t_default_weapons_secondary,
            cvars.t_default_weapons_primary,
            cvars.t_default_grenades,
        ),
        None => return,
    };
    let is_set = |eng: &dyn EngineApi, var| eng.cvar_get_float(CvarRef::Handle(var)) != 0.0;
    let equipped = crate::restrict::ITEM_TYPE_EQUIPPED;
    let knife_id = WeaponId::Knife as i32;
    if is_set(eng, knife)
        && !crate::restrict::has_restrict_item(eng, ent, knife_id, equipped, hooks)
    {
        give_named_item_ex(game, eng, ids, rules, players, ent, "weapon_knife", hooks);
    }
    let clips = match players.get(&ent) {
        Some(player) if player.is_vip => 1,
        _ => 2,
    };
    // The sizes of secondaryWeaponInfoArray and primaryWeaponInfoArray.
    type Class = fn(&Registry, WeaponId) -> bool;
    let lists: [(_, Class, _); 2] = [
        (secondary, |_: &Registry, id| base::is_pistol(id), 13),
        (primary, is_primary, 39),
    ];
    for (list, class, most) in lists {
        let Some(mut guns) = default_items(eng, ent, list, class, &game.registry, hooks) else {
            continue;
        };
        if is_set(eng, cvars.default_weapons_random) {
            guns.truncate(most);
            let pick = eng.random_long(0, guns.len() as i32 - 1) as usize;
            guns = guns.get(pick).cloned().into_iter().collect();
        }
        for gun in guns {
            if give_named_item_ex(game, eng, ids, rules, players, ent, gun.name, actors.hooks)
                .is_none()
            {
                continue;
            }
            let count = if is_set(eng, cvars.refill_bpammo_weapons) {
                gun.max_ammo1
            } else {
                gun.max_clip * clips
            };
            if let Some(player) = players.get_mut(&ent) {
                let (registry, max) = (&game.registry, gun.max_ammo1);
                give_ammo(
                    registry, eng, ids, ent, player, count, gun.ammo1, max, hooks,
                );
            }
        }
    }
    let grenades = default_items(
        eng,
        ent,
        grenades,
        |_, id| base::is_grenade(id),
        &game.registry,
        actors.hooks,
    );
    for grenade in grenades.unwrap_or_default() {
        give_named_item_ex(
            game,
            eng,
            ids,
            rules,
            players,
            ent,
            grenade.name,
            actors.hooks,
        );
    }
}

/// spawn_equip: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_spawn_equip(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .spawn_equip
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            on_spawn_equip_port(game, actors, eng, a_player)
        })
}

/// As PlayerSpawn calls it, with both flags TRUE. The default items go to a player that was not
/// killed (m_bNotKilled is false, which the spawn reads before it sets the flag), and to the VIP
/// always. The game_player_equip loop touches in edict order every game_player_equip that
/// CanEquipOverTouch lets touch, and each of those clears addDefault. mp_free_armor gives a vest to
/// all but the VIP, and mp_defuser_allocation 2 a defuse kit to each Counter-Terrorist without one
/// on a map with a bomb target.
fn on_spawn_equip_port(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let add_default = touch_game_player_equip(game, actors, eng, ent);
    let Some((not_killed, is_vip, team)) = actors
        .players
        .get(&ent)
        .map(|p| (p.not_killed, p.is_vip, p.team))
    else {
        return;
    };
    if (add_default && !not_killed) || is_vip {
        give_default_items(game, actors, eng, ent, team);
    }
    let Actors {
        players,
        rules,
        ids,
        ..
    } = actors;
    let vest = match eng.cvar_get_float(CvarRef::Handle(rules.cvars.free_armor)) as i32 {
        1 => Some("item_kevlar"),
        2 => Some("item_assaultsuit"),
        _ => None,
    };
    if let Some(vest) = vest.filter(|_| !is_vip) {
        give_named_item_ex(game, eng, ids, rules, players, ent, vest, actors.hooks);
    }
    if players
        .get(&ent)
        .is_some_and(|p| needs_defuse_kit(p, rules))
        && eng.cvar_get_float(CvarRef::Handle(rules.cvars.defuser_allocation)) as i32
            == crate::multiplay::team::DEFUSERALLOCATION_ALL
    {
        give_named_item_ex(
            game,
            eng,
            ids,
            rules,
            players,
            ent,
            "item_thighpack",
            actors.hooks,
        );
    }
}

/// The `game_player_equip` loop at the start of CBasePlayer::OnSpawnEquip. Training calls this same
/// loop directly, but none of the default-item, free-armor, defuser, or suit work that
/// CHalfLifeMultiplay::PlayerSpawn would add.
pub(crate) fn touch_game_player_equip(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let mut add_default = true;
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(
        last,
        gs_hooks::surface::EntField::ClassName,
        "game_player_equip",
    ) {
        last = Some(e);
        if game.kind(e) == Some(crate::kind::Kind::GamePlayerEquip) {
            add_default &= !crate::maprules::equip_touch(game, actors, eng, e, ent);
        }
    }
    add_default
}

fn needs_defuse_kit(player: &Player, rules: &Rules) -> bool {
    !player.has_defuser
        && player.team == Some(Team::CounterTerrorist)
        && rules.map_has_bomb_target()
}

/// m_iFOV, pev->fov and m_iLastZoom back at DEFAULT_FOV, with no zoom to resume.
pub(crate) fn reset_view(eng: &mut dyn EngineApi, ent: u16, player: &mut Player) {
    player.hud.fov = DEFAULT_FOV;
    player.last_zoom = DEFAULT_FOV;
    player.resume_zoom = false;
    if let Some(v) = eng.ent_mut(ent) {
        v.fov = DEFAULT_FOV as f32;
    }
}

/// Hides the weapon HUD of a player who has no weapon left.
pub(crate) fn hide_empty_hud(eng: &dyn EngineApi, ent: u16, player: &mut Player) {
    let weapons = eng.ent(ent).map_or(0, |v| v.weapons);
    if weapons & !(1 << WEAPON_SUIT) == 0 {
        player.hud.hide_hud |= HIDEHUD_WEAPONS;
    }
}

/// For an `item` that `player` holds.
pub(crate) fn destroy_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let id = game.weapons.get(item).map(|w| w.id);
    if remove_player_item(game, eng, rules, ent, player, item, hooks) {
        if id == Some(WeaponId::C4) {
            super::c4::forget_bomb(&game.message_ids, eng, ent, player, hooks);
        }
        if let (Some(v), Some(id)) = (eng.ent_mut(ent), id) {
            v.weapons &= !(1 << id as u8);
        }
        hide_empty_hud(eng, ent, player);
        if player.items[PRIMARY_WEAPON_SLOT].is_none() && !player.has_shield() {
            player.has_primary = false;
        }
    }
    base::drop_item(game, eng, hooks, item);
}

/// , for the player `ent`. The item
/// leaves its slot list, and the player's active or last item pointer is cleared if it was
/// this one. An active item gives the normal view back. The item edict is the caller's to kill.
pub(crate) fn remove_player_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .remove_player_item
        .dispatch(&mut (), eng, ent, item, |_, eng, ent, item| {
            remove_player_item_port(game, eng, rules, ent, player, item, hooks)
        })
}

fn remove_player_item_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    if player.active == Some(item) {
        // ResetAutoaim.
        base::reset_autoaim(player);
        reset_view(eng, ent, player);
        // the game fixes: the speed is reset while the item is still the active one, so it is
        // the item's own GetMaxSpeed.
        reset_max_speed(eng, ent, player, rules, hooks);
        if let Some(w) = game.weapons.get_mut(item) {
            w.think = Think::None;
        }
        if let Some(v) = eng.ent_mut(item) {
            v.nextthink = 0.0;
        }
        player.active = None;
        player.active_max_speed = None;
        if let Some(v) = eng.ent_mut(ent) {
            v.viewmodel = String::new();
            v.weaponmodel = 0;
        }
    }
    let slot = questions::item_slot(hooks, eng, game, item, id);
    unlink(game, player, slot, item)
}

/// Takes `item` out of the list of `slot` and out of the active and last pointers. False when
/// the list did not hold it.
fn unlink(game: &mut GameState, player: &mut Player, slot: usize, item: u16) -> bool {
    if player.active == Some(item) {
        player.active = None;
        player.active_max_speed = None;
    }
    if player.last == Some(item) {
        player.last = None;
    }
    let after = game.weapons.get(item).and_then(|w| w.next);
    if player.items[slot] == Some(item) {
        player.items[slot] = after;
        return true;
    }
    let mut prev = player.items[slot];
    while let Some(p) = prev {
        let Some(row) = game.weapons.get(p) else {
            return false;
        };
        if row.next == Some(item) {
            if let Some(w) = game.weapons.get_mut(p) {
                w.next = after;
            }
            return true;
        }
        prev = row.next;
    }
    false
}

/// Takes the item `name` from the player `ent`: a piece of equipment, the shield or a weapon. A
/// grenade or the C4 first loses one of its ammo and stays while there is more, unless
/// `remove_ammo` takes all of it. The return value is not ported: no caller here reads it.
pub(crate) fn remove_player_item_ex(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
    remove_ammo: bool,
) {
    let (ids, rules) = (actors.ids, &*actors.rules);
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    if name.starts_with('i') {
        let armor = match name.get("item_".len()..) {
            Some("thighpack") if player.has_defuser => {
                crate::thighpack::remove_defuser(eng, actors.players, ids, ent);
                return;
            }
            Some("longjump") if player.long_jump => {
                player.long_jump = false;
                eng.set_physics_key_value(ent, "slj", "0");
                return;
            }
            Some("assaultsuit") => ArmorType::VestHelm,
            Some("kevlar") => ArmorType::Vest,
            _ => return,
        };
        if player.kevlar == armor {
            player.kevlar = ArmorType::None;
            if let Some(v) = eng.ent_mut(ent) {
                v.armorvalue = 0.0;
            }
            if armor == ArmorType::VestHelm {
                let kind = ids.get(crate::player::Msg::ArmorType);
                eng.message(MsgDest::One(ent), kind, &[0]);
            }
        }
        return;
    }
    if name == "weapon_shield" {
        crate::player::shield::take_shield(game, actors, eng, ent);
        return;
    }
    let mut held = player.items.into_iter().flat_map(|head| {
        std::iter::successors(head, |&item| game.weapons.get(item).and_then(|w| w.next))
    });
    let Some(item) = held.find(|&item| eng.ent(item).is_some_and(|v| v.classname == name)) else {
        return;
    };
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return;
    };
    let weapon = questions::is_weapon(actors.hooks, eng, item);
    let ammo = questions::primary_ammo_index(actors.hooks, eng, game, item);
    let count = usize::try_from(ammo).ok().filter(|_| weapon);
    if let Some(count) = count.and_then(|i| player.ammo.get_mut(i)) {
        if remove_ammo {
            *count = 0;
        } else if base::is_grenade(id) || id == WeaponId::C4 {
            *count -= i32::from(*count > 0);
            if *count > 0 {
                return;
            }
        }
    }
    if player.active == Some(item) && weapon {
        base::retire_weapon(game, eng, rules, ent, player, item, actors.hooks);
        let gone = eng
            .ent(ent)
            .is_some_and(|v| v.weapons & (1 << id as u8) == 0);
        if player.active != Some(item) && gone {
            return;
        }
    }
    destroy_item(game, eng, rules, ent, player, item, actors.hooks);
}

/// The start of OnFreeEntPrivateData, for the edict `item` that the engine frees: a weapon that a
/// player still holds leaves the player's inventory first, and a grenade or the C4 takes its ammo
/// along.
/// A plugin's answer to an add or remove may disagree with what the game did, so the freed
/// edict is then taken out of every list without a hook: a list that still names it would be
/// linked to itself when the edict is used again.
pub(crate) fn leave_owner(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return;
    };
    let ammo = questions::primary_ammo_index(hooks, eng, game, item);
    remove_from_owner(game, eng, rules, players, item, id, ammo, hooks);
    for player in players.values_mut() {
        unlink(game, player, slot_of(&game.registry, id), item);
    }
}

#[allow(clippy::too_many_arguments)]
fn remove_from_owner(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    item: u16,
    id: WeaponId,
    ammo: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(owner) = eng.ent(item).and_then(|v| v.owner) else {
        return;
    };
    let Some(player) = players.get_mut(&owner) else {
        return;
    };
    if player.active == Some(item) {
        base::retire_weapon(game, eng, rules, owner, player, item, hooks);
    }
    if remove_player_item(game, eng, rules, owner, player, item, hooks) {
        if base::is_grenade(id) || id == WeaponId::C4 {
            if let Some(count) = (usize::try_from(ammo).ok()).and_then(|i| player.ammo.get_mut(i)) {
                *count = 0;
            }
        }
        if let Some(v) = eng.ent_mut(owner) {
            v.weapons &= !(1 << id as u8);
        }
    }
}

/// , for the player `ent`. Every held
/// weapon is dropped (it removes itself in a tenth of a second), the active and last pointers
/// and the weapon models are cleared, pev->weapons keeps only the suit (or nothing when
/// `remove_suit`), the ammo is zeroed, and the client gets its data and CurWeapon 0 0 0.
pub(crate) fn remove_all_items(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    remove_suit: bool,
) {
    let hooks = actors.hooks;
    hooks.remove_all_items.dispatch(
        &mut (),
        eng,
        ent,
        remove_suit,
        |_, eng, ent, remove_suit| remove_all_items_port(game, actors, eng, ent, remove_suit),
    )
}

fn remove_all_items_port(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    remove_suit: bool,
) {
    crate::tank::detach_tank(game, actors.players, actors.rules, eng, ent, actors.hooks);
    let ids = actors.ids;
    let players = &mut *actors.players;
    // The defuser: RemoveDefuser (thighpack.rs).
    if players.get(&ent).is_some_and(|p| p.has_defuser) {
        crate::thighpack::remove_defuser(eng, players, ids, ent);
    }
    // The C4: the body is 0, the icon is hidden, the score state goes to everyone and the bar is
    // cleared.
    let had_c4 = players
        .get_mut(&ent)
        .is_some_and(|p| std::mem::replace(&mut p.has_c4, false));
    if had_c4 {
        if let Some(v) = eng.ent_mut(ent) {
            v.body = 0;
        }
        set_bomb_icon_in(eng, ids, players, ent, false, actors.hooks);
        crate::weapons::c4::set_progress_bar_time(eng, players, ids, ent, 0);
    }
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    // RemoveShield (the shield is lost with the items).
    crate::player::shield::remove_shield(eng, ent, player);
    // The active item's ResetAutoaim and its own Holster, while it is still the active item. The
    // knife, the grenades and the C4 set m_flNextAttack, and a grenade or C4 with no ammo left
    // destroys itself.
    if player.active.is_some() {
        base::reset_autoaim(player);
        base::holster_active(game, eng, actors.rules, ent, player, actors.hooks);
    }
    player.active = None;
    player.active_max_speed = None;
    player.last = None;

    for slot in 0..player.items.len() {
        let mut pending = player.items[slot].take();
        while let Some(item) = pending {
            pending = game.weapons.get(item).and_then(|w| w.next);
            base::drop_item(game, eng, actors.hooks, item);
        }
    }

    player.has_primary = false;
    if let Some(v) = eng.ent_mut(ent) {
        v.viewmodel = String::new();
        v.weaponmodel = 0;
        v.fov = DEFAULT_FOV as f32;
        if remove_suit {
            v.weapons = 0;
        } else {
            v.weapons &= !WEAPON_ALLWEAPONS;
        }
    }
    player.hud.fov = DEFAULT_FOV;
    player.last_zoom = DEFAULT_FOV;
    player.resume_zoom = false;
    player.ammo = [0; super::MAX_AMMO_SLOTS];
    update_client_data(game, actors, eng, ent);
    if let Some(player) = actors.players.get_mut(&ent) {
        player.hud.hide_hud |= HIDEHUD_WEAPONS;
        player.has_nightvision = false;
        send_item_status(eng, ids, ent, player);
        reset_max_speed(eng, ent, player, actors.rules, actors.hooks);
    }
    eng.message(
        MsgDest::One(ent),
        ids.get(crate::player::Msg::CurWeapon),
        &[0, 0, 0],
    );
}
