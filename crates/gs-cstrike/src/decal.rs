//! infodecal: a decal sprayed on the world. One without a targetname sprays at its first think. One
//! with a targetname sprays when it is used.

use gs_hooks::surface::{AlertType, EngineApi, MsgDest, TraceResult};
use gs_proto::text::Text as _;

use crate::entity::GameState;
use crate::factory::{key, Keys};
use crate::kind::Kind;

/// SF_DECAL_NOTINDEATHMATCH: BIT(11).
const SF_DECAL_NOTINDEATHMATCH: i32 = 1 << 11;
/// ignore_monsters.
const IGNORE_MONSTERS: i32 = 1;
/// TE_BSPDECAL.
const TE_BSPDECAL: u8 = 13;
/// SVC_TEMPENTITY.
const SVC_TEMPENTITY: u8 = 23;
/// The delay of the removal after TriggerDecal.
const REMOVE_DELAY: f32 = 0.1;

/// `texture` and the entvars `skin` key share `pev->skin`, so this runs as each map key arrives.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key != "texture" {
        return false;
    }
    let skin = eng.decal_index(value);
    if let Some(v) = eng.ent_mut(ent) {
        v.skin = skin;
    }
    if skin < 0 {
        let text = format!("Can't find decal {value}\n");
        eng.alert_message(AlertType::Console, &text.raw());
    }
    true
}

/// A texture the engine cannot find leaves skin at -1, and the spawn frees the decal.
pub(crate) fn info_decal_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    // CDecal::KeyValue already wrote DECAL_INDEX into skin. No texture key leaves its default 0.
    let (skin, spawnflags) = eng.ent(ent).map_or((0, 0), |v| (v.skin, v.spawnflags));
    if skin < 0 || (game.map_start_deathmatch && spawnflags & SF_DECAL_NOTINDEATHMATCH != 0) {
        return false;
    }
    // A targeted decal's think is SUB_DoNothing until TriggerDecal sets its
    // timer, so it is only ever thought after a use.
    let targeted = key(keys, "targetname").is_some();
    game.set_kind(ent, Kind::InfoDecal { targeted });
    if !targeted {
        // The first think sprays it: nextthink = time.
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now;
        }
    }
    true
}

/// The edict a trace from the decal's origin hits (0 for the world) and that edict's model index:
/// UTIL_TraceLine with origin -5 and +5.
fn trace_at(eng: &mut dyn EngineApi, ent: u16) -> (u16, i32) {
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    let trace = eng.trace_line(
        origin.map(|c| c - 5.0),
        origin.map(|c| c + 5.0),
        IGNORE_MONSTERS,
        Some(ent),
    );
    let model = if trace.hit == 0 {
        0
    } else {
        eng.ent(trace.hit).map_or(0, |v| i32::from(v.modelindex))
    };
    (trace.hit, model)
}

/// WRITE_COORD and WRITE_ANGLE.
pub(crate) use gs_hooks::msg::{angle, coord};

/// TE_DECAL: a decal on a brush entity that is not the world.
const TE_DECAL: u8 = 104;
/// TE_WORLDDECAL: a decal on the world brush.
const TE_WORLDDECAL: u8 = 116;
/// TE_WORLDDECALHIGH: TE_WORLDDECAL with a texture index above 256.
const TE_WORLDDECALHIGH: u8 = 117;
/// TE_DECALHIGH: TE_DECAL with a texture index above 256.
const TE_DECALHIGH: u8 = 118;

/// The decal names of gDecals, in the original's order. The engine finds each one by name
/// (PF_DecalIndex), so the index is the engine's and differs per map.
pub(crate) const DECALS: [&str; 42] = [
    "{shot1",
    "{shot2",
    "{shot3",
    "{shot4",
    "{shot5",
    "{lambda01",
    "{lambda02",
    "{lambda03",
    "{lambda04",
    "{lambda05",
    "{lambda06",
    "{scorch1",
    "{scorch2",
    "{blood1",
    "{blood2",
    "{blood3",
    "{blood4",
    "{blood5",
    "{blood6",
    "{yblood1",
    "{yblood2",
    "{yblood3",
    "{yblood4",
    "{yblood5",
    "{yblood6",
    "{break1",
    "{break2",
    "{break3",
    "{bigshot1",
    "{bigshot2",
    "{bigshot3",
    "{bigshot4",
    "{bigshot5",
    "{spit1",
    "{spit2",
    "{bproof1",
    "{gargstomp",
    "{smscorch1",
    "{smscorch2",
    "{smscorch3",
    "{mommablob",
    "{mommablob",
];

/// A decal of DECALS, by its position there (the DECAL_* enum of).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decal {
    Gunshot1,
    Gunshot2,
    Gunshot3,
    Gunshot4,
    Gunshot5,
    Lambda1,
    Lambda2,
    Lambda3,
    Lambda4,
    Lambda5,
    Lambda6,
    Scorch1,
    Scorch2,
    Blood1,
    Blood2,
    Blood3,
    Blood4,
    Blood5,
    Blood6,
    YBlood1,
    YBlood2,
    YBlood3,
    YBlood4,
    YBlood5,
    YBlood6,
    GlassBreak1,
    GlassBreak2,
    GlassBreak3,
    BigShot1,
    BigShot2,
    BigShot3,
    BigShot4,
    BigShot5,
    Spit1,
    Spit2,
    BProof1,
    GargStomp1,
    SmallScorch1,
    SmallScorch2,
    SmallScorch3,
    MommaBirth,
    MommaSplat,
}

impl Decal {
    /// Every decal, at its number.
    pub(crate) const ALL: [Decal; 42] = {
        use Decal::*;
        [
            Gunshot1,
            Gunshot2,
            Gunshot3,
            Gunshot4,
            Gunshot5,
            Lambda1,
            Lambda2,
            Lambda3,
            Lambda4,
            Lambda5,
            Lambda6,
            Scorch1,
            Scorch2,
            Blood1,
            Blood2,
            Blood3,
            Blood4,
            Blood5,
            Blood6,
            YBlood1,
            YBlood2,
            YBlood3,
            YBlood4,
            YBlood5,
            YBlood6,
            GlassBreak1,
            GlassBreak2,
            GlassBreak3,
            BigShot1,
            BigShot2,
            BigShot3,
            BigShot4,
            BigShot5,
            Spit1,
            Spit2,
            BProof1,
            GargStomp1,
            SmallScorch1,
            SmallScorch2,
            SmallScorch3,
            MommaBirth,
            MommaSplat,
        ]
    };
}

/// gDecals[i].index for each decal, filled by each worldspawn at the end of CWorld::Precache. Zero
/// until the first worldspawn, as the static table is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DecalIndices(pub(crate) [i32; 42]);

impl Default for DecalIndices {
    fn default() -> Self {
        DecalIndices([0; 42])
    }
}

/// Sprays `decal` where the trace `tr` ended: a TE_WORLDDECAL for the world, or a TE_DECAL for a
/// BSP model. An index above 255 goes out as the HIGH message with the index less 256. A trace
/// that missed, or hit something that is not a BSP model, sprays nothing.
pub(crate) fn decal_trace(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    eng: &mut dyn EngineApi,
    tr: &TraceResult,
    decal: Decal,
) {
    let mut index = state.decals.0[decal as usize];
    if index < 0 || tr.fraction == 1.0 {
        return;
    }
    if eng.ent(tr.hit).is_some() && !crate::questions::bsp_model(hooks, eng, tr.hit) {
        return;
    }
    let high = index > 255;
    if high {
        index -= 256;
    }
    let message = match (tr.hit != 0, high) {
        (true, false) => TE_DECAL,
        (true, true) => TE_DECALHIGH,
        (false, false) => TE_WORLDDECAL,
        (false, true) => TE_WORLDDECALHIGH,
    };
    let mut body = vec![message];
    for c in tr.end_pos {
        body.extend_from_slice(&coord(c));
    }
    body.push(index as u8);
    if tr.hit != 0 {
        body.extend_from_slice(&tr.hit.to_le_bytes());
    }
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
}

/// The think of an infodecal. An untargeted one is PF_StaticDecal, then SUB_Remove. A targeted one
/// is thought only after TriggerDecal, so its think is SUB_Remove.
pub(crate) fn info_decal_think(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    targeted: bool,
) {
    if !targeted {
        let Some(skin) = eng.ent(ent).map(|v| v.skin) else {
            return;
        };
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        let (hit, model) = trace_at(eng, ent);
        eng.static_decal(origin, skin, hit, model);
    }
    crate::fire::remove_entity(game, eng, ent);
}

/// a broadcast TE_BSPDECAL for the decal, then its removal 0.1 seconds on. The use type is ignored,
/// as in the original.
pub(crate) fn trigger_decal(eng: &mut dyn EngineApi, ent: u16) {
    let Some((origin, skin)) = eng.ent(ent).map(|v| (v.origin, v.skin)) else {
        return;
    };
    let (hit, model) = trace_at(eng, ent);
    let mut body = vec![TE_BSPDECAL];
    for c in origin {
        body.extend_from_slice(&coord(c));
    }
    body.extend_from_slice(&(skin as i16).to_le_bytes());
    body.extend_from_slice(&(hit as i16).to_le_bytes());
    if hit != 0 {
        body.extend_from_slice(&(model as i16).to_le_bytes());
    }
    eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + REMOVE_DELAY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::SOLID_BSP;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::{CvarRef, GameDll};

    /// The trace of a spray that ended at (1, 2, 3) on `hit`, at half the way.
    fn trace_to(hit: u16) -> TraceResult {
        TraceResult {
            fraction: 0.5,
            end_pos: [1.0, 2.0, 3.0],
            hit,
            ..TraceResult::default()
        }
    }

    /// The body of a decal message ending at (1, 2, 3): the type, the coordinates at 1/8 unit,
    /// the index, and the entity for a hit.
    fn body(message: u8, index: u8, hit: Option<u16>) -> Vec<u8> {
        let mut b = vec![message, 8, 0, 16, 0, 24, 0, index];
        if let Some(h) = hit {
            b.extend_from_slice(&h.to_le_bytes());
        }
        b
    }

    /// UTIL_DecalTrace on the world writes TE_WORLDDECAL with the decal's index.
    #[test]
    fn a_world_hit_with_a_small_index_is_a_world_decal() {
        let mut state = GameState::default();
        state.decals.0[Decal::Gunshot1 as usize] = 7;
        let mut eng = Double::new(2);
        decal_trace(
            &Default::default(),
            &state,
            &mut eng,
            &trace_to(0),
            Decal::Gunshot1,
        );
        assert_eq!(
            eng.sent,
            vec![(MsgDest::Broadcast, SVC_TEMPENTITY, body(116, 7, None))]
        );
    }

    /// An index above 255 goes out as TE_WORLDDECALHIGH with the index less 256.
    #[test]
    fn a_high_index_is_the_high_world_decal_with_the_index_less_256() {
        let mut state = GameState::default();
        state.decals.0[Decal::Gunshot1 as usize] = 300;
        let mut eng = Double::new(2);
        decal_trace(
            &Default::default(),
            &state,
            &mut eng,
            &trace_to(0),
            Decal::Gunshot1,
        );
        assert_eq!(
            eng.sent,
            vec![(MsgDest::Broadcast, SVC_TEMPENTITY, body(117, 44, None))]
        );
    }

    /// A trace that reaches its end (fraction 1.0) sprays nothing.
    #[test]
    fn a_trace_that_reaches_its_end_sprays_nothing() {
        let mut state = GameState::default();
        state.decals.0[Decal::Gunshot1 as usize] = 7;
        let mut eng = Double::new(2);
        let tr = TraceResult {
            fraction: 1.0,
            ..trace_to(0)
        };
        decal_trace(&Default::default(), &state, &mut eng, &tr, Decal::Gunshot1);
        assert!(eng.sent.is_empty());
    }

    /// A BSP model takes TE_DECAL with the entity; any other entity takes nothing.
    #[test]
    fn a_bsp_model_hit_is_a_decal_and_a_brush_less_entity_is_not() {
        let mut state = GameState::default();
        state.decals.0[Decal::Gunshot1 as usize] = 7;
        let mut eng = Double::new(3);
        eng.ent_mut(1).expect("edict 1").solid = SOLID_BSP;
        decal_trace(
            &Default::default(),
            &state,
            &mut eng,
            &trace_to(1),
            Decal::Gunshot1,
        );
        assert_eq!(
            eng.sent,
            vec![(MsgDest::Broadcast, SVC_TEMPENTITY, body(104, 7, Some(1)))]
        );
        decal_trace(
            &Default::default(),
            &state,
            &mut eng,
            &trace_to(2),
            Decal::Gunshot1,
        );
        assert_eq!(eng.sent.len(), 1, "edict 2 is not a BSP model");
    }

    /// The decal table is gDecals: 42 names, each a Decal's position.
    #[test]
    fn the_decal_table_has_the_42_names_of_gdecals_in_order() {
        assert_eq!(DECALS.len(), 42);
        assert_eq!(DECALS[Decal::Gunshot1 as usize], "{shot1");
        assert_eq!(DECALS[Decal::Lambda6 as usize], "{lambda06");
        assert_eq!(DECALS[Decal::GargStomp1 as usize], "{gargstomp");
        assert_eq!(DECALS[Decal::MommaSplat as usize], "{mommablob");
    }

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    /// The body of a TE_BSPDECAL at (320, 2048, 0) with skin 0 and no hit entity.
    /// 320 and 2048 are 2560 and 16384 in 1/8 units.
    const DECAL_AT_320_2048_0: [u8; 11] = [TE_BSPDECAL, 0, 0x0A, 0, 0x40, 0, 0, 0, 0, 0, 0];

    /// An untargeted infodecal from cs_assault is kept with its skin from the texture. Its first
    /// think is PF_StaticDecal, then the decal removes itself.
    #[test]
    fn an_untargeted_infodecal_sprays_at_its_first_think_then_removes_itself() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.add_decal("{MARKER");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("origin", "320 2048 0"),
                ("texture", "{MARKER"),
            ],
        ));
        assert_eq!(
            game.state.kind(1),
            Some(Kind::InfoDecal { targeted: false })
        );
        assert_eq!(eng.ent(1).map(|v| (v.skin, v.nextthink)), Some((0, 0.0)));
        game.think(&mut eng, 1);
        let (dest, kind, body) = eng.sent.last().expect("the decal's message");
        assert_eq!(*dest, MsgDest::Init);
        assert_eq!(*kind, SVC_TEMPENTITY);
        assert_eq!(body.as_slice(), DECAL_AT_320_2048_0);
        assert_eq!(eng.removed, [1]);
        assert_eq!(game.state.kind(1), None);
    }

    /// A targeted infodecal sprays only when used: its use sends a broadcast TE_BSPDECAL and sets
    /// the removal 0.1 seconds on.
    #[test]
    fn a_targeted_infodecal_sprays_when_used_then_removes_itself() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.add_decal("{MARKER");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("origin", "320 2048 0"),
                ("texture", "{MARKER"),
                ("targetname", "decal1"),
            ],
        ));
        assert_eq!(game.state.kind(1), Some(Kind::InfoDecal { targeted: true }));
        assert!(eng.sent.is_empty(), "nothing sprays before the use");
        assert_eq!(eng.ent(1).map(|v| v.nextthink), Some(0.0));

        trigger_decal(&mut eng, 1);
        let (dest, kind, body) = eng.sent.last().expect("the use's message");
        assert_eq!(*dest, MsgDest::Broadcast);
        assert_eq!(*kind, SVC_TEMPENTITY);
        assert_eq!(body.as_slice(), DECAL_AT_320_2048_0);
        assert_eq!(eng.ent(1).map(|v| v.nextthink), Some(REMOVE_DELAY));

        game.think(&mut eng, 1);
        assert_eq!(eng.removed, [1]);
    }

    /// A texture the engine does not have leaves skin at -1, and the spawn frees it.
    #[test]
    fn an_infodecal_with_an_unknown_texture_is_freed() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("origin", "320 2048 0"),
                ("texture", "{NOPE"),
            ],
        ));
        assert_eq!(game.state.kind(1), None);
    }

    /// SF_DECAL_NOTINDEATHMATCH frees the decal when the map started as a deathmatch.
    #[test]
    fn a_notindeathmatch_decal_is_freed_on_a_deathmatch_server() {
        let mut game = Game::default();
        game.state.map_start_deathmatch = true;
        let mut eng = Double::new(4);
        eng.add_decal("{MARKER");
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("texture", "{MARKER"),
                ("spawnflags", "2048"),
            ],
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "infodecal"),
                ("texture", "{MARKER"),
                ("spawnflags", "0"),
            ],
        ));
    }

    /// A map that did not start as a deathmatch keeps the decal.
    #[test]
    fn a_notindeathmatch_decal_stays_with_deathmatch_off() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.add_decal("{MARKER");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("texture", "{MARKER"),
                ("spawnflags", "2048"),
            ],
        ));
    }

    /// gpGlobals->deathmatch is copied before game.cfg, so a change of the cvar after that does not
    /// reach CDecal::Spawn.
    #[test]
    fn a_decal_goes_by_the_deathmatch_of_the_map_start() {
        let mut game = Game::default();
        game.state.map_start_deathmatch = true;
        let mut eng = Double::new(4);
        eng.cvar_set_float(CvarRef::Name("deathmatch"), 0.0);
        eng.add_decal("{MARKER");
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "infodecal"),
                ("texture", "{MARKER"),
                ("spawnflags", "2048"),
            ],
        ));
    }

    /// Pins the ALERT of CDecal::KeyValue.
    #[test]
    fn a_decal_the_engine_does_not_have_is_told() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(!spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "infodecal"), ("texture", "{NONE")],
        ));
        assert_eq!(
            eng.alerts,
            [(AlertType::Console, "Can't find decal {NONE\n".to_string())]
        );
    }
}
