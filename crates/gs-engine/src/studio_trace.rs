//! Studio models in the collision world: the hitbox hulls a trace tests, the
//! cache they are kept in, the pose a client is traced in, and the sphere test
//! that lets a line skip a client it misses.
//!
//! The models are loaded once per map (`StudioState::set_models`), and the blend
//! record of each client comes from the game (`StudioState::set_blend`). The
//! trace reads both through `EdictTable`, so no trace signature changes.
//!
//! Tinyhlds runs Counter-Strike only, so the shield skip (SV_StudioSkipsShield)
//! is `gamestate == 1` alone. The trace calls never set FTRACE_SIMPLEBOX, so
//! a zero-size trace always takes the complex hulls.

use std::ops::{Add, Mul, Sub};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gs_bsp::x87::F80;
use gs_hooks::surface::{CvarRef, EntVars, PlayerBlend};
use gs_studio::{player_blend, Drawn, Hull, Model, Pose, Stance};

use crate::cvars::Cvars;
use crate::edict::{Edict, EdictTable, FL_CLIENT};
use crate::world::WorldTrace;

mod drawn;
pub(crate) use drawn::View;

/// STUDIO_CACHE_SIZE: the cache keeps this many hull sets.
pub const STUDIO_CACHE_SIZE: usize = 16;
/// MAXSTUDIOBONES: the cache flushes when a new set would pass this many hulls in all
/// (R_AddToStudioCache).
const MAXSTUDIOBONES: usize = 128;
/// `STUDIO_TRACE_HITBOX`: the model is always traced by its hitboxes.
const STUDIO_TRACE_HITBOX: i32 = 0x200;
/// The controller value a client's trace pose uses (SV_StudioPlayerTracePose).
const CENTRED_CONTROLLER: u8 = 0x7F;

/// The inputs R_CheckStudioCache compares. The player's blend record is not one of them, as in the
/// original, where the yaw and gait reach the bones through the edict and not through the key; a
/// record change that moves none of these keeps the cached hulls. A pose as a client draws it
/// (`sv_drawn_hitboxes`) has them in its key.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CacheKey {
    model: u16,
    frame: f32,
    sequence: i32,
    angles: [f32; 3],
    origin: [f32; 3],
    size: [f32; 3],
    controller: [u8; 4],
    blending: [u8; 2],
    drawn: Option<([f32; 2], i32, Option<f32>, Drawn)>,
}

impl CacheKey {
    fn new(model: u16, pose: &Pose, size: [f32; 3]) -> Self {
        Self {
            model,
            frame: pose.frame,
            sequence: pose.sequence,
            angles: pose.angles,
            origin: pose.origin,
            size,
            controller: pose.controller,
            blending: pose.blending,
            drawn: pose
                .drawn
                .map(|d| ([pose.yaw, pose.pitch], pose.gaitsequence, pose.gaityaw, d)),
        }
    }
}

/// One cached hull set: its key and its span in `HullCache::hulls`.
#[derive(Debug, Clone, Copy)]
struct CacheEntry {
    key: CacheKey,
    start: usize,
    len: usize,
}

/// The studio hull cache: a ring of `STUDIO_CACHE_SIZE` entries over one flat hull store, with the
/// scratch buffer the hull build writes to.
#[derive(Debug, Default, Clone)]
struct HullCache {
    entries: [Option<CacheEntry>; STUDIO_CACHE_SIZE],
    current: usize,
    hulls: Vec<Hull>,
    scratch: Vec<Hull>,
    /// The last stance of each entity with the precache slot of its model. The C has no such
    /// store: it only saves work, and no result depends on it.
    stances: Vec<(u16, Stance)>,
}

impl HullCache {
    /// The stance of entity `num`, a new one when its last was of another model.
    fn stance(&mut self, num: usize, model: u16) -> &mut Stance {
        if self.stances.len() <= num {
            self.stances.resize_with(num + 1, Default::default);
        }
        let (of, stance) = &mut self.stances[num];
        if *of != model {
            (*of, *stance) = (model, Stance::default());
        }
        stance
    }

    /// R_CheckStudioCache: the newest entry first, so a repeat of the last
    /// trace finds its hulls at once.
    fn find(&self, key: &CacheKey) -> Option<(usize, usize)> {
        (0..STUDIO_CACHE_SIZE).find_map(|i| {
            let idx = (self.current + STUDIO_CACHE_SIZE - i) % STUDIO_CACHE_SIZE;
            self.entries[idx]
                .filter(|e| e.key == *key)
                .map(|e| (e.start, e.len))
        })
    }

    fn flush(&mut self) {
        self.entries = [None; STUDIO_CACHE_SIZE];
        self.current = 0;
        self.hulls.clear();
    }
}

/// The studio state the engine keeps beside the edicts: the loaded models by
/// precache slot, each client's blend record, the cvars the trace reads, and
/// the hull cache.
#[derive(Debug)]
pub struct StudioState {
    models: Vec<Option<Arc<Model>>>,
    /// Studio headers whose version is not 10. `Mod_LoadStudioModel_internal` replaces those
    /// headers with a 244-byte empty one, so complex traces have zero hitbox hulls.
    empty_models: Vec<bool>,
    /// Whether the model in each precache slot is a sprite.
    sprites: Vec<bool>,
    blends: Vec<PlayerBlend>,
    /// sv_clienttrace as last synced from the cvars.
    client_trace: f32,
    /// r_cachestudio != 0 as last synced from the cvars.
    cache_on: bool,
    cache: Mutex<HullCache>,
    pictures: drawn::Pictures,
    /// SV_StudioSetupBones's chain, shared with the server's `EngineHooks`.
    pub(crate) setup_bones: BonesChain,
}

/// SV_StudioSetupBones's chain. A clone is the same chain.
#[derive(Clone, Default)]
pub struct BonesChain(Arc<Mutex<gs_hooks::studio::setup_bones::Chain<()>>>);

impl BonesChain {
    /// The chain, to add handlers to.
    pub fn lock(&self) -> MutexGuard<'_, gs_hooks::studio::setup_bones::Chain<()>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for BonesChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BonesChain")
    }
}

impl Clone for StudioState {
    fn clone(&self) -> Self {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        Self {
            models: self.models.clone(),
            empty_models: self.empty_models.clone(),
            sprites: self.sprites.clone(),
            blends: self.blends.clone(),
            client_trace: self.client_trace,
            cache_on: self.cache_on,
            cache: Mutex::new(cache.clone()),
            pictures: self.pictures.clone(),
            setup_bones: self.setup_bones.clone(),
        }
    }
}

impl StudioState {
    /// No models, and a blend record for each of `max_edicts` slots.
    /// sv_clienttrace and r_cachestudio default to 1, as their registrations do.
    pub fn new(max_edicts: usize) -> Self {
        Self {
            models: Vec::new(),
            empty_models: Vec::new(),
            sprites: Vec::new(),
            blends: vec![PlayerBlend::default(); max_edicts],
            client_trace: 1.0,
            cache_on: true,
            cache: Mutex::new(HullCache::default()),
            pictures: drawn::Pictures::default(),
            setup_bones: BonesChain::default(),
        }
    }

    /// Puts `model` in precache slot `index`, which had none.
    pub fn set_model(&mut self, index: usize, model: Arc<Model>) {
        if self.models.len() <= index {
            self.models.resize(index + 1, None);
        }
        self.models[index] = Some(model);
        if self.empty_models.len() <= index {
            self.empty_models.resize(index + 1, false);
        }
        self.empty_models[index] = false;
    }

    /// Stores the empty studio header that the original engine makes for a studio version other
    /// than 10.
    pub fn set_empty_model(&mut self, index: usize) {
        if self.empty_models.len() <= index {
            self.empty_models.resize(index + 1, false);
        }
        self.empty_models[index] = true;
    }

    fn is_empty_model(&self, index: u16) -> bool {
        self.empty_models
            .get(usize::from(index))
            .copied()
            .unwrap_or(false)
    }

    /// Marks the model in precache slot `index` as a sprite.
    pub fn set_sprite(&mut self, index: usize) {
        if self.sprites.len() <= index {
            self.sprites.resize(index + 1, false);
        }
        self.sprites[index] = true;
    }

    /// Whether the model in precache slot `index` is a sprite.
    pub fn is_sprite(&self, index: usize) -> bool {
        self.sprites.get(index).copied().unwrap_or_default()
    }

    /// The studio model in precache slot `index`. The original stops the server for a brush model.
    /// Here there is no model.
    pub fn model(&self, index: u16) -> Option<&Arc<Model>> {
        self.models.get(usize::from(index))?.as_ref()
    }

    /// The blend record of edict `ent`, zero for a slot with none.
    pub fn blend(&self, ent: u16) -> PlayerBlend {
        self.blends
            .get(usize::from(ent))
            .copied()
            .unwrap_or_default()
    }

    /// Stores the blend record of edict `ent`.
    pub fn set_blend(&mut self, ent: u16, blend: PlayerBlend) {
        if let Some(slot) = self.blends.get_mut(usize::from(ent)) {
            *slot = blend;
        }
    }

    /// Reads sv_clienttrace, r_cachestudio and sv_drawn_hitboxes into the trace state. The engine
    /// calls it wherever a game call may have changed them.
    pub fn sync_cvars(&mut self, cvars: &Cvars) {
        self.client_trace = cvars.float(CvarRef::Name("sv_clienttrace"));
        self.cache_on = cvars.float(CvarRef::Name("r_cachestudio")) != 0.0;
        self.pictures.on = cvars.float(CvarRef::Name("sv_drawn_hitboxes")) != 0.0;
    }
}

/// Returns the size the hulls are built with, or None when the trace takes the
/// entity's box instead.
fn hull_size(
    studio: &StudioState,
    ent: &Edict,
    mins: [f32; 3],
    maxs: [f32; 3],
    model_flags: i32,
) -> Option<[f32; 3]> {
    let mut size = [0, 1, 2].map(|i| maxs[i] - mins[i]);
    let mut factor = 0.5f32;
    let mut complex = false;
    if size == [0.0; 3] {
        // No FTRACE_SIMPLEBOX: the zero-size trace is complex.
        complex = true;
        if ent.v.flags & FL_CLIENT != 0 {
            if studio.client_trace == 0.0 {
                complex = false;
            } else {
                size = [1.0; 3];
                factor = studio.client_trace * 0.5;
            }
        }
    }
    // FL_ONGROUND in the model's header flags also selects the hulls.
    let model_hulls = (model_flags as u32) & crate::edict::FL_ONGROUND != 0;
    (model_hulls || complex).then(|| size.map(|s| s * factor))
}

/// The pose of an entity that is not a player, at `origin`: its own angles, controller and
/// blending, with what GetPlayerYaw, GetPlayerPitch and GetPlayerGaitsequence return for it.
fn own_pose(v: &EntVars, origin: [f32; 3]) -> Pose {
    Pose {
        frame: v.frame,
        sequence: v.sequence,
        angles: v.angles,
        origin,
        controller: v.controller,
        blending: v.blending,
        yaw: 0.0,
        pitch: 0.0,
        gaitsequence: 1,
        gaityaw: None,
        drawn: None,
    }
}

/// The pose a trace poses the entity in. A client (SV_StudioPlayerTracePose) sends its own
/// angles[0] through `player_blend`: the rest of that pitch stays in the root angles, the blend is
/// the low byte of `blend`, and the controllers sit at 0x7F. Its nine-way yaw, pitch and gait and
/// its gait yaw come from the game's blend record. Other entities use their own angles, controller
/// and blending, with what those functions return for an entity that is not a player. None when a
/// client's sequence is not in the model. `sv_drawn_hitboxes` poses a client as it is drawn.
fn trace_pose(studio: &StudioState, num: usize, ent: &Edict, model: &Model) -> Option<Pose> {
    let v = &ent.v;
    let pose = own_pose(v, v.origin);
    // Only a player is turned to the gait yaw.
    if v.flags & FL_CLIENT == 0 {
        return Some(pose);
    }
    if let Some(shown) = studio.shown_pose(num, v.origin) {
        return Some(shown);
    }
    let seq = model.sequences().get(usize::try_from(v.sequence).ok()?)?;
    let record = studio.blend(num as u16);
    let (blend, pitch) = player_blend(seq, v.angles[0]);
    let pose = Pose {
        angles: [pitch, v.angles[1], v.angles[2]],
        controller: [CENTRED_CONTROLLER; 4],
        blending: [blend as u8, 0],
        yaw: record.yaw,
        pitch: record.pitch,
        gaitsequence: record.gaitsequence,
        gaityaw: Some(record.gaityaw),
        ..pose
    };
    Some(if studio.draws() {
        StudioState::walking_pose(pose, &record)
    } else {
        pose
    })
}

/// The hull set of entity `num` for `pose`, from the cache when it holds one (R_StudioHull).
/// None when the model cannot be posed.
#[allow(clippy::too_many_arguments)]
fn studio_hulls<'c>(
    cache: &'c mut HullCache,
    on: bool,
    num: usize,
    key: CacheKey,
    model: &Model,
    pose: &Pose,
    skip_shield: bool,
    chain: &BonesChain,
) -> Option<&'c [Hull]> {
    if on {
        if let Some((start, len)) = cache.find(&key) {
            return Some(&cache.hulls[start..start + len]);
        }
    }
    let mut hulls = std::mem::take(&mut cache.scratch);
    let stance = cache.stance(num, key.model);
    let posed = setup_bones(chain, num, key.model, pose, |pose| {
        model.hitboxes_into(pose, key.size, skip_shield, stance, &mut hulls)
    });
    cache.scratch = hulls;
    posed?.ok()?;
    if !on {
        return Some(&cache.scratch);
    }
    let len = cache.scratch.len();
    // R_AddToStudioCache: make room first, so the new set is never split.
    if cache.hulls.len() + len >= MAXSTUDIOBONES {
        cache.flush();
    }
    let start = cache.hulls.len();
    cache.hulls.extend_from_slice(&cache.scratch);
    cache.current = (cache.current + 1) % STUDIO_CACHE_SIZE;
    cache.entries[cache.current] = Some(CacheEntry { key, start, len });
    Some(&cache.hulls[start..start + len])
}

/// Runs `pose_bones` inside SV_StudioSetupBones's chain. None when a handler blocked it.
fn setup_bones<T>(
    chain: &BonesChain,
    num: usize,
    slot: u16,
    pose: &Pose,
    pose_bones: impl FnOnce(&Pose) -> T,
) -> Option<T> {
    let chain = chain.lock();
    if chain.is_empty() {
        return Some(pose_bones(pose));
    }
    let mut posed = None;
    chain.dispatch(
        &mut (),
        i32::from(slot),
        pose.frame,
        pose.sequence,
        pose.angles,
        pose.origin,
        &pose.controller,
        &pose.blending,
        // Every bone.
        -1,
        num as u16,
        |_, _, frame, sequence, angles, origin, controller, blending, _, _| {
            posed = Some(pose_bones(&Pose {
                frame,
                sequence,
                angles,
                origin,
                controller: controller.try_into().unwrap_or(pose.controller),
                blending: blending.try_into().unwrap_or(pose.blending),
                ..*pose
            }));
        },
    );
    posed
}

/// The bone transforms of entity `num` in the pose a trace gives it, with its model.
pub(crate) fn bone_matrices(
    table: &EdictTable,
    num: usize,
) -> Option<(Vec<gs_studio::BoneMatrix>, Arc<Model>)> {
    let ent = table.edicts.get(num).filter(|e| !e.free)?;
    let slot = ent.v.modelindex;
    let model = table.studio.model(slot)?;
    let pose = trace_pose(&table.studio, num, ent, model)?;
    let mut bones = Vec::new();
    setup_bones(&table.studio.setup_bones, num, slot, &pose, |pose| {
        model.bone_transforms_into(pose, &mut bones)
    })?
    .ok()?;
    Some((bones, Arc::clone(model)))
}

/// The loop of SV_SingleClipMoveToEntity over the hulls of a studio model: the nearest hit wins,
/// and the hitgroup is the group of the last hull that won. A single hull sets no hitgroup.
fn trace_hulls(hulls: &[Hull], start: [f32; 3], end: [f32; 3]) -> WorldTrace {
    let mut trace = WorldTrace {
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
    };
    let mut last = 0;
    for (i, hull) in hulls.iter().enumerate() {
        // A box the line stays clear of wins only as the first.
        let hitbox = match hull.trace_near(start, end) {
            Some(hitbox) => WorldTrace::from(hitbox),
            None if i == 0 => WorldTrace::from(hull.trace(start, end)),
            None => continue,
        };
        if i == 0 || hitbox.all_solid || hitbox.start_solid || hitbox.fraction < trace.fraction {
            let keep_start_solid = trace.start_solid;
            trace = hitbox;
            if keep_start_solid {
                trace.start_solid = true;
            }
            last = i;
        }
    }
    if hulls.len() > 1 {
        trace.hitgroup = hulls.get(last).map_or(0, |h| h.group);
    }
    trace
}

/// The trace of a studio entity through its hitbox hulls (SV_HullForStudioModel
/// with SV_SingleClipMoveToEntity). None when the entity traces as its box:
/// the model is not loaded, the hull choice says box, or the pose is refused.
pub(crate) fn trace_studio(
    edicts: &EdictTable,
    num: usize,
    start: [f32; 3],
    end: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
) -> Option<WorldTrace> {
    let studio = &edicts.studio;
    let ent = &edicts.edicts[num];
    if studio.is_empty_model(ent.v.modelindex) {
        hull_size(studio, ent, mins, maxs, 0)?;
        return Some(WorldTrace {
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
        });
    }
    let model = studio.model(ent.v.modelindex)?;
    let size = hull_size(studio, ent, mins, maxs, model.flags())?;
    let pose = trace_pose(studio, num, ent, model)?;
    let key = CacheKey::new(ent.v.modelindex, &pose, size);
    let mut cache = studio.cache.lock().unwrap_or_else(PoisonError::into_inner);
    let hulls = studio_hulls(
        &mut cache,
        studio.cache_on,
        num,
        key,
        model,
        &pose,
        ent.v.gamestate == 1,
        &studio.setup_bones,
    )?;
    let mut trace = trace_hulls(hulls, start, end);
    if trace.fraction < 1.0 || trace.start_solid {
        trace.ent = Some(num as u16);
    }
    Some(trace)
}

/// The hitboxes of an entity that the player movement traces by them, for a player of any
/// size. The entity is posed as it is, also a client.
pub(crate) struct PhysentHulls<'a> {
    cache: MutexGuard<'a, HullCache>,
    cache_on: bool,
    num: usize,
    slot: u16,
    model: &'a Model,
    pose: Pose,
    setup_bones: &'a BonesChain,
}

impl<'a> PhysentHulls<'a> {
    /// Those of edict `num` at `origin`, or None when its model is not a studio model with
    /// STUDIO_TRACE_HITBOX.
    pub(crate) fn of(edicts: &'a EdictTable, num: usize, origin: [f32; 3]) -> Option<Self> {
        let studio = &edicts.studio;
        let v = &edicts.edicts[num].v;
        let model = studio.model(v.modelindex)?;
        if model.flags() & STUDIO_TRACE_HITBOX == 0 {
            return None;
        }
        Some(Self {
            cache: studio.cache.lock().unwrap_or_else(PoisonError::into_inner),
            cache_on: studio.cache_on,
            num,
            slot: v.modelindex,
            model,
            pose: own_pose(v, origin),
            setup_bones: &studio.setup_bones,
        })
    }

    /// Appends the hulls for a player of half the size `size`. None when the model cannot
    /// be posed.
    pub(crate) fn append(&mut self, size: [f32; 3], out: &mut Vec<Hull>) -> Option<()> {
        let key = CacheKey::new(self.slot, &self.pose, size);
        let hulls = studio_hulls(
            &mut self.cache,
            self.cache_on,
            self.num,
            key,
            self.model,
            &self.pose,
            false,
            self.setup_bones,
        )?;
        out.extend_from_slice(hulls);
        Some(())
    }
}

/// Whether the line from `line_pt` along `line_dir` meets the sphere at `center` that the
/// corner `max_dim` of a box is on. The x87 unit rounds nothing on the way; only for a line
/// that grazes the sphere does `f64` not tell the same.
fn does_sphere_intersect(
    center: [f32; 3],
    max_dim: [f32; 3],
    line_pt: [f32; 3],
    line_dir: [f32; 3],
) -> bool {
    let (b_sq, ca) = sphere_terms::<f64>(center, max_dim, line_pt, line_dir);
    let inside_sqr = b_sq - ca;
    if (inside_sqr - 0.000001).abs() > b_sq * 1e-12 {
        return inside_sqr > 0.000001;
    }
    let (b_sq, ca) = sphere_terms::<F80>(center, max_dim, line_pt, line_dir);
    b_sq - ca > F80::from(0.000001)
}

/// `b * b` and `c * a * 4` of DoesSphereIntersect.
fn sphere_terms<T>(
    center: [f32; 3],
    max_dim: [f32; 3],
    line_pt: [f32; 3],
    line_dir: [f32; 3],
) -> (T, T)
where
    T: Copy + From<f32> + Add<Output = T> + Sub<Output = T> + Mul<Output = T>,
{
    let [d0, d1, d2] = line_dir.map(T::from);
    let [m0, m1, m2] = max_dim.map(T::from);
    let [p0, p1, p2] = [0, 1, 2].map(|i| T::from(line_pt[i]) - T::from(center[i]));
    let a = d0 * d0 + d1 * d1 + d2 * d2;
    let b = p2 * d2 + p1 * d1 + p0 * d0;
    let b = b + b;
    let c = p2 * p2 + p1 * p1 + p0 * p0 - (m0 * m0 + m1 * m1 + m2 * m2);
    (b * b, c * a * T::from(4.0))
}

/// The sphere of a client's sequence bounds, centred on its origin. Only clients
/// are tested; a missing model or sequence is not skipped.
pub(crate) fn sphere_hit(edicts: &EdictTable, num: usize, start: [f32; 3], end: [f32; 3]) -> bool {
    let ent = &edicts.edicts[num];
    if ent.v.flags & FL_CLIENT == 0 {
        return true;
    }
    let Some(model) = edicts.studio.model(ent.v.modelindex) else {
        return true;
    };
    let corner = |sequence: i32| {
        let seq = model.sequences().get(usize::try_from(sequence).ok()?)?;
        Some([0, 1, 2].map(|i| seq.bbmax[i].abs().max(seq.bbmin[i].abs())))
    };
    let shown = edicts.studio.shown_pose(num, ent.v.origin);
    let Some(mut max_dim) = corner(shown.map_or(ent.v.sequence, |pose| pose.sequence)) else {
        return true;
    };
    // Two sequences that blend are inside the larger of both.
    let last = shown.and_then(|pose| pose.drawn?.last);
    if let Some(other) = last.and_then(|last| corner(last.sequence)) {
        max_dim = [0, 1, 2].map(|i| max_dim[i].max(other[i]));
    }
    let dir = [0, 1, 2].map(|i| end[i] - start[i]);
    does_sphere_intersect(ent.v.origin, max_dim, start, dir)
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edict::FL_ONGROUND;
    use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
    use gs_studio::{Model, SeqDesc};

    /// A player-like model: one root bone, a head box (group 1) above a chest box
    /// (group 2). Sequence 0 has `numblends` blends and a pitch blend range ending
    /// at `blend_end`; bone 0's X track in blend 0 is `x`, if given.
    fn player_model(flags: i32, numblends: i32, blend_end: f32, x: Option<i16>) -> Model {
        let mut b = ModelBuilder::new()
            .bone("root", None)
            .hitbox(HitboxSpec {
                bone: 0,
                group: 1,
                bbmin: [-4.0, -4.0, 20.0],
                bbmax: [4.0, 4.0, 30.0],
            })
            .hitbox(HitboxSpec {
                bone: 0,
                group: 2,
                bbmin: [-8.0, -8.0, 0.0],
                bbmax: [8.0, 8.0, 15.0],
            })
            .sequence(SeqDesc {
                numframes: 1,
                numblends,
                blendstart: [0.0, 0.0],
                blendend: [blend_end, 0.0],
                bbmin: [-16.0, -16.0, -36.0],
                bbmax: [16.0, 16.0, 36.0],
                ..SeqDesc::default()
            })
            .flags(flags);
        if let Some(x) = x {
            b = b.x_track(&[x]);
        }
        Model::parse(&b.build()).expect("testmodel parses")
    }

    /// A table with the model in slot 1 and edict 1 at the origin, a client if asked.
    fn table(model: Model, client: bool) -> EdictTable {
        let mut t = EdictTable::new(1, 4);
        t.studio.set_model(1, Arc::new(model));
        let v = &mut t.edicts[1].v;
        v.modelindex = 1;
        v.sequence = 0;
        if client {
            v.flags = FL_CLIENT;
        }
        t
    }

    const DOWN_START: [f32; 3] = [0.0, 0.0, 100.0];
    const DOWN_END: [f32; 3] = [0.0, 0.0, -100.0];
    const ZERO: [f32; 3] = [0.0; 3];

    /// SV_StudioSetupBones runs once per bone setup that the cache does not hold, with the
    /// pose; an edit moves the hitboxes and a block leaves the entity its box.
    #[test]
    fn a_handler_runs_around_the_bone_setup() {
        use gs_hooks::{Status, PRIORITY_DEFAULT};

        let t = table(player_model(0, 1, 60.0, None), false);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let watch = move |_: &mut (), a: &mut gs_hooks::studio::setup_bones::Args<'_>| {
            seen.lock()
                .unwrap()
                .push((a.modelindex, a.sequence, a.bone, a.edict));
            Status::Ignored
        };
        t.studio.setup_bones.lock().on_pre(PRIORITY_DEFAULT, watch);
        let trace = || trace_studio(&t, 1, DOWN_START, DOWN_END, ZERO, ZERO);
        let plain = trace().expect("hulls");
        trace().expect("the cache holds them");
        assert_eq!(*calls.lock().unwrap(), [(1, 0, -1, 1)]);

        t.studio
            .setup_bones
            .lock()
            .on_pre(PRIORITY_DEFAULT, |_, a| {
                a.origin[2] += 10.0;
                Status::Ignored
            });
        t.studio.cache.lock().unwrap().flush();
        let raised = trace().expect("hulls");
        assert!(raised.fraction < plain.fraction, "{raised:?}");

        t.studio
            .setup_bones
            .lock()
            .on_pre(PRIORITY_DEFAULT, |_, _| Status::Supercede(()));
        t.studio.cache.lock().unwrap().flush();
        assert!(trace().is_none());
    }

    /// A zero size is complex without FTRACE_SIMPLEBOX, and the hit group comes from
    /// SV_HitgroupForStudioHull. A zero-size trace down through the head box stops on its top face
    /// at z = 30 and reports group 1.
    #[test]
    fn zero_size_trace_hits_head_box_and_reports_its_hitgroup() {
        let t = table(player_model(0, 1, 60.0, None), false);
        let tr = trace_studio(&t, 1, DOWN_START, DOWN_END, ZERO, ZERO).expect("hulls");
        assert_eq!(tr.hitgroup, 1);
        // The hull trace stops DIST_EPSILON (1/32) above the face.
        assert!(
            (tr.fraction - 0.349_843_75).abs() < 1e-5,
            "fraction {}",
            tr.fraction
        );
        assert!(
            (tr.end_pos[2] - 30.031_25).abs() < 1e-3,
            "end {:?}",
            tr.end_pos
        );
        assert_eq!(tr.ent, Some(1));
    }

    /// A 16-unit hull on a model without FL_ONGROUND is not complex, so the entity traces as its box (None).
    /// With FL_ONGROUND the hulls are built, each box grown by half the hull size
    /// (8 units), so the head top is at z = 38.
    #[test]
    fn sixteen_unit_hull_uses_the_bounding_box_unless_the_model_is_on_ground() {
        let mins = [-8.0; 3];
        let maxs = [8.0; 3];
        let t = table(player_model(0, 1, 60.0, None), false);
        assert!(trace_studio(&t, 1, DOWN_START, DOWN_END, mins, maxs).is_none());

        let t = table(player_model(FL_ONGROUND as i32, 1, 60.0, None), false);
        let tr = trace_studio(&t, 1, DOWN_START, DOWN_END, mins, maxs).expect("hulls");
        assert_eq!(tr.hitgroup, 1);
        assert!(
            (tr.end_pos[2] - 38.031_25).abs() < 1e-3,
            "end {:?}",
            tr.end_pos
        );
    }

    /// With sv_clienttrace 0 a client's zero-size trace is not complex, so the client
    /// is a box again.
    #[test]
    fn sv_clienttrace_zero_makes_a_client_a_box() {
        let mut t = table(player_model(0, 1, 60.0, None), true);
        t.studio.client_trace = 0.0;
        assert!(trace_studio(&t, 1, DOWN_START, DOWN_END, ZERO, ZERO).is_none());

        t.studio.client_trace = 1.0;
        let tr = trace_studio(&t, 1, DOWN_START, DOWN_END, ZERO, ZERO).expect("hulls");
        assert_eq!(tr.hitgroup, 1);
    }

    /// Through SV_StudioPlayerTracePose. A pitch of 30 with a blend range ending at 60 gives blend
    /// 255 and 30 - 60 / 3 = 10 degrees of root pitch, which moves the head box. The trace must
    /// match the head hull built for that pose.
    #[test]
    fn view_pitch_moves_the_head_box_as_player_blend_says() {
        let model = player_model(0, 1, 60.0, None);
        let mut t = table(model.clone(), true);
        t.edicts[1].v.angles[0] = 30.0;
        let tr = trace_studio(&t, 1, DOWN_START, DOWN_END, ZERO, ZERO).expect("hulls");
        assert_eq!(tr.hitgroup, 1);

        let pose = Pose {
            frame: 0.0,
            sequence: 0,
            angles: [10.0, 0.0, 0.0],
            origin: ZERO,
            controller: [CENTRED_CONTROLLER; 4],
            blending: [255, 0],
            yaw: 0.0,
            pitch: 0.0,
            gaitsequence: 0,
            gaityaw: Some(0.0),
            drawn: None,
        };
        let mut hulls = Vec::new();
        model
            .hitboxes_into(&pose, [0.5; 3], false, &mut Stance::default(), &mut hulls)
            .expect("posed");
        let head = hulls[0].trace(DOWN_START, DOWN_END);
        assert!(
            (tr.fraction - head.fraction).abs() < 1e-5,
            "{} vs {}",
            tr.fraction,
            head.fraction
        );
    }

    /// R_AddToStudioCache, is the store side. The record's yaw is not in the cache key, so with the
    /// cache on, changing only the yaw reuses the cached hull set: no new hulls are stored and the
    /// trace is the same. With the cache off the hulls are built again from the new record.
    ///
    /// Gap: the testmodel's nine-way blends do not make these hulls depend on yaw,
    /// so the stale and fresh results coincide here. The stale-versus-fresh
    /// difference is not shown by this test yet.
    #[test]
    fn cache_reuses_hulls_when_only_the_record_changes() {
        let trace_at = |t: &EdictTable| {
            trace_studio(t, 1, [6.0, 0.0, 100.0], [6.0, 0.0, -100.0], ZERO, ZERO).expect("hulls")
        };
        let mut t = table(player_model(0, 9, 60.0, Some(4)), true);
        let before = trace_at(&t);
        let stored = t.studio.cache.lock().unwrap().hulls.len();
        assert!(stored > 0);

        t.studio.set_blend(
            1,
            PlayerBlend {
                yaw: 255.0,
                ..PlayerBlend::default()
            },
        );
        let stale = trace_at(&t);
        assert_eq!(stale, before, "cache on: the cached hulls are reused");
        assert_eq!(t.studio.cache.lock().unwrap().hulls.len(), stored);

        t.studio.cache_on = false;
        let fresh = trace_at(&t);
        assert_eq!(fresh, before);
        assert_eq!(t.studio.cache.lock().unwrap().hulls.len(), stored);
    }

    /// Called from SV_ClipToLinks. A line that misses a client's sphere is skipped before any hull
    /// is built; a line through it is not.
    #[test]
    fn sphere_test_skips_a_client_the_line_misses_without_building_hulls() {
        let t = table(player_model(0, 1, 60.0, None), true);
        assert!(!sphere_hit(
            &t,
            1,
            [500.0, 500.0, 0.0],
            [500.0, 500.0, 100.0]
        ));
        assert!(t.studio.cache.lock().unwrap().hulls.is_empty());
        assert!(sphere_hit(&t, 1, [0.0, 0.0, 100.0], [0.0, 0.0, -100.0]));
    }
}
