//! Map load: `SV_SpawnServer` and `SV_ActivateServer`. The engine and game
//! calls on this path go through the hook chains in `gs-hooks`.

use gs_proto::text::Text as _;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use gs_bsp::{parse_entities, Bsp, BspError, Entity};
use gs_hooks::net;
use gs_hooks::surface::{
    ClientData, Engine, EntVars, EntityState, EventArgs, GameDll, GameView, PlayerBlend,
    PmoveSettings, PrecacheKind,
};
use gs_proto::bits::BitError;
use gs_proto::crc;

use crate::cmd::{Console, Env, ServerCommands};
use crate::connect::SlotPool;
use crate::consistency::{self, ConsistencyList, ForceError};
use crate::cvars::Cvars;
use crate::decals::{self, DecalList};
use crate::edict::{
    find_by_string, find_in_sphere, set_min_max_size, BackwardsBounds, Edict, EdictTable,
    FL_CUSTOMENTITY, MOVETYPE_PUSH, SOLID_BSP,
};
use crate::frames;
use crate::fs::{GameFs, SAVE_FOLDER};
use crate::hashpak;
use crate::messages::MsgQueues;
use crate::mod_known::{Kept, KeptStudio, ModKnown};
use crate::monster_move::{self, MoveEnv};
use crate::multicast::Audience;
use crate::precache::{
    self, PrecacheError, PrecacheList, MAX_EVENTS, MAX_GENERIC, MAX_MODELS, MAX_SOUNDS,
};
use crate::precache::{default_lightstyles, Precache, RES_FATALIFMISSING};
use crate::random::EngineRandom;
use crate::resources::{
    self, Lists, ModelFiles, ResType, Resource, WadLumps, RESOURCE_MAX_COUNT, RES_CHECKFILE,
};
use crate::signon::valid_cmd;
use crate::sound::{
    pf_ambient_sound, pf_sound_args, precached, start_sound_logged, PfAmbient, PfSound, Sound,
};
use crate::world::{self, link_edict};
use gs_hooks::surface::{
    fcvar, AlertType, CvarHandle, CvarRef, EngineApi, EntField, ForceType, MsgDest, TraceResult,
};

/// Edicts in a server with no extra player slots (`NUM_EDICTS`).
pub const NUM_EDICTS: usize = 900;
/// Edicts added for each player beyond the first.
const EDICTS_PER_EXTRA_PLAYER: usize = 15;
/// First message id for user messages. This port gives user messages ids
/// 64 to 255. Lower ids are the engine's own.
const USER_MSG_FIRST: usize = 64;
const USER_MSG_LAST: usize = 255;
/// BSP header: a version, then 15 (offset, length) lump pairs.
const BSP_HEADER_LEN: usize = 4 + 8 * 15;
/// A model is fully read at map load. Keep a hostile model from making that one allocation
/// unbounded; ordinary GoldSrc BSP and studio models are far below this size.
const MAX_MODEL_FILE_BYTES: i32 = 64 * 1024 * 1024;

/// The line that Host_Error prints for `text`. The original then drops everybody and ends the
/// program; tinyhlds goes on (docs/src/server/differences.md).
pub(crate) fn host_error(text: impl fmt::Display) -> String {
    format!("Host_Error: {text}")
}

#[derive(Debug)]
pub enum SpawnError {
    Bsp(BspError),
    Precache(String),
    OutOfEdicts,
    /// The text of the Host_Error or Sys_Error that stops this map load.
    Fatal(String),
    /// The `maps/NAME.bsp` that cannot be read for its CRC.
    MapCrc(String),
    /// liblist.gam asks for the CRC of a client library that cannot be read.
    ClientCrc,
    /// No decals.wad, or one that cannot be used.
    Decals(String),
}

impl fmt::Display for SpawnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpawnError::Bsp(e) => write!(f, "bad map: {e}"),
            SpawnError::Precache(e) => f.write_str(&host_error(e)),
            SpawnError::OutOfEdicts => write!(f, "out of edicts while loading entities"),
            SpawnError::Fatal(e) => f.write_str(e),
            SpawnError::MapCrc(name) => write!(f, "Couldn't CRC server map:  {name}"),
            SpawnError::ClientCrc => {
                f.write_str("Couldn't CRC client side dll:  cl_dlls//client.dll")
            }
            SpawnError::Decals(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for SpawnError {}

/// What a client draws for a baseline entity (`ENTITY_NORMAL`, `ENTITY_BEAM`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityType {
    Normal,
    Beam,
}

/// The state a client starts from for one entity, sent in `svc_spawnbaseline`.
#[derive(Clone, Debug, PartialEq)]
pub struct Baseline {
    pub number: usize,
    pub entity_type: EntityType,
    /// The complete image the game DLL made for this entity.
    pub state: EntityState,
    /// Compatibility mirrors for callers that need the common baseline fields.
    pub modelindex: u16,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub movetype: u8,
    pub solid: u8,
}

/// A user message registered by the game (`svc_newusermsg`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserMsg {
    pub id: u8,
    pub size: i32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserMsgError {
    Full,
    SizeMismatch { name: String, have: i32, want: i32 },
}

/// Registered user messages. They survive a map change.
#[derive(Clone, Debug, Default)]
pub struct UserMsgs {
    msgs: Vec<UserMsg>,
    pending: Vec<UserMsg>,
}

impl UserMsgs {
    /// Registers `name`. A name already registered gives back its id, if the
    /// size matches.
    pub fn register(&mut self, name: &str, size: i32) -> Result<u8, UserMsgError> {
        let id = USER_MSG_FIRST + self.msgs.len();
        if id > USER_MSG_LAST {
            return Err(UserMsgError::Full);
        }
        if name.raw().len() >= 15 || size > 192 {
            return Ok(0);
        }
        if let Some(m) = self.msgs.iter().find(|m| m.name == name) {
            return Ok(m.id);
        }
        let msg = UserMsg {
            id: id as u8,
            size,
            name: name.to_string(),
        };
        self.pending.push(msg.clone());
        self.msgs.push(msg);
        Ok(id as u8)
    }

    /// SV_RegUserMsg pushes each new message at the head of the pending list, so the batch is
    /// linked newest first after the old list.
    pub fn activate(&mut self) {
        let batch = self.pending.len();
        self.pending.clear();
        let old = self.msgs.len() - batch;
        self.msgs[old..].reverse();
    }

    pub fn iter(&self) -> impl Iterator<Item = &UserMsg> {
        self.msgs.iter()
    }

    /// The registered messages in SV_SendUserReg order.
    pub fn as_slice(&self) -> &[UserMsg] {
        &self.msgs
    }
}

impl From<Vec<UserMsg>> for UserMsgs {
    /// The messages that a map has left.
    fn from(msgs: Vec<UserMsg>) -> Self {
        Self {
            msgs,
            pending: Vec::new(),
        }
    }
}

/// Server state the spawn path fills in (`server_t`, the fields used here).
pub struct Sv {
    pub name: String,
    /// Server time in seconds. A double, as `server_t::time` is in the original.
    pub time: f64,
    pub max_clients: usize,
    /// True while the map's precache lists are open.
    pub loading: bool,
    pub active: bool,
    pub models: PrecacheList,
    pub sounds: PrecacheList,
    pub generic: PrecacheList,
    pub events: PrecacheList,
    /// The decal list, read from decals.wad at activate (see `Precache::decals`).
    pub decals: DecalList,
    /// The frame count of each model slot (see `Precache::model_frames`).
    pub model_frames: Vec<i32>,
    /// The other files that the studio model of a slot uses.
    model_files: BTreeMap<usize, ModelFiles>,
    /// The `wad` key of the last map that had one (`wadpath`).
    wad_path: Option<String>,
    /// What the load of a brush model printed, and whether only a developer sees the line.
    load_lines: Vec<(bool, String)>,
    /// The text of the first Sys_Error or Host_Error that stops a map load.
    fatal: Option<String>,
    /// A MSG_INIT write that reaches the Sys_Error while the map is loading.
    pub fatal_error: Option<BitError>,
    /// The game files the map loads from.
    pub files: GameFs,
    pub edicts: EdictTable,
    pub baselines: Vec<Baseline>,
    pub resources: Vec<Resource>,
    /// The count that a handler of SV_TransferConsistencyInfo's chain gave
    /// (`g_psv.num_consistency`). None: the resources flagged for a check are counted.
    pub consistency_count: Option<usize>,
    /// The checks of `filecheck.toml`, when their files are in the resource list.
    pub filecheck: Option<Arc<crate::filecheck::MapChecks>>,
    /// The files the game forces the client to match (`g_psv.consistency_list`). Cleared
    /// with the rest of `Sv` when the next map spawns.
    pub consistency: ConsistencyList,
    pub lightstyles: Vec<String>,
    pub user_msgs: UserMsgs,
    /// The message buffers `EngineApi::message` fills.
    pub msgs: MsgQueues,
    /// The Cbuf_AddText text of the settle frames of SV_ActivateServer (SERVER_COMMAND and
    /// CHANGE_LEVEL), for the running server's console.
    pub(crate) server_cmds: ServerCommands,
    /// Whether a settle frame queued a `changelevel`, which PF_changelevel_I's spawn
    /// count check lets through once per map.
    pub changelevel_queued: bool,
    /// Precache failures seen during the load, reported when the load ends.
    pub errors: Vec<PrecacheError>,
    /// `gpGlobals->cdAudioTrack`, set by CWorld::KeyValue's `sounds` key.
    pub cd_audio_track: i32,
    pub map_crc: u32,
    /// `mod_known`, which every map shares.
    pub mod_known: ModKnown,
    /// Whether `developer` asks for the `loading` lines.
    says_loading: bool,
    /// `g_psv.clientdllmd5`, zero without `clientcrccheck`.
    pub client_dll_md5: [u8; 16],
    /// The loaded map, for player movement traces. None until a map loads.
    pub world: Option<Arc<Bsp>>,
    /// See `Server::allow_missing_models`.
    models_optional: bool,
}

/// What a model is made from.
enum ModelRead {
    /// The file, read now.
    New(Vec<u8>),
    /// What an earlier map kept of it, which the loaders do not see again.
    Kept(Kept),
}

impl Sv {
    fn new(map: &str, max_clients: usize, max_edicts: usize, time: f64) -> Self {
        Sv {
            name: map.to_string(),
            time,
            max_clients,
            loading: true,
            active: false,
            models: PrecacheList::new("model", MAX_MODELS),
            sounds: PrecacheList::new("sound", MAX_SOUNDS),
            generic: PrecacheList::new("generic", MAX_GENERIC),
            events: PrecacheList::new("event", MAX_EVENTS),
            decals: DecalList::default(),
            model_frames: Vec::new(),
            model_files: BTreeMap::new(),
            wad_path: None,
            load_lines: Vec::new(),
            fatal: None,
            fatal_error: None,
            files: GameFs::default(),
            edicts: EdictTable::new(max_clients, max_edicts),
            baselines: Vec::new(),
            resources: Vec::new(),
            consistency_count: None,
            filecheck: None,
            consistency: ConsistencyList::default(),
            lightstyles: default_lightstyles(),
            user_msgs: UserMsgs::default(),
            msgs: MsgQueues::new(max_clients),
            server_cmds: ServerCommands::default(),
            changelevel_queued: false,
            errors: Vec::new(),
            cd_audio_track: 0,
            map_crc: 0,
            client_dll_md5: [0; 16],
            mod_known: ModKnown::default(),
            says_loading: false,
            world: None,
            models_optional: false,
        }
    }

    /// Reads the file of the model in slot `index`: its box, its frame count, and the model
    /// itself for a studio model. The map and its `*N` parts come from the map load. A missing
    /// file stops this map load, while a malformed or oversized standalone model stays empty.
    ///
    /// The table has no limit of 1024 models. A corrupt file, or one of an unknown type or version,
    /// stops the original. Here the model has no shape and the map goes on.
    ///
    /// It reads the files of the sequence groups, here with the model and there at the first use.
    ///
    /// A studio model of another version is an empty one, without hitboxes and sequences. The
    /// textures are for the renderer.
    fn load_model(&mut self, index: usize) {
        match self.read_model(index) {
            Some((name, ModelRead::New(file))) => self.parse_model(index, &name, &file),
            Some((name, ModelRead::Kept(kept))) => self.use_kept_model(index, &name, &kept),
            None => {}
        }
    }

    /// Adds `name` to the model list. Gives its index, and the slot to load if it is new.
    fn add_model(&mut self, name: &str) -> (u32, Option<usize>) {
        let next = self.models.len();
        let r = precache::precache_model(&mut self.models, self.loading, name);
        let new = (self.models.len() > next).then_some(next);
        (self.record(r), new)
    }

    /// The name and the file of the model in slot `index`, for a model with its own file.
    fn read_model(&mut self, index: usize) -> Option<(String, ModelRead)> {
        let name = self
            .models
            .name(index)
            .filter(|name| index > 1 && !name.starts_with('*'))?
            .to_owned();
        let name = name.as_str();
        // A game precache tracks the CRC (PF_precache_model).
        if let Some(kept) = self.mod_known.cached(name, true) {
            return Some((name.to_owned(), ModelRead::Kept(kept)));
        }
        let length = self.files.file_size(name);
        if length < 0 {
            self.missing_model(name);
            return None;
        }
        if length > MAX_MODEL_FILE_BYTES {
            self.load_lines
                .push((false, format!("Mod_LoadModel: {name} is too large\n")));
            return None;
        }
        let Ok(file) = self.files.read(name) else {
            self.missing_model(name);
            return None;
        };
        match self.mod_known.load(name, true, &file) {
            Ok(loads) => self.note_loading(loads, name),
            Err(text) => {
                if self.errors.is_empty() && self.fatal.is_none() {
                    self.fatal = Some(text);
                }
                return None;
            }
        }
        Some((name.to_owned(), ModelRead::New(file)))
    }

    /// The `loading` line of `developer 2`.
    fn note_loading(&mut self, loads: bool, name: &str) {
        if loads && self.says_loading {
            self.load_lines.push((true, format!("loading {name}\n")));
        }
    }

    /// Fills slot `index` with a model that an earlier map loaded.
    fn use_kept_model(&mut self, index: usize, name: &str, kept: &Kept) {
        match kept {
            Kept::File(file) => self.parse_model(index, name, file),
            Kept::Studio(studio) => {
                self.models.set_model_bounds(index, None);
                self.set_studio_model(index, studio);
            }
        }
    }

    /// Puts a studio model that was parsed in slot `index`.
    fn set_studio_model(&mut self, index: usize, studio: &KeptStudio) {
        self.model_frames.resize(index, 1);
        self.model_frames.push(studio.frames);
        self.models.set_model_ref(index, world::ModelRef::Studio);
        if let Some(files) = &studio.files {
            self.model_files.insert(index, files.clone());
        }
        (self.edicts.studio).set_model(index, Arc::clone(&studio.model));
    }

    /// Takes the box, the frame count and the shape of slot `index` from the bytes of its file.
    fn parse_model(&mut self, index: usize, name: &str, file: &[u8]) {
        self.models
            .set_model_bounds(index, precache::model_bounds(file));
        self.model_frames.resize(index, 1);
        self.model_frames.push(frames::frame_count(file));
        // Mod_LoadModel selects the loader from the four-byte header. Unknown and short headers
        // take its default brush branch. IDPO is the old Quake alias loader; IDSP and IDST are the
        // sprite and studio loaders.
        match file.get(..4) {
            Some(b"IDPO") => {
                self.mod_known.keep_file(name, file);
                self.models.set_model_ref(index, world::ModelRef::Other);
            }
            Some(b"IDSP") => {
                let version = file
                    .get(4..8)
                    .and_then(|v| <[u8; 4]>::try_from(v).ok())
                    .map(i32::from_le_bytes);
                match version {
                    Some(2) => self.edicts.studio.set_sprite(index),
                    Some(version) => self.load_lines.push((
                        false,
                        format!(
                            "Mod_LoadSpriteModel: {name} has wrong version number ({version} should be 2)\n"
                        ),
                    )),
                    None => {}
                }
            }
            Some(b"IDST") => {
                self.models.set_model_ref(index, world::ModelRef::Studio);
                let files = resources::model_files(file);
                let version = file
                    .get(4..8)
                    .and_then(|v| <[u8; 4]>::try_from(v).ok())
                    .map(i32::from_le_bytes);
                let group = |name: &str| self.files.read(&name.replace('\\', "/")).ok();
                if version == Some(10) {
                    if let Ok(model) = gs_studio::Model::parse_with_groups(file, group) {
                        let frames = frames::frame_count(file);
                        let studio = self.mod_known.keep_studio(name, file, model, files, frames);
                        return self.set_studio_model(index, &studio);
                    }
                    self.load_lines
                        .push((false, format!("Mod_LoadStudioModel: {name} is malformed\n")));
                } else {
                    self.edicts.studio.set_empty_model(index);
                }
                self.mod_known.keep_file(name, file);
                if let Some(files) = files {
                    self.model_files.insert(index, files);
                }
            }
            _ => match Bsp::parse_layout(file, self.files.is_bshift()) {
                Ok(bsp) => {
                    let Some(first) = bsp.models.first().copied() else {
                        self.load_lines
                            .push((false, format!("Mod_LoadBrushModel: {name} has no models\n")));
                        return;
                    };
                    self.mod_known.submodels(bsp.models.len());
                    let bsp = Arc::new(bsp);
                    self.models
                        .set_model_bounds(index, Some((first.mins, first.maxs)));
                    self.models
                        .set_model_ref(index, world::ModelRef::ExternalBrush(Arc::clone(&bsp)));
                    let loaded = load_wads(
                        self,
                        |sv| sv,
                        &bsp,
                        |sv, wad| {
                            Engine::precache_generic(sv, wad);
                        },
                    );
                    let first = self.errors.is_empty() && self.fatal.is_none();
                    if let (true, Err(text)) = (first, loaded) {
                        self.fatal = Some(text);
                    }
                }
                Err(error) => self
                    .load_lines
                    .push((false, brush_model_error(name, &error))),
            },
        }
    }

    /// `Mod_LoadModel` calls Sys_Error for an absent model. The existing map-change error path
    /// keeps the old running map, but the failed load itself must still stop here.
    fn missing_model(&mut self, name: &str) {
        if !self.models_optional && self.errors.is_empty() && self.fatal.is_none() {
            self.fatal = Some(format!("Mod_LoadModel: {name} not found"));
        }
    }

    /// Prints what the load of a brush model wrote for the console.
    fn print_load_lines(&mut self, cvars: &mut Cvars) {
        for (developer, line) in self.load_lines.drain(..) {
            if developer {
                cvars.con_dprintf(&line);
            } else {
                cvars.log_mut().con_safe_printf(&line);
            }
        }
    }

    /// Whether the generic list took its last name. The original stops with Host_Error at the next.
    fn generic_full(&self) -> bool {
        matches!(self.errors.last(), Some(PrecacheError::Full { .. }))
    }

    /// Returns the first map-load error in the order that stops the original engine.
    fn finish_load(&mut self) -> Result<(), SpawnError> {
        if let Some(text) = self.fatal.take() {
            return Err(SpawnError::Fatal(text));
        }
        match self.errors.first() {
            Some(e) => Err(SpawnError::Precache(e.to_string())),
            None => Ok(()),
        }
    }

    /// A copy of the four precache lists, for the sign-on state.
    pub fn precache(&self) -> Precache {
        Precache {
            models: self.models.clone(),
            sounds: self.sounds.clone(),
            generic: self.generic.clone(),
            events: self.events.clone(),
            decals: self.decals.clone(),
            lightstyles: self.lightstyles.clone(),
            model_frames: self.model_frames.clone(),
        }
    }

    /// See [`EngineApi::precache_check`].
    fn precache_check(&self, kind: PrecacheKind, name: &str) -> Result<(), String> {
        if !self.loading {
            return Err("precaching is possible only while the map loads".to_string());
        }
        let (list, max, what, dir) = match kind {
            PrecacheKind::Model => (&self.models, MAX_MODELS, "model", ""),
            PrecacheKind::Sound => (&self.sounds, MAX_SOUNDS, "sound", "sound/"),
            PrecacheKind::Generic => (&self.generic, MAX_GENERIC, "generic file", ""),
            PrecacheKind::Event => (&self.events, MAX_EVENTS, "event", ""),
        };
        if list.find(name).is_some() {
            return Ok(());
        }
        if list.len() >= max {
            return Err(format!(
                "cannot precache {name}: the game's limit of {max} {what} entries is reached"
            ));
        }
        if self.files.file_size(&format!("{dir}{name}")) < 0 {
            return Err(format!(
                "cannot precache {name}: {dir}{name} does not exist"
            ));
        }
        Ok(())
    }

    fn record(&mut self, r: Result<u32, PrecacheError>) -> u32 {
        match r {
            Ok(i) => i,
            Err(e) => {
                self.errors.push(e);
                0
            }
        }
    }
}

impl Engine for Sv {
    fn precache_model(&mut self, name: &str) -> u32 {
        let (index, new) = self.add_model(name);
        if let Some(new) = new {
            self.load_model(new);
        }
        index
    }

    fn precache_sound(&mut self, name: &str) -> u32 {
        let r = precache::precache_sound(&mut self.sounds, self.loading, name);
        self.record(r)
    }

    fn precache_generic(&mut self, name: &str) -> u32 {
        let r = precache::precache_generic(
            &mut self.generic,
            &self.sounds,
            &self.models,
            self.loading,
            name,
        );
        self.record(r)
    }

    fn precache_event(&mut self, _kind: i32, name: &str) -> u16 {
        let r = precache::precache_event(&mut self.events, self.loading, name);
        self.record(r) as u16
    }
}

/// Opens the wads that the brush model `bsp` reads its textures from (Mod_LoadTextures) and looks
/// for the textures. One without a `wad` key uses the key of the model before it. `precache` lists
/// a wad for download. The error is the text of Sys_Error.
fn load_wads<S>(
    host: &mut S,
    sv: fn(&mut S) -> &mut Sv,
    bsp: &Bsp,
    mut precache: impl FnMut(&mut S, &str),
) -> Result<(), String> {
    if let Some(path) = resources::wad_path(bsp) {
        sv(host).wad_path = Some(path.to_string());
    }
    let Some(path) = sv(host).wad_path.clone() else {
        return Ok(());
    };
    if !bsp.textures.iter().flatten().any(|t| t.in_wad) {
        return Ok(());
    }
    let mut lumps = WadLumps::default();
    for wad in resources::wad_names(&path) {
        if wad.listed {
            precache(host, &wad.name);
        }
        let sv = sv(host);
        let mut print = |line| sv.load_lines.push((true, line));
        lumps.open(&sv.files, &wad.name, &mut print)?;
    }
    let sv = sv(host);
    lumps.find_textures(bsp, &mut |line| sv.load_lines.push((false, line)))
}

/// The engine's chains: those of `Net`, which `Deref` gives, and the two of the user ids,
/// whose handlers get no engine.
#[derive(Default)]
pub struct EngineHooks {
    pub net: net::Hooks<()>,
    pub get_id_string: gs_hooks::ids::get_id_string::Chain<()>,
    pub compare_user_id: gs_hooks::ids::compare_user_id::Chain<()>,
    /// SV_StudioSetupBones, which each map's traces take.
    pub setup_bones: crate::studio_trace::BonesChain,
}

impl std::ops::Deref for EngineHooks {
    type Target = net::Hooks<()>;
    fn deref(&self) -> &Self::Target {
        &self.net
    }
}

impl std::ops::DerefMut for EngineHooks {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.net
    }
}

/// A view of the engine with its chains, for a dispatch from outside the two views.
pub struct Chains<'a> {
    pub hooks: &'a EngineHooks,
    pub eng: &'a mut dyn EngineApi,
}

impl gs_hooks::NetState for Chains<'_> {
    fn net_hooks(&self) -> &net::Hooks<()> {
        self.hooks
    }

    fn net_engine(&mut self, f: &mut dyn FnMut(&net::Hooks<()>, &mut dyn EngineApi)) {
        f(self.hooks, self.eng)
    }
}

/// A change that the Registrar asks of the server's `EngineHooks`. It cannot reach them while
/// a plugin loads, as the engine that the plugin calls reads them then.
pub type EngineEdit = Box<dyn FnOnce(&mut EngineHooks) + Send>;

impl gs_hooks::NetState for LoadApi<'_> {
    fn net_hooks(&self) -> &net::Hooks<()> {
        self.hooks
    }

    fn net_engine(&mut self, f: &mut dyn FnMut(&net::Hooks<()>, &mut dyn EngineApi)) {
        let hooks = self.hooks;
        f(hooks, self);
    }
}

/// GetEntityInit inside its chain (`EngineApi::entity_init`).
pub(crate) fn entity_init<'a, S: gs_hooks::NetState>(
    state: &mut S,
    classname: &'a str,
    found: bool,
) -> Option<Cow<'a, str>> {
    if state.net_hooks().get_entity_init.is_empty() {
        return found.then_some(Cow::Borrowed(classname));
    }
    net::get_entity_init::dispatch_split(state, classname, |_, name| {
        found.then(|| name.to_string())
    })
    .map(Cow::Owned)
}

impl<G: GameDll + GameView> gs_hooks::NetState for Server<G> {
    fn net_hooks(&self) -> &net::Hooks<()> {
        &self.engine_hooks
    }

    fn net_engine(&mut self, f: &mut dyn FnMut(&net::Hooks<()>, &mut dyn EngineApi)) {
        self.load_api().net_engine(f);
    }
}

/// A volume or an attenuation that a handler may have changed. The game's own value goes on
/// as it is, out of range too; a handler's is kept from 0 to `most`, and one that is no
/// number gives the game's.
pub(crate) fn changed(now: f32, before: f32, most: f32) -> f32 {
    if now.to_bits() == before.to_bits() || !now.is_finite() {
        before
    } else {
        now.clamp(0.0, most)
    }
}

/// The answer of an entity search, which a handler of its chain may have changed. One
/// that is not past `start` ends the search: the game walks on from every answer, so it
/// would go around for ever.
pub(crate) fn past(start: Option<u16>, found: Option<u16>) -> Option<u16> {
    found.filter(|&e| start.is_none_or(|s| e > s))
}

/// The index of a precache call, which a handler of its chain may have changed. 0 for one
/// that is past the table.
fn precache_index(index: u32, max: usize) -> u32 {
    if (index as usize) < max {
        index
    } else {
        0
    }
}

/// The edict `e` if it is in use. None for a free slot or a number past `num_edicts`.
pub(crate) fn edict_mut(edicts: &mut EdictTable, e: u16) -> Option<&mut Edict> {
    let i = usize::from(e);
    if i >= edicts.num_edicts {
        return None;
    }
    edicts.edicts.get_mut(i).filter(|x| !x.free)
}

/// The texts with which the original stops the server. This one goes on and prints them.
pub(crate) const BACKWARDS_BOUNDS: &str = "Host_Error: SetMinMaxSize: backwards mins/maxs\n";
pub(crate) const NO_FREE_EDICTS: &str = "ED_Alloc_internal: no free edicts\n";

/// The text for a `set_model` with a model that was not precached. An empty name is slot 0.
pub(crate) fn no_precache(
    edicts: &EdictTable,
    models: &PrecacheList,
    e: u16,
    name: &str,
) -> Option<String> {
    let taken = edicts
        .edicts
        .get(usize::from(e))
        .is_some_and(|edict| !edict.free);
    (taken && !name.is_empty() && models.find(name).is_none())
        .then(|| host_error(format_args!("PF_setmodel_I: no precache: {name}\n\n")))
}

/// `pfnSetModel`, PF_setmodel_I. The index is the model's precache slot. The edict takes the loaded
/// model's bounds and is linked. Returns what `link_edict` does. During a map load backwards bounds
/// return `SpawnError::Fatal` to the failed-level-change path; on an original dedicated server,
/// Host_Error reaches Sys_Error and exits. The running-server API prints the text and leaves the
/// edict unchanged. An unprecached model becomes index 0, which shows nothing, and `no_precache`
/// gives the text for the console.
pub(crate) fn set_model(
    edicts: &mut EdictTable,
    models: &PrecacheList,
    world: Option<&Bsp>,
    e: u16,
    name: &str,
) -> Result<bool, BackwardsBounds> {
    if let Some(ed) = edict_mut(edicts, e) {
        let index = models.find(name).unwrap_or(0);
        let bounds = model_bounds(models, world, index).unwrap_or(([0.0; 3], [0.0; 3]));
        set_min_max_size(&mut ed.v, bounds.0, bounds.1)?;
        ed.v.modelindex = index as u16;
        ed.v.model = name.to_string();
        if let Some(bsp) = world {
            return Ok(link_edict(usize::from(e), edicts, bsp));
        }
    }
    Ok(false)
}

fn model_bounds(
    models: &PrecacheList,
    world: Option<&Bsp>,
    index: usize,
) -> Option<([f32; 3], [f32; 3])> {
    let name = models.name(index)?;
    if let Some(i) = name.strip_prefix('*').and_then(|n| n.parse::<usize>().ok()) {
        let m = world?.models.get(i)?;
        return Some((m.mins, m.maxs));
    }
    if index == 1 {
        // Slot 1 is the map. Mod_LoadBrushModel gives it submodel 0's bounds.
        let m = world?.models.first()?;
        return Some((m.mins, m.maxs));
    }
    models.model_bounds(index)
}

/// `pfnSetSize`, PF_setsize_I: sets the hull and links the edict. Returns what `link_edict`
/// does. During a map load backwards bounds return `SpawnError::Fatal` to the
/// failed-level-change path; an original dedicated server exits through Host_Error and Sys_Error.
/// The running-server API prints the text and leaves the edict unchanged.
pub(crate) fn set_size(
    edicts: &mut EdictTable,
    world: Option<&Bsp>,
    e: u16,
    min: [f32; 3],
    max: [f32; 3],
) -> Result<bool, BackwardsBounds> {
    if let Some(ed) = edict_mut(edicts, e) {
        set_min_max_size(&mut ed.v, min, max)?;
        if let Some(slot) = usize::from(e)
            .checked_sub(1)
            .filter(|&s| s < crate::unlag::MAX_CLIENTS)
        {
            edicts.rewound_boxes.set(slot, false);
        }
        if let Some(bsp) = world {
            return Ok(link_edict(usize::from(e), edicts, bsp));
        }
    }
    Ok(false)
}

/// `pfnSetOrigin`, PF_setorigin_I: sets the origin and links the edict. Returns what
/// `link_edict` does.
pub(crate) fn set_origin(
    edicts: &mut EdictTable,
    world: Option<&Bsp>,
    e: u16,
    org: [f32; 3],
) -> bool {
    if let Some(ed) = edict_mut(edicts, e) {
        ed.v.origin = org;
        if let Some(bsp) = world {
            return link_edict(usize::from(e), edicts, bsp);
        }
    }
    false
}

/// The map-load view of the engine: `EngineApi` over `Sv`. Precache calls
/// dispatch through the engine's chains.
pub struct LoadApi<'a> {
    pub sv: &'a mut Sv,
    pub hooks: &'a EngineHooks,
    pub cvars: &'a mut Cvars,
    /// The engine's one generator, the same stream the sim draws from.
    pub random: &'a mut EngineRandom,
    /// The server's command buffer, where the game's SERVER_COMMAND text goes.
    pub console: &'a mut Console,
}

impl LoadApi<'_> {
    /// Runs `f` with the server as the movement of the object `ent` sees it. False with no
    /// map or no such object.
    fn with_move_env(
        &mut self,
        ent: u16,
        touched: &mut Vec<(u16, u16)>,
        f: impl FnOnce(&mut MoveEnv, usize) -> bool,
    ) -> bool {
        if self.ent(ent).is_none() {
            return false;
        }
        let Some(bsp) = self.sv.world.as_deref() else {
            return false;
        };
        let mut env = MoveEnv {
            bsp,
            models: self.sv.models.model_refs(),
            edicts: &mut self.sv.edicts,
            cvars: &mut *self.cvars,
            random: &mut *self.random,
            group_op: self.sv.msgs.groupop,
            group_mask: &mut self.sv.msgs.groupmask,
            // No global trace is read from a map that loads.
            trace_ent: &mut 0,
            enemy: None,
            touched,
        };
        f(&mut env, usize::from(ent))
    }

    fn set_client_maxspeed_port(&mut self, ent: u16, speed: f32) {
        if ent < 1 || ent > self.max_clients() {
            self.server_print("tried to PF_SetClientMaxspeed a non-client\n");
        }
        if let Some(v) = self.ent_mut(ent) {
            v.maxspeed = speed;
        }
    }

    /// A trace result that a hook may have edited: no number that is not finite, no object
    /// that is not there.
    fn checked_trace(&self, hooked: bool, mut t: TraceResult) -> TraceResult {
        if hooked {
            t.sanitize(|e| self.ent(e).is_some());
        }
        t
    }

    /// `Engine::precache_model`, with the load of a new model inside its loader's chain.
    fn add_and_load_model(&mut self, name: &str) -> u32 {
        if self.hooks.load_brush_model.is_empty() && self.hooks.load_studio_model.is_empty() {
            return Engine::precache_model(self.sv, name);
        }
        let (index, new) = self.sv.add_model(name);
        if let Some(new) = new {
            self.load_model(new);
        }
        index
    }

    /// Mod_LoadModel's choice of a loader, by the four-byte header of the file.
    fn load_model(&mut self, index: usize) {
        let (name, file) = match self.sv.read_model(index) {
            Some((name, ModelRead::New(file))) => (name, file),
            Some((name, ModelRead::Kept(kept))) => {
                return self.sv.use_kept_model(index, &name, &kept);
            }
            None => return,
        };
        match file.get(..4) {
            // The alias and the sprite loaders have no chain.
            Some(b"IDPO" | b"IDSP") => self.sv.parse_model(index, &name, &file),
            Some(b"IDST") => {
                net::load_studio_model::dispatch_split(self, &name, &file, |api, name, data| {
                    api.sv.parse_model(index, name, data)
                })
            }
            _ => net::load_brush_model::dispatch_split(self, &name, &file, |api, name, data| {
                api.sv.parse_model(index, name, data);
            }),
        }
    }

    /// Prints SV_LinkEdict's notice for an edict that `link_edict` found to have no model.
    fn linked(&mut self, e: u16, no_model: bool) {
        if no_model {
            let classname = &self.sv.edicts.edicts[usize::from(e)].v.classname;
            self.cvars.no_model_notice(classname);
        }
    }

    fn precache_model_files(&mut self) {
        let sounds = self
            .cvars
            .float(CvarRef::Name("sv_auto_precache_sounds_in_models"))
            != 0.0;
        let parts = self.sv.world.as_ref().map_or(0, |bsp| bsp.models.len());
        for (index, files) in std::mem::take(&mut self.sv.model_files) {
            let name = |i| self.sv.models.name(i).unwrap_or_default();
            // The original stops at a `*N` that the map does not have.
            let no_part = |name: &str| {
                let part = name.strip_prefix('*').map(|n| n.parse::<usize>());
                part.is_some_and(|n| n.map_or(true, |n| n >= parts))
            };
            if (1..index).any(|i| no_part(name(i))) || self.sv.generic_full() {
                return;
            }
            if files.textures_apart {
                let name = name(index).to_string();
                self.precache_model_texture(&name);
            }
            for group in &files.seq_groups {
                self.precache_generic(&group.replace('\\', "/"));
            }
            for sound in files.sounds.iter().filter(|_| sounds) {
                self.precache_generic(&format!("sound/{sound}"));
            }
        }
    }

    fn precache_model_texture(&mut self, model: &str) {
        let base = model.len().checked_sub(".mdl".len());
        let Some(base) = base.and_then(|len| model.get(..len)) else {
            return;
        };
        if model.len() > precache::MAX_QPATH - 2 {
            return;
        }
        let mut name = format!("{base}T.mdl");
        if self.sv.files.resolve(&name).is_none() {
            name = format!("{base}t.mdl");
        }
        self.precache_generic(&name);
    }

    fn precache_res_file(&mut self) {
        // COM_StripExtension cuts at the first dot of the file's name.
        let map = format!("maps/{}", self.sv.name).replace('\\', "/");
        let file = map.rfind('/').map_or(0, |slash| slash + 1);
        let end = map[file..].find('.').map_or(map.len(), |dot| file + dot);
        let res = format!("{}.res", &map[..end]);
        let Ok(bytes) = self.sv.files.read(&res) else {
            return;
        };
        let line = "----------------------------------\n";
        self.cvars.con_dprintf(&format!("Precaching from {res}\n"));
        self.cvars.con_dprintf(line);
        for name in resources::resource_lines(&bytes) {
            let name = gs_proto::text::decode(name);
            if let Some(refusal) = resources::refusal(&name) {
                self.cvars.log_mut().print(&refusal);
                continue;
            }
            if self.sv.files.resolve(&name).is_none() {
                self.cvars.log_mut().print(&format!(
                    "WARNING: resource '{name}' from '{res}' not found!\n"
                ));
            }
            self.precache_generic(&name);
            if self.sv.generic_full() {
                break;
            }
            self.cvars.con_dprintf(&format!("  {name}\n"));
        }
        self.cvars.con_dprintf(line);
    }

    fn precache_sky(&mut self) -> bool {
        let sky = self.cvars.string(CvarRef::Name("sv_skyname")).to_string();
        let file = |side: &str, ext: &str| format!("gfx/env/{sky}{side}.{ext}");
        let exts = ["tga", "bmp"];
        let Some(ext) = exts
            .iter()
            .find(|ext| self.sv.files.resolve(&file("bk", ext)).is_some())
        else {
            return false;
        };
        for side in ["bk", "dn", "ft", "lf", "rt", "up"] {
            self.precache_generic(&file(side, ext));
        }
        true
    }

    fn precache_map_files(&mut self) {
        let sky = CvarRef::Name("sv_skyname");
        if self.cvars.string(sky).is_empty() || !self.precache_sky() {
            self.cvar_set_string(sky, "desert");
            self.precache_sky();
        }
        let map = self.sv.name.clone();
        let overview = format!("overviews/{map}.txt");
        if self.sv.files.resolve(&overview).is_some() {
            self.precache_generic(&overview);
            self.precache_generic(&format!("overviews/{map}.bmp"));
        }
        let briefing = format!("maps/{map}.txt");
        if self.sv.files.resolve(&briefing).is_some() {
            self.precache_generic(&briefing);
        }
        let detail = format!("maps/{map}_detail.txt");
        let Ok(bytes) = self.sv.files.read(&detail) else {
            return;
        };
        self.precache_generic(&detail);
        for name in resources::detail_textures(&bytes) {
            let file = format!("gfx/{name}.tga");
            if self.sv.files.resolve(&file).is_some() {
                self.precache_generic(&file);
            } else {
                self.cvars.log_mut().print(&format!(
                    "WARNING: detail texture '{file}' for map '{map}' not found!\n"
                ));
            }
            if self.sv.generic_full() {
                return;
            }
        }
    }

    /// The globals and cvars the traces read.
    fn trace_vars(&self) -> world::TraceVars {
        world::TraceVars::read(self.sv.msgs.groupop, self.sv.msgs.groupmask, self.cvars)
    }
}

impl LoadApi<'_> {
    /// Sets the fatal map-load error only when no earlier error already stopped the load.
    fn backwards_bounds(&mut self) {
        if self.sv.fatal.is_none() && self.sv.errors.is_empty() {
            self.sv.fatal = Some(BACKWARDS_BOUNDS.trim_end().to_string());
        }
    }

    fn send(&mut self, dest: MsgDest, kind: u8, body: &[u8]) {
        // No client is spawned while the map loads, so no player slot is active.
        let aud = Audience {
            edicts: &self.sv.edicts,
            active: &[],
            world: self.sv.world.as_deref(),
        };
        self.sv
            .msgs
            .write(self.sv.user_msgs.as_slice(), &aud, dest, kind, body);
        self.sv
            .msgs
            .print_notices(self.sv.user_msgs.as_slice(), self.cvars);
    }
}

impl LoadApi<'_> {
    /// SV_StartSound, through its chain. `one` is MSG_FL_ONE.
    pub(crate) fn start_sound(&mut self, one: bool, s: &Sound<'_>) {
        net::sv_start_sound::dispatch_split(
            self,
            i32::from(one),
            s.ent as u16,
            s.channel,
            s.sample,
            s.volume,
            s.attenuation,
            s.flags as i32,
            s.pitch,
            |api, one, entity, channel, sample, volume, attenuation, flags, pitch| {
                let s = Sound {
                    ent: usize::from(entity),
                    channel,
                    sample,
                    volume,
                    attenuation,
                    flags: flags as u32,
                    pitch,
                    origin: [0.0; 3],
                };
                let aud = Audience {
                    edicts: &api.sv.edicts,
                    active: &[],
                    world: api.sv.world.as_deref(),
                };
                start_sound_logged(
                    &mut api.sv.msgs,
                    &aud,
                    precached(&api.sv.sounds),
                    &s,
                    one != 0,
                    |line| api.cvars.log_mut().print(line),
                );
            },
        );
    }

    /// ED_Alloc, through its chain.
    fn ed_alloc(&mut self) -> Option<u16> {
        net::ed_alloc::dispatch_split(self, |api| {
            let new = api.sv.edicts.alloc(api.sv.time);
            if new.is_err() {
                api.sv.msgs.print_stop(api.cvars, NO_FREE_EDICTS);
            }
            new.ok().map(|i| i as u16)
        })
        // A handler's answer that names no edict is none.
        .filter(|&e| usize::from(e) < self.sv.edicts.num_edicts)
    }

    /// ED_Free, through its chain. `release` drops the game's private data.
    pub(crate) fn ed_free(&mut self, e: u16, time: f64, release: impl FnOnce(&mut Self, u16)) {
        net::ed_free::dispatch_split(self, e, |api, e| {
            release(api, e);
            if usize::from(e) < api.sv.edicts.num_edicts {
                api.sv.edicts.free(usize::from(e), time);
            }
        });
    }

    /// As `SignonApi::hooked_cvar`.
    fn hooked_cvar(&self, var: CvarRef<'_>) -> Option<String> {
        if self.hooks.cvar_direct_set.is_empty() {
            return None;
        }
        Some(self.cvars.get(var)?.name().to_owned())
    }

    fn direct_set(&mut self, var: CvarRef<'_>, name: &str, value: &str) {
        net::cvar_direct_set::dispatch_split(self, name, value, |api, _, value| {
            api.cvars.set_string(var, value);
            api.sv.edicts.studio.sync_cvars(api.cvars);
        });
    }
}

impl EngineApi for LoadApi<'_> {
    fn localinfo_value(&self, key: &str) -> String {
        self.cvars.localinfo_value(key)
    }

    fn precache_check(&self, kind: PrecacheKind, name: &str) -> Result<(), String> {
        self.sv.precache_check(kind, name)
    }

    fn entity_init<'a>(&mut self, classname: &'a str, found: bool) -> Option<Cow<'a, str>> {
        crate::spawn::entity_init(self, classname, found)
    }

    fn time(&self) -> f32 {
        self.sv.time as f32
    }

    fn v_forward(&self) -> [f32; 3] {
        gs_hooks::surface::v_forward()
    }

    /// END_SECTION: Host_EndSection queues `disconnect` after its line.
    fn end_section(&mut self, section: &str) {
        match crate::svcmd::end_section_notice(section) {
            Some((true, line)) => self.cvars.con_dprintf(line),
            Some((false, line)) => self.server_print(line),
            None => {}
        }
        if !self.console.queue(b"\ndisconnect\n") {
            self.server_print("Cbuf_AddText: overflow\n");
        }
    }

    fn server_command(&mut self, text: &str) {
        if !valid_cmd(text) {
            self.server_print(&format!("Error, bad server command {text}\n"));
        } else if !self.console.queue(&text.raw()) {
            self.server_print("Cbuf_AddText: overflow\n");
        }
    }

    fn add_server_command(&mut self, name: &str) {
        if let Some(line) = self.console.add_game_command(self.cvars, name) {
            self.server_print(&line);
        }
    }

    /// The commands that read the players have no server to read: none is in yet.
    fn server_execute(&mut self) {
        let mut out = String::new();
        let redirecting = self.cvars.log().redirecting();
        self.console.execute(&mut Env {
            cvars: self.cvars,
            files: Some(&self.sv.files),
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        });
        if redirecting {
            self.cvars.log_mut().print(&out);
        } else {
            let output = self.console.take_output();
            if output.is_empty() {
                self.cvars.log_mut().print(&out);
            } else {
                for output in output {
                    if output.level == crate::log::Level::Info {
                        self.cvars.log_mut().print(&output.text);
                    } else {
                        self.cvars.log().print_redirected(&output.text);
                    }
                }
            }
        }
    }

    fn server_print(&mut self, text: &str) {
        let text = text.raw().into_owned();
        self.cvars.log_mut().server_print(&text);
    }

    /// No game code changes the level while a map loads, so the call is dropped here.
    fn change_level(&mut self, _s1: &str, _s2: Option<&str>) {}

    fn map_name(&self) -> &str {
        &self.sv.name
    }

    fn is_map_valid(&mut self, name: &str) -> bool {
        net::is_map_valid::dispatch_split(self, name, |eng, n| eng.is_map_valid_port(n))
    }

    fn load_file(&self, rel: &str) -> Option<Vec<u8>> {
        self.sv.files.find_open(rel)?.read().ok()
    }

    fn random_long(&mut self, lo: i32, hi: i32) -> i32 {
        self.random.random_long(lo, hi)
    }

    fn random_float(&mut self, lo: f32, hi: f32) -> f64 {
        self.random.random_float(lo, hi)
    }

    // No touch runs while the map loads, so the trace globals stay at their default.
    fn global_trace(&self) -> TraceResult {
        TraceResult::default()
    }
    fn set_global_trace(&mut self, _trace: TraceResult) {}

    fn set_group_mask(&mut self, mask: i32, op: i32) {
        net::set_group_mask::dispatch_split(self, mask, op, |eng, m, o| {
            eng.set_group_mask_port(m, o)
        })
    }

    fn max_clients(&self) -> u16 {
        self.sv.max_clients as u16
    }

    fn ent(&self, e: u16) -> Option<&EntVars> {
        self.sv
            .edicts
            .edicts
            .get(usize::from(e))
            .filter(|x| !x.free && usize::from(e) < self.sv.edicts.num_edicts)
            .map(|x| &x.v)
    }

    fn ent_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        edict_mut(&mut self.sv.edicts, e).map(|x| &mut x.v)
    }

    fn ent_or_stale(&self, e: u16) -> Option<&EntVars> {
        self.sv
            .edicts
            .edicts
            .get(usize::from(e))
            .filter(|_| usize::from(e) < self.sv.edicts.num_edicts)
            .map(|x| &x.v)
    }

    fn ent_or_stale_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        let i = usize::from(e);
        (i < self.sv.edicts.num_edicts)
            .then(|| self.sv.edicts.edicts.get_mut(i))
            .flatten()
            .map(|x| &mut x.v)
    }

    fn serial(&self, e: u16) -> Option<u32> {
        self.sv
            .edicts
            .edicts
            .get(usize::from(e))
            .filter(|x| !x.free)
            .map(|x| x.serial)
    }

    fn entity_count(&self) -> (usize, usize) {
        self.sv.edicts.count()
    }

    fn create_entity(&mut self) -> Option<u16> {
        self.ed_alloc()
    }

    fn remove_entity(&mut self, e: u16) {
        net::pf_remove::dispatch_split(self, e, |api, e| api.ed_free(e, api.sv.time, |_, _| {}));
    }

    fn find_entity_by_string(
        &mut self,
        start: Option<u16>,
        field: EntField,
        value: &str,
    ) -> Option<u16> {
        let found = net::find_entity_by_string::dispatch_split(
            self,
            start,
            field.name(),
            value,
            |eng, s, _, v| eng.find_entity_by_string_port(s, field, v),
        );
        past(start, found)
    }

    fn drop_to_floor(&mut self, ent: u16) -> i32 {
        net::drop_to_floor::dispatch_split(self, ent, |eng, ent| {
            gs_hooks::surface::drop_to_floor(eng, ent)
        })
    }

    fn walk_move(
        &mut self,
        ent: u16,
        yaw: f32,
        dist: f32,
        mode: i32,
        touched: &mut Vec<(u16, u16)>,
    ) -> bool {
        self.with_move_env(ent, touched, |env, ent| env.walk_move(ent, yaw, dist, mode))
    }

    fn move_to_origin(
        &mut self,
        ent: u16,
        goal: [f32; 3],
        dist: f32,
        strafe: bool,
        touched: &mut Vec<(u16, u16)>,
    ) -> bool {
        self.with_move_env(ent, touched, |env, ent| {
            env.move_to_origin(ent, goal, dist, strafe)
        })
    }

    fn check_bottom(&mut self, ent: u16) -> bool {
        self.with_move_env(ent, &mut Vec::new(), |env, ent| {
            monster_move::check_bottom(env, ent)
        })
    }

    fn set_collide(&mut self, a: u16, b: u16, collide: bool) -> bool {
        self.sv.edicts.set_collide(a, b, collide)
    }

    fn bone_position(&self, ent: u16, bone: usize) -> Option<[f32; 3]> {
        crate::queries::bone_position(&self.sv.edicts, ent, bone)
    }

    fn attachment(&self, ent: u16, index: usize) -> Option<[f32; 3]> {
        crate::queries::attachment(&self.sv.edicts, ent, index)
    }

    fn entities_in_pvs(&self, ent: u16) -> Vec<u16> {
        self.sv.world.as_deref().map_or_else(Vec::new, |bsp| {
            crate::queries::entities_in_pvs(&self.sv.edicts, bsp, ent)
        })
    }

    fn find_entity_in_sphere(
        &mut self,
        start: Option<u16>,
        org: [f32; 3],
        radius: f32,
    ) -> Option<u16> {
        let found = net::find_entity_in_sphere::dispatch_split(
            self,
            start,
            org,
            radius,
            |eng, s, at, r| {
                let r = if r.is_finite() { r } else { radius };
                eng.find_entity_in_sphere_port(s, gs_hooks::surface::checked_vec(at, org), r)
            },
        );
        past(start, found)
    }

    fn precache_model(&mut self, name: &str) -> u32 {
        let index = net::precache_model::dispatch_split(self, name, |api, name| {
            api.add_and_load_model(name)
        });
        self.sv.print_load_lines(self.cvars);
        precache_index(index, MAX_MODELS)
    }

    fn precache_sound(&mut self, name: &str) -> u32 {
        let index = net::precache_sound::dispatch_split(self, name, |api, name| {
            Engine::precache_sound(api.sv, name)
        });
        precache_index(index, MAX_SOUNDS)
    }

    fn precache_generic(&mut self, name: &str) -> u32 {
        let index = net::precache_generic::dispatch_split(self, name, |api, name| {
            Engine::precache_generic(api.sv, name)
        });
        precache_index(index, MAX_GENERIC)
    }

    fn precache_event(&mut self, kind: i32, name: &str) -> u16 {
        // A `u32` in the chain, as a plugin takes every `u16` for an entity number.
        let index = net::precache_event::dispatch_split(self, kind, name, |api, kind, name| {
            u32::from(Engine::precache_event(api.sv, kind, name))
        });
        precache_index(index, MAX_EVENTS) as u16
    }

    /// While the map loads the name is added;
    /// a name the list rejects is logged and ignored, as the C's Host_Error is not fatal here.
    fn force_unmodified(&mut self, kind: ForceType, mins: [f32; 3], maxs: [f32; 3], name: &str) {
        if self.sv.loading {
            if let Err(e) = self.sv.consistency.force(kind, mins, maxs, name) {
                let text = match e {
                    ForceError::EmptyName => format!("PF_ForceUnmodified: Bad string '{name}'\n"),
                    ForceError::Full => format!("PF_ForceUnmodified: '{name}' overflow\n"),
                };
                self.sv.msgs.print_stop(self.cvars, &host_error(text));
            }
        } else if self.sv.consistency.find(name).is_none() {
            let text = format!(
                "PF_ForceUnmodified: '{name}' Precache can only be done in spawn functions\n"
            );
            self.sv.msgs.print_stop(self.cvars, &host_error(text));
        }
    }

    fn decal_index(&mut self, name: &str) -> i32 {
        net::decal_index::dispatch_split(self, name, |eng, n| eng.decal_index_port(n))
    }

    fn static_decal(&mut self, origin: [f32; 3], decal_index: i32, entity: u16, model_index: i32) {
        net::static_decal::dispatch_split(
            self,
            origin,
            decal_index,
            entity,
            model_index,
            |eng, at, d, e, m| {
                let e = if eng.ent(e).is_some() { e } else { entity };
                eng.static_decal_port(gs_hooks::surface::checked_vec(at, origin), d, e, m)
            },
        )
    }

    fn model_frames(&mut self, model_index: i32) -> i32 {
        net::model_frames::dispatch_split(self, model_index, |eng, m| eng.model_frames_port(m))
    }

    fn light_style(&mut self, style: u8, pattern: &str) {
        net::light_style::dispatch_split(self, style, pattern, |eng, s, p| {
            eng.light_style_port(if s < 64 { s } else { style }, p)
        })
    }

    fn playback_event(
        &mut self,
        _flags: i32,
        _invoker: Option<u16>,
        _index: u16,
        _delay: f32,
        _args: EventArgs,
    ) {
        // Events are queued per client once the sign-on state exists; nothing plays during the load.
    }

    fn set_client_maxspeed(&mut self, ent: u16, speed: f32) {
        net::set_client_maxspeed::dispatch_split(self, ent, speed, |eng, _, wanted| {
            let wanted = if wanted.is_finite() { wanted } else { speed };
            eng.set_client_maxspeed_port(ent, wanted)
        })
    }

    fn set_model(&mut self, e: u16, name: &str) {
        net::set_model::dispatch_split(self, e, name, |eng, _, name| eng.set_model_port(e, name))
    }

    fn model_index(&mut self, name: &str) -> i32 {
        net::model_index::dispatch_split(self, name, |eng, n| eng.model_index_port(n))
    }

    fn set_size(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        net::set_size::dispatch_split(self, e, min, max, |eng, _, a, b| {
            let (a, b) = gs_hooks::surface::checked_box((a, b), (min, max));
            eng.set_size_port(e, a, b)
        })
    }

    fn set_object_box(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        self.sv.edicts.set_object_box(e, min, max);
    }

    fn set_origin(&mut self, e: u16, org: [f32; 3]) {
        net::set_origin::dispatch_split(self, e, org, |eng, _, at| {
            eng.set_origin_port(e, gs_hooks::surface::checked_vec(at, org))
        })
    }

    fn trace_texture(
        &mut self,
        ent: u16,
        v1: [f32; 3],
        v2: [f32; 3],
    ) -> Option<std::sync::Arc<str>> {
        net::trace_texture::dispatch_split(self, ent, v1, v2, |eng, _, a, b| {
            eng.trace_texture_port(
                ent,
                gs_hooks::surface::checked_vec(a, v1),
                gs_hooks::surface::checked_vec(b, v2),
            )
        })
    }

    fn trace_line(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        let traced =
            net::trace_line::dispatch_split(self, start, end, flags, ignore, |eng, a, b, f, i| {
                eng.trace_line_port(
                    gs_hooks::surface::checked_vec(a, start),
                    gs_hooks::surface::checked_vec(b, end),
                    f,
                    i,
                )
            });
        let hooked = !gs_hooks::NetState::net_hooks(self).trace_line.is_empty();
        self.checked_trace(hooked, traced)
    }

    fn trace_hull(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        hull: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        let traced = net::trace_hull::dispatch_split(
            self,
            start,
            end,
            flags,
            hull,
            ignore,
            |eng, a, b, f, h, i| {
                let h = if (0..4).contains(&h) { h } else { hull };
                eng.trace_hull_port(
                    gs_hooks::surface::checked_vec(a, start),
                    gs_hooks::surface::checked_vec(b, end),
                    f,
                    h,
                    i,
                )
            },
        );
        let hooked = !gs_hooks::NetState::net_hooks(self).trace_hull.is_empty();
        self.checked_trace(hooked, traced)
    }

    fn trace_model(&mut self, start: [f32; 3], end: [f32; 3], hull: i32, ent: u16) -> TraceResult {
        let traced =
            net::trace_model::dispatch_split(self, start, end, hull, ent, |eng, a, b, h, _| {
                let h = if (0..4).contains(&h) { h } else { hull };
                eng.trace_model_port(
                    gs_hooks::surface::checked_vec(a, start),
                    gs_hooks::surface::checked_vec(b, end),
                    h,
                    ent,
                )
            });
        let hooked = !gs_hooks::NetState::net_hooks(self).trace_model.is_empty();
        self.checked_trace(hooked, traced)
    }

    fn trace_monster_hull(
        &mut self,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        let traced = net::trace_monster_hull::dispatch_split(
            self,
            ent,
            start,
            end,
            flags,
            ignore,
            |eng, _, a, b, f, i| {
                eng.trace_monster_hull_port(
                    ent,
                    gs_hooks::surface::checked_vec(a, start),
                    gs_hooks::surface::checked_vec(b, end),
                    f,
                    i,
                )
            },
        );
        let hooked = !gs_hooks::NetState::net_hooks(self)
            .trace_monster_hull
            .is_empty();
        self.checked_trace(hooked, traced)
    }

    fn point_contents(&mut self, p: [f32; 3]) -> i32 {
        net::point_contents::dispatch_split(self, p, |eng, at| {
            eng.point_contents_port(gs_hooks::surface::checked_vec(at, p))
        })
    }

    fn alert_message(&mut self, atype: AlertType, text: &[u8]) {
        net::alert_message::dispatch_split(self, atype as i32, text, |eng, _, t| {
            eng.alert_message_port(atype, t)
        })
    }

    fn set_serverinfo(&mut self, key: &str, value: &str) {
        net::set_serverinfo::dispatch_split(self, key, value, |eng, k, v| {
            eng.set_serverinfo_port(k, v)
        })
    }

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarHandle {
        self.cvars.register(name, default, flags | fcvar::EXTDLL)
    }

    fn cvar_get_float(&self, var: CvarRef<'_>) -> f32 {
        self.cvars.float(var)
    }

    fn cvar_get_string(&self, var: CvarRef<'_>) -> &str {
        self.cvars.string(var)
    }

    fn cvar_set_float(&mut self, var: CvarRef<'_>, value: f32) {
        match self.hooked_cvar(var) {
            None => {
                self.cvars.set_float(var, value);
                self.sv.edicts.studio.sync_cvars(self.cvars);
            }
            Some(name) => self.direct_set(var, &name, &crate::cvars::format_float(value)),
        }
    }

    fn cvar_flags(&self, var: CvarRef<'_>) -> Option<u32> {
        self.cvars.get(var).map(|c| c.flags())
    }

    fn cvar_set_flags(&mut self, var: CvarRef<'_>, flags: u32) {
        self.cvars.set_flags(var, flags);
    }

    fn cvar_bounds(&self, var: CvarRef<'_>) -> (Option<f32>, Option<f32>) {
        self.cvars.bounds(var)
    }

    fn cvar_set_bounds(&mut self, var: CvarRef<'_>, min: Option<f32>, max: Option<f32>) {
        self.cvars.set_bounds(var, min, max);
    }

    fn cvar_set_string(&mut self, var: CvarRef<'_>, value: &str) {
        match self.hooked_cvar(var) {
            None => {
                self.cvars.set_string(var, value);
                self.sv.edicts.studio.sync_cvars(self.cvars);
            }
            Some(name) => self.direct_set(var, &name, value),
        }
    }

    fn set_cd_audio_track(&mut self, track: i32) {
        self.sv.cd_audio_track = track;
    }

    fn set_player_blend(&mut self, ent: u16, blend: PlayerBlend) {
        self.sv.edicts.studio.set_blend(ent, blend);
    }

    fn studio_model(&self, model_index: u16) -> Option<Arc<gs_studio::Model>> {
        self.sv.edicts.studio.model(model_index).cloned()
    }

    fn reg_user_msg(&mut self, name: &str, size: i8) -> u8 {
        net::reg_user_msg::dispatch_split(self, name, i32::from(size), |eng, n, s| {
            eng.reg_user_msg_port(n, s.clamp(-1, 127) as i8)
        })
    }

    fn message(&mut self, dest: MsgDest, kind: u8, body: &[u8]) {
        if !self.cvars.taps.wants(kind) {
            return self.send(dest, kind, body);
        }
        let taps = Arc::clone(&self.cvars.taps);
        let Some(changed) = taps.message(self, dest, kind, body, false) else {
            return;
        };
        let body = changed.as_deref().unwrap_or(body);
        self.send(dest, kind, body);
        taps.message(self, dest, kind, body, true);
    }

    fn taps(&self) -> Option<Arc<gs_hooks::tap::Taps>> {
        Some(Arc::clone(&self.cvars.taps))
    }

    fn user_msg_list(&self) -> Vec<(u8, String, i8)> {
        let all = self.sv.user_msgs.iter();
        all.map(|m| (m.id, m.name.clone(), m.size as i8)).collect()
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
        let p = PfSound {
            entity: usize::from(e),
            channel,
            sample,
            volume,
            attenuation,
            flags,
            pitch,
        };
        let cvars = &mut *self.cvars;
        let sound = pf_sound_args(&mut self.sv.msgs, &p, &mut |line| {
            cvars.log_mut().print(line)
        });
        if let Some(sound) = sound {
            self.start_sound(false, &sound);
        }
    }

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
        net::emit_ambient_sound::dispatch_split(
            self,
            e,
            pos,
            sample,
            volume,
            attenuation,
            flags,
            pitch,
            |eng, _, at, s, v, a, f, p| {
                let v = changed(v, volume, 1.0);
                let a = changed(a, attenuation, 4.0);
                eng.emit_ambient_sound_port(
                    e,
                    gs_hooks::surface::checked_vec(at, pos),
                    s,
                    v,
                    a,
                    f,
                    if p == pitch { p } else { p.clamp(0, 255) },
                )
            },
        )
    }
}

impl LoadApi<'_> {
    fn set_model_port(&mut self, e: u16, name: &str) {
        if let Some(text) = no_precache(&self.sv.edicts, &self.sv.models, e, name) {
            self.sv.msgs.print_stop(self.cvars, &text);
        }
        match set_model(
            &mut self.sv.edicts,
            &self.sv.models,
            self.sv.world.as_deref(),
            e,
            name,
        ) {
            Ok(empty) => self.linked(e, empty),
            Err(BackwardsBounds) => self.backwards_bounds(),
        }
    }

    fn set_size_port(&mut self, e: u16, min: [f32; 3], max: [f32; 3]) {
        match set_size(&mut self.sv.edicts, self.sv.world.as_deref(), e, min, max) {
            Ok(empty) => self.linked(e, empty),
            Err(BackwardsBounds) => self.backwards_bounds(),
        }
    }

    fn set_origin_port(&mut self, e: u16, org: [f32; 3]) {
        let empty = set_origin(&mut self.sv.edicts, self.sv.world.as_deref(), e, org);
        self.linked(e, empty);
    }

    fn light_style_port(&mut self, style: u8, pattern: &str) {
        // Before activation nothing is sent: the original returns before its client loop.
        precache::store_lightstyle(&mut self.sv.lightstyles, style, pattern);
    }

    fn static_decal_port(
        &mut self,
        origin: [f32; 3],
        decal_index: i32,
        entity: u16,
        model_index: i32,
    ) {
        let body = decals::static_decal_body(origin, decal_index, entity, model_index);
        self.send(MsgDest::Init, decals::SVC_TEMP_ENTITY, &body);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_ambient_sound_port(
        &mut self,
        e: u16,
        pos: [f32; 3],
        sample: &str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    ) {
        let aud = Audience {
            edicts: &self.sv.edicts,
            active: &[],
            world: self.sv.world.as_deref(),
        };
        let p = PfAmbient {
            entity: usize::from(e),
            pos,
            sample,
            volume,
            attenuation,
            flags,
            pitch,
        };
        pf_ambient_sound(
            &mut self.sv.msgs,
            &aud,
            precached(&self.sv.sounds),
            &p,
            |line| self.cvars.log_mut().print(line),
        );
    }

    fn is_map_valid_port(&mut self, name: &str) -> bool {
        crate::svcmd::map_file_is_valid(Some(&self.sv.files), name)
    }

    fn alert_message_port(&mut self, atype: AlertType, text: &[u8]) {
        if atype == AlertType::Logged
            && self.cvars.taps.wants_log()
            && Arc::clone(&self.cvars.taps).log(self, text)
        {
            return;
        }
        self.cvars.alert_message(atype, text);
    }

    fn decal_index_port(&mut self, name: &str) -> i32 {
        self.sv.decals.index_of(name).map_or(-1, |i| i as i32)
    }

    fn model_index_port(&mut self, name: &str) -> i32 {
        self.sv.msgs.model_index(&self.sv.models, name)
    }

    fn model_frames_port(&mut self, model_index: i32) -> i32 {
        frames::model_frames(&self.sv.model_frames, model_index)
    }

    fn find_entity_by_string_port(
        &mut self,
        start: Option<u16>,
        field: EntField,
        value: &str,
    ) -> Option<u16> {
        find_by_string(&self.sv.edicts, start, field, value)
    }

    fn find_entity_in_sphere_port(
        &mut self,
        start: Option<u16>,
        org: [f32; 3],
        radius: f32,
    ) -> Option<u16> {
        find_in_sphere(&self.sv.edicts, |_| false, start, org, radius)
    }

    fn point_contents_port(&mut self, p: [f32; 3]) -> i32 {
        world::point_contents_with_vars(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            self.trace_vars(),
            p,
        )
    }

    fn reg_user_msg_port(&mut self, name: &str, size: i8) -> u8 {
        // Before the load ends a new name takes its id; this view only runs during the load.
        self.sv
            .user_msgs
            .register(name, i32::from(size))
            .unwrap_or(0)
    }

    fn set_serverinfo_port(&mut self, key: &str, value: &str) {
        self.cvars.set_serverinfo(key, value);
    }

    fn set_group_mask_port(&mut self, mask: i32, op: i32) {
        self.sv.msgs.groupmask = mask;
        self.sv.msgs.groupop = op;
    }

    fn trace_line_port(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        world::trace_line_with_vars(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            self.trace_vars(),
            start,
            end,
            flags,
            ignore,
        )
    }

    fn trace_hull_port(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        hull: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        world::trace_hull_with_vars(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            self.trace_vars(),
            start,
            end,
            flags,
            hull,
            ignore,
        )
    }

    fn trace_model_port(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        hull: i32,
        ent: u16,
    ) -> TraceResult {
        world::trace_model_with_vars(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            self.trace_vars(),
            start,
            end,
            hull,
            ent,
        )
    }

    fn trace_monster_hull_port(
        &mut self,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        world::trace_monster_hull_with_vars(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            self.trace_vars(),
            ent,
            start,
            end,
            flags,
            ignore,
        )
    }

    /// `pfnTraceTexture`, answered by texture::trace_texture.
    fn trace_texture_port(
        &mut self,
        ent: u16,
        v1: [f32; 3],
        v2: [f32; 3],
    ) -> Option<std::sync::Arc<str>> {
        crate::texture::trace_texture(
            self.sv.world.as_deref(),
            self.sv.models.model_refs(),
            &self.sv.edicts,
            ent,
            v1,
            v2,
        )
        .cloned()
    }
}

/// The game DLL's hook chains, which a plugin keeps across level changes and which this
/// derefs to, and the changes to the server's `EngineHooks` that wait for it.
pub struct GameHooks<G> {
    pub dll: gs_hooks::game_dll::Hooks<G>,
    pub engine_edits: Vec<EngineEdit>,
}

impl<G> Default for GameHooks<G> {
    fn default() -> Self {
        Self {
            dll: Default::default(),
            engine_edits: Vec::new(),
        }
    }
}

impl<G> std::ops::Deref for GameHooks<G> {
    type Target = gs_hooks::game_dll::Hooks<G>;

    fn deref(&self) -> &Self::Target {
        &self.dll
    }
}

impl<G> std::ops::DerefMut for GameHooks<G> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.dll
    }
}

/// Runs the changes that wait in `hooks` for the engine's chains.
pub fn apply_edits<G>(hooks: &mut GameHooks<G>, engine: &mut EngineHooks) {
    for edit in hooks.engine_edits.drain(..) {
        edit(engine);
    }
}

/// The game and its hook chains, as the sim thread holds them once the map is loaded.
pub struct GameSide<G> {
    pub game: G,
    pub hooks: GameHooks<G>,
    pub engine_hooks: EngineHooks,
    /// The cvars, which the map load registers and the sim thread then reads and writes.
    pub cvars: Cvars,
    /// The engine's generator, which the sim thread draws from after the load.
    pub random: EngineRandom,
}

/// The game and its hook chains, borrowed: what the physics and the player
/// moves call. The sim thread lends its `GameSide`; the map load lends `Server`'s parts.
pub struct GameRef<'g, G> {
    pub game: &'g mut G,
    pub hooks: &'g GameHooks<G>,
}

impl<G: GameDll> GameRef<'_, G> {
    /// A shorter borrow of the same parts.
    pub fn reborrow(&mut self) -> GameRef<'_, G> {
        GameRef {
            game: &mut *self.game,
            hooks: self.hooks,
        }
    }

    /// The game's Touch for a trigger that `other` touched when it linked with touch
    /// (SV_TouchLinks).
    pub fn touch(&mut self, eng: &mut dyn EngineApi, touched: u16, other: u16) {
        self.hooks.touch.dispatch(
            &mut *self.game,
            eng,
            touched,
            other,
            |g, eng, touched, other| g.touch(eng, touched, other),
        );
    }

    /// The game's Blocked for `pusher` when `other` stops its move, through the `blocked` chain
    /// (pfnBlocked).
    pub fn blocked(&mut self, eng: &mut dyn EngineApi, pusher: u16, other: u16) {
        self.hooks.blocked.dispatch(
            &mut *self.game,
            eng,
            pusher,
            other,
            |g, eng, pusher, other| g.blocked(eng, pusher, other),
        );
    }

    /// The game's Think for `ent`, through the `think` chain. SV_RunThink calls it with
    /// `gpGlobals->time` set to the think time.
    pub fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .think
            .dispatch(&mut *self.game, eng, ent, |g, eng, ent| g.think(eng, ent));
    }

    /// The game's StartFrame, through the `start_frame` chain. SV_Physics calls it first in each
    /// frame.
    pub fn start_frame(&mut self, eng: &mut dyn EngineApi) {
        self.hooks
            .start_frame
            .dispatch(&mut *self.game, eng, |g, eng| g.start_frame(eng));
    }

    /// The game's movement settings for `ent`, through the `pmove_settings` chain.
    pub fn pmove_settings(&mut self, eng: &mut dyn EngineApi, ent: u16) -> PmoveSettings {
        self.hooks
            .pmove_settings
            .dispatch(self.game, eng, ent, |g, eng, ent| {
                g.pmove_settings(eng, ent)
            })
    }

    /// The game's PreThink for `ent`, through the `player_pre_think` chain. SV_RunCmd calls it
    /// before the player move.
    pub fn player_pre_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .player_pre_think
            .dispatch(&mut *self.game, eng, ent, |g, eng, ent| {
                g.player_pre_think(eng, ent);
            });
    }

    /// The game's PostThink for `ent`, through the `player_post_think` chain. SV_RunCmd calls it
    /// after the player move.
    pub fn player_post_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .player_post_think
            .dispatch(&mut *self.game, eng, ent, |g, eng, ent| {
                g.player_post_think(eng, ent);
            });
    }

    /// The game's CmdStart for `ent`, through the `cmd_start` chain. SV_RunCmd calls it before each
    /// half of a usercmd.
    pub fn cmd_start(&mut self, eng: &mut dyn EngineApi, ent: u16, seed: u32) {
        self.hooks
            .cmd_start
            .dispatch(&mut *self.game, eng, ent, seed, |g, eng, ent, seed| {
                g.cmd_start(eng, ent, seed);
            });
    }

    /// The game's CmdEnd for `ent`, through the `cmd_end` chain. SV_RunCmd calls it last.
    pub fn cmd_end(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .cmd_end
            .dispatch(&mut *self.game, eng, ent, |g, eng, ent| {
                g.cmd_end(eng, ent);
            });
    }

    pub fn release_entity_private_data(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks.release_entity_private_data.dispatch(
            &mut *self.game,
            eng,
            ent,
            |g, eng, ent| g.release_entity_private_data(eng, ent),
        );
    }
}

impl<G: GameDll> GameSide<G> {
    /// The parts, borrowed for the physics and the player moves.
    pub fn by_ref(&mut self) -> GameRef<'_, G> {
        GameRef {
            game: &mut self.game,
            hooks: &self.hooks,
        }
    }

    /// See `GameRef::touch`.
    pub fn touch(&mut self, eng: &mut dyn EngineApi, touched: u16, other: u16) {
        self.by_ref().touch(eng, touched, other);
    }

    /// See `GameRef::blocked`.
    pub fn blocked(&mut self, eng: &mut dyn EngineApi, pusher: u16, other: u16) {
        self.by_ref().blocked(eng, pusher, other);
    }

    /// See `GameRef::think`.
    pub fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.by_ref().think(eng, ent);
    }

    /// See `GameRef::start_frame`.
    pub fn start_frame(&mut self, eng: &mut dyn EngineApi) {
        self.by_ref().start_frame(eng);
    }

    /// See `GameRef::player_pre_think`.
    pub fn player_pre_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.by_ref().player_pre_think(eng, ent);
    }

    /// See `GameRef::player_post_think`.
    pub fn player_post_think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.by_ref().player_post_think(eng, ent);
    }

    /// See `GameRef::cmd_start`.
    pub fn cmd_start(&mut self, eng: &mut dyn EngineApi, ent: u16, seed: u32) {
        self.by_ref().cmd_start(eng, ent, seed);
    }

    /// See `GameRef::cmd_end`.
    pub fn cmd_end(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.by_ref().cmd_end(eng, ent);
    }

    /// The game's ClientKill for `ent`, through the `client_kill` chain: the `kill` command
    /// (Host_Kill_f) after its dead check.
    pub fn client_kill(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .client_kill
            .dispatch(&mut self.game, eng, ent, |g, eng, ent| {
                g.client_kill(eng, ent);
            });
    }

    /// The game's answer to a file that fails the consistency check, through the
    /// `inconsistent_file` chain: the disconnect message, or `None` to let the client stay. The
    /// pfnInconsistentFile call in SV_ParseConsistencyResponse.
    pub fn inconsistent_file(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        filename: &str,
    ) -> Option<String> {
        self.hooks.inconsistent_file.dispatch(
            &mut self.game,
            eng,
            ent,
            filename,
            |g, eng, ent, filename| g.inconsistent_file(eng, ent, filename),
        )
    }

    /// The game hears of the logo of client `ent`, through the `player_customization` chain.
    pub fn player_customization(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        kind: i32,
        frames: i32,
    ) {
        self.hooks.player_customization.dispatch(
            &mut self.game,
            eng,
            ent,
            kind,
            frames,
            |g, eng, ent, kind, frames| g.player_customization(eng, ent, kind, frames),
        );
    }

    /// Runs a client command the engine does not answer through the game's
    /// `ClientCommand` chain. `true` when the game ran it.
    pub fn client_command(&mut self, eng: &mut dyn EngineApi, ent: u16, cmd: &str) -> bool {
        self.hooks
            .client_command
            .dispatch(&mut self.game, eng, ent, cmd, |g, eng, ent, cmd| {
                g.client_command(eng, ent, cmd)
            })
    }

    /// The game may refuse the client. The pfnClientConnect call in SV_New_f.
    pub fn client_connect(&mut self, eng: &mut dyn EngineApi, ent: u16, name: &str) -> bool {
        self.hooks
            .client_connect
            .dispatch(&mut self.game, eng, ent, name, |g, eng, ent, name| {
                g.client_connect(eng, ent, name)
            })
    }

    /// The engine side of ClientPutInServer's call in SV_WriteSpawn: the game starts
    /// the player and sets its entvars through `eng`.
    pub fn client_put_in_server(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .client_put_in_server
            .dispatch(&mut self.game, eng, ent, |g, eng, ent| {
                g.client_put_in_server(eng, ent)
            });
    }

    /// The game-owned state disappears before SV_WriteSpawn reinitializes the player edict and
    /// when ED_Free releases an FL_KILLME edict.
    pub fn release_entity_private_data(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.by_ref().release_entity_private_data(eng, ent);
    }

    /// The map's server_activate chain, run again when a failed level change restores the old map.
    pub fn server_activate(&mut self, eng: &mut dyn EngineApi, max_clients: u8) {
        self.hooks
            .server_activate
            .dispatch(&mut self.game, eng, max_clients, |g, eng, max| {
                g.server_activate(eng, max)
            });
    }

    /// The game's ServerDeactivate.
    pub fn server_deactivate(&mut self, eng: &mut dyn EngineApi) {
        self.hooks
            .server_deactivate
            .dispatch(&mut self.game, eng, |g, eng| g.server_deactivate(eng));
    }

    /// The engine's drop of a client that had spawned, through the `client_disconnect` chain. The
    /// pfnClientDisconnect call of SV_DropClient_internal.
    pub fn client_disconnect(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        self.hooks
            .client_disconnect
            .dispatch(&mut self.game, eng, ent, |g, eng, ent| {
                g.client_disconnect(eng, ent)
            });
    }

    /// The userinfo after the game's ClientUserInfoChanged, through the `client_user_info_changed`
    /// chain. `None` keeps the userinfo as it is. The pfnClientUserInfoChanged call in
    /// SV_ExtractFromUserinfo.
    pub fn client_user_info_changed(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        info: &str,
    ) -> Option<String> {
        self.hooks.client_user_info_changed.dispatch(
            &mut self.game,
            eng,
            ent,
            info,
            |g, eng, ent, info| g.client_user_info_changed(eng, ent, info),
        )
    }

    /// The PVS origin for client `client` looking through `view`, None for a proxy. Dispatched
    /// through the `setup_visibility` chain. The SetupVisibility call of SV_WriteEntitiesToClient.
    pub fn setup_visibility(
        &mut self,
        eng: &mut dyn EngineApi,
        view: u16,
        client: u16,
    ) -> Option<[f32; 3]> {
        self.hooks.setup_visibility.dispatch(
            &mut self.game,
            eng,
            view,
            client,
            |g, eng, view, client| g.setup_visibility(eng, view, client),
        )
    }

    /// The player state `svc_clientdata` carries for `ent` (UpdateClientData), through the
    /// `client_data` chain. `send_weapons` is the client's `lw`.
    pub fn client_data(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        send_weapons: bool,
    ) -> ClientData {
        self.hooks.client_data.dispatch(
            &mut self.game,
            eng,
            ent,
            send_weapons,
            |g, eng, ent, send_weapons| g.client_data(eng, ent, send_weapons),
        )
    }

    /// The weapon slots the engine writes after `svc_clientdata` for `ent` (GetWeaponData),
    /// through the `get_weapon_data` chain. None writes no weapon loop.
    pub fn get_weapon_data(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
    ) -> Option<gs_hooks::surface::WeaponDataSet> {
        self.hooks
            .get_weapon_data
            .dispatch(&mut self.game, eng, ent, |g, eng, ent| {
                g.get_weapon_data(eng, ent)
            })
    }
}

/// The server: state, the game, and both hook sets.
pub struct Server<G: GameDll> {
    pub sv: Sv,
    pub game: G,
    pub engine_hooks: EngineHooks,
    pub game_hooks: GameHooks<G>,
    pub cvars: Cvars,
    /// The engine's generator: seeded once at startup and carried across level changes.
    pub random: EngineRandom,
    /// The command buffer and table. A level change puts the running server's here.
    pub console: Console,
    /// MapLoader defers the map-start lines until after its sign-on baseline build.
    defer_start_log: bool,
    /// SV_SpawnServer's `startspot`, when the change named one.
    start_spot: Option<String>,
    /// The map to spawn is that of a saved game.
    loading_game: bool,
    /// The client slots, shared with the net thread and the sim thread, which lends its
    /// slots' infos here during a level change.
    pub slots: Arc<SlotPool>,
}

impl<G: GameDll + GameView> Server<G> {
    /// The server at startup, with the generator seeded once from the clock
    /// (SeedRandomNumberGenerator).
    pub fn new(game: G) -> Self {
        Self::with_parts(
            game,
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::seeded_now(),
        )
    }

    /// A server around a game whose hook chains, cvars and generator the sim thread
    /// already holds: a level change keeps the plugins' hooks, the cvar store and the
    /// random stream, and builds a fresh game.
    pub fn with_parts(
        game: G,
        game_hooks: GameHooks<G>,
        cvars: Cvars,
        random: EngineRandom,
    ) -> Self {
        Server {
            sv: Sv::new("", 0, 0, 0.0),
            game,
            engine_hooks: EngineHooks::default(),
            game_hooks,
            cvars,
            random,
            console: Console::new(),
            defer_start_log: false,
            start_spot: None,
            loading_game: false,
            slots: Arc::default(),
        }
    }

    /// Spawns as Host_Map does with `loadGame`.
    pub fn load_game(&mut self) {
        self.loading_game = true;
    }

    /// The `startspot` argument of SV_SpawnServer, for the load that follows.
    pub fn set_start_spot(&mut self, spot: Option<String>) {
        self.start_spot = spot;
    }

    /// Defers SV_ActivateServer's final lines until the sign-on baseline build.
    pub fn defer_start_log(&mut self) {
        self.defer_start_log = true;
    }

    /// For tests and the fuzzer, whose folders hold no model files: a precached model that is
    /// missing keeps its name and does not stop the load.
    #[doc(hidden)]
    pub fn allow_missing_models(&mut self) {
        self.sv.models_optional = true;
    }

    /// Keeps the game and its hooks for the sim thread, and drops the map state.
    pub fn into_game_side(self) -> GameSide<G> {
        GameSide {
            game: self.game,
            hooks: self.game_hooks,
            engine_hooks: self.engine_hooks,
            cvars: self.cvars,
            random: self.random,
        }
    }

    /// The engine as the load sees it.
    pub fn load_api(&mut self) -> LoadApi<'_> {
        LoadApi {
            sv: &mut self.sv,
            hooks: &self.engine_hooks,
            cvars: &mut self.cvars,
            random: &mut self.random,
            console: &mut self.console,
        }
    }

    /// Runs the changes that plugins asked of the engine's chains.
    pub fn apply_engine_edits(&mut self) {
        apply_edits(&mut self.game_hooks, &mut self.engine_hooks);
    }

    /// Cvar_SetValue of the engine itself.
    fn set_cvar_float(&mut self, name: &str, value: f32) {
        if self.engine_hooks.cvar_direct_set.is_empty() {
            self.cvars.set_float(CvarRef::Name(name), value);
        } else {
            self.load_api().cvar_set_float(CvarRef::Name(name), value);
        }
    }

    pub fn precache_model(&mut self, name: &str) -> u32 {
        // Not `LoadApi::precache_model`: the game does not ask for this one.
        let index = net::precache_model::dispatch_split(&mut self.load_api(), name, |api, name| {
            api.add_and_load_model(name)
        });
        precache_index(index, MAX_MODELS)
    }

    pub fn precache_sound(&mut self, name: &str) -> u32 {
        EngineApi::precache_sound(&mut self.load_api(), name)
    }

    pub fn precache_generic(&mut self, name: &str) -> u32 {
        EngineApi::precache_generic(&mut self.load_api(), name)
    }

    pub fn precache_event(&mut self, kind: i32, name: &str) -> u16 {
        EngineApi::precache_event(&mut self.load_api(), kind, name)
    }

    /// The caller does NET_Config, gives an empty `hostname` its value, reads the map file and
    /// gives the start spot. Lightstyles start at their defaults.
    /// The text of the entities is read first (`gs_bsp::parse_entities`). The game prints
    /// `Can't init` for a class that it does not have, and its Spawn then frees the edict.
    pub fn spawn_server(
        &mut self,
        map: &str,
        file: &[u8],
        max_clients: usize,
        fs: &GameFs,
    ) -> Result<(), SpawnError> {
        self.begin_spawn_server(map);
        self.spawn_server_after_log(map, file, max_clients, fs)
    }

    /// The first four calls of `SV_SpawnServer`: the network configuration immediately follows
    /// these log lines, before the server starts loading the map.
    pub fn begin_spawn_server(&mut self, map: &str) {
        // Before the map is read.
        self.cvars.log_open(None);
        self.cvars
            .log_line(&format!("Loading map \"{map}\"\n").raw());
        self.cvars.log_print_server_vars(None);
    }

    /// Mod_LoadBrushModel of the map. Its handlers see the server as it was before the map.
    fn load_world(&mut self, map: &str, file: &[u8], bshift: bool) -> Result<Bsp, SpawnError> {
        if self.engine_hooks.load_brush_model.is_empty() {
            return Bsp::parse_layout(file, bshift).map_err(bad_map);
        }
        let name = format!("maps/{map}.bsp");
        let mut world = None;
        net::load_brush_model::dispatch_split(self, &name, file, |_, _, data| {
            world = Some(Bsp::parse_layout(data, bshift));
        });
        world
            .ok_or_else(|| SpawnError::Fatal(format!("Mod_LoadModel: {name} was not loaded")))?
            .map_err(bad_map)
    }

    /// The remainder of `SV_SpawnServer`, after its caller has performed `NET_Config`.
    pub fn spawn_server_after_log(
        &mut self,
        map: &str,
        file: &[u8],
        max_clients: usize,
        fs: &GameFs,
    ) -> Result<(), SpawnError> {
        let spot = self.start_spot.as_ref().map(|s| format!(": [{s}]"));
        self.cvars
            .con_dprintf(&format!("Spawn Server {map}{}\n", spot.unwrap_or_default()));
        if self.cvars.float(CvarRef::Name("coop")) != 0.0 {
            self.set_cvar_float("deathmatch", 0.0);
        }
        let skill = self.cvars.float(CvarRef::Name("skill")) + 0.5;
        // A value that is too large for an int becomes the least one in the original.
        let skill = if skill < i32::MAX as f32 {
            skill as i32
        } else {
            0
        };
        self.set_cvar_float("skill", skill.clamp(0, 3) as f32);
        hashpak::check_size(&mut self.cvars, fs, "custom");
        // Host_ClearMemory
        self.cvars.con_dprintf("Clearing memory\n");
        if max_clients == 1 {
            self.set_cvar_float("sv_clienttrace", 1.0);
        }
        let bsp = Arc::new(self.load_world(map, file, fs.is_bshift())?);
        if max_clients <= 1 && bsp.pvs_row_len() > gs_bsp::MAX_MAP_LEAFS / 8 {
            return Err(SpawnError::Fatal(format!(
                "SV_SpawnServer: oversized g_psv.worldmodel->numleafs: {}",
                bsp.vis_leaves()
            )));
        }
        let user_msgs = std::mem::take(&mut self.sv.user_msgs);
        let mod_known = std::mem::take(&mut self.sv.mod_known);
        // Host_ClearMemory
        mod_known.clear_all();
        // The decal list is read at engine start (load_decals), so the spawn keeps it.
        let decals = std::mem::take(&mut self.sv.decals);
        // gpGlobals->cdAudioTrack is not reset by SV_SpawnServer. A map with no `sounds` key
        // therefore sends the previous map's track in its sign-on stream.
        let cd_audio_track = self.sv.cd_audio_track;
        let wad_path = self.sv.wad_path.take();
        let models_optional = self.sv.models_optional;
        // SV_SpawnServer starts the server clock at 1.0, not 0: a slot freed
        // during the load is reusable at once (ED_Alloc_internal, freetime <= 2.0).
        self.sv = Sv::new(map, max_clients, fs.ents_for_player_slots(max_clients), 1.0);
        self.sv.edicts.studio.setup_bones = self.engine_hooks.setup_bones.clone();
        self.sv.user_msgs = user_msgs;
        self.sv.mod_known = mod_known;
        self.sv.says_loading = self.cvars.float(CvarRef::Name("developer")) > 1.0;
        self.sv.decals = decals;
        self.sv.cd_audio_track = cd_audio_track;
        self.sv.wad_path = wad_path;
        self.sv.models_optional = models_optional;
        self.sv.files = fs.clone();
        // The map stays resident for player movement traces (SV_Physics_Client's world).
        self.sv.world = Some(Arc::clone(&bsp));

        // The world is not tracked.
        let world_name = format!("maps/{map}.bsp");
        let loads = (self.sv.mod_known)
            .load(&world_name, false, file)
            .map_err(SpawnError::Fatal)?;
        self.sv.note_loading(loads, &world_name);
        self.sv.mod_known.submodels(bsp.models.len());
        self.precache_model(&world_name);
        let loaded = load_wads(
            &mut self.load_api(),
            |api| api.sv,
            &bsp,
            |api, wad| {
                EngineApi::precache_generic(api, wad);
            },
        );
        self.sv.print_load_lines(&mut self.cvars);
        loaded.map_err(SpawnError::Fatal)?;
        if fs.liblist().client_crc_check {
            let dll = fs
                .read("cl_dlls//client.dll")
                .map_err(|_| SpawnError::ClientCrc)?;
            self.sv.client_dll_md5 = gs_proto::md5::md5(&dll);
        }
        self.sv.map_crc = if max_clients > 1 {
            let crc = map_crc(file, fs.is_bshift())
                .ok_or_else(|| SpawnError::MapCrc(format!("maps/{map}.bsp")))?;
            // Without this the first client's packet builds the tables, in the middle of a tick.
            bsp.calc_pas().map_err(SpawnError::Bsp)?;
            crc
        } else {
            0
        };

        self.sv
            .edicts
            .clear_world(bsp.models[0].mins, bsp.models[0].maxs);
        let world = &mut self.sv.edicts.edicts[0];
        world.v.modelindex = 1;
        world.v.model = format!("maps/{map}.bsp");
        world.v.solid = SOLID_BSP;
        world.v.movetype = MOVETYPE_PUSH;

        if self.loading_game {
            self.print_load_gamestate(map, fs);
        }
        let custom = self.custom_entities(map, file, fs)?;
        let mut eng = LoadApi {
            random: &mut self.random,
            sv: &mut self.sv,
            hooks: &self.engine_hooks,
            cvars: &mut self.cvars,
            console: &mut self.console,
        };
        let mut inhibit = 0;
        for (n, ent) in custom.as_ref().unwrap_or(&bsp.entities).iter().enumerate() {
            if n > 0 && ent.get("classname").is_none() {
                // ED_ParseEdict leaves the block unread, and ED_LoadFromFile meets its first token.
                let token = ent.keys.first().map_or("}", |(key, _)| key.as_str());
                return Err(SpawnError::Fatal(host_error(format_args!(
                    "ED_LoadFromFile: found {token} when expecting {{"
                ))));
            }
            // Entity 0 is the world, as in the original ED_LoadFromFile.
            let idx = if n == 0 {
                0
            } else {
                eng.create_entity()
                    .map(usize::from)
                    .ok_or(SpawnError::OutOfEdicts)?
            };
            let id = u16::try_from(idx).map_err(|_| SpawnError::OutOfEdicts)?;
            let nameless_world = ent.get("classname").is_none();
            let world = nameless_world.then_some(("classname", "worldspawn"));
            for (key, value) in world.into_iter().chain(edict_keys(&ent.keys)) {
                if key == "classname" {
                    eng.sv.edicts.edicts[idx].v.classname = gs_proto::strtools::alloc_string(value);
                }
                // ED_ParseEpair turns `angle` into `angles` from the edict's angles as they are now.
                let rewritten;
                let (key, value) = if key == "angle" {
                    rewritten = angle_key(eng.sv.edicts.edicts[idx].v.angles, value);
                    ("angles", rewritten.as_str())
                } else {
                    (key, value)
                };
                // A brush model takes the first free slot when its entity is read, after the
                // models the entities before it precached.
                if key == "model" && value.starts_with('*') && eng.sv.models.find(value).is_none() {
                    let added = eng
                        .sv
                        .models
                        .push_raw(value.to_string(), RES_FATALIFMISSING);
                    if added.is_err() {
                        return Err(SpawnError::Precache(format!(
                            "ED_ParseEdict: Model '{value}' failed to precache because the item \
                             count is over the {} limit.\nReduce the number of brush models \
                             and/or regular models in the map to correct this.",
                            MAX_MODELS
                        )));
                    }
                }
                self.game_hooks.key_value.dispatch(
                    &mut self.game,
                    &mut eng,
                    id,
                    key,
                    value,
                    |g, eng, id, k, v| g.key_value(eng, id, k, v),
                );
                // A Host_Error in KeyValue aborts ED_LoadFromFile before its next key.
                eng.sv.finish_load()?;
            }
            let deathmatch = eng.cvars.float(CvarRef::Name("deathmatch")) != 0.0;
            let inhibited = deathmatch && eng.sv.edicts.edicts[idx].v.spawnflags & 2048 != 0;
            inhibit += i32::from(inhibited);
            let keep = !inhibited
                && self
                    .game_hooks
                    .spawn
                    .dispatch(&mut self.game, &mut eng, id, |g, eng, id| {
                        // What scripts set on this map object reaches the game first.
                        if let Some(taps) = eng.taps() {
                            for (k, v) in taps.take_keys(id, eng.serial(id)) {
                                g.key_value(eng, id, &k, &v);
                            }
                        }
                        g.spawn(eng, id)
                    });
            // ED_LoadFromFile cannot advance to another entity after Spawn has reached the
            // original's MSG_INIT Sys_Error.
            if let Some(error) = eng.sv.msgs.take_fatal_error() {
                eng.sv.fatal_error = Some(error);
                return Ok(());
            }
            // Host_Error longjmps out of ED_LoadFromFile as soon as Spawn returns, before the next
            // entity is parsed.
            eng.sv.finish_load()?;
            if (!keep || eng.sv.edicts.edicts[idx].v.flags & crate::edict::FL_KILLME != 0)
                && idx != 0
            {
                // ED_Free runs FreeEntPrivateData, so the game drops its rows for the edict.
                let (hooks, game) = (&mut self.game_hooks, &mut self.game);
                eng.ed_free(id, eng.sv.time, |eng, id| {
                    hooks
                        .release_entity_private_data
                        .dispatch(game, eng, id, |g, eng, id| {
                            g.release_entity_private_data(eng, id)
                        });
                });
            }
            eng.sv.finish_load()?;
        }
        eng.sv.finish_load()?;
        self.cvars
            .con_dprintf(&format!("{inhibit} entities inhibited\n"));

        Ok(())
    }

    /// The entities of `maps/MAP.ent` when `sv_use_entity_file` is set and the file is there,
    /// else None for the map's own. With the cvar over 1 a missing file is written.
    fn custom_entities(
        &mut self,
        map: &str,
        file: &[u8],
        fs: &GameFs,
    ) -> Result<Option<Vec<Entity>>, SpawnError> {
        let mode = self.cvars.float(CvarRef::Name("sv_use_entity_file"));
        if mode <= 0.0 {
            return Ok(None);
        }
        let name = format!("maps/{map}.ent");
        if fs.resolve(&name).is_none() {
            if mode > 1.0 {
                let text = Bsp::entity_text(file).map_err(SpawnError::Bsp)?;
                // As in the engine, a file that cannot be made is no error.
                let _ = fs.write_game(&name, text);
            }
        } else if let Ok(text) = fs.read(&name) {
            self.cvars
                .log_mut()
                .print(&format!("Using custom entity file: {name}\n"));
            return parse_entities(&text).map(Some).map_err(bad_map);
        }
        self.cvars.log_mut().print("Using default entities...\n");
        Ok(None)
    }

    /// Reads decals.wad from the default game's folder, then from the game folder, and merges
    /// them. The engine does this at its start, so the decal indexes hold from the first spawn:
    /// call this before `spawn_server`. Having neither file is a fatal error.
    pub fn load_decals(&mut self, fs: &GameFs) -> Result<(), SpawnError> {
        let wad_err = |e: &dyn fmt::Display| SpawnError::Decals(e.to_string());
        let mut wads = Vec::new();
        for file in [
            fs.read_default_game("decals.wad"),
            fs.read_game("decals.wad"),
        ] {
            if let Some(bytes) = file.map_err(|e| wad_err(&e))? {
                wads.push(decals::read_wad3(&bytes).map_err(|e| wad_err(&e))?);
            }
        }
        if wads.is_empty() {
            return Err(wad_err(
                &"Decal_Init: Couldn't find 'decals.wad' in \"GAME\" search path",
            ));
        }
        let mut list = decals::merge_wads(wads);
        if list.len() > decals::MAX_BASE_DECALS {
            return Err(wad_err(&format!(
                "Decal_Init: Too many decals: {} / {}",
                list.len(),
                decals::MAX_BASE_DECALS
            )));
        }
        list.cut_names();
        self.sv.decals = list;
        Ok(())
    }

    /// With one slot the original sends a kept client the serverinfo and not `reconnect`. Neither
    /// arrives, because SV_SpawnServer has closed the sockets before (NET_Config).
    pub fn activate(&mut self) {
        // SV_SpawnServer's entity loader can have reached Sys_Error before this dispatch.
        if self.sv.fatal_error.is_some() {
            return;
        }
        // Host_Map passes no runPhysics for a saved game.
        let run_physics = !self.loading_game;
        if self.engine_hooks.activate_server.is_empty() {
            return self.activate_port(run_physics);
        }
        net::activate_server::dispatch_split(self, run_physics, |server, run_physics| {
            server.activate_port(run_physics);
        });
    }

    /// The start of LoadGamestate, which finds no level it can read: the files of a saved
    /// game are cut short, and Host_Map then loads the entities of the map.
    ///
    /// Nothing after the version is read.
    fn print_load_gamestate(&mut self, map: &str, fs: &GameFs) {
        let path = format!("{SAVE_FOLDER}/{map}.HL1");
        let log = self.cvars.log_mut();
        log.print(&format!("Loading game from {path}...\n"));
        if fs.own_file(&path).is_none() {
            log.print("ERROR: couldn't open.\n");
        }
    }

    /// The body of SV_ActivateServer, inside its chain.
    fn activate_port(&mut self, run_physics: bool) {
        if self.engine_hooks.cvar_direct_set.is_empty() {
            self.cvars.set_string(CvarRef::Name("sv_newunit"), "0");
            self.sv.edicts.studio.sync_cvars(&self.cvars);
        } else {
            self.load_api()
                .cvar_set_string(CvarRef::Name("sv_newunit"), "0");
        }
        let max = u8::try_from(self.sv.max_clients).unwrap_or(u8::MAX);
        {
            let mut eng = LoadApi {
                random: &mut self.random,
                sv: &mut self.sv,
                hooks: &self.engine_hooks,
                cvars: &mut self.cvars,
                console: &mut self.console,
            };
            self.game_hooks.server_activate.dispatch(
                &mut self.game,
                &mut eng,
                max,
                |g, eng, max| g.server_activate(eng, max),
            );
            if let Some(error) = eng.sv.msgs.take_fatal_error() {
                eng.sv.fatal_error = Some(error);
                return;
            }
            eng.precache_model_files();
            eng.precache_res_file();
            eng.precache_map_files();
            // The original ends the game with Host_Error at the first of these.
            for error in std::mem::take(&mut eng.sv.errors) {
                eng.cvars
                    .log_mut()
                    .print(&host_error(format_args!("{error}\n")));
            }
            if let Some(text) = eng.sv.fatal.take() {
                eng.cvars.log_mut().print(&format!("{text}\n"));
            }
        }
        // The game registers its messages in its ServerActivate.
        self.sv.user_msgs.activate();
        // g_psv.state = ss_active.
        self.sv.loading = false;
        if let Some(error) = self.activation_physics(run_physics) {
            self.sv.fatal_error = Some(error);
            return;
        }
        // SV_FindModelNumbers: -1 without models/player.mdl.
        let playermodelindex = self
            .sv
            .models
            .find("models/player.mdl")
            .map_or(-1, |i| i as i32);
        let edicts = self.sv.edicts.clone();
        let max_clients = self.sv.max_clients;
        let mut eng = LoadApi {
            random: &mut self.random,
            sv: &mut self.sv,
            hooks: &self.engine_hooks,
            cvars: &mut self.cvars,
            console: &mut self.console,
        };
        let baselines = create_baselines(
            &mut self.game,
            &self.game_hooks,
            &mut eng,
            &edicts,
            max_clients,
            playermodelindex,
        );
        self.sv.baselines = baselines;
        let entries = resources::resource_entries(
            &Lists {
                sounds: &self.sv.sounds,
                models: &self.sv.models,
                generic: &self.sv.generic,
                events: &self.sv.events,
                decals: &self.sv.decals,
            },
            &self.sv.files,
            self.sv.max_clients,
        );
        self.add_resources(entries);
        if self.sv.resources.len() > RESOURCE_MAX_COUNT {
            // SV_AddResource_internal ends the original here.
            self.cvars
                .log_mut()
                .print("SV_AddResource_internal: Too many resources on server.\n");
            self.sv.resources.truncate(RESOURCE_MAX_COUNT);
        }
        self.sv.consistency_count = None;
        if self.engine_hooks.transfer_consistency_info.is_empty() {
            self.transfer_consistency_info();
        } else {
            let count = net::transfer_consistency_info::dispatch_split(self, |server| {
                server.transfer_consistency_info()
            });
            self.sv.consistency_count = Some(usize::try_from(count).unwrap_or(0));
        }
        resources::move_checked_first(&mut self.sv.resources);
        let (resources, cvars) = (&mut self.sv.resources, &mut self.cvars);
        self.sv.filecheck = None;
        if let Some((checks, added)) = crate::filecheck::load(&self.sv.files, resources, cvars) {
            self.sv.filecheck = Some(checks);
            // A count that a handler gave has the added files to count too.
            self.sv.consistency_count = self.sv.consistency_count.map(|count| count + added);
        }
        self.sv.active = true;
        hashpak::flush(&mut self.cvars, &self.sv.files);
        if !self.defer_start_log {
            self.log_started_map();
            let cfg = self.cvars.string(CvarRef::Name("mapchangecfgfile"));
            if !cfg.is_empty() {
                let queued = format!("exec {cfg}\n");
                self.cvars
                    .alert_message(AlertType::Console, b"Executing map change config file\n");
                if !self.console.queue(&queued.raw()) {
                    self.cvars.log_mut().print("Cbuf_AddText: overflow\n");
                }
            }
        }
    }

    /// Puts `entries` on the map's resource list, one SV_AddResource at a time.
    ///
    /// The original stops the server at the 4097th entry. This one cuts the list after the adds and
    /// says the text of the stop.
    fn add_resources(&mut self, entries: Vec<Resource>) {
        self.sv.resources.clear();
        if self.engine_hooks.add_resource.is_empty() {
            self.sv.resources = entries;
            resources::cut_names(&mut self.sv.resources);
            return;
        }
        for entry in entries {
            let name = entry.name.clone();
            net::add_resource::dispatch_split(
                self,
                entry.kind as i32,
                &name,
                entry.size,
                entry.flags,
                u32::try_from(entry.index).unwrap_or(u32::MAX),
                |server, kind, name, size, flags, index| {
                    let mut added = vec![Resource {
                        // A kind that the list does not have leaves the entry's own.
                        kind: ResType::from_wire(kind).unwrap_or(entry.kind),
                        name: name.to_string(),
                        size,
                        flags,
                        index: index as usize,
                        ..entry
                    }];
                    resources::cut_names(&mut added);
                    server.sv.resources.append(&mut added);
                },
            );
        }
    }

    /// SV_TransferConsistencyInfo. Gives the number of resources that the client must check.
    fn transfer_consistency_info(&mut self) -> i32 {
        let no_bounds =
            consistency::transfer(&self.sv.consistency, &mut self.sv.resources, &self.sv.files);
        for model in no_bounds {
            self.cvars.log_mut().print(&host_error(format_args!(
                "SV_SetupModelConsistency: Server unable to get bounds for {model}\n\n"
            )));
        }
        let checked = |r: &&Resource| r.flags & RES_CHECKFILE != 0;
        let count = self.sv.resources.iter().filter(checked).count();
        i32::try_from(count).unwrap_or(i32::MAX)
    }

    /// The two final SV_ActivateServer lines after SV_CreateBaseline.
    fn log_started_map(&mut self) {
        let started = match self.sv.max_clients {
            0 | 1 => "Game Started\n".to_string(),
            n => format!("{n} player server started\n"),
        };
        self.cvars.con_dprintf(&started);
        // The CRC prints as `%i`, a signed int.
        let line = format!(
            "Started map \"{}\" (CRC \"{}\")\n",
            self.sv.name, self.sv.map_crc as i32
        );
        self.cvars.log_line(&line.raw());
    }

    /// The SV_Physics turns of SV_ActivateServer. With runPhysics set as Host_Map and
    /// Host_Changelevel pass it: host_frametime 0.1 twice with one slot, else 0.8 sixteen times.
    /// SV_Physics does not move g_psv.time. No client is active yet, so a broadcast or MSG_ONE
    /// message is dropped with the load's queues (SV_UpdateToReliableMessages skips inactive
    /// clients); MSG_INIT stays in the sign-on buffer. The text of SERVER_COMMAND and CHANGE_LEVEL
    /// (Cbuf_AddText) is kept in `server_cmds` for the console to run after the load.
    fn activation_physics(&mut self, run_physics: bool) -> Option<BitError> {
        let bsp = self.sv.world.clone()?;
        // Without runPhysics there is one turn of a millisecond.
        let (frametime, turns) = if !run_physics {
            (0.001, 1)
        } else if self.sv.max_clients <= 1 {
            (0.1, 2)
        } else {
            (0.8, 16)
        };
        let movevars = crate::movevars::Movevars::from_cvars(&self.cvars);
        let user_msgs: Vec<UserMsg> = self.sv.user_msgs.iter().cloned().collect();
        let mut precache = self.sv.precache();
        let max_clients = self.sv.max_clients;
        let mut events = crate::events::EventState::new(max_clients, None);
        // The running server's slots on a level change, and new ones for the first map.
        let mut infos = std::mem::take(&mut *self.slots.lent());
        if infos.len() != max_clients {
            infos = crate::signon::new_slots(max_clients);
        }
        let mut active = vec![false; max_clients];
        let mut server_cmds = std::mem::take(&mut self.sv.server_cmds);
        // SV_SpawnServer has bumped the spawn count, so the first CHANGE_LEVEL of the
        // settle frames is queued and a second one is not (PF_changelevel_I).
        let mut last_changelevel = u32::from(self.sv.changelevel_queued);
        let mut pm = gs_pm::PmStatics::default();
        let mut scratch = crate::phys::PhysScratch::default();
        // The host clock, which starts at 1.0. A move only compares it with the last look for
        // a way out of a solid place, and a bot that joins here has had none.
        let realtime = 1.0;
        let mut force_retouch = 0.0;
        let time = self.sv.time;
        let mut eng = crate::signon::SignonApi {
            hooks: &self.engine_hooks,
            random: &mut self.random,
            files: Some(&self.sv.files),
            edicts: &mut self.sv.edicts,
            msgs: &mut self.sv.msgs,
            precache: &mut precache,
            user_msgs: &user_msgs,
            world: Some(&bsp),
            max_clients,
            infos: &mut infos,
            server_cmds: &mut server_cmds,
            execute: false,
            map: &self.sv.name,
            spawncount: 1,
            last_changelevel: &mut last_changelevel,
            server_active: true,
            pm: &mut pm,
            slots: &self.slots,
            active: &mut active,
            time,
            gtime: time as f32,
            force_retouch: &mut force_retouch,
            frametime: 0.0,
            global_trace: TraceResult::default(),
            paused: false,
            events: &mut events,
            cvars: &mut self.cvars,
        };
        let mut fatal = None;
        for _ in 0..turns {
            fatal = crate::phys::sv_physics(
                &mut eng,
                GameRef {
                    game: &mut self.game,
                    hooks: &self.game_hooks,
                },
                &bsp,
                &movevars,
                &mut scratch,
                time,
                realtime,
                frametime,
            );
            if fatal.is_some() {
                break;
            }
        }
        *self.slots.lent() = infos;
        self.sv.server_cmds = server_cmds;
        self.sv.changelevel_queued = last_changelevel == 1;
        self.sv.lightstyles = precache.lightstyles;
        fatal
    }
}

/// The count without `edicts` of liblist.gam and `-num_edicts`
/// ([`GameFs::ents_for_player_slots`] has them).
pub fn ents_for_player_slots(players: usize) -> usize {
    NUM_EDICTS + EDICTS_PER_EXTRA_PLAYER * players.max(1).saturating_sub(1)
}

/// The baseline copies only the edict fields this port has.
pub fn create_baselines<G: GameDll>(
    game: &mut G,
    hooks: &GameHooks<G>,
    eng: &mut dyn EngineApi,
    edicts: &EdictTable,
    max_clients: usize,
    playermodelindex: i32,
) -> Vec<Baseline> {
    let mut out = Vec::new();
    for (number, e) in edicts.edicts.iter().enumerate().take(edicts.num_edicts) {
        if e.free || (number > max_clients && e.v.modelindex == 0) {
            continue;
        }
        let player = number >= 1 && number <= max_clients;
        // player_mins[0] and player_maxs[0]: CS's GetHullBounds gives the standing hull.
        let mut state = hooks.create_baseline.dispatch(
            game,
            eng,
            player,
            number as i32,
            &e.v,
            playermodelindex,
            gs_pm::PLAYER_MINS[0],
            gs_pm::PLAYER_MAXS[0],
            |g, eng, player, eindex, ent, model, mins, maxs| {
                g.create_baseline(eng, player, eindex, ent, model, mins, maxs)
            },
        );
        state.number = number as i32;
        out.push(Baseline {
            number,
            entity_type: if e.v.flags & FL_CUSTOMENTITY != 0 {
                EntityType::Beam
            } else {
                EntityType::Normal
            },
            state,
            modelindex: e.v.modelindex,
            origin: e.v.origin,
            angles: e.v.angles,
            movetype: e.v.movetype,
            solid: e.v.solid,
        });
    }
    out
}

/// Works on the bytes of the file, not a path. The entity lump is left out: lump 0, or lump 1
/// for the game folder `bshift`. Returns the raw CRC, with no final step.
/// `Bsp::parse` has refused every version but 29 and 30 before.
pub fn map_crc(file: &[u8], bshift: bool) -> Option<u32> {
    if file.len() < BSP_HEADER_LEN {
        return None;
    }
    let mut crc = crc::crc32_init();
    for lump in (0..15).filter(|&lump| lump != usize::from(bshift)) {
        let at = 4 + 8 * lump;
        let ofs = i32::from_le_bytes(file[at..at + 4].try_into().ok()?);
        let len = i32::from_le_bytes(file[at + 4..at + 8].try_into().ok()?);
        let start = usize::try_from(ofs).ok()?;
        let len = usize::try_from(len).ok()?;
        let bytes = file.get(start..start.checked_add(len)?)?;
        crc = crc::crc32_process_buffer(crc, bytes);
    }
    Some(crc)
}

/// The folder with the wad that the test maps name.
#[cfg(test)]
pub(crate) fn test_wads() -> GameFs {
    let wads = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/wads");
    GameFs::new(vec![wads.into()])
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_handler_that_calls_the_action_of_its_hook_gets_the_original() {
        let mut sv = Sv::new("test", 1, 16, 1.0);
        let mut hooks = EngineHooks::default();
        let runs = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let pre = Arc::clone(&runs);
        hooks
            .precache_sound
            .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, eng, _| {
                pre.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                eng.precache_sound("inner/pre.wav");
                gs_hooks::Status::Ignored
            });
        hooks
            .precache_sound
            .on_post(gs_hooks::PRIORITY_DEFAULT, |_, eng, _, _| {
                eng.precache_sound("inner/post.wav");
                gs_hooks::Status::Ignored
            });
        let (mut cvars, mut random, mut console) = (
            Cvars::engine(),
            EngineRandom::from_idum(-1),
            Console::default(),
        );
        let mut api = LoadApi {
            sv: &mut sv,
            hooks: &hooks,
            cvars: &mut cvars,
            random: &mut random,
            console: &mut console,
        };
        for name in ["outer/one.wav", "outer/two.wav"] {
            EngineApi::precache_sound(&mut api, name);
        }
        assert_eq!(runs.load(std::sync::atomic::Ordering::Relaxed), 2);
        for name in ["inner/pre.wav", "inner/post.wav", "outer/two.wav"] {
            assert!(sv.sounds.find(name).is_some(), "{name}");
        }
    }

    use super::placement_tests::Placing;
    use super::*;
    use crate::edict::{Edict, FL_KILLME};
    use crate::precache::{LIGHTSTYLE_NORMAL, MAX_LIGHTSTYLES, MAX_MODELS};
    use gs_hooks::surface::{
        Encoder, EntVars, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
    };
    use std::path::{Path, PathBuf};
    use std::sync::{mpsc, Arc, Mutex};

    #[derive(Default)]
    struct StreamGame {
        draws: Vec<i32>,
        mark_tanklaser: bool,
        marked: Option<u16>,
        released: Vec<u16>,
        /// ServerActivate makes a MOVETYPE_NONE thinker due at this time, which thinks
        /// again `think_step` later each time it thinks.
        think_at: Option<f32>,
        think_step: f32,
        /// gpGlobals->time at each StartFrame and each Think.
        frames: Vec<f32>,
        thinks: Vec<f32>,
        /// (player, eindex, playermodelindex, mins, maxs) of each CreateBaseline call.
        baseline_args: Vec<BaselineArgs>,
        /// Every map entity but the world gets SF_NOTINDEATHMATCH with its classname.
        not_in_deathmatch: bool,
        /// The entities whose Spawn ran.
        spawned: Vec<u16>,
        /// Each Think calls SERVER_COMMAND, CHANGE_LEVEL, and a MSG_INIT and MSG_ALL message.
        settle_calls: bool,
        /// Called from ServerActivate with the engine.
        on_activate: Option<fn(&mut dyn EngineApi)>,
        /// Called from KeyValue with the engine and map key.
        on_key_value: Option<KeyValueHook>,
        /// Called from the Spawn of every entity with the engine.
        on_spawn: Option<fn(&mut dyn EngineApi)>,
        /// ServerActivate dispatches that completed.
        activate_count: usize,
        /// The map keys give the test game the bounds that its Spawn passes back
        /// through pfnSetSize.
        set_size_from_map_bounds: bool,
    }

    type BaselineArgs = (bool, i32, i32, [f32; 3], [f32; 3]);
    type KeyValueHook = fn(&mut dyn EngineApi, u16, &str, &str);

    impl GameView for StreamGame {
        fn add_to_full_pack(
            &self,
            _state: &mut EntityState,
            _e: u16,
            _ent: &EntVars,
            _host: &FullPackHost<'_>,
            _player: bool,
            _pvs: &mut PvsStatus,
            _visible: &dyn Fn() -> bool,
        ) -> bool {
            false
        }

        fn encode(
            &self,
            _encoder: Encoder,
            _current_player: u16,
            _from: &EntityState,
            _to: &EntityState,
            _edits: &mut FieldEdits,
        ) {
        }
    }

    impl gs_hooks::save::SaveGame for StreamGame {}

    impl GameDll for StreamGame {
        fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
            true
        }
        fn client_command(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _cmd: &str) -> bool {
            false
        }
        fn client_data(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _send_weapons: bool,
        ) -> ClientData {
            ClientData::default()
        }
        fn client_put_in_server(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn client_disconnect(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn client_user_info_changed(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _info: &str,
        ) -> Option<String> {
            None
        }
        fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
            let time = eng.time();
            self.thinks.push(time);
            if self.settle_calls {
                eng.server_command("echo settled\n");
                eng.change_level("de_nuke", None);
                eng.message(MsgDest::Init, 30, &[7]);
                eng.message(MsgDest::All, 31, &[8]);
            }
            let step = self.think_step;
            if let Some(v) = eng.ent_mut(ent) {
                v.nextthink = time + step;
            }
        }
        fn start_frame(&mut self, eng: &mut dyn EngineApi) {
            self.frames.push(eng.time());
        }
        fn player_pre_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn player_post_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn touch(&mut self, _eng: &mut dyn EngineApi, _touched: u16, _other: u16) {}
        fn blocked(&mut self, _eng: &mut dyn EngineApi, _pusher: u16, _other: u16) {}
        fn key_value(&mut self, eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) {
            if self.not_in_deathmatch && ent != 0 && key == "classname" {
                if let Some(v) = eng.ent_mut(ent) {
                    v.spawnflags |= 2048;
                }
            }
            if self.set_size_from_map_bounds && matches!(key, "mins" | "maxs") {
                let mut fields = value.split_ascii_whitespace();
                let bounds = std::array::from_fn(|_| {
                    fields
                        .next()
                        .expect("three bounds fields")
                        .parse()
                        .expect("a bounds field")
                });
                let v = eng.ent_mut(ent).expect("map entity");
                if key == "mins" {
                    v.mins = bounds;
                } else {
                    v.maxs = bounds;
                }
            }
            if let Some(call) = self.on_key_value {
                call(eng, ent, key, value);
            }
        }
        fn spawn(&mut self, eng: &mut dyn EngineApi, ent: u16) -> bool {
            self.spawned.push(ent);
            self.draws.push(eng.random_long(0, 1_000_000));
            if self.set_size_from_map_bounds {
                let v = eng.ent(ent).expect("map entity");
                eng.set_size(ent, v.mins, v.maxs);
            }
            if let Some(call) = self.on_spawn {
                call(eng);
            }
            true
        }
        fn create_baseline(
            &mut self,
            _eng: &mut dyn EngineApi,
            player: bool,
            eindex: i32,
            ent: &EntVars,
            playermodelindex: i32,
            mins: [f32; 3],
            maxs: [f32; 3],
        ) -> EntityState {
            self.baseline_args
                .push((player, eindex, playermodelindex, mins, maxs));
            EntityState {
                modelindex: i32::from(ent.modelindex),
                ..EntityState::default()
            }
        }
        fn release_entity_private_data(&mut self, _eng: &mut dyn EngineApi, ent: u16) {
            self.released.push(ent);
        }
        fn server_activate(&mut self, eng: &mut dyn EngineApi, _max_clients: u8) {
            self.activate_count += 1;
            self.draws.push(eng.random_long(0, 1_000_000));
            if let Some(call) = self.on_activate {
                call(eng);
            }
            if self.mark_tanklaser {
                let ent = eng.create_entity().expect("an edict for the tanklaser");
                eng.set_model(ent, "maps/testroom.bsp");
                let v = eng.ent_mut(ent).expect("the tanklaser");
                v.classname = "func_tanklaser".to_string();
                v.flags |= FL_KILLME;
                self.marked = Some(ent);
            }
            if let Some(at) = self.think_at {
                let ent = eng.create_entity().expect("an edict for the thinker");
                let v = eng.ent_mut(ent).expect("the thinker");
                v.movetype = crate::edict::MOVETYPE_NONE;
                v.nextthink = at;
            }
        }
        fn setup_visibility(
            &mut self,
            _eng: &mut dyn EngineApi,
            _view: u16,
            _client: u16,
        ) -> Option<[f32; 3]> {
            None
        }
    }

    /// A game folder with `files` in it, removed when dropped.
    struct TempGame(PathBuf);

    impl TempGame {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let dir = std::env::temp_dir().join(format!("tinyhlds-{name}-{}", std::process::id()));
            for (rel, bytes) in files {
                let path = dir.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, bytes).unwrap();
            }
            TempGame(dir)
        }

        /// A game with the files `models/full-0.mdl` and up, one for each model slot.
        fn with_full_models(name: &str) -> Self {
            let names: Vec<_> = (0..MAX_MODELS)
                .map(|i| format!("models/full-{i}.mdl"))
                .collect();
            let files: Vec<_> = names.iter().map(|n| (n.as_str(), &b"IDST"[..])).collect();
            Self::new(name, &files)
        }
    }

    impl Drop for TempGame {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// testroom with the world keys `world`. Its textures are in wads with `external`.
    fn room(world: &str, external: bool) -> Vec<u8> {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let mut file = std::fs::read(path).expect("test map");
        let int = |file: &[u8], at: usize| {
            i32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize
        };
        // Header: a version, then (offset, length) of the entities, planes and textures.
        let textures = int(&file, 4 + 8 * 2);
        for i in 0..int(&file, textures) {
            let miptex = textures + int(&file, textures + 4 + 4 * i);
            let offset = if external { 0i32 } else { 40 };
            file[miptex + 24..miptex + 28].copy_from_slice(&offset.to_le_bytes());
        }
        let entities = format!("{{ {world} \"classname\" \"worldspawn\" }}");
        let at = file.len() as i32;
        file[4..8].copy_from_slice(&at.to_le_bytes());
        file[8..12].copy_from_slice(&(entities.len() as i32).to_le_bytes());
        file.extend_from_slice(entities.as_bytes());
        file
    }

    /// Replaces testroom's entity lump without changing its map geometry.
    fn room_with_entities(entities: &str) -> Vec<u8> {
        let mut file = room("", false);
        let at = file.len() as i32;
        file[4..8].copy_from_slice(&at.to_le_bytes());
        file[8..12].copy_from_slice(&(entities.len() as i32).to_le_bytes());
        file.extend_from_slice(entities.as_bytes());
        file
    }

    fn write_map_pak(root: &Path, map: &[u8]) {
        let name = b"maps/testroom.bsp";
        let mut entry = [0; 64];
        entry[..name.len()].copy_from_slice(name);
        entry[56..60].copy_from_slice(&12i32.to_le_bytes());
        entry[60..].copy_from_slice(&(map.len() as i32).to_le_bytes());
        let directory = 12 + map.len();
        let mut pak = Vec::with_capacity(directory + entry.len());
        pak.extend_from_slice(b"PACK");
        pak.extend_from_slice(&(directory as i32).to_le_bytes());
        pak.extend_from_slice(&(entry.len() as i32).to_le_bytes());
        pak.extend_from_slice(map);
        pak.extend_from_slice(&entry);
        std::fs::write(root.join("pak0.pak"), pak).expect("map pak");
    }

    /// Loads `file` as `map` with eight slots and activates it. Returns the console text of
    /// the activation.
    fn load(server: &mut Server<StreamGame>, map: &str, file: &[u8], game: &TempGame) -> String {
        server
            .spawn_server(map, file, 8, &GameFs::new(vec![game.0.clone()]))
            .expect("map loads");
        let mut console = String::new();
        server.cvars.log_mut().begin_redirect(&mut console);
        server.activate();
        server.cvars.log_mut().end_redirect(&mut console, false);
        console
    }

    #[test]
    fn a_whole_map_loads_from_pak0() {
        let game = TempGame::new("pak-map", &[]);
        std::fs::create_dir_all(&game.0).expect("game folder");
        write_map_pak(&game.0, &room("", false));
        let fs = GameFs::new(vec![game.0.clone()]);
        let map = fs.read("maps/testroom.bsp").expect("map in pak");
        let mut server = server_with(None);
        server
            .spawn_server("testroom", &map, 8, &fs)
            .expect("pak map loads");
        server.activate();
        assert!(server.sv.active);
        assert_eq!(server.sv.models.name(1), Some("maps/testroom.bsp"));
    }

    fn server_with(on_activate: Option<fn(&mut dyn EngineApi)>) -> Server<StreamGame> {
        Server::with_parts(
            StreamGame {
                on_activate,
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        )
    }

    /// The console text of a load of testroom with `slots` slots and what `start` sets.
    fn started(
        slots: usize,
        start: &[(&str, &str)],
        game: &TempGame,
    ) -> (Server<StreamGame>, String, Result<(), SpawnError>) {
        started_in(slots, start, &GameFs::new(vec![game.0.clone()]))
    }

    fn started_in(
        slots: usize,
        start: &[(&str, &str)],
        fs: &GameFs,
    ) -> (Server<StreamGame>, String, Result<(), SpawnError>) {
        let mut server = server_with(None);
        for (name, value) in start {
            server.cvars.set_string(CvarRef::Name(name), value);
        }
        let mut console = String::new();
        server.cvars.log_mut().begin_redirect(&mut console);
        let loaded = server.spawn_server("testroom", &room("", false), slots, fs);
        if loaded.is_ok() {
            server.activate();
        }
        server.cvars.log_mut().end_redirect(&mut console, false);
        (server, console, loaded)
    }

    /// The texts a reference console shows, in its order, and the cvars a map start sets.
    #[test]
    fn a_map_start_sets_its_cvars_and_says_each_step() {
        let game = TempGame::new("map-start", &[("maps/x.txt", b"")]);
        let start = [
            ("developer", "1"),
            ("skill", "7.4"),
            ("coop", "1"),
            ("deathmatch", "1"),
            ("sv_newunit", "3"),
            ("sv_clienttrace", "0"),
        ];
        let (server, console, loaded) = started(8, &start, &game);
        loaded.expect("map loads");
        let cvar = |server: &Server<StreamGame>, name| {
            server.cvars.string(CvarRef::Name(name)).to_string()
        };
        let names = ["skill", "deathmatch", "sv_newunit", "sv_clienttrace"];
        assert_eq!(names.map(|name| cvar(&server, name)), ["3", "0", "0", "0"]);
        let steps = [
            "Spawn Server testroom",
            "Clearing memory",
            "0 entities inhibited",
            "8 player server started",
        ];
        let said: Vec<&str> = console.lines().filter(|l| steps.contains(l)).collect();
        assert_eq!(said, steps, "{console}");

        // An i386 makes the lowest integer of what is too large for one.
        for skill in ["-3", "1e10"] {
            let (server, console, _) = started(1, &[start[0], ("skill", skill), start[5]], &game);
            assert_eq!(cvar(&server, "skill"), "0");
            assert_eq!(cvar(&server, "sv_clienttrace"), "1");
            assert!(console.ends_with("Game Started\n"), "{console}");
        }
    }

    /// `clientcrccheck` of liblist.gam: the map needs the client library, whose MD5 the serverinfo
    /// then carries.
    #[test]
    fn a_client_crc_check_needs_the_client_library() {
        let liblist: &[u8] = b"clientcrccheck \"1\"\n";
        let game = TempGame::new("crccheck-none", &[("liblist.gam", liblist)]);
        let (server, _, loaded) = started_in(8, &[], &GameFs::of_game(&game.0));
        assert_eq!(
            loaded.err().map(|e| e.to_string()).as_deref(),
            Some("Couldn't CRC client side dll:  cl_dlls//client.dll")
        );
        assert!(!server.sv.active);

        let files = [("liblist.gam", liblist), ("cl_dlls/client.dll", b"abc")];
        let game = TempGame::new("crccheck", &files);
        let (server, _, loaded) = started_in(8, &[], &GameFs::of_game(&game.0));
        loaded.expect("map loads");
        assert_eq!(server.sv.client_dll_md5, gs_proto::md5::md5(b"abc"));
    }

    /// Mod_LoadModel over two maps: `developer 2` names each file it reads, a studio model stays in
    /// memory, and a sprite that changed on the disk stops the server.
    #[test]
    fn a_model_is_compared_with_the_one_of_an_earlier_map() {
        let precache: fn(&mut dyn EngineApi) = |eng| {
            eng.precache_model("models/a.mdl");
            eng.precache_model("sprites/b.spr");
        };
        let files: [(&str, &[u8]); 2] = [("models/a.mdl", b"IDST1"), ("sprites/b.spr", b"IDSP1")];
        let game = TempGame::new("mod-known", &files);
        let fs = GameFs::new(vec![game.0.clone()]);
        let mut server = server_with(None);
        server.cvars.set_string(CvarRef::Name("developer"), "2");
        server.game.on_spawn = Some(precache);
        let load = |server: &mut Server<StreamGame>| {
            let mut console = String::new();
            server.cvars.log_mut().begin_redirect(&mut console);
            let loaded = server.spawn_server("testroom", &room("", false), 8, &fs);
            server.cvars.log_mut().end_redirect(&mut console, false);
            let read: Vec<String> = (console.lines())
                .filter(|l| l.starts_with("loading "))
                .map(str::to_owned)
                .collect();
            (loaded.map_err(|e| e.to_string()), read)
        };

        let (loaded, read) = load(&mut server);
        assert_eq!(loaded, Ok(()));
        assert_eq!(
            read,
            [
                "loading maps/testroom.bsp",
                "loading models/a.mdl",
                "loading sprites/b.spr"
            ]
        );

        std::fs::write(game.0.join("models/a.mdl"), b"IDST2").unwrap();
        let (loaded, read) = load(&mut server);
        assert_eq!(loaded, Ok(()));
        assert_eq!(read, ["loading maps/testroom.bsp", "loading sprites/b.spr"]);

        std::fs::write(game.0.join("sprites/b.spr"), b"IDSP2").unwrap();
        let (loaded, _) = load(&mut server);
        let fatal = loaded.err().or_else(|| server.sv.fatal.clone());
        assert_eq!(
            fatal.as_deref(),
            Some(
                "Mod_LoadModel: sprites/b.spr has been modified since starting the engine.  \
                 Consider running system diagnostics to check for faulty hardware."
            )
        );
    }

    /// ED_LoadFromFile cannot continue after a Spawn writes past g_psv.signon: the Sys_Error occurs
    /// before SV_ActivateServer and before its inhibited-entity line.
    #[test]
    fn an_entity_spawn_msg_init_error_stops_before_serveractivate() {
        let overflow: fn(&mut dyn EngineApi) = |eng| {
            eng.message(MsgDest::Init, 30, &[0; 40_000]);
        };
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut server = server_with(None);
        server.game.on_spawn = Some(overflow);
        let mut console = String::new();
        server.cvars.log_mut().begin_redirect(&mut console);

        let loaded = server.spawn_server("testroom", &file, 1, &test_wads());
        server.activate();

        server.cvars.log_mut().end_redirect(&mut console, false);
        let error = "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Server Signon Buffer";
        assert!(
            loaded.is_ok(),
            "the Sys_Error is carried to the common path"
        );
        assert_eq!(server.game.spawned, [0, 2], "later entities did not spawn");
        assert_eq!(
            server.sv.fatal_error.map(BitError::message),
            Some(error.to_owned())
        );
        assert_eq!(server.game.activate_count, 0, "ServerActivate did not run");
        assert!(!console.contains("entities inhibited"));

        let root = std::env::temp_dir().join(format!(
            "tinyhlds-spawn-msg-init-overflow-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        use crate::server_log::{LocalTime, LogSetup};
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        server.cvars.log_mut().setup(LogSetup {
            game_dir: root.clone(),
            game: "cstrike".into(),
            version: String::new(),
            max_clients: 1,
            con: Arc::new(move |_, line| sink.lock().unwrap().push(line.to_owned())),
        });
        server.cvars.log_mut().set_clock(Arc::new(|| LocalTime {
            year: 2026,
            mon: 3,
            mday: 7,
            hour: 9,
            min: 5,
            sec: 2,
        }));
        let data = crate::signon::SignonData {
            consistency_files: (server.sv.consistency.entries().iter())
                .map(|e| e.name.clone())
                .collect(),
            map_crc: server.sv.map_crc,
            client_dll_md5: server.sv.client_dll_md5,
            mod_known: server.sv.mod_known.clone(),
            cd_audio_track: server.sv.cd_audio_track,
            user_msgs: server.sv.user_msgs.iter().cloned().collect(),
            deltas: Vec::new(),
            encoder_init: Default::default(),
            movevars: crate::movevars::Movevars::defaults(),
            resources: Arc::from(server.sv.resources.clone()),
            consistency_count: server.sv.consistency_count,
            filecheck: server.sv.filecheck.clone(),
            download_url: String::new(),
            baselines: server.sv.baselines.clone(),
            edicts: server.sv.edicts.clone(),
            world: server.sv.world.clone(),
            precache: server.sv.precache(),
            activation: crate::signon::Activation::of(&server.sv),
        };
        let info = crate::signon::SignonInfo {
            hostname: "tiny".into(),
            folder: "cstrike".into(),
            map: "testroom".into(),
            max_clients: 1,
            spawncount: 7,
            fs_root: root.clone(),
            data,
            debug: false,
        };
        let (routes, _dropped) = mpsc::channel();
        let mut running =
            crate::signon::SignonServer::new(info, 1, routes, server.into_game_side());
        running.run_startup();
        assert_eq!(running.stop_requested(), Some(crate::svcmd::Stop::Fatal));
        assert_eq!(
            *lines.lock().unwrap(),
            [format!("FATAL ERROR (shutting down): {error}")]
        );
        assert_eq!(
            std::fs::read_to_string(root.join("sys_error.log")).unwrap(),
            format!("L 07/03/2026 - 09:05:02: (map \"testroom\") {error}\n")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// With one slot no PAS is made, so the map start itself checks the number of leafs.
    #[test]
    fn a_map_with_too_many_leafs_does_not_start_with_one_slot() {
        let mut file = room("", false);
        // `visleafs` of model 0, dmodel_t.
        let models = u32::from_le_bytes(file[4 + 14 * 8..][..4].try_into().expect("4 bytes"));
        file[models as usize + 52..][..4].copy_from_slice(&40_000i32.to_le_bytes());
        let game = TempGame::new("leafs", &[("maps/x.txt", b"")]);
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server_with(None).spawn_server("testroom", &file, 1, &fs);
        assert_eq!(
            error.expect_err("the engine ends here").to_string(),
            "SV_SpawnServer: oversized g_psv.worldmodel->numleafs: 40000"
        );
    }

    /// SetMinMaxSize Host_Errors when a map entity gives its game backwards bounds. This loader
    /// returns SpawnError, whereas an original dedicated server falls through to Sys_Error and
    /// exits.
    #[test]
    fn a_map_with_backwards_bounds_ends_the_level() {
        let game = TempGame::new("backwards-bounds", &[]);
        let mut server = Server::with_parts(
            StreamGame {
                set_size_from_map_bounds: true,
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server(
                "testroom",
                &room_with_entities(
                    r#"{ "classname" "worldspawn" }
                       { "classname" "func_plat" "mins" "8 0 0" "maxs" "0 0 0" }"#,
                ),
                8,
                &fs,
            )
            .expect_err("backwards map bounds return a load error");
        assert_eq!(
            error.to_string(),
            "Host_Error: SetMinMaxSize: backwards mins/maxs"
        );
    }

    /// ED_LoadFromFile stops at the Host_Error from this entity's Spawn, before it parses the next
    /// block.
    #[test]
    fn a_map_load_keeps_its_first_error_before_the_next_entity() {
        let game = TempGame::new("first-entity-error", &[]);
        let mut server = Server::with_parts(
            StreamGame {
                set_size_from_map_bounds: true,
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server(
                "testroom",
                &room_with_entities(
                    r#"{ "classname" "worldspawn" }
                       { "classname" "func_plat" "mins" "8 0 0" "maxs" "0 0 0" }
                       { "origin" "0 0 0" }"#,
                ),
                8,
                &fs,
            )
            .expect_err("backwards map bounds end the load before the next entity");
        assert_eq!(
            error.to_string(),
            "Host_Error: SetMinMaxSize: backwards mins/maxs"
        );
    }

    /// A fatal brush-model load error remains first when its Spawn next reaches SetMinMaxSize.
    #[test]
    fn a_brush_model_error_wins_over_later_backwards_bounds() {
        fn precache_bad_brush_model_then_set_backwards_bounds(eng: &mut dyn EngineApi) {
            eng.precache_model("models/box.bsp");
            eng.set_size(0, [8.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
        }

        let model = room(r#""wad" "a.wad""#, true);
        let game = TempGame::new("first-brush-model-error", &[("models/box.bsp", &model)]);
        let mut server = Server::with_parts(
            StreamGame {
                on_spawn: Some(precache_bad_brush_model_then_set_backwards_bounds),
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server("testroom", &room("", false), 8, &fs)
            .expect_err("a bad brush model returns a load error");
        assert_eq!(error.to_string(), "TEX_InitFromWad: couldn't open a.wad");
    }

    /// PF_setmodel_I reaches SetMinMaxSize after loading a sprite's file bounds. Its Host_Error
    /// falls through to Sys_Error and exits an original dedicated server.
    #[test]
    fn a_map_with_a_sprite_with_backwards_bounds_ends_the_level() {
        fn set_bad_sprite(eng: &mut dyn EngineApi) {
            eng.precache_model("sprites/bad.spr");
            eng.set_model(0, "sprites/bad.spr");
        }

        // The 40-byte dsprite_t, a zero-size palette, a SPR_SINGLE frame, and one 1x1 pixel.
        let mut sprite = vec![0; 40 + 2 + 4 + 16 + 1];
        sprite[..4].copy_from_slice(b"IDSP");
        sprite[4..8].copy_from_slice(&2i32.to_le_bytes());
        // dsprite_t: width at 20, height at 24, numframes at 28.
        sprite[20..24].copy_from_slice(&(-2i32).to_le_bytes());
        sprite[24..28].copy_from_slice(&2i32.to_le_bytes());
        sprite[28..32].copy_from_slice(&1i32.to_le_bytes());
        // The frame starts after the header, palette size, and SPR_SINGLE type.
        sprite[42 + 4 + 8..42 + 4 + 12].copy_from_slice(&1i32.to_le_bytes());
        sprite[42 + 4 + 12..42 + 4 + 16].copy_from_slice(&1i32.to_le_bytes());
        let game = TempGame::new("bad-sprite-bounds", &[("sprites/bad.spr", &sprite)]);
        let mut server = Server::with_parts(
            StreamGame {
                on_spawn: Some(set_bad_sprite),
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server("testroom", &room("", false), 8, &fs)
            .expect_err("backwards sprite bounds return a load error");
        match error {
            SpawnError::Fatal(text) => {
                assert_eq!(text, "Host_Error: SetMinMaxSize: backwards mins/maxs");
            }
            other => panic!("unexpected map-load error: {other}"),
        }
    }

    /// A Host_Error during a map load leaves its first text visible; the original does not continue
    /// to a later PF_setsize_I Host_Error.
    #[test]
    fn the_first_map_load_error_wins_over_later_backwards_bounds() {
        fn fill_model_precache_then_set_backwards_bounds(eng: &mut dyn EngineApi) {
            for i in 0..MAX_MODELS {
                eng.precache_model(&format!("models/full-{i}.mdl"));
            }
            eng.set_size(0, [8.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
        }

        let game = TempGame::with_full_models("first-load-error");
        let mut server = Server::with_parts(
            StreamGame {
                on_spawn: Some(fill_model_precache_then_set_backwards_bounds),
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server("testroom", &room("", false), 8, &fs)
            .expect_err("a full model precache returns a load error");
        match error {
            SpawnError::Precache(text) => {
                assert_eq!(
                    text,
                    "PF_precache_model_I_internal: Model 'models/full-510.mdl' failed to precache \
                     because the item count is over the 512 limit.\nReduce the number of brush \
                     models and/or regular models in the map to correct this."
                );
            }
            other => panic!("unexpected map-load error: {other}"),
        }
    }

    /// PF_precache_model_I asks Mod_ForName to stop without the file, also for a name with `!`. The
    /// first missing file is the one that is named.
    #[test]
    fn a_missing_model_file_stops_the_map_load() {
        fn precache(eng: &mut dyn EngineApi) {
            for name in ["models/here.mdl", "!models/gone.mdl", "sprites/gone.spr"] {
                eng.precache_model(name);
            }
        }
        let files: [(&str, &[u8]); 1] = [("models/here.mdl", b"IDST")];
        let game = TempGame::new("missing-model", &files);
        let mut server = server_with(None);
        server.game.on_spawn = Some(precache);
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server("testroom", &room("", false), 8, &fs)
            .expect_err("the file is missing");
        assert_eq!(
            error.to_string(),
            "Mod_LoadModel: models/gone.mdl not found"
        );
    }

    /// ED_ParseEdict stops after a KeyValue Host_Error, before a later model key or Spawn.
    #[test]
    fn a_key_value_error_stops_before_a_later_model_key_and_spawn() {
        fn fill_model_precache(eng: &mut dyn EngineApi) {
            // Slot zero is empty and the map already owns slot one.
            for i in 0..MAX_MODELS - 2 {
                eng.precache_model(&format!("models/full-{i}.mdl"));
            }
        }

        fn set_backwards_bounds_on_mins(
            eng: &mut dyn EngineApi,
            ent: u16,
            key: &str,
            _value: &str,
        ) {
            if key == "mins" {
                eng.set_size(ent, [8.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
            }
        }

        let game = TempGame::with_full_models("key-value-error");
        let mut server = Server::with_parts(
            StreamGame {
                on_key_value: Some(set_backwards_bounds_on_mins),
                on_spawn: Some(fill_model_precache),
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        let fs = GameFs::new(vec![game.0.clone()]);
        let error = server
            .spawn_server(
                "testroom",
                &room_with_entities(
                    r#"{ "classname" "worldspawn" }
                       { "classname" "func_wall" "mins" "1 1 1" "model" "*99" }"#,
                ),
                8,
                &fs,
            )
            .expect_err("a KeyValue bounds error ends the load");
        assert_eq!(
            error.to_string(),
            "Host_Error: SetMinMaxSize: backwards mins/maxs"
        );
        assert_eq!(server.game.spawned, [0], "the func_wall Spawn did not run");
    }

    /// sv_use_entity_file 1 reads maps/NAME.ent in place of the map's entities, and 2 makes it.
    #[test]
    fn an_entity_file_takes_the_place_of_the_entities_of_the_map() {
        let game = TempGame::new("entity-file", &[("maps/x.txt", b"")]);
        let ent = game.0.join("maps/testroom.ent");
        let (default, custom) = (
            "Using default entities...\n",
            "Using custom entity file: maps/testroom.ent\n",
        );
        let load = |mode| started(8, &[("sv_use_entity_file", mode)], &game);
        assert_eq!(load("0").1, "");
        assert_eq!(load("1").1, default);
        assert!(!ent.exists());
        assert_eq!(load("2").1, default);
        let text = std::fs::read_to_string(&ent).expect("the file is made");
        assert_eq!(text, "{  \"classname\" \"worldspawn\" }");

        let more = format!("// more\n{text}\n{{ \"classname\" \"info_target\" }}");
        std::fs::write(&ent, more).expect("write");
        let (server, console, _) = load("2");
        assert_eq!(console, custom);
        assert_eq!(server.game.spawned, [0, 9]);

        // ED_ParseEdict reads no block without a classname, but the world's has one anyway.
        std::fs::write(&ent, "{ \"message\" \"hi\" }").expect("write");
        let (server, _, loaded) = load("1");
        loaded.expect("a world without a classname loads");
        assert_eq!(server.sv.edicts.edicts[0].v.classname, "worldspawn");
        std::fs::write(&ent, format!("{text} {{ \"origin\" \"0 0 0\" }}")).expect("write");
        let error = load("1").2.expect_err("the engine ends here");
        assert_eq!(
            error.to_string(),
            "Host_Error: ED_LoadFromFile: found origin when expecting {"
        );
    }

    #[test]
    fn an_entity_file_gives_the_game_a_targetname_that_is_not_utf8() {
        use gs_proto::text::Text as _;
        static VALUES: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
        fn keep(_eng: &mut dyn EngineApi, _ent: u16, key: &str, value: &str) {
            if key == "targetname" {
                VALUES.lock().unwrap().push(value.raw().into_owned());
            }
        }
        let ent = b"{ \"classname\" \"worldspawn\" }\n\
                    { \"classname\" \"info_target\" \"targetname\" \"\xcf\xf0 \xc3\x80\xff\" }";
        let game = TempGame::new("entity-bytes", &[("maps/testroom.ent", ent)]);
        let mut server = Server::with_parts(
            StreamGame {
                on_key_value: Some(keep),
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        server
            .cvars
            .set_float(CvarRef::Name("sv_use_entity_file"), 1.0);
        let fs = GameFs::new(vec![game.0.clone()]);
        server
            .spawn_server("testroom", &room("", false), 8, &fs)
            .expect("the map loads");
        assert_eq!(*VALUES.lock().unwrap(), [b"\xcf\xf0 \xc3\x80\xff".to_vec()]);
    }

    #[test]
    fn a_map_load_writes_the_uploads_and_drops_a_file_that_is_too_large() {
        let (file, game) = (
            room("", false),
            TempGame::new("uploads", &[("custom.hpk", &vec![0; 4_000_000])]),
        );
        let mut server = server_with(None);
        let pak = game.0.join("custom.hpk");
        let (res, data) = hashpak::tests::lump("a.wad", 1, 1024);
        let fs = GameFs::new(vec![game.0.clone()]);
        hashpak::add_lump(&mut server.cvars, &fs, true, "custom.hpk", &res, &data);
        let console = load(&mut server, "room", &file, &game);
        assert!(console.contains("Creating HPAK custom.hpk.\n"), "{console}");
        assert_eq!(std::fs::metadata(&pak).unwrap().len(), 12 + 1024 + 4 + 144);
    }

    /// The generic files a client is told to download: (index, name).
    fn generics(server: &Server<StreamGame>) -> Vec<(usize, &str)> {
        let generic = |r: &&Resource| r.kind == resources::ResType::Generic;
        let list = server.sv.resources.iter().filter(generic);
        list.map(|r| (r.index, r.name.as_str())).collect()
    }

    fn generic_names(server: &Server<StreamGame>) -> Vec<&str> {
        generics(server).into_iter().map(|(_, name)| name).collect()
    }

    /// TEX_InitFromWad: the wads are listed first, without their folders and without the wads every
    /// player has.
    #[test]
    fn the_wads_of_the_map_come_first() {
        let names = [
            "halflife.wad",
            "cs_dust.wad",
            "xeno.wad",
            "my.wad",
            "decals.wad",
            "cs.v2",
        ];
        let empty = wad3(&[]);
        let game = TempGame::new("wads", &names.map(|name| (name, empty.as_slice())));
        let mut server = server_with(Some(|eng| {
            eng.precache_generic("first.txt");
        }));
        let wads = r#""wad" "\sierra\half-life\valve\HalfLife.wad;;\x\cs_dust.wad;a/pldecal.wad;tempdecal1.wad;xeno.wad;c/My.WAD;decals.wad;CS_DUST.wad;cs.v2.wad""#;
        load(&mut server, "a", &room(wads, true), &game);
        assert_eq!(
            generics(&server),
            [
                (0, "cs_dust.wad"),
                (1, "My.wad"),
                (2, "cs.v2"),
                (3, "first.txt")
            ]
        );
        // `wadpath` is kept for a map without the key.
        load(&mut server, "b", &room("", true), &game);
        assert_eq!(generic_names(&server)[0], "cs_dust.wad");
        // A map with its own textures opens no wad.
        load(&mut server, "c", &room(wads, false), &game);
        assert_eq!(generic_names(&server), ["first.txt"]);
    }

    /// What a spawn of testroom with `world` and with its textures in wads prints to a developer.
    fn spawn_with_wads(
        world: &str,
        on_activate: Option<fn(&mut dyn EngineApi)>,
        game: &TempGame,
    ) -> (String, Result<(), SpawnError>) {
        let mut server = server_with(on_activate);
        server.cvars.set_float(CvarRef::Name("developer"), 1.0);
        let mut console = String::new();
        server.cvars.log_mut().begin_redirect(&mut console);
        let fs = GameFs::new(vec![game.0.clone()]);
        let end = server.spawn_server("a", &room(world, true), 8, &fs);
        server.cvars.log_mut().end_redirect(&mut console, false);
        (console, end)
    }

    /// TEX_InitFromWad and SafeRead.
    #[test]
    fn a_map_without_its_wads_ends_the_server() {
        let game = TempGame::new("nowads", &[]);
        let end = |wad: &str| {
            let key = format!("\"wad\" \"x/{wad};pldecal.wad\"");
            spawn_with_wads(&key, None, &game)
                .1
                .map_err(|e| e.to_string())
        };
        let error = |text: &str| Err(text.to_string());
        std::fs::create_dir_all(&game.0).unwrap();
        assert_eq!(end("a.wad"), error("TEX_InitFromWad: couldn't open a.wad"));
        assert_eq!(
            end("halflife.wad"),
            error("TEX_InitFromWad: couldn't open halflife.wad")
        );
        let file = game.0.join("a.wad");
        std::fs::write(&file, b"WAD4\0\0\0\0\0\0\0\0").unwrap();
        assert_eq!(
            end("a.wad"),
            error("TEX_InitFromWad: a.wad isn't a wadfile")
        );
        std::fs::write(&file, b"WAD2\0\0").unwrap();
        assert_eq!(end("a.wad"), error("SafeRead: File read failure"));
        // The directory, then the texture, past the end of the file.
        std::fs::write(&file, b"WAD2\x01\0\0\0\x0c\0\0\0").unwrap();
        assert_eq!(end("a.wad"), error("SafeRead: File read failure"));
        std::fs::write(&file, wad3(&[])).unwrap();
        assert_eq!(end("a.wad"), Ok(()));
        let bsp = Bsp::parse(&room("", true)).unwrap();
        let mut wad = wad3(&[(&bsp.textures[0].as_ref().unwrap().name, 0)]);
        wad[12 + 4] = 200;
        std::fs::write(&file, wad).unwrap();
        assert_eq!(end("a.wad"), error("SafeRead: File read failure"));
    }

    /// Mod_LoadTextures opens the wads of a brush model that the game precaches.
    #[test]
    fn a_brush_model_without_its_wads_ends_the_server() {
        let model = room(r#""wad" "a.wad""#, true);
        let game = TempGame::new("modelwads", &[("models/box.bsp", &model)]);
        let precache: fn(&mut dyn EngineApi) = |eng| {
            eng.precache_model("models/box.bsp");
            eng.precache_model("");
        };
        let mut server = server_with(None);
        server.game.on_spawn = Some(precache);
        let fs = GameFs::new(vec![game.0.clone()]);
        let end = server.spawn_server("a", &room("", false), 8, &fs);
        assert_eq!(
            end.map_err(|e| e.to_string()),
            Err("TEX_InitFromWad: couldn't open a.wad".to_string())
        );
    }

    /// TEX_LoadLump. Names are compared without their case.
    #[test]
    fn a_texture_that_is_in_no_wad_is_named() {
        let bsp = Bsp::parse(&room("", true)).unwrap();
        let names: Vec<String> = bsp
            .textures
            .iter()
            .flatten()
            .map(|t| t.name.to_string())
            .collect();
        let (first, rest) = names.split_first().unwrap();
        let game = TempGame::new(
            "lostwads",
            &[
                ("a.wad", &wad3(&[])),
                ("b.wad", &wad3(&[(&first.to_ascii_uppercase(), 0)])),
            ],
        );
        let (console, end) = spawn_with_wads(r#""wad" "a.wad;b.wad""#, None, &game);
        assert!(end.is_ok());
        let wads = "Using WAD File: a.wad\nUsing WAD File: b.wad\n";
        let mut warnings = String::new();
        for name in rest {
            warnings += &format!("WARNING: texture lump \"{name}\" not found\n");
        }
        assert!(
            console.contains(&(wads.to_owned() + &warnings)),
            "{console}"
        );
        assert!(
            !console.contains(&format!("\"{first}\" not found")),
            "{console}"
        );
    }

    /// Con_SafePrintf writes to stdout alone on Linux, so the console shows the line and
    /// qconsole.log does not.
    #[test]
    fn the_warning_about_a_missing_texture_stays_out_of_qconsole_log() {
        use crate::log::Level;
        use crate::server_log::LogSetup;
        use std::sync::Mutex;

        let game = TempGame::new("safeprintf", &[("a.wad", &wad3(&[]))]);
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let mut server = server_with(None);
        server.cvars.log_mut().setup(LogSetup {
            game_dir: PathBuf::new(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 8,
            con: Arc::new(move |level, line| sink.lock().unwrap().push((level, line.to_owned()))),
        });
        let fs = GameFs::new(vec![game.0.clone()]);
        let map = room(r#""wad" "a.wad""#, true);
        server.spawn_server("a", &map, 8, &fs).expect("spawns");
        let lines = lines.lock().unwrap();
        let mut warnings = lines
            .iter()
            .filter(|(_, line)| line.starts_with("WARNING: texture lump"))
            .peekable();
        assert!(warnings.peek().is_some(), "{lines:?}");
        assert!(
            warnings.all(|(level, _)| *level == Level::Redirected),
            "{lines:?}"
        );
    }

    /// PF_precache_generic_I and PF_precache_model_I.
    #[test]
    fn a_generic_file_is_listed_once_and_not_when_it_is_a_sound_or_model() {
        let game = TempGame::new("generic", &[]);
        let mut server = server_with(Some(|eng| {
            let long = "x".repeat(70);
            assert_eq!(eng.precache_generic("!a.txt"), 0);
            assert_eq!(eng.precache_generic("gfx\\b.tga"), 1);
            assert_eq!(eng.precache_generic("GFX/B.tga"), 1);
            assert_eq!(eng.precache_generic(&long), 2);
            eng.precache_sound("misc/hit.wav");
            assert_eq!(eng.precache_generic("sound/Misc/hit.wav"), 0);
            assert_eq!(eng.precache_model("models/Gun.mdl"), 2);
            assert_eq!(eng.precache_generic("models/Gun.mdl"), 0);
            // Both precaches use the original engine's case-sensitive modelsMap lookup.
            assert_eq!(eng.precache_model("models/gun.mdl"), 3);
            assert_eq!(eng.precache_generic("MODELS/gun.mdl"), 3);
        }));
        load(&mut server, "a", &room("", false), &game);
        assert_eq!(
            generic_names(&server),
            ["!a.txt", "gfx/b.tga", &"x".repeat(63), "MODELS/gun.mdl"]
        );
        let models: Vec<&str> = (1..server.sv.models.len())
            .filter_map(|i| server.sv.models.name(i))
            .collect();
        assert_eq!(models, ["maps/a.bsp", "models/Gun.mdl", "models/gun.mdl"]);
    }

    /// The list is open up to RESOURCE_MAX_COUNT names.
    #[test]
    fn the_generic_list_holds_more_than_512_files() {
        let game = TempGame::new("many", &[]);
        let mut server = server_with(Some(|eng| {
            for i in 0..600 {
                assert_eq!(eng.precache_generic(&format!("f{i}")), i);
            }
        }));
        load(&mut server, "a", &room("", false), &game);
        assert_eq!(generics(&server).len(), 600);
    }

    /// SV_CreateGenericResources: one name in each line.
    #[test]
    fn the_res_file_is_read_by_line() {
        let res = "\u{feff}// a map\r\n\
             gfx/my sky.tga // comment\r\n\
             \t\"models/a b.mdl\"  \r\n\
             models//c.mdl\n\
             \"\"\n\
             ../x.wav\nc:/y.wav\nsp\\z.wav\n\
             s.cfg\nm.lst\np.exe\nv.vbs\nc.com\nb.bat\nd.dll\n\
             s.cfg.txt\nUPPER.CFG\nnoext";
        let game = TempGame::new("res", &[("maps/de_x.res", res.as_bytes()), ("noext", b"1")]);
        let mut server = server_with(None);
        let console = load(&mut server, "de_x.v2", &room("", false), &game);
        assert_eq!(
            generic_names(&server),
            [
                "gfx/my sky.tga",
                "models/a b.mdl",
                "models//c.mdl",
                "s.cfg.txt",
                "UPPER.CFG",
                "noext"
            ]
        );
        assert_eq!(
            console,
            "WARNING: resource 'gfx/my sky.tga' from 'maps/de_x.res' not found!\n\
             WARNING: resource 'models/a b.mdl' from 'maps/de_x.res' not found!\n\
             WARNING: resource 'models//c.mdl' from 'maps/de_x.res' not found!\n\
             Can't precache resource with invalid relative path ../x.wav\n\
             Can't precache resource with absolute path c:/y.wav\n\
             Can't precache resource with invalid relative path sp\\z.wav\n\
             Can't precache .cfg files:  s.cfg\n\
             Can't precache .lst files:  m.lst\n\
             Can't precache .exe files:  p.exe\n\
             Can't precache .vbs files:  v.vbs\n\
             Can't precache .com files:  c.com\n\
             Can't precache .bat files:  b.bat\n\
             Can't precache .dll files:  d.dll\n\
             WARNING: resource 's.cfg.txt' from 'maps/de_x.res' not found!\n\
             WARNING: resource 'UPPER.CFG' from 'maps/de_x.res' not found!\n"
        );
    }

    /// PrecacheMapSpecifiedResources: the files of the map come after the.res file: the sky, the
    /// overview, the briefing and the detail textures.
    #[test]
    fn the_files_of_the_map_come_after_the_res_file() {
        let detail = b"{fence \"detail/grid\" 1 1\n// no\nwall detail/none 2 2\n\
                       floor detail/Dirt 1.0 1.0\n";
        let game = TempGame::new(
            "mapfiles",
            &[
                ("maps/a.res", b"a.txt"),
                ("a.txt", b""),
                ("gfx/env/nightbk.bmp", b""),
                ("overviews/a.txt", b""),
                ("maps/a.txt", b""),
                ("maps/a_detail.txt", detail),
                ("gfx/detail/grid.tga", b""),
                ("gfx/detail/dirt.tga", b""),
            ],
        );
        let mut server = server_with(None);
        server
            .cvars
            .set_string(CvarRef::Name("sv_skyname"), "night");
        let console = load(&mut server, "a", &room("", false), &game);
        assert_eq!(
            generic_names(&server),
            [
                "a.txt",
                "gfx/env/nightbk.bmp",
                "gfx/env/nightdn.bmp",
                "gfx/env/nightft.bmp",
                "gfx/env/nightlf.bmp",
                "gfx/env/nightrt.bmp",
                "gfx/env/nightup.bmp",
                "overviews/a.txt",
                "overviews/a.bmp",
                "maps/a.txt",
                "maps/a_detail.txt",
                "gfx/detail/grid.tga",
                "gfx/detail/Dirt.tga",
            ]
        );
        assert_eq!(
            console,
            "WARNING: detail texture 'gfx/detail/none.tga' for map 'a' not found!\n"
        );
        assert_eq!(server.cvars.string(CvarRef::Name("sv_skyname")), "night");
    }

    #[test]
    fn a_missing_sky_becomes_desert() {
        let game = TempGame::new("sky", &[("gfx/env/desertbk.tga", b"")]);
        for sky in ["nosuch", ""] {
            let mut server = server_with(None);
            server.cvars.set_string(CvarRef::Name("sv_skyname"), sky);
            load(&mut server, "a", &room("", false), &game);
            assert_eq!(server.cvars.string(CvarRef::Name("sv_skyname")), "desert");
            let sides = ["bk", "dn", "ft", "lf", "rt", "up"];
            assert_eq!(
                generic_names(&server),
                sides.map(|side| format!("gfx/env/desert{side}.tga"))
            );
        }
        let mut server = server_with(None);
        load(
            &mut server,
            "a",
            &room("", false),
            &TempGame::new("nosky", &[]),
        );
        assert!(generics(&server).is_empty());
    }

    /// A studio header with two sequence groups after its own, and one sequence with two events.
    fn studio_model() -> Vec<u8> {
        let mut d = vec![0u8; 244];
        let mut put = |at: usize, v: i32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, i32::from_le_bytes(*b"IDST"));
        put(4, 10);
        put(164, 1); // numseq
        put(168, 244); // seqindex
        put(172, 4); // numseqgroups
        put(176, 244 + 176); // seqgroupindex
        let mut seq = vec![0u8; 176];
        seq[48..52].copy_from_slice(&3i32.to_le_bytes()); // numevents
        let events: i32 = 244 + 176 + 4 * 104;
        seq[52..56].copy_from_slice(&events.to_le_bytes()); // eventindex
        d.extend(seq);
        for name in ["", "models\\big01.mdl", "", "models/big02.mdl"] {
            let mut group = vec![0u8; 104];
            group[32..32 + name.len()].copy_from_slice(name.as_bytes());
            d.extend(group);
        }
        for (event, options) in [(5004, "step.wav"), (5001, "no.wav"), (5004, "")] {
            let mut e = vec![0u8; 76];
            e[4..8].copy_from_slice(&i32::to_le_bytes(event));
            e[12..12 + options.len()].copy_from_slice(options.as_bytes());
            d.extend(e);
        }
        d
    }

    /// PrecacheModelSpecifiedFiles: the files of the models are listed after those the game
    /// precached, and before the.res file.
    #[test]
    fn the_files_of_the_models_are_listed() {
        let big = studio_model();
        let mut own = studio_model();
        own[172..176].copy_from_slice(&1i32.to_le_bytes());
        own[184..188].copy_from_slice(&244i32.to_le_bytes()); // textureindex
        let mut old = studio_model();
        old[4] = 9;
        let game = TempGame::new(
            "models",
            &[
                ("models/big.mdl", &big),
                ("models/bigT.mdl", b""),
                ("models/own.mdl", &own),
                ("models/old.mdl", &old),
                ("sprites/s.spr", b"IDSP"),
                ("maps/a.res", b"res.txt"),
            ],
        );
        let activate: fn(&mut dyn EngineApi) = |eng| {
            for name in ["big.mdl", "own.mdl", "old.mdl", "missing.mdl"] {
                eng.precache_model(&format!("models/{name}"));
            }
            eng.precache_model("sprites/s.spr");
            eng.precache_generic("game.txt");
        };
        let mut server = server_with(Some(activate));
        load(&mut server, "a", &room("", false), &game);
        let files = [
            "game.txt",
            "models/bigT.mdl",
            "models/big01.mdl",
            "models/big02.mdl",
            // No file of either name, so the second one tried. A model of another version
            // counts as one with an empty header.
            "models/oldt.mdl",
            "res.txt",
        ];
        assert_eq!(generic_names(&server), files);

        let mut server = server_with(Some(activate));
        server
            .cvars
            .set_float(CvarRef::Name("sv_auto_precache_sounds_in_models"), 1.0);
        load(&mut server, "a", &room("", false), &game);
        let mut files = files.to_vec();
        files.insert(4, "sound/step.wav");
        assert_eq!(generic_names(&server), files);
    }

    /// Every count and offset of a model file can be anything.
    #[test]
    fn a_broken_model_file_does_not_stop_the_map() {
        let whole = studio_model();
        let mut files = Vec::new();
        for len in [4, 100, 180, 250, 450, 850, whole.len() - 10] {
            files.push(whole[..len].to_vec());
        }
        for at in [164, 168, 172, 176, 244 + 48, 244 + 52] {
            for v in [-1, i32::MAX, i32::MIN, 1 << 20] {
                let mut d = whole.clone();
                d[at..at + 4].copy_from_slice(&v.to_le_bytes());
                files.push(d);
            }
        }
        let named: Vec<(String, Vec<u8>)> = files
            .into_iter()
            .enumerate()
            .map(|(i, d)| (format!("models/{i}.mdl"), d))
            .collect();
        let list: Vec<(&str, &[u8])> = named.iter().map(|(n, d)| (n.as_str(), &d[..])).collect();
        let game = TempGame::new("broken", &list);
        let mut server = server_with(Some(|eng| {
            for i in 0..31 {
                eng.precache_model(&format!("models/{i}.mdl"));
            }
        }));
        server
            .cvars
            .set_float(CvarRef::Name("sv_auto_precache_sounds_in_models"), 1.0);
        load(&mut server, "a", &room("", false), &game);
        assert_eq!(server.sv.models.name(32), Some("models/30.mdl"));
        assert!(generics(&server).len() < 200);
    }

    /// MoveCheckedResourcesToFirstPositions: each checked file swaps its place with the first one
    /// that is not checked.
    #[test]
    fn the_files_a_client_must_check_are_listed_first() {
        let game = TempGame::new("checked", &[]);
        let mut server = server_with(Some(|eng| {
            for name in ["g0", "g1", "g2"] {
                eng.precache_generic(name);
            }
            eng.precache_model("models/m.mdl");
            for name in ["g1", "models/m.mdl"] {
                eng.force_unmodified(ForceType::ExactFile, [0.0; 3], [0.0; 3], name);
            }
        }));
        load(&mut server, "a", &room("", false), &game);
        let names: Vec<&str> = server
            .sv
            .resources
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, ["g1", "models/m.mdl", "g2", "maps/a.bsp", "g0"]);
    }

    #[test]
    fn map_load_and_activation_keep_one_engine_random_stream() {
        let seed = -97;
        let mut expected = EngineRandom::from_idum(seed);
        let expected: Vec<i32> = (0..6).map(|_| expected.random_long(0, 1_000_000)).collect();
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut server = Server::with_parts(
            StreamGame::default(),
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(seed),
        );

        server
            .spawn_server("testroom", &file, 1, &test_wads())
            .expect("map loads");
        server.activate();

        assert_eq!(
            server.game.draws, expected,
            "the five entity Spawn calls and ServerActivate see consecutive engine RANDOM draws"
        );
    }

    /// A func_tanklaser with no laser is marked during ServerActivate. SV_Physics frees it before
    /// SV_CreateBaseline, so its brush model is not sent as a baseline.
    #[test]
    fn a_tanklaser_removed_at_activation_has_no_baseline() {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut server = Server::with_parts(
            StreamGame {
                mark_tanklaser: true,
                ..StreamGame::default()
            },
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );

        server
            .spawn_server("testroom", &file, 1, &test_wads())
            .expect("map loads");
        server.activate();

        let tank = server.game.marked.expect("the tanklaser was made");
        assert!(server.sv.edicts.edicts[usize::from(tank)].free);
        assert_eq!(server.game.released, vec![tank]);
        assert!(
            server
                .sv
                .baselines
                .iter()
                .all(|baseline| baseline.number != usize::from(tank)),
            "the removed tanklaser has no baseline"
        );
    }

    /// ED_LoadFromFile frees an SF_NOTINDEATHMATCH entity without calling its Spawn when the
    /// deathmatch cvar is set. SV_SetMaxclients sets that cvar for two or more slots.
    #[test]
    fn not_in_deathmatch_entities_are_freed_unspawned_in_deathmatch() {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut cvars = Cvars::engine();
        cvars.set_float(CvarRef::Name("deathmatch"), 1.0);
        let mut server = Server::with_parts(
            StreamGame {
                not_in_deathmatch: true,
                ..StreamGame::default()
            },
            GameHooks::default(),
            cvars,
            EngineRandom::from_idum(-1),
        );
        server
            .spawn_server("testroom", &file, 8, &test_wads())
            .expect("map loads");
        assert_eq!(server.game.spawned, vec![0], "only the world spawns");
        let first_map_ent = 1 + 8;
        assert!(server.sv.edicts.edicts[first_map_ent].free);
        assert_eq!(server.game.released.first(), Some(&(first_map_ent as u16)));
    }

    /// testroom spawned with `slots` player slots around `game`, then activated.
    fn activated(game: StreamGame, slots: usize) -> Server<StreamGame> {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut server = Server::with_parts(
            game,
            GameHooks::default(),
            Cvars::engine(),
            EngineRandom::from_idum(-1),
        );
        server
            .spawn_server("testroom", &file, slots, &test_wads())
            .expect("map loads");
        server.activate();
        server
    }

    #[test]
    fn a_plugin_runs_around_activation_and_the_resource_list() {
        use gs_hooks::{Status, PRIORITY_DEFAULT};
        use std::sync::{Arc, Mutex};

        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let load = |register: &dyn Fn(&mut net::Hooks<()>)| {
            let mut server = Server::with_parts(
                StreamGame {
                    think_at: Some(1.25),
                    think_step: 0.25,
                    ..StreamGame::default()
                },
                GameHooks::default(),
                Cvars::engine(),
                EngineRandom::from_idum(-1),
            );
            register(&mut server.engine_hooks);
            server
                .spawn_server("testroom", &file, 2, &test_wads())
                .expect("map loads");
            server.activate();
            server
        };

        let plain = load(&|_| {});
        assert!(!plain.sv.resources.is_empty());
        assert_eq!(plain.sv.consistency_count, None);

        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let watched = load(&|hooks| {
            let note = seen.clone();
            hooks
                .activate_server
                .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                    note.lock()
                        .unwrap()
                        .push(format!("activate {}", a.run_physics));
                    Status::Ignored
                });
            let note = seen.clone();
            hooks.add_resource.on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                let line = format!("{} {} {} {} {}", a.kind, a.name, a.size, a.flags, a.index);
                note.lock().unwrap().push(line);
                Status::Ignored
            });
            let note = seen.clone();
            hooks
                .transfer_consistency_info
                .on_post(PRIORITY_DEFAULT, move |_, _, _, count| {
                    note.lock().unwrap().push(format!("consistency {count}"));
                    Status::Override(3)
                });
        });
        assert_eq!(watched.sv.resources, plain.sv.resources);
        assert_eq!(watched.sv.consistency_count, Some(3));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), plain.sv.resources.len() + 2);
        assert_eq!(calls[0], "activate true");
        assert_eq!(calls[calls.len() - 1], "consistency 0");
        let first = &plain.sv.resources[0];
        assert!(calls[1..calls.len() - 1].contains(&format!(
            "{} {} {} {} {}",
            first.kind as i32, first.name, first.size, first.flags, first.index
        )));

        let edited = load(&|hooks| {
            hooks.add_resource.on_pre(PRIORITY_DEFAULT, |_, _, a| {
                if a.index == 1 && a.kind == 2 {
                    a.kind = 99;
                    a.size = 7;
                    return Status::Ignored;
                }
                Status::Supercede(())
            });
            hooks
                .transfer_consistency_info
                .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(-5));
        });
        let [only] = edited.sv.resources.as_slice() else {
            panic!("{:?}", edited.sv.resources);
        };
        assert_eq!((only.kind, only.size), (ResType::Model, 7));
        assert_eq!(edited.sv.consistency_count, Some(0));

        let blocked = load(&|hooks| {
            hooks
                .activate_server
                .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(()));
        });
        assert!(!blocked.sv.active);
        assert!(blocked.sv.resources.is_empty());

        let still = load(&|hooks| {
            hooks.activate_server.on_pre(PRIORITY_DEFAULT, |_, _, a| {
                a.run_physics = false;
                Status::Ignored
            });
        });
        assert!(still.sv.active);
        assert!(still.game.thinks.is_empty());
    }

    /// Host_Map calls SV_ActivateServer without runPhysics for a saved game: one turn at
    /// host_frametime 0.001, so only a think due by 1.001 runs.
    #[test]
    fn activation_of_a_loaded_game_runs_one_physics_turn_of_a_millisecond() {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        for (due, thinks) in [(1.0005, &[1.0005_f32][..]), (1.002, &[][..])] {
            let mut server = Server::with_parts(
                StreamGame {
                    think_at: Some(due),
                    think_step: 0.03125,
                    ..StreamGame::default()
                },
                GameHooks::default(),
                Cvars::engine(),
                EngineRandom::from_idum(-1),
            );
            server.load_game();
            server
                .spawn_server("testroom", &file, 1, &test_wads())
                .expect("map loads");
            server.activate();
            assert_eq!(server.game.frames, [1.0]);
            assert_eq!(server.game.thinks, thinks);
        }
    }

    /// SV_ActivateServer runs SV_Physics twice at host_frametime 0.1 with one slot. g_psv.time
    /// stays at 1.0, so a thinker due within 0.1 s of it thinks in both turns.
    #[test]
    fn activation_runs_two_physics_turns_of_a_tenth_with_one_slot() {
        let server = activated(
            StreamGame {
                think_at: Some(1.03125),
                think_step: 0.03125,
                ..StreamGame::default()
            },
            1,
        );
        assert_eq!(server.game.frames, [1.0; 2]);
        assert_eq!(server.game.thinks, [1.03125, 1.0625]);
    }

    /// With more than one slot SV_Physics runs sixteen times at host_frametime 0.8: every think due
    /// by 1.8 runs.
    #[test]
    fn activation_runs_sixteen_physics_turns_of_0_8_with_more_slots() {
        let server = activated(
            StreamGame {
                think_at: Some(1.25),
                think_step: 0.25,
                ..StreamGame::default()
            },
            2,
        );
        assert_eq!(server.game.frames, [1.0; 16]);
        assert_eq!(server.game.thinks, [1.25, 1.5, 1.75]);
    }

    /// The settle frames of SV_ActivateServer: SERVER_COMMAND and the first CHANGE_LEVEL
    /// go to the command buffer (Cbuf_AddText, PF_changelevel_I's spawn count check), and
    /// MSG_INIT to the sign-on buffer ahead of the baselines.
    #[test]
    fn settle_frame_commands_and_signon_messages_outlive_the_load() {
        let server = activated(
            StreamGame {
                think_at: Some(1.25),
                think_step: 0.25,
                settle_calls: true,
                ..StreamGame::default()
            },
            2,
        );
        assert_eq!(server.game.thinks.len(), 3);
        let act = crate::signon::Activation::of(&server.sv);
        assert_eq!(
            act.server_cmds.text(),
            b"echo settled\nchangelevel de_nuke\necho settled\necho settled\n"
        );
        assert!(act.changelevel_queued);
        assert!(act.signon.ends_with(&[30, 7, 30, 7, 30, 7]));
    }

    /// SV_CreateBaseline passes each player slot sv_playermodel, -1 with no models/player.mdl, and
    /// the standing hull player_mins[0] and player_maxs[0] (SV_FindModelNumbers).
    #[test]
    fn player_baselines_get_the_standing_hull_and_the_player_model() {
        let server = activated(StreamGame::default(), 2);
        let args = &server.game.baseline_args;
        assert!(!args[0].0, "the world is not a player");
        assert_eq!(
            args[1],
            (true, 1, -1, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0])
        );
    }

    /// A WAD3 file of (name, size) lumps, with the directory right after the header.
    fn wad3(lumps: &[(&str, i32)]) -> Vec<u8> {
        let mut out = b"WAD3".to_vec();
        out.extend_from_slice(&(lumps.len() as i32).to_le_bytes());
        out.extend_from_slice(&12i32.to_le_bytes());
        for (name, size) in lumps {
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            let mut field = [0u8; 16];
            field[..name.len()].copy_from_slice(name.as_bytes());
            out.extend_from_slice(&field);
        }
        out
    }

    #[test]
    fn load_decals_merges_the_default_game_under_the_game() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-decals-{}", std::process::id()));
        let (valve, game) = (dir.join("valve"), dir.join("cstrike"));
        std::fs::create_dir_all(&valve).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(valve.join("decals.wad"), wad3(&[("A", 1), ("b", 2)])).unwrap();
        std::fs::write(game.join("decals.wad"), wad3(&[("B", 9), ("c", 3)])).unwrap();
        let fs = GameFs::of_game(&game);
        let mut server = Server::new(Placing);
        server.load_decals(&fs).unwrap();
        let names: Vec<(&str, i32)> = server
            .sv
            .decals
            .entries()
            .iter()
            .map(|d| (d.name.as_str(), d.size))
            .collect();
        assert_eq!(names, vec![("c", 3), ("b", 9), ("a", 1)]);
        let hooks = EngineHooks::default();
        let mut cvars = Cvars::engine();
        let mut eng = LoadApi {
            random: &mut crate::random::EngineRandom::from_idum(-1),
            sv: &mut server.sv,
            hooks: &hooks,
            cvars: &mut cvars,
            console: &mut crate::cmd::Console::new(),
        };
        assert_eq!(eng.decal_index("B"), 1);
        assert_eq!(eng.decal_index("A"), 2);
        assert_eq!(eng.decal_index("missing"), -1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What `load_decals` gives for a game folder with this decals.wad.
    fn decals_of(name: &str, wad: &[u8]) -> Result<DecalList, String> {
        let dir = std::env::temp_dir().join(format!("tinyhlds-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("decals.wad"), wad).unwrap();
        let mut server = Server::new(Placing);
        let loaded = server.load_decals(&GameFs::new(vec![dir.clone()]));
        std::fs::remove_dir_all(&dir).unwrap();
        loaded.map(|()| server.sv.decals).map_err(|e| e.to_string())
    }

    /// `sv_decalnames` has 512 places.
    #[test]
    fn more_decals_than_the_list_holds_are_fatal() {
        let names: Vec<String> = (0..513).map(|i| format!("d{i}")).collect();
        let lumps: Vec<(&str, i32)> = names.iter().map(|n| (n.as_str(), 1)).collect();
        let full = decals_of("decals512", &wad3(&lumps[..512])).unwrap();
        assert_eq!(full.len(), 512);
        assert_eq!(
            decals_of("decals513", &wad3(&lumps)).unwrap_err(),
            "Decal_Init: Too many decals: 513 / 512"
        );
    }

    /// A name of `sv_decalnames` has 16 bytes with its end.
    #[test]
    fn a_decal_name_keeps_its_first_fifteen_characters() {
        let list = decals_of("decals15", &wad3(&[("ABCDEFGHIJKLMNOP", 7)])).unwrap();
        assert_eq!(list.entries()[0].name, "abcdefghijklmno");
        assert_eq!(list.entries()[0].size, 7);
    }

    /// The texts of Sys_Error.
    #[test]
    fn a_bad_decals_wad_ends_with_the_text_of_the_engine() {
        assert_eq!(
            decals_of("decalsid", b"WAD2\0\0\0\0\0\0\0\0").unwrap_err(),
            "Draw_CacheWadInitFromFile: Wad file decals.wad doesn't have WAD3 id"
        );
        let fs = GameFs::new(vec![PathBuf::from("/nonexistent-tinyhlds")]);
        assert_eq!(
            Server::new(Placing)
                .load_decals(&fs)
                .unwrap_err()
                .to_string(),
            "Decal_Init: Couldn't find 'decals.wad' in \"GAME\" search path"
        );
    }

    #[test]
    fn a_plugin_runs_around_model_loads_and_entity_constructors() {
        use gs_hooks::{Status, PRIORITY_DEFAULT};
        use std::sync::{Arc, Mutex};

        let model = room(r#""wad" "a.wad""#, false);
        let game = TempGame::new(
            "hooked-loads",
            &[
                ("models/box.bsp", &model),
                ("models/p.mdl", b"IDST\x09\0\0\0"),
                ("sprites/s.spr", b"IDSP\x02\0\0\0"),
            ],
        );
        let mut server = Server::new(Placing);
        server.sv.files = GameFs::new(vec![game.0.clone()]);
        server.sv.loading = true;
        // Slot 1 is the map.
        server.sv.precache_model("maps/x.bsp");

        let calls = Arc::new(Mutex::new(Vec::new()));
        let note = calls.clone();
        server
            .engine_hooks
            .load_brush_model
            .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                let line = format!("brush {} {}", a.name, a.data.len());
                note.lock().unwrap().push(line);
                Status::Ignored
            });
        let note = calls.clone();
        server
            .engine_hooks
            .load_studio_model
            .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                let line = format!("studio {} {}", a.name, a.data.len());
                note.lock().unwrap().push(line);
                Status::Supercede(())
            });
        for name in [
            "models/box.bsp",
            "models/p.mdl",
            "sprites/s.spr",
            "models/p.mdl",
        ] {
            server.precache_model(name);
        }
        assert_eq!(
            *calls.lock().unwrap(),
            [
                format!("brush models/box.bsp {}", model.len()),
                "studio models/p.mdl 8".to_string(),
            ]
        );
        assert!(server.sv.models.model_bounds(2).is_some(), "loaded");
        assert_eq!(server.sv.models.model_bounds(3), None, "blocked");

        let note = calls.clone();
        calls.lock().unwrap().clear();
        server
            .engine_hooks
            .get_entity_init
            .on_post(PRIORITY_DEFAULT, move |_, _, a, found| {
                note.lock()
                    .unwrap()
                    .push(format!("init {} {found:?}", a.classname));
                match a.classname {
                    "blocked" => Status::Override(None),
                    "unknown" => Status::Override(Some("other".to_string())),
                    _ => Status::Ignored,
                }
            });
        let mut eng = server.load_api();
        assert_eq!(eng.entity_init("plain", true).as_deref(), Some("plain"));
        assert_eq!(eng.entity_init("blocked", true), None);
        assert_eq!(eng.entity_init("unknown", false).as_deref(), Some("other"));
        assert_eq!(calls.lock().unwrap()[1], "init blocked Some(\"blocked\")");

        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp");
        let file = std::fs::read(path).expect("test map");
        let mut server = Server::new(Placing);
        server
            .engine_hooks
            .load_brush_model
            .on_pre(PRIORITY_DEFAULT, |_, _, a| {
                assert_eq!(a.name, "maps/testroom.bsp");
                Status::Supercede(())
            });
        let error = server
            .spawn_server("testroom", &file, 8, &test_wads())
            .expect_err("the map was not loaded");
        assert_eq!(
            error.to_string(),
            "Mod_LoadModel: maps/testroom.bsp was not loaded"
        );
    }

    #[test]
    fn a_precache_index_of_a_plugin_stays_in_the_table() {
        use gs_hooks::{Status, PRIORITY_DEFAULT};

        let mut server = Server::new(Placing);
        let hooks = &mut server.engine_hooks;
        let past = |_: &mut (), _: &mut dyn EngineApi, a: &mut net::precache_model::Args<'_>| {
            Status::Supercede(if a.name == "last" { 511 } else { 512 })
        };
        hooks.precache_model.on_pre(PRIORITY_DEFAULT, past);
        hooks
            .precache_sound
            .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(u32::MAX));
        hooks.precache_generic.on_pre(PRIORITY_DEFAULT, |_, _, _| {
            Status::Supercede(MAX_GENERIC as u32)
        });
        hooks.precache_event.on_pre(PRIORITY_DEFAULT, |_, _, _| {
            Status::Supercede(MAX_EVENTS as u32)
        });

        assert_eq!(server.precache_model("last"), 511);
        assert_eq!(server.precache_model("past"), 0);
        assert_eq!(server.precache_sound("s"), 0);
        assert_eq!(server.precache_generic("g"), 0);
        assert_eq!(server.precache_event(1, "e"), 0);
    }

    #[test]
    fn no_decals_wad_is_fatal() {
        let fs = GameFs::new(vec![PathBuf::from("/nonexistent-tinyhlds")]);
        let mut server = Server::new(Placing);
        assert!(matches!(
            server.load_decals(&fs),
            Err(SpawnError::Decals(_))
        ));
    }

    /// The decal list of the original server folders, against an independent reader. Skipped unless the variable is set.
    #[test]
    fn decal_list_matches_the_original_folders() {
        let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR") else {
            eprintln!("skipped: TINYHLDS_GAME_DIR is not set");
            return;
        };
        let fs = GameFs::of_game(&PathBuf::from(game));
        let mut server = Server::new(Placing);
        server.load_decals(&fs).expect("decals.wad");
        let list = server.sv.decals.entries();
        assert_eq!(list.len(), 225);
        assert_eq!(list[0].name, "{siteb");
        assert_eq!(list[0].size, 6252);
        assert_eq!(list[224].name, "reflect1");
        assert_eq!(list[224].size, 22572);
        assert_eq!(server.sv.decals.index_of("REFLECT1"), Some(224));
    }

    #[test]
    fn light_style_before_activation_is_stored_and_not_sent() {
        let mut sv = Sv::new("test", 8, 16, 1.0);
        assert_eq!(sv.precache().lightstyles.len(), MAX_LIGHTSTYLES);
        assert_eq!(sv.precache().lightstyles[0], LIGHTSTYLE_NORMAL);
        let hooks = EngineHooks::default();
        let mut cvars = Cvars::engine();
        {
            let mut eng = LoadApi {
                random: &mut crate::random::EngineRandom::from_idum(-1),
                sv: &mut sv,
                hooks: &hooks,
                cvars: &mut cvars,
                console: &mut crate::cmd::Console::new(),
            };
            eng.light_style(2, "mmnm");
            eng.light_style(64, "ignored");
            eng.light_style(3, &"a".repeat(80));
        }
        assert_eq!(sv.precache().lightstyles[2], "mmnm");
        // Cut during the load too.
        assert_eq!(sv.precache().lightstyles[3], "a".repeat(63));
        assert!(sv.msgs.reliable_all().is_empty());
        assert!(sv.msgs.one(0).is_empty());
    }

    /// SERVER_EXECUTE replays its Local console stream by level: Con_DPrintf is Linux stdout, not
    /// qconsole.log.
    #[test]
    fn server_execute_keeps_developer_echo_stdout_only() {
        use crate::log::Level;
        use crate::server_log::LogSetup;
        use std::sync::Mutex;

        let levels = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&levels);
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: PathBuf::new(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 1,
            con: Arc::new(move |level, line| sink.lock().unwrap().push((level, line.to_owned()))),
        });
        let mut sv = Sv::new("", 1, 16, 1.0);
        let hooks = EngineHooks::default();
        let mut random = EngineRandom::from_idum(-1);
        let mut console = Console::new();
        console.queue(b"mp_logfile 0\nlog on\ndeveloper 1\nsv_gravity 555\n");
        let mut eng = LoadApi {
            random: &mut random,
            sv: &mut sv,
            hooks: &hooks,
            cvars: &mut cvars,
            console: &mut console,
        };
        eng.server_execute();
        let got = levels.lock().unwrap().clone();
        let echo: Vec<_> = got
            .iter()
            .filter(|(_, line)| line == "\"sv_gravity\" changed to \"555\"")
            .collect();
        assert_eq!(echo.len(), 1, "Con_DPrintf prints once: {got:?}");
        assert_eq!(
            echo[0].0,
            Level::Redirected,
            "Con_DPrintf stays stdout-only: {got:?}"
        );
    }

    /// Cvar_Set on an unknown name prints a developer line (the Linux Con_DPrintf path is
    /// stdout-only).
    #[test]
    fn cvar_set_unknown_name_prints_developer_line() {
        use crate::log::Level;
        use crate::server_log::LogSetup;
        use std::sync::Mutex;

        let levels = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&levels);
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: PathBuf::new(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 1,
            con: Arc::new(move |level, line| sink.lock().unwrap().push((level, line.to_owned()))),
        });
        cvars.set_string(CvarRef::Name("developer"), "1");
        let mut sv = Sv::new("", 1, 16, 1.0);
        let hooks = EngineHooks::default();
        let mut random = EngineRandom::from_idum(-1);
        let mut console = Console::new();
        let mut eng = LoadApi {
            random: &mut random,
            sv: &mut sv,
            hooks: &hooks,
            cvars: &mut cvars,
            console: &mut console,
        };
        eng.cvar_set_string(CvarRef::Name("room_type"), "0");
        eng.cvar_set_float(CvarRef::Name("no_such_cvar"), 1.0);
        let got = levels.lock().unwrap().clone();
        assert!(
            got.contains(&(
                Level::Redirected,
                "Cvar_Set: variable \"room_type\" not found".to_owned()
            )),
            "CWorld::Precache's room_type set must print Cvar_Set's developer line: {got:?}"
        );
        assert!(
            got.contains(&(
                Level::Redirected,
                "Cvar_Set: variable \"no_such_cvar\" not found".to_owned()
            )),
            "Cvar_SetValue goes through Cvar_Set too: {got:?}"
        );
    }

    #[test]
    fn player_slots_add_fifteen_edicts_per_extra_player() {
        assert_eq!(ents_for_player_slots(1), 900);
        assert_eq!(ents_for_player_slots(4), 900 + 45);
        assert_eq!(ents_for_player_slots(0), 900);
    }

    #[test]
    fn user_messages_keep_ids_validate_inputs_and_link_batches() {
        let mut m = UserMsgs::default();
        assert_eq!(m.register("ScoreInfo", 4), Ok(64));
        assert_eq!(m.register("Money", 2), Ok(65));
        assert_eq!(m.register("ScoreInfo", -1), Ok(64));
        assert_eq!(m.register("123456789012345", 1), Ok(0));
        assert_eq!(m.register("TooBig", 193), Ok(0));
        m.activate();
        assert_eq!(
            m.as_slice()
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["Money", "ScoreInfo"]
        );
        assert_eq!(m.register("Health", 2), Ok(66));
        assert_eq!(m.register("Ammo", 2), Ok(67));
        m.activate();
        assert_eq!(
            m.as_slice()
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["Money", "ScoreInfo", "Ammo", "Health"]
        );
        // The size limit is checked before the name lookup.
        assert_eq!(m.register("Money", 193), Ok(0));
    }

    /// SV_RegUserMsg checks the free ids first: a full table gives 0 even for a name already
    /// registered.
    #[test]
    fn a_full_user_message_table_gives_zero_even_for_a_known_name() {
        let mut m = UserMsgs::default();
        for i in 0..=(USER_MSG_LAST - USER_MSG_FIRST) {
            m.register(&format!("m{i}"), 1).unwrap();
        }
        assert_eq!(m.register("m0", 1), Err(UserMsgError::Full));
    }

    #[test]
    fn set_model_finds_the_exact_name_and_uses_sprite_bounds() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-model-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sprites")).unwrap();
        let mut sprite = vec![0; 36];
        sprite[..4].copy_from_slice(b"IDSP");
        sprite[4..8].copy_from_slice(&2i32.to_le_bytes());
        // dsprite_t: boundingradius at 16, width at 20, height at 24.
        sprite[16..20].copy_from_slice(&99.0f32.to_le_bytes());
        sprite[20..24].copy_from_slice(&20i32.to_le_bytes());
        sprite[24..28].copy_from_slice(&10i32.to_le_bytes());
        sprite[28..32].copy_from_slice(&7i32.to_le_bytes());
        std::fs::write(dir.join("sprites/test.spr"), &sprite).unwrap();
        // Mod_LoadStudioModel_internal never sets mod->mins/maxs.
        let mut studio = vec![0; 120];
        studio[..4].copy_from_slice(b"IDST");
        for at in (88..112).step_by(4) {
            studio[at..at + 4].copy_from_slice(&8.0f32.to_le_bytes());
        }
        std::fs::write(dir.join("test.mdl"), studio).unwrap();
        let load = || {
            let mut sv = Sv::new("test", 0, 3, 1.0);
            sv.files = GameFs::new(vec![dir.clone()]);
            // Slot 1 is the map, as SV_SpawnServer precaches it first.
            for name in ["maps/test.bsp", "sprites/test.spr", "test.mdl"] {
                sv.precache_model(name);
            }
            sv
        };
        let Sv {
            models,
            model_frames,
            ..
        } = load();
        assert_eq!(frames::model_frames(&model_frames, 2), 7);
        // A loaded model keeps its bounds even if its file changes afterwards.
        sprite[20..24].copy_from_slice(&40i32.to_le_bytes());
        sprite[24..28].copy_from_slice(&20i32.to_le_bytes());
        std::fs::write(dir.join("sprites/test.spr"), sprite).unwrap();
        let mut edicts = EdictTable::new(0, 3);
        let mdl = edicts.alloc(1.0).unwrap();
        set_model(&mut edicts, &models, None, mdl as u16, "test.mdl").expect("valid model");
        assert_eq!(edicts.edicts[mdl].v.mins, [0.0; 3]);
        assert_eq!(edicts.edicts[mdl].v.maxs, [0.0; 3]);
        let ent = edicts.alloc(1.0).unwrap();
        set_model(&mut edicts, &models, None, ent as u16, "SPRITES/TEST.SPR")
            .expect("empty model bounds");
        assert_eq!(edicts.edicts[ent].v.modelindex, 0);
        set_model(&mut edicts, &models, None, ent as u16, "sprites/test.spr")
            .expect("valid sprite bounds");
        let v = &edicts.edicts[ent].v;
        assert_eq!(v.modelindex, 2);
        assert_eq!(v.mins, [-10.0, -10.0, -5.0]);
        assert_eq!(v.maxs, [10.0, 10.0, 5.0]);
        // A level change creates a fresh precache list, so it sees the new file.
        set_model(
            &mut edicts,
            &load().models,
            None,
            ent as u16,
            "sprites/test.spr",
        )
        .expect("valid replacement sprite bounds");
        let v = &edicts.edicts[ent].v;
        assert_eq!(v.mins, [-20.0, -20.0, -10.0]);
        assert_eq!(v.maxs, [20.0, 20.0, 10.0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `Mod_LoadModel` dispatches an `IDSP` header to `Mod_LoadSpriteModel`, before its default
    /// brush branch. A sprite must therefore neither be parsed as a BSP nor emit a brush-version
    /// diagnostic.
    #[test]
    fn an_idsp_sprite_does_not_reach_the_brush_loader() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-idsp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sprites")).unwrap();
        let mut sprite = vec![0; 36];
        sprite[..4].copy_from_slice(b"IDSP");
        sprite[4..8].copy_from_slice(&2i32.to_le_bytes());
        std::fs::write(dir.join("sprites/test.spr"), sprite).unwrap();

        let mut sv = Sv::new("test", 0, 3, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        assert_eq!(sv.precache_model("sprites/test.spr"), 2);
        assert!(sv.edicts.studio.is_sprite(2));
        assert!(sv.load_lines.is_empty(), "{:#?}", sv.load_lines);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The third `Mod_LoadModel` header branch is IDPOLYHEADER. Its dedicated-server loader makes
    /// an alias model with the fixed -16..16 box, not a brush model or a false brush-loader line.
    #[test]
    fn an_idpo_alias_model_does_not_reach_the_brush_loader() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-idpo-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let mut alias = b"IDPO\x06\0\0\0".to_vec();
        alias.resize(84, 0);
        std::fs::write(dir.join("models/quake.mdl"), alias).unwrap();

        let mut sv = Sv::new("test", 0, 3, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        assert_eq!(sv.precache_model("models/quake.mdl"), 2);
        assert!(sv.load_lines.is_empty(), "{:#?}", sv.load_lines);
        assert_eq!(sv.models.model_refs()[2], world::ModelRef::Other);
        assert_eq!(sv.models.model_bounds(2), Some(([-16.0; 3], [16.0; 3])));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Mod_LoadSpriteModel checks its version before it makes the model a sprite. Keep a malformed
    /// sprite shapeless, but print the original diagnostic and continue loading the map.
    #[test]
    fn a_wrong_version_sprite_prints_its_loader_diagnostic_once() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-bad-idsp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sprites")).unwrap();
        std::fs::write(dir.join("sprites/bad.spr"), b"IDSP\x09\0\0\0").unwrap();

        let mut sv = Sv::new("test", 0, 3, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        assert_eq!(sv.precache_model("sprites/bad.spr"), 2);
        assert_eq!(
            sv.load_lines,
            [(
                false,
                "Mod_LoadSpriteModel: sprites/bad.spr has wrong version number (9 should be 2)\n"
                    .to_string(),
            )]
        );
        assert!(!sv.edicts.studio.is_sprite(2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `Mod_LoadModel` has IDPO, IDSP and IDST header cases; an empty or short file reaches its
    /// default brush loader. The original reads its header unchecked there; tinyhlds keeps the same
    /// branch but reports the safe parser diagnostic.
    #[test]
    fn empty_and_short_model_files_take_the_brush_branch() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-short-model-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/empty.bsp"), []).unwrap();
        std::fs::write(dir.join("models/short.bsp"), [30, 0, 0]).unwrap();

        let mut sv = Sv::new("test", 0, 4, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        sv.precache_model("models/empty.bsp");
        sv.precache_model("models/short.bsp");
        assert_eq!(
            sv.load_lines,
            [
                (
                    false,
                    "Mod_LoadBrushModel: models/empty.bsp is malformed (file too short for a BSP header (0 bytes))\n".to_string(),
                ),
                (
                    false,
                    "Mod_LoadBrushModel: models/short.bsp is malformed (file too short for a BSP header (3 bytes))\n".to_string(),
                ),
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A separately precached BSP is a brush model according to its header, not its `.bsp`
    /// spelling. The original engine loads its hulls through `Mod_LoadModel`.
    #[test]
    fn a_separate_bsp_model_has_brush_type_and_its_own_bounds() {
        let dir =
            std::env::temp_dir().join(format!("tinyhlds-external-bsp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        // This fixture has several submodels. A separately precached BSP must use model 0
        // without replacing the current map's `*1` entry.
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/laddertest.bsp"
        ))
        .unwrap();
        let parsed = Bsp::parse(&file).expect("test BSP parses");
        assert!(parsed.models.len() > 1, "fixture has a separate `*1`");
        let expected = parsed.models[0];
        std::fs::write(dir.join("models/box.bsp"), file).unwrap();

        let mut sv = Sv::new("test", 0, 4, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        // Slots 1 and 2 are the map and its `*1`, as after Mod_LoadSubmodels.
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        sv.models.push_raw("*1".into(), 0).unwrap();
        sv.models.set_model_ref(2, world::ModelRef::Brush(1));
        assert_eq!(sv.precache_model("models/box.bsp"), 3);

        assert_eq!(sv.models.model_refs()[2], world::ModelRef::Brush(1));
        assert!(matches!(
            sv.models.model_refs()[3],
            world::ModelRef::ExternalBrush(_)
        ));
        assert_eq!(
            sv.models.model_bounds(3),
            Some((expected.mins, expected.maxs))
        );
        let mut edicts = EdictTable::new(0, 4);
        let ent = edicts.alloc(1.0).expect("edict");
        set_model(&mut edicts, &sv.models, None, ent as u16, "models/box.bsp")
            .expect("external BSP bounds");
        assert_eq!(edicts.edicts[ent].v.mins, expected.mins);
        assert_eq!(edicts.edicts[ent].v.maxs, expected.maxs);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// External model bytes are untrusted map-load input. The original engine stops at each of
    /// these; tinyhlds keeps a shapeless slot and refuses the sparse oversized file before reading
    /// it, but prints the model path and the original version diagnostic where it has one.
    #[test]
    fn malformed_or_oversized_external_models_stay_shapeless() {
        let dir =
            std::env::temp_dir().join(format!("tinyhlds-bad-external-bsp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/truncated.bsp"), 30i32.to_le_bytes()).unwrap();
        let mut wrong_version = vec![0; BSP_HEADER_LEN];
        wrong_version[..4].copy_from_slice(&31i32.to_le_bytes());
        std::fs::write(dir.join("models/wrong-version.bsp"), wrong_version).unwrap();
        let mut hostile = vec![0; BSP_HEADER_LEN];
        hostile[..4].copy_from_slice(&30i32.to_le_bytes());
        std::fs::write(dir.join("models/hostile.bsp"), hostile).unwrap();
        let huge = std::fs::File::create(dir.join("models/huge.bsp")).unwrap();
        huge.set_len((MAX_MODEL_FILE_BYTES as u64) + 1).unwrap();

        let mut sv = Sv::new("test", 0, 3, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        for name in [
            "models/truncated.bsp",
            "models/wrong-version.bsp",
            "models/hostile.bsp",
            "models/huge.bsp",
        ] {
            sv.precache_model(name);
        }

        assert!(sv.fatal.is_none());
        for index in 2..=5 {
            assert!(!sv.models.model_refs()[index].is_brush());
            assert_eq!(sv.models.model_bounds(index), None);
        }
        assert_eq!(
            sv.load_lines,
            [
                (
                    false,
                    "Mod_LoadBrushModel: models/truncated.bsp is malformed (file too short for a BSP header (4 bytes))\n".to_string()
                ),
                (
                    false,
                    "Mod_LoadBrushModel: models/wrong-version.bsp has wrong version number (31 should be 30)\n".to_string()
                ),
                (
                    false,
                    "Mod_LoadBrushModel: models/hostile.bsp is malformed (model 0 out of range 0..0)\n".to_string()
                ),
                (
                    false,
                    "Mod_LoadModel: models/huge.bsp is too large\n".to_string()
                ),
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `Mod_LoadStudioModel_internal` clears an unsupported studio header. A SOLID_BBOX entity then
    /// has no hitboxes and retains its normal box trace; a SOLID_BSP entity would instead take the
    /// original `SV_HullForBsp` error path.
    #[test]
    fn an_unsupported_studio_version_has_no_hitboxes_but_keeps_its_box_trace() {
        let dir =
            std::env::temp_dir().join(format!("tinyhlds-empty-studio-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/bad.mdl"), b"IDST\x09\0\0\0").unwrap();
        let mut sv = Sv::new("test", 0, 2, 1.0);
        sv.files = GameFs::new(vec![dir.clone()]);
        sv.models.push_raw("maps/test.bsp".into(), 0).unwrap();
        assert_eq!(sv.precache_model("models/bad.mdl"), 2);

        let bsp = Bsp::parse(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../testdata/maps/testroom.bsp"
            ))
            .expect("test BSP"),
        )
        .expect("test BSP parses");
        sv.edicts.num_edicts = 2;
        sv.edicts.edicts[1].free = false;
        let v = &mut sv.edicts.edicts[1].v;
        v.modelindex = 2;
        v.model = "models/bad.mdl".to_string();
        v.solid = crate::edict::SOLID_BBOX;
        set_min_max_size(v, [-16.0; 3], [16.0; 3]).unwrap();
        let world = world::World {
            bsp: &bsp,
            models: sv.models.model_refs(),
            edicts: &sv.edicts,
            vars: world::TraceVars::default(),
        };
        let thin =
            world.clip_move_to_entity(1, [-100.0, 0.0, 0.0], [0.0; 3], [0.0; 3], [100.0, 0.0, 0.0]);
        assert_eq!(thin.fraction, 1.0, "{thin:?}");
        let boxed = world.clip_move_to_entity(
            1,
            [-100.0, 0.0, 0.0],
            [-1.0; 3],
            [1.0; 3],
            [100.0, 0.0, 0.0],
        );
        assert!(boxed.fraction < 1.0, "{boxed:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn baselines_skip_free_slots_and_unmodelled_late_entities() {
        let mut t = EdictTable::new(2, 16);
        t.num_edicts = 5;
        t.edicts[1].free = true;
        t.edicts[3] = Edict {
            v: EntVars {
                modelindex: 7,
                flags: FL_CUSTOMENTITY,
                ..EntVars::default()
            },
            ..Edict::default()
        };
        let mut server = Server::new(StreamGame::default());
        let b = create_baselines(
            &mut server.game,
            &server.game_hooks,
            &mut LoadApi {
                sv: &mut server.sv,
                hooks: &server.engine_hooks,
                cvars: &mut server.cvars,
                console: &mut server.console,
                random: &mut server.random,
            },
            &t,
            2,
            0,
        );
        let nums: Vec<usize> = b.iter().map(|x| x.number).collect();
        assert_eq!(nums, vec![0, 2, 3]);
        assert_eq!(b[2].entity_type, EntityType::Beam);
        assert_eq!(b[2].state.modelindex, 7);
    }

    #[test]
    fn map_crc_needs_a_full_header() {
        assert_eq!(map_crc(&[0; 10], false), None);
        let mut file = vec![0u8; BSP_HEADER_LEN];
        assert!(map_crc(&file, false).is_some());
        // A lump that points past the end of the file fails.
        file[4 + 8 * 2 + 4..4 + 8 * 2 + 8].copy_from_slice(&1000i32.to_le_bytes());
        assert_eq!(map_crc(&file, false), None);
    }

    /// CRC_MapFile leaves out lump 1 for `bshift`, where its maps have the entities.
    #[test]
    fn map_crc_leaves_out_the_second_lump_of_a_bshift_map() {
        let mut file = vec![0u8; BSP_HEADER_LEN];
        for lump in 0..2 {
            let at = 4 + 8 * lump;
            let ofs = (file.len() as i32).to_le_bytes();
            file[at..at + 4].copy_from_slice(&ofs);
            file[at + 4..at + 8].copy_from_slice(&1i32.to_le_bytes());
            file.push(b'a' + lump as u8);
        }
        let of = |bytes: &[u8]| crc::crc32_process_buffer(crc::crc32_init(), bytes);
        assert_eq!(map_crc(&file, false), Some(of(b"b")));
        assert_eq!(map_crc(&file, true), Some(of(b"a")));
    }
}

#[cfg(test)]
pub(super) mod placement_tests {
    use super::*;
    use gs_hooks::surface::{
        ClientData, Encoder, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
    };

    use crate::edict::FL_ONGROUND;
    /// `FL_CLIENT`.
    const FL_CLIENT: u32 = 1 << 3;

    /// Sets client `e` up the way the game does, through the engine calls.
    fn place(eng: &mut dyn EngineApi, e: u16) {
        eng.set_model(e, "models/player.mdl");
        eng.set_size(e, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]);
        eng.set_origin(e, [1.0, 2.0, 3.0]);
        let v = eng.ent_mut(e).expect("player edict");
        v.classname = "player".into();
        v.angles = [0.0, 90.0, 0.0];
        v.v_angle = [0.0; 3];
        v.fixangle = gs_hooks::surface::FIXANGLE_ABSOLUTE;
        v.flags = FL_CLIENT | FL_ONGROUND;
        v.view_ofs = [0.0, 0.0, 17.0];
    }

    /// Places client 1 at one spot and runs no client command.
    #[derive(Default)]
    pub(super) struct Placing;

    impl GameView for Placing {
        fn add_to_full_pack(
            &self,
            _state: &mut EntityState,
            _e: u16,
            _ent: &EntVars,
            _host: &FullPackHost<'_>,
            _player: bool,
            _pvs: &mut PvsStatus,
            _visible: &dyn Fn() -> bool,
        ) -> bool {
            false
        }
        fn encode(
            &self,
            _encoder: Encoder,
            _current_player: u16,
            _from: &EntityState,
            _to: &EntityState,
            _edits: &mut FieldEdits,
        ) {
        }
    }

    impl gs_hooks::save::SaveGame for Placing {}

    impl GameDll for Placing {
        fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
            true
        }
        fn touch(&mut self, _eng: &mut dyn EngineApi, _touched: u16, _other: u16) {}
        fn blocked(&mut self, _eng: &mut dyn EngineApi, _pusher: u16, _other: u16) {}
        fn client_command(&mut self, eng: &mut dyn EngineApi, ent: u16, _cmd: &str) -> bool {
            if ent == 1 {
                place(eng, ent);
            }
            true
        }
        fn client_data(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _send_weapons: bool,
        ) -> ClientData {
            ClientData::default()
        }
        fn client_put_in_server(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn client_disconnect(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn client_user_info_changed(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _info: &str,
        ) -> Option<String> {
            None
        }
        fn think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn start_frame(&mut self, _eng: &mut dyn EngineApi) {}
        fn player_pre_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn player_post_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn key_value(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _key: &str, _value: &str) {}
        fn spawn(&mut self, _eng: &mut dyn EngineApi, _ent: u16) -> bool {
            true
        }
        fn server_activate(&mut self, _eng: &mut dyn EngineApi, _max_clients: u8) {}
        fn setup_visibility(
            &mut self,
            _eng: &mut dyn EngineApi,
            _view: u16,
            _client: u16,
        ) -> Option<[f32; 3]> {
            None
        }
    }

    #[test]
    fn game_entities_follow_the_ed_alloc_slot_rules() {
        // 2 player slots: new entities start at 3 (ED_Alloc).
        let mut sv = Sv::new("", 2, 16, 5.0);
        let hooks = EngineHooks::default();
        let mut cvars = Cvars::engine();
        let mut eng = LoadApi {
            random: &mut crate::random::EngineRandom::from_idum(-1),
            sv: &mut sv,
            hooks: &hooks,
            cvars: &mut cvars,
            console: &mut crate::cmd::Console::new(),
        };
        let a = eng.create_entity().expect("a slot");
        let b = eng.create_entity().expect("a slot");
        assert_eq!((a, b), (3, 4));
        let serial = eng.serial(a);
        eng.remove_entity(a);
        assert!(eng.ent(a).is_none(), "a removed entity reads as gone");
        assert_eq!(eng.serial(a), None);
        // Freed at 5.0, past the first 2 s of the map: the slot waits 0.5 s, so the
        // next entity grows the table instead of reusing slot 3.
        assert_eq!(eng.create_entity(), Some(5));
        eng.sv.time = 5.6;
        assert_eq!(eng.create_entity(), Some(3));
        assert_ne!(eng.serial(3), serial, "a reused slot has a new serial");
    }

    #[test]
    fn the_game_placement_lands_in_the_player_edict() {
        let mut sv = Sv::new("", 2, 16, 0.0);
        let hooks = EngineHooks::default();
        let mut cvars = Cvars::engine();
        let mut side = GameSide {
            random: crate::random::EngineRandom::from_idum(-1),
            cvars: Cvars::engine(),
            game: Placing,
            hooks: GameHooks::default(),
            engine_hooks: Default::default(),
        };
        {
            let mut eng = LoadApi {
                random: &mut crate::random::EngineRandom::from_idum(-1),
                sv: &mut sv,
                hooks: &hooks,
                cvars: &mut cvars,
                console: &mut crate::cmd::Console::new(),
            };
            // Slots 1 and 2 are taken first, so the player model is precache slot 3.
            eng.precache_model("models/a.mdl");
            eng.precache_model("models/b.mdl");
            assert_eq!(eng.precache_model("models/player.mdl"), 3);
            assert!(side.client_command(&mut eng, 1, "joinclass 1"));
        }
        let e = &sv.edicts.edicts[1];
        assert_eq!(e.v.origin, [1.0, 2.0, 3.0]);
        assert_eq!(e.v.angles, [0.0, 90.0, 0.0]);
        assert_eq!(e.v.classname, "player");
        assert_eq!(e.v.flags, FL_CLIENT | FL_ONGROUND);
        assert_eq!(e.v.view_ofs, [0.0, 0.0, 17.0]);
        assert_eq!(e.v.model, "models/player.mdl");
        assert_eq!(e.v.modelindex, 3, "the model's precache slot");
        assert_eq!(e.v.mins, [-16.0, -16.0, -36.0]);
        assert_eq!(e.v.maxs, [16.0, 16.0, 36.0]);
        assert_eq!(
            sv.edicts.edicts[2].v.origin, [0.0; 3],
            "client 2 is not placed"
        );
    }
}

/// The error of a map whose file cannot be used. Entities that cannot be read have the text of
/// the engine's own Host_Error.
fn bad_map(error: BspError) -> SpawnError {
    match error {
        BspError::Entities(text) => SpawnError::Fatal(host_error(text)),
        error => SpawnError::Bsp(error),
    }
}

/// A malformed standalone brush model is kept shapeless, but its load has the diagnostic that the
/// original engine's `Mod_LoadBrushModel_internal` emits before it stops. The checked parser
/// supplies the bounds details for malformed lumps that the original would otherwise read unsafely.
fn brush_model_error(name: &str, error: &BspError) -> String {
    match error {
        BspError::Version { found } => {
            format!("Mod_LoadBrushModel: {name} has wrong version number ({found} should be 30)\n")
        }
        _ => format!("Mod_LoadBrushModel: {name} is malformed ({error})\n"),
    }
}

/// The keys ED_ParseEdict hands the game, in order. SuckOutClassname sends the first `classname`
/// key before the others, and the loop after it skips every key whose value is the stored
/// classname, the `classname` key among them. A block with no `classname` keeps all its keys in
/// file order. The spaces at the end of a key go, after the search for the classname.
fn edict_keys(keys: &[(String, String)]) -> Vec<(&str, &str)> {
    fn pair((k, v): &(String, String)) -> (&str, &str) {
        (k.trim_end_matches(' '), v.as_str())
    }
    let Some((_, classname)) = keys.iter().find(|(k, _)| k == "classname") else {
        return keys.iter().map(pair).collect();
    };
    let stored = gs_proto::strtools::alloc_string(classname);
    std::iter::once(("classname", classname.as_str()))
        .chain(keys.iter().filter(|(_, v)| *v != stored).map(pair))
        .collect()
}

/// The `angle` key as ED_ParseEpair rewrites it: a yaw of 0 or more keeps the edict's pitch and
/// roll, -1 is up and any other negative yaw is down.
fn angle_key(current: [f32; 3], value: &str) -> String {
    let yaw = gs_proto::strtools::atof(value);
    if yaw >= 0.0 {
        format!("{:.6} {:.6} {:.6}", current[0], yaw, current[2])
    } else if yaw as i32 == -1 {
        "-90 0 0".to_string()
    } else {
        "90 0 0".to_string()
    }
}

#[cfg(test)]
mod angle_key_tests {
    use super::{angle_key, edict_keys};

    fn owned(keys: &[(&str, &str)]) -> Vec<(String, String)> {
        keys.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_classname_goes_first_and_keys_with_its_value_are_skipped() {
        let keys = owned(&[
            ("origin", "0 0 0"),
            ("targetname", "game_text"),
            ("classname", "game_text"),
            ("message", "hi"),
        ]);
        assert_eq!(
            edict_keys(&keys),
            [
                ("classname", "game_text"),
                ("origin", "0 0 0"),
                ("message", "hi")
            ]
        );
        // The match is Q_strcmp, so a value in another case stays.
        let keys = owned(&[("classname", "game_text"), ("targetname", "GAME_TEXT")]);
        assert_eq!(
            edict_keys(&keys),
            [("classname", "game_text"), ("targetname", "GAME_TEXT")]
        );
    }

    /// ED_ParseEdict removes the spaces at the end of a key, and SuckOutClassname looks for the
    /// classname before that.
    #[test]
    fn the_spaces_at_the_end_of_a_key_are_removed() {
        let keys = owned(&[
            ("classname ", "a"),
            ("origin  ", "1 2 3"),
            ("classname", "b"),
            ("  ", "c"),
        ]);
        assert_eq!(
            edict_keys(&keys),
            [
                ("classname", "b"),
                ("classname", "a"),
                ("origin", "1 2 3"),
                ("", "c")
            ]
        );
    }

    #[test]
    fn a_block_with_no_classname_keeps_its_keys() {
        let keys = owned(&[("origin", "1 2 3"), ("angle", "90")]);
        assert_eq!(edict_keys(&keys), [("origin", "1 2 3"), ("angle", "90")]);
    }

    #[test]
    fn angle_keeps_pitch_and_roll_and_takes_the_yaw() {
        // de_dust2's light_environment: angle 43 with angles 0 0 0.
        assert_eq!(
            angle_key([0.0, 0.0, 0.0], "43"),
            "0.000000 43.000000 0.000000"
        );
        assert_eq!(
            angle_key([-60.0, 0.0, 0.0], "90"),
            "-60.000000 90.000000 0.000000"
        );
    }

    #[test]
    fn angle_minus_one_is_up_and_other_negatives_are_down() {
        assert_eq!(angle_key([0.0; 3], "-1"), "-90 0 0");
        assert_eq!(angle_key([0.0; 3], "-2"), "90 0 0");
        assert_eq!(angle_key([0.0; 3], "-1.5"), "-90 0 0");
    }
}
