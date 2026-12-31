//! The weaponbox: the entity a dropped weapon, or a dead player's weapons, lie in on the ground
//! (CWeaponBox), with the drop of a player's item (DropPlayerItem, DropPrimary), the pack of a dead
//! player's items (PackDeadPlayerItems) and the removal at the round's end (RemoveGuns).
//!
//! A box is a `GameState::weaponboxes` row keyed by its edict. Its packed weapons are weapon edicts
//! linked through `Weapon::next`, as the player's are, so a box's slots are the lists the original
//! keeps in `m_rgpPlayerItems`. A box is taken out of the table while one of its functions runs on
//! it, then put back until the engine's FL_KILLME pass frees it.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::bots::body::wants_weapon;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, EF_NODRAW, FL_ONGROUND, MOVETYPE_NONE, MOVETYPE_TOSS, PITCH_NORM,
    SF_NORESPAWN, SOLID_NOT, SOLID_TRIGGER, VOL_NORM,
};
use crate::questions;
use crate::restrict;
use crate::FL_DORMANT;

/// SVC_DIRECTOR and DRC_CMD_EVENT.
const SVC_DIRECTOR: u8 = 51;
const DRC_CMD_EVENT: u8 = 2;
use crate::buy;
use crate::decal::coord;
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::fire;
use crate::kind::Kind;
use crate::multiplay::Rules;
use crate::pathtrack::along;
use crate::player::anim::forward_of;
use crate::player::hint::{self, DHF_BOMB_RETRIEVED};
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::signals;
use crate::player::{is_dead, Ids, Msg, Player, Team};
use crate::weapons::ammo::give_ammo;
use crate::weapons::base::{self, Think};
use crate::weapons::c4::{set_progress_bar_time, BOMB_FLAG_DROPPED};
use crate::weapons::info::ITEM_FLAG_EXHAUSTIBLE;
use crate::weapons::inventory;
use crate::weapons::{WeaponId, MAX_AMMO_SLOTS};

/// MAX_ITEM_TYPES: the slots a player or a box holds.
pub(crate) const MAX_ITEM_TYPES: usize = 6;

/// PRIMARY_WEAPON_SLOT (`slot_of` is the original's 1-based `iItemSlot`).
const PRIMARY_SLOT: usize = 1;
/// PISTOL_SLOT.
const PISTOL_SLOT: usize = 2;
/// KNIFE_SLOT.
const KNIFE_SLOT: usize = 3;
/// GRENADE_SLOT.
const GRENADE_SLOT: usize = 4;

/// How long a weaponbox or a dropped shield lies on the ground.
pub(crate) fn item_kill_delay(eng: &dyn EngineApi) -> f32 {
    eng.cvar_get_float(CvarRef::Name("mp_item_staytime"))
}

/// The packed items and ammo of one weaponbox (CWeaponBox's `m_rgpPlayerItems`, `m_rgiszAmmo` and
/// `m_rgAmmo`). The ammo table is indexed as the original's, from 1, so slot 0 stays empty.
#[derive(Clone)]
pub(crate) struct WeaponBox {
    items: [Option<u16>; MAX_ITEM_TYPES],
    ammo: [Option<(&'static str, i32)>; MAX_AMMO_SLOTS],
    /// m_cAmmoTypes: every non-entvars KeyValue, including an invalid ammo name.
    ammo_types: usize,
    /// m_bIsBomb: a dropped C4 sends its location every second rather than expiring.
    is_bomb: bool,
}

impl WeaponBox {
    /// The first weapon in the box, for plugins.
    pub(crate) fn first_item(&self) -> Option<u16> {
        self.items.iter().find_map(|i| *i)
    }
    /// The empty box, as CBaseEntity::Create leaves a weaponbox's constructor.
    pub(crate) fn new() -> Self {
        Self {
            items: [None; MAX_ITEM_TYPES],
            ammo: [None; MAX_AMMO_SLOTS],
            ammo_types: 0,
            is_bomb: false,
        }
    }

    /// , which compares the class of each packed weapon in the slot of `id`.
    fn has_weapon(
        &self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        game: &GameState,
        item: u16,
        id: WeaponId,
    ) -> bool {
        let mut cur = self.items[questions::item_slot(hooks, eng, game, item, id)];
        while let Some(held) = cur {
            let Some(row) = game.weapons.get(held) else {
                return false;
            };
            if row.id == id {
                return true;
            }
            cur = row.next;
        }
        false
    }

    fn get_ammo_index(&self, name: &str) -> i32 {
        self.ammo
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(i, slot)| match slot {
                Some((held, _)) if held.eq_ignore_ascii_case(name) => Some(i as i32),
                _ => None,
            })
            .unwrap_or(-1)
    }

    /// Adds `count` of `name` up to `max`. The result is the ammo slot, or -1 when the name is
    /// full. The table's full case is the original's "out of named ammo slots" alert.
    fn give_ammo(&mut self, name: &'static str, count: i32, max: i32) -> i32 {
        let mut i = 1;
        while i < MAX_AMMO_SLOTS {
            let Some((held, amount)) = self.ammo[i] else {
                break;
            };
            if held.eq_ignore_ascii_case(name) {
                let add = count.min(max - amount);
                if count == 0 || add > 0 {
                    self.ammo[i] = Some((held, amount + add));
                    return i as i32;
                }
                return -1;
            }
            i += 1;
        }
        if i < MAX_AMMO_SLOTS {
            self.ammo[i] = Some((name, count));
            return i as i32;
        }
        i as i32
    }

    /// Each non-entvars key is packed with Q_atoi's value, then consumes one of the weaponbox's
    /// ammo-type slots. An unrecognized name still consumes the slot.
    fn key_value(&mut self, registry: &crate::weapons::Registry, key: &str, value: &str) {
        if self.ammo_types >= MAX_AMMO_SLOTS {
            return;
        }
        if let Some(name) = registry.ammo_name(key) {
            self.pack_ammo(registry, name, atoi(value));
        }
        self.ammo_types += 1;
    }

    /// , which packs `count` of `name` when the name has a carry limit and the count is
    /// positive.
    fn pack_ammo(&mut self, registry: &crate::weapons::Registry, name: &'static str, count: i32) {
        let max = registry.max_ammo_carry(name);
        if max != -1 && count > 0 {
            self.give_ammo(name, count, max);
        }
    }

    /// , true when no item and no ammo is left.
    #[allow(dead_code)] // The original never calls it either.
    fn is_empty(&self) -> bool {
        self.items.iter().all(Option::is_none) && self.ammo.iter().all(Option::is_none)
    }
}

/// The map entity starts as a toss trigger with an empty hull and the weaponbox model. Its
/// class KeyValues have already passed EntvarsKeyvalue, so only the remaining keys are ammo.
pub(crate) fn weaponbox_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    crate::weapons::precache::precache_weaponbox(eng);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
    }
    set_object_collision_box(eng, ent);
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    eng.set_model(ent, "models/w_weaponbox.mdl");
    game.set_kind(ent, Kind::WeaponBox);
    game.weaponboxes.insert(ent, WeaponBox::new());
    for (key, value) in keys {
        if !crate::entvars::is_entvars_key(key) {
            if let Some(bx) = game.weaponboxes.get_mut(&ent) {
                bx.key_value(&game.registry, key, value);
            }
        }
    }
    true
}

/// The weapon model a dropped or packed item lies as. The default case, an ALERT and no model,
/// is reached by no item.
pub(crate) fn cs_model_name(id: WeaponId) -> Option<&'static str> {
    Some(match id {
        WeaponId::P228 => "models/w_p228.mdl",
        WeaponId::Scout => "models/w_scout.mdl",
        WeaponId::HeGrenade => "models/w_hegrenade.mdl",
        WeaponId::Xm1014 => "models/w_xm1014.mdl",
        WeaponId::C4 => "models/w_backpack.mdl",
        WeaponId::Mac10 => "models/w_mac10.mdl",
        WeaponId::Aug => "models/w_aug.mdl",
        WeaponId::SmokeGrenade => "models/w_smokegrenade.mdl",
        WeaponId::Elite => "models/w_elite.mdl",
        WeaponId::FiveSeven => "models/w_fiveseven.mdl",
        WeaponId::Ump45 => "models/w_ump45.mdl",
        WeaponId::Sg550 => "models/w_sg550.mdl",
        WeaponId::Galil => "models/w_galil.mdl",
        WeaponId::Famas => "models/w_famas.mdl",
        WeaponId::Usp => "models/w_usp.mdl",
        WeaponId::Glock18 => "models/w_glock18.mdl",
        WeaponId::Awp => "models/w_awp.mdl",
        WeaponId::Mp5n => "models/w_mp5.mdl",
        WeaponId::M249 => "models/w_m249.mdl",
        WeaponId::M3 => "models/w_m3.mdl",
        WeaponId::M4a1 => "models/w_m4a1.mdl",
        WeaponId::Tmp => "models/w_tmp.mdl",
        WeaponId::G3sg1 => "models/w_g3sg1.mdl",
        WeaponId::Flashbang => "models/w_flashbang.mdl",
        WeaponId::Deagle => "models/w_deagle.mdl",
        WeaponId::Sg552 => "models/w_sg552.mdl",
        WeaponId::Ak47 => "models/w_ak47.mdl",
        WeaponId::Knife => "models/w_knife.mdl",
        WeaponId::P90 => "models/w_p90.mdl",
        _ => return None,
    })
}

/// The weapon leaves its holder (holstered first if it is the active one) and joins the box's
/// slot list at the front. It keeps no touch or think, and it is no longer drawn.
#[allow(clippy::too_many_arguments)]
fn pack_weapon(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    bx: &mut WeaponBox,
    box_ent: u16,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    if bx.has_weapon(hooks, eng, game, item, id) {
        return false;
    }
    let holder = game.weapons.get(item).and_then(|w| w.owner);
    if let Some(holder) = holder {
        if let Some(player) = players.get_mut(&holder) {
            if player.active == Some(item) {
                base::holster_active(game, eng, rules, holder, player, hooks);
            }
            if !inventory::remove_player_item(game, eng, rules, holder, player, item, hooks) {
                return false;
            }
        }
    }
    let slot = questions::item_slot(hooks, eng, game, item, id);
    let next = bx.items[slot];
    if let Some(row) = game.weapons.get_mut(item) {
        row.next = next;
        row.owner = None;
        row.think = Think::None;
        row.touch = false;
    }
    bx.items[slot] = Some(item);
    if let Some(v) = eng.ent_mut(item) {
        v.spawnflags |= SF_NORESPAWN;
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_NOT;
        v.effects = EF_NODRAW;
        v.modelindex = 0;
        v.model = String::new();
        v.owner = Some(box_ent);
        v.nextthink = 0.0;
    }
    true
}

/// Every packed weapon removes itself in a tenth of a second, then the box is removed.
fn kill(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    box_ent: u16,
    bx: WeaponBox,
) {
    for head in bx.items {
        let mut cur = head;
        while let Some(item) = cur {
            cur = game.weapons.get(item).and_then(|w| w.next);
            base::drop_item(game, eng, hooks, item);
        }
    }
    fire::util_remove(game, eng, box_ent);
}

/// The think of a weaponbox: its Kill, or BombThink for a dropped C4.
pub(crate) fn think(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
) {
    if game.weaponboxes.get(&ent).is_some_and(|bx| bx.is_bomb) {
        bomb_think(game, eng, ids, players, hooks, ent);
    } else if let Some(bx) = game.weaponboxes.get(&ent).cloned() {
        kill(game, eng, hooks, ent, bx);
    }
}

/// A dropped bomb sends its location to every alive, non-dormant Terrorist and thinks again a
/// second later. It has no kill-delay think while it is the loose bomb.
fn bomb_think(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
) {
    if !game.weaponboxes.get(&ent).is_some_and(|bx| bx.is_bomb) {
        return;
    }
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let mut body = Vec::with_capacity(7);
    for axis in origin {
        body.extend_from_slice(&coord(axis));
    }
    body.push(BOMB_FLAG_DROPPED);
    for (&player_ent, player) in players {
        if crate::questions::asked_player(hooks, eng, player_ent)
            && player.team == Some(Team::Terrorist)
            && !eng
                .ent(player_ent)
                .is_some_and(|v| v.flags & FL_DORMANT != 0)
            && !is_dead(eng, player_ent)
        {
            eng.message(MsgDest::One(player_ent), ids.get(Msg::BombDrop), &body);
        }
    }
    let nextthink = eng.time() + 1.0;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = nextthink;
    }
}

/// The absolute box is the origin, 16 across and 16 up.
fn set_object_collision_box(eng: &mut dyn EngineApi, ent: u16) {
    eng.set_object_box(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
}

/// A box is made for `item` at `origin`. The owner's ammo of the item moves into it when the
/// item is exhaustible or `pack_ammo` is set. No weapon has a second ammo. The box is removed
/// after `life` seconds. The model is the item's world model, which replaces the weaponbox's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_weapon_box(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    owner: Option<u16>,
    item: u16,
    model: &str,
    origin: [f32; 3],
    angles: [f32; 3],
    velocity: [f32; 3],
    life: f32,
    pack_ammo: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.create_weapon_box.dispatch(
        &mut (),
        eng,
        item,
        owner,
        model,
        origin,
        angles,
        velocity,
        life,
        pack_ammo,
        |_, eng, item, owner, model, origin, angles, velocity, life, pack_ammo| {
            create_weapon_box_port(
                game, eng, rules, players, owner, item, model, origin, angles, velocity, life,
                pack_ammo, hooks,
            )
        },
    )
}

/// The body of create_weapon_box, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn create_weapon_box_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    owner: Option<u16>,
    item: u16,
    model: &str,
    origin: [f32; 3],
    angles: [f32; 3],
    velocity: [f32; 3],
    life: f32,
    pack_ammo: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let e = eng.create_entity()?;
    let next = eng.time() + life;
    // CBaseEntity::Create, then CWeaponBox::Spawn.
    if let Some(v) = eng.ent_mut(e) {
        v.classname = "weaponbox".to_string();
        v.origin = origin;
        // The box does not tilt.
        v.angles = [0.0, angles[1], 0.0];
        v.owner = owner;
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
        v.velocity = velocity;
        v.nextthink = next;
    }
    questions::object_collision_box(hooks, eng, e, set_object_collision_box);
    eng.set_size(e, [0.0; 3], [0.0; 3]);
    eng.set_model(e, "models/w_weaponbox.mdl");
    game.set_kind(e, Kind::WeaponBox);
    let mut bx = WeaponBox::new();
    pack_weapon(game, eng, rules, players, &mut bx, e, item, hooks);

    if let Some(owner) = owner {
        let info = game
            .weapons
            .get(item)
            .and_then(|w| game.registry.info(w.id));
        if let Some(info) = info {
            let exhaustible = info.flags & ITEM_FLAG_EXHAUSTIBLE == ITEM_FLAG_EXHAUSTIBLE;
            if let (Some(name), Some(player)) = (info.ammo1, players.get_mut(&owner)) {
                if exhaustible || pack_ammo {
                    let index = questions::primary_ammo_index(hooks, eng, game, item);
                    if index >= 0 {
                        let count = std::mem::take(&mut player.ammo[index as usize]);
                        bx.give_ammo(name, count, info.max_ammo1);
                    }
                }
            }
            // No weapon has a second ammo to pack, so a slot that is named is only emptied.
            let secondary = questions::secondary_ammo_index(hooks, eng, game, item);
            if let Some(player) = players.get_mut(&owner) {
                let slot = usize::try_from(secondary).ok();
                if let Some(count) = slot.and_then(|i| player.ammo.get_mut(i)) {
                    if exhaustible || pack_ammo {
                        *count = 0;
                    }
                }
            }
        }
    }
    game.weaponboxes.insert(e, bx);
    weaponbox_set_model(eng, e, model, hooks);
    Some(e)
}

/// The box takes `model`. A handler's model that was never precached would stop the server, so
/// it is refused and the box keeps the weaponbox model.
fn weaponbox_set_model(
    eng: &mut dyn EngineApi,
    ent: u16,
    model: &str,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .weaponbox_set_model
        .dispatch(&mut (), eng, ent, model, |_, eng, a_box, a_model| {
            if a_model == model || eng.model_index(a_model) != 0 {
                eng.set_model(a_box, a_model);
            }
        })
}

/// The item's box is made where the player stands, with the player's velocity at three
/// quarters and the item's kill delay.
#[allow(clippy::too_many_arguments)]
fn pack_player_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    item: u16,
    pack_ammo: bool,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let id = game.weapons.get(item)?.id;
    let model = cs_model_name(id)?;
    let v = eng.ent(ent)?;
    let (origin, angles) = (v.origin, v.angles);
    let velocity = v.velocity.map(|c| c * 0.75);
    let life = item_kill_delay(eng);
    create_weapon_box(
        game,
        eng,
        rules,
        players,
        Some(ent),
        item,
        model,
        origin,
        angles,
        velocity,
        life,
        pack_ammo,
        hooks,
    )
}

/// A grenade that the player holds and is not throwing gets its own box with its ammo. An HE
/// grenade lies to one side of the player and a smoke grenade to the other. The yaw is in degrees,
/// and the original takes its cosine as if it were radians.
fn pack_player_nade(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(row) = game.weapons.get(item).copied() else {
        return;
    };
    let ammo = questions::primary_ammo_index(hooks, eng, game, item);
    let (id, slot) = (row.id, ammo.max(0) as usize);
    let held = players.get(&ent).map_or(0, |p| p.ammo[slot]);
    if row.start_throw != 0.0 || held <= 0 {
        return;
    }
    let (Some(model), Some(v)) = (cs_model_name(id), eng.ent(ent)) else {
        return;
    };
    let offset = match id {
        WeaponId::HeGrenade => 14.0,
        WeaponId::SmokeGrenade => -14.0,
        _ => 0.0,
    };
    let (sin, cos) = gs_bsp::libm::sincosf(v.angles[1]);
    let origin = along(v.origin, [f64::from(cos), f64::from(sin), 0.0], offset);
    let angles = [0.0, v.angles[1] + 45.0, v.angles[2]];
    let velocity = v.velocity.map(|c| c * 0.75);
    let life = item_kill_delay(eng);
    create_weapon_box(
        game,
        eng,
        rules,
        players,
        Some(ent),
        item,
        model,
        origin,
        angles,
        velocity,
        life,
        true,
        hooks,
    );
}

/// CanDrop of the held `item` of kind `id`, through its chain.
fn item_can_drop(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    item: u16,
    id: WeaponId,
) -> bool {
    hooks
        .item_can_drop
        .dispatch(&mut (), eng, item, |_, _, _| can_drop(id))
}

/// The four overrides that refuse it are the flashbang, the HE grenade, the knife and the smoke
/// grenade.
pub(crate) fn can_drop(id: WeaponId) -> bool {
    !matches!(
        id,
        WeaponId::Flashbang | WeaponId::HeGrenade | WeaponId::Knife | WeaponId::SmokeGrenade
    )
}

/// for the player `ent` whose `current` item is leaving. The heaviest other item that can deploy is
/// chosen, and it is switched to, even when `current` was not the active item. CanHolster is TRUE
/// for every item.
#[allow(clippy::too_many_arguments)]
pub(crate) fn get_next_best_weapon(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    current: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks.get_next_best_weapon.dispatch(
        &mut (),
        eng,
        ent,
        current,
        |_, eng, a_player, a_current| {
            get_next_best_weapon_port(game, eng, rules, a_player, player, a_current, hooks)
        },
    )
}

/// The body of get_next_best_weapon, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn get_next_best_weapon_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    current: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    // The CanHolster test.
    if game.weapons.get(current).is_some() && !base::can_holster(eng, hooks, current) {
        return false;
    }
    let under_water = eng.ent(ent).is_some_and(|v| v.waterlevel == 3);
    let mut best_weight = -1;
    let mut best = None;
    for head in player.items {
        let mut cur = head;
        while let Some(check) = cur {
            let Some(row) = game.weapons.get(check) else {
                break;
            };
            let weight = game.registry.info(row.id).map_or(0, |info| info.weight);
            let flags = base::item_flags(&game.registry, row.id);
            let wet = under_water && flags & base::ITEM_FLAG_NOFIREUNDERWATER != 0;
            let better = weight > best_weight && check != current && !wet;
            if better && base::can_deploy(game, eng, player, check, hooks) {
                best_weight = weight;
                best = Some(check);
            }
            cur = row.next;
        }
    }
    let Some(best) = best else {
        return false;
    };
    inventory::switch_weapon(game, eng, rules, ent, player, best, hooks);
    true
}

/// The C4 branch of CWeaponBox::Touch: a Terrorist takes the bomb. The hint or the "#Got_bomb" line
/// tells him, the bomb is no longer on the ground, the director shows the pickup, the body and icon
/// follow, and every other living Terrorist is told who took it and gets BombPickup. False when the
/// toucher is no Terrorist, which ends the Touch.
fn take_bomb(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    other: u16,
    box_ent: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(player) = players.get_mut(&other) else {
        return false;
    };
    if player.team != Some(Team::Terrorist) {
        return false;
    }
    if player.show_hints && player.display_history & DHF_BOMB_RETRIEVED == 0 {
        player.display_history |= DHF_BOMB_RETRIEVED;
        hint::hint_message(hooks, eng, other, player, "#Hint_you_have_the_bomb");
    } else {
        hud::client_print(eng, ids, other, HUD_PRINTCENTER, "#Got_bomb");
    }
    // The Got_The_Bomb log line, with the team always TERRORIST.
    let name = players.get(&other).map_or("", |p| p.netname.as_str());
    let who = crate::log_name_id(eng, other, name);
    crate::util_log_printf(
        eng,
        format!("\"{who}<TERRORIST>\" triggered \"Got_The_Bomb\"\n"),
    );
    rules.bomb_dropped = false;
    // The DRC_CMD_EVENT with the event 6, to the spectators.
    let mut director = vec![9, DRC_CMD_EVENT];
    director.extend_from_slice(&(other as i16).to_le_bytes());
    director.extend_from_slice(&(box_ent as i16).to_le_bytes());
    director.extend_from_slice(&6i32.to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &director);
    let name = {
        let Some(player) = players.get_mut(&other) else {
            return false;
        };
        player.has_c4 = true;
        player.netname.clone()
    };
    if let Some(v) = eng.ent_mut(other) {
        v.body = 1;
    }
    signals::set_bomb_icon_in(eng, ids, players, other, false, hooks);
    let present: Vec<u16> = players.keys().copied().collect();
    for ent in present {
        if !crate::questions::asked_player(hooks, eng, ent)
            || eng.ent(ent).is_some_and(|v| v.flags & FL_DORMANT != 0)
            || is_dead(eng, ent)
            || players.get(&ent).and_then(|p| p.team) != Some(Team::Terrorist)
        {
            continue;
        }
        if ent != other {
            buy::print_center(eng, ids, ent, "#Game_bomb_pickup", &[&name]);
        }
        eng.message(MsgDest::One(ent), ids.get(Msg::BombPickup), &[]);
    }
    true
}

/// The named item (or the active one when `name` is empty) is dropped: it leaves the player, the
/// next best weapon is switched to, and a weaponbox is made in front of the player that throws it.
/// The result is the box, or None when nothing was dropped. A VIP refuses the drop with a center
/// print. With no name and a shield, the shield is dropped instead. The C4 branch is
/// `bomb_dropped`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_player_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    name: &str,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks
        .drop_player_item
        .dispatch(&mut (), eng, ent, name, |_, eng, a_player, a_name| {
            drop_player_item_port(game, eng, ids, rules, players, a_player, a_name, hooks)
        })
}

/// The body of drop_player_item, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn drop_player_item_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    name: &str,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    if players.get(&ent).is_some_and(|p| p.is_vip) {
        hud::client_print(eng, ids, ent, HUD_PRINTCENTER, "#Weapon_Cannot_Be_Dropped");
        return None;
    }
    // A player with no name to drop and a shield drops the shield instead.
    if name.is_empty() && players.get(&ent).is_some_and(Player::has_shield) {
        crate::player::shield::drop_shield(game, eng, rules, players, ent, true, hooks);
        return None;
    }
    let weapon = {
        let player = players.get(&ent)?;
        if name.is_empty() {
            player.active
        } else {
            // The first item of the slot lists with that class.
            player.items.iter().find_map(|head| {
                let mut cur = *head;
                while let Some(item) = cur {
                    let row = game.weapons.get(item)?;
                    if game
                        .registry
                        .info(row.id)
                        .is_some_and(|info| info.name == name)
                    {
                        return Some(item);
                    }
                    cur = row.next;
                }
                None
            })
        }
    };
    let weapon = weapon?;
    let id = game.weapons.get(weapon)?.id;
    if !item_can_drop(eng, hooks, weapon, id) {
        hud::client_print(eng, ids, ent, HUD_PRINTCENTER, "#Weapon_Cannot_Be_Dropped");
        return None;
    }
    // The item comes off the HUD.
    if let Some(v) = eng.ent_mut(ent) {
        v.weapons &= !(1 << (id as u8));
    }
    {
        let player = players.get_mut(&ent)?;
        inventory::hide_empty_hud(eng, ent, player);
        get_next_best_weapon(game, eng, rules, ent, player, weapon, hooks);
    }
    // UTIL_MakeVectors(pev->angles): the throw is along the player's angles.
    let v = eng.ent(ent)?;
    let (origin, angles) = (v.origin, v.angles);
    let forward = forward_of(angles);
    let box_origin = along(origin, forward.map(f64::from), 10.0);
    // v_forward * 300 + v_forward * 100, rounded once.
    let velocity = forward.map(|c| (f64::from(c) * 400.0) as f32);
    if id == WeaponId::C4 {
        bomb_dropped(eng, ids, rules, players, ent, hooks);
    }
    let model = cs_model_name(id)?;
    let pack_ammo = eng.cvar_get_float(CvarRef::Name("mp_ammodrop")) >= 2.0;
    let life = item_kill_delay(eng);
    let bx = create_weapon_box(
        game,
        eng,
        rules,
        players,
        Some(ent),
        weapon,
        model,
        box_origin,
        angles,
        velocity,
        life,
        pack_ammo,
        hooks,
    );
    if let Some(player) = players.get_mut(&ent).filter(|_| bx.is_some()) {
        if player.items[PRIMARY_SLOT].is_none() && !player.has_shield() {
            player.has_primary = false;
        }
    }
    if id == WeaponId::C4 {
        if let Some(box_ent) = bx {
            if let Some(box_row) = game.weaponboxes.get_mut(&box_ent) {
                box_row.is_bomb = true;
            }
            let nextthink = eng.time() + 1.0;
            if let Some(v) = eng.ent_mut(box_ent) {
                v.nextthink = nextthink;
            }
            // tell the bots about the dropped bomb
            game.bots.set_loose_bomb(eng, Some(box_ent));
        }
    }
    bx
}

/// The C4 branch of DropPlayerItem: the carrier loses the bomb and its body and icon, and when no
/// round restart is due the bomb is on the ground (m_bBombDropped), every living Terrorist gets the
/// drop message and the bomb's place. The Dropped_The_Bomb log line comes first, with the team
/// always TERRORIST.
fn bomb_dropped(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if let Some(player) = players.get_mut(&ent) {
        player.has_c4 = false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    signals::set_bomb_icon_in(eng, ids, players, ent, false, hooks);
    set_progress_bar_time(eng, players, ids, ent, 0);
    if rules.round_restart_pending() {
        return;
    }
    let name = players.get(&ent).map_or("", |p| p.netname.as_str());
    let who = crate::log_name_id(eng, ent, name);
    crate::util_log_printf(
        eng,
        format!("\"{who}<TERRORIST>\" triggered \"Dropped_The_Bomb\"\n"),
    );
    rules.bomb_dropped = true;
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let name = players
        .get(&ent)
        .map(|p| p.netname.clone())
        .unwrap_or_default();
    let mut body = Vec::with_capacity(7);
    for axis in origin {
        body.extend_from_slice(&coord(axis));
    }
    body.push(BOMB_FLAG_DROPPED);
    let mut terrorists = Vec::new();
    for (&other, p) in players.iter() {
        if crate::questions::asked_player(hooks, eng, other)
            && !eng.ent(other).is_some_and(|v| v.flags & FL_DORMANT != 0)
            && !is_dead(eng, other)
            && p.team == Some(Team::Terrorist)
        {
            terrorists.push(other);
        }
    }
    for other in terrorists {
        buy::print_center(eng, ids, other, "#Game_bomb_drop", &[&name]);
        eng.message(MsgDest::One(other), ids.get(Msg::BombDrop), &body);
    }
}

/// A shield owner drops the shield (DropShield), else every primary weapon is dropped.
pub(crate) fn drop_primary(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    // The shield is the primary weapon of a player who has one.
    if players.get(&ent).is_some_and(Player::has_shield) {
        crate::player::shield::drop_shield(game, eng, rules, players, ent, true, hooks);
        return;
    }
    drop_slot(game, eng, ids, rules, players, ent, PRIMARY_SLOT, hooks);
}

/// A raised shield is lowered by the held item's SecondaryAttack and m_bShieldDrawn is cleared,
/// then every pistol is dropped.
pub(crate) fn drop_secondary(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if let Some(player) = players.get_mut(&ent) {
        if player.has_shield() {
            if let Some(item) = player.active {
                if player.is_protected_by_shield() {
                    crate::weapons::base::shield_secondary_attack(
                        game, eng, rules, ent, player, item, hooks,
                    );
                }
            }
            player.shield_drawn = false;
        }
    }
    drop_slot(game, eng, ids, rules, players, ent, PISTOL_SLOT, hooks);
}

/// ForEachItem with DropPlayerItem as its function, as DropPrimary and DropSecondary call it: every
/// item of the slot is dropped by its class name.
#[allow(clippy::too_many_arguments)]
fn drop_slot(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    slot: usize,
    hooks: &gs_hooks::CombatHooks,
) {
    let mut cur = players.get(&ent).and_then(|p| p.items[slot]);
    while let Some(row) = cur.and_then(|item| game.weapons.get(item)) {
        cur = row.next;
        if let Some(info) = game.registry.info(row.id) {
            drop_player_item(game, eng, ids, rules, players, ent, info.name, hooks);
        }
    }
}

/// The guns that a dead player leaves, GR_PLR_DROP_GUN_*.
#[derive(Clone, Copy, PartialEq)]
enum GunDrop {
    All,
    Active,
    Best,
    No,
    /// A code the original switch does not know: the shield is dropped and nothing is packed.
    Other,
}

/// DeadPlayerWeapons under its chain, whose result is the GR_PLR_DROP_GUN_* number.
fn dead_player_weapons(
    eng: &mut dyn EngineApi,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) -> GunDrop {
    let code = hooks
        .dead_player_weapons
        .dispatch(&mut (), eng, ent, |_, eng, _| dead_player_weapons_port(eng));
    match code {
        DROP_GUN_ALL => GunDrop::All,
        DROP_GUN_ACTIVE => GunDrop::Active,
        DROP_GUN_BEST => GunDrop::Best,
        DROP_GUN_NO => GunDrop::No,
        _ => GunDrop::Other,
    }
}

const DROP_GUN_ALL: i32 = 7;
const DROP_GUN_ACTIVE: i32 = 8;
const DROP_GUN_NO: i32 = 9;
const DROP_GUN_BEST: i32 = 13;

fn dead_player_weapons_port(eng: &dyn EngineApi) -> i32 {
    match eng.cvar_get_float(CvarRef::Name("mp_weapondrop")) as i32 {
        3 => DROP_GUN_ALL,
        2 => DROP_GUN_ACTIVE,
        1 => DROP_GUN_BEST,
        _ => DROP_GUN_NO,
    }
}

/// Whether the dead player's ammo goes into the boxes of his guns.
fn dead_player_ammo(eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Name("mp_ammodrop")) != 0.0
}

/// mp_weapondrop chooses the guns that the player leaves, each in its box, mp_ammodrop whether
/// their ammo goes with them, and mp_nadedrops the grenades: 1 one of them, 2 all kinds. A
/// shield is dropped, and then no gun is, unless all are. Last, RemoveAllItems(TRUE).
pub(crate) fn pack_dead_player_items(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let drop = dead_player_weapons(eng, ent, actors.hooks);
    if drop != GunDrop::No {
        let pack_ammo = dead_player_ammo(eng);
        pack_guns_and_nades(game, actors, eng, ent, drop, pack_ammo);
    }
    inventory::remove_all_items(game, actors, eng, ent, true);
}

/// The part of PackDeadPlayerItems that makes the boxes.
fn pack_guns_and_nades(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    mut drop: GunDrop,
    pack_ammo: bool,
) {
    let players = &mut *actors.players;
    let mut skip_guns = false;
    if players.get(&ent).is_some_and(Player::has_shield) {
        crate::player::shield::drop_shield(
            game,
            eng,
            actors.rules,
            players,
            ent,
            true,
            actors.hooks,
        );
        skip_guns = drop != GunDrop::All;
    }
    if drop == GunDrop::Other {
        return;
    }
    let Some(player) = players.get(&ent) else {
        return;
    };
    let items = player.items;
    let nade_drops = eng.cvar_get_float(CvarRef::Name("mp_nadedrops")) as i32;
    let mut best = None;
    if drop == GunDrop::Active {
        let active = player.active.filter(|_| !skip_guns);
        best = active.filter(|&item| {
            let id = game.weapons.get(item).map(|w| w.id);
            id.is_some_and(|id| {
                item_can_drop(eng, actors.hooks, item, id)
                    && questions::item_slot(actors.hooks, eng, game, item, id) < KNIFE_SLOT
            })
        });
        if nade_drops < 1 {
            if let Some(item) = best {
                pack_player_item(
                    game,
                    eng,
                    actors.rules,
                    players,
                    ent,
                    item,
                    pack_ammo,
                    actors.hooks,
                );
            }
            return;
        }
        // The loop below finds the grenades and no gun.
        drop = GunDrop::All;
        skip_guns = true;
    }
    let mut best_weight = 0;
    let mut guns_packed = 0;
    for head in items {
        let mut cur = head;
        while let Some(item) = cur {
            let Some((id, next)) = game.weapons.get(item).map(|w| (w.id, w.next)) else {
                break;
            };
            let slot = questions::item_slot(actors.hooks, eng, game, item, id);
            if slot < KNIFE_SLOT && !skip_guns {
                if item_can_drop(eng, actors.hooks, item, id) && drop == GunDrop::All {
                    if let Some(bx) = pack_player_item(
                        game,
                        eng,
                        actors.rules,
                        players,
                        ent,
                        item,
                        pack_ammo,
                        actors.hooks,
                    ) {
                        // Each gun flies a little faster than the one before.
                        let faster = (1.0 + f64::from(guns_packed) * 0.2) as f32;
                        if let Some(v) = eng.ent_mut(bx) {
                            v.velocity = v.velocity.map(|c| c * faster);
                        }
                        guns_packed += 1;
                    }
                    cur = next;
                    continue;
                }
                let weight = game.registry.info(id).map_or(0, |info| info.weight);
                if item_can_drop(eng, actors.hooks, item, id) && weight > best_weight {
                    best_weight = weight;
                    best = Some(item);
                }
            } else if slot == GRENADE_SLOT && matches!(nade_drops, 1 | 2) {
                pack_player_nade(game, eng, actors.rules, players, ent, item, actors.hooks);
                if nade_drops == 2 {
                    cur = next;
                    continue;
                }
                // At 1 the original goes on from the packed grenade, which is in its box now, so
                // the other grenades stay.
            }
            cur = game.weapons.get(item).and_then(|w| w.next);
        }
    }
    if let Some(item) = best {
        pack_player_item(
            game,
            eng,
            actors.rules,
            players,
            ent,
            item,
            pack_ammo,
            actors.hooks,
        );
    }
}

/// Every weaponbox is killed, in index order (the Kill of each box). Then every weapon_shield, in
/// index order as FIND_ENTITY_BY_CLASSNAME walks them, removes itself 0.1 s later (its think is
/// SUB_Remove).
pub(crate) fn remove_guns(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .remove_guns
        .dispatch(&mut (), eng, |_, eng| remove_guns_port(game, eng, hooks))
}

/// The body of remove_guns, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn remove_guns_port(game: &mut GameState, eng: &mut dyn EngineApi, hooks: &gs_hooks::CombatHooks) {
    let boxes: Vec<u16> = game.weaponboxes.keys().copied().collect();
    for ent in boxes {
        if let Some(bx) = game.weaponboxes.get(&ent).cloned() {
            kill(game, eng, hooks, ent, bx);
        }
    }
    let shields: Vec<u16> = game.shields.keys().copied().collect();
    let now = eng.time();
    for ent in shields {
        if let Some(v) = eng.ent_mut(ent) {
            // gpGlobals->time + 0.1 is a double sum, stored to the float nextthink.
            v.nextthink = (f64::from(now) + 0.1) as f32;
        }
    }
}

/// A player who has none of this grenade takes `item` itself, or a copy when the box has more
/// ammo than he can carry. Otherwise he fills up from the box, and the item goes when the box
/// has no more ammo. The result is whether the item left the box, and the item the player was
/// given.
#[allow(clippy::too_many_arguments)] // The original signature.
fn give_ammo_to_player(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    bx: &mut WeaponBox,
    other: u16,
    item: u16,
    current: i32,
    name: &'static str,
    max: i32,
    hooks: &gs_hooks::CombatHooks,
) -> (bool, Option<u16>) {
    if current >= max {
        return (false, None);
    }
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return (false, None);
    };
    let index = bx.get_ammo_index(name);
    let slot = index.max(0) as usize;
    let mut held = bx.ammo[slot].map_or(0, |(_, count)| count);
    let mut pickup = held.min(max - current);
    if index > 0 && pickup <= 0 {
        // current < max, so the box is out of ammo.
        base::drop_item(game, eng, hooks, item);
        return (true, None);
    }
    let has_none = current == 0
        && base::item_flags(&game.registry, id) & ITEM_FLAG_EXHAUSTIBLE != 0
        && eng
            .ent(other)
            .is_some_and(|v| v.weapons & (1 << (id as u8)) == 0);
    // The box has no ammo of the name, or it has no more than he can carry.
    if index <= 0 || (has_none && held <= max) {
        let given = players.get_mut(&other).is_some_and(|player| {
            inventory::add_player_item(game, eng, ids, rules, other, player, item, hooks)
        });
        if given {
            base::attach_to_player(game, eng, hooks, item, other);
        }
        return (true, given.then_some(item));
    }
    if has_none
        && inventory::give_copy_item(game, eng, ids, rules, players, other, item, hooks).is_some()
    {
        held -= 1;
        pickup -= 1;
    }
    let taken = players.get_mut(&other).is_some_and(|player| {
        let name = Some(name);
        give_ammo(
            &game.registry,
            eng,
            ids,
            other,
            player,
            pickup,
            name,
            max,
            hooks,
        ) != -1
    });
    if taken {
        held = (held - pickup).max(0);
        let sample = "items/9mmclip1.wav";
        eng.emit_sound(other, CHAN_ITEM, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
    }
    bx.ammo[slot] = Some((name, held));
    // The ammo is exhausted, so the weapon goes.
    if held <= 0 {
        base::drop_item(game, eng, hooks, item);
    }
    (held <= 0, None)
}

/// A living player on the ground takes what the box holds, slot by slot, and the box is removed
/// when all of it was taken. A held primary or pistol keeps its box's item (the empty branch), so
/// that box stays and gives no ammo. A grenade goes through GiveAmmoToPlayer. After the ammo is
/// given the new item may come into the hand. The VIP and shield-drawn refusals are ported. The
/// shield's other refusals are ported, and the C4 branch is `take_bomb`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    box_ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(mut bx) = game.weaponboxes.remove(&box_ent) else {
        return;
    };
    let remove = touch_box(
        game, eng, ids, rules, players, box_ent, &mut bx, other, hooks,
    );
    if remove {
        fire::util_remove(game, eng, box_ent);
    }
    game.weaponboxes.insert(box_ent, bx);
}

/// The body of Touch: true when the box is to be removed (bRemove).
#[allow(clippy::too_many_arguments)] // The original Touch's state, which the port keeps apart.
fn touch_box(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    box_ent: u16,
    bx: &mut WeaponBox,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !eng.ent(box_ent).is_some_and(|v| v.flags & FL_ONGROUND != 0) {
        return false;
    }
    if !crate::questions::asked_player(hooks, eng, other) {
        return false;
    }
    let alive = !is_dead(eng, other);
    if !crate::questions::is_alive(hooks, eng, other, alive) || !players.contains_key(&other) {
        return false;
    }
    // A VIP or a player with the shield drawn takes nothing.
    if players
        .get(&other)
        .is_some_and(|p| p.is_vip || p.shield_drawn)
    {
        return false;
    }
    let mut drops = false;
    hooks
        .on_touching_weapon
        .dispatch(&mut (), eng, other, box_ent, |_, eng, other, _| {
            drops = wants_weapon(game, players, eng, other, bx.items[PRIMARY_SLOT]);
        });
    if drops {
        drop_primary(game, eng, ids, rules, players, other, hooks);
    }
    let mut remove = true;
    let mut given = None;
    for slot in 0..MAX_ITEM_TYPES {
        let mut prev: Option<u16> = None;
        let mut cur = bx.items[slot];
        while let Some(item) = cur {
            let Some(row) = game.weapons.get(item) else {
                return false;
            };
            let next = row.next;
            let id = row.id;
            // A shielded player does not take an Elite.
            if id == WeaponId::Elite && players.get(&other).is_some_and(|p| p.owns_shield) {
                return false;
            }
            let is_bot = players
                .get(&other)
                .is_some_and(|p| crate::questions::asked_bot(hooks, eng, other, p));
            if is_bot && !game.bots.is_weapon_useable(eng, id as i32) {
                return false;
            }
            let kind = restrict::ITEM_TYPE_TOUCHED;
            if restrict::has_restrict_item(eng, other, id as i32, kind, hooks) {
                return false;
            }
            if id == WeaponId::C4 {
                if !take_bomb(eng, ids, rules, players, other, box_ent, hooks) {
                    return false;
                }
                game.bots.tell_bomb_pickup(hooks, eng, players, other);
            }
            let held = players.get(&other).and_then(|p| p.items[slot]).is_some();
            let shielded = players.get(&other).is_some_and(|p| p.owns_shield);
            // A shield holder keeps the primary box item too.
            let refused = if slot == PRIMARY_SLOT {
                held || shielded
            } else {
                slot == PISTOL_SLOT && held
            };
            if refused {
                // The empty branch: the item stays in the box.
                remove = false;
                prev = Some(item);
                cur = next;
                continue;
            }
            if slot == GRENADE_SLOT {
                let info = game.registry.info(id);
                let (name, max) = info.map_or((None, 0), |info| (info.ammo1, info.max_ammo1));
                let ammo_slot = row.primary_ammo.max(0) as usize;
                let have = players.get(&other).map_or(0, |p| p.ammo[ammo_slot]);
                let (taken, item) = match name {
                    Some(name) => give_ammo_to_player(
                        game, eng, ids, rules, players, bx, other, item, have, name, max, hooks,
                    ),
                    None => (false, None),
                };
                given = item.or(given);
                if taken {
                    unlink(game, bx, slot, prev, next);
                    cur = next;
                    continue;
                }
            } else {
                // AddPlayerItem, then AttachToPlayer.
                let added = match players.get_mut(&other) {
                    Some(player) => inventory::add_player_item(
                        game, eng, ids, rules, other, player, item, hooks,
                    ),
                    None => false,
                };
                if added {
                    base::attach_to_player(game, eng, hooks, item, other);
                    given = Some(item);
                }
                unlink(game, bx, slot, prev, next);
                cur = next;
                continue;
            }
            remove = false;
            prev = Some(item);
            cur = next;
        }
    }
    if remove {
        // Dole out the ammo, all of it, and clear the box's table.
        for slot in bx.ammo.iter_mut() {
            if let Some((name, count)) = slot.take() {
                if count > 0 {
                    if let Some(player) = players.get_mut(&other) {
                        give_ammo(
                            &game.registry,
                            eng,
                            ids,
                            other,
                            player,
                            count,
                            Some(name),
                            count,
                            hooks,
                        );
                    }
                }
            }
        }
    }
    if let Some(item) = given {
        eng.emit_sound(
            other,
            CHAN_ITEM,
            "items/gunpickup2.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        // A grenade cannot deploy before its ammo is there, so AddPlayerItem did not take it in
        // hand.
        if let Some(player) = players.get_mut(&other) {
            if player.active != Some(item)
                && inventory::should_switch_weapon(game, eng, other, player, item, hooks)
            {
                inventory::switch_weapon(game, eng, rules, other, player, item, hooks);
            }
        }
    }
    remove
}

/// Takes the item after `prev`, or the head, out of a slot of the box. `next` follows it.
fn unlink(
    game: &mut GameState,
    bx: &mut WeaponBox,
    slot: usize,
    prev: Option<u16>,
    next: Option<u16>,
) {
    match prev.and_then(|prev| game.weapons.get_mut(prev)) {
        Some(row) => row.next = next,
        None => bx.items[slot] = next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::usermsg::link;

    #[test]
    fn a_vip_cannot_drop_an_item() {
        let mut game = GameState::default();
        let mut eng = Double::new(8);
        let ids = link(&mut eng);
        let mut rules = Rules::default();
        let mut players = BTreeMap::from([(
            1,
            Player {
                is_vip: true,
                ..Player::default()
            },
        )]);

        assert_eq!(
            drop_player_item(
                &mut game,
                &mut eng,
                &ids,
                &mut rules,
                &mut players,
                1,
                "weapon_usp",
                &Default::default()
            ),
            None
        );
        assert!(eng.sent.iter().any(|(dest, kind, body)| {
            *dest == MsgDest::One(1)
                && *kind == ids.get(Msg::TextMsg)
                && body
                    .windows(b"#Weapon_Cannot_Be_Dropped\0".len())
                    .any(|w| w == b"#Weapon_Cannot_Be_Dropped\0")
        }));
    }

    /// The throw is `v_forward * 300 + v_forward * 100`, rounded once. Two rounded products give
    /// 397.645264 along x.
    #[test]
    fn a_dropped_weapon_is_thrown_with_one_rounding() {
        let mut game = GameState::default();
        let mut eng = Double::new(40);
        let ids = link(&mut eng);
        let mut rules = Rules::default();
        let mut players = BTreeMap::from([(1, Player::default())]);
        eng.ent_mut(1).expect("the player").angles = [0.0, 6.22, 0.0];
        crate::weapons::inventory::give_named_item(
            &mut game,
            &mut eng,
            &ids,
            &rules,
            &mut players,
            1,
            "weapon_usp",
            &Default::default(),
        );

        let made = drop_player_item(
            &mut game,
            &mut eng,
            &ids,
            &mut rules,
            &mut players,
            1,
            "weapon_usp",
            &Default::default(),
        )
        .expect("the box");

        assert_eq!(eng.ent(made).expect("the box").velocity[0], 397.645_3);
    }
}
