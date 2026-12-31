//! The weapon_shield entity, CWShield: the tactical shield a dropped shield lies as, and the touch
//! by which a player takes it (GiveShield, player/shield.rs).
//!
//! A shield is a `GameState::shields` row keyed by its edict, which keeps the player the shield may
//! not be picked up by (m_hEntToIgnoreTouchesFrom) and until when (m_flTimeToIgnoreTouches). The
//! shield's remove is its think, which is SUB_Remove.

use std::collections::BTreeMap;

use gs_hooks::surface::EngineApi;

use crate::consts::{ATTN_NORM, CHAN_ITEM, MOVETYPE_TOSS, PITCH_NORM, SOLID_TRIGGER, VOL_NORM};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::fire::util_remove;
use crate::kind::Kind;
use crate::player::{is_dead, Player};
use crate::restrict;
use crate::weaponbox::item_kill_delay;
use crate::weapons::WeaponId;

/// PISTOL_SLOT.
const PISTOL_SLOT: usize = 2;

/// The fields of a CWShield beyond its edict: the player the shield may not be picked up by, and
/// the time that stops it (CWShield::SetCantBePickedUpByUser).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ShieldItem {
    /// m_hEntToIgnoreTouchesFrom, the player whose touch is ignored until `ignore_until`.
    pub(crate) ignore_from: Option<u16>,
    /// m_flTimeToIgnoreTouches, the server time the ignore runs out.
    pub(crate) ignore_until: f32,
}

/// The toss movetype, the trigger solid, an empty box, and the model w_shield.mdl.
fn spawn_shield(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    game.set_kind(ent, Kind::WeaponShield);
    game.shields.insert(ent, ShieldItem::default());
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
    }
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    eng.set_model(ent, "models/w_shield.mdl");
}

/// The factory's spawn of a map's `weapon_shield`.
pub(crate) fn weapon_shield_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    spawn_shield(game, eng, ent);
    true
}

/// The CBaseEntity::Create("weapon_shield") of DropShield, with the velocity, the think and the
/// pickup block DropShield sets on it. The shield is owned by `owner`, made at `origin` with
/// `angles`, and it cannot be picked up by `owner` for two seconds.
pub(crate) fn create_dropped(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    origin: [f32; 3],
    angles: [f32; 3],
    velocity: [f32; 3],
) -> Option<u16> {
    let shield = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(shield) {
        v.classname = "weapon_shield".to_string();
        v.origin = origin;
        v.angles = angles;
        v.owner = Some(owner);
    }
    spawn_shield(game, eng, shield);
    let now = eng.time();
    let life = item_kill_delay(eng);
    if let Some(v) = eng.ent_mut(shield) {
        v.velocity = velocity;
        v.nextthink = now + life;
    }
    game.shields.insert(
        shield,
        ShieldItem {
            ignore_from: Some(owner),
            ignore_until: now + 2.0,
        },
    );
    Some(shield)
}

/// The think the dropped shield runs after mp_item_staytime: SUB_Remove.
pub(crate) fn think(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    util_remove(game, eng, ent);
}

/// A living player takes the shield when he has no primary weapon, no Elite in the pistol slot,
/// and is not the VIP. The touch is ignored while it is blocked for him (SetCantBePickedUpByUser),
/// and the give is GiveShield (player/shield.rs). HasRestrictItem is always false without
/// the game API. An active item that cannot holster keeps him from it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &crate::player::Ids,
    rules: &crate::multiplay::Rules,
    players: &mut BTreeMap<u16, Player>,
    shield: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if !crate::questions::asked_player(hooks, eng, other) || is_dead(eng, other) {
        return;
    }
    let now = eng.time();
    let Some(item) = game.shields.get_mut(&shield) else {
        return;
    };
    if item.ignore_from == Some(other) {
        if item.ignore_until > now {
            return;
        }
        item.ignore_from = None;
    }
    let pistol = {
        let Some(player) = players.get(&other) else {
            return;
        };
        if player.has_primary {
            return;
        }
        player.items[PISTOL_SLOT]
    };
    if pistol
        .and_then(|p| game.weapons.get(p))
        .is_some_and(|w| w.id == WeaponId::Elite)
    {
        return;
    }
    let Some(player) = players.get_mut(&other) else {
        return;
    };
    if player.is_vip {
        return;
    }
    // The CanHolster test.
    if player
        .active
        .is_some_and(|a| !crate::weapons::base::can_holster(eng, hooks, a))
    {
        return;
    }
    let kind = restrict::ITEM_TYPE_TOUCHED;
    if restrict::has_restrict_item(eng, other, restrict::ITEM_SHIELDGUN, kind, hooks) {
        return;
    }
    crate::player::shield::give_shield(game, eng, ids, rules, other, player, true, hooks);
    eng.emit_sound(
        shield,
        CHAN_ITEM,
        "items/gunpickup2.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    util_remove(game, eng, shield);
}
