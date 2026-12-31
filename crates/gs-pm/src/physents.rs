//! The physents of the movement: the brush entities the player trace, the
//! point contents and the position test read. physents[0] is always the world
//! model. The engine's `pmove->physents` list is built from the entities by
//! SV_AddLinksToPM; this module takes the list as given.
//!
//! A physent is a BSP submodel, a box (no model), or a studio model that is traced by its hitboxes
//! (`Physents::push_hitboxes`).

use super::{
    trace::{hitbox_trace, hull_point_contents, hull_trace, BOX_NODES},
    World,
};
use gs_bsp::mathlib::{angle_vectors, angle_vectors_transpose, dot};
use gs_bsp::{
    Bsp, FilledBox, Hull, Plane, Trace, CONTENTS_CURRENT_0, CONTENTS_CURRENT_DOWN, CONTENTS_EMPTY,
    CONTENTS_SOLID, CONTENTS_WATER,
};
use std::sync::Arc;

/// `CONTENTS_LADDER`, the skin of a func_ladder moveent.
pub(crate) const CONTENTS_LADDER: i32 = -16;

/// `SOLID_NOT`: a physent that is not clipped against, only read for contents.
pub const SOLID_NOT: i32 = 0;
/// `SOLID_BSP`: a brush physent the player collides with.
pub const SOLID_BSP: i32 = 4;

/// `MAX_PHYSENTS`: the physents of one move, the world included.
pub const MAX_PHYSENTS: usize = 600;
/// `MAX_MOVEENTS`: the brush entities the move keeps apart.
pub const MAX_MOVEENTS: usize = 64;

/// `clip_mins` of BSP hulls 0..3, set in Mod_LoadBrushModel.
const CLIP_MINS: [[f32; 3]; 4] = [
    [0.0; 3],
    [-16.0, -16.0, -36.0],
    [-32.0, -32.0, -32.0],
    [-16.0, -16.0, -18.0],
];

/// `player_mins` per usehull.
const PLAYER_MINS: [[f32; 3]; 4] = [
    crate::PLAYER_MINS[0],
    crate::PLAYER_MINS[1],
    [0.0; 3],
    [-32.0, -32.0, -32.0],
];

/// `player_maxs` per usehull, with the game's ducked top of 32 that SV_GetPlayerHulls writes: the
/// engine's traces read this table, not pmove's copy (`crate::PLAYER_MAXS`).
const PLAYER_MAXS: [[f32; 3]; 4] = [
    crate::HULL_MAXS[0],
    crate::HULL_MAXS[1],
    [0.0; 3],
    [32.0, 32.0, 32.0],
];

/// The fields of `physent_t` the movement reads. `model` is the index of the
/// BSP submodel, the world's `*0` for physents[0]; None is a box physent.
#[derive(Clone, Debug)]
pub struct Physent {
    /// `pe->model`: None when the physent is a box.
    pub model: Option<usize>,
    /// The separately loaded BSP of `model`, when it is not one of the world's submodels.
    pub model_bsp: Option<Arc<Bsp>>,
    pub origin: [f32; 3],
    /// `pe->angles`: a nonzero angle rotates a SOLID_BSP physent's trace.
    pub angles: [f32; 3],
    pub solid: i32,
    /// `pe->skin`: the contents of a SOLID_NOT physent such as water.
    pub skin: i32,
    /// `pe->info`: the edict number the physent was copied from.
    pub info: i32,
    /// `pe->mins`, `pe->maxs`: the box of a box physent, in the edict's frame.
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    /// A studio model in the place of a brush or a box, with no `model` here. It has the
    /// hitboxes that `push_hitboxes` gave it. Without any it keeps its slot and stops
    /// nothing, as a brush physent of a studio model does, whose hulls have no nodes.
    pub studio: bool,
    /// `pe->player != 0`: the physent is a client. The engine stores the edict number there for a
    /// client and 0 otherwise; the flailing branch of PM_CheckStuck only tests it for nonzero, so a
    /// bool keeps all it reads.
    pub player: bool,
}

impl PartialEq for Physent {
    fn eq(&self, other: &Self) -> bool {
        self.model == other.model
            && match (&self.model_bsp, &other.model_bsp) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.origin == other.origin
            && self.angles == other.angles
            && self.solid == other.solid
            && self.skin == other.skin
            && self.info == other.info
            && self.mins == other.mins
            && self.maxs == other.maxs
            && self.studio == other.studio
            && self.player == other.player
    }
}

/// The planes of the box `mins`..`maxs`: plane i is on the axis `i >> 1`, on `maxs` for even
/// i and `mins` for odd i.
fn box_planes(mins: [f32; 3], maxs: [f32; 3]) -> [Plane; 6] {
    let dists = [maxs[0], mins[0], maxs[1], mins[1], maxs[2], mins[2]];
    std::array::from_fn(|i| Plane {
        normal: [0, 1, 2].map(|k| if k == i >> 1 { 1.0 } else { 0.0 }),
        dist: dists[i],
        kind: (i >> 1) as u8,
    })
}

/// Where the hitboxes of the physent `index` are in `PhysentBuffers::hitboxes`: `count` for
/// each of the four player hulls, from `start` on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HitboxSpan {
    index: usize,
    start: usize,
    count: usize,
}

/// `pmtrace_t`: the trace and the index of the physent it hit (-1 for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PmTrace {
    pub trace: Trace,
    /// `pmtrace_t::ent`: the physent index, or -1.
    pub ent: i32,
    /// `pmtrace_t::hitgroup`: the group of the hitbox it hit, of a model with more than one.
    pub hitgroup: i32,
}

/// One entry of `pmove->touchindex`: the trace of a touch, and the velocity the
/// touch is run with (`pmtrace_t::deltavelocity`, set by PM_AddToTouched).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PmTouch {
    pub tr: PmTrace,
    pub deltavelocity: [f32; 3],
}

impl std::ops::Deref for PmTrace {
    type Target = Trace;

    fn deref(&self) -> &Trace {
        &self.trace
    }
}

/// The box that a sweep or a point stays in, a unit larger on each side. The original walks
/// the tree of every physent; a physent whose filled box is out of reach adds nothing.
struct Reach {
    low: [f32; 3],
    high: [f32; 3],
}

impl Reach {
    fn new(start: [f32; 3], end: [f32; 3]) -> Reach {
        // With an end off any map (or a NaN) a unit does not cover the rounding.
        let sure = start.iter().chain(&end).all(|x| x.abs() < 65536.0);
        let slack = if sure { 1.0 } else { f32::INFINITY };
        Reach {
            low: [0, 1, 2].map(|k| start[k].min(end[k]) - slack),
            high: [0, 1, 2].map(|k| start[k].max(end[k]) + slack),
        }
    }

    /// Whether it meets the box `mins`..`maxs` at `offset`.
    #[inline]
    fn meets(&self, offset: [f32; 3], (mins, maxs): FilledBox) -> bool {
        let mut apart = false;
        for k in 0..3 {
            apart |= self.low[k] > maxs[k] + offset[k];
            apart |= self.high[k] < mins[k] + offset[k];
        }
        !apart
    }
}

/// The lists of `pmove`, kept by the caller so a command refills them without
/// allocating: `physents`, `moveents` and the touch list `touchindex`, reserved
/// at MAX_PHYSENTS, MAX_MOVEENTS and MAX_PHYSENTS once.
#[derive(Clone, Debug, PartialEq)]
pub struct PhysentBuffers {
    list: Vec<Physent>,
    moveents: Vec<Physent>,
    touches: Vec<PmTouch>,
    hitboxes: Vec<gs_studio::Hull>,
    spans: Vec<HitboxSpan>,
}

impl Default for PhysentBuffers {
    fn default() -> Self {
        Self {
            list: Vec::with_capacity(MAX_PHYSENTS),
            moveents: Vec::with_capacity(MAX_MOVEENTS),
            touches: Vec::with_capacity(MAX_PHYSENTS),
            hitboxes: Vec::new(),
            spans: Vec::new(),
        }
    }
}

impl PhysentBuffers {
    /// An allocation-free placeholder while the owner lends its kept buffers to one move.
    /// `Physents::world` and an edict table use `Default` to reserve the real buffers once.
    pub fn empty() -> Self {
        Self {
            list: Vec::new(),
            moveents: Vec::new(),
            touches: Vec::new(),
            hitboxes: Vec::new(),
            spans: Vec::new(),
        }
    }

    /// The capacities of the physent, moveent and touch lists. A refill that keeps
    /// them unchanged did not allocate.
    pub fn capacities(&self) -> (usize, usize, usize) {
        (
            self.list.capacity(),
            self.moveents.capacity(),
            self.touches.capacity(),
        )
    }

    /// The touch list, `pmove->touchindex`, for the move to take and give back.
    pub fn touches_mut(&mut self) -> &mut Vec<PmTouch> {
        &mut self.touches
    }
}

/// `pmove->physents` over one BSP: entry 0 is the world.
pub struct Physents<'a> {
    bsp: &'a Bsp,
    list: Vec<Physent>,
    /// `pmove->moveents`: the brush entities the physent test skips, such as
    /// func_ladder. Only PM_Ladder reads them.
    moveents: Vec<Physent>,
    /// The touch list the buffers keep: `pmove->touchindex`, taken by the move.
    touches: Vec<PmTouch>,
    /// The hitboxes of the studio physents, and whose they are.
    hitboxes: Vec<gs_studio::Hull>,
    spans: Vec<HitboxSpan>,
}

impl<'a> Physents<'a> {
    /// The list with the world alone: physents[0], SOLID_BSP at the origin.
    /// None if the map has no world model or no hull 0, 1 or 3.
    pub fn world(bsp: &'a Bsp) -> Option<Self> {
        Self::with_buffers(bsp, PhysentBuffers::default())
    }

    /// The list with the world alone, in the buffers `buffers` (cleared, capacity kept).
    /// None if the map has no world model or no hull 0, 1 or 3; the buffers are dropped then.
    pub fn with_buffers(bsp: &'a Bsp, buffers: PhysentBuffers) -> Option<Self> {
        if !Self::has_world_hulls(bsp) {
            return None;
        }
        let world = Physent {
            model: Some(0),
            model_bsp: None,
            origin: [0.0; 3],
            angles: [0.0; 3],
            solid: SOLID_BSP,
            skin: 0,
            info: 0,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            studio: false,
            player: false,
        };
        let PhysentBuffers {
            mut list,
            mut moveents,
            touches,
            mut hitboxes,
            mut spans,
        } = buffers;
        list.clear();
        moveents.clear();
        hitboxes.clear();
        spans.clear();
        list.push(world);
        Some(Self {
            bsp,
            list,
            moveents,
            touches,
            hitboxes,
            spans,
        })
    }

    /// Whether the world has the three player hulls the lists need (0, 1 and 3).
    /// Allocates nothing.
    pub fn has_world_hulls(bsp: &Bsp) -> bool {
        [0, 1, 3].iter().all(|&h| bsp.hull(0, h).is_some())
    }

    /// Gives the buffers back for the next command.
    pub fn into_buffers(self) -> PhysentBuffers {
        PhysentBuffers {
            list: self.list,
            moveents: self.moveents,
            touches: self.touches,
            hitboxes: self.hitboxes,
            spans: self.spans,
        }
    }

    /// Adds a physent after the existing ones, as SV_AddLinksToPM does.
    /// None if `pe.model` is not a submodel of the BSP.
    pub fn push(&mut self, pe: Physent) -> Option<()> {
        if let Some(model) = pe.model {
            pe.model_bsp.as_deref().unwrap_or(self.bsp).hull(model, 0)?;
        }
        self.list.push(pe);
        Some(())
    }

    /// Adds a physent that is traced by the hitboxes of its studio model. `hulls` appends
    /// them, grown by a size on each side, and is called for each player hull. When it
    /// gives None the physent is added as the box it has.
    pub fn push_hitboxes(
        &mut self,
        pe: Physent,
        mut hulls: impl FnMut([f32; 3], &mut Vec<gs_studio::Hull>) -> Option<()>,
    ) {
        let start = self.hitboxes.len();
        let posed = (0..4).all(|usehull| {
            let (mins, maxs) = (PLAYER_MINS[usehull], PLAYER_MAXS[usehull]);
            let size = [0, 1, 2].map(|k| (maxs[k] - mins[k]) * 0.5);
            hulls(size, &mut self.hitboxes).is_some()
        });
        if posed {
            self.spans.push(HitboxSpan {
                index: self.list.len(),
                start,
                count: (self.hitboxes.len() - start) / 4,
            });
        } else {
            self.hitboxes.truncate(start);
        }
        self.list.push(Physent {
            model: None,
            model_bsp: None,
            studio: posed,
            ..pe
        });
    }

    /// The hitboxes of the studio physent `index` for the player hull `usehull`.
    fn hitboxes(&self, index: usize, usehull: usize) -> &[gs_studio::Hull] {
        match self.spans.iter().find(|s| s.index == index) {
            Some(s) => &self.hitboxes[s.start + usehull * s.count..][..s.count],
            None => &[],
        }
    }

    /// Adds a moveent, as SV_AddLinksToPM does for a non-physent brush. A studio
    /// moveent keeps its slot with no model.
    /// None if `pe.model` is not a submodel of the BSP.
    pub fn push_moveent(&mut self, pe: Physent) -> Option<()> {
        if !pe.studio {
            pe.model_bsp
                .as_deref()
                .unwrap_or(self.bsp)
                .hull(pe.model?, 0)?;
        }
        self.moveents.push(pe);
        Some(())
    }

    /// The physents, in list order.
    pub fn list(&self) -> &[Physent] {
        &self.list
    }

    /// The moveents, in list order.
    pub fn moveents(&self) -> &[Physent] {
        &self.moveents
    }

    /// The touch list, `pmove->touchindex`, which the move takes and gives back.
    pub fn touches_mut(&mut self) -> &mut Vec<PmTouch> {
        &mut self.touches
    }

    /// The BSP hull a player hull of `usehull` walks. `offset` below gives the other half of
    /// the result.
    fn bsp_hull_index(usehull: usize) -> usize {
        match usehull {
            1 => 3,
            2 => 0,
            3 => 2,
            _ => 1,
        }
    }

    /// A moveent has a model only when it is a brush, which is the `mod_brush` test:
    /// The first moveent that is a ladder and holds the player hull `usehull` at `origin`.
    pub fn ladder(&self, usehull: usize, origin: [f32; 3]) -> Option<Physent> {
        let reach = Reach::new(origin, origin);
        for pe in &self.moveents {
            let Some(model) = pe.model else {
                continue;
            };
            if pe.skin != CONTENTS_LADDER {
                continue;
            }
            let h = Self::bsp_hull_index(usehull);
            let offset = Self::offset(pe, usehull, h);
            let bsp = pe.model_bsp.as_deref().unwrap_or(self.bsp);
            if !reach.meets(offset, bsp.filled_box(model, h)) {
                continue;
            }
            let hull = bsp
                .hull(model, h)
                .expect("physent models are checked in push");
            let test = [0, 1, 2].map(|k| origin[k] - offset[k]);
            // The player is on the ladder when the point is not empty.
            if hull_point_contents(&hull, hull.root(), test) == CONTENTS_EMPTY {
                continue;
            }
            return Some(pe.clone());
        }
        None
    }

    /// The sweep of the point hull of `pe`, through SV_RecursiveHullCheck.
    pub fn ladder_trace(&self, pe: &Physent, start: [f32; 3], end: [f32; 3]) -> Trace {
        // A moveent is always a brush: push_moveent takes only a model.
        let hull = pe
            .model_bsp
            .as_deref()
            .unwrap_or(self.bsp)
            .hull(pe.model.expect("a moveent has a model"), 0)
            .expect("physent models are checked in push");
        // The point hull offset is the origin: its clip_mins and player_mins are zero.
        let offset = Self::offset(pe, 2, 0);
        let start_l = [0, 1, 2].map(|k| start[k] - offset[k]);
        let end_l = [0, 1, 2].map(|k| end[k] - offset[k]);
        hull.walk(start_l, end_l)
    }

    pub fn model_bounds(&self, model: usize) -> ([f32; 3], [f32; 3]) {
        let m = &self.bsp.models[model];
        (m.mins, m.maxs)
    }

    /// The offset of a physent's hull: `clip_mins - player_mins + origin`, as PM_HullForBsp and
    /// _PM_PlayerTrace compute it.
    fn offset(pe: &Physent, usehull: usize, hull: usize) -> [f32; 3] {
        [0, 1, 2].map(|k| (CLIP_MINS[hull][k] - PLAYER_MINS[usehull][k]) + pe.origin[k])
    }

    /// Whether the hull `h` of a brush physent can be hit within `reach`.
    #[inline]
    fn in_reach(
        &self,
        reach: &Reach,
        pe: &Physent,
        model: usize,
        h: usize,
        offset: [f32; 3],
    ) -> bool {
        // The world is everywhere.
        if model == 0 {
            return true;
        }
        let (mut mins, mut maxs) = pe
            .model_bsp
            .as_deref()
            .unwrap_or(self.bsp)
            .filled_box(model, h);
        if is_rotated(pe) {
            // Turned about its origin it stays in a sphere that holds the box.
            let far = [0, 1, 2].map(|k| mins[k].abs().max(maxs[k].abs()));
            let radius = dot(far, far).sqrt();
            (mins, maxs) = ([-radius; 3], [radius; 3]);
        }
        reach.meets(offset, (mins, maxs))
    }

    /// The nearest hit of the sweep from `start` to `end` over the physents, with
    /// the index of its physent.
    pub fn trace_all(&self, usehull: usize, start: [f32; 3], end: [f32; 3]) -> PmTrace {
        let mut best = Trace {
            all_solid: false,
            start_solid: false,
            in_open: false,
            in_water: false,
            fraction: 1.0,
            end_pos: end,
            plane_normal: [0.0; 3],
            plane_dist: 0.0,
        };
        let (mut ent, mut hitgroup) = (-1, 0);
        let reach = Reach::new(start, end);
        for (i, pe) in self.list.iter().enumerate() {
            if pe.studio {
                let rotated = is_rotated(pe);
                let (trace_start, trace_end) = if rotated {
                    let [f, r, u] = angle_vectors(pe.angles);
                    (
                        rotate_to_local(f, r, u, start),
                        rotate_to_local(f, r, u, end),
                    )
                } else {
                    (start, end)
                };
                let boxes = self.hitboxes(i, usehull);
                if let Some((mut total, closest)) = hitbox_trace(boxes, trace_start, trace_end) {
                    if total.fraction != 1.0 && rotated {
                        let [f, r, u] = angle_vectors_transpose(pe.angles);
                        let n = total.plane_normal;
                        total.plane_normal = [dot(f, n), dot(r, n), dot(u, n)];
                        total.end_pos = [0, 1, 2].map(|k| {
                            ((f64::from(end[k]) - f64::from(start[k])) * f64::from(total.fraction)
                                + f64::from(start[k])) as f32
                        });
                    }
                    if total.fraction < best.fraction {
                        best = total;
                        ent = i as i32;
                        hitgroup = if boxes.len() > 1 {
                            boxes[closest].group
                        } else {
                            0
                        };
                    }
                }
                continue;
            }
            // A SOLID_NOT brush with a skin is only read for contents.
            if pe.model.is_some() && pe.solid == SOLID_NOT && pe.skin != 0 {
                continue;
            }
            let boxed;
            let (hull, offset) = match pe.model {
                Some(model) => {
                    let h = Self::bsp_hull_index(usehull);
                    let offset = Self::offset(pe, usehull, h);
                    if !self.in_reach(&reach, pe, model, h, offset) {
                        continue;
                    }
                    (
                        pe.model_bsp
                            .as_deref()
                            .unwrap_or(self.bsp)
                            .hull(model, h)
                            .expect("physent models are checked in push"),
                        offset,
                    )
                }
                None => {
                    let (mins, maxs) = (box_mins(pe, usehull), box_maxs(pe, usehull));
                    if !is_rotated(pe) && !reach.meets(pe.origin, (mins, maxs)) {
                        continue;
                    }
                    boxed = box_planes(mins, maxs);
                    (Hull::new(&boxed, &BOX_NODES, 0), pe.origin)
                }
            };

            let mut start_l = [0, 1, 2].map(|k| start[k] - offset[k]);
            let mut end_l = [0, 1, 2].map(|k| end[k] - offset[k]);
            // Only SOLID_BSP physents with an angle rotate.
            let rotated = is_rotated(pe);
            if rotated {
                let [f, r, u] = angle_vectors(pe.angles);
                start_l = rotate_to_local(f, r, u, start_l);
                end_l = rotate_to_local(f, r, u, end_l);
            }

            let mut total = hull_trace(&hull, start_l, end_l, start, end);
            if total.fraction != 1.0 && rotated {
                // The plane leaves the rotated frame.
                let [f, r, u] = angle_vectors_transpose(pe.angles);
                let n = total.plane_normal;
                total.plane_normal = [dot(f, n), dot(r, n), dot(u, n)];
            }
            if total.fraction < best.fraction {
                best = total;
                (ent, hitgroup) = (i as i32, 0);
            }
        }
        PmTrace {
            trace: best,
            ent,
            hitgroup,
        }
    }

    /// the index of the first
    /// physent whose hull holds `pos` in solid, or None.
    pub fn test_position(&self, usehull: usize, pos: [f32; 3]) -> Option<usize> {
        let reach = Reach::new(pos, pos);
        for (i, pe) in self.list.iter().enumerate() {
            if pe.studio {
                let test = if is_rotated(pe) {
                    let [f, r, u] = angle_vectors(pe.angles);
                    rotate_to_local(f, r, u, pos)
                } else {
                    pos
                };
                let solid = self.hitboxes(i, usehull).iter().any(|b| {
                    let hull = Hull::new(&b.planes, &BOX_NODES, 0);
                    hull_point_contents(&hull, 0, test) == CONTENTS_SOLID
                });
                if solid {
                    return Some(i);
                }
                continue;
            }
            // The SOLID_NOT brushes with a skin are skipped.
            if pe.model.is_some() && pe.solid == SOLID_NOT && pe.skin != 0 {
                continue;
            }
            let boxed;
            let (hull, offset) = match pe.model {
                Some(model) => {
                    let h = Self::bsp_hull_index(usehull);
                    let offset = Self::offset(pe, usehull, h);
                    if !self.in_reach(&reach, pe, model, h, offset) {
                        continue;
                    }
                    (
                        pe.model_bsp
                            .as_deref()
                            .unwrap_or(self.bsp)
                            .hull(model, h)
                            .expect("physent models are checked in push"),
                        offset,
                    )
                }
                None => {
                    let (mins, maxs) = (box_mins(pe, usehull), box_maxs(pe, usehull));
                    if !is_rotated(pe) && !reach.meets(pe.origin, (mins, maxs)) {
                        continue;
                    }
                    boxed = box_planes(mins, maxs);
                    (Hull::new(&boxed, &BOX_NODES, 0), pe.origin)
                }
            };
            let mut test = [0, 1, 2].map(|k| pos[k] - offset[k]);
            if is_rotated(pe) {
                let [f, r, u] = angle_vectors(pe.angles);
                test = rotate_to_local(f, r, u, test);
            }
            if hull_point_contents(&hull, hull.root(), test) == CONTENTS_SOLID {
                return Some(i);
            }
        }
        None
    }

    /// the skin of the first
    /// SOLID_NOT physent after the world that holds `p`, or -1.
    fn link_contents(&self, p: [f32; 3]) -> i32 {
        let reach = Reach::new(p, p);
        for pe in self.list.iter().skip(1) {
            // A physent without a model is skipped.
            let Some(model) = pe.model else {
                continue;
            };
            if pe.solid != SOLID_NOT {
                continue;
            }
            let bsp = pe.model_bsp.as_deref().unwrap_or(self.bsp);
            if !reach.meets(pe.origin, bsp.filled_box(model, 0)) {
                continue;
            }
            let hull = bsp
                .hull(model, 0)
                .expect("physent models are checked in push");
            let test = [0, 1, 2].map(|k| p[k] - pe.origin[k]);
            if hull_point_contents(&hull, hull.root(), test) != -1 {
                return pe.skin;
            }
        }
        -1
    }

    /// the value it returns and the
    /// true contents it writes to `truecontents`.
    pub fn point_contents_at(&self, p: [f32; 3]) -> (i32, i32) {
        let world = self.bsp.hull(0, 0).expect("world has hull 0");
        let truecont = hull_point_contents(&world, world.root(), p);
        let entity = if (CONTENTS_CURRENT_DOWN..=CONTENTS_CURRENT_0).contains(&truecont) {
            CONTENTS_WATER
        } else if truecont == CONTENTS_SOLID {
            return (CONTENTS_SOLID, truecont);
        } else {
            truecont
        };
        let cont = self.link_contents(p);
        if cont != -1 {
            return (cont, truecont);
        }
        (entity, truecont)
    }
}

/// Only a SOLID_BSP physent with an angle is turned.
fn is_rotated(pe: &Physent) -> bool {
    pe.solid == SOLID_BSP && pe.angles != [0.0; 3]
}

/// The low corner of the box of a box physent: its mins less the player's maxs.
fn box_mins(pe: &Physent, usehull: usize) -> [f32; 3] {
    [0, 1, 2].map(|k| pe.mins[k] - PLAYER_MAXS[usehull][k])
}

/// The high corner of the box of a box physent: its maxs less the player's mins.
fn box_maxs(pe: &Physent, usehull: usize) -> [f32; 3] {
    [0, 1, 2].map(|k| pe.maxs[k] - PLAYER_MINS[usehull][k])
}

/// Projects `v` on the forward, minus right, and up of a rotated physent, as
/// _PM_PlayerTrace and _PM_TestPlayerPosition do.
fn rotate_to_local(f: [f32; 3], r: [f32; 3], u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [dot(f, v), -dot(r, v), dot(u, v)]
}

impl World for Physents<'_> {
    /// The movement code, the only caller, always passes `PM_NORMAL` and ignores no physent.
    fn trace(&self, usehull: usize, start: [f32; 3], end: [f32; 3]) -> PmTrace {
        self.trace_all(usehull, start, end)
    }

    fn point_solid(&self, usehull: usize, pos: [f32; 3]) -> bool {
        self.test_position(usehull, pos).is_some()
    }

    fn test_position(&self, usehull: usize, pos: [f32; 3]) -> Option<usize> {
        self.test_position(usehull, pos)
    }

    fn is_player(&self, index: usize) -> bool {
        self.list[index].player
    }

    fn point_contents(&self, pos: [f32; 3]) -> (i32, i32) {
        self.point_contents_at(pos)
    }

    fn true_point_contents(&self, pos: [f32; 3]) -> i32 {
        let world = self.bsp.hull(0, 0).expect("world has hull 0");
        hull_point_contents(&world, world.root(), pos)
    }

    fn ladder(&self, usehull: usize, origin: [f32; 3]) -> Option<Physent> {
        Physents::ladder(self, usehull, origin)
    }

    fn trace_model(&self, pe: &Physent, start: [f32; 3], end: [f32; 3]) -> Trace {
        self.ladder_trace(pe, start, end)
    }

    fn model_bounds(&self, model: usize) -> ([f32; 3], [f32; 3]) {
        Physents::model_bounds(self, model)
    }

    fn physents(&self) -> &[Physent] {
        self.list()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A separately loaded brush model carries its own hulls into player movement instead of
    /// treating model 0 as the map's world hull.
    #[test]
    fn an_external_bsp_physent_uses_its_own_collision_hulls() {
        let load = |name| {
            let path = format!(
                "{}/../../testdata/maps/{name}.bsp",
                env!("CARGO_MANIFEST_DIR")
            );
            Bsp::parse(&std::fs::read(path).expect("map file")).expect("map BSP")
        };
        let world = load("watertest");
        let external = Arc::new(load("testroom"));
        let mut candidate = None;
        for x in (-512..=512).step_by(32) {
            for y in (-512..=512).step_by(32) {
                for z in (-512..=512).step_by(32) {
                    let point = [x as f32, y as f32, z as f32];
                    let external_solid = external
                        .hull(0, 0)
                        .expect("external hull")
                        .point_contents(point)
                        != CONTENTS_EMPTY;
                    let world_empty = world.hull(0, 0).expect("world hull").point_contents(point)
                        == CONTENTS_EMPTY;
                    if external_solid && world_empty {
                        candidate = Some(point);
                        break;
                    }
                }
                if candidate.is_some() {
                    break;
                }
            }
            if candidate.is_some() {
                break;
            }
        }
        let point = candidate.expect("maps have a distinct collision point");
        let mut physents = Physents {
            bsp: &world,
            list: Vec::new(),
            moveents: Vec::new(),
            touches: Vec::new(),
            hitboxes: Vec::new(),
            spans: Vec::new(),
        };
        physents
            .push(Physent {
                model: Some(0),
                model_bsp: Some(external),
                origin: [0.0; 3],
                angles: [0.0; 3],
                solid: SOLID_BSP,
                skin: 0,
                info: 7,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                studio: false,
                player: false,
            })
            .expect("external model hull");
        let trace = physents.trace_all(2, point, point);
        assert_eq!(trace.ent, 0, "{trace:?}");
        assert!(trace.trace.fraction < 1.0, "{trace:?}");
        assert_eq!(physents.test_position(2, point), Some(0));
    }

    /// PM_TraceModel reads the moveent's `model`, not the map model. The separately loaded
    /// laddertest BSP has a plane where watertest has none.
    #[test]
    fn an_external_ladder_trace_uses_its_own_plane() {
        let load = |name| {
            let path = format!(
                "{}/../../testdata/maps/{name}.bsp",
                env!("CARGO_MANIFEST_DIR")
            );
            Bsp::parse(&std::fs::read(path).expect("map file")).expect("map BSP")
        };
        let world = load("watertest");
        let external = Arc::new(load("laddertest"));
        let external_hull = external.hull(0, 0).expect("external point hull");
        let world_hull = world.hull(0, 0).expect("world point hull");
        let (start, end, expected) = (-1024..=1024)
            .step_by(32)
            .flat_map(|x| {
                (-1024..=1024).step_by(32).flat_map(move |y| {
                    (-256..=512)
                        .step_by(32)
                        .map(move |z| [x as f32, y as f32, z as f32])
                })
            })
            .find_map(|end| {
                [0, 1, 2].into_iter().find_map(|axis| {
                    [-128.0, 128.0].into_iter().find_map(|delta| {
                        let mut start = end;
                        start[axis] += delta;
                        let expected = external_hull.walk(start, end);
                        let map = world_hull.walk(start, end);
                        (expected.fraction < 1.0 && !expected.start_solid && map.fraction == 1.0)
                            .then_some((start, end, expected))
                    })
                })
            })
            .expect("laddertest has a plane outside watertest");
        let pe = Physent {
            model: Some(0),
            model_bsp: Some(Arc::clone(&external)),
            origin: [0.0; 3],
            angles: [0.0; 3],
            solid: SOLID_NOT,
            skin: CONTENTS_LADDER,
            info: 7,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            studio: false,
            player: false,
        };
        let mut physents = Physents::world(&world).expect("world hulls");
        physents
            .push_moveent(pe.clone())
            .expect("external ladder hull");
        assert_eq!(physents.ladder_trace(&pe, start, end), expected);
    }

    /// PM_LinkContents reads a SOLID_NOT entity's own brush model. laddertest has contents at this
    /// point where watertest is empty.
    #[test]
    fn an_external_contents_physent_uses_its_own_bsp() {
        let load = |name| {
            let path = format!(
                "{}/../../testdata/maps/{name}.bsp",
                env!("CARGO_MANIFEST_DIR")
            );
            Bsp::parse(&std::fs::read(path).expect("map file")).expect("map BSP")
        };
        let world = load("watertest");
        let external = Arc::new(load("laddertest"));
        let external_hull = external.hull(0, 0).expect("external point hull");
        let world_hull = world.hull(0, 0).expect("world point hull");
        let point = (-1024..=1024)
            .step_by(32)
            .flat_map(|x| {
                (-1024..=1024).step_by(32).flat_map(move |y| {
                    (-256..=512)
                        .step_by(32)
                        .map(move |z| [x as f32, y as f32, z as f32])
                })
            })
            .find(|&point| {
                external_hull.point_contents(point) != CONTENTS_EMPTY
                    && world_hull.point_contents(point) == CONTENTS_EMPTY
            })
            .expect("laddertest has contents outside watertest");
        let mut physents = Physents::world(&world).expect("world hulls");
        physents
            .push(Physent {
                model: Some(0),
                model_bsp: Some(external),
                origin: [0.0; 3],
                angles: [0.0; 3],
                solid: SOLID_NOT,
                skin: CONTENTS_WATER,
                info: 9,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                studio: false,
                player: false,
            })
            .expect("external contents hull");
        assert_eq!(
            physents.point_contents_at(point),
            (CONTENTS_WATER, CONTENTS_EMPTY)
        );
    }

    /// Studio hitboxes follow the same SOLID_BSP frame rotation in the player trace and in the
    /// position test. `_PM_PlayerTrace` and `_PM_TestPlayerPosition` do this after choosing the
    /// studio hulls.
    #[test]
    fn a_rotated_solid_bsp_studio_physent_rotates_player_traces() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        let bsp = Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("testroom");
        // This directly isolates the studio entry; the test map's world would otherwise be an
        // earlier collision on this line.
        let mut physents = Physents {
            bsp: &bsp,
            list: Vec::new(),
            moveents: Vec::new(),
            touches: Vec::new(),
            hitboxes: Vec::new(),
            spans: Vec::new(),
        };
        let pe = Physent {
            model: None,
            model_bsp: None,
            origin: [0.0; 3],
            angles: [0.0, 90.0, 0.0],
            solid: SOLID_BSP,
            skin: 0,
            info: 7,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            studio: true,
            player: false,
        };
        physents.push_hitboxes(pe, |_, hulls| {
            hulls.push(gs_studio::Hull {
                group: 1,
                planes: box_planes([-20.0, -2.0, -2.0], [20.0, 2.0, 2.0]),
            });
            Some(())
        });

        let trace = physents.trace_all(2, [0.0, -100.0, 0.0], [0.0, 100.0, 0.0]);
        assert_eq!(trace.ent, 0, "{trace:?}");
        assert!(trace.trace.fraction < 0.41, "{trace:?}");
        assert_eq!(physents.test_position(2, [0.0, 10.0, 0.0]), Some(0));
    }

    /// What is left out by `in_reach` and `filled_box` is what the full walk of the tree finds
    /// nothing in, for lines and points near every brush model, turned or not.
    #[test]
    fn a_physent_out_of_reach_stops_nothing() {
        let mut maps: Vec<std::path::PathBuf> = ["testroom", "watertest", "laddertest"]
            .map(|m| format!("{}/../../testdata/maps/{m}.bsp", env!("CARGO_MANIFEST_DIR")).into())
            .to_vec();
        match std::env::var_os("TINYHLDS_DE_DUST2") {
            Some(map) => maps.push(map.into()),
            None => eprintln!("skipping de_dust2: TINYHLDS_DE_DUST2 is unset"),
        }
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move |low: f32, high: f32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            low + (high - low) * ((seed >> 40) as f32 / 16_777_216.0)
        };
        let (mut out, mut hits) = (0, 0);
        for map in &maps {
            let bsp = Bsp::parse(&std::fs::read(map).expect("read map")).expect("parse map");
            let physents = Physents::world(&bsp).expect("hulls");
            for case in 0..40_000 * (bsp.models.len() - 1).min(1) {
                let model = 1 + case % (bsp.models.len() - 1);
                let (usehull, turned) = (case / 3 % 4, case % 3 == 0);
                let pe = Physent {
                    model: Some(model),
                    origin: [0; 3].map(|_| random(-200.0, 200.0)),
                    angles: [0; 3].map(|_| if turned { random(-180.0, 180.0) } else { 0.0 }),
                    ..physents.list[0].clone()
                };
                let h = Physents::bsp_hull_index(usehull);
                let offset = Physents::offset(&pe, usehull, h);
                // A line through the box of the model or past it, down to a single point.
                let m = &bsp.models[model];
                let length = [0.0, 2.0, 100.0][case / 5 % 3];
                let start =
                    [0, 1, 2].map(|k| random(m.mins[k] - 40.0, m.maxs[k] + 40.0) + offset[k]);
                let end = start.map(|x| x + random(-length, length));
                if pe.angles == [0.0; 3] && case % 4 != 0 {
                    // Close to a side of the box that decides.
                    let (mins, maxs) = bsp.filled_box(model, h);
                    let near = [0, 1, 2].map(|k| {
                        let side = if case % 8 < 4 { mins[k] } else { maxs[k] };
                        side.clamp(-4096.0, 4096.0) + offset[k] + random(-1.5, 1.5)
                    });
                    hits += usize::from(check(&physents, &pe, h, offset, near, near, &mut out));
                }
                hits += usize::from(check(&physents, &pe, h, offset, start, end, &mut out));
            }
        }
        assert!(out > 1000 && hits > 1000, "{out} out of reach, {hits} hits");
    }

    /// Walks the whole tree. Returns whether it stops the line.
    fn check(
        physents: &Physents<'_>,
        pe: &Physent,
        h: usize,
        offset: [f32; 3],
        start: [f32; 3],
        end: [f32; 3],
        out: &mut usize,
    ) -> bool {
        let model = pe.model.expect("a brush");
        let local = |p: [f32; 3]| {
            let p = [0, 1, 2].map(|k| p[k] - offset[k]);
            let [f, r, u] = angle_vectors(pe.angles);
            if is_rotated(pe) {
                rotate_to_local(f, r, u, p)
            } else {
                p
            }
        };
        let hull = physents.bsp.hull(model, h).expect("test model hull");
        let hit = hull_trace(&hull, local(start), local(end), start, end).fraction < 1.0;
        let filled = hull_point_contents(&hull, hull.root(), local(start)) != CONTENTS_EMPTY;
        if !physents.in_reach(&Reach::new(start, end), pe, model, h, offset) {
            *out += 1;
            assert!(!hit && !filled, "{model} {h}: {start:?} {end:?} {pe:?}");
        }
        hit
    }
}
