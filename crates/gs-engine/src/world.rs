//! The collision world of the original: the area node tree that edicts are linked into, and the
//! traces that walk it.
//!
//! Lists are `Vec<u16>` in insertion order. The original's lists are intrusive circular lists, and
//! SV_ClipToLinks walks them from the head, so the order decides which entity a trace reports when
//! two hits tie. Removal keeps the order (`Vec::remove`, not `swap_remove`).

use std::sync::Arc;

use crate::cvars::{engine_cvar, Cvars};
use crate::edict::{
    set_object_collision_box, Edict, EdictTable, WorldNotice, FL_KILLME, MOVETYPE_FOLLOW,
    MOVETYPE_PUSH, MOVETYPE_PUSHSTEP, SOLID_BSP, SOLID_NOT, SOLID_SLIDEBOX, SOLID_TRIGGER,
};
use crate::random::EngineRandom;
use crate::studio_trace;
use crate::user_cmd::PmEngine;
use gs_bsp::mathlib::{angle_vectors, angle_vectors_transpose, dot};
use gs_bsp::{fraction_point, link_leafs, Bsp, Clipnode, Hull, Plane};
use gs_hooks::surface::{CvarHandle, CvarRef, PmoveSettings, TraceResult};
use gs_pm::PmStatics;

/// `AREA_DEPTH`: the tree has this many splits below the root.
pub const AREA_DEPTH: usize = 4;
/// `AREA_NODES`: the original's node array size. The tree uses `2^(AREA_DEPTH+1) - 1` of them.
pub const AREA_NODES: usize = 32;

/// One node of the area tree (areanode_t). `axis` is -1 for a leaf, whose `children` are unused.
/// `trigger` and `solid` hold edict numbers in link order (the original `trigger_edicts` and
/// `solid_edicts`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaNode {
    pub axis: i32,
    pub dist: f32,
    pub children: [usize; 2],
    pub trigger: Vec<u16>,
    pub solid: Vec<u16>,
}

/// The `area` link of an edict: the node index and whether the edict is in the
/// node's trigger list (`SOLID_TRIGGER`) or its solid list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaLink {
    pub node: usize,
    pub trigger: bool,
}

/// Where the running touch walk goes next (`touchLinksNext`): the trigger list of `node`, and the
/// edict after the one being touched. None is the list head, the end of the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TouchCursor {
    node: usize,
    next: Option<u16>,
}

/// The area node tree built once per map. Children have higher indices than their parent.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaTree {
    pub nodes: Vec<AreaNode>,
    /// Set while SV_TouchLinks walks the tree, so it is `iTouchLinkSemaphore` too: a link
    /// made by a Touch does not start a second walk. Links and unlinks keep it valid.
    touch_cursor: Option<TouchCursor>,
}

impl AreaTree {
    /// Builds the tree over the world
    /// model bounds.
    pub fn new(world_mins: [f32; 3], world_maxs: [f32; 3]) -> AreaTree {
        let mut tree = AreaTree {
            nodes: Vec::with_capacity(AREA_NODES - 1),
            touch_cursor: None,
        };
        tree.create_node(0, world_mins, world_maxs);
        tree
    }

    /// The node takes the next index before its children, as the original array does.
    fn create_node(&mut self, depth: usize, mins: [f32; 3], maxs: [f32; 3]) -> usize {
        let index = self.nodes.len();
        self.nodes.push(AreaNode {
            axis: -1,
            dist: 0.0,
            children: [0, 0],
            trigger: Vec::new(),
            solid: Vec::new(),
        });
        if depth == AREA_DEPTH {
            return index;
        }

        let size = [maxs[0] - mins[0], maxs[1] - mins[1], maxs[2] - mins[2]];
        let axis = if size[0] > size[1] { 0 } else { 1 };
        let dist = 0.5f32 * (maxs[axis] + mins[axis]);

        let mut maxs1 = maxs;
        let mut mins2 = mins;
        maxs1[axis] = dist;
        mins2[axis] = dist;

        let front = self.create_node(depth + 1, mins2, maxs);
        let back = self.create_node(depth + 1, mins, maxs1);

        let node = &mut self.nodes[index];
        node.axis = axis as i32;
        node.dist = dist;
        node.children = [front, back];
        index
    }
}

/// Removes the edict from the list it is in. An edict that is not linked is
/// left alone. Called by `link_edict` before a relink, and by the table when a
/// slot is cleared or freed.
/// A touch walk about to visit the edict goes on to the one after it.
pub fn unlink_edict(num: usize, table: &mut EdictTable) {
    let Some(link) = table.edicts[num].area.take() else {
        return;
    };
    let AreaTree {
        nodes,
        touch_cursor,
    } = &mut table.tree;
    let node = &mut nodes[link.node];
    let list = if link.trigger {
        &mut node.trigger
    } else {
        &mut node.solid
    };
    let num = num as u16;
    if let Some(at) = list.iter().position(|&n| n == num) {
        list.remove(at);
        if let Some(cursor) = touch_cursor {
            if link.trigger && cursor.node == link.node && cursor.next == Some(num) {
                cursor.next = list.get(at).copied();
            }
        }
    }
}

/// SV_LinkEdict with `touch_triggers` off: the edict is unlinked from its old place, its abs box
/// and leaf list are set (the MOVETYPE_FOLLOW copy from `aiment` included), and it goes into the
/// first area node its box crosses: the trigger list for SOLID_TRIGGER, else the solid list.
/// SOLID_NOT is not linked, unless its `skin` is below -1 (the original returns early only for
/// `skin >= -1`). The world (entity 0) and free edicts are not linked.
///
/// SV_TouchLinks(ent, sv_areanodes) runs at the end when touch_triggers is set; that part is
/// `link_with_touch`.
///
/// The edict goes before the list head, which makes it the last one. A touch walk at the
/// end of that list visits it next.
///
/// Returns true for a SOLID_BSP edict with no model, which stays out of the lists: the caller
/// prints the original's notice with `Cvars::no_model_notice`.
pub fn link_edict(num: usize, table: &mut EdictTable, bsp: &Bsp) -> bool {
    unlink_edict(num, table);
    if num == 0 || table.edicts[num].free {
        return false;
    }

    let follow = table.edicts[num].v.movetype == MOVETYPE_FOLLOW;
    match table.edicts[num].v.aiment {
        Some(aiment) if follow => {
            // MOVETYPE_FOLLOW copies the leaf list of its aiment.
            let (headnode, num_leafs, leafnums) = {
                let src = &table.edicts[usize::from(aiment)];
                (src.headnode, src.num_leafs, src.leafnums)
            };
            let e = &mut table.edicts[num];
            set_object_collision_box(&mut e.v, e.object_box);
            e.headnode = headnode;
            e.num_leafs = num_leafs;
            e.leafnums = leafnums;
        }
        _ => {
            let e = &mut table.edicts[num];
            set_object_collision_box(&mut e.v, e.object_box);
            let leafs = link_leafs(bsp, e.v.absmin, e.v.absmax, e.v.modelindex != 0, None);
            e.num_leafs = leafs.num_leafs;
            e.leafnums = leafs.leafnums;
            e.headnode = leafs.headnode;
        }
    }

    let e = &table.edicts[num];
    if e.v.solid == SOLID_NOT && e.v.skin >= -1 {
        return false;
    }
    if e.v.solid == SOLID_BSP && e.v.modelindex == 0 && e.v.model.is_empty() {
        return true;
    }

    // Find the first node the box crosses, descending while it lies on one side.
    let tree = &mut table.tree;
    let mut node = 0usize;
    loop {
        let n = &tree.nodes[node];
        if n.axis == -1 {
            break;
        }
        let axis = n.axis as usize;
        if e.v.absmin[axis] > n.dist {
            node = n.children[0];
        } else if e.v.absmax[axis] < n.dist {
            node = n.children[1];
        } else {
            break;
        }
    }

    let trigger = e.v.solid == SOLID_TRIGGER;
    let list = &mut tree.nodes[node];
    let n = num as u16;
    if trigger {
        list.trigger.push(n);
        if let Some(cursor) = &mut tree.touch_cursor {
            if cursor.node == node && cursor.next.is_none() {
                cursor.next = Some(n);
            }
        }
    } else {
        list.solid.push(n);
    }
    table.edicts[num].area = Some(AreaLink { node, trigger });
    false
}

/// What the movement's sound calls read, borrowed apart from the rest of the engine: the edicts and
/// models PM_SV_TraceTexture walks, the engine's generator behind `pmove->RandomLong`, and the
/// game's pm_shared statics.
pub struct PmParts<'a> {
    pub random: &'a mut EngineRandom,
    pub statics: &'a mut PmStatics,
}

/// One `pmove->PM_PlaySound` call, as the movement made it.
#[derive(Clone, Debug, PartialEq)]
pub struct PmSound {
    pub channel: i32,
    pub sample: &'static str,
    pub volume: f32,
    pub attenuation: f32,
    pub flags: i32,
    pub pitch: i32,
}

/// The client went past a limit on its commands, and is dropped for this reason.
#[derive(Clone, Debug, PartialEq)]
pub struct Dropped(pub String);

/// The parts of `TouchEngine::pm_env`.
pub type PmEnv<'a> = (
    &'a mut dyn PmEngine,
    Option<&'a gs_hooks::movement::Hooks<()>>,
);

/// SV_EstablishTimeBase's step: the msec of each command, the dropped count, the backup
/// count and the count of new commands.
pub type TimeBaseStep<'a> = dyn FnMut(&[u8], i32, i32, i32) + 'a;

/// What SV_LinkEdict reads of the server, and the Touch it runs.
pub trait LinkEngine {
    fn edicts(&mut self) -> &mut EdictTable;
    /// The edict table and the model table (see `ModelRef`), borrowed apart so
    /// the brush trigger test can read both.
    fn edicts_and_models(&mut self) -> (&mut EdictTable, &[ModelRef]);
    /// The edict table and the engine's cvars, borrowed apart so the unlag can write sv_maxunlag
    /// back (SV_GetUnlagTargetTime).
    fn edicts_and_cvars(&mut self) -> (&mut EdictTable, &mut Cvars);
    /// The globals and cvars the traces and the touch walk read.
    fn trace_vars(&self) -> TraceVars {
        TraceVars::default()
    }
    /// The game's Touch: the trigger `touched` touches `other`.
    fn touch(&mut self, touched: u16, other: u16);
}

/// The engine side of a link with touch: the edict table, the model table the
/// brush trigger test reads, the group cvars, and the game's touch call. The
/// game's Touch runs with the engine, so it can free or move edicts.
pub trait TouchEngine: LinkEngine {
    /// SV_EstablishTimeBase's chain around `original`, which takes the msec of each command
    /// of the packet and the three counts.
    fn establish_time_base(
        &mut self,
        player: u16,
        msecs: &[u8],
        dropped: i32,
        numbackup: i32,
        numcmds: i32,
        original: &mut TimeBaseStep<'_>,
    ) {
        let _ = player;
        original(msecs, dropped, numbackup, numcmds);
    }
    /// The edicts SV_AllowPhysent's chain keeps out of the movement of `player`.
    fn refused_physents(&mut self, player: u16, vars: TraceVars) -> Vec<u16> {
        let _ = (player, vars);
        Vec::new()
    }
    /// SV_Impact of edicts `e1` and `e2` along `trace`: the Touch of each side that is not
    /// SOLID_NOT. The movement's touch list runs it.
    fn impact(&mut self, e1: u16, e2: u16, trace: &WorldTrace);
    /// The game's PreThink for the player `num`.
    fn pre_think(&mut self, num: usize);
    /// The client of player `num` sent `count` more commands, the lost ones included.
    fn moves_issued(&mut self, num: usize, count: u32) -> Result<(), Dropped> {
        let _ = (num, count);
        Ok(())
    }
    /// Whether a command from the network runs, by its length and its lerp in milliseconds.
    fn check_cmd(&mut self, num: usize, msec: u8, lerp_msec: i16) -> Result<bool, Dropped> {
        let _ = (num, msec, lerp_msec);
        Ok(true)
    }
    /// The game's movement settings for the player `num`, read for each command.
    fn pmove_settings(&mut self, num: usize) -> PmoveSettings {
        let _ = num;
        PmoveSettings::default()
    }
    /// The player `num` has moved, and SV_FinishPMove has not run (SV_RunCmd).
    fn moved(&mut self, num: usize) {
        let _ = num;
    }
    /// The game's PostThink for the player `num` (SV_RunCmd).
    fn post_think(&mut self, num: usize);
    /// The game's CmdStart for the player `num`, with the command's random seed (SV_RunCmd).
    fn cmd_start(&mut self, num: usize, seed: u32, cmd: &mut gs_pm::UserCmd);
    /// The game's CmdEnd for the player `num` (SV_RunCmd).
    fn cmd_end(&mut self, num: usize);
    /// The game's Think for `num`, run by SV_PlayerRunThink with `gpGlobals->time` already set to
    /// the think time.
    fn think(&mut self, num: usize);
    /// `gpGlobals->time`, the value the game reads as its time (SV_RunCmd sets it to the client's
    /// svtimebase).
    fn set_time(&mut self, time: f32);
    /// `gpGlobals->frametime` (SV_RunCmd).
    fn set_frametime(&mut self, frametime: f32);
    /// ED_Free of edict `num` (SV_PlayerRunThink frees a player marked FL_KILLME).
    fn free_edict(&mut self, num: usize);
    /// The engine as the movement's host reads it, and the game's `Movement` chains.
    fn pm_env(&mut self) -> PmEnv<'_>;
    /// PM_SV_PlaySound: the sound `s` from player `num`, to every client but the player's own.
    fn pm_sound(&mut self, num: usize, s: &PmSound);
}

/// with the touch at its end. The edict is linked as `link_edict` does, then every trigger its box
/// overlaps is touched. An edict that did not enter an area list (SOLID_NOT, the world, a free
/// edict) does not touch, as the original returns before the walk. A link made while a walk runs
/// does not touch either.
pub fn link_with_touch<E: LinkEngine>(eng: &mut E, num: usize, bsp: &Bsp) {
    if link_edict(num, eng.edicts(), bsp) {
        let (table, cvars) = eng.edicts_and_cvars();
        cvars.no_model_notice(&table.edicts[num].v.classname);
    }
    let table = eng.edicts();
    if table.edicts[num].area.is_none() || table.tree.touch_cursor.is_some() {
        return;
    }
    touch_links(eng, bsp, num, 0);
    eng.edicts().tree.touch_cursor = None;
}

/// A node's trigger list is walked first,
/// then the child sides the edict's box crosses.
///
/// A Touch may free, move or add triggers. `AreaTree::touch_cursor` follows those changes,
/// so the walk skips a trigger that left the list and reaches one that was added at its end.
fn touch_links<E: LinkEngine>(eng: &mut E, bsp: &Bsp, ent: usize, node: usize) {
    let tree = &mut eng.edicts().tree;
    let mut next = tree.nodes[node].trigger.first().copied();
    while let Some(touched) = next {
        let tree = &mut eng.edicts().tree;
        let list = &tree.nodes[node].trigger;
        let at = list
            .iter()
            .position(|&n| n == touched)
            .expect("the walk stays on linked edicts");
        next = list.get(at + 1).copied();
        if usize::from(touched) == ent {
            continue;
        }
        tree.touch_cursor = Some(TouchCursor { node, next });
        if trigger_touches(eng, bsp, ent, usize::from(touched)) {
            eng.touch(touched, ent as u16);
            let cursor = eng.edicts().tree.touch_cursor;
            next = cursor.expect("the walk is running").next;
        }
    }

    let n = &eng.edicts().tree.nodes[node];
    if n.axis == -1 {
        return;
    }
    let (axis, dist, children) = (n.axis as usize, n.dist, n.children);
    if eng.edicts().edicts[ent].v.absmax[axis] > dist {
        touch_links(eng, bsp, ent, children[0]);
    }
    if eng.edicts().edicts[ent].v.absmin[axis] < dist {
        touch_links(eng, bsp, ent, children[1]);
    }
}

/// The tests SV_TouchLinks applies to a trigger the walk reached, in the original's order: the
/// group info, FL_KILLME on either side, SOLID_TRIGGER, the abs box, and for a brush trigger the
/// hull test.
fn trigger_touches<E: LinkEngine>(eng: &mut E, bsp: &Bsp, ent: usize, touched: usize) -> bool {
    let vars = eng.trace_vars();
    let (edicts, models) = eng.edicts_and_models();
    let (a, t) = (&edicts.edicts[ent].v, &edicts.edicts[touched].v);
    if group_excludes(vars, a.groupinfo, t.groupinfo)
        || edicts.passes_through(ent, touched)
        || (a.flags | t.flags) & FL_KILLME != 0
        || t.solid != SOLID_TRIGGER
    {
        return false;
    }
    if !bounds_intersect(a.absmin, a.absmax, t.absmin, t.absmax) {
        return false;
    }
    let brush = models
        .get(usize::from(t.modelindex))
        .is_some_and(ModelRef::is_brush);
    if !brush {
        return true;
    }
    let world = World {
        bsp,
        models,
        edicts: &*edicts,
        vars,
    };
    world.brush_trigger_hit(ent, touched)
}

// ---------------------------------------------------------------------------
// Traces: the box hull, hull selection, SV_Move and the contents tests.
// ---------------------------------------------------------------------------

pub const MOVE_NORMAL: i32 = 0;
pub const MOVE_NOMONSTERS: i32 = 1;
pub const MOVE_MISSILE: i32 = 2;

const FL_MONSTER: u32 = 1 << 5;
const FL_MONSTERCLIP: u32 = 1 << 23;
const FL_WORLDBRUSH: u32 = 1 << 25;
const RENDER_NORMAL: i32 = 0;
/// GROUP_OP_NAND; GROUP_OP_AND is 0, the default.
pub(crate) const GROUP_OP_NAND: i32 = 1;

/// clip_mins of hulls 0..=3: hull 0 is the render hull with no offset, hulls 1..=3 are the player
/// standing, large and crouch hulls.
const HULL_CLIP_MINS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [-16.0, -16.0, -36.0],
    [-32.0, -32.0, -32.0],
    [-16.0, -16.0, -18.0],
];

/// The clip nodes of the box hull. Node i tests plane i; the last node ends in SOLID.
/// Only the planes change per call.
static BOX_CLIPNODES: [Clipnode; 6] = [
    Clipnode {
        plane: 0,
        children: [-1, 1],
    },
    Clipnode {
        plane: 1,
        children: [2, -1],
    },
    Clipnode {
        plane: 2,
        children: [-1, 3],
    },
    Clipnode {
        plane: 3,
        children: [4, -1],
    },
    Clipnode {
        plane: 4,
        children: [-1, 5],
    },
    Clipnode {
        plane: 5,
        children: [-2, -1],
    },
];

/// The six planes of the box hull for the box `mins..maxs`. They live on the caller's
/// stack, so no call allocates.
fn box_planes(mins: [f32; 3], maxs: [f32; 3]) -> [Plane; 6] {
    let dists = [maxs[0], mins[0], maxs[1], mins[1], maxs[2], mins[2]];
    std::array::from_fn(|i| {
        let axis = i >> 1;
        let mut normal = [0.0; 3];
        normal[axis] = 1.0;
        Plane {
            normal,
            dist: dists[i],
            kind: axis as u8,
        }
    })
}

fn vsub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn is_zero(v: [f32; 3]) -> bool {
    v[0] == 0.0 && v[1] == 0.0 && v[2] == 0.0
}

fn move_bounds(
    start: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    end: [f32; 3],
) -> ([f32; 3], [f32; 3]) {
    // Each bound is rounded once, when it is stored.
    let bound = |at: f32, side: f32, by: f64| (f64::from(at) + f64::from(side) + by) as f32;
    let boxmins = std::array::from_fn(|i| {
        let from = if end[i] > start[i] { start[i] } else { end[i] };
        bound(from, mins[i], -1.0)
    });
    let boxmaxs = std::array::from_fn(|i| {
        let to = if end[i] > start[i] { end[i] } else { start[i] };
        bound(to, maxs[i], 1.0)
    });
    (boxmins, boxmaxs)
}

fn move_bounds_point(start: [f32; 3], end: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    move_bounds(start, [0.0; 3], [0.0; 3], end)
}

pub(crate) fn bounds_intersect(
    mins1: [f32; 3],
    maxs1: [f32; 3],
    mins2: [f32; 3],
    maxs2: [f32; 3],
) -> bool {
    for i in 0..3 {
        if mins1[i] > maxs2[i] || maxs1[i] < mins2[i] {
            return false;
        }
    }
    true
}

/// The globals and cvars the traces and the touch walk read. The default is the server's
/// start: GROUP_OP_AND with mask 0, and both cvars off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraceVars {
    /// g_groupop and g_groupmask.
    pub group_op: i32,
    pub group_mask: i32,
    /// sv_tinyhlds_hull_centering: a brush entity's hull is not shifted for a box that is
    /// centred on its origin.
    pub hull_centering: bool,
    /// sv_force_ent_intersection: the hitbox sphere test also covers players and monsters.
    pub force_ent_intersection: bool,
}

impl TraceVars {
    const HULL_CENTERING: CvarHandle = engine_cvar("sv_tinyhlds_hull_centering");
    const FORCE_ENT_INTERSECTION: CvarHandle = engine_cvar("sv_force_ent_intersection");

    /// The values at this moment, with the group globals `g_groupop` and `g_groupmask`.
    pub(crate) fn read(group_op: i32, group_mask: i32, cvars: &Cvars) -> TraceVars {
        let on = |handle| cvars.float(CvarRef::Handle(handle)) != 0.0;
        TraceVars {
            group_op,
            group_mask,
            hull_centering: on(Self::HULL_CENTERING),
            force_ent_intersection: on(Self::FORCE_ENT_INTERSECTION),
        }
    }
}

/// The group-info rule of SV_TouchLinks and SV_ClipToLinks: two nonzero groupinfos exclude each
/// other when the group op is GROUP_OP_AND (the default) and they share no bit, or when it is
/// GROUP_OP_NAND and they do share a bit.
pub(crate) fn group_excludes(vars: TraceVars, a: i32, b: i32) -> bool {
    if a == 0 || b == 0 {
        return false;
    }
    if vars.group_op != 0 {
        vars.group_op == GROUP_OP_NAND && (a & b) != 0
    } else {
        (a & b) == 0
    }
}

/// What `g_psv.models[modelindex]` is for the collision world: a brush model
/// (with its submodel index in the BSP), a studio model, or anything else.
#[derive(Clone, Debug)]
pub enum ModelRef {
    Brush(usize),
    /// A separately precached BSP. Its first submodel is the model's collision hull.
    ExternalBrush(Arc<Bsp>),
    Studio,
    Other,
}

impl PartialEq for ModelRef {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Brush(a), Self::Brush(b)) => a == b,
            (Self::ExternalBrush(a), Self::ExternalBrush(b)) => Arc::ptr_eq(a, b),
            (Self::Studio, Self::Studio) | (Self::Other, Self::Other) => true,
            _ => false,
        }
    }
}

impl Eq for ModelRef {}

impl ModelRef {
    /// Whether this slot has brush hulls.
    pub fn is_brush(&self) -> bool {
        matches!(self, Self::Brush(_) | Self::ExternalBrush(_))
    }

    /// What the model in precache slot `index`, named `name`, is for the collision
    /// world. Slot 1 is the map's world model, `*N` is brush submodel N, a `.mdl`
    /// name is a studio model, and any other name is `Other`. The loader replaces this
    /// preliminary answer with `ExternalBrush` when a separate model's bytes are a BSP.
    ///
    /// The answer before the file is read. The loader takes the type from the contents of the file,
    /// as the original does. A sprite in a file named `.mdl` stays a studio slot without a model,
    /// which a trace meets as its box, as it does a sprite.
    pub fn for_slot(index: usize, name: &str) -> ModelRef {
        if index == 1 {
            ModelRef::Brush(0)
        } else if let Some(submodel) = name.strip_prefix('*') {
            submodel.parse().map_or(ModelRef::Other, ModelRef::Brush)
        } else if name.ends_with(".mdl") {
            ModelRef::Studio
        } else {
            ModelRef::Other
        }
    }
}

/// The `trace_t` of the collision world: the hull trace plus the entity hit
/// and the studio hitgroup (`trace_t.ent`, `trace_t.hitgroup`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldTrace {
    pub all_solid: bool,
    pub start_solid: bool,
    pub in_open: bool,
    pub in_water: bool,
    pub fraction: f32,
    pub end_pos: [f32; 3],
    pub plane_normal: [f32; 3],
    pub plane_dist: f32,
    pub ent: Option<u16>,
    pub hitgroup: i32,
}

impl From<gs_bsp::Trace> for WorldTrace {
    fn from(t: gs_bsp::Trace) -> WorldTrace {
        WorldTrace {
            all_solid: t.all_solid,
            start_solid: t.start_solid,
            in_open: t.in_open,
            in_water: t.in_water,
            fraction: t.fraction,
            end_pos: t.end_pos,
            plane_normal: t.plane_normal,
            plane_dist: t.plane_dist,
            ent: None,
            hitgroup: 0,
        }
    }
}

/// The moveclip_t of SV_Move: one trace of the move through the area tree.
struct MoveClip {
    start: [f32; 3],
    end: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    mins2: [f32; 3],
    maxs2: [f32; 3],
    boxmins: [f32; 3],
    boxmaxs: [f32; 3],
    typ: i32,
    ignoretrans: bool,
    passedict: Option<usize>,
    monster_clip_brush: bool,
    trace: WorldTrace,
}

/// The read-only server state the collision world needs: the BSP, the model
/// table indexed by modelindex, and the edicts with their area tree.
pub struct World<'a> {
    pub bsp: &'a Bsp,
    pub models: &'a [ModelRef],
    pub edicts: &'a EdictTable,
    pub vars: TraceVars,
}

impl World<'_> {
    fn edict(&self, num: usize) -> &Edict {
        &self.edicts.edicts[num]
    }

    /// The original stops the server for an index past the last slot. Here such an entity, which
    /// only the key of a bad map makes, has no model, which is a difference on purpose.
    /// `hull_for_bsp` instead lets its caller take the documented box fallback for a solid brush
    /// entity with no usable model.
    fn model_ref(&self, modelindex: u16) -> &ModelRef {
        self.models
            .get(usize::from(modelindex))
            .unwrap_or(&ModelRef::Other)
    }

    /// The collision BSP and submodel of a brush slot. A separate BSP always clips against
    /// its own model 0; `*N` and the world still use the map's corresponding submodel.
    fn brush_model(&self, modelindex: u16) -> Option<(&Bsp, usize)> {
        match self.model_ref(modelindex) {
            ModelRef::Brush(submodel) => Some((self.bsp, *submodel)),
            ModelRef::ExternalBrush(bsp) => Some((bsp, 0)),
            ModelRef::Studio | ModelRef::Other => None,
        }
    }

    /// The original engine ends the server for this corrupt entity state. Keep tinyhlds running and
    /// emit its diagnostic once, rather than panicking in every trace that reaches the entity.
    fn missing_brush_notice(&self, num: usize, ent: &Edict) {
        if usize::from(ent.v.modelindex) >= self.models.len() {
            self.edicts
                .note_world_notice(WorldNotice::BadModelIndex(ent.v.modelindex));
        } else {
            self.edicts.note_world_notice(WorldNotice::MissingBrush {
                modelindex: ent.v.modelindex,
                ent: num as u16,
            });
        }
    }

    /// A malformed entity can name a slot that has no brush model. The original engine stops there;
    /// this port lets the caller use its bounding box instead, so one bad map key cannot stop the
    /// running server.
    pub(crate) fn hull_for_bsp(
        &self,
        ent: &Edict,
        mins: [f32; 3],
        maxs: [f32; 3],
    ) -> Option<(Hull<'_>, [f32; 3])> {
        let (bsp, submodel) = self.brush_model(ent.v.modelindex)?;
        // The sizes and the offset stay unrounded until the offset is stored.
        let size = |i: usize| f64::from(maxs[i]) - f64::from(mins[i]);
        // The crouched player's height, player_maxs[1][2] - player_mins[1][2].
        let h = if size(0) <= 8.0 {
            0
        } else if size(0) <= 36.0 {
            if size(2) <= 50.0 {
                3
            } else {
                1
            }
        } else {
            2
        };
        let centred = |i: usize| {
            self.vars.hull_centering && i < 2 && f64::from(mins[i]) + f64::from(maxs[i]) == 0.0
        };
        let offset = std::array::from_fn(|i| {
            let clip_min = f64::from(HULL_CLIP_MINS[h][i]);
            // Hull 0 is used as it is; the others are moved to the box's centre.
            let shift = match h {
                0 => clip_min,
                _ if centred(i) => 0.0,
                _ => clip_min - f64::from(mins[i]),
            };
            (shift + f64::from(ent.v.origin[i])) as f32
        });
        let hull = bsp.hull(submodel, h)?;
        Some((hull, offset))
    }

    /// The brush trigger test of SV_TouchLinks: the toucher's origin, offset into the trigger's
    /// hull for the toucher's own box, must be CONTENTS_SOLID. The trigger is a brush model,
    /// checked by the caller.
    fn brush_trigger_hit(&self, ent: usize, touched: usize) -> bool {
        let toucher = &self.edict(ent).v;
        let Some((hull, offset)) =
            self.hull_for_bsp(self.edict(touched), toucher.mins, toucher.maxs)
        else {
            return false;
        };
        hull.point_contents(vsub(toucher.origin, offset)) == gs_bsp::CONTENTS_SOLID
    }

    /// Brush, box and studio entities. A studio entity whose model is not loaded,
    /// or whose hull choice is the box, traces as its box (`studio_trace`).
    pub fn single_clip_move_to_entity(
        &self,
        num: usize,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
    ) -> WorldTrace {
        let v = &self.edict(num).v;
        let bsp = v.solid == SOLID_BSP;
        self.clip_move(num, bsp, bsp, start, mins, maxs, end)
    }

    /// The clip of SV_SingleClipMoveToEntity. `force_bsp` makes the entity a solid brush, as
    /// TraceModel does temporarily; only its real SOLID_BSP state selects the non-pusher notice.
    #[inline]
    #[allow(clippy::too_many_arguments)] // The original clip arguments stay explicit at this boundary.
    fn clip_move(
        &self,
        num: usize,
        force_bsp: bool,
        note_nonpusher: bool,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
    ) -> WorldTrace {
        let ent = self.edict(num);
        let v = &ent.v;
        let studio = matches!(self.model_ref(v.modelindex), ModelRef::Studio);
        // SV_SingleClipMoveToEntity rotates every SOLID_BSP move before tracing it, including the
        // studio hitbox hulls selected above.
        let studio_rotated = force_bsp && studio && !is_zero(v.angles);
        if studio {
            let (studio_start, studio_end) = if studio_rotated {
                let [f, r, u] = angle_vectors(v.angles);
                let rot = |t: [f32; 3]| [dot(t, f), -dot(t, r), dot(t, u)];
                (rot(start), rot(end))
            } else {
                (start, end)
            };
            if let Some(trace) =
                studio_trace::trace_studio(self.edicts, num, studio_start, studio_end, mins, maxs)
            {
                let mut trace = trace;
                if trace.fraction != 1.0 {
                    if studio_rotated {
                        let [f, r, u] = angle_vectors_transpose(v.angles);
                        let t = trace.plane_normal;
                        trace.plane_normal = [dot(t, f), dot(t, r), dot(t, u)];
                    }
                    trace.end_pos = fraction_point(start, end, trace.fraction);
                } else {
                    // SV_SingleClipMoveToEntity initializes endpos to the world-space end
                    // before rotating a studio SOLID_BSP line, and only overwrites it on a hit.
                    trace.end_pos = end;
                }
                return trace;
            }
        }
        if note_nonpusher && v.movetype != MOVETYPE_PUSH && v.movetype != MOVETYPE_PUSHSTEP {
            // Only the SV_HullForEntity path reaches this diagnostic. Studio hitboxes are selected
            // above by SV_HullForStudioModel and do not call SV_HullForBsp. The original engine
            // then ends the server; keep tracing this as a pusher after one notice.
            self.edicts
                .note_world_notice(WorldNotice::NonPusher(num as u16));
        }
        let box_hull = box_planes(vsub(v.mins, maxs), vsub(v.maxs, mins));

        let (hull, offset) = if force_bsp {
            match self.hull_for_bsp(ent, mins, maxs) {
                Some(hull) => hull,
                None => {
                    self.missing_brush_notice(num, ent);
                    (Hull::new(&box_hull, &BOX_CLIPNODES, 0), v.origin)
                }
            }
        } else {
            (Hull::new(&box_hull, &BOX_CLIPNODES, 0), v.origin)
        };

        let start_l0 = vsub(start, offset);
        let end_l0 = vsub(end, offset);
        // Rotate into the model's frame for a rotated brush entity.
        let rotated = force_bsp && !is_zero(v.angles);
        let (start_l, end_l) = if rotated {
            let [f, r, u] = angle_vectors(v.angles);
            let rot = |t: [f32; 3]| [dot(t, f), -dot(t, r), dot(t, u)];
            (rot(start_l0), rot(end_l0))
        } else {
            (start_l0, end_l0)
        };

        let mut trace = WorldTrace::from(hull.trace(start_l, end_l));
        if trace.fraction != 1.0 {
            if rotated {
                let [f, r, u] = angle_vectors_transpose(v.angles);
                let t = trace.plane_normal;
                trace.plane_normal = [dot(t, f), dot(t, r), dot(t, u)];
            }
            trace.end_pos = fraction_point(start, end, trace.fraction);
        } else {
            trace.end_pos = end;
        }

        if trace.fraction < 1.0 || trace.start_solid {
            trace.ent = Some(num as u16);
        }
        trace
    }

    pub fn clip_move_to_entity(
        &self,
        num: usize,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
    ) -> WorldTrace {
        self.single_clip_move_to_entity(num, start, mins, maxs, end)
    }

    /// There is no pfnShouldCollide call: the original game leaves it null. The pairs of
    /// `EngineApi::set_collide` stand in for it.
    fn clip_to_links(&self, node_idx: usize, clip: &mut MoveClip) {
        let node = &self.edicts.tree.nodes[node_idx];
        for &num in &node.solid {
            let touch_num = usize::from(num);
            let touch = &self.edict(touch_num).v;

            if let Some(p) = clip.passedict {
                if group_excludes(self.vars, self.edict(p).v.groupinfo, touch.groupinfo) {
                    continue;
                }
            }

            if touch.solid == SOLID_NOT || Some(touch_num) == clip.passedict {
                continue;
            }
            // A script's pairs, in place of the pfnShouldCollide the game leaves null.
            if clip
                .passedict
                .is_some_and(|p| self.edicts.passes_through(p, touch_num))
            {
                continue;
            }
            if touch.solid == SOLID_TRIGGER {
                panic!("SV_ClipToLinks: trigger in clipping list");
            }

            if touch.solid == SOLID_BSP {
                if touch.flags & FL_MONSTERCLIP != 0 && !clip.monster_clip_brush {
                    continue;
                }
            } else if clip.typ == MOVE_NOMONSTERS && touch.movetype != MOVETYPE_PUSHSTEP {
                continue;
            }

            if clip.ignoretrans
                && touch.rendermode != RENDER_NORMAL
                && touch.flags & FL_WORLDBRUSH == 0
            {
                continue;
            }

            if !bounds_intersect(clip.boxmins, clip.boxmaxs, touch.absmin, touch.absmax) {
                continue;
            }

            if (touch.solid != SOLID_SLIDEBOX || self.vars.force_ent_intersection)
                && !studio_trace::sphere_hit(self.edicts, touch_num, clip.start, clip.end)
            {
                continue;
            }

            if let Some(p) = clip.passedict {
                if self.edict(p).v.size[0] != 0.0 && touch.size[0] == 0.0 {
                    continue; // points never interact
                }
            }

            // might intersect, so do an exact clip
            if clip.trace.all_solid {
                return;
            }

            if let Some(p) = clip.passedict {
                if touch.owner == Some(p as u16) {
                    continue; // don't clip against own missiles
                }
                if self.edict(p).v.owner == Some(touch_num as u16) {
                    continue; // don't clip against owner
                }
            }

            let mut trace = if touch.flags & FL_MONSTER != 0 {
                self.clip_move_to_entity(touch_num, clip.start, clip.mins2, clip.maxs2, clip.end)
            } else {
                self.clip_move_to_entity(touch_num, clip.start, clip.mins, clip.maxs, clip.end)
            };

            if trace.all_solid || trace.start_solid || trace.fraction < clip.trace.fraction {
                trace.ent = Some(num);
                if clip.trace.start_solid {
                    clip.trace = trace;
                    clip.trace.start_solid = true;
                } else {
                    clip.trace = trace;
                }
            }
        }

        // recurse down both sides
        if node.axis == -1 {
            return;
        }
        let axis = node.axis as usize;
        if clip.boxmaxs[axis] > node.dist {
            self.clip_to_links(node.children[0], clip);
        }
        if node.dist > clip.boxmins[axis] {
            self.clip_to_links(node.children[1], clip);
        }
    }

    /// Traces `start..end` for a box of `mins..maxs` against the world and every
    /// linked entity. `typ` is MOVE_NORMAL, MOVE_NOMONSTERS or MOVE_MISSILE, plus
    /// `ignoretrans` in the bits above 8 (type >> 8).
    // The arguments mirror SV_Move's signature.
    #[allow(clippy::too_many_arguments)]
    pub fn sv_move(
        &self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        typ: i32,
        passedict: Option<usize>,
        monster_clip_brush: bool,
    ) -> WorldTrace {
        let first = self.clip_move_to_entity(0, start, mins, maxs, end);
        let (mins2, maxs2) = if typ == MOVE_MISSILE {
            ([-15.0; 3], [15.0; 3])
        } else {
            (mins, maxs)
        };
        let (boxmins, boxmaxs) = move_bounds(start, mins2, maxs2, first.end_pos);
        self.clip_to_entities(MoveClip {
            start,
            end: first.end_pos,
            mins,
            maxs,
            mins2,
            maxs2,
            boxmins,
            boxmaxs,
            typ: typ & 0xff,
            ignoretrans: (typ >> 8) != 0,
            passedict,
            monster_clip_brush,
            trace: first,
        })
    }

    /// SV_Move against the world and the brush entities with `FL_WORLDBRUSH` only. The second
    /// result is `gGlobalVariables.trace_ent` when the call sets it: the world let the move
    /// leave its start.
    pub fn sv_move_no_ents(
        &self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
    ) -> (WorldTrace, Option<u16>) {
        let first = self.clip_move_to_entity(0, start, mins, maxs, end);
        let world_fraction = first.fraction;
        if world_fraction == 0.0 {
            return (first, None);
        }
        let (boxmins, boxmaxs) = move_bounds(start, mins, maxs, first.end_pos);
        let mut clip = MoveClip {
            start,
            end: first.end_pos,
            mins,
            maxs,
            mins2: mins,
            maxs2: maxs,
            boxmins,
            boxmaxs,
            typ: MOVE_NORMAL,
            ignoretrans: false,
            passedict: None,
            monster_clip_brush: false,
            trace: first,
        };
        clip.trace.fraction = 1.0;
        self.clip_to_worldbrush(0, &mut clip);
        clip.trace.fraction *= world_fraction;
        let hit = clip.trace.ent.unwrap_or(0);
        (clip.trace, Some(hit))
    }

    fn clip_to_worldbrush(&self, node_idx: usize, clip: &mut MoveClip) {
        let node = &self.edicts.tree.nodes[node_idx];
        for &num in &node.solid {
            let touch = &self.edict(usize::from(num)).v;
            if touch.solid != SOLID_BSP
                || touch.flags & FL_WORLDBRUSH == 0
                || !bounds_intersect(clip.boxmins, clip.boxmaxs, touch.absmin, touch.absmax)
            {
                continue;
            }
            if clip.trace.all_solid {
                return;
            }
            let mut trace = self.clip_move_to_entity(
                usize::from(num),
                clip.start,
                clip.mins,
                clip.maxs,
                clip.end,
            );
            if trace.all_solid || trace.start_solid || trace.fraction < clip.trace.fraction {
                trace.ent = Some(num);
                trace.start_solid |= clip.trace.start_solid;
                clip.trace = trace;
            }
        }
        if node.axis == -1 {
            return;
        }
        let axis = node.axis as usize;
        if clip.boxmaxs[axis] > node.dist {
            self.clip_to_worldbrush(node.children[0], clip);
        }
        if node.dist > clip.boxmins[axis] {
            self.clip_to_worldbrush(node.children[1], clip);
        }
    }

    /// The second half of SV_Move and SV_Move_Point: clips a move that the world let
    /// through against the linked entities, and scales the fraction back to the whole
    /// move.
    fn clip_to_entities(&self, mut clip: MoveClip) -> WorldTrace {
        let world_fraction = clip.trace.fraction;
        if world_fraction != 0.0 {
            clip.trace.fraction = 1.0;
            self.clip_to_links(0, &mut clip);
            clip.trace.fraction *= world_fraction;
        }
        clip.trace
    }

    /// The line `start..end` against the world's point hull.
    fn single_clip_move_to_point(&self, start: [f32; 3], end: [f32; 3]) -> WorldTrace {
        let hull = self.bsp.hull(0, 0).expect("the world has a point hull");
        let mut trace = WorldTrace::from(hull.trace(start, end));
        if trace.fraction != 1.0 {
            trace.end_pos = std::array::from_fn(|i| {
                let (s, e) = (f64::from(start[i]), f64::from(end[i]));
                ((e - s) * f64::from(trace.fraction) + s) as f32
            });
        }
        if trace.fraction < 1.0 || trace.start_solid {
            trace.ent = Some(0);
        }
        trace
    }

    /// SV_Move for a line. A missile line still meets monsters with the wider box, but
    /// the search box is not widened for it.
    pub fn sv_move_point(
        &self,
        start: [f32; 3],
        end: [f32; 3],
        typ: i32,
        passedict: Option<usize>,
    ) -> WorldTrace {
        let first = self.single_clip_move_to_point(start, end);
        let (mins2, maxs2) = if typ == MOVE_MISSILE {
            ([-15.0; 3], [15.0; 3])
        } else {
            ([0.0; 3], [0.0; 3])
        };
        let (boxmins, boxmaxs) = move_bounds_point(start, first.end_pos);
        self.clip_to_entities(MoveClip {
            start,
            end: first.end_pos,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            mins2,
            maxs2,
            boxmins,
            boxmaxs,
            typ: typ & 0xff,
            ignoretrans: (typ >> 8) != 0,
            passedict,
            monster_clip_brush: false,
            trace: first,
        })
    }

    /// Returns the contents of the first SOLID_NOT brush entity in the area tree
    /// that contains `pos`.
    fn link_contents(&self, node_idx: usize, pos: [f32; 3]) -> i32 {
        let node = &self.edicts.tree.nodes[node_idx];
        for &num in &node.solid {
            let touch = &self.edict(usize::from(num)).v;
            if touch.solid != SOLID_NOT {
                continue;
            }
            if touch.groupinfo != 0 {
                if self.vars.group_op != 0 {
                    if self.vars.group_op == GROUP_OP_NAND
                        && (touch.groupinfo & self.vars.group_mask) != 0
                    {
                        continue;
                    }
                } else if (touch.groupinfo & self.vars.group_mask) == 0 {
                    continue;
                }
            }
            if !self.model_ref(touch.modelindex).is_brush() {
                continue;
            }
            if !bounds_intersect(pos, pos, touch.absmin, touch.absmax) {
                continue;
            }
            let contents = touch.skin;
            // force to select bsp-hull
            let Some((hull, offset)) =
                self.hull_for_bsp(self.edict(usize::from(num)), [0.0; 3], [0.0; 3])
            else {
                continue;
            };
            let local = vsub(pos, offset);
            if hull.point_contents(local) != gs_bsp::CONTENTS_EMPTY {
                return contents;
            }
        }
        if node.axis == -1 {
            return gs_bsp::CONTENTS_EMPTY;
        }
        let axis = node.axis as usize;
        if pos[axis] > node.dist {
            self.link_contents(node.children[0], pos)
        } else if pos[axis] < node.dist {
            self.link_contents(node.children[1], pos)
        } else {
            gs_bsp::CONTENTS_EMPTY
        }
    }

    /// Returns the CONTENTS_* value at `p`, from the world hull and then the
    /// SOLID_NOT brushes.
    pub fn point_contents(&self, p: [f32; 3]) -> i32 {
        let hull = self.bsp.hull(0, 0).expect("world model has hull 0");
        let mut cont = hull.point_contents(p);
        if (gs_bsp::CONTENTS_CURRENT_DOWN..=gs_bsp::CONTENTS_CURRENT_0).contains(&cont) {
            cont = gs_bsp::CONTENTS_WATER;
        } else if cont == gs_bsp::CONTENTS_SOLID {
            return gs_bsp::CONTENTS_SOLID;
        }
        let entity_contents = self.link_contents(0, p);
        if entity_contents != gs_bsp::CONTENTS_EMPTY {
            entity_contents
        } else {
            cont
        }
    }
}

/// `gHullMins` and `gHullMaxs`: the boxes of hulls 0 to 3.
pub const HULL_MINS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [-16.0, -16.0, -36.0],
    [-32.0, -32.0, -32.0],
    [-16.0, -16.0, -18.0],
];
pub const HULL_MAXS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [16.0, 16.0, 36.0],
    [32.0, 32.0, 32.0],
    [16.0, 16.0, 18.0],
];

impl From<WorldTrace> for TraceResult {
    fn from(t: WorldTrace) -> TraceResult {
        TraceResult {
            all_solid: t.all_solid,
            start_solid: t.start_solid,
            in_open: t.in_open,
            in_water: t.in_water,
            fraction: t.fraction,
            end_pos: t.end_pos,
            plane_normal: t.plane_normal,
            plane_dist: t.plane_dist,
            hit: t.ent.unwrap_or(0),
            hitgroup: t.hitgroup,
        }
    }
}

/// A trace with no world to trace against: it reports no hit.
fn no_world_trace(end: [f32; 3]) -> TraceResult {
    TraceResult {
        fraction: 1.0,
        end_pos: end,
        ..TraceResult::default()
    }
}

/// SV_Move over the collision world. This is what the trace calls of EngineApi run.
#[allow(clippy::too_many_arguments)]
fn sv_trace_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    start: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    end: [f32; 3],
    flags: i32,
    ignore: Option<u16>,
    monster_clip: bool,
    vars: TraceVars,
) -> TraceResult {
    // TraceHull and TraceMonsterHull both enter here after choosing their bounds.
    let Some(bsp) = bsp else {
        return no_world_trace(end);
    };
    let w = World {
        bsp,
        models,
        edicts,
        vars,
    };
    w.sv_move(
        start,
        mins,
        maxs,
        end,
        flags,
        ignore.map(usize::from),
        monster_clip,
    )
    .into()
}

/// The line trace of EngineApi, with the engine's current group globals. With no world
/// the trace reports no hit.
#[allow(clippy::too_many_arguments)]
pub fn trace_line_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    ignore: Option<u16>,
) -> TraceResult {
    let Some(bsp) = bsp else {
        return no_world_trace(end);
    };
    let w = World {
        bsp,
        models,
        edicts,
        vars,
    };
    w.sv_move_point(start, end, flags, ignore.map(usize::from))
        .into()
}

/// `skip` is pentToSkip; `None` skips nothing, as the original's edict 0 does.
pub fn trace_line(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    ignore: Option<u16>,
) -> TraceResult {
    trace_line_with_vars(
        bsp,
        models,
        edicts,
        TraceVars::default(),
        start,
        end,
        flags,
        ignore,
    )
}

/// SV_Move with hull `hull`'s box. A hull outside 0..=3 is hull 0, as the original clamps it.
#[allow(clippy::too_many_arguments)]
pub fn trace_hull(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    hull: i32,
    ignore: Option<u16>,
) -> TraceResult {
    trace_hull_with_vars(
        bsp,
        models,
        edicts,
        TraceVars::default(),
        start,
        end,
        flags,
        hull,
        ignore,
    )
}

/// `TraceHull` with the engine's current group globals.
#[allow(clippy::too_many_arguments)]
pub fn trace_hull_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    hull: i32,
    ignore: Option<u16>,
) -> TraceResult {
    let h = usize::try_from(hull).ok().filter(|&h| h <= 3).unwrap_or(0);
    sv_trace_with_vars(
        bsp,
        models,
        edicts,
        start,
        HULL_MINS[h],
        HULL_MAXS[h],
        end,
        flags,
        ignore,
        false,
        vars,
    )
}

/// The clip against edict `ent` alone. A brush model is solid here, whatever its solid is. With
/// no world, or an edict out of the table, the trace reports no hit.
#[allow(clippy::too_many_arguments)]
pub fn trace_model_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    start: [f32; 3],
    end: [f32; 3],
    hull: i32,
    ent: u16,
) -> TraceResult {
    // TraceModel clips one hull against one entity, without going through SV_Move.
    let num = usize::from(ent);
    let (Some(bsp), Some(e)) = (bsp, edicts.edicts.get(num)) else {
        return no_world_trace(end);
    };
    let w = World {
        bsp,
        models,
        edicts,
        vars,
    };
    let h = usize::try_from(hull).ok().filter(|&h| h <= 3).unwrap_or(0);
    let (mins, maxs) = (HULL_MINS[h], HULL_MAXS[h]);
    if w.model_ref(e.v.modelindex).is_brush() {
        w.clip_move(num, true, false, start, mins, maxs, end).into()
    } else {
        w.clip_move_to_entity(num, start, mins, maxs, end).into()
    }
}

/// SV_Move with edict `ent`'s own box, and the monster clip brushes when it has
/// FL_MONSTERCLIP. An edict out of the table traces as a point.
#[allow(clippy::too_many_arguments)]
pub fn trace_monster_hull(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    ent: u16,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    ignore: Option<u16>,
) -> TraceResult {
    trace_monster_hull_with_vars(
        bsp,
        models,
        edicts,
        TraceVars::default(),
        ent,
        start,
        end,
        flags,
        ignore,
    )
}

/// `TraceMonsterHull` with the engine's current group globals.
#[allow(clippy::too_many_arguments)]
pub fn trace_monster_hull_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    ent: u16,
    start: [f32; 3],
    end: [f32; 3],
    flags: i32,
    ignore: Option<u16>,
) -> TraceResult {
    let (mins, maxs, clip) = edicts
        .edicts
        .get(usize::from(ent))
        .map_or((HULL_MINS[0], HULL_MAXS[0], false), |e| {
            (e.v.mins, e.v.maxs, e.v.flags & FL_MONSTERCLIP != 0)
        });
    sv_trace_with_vars(
        bsp, models, edicts, start, mins, maxs, end, flags, ignore, clip, vars,
    )
}

/// as SV_PushEntity calls it: the box `mins..maxs`
/// from `start` to `end`, skipping `passedict`, with the full trace result for the
/// impact. The world is `bsp`, the entities are `edicts`.
#[allow(clippy::too_many_arguments)]
pub fn sv_move_box(
    bsp: &Bsp,
    models: &[ModelRef],
    edicts: &EdictTable,
    start: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    end: [f32; 3],
    typ: i32,
    passedict: usize,
    monster_clip: bool,
) -> WorldTrace {
    sv_move_box_with_vars(
        bsp,
        models,
        edicts,
        TraceVars::default(),
        start,
        mins,
        maxs,
        end,
        typ,
        passedict,
        monster_clip,
    )
}

/// `SV_Move` with the engine's current group globals.
#[allow(clippy::too_many_arguments)]
pub fn sv_move_box_with_vars(
    bsp: &Bsp,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    start: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    end: [f32; 3],
    typ: i32,
    passedict: usize,
    monster_clip: bool,
) -> WorldTrace {
    // Physics and signon moves use SV_Move directly instead of an EngineApi trace call.
    World {
        bsp,
        models,
        edicts,
        vars,
    }
    .sv_move(start, mins, maxs, end, typ, Some(passedict), monster_clip)
}

/// the contents at `p`, with no
/// world it is CONTENTS_EMPTY.
pub fn point_contents(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    p: [f32; 3],
) -> i32 {
    point_contents_with_vars(bsp, models, edicts, TraceVars::default(), p)
}

/// `SV_PointContents` with the engine's current group globals.
pub fn point_contents_with_vars(
    bsp: Option<&Bsp>,
    models: &[ModelRef],
    edicts: &EdictTable,
    vars: TraceVars,
    p: [f32; 3],
) -> i32 {
    let Some(bsp) = bsp else {
        return gs_bsp::CONTENTS_EMPTY;
    };
    World {
        bsp,
        models,
        edicts,
        vars,
    }
    .point_contents(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edict::set_min_max_size;
    use crate::edict::{MOVETYPE_NONE, SOLID_BBOX};
    use gs_hooks::surface::EntVars;
    use std::sync::Arc;

    fn box_tree() -> AreaTree {
        AreaTree::new([-1024.0, -1024.0, -1024.0], [1024.0, 512.0, 1024.0])
    }

    /// The tree has 31 nodes (1 + 2 + 4 + 8 + 16), and every leaf is at depth 4.
    #[test]
    fn the_tree_has_the_original_node_count_and_leaves() {
        let t = box_tree();
        assert_eq!(t.nodes.len(), 31);
        let leaves = t.nodes.iter().filter(|n| n.axis == -1).count();
        assert_eq!(leaves, 16);
        assert!(t.nodes.iter().all(|n| n.axis == -1 || n.axis <= 1));
    }

    /// The root splits the longer horizontal side (x here, 2048 > 1536) at its
    /// middle; a tie picks axis 1, as `size[0] > size[1]` does.
    #[test]
    fn the_root_splits_the_longer_side_at_its_middle() {
        let t = box_tree();
        assert_eq!((t.nodes[0].axis, t.nodes[0].dist), (0, 0.0));
        let square = AreaTree::new([-64.0, -64.0, -64.0], [64.0, 64.0, 64.0]);
        assert_eq!((square.nodes[0].axis, square.nodes[0].dist), (1, 0.0));
    }

    /// A class with its own SetObjectCollisionBox, such as CArmoury, gives its box to the
    /// edict: the link uses the origin plus that box and adds no unit on each side.
    #[test]
    fn an_object_box_replaces_the_size_in_the_absolute_box() {
        let mut v = EntVars {
            origin: [100.0, 200.0, 300.0],
            mins: [-1.0; 3],
            maxs: [1.0; 3],
            ..EntVars::default()
        };
        set_object_collision_box(&mut v, None);
        assert_eq!(v.absmin, [98.0, 198.0, 298.0]);
        assert_eq!(v.absmax, [102.0, 202.0, 302.0]);
        set_object_collision_box(&mut v, Some([[-16.0, -16.0, 0.0], [16.0; 3]]));
        assert_eq!(v.absmin, [84.0, 184.0, 300.0]);
        assert_eq!(v.absmax, [116.0, 216.0, 316.0]);
    }

    fn edict_at(origin: [f32; 3], solid: u8) -> Edict {
        Edict {
            v: EntVars {
                solid,
                origin,
                mins: [-16.0, -16.0, -36.0],
                maxs: [16.0, 16.0, 36.0],
                modelindex: 1,
                model: "maps/unit.bsp".to_string(),
                ..EntVars::default()
            },
            ..Default::default()
        }
    }

    fn table(n: usize) -> EdictTable {
        EdictTable::new(2, n)
    }

    /// The bsp for the linking tests: testroom is the committed map every
    /// gs-engine test already reads.
    fn testroom() -> Bsp {
        map("testroom")
    }

    fn map(name: &str) -> Bsp {
        let path = format!(
            "{}/../../testdata/maps/{name}.bsp",
            env!("CARGO_MANIFEST_DIR")
        );
        Bsp::parse(&std::fs::read(path).expect("test map")).expect("test map parses")
    }

    /// A separately loaded BSP has its own hull table. A server trace must hit it rather than
    /// trying to index the world BSP with its model slot.
    #[test]
    fn a_solid_entity_with_a_separate_bsp_uses_that_bsp_hull() {
        let bsp = testroom();
        let external = Arc::new(map("laddertest"));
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
                external
                    .hull(0, 1)
                    .expect("external standing hull")
                    .point_contents(point)
                    != gs_bsp::CONTENTS_EMPTY
                    && bsp
                        .hull(0, 1)
                        .expect("world standing hull")
                        .point_contents(point)
                        == gs_bsp::CONTENTS_EMPTY
            })
            .expect("a separate map has solid outside the world map");
        let models = [
            ModelRef::Other,
            ModelRef::Brush(0),
            ModelRef::ExternalBrush(Arc::clone(&external)),
        ];
        let mut t = EdictTable::new(0, 2);
        t.num_edicts = 2;
        t.edicts[1].free = false;
        let v = &mut t.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.modelindex = 2;
        v.model = "models/box.bsp".to_string();
        set_min_max_size(v, external.models[0].mins, external.models[0].maxs)
            .expect("model bounds");
        t.clear_world(bsp.models[0].mins, bsp.models[0].maxs);
        link_edict(1, &mut t, &bsp);

        let hit = World {
            bsp: &bsp,
            models: &models,
            edicts: &t,
            vars: TraceVars::default(),
        }
        .clip_move_to_entity(1, point, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0], point);
        assert_eq!(hit.ent, Some(1));
        assert!(hit.start_solid, "{hit:?}");
    }

    /// A malformed `modelindex` on a SOLID_BSP entity used to reach `hull_for_bsp` and panic. The
    /// original engine prints then exits; tinyhlds keeps the server alive and uses the entity's
    /// box.
    #[test]
    fn a_solid_bsp_without_a_brush_slot_traces_as_its_box() {
        let bsp = testroom();
        let models = [ModelRef::Other, ModelRef::Brush(0)];
        let mut t = EdictTable::new(0, 2);
        t.num_edicts = 2;
        t.edicts[1].free = false;
        let v = &mut t.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.modelindex = 99;
        v.model = "models/missing.bsp".to_string();
        set_min_max_size(v, [-16.0; 3], [16.0; 3]).expect("box bounds");
        let hit = World {
            bsp: &bsp,
            models: &models,
            edicts: &t,
            vars: TraceVars::default(),
        }
        .clip_move_to_entity(1, [-100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [100.0, 0.0, 0.0]);
        assert_eq!(hit.ent, Some(1));
        assert!(hit.fraction < 1.0, "{hit:?}");
    }

    /// Each bad index and each non-pusher is reported once for this map, even after the server
    /// drains the pending diagnostics. A map change starts both the pending and remembered lists
    /// again; normal traces never enter either list.
    #[test]
    fn recoverable_brush_errors_are_notices_per_model_or_entity() {
        let bsp = testroom();
        let models = [ModelRef::Other, ModelRef::Brush(0)];
        let mut t = EdictTable::new(0, 3);
        t.num_edicts = 3;
        for (num, index, movetype) in [(1, 99, MOVETYPE_PUSH), (2, 100, MOVETYPE_NONE)] {
            let v = &mut t.edicts[num].v;
            v.solid = SOLID_BSP;
            v.movetype = movetype;
            v.modelindex = index;
            v.classname = format!("bad{num}");
            v.model = format!("models/bad{num}.bsp");
            set_min_max_size(v, [-16.0; 3], [16.0; 3]).unwrap();
        }
        let trace = |table: &EdictTable| {
            let world = World {
                bsp: &bsp,
                models: &models,
                edicts: table,
                vars: TraceVars::default(),
            };
            world.clip_move_to_entity(1, [-100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [100.0, 0.0, 0.0]);
            world.clip_move_to_entity(2, [-100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [100.0, 0.0, 0.0]);
        };
        trace(&t);
        assert_eq!(
            t.take_world_notices(),
            vec![
                WorldNotice::BadModelIndex(99),
                WorldNotice::NonPusher(2),
                WorldNotice::BadModelIndex(100),
            ]
        );
        trace(&t);
        assert!(
            t.take_world_notices().is_empty(),
            "a printed notice stays remembered for this map"
        );
        t.clear_world(bsp.models[0].mins, bsp.models[0].maxs);
        trace(&t);
        assert_eq!(
            t.take_world_notices(),
            vec![
                WorldNotice::BadModelIndex(99),
                WorldNotice::NonPusher(2),
                WorldNotice::BadModelIndex(100),
            ],
            "a new map can print the same diagnostics"
        );
    }

    /// `SV_SingleClipMoveToEntity` gets a studio hull before it calls `SV_HullForEntity`. A
    /// non-pusher SOLID_BSP studio entity with hitboxes therefore does not take the `SOLID_BSP
    /// without MOVETYPE_PUSH` diagnostic path.
    #[test]
    fn a_solid_bsp_studio_hitbox_does_not_note_a_nonpusher() {
        use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
        use gs_studio::{Model, SeqDesc};

        let bsp = testroom();
        let data = ModelBuilder::new()
            .bone("root", None)
            .hitbox(HitboxSpec {
                bone: 0,
                group: 1,
                bbmin: [-20.0, -2.0, -2.0],
                bbmax: [20.0, 2.0, 2.0],
            })
            .sequence(SeqDesc {
                numframes: 1,
                numblends: 1,
                ..SeqDesc::default()
            })
            .build();
        let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
        let mut t = EdictTable::new(0, 3);
        t.num_edicts = 3;
        t.studio
            .set_model(2, Arc::new(Model::parse(&data).unwrap()));
        let v = &mut t.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_NONE;
        v.modelindex = 2;
        set_min_max_size(v, [-16.0; 3], [16.0; 3]).unwrap();
        let trace = World {
            bsp: &bsp,
            models: &models,
            edicts: &t,
            vars: TraceVars::default(),
        }
        .clip_move_to_entity(1, [-100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [100.0, 0.0, 0.0]);
        assert!(trace.fraction < 1.0, "{trace:?}");
        assert!(t.take_world_notices().is_empty());
    }

    /// A SOLID_BSP pusher with a studio slot but no studio hulls reaches SV_HullForBsp. The
    /// original prints its no-model error there; tinyhlds keeps its box fallback and queues that
    /// line once for repeated traces.
    #[test]
    fn a_solid_bsp_studio_without_hulls_notes_its_missing_brush_once() {
        let bsp = testroom();
        let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
        let mut t = EdictTable::new(0, 2);
        t.num_edicts = 2;
        let v = &mut t.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.modelindex = 2;
        v.classname = "game_zone_player".into();
        v.model = "models/missing.mdl".into();
        set_min_max_size(v, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]).unwrap();
        let trace = |table: &EdictTable| {
            World {
                bsp: &bsp,
                models: &models,
                edicts: table,
                vars: TraceVars::default(),
            }
            .clip_move_to_entity(
                1,
                [-100.0, 0.0, 0.0],
                [-16.0, -16.0, -36.0],
                [16.0, 16.0, 36.0],
                [100.0, 0.0, 0.0],
            )
        };
        assert!(trace(&t).fraction < 1.0, "the box fallback still collides");
        assert!(
            trace(&t).fraction < 1.0,
            "the repeated box fallback still collides"
        );
        assert_eq!(
            t.take_world_notices(),
            [WorldNotice::MissingBrush {
                modelindex: 2,
                ent: 1,
            }]
        );
    }

    /// Studio hitboxes still follow SV_SingleClipMoveToEntity's SOLID_BSP rotation. Rotating
    /// both the hitbox pose and the line leaves this aligned trace at the same hit.
    #[test]
    fn a_rotated_solid_bsp_studio_model_rotates_the_trace_line() {
        use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
        use gs_studio::{Model, SeqDesc};

        let bsp = testroom();
        let model = ModelBuilder::new()
            .bone("root", None)
            .hitbox(HitboxSpec {
                bone: 0,
                group: 1,
                bbmin: [-20.0, -2.0, -2.0],
                bbmax: [20.0, 2.0, 2.0],
            })
            .sequence(SeqDesc {
                numframes: 1,
                numblends: 1,
                ..SeqDesc::default()
            })
            .build();
        let model = Arc::new(Model::parse(&model).expect("test model"));
        let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
        let mut t = EdictTable::new(0, 2);
        t.num_edicts = 2;
        t.edicts[1].free = false;
        t.studio.set_model(2, model);
        let v = &mut t.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.modelindex = 2;
        v.model = "models/rotating.mdl".to_string();
        set_min_max_size(v, [-20.0; 3], [20.0; 3]).unwrap();
        let trace = |table: &EdictTable| {
            World {
                bsp: &bsp,
                models: &models,
                edicts: table,
                vars: TraceVars::default(),
            }
            .clip_move_to_entity(
                1,
                [-100.0, 0.0, 0.0],
                [0.0; 3],
                [0.0; 3],
                [100.0, 0.0, 0.0],
            )
        };
        let yaw0 = trace(&t);
        t.edicts[1].v.angles = [0.0, 90.0, 0.0];
        let yaw90 = trace(&t);
        assert_eq!(yaw90.fraction, yaw0.fraction, "{yaw0:?}, {yaw90:?}");
        assert_eq!(yaw90.ent, Some(1));
    }

    /// The original helper's `SV_SingleClipMoveToEntity` cases: every turned studio SOLID_BSP
    /// preserves the world-space endpoint on a miss and a start-in-solid, while a hit has the same
    /// fraction, endpoint, plane, flags, hitgroup, and entity as its unturned frame.
    #[test]
    fn a_rotated_studio_trace_keeps_every_trace_field_in_world_space() {
        use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
        use gs_studio::{Model, SeqDesc};

        let bsp = testroom();
        let model = Arc::new(
            Model::parse(
                &ModelBuilder::new()
                    .bone("root", None)
                    .hitbox(HitboxSpec {
                        bone: 0,
                        group: 7,
                        bbmin: [-20.0, -2.0, -2.0],
                        bbmax: [20.0, 2.0, 2.0],
                    })
                    .sequence(SeqDesc {
                        numframes: 1,
                        numblends: 1,
                        ..SeqDesc::default()
                    })
                    .build(),
            )
            .expect("test model"),
        );
        let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
        let mut table = EdictTable::new(0, 2);
        table.num_edicts = 2;
        table.edicts[1].free = false;
        table.studio.set_model(2, model);
        let v = &mut table.edicts[1].v;
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.modelindex = 2;
        v.model = "models/turned.mdl".to_string();
        set_min_max_size(v, [-20.0; 3], [20.0; 3]).unwrap();

        let cases = [
            ([-100.0, 0.0, 0.0], [100.0, 0.0, 0.0], "hit"),
            ([1000.0, 1000.0, 1000.0], [60.0, 10.0, 62.0], "miss"),
            ([0.0, 0.0, 0.0], [60.0, 10.0, 62.0], "start inside"),
        ];
        for angles in [[90.0, 0.0, 0.0], [0.0, 90.0, 0.0], [0.0, 0.0, 90.0]] {
            table.edicts[1].v.angles = angles;
            let world = World {
                bsp: &bsp,
                models: &models,
                edicts: &table,
                vars: TraceVars::default(),
            };
            for (start, end, kind) in cases {
                let trace = world.clip_move_to_entity(1, start, [0.0; 3], [0.0; 3], end);
                let expected = match kind {
                    "hit" => WorldTrace {
                        all_solid: false,
                        start_solid: false,
                        in_open: true,
                        in_water: false,
                        fraction: 0.399_843_75,
                        end_pos: [-20.031_25, 0.0, 0.0],
                        plane_normal: match angles {
                            [0.0, 90.0, 0.0] => [-1.0, -8.742_278e-8, 0.0],
                            _ => [-1.0, 0.0, 0.0],
                        },
                        plane_dist: 20.0,
                        ent: Some(1),
                        hitgroup: 0,
                    },
                    "miss" => WorldTrace {
                        all_solid: false,
                        start_solid: false,
                        in_open: true,
                        in_water: false,
                        fraction: 1.0,
                        end_pos: end,
                        plane_normal: [0.0; 3],
                        plane_dist: 0.0,
                        ent: None,
                        hitgroup: 0,
                    },
                    "start inside" => WorldTrace {
                        all_solid: false,
                        start_solid: true,
                        in_open: true,
                        in_water: false,
                        fraction: 1.0,
                        end_pos: end,
                        plane_normal: [0.0; 3],
                        plane_dist: 0.0,
                        ent: Some(1),
                        hitgroup: 0,
                    },
                    _ => unreachable!(),
                };
                assert_eq!(trace, expected, "{angles:?} {kind}");
            }
        }

        // An unsupported studio version has the original empty studio header. It reaches the same
        // fraction-one branch, so a rotated SOLID_BSP must still return the world-space end.
        table.studio.set_empty_model(2);
        for angles in [[90.0, 0.0, 0.0], [0.0, 90.0, 0.0], [0.0, 0.0, 90.0]] {
            table.edicts[1].v.angles = angles;
            let world = World {
                bsp: &bsp,
                models: &models,
                edicts: &table,
                vars: TraceVars::default(),
            };
            let end = [60.0, 10.0, 62.0];
            assert_eq!(
                world.clip_move_to_entity(1, [1000.0; 3], [0.0; 3], [0.0; 3], end),
                WorldTrace {
                    all_solid: true,
                    start_solid: false,
                    in_open: false,
                    in_water: false,
                    fraction: 1.0,
                    end_pos: end,
                    plane_normal: [0.0; 3],
                    plane_dist: 0.0,
                    ent: None,
                    hitgroup: 0,
                },
                "{angles:?} empty studio"
            );
        }
    }

    fn linked_in(tree: &AreaTree, num: u16) -> Vec<(usize, bool)> {
        tree.nodes
            .iter()
            .enumerate()
            .flat_map(|(i, n)| {
                let mut hits = Vec::new();
                if n.solid.contains(&num) {
                    hits.push((i, false));
                }
                if n.trigger.contains(&num) {
                    hits.push((i, true));
                }
                hits
            })
            .collect()
    }

    #[test]
    fn linking_puts_a_solid_edict_in_one_solid_list() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        t.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        let link = t.edicts[3].area.expect("linked");
        assert!(!link.trigger);
        assert_eq!(linked_in(&t.tree, 3), vec![(link.node, false)]);
    }

    #[test]
    fn a_trigger_goes_to_the_trigger_list_and_solid_not_is_not_linked() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        t.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
        t.edicts[4] = edict_at([0.0, 0.0, 0.0], SOLID_NOT);
        link_edict(3, &mut t, &bsp);
        link_edict(4, &mut t, &bsp);
        assert!(t.edicts[3].area.expect("linked").trigger);
        assert_eq!(linked_in(&t.tree, 3).len(), 1);
        assert!(t.edicts[4].area.is_none(), "SOLID_NOT is not linked");
        assert!(linked_in(&t.tree, 4).is_empty());
    }

    /// A SOLID_NOT edict with a skin below -1 is linked (the original returns only for skin >= -1).
    #[test]
    fn solid_not_with_a_low_skin_is_linked() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        t.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_NOT);
        t.edicts[3].v.skin = -2;
        link_edict(3, &mut t, &bsp);
        assert!(t.edicts[3].area.is_some());
    }

    #[test]
    fn unlinking_removes_the_edict_and_keeps_the_others_in_order() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        for n in [3usize, 4, 5] {
            t.edicts[n] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
            link_edict(n, &mut t, &bsp);
        }
        // All three boxes sit on the root's split, so they share the root's solid list.
        assert_eq!(t.tree.nodes[0].solid, vec![3, 4, 5]);
        unlink_edict(4, &mut t);
        assert!(t.edicts[4].area.is_none());
        assert_eq!(
            t.tree.nodes[0].solid,
            vec![3, 5],
            "the others keep their order"
        );
        // Unlinking an edict that is not linked changes nothing.
        unlink_edict(4, &mut t);
        assert_eq!(t.tree.nodes[0].solid, vec![3, 5]);
    }

    /// Moving an edict from one side of the root's split to the other relinks
    /// it: the old node loses it and the new box's node gets it.
    #[test]
    fn relinking_after_a_move_uses_the_new_box() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        t.edicts[3] = edict_at([-500.0, 0.0, 0.0], SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        let before = t.edicts[3].area.expect("linked").node;
        t.edicts[3].v.origin = [500.0, 0.0, 0.0];
        link_edict(3, &mut t, &bsp);
        let after = t.edicts[3].area.expect("linked").node;
        assert_ne!(before, after, "the box moved to the other side of the root");
        assert_eq!(linked_in(&t.tree, 3), vec![(after, false)]);
    }

    #[test]
    fn the_world_and_free_edicts_are_never_linked() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        t.edicts[0] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        link_edict(0, &mut t, &bsp);
        assert!(t.edicts[0].area.is_none());
        t.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        t.edicts[3].free = true;
        link_edict(3, &mut t, &bsp);
        assert!(t.edicts[3].area.is_none());
    }

    #[test]
    fn freeing_an_edict_unlinks_it_first() {
        let bsp = testroom();
        let mut t = table(8);
        t.tree = box_tree();
        let n = t.alloc(1.0).expect("slot");
        t.edicts[n] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        link_edict(n, &mut t, &bsp);
        t.free(n, 1.0);
        assert!(t.edicts[n].free);
        assert!(linked_in(&t.tree, n as u16).is_empty());
    }

    /// A removed slot is in no area list. The next allocation that reuses it
    /// (after the ED_Alloc wait) starts with no area link, so a trace does not
    /// meet the old box. `create_entity` is `EdictTable::alloc`.
    #[test]
    fn a_removed_slot_is_reused_with_its_area_link_cleared() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let n = t.alloc(10.0).expect("a slot");
        t.edicts[n] = edict_at(mid(&bsp), SOLID_BBOX);
        link_edict(n, &mut t, &bsp);
        t.free(n, 10.0);
        assert!(linked_in(&t.tree, n as u16).is_empty());

        // Freed 0.2 s ago: the slot waits, so the next entity takes a new slot.
        let early = t.alloc(10.2).expect("a slot");
        assert_ne!(early, n);
        // Half a second on, the freed slot is reused with no link.
        let again = t.alloc(10.6).expect("a slot");
        assert_eq!(again, n);
        assert!(t.edicts[n].area.is_none());
        assert!(linked_in(&t.tree, n as u16).is_empty());
        let mut base_t = world_table();
        base_t.tree = tree_of(&bsp);
        assert_eq!(
            sweep(&world(&bsp, &t), MOVE_NORMAL, None),
            sweep(&world(&bsp, &base_t), MOVE_NORMAL, None),
            "the old box is not traced"
        );
    }

    /// `set_origin` moves an entity in the area tree: a sweep meets it at the new
    /// place and no longer at the old one.
    #[test]
    fn set_origin_moves_an_entity_in_the_area_tree() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let (s, e) = clean_path(&bsp);
        let m = mid(&bsp);
        let n = t.alloc(0.0).expect("a slot");
        assert_eq!(n, 3);
        t.edicts[n] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        crate::spawn::set_origin(&mut t, Some(&bsp), 3, m);
        assert_eq!(
            sweep(&world(&bsp, &t), MOVE_NORMAL, None).ent,
            Some(3),
            "the old place is hit"
        );

        // A path parallel to the clean one, far enough off that the moved entity
        // does not touch it, and clear of the world.
        let clear = |w: &World, dy: f32| {
            let tr = w.sv_move(
                [s[0], s[1] + dy, s[2]],
                PLAYER_MINS,
                PLAYER_MAXS,
                [e[0], e[1] + dy, e[2]],
                MOVE_NORMAL,
                None,
                false,
            );
            tr.fraction == 1.0 && !tr.start_solid && !tr.all_solid
        };
        let dy = [128.0f32, -128.0, 192.0, -192.0]
            .into_iter()
            .find(|&dy| clear(&world(&bsp, &t), dy))
            .expect("a clear path beside the first");

        crate::spawn::set_origin(&mut t, Some(&bsp), 3, [m[0], m[1] + dy, m[2]]);
        assert_eq!(
            sweep(&world(&bsp, &t), MOVE_NORMAL, None).ent,
            None,
            "the old place is clear"
        );
        let hit = world(&bsp, &t).sv_move(
            [s[0], s[1] + dy, s[2]],
            PLAYER_MINS,
            PLAYER_MAXS,
            [e[0], e[1] + dy, e[2]],
            MOVE_NORMAL,
            None,
            false,
        );
        assert_eq!(hit.ent, Some(3), "the new place is hit");
    }

    /// The world entity (edict 0) for the trace tests: the testroom world model.
    fn world_table() -> EdictTable {
        let mut t = table(8);
        t.edicts[0].v = EntVars {
            solid: SOLID_BSP,
            movetype: MOVETYPE_PUSH,
            modelindex: 1,
            model: "maps/testroom.bsp".to_string(),
            ..EntVars::default()
        };
        t
    }

    fn tree_of(bsp: &Bsp) -> AreaTree {
        AreaTree::new(bsp.models[0].mins, bsp.models[0].maxs)
    }

    const MODELS: [ModelRef; 2] = [ModelRef::Other, ModelRef::Brush(0)];

    fn world<'a>(bsp: &'a Bsp, t: &'a EdictTable) -> World<'a> {
        World {
            bsp,
            models: &MODELS,
            edicts: t,
            vars: TraceVars::default(),
        }
    }

    const PLAYER_MINS: [f32; 3] = [-16.0, -16.0, -36.0];
    const PLAYER_MAXS: [f32; 3] = [16.0, 16.0, 36.0];

    /// A 256-unit segment along x that the bare world leaves clear: the start
    /// is not in solid and the move reaches its end. The entity tests put their
    /// box on its middle.
    fn clean_path(bsp: &Bsp) -> ([f32; 3], [f32; 3]) {
        let mut t = world_table();
        t.tree = tree_of(bsp);
        let w = world(bsp, &t);
        for z in [0.0f32, 32.0, -32.0, 64.0, -64.0] {
            for y in (-512..=512).step_by(32) {
                for x in (-1024..=768).step_by(32) {
                    let s = [x as f32, y as f32, z];
                    let e = [x as f32 + 256.0, y as f32, z];
                    let tr = w.sv_move(s, PLAYER_MINS, PLAYER_MAXS, e, MOVE_NORMAL, None, false);
                    if tr.fraction == 1.0 && !tr.start_solid && !tr.all_solid {
                        return (s, e);
                    }
                }
            }
        }
        panic!("the test map has no clear 256-unit segment");
    }

    /// The middle of `clean_path`, where a test puts its entity's origin.
    fn mid(bsp: &Bsp) -> [f32; 3] {
        let (s, e) = clean_path(bsp);
        [(s[0] + e[0]) / 2.0, s[1], s[2]]
    }

    /// Sweeps the player box along the clean path.
    fn sweep(w: &World, typ: i32, passedict: Option<usize>) -> WorldTrace {
        let (s, e) = clean_path(w.bsp);
        w.sv_move(s, PLAYER_MINS, PLAYER_MAXS, e, typ, passedict, false)
    }

    #[test]
    fn the_box_hull_takes_its_distances_from_the_box() {
        let p = box_planes([-1.0, -2.0, -3.0], [4.0, 5.0, 6.0]);
        let dists: Vec<f32> = p.iter().map(|p| p.dist).collect();
        let kinds: Vec<u8> = p.iter().map(|p| p.kind).collect();
        assert_eq!(dists, vec![4.0, -1.0, 5.0, -2.0, 6.0, -3.0]);
        assert_eq!(kinds, vec![0, 0, 1, 1, 2, 2]);
        // A segment along x through the box enters at x = -1 and leaves at x = 4.
        let hull = Hull::new(&p, &BOX_CLIPNODES, 0);
        let t = hull.trace([-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]);
        // The first plane test is DIST_EPSILON (1/32) into the box, so the hit
        // sits 1/32 units early: 0.45 less 0.03125 / 20.
        assert!((t.fraction - 0.45).abs() < 0.002, "got {}", t.fraction);
    }

    /// sv_tinyhlds_hull_centering: a box wider than the hull is moved to the hull's corner, unless
    /// the setting is on and the box is centred on its origin.
    #[test]
    fn hull_centering_keeps_a_centred_box_on_the_entitys_origin() {
        let bsp = testroom();
        let mut t = world_table();
        t.edicts[0].v.origin = [100.0, 200.0, 300.0];
        let offset = |hull_centering, mins, maxs| {
            let mut w = world(&bsp, &t);
            w.vars.hull_centering = hull_centering;
            w.hull_for_bsp(w.edict(0), mins, maxs)
                .expect("world is a brush")
                .1
        };
        let (centred, shifted) = ([24.0, 24.0, 50.0], [24.0, 20.0, 50.0]);
        // Hull 2 starts at -32 on every axis.
        assert_eq!(offset(false, [-24.0; 3], centred), [92.0, 192.0, 292.0]);
        assert_eq!(offset(true, [-24.0; 3], centred), [100.0, 200.0, 292.0]);
        assert_eq!(offset(true, [-24.0; 3], shifted), [100.0, 192.0, 292.0]);
    }

    /// sv_force_ent_intersection: a player whose animation has no size is hit by its box, unless
    /// the setting makes the sphere test cover players too.
    #[test]
    fn force_ent_intersection_runs_the_sphere_test_on_players() {
        use gs_studio::{testmodel::ModelBuilder, Model, SeqDesc};
        let model = ModelBuilder::new()
            .bone("root", None)
            .sequence(SeqDesc {
                numframes: 1,
                numblends: 1,
                ..SeqDesc::default()
            })
            .build();
        let model = Model::parse(&model).expect("testmodel parses");
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        t.studio.set_model(2, std::sync::Arc::new(model));
        let [x, y, z] = mid(&bsp);
        t.edicts[3] = edict_at([x, y + 8.0, z], SOLID_SLIDEBOX);
        t.edicts[3].v.flags = crate::edict::FL_CLIENT;
        t.edicts[3].v.modelindex = 2;
        link_edict(3, &mut t, &bsp);

        let mut w = world(&bsp, &t);
        assert_eq!(sweep(&w, MOVE_NORMAL, None).ent, Some(3));
        w.vars.force_ent_intersection = true;
        assert_eq!(sweep(&w, MOVE_NORMAL, None).ent, None);
    }

    /// A solid entity in the path stops the sweep at its near face, and is
    /// the entity reported.
    #[test]
    fn a_solid_entity_in_the_path_stops_the_move() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let base = sweep(&world(&bsp, &t), MOVE_NORMAL, None);
        assert!(
            base.fraction == 1.0 && !base.start_solid && !base.all_solid,
            "the test path is clear of the world: {base:?}"
        );

        let (s, e) = clean_path(&bsp);
        let m = mid(&bsp);
        t.edicts[3] = edict_at(m, SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        let hit = sweep(&world(&bsp, &t), MOVE_NORMAL, None);
        assert_eq!(hit.ent, Some(3));
        // The player's origin stops where its box meets the entity's box face:
        // the entity's origin less 16 (player half width) and 16 (entity half width).
        let face = m[0] - 32.0;
        // The hull stops 1/32 unit early (DIST_EPSILON), so allow that much.
        let expect = (face - s[0]) / (e[0] - s[0]);
        let eps = 0.03125 / (e[0] - s[0]);
        assert!(
            (hit.fraction - expect).abs() < eps + 1e-5,
            "got {}",
            hit.fraction
        );
        assert!(
            (hit.end_pos[0] - face).abs() < 0.04,
            "end {:?}",
            hit.end_pos
        );
    }

    /// An entity that was unlinked is traced no more: the sweep matches the
    /// one with no entity in the world at all.
    #[test]
    fn an_unlinked_entity_is_not_traced() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        unlink_edict(3, &mut t);
        let after = sweep(&world(&bsp, &t), MOVE_NORMAL, None);
        let mut base_t = world_table();
        base_t.tree = tree_of(&bsp);
        let base = sweep(&world(&bsp, &base_t), MOVE_NORMAL, None);
        assert_eq!(after, base);
    }

    /// MOVE_NOMONSTERS skips an entity that is not SOLID_BSP and not PUSHSTEP.
    #[test]
    fn nomonsters_ignores_a_bbox_entity() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let base = sweep(&world(&bsp, &t), MOVE_NOMONSTERS, None);
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        assert_eq!(sweep(&world(&bsp, &t), MOVE_NORMAL, None).ent, Some(3));
        assert_eq!(sweep(&world(&bsp, &t), MOVE_NOMONSTERS, None), base);
    }

    /// A mover does not clip against an entity it owns, nor against its owner.
    #[test]
    fn owner_and_owned_entities_are_skipped() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let base = sweep(&world(&bsp, &t), MOVE_NORMAL, Some(4));
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        t.edicts[4] = edict_at([-500.0, 0.0, 0.0], SOLID_BBOX);
        t.edicts[4].v.owner = Some(3);
        link_edict(3, &mut t, &bsp);
        link_edict(4, &mut t, &bsp);
        assert_eq!(sweep(&world(&bsp, &t), MOVE_NORMAL, Some(4)), base);
    }

    /// MOVE_MISSILE widens the clip box to +-15 for the entities it meets, so
    /// a sweep that stops short of a box under a normal move meets it when it
    /// is a missile: the missile's fraction is never larger.
    #[test]
    fn a_missile_move_clips_at_least_as_early() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        let normal = sweep(&world(&bsp, &t), MOVE_NORMAL, None);
        let missile = sweep(&world(&bsp, &t), MOVE_MISSILE, None);
        assert!(missile.fraction <= normal.fraction);
    }

    /// A linked player lists the leaf its origin is in, which is stored as
    /// `leaf - 1`. The origin is the map's info_player_start.
    #[test]
    fn linked_player_lists_the_leaf_of_its_origin() {
        use gs_bsp::point_leafnum;
        let bsp = testroom();
        let mut t = table(8);
        t.edicts[3].v.modelindex = 1;
        t.edicts[3].v.origin = [-128.0, 128.0, 32.0];
        set_min_max_size(&mut t.edicts[3].v, PLAYER_MINS, PLAYER_MAXS).expect("test bounds");
        link_edict(3, &mut t, &bsp);

        let player = &t.edicts[3];
        let n = usize::try_from(player.num_leafs).expect("leaf count");
        assert!(n > 0, "a player in the room touches leaves");
        let leaf = i16::try_from(point_leafnum(&bsp, player.v.origin).expect("origin leaf"))
            .expect("leaf index")
            - 1;
        assert!(
            player.leafnums[..n].contains(&leaf),
            "list {:?} misses {leaf}",
            &player.leafnums[..n]
        );
    }

    /// Records each touch, then runs `on_touch` with the touched trigger.
    struct Touches {
        table: EdictTable,
        calls: Vec<(u16, u16)>,
        on_touch: fn(&mut Touches, u16),
        /// Index 1 is the world model, as in the trace tests. The touch tests
        /// use no brush trigger, so the default table has none.
        models: Vec<ModelRef>,
        vars: TraceVars,
        cvars: Cvars,
        random: EngineRandom,
        pm: PmStatics,
    }

    impl PmEngine for Touches {
        fn pm_view(&self) -> (&EdictTable, &[ModelRef]) {
            (&self.table, &self.models)
        }
        fn pm_parts(&mut self) -> PmParts<'_> {
            PmParts {
                random: &mut self.random,
                statics: &mut self.pm,
            }
        }
        fn pm_api(&mut self) -> Option<&mut dyn gs_hooks::surface::EngineApi> {
            None
        }
    }

    impl LinkEngine for Touches {
        fn edicts(&mut self) -> &mut EdictTable {
            &mut self.table
        }
        fn edicts_and_models(&mut self) -> (&mut EdictTable, &[ModelRef]) {
            (&mut self.table, &self.models)
        }
        fn edicts_and_cvars(&mut self) -> (&mut EdictTable, &mut Cvars) {
            (&mut self.table, &mut self.cvars)
        }
        fn trace_vars(&self) -> TraceVars {
            self.vars
        }
        fn touch(&mut self, touched: u16, other: u16) {
            self.calls.push((touched, other));
            (self.on_touch)(self, touched);
        }
    }

    impl TouchEngine for Touches {
        fn impact(&mut self, _e1: u16, _e2: u16, _trace: &WorldTrace) {}
        fn pre_think(&mut self, _num: usize) {}
        fn post_think(&mut self, _num: usize) {}
        fn cmd_start(&mut self, _num: usize, _seed: u32, _cmd: &mut gs_pm::UserCmd) {}
        fn cmd_end(&mut self, _num: usize) {}
        fn think(&mut self, _num: usize) {}
        fn set_time(&mut self, _time: f32) {}
        fn set_frametime(&mut self, _frametime: f32) {}
        fn free_edict(&mut self, num: usize) {
            self.table.free(num, 1.0);
        }
        fn pm_env(&mut self) -> PmEnv<'_> {
            (self, None)
        }
        fn pm_sound(&mut self, _num: usize, _s: &PmSound) {}
    }

    /// A table with two triggers (3 and 5) and a mover (4), all at the origin.
    fn touches() -> Touches {
        let mut table = table(8);
        table.tree = box_tree();
        Touches {
            table,
            calls: Vec::new(),
            on_touch: |_, _| {},
            models: vec![ModelRef::Other, ModelRef::Other],
            vars: TraceVars::default(),
            cvars: Cvars::new(),
            random: EngineRandom::from_idum(-1),
            pm: PmStatics::default(),
        }
    }

    /// The points of the world model's hull 1 (the player hull, which a
    /// player's origin is tested in): one inside the map's solid, one in the open.
    fn brush_points(bsp: &Bsp) -> ([f32; 3], [f32; 3]) {
        let hull = bsp.hull(0, 1).expect("the world has hull 1");
        let (mins, maxs) = (bsp.models[0].mins, bsp.models[0].maxs);
        let (mut inside, mut outside) = (None, None);
        'search: for z in (mins[2] as i32..maxs[2] as i32).step_by(16) {
            for y in (mins[1] as i32..maxs[1] as i32).step_by(16) {
                for x in (mins[0] as i32..maxs[0] as i32).step_by(16) {
                    let p = [x as f32, y as f32, z as f32];
                    match hull.point_contents(p) {
                        gs_bsp::CONTENTS_SOLID if inside.is_none() => inside = Some(p),
                        gs_bsp::CONTENTS_EMPTY if outside.is_none() => outside = Some(p),
                        _ => {}
                    }
                    if inside.is_some() && outside.is_some() {
                        break 'search;
                    }
                }
            }
        }
        (
            inside.expect("a point in the map's solid"),
            outside.expect("a point in the open"),
        )
    }

    /// Links a trigger (3) with group `trigger_group` over the origin and a
    /// toucher (4) with `toucher_group`, both boxes overlapping, under `group`.
    /// Returns the touches the walk made.
    fn touches_with_groups(
        vars: TraceVars,
        trigger_group: i32,
        toucher_group: i32,
    ) -> Vec<(u16, u16)> {
        let bsp = testroom();
        let mut t = touches();
        t.vars = vars;
        t.table.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
        t.table.edicts[3].v.groupinfo = trigger_group;
        link_edict(3, &mut t.table, &bsp);
        t.table.edicts[4] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        t.table.edicts[4].v.groupinfo = toucher_group;
        link_with_touch(&mut t, 4, &bsp);
        t.calls
    }

    #[test]
    fn a_solid_edict_touches_an_overlapping_trigger_once() {
        let bsp = testroom();
        let mut t = touches();
        t.table.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
        link_edict(3, &mut t.table, &bsp);
        t.table.edicts[4] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        link_with_touch(&mut t, 4, &bsp);
        assert_eq!(t.calls, vec![(3, 4)]);
    }

    #[test]
    fn a_trigger_whose_box_is_not_overlapped_is_not_touched() {
        let bsp = testroom();
        let mut t = touches();
        t.table.edicts[3] = edict_at([500.0, 0.0, 0.0], SOLID_TRIGGER);
        link_edict(3, &mut t.table, &bsp);
        t.table.edicts[4] = edict_at([-500.0, 0.0, 0.0], SOLID_BBOX);
        link_with_touch(&mut t, 4, &bsp);
        assert!(t.calls.is_empty());
    }

    #[test]
    fn a_solid_not_edict_links_without_touching() {
        let bsp = testroom();
        let mut t = touches();
        t.table.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
        link_edict(3, &mut t.table, &bsp);
        t.table.edicts[4] = edict_at([0.0, 0.0, 0.0], SOLID_NOT);
        link_with_touch(&mut t, 4, &bsp);
        assert!(t.calls.is_empty());
        assert!(t.table.edicts[4].area.is_none());
    }

    /// The triggers a mover at the origin touches, with the triggers `at_start` linked there
    /// before it and `on_touch` run in each touch. Edict 4 is the mover.
    fn walk(at_start: &[usize], on_touch: fn(&mut Touches, u16)) -> Vec<(u16, u16)> {
        let bsp = testroom();
        let mut t = touches();
        for &n in at_start {
            t.table.edicts[n] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
            link_edict(n, &mut t.table, &bsp);
        }
        t.table.edicts[4] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
        t.on_touch = on_touch;
        link_with_touch(&mut t, 4, &bsp);
        t.calls
    }

    /// A touch frees the trigger the walk would go to next: the walk goes on to the one after it
    /// (RemoveLink moves touchLinksNext).
    #[test]
    fn a_touch_that_frees_the_next_trigger_does_not_stop_the_walk() {
        let free_5 = |t: &mut Touches, touched| {
            if touched == 3 {
                t.table.free(5, 1.0);
            }
        };
        assert_eq!(walk(&[3, 5, 6], free_5), vec![(3, 4), (6, 4)]);
        assert_eq!(walk(&[3, 5], free_5), vec![(3, 4)]);
    }

    /// The touched trigger frees itself: the one after it is still linked, so the walk goes on.
    #[test]
    fn a_touch_that_frees_itself_lets_the_walk_go_on() {
        let calls = walk(&[3, 5], |t, touched| {
            t.table.free(usize::from(touched), 1.0)
        });
        assert_eq!(calls, vec![(3, 4), (5, 4)]);
    }

    /// The last trigger's touch links another one: the walk reaches it (InsertLinkBefore moves
    /// touchLinksNext).
    #[test]
    fn a_trigger_linked_by_the_last_touch_is_touched_too() {
        let calls = walk(&[3, 5], |t, touched| {
            if touched == 5 {
                t.table.edicts[6] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
                link_edict(6, &mut t.table, &testroom());
            }
        });
        assert_eq!(calls, vec![(3, 4), (5, 4), (6, 4)]);
    }

    /// A touch that moves another solid entity onto the triggers does not start a second walk
    /// (iTouchLinkSemaphore).
    #[test]
    fn a_link_made_by_a_touch_touches_nothing() {
        let calls = walk(&[3, 5], |t, _| {
            t.table.edicts[6] = edict_at([0.0, 0.0, 0.0], SOLID_BBOX);
            link_with_touch(t, 6, &testroom());
        });
        assert_eq!(calls, vec![(3, 4), (5, 4)]);
    }

    /// A brush trigger (the world model, `Brush(0)`) whose box covers the map
    /// touches a player only when the player's origin is inside the brush hull,
    /// even though the player's box overlaps the trigger's box everywhere.
    #[test]
    fn a_brush_trigger_touches_only_an_origin_inside_its_brush() {
        let bsp = testroom();
        let (inside, outside) = brush_points(&bsp);
        let mut t = touches();
        t.models = vec![ModelRef::Other, ModelRef::Brush(0)];
        t.table.edicts[3] = edict_at([0.0, 0.0, 0.0], SOLID_TRIGGER);
        t.table.edicts[3].v.modelindex = 1;
        t.table.edicts[3].v.mins = bsp.models[0].mins;
        t.table.edicts[3].v.maxs = bsp.models[0].maxs;
        link_edict(3, &mut t.table, &bsp);
        assert!(t.table.edicts[3].area.expect("linked").trigger);

        t.table.edicts[4] = edict_at(outside, SOLID_BBOX);
        link_with_touch(&mut t, 4, &bsp);
        assert!(t.calls.is_empty(), "the origin is in the open: no touch");

        t.table.edicts[4].v.origin = inside;
        link_with_touch(&mut t, 4, &bsp);
        assert_eq!(
            t.calls,
            vec![(3, 4)],
            "the origin is in the brush: one touch"
        );
    }

    /// `SV_TouchLinks` checks every `mod_brush`, including a separately loaded BSP. Its outer box
    /// may overlap while the toucher's origin is in open space of that model, which is not a touch.
    #[test]
    fn an_external_brush_trigger_uses_its_own_hull() {
        let bsp = testroom();
        let external = Arc::new(map("watertest"));
        let external_hull = external.hull(0, 1).expect("external player hull");
        let world_hull = bsp.hull(0, 1).expect("world player hull");
        let (mut inside, mut outside) = (None, None);
        let bounds = external.models[0];
        'search: for x in (bounds.mins[0] as i32..bounds.maxs[0] as i32).step_by(16) {
            for y in (bounds.mins[1] as i32..bounds.maxs[1] as i32).step_by(16) {
                for z in (bounds.mins[2] as i32..bounds.maxs[2] as i32).step_by(16) {
                    let point = [x as f32, y as f32, z as f32];
                    let external_contents = external_hull.point_contents(point);
                    let world_contents = world_hull.point_contents(point);
                    if external_contents == gs_bsp::CONTENTS_SOLID && inside.is_none() {
                        inside = Some(point);
                    }
                    if external_contents == gs_bsp::CONTENTS_EMPTY
                        && world_contents == gs_bsp::CONTENTS_SOLID
                    {
                        outside = Some(point);
                    }
                    if inside.is_some() && outside.is_some() {
                        break 'search;
                    }
                }
            }
        }
        let inside = inside.expect("a solid point in the external brush");
        let outside = outside.expect("an external open point that is solid in the world");
        let mut t = touches();
        t.models = vec![
            ModelRef::Other,
            ModelRef::Brush(0),
            ModelRef::ExternalBrush(Arc::clone(&external)),
        ];
        t.table.edicts[3] = edict_at([0.0; 3], SOLID_TRIGGER);
        t.table.edicts[3].v.modelindex = 2;
        t.table.edicts[3].v.model = "models/trigger.bsp".to_string();
        t.table.edicts[3].v.mins = external.models[0].mins;
        t.table.edicts[3].v.maxs = external.models[0].maxs;
        link_edict(3, &mut t.table, &bsp);

        t.table.edicts[4] = edict_at(outside, SOLID_BBOX);
        link_with_touch(&mut t, 4, &bsp);
        assert!(
            t.calls.is_empty(),
            "the external hull is open at {outside:?}"
        );

        t.table.edicts[4].v.origin = inside;
        link_with_touch(&mut t, 4, &bsp);
        assert_eq!(t.calls, vec![(3, 4)]);
    }

    /// Under GROUP_OP_AND (the default) two nonzero groupinfos touch only when
    /// they share a bit. A zero groupinfo is not tested.
    #[test]
    fn group_and_touches_only_groups_that_share_a_bit() {
        let and = TraceVars::default();
        assert!(touches_with_groups(and, 1, 2).is_empty(), "disjoint groups");
        assert_eq!(touches_with_groups(and, 1, 3), vec![(3, 4)]);
        assert_eq!(touches_with_groups(and, 0, 2), vec![(3, 4)]);
    }

    /// Under GROUP_OP_NAND two nonzero groupinfos touch only when they share
    /// no bit: overlapping groups do not touch.
    #[test]
    fn group_nand_does_not_touch_overlapping_groups() {
        let nand = TraceVars {
            group_op: 1,
            ..TraceVars::default()
        };
        assert_eq!(touches_with_groups(nand, 1, 2), vec![(3, 4)]);
        assert!(touches_with_groups(nand, 1, 3).is_empty(), "shared bit");
    }

    /// EngineApi's trace_line is SV_Move with the zero box: the same fraction and end.
    #[test]
    fn trace_line_is_sv_move_with_the_point_hull() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let (s, e) = clean_path(&bsp);
        let direct = world(&bsp, &t).sv_move(s, [0.0; 3], [0.0; 3], e, MOVE_NORMAL, None, false);
        let traced = trace_line(Some(&bsp), &MODELS, &t, s, e, 0, None);
        assert_eq!(traced.fraction, direct.fraction);
        assert_eq!(traced.end_pos, direct.end_pos);
        assert_eq!(traced.hit, 0, "the world is not an entity hit");
    }

    /// A trace into a linked entity reports its number, and skipping it or
    /// asking for no monsters (which ignores a bbox entity) traces past it.
    #[test]
    fn a_trace_into_an_entity_reports_its_number() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        link_edict(3, &mut t, &bsp);
        let (s, e) = clean_path(&bsp);

        let hit = trace_line(Some(&bsp), &MODELS, &t, s, e, 0, None);
        assert_eq!(hit.hit, 3);
        assert!(hit.fraction < 1.0);

        let skipped = trace_line(Some(&bsp), &MODELS, &t, s, e, 0, Some(3));
        assert_eq!(skipped.hit, 0);
        assert_eq!(skipped.fraction, 1.0);

        let no_monsters = trace_line(Some(&bsp), &MODELS, &t, s, e, 1, None);
        assert_eq!(no_monsters.hit, 0);
        assert_eq!(no_monsters.fraction, 1.0);
    }

    /// The high-byte `ignoretrans` flag must reach SV_Move separately from MOVE_NORMAL.
    #[test]
    fn a_trace_with_ignoretrans_skips_a_transparent_bbox() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        t.edicts[3] = edict_at(mid(&bsp), SOLID_BBOX);
        t.edicts[3].v.rendermode = 1;
        link_edict(3, &mut t, &bsp);
        let (s, e) = clean_path(&bsp);

        assert_eq!(trace_line(Some(&bsp), &MODELS, &t, s, e, 0, None).hit, 3);
        assert_eq!(
            trace_line(Some(&bsp), &MODELS, &t, s, e, 1 << 8, None).hit,
            0,
            "the high-byte flag keeps MOVE_NORMAL and ignores the transparent box"
        );
    }

    /// TraceHull is SV_Move with the hull's box, and an out-of-range hull is hull 0.
    #[test]
    fn trace_monster_hull_uses_the_edict_box() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let (s, _) = clean_path(&bsp);
        let far = [s[0] + 4096.0, s[1], s[2]];
        let (mins, maxs) = ([-10.0, -10.0, -20.0], [10.0, 10.0, 20.0]);
        t.edicts[1].v.mins = mins;
        t.edicts[1].v.maxs = maxs;
        let w = world(&bsp, &t);
        let boxed = w.sv_move(s, mins, maxs, far, MOVE_NORMAL, Some(1), false);
        let traced = trace_monster_hull(Some(&bsp), &MODELS, &t, 1, s, far, 0, Some(1));
        assert!(traced.fraction < 1.0);
        assert_eq!(traced.fraction, boxed.fraction);
        assert_eq!(traced.end_pos, boxed.end_pos);
        let outside = trace_monster_hull(Some(&bsp), &MODELS, &t, 999, s, far, 0, None);
        let point = trace_line(Some(&bsp), &MODELS, &t, s, far, 0, None);
        assert_eq!(outside.fraction, point.fraction);
    }

    #[test]
    fn trace_hull_uses_the_hull_table() {
        let bsp = testroom();
        let mut t = world_table();
        t.tree = tree_of(&bsp);
        let (s, e) = clean_path(&bsp);
        let w = world(&bsp, &t);
        let human = w.sv_move(s, HULL_MINS[1], HULL_MAXS[1], e, MOVE_NORMAL, None, false);
        let traced = trace_hull(Some(&bsp), &MODELS, &t, s, e, 0, 1, None);
        assert_eq!(traced.fraction, human.fraction);
        let clamped = trace_hull(Some(&bsp), &MODELS, &t, s, e, 0, 9, None);
        let point = trace_line(Some(&bsp), &MODELS, &t, s, e, 0, None);
        assert_eq!(clamped.fraction, point.fraction);
    }

    /// TraceModel changes a brush model to SOLID_BSP/MOVETYPE_PUSH before it clips. Its real solid
    /// and movetype therefore cannot enter the SV_HullForEntity non-pusher diagnostic path.
    #[test]
    fn trace_model_clips_without_a_nonpusher_notice() {
        let bsp = testroom();
        let (clear, _) = clean_path(&bsp);
        let inside = |t: &EdictTable, p: [f32; 3]| {
            let vars = TraceVars::default();
            trace_model_with_vars(Some(&bsp), &MODELS, t, vars, p, p, 1, 0).start_solid
        };
        let rock = [clear[0], clear[1], clear[2] + 8192.0];
        for solid in [SOLID_NOT, SOLID_TRIGGER, SOLID_BSP] {
            let mut t = world_table();
            t.edicts[0].v.modelindex = 1;
            t.edicts[0].v.solid = solid;
            t.edicts[0].v.movetype = MOVETYPE_NONE;
            assert!(!inside(&t, clear), "solid {solid}");
            assert!(inside(&t, rock), "solid {solid}");
            t.edicts[0].v.angles = [0.0, 180.0, 0.0];
            assert!(
                !inside(&t, [-clear[0], -clear[1], clear[2]]),
                "solid {solid}"
            );
            assert!(
                t.take_world_notices().is_empty(),
                "TraceModel changed solid {solid} before calling SV_ClipMoveToEntity"
            );
        }
    }

    /// With no world, a trace reports no hit and point_contents is CONTENTS_EMPTY.
    #[test]
    fn no_world_means_no_hit() {
        let t = world_table();
        let r = trace_line(None, &MODELS, &t, [0.0; 3], [10.0, 0.0, 0.0], 0, None);
        assert_eq!((r.fraction, r.end_pos, r.hit), (1.0, [10.0, 0.0, 0.0], 0));
        assert_eq!(
            point_contents(None, &MODELS, &t, [0.0; 3]),
            gs_bsp::CONTENTS_EMPTY
        );
    }
}
