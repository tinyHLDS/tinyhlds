//! The edict table: one slot per entity, player slots first.

use std::sync::{Arc, Mutex, PoisonError};

use crate::studio_trace::StudioState;
use crate::world::{self, AreaLink, AreaTree};
use gs_bsp::MAX_ENT_LEAFS;
use gs_hooks::surface::{EntField, EntVars};
use gs_pm::PhysentBuffers;

/// `FL_CUSTOMENTITY`.
pub const FL_CUSTOMENTITY: u32 = 1 << 29;
/// `SOLID_*`, `MOVETYPE_*` and `FL_*` from common/const.h (the original engine).
pub const SOLID_NOT: u8 = 0;
pub const SOLID_TRIGGER: u8 = 1;
pub const SOLID_BBOX: u8 = 2;
pub const SOLID_SLIDEBOX: u8 = 3;
pub const SOLID_BSP: u8 = 4;
pub const MOVETYPE_NONE: u8 = 0;
pub const MOVETYPE_WALK: u8 = 3;
pub const MOVETYPE_STEP: u8 = 4;
pub const MOVETYPE_FLY: u8 = 5;
pub const MOVETYPE_TOSS: u8 = 6;
pub const MOVETYPE_PUSH: u8 = 7;
pub const MOVETYPE_NOCLIP: u8 = 8;
pub const MOVETYPE_FLYMISSILE: u8 = 9;
pub const MOVETYPE_BOUNCE: u8 = 10;
pub const MOVETYPE_BOUNCEMISSILE: u8 = 11;
pub const MOVETYPE_FOLLOW: u8 = 12;
pub const MOVETYPE_PUSHSTEP: u8 = 13;
/// `FL_CLIENT`, `FL_CONVEYOR`, `FL_BASEVELOCITY` and `FL_KILLME`.
pub const FL_CLIENT: u32 = 1 << 3;
pub const FL_CONVEYOR: u32 = 1 << 2;
pub const FL_BASEVELOCITY: u32 = 1 << 22;
pub const FL_KILLME: u32 = 1 << 30;
/// `FL_DORMANT`: no updates to the client, and no think (SV_PlayerRunThink).
pub const FL_DORMANT: u32 = 1 << 31;
/// `FL_MONSTER` and `FL_MONSTERCLIP`.
pub const FL_MONSTER: u32 = 1 << 5;
pub const FL_MONSTERCLIP: u32 = 1 << 23;
/// `FL_ONGROUND`.
pub const FL_ONGROUND: u32 = 1 << 9;
/// `FL_PROXY`: this player is an HLTV spectator proxy.
pub const FL_PROXY: u32 = 1 << 20;
/// `FL_DUCKING`; it selects the ducked hull (usehull 1).
pub const FL_DUCKING: u32 = 1 << 14;

/// `edict_t`: the engine's slot state and leaf list, plus the game-visible `entvars_t` in `v`.
#[derive(Clone, Debug, PartialEq)]
pub struct Edict {
    pub free: bool,
    /// Server time when the slot was freed, stored as float like the original (ED_Free_internal).
    pub freetime: f32,
    /// Bumped on every free, so a stale reference can be told apart.
    pub serial: u32,
    /// `num_leafs`: the BSP leaves the box touches, or 0 when `headnode` is used.
    pub num_leafs: i32,
    /// `leafnums`: the touched leaves, each `leaf - 1` as the PVS rows index them.
    pub leafnums: [i16; MAX_ENT_LEAFS],
    /// `headnode`: the BSP subtree that holds the entity when the list overflows, else -1.
    pub headnode: i32,
    /// `area`: the area node and list the edict is linked into, or None (world.rs).
    pub area: Option<AreaLink>,
    /// The box around the origin that the game's class gives the edict, or None for the one of
    /// its mins and maxs (`EngineApi::set_object_box`).
    pub object_box: Option<[[f32; 3]; 2]>,
    pub v: EntVars,
}

impl Default for Edict {
    fn default() -> Self {
        Edict {
            free: false,
            freetime: 0.0,
            serial: 0,
            num_leafs: 0,
            leafnums: [0; MAX_ENT_LEAFS],
            headnode: 0,
            area: None,
            object_box: None,
            v: EntVars::default(),
        }
    }
}

/// Returned when no slot is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfEdicts;

/// The slot array plus the counts that bound it (`server_t` edict fields),
/// and the area tree the linked edicts sit in (`sv_areanodes`). The tree is
/// the only one: every link and unlink goes through `world::link_edict` and
/// `world::unlink_edict` on this table.
#[derive(Clone, Debug)]
pub struct EdictTable {
    pub edicts: Vec<Edict>,
    pub tree: AreaTree,
    /// Slots in use from 0 up. Slots past this are never touched.
    pub num_edicts: usize,
    pub max_edicts: usize,
    pub max_clients: usize,
    /// The studio models, the client blend records and the hull cache.
    pub studio: StudioState,
    /// `pmove->physents` and `pmove->moveents` of the player move, kept here so each
    /// command refills them in place without allocating (pm_links.rs).
    pub physents: PhysentBuffers,
    /// Diagnostics that a collision trace cannot print itself because it holds only an immutable
    /// view of the world. The server drains these through its normal console and log paths.
    pub(crate) world_notices: Arc<Mutex<WorldNotices>>,
    /// The pairs of objects that pass through each other (`EngineApi::set_collide`), the
    /// lower number first. Empty unless a script filled it.
    pub(crate) no_collide: std::collections::BTreeSet<(u16, u16)>,
    /// The players that have the box of the rewind now (unlag.rs). `set_size` ends it.
    pub(crate) rewound_boxes: crate::unlag::Slots,
}

/// The pairs a script can list at once.
const MAX_NO_COLLIDE: usize = 4096;

/// A recoverable world-model error noticed by a trace. The original engine stops for each of these;
/// keeping tinyhlds running requires delaying the matching diagnostic until the caller has its
/// console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorldNotice {
    BadModelIndex(u16),
    MissingBrush { modelindex: u16, ent: u16 },
    NonPusher(u16),
}

/// The recoverable diagnostics for one map. `pending` is consumed by the server log, while
/// `said` remembers it until the next map so a bad entity cannot print once per trace.
#[derive(Debug)]
pub(crate) struct WorldNotices {
    pending: Vec<WorldNotice>,
    said: Vec<WorldNotice>,
    limit: usize,
}

impl WorldNotices {
    fn new(max_edicts: usize) -> Self {
        // A trace can name at most one bad model and one bad movetype per active edict. Keep
        // both lists bounded even when a map repeatedly changes model indexes.
        let limit = max_edicts.max(1).saturating_mul(2);
        Self {
            pending: Vec::with_capacity(limit),
            said: Vec::with_capacity(limit),
            limit,
        }
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.said.clear();
    }

    fn contains(&self, notice: WorldNotice) -> bool {
        self.said.iter().any(|old| match (*old, notice) {
            (WorldNotice::BadModelIndex(a), WorldNotice::BadModelIndex(b)) => a == b,
            (
                WorldNotice::MissingBrush { modelindex: a, .. },
                WorldNotice::MissingBrush { modelindex: b, .. },
            ) => a == b,
            (WorldNotice::NonPusher(a), WorldNotice::NonPusher(b)) => a == b,
            _ => false,
        })
    }
}

impl Default for EdictTable {
    /// An empty table with no slots; `clear_world` sizes the tree at map load.
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl EdictTable {
    /// Empty table with `max_edicts` slots and the player slots reserved.
    pub fn new(max_clients: usize, max_edicts: usize) -> Self {
        Self {
            edicts: vec![Edict::default(); max_edicts],
            // An empty world until `clear_world` sizes the tree to the map.
            tree: AreaTree::new([0.0; 3], [0.0; 3]),
            num_edicts: max_clients + 1,
            max_edicts,
            max_clients,
            studio: StudioState::new(max_edicts),
            physents: PhysentBuffers::default(),
            world_notices: Arc::new(Mutex::new(WorldNotices::new(max_edicts))),
            no_collide: Default::default(),
            rewound_boxes: Default::default(),
        }
    }

    /// Records a recoverable trace error on its first sighting for the model index or entity in
    /// this map.
    /// A valid map never enters this branch, so its trace path neither allocates nor locks.
    pub(crate) fn note_world_notice(&self, notice: WorldNotice) {
        let mut notices = self
            .world_notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !notices.contains(notice) && notices.said.len() < notices.limit {
            notices.said.push(notice);
            notices.pending.push(notice);
        }
    }

    /// Takes the trace diagnostics accumulated since the server last printed them.
    pub(crate) fn take_world_notices(&self) -> Vec<WorldNotice> {
        std::mem::take(
            &mut self
                .world_notices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending,
        )
    }

    /// `EngineApi::set_collide`.
    pub fn set_collide(&mut self, a: u16, b: u16, collide: bool) -> bool {
        let pair = (a.min(b), a.max(b));
        if collide {
            self.no_collide.remove(&pair);
            return true;
        }
        let fits = self.no_collide.len() < MAX_NO_COLLIDE || self.no_collide.contains(&pair);
        if fits && a != b {
            self.no_collide.insert(pair);
        }
        fits
    }

    /// Whether a script set `a` and `b` to pass through each other.
    #[inline]
    pub(crate) fn passes_through(&self, a: usize, b: usize) -> bool {
        !self.no_collide.is_empty()
            && self
                .no_collide
                .contains(&(a.min(b) as u16, a.max(b) as u16))
    }

    /// Gives edict `e` the box its links use (`EngineApi::set_object_box`).
    pub fn set_object_box(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        if let Some(e) = self.edicts.get_mut(usize::from(e)) {
            e.object_box = Some([min, max]);
        }
    }

    /// unlinks every edict and builds
    /// the area tree over the world model bounds.
    pub fn clear_world(&mut self, world_mins: [f32; 3], world_maxs: [f32; 3]) {
        for idx in 0..self.edicts.len() {
            world::unlink_edict(idx, self);
        }
        self.tree = AreaTree::new(world_mins, world_maxs);
        self.world_notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset();
    }

    /// Clears a slot's fields but keeps its free state and serial. A linked edict is unlinked
    /// first, so no area list keeps the slot. The DLL-private data hooks of the original do not
    /// exist here. The original clears only `v`, so the leaf list of the slot's last entity stays
    /// until the new one is linked (de_dust2 T frame 5470, an env_explosion with headnode -1 and
    /// one leaf).
    pub fn clear(&mut self, idx: usize) {
        world::unlink_edict(idx, self);
        let e = &mut self.edicts[idx];
        *e = Edict {
            serial: e.serial,
            freetime: e.freetime,
            num_leafs: e.num_leafs,
            leafnums: e.leafnums,
            headnode: e.headnode,
            ..Edict::default()
        };
    }

    /// The edicts in use, the world not counted, and the most there can be (gpGlobals->maxEntities).
    pub fn count(&self) -> (usize, usize) {
        let used = (1..self.num_edicts).filter(|&i| !self.edicts[i].free);
        (used.count(), self.max_edicts)
    }

    /// Finds a free slot, or uses a new one at the end. A freed slot is reused only after two
    /// seconds of server time or half a second since it was freed, as the original does. A full
    /// table is an error here, for which the caller prints the text and makes no entity; the
    /// original stops the server.
    pub fn alloc(&mut self, time: f64) -> Result<usize, OutOfEdicts> {
        let mut i = self.max_clients + 1;
        while i < self.num_edicts {
            let e = &self.edicts[i];
            if e.free && (e.freetime <= 2.0 || time - f64::from(e.freetime) >= 0.5) {
                self.clear(i);
                return Ok(i);
            }
            i += 1;
        }
        if i >= self.max_edicts {
            return Err(OutOfEdicts);
        }
        self.num_edicts += 1;
        self.clear(i);
        Ok(i)
    }

    /// Frees a slot and bumps its serial. The edict is unlinked first, so a freed slot is in no
    /// area list (ED_Free_internal calls SV_UnlinkEdict). Freeing a free slot does nothing.
    pub fn free(&mut self, idx: usize, time: f64) {
        world::unlink_edict(idx, self);
        if !self.no_collide.is_empty() {
            self.no_collide
                .retain(|&(a, b)| usize::from(a) != idx && usize::from(b) != idx);
        }
        let e = &mut self.edicts[idx];
        if e.free {
            return;
        }
        e.serial = e.serial.wrapping_add(1);
        e.freetime = time as f32;
        e.free = true;
        e.v.flags = 0;
        e.v.model.clear();
        e.v.takedamage = 0;
        e.v.modelindex = 0;
        e.v.colormap = 0;
        e.v.skin = 0;
        e.v.frame = 0.0;
        e.v.scale = 0.0;
        e.v.gravity = 0.0;
        e.v.nextthink = -1.0;
        e.v.solid = 0;
        e.v.origin = [0.0; 3];
        e.v.angles = [0.0; 3];
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackwardsBounds;

/// The SV_LinkEdict call at the end of that function is left out: the caller
/// links the edict once the change is made (`world::link_edict`). The caller
/// receives backwards bounds instead of this helper running Host_Error.
/// Map-loading callers return that result to the existing failed-level-change
/// path. On an original dedicated server, Host_Error falls through to Sys_Error and exits
/// the process; the running server prints the text and leaves the edict as it was.
pub fn set_min_max_size(
    v: &mut EntVars,
    min: [f32; 3],
    max: [f32; 3],
) -> Result<(), BackwardsBounds> {
    if min.iter().zip(max).any(|(min, max)| min > &max) {
        return Err(BackwardsBounds);
    }
    v.mins = min;
    v.maxs = max;
    v.size = std::array::from_fn(|i| max[i] - min[i]);
    Ok(())
}

/// The absolute box is the origin plus mins and maxs, grown by one unit each
/// way. A rotated brush model uses a box of its largest extent instead. The
/// published build rounds each side once, after the last step.
pub fn set_object_collision_box(v: &mut EntVars, object_box: Option<[[f32; 3]; 2]>) {
    if let Some([min, max]) = object_box {
        v.absmin = std::array::from_fn(|i| v.origin[i] + min[i]);
        v.absmax = std::array::from_fn(|i| v.origin[i] + max[i]);
        return;
    }
    let (mut mins, mut maxs) = (v.mins, v.maxs);
    if v.solid == SOLID_BSP && v.angles.iter().any(|&a| a != 0.0) {
        let max = mins.iter().chain(&maxs).fold(0.0, |m, x| x.abs().max(m));
        (mins, maxs) = ([-max; 3], [max; 3]);
    }
    let side =
        |i: usize, edge: f32, grow: f64| (f64::from(v.origin[i]) + f64::from(edge) + grow) as f32;
    v.absmin = std::array::from_fn(|i| side(i, mins[i], -1.0));
    v.absmax = std::array::from_fn(|i| side(i, maxs[i], 1.0));
}

/// The first in-use edict after `start` whose `field` equals `value`. The search runs from `start +
/// 1` (edict 0 when None) up to `num_edicts`. Free slots and empty fields never match, as the
/// original `string_t` 0 is skipped.
pub fn find_by_string(
    edicts: &EdictTable,
    start: Option<u16>,
    field: EntField,
    value: &str,
) -> Option<u16> {
    let first = start.map_or(1, |s| usize::from(s) + 1);
    (first..edicts.num_edicts).find_map(|e| {
        let x = edicts.edicts.get(e)?;
        let text = x.v.string_field(field);
        (!x.free && !text.is_empty() && text == value).then_some(e as u16)
    })
}

/// PF_Find_Entity_In_Sphere. Walks in-use edicts with a class after `start`, and returns the first
/// whose absolute box is within `radius` of `org`. The distance is from `org` to the nearest point
/// of the box, per axis. An inactive client slot is skipped, just as it is by the engine.
pub fn find_in_sphere(
    edicts: &EdictTable,
    is_active_client: impl Fn(usize) -> bool,
    start: Option<u16>,
    org: [f32; 3],
    radius: f32,
) -> Option<u16> {
    entities_in_sphere(edicts, is_active_client, start, org, radius).next()
}

/// All that [`find_in_sphere`] finds, one after the other.
pub fn entities_in_sphere<'a>(
    edicts: &'a EdictTable,
    is_active_client: impl Fn(usize) -> bool + 'a,
    start: Option<u16>,
    org: [f32; 3],
    radius: f32,
) -> impl Iterator<Item = u16> + 'a {
    let first = start
        .map_or(1, |s| usize::from(s) + 1)
        .min(edicts.num_edicts);
    let end = edicts.num_edicts.min(edicts.edicts.len()).max(first);
    // The engine adds these up unrounded, on the x87 stack.
    let r2 = f64::from(radius) * f64::from(radius);
    let near = move |v: &EntVars| {
        let dist2: f64 = (0..3)
            .map(|j| {
                let [at, min, max] = [org[j], v.absmin[j], v.absmax[j]].map(f64::from);
                let d = if at >= min {
                    if at <= max {
                        0.0
                    } else {
                        at - max
                    }
                } else {
                    at - min
                };
                d * d
            })
            .sum();
        dist2 <= r2
    };
    // A box that is past the radius on one axis is left out by a compare, as nearly all are.
    // The bounds lie further out than any rounding here, and a NaN is left to the sum.
    let reach = |at: f32| radius.abs() + (at.abs() + radius.abs()) * 1.0e-6;
    let low = org.map(|at| (at - reach(at)).next_down());
    let high = org.map(|at| (at + reach(at)).next_up());
    let far = move |v: &EntVars| {
        (0..3).fold(false, |far, j| {
            far | (v.absmin[j] > high[j]) | (v.absmax[j] < low[j])
        })
    };
    (first..end).filter_map(move |e| {
        let x = &edicts.edicts[e];
        let found = !far(&x.v)
            && near(&x.v)
            && !x.free
            && !x.v.classname.is_empty()
            && (e > edicts.max_clients || is_active_client(e - 1));
        found.then_some(e as u16)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> EdictTable {
        // 2 player slots, room for 6 entities.
        EdictTable::new(2, 6)
    }

    /// PF_find_Shared order: two edicts with one targetname are found in edict order,
    /// each search starts after the last hit, and a freed edict is skipped.
    #[test]
    fn find_by_string_walks_edicts_in_order_from_after_the_start() {
        let mut t = table();
        let a = t.alloc(1.0).expect("slot 3");
        let b = t.alloc(1.0).expect("slot 4");
        let c = t.alloc(1.0).expect("slot 5");
        t.edicts[a].v.targetname = "door".into();
        t.edicts[b].v.targetname = "other".into();
        t.edicts[c].v.targetname = "door".into();
        let first = find_by_string(&t, None, EntField::TargetName, "door");
        assert_eq!(first, Some(3));
        assert_eq!(
            find_by_string(&t, first, EntField::TargetName, "door"),
            Some(5)
        );
        assert_eq!(
            find_by_string(&t, Some(5), EntField::TargetName, "door"),
            None
        );
        t.free(c, 1.0);
        assert_eq!(
            find_by_string(&t, Some(3), EntField::TargetName, "door"),
            None
        );
        assert_eq!(find_by_string(&t, None, EntField::TargetName, ""), None);
    }

    #[test]
    fn new_entities_take_the_slots_after_the_players() {
        let mut t = table();
        assert_eq!(t.alloc(1.0), Ok(3));
        assert_eq!(t.alloc(1.0), Ok(4));
        assert_eq!(t.num_edicts, 5);
    }

    #[test]
    fn a_freed_slot_waits_two_seconds_then_half_a_second() {
        let mut t = table();
        let a = t.alloc(1.0).unwrap();
        t.free(a, 1.0);
        // Freed at time 1.0: reused at once while freetime <= 2.0.
        assert_eq!(t.alloc(1.0), Ok(a));
        t.free(a, 10.0);
        // Freed at 10.0: not reusable within half a second.
        assert_eq!(t.alloc(10.2), Ok(a + 1));
        assert_eq!(t.alloc(10.6), Ok(a));
    }

    #[test]
    fn free_clears_the_original_fields_and_keeps_the_rest() {
        let mut t = table();
        let i = t.alloc(10.0).unwrap();
        let v = &mut t.edicts[i].v;
        v.model = "models/w_c4.mdl".into();
        v.takedamage = 1;
        v.colormap = 2;
        v.skin = 3;
        v.frame = 4.0;
        v.scale = 5.0;
        v.gravity = 0.5;
        v.nextthink = 11.0;
        v.velocity = [1.0, 2.0, 3.0];
        v.basevelocity = [4.0, 5.0, 6.0];
        t.free(i, 10.0);
        let v = &t.edicts[i].v;
        assert!(v.model.is_empty());
        assert_eq!((v.frame, v.scale, v.gravity), (0.0, 0.0, 0.0));
        assert_eq!((v.takedamage, v.colormap, v.skin), (0, 0, 0));
        assert_eq!(v.nextthink, -1.0);
        assert_eq!(v.velocity, [1.0, 2.0, 3.0]);
        assert_eq!(v.basevelocity, [4.0, 5.0, 6.0]);
    }

    /// ED_ClearEdict clears only `v`: a reused slot keeps the leaf list of its last entity until
    /// the new one is linked.
    #[test]
    fn a_reused_slot_keeps_the_leaf_list_until_it_is_linked() {
        let mut t = table();
        let i = t.alloc(10.0).unwrap();
        t.edicts[i].num_leafs = 1;
        t.edicts[i].leafnums[0] = 7;
        t.edicts[i].headnode = -1;
        t.edicts[i].v.classname = "env_spark".into();
        t.free(i, 10.0);
        assert_eq!(t.alloc(10.6), Ok(i));
        let e = &t.edicts[i];
        assert_eq!((e.num_leafs, e.leafnums[0], e.headnode), (1, 7, -1));
        assert!(e.v.classname.is_empty());
        assert!(!e.free);
    }

    #[test]
    fn free_bumps_the_serial_and_ignores_a_free_slot() {
        let mut t = table();
        let a = t.alloc(5.0).unwrap();
        t.free(a, 5.0);
        let serial = t.edicts[a].serial;
        t.free(a, 6.0);
        assert_eq!(t.edicts[a].serial, serial);
        assert_eq!(t.edicts[a].freetime, 5.0);
    }

    #[test]
    fn backwards_bounds_are_a_host_error() {
        let mut v = EntVars::default();
        assert_eq!(
            set_min_max_size(&mut v, [1.0, 0.0, 0.0], [0.0, 1.0, 1.0]),
            Err(BackwardsBounds)
        );
    }

    #[test]
    fn a_full_table_is_an_error_not_a_panic() {
        let mut t = table();
        for _ in 0..3 {
            t.alloc(0.0).unwrap();
        }
        assert_eq!(t.alloc(0.0), Err(OutOfEdicts));
    }

    /// The quick look at the axes leaves out nothing that the sum of the distances finds.
    #[test]
    fn a_sphere_finds_what_the_distances_say() {
        let mut seed = 7_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            match seed >> 24 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => -0.0,
                3 => 1.0e30,
                _ => ((seed >> 12) % 4096) as f32 / 8.0 - 256.0,
            }
        };
        let mut t = table();
        t.edicts.truncate(1);
        for _ in 0..400 {
            let mut e = Edict::default();
            e.v.classname = "x".into();
            e.v.absmin = [next(), next(), next()];
            let min = e.v.absmin;
            e.v.absmax = min.map(|x| x + 8.0);
            t.edicts.push(e);
        }
        t.num_edicts = t.edicts.len();
        let mut hits = 0;
        for _ in 0..400 {
            let (org, radius) = ([next(), next(), next()], next());
            // A radius that ends on the face of a box, or next to it.
            let edge = (t.edicts[5].v.absmin[0] - org[0]).abs();
            for radius in [radius, edge, edge.next_up(), edge.next_down()] {
                let wanted: Vec<u16> = (1..t.num_edicts)
                    .filter(|&e| {
                        let v = &t.edicts[e].v;
                        let mut sum = 0.0;
                        for j in 0..3 {
                            let at = f64::from(org[j]);
                            let (min, max) = (f64::from(v.absmin[j]), f64::from(v.absmax[j]));
                            let d = if at >= min && at <= max {
                                0.0
                            } else if at >= min {
                                at - max
                            } else {
                                at - min
                            };
                            sum += d * d;
                        }
                        sum <= f64::from(radius) * f64::from(radius)
                    })
                    .map(|e| e as u16)
                    .collect();
                hits += wanted.len();
                let found: Vec<u16> = entities_in_sphere(&t, |_| true, None, org, radius).collect();
                assert_eq!(found, wanted, "{org:?} {radius}");
            }
        }
        assert!(hits > 1000, "{hits}");
    }

    #[test]
    fn find_in_sphere_skips_an_inactive_client() {
        let mut t = table();
        t.edicts[1].v.classname = "player".into();
        t.edicts[1].v.absmin = [-1.0; 3];
        t.edicts[1].v.absmax = [1.0; 3];
        let entity = t.alloc(1.0).unwrap();
        t.edicts[entity].v.classname = "info_target".into();
        t.edicts[entity].v.absmin = [-1.0; 3];
        t.edicts[entity].v.absmax = [1.0; 3];
        assert_eq!(
            find_in_sphere(&t, |_| false, None, [0.0; 3], 2.0),
            Some(entity as u16)
        );
    }

    /// The engine adds the squares up unrounded: this box is outside by less than an f32 can tell.
    #[test]
    fn the_edge_of_the_sphere_is_not_rounded() {
        let mut t = table();
        let entity = t.alloc(1.0).unwrap();
        let at = [70.15464, 177.11507, 293.61298];
        t.edicts[entity].v.classname = "info_target".into();
        t.edicts[entity].v.absmin = at;
        t.edicts[entity].v.absmax = at;
        assert_eq!(find_in_sphere(&t, |_| true, None, [0.0; 3], 350.0), None);
        let found = find_in_sphere(&t, |_| true, None, [0.0; 3], 350.01);
        assert_eq!(found, Some(entity as u16));
    }
}
