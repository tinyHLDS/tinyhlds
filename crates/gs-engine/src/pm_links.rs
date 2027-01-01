//! The entities within reach of the player movement: the physent lists that SV_SetupPMove builds
//! from the area tree. The lists are filled into the buffers the edict table keeps, so a command
//! refills them without allocating once the buffers have grown.

use std::sync::Arc;

use gs_bsp::Bsp;
use gs_pm::{Physent, PhysentBuffers, Physents, MAX_MOVEENTS, MAX_PHYSENTS};

use crate::edict::{
    Edict, EdictTable, FL_CLIENT, FL_MONSTERCLIP, SOLID_BBOX, SOLID_BSP, SOLID_NOT, SOLID_SLIDEBOX,
};
use crate::studio_trace::PhysentHulls;
use crate::unlag::{LagInput, Unlag, MAX_CLIENTS};
use crate::world::{bounds_intersect, ModelRef, TraceVars, GROUP_OP_NAND};

/// The reach of the lists: the player's origin plus or minus this.
const REACH: f32 = 256.0;

/// What one list build reads: the edicts and models, the player, the group
/// cvars, the lag rewind, and the box the lists cover (pmove_mins, pmove_maxs).
struct Walk<'a, 'b> {
    edicts: &'a EdictTable,
    models: &'a [ModelRef],
    /// The player's edict number (sv_player).
    player: usize,
    vars: TraceVars,
    unlag: &'a Unlag,
    lag: Option<&'a LagInput<'b>>,
    /// The edicts SV_AllowPhysent refused.
    refused: &'a [u16],
    mins: [f32; 3],
    maxs: [f32; 3],
}

/// The physent lists of the player `num`, as SV_SetupPMove builds them: the world first, then the
/// solid edicts of the area tree within reach of the player's origin. The lists are built into the
/// table's buffers, which `Physents::into_buffers` hands back, with a console line for each edict
/// that found its list full. None when the map has no player hulls (the caller checks first).
#[allow(clippy::too_many_arguments)]
pub fn build<'a>(
    edicts: &mut EdictTable,
    models: &[ModelRef],
    vars: TraceVars,
    num: usize,
    bsp: &'a Bsp,
    unlag: &Unlag,
    lag: Option<&LagInput<'_>>,
    refused: &[u16],
) -> Option<(Physents<'a>, Vec<&'static str>)> {
    // `mem::take` would construct the reserved default buffers for every player command only
    // to drop them when this move returns its existing buffers. Leave an empty placeholder
    // instead; `user_cmd::run` always puts `list.into_buffers()` back before the next command.
    let buffers = std::mem::replace(&mut edicts.physents, PhysentBuffers::empty());
    let mut list = Physents::with_buffers(bsp, buffers)?;
    let origin = edicts.edicts[num].v.origin;
    let walk = Walk {
        edicts: &*edicts,
        models,
        player: num,
        vars,
        unlag,
        lag,
        refused,
        mins: origin.map(|o| o - REACH),
        maxs: origin.map(|o| o + REACH),
    };
    let mut full = Vec::new();
    walk.add_links(&mut list, 0, &mut full);
    Some((list, full))
}

/// What SV_AddLinksToPM_ offers to SV_AllowPhysent: not filtered by group, not the
/// player's own, and of a solid kind.
fn offered(edicts: &EdictTable, vars: TraceVars, player: usize, check: &Edict) -> bool {
    !filtered_by_group(edicts, vars, player, check)
        && check.v.owner != Some(player as u16)
        && matches!(
            check.v.solid,
            SOLID_BSP | SOLID_BBOX | SOLID_SLIDEBOX | SOLID_NOT
        )
}

fn filtered_by_group(edicts: &EdictTable, vars: TraceVars, player: usize, check: &Edict) -> bool {
    let info = check.v.groupinfo;
    if info == 0 {
        return false;
    }
    let shared = (info & edicts.edicts[player].v.groupinfo) != 0;
    if vars.group_op != 0 {
        return vars.group_op == GROUP_OP_NAND && shared;
    }
    !shared
}

/// The edicts the walk of player `num` asks SV_AllowPhysent about, in its order.
pub(crate) fn candidates(edicts: &EdictTable, vars: TraceVars, num: usize) -> Vec<u16> {
    let origin = edicts.edicts[num].v.origin;
    let mins = origin.map(|o| o - REACH);
    let maxs = origin.map(|o| o + REACH);
    let mut found = Vec::new();
    let mut nodes = vec![0];
    while let Some(node) = nodes.pop() {
        let area = &edicts.tree.nodes[node];
        let solid = area.solid.iter().copied();
        found.extend(solid.filter(|&e| {
            offered(edicts, vars, num, &edicts.edicts[usize::from(e)])
                && !edicts.passes_through(num, usize::from(e))
        }));
        if area.axis != -1 {
            let axis = area.axis as usize;
            // The first child is walked first.
            if mins[axis] < area.dist {
                nodes.push(area.children[1]);
            }
            if maxs[axis] > area.dist {
                nodes.push(area.children[0]);
            }
        }
    }
    found
}

impl Walk<'_, '_> {
    fn maxclients(&self) -> usize {
        self.edicts.max_clients.min(MAX_CLIENTS)
    }

    /// The origin of the client edict `e` before the rewind, when the rewind moved it
    /// (SV_GetTrueOrigin).
    fn true_origin(&self, e: usize) -> Option<[f32; 3]> {
        let cl = self.lag?;
        self.unlag
            .true_origin(cl, e.checked_sub(1)?, self.maxclients())
    }

    /// The bounds of the client edict `e` before the rewind, when the rewind moved it
    /// (SV_GetTrueMinMax). Only FL_CLIENT edicts are rewound.
    fn true_min_max(&self, e: usize) -> Option<([f32; 3], [f32; 3])> {
        if (self.edicts.edicts[e].v.flags & FL_CLIENT) == 0 {
            return None;
        }
        let cl = self.lag?;
        self.unlag
            .true_min_max(cl, e.checked_sub(1)?, self.maxclients())
    }

    /// The `mins` and `maxs` of the client edict `e` before the rewind, when it has those of the
    /// rewind now.
    fn true_box(&self, e: usize) -> Option<[[f32; 3]; 2]> {
        if !self.edicts.rewound_boxes.has(e.checked_sub(1)?) {
            return None;
        }
        let cl = self.lag?;
        self.unlag
            .true_box(cl, e.checked_sub(1)?, self.maxclients())
    }

    fn collidable(&self, e: usize) -> bool {
        let edict = &self.edicts.edicts[e];
        let v = &edict.v;
        if v.solid == SOLID_NOT && (v.skin == 0 || v.modelindex == 0) {
            return false;
        }
        if (v.flags & FL_MONSTERCLIP) != 0 && v.solid == SOLID_BSP {
            return false;
        }
        if e == self.player {
            return false;
        }
        if (v.flags & FL_CLIENT) != 0 && v.health <= 0.0 {
            return false;
        }
        if v.mins[2] == 0.0 && v.maxs[2] == 1.0 {
            return false;
        }
        if v.size.iter().map(|s| s * s).sum::<f32>().sqrt() == 0.0 {
            return false;
        }
        let (fmin, fmax) = self.true_min_max(e).unwrap_or((v.absmin, v.absmax));
        bounds_intersect(self.mins, self.maxs, fmin, fmax)
    }

    /// The SOLID_BSP collision model of `index`. An invalid or non-brush SOLID_BSP slot has the
    /// same box fallback as the server trace, rather than silently dropping the PM physent.
    fn solid_bsp_model_slot(&self, index: u16) -> (Option<usize>, Option<Arc<Bsp>>, bool) {
        match self.models.get(usize::from(index)) {
            Some(ModelRef::Brush(submodel)) => (Some(*submodel), None, false),
            Some(ModelRef::ExternalBrush(bsp)) => (Some(0), Some(Arc::clone(bsp)), false),
            Some(ModelRef::Studio) => (None, None, true),
            Some(ModelRef::Other) | None => (None, None, false),
        }
    }

    /// `SV_CopyEdictToPhysent` still gives SOLID_NOT a model entry. A non-brush model has no PM
    /// hull, so keep its no-hull flag rather than borrowing the recoverable SOLID_BSP box. An
    /// invalid index is absent, as it was before that recovery.
    fn solid_not_model_slot(&self, index: u16) -> Option<(Option<usize>, Option<Arc<Bsp>>, bool)> {
        match self.models.get(usize::from(index))? {
            ModelRef::Brush(submodel) => Some((Some(*submodel), None, false)),
            ModelRef::ExternalBrush(bsp) => Some((Some(0), Some(Arc::clone(bsp)), false)),
            ModelRef::Studio | ModelRef::Other => Some((None, None, true)),
        }
    }

    /// The physent of edict `e`. None for a model index past the model table.
    fn copy_to_physent(&self, e: usize) -> Option<Physent> {
        let edict = &self.edicts.edicts[e];
        let v = &edict.v;

        let mut origin = v.origin;
        if (1..=self.edicts.max_clients).contains(&e) {
            origin = self.true_origin(e).unwrap_or(origin);
        }

        let (model, model_bsp, studio) = match v.solid {
            SOLID_BSP => self.solid_bsp_model_slot(v.modelindex),
            SOLID_NOT if v.modelindex != 0 => self.solid_not_model_slot(v.modelindex)?,
            // SOLID_BBOX and SOLID_SLIDEBOX keep their box; see `push_physent` for hitboxes.
            _ => (None, None, false),
        };
        // A box copies mins and maxs; a brush or studio model copies neither.
        let (mins, maxs) = if model.is_some() || studio {
            ([0.0; 3], [0.0; 3])
        } else {
            let [mins, maxs] = self.true_box(e).unwrap_or([v.mins, v.maxs]);
            (mins, maxs)
        };

        Some(Physent {
            model,
            model_bsp,
            origin,
            angles: v.angles,
            solid: i32::from(v.solid),
            skin: v.skin,
            info: e as i32,
            mins,
            maxs,
            studio,
            player: (1..=self.edicts.max_clients).contains(&e),
        })
    }

    /// Adds a physent. One of SOLID_BBOX whose model has STUDIO_TRACE_HITBOX takes the hitboxes of
    /// the model (SV_CopyEdictToPhysent).
    fn push_physent(&self, list: &mut Physents<'_>, e: usize, pe: Physent) -> Option<()> {
        let hulls = match self.edicts.edicts[e].v.solid {
            SOLID_BBOX => PhysentHulls::of(self.edicts, e, pe.origin),
            _ => None,
        };
        match hulls {
            Some(mut hulls) => list.push_hitboxes(pe, |size, out| hulls.append(size, out)),
            None => list.push(pe)?,
        }
        Some(())
    }

    /// Walks the node's solid list, then the children the reach overlaps. A full physent
    /// list returns from this node alone, as the C loop does: the node's remaining edicts
    /// and children are skipped, and the parent carries on.
    fn add_links(&self, list: &mut Physents<'_>, node: usize, full: &mut Vec<&'static str>) {
        let area = &self.edicts.tree.nodes[node];
        for &e in &area.solid {
            let e = usize::from(e);
            let edict = &self.edicts.edicts[e];
            if !offered(self.edicts, self.vars, self.player, edict)
                || self.edicts.passes_through(self.player, e)
            {
                continue;
            }
            // SV_AllowPhysent's answers, asked before the walk. The visents list is not kept.
            if self.refused.contains(&(e as u16)) || !self.collidable(e) {
                continue;
            }
            // solid or a skin other than -16 makes a physent; the rest are moveents.
            let is_physent = edict.v.solid != SOLID_NOT || edict.v.skin != -16;
            let Some(pe) = self.copy_to_physent(e) else {
                continue;
            };
            if is_physent {
                if list.list().len() >= MAX_PHYSENTS {
                    full.push("SV_AddLinksToPM:  pmove->numphysent >= MAX_PHYSENTS\n");
                    return;
                }
                if self.push_physent(list, e, pe).is_none() {
                    continue;
                }
            } else {
                if list.moveents().len() >= MAX_MOVEENTS {
                    full.push("SV_AddLinksToPM:  pmove->nummoveent >= MAX_MOVEENTS\n");
                    continue;
                }
                if list.push_moveent(pe).is_none() {
                    continue;
                }
            }
        }

        if area.axis != -1 {
            let axis = area.axis as usize;
            if self.maxs[axis] > area.dist {
                self.add_links(list, area.children[0], full);
            }
            if self.mins[axis] < area.dist {
                self.add_links(list, area.children[1], full);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edict::set_min_max_size;
    use crate::world::link_edict;
    use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
    use gs_studio::{Model, SeqDesc};
    use std::sync::Arc;

    fn testroom() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("parses")
    }

    /// Two client slots and the player in slot 1 at the origin, linked into a tree
    /// over the whole map range.
    fn table(bsp: &Bsp) -> EdictTable {
        let mut t = EdictTable::new(2, 8);
        t.clear_world([-4096.0; 3], [4096.0; 3]);
        place(&mut t, bsp, 1, SOLID_SLIDEBOX, [0.0; 3]);
        t
    }

    /// Puts a 32-unit box edict at `origin` with `solid`, and links it.
    fn place(t: &mut EdictTable, bsp: &Bsp, num: usize, solid: u8, origin: [f32; 3]) {
        let v = &mut t.edicts[num].v;
        v.solid = solid;
        v.origin = origin;
        set_min_max_size(v, [-16.0; 3], [16.0; 3]).expect("test bounds");
        link_edict(num, t, bsp);
    }

    /// The walk asks SV_AllowPhysent about the solid edicts in its order, and a refused
    /// one makes no physent.
    #[test]
    fn a_refused_edict_makes_no_physent() {
        let bsp = testroom();
        let mut t = table(&bsp);
        place(&mut t, &bsp, 2, SOLID_SLIDEBOX, [50.0, 0.0, 0.0]);
        place(&mut t, &bsp, 3, SOLID_SLIDEBOX, [-50.0, 0.0, 0.0]);
        t.edicts[3].v.owner = Some(1);
        // The player too, as the reference asks before SV_IsCollidableInPM drops it.
        assert_eq!(candidates(&t, TraceVars::default(), 1), [1, 2]);
        let (list, _) = build(
            &mut t,
            &[ModelRef::Other, ModelRef::Brush(0)],
            TraceVars::default(),
            1,
            &bsp,
            &Unlag::default(),
            None,
            &[2],
        )
        .expect("world hulls");
        let infos: Vec<i32> = list.list().iter().map(|pe| pe.info).collect();
        assert_eq!(infos, [0]);
    }

    fn build_for_player<'a>(t: &mut EdictTable, bsp: &'a Bsp) -> Physents<'a> {
        build_with_lines(t, bsp).0
    }

    fn build_with_lines<'a>(t: &mut EdictTable, bsp: &'a Bsp) -> (Physents<'a>, Vec<&'static str>) {
        let models = [ModelRef::Other, ModelRef::Brush(0)];
        build(
            t,
            &models,
            TraceVars::default(),
            1,
            bsp,
            &Unlag::default(),
            None,
            &[],
        )
        .expect("the testroom has the player hulls")
    }

    /// The infos of the physents and the moveents `build` makes for the player in slot 1.
    fn lists(t: &mut EdictTable, bsp: &Bsp) -> (Vec<i32>, Vec<i32>) {
        let list = build_for_player(t, bsp);
        (
            list.list().iter().map(|pe| pe.info).collect(),
            list.moveents().iter().map(|pe| pe.info).collect(),
        )
    }

    #[test]
    fn an_edict_50_units_away_is_a_physent_and_one_300_away_is_not() {
        let bsp = testroom();
        let mut t = table(&bsp);
        place(&mut t, &bsp, 3, SOLID_SLIDEBOX, [50.0, 0.0, 0.0]);
        place(&mut t, &bsp, 4, SOLID_SLIDEBOX, [300.0, 0.0, 0.0]);
        assert_eq!(lists(&mut t, &bsp), (vec![0, 3], vec![]));
    }

    /// A studio model (SOLID_BSP with a model that is not a brush) fills its physent slot in the
    /// order it was linked, as SV_CopyEdictToPhysent does, so a box linked after it is physent 2
    /// and keeps that index. The studio entry traces nothing. link_edict only links a SOLID_BSP
    /// edict that has a model name (world.rs), so the studio edict carries one.
    #[test]
    fn a_studio_model_linked_first_keeps_its_slot_and_the_box_after_it_is_physent_two() {
        let bsp = testroom();
        let mut t = table(&bsp);
        t.edicts[2].v.model = "models/studio.mdl".to_string();
        place(&mut t, &bsp, 2, SOLID_BSP, [50.0, 0.0, 0.0]);
        place(&mut t, &bsp, 3, SOLID_SLIDEBOX, [-50.0, 0.0, 0.0]);
        assert_eq!(lists(&mut t, &bsp), (vec![0, 2, 3], vec![]));
    }

    /// SV_CopyEdictToPhysent carries a separately precached BSP through to the player trace;
    /// it is not a submodel index of the map BSP.
    #[test]
    fn a_separate_bsp_physent_keeps_its_loaded_bsp() {
        let bsp = testroom();
        let external = Arc::new(
            Bsp::parse(
                &std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../testdata/maps/watertest.bsp"
                ))
                .expect("watertest.bsp"),
            )
            .expect("watertest parses"),
        );
        let models = [
            ModelRef::Other,
            ModelRef::Brush(0),
            ModelRef::ExternalBrush(Arc::clone(&external)),
        ];
        let mut t = table(&bsp);
        t.edicts[2].v.modelindex = 2;
        t.edicts[2].v.model = "models/box.bsp".to_string();
        place(&mut t, &bsp, 2, SOLID_BSP, [50.0, 0.0, 0.0]);
        let (list, _) = build(
            &mut t,
            &models,
            TraceVars::default(),
            1,
            &bsp,
            &Unlag::default(),
            None,
            &[],
        )
        .expect("world hulls");
        let physent = list
            .list()
            .iter()
            .find(|pe| pe.info == 2)
            .expect("brush physent");
        assert_eq!(physent.model, Some(0));
        assert!(Arc::ptr_eq(
            physent.model_bsp.as_ref().expect("external BSP"),
            &external
        ));
    }

    /// A SOLID_BSP entity with an invalid model slot falls back to the same box that the server
    /// trace uses. It must remain in the player list instead of becoming walk-through space.
    #[test]
    fn a_bad_solid_bsp_modelindex_is_a_player_collision_box() {
        let bsp = testroom();
        let mut t = table(&bsp);
        t.edicts[2].v.modelindex = 99;
        t.edicts[2].v.model = "models/missing.bsp".to_string();
        place(&mut t, &bsp, 2, SOLID_BSP, [50.0, 0.0, 0.0]);
        let (list, _) = build_with_lines(&mut t, &bsp);
        let pe = list
            .list()
            .iter()
            .find(|pe| pe.info == 2)
            .expect("box physent for the bad slot");
        assert_eq!(pe.model, None);
        assert!(pe.model_bsp.is_none());
        assert!(!pe.studio);
        assert_eq!((pe.mins, pe.maxs), ([-16.0; 3], [16.0; 3]));
    }

    /// `_PM_PlayerTrace` and `_PM_TestPlayerPosition` skip a model-bearing SOLID_NOT water field. A
    /// sprite has no collision hull, so the SOLID_BSP recovery box must not turn it into an
    /// invisible wall; a bad SOLID_BSP slot still keeps that box.
    #[test]
    fn only_a_bad_solid_bsp_slot_becomes_a_player_collision_box() {
        let bsp = testroom();
        let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Other];
        let mut t = table(&bsp);

        t.edicts[2].v.modelindex = 2;
        t.edicts[2].v.model = "sprites/water.spr".to_string();
        t.edicts[2].v.skin = -3;
        place(&mut t, &bsp, 2, SOLID_NOT, [100.0, 100.0, 100.0]);

        t.edicts[3].v.modelindex = 99;
        t.edicts[3].v.model = "models/bad.bsp".to_string();
        place(&mut t, &bsp, 3, SOLID_BSP, [200.0, 100.0, 100.0]);

        let (list, _) = build(
            &mut t,
            &models,
            TraceVars::default(),
            1,
            &bsp,
            &Unlag::default(),
            None,
            &[],
        )
        .expect("world hulls");
        let sprite = list
            .list()
            .iter()
            .find(|pe| pe.info == 2)
            .expect("sprite field physent");
        assert!(sprite.studio, "a sprite keeps the no-hull PM path");
        assert_eq!((sprite.mins, sprite.maxs), ([0.0; 3], [0.0; 3]));
        assert_eq!(
            list.trace_all(2, [60.0, 100.0, 100.0], [140.0, 100.0, 100.0])
                .ent,
            -1,
            "a water sprite is not a wall"
        );
        assert_eq!(list.test_position(2, [100.0; 3]), None);

        let bad = list
            .list()
            .iter()
            .position(|pe| pe.info == 3)
            .expect("bad SOLID_BSP physent");
        assert_eq!(
            list.trace_all(2, [150.0, 100.0, 100.0], [250.0, 100.0, 100.0])
                .ent,
            bad as i32,
            "the SOLID_BSP recovery box remains solid"
        );
    }

    /// A SOLID_BBOX edict whose model has STUDIO_TRACE_HITBOX stops the player at the hitbox,
    /// grown by the player's hull, and not at its own box. Without the flag it is the box.
    #[test]
    fn a_model_that_is_traced_by_its_hitboxes_stops_the_player_there() {
        for (flags, top, hitgroup) in [(0x200, 36.0 + 30.0, 1), (0, 36.0 + 16.0, 0)] {
            let bsp = testroom();
            let mut t = table(&bsp);
            let limb = |group, bbmax| HitboxSpec {
                bone: 0,
                group,
                bbmin: [-4.0; 3],
                bbmax,
            };
            let model = ModelBuilder::new()
                .bone("root", None)
                .hitbox(limb(2, [4.0; 3]))
                .hitbox(limb(1, [4.0, 4.0, 30.0]))
                .sequence(SeqDesc {
                    numframes: 1,
                    numblends: 1,
                    ..SeqDesc::default()
                })
                .flags(flags);
            let model = Model::parse(&model.build()).expect("testmodel parses");
            t.studio.set_model(2, Arc::new(model));
            t.edicts[2].v.modelindex = 2;
            place(&mut t, &bsp, 2, SOLID_BBOX, [100.0, 100.0, 60.0]);
            let list = build_for_player(&mut t, &bsp);
            let tr = list.trace_all(0, [100.0, 100.0, 200.0], [100.0, 100.0, 60.0]);
            assert_eq!((tr.ent, tr.hitgroup), (1, hitgroup), "{flags:#x}: {tr:?}");
            // DIST_EPSILON above the face.
            let height = tr.end_pos[2] - 60.0 - top;
            assert!((height - 0.031_25).abs() < 1e-3, "{flags:#x}: {height}");
        }
    }

    /// The tree walk of SV_AddLinksToPM_: the world comes first, then the area nodes the reach
    /// overlaps, each node's solid list in link order. Two edicts at y +100 and two at y -100 come
    /// out as 2, 3, 4, 5, the order they were linked.
    #[test]
    fn the_tree_walk_lists_the_edicts_on_each_side_in_tree_order() {
        let bsp = testroom();
        let mut t = table(&bsp);
        place(&mut t, &bsp, 2, SOLID_SLIDEBOX, [0.0, 100.0, 0.0]);
        place(&mut t, &bsp, 3, SOLID_SLIDEBOX, [50.0, 100.0, 0.0]);
        place(&mut t, &bsp, 4, SOLID_SLIDEBOX, [0.0, -100.0, 0.0]);
        place(&mut t, &bsp, 5, SOLID_SLIDEBOX, [50.0, -100.0, 0.0]);
        assert_eq!(lists(&mut t, &bsp).0, vec![0, 2, 3, 4, 5]);
    }

    #[test]
    fn the_mover_its_owner_and_a_dead_client_are_not_physents() {
        let bsp = testroom();
        let mut t = table(&bsp);
        // Slot 2 is a client that is dead: FL_CLIENT with no health.
        place(&mut t, &bsp, 2, SOLID_SLIDEBOX, [50.0, 0.0, 0.0]);
        t.edicts[2].v.flags = FL_CLIENT;
        t.edicts[2].v.health = 0.0;
        // An edict the player owns, within reach.
        place(&mut t, &bsp, 3, SOLID_SLIDEBOX, [50.0, 0.0, 0.0]);
        t.edicts[3].v.owner = Some(1);
        assert_eq!(lists(&mut t, &bsp), (vec![0], vec![]));
    }

    #[test]
    fn a_solid_not_edict_with_skin_minus_16_and_a_model_is_a_moveent() {
        let bsp = testroom();
        let mut t = table(&bsp);
        // SV_LinkEdict leaves a SOLID_NOT edict at skin -1 or more unlinked, so the skin is set
        // before the link.
        t.edicts[3].v.skin = -16;
        t.edicts[3].v.modelindex = 1;
        place(&mut t, &bsp, 3, SOLID_NOT, [50.0, 0.0, 0.0]);
        assert_eq!(lists(&mut t, &bsp), (vec![0], vec![3]));
        let list = build_for_player(&mut t, &bsp);
        assert_eq!(list.moveents()[0].model, Some(0));
    }

    /// Full moveents skip the edict; full physents end the node. Each tells the console.
    #[test]
    fn an_edict_without_room_in_its_list_is_told_to_the_console() {
        let bsp = testroom();
        let mut t = table(&bsp);
        let first = t.edicts.len();
        let boxes = first + MAX_MOVEENTS + 2;
        t.edicts.resize(boxes + MAX_PHYSENTS + 5, Edict::default());
        for num in first..boxes {
            t.edicts[num].v.skin = -16;
            t.edicts[num].v.modelindex = 1;
            place(&mut t, &bsp, num, SOLID_NOT, [50.0, 0.0, 0.0]);
        }
        for num in boxes..t.edicts.len() {
            place(&mut t, &bsp, num, SOLID_SLIDEBOX, [50.0, 0.0, 0.0]);
        }
        let (list, lines) = build_with_lines(&mut t, &bsp);
        assert_eq!(list.list().len(), MAX_PHYSENTS);
        assert_eq!(list.moveents().len(), MAX_MOVEENTS);
        let moveents = "SV_AddLinksToPM:  pmove->nummoveent >= MAX_MOVEENTS\n";
        let physents = "SV_AddLinksToPM:  pmove->numphysent >= MAX_PHYSENTS\n";
        assert_eq!(lines, [moveents, moveents, physents]);
    }
}
