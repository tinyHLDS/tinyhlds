//! The CItem classes: item_suit, item_battery, item_antidote, item_security, item_longjump,
//! item_kevlar, item_assaultsuit, item_thighpack and item_healthkit, the world_items that makes
//! some of them, and the multiplayer rules of their respawn.
//!
//! An item is a `GameState::items` row keyed by its edict. The row keeps the class, whether
//! its touch is ItemTouch or null, and the think of a respawn, which is always Materialize.
//! The touch of the defuse kit is in thighpack.rs.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_STATIC, CHAN_VOICE, CHAN_WEAPON, DMG_GENERIC, EF_NODRAW,
    MOVETYPE_TOSS, PITCH_NORM, SF_NORESPAWN, SOLID_TRIGGER, VOL_NORM,
};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::fire::{fire_targets, util_remove};
use crate::kind::{Kind, UseType};
use crate::multiplay::Rules;
use crate::player::impulse::WEAPON_SUIT_BIT;
use crate::player::time_damage::take_health;
use crate::player::{
    is_dead, ArmorType, Ids, Msg, Player, HIDEHUD_HEALTH, HIDEHUD_MONEY, ITEM_ID_ANTIDOTE,
    ITEM_ID_SECURITY,
};
use crate::restrict;
use crate::trigger::last_value;
use crate::weapons::precache;

/// EF_MUZZLEFLASH.
pub(crate) const EF_MUZZLEFLASH: i32 = 1 << 1;
/// MAX_NORMAL_BATTERY.
const MAX_NORMAL_BATTERY: f32 = 100.0;
/// gSkillData.batteryCapacity. The multiplayer skill data does not change it.
const BATTERY_CAPACITY: f32 = 15.0;
/// gSkillData.healthkitCapacity. The multiplayer skill data does not change it.
const HEALTHKIT_CAPACITY: f32 = 15.0;

/// The CItem class of an item edict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemClass {
    Suit,
    Battery,
    Antidote,
    Security,
    LongJump,
    Kevlar,
    AssaultSuit,
    ThighPack,
    HealthKit,
}

/// The fields of a CItem beyond its edict.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Item {
    pub(crate) class: ItemClass,
    /// The touch is ItemTouch (true) or null (false): SetTouch.
    pub(crate) touch: bool,
}

/// GR_ITEM_RESPAWN_YES is true, and an item with SF_NORESPAWN gets GR_ITEM_RESPAWN_NO.
pub(crate) fn item_should_respawn(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.spawnflags & SF_NORESPAWN == 0)
}

/// CHalfLifeTraining::ItemShouldRespawn is always GR_ITEM_RESPAWN_NO.
fn item_should_respawn_for(rules: &Rules, eng: &dyn EngineApi, ent: u16) -> bool {
    rules.is_multiplayer() && item_should_respawn(eng, ent)
}

pub(crate) fn fl_item_respawn_time(eng: &dyn EngineApi) -> f32 {
    eng.time() + eng.cvar_get_float(CvarRef::Name("mp_item_respawn_time"))
}

pub(crate) fn drop_to_floor(eng: &mut dyn EngineApi, ent: u16) -> i32 {
    eng.drop_to_floor(ent)
}

/// The model and the Precache of each class. The precaches are weapons/precache.rs's, which the
/// world's precache runs too.
fn class_model(eng: &mut dyn EngineApi, ent: u16, class: ItemClass) -> String {
    match class {
        ItemClass::Suit => {
            precache::precache_item_suit(eng);
            "models/w_kevlar.mdl".to_string()
        }
        ItemClass::Battery => {
            precache::precache_item_battery(eng);
            "models/w_battery.mdl".to_string()
        }
        ItemClass::Antidote => {
            precache::precache_item_antidote(eng);
            "models/w_antidote.mdl".to_string()
        }
        ItemClass::Security => {
            // CItemSecurity::Precache and Spawn: a map's model key is a custom model.
            let custom = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
            if custom.is_empty() {
                precache::precache_item_security(eng);
                "models/w_security.mdl".to_string()
            } else {
                eng.precache_model(&custom);
                custom
            }
        }
        ItemClass::LongJump => {
            precache::precache_item_longjump(eng);
            "models/w_longjump.mdl".to_string()
        }
        ItemClass::Kevlar => {
            precache::precache_item_kevlar(eng);
            "models/w_kevlar.mdl".to_string()
        }
        ItemClass::AssaultSuit => {
            precache::precache_item_assaultsuit(eng);
            "models/w_assault.mdl".to_string()
        }
        ItemClass::ThighPack => {
            precache::precache_item_thighpack(eng);
            "models/w_thighpack.mdl".to_string()
        }
        ItemClass::HealthKit => {
            precache_healthkit(eng);
            "models/w_medkit.mdl".to_string()
        }
    }
}

pub(crate) fn precache_healthkit(eng: &mut dyn EngineApi) {
    eng.precache_model("models/w_medkit.mdl");
    eng.precache_sound("items/smallmedkit1.wav");
}

/// With the class Spawn before it (Precache and SET_MODEL for the others). False is the UTIL_Remove
/// of an item DROP_TO_FLOOR finds no floor under; its rows are dropped here, and the caller marks
/// the edict for the engine free pass.
pub(crate) fn spawn_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    class: ItemClass,
) -> bool {
    game.set_kind(ent, Kind::Item);
    game.items.insert(ent, Item { class, touch: true });
    let model = class_model(eng, ent, class);
    eng.set_model(ent, &model);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
    }
    eng.set_origin(ent, origin);
    eng.set_size(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
    if drop_to_floor(eng, ent) == 0 {
        game.forget(ent);
        return false;
    }
    true
}

pub(crate) fn item_suit_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::Suit)
}

pub(crate) fn item_battery_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::Battery)
}

pub(crate) fn item_antidote_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::Antidote)
}

pub(crate) fn item_security_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::Security)
}

pub(crate) fn item_longjump_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::LongJump)
}

pub(crate) fn item_kevlar_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::Kevlar)
}

pub(crate) fn item_assaultsuit_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::AssaultSuit)
}

pub(crate) fn item_thighpack_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::ThighPack)
}

/// The factory's spawn of a map's `item_healthkit`.
pub(crate) fn item_healthkit_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_item(g, e, ent, ItemClass::HealthKit)
}

/// The `type` key, read with atoi, picks the item CBaseEntity::Create makes at the world_items's
/// origin and angles. Type 41 (the health kit) and any other type make nothing. The new item takes
/// the target, the targetname and the spawnflags, and the world_items is freed (false).
pub(crate) fn world_items_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let kind = last_value(keys, "type").map_or(0, crate::entvars::atoi);
    let class = match kind {
        42 => ItemClass::Antidote,
        43 => ItemClass::Security,
        44 => ItemClass::Battery,
        45 => ItemClass::Suit,
        _ => return false,
    };
    let name = match class {
        ItemClass::Antidote => "item_antidote",
        ItemClass::Security => "item_security",
        ItemClass::Battery => "item_battery",
        _ => "item_suit",
    };
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    let (origin, angles) = (v.origin, v.angles);
    let (target, targetname, spawnflags) = (v.target.clone(), v.targetname.clone(), v.spawnflags);
    let Some(item) = eng.create_entity() else {
        return false;
    };
    if let Some(v) = eng.ent_mut(item) {
        v.classname = name.to_string();
        v.origin = origin;
        v.angles = angles;
    }
    if !spawn_item(game, eng, item, class) {
        // CItem::Spawn calls UTIL_Remove, so ED_Alloc cannot reuse this slot while the map still
        // loads. CWorldItem still copies its fields below.
        util_remove(game, eng, item);
    }
    if let Some(v) = eng.ent_mut(item) {
        v.target = target;
        v.targetname = targetname;
        v.spawnflags = spawnflags;
    }
    false
}

/// A living player takes the item when its MyTouch accepts it (CanHaveItem is TRUE in multiplayer).
/// Its targets fire with the player as the activator (CBaseEntity::SUB_UseTargets), the touch is
/// cleared, and the item respawns or is removed (PlayerGotItem is empty).
pub(crate) fn item_touch(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !taken(
        game,
        eng,
        actors.ids,
        actors.players,
        ent,
        other,
        actors.hooks,
    ) {
        return;
    }
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    if !target.is_empty() {
        fire_targets(
            game,
            actors,
            eng,
            &target,
            Some(other),
            Some(ent),
            UseType::Toggle,
        );
    }
    after_take(actors.hooks, game, actors.rules, eng, ent);
}

/// ItemTouch for the item GiveNamedItem made. It has no target, so the SUB_UseTargets of the touch
/// fires nothing and the touch needs no other entity's Use.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_touch(
    game: &mut GameState,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if taken(game, eng, ids, players, ent, other, hooks) {
        after_take(hooks, game, rules, eng, ent);
    }
}

/// ItemTouch up to its SUB_UseTargets: true when the player took the item.
fn taken(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(item) = game.items.get(&ent).copied() else {
        return false;
    };
    if !item.touch
        || !crate::questions::asked_player(hooks, eng, other)
        || !players.contains_key(&other)
        || is_dead(eng, other)
    {
        return false;
    }
    my_touch(game, eng, ids, players, ent, other, item.class, hooks)
}

/// ItemTouch after its SUB_UseTargets: the touch is cleared, and the item respawns or is removed.
fn after_take(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    rules: &Rules,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if let Some(row) = game.items.get_mut(&ent) {
        row.touch = false;
    }
    if item_should_respawn_for(rules, eng, ent) {
        respawn(hooks, game, eng, ent);
    } else {
        util_remove(game, eng, ent);
    }
}

/// The item hides, stays where it is (VecItemRespawnSpot), and materializes in
/// mp_item_respawn_time.
fn respawn(hooks: &gs_hooks::CombatHooks, game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    hooks
        .item_respawn
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            respawn_port(game, eng, ent)
        });
}

fn respawn_port(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(row) = game.items.get_mut(&ent) {
        row.touch = false;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.effects |= EF_NODRAW;
    let origin = v.origin;
    eng.set_origin(ent, origin);
    let next = fl_item_respawn_time(eng);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
}

/// The think of a respawn: a hidden item shows again with the respawn sound and a muzzle
/// flash, and its touch is back.
pub(crate) fn materialize(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    materialize_edict(rules, eng, ent);
    if let Some(row) = game.items.get_mut(&ent) {
        row.touch = true;
    }
}

/// The visible half of CItem::Materialize and of CBasePlayerAmmo::Materialize in multiplayer.
pub(crate) fn materialize_edict(rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    if eng.ent(ent).is_some_and(|v| v.effects & EF_NODRAW != 0) {
        if rules.is_multiplayer() {
            eng.emit_sound(
                ent,
                CHAN_WEAPON,
                "items/suitchargeok1.wav",
                VOL_NORM,
                ATTN_NORM,
                0,
                150,
            );
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.effects &= !EF_NODRAW;
            v.effects |= EF_MUZZLEFLASH;
        }
    }
}

/// The ItemPickup message of a MyTouch: the item's classname.
fn item_pickup(eng: &mut dyn EngineApi, ids: &Ids, player: u16, item: u16) {
    let mut body = eng
        .ent(item)
        .map(|v| v.classname.raw().into_owned())
        .unwrap_or_default();
    body.push(0);
    eng.message(MsgDest::One(player), ids.get(Msg::ItemPickup), &body);
}

fn has_suit(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.weapons & WEAPON_SUIT_BIT != 0)
}

/// The MyTouch of each class. True is a pickup.
#[allow(clippy::too_many_arguments)]
fn my_touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    class: ItemClass,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    // Every MyTouch but the suit's and the security card's asks first; the thigh pack asks
    // after its team check.
    let restricted = match class {
        ItemClass::Battery => Some(restrict::ITEM_BATTERY),
        ItemClass::Antidote => Some(restrict::ITEM_ANTIDOTE),
        ItemClass::LongJump => Some(restrict::ITEM_LONGJUMP),
        ItemClass::Kevlar => Some(restrict::ITEM_KEVLAR),
        ItemClass::AssaultSuit => Some(restrict::ITEM_ASSAULT),
        ItemClass::HealthKit => Some(restrict::ITEM_HEALTHKIT),
        ItemClass::Suit | ItemClass::Security | ItemClass::ThighPack => None,
    };
    // What BuyItem gives skips the armor items' test, which also ends the mark.
    let armor = matches!(class, ItemClass::Kevlar | ItemClass::AssaultSuit);
    if let Some(id) = restricted.filter(|_| !(armor && game.item_bought)) {
        let kind = restrict::ITEM_TYPE_TOUCHED;
        if restrict::has_restrict_item(eng, other, id, kind, hooks) {
            return false;
        }
    }
    if armor {
        game.item_bought = false;
    }
    match class {
        ItemClass::Suit => suit_touch(eng, players, other),
        ItemClass::Battery => battery_touch(eng, ids, players, ent, other),
        ItemClass::Antidote => count_item(players, other, ITEM_ID_ANTIDOTE),
        ItemClass::Security => count_item(players, other, ITEM_ID_SECURITY),
        ItemClass::LongJump => longjump_touch(game, eng, ids, players, ent, other),
        ItemClass::Kevlar => kevlar_touch(eng, ids, players, ent, other),
        ItemClass::AssaultSuit => assault_suit_touch(eng, ids, players, ent, other),
        ItemClass::ThighPack => crate::thighpack::my_touch(eng, ids, players, other, hooks),
        ItemClass::HealthKit => healthkit_touch(game, eng, ids, players, ent, other, hooks),
    }
}

/// The player counts one more of the item. SetSuitUpdate is empty in CS.
fn count_item(players: &mut BTreeMap<u16, Player>, other: u16, id: usize) -> bool {
    if let Some(p) = players.get_mut(&other) {
        p.rg_items[id] += 1;
    }
    true
}

fn suit_touch(eng: &mut dyn EngineApi, players: &mut BTreeMap<u16, Player>, other: u16) -> bool {
    if has_suit(eng, other) {
        return false;
    }
    eng.emit_sound(
        other,
        CHAN_VOICE,
        "items/tr_kevlar.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(other) {
        v.weapons |= WEAPON_SUIT_BIT;
    }
    if let Some(p) = players.get_mut(&other) {
        p.hud.hide_hud &= !(HIDEHUD_HEALTH | HIDEHUD_MONEY);
    }
    true
}

/// A player with the suit and less than 100 armor takes 15 more, or the map's `armorvalue` of the
/// battery, capped at 100. No armor becomes a vest. The charge sentence goes to SetSuitUpdate,
/// which is empty in CS.
fn battery_touch(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
) -> bool {
    let armor = match eng.ent(ent).map_or(0.0, |v| v.armorvalue) {
        0.0 => BATTERY_CAPACITY,
        armor => armor,
    };
    let Some(v) = eng.ent_mut(other) else {
        return false;
    };
    if !(v.armorvalue < MAX_NORMAL_BATTERY && v.weapons & WEAPON_SUIT_BIT != 0) {
        return false;
    }
    v.armorvalue += armor;
    v.armorvalue = v.armorvalue.min(MAX_NORMAL_BATTERY);
    if let Some(p) = players.get_mut(&other) {
        if p.kevlar == ArmorType::None {
            p.kevlar = ArmorType::Vest;
        }
    }
    eng.emit_sound(
        other,
        CHAN_ITEM,
        "items/gunpickup2.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    item_pickup(eng, ids, other, ent);
    true
}

/// A player with any armor at 100 does not take the vest. A worn helmet stays.
fn kevlar_touch(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
) -> bool {
    let Some(p) = players.get_mut(&other) else {
        return false;
    };
    let armor = eng.ent(other).map_or(0.0, |v| v.armorvalue);
    if p.kevlar != ArmorType::None && armor >= MAX_NORMAL_BATTERY {
        return false;
    }
    if p.kevlar == ArmorType::None {
        p.kevlar = ArmorType::Vest;
    }
    wear_armor(eng, ids, p.kevlar, ent, other);
    true
}

/// Only a player with the helmet and 100 armor does not take it.
fn assault_suit_touch(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
) -> bool {
    let Some(p) = players.get_mut(&other) else {
        return false;
    };
    let armor = eng.ent(other).map_or(0.0, |v| v.armorvalue);
    if p.kevlar == ArmorType::VestHelm && armor >= MAX_NORMAL_BATTERY {
        return false;
    }
    p.kevlar = ArmorType::VestHelm;
    wear_armor(eng, ids, p.kevlar, ent, other);
    true
}

/// The armor, the sound and the messages of both armor items. TheTutor is null on a dedicated
/// server.
fn wear_armor(eng: &mut dyn EngineApi, ids: &Ids, kevlar: ArmorType, ent: u16, other: u16) {
    if let Some(v) = eng.ent_mut(other) {
        v.armorvalue = MAX_NORMAL_BATTERY;
    }
    eng.emit_sound(
        other,
        CHAN_ITEM,
        "items/ammopickup2.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    item_pickup(eng, ids, other, ent);
    let helmet = u8::from(kevlar != ArmorType::Vest);
    eng.message(MsgDest::One(other), ids.get(Msg::ArmorType), &[helmet]);
}

/// A player with the suit and no module takes it: the "slj" physics key goes to "1", then the
/// ItemPickup message and EMIT_SOUND_SUIT plays its sentence when suitvolume permits it.
fn longjump_touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
) -> bool {
    let Some(p) = players.get_mut(&other) else {
        return false;
    };
    if p.long_jump {
        return false;
    }
    if !has_suit(eng, other) {
        return false;
    }
    p.long_jump = true;
    // SET_PHYSICS_KEY_VALUE(pPlayer->edict, "slj", "1").
    eng.set_physics_key_value(other, "slj", "1");
    item_pickup(eng, ids, other, ent);
    let pitch = if eng.random_long(0, 1) != 0 {
        eng.random_long(0, 6) + 98
    } else {
        PITCH_NORM
    };
    let volume = eng.cvar_get_float(CvarRef::Name("suitvolume"));
    if volume > 0.05 {
        crate::sentences::emit_sound(
            &game.sentences,
            eng,
            other,
            CHAN_STATIC,
            "!HEV_A1",
            volume,
            ATTN_NORM,
            0,
            pitch,
        );
    }
    true
}

/// A player the 15 health (or the map's `health` of the kit) heals takes the kit, with the
/// ItemPickup message and the sound. The kit's own respawn test reads the rule as a bool, and both
/// GR_ITEM_RESPAWN_YES and GR_ITEM_RESPAWN_NO are nonzero, so it always calls Respawn. ItemTouch
/// then respawns or removes it again.
fn healthkit_touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(p) = players.get_mut(&other) else {
        return false;
    };
    let health = match eng.ent(ent).map_or(0.0, |v| v.health) {
        0.0 => HEALTHKIT_CAPACITY,
        health => health,
    };
    if !take_health(eng, p, other, health, DMG_GENERIC, hooks) {
        return false;
    }
    item_pickup(eng, ids, other, ent);
    eng.emit_sound(
        other,
        CHAN_ITEM,
        "items/smallmedkit1.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    respawn(hooks, game, eng, ent);
    true
}

#[cfg(test)]
mod tests;
