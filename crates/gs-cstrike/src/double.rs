//! An in-memory `EngineApi` for the tests. Edicts are plain entvars, and the
//! engine calls the game makes write into them the way the engine does: a
//! model name is set on `model`, a hull on `mins` and `maxs`, an origin on `origin`.

use std::collections::BTreeMap;
use std::sync::Arc;

use gs_engine::random::EngineRandom;
use gs_engine::world::{HULL_MAXS, HULL_MINS};
use gs_hooks::surface::{
    AlertType, CvarHandle, CvarRef, EngineApi, EntField, EntVars, EventArgs, ForceType, MsgDest,
    PlayerBlend, TraceResult,
};

/// One trace the test set up: a `trace_line` that ends at `end` (None matches any end)
/// hits `hit` at `fraction`, with `hitgroup`, the plane `normal` and the `texture` of
/// the surface struck. `trace_texture` answers from the block that matched the last trace.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TraceBlock {
    pub(crate) end: Option<[f32; 3]>,
    pub(crate) hit: u16,
    pub(crate) fraction: f32,
    pub(crate) hitgroup: i32,
    pub(crate) normal: [f32; 3],
    pub(crate) texture: Option<String>,
}

/// One `emit_ambient_sound`: the entity, origin, sample, volume, attenuation, flags, pitch.
pub(crate) type AmbientEmit = (u16, [f32; 3], String, f32, f32, i32, i32);

type Saved = std::sync::Arc<std::sync::Mutex<BTreeMap<String, Vec<u8>>>>;

struct SavedNav(String, Saved);

impl gs_hooks::surface::NavFile for SavedNav {
    fn finish(self: Box<Self>, data: &[u8]) -> std::io::Result<()> {
        self.1.lock().unwrap().insert(self.0, data.to_vec());
        Ok(())
    }
}

pub(crate) struct Double {
    /// The snapshot plugins read and write.
    pub(crate) data: gs_hooks::gamedata::Snapshot,
    /// What plugins listen to and keep for later, as the engine holds it.
    taps: std::sync::Arc<gs_hooks::tap::Taps>,
    edicts: Vec<EntVars>,
    /// The entvars ED_Free leaves in a slot until ED_Alloc reuses it.
    stale_edicts: Vec<Option<EntVars>>,
    /// The slots `create_entity` gave out and `remove_entity` has not freed.
    used: Vec<bool>,
    /// The serial of each edict slot.  An `EntRef` retains this value, and an ED_Free-style
    /// removal changes it before ED_Alloc can reuse the slot.
    serials: Vec<u32>,
    /// `gpGlobals->time` as the game reads it.
    pub(crate) now: f32,
    /// `gpGlobals->force_retouch`, as game code can raise it.
    pub(crate) force_retouch: f32,
    /// `gpGlobals->v_forward`, supplied to game code that reads the last MakeVectors result.
    pub(crate) v_forward: [f32; 3],
    /// The user message names, in registration order. Ids start at 64 (USER_MSG_FIRST).
    names: Vec<String>,
    /// The cvars as (name, string) in registration order. A handle is the index.
    cvars: Vec<(String, String)>,
    /// `gpGlobals->cdAudioTrack`, set by the worldspawn `sounds` key.
    pub(crate) cd_audio_track: i32,
    /// Each new registration, as (name, flags), in the order the game made it.
    pub(crate) registered: Vec<(String, u32)>,
    /// The names of every `add_server_command` call.
    pub(crate) commands: Vec<String>,
    /// Every cvar-registration request, including a duplicate the real engine would reject.
    pub(crate) cvar_registration_calls: Vec<String>,
    /// Every `message` call, as (dest, kind, body after the id).
    pub(crate) sent: Vec<(MsgDest, u8, Vec<u8>)>,
    /// The trace globals a touch reads.
    trace: TraceResult,
    /// The precache list, by model index. Index 0 is no model.
    pub(crate) models: Vec<String>,
    /// The frame count of each precached model, parallel to `models`.
    model_frames: Vec<i32>,
    /// The decal names, by decal index.
    decals: Vec<String>,
    /// The edicts `remove_entity` was called on, in order.
    pub(crate) removed: Vec<u16>,
    /// How many random numbers the game drew.
    pub(crate) draws: usize,
    /// `draws` at each message of `sent`, so a test sees where the draws fall between them.
    pub(crate) sent_draws: Vec<usize>,
    /// The health of each edict `removed` names, as it was at the `remove_entity` call.
    pub(crate) removed_health: Vec<f32>,
    /// Every `light_style` call, as (style, pattern).
    pub(crate) light_styles: Vec<(u8, String)>,
    /// Every `emit_sound` call, as (edict, channel, sample, volume, attenuation, flags, pitch).
    pub(crate) sounds: Vec<(u16, i32, String, f32, f32, i32, i32)>,
    /// The traces that end at a given point hit the given entity. Any other trace
    /// reaches its end.
    pub(crate) trace_blocks: Vec<TraceBlock>,
    /// Every trace_line's endpoints, for tests of movement probes.
    pub(crate) trace_lines: Vec<([f32; 3], [f32; 3])>,
    /// The trace flags paired with `trace_lines`, for visibility regressions.
    pub(crate) trace_flags: Vec<i32>,
    /// An entity whose solidity each trace_line records, immediately before the trace.
    pub(crate) trace_solid: Option<u16>,
    /// The observed `solid` value of `trace_solid`, in trace-line order.
    pub(crate) trace_solids: Vec<u8>,
    /// Solid world boxes, as (mins, maxs). `trace_line`, `trace_hull` and
    /// `trace_monster_hull` stop where their box first meets one (`sweep`). Empty by default,
    /// so every trace reaches its end.
    pub(crate) walls: Vec<([f32; 3], [f32; 3])>,
    /// Boxes with a CONTENTS_* value for `point_contents`. Elsewhere is empty.
    pub(crate) contents: Vec<([f32; 3], [f32; 3], i32)>,
    /// Answers of `trace_hull`, one each in order, before the walls.
    pub(crate) hull_results: Vec<TraceResult>,
    /// Blocks that answer one trace each, in order, and are then gone. They are checked after
    /// `trace_blocks`. A penetrating shot's second trace then finds nothing, where `trace_blocks`
    /// would hit the same entity again.
    pub(crate) trace_once: Vec<TraceBlock>,
    /// Full one-shot trace answers, for callers that must exercise flags or an end point other
    /// than the requested one.  They run before the convenience TraceBlock matchers.
    pub(crate) trace_results: Vec<TraceResult>,
    /// The texture of the block the last `trace_line` matched, for `trace_texture`.
    last_texture: Option<String>,
    /// `gpGlobals->frametime`, as the game reads it. Settable by a test.
    pub(crate) frametime: f32,
    /// `EngineApi::is_high_rate`. Settable by a test.
    pub(crate) is_high_rate: bool,
    /// Each client's `lw` (cl_lw): true by default, so `can_skip_player` is true
    /// unless a test clears it.
    pub(crate) lw: Vec<bool>,
    /// Every `force_unmodified` call, as (kind, mins, maxs, name).
    pub(crate) forced: Vec<(ForceType, [f32; 3], [f32; 3], String)>,
    /// Each distinct `precache_sound` name, in first-call order, as the engine's sound list
    /// has it (a repeat gives the first name's index, as in the engine).
    pub(crate) precached_sounds: Vec<String>,
    /// Every `emit_ambient_sound` call, as (edict, origin, sample, volume, attenuation, flags, pitch).
    pub(crate) ambient_sounds: Vec<AmbientEmit>,
    /// The game files `load_file` reads, by their game path (`motd.txt`). A missing one is None.
    pub(crate) files: BTreeMap<String, Vec<u8>>,
    /// The navigation files that the game saved.
    saved: Saved,
    /// The folder of the maps takes no file.
    pub(crate) nav_refused: bool,
    /// The engine's generator, seeded with idum -1 so a test's draws are fixed.
    pub(crate) random: EngineRandom,
    /// Every `playback_event` call, as (flags, invoker, index, delay, args).
    pub(crate) events: Vec<(i32, Option<u16>, u16, f32, EventArgs)>,
    /// The event names, by event index (1-based, as precache_event returns them).
    pub(crate) event_names: Vec<String>,
    /// The parsed studio models a test loads, by model name. `studio_model` looks up the
    /// precache slot's name here.
    pub(crate) studio: BTreeMap<String, Arc<gs_studio::Model>>,
    /// Every `set_player_blend` call, as (edict, blend), in order.
    pub(crate) blends: Vec<(u16, PlayerBlend)>,
    /// The boxes of `set_object_box`, by edict.
    pub(crate) object_boxes: std::collections::BTreeMap<u16, ([f32; 3], [f32; 3])>,
    /// Each distinct `precache_generic` name, in first-call order (index is position + 1).
    pub(crate) generics: Vec<String>,
    /// Each `stuff_cmd` call: the client edict and the text, as the game passed them.
    pub(crate) stuffs: Vec<(u16, String)>,
    /// Each `server_command` call, as the game passed it.
    pub(crate) server_cmds: Vec<String>,
    /// The `server_command` texts a `server_execute` ran, moved here from `server_cmds`.
    pub(crate) executed: Vec<String>,
    /// The section of each `end_section`.
    pub ended_sections: Vec<String>,
    /// Every `server_print` text.
    pub(crate) prints: Vec<String>,
    /// Every `change_level` call, as (s1, s2).
    pub(crate) level_changes: Vec<(String, Option<String>)>,
    /// The map `map_name` answers, and the maps `is_map_valid` accepts.
    pub(crate) map: String,
    pub(crate) valid_maps: Vec<String>,
    /// Each `set_client_key_value` call: the client edict, the key and the value.
    pub(crate) key_sets: Vec<(u16, String, String)>,
    /// The physinfo pairs of each client edict, in the order Info_SetValueForKey leaves them:
    /// a set removes the old pair and appends the new one.
    pub(crate) physinfo: BTreeMap<u16, Vec<(String, String)>>,
    /// The userid `player_userid` answers for an edict; an edict not here is -1.
    pub(crate) user_ids: BTreeMap<u16, i32>,
    /// The userinfo `info_key_value` reads, by client edict and key.
    pub(crate) infos: BTreeMap<(u16, String), String>,
    /// Every `alert_message` call, as (type, text), the text made UTF-8 lossily.
    pub(crate) alerts: Vec<(AlertType, String)>,
    /// The last `set_client_listening` of each (receiver, sender).
    pub(crate) listening: BTreeMap<(u16, u16), bool>,
    /// The brush bounds `set_model` writes to mins/maxs, by model name, as the
    /// engine's SET_MODEL does (spawn.rs). A model not here leaves them alone.
    pub(crate) brush_bounds: BTreeMap<String, ([f32; 3], [f32; 3])>,
    /// The client `find_client_in_pvs` returns, for every caller.
    pub(crate) pvs_client: Option<u16>,
    /// What `entities_in_pvs` returns, for every entity.
    pub(crate) in_pvs: Vec<u16>,
    /// The entities in use and the most there can be, which `entity_count` returns.
    pub(crate) entity_count: (usize, usize),
    /// `gpGlobals->maxClients`, normally the eight slots this test double exposes.
    max_clients: u16,
}

impl Double {
    /// `n` edicts, every one a default entvars.
    pub(crate) fn new(n: usize) -> Self {
        Double {
            data: Default::default(),
            taps: Default::default(),
            ended_sections: Vec::new(),
            edicts: (0..n).map(|_| EntVars::default()).collect(),
            stale_edicts: vec![None; n],
            used: vec![false; n],
            serials: vec![1; n],
            now: 0.0,
            force_retouch: 0.0,
            v_forward: [0.0; 3],
            names: Vec::new(),
            // The engine registers deathmatch before it reaches the GameDLL. Unit tests that do
            // not care about it therefore exercise the normal multiplayer rules.
            cvars: vec![("deathmatch".to_string(), "1".to_string())],
            cd_audio_track: 0,
            registered: Vec::new(),
            commands: Vec::new(),
            cvar_registration_calls: Vec::new(),
            sent: Vec::new(),
            trace: TraceResult::default(),
            models: vec![String::new()],
            model_frames: vec![1],
            decals: Vec::new(),
            events: Vec::new(),
            event_names: Vec::new(),
            studio: BTreeMap::new(),
            blends: Vec::new(),
            object_boxes: std::collections::BTreeMap::new(),
            generics: Vec::new(),
            stuffs: Vec::new(),
            server_cmds: Vec::new(),
            executed: Vec::new(),
            prints: Vec::new(),
            level_changes: Vec::new(),
            map: String::new(),
            valid_maps: Vec::new(),
            key_sets: Vec::new(),
            physinfo: BTreeMap::new(),
            user_ids: BTreeMap::new(),
            infos: BTreeMap::new(),
            alerts: Vec::new(),
            listening: BTreeMap::new(),
            brush_bounds: BTreeMap::new(),
            pvs_client: None,
            in_pvs: Vec::new(),
            entity_count: (0, 900),
            max_clients: 8,
            removed: Vec::new(),
            draws: 0,
            sent_draws: Vec::new(),
            removed_health: Vec::new(),
            light_styles: Vec::new(),
            sounds: Vec::new(),
            trace_blocks: Vec::new(),
            trace_lines: Vec::new(),
            trace_flags: Vec::new(),
            trace_solid: None,
            trace_solids: Vec::new(),
            walls: Vec::new(),
            contents: Vec::new(),
            hull_results: Vec::new(),
            trace_once: Vec::new(),
            trace_results: Vec::new(),
            last_texture: None,
            frametime: 0.0,
            is_high_rate: false,
            lw: vec![true; n],
            forced: Vec::new(),
            precached_sounds: Vec::new(),
            ambient_sounds: Vec::new(),
            files: BTreeMap::new(),
            saved: Saved::default(),
            nav_refused: false,
            random: EngineRandom::from_idum(-1),
        }
    }

    /// Whether a game call has left this edict for the engine's FL_KILLME free pass.
    pub(crate) fn marked_for_removal(&self, ent: u16) -> bool {
        self.ent(ent)
            .is_some_and(|v| v.flags & crate::consts::FL_KILLME != 0)
    }

    /// Registers a decal name, as the engine's decal list has it.
    /// Sets the time the engine reports.
    pub(crate) fn set_time(&mut self, t: f32) {
        self.now = t;
    }

    /// Sets `gpGlobals->maxClients` for a test of a single-player game-DLL branch.
    pub(crate) fn set_max_clients(&mut self, max_clients: u16) {
        self.max_clients = max_clients;
    }

    /// Sets the frame count of the precached model at `index`.
    pub(crate) fn set_model_frames(&mut self, index: usize, frames: i32) {
        self.model_frames[index] = frames;
    }

    pub(crate) fn add_decal(&mut self, name: &str) {
        self.decals.push(name.to_string());
    }

    /// The index of the cvar `var` names, by a case-insensitive name or a handle in range.
    fn cvar_index(&self, var: CvarRef<'_>) -> Option<usize> {
        match var {
            CvarRef::Name(name) => self
                .cvars
                .iter()
                .position(|(n, _)| n.eq_ignore_ascii_case(name)),
            CvarRef::Handle(CvarHandle(h)) => {
                (usize::try_from(h).ok()? < self.cvars.len()).then_some(h as usize)
            }
        }
    }
}

impl EngineApi for Double {
    fn engine_call(
        &mut self,
        _call: &gs_hooks::actions::Action,
    ) -> Result<gs_hooks::actions::Reply, String> {
        Ok(gs_hooks::actions::Reply::None)
    }
    fn time(&self) -> f32 {
        self.now
    }

    fn increment_force_retouch(&mut self) {
        self.force_retouch += 1.0;
    }

    fn v_forward(&self) -> [f32; 3] {
        self.v_forward
    }

    fn random_long(&mut self, lo: i32, hi: i32) -> i32 {
        self.draws += 1;
        self.random.random_long(lo, hi)
    }

    fn random_float(&mut self, lo: f32, hi: f32) -> f64 {
        self.draws += 1;
        self.random.random_float(lo, hi)
    }

    fn global_trace(&self) -> TraceResult {
        self.trace
    }

    fn set_global_trace(&mut self, trace: TraceResult) {
        self.trace = trace;
    }

    fn max_clients(&self) -> u16 {
        self.max_clients
    }

    fn frametime(&self) -> f32 {
        self.frametime
    }

    fn is_high_rate(&self) -> bool {
        self.is_high_rate
    }

    fn trace_texture(
        &mut self,
        _ent: u16,
        _v1: [f32; 3],
        _v2: [f32; 3],
    ) -> Option<std::sync::Arc<str>> {
        self.last_texture.as_deref().map(Into::into)
    }

    fn can_skip_player(&mut self, ent: u16) -> bool {
        self.lw.get(usize::from(ent)).copied().unwrap_or(false)
    }

    fn force_unmodified(&mut self, kind: ForceType, mins: [f32; 3], maxs: [f32; 3], name: &str) {
        self.forced.push((kind, mins, maxs, name.to_string()));
    }

    fn ent(&self, e: u16) -> Option<&EntVars> {
        self.edicts.get(usize::from(e))
    }

    fn ent_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        self.edicts.get_mut(usize::from(e))
    }

    fn ent_or_stale(&self, e: u16) -> Option<&EntVars> {
        self.stale_edicts
            .get(usize::from(e))
            .and_then(Option::as_ref)
            .or_else(|| self.edicts.get(usize::from(e)))
    }

    fn ent_or_stale_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        let i = usize::from(e);
        if self.stale_edicts.get(i).is_some_and(Option::is_some) {
            return self.stale_edicts.get_mut(i).and_then(Option::as_mut);
        }
        self.edicts.get_mut(i)
    }

    fn taps(&self) -> Option<std::sync::Arc<gs_hooks::tap::Taps>> {
        Some(self.taps.clone())
    }

    fn serial(&self, e: u16) -> Option<u32> {
        self.serials.get(usize::from(e)).copied()
    }

    /// ED_Alloc's rule for the slots: the first free edict after the players. A
    /// slot is free when no map entity or call has given it a classname or a use.
    fn entity_count(&self) -> (usize, usize) {
        self.entity_count
    }

    fn create_entity(&mut self) -> Option<u16> {
        let first = usize::from(self.max_clients()) + 1;
        let e = (first..self.edicts.len())
            .find(|&e| !self.used[e] && self.edicts[e].classname.is_empty())?;
        self.used[e] = true;
        self.stale_edicts[e] = None;
        Some(e as u16)
    }

    fn remove_entity(&mut self, e: u16) {
        self.removed.push(e);
        let health = self.edicts.get(usize::from(e)).map_or(0.0, |v| v.health);
        self.removed_health.push(health);
        if let Some(used) = self.used.get_mut(usize::from(e)) {
            *used = false;
        }
        if let Some(v) = self.edicts.get_mut(usize::from(e)) {
            self.stale_edicts[usize::from(e)] = Some(v.clone());
            *v = EntVars::default();
        }
        if let Some(serial) = self.serials.get_mut(usize::from(e)) {
            *serial = serial.wrapping_add(1);
        }
    }

    fn find_entity_by_string(
        &mut self,
        start: Option<u16>,
        field: EntField,
        value: &str,
    ) -> Option<u16> {
        let first = start.map_or(1, |s| usize::from(s) + 1);
        (first..self.edicts.len())
            .find(|&e| {
                let text = self.edicts[e].string_field(field);
                !text.is_empty() && text == value
            })
            .map(|e| e as u16)
    }

    /// Index 1 is the first model, as in the engine's precache list; 0 is no model.
    fn find_entity_in_sphere(
        &mut self,
        start: Option<u16>,
        org: [f32; 3],
        radius: f32,
    ) -> Option<u16> {
        let first = start.map_or(1, |s| usize::from(s) + 1);
        let r2 = radius * radius;
        (first..self.edicts.len()).find_map(|e| {
            let v = &self.edicts[e];
            if v.classname.is_empty() {
                return None;
            }
            let dist2: f32 = (0..3)
                .map(|j| {
                    let d = if org[j] >= v.absmin[j] {
                        if org[j] <= v.absmax[j] {
                            0.0
                        } else {
                            org[j] - v.absmax[j]
                        }
                    } else {
                        org[j] - v.absmin[j]
                    };
                    d * d
                })
                .sum();
            (dist2 <= r2).then_some(e as u16)
        })
    }

    fn precache_model(&mut self, name: &str) -> u32 {
        match self.models.iter().position(|m| m == name) {
            Some(i) => i as u32,
            None => {
                self.models.push(name.to_string());
                self.model_frames.push(1);
                (self.models.len() - 1) as u32
            }
        }
    }

    fn precache_sound(&mut self, name: &str) -> u32 {
        let at = match self.precached_sounds.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.precached_sounds.push(name.to_string());
                self.precached_sounds.len() - 1
            }
        };
        (at + 1) as u32
    }

    fn precache_generic(&mut self, name: &str) -> u32 {
        let at = match self.generics.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.generics.push(name.to_string());
                self.generics.len() - 1
            }
        };
        (at + 1) as u32
    }

    fn precache_event(&mut self, _kind: i32, name: &str) -> u16 {
        let at = match self.event_names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.event_names.push(name.to_string());
                self.event_names.len() - 1
            }
        };
        (at + 1) as u16
    }

    fn playback_event(
        &mut self,
        flags: i32,
        invoker: Option<u16>,
        index: u16,
        delay: f32,
        args: EventArgs,
    ) {
        self.events.push((flags, invoker, index, delay, args));
    }

    /// SET_MODEL: the model name, and the index the precache list gives it (0 if it
    /// was never precached).
    fn set_model(&mut self, e: u16, name: &str) {
        let index = self.models.iter().position(|m| m == name).unwrap_or(0);
        if let Some(v) = self.ent_mut(e) {
            v.model = name.to_string();
            v.modelindex = index as u16;
        }
        if let Some(&(mins, maxs)) = self.brush_bounds.get(name) {
            self.set_size(e, mins, maxs);
        }
    }

    fn model_index(&mut self, name: &str) -> i32 {
        self.models.iter().position(|m| m == name).unwrap_or(0) as i32
    }

    fn studio_model(&self, model_index: u16) -> Option<Arc<gs_studio::Model>> {
        self.models
            .get(model_index as usize)
            .and_then(|n| self.studio.get(n))
            .cloned()
    }

    fn set_player_blend(&mut self, ent: u16, blend: PlayerBlend) {
        self.blends.push((ent, blend));
    }

    fn set_size(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        if let Some(v) = self.ent_mut(e) {
            v.mins = min;
            v.maxs = max;
            v.size = std::array::from_fn(|i| max[i] - min[i]);
        }
    }

    fn set_object_box(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        self.object_boxes.insert(e, (min, max));
    }

    fn trace_line(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        self.trace_lines.push((start, end));
        self.trace_flags.push(flags);
        if let Some(ent) = self.trace_solid {
            self.trace_solids
                .push(self.ent(ent).map_or(crate::consts::SOLID_NOT, |v| v.solid));
        }
        if !self.trace_results.is_empty() {
            self.last_texture = None;
            return self.trace_results.remove(0);
        }
        let found = self
            .trace_blocks
            .iter()
            .find(|b| b.end.is_none_or(|e| e == end))
            .cloned();
        let found = match found {
            Some(block) => Some(block),
            None => self
                .trace_once
                .iter()
                .position(|b| b.end.is_none_or(|e| e == end))
                .map(|at| self.trace_once.remove(at)),
        };
        if let Some(block) = found {
            self.last_texture = block.texture;
            return TraceResult {
                fraction: block.fraction,
                end_pos: end,
                hit: block.hit,
                hitgroup: block.hitgroup,
                plane_normal: block.normal,
                ..TraceResult::default()
            };
        }
        self.last_texture = None;
        sweep(&self.walls, start, end, [0.0; 3], [0.0; 3])
    }

    fn trace_hull(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        _flags: i32,
        hull: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        let h = usize::try_from(hull).ok().filter(|&h| h <= 3).unwrap_or(0);
        if !self.hull_results.is_empty() {
            return self.hull_results.remove(0);
        }
        sweep(&self.walls, start, end, HULL_MINS[h], HULL_MAXS[h])
    }

    /// Only `start_solid`: the box of the hull at `start` touches the box of `ent`.
    fn trace_model(&mut self, start: [f32; 3], _end: [f32; 3], hull: i32, ent: u16) -> TraceResult {
        let h = hull as usize;
        let start_solid = self.ent(ent).is_some_and(|v| {
            (0..3).all(|k| {
                start[k] + HULL_MAXS[h][k] >= v.origin[k] + v.mins[k]
                    && start[k] + HULL_MINS[h][k] <= v.origin[k] + v.maxs[k]
            })
        });
        TraceResult {
            start_solid,
            ..TraceResult::default()
        }
    }

    fn trace_monster_hull(
        &mut self,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
        _flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        let (mins, maxs) = self
            .ent(ent)
            .map_or(([0.0; 3], [0.0; 3]), |v| (v.mins, v.maxs));
        sweep(&self.walls, start, end, mins, maxs)
    }

    fn point_contents(&mut self, p: [f32; 3]) -> i32 {
        let holds = |(lo, hi, _): &&([f32; 3], [f32; 3], i32)| {
            (0..3).all(|i| lo[i] <= p[i] && p[i] <= hi[i])
        };
        self.contents.iter().find(holds).map_or(-1, |found| found.2)
    }

    fn set_origin(&mut self, e: u16, org: [f32; 3]) {
        if let Some(v) = self.ent_mut(e) {
            v.origin = org;
        }
    }

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarHandle {
        self.cvar_registration_calls.push(name.to_string());
        match self.cvar_index(CvarRef::Name(name)) {
            Some(i) => CvarHandle(i as u32),
            None => {
                self.registered.push((name.to_string(), flags));
                self.cvars.push((name.to_string(), default.to_string()));
                CvarHandle((self.cvars.len() - 1) as u32)
            }
        }
    }

    fn cvar_get_float(&self, var: CvarRef<'_>) -> f32 {
        self.cvar_index(var)
            .and_then(|i| self.cvars[i].1.trim().parse().ok())
            .unwrap_or(0.0)
    }

    fn cvar_get_string(&self, var: CvarRef<'_>) -> &str {
        self.cvar_index(var)
            .map_or("", |i| self.cvars[i].1.as_str())
    }

    fn load_file(&self, rel: &str) -> Option<Vec<u8>> {
        let saved = self.saved.lock().unwrap().get(rel).cloned();
        saved.or_else(|| self.files.get(rel).cloned())
    }

    fn begin_nav_file(&mut self) -> std::io::Result<Box<dyn gs_hooks::surface::NavFile>> {
        if self.nav_refused {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(Box::new(SavedNav(
            format!("maps/{}.nav", self.map_name()),
            self.saved.clone(),
        )))
    }

    fn cvar_set_float(&mut self, var: CvarRef<'_>, value: f32) {
        // Cvar_SetValue formats a whole value as %d and any other as %f.
        let text = if (f64::from(value) - f64::from(value as i32)).abs() < 0.000_001 {
            (value as i32).to_string()
        } else {
            format!("{:.6}", f64::from(value))
        };
        self.cvar_set_string(var, &text);
    }

    // The fake cvars are only strings.
    fn cvar_write_value(&mut self, var: CvarRef<'_>, value: f32) {
        self.cvar_set_float(var, value);
    }

    fn cvar_set_string(&mut self, var: CvarRef<'_>, value: &str) {
        if let Some(i) = self.cvar_index(var) {
            self.cvars[i].1 = value.to_string();
        }
    }

    fn set_cd_audio_track(&mut self, track: i32) {
        self.cd_audio_track = track;
    }

    fn reg_user_msg(&mut self, name: &str, _size: i8) -> u8 {
        let i = match self.names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                self.names.push(name.to_string());
                self.names.len() - 1
            }
        };
        (64 + i) as u8
    }

    fn message(&mut self, dest: MsgDest, kind: u8, body: &[u8]) {
        self.sent.push((dest, kind, body.to_vec()));
        self.sent_draws.push(self.draws);
    }

    fn set_client_listening(&mut self, receiver: u16, sender: u16, listen: bool) {
        self.listening.insert((receiver, sender), listen);
    }

    fn stuff_cmd(&mut self, client: u16, text: &str) {
        if !(1..=self.max_clients).contains(&client) {
            self.prints.push(format!(
                "\n!!!\n\nStuffCmd:  Some entity tried to stuff '{text}' to console buffer of entity {client} when maxclients was set to {}, ignoring\n\n",
                self.max_clients
            ));
        } else if !text.ends_with('\n') && !text.ends_with(';') {
            self.prints
                .push(format!("Tried to stuff bad command {text}\n"));
        } else if self
            .ent(client)
            .is_none_or(|v| v.flags & crate::player::FL_FAKECLIENT == 0)
        {
            self.stuffs.push((client, text.to_string()));
        }
    }

    fn server_command(&mut self, text: &str) {
        if text.ends_with('\n') || text.ends_with(';') {
            self.server_cmds.push(text.to_string());
        } else {
            self.prints
                .push(format!("Error, bad server command {text}\n"));
        }
    }

    fn server_execute(&mut self) {
        self.executed.append(&mut self.server_cmds);
    }

    fn add_server_command(&mut self, name: &str) {
        self.commands.push(name.to_string());
    }

    fn end_section(&mut self, section: &str) {
        self.ended_sections.push(section.to_owned());
    }
    fn server_print(&mut self, text: &str) {
        self.prints.push(text.to_string());
    }

    fn alert_message(&mut self, atype: AlertType, text: &[u8]) {
        self.alerts
            .push((atype, String::from_utf8_lossy(text).into_owned()));
    }

    fn entities_in_pvs(&self, _ent: u16) -> Vec<u16> {
        self.in_pvs.clone()
    }
    fn find_client_in_pvs(&mut self, _ent: u16) -> Option<u16> {
        self.pvs_client
    }

    fn change_level(&mut self, s1: &str, s2: Option<&str>) {
        self.level_changes
            .push((s1.to_string(), s2.map(str::to_string)));
    }

    fn map_name(&self) -> &str {
        &self.map
    }

    fn is_map_valid(&mut self, name: &str) -> bool {
        self.valid_maps.iter().any(|m| m == name)
    }

    fn plugin_data(&self) -> Option<&gs_hooks::gamedata::Snapshot> {
        Some(&self.data)
    }

    fn plugin_data_mut(&mut self) -> Option<&mut gs_hooks::gamedata::Snapshot> {
        Some(&mut self.data)
    }

    fn player_userid(&self, ent: u16) -> i32 {
        self.user_ids.get(&ent).copied().unwrap_or(-1)
    }

    fn player_auth_id(&mut self, ent: u16) -> String {
        if self.user_ids.contains_key(&ent) {
            "STEAM_ID_LAN".to_string()
        } else {
            String::new()
        }
    }

    fn info_key_value(&mut self, client: u16, key: &str) -> String {
        self.infos
            .get(&(client, key.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    fn set_client_key_value(&mut self, client: u16, key: &str, value: &str) {
        self.key_sets
            .push((client, key.to_string(), value.to_string()));
    }

    fn create_fake_client(&mut self, name: &str) -> Option<u16> {
        let slots = 1..=usize::from(self.max_clients());
        let free = |v: &EntVars| v.netname.is_empty() && v.flags & crate::player::FL_CLIENT == 0;
        let slot = { slots }.find(|&slot| free(&self.edicts[slot]))?;
        let v = &mut self.edicts[slot];
        v.netname = name.to_string();
        v.flags = crate::player::FL_FAKECLIENT | crate::player::FL_CLIENT;
        Some(slot as u16)
    }

    fn set_physics_key_value(&mut self, client: u16, key: &str, value: &str) {
        let pairs = self.physinfo.entry(client).or_default();
        pairs.retain(|(k, _)| k != key);
        if !value.is_empty() {
            pairs.push((key.to_string(), value.to_string()));
        }
    }

    fn physics_info_string(&mut self, client: u16) -> gs_hooks::surface::PhysInfo {
        let mut out = gs_hooks::surface::PhysInfo::default();
        let text: String = self
            .physinfo
            .get(&client)
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("\\{k}\\{v}"))
            .collect();
        out.0[..text.len()].copy_from_slice(text.as_bytes());
        out
    }

    fn light_style(&mut self, style: u8, pattern: &str) {
        self.light_styles.push((style, pattern.to_string()));
    }

    fn decal_index(&mut self, name: &str) -> i32 {
        self.decals
            .iter()
            .position(|d| d.eq_ignore_ascii_case(name))
            .map_or(-1, |i| i as i32)
    }

    /// Records the TE_BSPDECAL body as PF_StaticDecal writes it, laid out the same way gs-engine's
    /// static_decal_body does.
    fn static_decal(&mut self, origin: [f32; 3], decal_index: i32, entity: u16, model_index: i32) {
        let mut body = vec![13u8];
        for f in origin {
            body.extend_from_slice(&((f64::from(f) * 8.0) as i32 as i16).to_le_bytes());
        }
        body.extend_from_slice(&(decal_index as i16).to_le_bytes());
        body.extend_from_slice(&(entity as i16).to_le_bytes());
        if entity != 0 {
            body.extend_from_slice(&(model_index as i16).to_le_bytes());
        }
        self.sent.push((MsgDest::Init, 23, body));
    }

    fn model_frames(&mut self, model_index: i32) -> i32 {
        usize::try_from(model_index)
            .ok()
            .and_then(|i| self.model_frames.get(i).copied())
            .unwrap_or(1)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_sound(
        &mut self,
        e: u16,
        channel: i32,
        sample: &str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    ) {
        self.sounds.push((
            e,
            channel,
            sample.to_string(),
            volume,
            attenuation,
            flags,
            pitch,
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_ambient_sound(
        &mut self,
        e: u16,
        pos: [f32; 3],
        sample: &str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    ) {
        self.ambient_sounds.push((
            e,
            pos,
            sample.to_string(),
            volume,
            attenuation,
            flags,
            pitch,
        ));
    }
}

/// The box `mins..maxs` swept from `start` to `end` through the solid `walls`. The trace
/// stops at the first wall it enters, with that face's normal and `hit` 0 (the world). A box
/// that starts inside a wall is `start_solid` and `all_solid` at fraction 0. A box that only
/// slides along a face, or touches an edge, is not blocked.
pub(crate) fn sweep(
    walls: &[([f32; 3], [f32; 3])],
    start: [f32; 3],
    end: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
) -> TraceResult {
    let mut best = TraceResult {
        fraction: 1.0,
        end_pos: end,
        ..TraceResult::default()
    };
    let d = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    for (wmin, wmax) in walls {
        // The wall grown by the box, so the box becomes the point `start`.
        let lo = [wmin[0] - maxs[0], wmin[1] - maxs[1], wmin[2] - maxs[2]];
        let hi = [wmax[0] - mins[0], wmax[1] - mins[1], wmax[2] - mins[2]];
        if (0..3).all(|i| lo[i] < start[i] && start[i] < hi[i]) {
            return TraceResult {
                all_solid: true,
                start_solid: true,
                fraction: 0.0,
                end_pos: start,
                ..TraceResult::default()
            };
        }
        let mut enter = f32::NEG_INFINITY;
        let mut exit = f32::INFINITY;
        let mut normal = [0.0; 3];
        let mut missed = false;
        for i in 0..3 {
            if d[i] == 0.0 {
                missed |= start[i] <= lo[i] || start[i] >= hi[i];
                continue;
            }
            let t1 = (lo[i] - start[i]) / d[i];
            let t2 = (hi[i] - start[i]) / d[i];
            let (near, far, sign) = if t1 < t2 {
                (t1, t2, -1.0)
            } else {
                (t2, t1, 1.0)
            };
            if near > enter {
                enter = near;
                normal = [0.0; 3];
                normal[i] = sign;
            }
            exit = exit.min(far);
        }
        if missed || enter >= exit || !(0.0..best.fraction).contains(&enter) {
            continue;
        }
        best = TraceResult {
            fraction: enter,
            end_pos: [
                start[0] + d[0] * enter,
                start[1] + d[1] * enter,
                start[2] + d[2] * enter,
            ],
            plane_normal: normal,
            ..TraceResult::default()
        };
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall from x 100 to 110, a tall slab across the y and z the tests use.
    const WALL: ([f32; 3], [f32; 3]) = ([100.0, -500.0, -500.0], [110.0, 500.0, 500.0]);

    #[test]
    fn a_hull_stops_at_the_wall_face_grown_by_its_box() {
        let t = sweep(&[WALL], [0.0; 3], [200.0, 0.0, 0.0], [-10.0; 3], [10.0; 3]);
        assert_eq!(t.fraction, 0.45);
        assert_eq!(t.end_pos, [90.0, 0.0, 0.0]);
        assert_eq!(t.plane_normal, [-1.0, 0.0, 0.0]);
        assert!(!t.start_solid);
    }

    #[test]
    fn a_trace_that_misses_or_slides_along_a_face_reaches_its_end() {
        let clear = sweep(&[WALL], [0.0; 3], [80.0, 0.0, 0.0], [-10.0; 3], [10.0; 3]);
        assert_eq!(clear.fraction, 1.0);
        let slide = sweep(
            &[WALL],
            [90.0, 0.0, 0.0],
            [90.0, 300.0, 0.0],
            [-10.0; 3],
            [10.0; 3],
        );
        assert_eq!(slide.fraction, 1.0);
        assert_eq!(slide.end_pos, [90.0, 300.0, 0.0]);
    }

    #[test]
    fn a_box_that_starts_in_a_wall_is_start_solid() {
        let t = sweep(&[WALL], [95.0, 0.0, 0.0], [0.0; 3], [-10.0; 3], [10.0; 3]);
        assert!(t.start_solid && t.all_solid);
        assert_eq!(t.fraction, 0.0);
    }

    #[test]
    fn the_monster_hull_uses_the_edict_box() {
        let mut eng = Double::new(4);
        eng.walls.push(WALL);
        eng.set_size(2, [-10.0, -10.0, 0.0], [10.0, 10.0, 62.0]);
        let t = eng.trace_monster_hull(2, [0.0; 3], [200.0, 0.0, 0.0], 0, Some(2));
        assert_eq!(t.end_pos, [90.0, 0.0, 0.0]);
        let line = eng.trace_line([0.0; 3], [200.0, 0.0, 0.0], 0, None);
        assert_eq!(line.end_pos, [100.0, 0.0, 0.0]);
    }
}
