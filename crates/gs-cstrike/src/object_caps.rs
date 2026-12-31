//! The ObjectCaps virtual, the flags an entity returns to say how a player may use it, on the
//! classes tinyhlds has (the FCAP_* bits).

use gs_hooks::surface::EngineApi;

use crate::buttons::{SF_BTARGET_USE, SF_MOMENTARY_DOOR};
use crate::consts::DAMAGE_NO;
use crate::doors::SF_DOOR_USE_ONLY;
use crate::entity::GameState;
use crate::kind::Kind;

/// FCAP_ACROSS_TRANSITION: the default that CBaseEntity::ObjectCaps returns.
const FCAP_ACROSS_TRANSITION: i32 = 0x0000_0002;
/// FCAP_MUST_SPAWN.
const FCAP_MUST_SPAWN: i32 = 0x0000_0004;
/// FCAP_IMPULSE_USE: a use on the press of the key.
pub(crate) const FCAP_IMPULSE_USE: i32 = 0x0000_0008;
/// FCAP_CONTINUOUS_USE: a use while the key is held.
pub(crate) const FCAP_CONTINUOUS_USE: i32 = 0x0000_0010;
/// FCAP_ONOFF_USE: a use on the press and on the release of the key.
pub(crate) const FCAP_ONOFF_USE: i32 = 0x0000_0020;
/// FCAP_DIRECTIONAL_USE: the tracktrain's use, which sends +1 or -1.
pub(crate) const FCAP_DIRECTIONAL_USE: i32 = 0x0000_0040;
/// FCAP_MUST_RESET.
pub(crate) const FCAP_MUST_RESET: i32 = 0x0000_0100;
/// FCAP_MUST_RELEASE: no class returns it.
pub(crate) const FCAP_MUST_RELEASE: i32 = 0x0000_0200;

/// Each class of tinyhlds that overrides ObjectCaps returns its original value here: the hostage,
/// the func_button and func_rot_button (CBaseButton::ObjectCaps, and CRotButton, which inherits
/// it), the doors and func_water (CBaseDoor), the pushable (CPushable), the grenade that is a
/// planted C4 (CGrenade), the tracktrain, the momentary_rot_button and the button_target. The other
/// classes have no use bit, so they return 0, and the bits that no code here reads are left out.
/// FCAP_MUST_RESET is read by a round restart, and the func_rotating, the pushable and the
/// item_airbox return it. A player returns 0 too: CBasePlayer::ObjectCaps masks the default to
/// nothing.
pub(crate) fn caps_of(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> i32 {
    hooks
        .object_caps
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            object_caps(state, eng, ent)
        })
}

pub(crate) fn object_caps(state: &GameState, eng: &dyn EngineApi, ent: u16) -> i32 {
    match state.kind(ent) {
        Some(Kind::Hostage) => FCAP_ACROSS_TRANSITION | FCAP_MUST_SPAWN | FCAP_ONOFF_USE,
        // CBaseButton::ObjectCaps: an entity that cannot take damage is used by impulse, and a
        // button that can take damage has no use bit.
        Some(Kind::FuncButton | Kind::FuncRotButton) => {
            if eng.ent(ent).is_some_and(|v| v.takedamage == DAMAGE_NO) {
                FCAP_IMPULSE_USE
            } else {
                0
            }
        }
        // CBaseDoor::ObjectCaps: a door that is opened only by use is impulse-used.
        Some(Kind::FuncDoor | Kind::FuncDoorRotating | Kind::FuncWater) => {
            if eng
                .ent(ent)
                .is_some_and(|v| v.spawnflags & SF_DOOR_USE_ONLY != 0)
            {
                FCAP_IMPULSE_USE
            } else {
                0
            }
        }
        // CPushable::ObjectCaps.
        Some(Kind::FuncPushable) => FCAP_CONTINUOUS_USE | FCAP_MUST_RESET,
        Some(Kind::Armoury) if state.airboxes.contains_key(&ent) => FCAP_MUST_RESET,
        // CFuncRotating::ObjectCaps.
        Some(Kind::FuncRotating) => FCAP_MUST_RESET,
        // CGrenade::ObjectCaps: only the C4 is used.
        Some(Kind::Grenade) => {
            if state.grenades.get(&ent).is_some_and(|g| g.c4.is_some()) {
                FCAP_CONTINUOUS_USE
            } else {
                0
            }
        }
        // CWallHealth::ObjectCaps and CRecharge::ObjectCaps: CBaseToggle's default with
        // FCAP_CONTINUOUS_USE and without FCAP_ACROSS_TRANSITION.
        Some(Kind::FuncHealthCharger | Kind::FuncRecharge) => FCAP_CONTINUOUS_USE,
        // CFuncTrackTrain::ObjectCaps.
        Some(Kind::FuncTrackTrain) => FCAP_DIRECTIONAL_USE,
        // CFuncTankControls::ObjectCaps.
        Some(Kind::FuncTankControls) => FCAP_IMPULSE_USE,
        // CFuncVehicle::ObjectCaps.
        Some(Kind::FuncVehicle) => FCAP_DIRECTIONAL_USE,
        // CMomentaryRotButton::ObjectCaps: held use, unless it is a door.
        Some(Kind::MomentaryRotButton) => {
            if eng
                .ent(ent)
                .is_some_and(|v| v.spawnflags & SF_MOMENTARY_DOOR != 0)
            {
                0
            } else {
                FCAP_CONTINUOUS_USE
            }
        }
        // CButtonTarget::ObjectCaps.
        Some(Kind::ButtonTarget)
            if eng
                .ent(ent)
                .is_some_and(|v| v.spawnflags & SF_BTARGET_USE != 0) =>
        {
            FCAP_IMPULSE_USE
        }
        _ => 0,
    }
}
