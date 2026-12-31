//! The defuse kit: the defuser's body and icon (RemoveDefuser), the item_thighpack a dead defuser
//! leaves (SpawnDefuser), its pickup (CItemThighPack::MyTouch), and its removal at round restart.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi, EntField, MsgDest};

use crate::buy::commands::{give_defuser, send_item_status};
use crate::consts::{ATTN_NORM, CHAN_VOICE, PITCH_NORM, SF_NORESPAWN, VOL_NORM};
use crate::entity::GameState;
use crate::fire::{remove_later, util_remove};
use crate::items::{spawn_item, ItemClass};
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::{Ids, Player, Team};
use crate::plus;
use crate::restrict;
use crate::rules::broadcast_score;
use crate::weapons::c4::set_progress_bar_time;

/// The defuser's body, its icon and the item status. A player who is defusing also gets the
/// progress bar cleared and stops defusing (the game fixes).
pub(crate) fn remove_defuser(
    eng: &mut dyn EngineApi,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    ent: u16,
) {
    if let Some(player) = players.get_mut(&ent) {
        player.has_defuser = false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    hud::status_icon_hide(eng, MsgDest::One(ent), ids, "defuser");
    if let Some(player) = players.get_mut(&ent) {
        send_item_status(eng, ids, ent, player);
    }
    if players.get(&ent).is_some_and(|p| p.is_defusing) {
        set_progress_bar_time(eng, players, ids, ent, 0);
        if let Some(player) = players.get_mut(&ent) {
            player.is_defusing = false;
        }
    }
}

/// The kit a dead defuser leaves (the game fixes): CBaseEntity::Create makes an item_thighpack at
/// `origin` owned by `owner` and spawns it, then it removes itself after mp_item_staytime
/// (GetItemKillDelay) and does not respawn.
pub(crate) fn spawn_defuser(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    owner: Option<u16>,
) -> Option<u16> {
    let kit = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(kit) {
        v.classname = "item_thighpack".to_string();
        v.owner = owner;
        v.origin = origin;
        v.angles = [0.0; 3];
    }
    // A kit with no floor under it is removed.
    if !spawn_item(game, eng, kit, ItemClass::ThighPack) {
        util_remove(game, eng, kit);
    }
    let delay = eng.cvar_get_float(CvarRef::Name("mp_item_staytime"));
    let at = plus(eng.time(), f64::from(delay));
    remove_later(game, eng, kit, at);
    if let Some(v) = eng.ent_mut(kit) {
        v.spawnflags |= SF_NORESPAWN;
    }
    Some(kit)
}

/// A Counter-Terrorist without a defuser takes the kit. It gets the defuser and the score
/// update, the "#Got_defuser" centre print and the pickup sound. HasRestrictItem is always
/// false without the game API.
pub(crate) fn my_touch(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(player) = players.get_mut(&other) else {
        return false;
    };
    if player.team != Some(Team::CounterTerrorist) || player.has_defuser {
        return false;
    }
    let kind = restrict::ITEM_TYPE_TOUCHED;
    if restrict::has_restrict_item(eng, other, restrict::ITEM_DEFUSEKIT, kind, hooks) {
        return false;
    }
    give_defuser(player, eng, ids, other);
    broadcast_score(eng, ids, other, &*players, hooks);
    hud::client_print(eng, ids, other, HUD_PRINTCENTER, "#Got_defuser");
    eng.emit_sound(
        other,
        CHAN_VOICE,
        "items/kevlar.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    true
}

/// The kits that players left go 0.1 s into the round, and the map's own kits stay (CleanUpMap).
pub(crate) fn remove_dropped(game: &mut GameState, eng: &mut dyn EngineApi) {
    let at = plus(eng.time(), 0.1);
    let mut last = None;
    while let Some(kit) = eng.find_entity_by_string(last, EntField::ClassName, "item_thighpack") {
        last = Some(kit);
        if eng
            .ent(kit)
            .is_some_and(|v| v.spawnflags & SF_NORESPAWN != 0)
        {
            remove_later(game, eng, kit, at);
        }
    }
}
