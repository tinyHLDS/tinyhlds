//! Spawn protection (`mp_respawn_immunitytime`): for a time after the spawn, other players and
//! falls do no damage to the player.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::hud::{status_icon_hide, status_icon_lit, STATUSICON_FLASH};
use super::{Ids, Player};
use crate::consts::{
    IN_ATTACK, IN_ATTACK2, IN_BACK, IN_DUCK, IN_FORWARD, IN_JUMP, IN_MOVELEFT, IN_MOVERIGHT,
    RENDER_NORMAL, RENDER_TRANS_ADD,
};

const ICON: &str = "suithelmet_full";
/// The `renderamt` that marks the effect as ours.
const RENDER_AMOUNT: f32 = 100.0;
/// `IN_ACTIVE`: the buttons that count as the player doing something.
const IN_ACTIVE: i32 =
    IN_ATTACK | IN_ATTACK2 | IN_JUMP | IN_DUCK | IN_FORWARD | IN_BACK | IN_MOVELEFT | IN_MOVERIGHT;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SpawnProtection {
    /// `m_flSpawnProtectionEndTime`: 0 for none.
    end_time: f32,
    /// `m_bSpawnProtectionEffects`: the player glows and has the icon.
    effects: bool,
}

impl SpawnProtection {
    /// `m_bSpawnProtectionEffects`.
    pub(crate) fn effects(&self) -> bool {
        self.effects
    }

    /// Whether the state is ProtectionSt_Active.
    /// `m_flSpawnProtectionEndTime`: 0 for none.
    pub(crate) fn end_time(&self) -> f32 {
        self.end_time
    }

    pub(crate) fn is_active(&self, time: f32) -> bool {
        self.end_time > 0.0 && self.end_time >= time
    }
}

/// set_spawn_protection: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    secs: f32,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .set_spawn_protection
        .dispatch(&mut (), eng, ent, secs, |_, eng, a_player, a_seconds| {
            set_port(eng, ids, a_player, player, a_seconds)
        })
}

fn set_port(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, player: &mut Player, secs: f32) {
    if eng.cvar_get_float(CvarRef::Name("mp_respawn_immunity_effects")) > 0.0 {
        player.protection.effects = true;
        if let Some(v) = eng.ent_mut(ent) {
            v.rendermode = RENDER_TRANS_ADD;
            v.renderamt = RENDER_AMOUNT;
        }
        let dest = MsgDest::One(ent);
        status_icon_lit(eng, dest, ids, STATUSICON_FLASH, ICON, [0, 160, 0]);
    }
    player.protection.end_time = eng.time() + secs;
}

/// remove_spawn_protection: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn remove(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .remove_spawn_protection
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            remove_port(eng, ids, a_player, player)
        })
}

fn remove_port(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, player: &mut Player) {
    let protection = std::mem::take(&mut player.protection);
    if !protection.effects {
        return;
    }
    // A plugin or the map may have changed the look since, and then it stays.
    if let Some(v) = eng
        .ent_mut(ent)
        .filter(|v| v.rendermode == RENDER_TRANS_ADD && v.renderamt == RENDER_AMOUNT)
    {
        v.renderamt = 255.0;
        v.rendermode = RENDER_NORMAL;
    }
    status_icon_hide(eng, MsgDest::One(ent), ids, ICON);
}

/// Ends a protection that still holds, at a death or a score reset.
pub(crate) fn end(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    if player.protection.is_active(eng.time()) {
        remove(eng, ids, ent, player, hooks);
    }
}

/// The end of PreThink: the time is over, or the player did what `mp_respawn_immunity_force_unset`
/// names: 1 moves or attacks, 2 attacks.
pub(crate) fn pre_think(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    if player.protection.end_time <= 0.0 {
        return;
    }
    if player.protection.is_active(eng.time()) {
        let unset = eng.cvar_get_float(CvarRef::Name("mp_respawn_immunity_force_unset"));
        let buttons = if unset == 1.0 {
            IN_ACTIVE
        } else if unset == 2.0 {
            IN_ATTACK | IN_ATTACK2
        } else {
            0
        };
        if player.button_pressed & buttons == 0 {
            return;
        }
    }
    remove(eng, ids, ent, player, hooks);
}

#[cfg(test)]
mod tests;
