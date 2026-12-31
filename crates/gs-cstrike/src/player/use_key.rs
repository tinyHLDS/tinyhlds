//! CBasePlayer::PlayerUse, the use key, and CBasePlayer::UseEmpty. ImpulseCommands runs it first.

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_nav::{HALF_HUMAN_HEIGHT, HUMAN_HEIGHT, IGNORE_GLASS, STEP_HEIGHT};

use crate::actors::Actors;
use crate::consts::{ATTN_NORM, CHAN_ITEM, IGNORE_MONSTERS, IN_USE, PITCH_NORM};
use crate::entity::GameState;
use crate::fire;
use crate::kind::UseType;
use crate::object_caps::{caps_of, FCAP_CONTINUOUS_USE, FCAP_IMPULSE_USE, FCAP_ONOFF_USE};
use crate::pathtrack::unrounded;
use crate::toggle::length_f64;

/// VIEW_FIELD_NARROW: the cosine of the cone the use key looks into, +-45 degrees.
const VIEW_FIELD_NARROW: f32 = 0.7;
/// MAX_PLAYER_USE_RADIUS: the radius a use searches for an object.
const MAX_PLAYER_USE_RADIUS: f32 = 64.0;
/// How far a hostage with a mind of its own hears a use (useHostageRange).
const USE_HOSTAGE_RANGE: f32 = 1000.0;
/// The sample a press on a usable object plays, PlayerUse.
const SOUND_SELECT: &str = "common/wpn_select.wav";
/// The sample a press with nothing to use plays, UseEmpty.
const SOUND_DENY: &str = "common/wpn_denyselect.wav";

/// VecBModelOrigin: the middle of the absolute box.
fn bmodel_origin(eng: &dyn EngineApi, e: u16) -> Option<[f32; 3]> {
    let v = eng.ent(e)?;
    Some([
        v.absmin[0] + v.size[0] * 0.5,
        v.absmin[1] + v.size[1] * 0.5,
        v.absmin[2] + v.size[2] * 0.5,
    ])
}

/// `pev->origin + pev->view_ofs`.
fn eyes(eng: &dyn EngineApi, ent: u16) -> Option<[f32; 3]> {
    let v = eng.ent(ent)?;
    Some(std::array::from_fn(|i| v.origin[i] + v.view_ofs[i]))
}

fn is_hostage(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.classname == "hostage_entity")
}

/// The cosine between `forward` and the way from `eye` to the middle of `obj`. Nothing is
/// rounded.
fn facing(eng: &dyn EngineApi, obj: u16, eye: [f32; 3], forward: [f64; 3]) -> Option<f64> {
    let los = unrounded(bmodel_origin(eng, obj)?, eye);
    // NormalizeInPlace, which divides by the length.
    let len = length_f64(los);
    let los = if len > 0.0 {
        los.map(|c| c / len)
    } else {
        [0.0, 0.0, 1.0]
    };
    Some(los[0] * forward[0] + los[1] * forward[1] + los[2] * forward[2])
}

/// A hostage can be used when its chest, its head or its knees are in sight, and anything else
/// always.
fn can_see_useable(eng: &mut dyn EngineApi, me: u16, entity: u16) -> bool {
    if !is_hostage(eng, entity) {
        return true;
    }
    let (Some(eye), Some(feet)) = (eyes(eng, me), eng.ent(entity).map(|v| v.origin)) else {
        return true;
    };
    let mut blocked = |height: f32, ignored: u16| {
        let end = [feet[0], feet[1], feet[2] + height];
        let flags = IGNORE_MONSTERS | IGNORE_GLASS;
        eng.trace_line(eye, end, flags, Some(ignored)).fraction < 1.0
    };
    // HumanHeight * 0.9 is a double, passed as a float.
    let head = (f64::from(HUMAN_HEIGHT) * 0.9) as f32;
    !(blocked(HALF_HUMAN_HEIGHT, me) && blocked(head, entity) && blocked(STEP_HEIGHT, entity))
}

/// The hostage a use reaches on a map with a navigation mesh and `hostage_ai_enable`: the one
/// the player looks at, or else the one closest to the middle of its view.
fn far_hostage(eng: &mut dyn EngineApi, ent: u16, eye: [f32; 3], forward: [f64; 3]) -> Option<u16> {
    let end = std::array::from_fn(|i| {
        (f64::from(eye[i]) + forward[i] * f64::from(USE_HOSTAGE_RANGE)) as f32
    });
    let tr = eng.trace_line(eye, end, 0, Some(ent));
    if tr.fraction < 1.0 && is_hostage(eng, tr.hit) && can_see_useable(eng, ent, tr.hit) {
        return Some(tr.hit);
    }

    let origin = eng.ent(ent)?.origin;
    let mut max_dot = VIEW_FIELD_NARROW;
    let mut closest = None;
    let mut cur = None;
    while let Some(obj) = eng.find_entity_in_sphere(cur, origin, USE_HOSTAGE_RANGE) {
        cur = Some(obj);
        if !is_hostage(eng, obj) {
            continue;
        }
        let Some(dot) = facing(eng, obj, eye, forward) else {
            continue;
        };
        if dot > f64::from(max_dot) && can_see_useable(eng, ent, obj) {
            max_dot = dot as f32;
            closest = Some(obj);
        }
    }
    closest
}

/// The press and the release of the use key. The press that takes or lets go of a train's
/// controls is train.rs use_press, after DetachTank (tank.rs detach_tank), which lets go of a
/// tank instead.
///
/// The Use calls pass USE_SET with 1 on a press and 0 on a release. PFLAG_USING is set for a
/// continuous object, but no code reads it, so tinyhlds does not keep it.
pub(crate) fn player_use(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let button = v.button;
    let Some(player) = actors.players.get(&ent) else {
        return;
    };
    let (pressed, released) = (player.button_pressed, player.button_released);
    // Was use pressed or released?
    if (button | pressed | released) & IN_USE == 0 {
        return;
    }
    if pressed & IN_USE != 0
        && (crate::tank::detach_tank(game, actors.players, actors.rules, eng, ent, actors.hooks)
            || super::train::use_press(game, actors, eng, ent))
    {
        return;
    }
    let (Some(v), Some(eye)) = (eng.ent(ent), eyes(eng, ent)) else {
        return;
    };
    let origin = v.origin;
    // UTIL_MakeVectors(pev->v_angle).
    let forward = crate::make_vectors(v.v_angle)[0].map(f64::from);

    let ai = CvarRef::Handle(actors.rules.cvars.hostage_ai_enable);
    let new_hostages = game.bots.map.nav.areas().len() != 0 && eng.cvar_get_float(ai) != 0.0;
    let hostage = if new_hostages {
        far_hostage(eng, ent, eye, forward)
    } else {
        None
    };

    // The search for the object in front of the player: the one closest to the middle of its
    // view, among those with a use cap.
    let mut closest = hostage.map(|obj| (obj, caps_of(actors.hooks, game, eng, obj)));
    if closest.is_none() {
        let mut max_dot = VIEW_FIELD_NARROW;
        let mut cur = None;
        while let Some(obj) = eng.find_entity_in_sphere(cur, origin, MAX_PLAYER_USE_RADIUS) {
            cur = Some(obj);
            let caps = caps_of(actors.hooks, game, eng, obj);
            if caps & (FCAP_IMPULSE_USE | FCAP_CONTINUOUS_USE | FCAP_ONOFF_USE) == 0 {
                continue;
            }
            let Some(dot) = facing(eng, obj, eye, forward) else {
                continue;
            };
            // Only an object in front of the user.
            if dot > f64::from(max_dot) {
                max_dot = dot as f32;
                closest = Some((obj, caps));
            }
        }
    }

    let Some((obj, caps)) = closest else {
        if pressed & IN_USE != 0 {
            use_empty(eng, ent, actors.hooks);
        }
        return;
    };
    if new_hostages && !can_see_useable(eng, ent, obj) {
        return;
    }
    if pressed & IN_USE != 0 {
        eng.emit_sound(ent, CHAN_ITEM, SOUND_SELECT, 0.4, ATTN_NORM, 0, PITCH_NORM);
    }
    // The press of a continuous object, or of an impulse or on-off object, and the release of an
    // on-off object.
    let press_use = (button & IN_USE != 0 && caps & FCAP_CONTINUOUS_USE != 0)
        || (pressed & IN_USE != 0 && caps & (FCAP_IMPULSE_USE | FCAP_ONOFF_USE) != 0);
    let release_use = !press_use && released & IN_USE != 0 && caps & FCAP_ONOFF_USE != 0;
    if press_use || release_use {
        let value = if press_use { 1.0 } else { 0.0 };
        fire::use_entity(
            game,
            &mut *actors,
            eng,
            obj,
            Some(ent),
            Some(ent),
            UseType::Set(value),
        );
    }
}

/// The press found nothing to use.
pub(crate) fn use_empty(eng: &mut dyn EngineApi, ent: u16, hooks: &gs_hooks::CombatHooks) {
    hooks
        .use_empty
        .dispatch(&mut (), eng, ent, |_, eng, ent| use_empty_port(eng, ent));
}

#[allow(clippy::too_many_arguments)]
fn use_empty_port(eng: &mut dyn EngineApi, ent: u16) {
    eng.emit_sound(ent, CHAN_ITEM, SOUND_DENY, 0.4, ATTN_NORM, 0, PITCH_NORM);
}

#[cfg(test)]
mod tests;
