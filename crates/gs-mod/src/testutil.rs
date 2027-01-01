//! A stand-in engine for the host's tests and the example plugins' tests. It keeps
//! what they read: edict serials and entity vars set by the test, user message ids
//! and the messages sent.

use gs_hooks::msg::Delta;
use gs_hooks::surface::EngineApi;
use gs_hooks::surface::{CvarHandle, CvarRef, EntVars, EventArgs, MsgDest, TraceResult};

#[derive(Default)]
pub struct MockEngine {
    /// Whether [`EngineApi::is_plain`] answers no, as with a plugin in every call.
    pub hooked: bool,
    /// What `usercmd_delta` answers.
    pub usercmd: Option<Delta>,
    pub time: f32,
    pub max_clients: u16,
    /// The serial of each edict index; `None` for a free slot.
    pub serials: Vec<Option<u32>>,
    /// The vars of each edict index; `None` for a free slot.
    pub ents: Vec<Option<EntVars>>,
    /// The user messages registered, by name, with their ids.
    pub user_msgs: Vec<(String, u8)>,
    /// The times the table of the user messages was asked for.
    pub msg_list_reads: std::cell::Cell<u32>,
    /// The userid of each client, by place: the first is player 1.
    pub userids: Vec<i32>,
    /// The times the ping of a client was asked for.
    pub client_stats_reads: std::cell::Cell<u32>,
    /// Every `message` call: destination, kind, body.
    pub messages: Vec<(MsgDest, u8, Vec<u8>)>,
    /// Every `change_level` call, as (s1, s2).
    pub level_changes: Vec<(String, Option<String>)>,
    /// The game's values that plugins read.
    pub data: gs_hooks::gamedata::Snapshot,
    /// The name of the map.
    pub map: String,
    /// The loaded models and sprites; the first has number 1.
    pub models: Vec<String>,
    /// What every entity with a model looks like.
    pub studio: Option<std::sync::Arc<gs_studio::Model>>,
    /// The files of the game folder, by path.
    pub files: std::collections::HashMap<String, Vec<u8>>,
}

impl EngineApi for MockEngine {
    fn is_plain(&self, call: gs_hooks::surface::HostCall) -> bool {
        let _ = call;
        !self.hooked
    }
    fn plugin_data(&self) -> Option<&gs_hooks::gamedata::Snapshot> {
        Some(&self.data)
    }
    fn plugin_data_mut(&mut self) -> Option<&mut gs_hooks::gamedata::Snapshot> {
        Some(&mut self.data)
    }
    fn usercmd_delta(&self) -> Option<&Delta> {
        self.usercmd.as_ref()
    }
    fn user_msg_list(&self) -> Vec<(u8, String, i8)> {
        self.msg_list_reads.set(self.msg_list_reads.get() + 1);
        let all = self.user_msgs.iter();
        all.map(|(name, id)| (*id, name.clone(), -1)).collect()
    }
    fn player_userid(&self, ent: u16) -> i32 {
        let at = usize::from(ent).checked_sub(1);
        at.and_then(|i| self.userids.get(i)).map_or(-1, |id| *id)
    }
    fn client_stats(&self, _ent: u16) -> Option<(u16, u8, f64)> {
        self.client_stats_reads
            .set(self.client_stats_reads.get() + 1);
        None
    }
    fn find_user_msg(&self, wanted: &dyn Fn(u8, &str) -> bool) -> Option<(u8, String, i8)> {
        let mut all = self.user_msgs.iter();
        all.find(|(name, id)| wanted(*id, name))
            .map(|(name, id)| (*id, name.clone(), -1))
    }
    fn load_file(&self, rel: &str) -> Option<Vec<u8>> {
        self.files.get(rel).cloned()
    }
    fn map_name(&self) -> &str {
        &self.map
    }
    fn studio_model(&self, model_index: u16) -> Option<std::sync::Arc<gs_studio::Model>> {
        self.studio.clone().filter(|_| model_index != 0)
    }
    fn time(&self) -> f32 {
        self.time
    }
    fn v_forward(&self) -> [f32; 3] {
        gs_hooks::surface::v_forward()
    }
    fn change_level(&mut self, s1: &str, s2: Option<&str>) {
        self.level_changes
            .push((s1.to_string(), s2.map(str::to_string)));
    }
    fn random_long(&mut self, lo: i32, _hi: i32) -> i32 {
        lo
    }
    fn random_float(&mut self, lo: f32, _hi: f32) -> f64 {
        lo.into()
    }
    fn max_clients(&self) -> u16 {
        self.max_clients
    }
    fn ent(&self, e: u16) -> Option<&EntVars> {
        self.ents.get(e as usize).and_then(|v| v.as_ref())
    }
    fn ent_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        self.ents.get_mut(e as usize).and_then(|v| v.as_mut())
    }
    fn serial(&self, e: u16) -> Option<u32> {
        self.serials.get(e as usize).copied().flatten()
    }
    fn create_entity(&mut self) -> Option<u16> {
        None
    }
    fn remove_entity(&mut self, _e: u16) {}
    fn find_entity_by_string(
        &mut self,
        _start: Option<u16>,
        _field: gs_hooks::surface::EntField,
        _value: &str,
    ) -> Option<u16> {
        None
    }
    fn find_entity_in_sphere(
        &mut self,
        _start: Option<u16>,
        _org: [f32; 3],
        _radius: f32,
    ) -> Option<u16> {
        None
    }
    fn precache_model(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_sound(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_generic(&mut self, _name: &str) -> u32 {
        0
    }
    fn precache_event(&mut self, _kind: i32, _name: &str) -> u16 {
        0
    }
    fn set_model(&mut self, _e: u16, _name: &str) {}
    fn model_index(&mut self, name: &str) -> i32 {
        let at = self.models.iter().position(|m| m == name);
        at.map_or(0, |at| at as i32 + 1)
    }
    fn set_size(&mut self, _e: u16, _min: [f32; 3], _max: [f32; 3]) {}
    fn set_object_box(&mut self, _e: u16, _min: [f32; 3], _max: [f32; 3]) {}
    fn set_origin(&mut self, _e: u16, _org: [f32; 3]) {}
    fn global_trace(&self) -> TraceResult {
        TraceResult::default()
    }
    fn set_global_trace(&mut self, _trace: TraceResult) {}
    fn trace_line(
        &mut self,
        _start: [f32; 3],
        _end: [f32; 3],
        _flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult::default()
    }
    fn trace_hull(
        &mut self,
        _start: [f32; 3],
        _end: [f32; 3],
        _flags: i32,
        _hull: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult::default()
    }
    fn trace_model(
        &mut self,
        _start: [f32; 3],
        _end: [f32; 3],
        _hull: i32,
        _ent: u16,
    ) -> TraceResult {
        TraceResult::default()
    }
    fn trace_monster_hull(
        &mut self,
        _ent: u16,
        _start: [f32; 3],
        _end: [f32; 3],
        _flags: i32,
        _ignore: Option<u16>,
    ) -> TraceResult {
        TraceResult::default()
    }
    fn point_contents(&mut self, _p: [f32; 3]) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, _default: &str, _flags: u32) -> CvarHandle {
        CvarHandle(0)
    }
    fn cvar_get_float(&self, _var: CvarRef<'_>) -> f32 {
        0.0
    }
    fn cvar_get_string(&self, _var: CvarRef<'_>) -> &str {
        ""
    }
    fn cvar_set_float(&mut self, _var: CvarRef<'_>, _value: f32) {}
    fn cvar_set_string(&mut self, _var: CvarRef<'_>, _value: &str) {}
    fn reg_user_msg(&mut self, name: &str, _size: i8) -> u8 {
        if let Some((_, id)) = self.user_msgs.iter().find(|(n, _)| n == name) {
            return *id;
        }
        let id = 64 + self.user_msgs.len() as u8;
        self.user_msgs.push((name.to_string(), id));
        id
    }
    fn message(&mut self, dest: MsgDest, kind: u8, body: &[u8]) {
        self.messages.push((dest, kind, body.to_vec()));
    }
    fn emit_sound(
        &mut self,
        _e: u16,
        _channel: i32,
        _sample: &str,
        _volume: f32,
        _attenuation: f32,
        _flags: i32,
        _pitch: i32,
    ) {
    }
    fn emit_ambient_sound(
        &mut self,
        _e: u16,
        _pos: [f32; 3],
        _sample: &str,
        _volume: f32,
        _attenuation: f32,
        _flags: i32,
        _pitch: i32,
    ) {
    }
    fn playback_event(
        &mut self,
        _flags: i32,
        _invoker: Option<u16>,
        _index: u16,
        _delay: f32,
        _args: EventArgs,
    ) {
    }
    fn light_style(&mut self, _style: u8, _pattern: &str) {}
    fn decal_index(&mut self, _name: &str) -> i32 {
        -1
    }
    fn static_decal(&mut self, _origin: [f32; 3], _decal: i32, _entity: u16, _model: i32) {}
    fn model_frames(&mut self, _model_index: i32) -> i32 {
        1
    }
}
