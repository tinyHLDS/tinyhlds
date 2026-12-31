//! Blood, sparks and ricochets: the effects a hit leaves on the victim and on the surface it
//! struck. Ports of the blood and spark helpers.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest, TraceResult};

use crate::combat::trace_attack::HITGROUP_HEAD;
use crate::consts::{
    DMG_BLAST, DMG_BULLET, DMG_CLUB, DMG_CRUSH, DMG_MORTAR, DMG_SLASH, SVC_TEMPENTITY,
    TE_ARMOR_RICOCHET, TE_BLOODSPRITE, TE_BLOODSTREAM,
};
use crate::decal::{coord, decal_trace, Decal};
use crate::entity::GameState;
use crate::pathtrack::along;
use crate::spark::TE_SPARKS;

/// DONT_BLEED: the blood color of a thing that bleeds nothing.
pub(crate) const DONT_BLEED: i32 = -1;
/// BLOOD_COLOR_DARKRED: the spray of a head shot's blood stream.
pub(crate) const BLOOD_COLOR_DARKRED: u8 = 223;
/// BLOOD_COLOR_RED: the blood of a human.
pub(crate) const BLOOD_COLOR_RED: i32 = 247;
/// The six blood decals of DECAL_BLOOD1..6 and DECAL_YBLOOD1..6, in order.
const BLOOD_DECALS: [Decal; 6] = [
    Decal::Blood1,
    Decal::Blood2,
    Decal::Blood3,
    Decal::Blood4,
    Decal::Blood5,
    Decal::Blood6,
];
const YBLOOD_DECALS: [Decal; 6] = [
    Decal::YBlood1,
    Decal::YBlood2,
    Decal::YBlood3,
    Decal::YBlood4,
    Decal::YBlood5,
    Decal::YBlood6,
];

/// the blood of `color` shows when its
/// violence cvar is set. Red blood is `violence_hblood`, any other is `violence_ablood`.
pub(crate) fn should_show_blood(eng: &dyn EngineApi, color: i32) -> bool {
    if color == DONT_BLEED {
        return false;
    }
    let cvar = if color == BLOOD_COLOR_RED {
        "violence_hblood"
    } else {
        "violence_ablood"
    };
    eng.cvar_get_float(CvarRef::Name(cvar)) != 0.0
}

/// the sprite spray of `amount` drops of blood. Multiplayer doubles the amount; training does not.
pub(crate) fn blood_drips(
    state: &GameState,
    eng: &mut dyn EngineApi,
    multiplayer: bool,
    origin: [f32; 3],
    color: i32,
    amount: i32,
) {
    if !should_show_blood(eng, color) || color == DONT_BLEED || amount == 0 {
        return;
    }
    let amount = (if multiplayer { amount * 2 } else { amount }).min(255);
    let mut body = vec![TE_BLOODSPRITE];
    for c in origin {
        body.extend_from_slice(&coord(c));
    }
    body.extend_from_slice(&state.blood_spray_model.to_le_bytes());
    body.extend_from_slice(&state.blood_drop_model.to_le_bytes());
    body.push(color as u8);
    body.push((amount / 10).clamp(3, 16) as u8);
    eng.message(MsgDest::Pvs(origin), SVC_TEMPENTITY, &body);
}

/// A TE_BLOODSTREAM of `color` from `origin` along `direction`, at most 255 strong, when the
/// blood of the color shows.
pub(crate) fn blood_stream(
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    direction: [f32; 3],
    color: i32,
    amount: i32,
) {
    if !should_show_blood(eng, color) {
        return;
    }
    let mut body = vec![TE_BLOODSTREAM];
    for c in origin.into_iter().chain(direction) {
        body.extend_from_slice(&coord(c));
    }
    body.push(color as u8);
    body.push(amount.min(255) as u8);
    eng.message(MsgDest::Pvs(origin), SVC_TEMPENTITY, &body);
}

/// x, then y, each in -1..1, then z in 0..1.
pub(crate) fn random_blood_vector(eng: &mut dyn EngineApi) -> [f32; 3] {
    let x = eng.random_float(-1.0, 1.0) as f32;
    let y = eng.random_float(-1.0, 1.0) as f32;
    let z = eng.random_float(0.0, 1.0) as f32;
    [x, y, z]
}

/// the drips for `damage` at `origin`.
pub(crate) fn spawn_blood(
    state: &GameState,
    eng: &mut dyn EngineApi,
    multiplayer: bool,
    origin: [f32; 3],
    color: i32,
    damage: f32,
) {
    blood_drips(state, eng, multiplayer, origin, color, damage as i32);
}

/// a dark red stream from a head hit. Other hit groups get none.
pub(crate) fn blood_splat(
    eng: &mut dyn EngineApi,
    src: [f32; 3],
    dir: [f32; 3],
    hitgroup: i32,
    velocity: i32,
) {
    if hitgroup != HITGROUP_HEAD {
        return;
    }
    let speed = velocity + eng.random_long(0, 100);
    blood_stream(eng, src, dir, i32::from(BLOOD_COLOR_DARKRED), speed);
}

/// a blood decal where `tr` ended. The
/// decal is drawn only when the blood shows, and the random index only then.
pub(crate) fn blood_decal_trace(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    tr: &TraceResult,
    color: i32,
) {
    if !should_show_blood(eng, color) {
        return;
    }
    let n = eng.random_long(0, 5) as usize;
    let decal = if color == BLOOD_COLOR_RED {
        BLOOD_DECALS[n]
    } else {
        YBLOOD_DECALS[n]
    };
    decal_trace(hooks, state, eng, tr, decal);
}

/// blood decals on the wall behind a hit.
/// The victim is the entity `tr` hit. A coin flip skips two traces of three; each other one
/// draws its three noises.
#[allow(clippy::too_many_arguments)]
pub(crate) fn trace_bleed(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    damage: f32,
    dir: [f32; 3],
    tr: &TraceResult,
    bits: i32,
    color: i32,
) {
    hooks.trace_bleed.dispatch(
        &mut (),
        eng,
        tr.hit,
        damage,
        dir,
        bits,
        |_, eng, _, damage, dir, bits| {
            trace_bleed_port(hooks, state, eng, damage, dir, tr, bits, color)
        },
    );
}

/// BloodColor of `ent`, whose class answers `color`.
pub(crate) fn blood_color(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    color: i32,
) -> i32 {
    hooks
        .blood_color
        .dispatch(&mut (), eng, ent, |_, _, _| color)
}

#[allow(clippy::too_many_arguments)]
fn trace_bleed_port(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    damage: f32,
    dir: [f32; 3],
    tr: &TraceResult,
    bits: i32,
    color: i32,
) {
    if color == DONT_BLEED || damage == 0.0 {
        return;
    }
    if bits & (DMG_CRUSH | DMG_BULLET | DMG_SLASH | DMG_BLAST | DMG_CLUB | DMG_MORTAR) == 0 {
        return;
    }
    let (noise, count) = if damage < 10.0 {
        (0.1_f32, 1)
    } else if damage < 25.0 {
        (0.2_f32, 2)
    } else {
        (0.3_f32, 4)
    };
    for _ in 0..count {
        if eng.random_long(0, 2) != 0 {
            continue;
        }
        // The trace goes against the shot: vecDir * -1, with a noise on each axis x, y, z. The
        // first two sums are stored over the next call, and z stays on the x87 stack.
        let mut against = |axis: usize| eng.random_float(-noise, noise) - f64::from(dir[axis]);
        let x = against(0) as f32;
        let y = against(1) as f32;
        let z = against(2);
        let end = along(tr.end_pos, [x.into(), y.into(), z], -172.0);
        // ignore_monsters is 1, and the victim is the ignored entity.
        let blood = eng.trace_line(tr.end_pos, end, 1, Some(tr.hit));
        if blood.fraction != 1.0 {
            blood_decal_trace(hooks, state, eng, &blood, color);
        }
    }
}

/// a spark shower at `pos`.
pub(crate) fn sparks(eng: &mut dyn EngineApi, pos: [f32; 3]) {
    let mut body = vec![TE_SPARKS];
    for c in pos {
        body.extend_from_slice(&coord(c));
    }
    eng.message(MsgDest::Pvs(pos), SVC_TEMPENTITY, &body);
}

/// the armor ricochet at `pos`, scaled by `scale`.
pub(crate) fn ricochet(eng: &mut dyn EngineApi, pos: [f32; 3], scale: f32) {
    let mut body = vec![TE_ARMOR_RICOCHET];
    for c in pos {
        body.extend_from_slice(&coord(c));
    }
    body.push((scale * 10.0) as i32 as u8);
    eng.message(MsgDest::Pvs(pos), SVC_TEMPENTITY, &body);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    /// UTIL_BloodDrips doubles only in multiplayer. The last byte is the amount divided by ten
    /// after its 3..16 clamp.
    #[test]
    fn training_blood_drips_are_not_doubled() {
        let mut eng = Double::new(1);
        eng.cvar_register("violence_hblood", "1", 0);
        let state = GameState::default();
        blood_drips(&state, &mut eng, false, [0.0; 3], BLOOD_COLOR_RED, 40);
        blood_drips(&state, &mut eng, true, [0.0; 3], BLOOD_COLOR_RED, 40);

        let amounts: Vec<u8> = eng
            .sent
            .iter()
            .map(|(_, _, body)| *body.last().expect("blood amount"))
            .collect();
        assert_eq!(amounts, [4, 8]);
    }
}
