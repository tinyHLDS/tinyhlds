//! The CBasePlayerAmmo classes: ammo_9mm, ammo_buckshot, ammo_556nato, ammo_556natobox,
//! ammo_762nato, ammo_45acp, ammo_50ae, ammo_338magnum, ammo_57mm and ammo_357sig. A row of
//! `GameState::ammo` keeps whether the touch is DefaultTouch and which think the next think runs.

use std::collections::BTreeMap;

use gs_hooks::surface::{CvarRef, EngineApi};

use crate::buy::commands::ammo_buy_size;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, EF_NODRAW, MOVETYPE_TOSS, PITCH_NORM, SOLID_TRIGGER, VOL_NORM,
};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::fire::util_remove;
use crate::items::{item_should_respawn, materialize_edict};
use crate::kind::Kind;
use crate::multiplay::Rules;
use crate::player::{Ids, Player};
use crate::weapons::ammo::give_ammo;
use crate::weapons::precache;

/// The think an ammo entity runs next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AmmoThink {
    /// CBaseEntity::SUB_Remove.
    Remove,
    /// CBasePlayerAmmo::Materialize.
    Materialize,
}

/// The fields of a CBasePlayerAmmo beyond its edict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AmmoItem {
    /// The touch is DefaultTouch (true) or null (false).
    pub(crate) touch: bool,
    /// None is the null think of ammo that lies there and respawns.
    pub(crate) think: Option<AmmoThink>,
}

/// The ammo name (ammoName2) of an ammo class, from g_ammoInfo_default.
fn ammo_name(classname: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 10] = [
        ("ammo_338magnum", "338Magnum"),
        ("ammo_762nato", "762Nato"),
        ("ammo_556natobox", "556NatoBox"),
        ("ammo_556nato", "556Nato"),
        ("ammo_buckshot", "buckshot"),
        ("ammo_45acp", "45acp"),
        ("ammo_57mm", "57mm"),
        ("ammo_50ae", "50AE"),
        ("ammo_357sig", "357SIG"),
        ("ammo_9mm", "9mm"),
    ];
    NAMES
        .iter()
        .find(|(class, _)| class.eq_ignore_ascii_case(classname))
        .map(|(_, name)| *name)
}

/// With the class Spawn and Precache before it: `model` is the class's. Training does not schedule
/// an ammo item for removal at Spawn.
fn spawn_ammo(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    precache: fn(&mut dyn EngineApi),
    model: &str,
) -> bool {
    precache(eng);
    eng.set_model(ent, model);
    game.set_kind(ent, Kind::Ammo);
    let removes_itself = game.is_multiplayer() && !item_should_respawn(eng, ent);
    game.ammo.insert(
        ent,
        AmmoItem {
            touch: true,
            think: removes_itself.then_some(AmmoThink::Remove),
        },
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_TRIGGER;
    }
    eng.set_size(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
    if removes_itself {
        let next = eng.time() + 2.0;
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = next;
        }
    }
    true
}

const CLIP: &str = "models/w_9mmclip.mdl";

pub(crate) fn ammo_9mm_spawn(g: &mut GameState, e: &mut dyn EngineApi, ent: u16, _: &Keys) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_9mm, CLIP)
}

pub(crate) fn ammo_buckshot_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(
        g,
        e,
        ent,
        precache::precache_ammo_buckshot,
        "models/w_shotbox.mdl",
    )
}

pub(crate) fn ammo_556nato_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_556nato, CLIP)
}

pub(crate) fn ammo_556natobox_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_556natobox, CLIP)
}

pub(crate) fn ammo_762nato_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_762nato, CLIP)
}

pub(crate) fn ammo_45acp_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_45acp, CLIP)
}

pub(crate) fn ammo_50ae_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_50ae, CLIP)
}

pub(crate) fn ammo_338magnum_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_338magnum, CLIP)
}

pub(crate) fn ammo_57mm_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_57mm, CLIP)
}

pub(crate) fn ammo_357sig_spawn(
    g: &mut GameState,
    e: &mut dyn EngineApi,
    ent: u16,
    _: &Keys,
) -> bool {
    spawn_ammo(g, e, ent, precache::precache_ammo_357sig, CLIP)
}

/// The player gets the class's buy clip of its ammo, and the pickup sounds from the ammo
/// entity. False is a player with no room for it.
#[allow(clippy::too_many_arguments)]
fn add_ammo(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    player: &mut Player,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let classname = eng
        .ent(ent)
        .map(|v| v.classname.clone())
        .unwrap_or_default();
    let Some(name) = ammo_name(&classname) else {
        return false;
    };
    let count = ammo_buy_size(name);
    if give_ammo(
        &game.registry,
        eng,
        ids,
        other,
        player,
        count,
        Some(name),
        -1,
        hooks,
    ) == -1
    {
        return false;
    }
    eng.emit_sound(
        ent,
        CHAN_ITEM,
        "items/9mmclip1.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    true
}

/// Any player, dead or alive, takes the ammo it has room for. The ammo then respawns, or, with
/// SF_NORESPAWN (AmmoShouldRespawn), removes itself in a tenth of a second.
pub(crate) fn ammo_touch(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if !game.ammo.get(&ent).is_some_and(|a| a.touch) {
        return;
    }
    if !crate::questions::asked_player(hooks, eng, other) {
        return;
    }
    let Some(player) = players.get_mut(&other) else {
        return;
    };
    if !add_ammo(game, eng, ids, player, ent, other, hooks) {
        return;
    }
    if item_should_respawn(eng, ent) {
        respawn(hooks, game, eng, ent);
    } else {
        if let Some(a) = game.ammo.get_mut(&ent) {
            a.touch = false;
            a.think = Some(AmmoThink::Remove);
        }
        let next = eng.time() + 0.1;
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = next;
            v.owner = Some(other);
        }
    }
}

/// The ammo hides where it is (VecAmmoRespawnSpot) and materializes in mp_ammo_respawn_time
/// (FlAmmoRespawnTime).
fn respawn(hooks: &gs_hooks::CombatHooks, game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    hooks
        .item_respawn
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            respawn_port(game, eng, ent)
        });
}

fn respawn_port(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(a) = game.ammo.get_mut(&ent) {
        a.touch = false;
        a.think = Some(AmmoThink::Materialize);
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.effects |= EF_NODRAW;
    let origin = v.origin;
    eng.set_origin(ent, origin);
    let next = eng.time() + eng.cvar_get_float(CvarRef::Name("mp_ammo_respawn_time"));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
}

/// And SUB_Remove, the other think of an ammo entity.
pub(crate) fn think(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    let Some(think) = game.ammo.get(&ent).and_then(|a| a.think) else {
        return;
    };
    match think {
        AmmoThink::Remove => util_remove(game, eng, ent),
        AmmoThink::Materialize => {
            materialize_edict(rules, eng, ent);
            if let Some(a) = game.ammo.get_mut(&ent) {
                a.touch = true;
            }
        }
    }
}

#[cfg(test)]
mod tests;
