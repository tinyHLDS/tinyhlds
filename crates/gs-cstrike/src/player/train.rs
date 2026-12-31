//! The player's train controls: the use press that takes or lets go of a func_tracktrain's or a
//! func_vehicle's controls (CBasePlayer::PlayerUse), and the speed control of PreThink.
//!
//! The train is `CBaseEntity::Instance(pev->groundentity)`, which is the world when the player has
//! no ground entity. So a player in the air is "on" the world: the FL_ONGROUND test drops the
//! controls, and the trace of the original runs only for a ground edict with no private data (a
//! freed one).
//!
//! A func_vehicle (the only CLASS_VEHICLE) takes the player as its driver, and is driven by the
//! held move keys rather than presses. With `mp_legacy_vehicle_block` 0 a vehicle keeps the driver
//! that let go, for the hurt it does later.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi};

use crate::actors::Actors;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, FL_ONGROUND, IGNORE_MONSTERS, IN_BACK, IN_FORWARD, IN_JUMP, IN_MOVELEFT,
    IN_MOVERIGHT, PITCH_NORM,
};
use crate::entity::GameState;
use crate::fire;
use crate::kind::UseType;
use crate::object_caps::{caps_of, FCAP_DIRECTIONAL_USE};
use crate::tracktrain;
use crate::vehicle;

use super::TRAIN_NEW;

/// The m_iTrain speed levels.
pub(crate) const TRAIN_OFF: i32 = 0x00;
pub(crate) const TRAIN_NEUTRAL: i32 = 0x01;
pub(crate) const TRAIN_SLOW: i32 = 0x02;
pub(crate) const TRAIN_MEDIUM: i32 = 0x03;
pub(crate) const TRAIN_FAST: i32 = 0x04;
pub(crate) const TRAIN_BACK: i32 = 0x05;
/// TRAIN_ACTIVE: the controls are held.
pub(crate) const TRAIN_ACTIVE: i32 = 0x80;
/// SF_TRACKTRAIN_NOCONTROL: the train's controls are dead.
const SF_TRACKTRAIN_NOCONTROL: i32 = 1 << 1;
/// The sample the use press that takes the controls plays.
const SOUND_TRAIN_USE: &str = "plats/train_use1.wav";

/// The HUD level of a train speed `speed` out of `max`. The speed is passed to an int, so it is
/// cut toward zero. The fraction is not rounded to a float: exactly 33 % is still slow.
pub(crate) fn train_speed(speed: f32, max: i32) -> i32 {
    let speed = speed as i32;
    let fraction = f64::from(speed) / f64::from(max);
    if speed < 0 {
        TRAIN_BACK
    } else if speed == 0 {
        TRAIN_NEUTRAL
    } else if fraction < f64::from(0.33_f32) {
        TRAIN_SLOW
    } else if fraction < f64::from(0.66_f32) {
        TRAIN_MEDIUM
    } else {
        TRAIN_FAST
    }
}

/// CBaseEntity::Instance(pev->groundentity): the ground entity, the world for none, and None for an
/// edict with no private data.
fn ground_instance(eng: &dyn EngineApi, ent: u16) -> Option<u16> {
    let ground = eng.ent(ent)?.groundentity.unwrap_or(0);
    eng.ent(ground).map(|_| ground)
}

/// `mp_legacy_vehicle_block`: a vehicle has a driver only while somebody holds its controls.
fn legacy_vehicle_block(actors: &Actors, eng: &dyn EngineApi) -> bool {
    eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.legacy_vehicle_block)) != 0.0
}

/// The train's level for the HUD: TrainSpeed of its speed out of its impulse (int(m_speed)).
fn train_level(eng: &dyn EngineApi, train: u16) -> i32 {
    eng.ent(train)
        .map_or(TRAIN_NEUTRAL, |v| train_speed(v.speed, v.impulse))
}

/// `pTrain->ObjectCaps() & FCAP_DIRECTIONAL_USE && pTrain->OnControls(pev)`.
pub(crate) fn can_control(
    hooks: &gs_hooks::CombatHooks,
    game: &GameState,
    eng: &mut dyn EngineApi,
    train: u16,
    ent: u16,
) -> bool {
    caps_of(hooks, game, eng, train) & FCAP_DIRECTIONAL_USE != 0
        && hooks
            .on_controls
            .dispatch(&mut (), eng, train, ent, |_, eng, train, ent| {
                tracktrain::on_controls(game, eng, train, ent)
                    || vehicle::on_controls(game, eng, train, ent)
            })
}

/// The part of CBasePlayer::PlayerUse: The use press on a train. A player that holds the controls
/// lets go; a player standing on a train's controls takes them. Returns true when PlayerUse ends
/// here. DetachTank runs first (use_key.rs).
pub(crate) fn use_press(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let Some(player) = actors.players.get_mut(&ent) else {
        return false;
    };
    if player.on_train {
        player.hud.train = TRAIN_NEW | TRAIN_OFF;
        player.on_train = false;
        if let Some(train) = ground_instance(eng, ent) {
            if legacy_vehicle_block(actors, eng) {
                vehicle::park(game, eng, train);
            }
        }
        return true;
    }
    // Start controlling the train.
    let Some(train) = ground_instance(eng, ent) else {
        return false;
    };
    let Some((button, flags)) = eng.ent(ent).map(|v| (v.button, v.flags)) else {
        return false;
    };
    if button & IN_JUMP != 0
        || flags & FL_ONGROUND == 0
        || !can_control(actors.hooks, game, eng, train, ent)
    {
        return false;
    }
    player.on_train = true;
    player.hud.train = train_level(eng, train) | TRAIN_NEW;
    if questions::ground_class(actors.hooks, game, eng, train) == questions::CLASS_VEHICLE {
        vehicle::start_engine(game, eng, train, ent);
    } else {
        eng.emit_sound(
            ent,
            CHAN_ITEM,
            SOUND_TRAIN_USE,
            0.8,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
    }
    true
}

/// Drops the controls: `m_afPhysicsFlags &= ~PFLAG_ONTRAIN; m_iTrain = TRAIN_NEW | TRAIN_OFF`,
/// and a vehicle `train` loses its driver.
fn drop_controls(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &dyn EngineApi,
    ent: u16,
    train: Option<u16>,
) {
    if let Some(player) = actors.players.get_mut(&ent) {
        player.on_train = false;
        player.hud.train = TRAIN_NEW | TRAIN_OFF;
    }
    if let Some(train) = train.filter(|_| legacy_vehicle_block(actors, eng)) {
        vehicle::clear_driver(game, train);
    }
}

/// The part of CBasePlayer::PreThink: the train speed control. A player that holds the controls
/// keeps them while it stands on the train; a press of forward or back steps a train's speed
/// through its Use with USE_SET and 1 or -1, while a vehicle receives each held forward, back, left
/// and right movement key. The HUD gets the new level, and a player that has let go turns the HUD's
/// train off. Returns false when the player loses the controls, which ends PreThink for this frame.
pub(crate) fn speed_control(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let Some(player) = actors.players.get_mut(&ent) else {
        return true;
    };
    if !player.on_train {
        // Turn off the train.
        if player.hud.train & TRAIN_ACTIVE != 0 {
            player.hud.train = TRAIN_NEW;
        }
        return true;
    }
    let pressed = player.button_pressed;
    let train = match ground_instance(eng, ent) {
        Some(train) => {
            let flags = eng.ent(ent).map_or(0, |v| v.flags);
            let train_flags = eng.ent(train).map_or(0, |v| v.spawnflags);
            // Turn off the train if you jump, strafe, or the train controls go dead.
            if flags & FL_ONGROUND == 0 || train_flags & SF_TRACKTRAIN_NOCONTROL != 0 {
                drop_controls(game, actors, eng, ent, Some(train));
                return false;
            }
            train
        }
        None => {
            // Maybe this is on the other side of a level transition.
            let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
                return true;
            };
            let end = [origin[0], origin[1], origin[2] - 38.0];
            let tr = eng.trace_line(origin, end, IGNORE_MONSTERS, Some(ent));
            let hit = (tr.fraction != 1.0).then_some(tr.hit);
            let hit = hit.filter(|&t| eng.ent(t).is_some());
            match hit {
                Some(train) if can_control(actors.hooks, game, eng, train, ent) => train,
                _ => {
                    drop_controls(game, actors, eng, ent, hit);
                    return false;
                }
            }
        }
    };

    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
    }
    // The Uses the keys make, in order: a vehicle reads each held key, a train a press of forward
    // or back. The last value is the vel.
    let (keys, uses): (i32, &[(i32, f32)]) =
        if questions::ground_class(actors.hooks, game, eng, train) == questions::CLASS_VEHICLE {
            let button = eng.ent(ent).map_or(0, |v| v.button);
            let uses = &[
                (IN_FORWARD, 1.0),
                (IN_BACK, -1.0),
                (IN_MOVELEFT, 20.0),
                (IN_MOVERIGHT, 30.0),
            ];
            (button, uses)
        } else if pressed & IN_FORWARD != 0 {
            (pressed, &[(IN_FORWARD, 1.0)])
        } else {
            (pressed, &[(IN_BACK, -1.0)])
        };
    let mut used = false;
    for &(key, vel) in uses {
        if keys & key == 0 {
            continue;
        }
        used = true;
        fire::use_entity(
            game,
            &mut *actors,
            eng,
            train,
            Some(ent),
            Some(ent),
            UseType::Set(vel),
        );
    }
    if used {
        let level = train_level(eng, train);
        if let Some(player) = actors.players.get_mut(&ent) {
            player.hud.train = level | TRAIN_ACTIVE | TRAIN_NEW;
        }
    }
    true
}

#[cfg(test)]
mod tests;
