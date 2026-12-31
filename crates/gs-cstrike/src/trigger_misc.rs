//! The other classes: the brushes that move or change what touches them (trigger_push,
//! trigger_teleport, trigger_gravity, func_friction, trigger_monsterjump), trigger_changetarget,
//! the CD audio triggers, env_fog, and the single-player classes, which in deathmatch either free
//! themselves or do nothing.
//!
//! Some of the entvars keys these classes read (`speed`, `health`, `gravity`) are not
//! applied by `entvars::apply`, so each spawn here reads them from its keys, in key
//! order, as EntvarsKeyvalue would have.

use crate::questions;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, EngineApi, EntField, FIXANGLE_ABSOLUTE};

use crate::actors::Actors;
use crate::consts::{
    FL_CLIENT, FL_MONSTER, FL_ONGROUND, MOVETYPE_BOUNCE, MOVETYPE_FOLLOW, MOVETYPE_NOCLIP,
    MOVETYPE_NONE, MOVETYPE_PUSH, RENDER_TRANS_TEXTURE, SOLID_BSP, SOLID_NOT, SOLID_TRIGGER,
};
use crate::entity::{EntRef, GameState};
use crate::entvars::{alloc_string, atof, atof_f64};
use crate::factory::Keys;
use crate::fire::{use_targets, util_remove};
use crate::functrain::{get_delay, get_next_target};
use crate::kind::{should_toggle, Kind, UseType};
use crate::pathtrack::{unit, unrounded};
use crate::player::{Player, FL_FROZEN};
use crate::plus;
use crate::toggle::{self, length_f64};
use crate::trigger::{delay_fields, init_trigger, last_value};
use gs_bsp::mathlib::vector_angles;

/// FL_BASEVELOCITY: the base velocity was set this frame.
const FL_BASEVELOCITY: u32 = 1 << 22;
/// MOVETYPE_BOUNCEMISSILE.
const MOVETYPE_BOUNCEMISSILE: u8 = 11;
/// SF_TRIGGER_ALLOWMONSTERS and SF_TRIGGER_NOCLIENTS.
const SF_TRIGGER_ALLOWMONSTERS: i32 = 1 << 0;
const SF_TRIGGER_NOCLIENTS: i32 = 1 << 1;
/// SF_TRIGGER_PUSH_ONCE and SF_TRIGGER_PUSH_START_OFF.
const SF_TRIGGER_PUSH_ONCE: i32 = 1 << 0;
const SF_TRIGGER_PUSH_START_OFF: i32 = 1 << 1;
/// SF_ENDSECTION_USEONLY.
const SF_ENDSECTION_USEONLY: i32 = 1 << 0;
/// SF_TELEPORT_*.
const SF_TELEPORT_KEEP_ANGLES: i32 = 256;
const SF_TELEPORT_KEEP_VELOCITY: i32 = 512;
const SF_TELEPORT_REDIRECT_VELOCITY_WITH_YAW_DESTINATION: i32 = 1024;
/// MAX_MAPNAME_LENGHT: the buffer of the map and landmark name of a trigger_changelevel, with its
/// NUL.
pub(crate) const MAX_MAPNAME_LENGTH: usize = 32;
/// g_szMP3trackFileMap: the music file of each track.
const CD_TRACKS: [&str; 29] = [
    "",
    "",
    "media/Half-Life01.mp3",
    "media/Prospero01.mp3",
    "media/Half-Life12.mp3",
    "media/Half-Life07.mp3",
    "media/Half-Life10.mp3",
    "media/Suspense01.mp3",
    "media/Suspense03.mp3",
    "media/Half-Life09.mp3",
    "media/Half-Life02.mp3",
    "media/Half-Life13.mp3",
    "media/Half-Life04.mp3",
    "media/Half-Life15.mp3",
    "media/Half-Life14.mp3",
    "media/Half-Life16.mp3",
    "media/Suspense02.mp3",
    "media/Half-Life03.mp3",
    "media/Half-Life08.mp3",
    "media/Prospero02.mp3",
    "media/Half-Life05.mp3",
    "media/Prospero04.mp3",
    "media/Half-Life11.mp3",
    "media/Half-Life06.mp3",
    "media/Prospero03.mp3",
    "media/Half-Life17.mp3",
    "media/Prospero05.mp3",
    "media/Suspense05.mp3",
    "media/Suspense07.mp3",
];

/// `radius` shares `pev->scale` with the entvars key and must run in map order.
pub(crate) fn target_cdaudio_key_value(
    eng: &mut dyn EngineApi,
    ent: u16,
    key: &str,
    value: &str,
) -> bool {
    if key != "radius" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.scale = atof(value);
    }
    true
}

/// `section` shares `pev->message` with the entvars key and must run in map order.
pub(crate) fn trigger_endsection_key_value(
    eng: &mut dyn EngineApi,
    ent: u16,
    key: &str,
    value: &str,
) -> bool {
    if key != "section" {
        return false;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.message = alloc_string(value);
    }
    true
}

/// UTIL_SetOrigin of the entity at its own origin.
fn relink(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(origin) = eng.ent(ent).map(|v| v.origin) {
        eng.set_origin(ent, origin);
    }
}

/// SET_MODEL of the entity's own model.
fn set_own_model(eng: &mut dyn EngineApi, ent: u16) {
    let model = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    eng.set_model(ent, &model);
}

/// Its `modifier` key is a percentage:
/// Q_atof / 100.0f is a double, rounded once to the float field. Without the key the
/// fraction is 0.
pub(crate) fn func_friction_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncFriction);
    let fraction = last_value(keys, "modifier").map_or(0.0, |v| (atof_f64(v) / 100.0) as f32);
    game.frictions.insert(ent, fraction);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_TRIGGER;
    }
    set_own_model(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NONE;
    }
    true
}

pub(crate) fn friction_touch(state: &GameState, eng: &mut dyn EngineApi, ent: u16, other: u16) {
    let Some(&fraction) = state.frictions.get(&ent) else {
        return;
    };
    if let Some(v) = eng.ent_mut(other) {
        if v.movetype != MOVETYPE_BOUNCEMISSILE && v.movetype != MOVETYPE_BOUNCE {
            v.friction = fraction;
        }
    }
}

/// The movedir is set before InitTrigger, so the zero angles give (1, 0, 0). The speed
/// is always 200 and the height 150. A trigger with a targetname starts off, and its
/// Use is ToggleUse.
pub(crate) fn trigger_monsterjump_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    toggle::set_movedir(eng, ent);
    init_trigger(eng, ent);
    let named = eng.ent(ent).is_some_and(|v| !v.targetname.is_empty());
    game.set_kind(ent, Kind::TriggerMonsterJump { toggled: named });
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = 0.0;
        v.speed = 200.0;
        if named {
            v.solid = SOLID_NOT;
        }
    }
    if named {
        relink(eng, ent);
    }
    true
}

/// The trigger turns off for good after its first toss.
pub(crate) fn monsterjump_think(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    relink(eng, ent);
}

/// A monster is lifted one unit, taken off the ground and thrown along the movedir at
/// the speed, 150 up; the trigger thinks this frame. The origin is not relinked.
pub(crate) fn monsterjump_touch(eng: &mut dyn EngineApi, ent: u16, other: u16) {
    let Some((movedir, speed)) = eng.ent(ent).map(|v| (v.movedir, v.speed)) else {
        return;
    };
    let Some(v) = eng.ent_mut(other) else {
        return;
    };
    if v.flags & FL_MONSTER == 0 {
        return;
    }
    v.origin[2] += 1.0;
    if v.flags & FL_ONGROUND != 0 {
        v.flags &= !FL_ONGROUND;
    }
    v.velocity = movedir.map(|d| d * speed);
    v.velocity[2] += 150.0;
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now;
    }
}

/// The music file of the track, or `mp3 stop` for -1. A track out of range sends nothing. A
/// target that is not a client gets nothing from the engine.
fn play_cd_track(eng: &mut dyn EngineApi, client: u16, track: i32) {
    if track == -1 {
        eng.stuff_cmd(client, "mp3 stop\n");
        return;
    }
    match usize::try_from(track).ok().and_then(|i| CD_TRACKS.get(i)) {
        Some(file) => eng.stuff_cmd(client, &format!("mp3 play {file}\n")),
        None => {
            let text = format!("TriggerCDAudio - Track {track} out of range\n");
            eng.alert_message(AlertType::Console, &text.raw());
        }
    }
}

/// The CD track of a trigger: int(pev->health).
fn cd_track(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.health as i32)
}

/// Its `health` key is the track.
pub(crate) fn trigger_cdaudio_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerCdAudio);
    init_trigger(eng, ent);
    true
}

/// The track goes to `to` (the player who touched it, or the caller of the Use), and the
/// trigger is removed, played or not.
pub(crate) fn cdaudio_play(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, to: u16) {
    let track = cd_track(eng, ent);
    play_cd_track(eng, to, track);
    util_remove(state, eng, ent);
}

/// The touch of trigger_cdaudio: only a player plays it.
pub(crate) fn cdaudio_touch(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    other: u16,
) {
    if crate::questions::asked_player(hooks, eng, other) {
        cdaudio_play(state, eng, ent, other);
    }
}

/// Its `radius` KeyValue is already in pev->scale; a positive radius thinks one second on. Its
/// `health` key is the track.
pub(crate) fn target_cdaudio_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TargetCdAudio);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
        if v.scale > 0.0 {
            v.nextthink = now + 1.0;
        }
    }
    true
}

/// It looks at edict 1, the single player, every 0.5 s, and plays to it once it is within the
/// radius (Play), which removes the entity.
pub(crate) fn target_cdaudio_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(client) = eng.ent(1).map(|v| v.origin) else {
        return;
    };
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.nextthink = now + 0.5;
    let (origin, scale) = (v.origin, v.scale);
    if length_f64(unrounded(client, origin)) <= f64::from(scale) {
        cdaudio_play(state, eng, ent, 1);
    }
}

/// Zero angles become a yaw of 360 before InitTrigger, so the push is along +X. The
/// speed is 100 when the map sets none. SF_TRIGGER_PUSH_START_OFF starts it not solid.
/// Its Use is ToggleUse, with or without a targetname.
pub(crate) fn trigger_push_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerPush);
    trigger_push_start(eng, ent);
    true
}

/// Spawn again, with the push direction it has: its angles are gone, so SetMovedir would
/// point it along +X.
pub(crate) fn trigger_push_restart(eng: &mut dyn EngineApi, ent: u16) {
    let Some(movedir) = eng.ent(ent).map(|v| v.movedir) else {
        return;
    };
    trigger_push_start(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.movedir = movedir;
    }
}

/// The body of CTriggerPush::Spawn, which the Restart runs again.
fn trigger_push_start(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        if v.angles == [0.0; 3] {
            v.angles[1] = 360.0;
        }
    }
    init_trigger(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        if v.speed == 0.0 {
            v.speed = 100.0;
        }
        if v.spawnflags & SF_TRIGGER_PUSH_START_OFF != 0 {
            v.solid = SOLID_NOT;
        }
    }
    relink(eng, ent);
}

/// A thing that moves and is solid is pushed. SF_TRIGGER_PUSH_ONCE adds speed * movedir
/// to its velocity, takes it off the ground when it goes up, and removes the trigger.
/// Otherwise speed * movedir is its base velocity, added to one already set this frame,
/// and FL_BASEVELOCITY is set: the engine adds it in the move.
pub(crate) fn push_touch(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, other: u16) {
    let Some((speed, movedir, flags)) = eng.ent(ent).map(|v| (v.speed, v.movedir, v.spawnflags))
    else {
        return;
    };
    let Some(v) = eng.ent_mut(other) else {
        return;
    };
    if matches!(
        v.movetype,
        MOVETYPE_NONE | MOVETYPE_PUSH | MOVETYPE_NOCLIP | MOVETYPE_FOLLOW
    ) {
        return;
    }
    if v.solid == SOLID_NOT || v.solid == SOLID_BSP {
        return;
    }
    // The product is rounded only where it is stored: once, with the sum.
    let push = movedir.map(|d| f64::from(speed) * f64::from(d));
    if flags & SF_TRIGGER_PUSH_ONCE != 0 {
        for (vel, p) in v.velocity.iter_mut().zip(push) {
            *vel = plus(*vel, p);
        }
        if v.velocity[2] > 0.0 {
            v.flags &= !FL_ONGROUND;
        }
        util_remove(state, eng, ent);
    } else {
        v.basevelocity = if v.flags & FL_BASEVELOCITY != 0 {
            [0, 1, 2].map(|k| plus(v.basevelocity[k], push[k]))
        } else {
            push.map(|p| p as f32)
        };
        v.flags |= FL_BASEVELOCITY;
    }
}

/// Its `master` key is CBaseToggle's. An empty `landmark` is no landmark.
pub(crate) fn trigger_teleport_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerTeleport);
    let landmark = keys
        .iter()
        .rfind(|(k, v)| k == "landmark" && !v.is_empty())
        .map(|(_, v)| alloc_string(v));
    if let Some(landmark) = landmark {
        game.teleport_landmarks.insert(ent, landmark);
    }
    toggle::read_keys(game, ent, keys);
    init_trigger(eng, ent);
    true
}

/// A client or monster the spawnflags allow, with the master triggered, goes to the first
/// entity named by the target. A player is raised by -mins.z, as its origin is its centre; with
/// a landmark it keeps its place relative to the landmark instead. Everything is raised one unit
/// more. The toucher leaves the ground. Unless the spawnflags keep them, it takes the
/// destination's angles (a player its view angles too, with fixangle set), and its velocity and
/// base velocity are zeroed. A kept velocity can be turned to the destination's yaw.
pub(crate) fn teleport_touch(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(toucher) = eng.ent(other) else {
        return;
    };
    if toucher.flags & (FL_CLIENT | FL_MONSTER) == 0 {
        return;
    }
    let monster = toucher.flags & FL_MONSTER != 0;
    if let Some(master) = state.toggles.get(&ent).and_then(|t| t.master.as_deref()) {
        if !toggle::master_triggered(state, players, eng, master, Some(other)) {
            return;
        }
    }
    let Some((spawnflags, target)) = eng.ent(ent).map(|v| (v.spawnflags, v.target.clone())) else {
        return;
    };
    if spawnflags & SF_TRIGGER_ALLOWMONSTERS == 0 && monster {
        return;
    }
    if spawnflags & SF_TRIGGER_NOCLIENTS != 0 && crate::questions::asked_player(hooks, eng, other) {
        return;
    }
    // FNullEnt: no match, or the world.
    let Some(dest) = eng
        .find_entity_by_string(None, EntField::TargetName, &target)
        .filter(|&d| d != 0)
    else {
        return;
    };
    let Some((to, angles)) = eng.ent(dest).map(|v| (v.origin, v.angles)) else {
        return;
    };
    // The sums are rounded only when the origin is stored.
    let mut tmp = to.map(f64::from);
    if crate::questions::asked_player(hooks, eng, other) {
        let landmark = state.teleport_landmarks.get(&ent).and_then(|name| {
            eng.find_entity_by_string(None, EntField::TargetName, name)
                .filter(|&l| l != 0)
        });
        let Some((origin, mins)) = eng.ent(other).map(|v| (v.origin, v.mins)) else {
            return;
        };
        if let Some(mark) = landmark.and_then(|l| eng.ent(l)) {
            let diff = unrounded(origin, mark.origin);
            tmp = [0, 1, 2].map(|k| diff[k] + tmp[k]);
            tmp[2] -= 1.0;
        } else {
            tmp[2] -= f64::from(mins[2]);
        }
    }
    tmp[2] += 1.0;
    if let Some(v) = eng.ent_mut(other) {
        v.flags &= !FL_ONGROUND;
    }
    eng.set_origin(other, tmp.map(|c| c as f32));
    let player = spawnflags & SF_TELEPORT_KEEP_ANGLES == 0
        && crate::questions::asked_player(hooks, eng, other);
    let Some(v) = eng.ent_mut(other) else {
        return;
    };
    if spawnflags & SF_TELEPORT_KEEP_ANGLES == 0 {
        v.angles = angles;
        if player {
            v.v_angle = angles;
        }
        v.fixangle = FIXANGLE_ABSOLUTE;
    }
    if spawnflags & SF_TELEPORT_KEEP_VELOCITY == 0 {
        v.velocity = [0.0; 3];
        v.basevelocity = [0.0; 3];
    } else if spawnflags & SF_TELEPORT_REDIRECT_VELOCITY_WITH_YAW_DESTINATION != 0 {
        let speed = toggle::length_2d_f64(v.velocity) as f32;
        let (forward, ..) = gs_pm::angle_vectors([0.0, angles[1], 0.0]);
        v.velocity[0] = forward[0] * speed;
        v.velocity[1] = forward[1] * speed;
    }
}

/// Its `gravity` key is the entvars field the touch copies.
pub(crate) fn trigger_gravity_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerGravity);
    init_trigger(eng, ent);
    true
}

pub(crate) fn gravity_touch(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    other: u16,
) {
    if !crate::questions::asked_player(hooks, eng, other) {
        return;
    }
    let Some(gravity) = eng.ent(ent).map(|v| v.gravity) else {
        return;
    };
    if let Some(v) = eng.ent_mut(other) {
        v.gravity = gravity;
    }
}

/// Spawn does nothing; the `m_iszNewTarget` key is kept, an empty string without it (string_t 0).
pub(crate) fn trigger_changetarget_spawn(
    game: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerChangeTarget);
    let new_target = last_value(keys, "m_iszNewTarget").map_or(String::new(), alloc_string);
    game.change_targets.insert(ent, new_target);
    true
}

/// The first entity named by the target takes the new target. The m_pGoalEnt a
/// monster's target clears is not ported: no ported monster reads it.
pub(crate) fn changetarget_use(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(new_target) = state.change_targets.get(&ent) else {
        return;
    };
    let Some(target) = eng.ent(ent).map(|v| v.target.clone()) else {
        return;
    };
    let Some(e) = eng
        .find_entity_by_string(None, EntField::TargetName, &target)
        .filter(|&e| e != 0)
    else {
        return;
    };
    if let Some(v) = eng.ent_mut(e) {
        v.target.clone_from(new_target);
    }
}

/// InitTrigger, after the two lines about a map or landmark that is missing.
pub(crate) fn trigger_changelevel_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerChangeLevel);
    crate::trigger::read_delay(game, ent, keys);
    let change = crate::changelevel::keys_of(eng, keys);
    if change.map.is_empty() {
        eng.alert_message(
            AlertType::Console,
            b"a trigger_changelevel doesn't have a map",
        );
    }
    if change.landmark.is_empty() {
        let text = format!(
            "trigger_changelevel to {} doesn't have a landmark",
            change.map
        );
        eng.alert_message(AlertType::Console, &text.raw());
    }
    game.changelevels.insert(ent, change);
    init_trigger(eng, ent);
    true
}

/// SET_MODEL sizes and links it, then its model is dropped.
pub(crate) fn trigger_transition_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerTransition);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.movetype = MOVETYPE_NONE;
    }
    set_own_model(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.model.clear();
        v.modelindex = 0;
    }
    true
}

/// MAKE_STRING_CLASS gives it the classname it has. Spawn does not call Precache, so
/// neither a map's fireanddie nor ChangeLevelNow's thinks on this map.
pub(crate) fn fireanddie_spawn(
    game: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FireAndDie);
    game.delays.insert(ent, delay_fields(keys));
    true
}

pub(crate) fn fireanddie_think(
    state: &mut GameState,
    actors: &mut crate::actors::Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    crate::fire::use_targets(state, actors, eng, ent, Some(ent), UseType::Toggle);
    util_remove(state, eng, ent);
}

/// LINK_ENTITY_TO_CLASS(trigger, CBaseTrigger). CBaseTrigger has no Spawn, so it is CBaseEntity's,
/// which does nothing: the entity is kept as the map left it.
pub(crate) fn trigger_spawn(
    game: &mut GameState,
    _eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::Trigger);
    true
}

/// In deathmatch it removes itself (REMOVE_ENTITY), and the factory frees it. Training leaves a
/// normal CBaseTrigger that waits for a player touch.
pub(crate) fn trigger_autosave_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if game.is_multiplayer() {
        return false;
    }
    init_trigger(eng, ent);
    toggle::read_keys(game, ent, keys);
    game.set_kind(ent, Kind::TriggerAutosave);
    true
}

/// In deathmatch it removes itself (REMOVE_ENTITY), and the factory frees it. Training accepts a
/// client touch unless SF_ENDSECTION_USEONLY leaves only its Use.
pub(crate) fn trigger_endsection_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    if game.is_multiplayer() {
        return false;
    }
    init_trigger(eng, ent);
    toggle::read_keys(game, ent, keys);
    let touch = eng
        .ent(ent)
        .is_none_or(|v| v.spawnflags & SF_ENDSECTION_USEONLY == 0);
    // The keys that make `pev->message` a string, if only an empty one.
    let named = keys.iter().any(|(k, _)| k == "section" || k == "message");
    game.set_kind(ent, Kind::TriggerEndSection { touch, named });
    true
}

/// A player past its master consumes the trigger and queues a server autosave. The touch is cleared
/// before removal in the original; `util_remove` makes its solid state unobservable immediately.
pub(crate) fn autosave_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    if !crate::questions::asked_player(actors.hooks, eng, other) {
        return;
    }
    if let Some(master) = state
        .toggles
        .get(&ent)
        .and_then(|row| row.master.as_deref())
    {
        if !toggle::master_triggered(state, actors.players, eng, master, Some(other)) {
            return;
        }
    }
    util_remove(state, eng, ent);
    eng.server_command("autosave\n");
}

/// IsNetClient: a player that is no bot, whatever its flags are.
fn is_net_client(players: &BTreeMap<u16, Player>, ent: u16) -> bool {
    players.get(&ent).is_some_and(|p| p.bot.is_none())
}

/// The shared tail of the two CTriggerEndSection methods: END_SECTION, then UTIL_Remove.
fn end_section(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let section = eng.ent(ent).map_or_else(String::new, |v| v.message.clone());
    let named = matches!(
        state.kind(ent),
        Some(Kind::TriggerEndSection { named: true, .. })
    );
    // A runtime writer of the entvars makes the string too.
    if named || !section.is_empty() {
        eng.end_section(&section);
    }
    util_remove(state, eng, ent);
}

pub(crate) fn endsection_touch(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let own = is_net_client(players, other);
    if !questions::is_net_player(hooks, eng, other, own) {
        return;
    }
    end_section(state, eng, ent);
}

pub(crate) fn endsection_use(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let refused = |other| {
        let own = is_net_client(players, other);
        !questions::is_net_player(hooks, eng, other, own)
    };
    if activator.is_some_and(refused) {
        return;
    }
    end_section(state, eng, ent);
}

/// It removes itself (REMOVE_ENTITY), and the factory frees it.
pub(crate) fn info_null_spawn(
    _game: &mut GameState,
    _eng: &mut dyn EngineApi,
    _ent: u16,
    _keys: &Keys,
) -> bool {
    false
}

/// info_landmark, LINK, inherits CPointEntity::Spawn: not solid.
pub(crate) fn info_landmark_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoLandmark);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    true
}

/// info_teleport_destination, LINK, inherits CPointEntity::Spawn: not solid.
pub(crate) fn info_teleport_destination_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoTeleportDestination);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    true
}

/// Its `density` key is kept, 0 when it is
/// below 0 or above 0.01 (the float compared as a double). `startdist` and `enddist` are
/// under `#if 0`.
pub(crate) fn env_fog_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::EnvFog);
    let density = last_value(keys, "density").map_or(0.0, |v| {
        let d = atof_f64(v) as f32;
        if d < 0.0 || f64::from(d) > 0.01 {
            0.0
        } else {
            d
        }
    });
    game.fogs.insert(ent, density);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NOCLIP;
        v.solid = SOLID_NOT;
        v.renderamt = 0.0;
        v.rendermode = RENDER_TRANS_TEXTURE;
    }
    true
}

/// The body of the Fog message the first env_fog sends a player at InitHUD
/// (CBasePlayer::UpdateClientData): the clamped render colour, then the density's four bytes. None
/// without an env_fog.
pub(crate) fn fog_message(state: &GameState, eng: &mut dyn EngineApi) -> Option<[u8; 7]> {
    let fog = eng.find_entity_by_string(None, EntField::ClassName, "env_fog")?;
    let color = eng.ent(fog)?.rendercolor;
    let density = state.fogs.get(&fog).copied().unwrap_or(0.0);
    let [r, g, b] = color.map(|c| (c as i32).clamp(0, 255) as u8);
    let d = density.to_le_bytes();
    Some([r, g, b, d[0], d[1], d[2], d[3]])
}

/// SF_CAMERA_PLAYER_POSITION, _TARGET and _TAKECONTROL.
const SF_CAMERA_PLAYER_POSITION: i32 = 1 << 0;
const SF_CAMERA_PLAYER_TARGET: i32 = 1 << 1;
const SF_CAMERA_PLAYER_TAKECONTROL: i32 = 1 << 2;

/// A trigger_camera's fields.
#[derive(Default)]
pub(crate) struct TriggerCamera {
    wait: f32,
    path_name: Option<String>,
    acceleration: f32,
    deceleration: f32,
    initial_speed: f32,
    target_speed: f32,
    on: bool,
    player: Option<EntRef>,
    target: Option<EntRef>,
    path: Option<EntRef>,
    return_time: f32,
    stop_time: f32,
    move_distance: f32,
}

/// The camera also stays in the intro-camera list
/// JoiningThink cycles through.
pub(crate) fn trigger_camera_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::TriggerCamera);
    game.delays.insert(ent, delay_fields(keys));
    let float = |name: &str| last_value(keys, name).map_or(0.0, atof);
    let mut row = TriggerCamera {
        wait: float("wait"),
        path_name: last_value(keys, "moveto").map(alloc_string),
        acceleration: float("acceleration"),
        deceleration: float("deceleration"),
        ..TriggerCamera::default()
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NOCLIP;
        v.solid = SOLID_NOT;
        v.renderamt = 0.0;
        v.rendermode = RENDER_TRANS_TEXTURE;
        row.initial_speed = v.speed;
    }
    if row.acceleration == 0.0 {
        row.acceleration = 500.0;
    }
    if row.deceleration == 0.0 {
        row.deceleration = 500.0;
    }
    game.cameras.insert(ent, row);
    true
}

/// FL_FROZEN off when control is given back.
fn enable_control(eng: &mut dyn EngineApi, player: u16, control: bool) {
    if let Some(v) = eng.ent_mut(player) {
        if control {
            v.flags &= !FL_FROZEN;
        } else {
            v.flags |= FL_FROZEN;
        }
    }
}

fn reset_player_max_speed(actors: &Actors<'_>, eng: &mut dyn EngineApi, player: u16) {
    if let Some(p) = actors.players.get(&player) {
        crate::player::spawn::reset_max_speed(eng, player, p, actors.rules, actors.hooks);
    }
}

fn approach(target: f32, value: f32, speed: f32) -> f32 {
    let delta = f64::from(target) - f64::from(value);
    if delta > f64::from(speed) {
        value + speed
    } else if delta < -f64::from(speed) {
        value - speed
    } else {
        target
    }
}

/// A non-player activator is replaced by edict 1. A `moveto` that names nothing makes the
/// world the path, because the engine's search gives edict 0 when it finds nothing.
pub(crate) fn trigger_camera_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
    use_type: UseType,
) {
    let Some(row) = state.cameras.get_mut(&ent) else {
        return;
    };
    if !should_toggle(use_type, row.on) {
        return;
    }
    row.on = !row.on;
    let now = eng.time();
    if !row.on {
        row.return_time = now;
        if let Some(a) = activator.filter(|&a| crate::questions::asked_player(actors.hooks, eng, a))
        {
            reset_player_max_speed(actors, eng, a);
        }
        return;
    }
    let activator = activator
        .filter(|&a| crate::questions::asked_player(actors.hooks, eng, a))
        .unwrap_or(1);
    row.player = EntRef::new(eng, activator);
    row.return_time = now + row.wait;
    row.target_speed = row.initial_speed;
    let initial = row.initial_speed;
    let flags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    row.target = if flags & SF_CAMERA_PLAYER_TARGET != 0 {
        row.player
    } else {
        get_next_target(actors.hooks, eng, ent).and_then(|t| EntRef::new(eng, t))
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = initial;
    }
    if row.target.is_none() {
        return;
    }
    if crate::questions::asked_player(actors.hooks, eng, activator) {
        crate::player::spawn::set_client_maxspeed(eng, activator, 0.001);
    }
    if flags & SF_CAMERA_PLAYER_TAKECONTROL != 0 {
        enable_control(eng, activator, false);
    }
    let path = row.path_name.as_deref().map(|name| {
        eng.find_entity_by_string(None, EntField::TargetName, name)
            .unwrap_or(0)
    });
    row.path = path.and_then(|p| EntRef::new(eng, p));
    row.stop_time = now;
    if let Some(p) = path {
        let speed = eng.ent(p).map_or(0.0, |v| v.speed);
        if speed != 0.0 {
            row.target_speed = speed;
        }
    }
    if let Some(p) = path {
        let delay = get_delay(actors.hooks, state, eng, p);
        if let Some(row) = state.cameras.get_mut(&ent) {
            row.stop_time += delay;
        }
    }
    let (a_origin, a_view_ofs, a_angles, a_velocity, model) = eng.ent(activator).map_or(
        ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], String::new()),
        |v| (v.origin, v.view_ofs, v.angles, v.velocity, v.model.clone()),
    );
    if flags & SF_CAMERA_PLAYER_POSITION != 0 {
        eng.set_origin(ent, std::array::from_fn(|i| a_origin[i] + a_view_ofs[i]));
        if let Some(v) = eng.ent_mut(ent) {
            v.angles = [-a_angles[0], a_angles[1], 0.0];
            v.velocity = a_velocity;
        }
    } else if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
    }
    eng.set_view(activator, ent);
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now;
    }
    if let Some(row) = state.cameras.get_mut(&ent) {
        row.move_distance = 0.0;
    }
    camera_move(state, actors, eng, ent);
}

/// The camera turns toward its target each frame, until the target is gone or the wait
/// is over; then the player gets its view and control back and the targets fire.
pub(crate) fn trigger_camera_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(row) = state.cameras.get(&ent) else {
        return;
    };
    let Some(player) = row.player.and_then(|p| p.get(eng)) else {
        return;
    };
    let target = row.target.and_then(|t| t.get(eng));
    let now = eng.time();
    let Some(target) = target.filter(|_| row.return_time >= now) else {
        if crate::questions::asked_alive(actors.hooks, eng, player) {
            eng.set_view(player, player);
            enable_control(eng, player, true);
            reset_player_max_speed(actors, eng, player);
        }
        use_targets(state, actors, eng, ent, Some(ent), UseType::Toggle);
        if let Some(v) = eng.ent_mut(ent) {
            v.avelocity = [0.0; 3];
        }
        if let Some(row) = state.cameras.get_mut(&ent) {
            row.on = false;
        }
        return;
    };
    let target_origin = eng.ent(target).map_or([0.0; 3], |v| v.origin);
    let frametime = f64::from(eng.frametime());
    if let Some(v) = eng.ent_mut(ent) {
        let mut goal = vector_angles(std::array::from_fn(|i| target_origin[i] - v.origin[i]));
        goal[0] = -goal[0];
        // The turned yaw stays on the x87 stack for dy; only the field is rounded.
        let mut yaw = f64::from(v.angles[1]);
        if yaw > 360.0 {
            yaw -= 360.0;
            v.angles[1] = yaw as f32;
        }
        if yaw < 0.0 {
            yaw += 360.0;
            v.angles[1] = yaw as f32;
        }
        // real_t dx and dy, never rounded to a float.
        let wrap = |d: f64| {
            let d = if d < -180.0 { d + 360.0 } else { d };
            if d > 180.0 {
                d - 360.0
            } else {
                d
            }
        };
        let dx = wrap(f64::from(goal[0]) - f64::from(v.angles[0]));
        let dy = wrap(f64::from(goal[1]) - yaw);
        v.avelocity[0] = (dx * 40.0 * frametime) as f32;
        v.avelocity[1] = (dy * 40.0 * frametime) as f32;
        if v.spawnflags & SF_CAMERA_PLAYER_TAKECONTROL == 0 {
            let [x, y, z] = v.velocity.map(|c| f64::from(c) * f64::from(0.8_f32));
            v.velocity = if (x * x + y * y + z * z).sqrt() < 10.0 {
                [0.0; 3]
            } else {
                [x, y, z].map(|c| c as f32)
            };
        }
        v.nextthink = now;
    }
    camera_move(state, actors, eng, ent);
}

/// Along a path the camera heads for each corner in turn, firing its pass target,
/// easing its speed toward the corner's.
fn camera_move(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(mut path) = state
        .cameras
        .get(&ent)
        .and_then(|r| r.path)
        .and_then(|p| p.get(eng))
    else {
        return;
    };
    let frametime = eng.frametime();
    let now = eng.time();
    let speed = eng.ent(ent).map_or(0.0, |v| v.speed);
    let Some(row) = state.cameras.get_mut(&ent) else {
        return;
    };
    row.move_distance =
        (f64::from(row.move_distance) - f64::from(speed) * f64::from(frametime)) as f32;
    if row.move_distance <= 0.0 {
        crate::functrain::fire_pass_target(state, actors, eng, ent, path);
        let next = get_next_target(actors.hooks, eng, path);
        let Some(row) = state.cameras.get_mut(&ent) else {
            return;
        };
        row.path = next.and_then(|n| EntRef::new(eng, n));
        match next {
            None => {
                if let Some(v) = eng.ent_mut(ent) {
                    v.velocity = [0.0; 3];
                }
            }
            Some(n) => {
                path = n;
                let (path_speed, path_origin) = eng
                    .ent(path)
                    .map_or((0.0, [0.0; 3]), |v| (v.speed, v.origin));
                if path_speed != 0.0 {
                    row.target_speed = path_speed;
                }
                let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
                let delta = unrounded(path_origin, origin);
                row.move_distance = toggle::length_f64(delta) as f32;
                if let Some(v) = eng.ent_mut(ent) {
                    v.movedir = unit(delta);
                }
                let delay = get_delay(actors.hooks, state, eng, path);
                if let Some(row) = state.cameras.get_mut(&ent) {
                    row.stop_time = now + delay;
                }
            }
        }
    }
    let Some(row) = state.cameras.get(&ent) else {
        return;
    };
    let (stop_time, target_speed, accel, decel) = (
        row.stop_time,
        row.target_speed,
        row.acceleration,
        row.deceleration,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.speed = if stop_time > now {
            approach(0.0, v.speed, decel * frametime)
        } else {
            approach(target_speed, v.speed, accel * frametime)
        };
        // real_t fraction. Only the new velocity is rounded.
        let fraction = 2.0 * f64::from(frametime);
        let speed = f64::from(v.speed);
        v.velocity = std::array::from_fn(|i| {
            let turn = f64::from(v.movedir[i]) * speed * fraction;
            (turn + f64::from(v.velocity[i]) * (1.0 - fraction)) as f32
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changelevel::{changelevel_touch, SF_CHANGELEVEL_USEONLY};
    use crate::consts::{FL_SPECTATOR, MOVETYPE_STEP, MOVETYPE_WALK, SOLID_BBOX, SOLID_SLIDEBOX};
    use crate::double::Double;
    use crate::entity::RulesMode;
    use crate::fire::use_entity;
    use crate::kind::UseType;
    use crate::Game;
    use gs_hooks::surface::{CvarRef, GameDll};

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The keys of edict `e`, stored in its entvars first as DispatchKeyValue does.
    fn keyed(eng: &mut Double, e: u16, list: &[(&str, &str)]) -> Vec<(String, String)> {
        for (k, v) in list {
            crate::entvars::apply(eng, e, k, v);
        }
        pairs(list)
    }

    /// A walking player on the ground at edict `e`.
    fn player(eng: &mut Double, e: u16) {
        let v = eng.ent_mut(e).expect("an edict");
        v.flags = FL_CLIENT | FL_ONGROUND;
        v.movetype = MOVETYPE_WALK;
        v.solid = SOLID_SLIDEBOX;
        v.mins = [-16.0, -16.0, -36.0];
    }

    /// A push field: speed * movedir is the player's base velocity, added to one set
    /// this frame, and FL_BASEVELOCITY is set. Zero angles push along +X at 100.
    #[test]
    fn trigger_push_sets_the_base_velocity() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        let k = keyed(&mut eng, 9, &[]);
        assert!(trigger_push_spawn(&mut state, &mut eng, 9, &k));
        let v = eng.ent(9).expect("an edict");
        assert_eq!(
            (v.speed, v.solid, v.angles),
            (100.0, SOLID_TRIGGER, [0.0; 3])
        );
        let dir = v.movedir;
        assert!(
            (dir[0] - 1.0).abs() < 1e-6 && dir[1].abs() < 1e-6,
            "{dir:?}"
        );

        push_touch(&mut state, &mut eng, 9, 1);
        let p = eng.ent(1).expect("an edict");
        assert_ne!(p.flags & FL_BASEVELOCITY, 0);
        assert_eq!(p.basevelocity, dir.map(|d| 100.0 * d));
        assert_eq!(p.velocity, [0.0; 3], "the engine adds the base velocity");
        push_touch(&mut state, &mut eng, 9, 1);
        let p = eng.ent(1).expect("an edict");
        assert_eq!(p.basevelocity, dir.map(|d| 200.0 * d));
        assert!(!eng.removed.contains(&9));

        // A thing that does not move is not pushed.
        let v = eng.ent_mut(2).expect("an edict");
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_BBOX;
        push_touch(&mut state, &mut eng, 9, 2);
        assert_eq!(eng.ent(2).expect("an edict").basevelocity, [0.0; 3]);
    }

    /// A used trigger_camera freezes its player (TAKECONTROL), turns toward its target at 40 times
    /// the angle left per second of frame, and once the wait is over gives control back and stops
    /// turning.
    #[test]
    fn a_used_trigger_camera_follows_its_target_until_the_wait_is_over() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        let mut tables = crate::actors::Tables::with_players(&[1]);
        player(&mut eng, 1);
        eng.ent_mut(1).expect("an edict").health = 100.0;
        eng.ent_mut(12).expect("an edict").targetname = "spot".into();
        eng.ent_mut(12).expect("an edict").origin = [0.0, 100.0, 0.0];
        {
            let v = eng.ent_mut(9).expect("an edict");
            v.spawnflags = SF_CAMERA_PLAYER_TAKECONTROL;
            v.target = "spot".into();
        }
        let k = keyed(&mut eng, 9, &[("wait", "2")]);
        assert!(trigger_camera_spawn(&mut state, &mut eng, 9, &k));
        eng.set_time(10.0);
        eng.frametime = 0.1;
        use_entity(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            9,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
        let p = eng.ent(1).expect("player");
        assert_eq!(p.maxspeed, 0.001);
        assert_ne!(p.flags & FL_FROZEN, 0);
        assert_eq!(eng.ent(9).expect("camera").nextthink, 10.0);

        trigger_camera_think(&mut state, &mut tables.actors(), &mut eng, 9);
        assert_eq!(eng.ent(9).expect("camera").avelocity, [0.0, 360.0, 0.0]);

        eng.set_time(12.5);
        trigger_camera_think(&mut state, &mut tables.actors(), &mut eng, 9);
        assert_eq!(eng.ent(1).expect("player").flags & FL_FROZEN, 0);
        assert_eq!(eng.ent(9).expect("camera").avelocity, [0.0; 3]);
        assert!(!state.cameras[&9].on);
    }

    /// A `moveto` that names nothing makes the world the path: its message fires and, as it has no
    /// target, the velocity copied from the player is cleared. With no `moveto` the camera keeps
    /// that velocity.
    #[test]
    fn a_camera_whose_moveto_names_nothing_takes_the_world_as_its_path() {
        for (keys, velocity, fired) in [
            (&[("wait", "2"), ("moveto", "nowhere")][..], [0.0; 3], true),
            (&[("wait", "2")][..], [30.0, 0.0, 0.0], false),
        ] {
            let mut eng = Double::new(40);
            let mut state = GameState::default();
            let mut tables = crate::actors::Tables::with_players(&[1]);
            player(&mut eng, 1);
            eng.ent_mut(1).expect("an edict").velocity = [30.0, 0.0, 0.0];
            eng.ent_mut(0).expect("the world").message = "spare".into();
            eng.ent_mut(12).expect("an edict").targetname = "spot".into();
            eng.ent_mut(13).expect("an edict").targetname = "spare".into();
            assert!(trigger_camera_spawn(&mut state, &mut eng, 13, &pairs(&[])));
            let v = eng.ent_mut(9).expect("an edict");
            v.spawnflags = SF_CAMERA_PLAYER_POSITION;
            v.target = "spot".into();
            let k = keyed(&mut eng, 9, keys);
            assert!(trigger_camera_spawn(&mut state, &mut eng, 9, &k));
            eng.set_time(10.0);
            use_entity(
                &mut state,
                &mut tables.actors(),
                &mut eng,
                9,
                Some(1),
                Some(1),
                UseType::Toggle,
            );
            assert_eq!(eng.ent(9).expect("camera").velocity, velocity, "{keys:?}");
            assert_eq!(state.cameras[&13].on, fired, "{keys:?}");
        }
    }

    /// SF_TRIGGER_PUSH_ONCE adds the push to the velocity, takes the player off the
    /// ground when it goes up, and removes the trigger. START_OFF starts it not solid,
    /// and its Use (ToggleUse) turns it on.
    #[test]
    fn trigger_push_once_adds_velocity_and_is_removed() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        eng.ent_mut(1).expect("an edict").velocity = [10.0, 0.0, 0.0];
        {
            let v = eng.ent_mut(9).expect("an edict");
            v.spawnflags = SF_TRIGGER_PUSH_ONCE | SF_TRIGGER_PUSH_START_OFF;
            v.angles = [0.0, -1.0, 0.0];
        }
        let k = keyed(&mut eng, 9, &[("speed", "300")]);
        trigger_push_spawn(&mut state, &mut eng, 9, &k);
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_NOT);
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            None,
            None,
            UseType::Toggle,
        );
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_TRIGGER);

        push_touch(&mut state, &mut eng, 9, 1);
        let p = eng.ent(1).expect("an edict");
        assert_eq!(p.velocity, [10.0, 0.0, 300.0]);
        assert_eq!(p.flags & FL_ONGROUND, 0);
        assert_eq!(p.flags & FL_BASEVELOCITY, 0);
        assert!(eng.marked_for_removal(9));
    }

    /// The player goes to the destination raised by -mins.z + 1, takes its angles as
    /// angles and view angles with fixangle 1, leaves the ground and stops.
    #[test]
    fn trigger_teleport_moves_a_player_to_its_destination() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        {
            let v = eng.ent_mut(1).expect("an edict");
            v.velocity = [100.0, 0.0, 0.0];
            v.basevelocity = [5.0, 0.0, 0.0];
        }
        {
            let v = eng.ent_mut(12).expect("an edict");
            v.targetname = "dst".into();
            v.origin = [100.0, 200.0, 300.0];
            v.angles = [0.0, 90.0, 0.0];
        }
        info_teleport_destination_spawn(&mut state, &mut eng, 12, &pairs(&[]));
        assert_eq!(eng.ent(12).expect("an edict").solid, SOLID_NOT);
        eng.ent_mut(9).expect("an edict").target = "dst".into();
        assert!(trigger_teleport_spawn(&mut state, &mut eng, 9, &pairs(&[])));

        teleport_touch(
            &Default::default(),
            &state,
            &BTreeMap::new(),
            &mut eng,
            9,
            1,
        );
        let p = eng.ent(1).expect("an edict");
        assert_eq!(p.origin, [100.0, 200.0, 337.0]);
        assert_eq!(p.angles, [0.0, 90.0, 0.0]);
        assert_eq!(p.v_angle, [0.0, 90.0, 0.0]);
        assert_eq!(p.fixangle, FIXANGLE_ABSOLUTE);
        assert_eq!(p.velocity, [0.0; 3]);
        assert_eq!(p.basevelocity, [0.0; 3]);
        assert_eq!(p.flags & FL_ONGROUND, 0);
    }

    /// A monster needs SF_TRIGGER_ALLOWMONSTERS and is not raised by its mins. A
    /// spectator is not a player, so it is not raised and its view angles stay.
    /// SF_TRIGGER_NOCLIENTS keeps players out.
    #[test]
    fn trigger_teleport_spawnflags_and_monsters() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        {
            let v = eng.ent_mut(12).expect("an edict");
            v.targetname = "dst".into();
            v.origin = [0.0, 0.0, 50.0];
            v.angles = [0.0, 45.0, 0.0];
        }
        {
            let v = eng.ent_mut(20).expect("an edict");
            v.flags = FL_MONSTER;
            v.movetype = MOVETYPE_STEP;
            v.mins = [-16.0, -16.0, 0.0];
        }
        eng.ent_mut(9).expect("an edict").target = "dst".into();
        trigger_teleport_spawn(&mut state, &mut eng, 9, &pairs(&[]));
        teleport_touch(
            &Default::default(),
            &state,
            &BTreeMap::new(),
            &mut eng,
            9,
            20,
        );
        assert_eq!(
            eng.ent(20).expect("an edict").origin,
            [0.0; 3],
            "no monsters"
        );

        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_ALLOWMONSTERS;
        teleport_touch(
            &Default::default(),
            &state,
            &BTreeMap::new(),
            &mut eng,
            9,
            20,
        );
        assert_eq!(eng.ent(20).expect("an edict").origin, [0.0, 0.0, 51.0]);

        player(&mut eng, 2);
        eng.ent_mut(2).expect("an edict").flags |= FL_SPECTATOR;
        teleport_touch(
            &Default::default(),
            &state,
            &BTreeMap::new(),
            &mut eng,
            9,
            2,
        );
        let p = eng.ent(2).expect("an edict");
        assert_eq!(p.origin, [0.0, 0.0, 51.0], "a spectator is not raised");
        assert_eq!(p.v_angle, [0.0; 3]);
        assert_eq!(p.angles, [0.0, 45.0, 0.0]);

        player(&mut eng, 3);
        eng.ent_mut(9).expect("an edict").spawnflags = SF_TRIGGER_NOCLIENTS;
        teleport_touch(
            &Default::default(),
            &state,
            &BTreeMap::new(),
            &mut eng,
            9,
            3,
        );
        assert_eq!(eng.ent(3).expect("an edict").origin, [0.0; 3]);
    }

    /// trigger_gravity gives a player the gravity EntvarsKeyvalue already put on
    /// the trigger. Anything else keeps its own.
    #[test]
    fn trigger_gravity_sets_the_player_gravity() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        eng.ent_mut(1).expect("an edict").gravity = 1.0;
        eng.ent_mut(20).expect("an edict").gravity = 1.0;
        let keys = keyed(&mut eng, 9, &[("gravity", "0.25")]);
        trigger_gravity_spawn(&mut state, &mut eng, 9, &keys);
        assert_eq!(state.kind(9), Some(Kind::TriggerGravity));
        gravity_touch(&mut eng, &Default::default(), 9, 1);
        gravity_touch(&mut eng, &Default::default(), 9, 20);
        assert_eq!(eng.ent(1).expect("an edict").gravity, 0.25);
        assert_eq!(eng.ent(20).expect("an edict").gravity, 1.0);
    }

    /// trigger_changetarget sets the target of the first entity its target names.
    #[test]
    fn trigger_changetarget_sets_the_new_target() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        for e in [12u16, 13] {
            let v = eng.ent_mut(e).expect("an edict");
            v.targetname = "door".into();
            v.target = "old".into();
        }
        eng.ent_mut(9).expect("an edict").target = "door".into();
        let keys = pairs(&[("m_iszNewTarget", "new")]);
        assert!(trigger_changetarget_spawn(&mut state, &mut eng, 9, &keys));
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            None,
            None,
            UseType::Toggle,
        );
        assert_eq!(eng.ent(12).expect("an edict").target, "new");
        assert_eq!(
            eng.ent(13).expect("an edict").target,
            "old",
            "only the first"
        );
    }

    /// func_friction sets modifier / 100 as the friction of what touches it, except a
    /// bouncing thing.
    #[test]
    fn func_friction_sets_the_friction() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        eng.ent_mut(20).expect("an edict").movetype = MOVETYPE_BOUNCE;
        eng.ent_mut(20).expect("an edict").friction = 1.0;
        func_friction_spawn(&mut state, &mut eng, 9, &pairs(&[("modifier", "35")]));
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_TRIGGER);
        friction_touch(&state, &mut eng, 9, 1);
        friction_touch(&state, &mut eng, 9, 20);
        let want = (35.0f64 / 100.0) as f32;
        assert_eq!(eng.ent(1).expect("an edict").friction, want);
        assert_eq!(eng.ent(20).expect("an edict").friction, 1.0);
    }

    /// trigger_monsterjump throws a monster along +X at 200 and 150 up, and turns off at
    /// its next think. A player is not thrown. With a name it starts off, and Use
    /// toggles it.
    #[test]
    fn trigger_monsterjump_tosses_a_monster_once() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        {
            let v = eng.ent_mut(20).expect("an edict");
            v.flags = FL_MONSTER | FL_ONGROUND;
            v.origin = [0.0, 0.0, 10.0];
        }
        trigger_monsterjump_spawn(&mut state, &mut eng, 9, &pairs(&[]));
        assert_eq!(
            state.kind(9),
            Some(Kind::TriggerMonsterJump { toggled: false })
        );
        eng.set_time(2.0);
        monsterjump_touch(&mut eng, 9, 1);
        assert_eq!(eng.ent(1).expect("an edict").velocity, [0.0; 3]);
        monsterjump_touch(&mut eng, 9, 20);
        let m = eng.ent(20).expect("an edict");
        assert_eq!(m.origin, [0.0, 0.0, 11.0]);
        assert_eq!(m.velocity, [200.0, 0.0, 150.0]);
        assert_eq!(m.flags & FL_ONGROUND, 0);
        assert_eq!(eng.ent(9).expect("an edict").nextthink, 2.0);
        monsterjump_think(&mut eng, 9);
        assert_eq!(eng.ent(9).expect("an edict").solid, SOLID_NOT);

        eng.ent_mut(10).expect("an edict").targetname = "mj".into();
        trigger_monsterjump_spawn(&mut state, &mut eng, 10, &pairs(&[]));
        assert_eq!(eng.ent(10).expect("an edict").solid, SOLID_NOT);
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            10,
            None,
            None,
            UseType::Toggle,
        );
        assert_eq!(eng.ent(10).expect("an edict").solid, SOLID_TRIGGER);
    }

    /// The CD triggers play or stop the mp3 of their track and are removed. A track out of range
    /// sends nothing and still removes the trigger.
    #[test]
    fn cd_audio_plays_the_track_and_is_removed() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        player(&mut eng, 1);
        let k = keyed(&mut eng, 9, &[("health", "7")]);
        trigger_cdaudio_spawn(&mut state, &mut eng, 9, &k);
        cdaudio_touch(&mut state, &mut eng, &Default::default(), 9, 20);
        assert!(eng.stuffs.is_empty(), "a non-player does not play it");
        cdaudio_touch(&mut state, &mut eng, &Default::default(), 9, 1);
        assert_eq!(
            eng.stuffs,
            vec![(1, "mp3 play media/Suspense01.mp3\n".to_string())]
        );
        assert!(eng.marked_for_removal(9));

        let k = keyed(&mut eng, 10, &[("health", "-1")]);
        trigger_cdaudio_spawn(&mut state, &mut eng, 10, &k);
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            10,
            None,
            Some(1),
            UseType::Toggle,
        );
        assert_eq!(eng.stuffs[1], (1, "mp3 stop\n".to_string()));

        let k = keyed(&mut eng, 11, &[("health", "30")]);
        trigger_cdaudio_spawn(&mut state, &mut eng, 11, &k);
        cdaudio_touch(&mut state, &mut eng, &Default::default(), 11, 1);
        assert_eq!(eng.stuffs.len(), 2);
        assert!(eng.marked_for_removal(11));

        // Track 29 is one past the end of the 29-entry table, so it sends nothing.
        let k = keyed(&mut eng, 13, &[("health", "29")]);
        trigger_cdaudio_spawn(&mut state, &mut eng, 13, &k);
        cdaudio_touch(&mut state, &mut eng, &Default::default(), 13, 1);
        assert_eq!(eng.stuffs.len(), 2);

        // target_cdaudio with radius 100 thinks one second on, and plays to edict 1
        // once it is near.
        eng.set_time(1.0);
        eng.ent_mut(1).expect("an edict").origin = [150.0, 0.0, 0.0];
        assert!(!target_cdaudio_key_value(
            &mut eng,
            12,
            "radius_suffix",
            "50"
        ));
        assert_eq!(
            eng.ent(12).expect("an edict").scale,
            0.0,
            "only the exact radius key belongs to CTargetCDAudio"
        );
        assert!(crate::entvars::apply(&mut eng, 12, "scale", "50"));
        assert_eq!(eng.ent(12).expect("an edict").scale, 50.0);
        let keys = keyed(&mut eng, 12, &[("health", "12"), ("radius", "100")]);
        target_cdaudio_key_value(&mut eng, 12, "radius", "100");
        assert_eq!(eng.ent(12).expect("an edict").scale, 100.0);
        target_cdaudio_spawn(&mut state, &mut eng, 12, &keys);
        assert_eq!(eng.ent(12).expect("an edict").nextthink, 2.0);
        eng.set_time(2.0);
        target_cdaudio_think(&mut state, &mut eng, 12);
        assert_eq!(eng.ent(12).expect("an edict").nextthink, 2.5);
        assert_eq!(eng.stuffs.len(), 2, "player 1 is too far");
        eng.ent_mut(1).expect("an edict").origin = [100.0, 0.0, 0.0];
        target_cdaudio_think(&mut state, &mut eng, 12);
        assert_eq!(
            eng.stuffs[2],
            (1, "mp3 play media/Half-Life04.mp3\n".to_string())
        );
        assert!(eng.marked_for_removal(12));
    }

    /// The single-player classes in deathmatch: trigger_autosave, trigger_endsection
    /// and info_null free themselves. trigger_changelevel is a hidden trigger whose
    /// use does nothing. trigger_transition loses its model. A map fireanddie
    /// does not schedule its own think.
    #[test]
    fn single_player_classes_do_what_the_original_does_in_deathmatch() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        let none = pairs(&[]);
        assert!(!trigger_autosave_spawn(&mut state, &mut eng, 9, &none));
        assert!(!trigger_endsection_spawn(&mut state, &mut eng, 9, &none));
        assert!(!info_null_spawn(&mut state, &mut eng, 9, &none));

        player(&mut eng, 1);
        let keys = pairs(&[("map", "de_dust2"), ("landmark", "lm")]);
        assert!(trigger_changelevel_spawn(&mut state, &mut eng, 10, &keys));
        let v = eng.ent(10).expect("an edict");
        assert_eq!((v.solid, v.nextthink), (SOLID_TRIGGER, 0.0));
        use_entity(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            10,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
        assert!(eng.removed.is_empty());
        assert!(eng.level_changes.is_empty());

        eng.ent_mut(11).expect("an edict").model = "*3".into();
        assert!(trigger_transition_spawn(&mut state, &mut eng, 11, &none));
        let v = eng.ent(11).expect("an edict");
        assert_eq!(
            (v.solid, v.model.as_str(), v.modelindex),
            (SOLID_NOT, "", 0)
        );

        assert!(fireanddie_spawn(
            &mut state,
            &mut eng,
            12,
            &pairs(&[("delay", "1")])
        ));
        assert_eq!(eng.ent(12).expect("an edict").nextthink, 0.0);
        assert!(trigger_spawn(&mut state, &mut eng, 13, &none));
        assert!(info_landmark_spawn(&mut state, &mut eng, 14, &none));
        assert_eq!(eng.ent(14).expect("an edict").solid, SOLID_NOT);
    }

    /// Out of deathmatch a player's touch changes the level: the changetarget's fireanddie is
    /// made, the targets fire, and the landmark's name goes with the map. A second touch at
    /// the same time does nothing.
    #[test]
    fn a_touch_of_trigger_changelevel_changes_the_level_in_training() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        state.rules_mode = RulesMode::Training;
        eng.set_time(5.0);
        player(&mut eng, 1);
        eng.ent_mut(1).expect("an edict").origin = [1.0, 2.0, 3.0];
        keyed(
            &mut eng,
            14,
            &[("classname", "info_landmark"), ("targetname", "lm")],
        );
        let keys = pairs(&[
            ("map", "c1a1"),
            ("landmark", "lm"),
            ("changetarget", "later"),
            ("changedelay", "2"),
        ]);
        assert!(trigger_changelevel_spawn(&mut state, &mut eng, 10, &keys));
        let mut tables = crate::actors::Tables::with_players(&[1]);
        let actors = &mut tables.actors();
        changelevel_touch(&mut state, actors, &mut eng, 10, 1);
        changelevel_touch(&mut state, actors, &mut eng, 10, 1);
        let want = ("c1a1".to_string(), Some("lm".to_string()));
        assert_eq!(eng.level_changes, [want]);
        let made = (1..40)
            .find(|&e| state.kind(e) == Some(Kind::FireAndDie))
            .expect("a fireanddie");
        let v = eng.ent(made).expect("an edict");
        assert_eq!((v.target.as_str(), v.origin), ("later", [1.0, 2.0, 3.0]));
        assert_eq!(state.delays[&made].delay, 2.0);
    }

    /// A trigger_transition of the landmark's name that the player is outside of stops the
    /// change; USEONLY stops the touch, and only a named trigger is used.
    #[test]
    fn trigger_changelevel_refuses_as_the_source_does() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        state.rules_mode = RulesMode::Training;
        eng.set_time(5.0);
        player(&mut eng, 1);
        let mut tables = crate::actors::Tables::with_players(&[1]);
        let actors = &mut tables.actors();
        let keys = pairs(&[("map", "c1a1"), ("landmark", "lm")]);
        eng.ent_mut(10).expect("an edict").spawnflags = SF_CHANGELEVEL_USEONLY;
        assert!(trigger_changelevel_spawn(&mut state, &mut eng, 10, &keys));
        changelevel_touch(&mut state, actors, &mut eng, 10, 1);
        use_entity(
            &mut state,
            actors,
            &mut eng,
            10,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
        assert!(eng.level_changes.is_empty());

        keyed(
            &mut eng,
            11,
            &[("classname", "trigger_transition"), ("targetname", "lm")],
        );
        let far = eng.ent_mut(11).expect("an edict");
        (far.absmin, far.absmax) = ([500.0; 3], [600.0; 3]);
        eng.ent_mut(10).expect("an edict").targetname = "go".into();
        assert!(trigger_changelevel_spawn(&mut state, &mut eng, 10, &keys));
        use_entity(
            &mut state,
            actors,
            &mut eng,
            10,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
        assert!(eng.level_changes.is_empty());
        eng.ent_mut(1).expect("an edict").absmax = [700.0; 3];
        eng.set_time(6.0);
        use_entity(
            &mut state,
            actors,
            &mut eng,
            10,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
        // No info_landmark: the map alone, and the error.
        assert_eq!(
            eng.level_changes,
            [("c1a1".to_string(), Some(String::new()))]
        );
        assert!(eng.alerts.iter().any(|a| a.1 == "Can't find landmark lm\n"));
    }

    /// Training is not deathmatch, so its save and end-section triggers stay. The autosave trigger
    /// accepts a player touch once and queues autosave; endsection accepts the same touch and
    /// removes itself.
    #[test]
    fn training_save_and_endsection_triggers_stay_and_fire_once() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        game.game_init(&mut eng);
        game.key_value(&mut eng, 0, "classname", "worldspawn");
        assert!(game.spawn(&mut eng, 0));
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);

        for (ent, keys) in [
            (9, [("classname", "trigger_autosave"), ("model", "")]),
            (
                10,
                [
                    ("classname", "trigger_endsection"),
                    ("section", "_oem_end_training"),
                ],
            ),
        ] {
            for (key, value) in keys {
                game.key_value(&mut eng, ent, key, value);
            }
            assert!(game.spawn(&mut eng, ent));
        }

        game.touch(&mut eng, 9, 1);
        game.touch(&mut eng, 10, 1);

        assert_eq!(eng.server_cmds, ["autosave\n"]);
        assert_eq!(eng.ended_sections, ["_oem_end_training"]);
        assert!(eng.marked_for_removal(9));
        assert!(eng.marked_for_removal(10));
    }

    /// An empty `section` value is still a string (ALLOC_STRING), so END_SECTION gets it.
    #[test]
    fn an_empty_section_value_still_ends_the_section() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        game.game_init(&mut eng);
        game.key_value(&mut eng, 0, "classname", "worldspawn");
        assert!(game.spawn(&mut eng, 0));
        game.server_activate(&mut eng, 1);
        game.client_put_in_server(&mut eng, 1);
        for (ent, section) in [(9, Some("")), (10, None)] {
            game.key_value(&mut eng, ent, "classname", "trigger_endsection");
            if let Some(value) = section {
                game.key_value(&mut eng, ent, "section", value);
            }
            assert!(game.spawn(&mut eng, ent));
            game.touch(&mut eng, ent, 1);
            assert!(eng.marked_for_removal(ent));
        }

        assert_eq!(eng.ended_sections, [""]);
    }

    /// env_fog keeps a density in [0, 0.01], else 0. The first one gives the Fog body:
    /// the clamped colour, then the density's bytes.
    #[test]
    fn env_fog_density_and_message() {
        let mut eng = Double::new(40);
        let mut state = GameState::default();
        assert_eq!(fog_message(&state, &mut eng), None);
        {
            let v = eng.ent_mut(9).expect("an edict");
            v.classname = "env_fog".into();
            v.rendercolor = [300.0, 128.0, -5.0];
        }
        env_fog_spawn(&mut state, &mut eng, 9, &pairs(&[("density", "0.002")]));
        let v = eng.ent(9).expect("an edict");
        assert_eq!(
            (v.solid, v.movetype, v.rendermode),
            (SOLID_NOT, MOVETYPE_NOCLIP, RENDER_TRANS_TEXTURE)
        );
        let d = 0.002f32.to_le_bytes();
        let want = [255, 128, 0, d[0], d[1], d[2], d[3]];
        assert_eq!(fog_message(&state, &mut eng), Some(want));
        env_fog_spawn(&mut state, &mut eng, 10, &pairs(&[("density", "0.02")]));
        assert_eq!(state.fogs[&10], 0.0);
    }

    /// The velocity is `movedir * speed * fraction + velocity * (1 - fraction)`, rounded once.
    #[test]
    fn a_moving_camera_rounds_its_velocity_once() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        let mut tables = crate::actors::Tables::with_players(&[]);
        let k = keyed(&mut eng, 9, &[("wait", "9")]);
        assert!(trigger_camera_spawn(&mut state, &mut eng, 9, &k));
        let row = state.cameras.get_mut(&9).expect("the camera");
        row.path = EntRef::new(&eng, 12);
        row.move_distance = 1000.0;
        row.target_speed = 160.17;
        let v = eng.ent_mut(9).expect("an edict");
        v.speed = 160.17;
        v.movedir = [0.500_861_3, 0.624_706_03, -0.599_066_26];
        v.velocity = [-71.3, -183.7, -88.5];
        eng.frametime = 0.1;
        camera_move(&mut state, &mut tables.actors(), &mut eng, 9);
        assert_eq!(
            eng.ent(9).expect("camera").velocity.map(f32::to_bits),
            [0xc223_fb4d, 0xc2fd_e576, 0xc2b3_fb21]
        );
    }
}
