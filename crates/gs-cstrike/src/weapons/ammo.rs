//! A player's ammo: GiveAmmo and the weapon side of ammo (AddPrimaryAmmo, ExtractAmmo and
//! ExtractClipAmmo), the tabulated counts that the client's HUD reads, and the AmmoX updates.
//! The ammo counts themselves are `Player::ammo`, indexed by the registry's ammo slots.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::base::{is_grenade, max_ammo1, max_clip, Weapon, WEAPON_NOCLIP};
use super::info::Registry;
use super::inventory::has_item;
use super::MAX_AMMO_SLOTS;
use crate::consts::{ATTN_NORM, CHAN_ITEM, FL_SPECTATOR, PITCH_NORM, VOL_NORM};
use crate::entity::GameState;
use crate::multiplay::Cvars;
use crate::player::{Ids, Msg, Player};
use crate::questions;

/// The player has a slot for the ammo name,
/// and holds less of it than the carry limit.
pub(crate) fn can_have_ammo(registry: &Registry, player: &Player, name: &str, max: i32) -> bool {
    let index = registry.ammo_index(Some(name));
    index > -1 && player.ammo[index as usize] < max
}

/// `ent` is the player's edict, and `max` is
/// the carry limit, or -1 for the registry's limit (MaxAmmoCarry). The result is the ammo slot
/// (even when nothing was added), or -1 when the player cannot take the ammo.
#[allow(clippy::too_many_arguments)]
pub(crate) fn give_ammo(
    registry: &Registry,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    count: i32,
    name: Option<&str>,
    max: i32,
    hooks: &gs_hooks::CombatHooks,
) -> i32 {
    hooks.give_ammo.dispatch(
        &mut (),
        eng,
        ent,
        count,
        name.unwrap_or(""),
        max,
        |_, eng, ent, count, name, max| {
            let name = Some(name).filter(|name| !name.is_empty());
            give_ammo_port(registry, eng, ids, ent, player, count, name, max)
        },
    )
}

#[allow(clippy::too_many_arguments)] // The original signature plus the state the port keeps apart.
fn give_ammo_port(
    registry: &Registry,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    count: i32,
    name: Option<&str>,
    max: i32,
) -> i32 {
    if eng.ent(ent).is_some_and(|v| v.flags & FL_SPECTATOR != 0) {
        return -1;
    }
    let Some(name) = name else {
        return -1;
    };
    let max = if max == -1 {
        registry.max_ammo_carry(name)
    } else {
        max
    };
    if !can_have_ammo(registry, player, name, max) {
        return -1;
    }
    let index = registry.ammo_index(Some(name));
    if index < 0 || index >= MAX_AMMO_SLOTS as i32 {
        return -1;
    }
    let i = index as usize;
    let add = count.min(max.saturating_sub(player.ammo[i]));
    if add < 1 {
        return index;
    }
    player.ammo[i] += add;
    eng.message(
        MsgDest::One(ent),
        ids.get(Msg::AmmoPickup),
        &[index as u8, add as u8],
    );
    tabulate_ammo(registry, player);
    index
}

/// The HUD's counts of each ammo kind,
/// which UpdateClientData copies into the client data. A name with no slot reads as -1.
pub(crate) fn tabulate_ammo(registry: &Registry, player: &mut Player) {
    let ammo = player.ammo;
    let count = |name: &str| {
        let index = registry.ammo_index(Some(name));
        if index == -1 {
            -1
        } else {
            ammo[index as usize]
        }
    };
    player.ammo_buckshot = count("buckshot");
    player.ammo_9mm = count("9mm");
    player.ammo_556nato = count("556Nato");
    player.ammo_556natobox = count("556NatoBox");
    player.ammo_762nato = count("762Nato");
    player.ammo_45acp = count("45acp");
    player.ammo_50ae = count("50AE");
    player.ammo_338mag = count("338Magnum");
    player.ammo_57mm = count("57mm");
    player.ammo_357sig = count("357SIG");
}

/// The start of a life loads the guns of a player that lived through the last round:
/// mp_refill_bpammo_weapons fills the reserve of each, and mp_auto_reload_weapons its clip. A
/// client that has just connected holds no gun, so m_bJustConnected has nothing to stop.
pub(crate) fn reload_weapons(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    cvars: &Cvars,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    let is_set = |var| eng.cvar_get_float(CvarRef::Handle(var)) != 0.0;
    let auto_reload = is_set(cvars.auto_reload_weapons);
    let refill = is_set(cvars.refill_bpammo_weapons);
    if !(auto_reload || refill) || !player.not_killed {
        return;
    }
    // PRIMARY_WEAPON_SLOT and PISTOL_SLOT.
    for slot in 1..=2 {
        let mut held = player.items[slot];
        while let Some(item) = held {
            if game.weapons.get(item).is_none() {
                break;
            }
            let index = if refill {
                questions::primary_ammo_index(hooks, eng, game, item)
            } else {
                -1
            };
            let Some(w) = game.weapons.get_mut(item) else {
                break;
            };
            held = w.next;
            if refill {
                if let Some(ammo) = player.ammo.get_mut(index as usize) {
                    *ammo = max_ammo1(&game.registry, w.id);
                }
            }
            if auto_reload {
                instant_reload(&game.registry, player, w, refill);
            }
        }
    }
}

/// The clip fills at once, out of the reserve or, with `keep_reserve`, for free.
fn instant_reload(registry: &Registry, player: &mut Player, w: &mut Weapon, keep_reserve: bool) {
    let i = w.primary_ammo as usize;
    let reserve = player.ammo.get(i).copied().unwrap_or(0);
    if reserve <= 0 {
        return;
    }
    w.in_reload = false;
    player.next_attack = 0.0;
    let rounds = (max_clip(registry, w.id) - w.clip).min(reserve);
    if rounds == 0 {
        return;
    }
    w.clip += rounds;
    if !keep_reserve {
        player.ammo[i] -= rounds;
    }
    tabulate_ammo(registry, player);
}

/// Each ammo slot whose count differs
/// from the client's copy is sent as AmmoX, with the count clamped to a byte.
pub(crate) fn send_ammo_update(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, player: &mut Player) {
    for i in 0..MAX_AMMO_SLOTS {
        if player.ammo[i] != player.ammo_last[i] {
            player.ammo_last[i] = player.ammo[i];
            let count = player.ammo[i].clamp(0, 255) as u8;
            eng.message(MsgDest::One(ent), ids.get(Msg::AmmoX), &[i as u8, count]);
        }
    }
}

/// The weapon `weapon` takes
/// `count` of its primary ammo: the clip first when it is empty, the rest to the owner. The
/// clip sound plays when the weapon is one the owner already holds.
#[allow(clippy::too_many_arguments)] // The original signature plus the state the port keeps apart.
pub(crate) fn add_primary_ammo(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    weapon: u16,
    count: i32,
    name: Option<&str>,
    max_clip: i32,
    max_carry: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(mut row) = game.weapons.get(weapon).copied() else {
        return false;
    };
    let ammo = if max_clip < 1 {
        row.clip = WEAPON_NOCLIP;
        give_ammo(
            &game.registry,
            eng,
            ids,
            ent,
            player,
            count,
            name,
            max_carry,
            hooks,
        )
    } else if row.clip == 0 {
        let i = (row.clip + count).min(max_clip);
        row.clip += i;
        give_ammo(
            &game.registry,
            eng,
            ids,
            ent,
            player,
            count - i,
            name,
            max_carry,
            hooks,
        )
    } else {
        give_ammo(
            &game.registry,
            eng,
            ids,
            ent,
            player,
            count,
            name,
            max_carry,
            hooks,
        )
    };
    if ammo > 0 {
        row.primary_ammo = ammo;
    }
    game.weapons.set(weapon, row);
    if ammo > 0 {
        // The "got ammo" sound plays only for a gun the player already has. A new gun's pickup
        // sound is DefaultTouch's.
        if has_item(hooks, eng, game, player, weapon, row.id) {
            emit_clip_sound(eng, weapon);
        }
    }
    ammo > 0
}

/// The clip sound always plays
/// on the weapon's edict.
#[allow(clippy::too_many_arguments)] // The original signature plus the state the port keeps apart.
pub(crate) fn add_secondary_ammo(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    weapon: u16,
    count: i32,
    name: Option<&str>,
    max: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let ammo = give_ammo(
        &game.registry,
        eng,
        ids,
        ent,
        player,
        count,
        name,
        max,
        hooks,
    );
    if ammo > 0 {
        if let Some(row) = game.weapons.get_mut(weapon) {
            row.secondary_ammo = ammo;
        }
        emit_clip_sound(eng, weapon);
    }
    ammo > 0
}

/// EMIT_SOUND(ENT(pev), CHAN_ITEM, "items/9mmclip1.wav", VOL_NORM, ATTN_NORM) on the weapon.
pub(crate) fn emit_clip_sound(eng: &mut dyn EngineApi, weapon: u16) {
    eng.emit_sound(
        weapon,
        CHAN_ITEM,
        "items/9mmclip1.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
}

/// The weapon `this` gives its
/// default ammo and its clip to `original`, which is the held weapon of the same kind (or
/// `this` itself when AddWeapon calls it). The default give is spent.
#[allow(clippy::too_many_arguments)]
pub(crate) fn extract_ammo(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    this: u16,
    original: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .weapon_extract_ammo
        .dispatch(&mut (), eng, this, original, |_, eng, this, original| {
            extract_ammo_port(game, eng, ids, ent, player, this, original, hooks)
        })
}

#[allow(clippy::too_many_arguments)]
fn extract_ammo_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    this: u16,
    original: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(row) = game.weapons.get(this).copied() else {
        return false;
    };
    let Some(info) = game.registry.info(row.id) else {
        return false;
    };
    let mut res = false;
    if let Some(name) = info.ammo1 {
        // It is either the default give or zero. Zero gives only the clip, which is wanted.
        res = add_primary_ammo(
            game,
            eng,
            ids,
            ent,
            player,
            original,
            row.default_ammo,
            Some(name),
            info.max_clip,
            info.max_ammo1,
            hooks,
        );
        if let Some(w) = game.weapons.get_mut(this) {
            w.default_ammo = 0;
        }
    }
    if let Some(name) = info.ammo2 {
        res = add_secondary_ammo(
            game,
            eng,
            ids,
            ent,
            player,
            original,
            0,
            Some(name),
            info.max_ammo2,
            hooks,
        );
    }
    res
}

/// The weapon `this` gives its
/// clip to the player, since a gun with no clip always comes empty when it is second hand. A
/// grenade that is taken plays the clip sound on the player. The result is GiveAmmo's, which is -1
/// on failure and so still true to the caller.
pub(crate) fn extract_clip_ammo(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    this: u16,
    hooks: &gs_hooks::CombatHooks,
) -> i32 {
    hooks
        .weapon_extract_clip_ammo
        .dispatch(&mut (), eng, this, |_, eng, this| {
            extract_clip_ammo_port(game, eng, ids, ent, player, this, hooks)
        })
}

#[allow(clippy::too_many_arguments)]
fn extract_clip_ammo_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    this: u16,
    hooks: &gs_hooks::CombatHooks,
) -> i32 {
    let Some(row) = game.weapons.get(this).copied() else {
        return 0;
    };
    let Some(info) = game.registry.info(row.id) else {
        return 0;
    };
    let clip = if row.clip == WEAPON_NOCLIP {
        0
    } else {
        row.clip
    };
    let index = give_ammo(
        &game.registry,
        eng,
        ids,
        ent,
        player,
        clip,
        info.ammo1,
        info.max_ammo1,
        hooks,
    );
    if index > 0 && is_grenade(row.id) {
        emit_clip_sound(eng, ent);
    }
    index
}
