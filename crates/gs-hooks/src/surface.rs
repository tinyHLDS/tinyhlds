//! The owner traits that `hooks.toml` covers, as declarations only.
//!
//! `build.rs` parses this file. It fails the build if a method here has no
//! `[[hook]]` entry, if an entry names no method, or if an entry's argument
//! or return types differ from the signature here. The engine bodies live in
//! gs-engine (`spawn.rs`), the game bodies in gs-cstrike.

use gs_proto::delta::Delta;
use gs_proto::text::Text as _;
use std::borrow::Cow;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU32, Ordering};

use zerocopy::IntoBytes as _;

// The game's MAKE_VECTORS writes these globals (f32 bits): forward, right and up. They are one per
// process, as in the original, and they outlive the thread that loads the map: the simulation
// thread reads what the map's spawns left. Only one of the two runs game code at a time, so relaxed
// is enough.
static VECTORS: [[AtomicU32; 3]; 3] = [const { [const { AtomicU32::new(0) }; 3] }; 3];

/// Records `v_forward`, `v_right` and `v_up` of `gpGlobals`, as the game's most recent
/// `MAKE_VECTORS` left them.
pub fn set_vectors(vectors: [[f32; 3]; 3]) {
    for (cells, axis) in VECTORS.iter().zip(vectors) {
        for (cell, c) in cells.iter().zip(axis) {
            cell.store(c.to_bits(), Ordering::Relaxed);
        }
    }
}

/// `v_forward`, `v_right` and `v_up` of `gpGlobals`, zero before the game has called
/// `MAKE_VECTORS`.
pub fn vectors() -> [[f32; 3]; 3] {
    [0, 1, 2].map(|axis| [0, 1, 2].map(|i| load(&VECTORS[axis][i])))
}

/// `gpGlobals->v_forward`, zero before the game has called `MAKE_VECTORS`.
pub fn v_forward() -> [f32; 3] {
    [0, 1, 2].map(|i| load(&VECTORS[0][i]))
}

fn load(cell: &AtomicU32) -> f32 {
    f32::from_bits(cell.load(Ordering::Relaxed))
}

/// Engine calls (`pfnPrecacheModel` and the rest of the engine table).
pub trait Engine {
    fn precache_model(&mut self, name: &str) -> u32;
    fn precache_sound(&mut self, name: &str) -> u32;
    fn precache_generic(&mut self, name: &str) -> u32;
    fn precache_event(&mut self, kind: i32, name: &str) -> u16;
}

/// The original engine's hooks of the user ids. No engine: PlayerAuthId reads an id through
/// `&self`, so the server dispatches these chains without one.
pub trait Ids {
    /// SV_GetIDString: the text of a user id. `kind` is AUTH_IDTYPE_*, and `known` is false
    /// for a user with no account number yet.
    fn get_id_string(&mut self, kind: u8, known: bool, account: u32) -> String;
    /// SV_CompareUserID: whether two user ids are the same user.
    fn compare_user_id(
        &mut self,
        kind: u8,
        known: bool,
        account: u32,
        other_kind: u8,
        other_known: bool,
        other_account: u32,
    ) -> bool;
}

/// The posing of a studio model for a trace. A trace only reads the edicts, so a handler gets
/// no engine.
pub trait Studio {
    /// SV_StudioSetupBones: poses the bones of `edict`'s model. Blocked, the model has no
    /// hitboxes and the entity traces as its box.
    #[allow(clippy::too_many_arguments)]
    fn setup_bones(
        &mut self,
        modelindex: i32,
        frame: f32,
        sequence: i32,
        angles: [f32; 3],
        origin: [f32; 3],
        controller: &[u8],
        blending: &[u8],
        bone: i32,
        edict: u16,
    );
}

/// The engine's own steps (the original engine's hook chains). The server's chains live beside the
/// game, and every view of the engine reaches them. A signature list for hooks.toml: the server
/// runs each chain around its port of the step. `from` is the client's address as `a.b.c.d:port`;
/// `player` is the client's edict.
pub trait Net {
    fn precache_model(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> u32;
    fn precache_sound(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> u32;
    fn precache_generic(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> u32;
    /// SV_AllowPhysent: whether the movement of `player` may collide with or see `check`.
    fn allow_physent(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        check: u16,
        player: u16,
    ) -> bool;
    fn precache_event(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        kind: i32,
        name: &str,
    ) -> u32;
    fn connect_client(&mut self, eng: &mut dyn crate::surface::EngineApi);
    fn check_protocol(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        from: &str,
        protocol: i32,
    ) -> bool;
    fn check_key_info(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        from: &str,
        protinfo: &str,
    ) -> bool;
    fn check_ip_restrictions(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        from: &str,
        auth: i32,
    ) -> bool;
    fn check_user_info(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        from: &str,
        userinfo: &str,
        reconnect: bool,
        reconnect_player: Option<u16>,
        name: &str,
    ) -> bool;
    fn finish_certificate_check(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        from: &str,
        auth: i32,
        certificate: &str,
        userinfo: &str,
    ) -> bool;
    fn client_connected(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    fn drop_client(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        crash: bool,
        reason: &str,
    );
    fn spawn_command(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    fn handle_net_command(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        opcode: u8,
    );
    fn send_serverinfo(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    fn send_resources(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// SV_Frame: one frame of the running server, from its reads to its sends.
    fn server_frame(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// SV_ShouldSendConsistencyList: whether this client is asked about the checked files.
    fn should_send_consistency_list(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        force: bool,
    ) -> bool;
    /// SV_CheckConsistencyResponse: true when the client's hash of resource `resource` differs.
    fn check_consistency_response(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        resource: u32,
        hash: u32,
    ) -> bool;
    /// `filecheck.toml`: a client answered for one of its files; the original matches the
    /// answer with the file's checks. `hash` is the first four bytes of the MD5.
    fn file_response(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        file: &str,
        hash: u32,
    );
    /// A check matched: the original queues its command.
    fn file_check_command(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        file: &str,
        hash: u32,
        command: &str,
    );
    /// The checks of a client are finished, at its spawn and before the commands.
    fn file_checks_done(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// SV_WriteVoiceCodec: the voice setup of the spawn burst.
    fn write_voice_codec(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// Steam_NotifyBotConnect: an HLTV proxy takes its slot. There is no Steam server here,
    /// so the original says false, and nobody reads the answer.
    fn notify_bot_connect(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> bool;
    /// CreateFakeClient: the entity of the new bot, None when no slot is free.
    fn create_fake_client(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        name: &str,
    ) -> Option<u16>;
    /// Cvar_DirectSet: every set of a registered cvar. Superseding it keeps the old value.
    fn cvar_direct_set(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str, value: &str);
    /// Con_Printf: a text on its way to the server console.
    fn con_printf(&mut self, eng: &mut dyn crate::surface::EngineApi, text: &str);
    /// SV_ClientPrintf: a svc_print of the engine to one client.
    fn client_printf(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16, text: &[u8]);
    /// Mod_LoadBrushModel: the load of a brush model from the bytes of its file.
    fn load_brush_model(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        name: &str,
        data: &[u8],
    );
    /// Mod_LoadStudioModel: the load of a studio model from the bytes of its file.
    fn load_studio_model(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        name: &str,
        data: &[u8],
    );
    /// GetEntityInit: the class whose constructor makes an entity of `classname`. None: the
    /// game makes none.
    fn get_entity_init(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        classname: &str,
    ) -> Option<String>;
    /// EV_PlayReliableEvent: one event on the reliable stream of one client. The arguments
    /// from `ducking` on are the fields of its event_args_t.
    #[allow(clippy::too_many_arguments)]
    fn play_reliable_event(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        entindex: i32,
        eventindex: u32,
        delay: f32,
        ducking: i32,
        origin: [f32; 3],
        angles: [f32; 3],
        fparam1: f32,
        fparam2: f32,
        iparam1: i32,
        iparam2: i32,
        bparam1: i32,
        bparam2: i32,
    );
    /// EV_Playback: the event `index` of `invoker`, before it reaches the players that
    /// `flags` choose.
    #[allow(clippy::too_many_arguments)]
    fn event_playback(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        flags: i32,
        invoker: Option<u16>,
        index: u32,
        delay: f32,
        origin: [f32; 3],
        angles: [f32; 3],
        fparam1: f32,
        fparam2: f32,
        iparam1: i32,
        iparam2: i32,
        bparam1: i32,
        bparam2: i32,
    );
    /// SV_WriteFullClientUpdate: the svc_updateuserinfo of `player` with the info string `info`,
    /// for `receiver` or, with None, for everyone.
    fn write_full_client_update(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        info: &[u8],
        receiver: Option<u16>,
    );
    /// SV_EstablishTimeBase: sets the time that the first new command of a packet starts at.
    /// `msecs` has the length of each command of the packet, the newest first.
    fn establish_time_base(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        msecs: &[u8],
        dropped: i32,
        numbackup: i32,
        numcmds: i32,
    );
    /// SV_ActivateServer: the game's ServerActivate, the resource list and the settle frames,
    /// which run when `run_physics` is true.
    fn activate_server(&mut self, eng: &mut dyn crate::surface::EngineApi, run_physics: bool);
    /// SV_AddResource: one entry for the map's resource list. `kind` is a resourcetype_t.
    #[allow(clippy::too_many_arguments)]
    fn add_resource(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        kind: i32,
        name: &str,
        size: i32,
        flags: u8,
        index: u32,
    );
    /// SV_TransferConsistencyInfo: flags the resources that the client must check, and gives
    /// their number.
    fn transfer_consistency_info(&mut self, eng: &mut dyn crate::surface::EngineApi) -> i32;
    /// SV_StartSound: a sound on its way to the clients. `recipients` is 1 (MSG_FL_ONE) to
    /// leave out the entity's own client, else 0. `volume` is 0 to 255.
    #[allow(clippy::too_many_arguments)]
    fn sv_start_sound(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        recipients: i32,
        entity: u16,
        channel: i32,
        sample: &str,
        volume: i32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    );
    /// PF_Remove_I: the game removes an entity.
    fn pf_remove(&mut self, eng: &mut dyn crate::surface::EngineApi, entity: u16);
    /// ED_Alloc: the entity of a new edict, None when none is left.
    fn ed_alloc(&mut self, eng: &mut dyn crate::surface::EngineApi) -> Option<u16>;
    /// ED_Free: an edict and the game's private data of it go. Superseding it keeps both.
    fn ed_free(&mut self, eng: &mut dyn crate::surface::EngineApi, entity: u16);
    /// PreprocessPacket: a datagram as the game thread takes it. False drops it. Connectionless
    /// packets that the network thread answers do not reach it.
    fn preprocess_packet(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        data: &[u8],
        from: &str,
    ) -> bool;
    /// ValidateCommand: whether an engine command may run. `source` is `cmd_source_t`, 0 for a
    /// client and 1 for the server; `client` is 0 for the server.
    fn validate_command(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        command: &[u8],
        source: u8,
        client: u16,
    ) -> bool;
    /// ExecuteServerStringCmd: runs a line of `Cmd_ExecuteString`, named by its first word.
    fn execute_server_string_cmd(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        command: &[u8],
        source: u8,
        client: u16,
    );
    /// PF_SetModel: the model of an object.
    #[allow(clippy::too_many_arguments)]
    fn set_model(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16, model: &str);
    /// PF_SetSize: the box of an object.
    #[allow(clippy::too_many_arguments)]
    fn set_size(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        min: [f32; 3],
        max: [f32; 3],
    );
    /// PF_SetOrigin: the place of an object.
    #[allow(clippy::too_many_arguments)]
    fn set_origin(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16, origin: [f32; 3]);
    /// PF_SetView: whose eyes a player looks through.
    #[allow(clippy::too_many_arguments)]
    fn set_view(&mut self, eng: &mut dyn crate::surface::EngineApi, client: u16, view: u16);
    /// PF_lightstyle_I: the pattern of a light style.
    #[allow(clippy::too_many_arguments)]
    fn light_style(&mut self, eng: &mut dyn crate::surface::EngineApi, style: u8, pattern: &str);
    /// PF_StaticDecal: a decal that stays on the map.
    #[allow(clippy::too_many_arguments)]
    fn static_decal(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        origin: [f32; 3],
        decal: i32,
        ent: u16,
        model: i32,
    );
    /// PF_ambientsound_I: a sound from a place.
    #[allow(clippy::too_many_arguments)]
    fn emit_ambient_sound(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        pos: [f32; 3],
        sample: &str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    );
    /// Voice_SetClientListening: the game says whether a player hears another.
    #[allow(clippy::too_many_arguments)]
    fn set_client_listening(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        receiver: u16,
        sender: u16,
        listen: bool,
    );
    /// PF_IsMapValid: whether a map can be played.
    #[allow(clippy::too_many_arguments)]
    fn is_map_valid(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> bool;
    /// PF_alertmessage_I: a line of the server console or the game log.
    #[allow(clippy::too_many_arguments)]
    fn alert_message(&mut self, eng: &mut dyn crate::surface::EngineApi, level: i32, text: &[u8]);
    /// PF_CanSkipPlayer: whether a player predicts its own weapon.
    #[allow(clippy::too_many_arguments)]
    fn can_skip_player(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;
    /// PF_DecalIndex: the number of a decal.
    #[allow(clippy::too_many_arguments)]
    fn decal_index(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> i32;
    /// PF_ModelIndex: the number of a precached model.
    #[allow(clippy::too_many_arguments)]
    fn model_index(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> i32;
    /// ModelFrames: the frames of a model.
    #[allow(clippy::too_many_arguments)]
    fn model_frames(&mut self, eng: &mut dyn crate::surface::EngineApi, model: i32) -> i32;
    /// PF_find_Shared: the next object after `start` whose `field` is `value`.
    #[allow(clippy::too_many_arguments)]
    fn find_entity_by_string(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        start: Option<u16>,
        field: &str,
        value: &str,
    ) -> Option<u16>;
    /// PF_FindEntityInSphere: the next object after `start` near a place.
    #[allow(clippy::too_many_arguments)]
    fn find_entity_in_sphere(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        start: Option<u16>,
        origin: [f32; 3],
        radius: f32,
    ) -> Option<u16>;
    /// PF_pointcontents_I: what fills a point.
    #[allow(clippy::too_many_arguments)]
    fn point_contents(&mut self, eng: &mut dyn crate::surface::EngineApi, point: [f32; 3]) -> i32;
    /// PF_RegUserMsg_I: the number of a game message.
    #[allow(clippy::too_many_arguments)]
    fn reg_user_msg(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        name: &str,
        size: i32,
    ) -> u8;
    /// PF_InfoKeyValue_I: a value of a client's info string.
    #[allow(clippy::too_many_arguments)]
    fn info_key_value(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        client: u16,
        key: &str,
    ) -> String;
    /// PF_GetPlayerAuthId: the id of a player.
    #[allow(clippy::too_many_arguments)]
    fn player_auth_id(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> String;
    /// PF_SetKeyValue_I on the server info string.
    #[allow(clippy::too_many_arguments)]
    fn set_serverinfo(&mut self, eng: &mut dyn crate::surface::EngineApi, key: &str, value: &str);
    /// PF_SetClientKeyValue_I: the game writes a key of a client's info string.
    #[allow(clippy::too_many_arguments)]
    fn set_client_key_value(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        client: u16,
        key: &str,
        value: &str,
    );
    /// PF_SetPhysicsKeyValue: a key of a client's physics string.
    #[allow(clippy::too_many_arguments)]
    fn set_physics_key_value(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        client: u16,
        key: &str,
        value: &str,
    );
    /// PF_GetPhysicsInfoString: the physics string of a client.
    #[allow(clippy::too_many_arguments)]
    fn physics_info_string(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        client: u16,
    ) -> String;
    /// PF_SetGroupMask: which groups the traces see.
    #[allow(clippy::too_many_arguments)]
    fn set_group_mask(&mut self, eng: &mut dyn crate::surface::EngineApi, mask: i32, op: i32);
    /// PF_droptofloor_I: the object is put on the floor below it.
    fn drop_to_floor(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> i32;
    /// PF_checkclient_I: a player that could see the object.
    #[allow(clippy::too_many_arguments)]
    fn find_client_in_pvs(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
    ) -> Option<u16>;
    /// PF_traceline: a line trace.
    #[allow(clippy::too_many_arguments)]
    fn trace_line(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> crate::surface::TraceResult;
    /// TraceHull: a box trace.
    #[allow(clippy::too_many_arguments)]
    fn trace_hull(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        hull: i32,
        ignore: Option<u16>,
    ) -> crate::surface::TraceResult;
    /// PF_TraceModel: a trace against one object.
    #[allow(clippy::too_many_arguments)]
    fn trace_model(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        start: [f32; 3],
        end: [f32; 3],
        hull: i32,
        ent: u16,
    ) -> crate::surface::TraceResult;
    /// TraceMonsterHull: a trace with the box of an object.
    #[allow(clippy::too_many_arguments)]
    fn trace_monster_hull(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> crate::surface::TraceResult;
    /// PF_TraceTexture: the texture a line meets.
    #[allow(clippy::too_many_arguments)]
    fn trace_texture(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<std::sync::Arc<str>>;
    /// SV_ParseVoiceData: whether `receiver` gets the voice of `sender` now.
    #[allow(clippy::too_many_arguments)]
    fn voice_listening(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        receiver: u16,
        sender: u16,
        listen: bool,
    ) -> bool;
    /// AllowLagCompensation: whether the others are rewound for this player's command.
    #[allow(clippy::too_many_arguments)]
    fn allow_lag_compensation(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
    ) -> bool;
    /// GetGameDescription: the game name the server list shows.
    #[allow(clippy::too_many_arguments)]
    fn game_description(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &str) -> String;
    /// Sys_Error: the server is about to stop with this error.
    #[allow(clippy::too_many_arguments)]
    fn sys_error(&mut self, eng: &mut dyn crate::surface::EngineApi, text: &str);
    /// AddToFullPack: what `player` is told about `ent` in this packet.
    #[allow(clippy::too_many_arguments)]
    fn add_to_full_pack(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        ent: u16,
        is_player: bool,
    ) -> crate::surface::Packed;
    /// CheckVisibility: whether `ent` is in the view set of `player`.
    #[allow(clippy::too_many_arguments)]
    fn check_visibility(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        ent: u16,
    ) -> bool;
    /// PM_FindTextureType: the material of a texture name.
    #[allow(clippy::too_many_arguments)]
    fn pm_find_texture_type(&mut self, eng: &mut dyn crate::surface::EngineApi, name: &[u8]) -> u8;
    /// pfnSetClientMaxspeed: the fastest a player may run.
    #[allow(clippy::too_many_arguments)]
    fn set_client_maxspeed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        speed: f32,
    );
}

/// `MAX_PHYSINFO_STRING`: the byte size of `clientdata_t.physinfo`.
pub const MAX_PHYSINFO_STRING: usize = 256;

/// The client's `physinfo` string (`clientdata_t.physinfo`), zero padded.
#[derive(Clone, Copy, PartialEq, Eq, zerocopy::IntoBytes, zerocopy::Immutable)]
#[repr(transparent)]
pub struct PhysInfo(pub [u8; MAX_PHYSINFO_STRING]);

impl Default for PhysInfo {
    fn default() -> Self {
        Self([0; MAX_PHYSINFO_STRING])
    }
}

impl PhysInfo {
    /// The string up to the first zero byte.
    #[must_use]
    pub fn text(&self) -> String {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(self.0.len());
        gs_proto::text::decode(&self.0[..end]).into_owned()
    }

    /// The buffer for `text`, cut to leave room for the closing zero.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        let text = text.raw();
        let n = text.len().min(out.0.len() - 1);
        out.0[..n].copy_from_slice(&text[..n]);
        out
    }
}

impl std::fmt::Debug for PhysInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysInfo").finish_non_exhaustive()
    }
}

/// `clientdata_t`: every field `svc_clientdata` carries, as UpdateClientData fills it. The fields
/// lie in memory as in the C struct, so the delta code reads it in place.
#[derive(Clone, Copy, Debug, Default, PartialEq, zerocopy::IntoBytes, zerocopy::Immutable)]
#[repr(C)]
pub struct ClientData {
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub viewmodel: i32,
    pub punchangle: [f32; 3],
    pub flags: i32,
    pub waterlevel: i32,
    pub watertype: i32,
    pub view_ofs: [f32; 3],
    pub health: f32,
    pub b_in_duck: i32,
    pub weapons: i32,
    pub fl_time_step_sound: i32,
    pub fl_duck_time: i32,
    pub fl_swim_time: i32,
    pub waterjumptime: i32,
    pub maxspeed: f32,
    pub fov: f32,
    pub weaponanim: i32,
    pub m_i_id: i32,
    pub ammo_shells: i32,
    pub ammo_nails: i32,
    pub ammo_cells: i32,
    pub ammo_rockets: i32,
    pub m_fl_next_attack: f32,
    pub tfstate: i32,
    pub pushmsec: i32,
    pub deadflag: i32,
    pub physinfo: PhysInfo,
    pub iuser1: i32,
    pub iuser2: i32,
    pub iuser3: i32,
    pub iuser4: i32,
    pub fuser1: f32,
    pub fuser2: f32,
    pub fuser3: f32,
    pub fuser4: f32,
    pub vuser1: [f32; 3],
    pub vuser2: [f32; 3],
    pub vuser3: [f32; 3],
    pub vuser4: [f32; 3],
}

/// `weapon_data_t`: one weapon slot's state, as GetWeaponData fills it.
#[derive(Clone, Copy, Debug, Default, PartialEq, zerocopy::IntoBytes, zerocopy::Immutable)]
#[repr(C)]
pub struct WeaponData {
    pub m_i_id: i32,
    pub m_i_clip: i32,
    pub m_fl_next_primary_attack: f32,
    pub m_fl_next_secondary_attack: f32,
    pub m_fl_time_weapon_idle: f32,
    pub m_f_in_reload: i32,
    pub m_f_in_special_reload: i32,
    pub m_fl_next_reload: f32,
    pub m_fl_pump_time: f32,
    pub m_f_reload_time: f32,
    pub m_f_aimed_damage: f32,
    pub m_f_next_aim_bonus: f32,
    pub m_f_in_zoom: i32,
    pub m_i_weapon_state: i32,
    pub iuser1: i32,
    pub iuser2: i32,
    pub iuser3: i32,
    pub iuser4: i32,
    pub fuser1: f32,
    pub fuser2: f32,
    pub fuser3: f32,
    pub fuser4: f32,
}

impl ClientData {
    /// The struct as the bytes the engine's delta code compares and reads.
    pub fn image(&self) -> &[u8] {
        // lossy: the image of a struct, not text
        self.as_bytes()
    }
}

impl WeaponData {
    /// The struct as the bytes the engine's delta code compares and reads.
    pub fn image(&self) -> &[u8] {
        // lossy: the image of a struct, not text
        self.as_bytes()
    }
}

/// The weapon slots GetWeaponData fills: `MAX_WEAPONS` (memset of 32).
pub type WeaponDataSet = [WeaponData; 32];

/// `fixangle`: the client's view is left alone.
pub const FIXANGLE_NONE: i32 = 0;
/// `fixangle`: the client's view is set to `angles` (svc_setangle).
pub const FIXANGLE_ABSOLUTE: i32 = 1;
/// `fixangle`: the client's yaw turns by `avelocity[1]` (svc_addangle).
pub const FIXANGLE_RELATIVE: i32 = 2;

/// The `entvars_t` fields of one edict: the ones the engine and the game read and write, with the C
/// types mapped to Rust (`int` to `i32`, `float` to `f32`, `vec3_t` to `[f32; 3]`, `byte[N]` to
/// `[u8; N]`). Edict references are edict indices and `string_t` model names are strings. Upstream:
/// progdefs.h `entvars_s`, read by CreateBaseline (reference game) and AddToFullPack.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntVars {
    pub classname: String,
    pub model: String,
    /// `targetname`: the name other entities fire by. Empty when unset.
    pub targetname: String,
    /// `target`: the name of the entities this one fires. Empty when unset.
    pub target: String,
    pub modelindex: u16,
    pub weaponmodel: i32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub velocity: [f32; 3],
    pub basevelocity: [f32; 3],
    pub movedir: [f32; 3],
    pub v_angle: [f32; 3],
    pub endpos: [f32; 3],
    pub startpos: [f32; 3],
    pub impacttime: f32,
    pub starttime: f32,
    /// FIXANGLE_NONE, FIXANGLE_ABSOLUTE or FIXANGLE_RELATIVE.
    pub fixangle: i32,
    pub absmin: [f32; 3],
    pub absmax: [f32; 3],
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub size: [f32; 3],
    pub solid: u8,
    pub movetype: u8,
    pub flags: u32,
    /// The map's `spawnflags` key. Each class reads its own bits.
    pub spawnflags: i32,
    pub skin: i32,
    pub body: i32,
    pub effects: i32,
    pub gravity: f32,
    pub friction: f32,
    pub colormap: i32,
    pub playerclass: i32,
    pub groupinfo: i32,
    /// Not 0: only the players with a bit here, by their number, are sent the entity.
    pub only_to: u64,
    pub sequence: i32,
    pub gaitsequence: i32,
    pub frame: f32,
    pub animtime: f32,
    pub framerate: f32,
    pub controller: [u8; 4],
    pub blending: [u8; 2],
    pub scale: f32,
    pub rendermode: i32,
    pub renderamt: f32,
    pub rendercolor: [f32; 3],
    pub renderfx: i32,
    pub health: f32,
    pub view_ofs: [f32; 3],
    /// `avelocity`: the angular velocity, degrees per second.
    pub avelocity: [f32; 3],
    /// `nextthink`: the server time the entity next thinks, 0 for never.
    pub nextthink: f32,
    /// `ltime`: the time the entity last ran physics.
    pub ltime: f32,
    /// `speed`: the speed a movetype uses for its own motion.
    pub speed: f32,
    /// `pev->impulse`: the explosion magnitude of a breakable.
    pub impulse: i32,
    /// `pev->takedamage`: DAMAGE_NO (0) or DAMAGE_YES (1), set by the Use and TakeDamage of a breakable.
    pub takedamage: u8,
    /// `pev->deadflag`: DEAD_NO (0) or DEAD_DEAD (2).
    pub deadflag: u8,
    /// `groundentity`: the edict the entity stands on, None for none.
    pub groundentity: Option<u16>,
    /// `aiment`: the edict a MOVETYPE_FOLLOW entity follows.
    pub aiment: Option<u16>,
    /// `owner`: the edict that owns this one.
    pub owner: Option<u16>,
    pub waterlevel: i32,
    pub watertype: i32,
    pub oldbuttons: i32,
    /// `button`: the buttons of the usercmd the player last ran, the IN_* bits a func_pushable
    /// reads. Set by SV_RunCmd.
    pub button: i32,
    /// `bInDuck`, the ducking state player movement carries.
    pub b_in_duck: i32,
    /// `flDuckTime`, in ms, as an int.
    pub fl_duck_time: i32,
    /// `pev->flSwimTime`: the swim timer clientdata carries.
    pub fl_swim_time: i32,
    /// `pev->flTimeStepSound`: the footstep timer clientdata carries.
    pub fl_time_step_sound: i32,
    /// `pev->iStepLeft`: the foot the next step sound plays.
    pub i_step_left: i32,
    /// `pev->clbasevelocity`: cleared by each SV_RunCmd.
    pub clbasevelocity: [f32; 3],
    pub fuser2: f32,
    pub teleport_time: f32,
    pub iuser1: i32,
    pub iuser2: i32,
    pub iuser3: i32,
    pub iuser4: i32,
    /// `pev->armorvalue`: the kevlar points left (progdefs.h entvars_s).
    pub armorvalue: f32,
    /// `pev->armortype`: the armor's kind, a float.
    pub armortype: f32,
    /// `pev->frags`: the score the scoreboard and A2S_PLAYER show.
    pub frags: f32,
    /// `pev->punchangle`: the view punch, degrees, decayed by PM_DropPunchAngle.
    pub punchangle: [f32; 3],
    /// `pev->flFallVelocity`: the speed of the fall, kept between moves by PM_CheckFalling.
    pub fall_velocity: f32,
    /// `pev->weapons`: the bitfield of the weapons the player holds.
    pub weapons: i32,
    /// `pev->viewmodel`: the view model name, as `model` is a string.
    pub viewmodel: String,
    /// `pev->weaponanim`: the weapon animation the view model plays.
    pub weaponanim: i32,
    /// `pev->dmg_take`: the damage the last TakeDamage applied.
    pub dmg_take: f32,
    /// `pev->dmg_save`: the damage the armor absorbed in the last TakeDamage.
    pub dmg_save: f32,
    /// `pev->dmg_inflictor`: the edict that dealt the last damage, None for none.
    pub dmg_inflictor: Option<u16>,
    /// `pev->max_health`: the health a player spawns with.
    pub max_health: f32,
    /// `pev->fov`: the field of view the client uses.
    pub fov: f32,
    pub fuser1: f32,
    pub fuser3: f32,
    pub fuser4: f32,
    pub vuser1: [f32; 3],
    pub vuser2: [f32; 3],
    pub vuser3: [f32; 3],
    pub vuser4: [f32; 3],
    /// `pev->dmg`: the damage a trigger or explosion deals, and the drowning damage a player takes
    /// next (progdefs.h entvars_s).
    pub dmg: f32,
    /// `pev->dmgtime`: the time the entity may next hurt, which lava and slime and trigger_hurt use.
    pub dmgtime: f32,
    /// `pev->air_finished`: the time a player's air runs out underwater (progdefs.h entvars_s).
    pub air_finished: f32,
    /// `pev->pain_finished`: the time of the player's last drowning hurt (progdefs.h entvars_s).
    pub pain_finished: f32,
    /// `pev->maxspeed`: the player's speed cap, as ResetMaxSpeed sets it.
    pub maxspeed: f32,
    /// `pev->gamestate`: the game state the entity reads.
    pub gamestate: i32,
    /// `pev->pushmsec`: the msec a pushing move carries.
    pub pushmsec: i32,
    /// The entvars fields only a map key sets (EntvarsKeyvalue) and a class reads: `pev->message`,
    /// `netname`, `noise` to `noise3` and `globalname` (empty when unset), `team`, `oldorigin`, the
    /// turn speeds, `light_level` and `radsuit_finished`.
    pub message: String,
    pub netname: String,
    pub noise: String,
    pub noise1: String,
    pub noise2: String,
    pub noise3: String,
    pub globalname: String,
    pub team: i32,
    pub oldorigin: [f32; 3],
    pub idealpitch: f32,
    pub pitch_speed: f32,
    pub ideal_yaw: f32,
    pub yaw_speed: f32,
    pub light_level: f32,
    pub radsuit_finished: f32,
}

impl EntVars {
    /// The string field `field` of this edict, empty when it is unset.
    pub fn string_field(&self, field: EntField) -> &str {
        match field {
            EntField::ClassName => &self.classname,
            EntField::TargetName => &self.targetname,
            EntField::Target => &self.target,
        }
    }
}

/// The string fields `EngineApi::find_entity_by_string` searches. The original's iGetIndex takes
/// any entvars string by name; tinyhlds takes the ones it reads, and gets an enum so a bad name
/// cannot compile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntField {
    ClassName,
    TargetName,
    Target,
}

impl EntField {
    /// The key the field has in a map.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ClassName => "classname",
            Self::TargetName => "targetname",
            Self::Target => "target",
        }
    }
}

/// The `entity_state_t` the server sends for one entity (the original common/entity_state.h; the
/// original engine has the same fields). C types map as in `EntVars`: `int` to `i32`, `float` to
/// `f32`, `vec3_t` to `[f32; 3]`, `byte` to `u8`, `short` to `i16`, `qboolean` to `bool`, `color24`
/// to `[u8; 3]`. `weaponmodel` is the model index, not a string.
///
/// The fields lie in memory as in the i386 build, so the delta code reads the struct in
/// place. The `pad` fields are the bytes the C compiler leaves unused.
#[derive(Clone, Copy, Debug, Default, PartialEq, zerocopy::IntoBytes, zerocopy::Immutable)]
#[repr(C)]
pub struct EntityState {
    pub entity_type: i32,
    pub number: i32,
    pub msg_time: f32,
    pub messagenum: i32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub modelindex: i32,
    pub sequence: i32,
    pub frame: f32,
    pub colormap: i32,
    pub skin: i16,
    pub solid: i16,
    pub effects: i32,
    pub scale: f32,
    pub eflags: u8,
    pub pad1: [u8; 3],
    pub rendermode: i32,
    pub renderamt: i32,
    pub rendercolor: [u8; 3],
    pub pad2: [u8; 1],
    pub renderfx: i32,
    pub movetype: i32,
    pub animtime: f32,
    pub framerate: f32,
    pub body: i32,
    pub controller: [u8; 4],
    pub blending: [u8; 4],
    pub velocity: [f32; 3],
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub aiment: i32,
    pub owner: i32,
    pub friction: f32,
    pub gravity: f32,
    pub team: i32,
    pub playerclass: i32,
    pub health: i32,
    pub spectator: bool,
    pub pad3: [u8; 3],
    pub weaponmodel: i32,
    pub gaitsequence: i32,
    pub basevelocity: [f32; 3],
    pub usehull: i32,
    pub oldbuttons: i32,
    pub onground: i32,
    pub i_step_left: i32,
    pub fall_velocity: f32,
    pub fov: f32,
    pub weaponanim: i32,
    pub startpos: [f32; 3],
    pub endpos: [f32; 3],
    pub impacttime: f32,
    pub starttime: f32,
    pub iuser1: i32,
    pub iuser2: i32,
    pub iuser3: i32,
    pub iuser4: i32,
    pub fuser1: f32,
    pub fuser2: f32,
    pub fuser3: f32,
    pub fuser4: f32,
    pub vuser1: [f32; 3],
    pub vuser2: [f32; 3],
    pub vuser3: [f32; 3],
    pub vuser4: [f32; 3],
}

impl EntityState {
    /// The struct as the bytes the engine's delta code compares and reads.
    pub fn image(&self) -> &[u8] {
        // lossy: the image of a struct, not text
        self.as_bytes()
    }
}

/// `PLAYERPVSSTATUS` (the original game): one host's PVS cache. Each host has its own, so per-host
/// calls never share mutable state. The engine creates one per client slot.
#[derive(Clone, Debug, PartialEq)]
pub struct PvsStatus {
    /// The host's `headnode` when the cache was last reset.
    pub headnode: i32,
    /// The number of leaves in `leafnums`, `num_leafs` upstream.
    pub num_leafs: usize,
    /// The host's leaves when the cache was last reset.
    pub leafnums: Vec<i16>,
    /// `m_fTimeEnteredPVS` per edict, indexed by edict number. Zero means
    /// not in the PVS. Upstream has a fixed `MAX_ENTITIES`; this is sized by
    /// the server's edict count instead.
    pub entered: Box<[f32]>,
}

impl PvsStatus {
    /// An empty cache for a server with `max_edicts` edict slots. Every edict
    /// number passed to the game is below `max_edicts`.
    pub fn new(max_edicts: usize) -> Self {
        PvsStatus {
            headnode: 0,
            num_leafs: 0,
            leafnums: Vec::new(),
            entered: vec![0.0; max_edicts].into_boxed_slice(),
        }
    }
}

/// The encoder that a field list of `delta.lst` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    Entity,
    Player,
    Custom,
}

impl Encoder {
    /// The encoder for a `delta.lst` name, or `None` for a name the game does
    /// not register. The names are the ones RegisterEncoders adds.
    pub fn from_name(name: &str) -> Option<Encoder> {
        [
            ("Entity_Encode", Encoder::Entity),
            ("Player_Encode", Encoder::Player),
            ("Custom_Encode", Encoder::Custom),
        ]
        .into_iter()
        .find_map(|(registered, encoder)| name.eq_ignore_ascii_case(registered).then_some(encoder))
    }
}

/// A field alias, with the table its lookup came from. The encoders name fields as
/// `entity_field_alias`, `player_field_alias` or `custom_entity_field_alias` and the engine
/// resolves each name to a delta field index in that table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alias {
    Entity(&'static str),
    Player(&'static str),
    Custom(&'static str),
}

/// One `DELTA_SETBYINDEX` or `DELTA_UNSETBYINDEX`, in the order the encoder
/// made it. The engine applies them to the field list of one packet entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEdit {
    Set(Alias),
    Unset(Alias),
}

/// The edits an encoder makes to one entity's field list. The caller clears
/// it between entities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldEdits {
    edits: Vec<FieldEdit>,
}

impl FieldEdits {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.edits.clear();
    }

    pub fn set(&mut self, alias: Alias) {
        self.edits.push(FieldEdit::Set(alias));
    }

    pub fn unset(&mut self, alias: Alias) {
        self.edits.push(FieldEdit::Unset(alias));
    }

    pub fn as_slice(&self) -> &[FieldEdit] {
        &self.edits
    }
}

/// What AddToFullPack reads from the host and the globals: the host's edict
/// index, its entvars, its PVS leaves, `hostflags`, `gpGlobals->time` and
/// `gpGlobals->maxClients`. `leafnums` holds the host's `num_leafs` leaves.
pub struct FullPackHost<'a> {
    /// `ENTINDEX(host)`.
    pub index: u16,
    pub vars: &'a EntVars,
    pub headnode: i32,
    pub leafnums: &'a [i16],
    pub hostflags: i32,
    pub time: f32,
    pub max_clients: u8,
}

/// The game calls that build entity packets. These take `&self`, unlike the
/// hooked `GameDll`, and must be callable from several threads at once, so
/// the engine can build packets for several hosts in parallel. Not in
/// hooks.toml: the hook codegen supports only `&mut self` methods.
pub trait GameView: Sync {
    /// pfnResetGlobalState: the global states are forgotten (ResetGlobalState). Host_ClearGameState
    /// runs it, also when no new map follows.
    fn reset_global_state(&mut self) {}
    /// Copies the players, weapons and rules into `out`, for the plugins.
    fn copy_plugin_data(&self, _eng: &dyn EngineApi, _out: &mut crate::gamedata::Snapshot) {}

    /// The Combat hook chains, for a game that has them.
    fn combat_hooks(&mut self) -> Option<&mut crate::CombatHooks> {
        None
    }

    /// AddToFullPack. `e` is the entity's edict number and `ent` its entvars. `visible` stands for
    /// ENGINE_CHECK_VISIBILITY(ent, pSet), and it is called only where upstream calls it. `pvs` is
    /// the host's own cache.
    #[allow(clippy::too_many_arguments)]
    fn add_to_full_pack(
        &self,
        state: &mut EntityState,
        e: u16,
        ent: &EntVars,
        host: &FullPackHost<'_>,
        player: bool,
        pvs: &mut PvsStatus,
        visible: &dyn Fn() -> bool,
    ) -> bool;

    /// Runs the `delta.lst` encoder `encoder` for one entity: `from` is the
    /// baseline and `to` the state being sent. `current_player` is the engine's
    /// ENGINE_CURRENT_PLAYER, the 0-based client index. The encoder records its
    /// field edits in `edits`.
    /// What is sent for an entity that [`Self::add_to_full_pack`] leaves out, when a hook
    /// shows it after all: `state` as that call would fill it, without its tests.
    fn full_pack_state(
        &self,
        state: &mut EntityState,
        e: u16,
        _ent: &EntVars,
        _host: &FullPackHost<'_>,
        _player: bool,
    ) {
        *state = EntityState {
            number: i32::from(e),
            ..EntityState::default()
        };
    }

    fn encode(
        &self,
        encoder: Encoder,
        current_player: u16,
        from: &EntityState,
        to: &EntityState,
        edits: &mut FieldEdits,
    );
}

/// Where a user message goes: the `MSG_*` destinations of the engine's
/// message API.
///
/// The multicast destinations carry their origin, so a multicast written without one cannot be
/// expressed (`PF_MessageBegin_I`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MsgDest {
    /// MSG_BROADCAST: every client's next datagram, unreliable.
    Broadcast,
    /// MSG_ONE: one client's reliable stream. `e` is the player's edict number.
    One(u16),
    /// MSG_ALL: every client's reliable stream.
    All,
    /// MSG_INIT: the sign-on buffer a client that connects later receives.
    Init,
    /// MSG_ONE_UNRELIABLE: one client's next datagram. `e` is the player's edict number.
    OneUnreliable(u16),
    /// MSG_PVS: the unreliable datagram of every client in the PVS of the origin.
    Pvs([f32; 3]),
    /// MSG_PAS: the unreliable datagram of every client in the PAS of the origin.
    Pas([f32; 3]),
    /// MSG_PVS_R: reliable, to the clients in the PAS of the origin. The original sends MSG_PVS_R
    /// with `MSG_FL_PAS` (marked TODO there), and tinyhlds keeps that.
    PvsReliable([f32; 3]),
    /// MSG_PAS_R: reliable, to the clients in the PAS of the origin.
    PasReliable([f32; 3]),
    /// MSG_SPEC: the datagram of every HLTV proxy.
    Spec,
}

/// The arguments of one client event, `event_args_t` as the game gives them. The engine fills
/// `entindex` and `ducking` itself, and sets FEVENT_ORIGIN and FEVENT_ANGLES from a nonzero
/// `origin` and `angles` (EV_Playback).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventArgs {
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub fparam1: f32,
    pub fparam2: f32,
    pub iparam1: i32,
    pub iparam2: i32,
    pub bparam1: i32,
    pub bparam2: i32,
}

/// The `FCVAR_*` flags of a cvar, as the `flags` of `EngineApi::cvar_register`.
pub mod fcvar {
    /// FCVAR_ARCHIVE: saved to vars.rc.
    pub const ARCHIVE: u32 = 1 << 0;
    /// FCVAR_USERINFO: changes the client's info string.
    pub const USERINFO: u32 = 1 << 1;
    /// FCVAR_SERVER: changes are broadcast to the players, and the cvar is in A2S_RULES.
    pub const SERVER: u32 = 1 << 2;
    /// FCVAR_EXTDLL: defined by an external DLL.
    pub const EXTDLL: u32 = 1 << 3;
    /// FCVAR_CLIENTDLL: defined by the client DLL.
    pub const CLIENTDLL: u32 = 1 << 4;
    /// FCVAR_PROTECTED: a server cvar whose value is sent as 1 or 0.
    pub const PROTECTED: u32 = 1 << 5;
    /// FCVAR_SPONLY: clients connected to a multiplayer server cannot set it.
    pub const SPONLY: u32 = 1 << 6;
    /// FCVAR_PRINTABLEONLY: the value keeps only printable text.
    pub const PRINTABLEONLY: u32 = 1 << 7;
    /// FCVAR_UNLOGGED: a change of a FCVAR_SERVER cvar is neither logged nor broadcast.
    pub const UNLOGGED: u32 = 1 << 8;
    /// FCVAR_NOEXTRAWHITEPACE: leading, trailing and unprintable characters are stripped.
    pub const NOEXTRAWHITESPACE: u32 = 1 << 9;
}

/// A registered cvar, by the number `EngineApi::cvar_register` gave it. The number
/// is the cvar's slot in registration order, and it never changes while the server runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CvarHandle(pub u32);

/// The player's blend record, pushed by the game (`SetPlayerBlend`) and read by
/// the engine's trace pose of a client (`SV_StudioPlayerTracePose`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerBlend {
    /// The yaw blend (blend space `s`) for nine-way sequences.
    pub yaw: f32,
    /// The pitch blend (blend space `t`, 0..=255) for nine-way sequences.
    pub pitch: f32,
    /// The gait sequence for the lower body of nine-way sequences.
    pub gaitsequence: i32,
    /// The gait yaw in degrees, which the trace turns the player to instead of
    /// `angles[1]`.
    pub gaityaw: f32,
    /// The frame of the gait sequence. The original's trace does not have it.
    pub gaitframe: f32,
}

/// How the game names a cvar: by name, which is case-insensitive as `Q_stricmp` is,
/// or by the handle a registration gave. A handle read is an index, not a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CvarRef<'a> {
    Name(&'a str),
    Handle(CvarHandle),
}

/// A part of the connect sequence that a plugin can write into a message of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerBlock {
    /// One svc_newusermsg per user message that the clients have not been told yet
    /// (SV_SendUserReg).
    UserReg,
    /// The delta table descriptions (SV_WriteDeltaDescriptionsToClient).
    DeltaDescriptions,
    /// The movevars (SV_WriteMovevarsToClient).
    Movevars,
}

/// Which precache list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrecacheKind {
    Model,
    Sound,
    Generic,
    Event,
}

/// A vector an `add` or a replacement may hold: `new` when every part is finite, else `old`.
pub fn checked_vec(new: [f32; 3], old: [f32; 3]) -> [f32; 3] {
    if new.iter().all(|v| v.is_finite()) {
        new
    } else {
        old
    }
}

/// The corners of a box after an edit: the new pair when it is finite and no minimum is above its
/// maximum, else the pair it replaces.
pub fn checked_box(new: ([f32; 3], [f32; 3]), old: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    let fine = (0..3).all(|k| new.0[k].is_finite() && new.1[k].is_finite() && new.0[k] <= new.1[k]);
    if fine {
        new
    } else {
        old
    }
}

/// What one packet says of one object to one player, after [`GameView::add_to_full_pack`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Packed {
    /// Whether the object is in the packet.
    pub shown: bool,
    /// What is sent for it; not read when `shown` is false.
    pub state: EntityState,
}

/// A navigation file made by [`EngineApi::begin_nav_file`]. Dropping one abandons the save.
pub trait NavFile {
    /// Writes the completed navigation data and installs it for the running map.
    fn finish(self: Box<Self>, data: &[u8]) -> std::io::Result<()>;
}

/// The engine calls a game DLL makes, the `g_engfuncs` table of the original engine. The game gets
/// it as `eng` in every hooked `GameDll` call. Object-safe, so one call site works on the map-load
/// state and on the sign-on state.
///
/// Precache calls dispatch through the `Engine` hook chain, so plugins see
/// them. Edict numbers are the engine's: `0` is the world and players are
/// `1..=max_clients`.
const FL_ONGROUND: u32 = 1 << 9;

/// The work of [`EngineApi::drop_to_floor`].
pub fn drop_to_floor<E: EngineApi + ?Sized>(eng: &mut E, ent: u16) -> i32 {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return 0;
    };
    let end = [origin[0], origin[1], origin[2] - 256.0];
    let tr = eng.trace_monster_hull(ent, origin, end, 0, Some(ent));
    if tr.all_solid {
        return -1;
    }
    if tr.fraction == 1.0 {
        return 0;
    }
    eng.set_origin(ent, tr.end_pos);
    if let Some(v) = eng.ent_mut(ent) {
        v.flags |= FL_ONGROUND;
        v.groundentity = Some(tr.hit);
    }
    1
}

/// Who a client is, as far as the server knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    /// The kind of client, as `identity.toml` names it.
    pub kind: &'static str,
    pub protocol: u8,
    /// Steam approved the id that the client has.
    pub confirmed: bool,
    /// Whether admin rights given to this id may count.
    pub admin_by_id: bool,
}

/// The engine calls that [`EngineApi::is_plain`] knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostCall {
    TraceLine,
    PointContents,
    Near,
    /// A message of this number.
    Message(u8),
}

pub trait EngineApi {
    /// The value of a `localinfo` key, empty without one.
    fn localinfo_value(&self, _key: &str) -> String {
        String::new()
    }
    /// Whether a plugin may precache `name` now: the map loads, the file is there and the
    /// list of its kind has room. The error says which is not so.
    fn precache_check(&self, _kind: PrecacheKind, _name: &str) -> Result<(), String> {
        Err("precaching is possible only while the map loads".to_string())
    }
    /// The server's `usercmd_t` delta table, for [`MsgWriter::usercmd`] and
    /// [`MsgReader::usercmd`]. None before the delta tables are there.
    ///
    /// [`MsgWriter::usercmd`]: crate::msg::MsgWriter::usercmd
    /// [`MsgReader::usercmd`]: crate::msg::MsgReader::usercmd
    fn usercmd_delta(&self) -> Option<&Delta> {
        None
    }
    /// The game's values that plugins read, and write before the queued write runs
    /// ([`gamedata`](crate::gamedata)). None where no server runs.
    fn plugin_data(&self) -> Option<&crate::gamedata::Snapshot> {
        None
    }
    fn plugin_data_mut(&mut self) -> Option<&mut crate::gamedata::Snapshot> {
        None
    }
    /// The bytes that the server sends a client for `block`.
    fn server_block(&self, _block: ServerBlock) -> Option<Vec<u8>> {
        None
    }
    /// Runs one of the calls of [`Action`](crate::actions::Action) that only the engine can
    /// do. Where no server runs, as while a map loads, it is an error.
    fn engine_call(
        &mut self,
        _call: &crate::actions::Action,
    ) -> Result<crate::actions::Reply, String> {
        Err("the server cannot do this now".to_string())
    }
    /// NET_SendPacket: `data` goes to `to`, client or not, after the queued actions of the
    /// tick. At most 4037 bytes. For native plugins only: it is no action, so that a
    /// Lua plugin cannot send to an arbitrary address.
    fn send_packet(&mut self, _to: SocketAddrV4, _data: &[u8]) -> Result<(), String> {
        Err("the server cannot do this now".to_string())
    }
    /// SV_RejectConnection: sends `to` the refusal with `text`, as `send_packet` sends.
    fn reject_connection(&mut self, _to: SocketAddrV4, _text: &str) -> Result<(), String> {
        Err("the server cannot do this now".to_string())
    }
    /// SV_GetChallenge: the challenge of the address. None where no server runs.
    fn get_challenge(&self, _ip: Ipv4Addr) -> Option<i32> {
        None
    }
    /// `realtime` and `host_frametime`, in seconds.
    fn real_time(&self) -> f64 {
        0.0
    }
    fn host_frame_time(&self) -> f64 {
        0.0
    }
    /// `gpGlobals->time`, in seconds.
    fn time(&self) -> f32;
    /// pfnTime: the wall clock (Sys_FloatTime), in seconds from any start. Unlike
    /// [`Self::real_time`], which is the host clock of the frame, it moves while a frame runs.
    /// Only the learning of a map reads it.
    fn float_time(&self) -> f32 {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f32()
    }
    /// Creates a navigation file for the running map. The game does not choose a path, so it
    /// cannot write any other file. Dropping the returned file leaves the old navigation file.
    fn begin_nav_file(&mut self) -> std::io::Result<Box<dyn NavFile>> {
        Err(std::io::Error::other(
            "navigation-file saving is unavailable",
        ))
    }
    /// Increments `gpGlobals->force_retouch`, the number of frames in which every edict
    /// relinks and touches overlapping entities. Engines without a running frame drop it.
    fn increment_force_retouch(&mut self) {}
    /// `gpGlobals->v_forward`, the forward vector the last `pfnMakeVectors` call left.
    /// It is zero before the engine has made vectors.
    fn v_forward(&self) -> [f32; 3];
    /// `gpGlobals->frametime`, in seconds: the host frame's, or the msec of the command being run
    /// (SV_RunCmd). Zero where no frame runs.
    fn frametime(&self) -> f32 {
        0.0
    }
    /// Whether `+maxfps` asks for 500 frames a second or more, where a frame has no time for
    /// the work of all bots.
    fn is_high_rate(&self) -> bool {
        false
    }
    /// `pfnNumberOfEntities` and `gpGlobals->maxEntities`: the edicts in use, and the most there
    /// can be. An engine that does not count has room for all.
    fn entity_count(&self) -> (usize, usize) {
        (0, usize::MAX)
    }
    /// `pfnCreateFakeClient`: a client with no connection in the first free slot, named after
    /// the engine's name rules. The answer is its edict, or None when the server is full or
    /// this engine has no clients.
    fn create_fake_client(&mut self, name: &str) -> Option<u16> {
        let _ = name;
        None
    }
    /// The last command the client sent, None before the first one.
    fn last_user_cmd(&self, client: u16) -> Option<PlayerCmd> {
        let _ = client;
        None
    }
    /// `gpGlobals->maxClients`, the player slot count.
    fn max_clients(&self) -> u16;
    /// The entvars of edict `e`. None for a free slot or a number past `num_edicts`.
    fn ent(&self, e: u16) -> Option<&EntVars>;
    /// Mutable entvars of edict `e`. None for a free slot or a number past `num_edicts`.
    fn ent_mut(&mut self, e: u16) -> Option<&mut EntVars>;
    /// The entvars at `e`, including a freed slot that has not been reused. This is for game
    /// pointers that the original dereferences after ED_Free; a reused slot naturally exposes its
    /// new entvars. None only for a number past `num_edicts`. An engine that keeps no freed entvars
    /// sees only live slots.
    fn ent_or_stale(&self, e: u16) -> Option<&EntVars> {
        self.ent(e)
    }
    /// Mutable `ent_or_stale`. The original can clear a field through such a stale pointer.
    fn ent_or_stale_mut(&mut self, e: u16) -> Option<&mut EntVars> {
        self.ent_mut(e)
    }
    /// The serial of edict `e`, which a free bumps. None for a free slot.
    fn serial(&self, e: u16) -> Option<u32>;
    /// `pfnCreateEntity`: allocates an edict (ED_Alloc). None when none is left.
    fn create_entity(&mut self) -> Option<u16>;
    /// GetEntityInit: the class whose constructor makes `classname`, where `found` says that
    /// the game has one. A plugin can change the answer.
    fn entity_init<'a>(&mut self, classname: &'a str, found: bool) -> Option<Cow<'a, str>> {
        found.then_some(Cow::Borrowed(classname))
    }
    /// `pfnRemoveEntity`: frees an edict (ED_Free).
    fn remove_entity(&mut self, e: u16);
    /// `pfnFindEntityByString` (PF_find_Shared). The first in-use edict after `start` (edict 0 when
    /// None) whose `field` equals `value`, compared case-sensitively. An unset (empty) field never
    /// matches. None when no edict matches: the original returns the world, which FNullEnt reads as
    /// none.
    fn find_entity_by_string(
        &mut self,
        start: Option<u16>,
        field: EntField,
        value: &str,
    ) -> Option<u16>;
    /// `pfnFindEntityInSphere` (PF_Find_Entity_In_Sphere). The first in-use edict after `start`
    /// (edict 0 when None) whose absolute box is within `radius` of `org`: the squared distance
    /// from `org` to the box is at most radius squared. None where the original returns the world.
    fn find_entity_in_sphere(
        &mut self,
        start: Option<u16>,
        org: [f32; 3],
        radius: f32,
    ) -> Option<u16>;
    /// `pfnPrecacheModel`, through the `Engine` hook chain. See `precache_index`.
    fn precache_model(&mut self, name: &str) -> u32;
    /// `pfnPrecacheSound`, through the `Engine` hook chain.
    fn precache_sound(&mut self, name: &str) -> u32;
    /// `pfnPrecacheGeneric`, through the `Engine` hook chain.
    fn precache_generic(&mut self, name: &str) -> u32;
    /// `pfnPrecacheEvent` (EV_Precache): the event script `name`, of file type `kind` (the original
    /// supports only 1). Returns its event index, 0 on a refused call. Through the `Engine` hook
    /// chain.
    fn precache_event(&mut self, kind: i32, name: &str) -> u16;
    /// `pfnSetModel` (PF_setmodel_I): sets `model` and `modelindex` of `e`.
    fn set_model(&mut self, e: u16, name: &str);
    /// `MODEL_INDEX` (SV_ModelIndex): the precache index of `name`, 0 when it was not precached.
    fn model_index(&mut self, name: &str) -> i32;
    /// `pfnSetSize` (PF_setsize_I): sets the hull of `e`, and links it.
    fn set_size(&mut self, e: u16, min: [f32; 3], max: [f32; 3]);
    /// The `SetObjectCollisionBox` of the game's class for `e`: from its next link on, the absolute
    /// box of `e` is this one around its origin, not the one of mins and maxs.
    fn set_object_box(&mut self, e: u16, min: [f32; 3], max: [f32; 3]);
    /// `pfnSetOrigin` (PF_setorigin_I): sets the origin of `e`, and links it.
    fn set_origin(&mut self, e: u16, org: [f32; 3]);
    /// a point trace from `start` to `end`. `skip` is `pentToSkip`; `no_monsters` is `fNoMonsters`.
    /// The trace globals (`gGlobalVariables.trace_*`) as SV_SetGlobalTrace leaves them before a
    /// touch.
    fn global_trace(&self) -> TraceResult;
    /// Sets the trace globals (SV_SetGlobalTrace).
    fn set_global_trace(&mut self, trace: TraceResult);
    /// Sets the engine's group mask and group operation for subsequent collision and
    /// multicast filtering.
    fn set_group_mask(&mut self, mask: i32, op: i32) {
        let _ = (mask, op);
    }
    /// The players in the game whose values [`EngineApi::plugin_data`] has now, one bit for each
    /// entity number. None when the engine does not note them.
    fn seated(&self) -> Option<u64> {
        None
    }
    /// Writes the numbers of the players that `ask` wants, in order. Returns how many.
    fn players(
        &self,
        ask: &crate::gamedata::Players,
        out: &mut [u8; crate::gamedata::MAX_CLIENTS],
    ) -> usize {
        crate::gamedata::players(self, ask, out)
    }
    /// Whether `call` reaches the engine with no plugin hook on the way. A caller that a
    /// handler must not run under asks this first; false when not known.
    fn is_plain(&self, call: HostCall) -> bool {
        let _ = call;
        false
    }
    /// The bytes of [`EngineApi::info_key_value`], without a copy. None when a plugin hook
    /// or that call must answer.
    fn info_bytes(&self, client: u16, key: &[u8]) -> Option<&[u8]> {
        let _ = (client, key);
        None
    }
    /// Every entity that [`EngineApi::find_entity_in_sphere`] finds after `start`.
    fn entities_in_sphere(&mut self, start: u16, org: [f32; 3], radius: f32) -> Vec<u16> {
        let mut out = Vec::new();
        let mut at = start;
        while let Some(e) = self.find_entity_in_sphere(Some(at), org, radius) {
            out.push(e);
            at = e;
        }
        out
    }
    fn trace_line(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult;
    /// the box of hull `hull` (0..=3) from
    /// gHullMins and gHullMaxs. An out-of-range hull is hull 0.
    fn trace_hull(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        hull: i32,
        ignore: Option<u16>,
    ) -> TraceResult;
    /// The box of hull `hull` (0..=3) against edict `ent` alone. A brush model counts as solid
    /// for it, whatever the solid of the edict is. An out-of-range hull is hull 0.
    fn trace_model(&mut self, start: [f32; 3], end: [f32; 3], hull: i32, ent: u16) -> TraceResult;
    /// SV_Move with the box of edict `ent` (its `mins` and `maxs`), clipped by the
    /// monster clip brushes when `ent` has FL_MONSTERCLIP. `flags` and `ignore` are as in
    /// `trace_line`.
    fn trace_monster_hull(
        &mut self,
        ent: u16,
        start: [f32; 3],
        end: [f32; 3],
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult;
    /// the CONTENTS_* value at `p`.
    fn point_contents(&mut self, p: [f32; 3]) -> i32;
    /// `pfnCVarRegister`: Cvar_RegisterVariable of `name` with default string `default` and
    /// `FCVAR_*` `flags`. A name already registered keeps its first cvar, and the handle is that
    /// cvar's.
    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarHandle;
    /// `CVarGetFloat`: the float value of `var`. An unknown name reads 0.
    fn cvar_get_float(&self, var: CvarRef<'_>) -> f32;
    /// `CVarGetString`: the string value of `var`. An unknown name reads "".
    fn cvar_get_string(&self, var: CvarRef<'_>) -> &str;
    /// `CVarSetFloat`: Cvar_SetValue of `var`. An unknown name is a no-op.
    fn cvar_set_float(&mut self, var: CvarRef<'_>, value: f32);
    /// `CVarSetString`: Cvar_Set of `var`, with the side effects of Cvar_DirectSet. An unknown name
    /// is a no-op.
    fn cvar_set_string(&mut self, var: CvarRef<'_>, value: &str);
    /// A DLL's own write to the `value` of its cvar (`cvar_t::value`): the string stays, and
    /// nobody is told.
    fn cvar_write_value(&mut self, var: CvarRef<'_>, value: f32) {
        let _ = (var, value);
    }
    /// The `FCVAR_*` flags of `var`, or None for no such cvar.
    fn cvar_flags(&self, var: CvarRef<'_>) -> Option<u32> {
        let _ = var;
        None
    }
    /// Gives `var` new `FCVAR_*` flags.
    fn cvar_set_flags(&mut self, var: CvarRef<'_>, flags: u32) {
        let _ = (var, flags);
    }
    /// The least and the most value of `var`.
    fn cvar_bounds(&self, var: CvarRef<'_>) -> (Option<f32>, Option<f32>) {
        let _ = var;
        (None, None)
    }
    /// Holds `var` between `min` and `max` from now on, whoever sets it.
    fn cvar_set_bounds(&mut self, var: CvarRef<'_>, min: Option<f32>, max: Option<f32>) {
        let _ = (var, min, max);
    }
    /// Asks the game of the client in edict `ent` for its cvar `name`. The answer comes
    /// from [`EngineApi::take_cvar_answers`] with the number given here. None when `ent` is
    /// no client that can answer or too many questions are open.
    fn query_cvar(&mut self, ent: u16, name: &str) -> Option<i32> {
        let _ = (ent, name);
        None
    }
    /// The answers that came since the last call: the question's number and the value, which
    /// is text of the client.
    fn take_cvar_answers(&mut self) -> Vec<(i32, String)> {
        Vec::new()
    }
    /// Gives the game `line` as a command the client in edict `ent` typed, at the next point
    /// where queued calls run. False when `ent` is no client or too many wait.
    fn fake_command(&mut self, ent: u16, line: &str) -> bool {
        let _ = (ent, line);
        false
    }
    /// The network address of the client in edict `ent`. None for a fake client.
    fn player_address(&self, ent: u16) -> Option<std::net::SocketAddrV4> {
        let _ = ent;
        None
    }
    /// `gpGlobals->cdAudioTrack`, which the worldspawn `sounds` key sets. The sign-on
    /// stream sends it twice in `svc_cdtrack`.
    fn set_cd_audio_track(&mut self, track: i32) {
        let _ = track;
    }
    /// `LOAD_FILE_FOR_ME`, which is `COM_LoadFileForMe` (the original engine): the bytes of the
    /// game file `rel` (a `/`-separated path under the game folder), or None when it is missing.
    fn load_file(&self, rel: &str) -> Option<Vec<u8>>;
    /// `pfnRegUserMsg`: the id of a user message. A registered name gives its
    /// id. A new name takes the next id. When the map already runs, the clients learn it
    /// before the next user message that they know, or at the end of the frame. A message with
    /// the id that is sent before that is dropped.
    fn reg_user_msg(&mut self, name: &str, size: i8) -> u8;
    /// `MESSAGE_BEGIN`, the `WRITE_*` calls and `MESSAGE_END` in one call.
    /// `kind` is the message id and `body` its bytes after the id. A user
    /// message of size -1 gets its length byte. See the routing rules on
    /// `MsgDest`.
    fn message(&mut self, dest: MsgDest, kind: u8, body: &[u8]);
    /// The command of `ent` whose CmdStart is running; a change to it is what the move
    /// runs on. None at any other time.
    fn running_cmd(&mut self, ent: u16) -> Option<&mut PlayerCmd> {
        let _ = ent;
        None
    }
    /// The listeners to messages and log lines; None in an engine that has none.
    fn taps(&self) -> Option<std::sync::Arc<crate::tap::Taps>> {
        None
    }
    /// The user messages that are registered: id, name and size (-1 is variable).
    fn user_msg_list(&self) -> Vec<(u8, String, i8)> {
        Vec::new()
    }
    /// The entry of [`Self::user_msg_list`] that `wanted` picks.
    fn find_user_msg(&self, wanted: &dyn Fn(u8, &str) -> bool) -> Option<(u8, String, i8)> {
        let mut all = self.user_msg_list().into_iter();
        all.find(|(id, name, _)| wanted(*id, name))
    }
    /// `PF_setview_I` (the original engine): the view entity `view` for client `client`, sent as
    /// svc_setview on the client's reliable stream.
    fn set_view(&mut self, client: u16, view: u16) {
        const SVC_SETVIEW: u8 = 5;
        self.message(MsgDest::One(client), SVC_SETVIEW, &view.to_le_bytes());
    }
    /// `pfnVoice_SetClientListening` (the original engine): whether the client `receiver` gets the
    /// voice of the client `sender`. Nothing for an entity that is no client.
    fn set_client_listening(&mut self, receiver: u16, sender: u16, listen: bool) {
        let _ = (receiver, sender, listen);
    }
    /// The ping in milliseconds, the loss in percent and the seconds since the connect of
    /// the client in `ent`. None for an entity that is no client.
    fn client_stats(&self, ent: u16) -> Option<(u16, u8, f64)> {
        let _ = ent;
        None
    }
    /// Who the client in `ent` is. None for a bot and for an entity that is no client.
    fn client_identity(&self, ent: u16) -> Option<ClientIdentity> {
        let _ = ent;
        None
    }
    /// Holds whether `receiver` hears `sender`, over what the game sets; None gives it
    /// back to the game, from its next update.
    fn set_listen_override(&mut self, receiver: u16, sender: u16, listen: Option<bool>) {
        let _ = (receiver, sender, listen);
    }
    /// `PF_sound_I` (the original engine): the `sound` call of the game DLL, a sound from entity
    /// `e` on `channel`. Arguments out of the engine's range are refused without a message, as the
    /// original refuses them with `Sys_Error`.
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
    );
    /// `PF_ambientsound_I`: a static ambient sound at `pos`, sent to the signon when `flags` has
    /// `SND_FL_SPAWNING` and to every client otherwise.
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
    );
    /// `PF_lightstyle_I`: sets the pattern of light `style` and, once the server is active, sends
    /// it to each spawned client. A style past MAX_LIGHTSTYLES (64) is ignored; the original writes
    /// past the array there, so tinyhlds refuses it.
    fn light_style(&mut self, style: u8, pattern: &str);
    /// `PF_DecalIndex`: the index of the decal named `name`, compared without case, or -1 when no
    /// decal has that name.
    fn decal_index(&mut self, name: &str) -> i32;
    /// `pfnStaticDecal` (PF_StaticDecal): writes a TE_BSPDECAL temp entity to the sign-on buffer so
    /// every client gets the decal at spawn. `entity` 0 is the world and then `model_index` is not
    /// sent.
    fn static_decal(&mut self, origin: [f32; 3], decal_index: i32, entity: u16, model_index: i32);
    /// ModelFrames: the frame count of model `model_index`, a sprite's frames or a studio model's
    /// body variations. A brush model, a bad index or a model that did not load reads 1.
    fn model_frames(&mut self, model_index: i32) -> i32;
    /// `pfnPlaybackEvent` (EV_Playback): plays the precached event `index` to the clients `flags`
    /// (FEV_*) selects. `invoker` is the edict that plays it, or None for no edict (the original's
    /// NULL pInvoker). The event is queued on each client, or sent reliably, as the original does.
    fn playback_event(
        &mut self,
        flags: i32,
        invoker: Option<u16>,
        index: u16,
        delay: f32,
        args: EventArgs,
    );
    /// `pfnRandomLong`: a random integer in `lo..=hi` (RandomLong). Returns `lo` when the range is
    /// empty or too wide.
    fn random_long(&mut self, lo: i32, hi: i32) -> i32;
    /// `pfnRandomFloat`: a random float in `[lo, hi)` (RandomFloat). The C function returns on the
    /// x87 stack, so the number is not rounded to a float yet. Round it (`as f32`) exactly where
    /// the game stores it.
    fn random_float(&mut self, lo: f32, hi: f32) -> f64;
    /// `pfnTraceTexture` (PF_TraceTexture): the texture name of the surface the segment `v1`..`v2`
    /// hits on brush entity `ent`, through its hull and rotation. None for a studio or missing
    /// model.
    fn trace_texture(
        &mut self,
        ent: u16,
        v1: [f32; 3],
        v2: [f32; 3],
    ) -> Option<std::sync::Arc<str>> {
        let _ = (ent, v1, v2);
        None
    }
    /// `pfnCanSkipPlayer` (PF_CanSkipPlayer): true when client `ent` set `lw` (cl_lw) in its
    /// userinfo, so the engine may skip its weapon data. Non-clients answer false.
    fn can_skip_player(&mut self, ent: u16) -> bool {
        let _ = ent;
        false
    }
    /// `pfnForceUnmodified` (PF_ForceUnmodified): adds `name` to the per-map consistency list, with
    /// the bounds `mins` and `maxs` for a model.
    fn force_unmodified(&mut self, kind: ForceType, mins: [f32; 3], maxs: [f32; 3], name: &str) {
        let _ = (kind, mins, maxs, name);
    }
    /// Stores the blend record of client `ent`, which later traces pose it with.
    fn set_player_blend(&mut self, ent: u16, blend: PlayerBlend) {
        let _ = (ent, blend);
    }
    /// The studio model in precache slot `model_index`, parsed once per map, or
    /// None for a slot that is not a loaded studio model.
    fn studio_model(&self, model_index: u16) -> Option<std::sync::Arc<gs_studio::Model>> {
        let _ = model_index;
        None
    }
    /// `text` is sent to client `client` as svc_stufftext on its reliable stream, so the client
    /// runs it. A `client` outside `1..=max_clients`, or a `text` that is not ValidCmd (non-empty
    /// and ending in `\n` or `;`), writes nothing. A fake client gets nothing
    /// (Host_ClientCommands).
    fn stuff_cmd(&mut self, client: u16, text: &str) {
        let _ = (client, text);
    }
    /// A `text` that is ValidCmd joins the server's command buffer (Cbuf_AddText); one that is not
    /// is dropped. The buffer runs in the next host frame's console pass, the one the server loop
    /// runs (the original's next Cbuf_Execute).
    fn server_command(&mut self, text: &str) {
        let _ = text;
    }
    /// ADD_SERVER_COMMAND: `name` is a command of the game, which `GameDll::console_command`
    /// runs. The Tab key and `cmdlist` then know it. The game adds its commands while it starts
    /// up and while a map loads; at any other time the engine does nothing.
    fn add_server_command(&mut self, name: &str) {
        let _ = name;
    }
    /// SERVER_EXECUTE (Cbuf_Execute): runs the server's command buffer now. The game calls it
    /// while it starts up, while a map loads and when a vote has passed. A vote's buffer runs
    /// after the packets of the client that cast it. At any other time the engine does nothing,
    /// and the buffer runs in the next host frame's console pass.
    fn server_execute(&mut self) {}
    /// SERVER_PRINT (Con_Printf): `text` goes to the server console, or to the rcon reply when
    /// an rcon command is running. A text of `gs_proto::text` gives its bytes.
    fn server_print(&mut self, text: &str) {
        let _ = text;
    }
    /// END_SECTION (`pfnEndSection`): the game ends the part of the game that the server
    /// runs, named by the `section` of a trigger_endsection.
    fn end_section(&mut self, section: &str) {
        let _ = section;
    }
    /// (CHANGE_LEVEL). `s1` is the map and `s2` the start spot, None for a plain change. The engine queues `changelevel <s1>` once per spawn
    /// count, so a second call in the same spawn count queues nothing.
    fn change_level(&mut self, s1: &str, s2: Option<&str>);
    /// `gpGlobals->mapname`: the current map without its path or extension. An engine with no
    /// map answers "".
    fn map_name(&self) -> &str {
        ""
    }
    /// IS_MAP_VALID (`pfnIsMapValid`): whether the map `name` can be loaded. An engine with no
    /// map files answers false.
    fn is_map_valid(&mut self, name: &str) -> bool {
        let _ = name;
        false
    }
    /// The userid of the client in edict `ent`, or -1 when `ent` is not a connected client.
    fn player_userid(&self, ent: u16) -> i32 {
        let _ = ent;
        -1
    }
    /// The auth id of the client in edict `ent` (GETPLAYERAUTHID): "" while the server is not
    /// active or when no client holds the edict, "BOT" for a fake client, "HLTV" for a proxy, else
    /// SV_GetClientIDString, which is UNKNOWN for a slot no client has held since it was cleared.
    fn player_auth_id(&mut self, ent: u16) -> String {
        let _ = ent;
        String::new()
    }
    /// The value of `key` in the userinfo of client edict `client` (GetInfoKeyBuffer), or "" when
    /// the key is not set or `client` is not a client.
    fn info_key_value(&mut self, client: u16, key: &str) -> String {
        let _ = (client, key);
        String::new()
    }
    /// The game's ALERT with its text already formatted. `Logged` goes to the server log
    /// when there is more than one player slot; the others print to the console when
    /// `developer` is set. Engines without a console drop it. The text is bytes, so a
    /// player name that is not UTF-8 reaches the log as it is.
    fn alert_message(&mut self, atype: AlertType, text: &[u8]) {
        let _ = (atype, text);
    }
    /// DROP_TO_FLOOR: a trace 256 units down with the object's own box. -1 when it starts in
    /// a solid, 0 with no floor, which leaves it, and 1 when it now stands on the floor.
    fn drop_to_floor(&mut self, ent: u16) -> i32 {
        drop_to_floor(self, ent)
    }
    /// WALK_MOVE: one step of `dist` towards `yaw`, up and down stairs and not off a ledge,
    /// or straight for one that flies or swims. `mode` is 1 to test against the world only,
    /// 2 to move without a link, and any other to move. False when the step is not taken.
    /// The triggers it touches go to `touched` as (trigger, entity), in order, and the
    /// caller runs the game's Touch for each.
    fn walk_move(
        &mut self,
        ent: u16,
        yaw: f32,
        dist: f32,
        mode: i32,
        touched: &mut Vec<(u16, u16)>,
    ) -> bool {
        let _ = (ent, yaw, dist, mode, touched);
        false
    }
    /// MOVE_TO_ORIGIN: one step of `dist` towards `goal`, along the entity's `ideal_yaw` and
    /// else another way, or with `strafe` straight at it. True when a step is taken.
    /// `touched` is as in `walk_move`.
    fn move_to_origin(
        &mut self,
        ent: u16,
        goal: [f32; 3],
        dist: f32,
        strafe: bool,
        touched: &mut Vec<(u16, u16)>,
    ) -> bool {
        let _ = (ent, goal, dist, strafe, touched);
        false
    }
    /// SV_CheckBottom: whether all of the object's box stands on the ground or a step.
    fn check_bottom(&mut self, ent: u16) -> bool {
        let _ = ent;
        false
    }
    /// Says whether the objects `a` and `b` stop each other. False when no more pairs fit.
    fn set_collide(&mut self, a: u16, b: u16, collide: bool) -> bool {
        let _ = (a, b, collide);
        false
    }
    /// Where bone `bone` of the object's model is in the world.
    fn bone_position(&self, ent: u16, bone: usize) -> Option<[f32; 3]> {
        let _ = (ent, bone);
        None
    }
    /// Where attachment `index` of the object's model is in the world.
    fn attachment(&self, ent: u16, index: usize) -> Option<[f32; 3]> {
        let _ = (ent, index);
        None
    }
    /// The objects in the potentially visible set of the object's eyes.
    fn entities_in_pvs(&self, ent: u16) -> Vec<u16> {
        let _ = ent;
        Vec::new()
    }
    /// FIND_CLIENT_IN_PVS: the client the engine checks this frame when it is in the PVS of
    /// `ent`'s eye, else None (the engine's world edict).
    fn find_client_in_pvs(&mut self, ent: u16) -> Option<u16> {
        let _ = ent;
        None
    }
    /// SET_KEY_VALUE on the world's info buffer: sets `key` in the serverinfo, which each
    /// client gets as it joins. A `*` key is refused.
    fn set_serverinfo(&mut self, key: &str, value: &str) {
        let _ = (key, value);
    }
    /// Sets `key` to `value` as a star key in the userinfo of client edict `client`, when the
    /// value differs and `client` is a client. The change is sent by the next
    /// svc_updateuserinfo pass.
    fn set_client_key_value(&mut self, client: u16, key: &str, value: &str) {
        let _ = (client, key, value);
    }
    /// Sets `key` to `value` in the physinfo of client edict `client` (Info_SetValueForKey).
    /// A drop and a changelevel clear the physinfo.
    fn set_physics_key_value(&mut self, client: u16, key: &str, value: &str) {
        let _ = (client, key, value);
    }
    /// The physinfo of client edict `client`, empty when `client` is not a client.
    fn physics_info_string(&mut self, client: u16) -> PhysInfo {
        let _ = client;
        PhysInfo::default()
    }

    /// PM_FindTextureType: the material of a texture name, which the engine found to be
    /// `found`.
    fn find_texture_type(&mut self, _name: &[u8], found: u8) -> u8 {
        found
    }

    /// pfnSetClientMaxspeed: the fastest a player may run.
    fn set_client_maxspeed(&mut self, ent: u16, speed: f32) {
        if ent < 1 || ent > self.max_clients() {
            self.server_print("tried to PF_SetClientMaxspeed a non-client\n");
        }
        if let Some(v) = self.ent_mut(ent) {
            v.maxspeed = speed;
        }
    }
}

/// The kind of a `pfnAlertMessage` (ALERT) call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertType {
    /// `at_notice`: printed with `NOTE:  ` in front, with developer on.
    Notice,
    /// `at_console`: printed as is, with developer on.
    Console,
    /// `at_aiconsole`: printed as is, with developer 2 or more.
    AiConsole,
    /// `at_warning`: printed with `WARNING:  ` in front, with developer on.
    Warning,
    /// `at_error`: printed with `ERROR:  ` in front, with developer on.
    Error,
    /// `at_logged`: the server log line (UTIL_LogPrintf), in a multiplayer game.
    Logged,
}

/// `FORCE_TYPE`, the check a `pfnForceUnmodified` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceType {
    /// force_exactfile: the file on the client must exactly match the server's.
    ExactFile,
    /// force_model_samebounds: the model's geometry must fit the same bbox.
    ModelSameBounds,
    /// force_model_specifybounds: the model's geometry must fit the bbox given.
    ModelSpecifyBounds,
    /// force_model_specifybounds_if_avail: as ModelSpecifyBounds, for Steam models only.
    ModelSpecifyBoundsIfAvail,
}

/// `PlayerMovementVersion`: the version of the movement code a client asks for, its major, minor
/// and patch numbers in one ordered value. 0.0.0 until it asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct MovementVersion(u32);

impl MovementVersion {
    /// Major, minor and patch as one number.
    pub fn number(self) -> u32 {
        self.0
    }

    /// PM_VERSION, the newest version this server knows: 1.0.0.
    pub const SERVER: Self = Self(1 << 16);
    pub const SERVER_TEXT: &str = "1.0";

    /// PlayerMovementVersion::Set, a sscanf of `%hhu.%hhu.%hhu`: each number is read up to its last
    /// digit and kept as a byte, and the first one that is missing ends the version.
    pub fn parse(text: &str) -> Self {
        let mut version = [0u8; 3];
        let mut rest = text;
        for part in &mut version {
            let digits = rest.trim_start_matches(['+', '-']);
            let end = digits.find(|c: char| !c.is_ascii_digit());
            let (number, tail) = digits.split_at(end.unwrap_or(digits.len()));
            if number.is_empty() || rest.len() - digits.len() > 1 {
                break;
            }
            let value = number.parse().unwrap_or(u32::MAX) as u8;
            *part = if rest.starts_with('-') {
                value.wrapping_neg()
            } else {
                value
            };
            let Some(next) = tail.strip_prefix('.') else {
                break;
            };
            rest = next;
        }
        Self(u32::from_be_bytes([0, version[0], version[1], version[2]]))
    }
}

/// The game's say in a player's movement: its movement cvars, the freeze period and what the player
/// carries. The game hands them over for each command, as the original reads them live.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PmoveSettings {
    pub flymove_method: f32,
    pub stamina_restore_rate: f32,
    pub unduck_method: f32,
    pub freezetime_duck: f32,
    pub freezetime_jump: f32,
    pub jump_height: f32,
    pub autobunnyhopping: f32,
    pub enablebunnyhopping: f32,
    pub longjump_cooldown: f32,
    pub freeze_period: bool,
    pub longjump: bool,
    pub movement_version: MovementVersion,
}

impl Default for PmoveSettings {
    fn default() -> Self {
        Self {
            flymove_method: 0.0,
            stamina_restore_rate: 0.0,
            unduck_method: 0.0,
            freezetime_duck: 1.0,
            freezetime_jump: 1.0,
            jump_height: 45.0,
            autobunnyhopping: 0.0,
            enablebunnyhopping: 0.0,
            longjump_cooldown: 0.0,
            freeze_period: false,
            longjump: false,
            movement_version: MovementVersion::default(),
        }
    }
}

/// The old `DLL_FUNCTIONS`, called by the engine. Every method takes `eng`, the
/// engine calls (`g_engfuncs`), as its first parameter after `&mut self`.
pub trait GameDll: crate::save::SaveGame {
    /// Runs an action a plugin queued ([`crate::actions`]). Not a call of the engine, so
    /// it has no chain.
    fn run_action(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        action: &crate::actions::Action,
    ) -> Result<(), String> {
        let _ = eng;
        Err(format!("this game cannot run {}", action.name()))
    }
    /// The game's movement settings for the player `ent`, asked for at each command. The
    /// default is the one of each cvar.
    fn pmove_settings(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
    ) -> crate::surface::PmoveSettings {
        let _ = (eng, ent);
        crate::surface::PmoveSettings::default()
    }
    /// `pfnInconsistentFile` (reference game): returns the disconnect message when the game elects
    /// to enforce this mismatched file.
    fn inconsistent_file(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        filename: &str,
    ) -> Option<String> {
        let _ = (eng, ent, filename);
        None
    }
    fn client_connect(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        name: &str,
    ) -> bool;
    /// A client command the engine does not answer (`ClientCommand`, the original engine
    /// SV_ParseStringCommand). `true` when the game ran it. `cmd` is the `gs_proto::text` of what
    /// the client sent.
    fn client_command(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        cmd: &str,
    ) -> bool;
    /// A command of the server console the engine does not know: `args` is its name and its
    /// arguments. True when the game registers that command (ADD_SERVER_COMMAND) and ran it.
    fn console_command(&mut self, eng: &mut dyn crate::surface::EngineApi, args: &[&str]) -> bool {
        let _ = (eng, args);
        false
    }
    /// The player state the engine sends in `svc_clientdata` for `ent`, as UpdateClientData fills
    /// it. `send_weapons` is the client's `lw` flag: the weapon-only fields are filled only then.
    fn client_data(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        send_weapons: bool,
    ) -> crate::surface::ClientData;
    /// The weapon slots the engine writes for `ent` after `svc_clientdata`. None when the game
    /// gives none.
    fn get_weapon_data(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
    ) -> Option<crate::surface::WeaponDataSet> {
        let _ = (eng, ent);
        None
    }
    /// The engine's spawn burst calls this for `ent` before it writes anything, as SV_WriteSpawn
    /// calls ClientPutInServer. The game sets the player's entvars through `eng`.
    fn client_put_in_server(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);
    /// Drops the game-private state of `ent` when ED_Free releases an edict, including the
    /// FL_KILLME passes in SV_Physics and SV_PlayerRunThink, and before SV_WriteSpawn reuses a
    /// player edict.
    fn release_entity_private_data(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) {
        let _ = (eng, ent);
    }
    /// The engine's drop calls this for a client that had spawned, before its slot is cleared
    /// (ClientDisconnect, reference game).
    fn client_disconnect(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);
    /// SV_ExtractFromUserinfo calls this with the userinfo after the name rules
    /// (ClientUserInfoChanged, reference game). `info` is the userinfo as text. `Some` is the
    /// userinfo the game leaves in its place, `None` keeps it.
    fn client_user_info_changed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        info: &str,
    ) -> Option<String>;
    fn think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);
    /// pfnStartFrame: the game's start of each server frame, before physics (SV_Physics).
    /// `gpGlobals->time` is the frame's time when it runs.
    fn start_frame(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// The rest of StartFrame, after `start_frame`: the next fake client thinks and gives the
    /// command the engine runs for it (pfnRunPlayerMove). The engine calls this until it
    /// answers None, which ends the game's StartFrame. No plugin hook: the command runs through
    /// the same calls as a player's, which have theirs.
    fn next_player_move(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
    ) -> Option<crate::surface::PlayerCmd> {
        let _ = eng;
        None
    }
    /// The player's PreThink for `ent`, run by the engine's SV_RunCmd before the player move
    /// (SV_PlayerRunPreThink). The game runs CBasePlayer::PreThink.
    fn player_pre_think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);
    /// The player's PostThink for `ent`, run by SV_RunCmd after the player move and the impacts
    /// (pfnPlayerPostThink).
    fn player_post_think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);
    /// CmdStart for `ent`: the start of one usercmd, before its PreThink, with the command's random
    /// `seed` (SV_RunCmd).
    fn cmd_start(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16, seed: u32) {
        let _ = (eng, ent, seed);
    }
    /// CmdEnd for `ent`: the end of one usercmd, after its PostThink (SV_RunCmd).
    fn cmd_end(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) {
        let _ = (eng, ent);
    }
    /// The suicide of client `ent` (pfnClientKill). The engine's `kill` command runs it
    /// (Host_Kill_f) once the client is not already dead.
    fn client_kill(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) {
        let _ = (eng, ent);
    }
    /// The client `ent` has brought a file of his own (pfnPlayerCustomization). `kind` is its
    /// resourcetype_t, and `frames` (nUserData2) the number of pictures of a logo.
    fn player_customization(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        kind: i32,
        frames: i32,
    ) {
        let _ = (eng, ent, kind, frames);
    }
    /// `touched` (a SOLID_TRIGGER edict) touches `other`, which linked with touch (SV_TouchLinks).
    /// The game's Touch gets `self` = touched, `other` = other.
    fn touch(&mut self, eng: &mut dyn crate::surface::EngineApi, touched: u16, other: u16);
    /// `pusher` (a MOVETYPE_PUSH or PUSHSTEP edict) could not move past `other` and the move was
    /// undone (pfnBlocked). `other` is the blocker.
    fn blocked(&mut self, eng: &mut dyn crate::surface::EngineApi, pusher: u16, other: u16);
    /// One `key` `value` pair of an entity, before its spawn.
    fn key_value(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        key: &str,
        value: &str,
    );
    /// Spawns an entity from the keys given so far. `false` frees it.
    fn spawn(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;
    /// The engine calls this for every
    /// player slot and for modeled non-player edicts while activating a map.
    #[allow(clippy::too_many_arguments)]
    fn create_baseline(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: bool,
        eindex: i32,
        ent: &crate::surface::EntVars,
        playermodelindex: i32,
        mins: [f32; 3],
        maxs: [f32; 3],
    ) -> crate::surface::EntityState {
        let _ = (eng, player, eindex, playermodelindex, mins, maxs);
        crate::surface::EntityState {
            origin: ent.origin,
            angles: ent.angles,
            modelindex: i32::from(ent.modelindex),
            movetype: i32::from(ent.movetype),
            solid: i16::from(ent.solid),
            ..EntityState::default()
        }
    }
    /// The game registers its cvars before server.cfg runs. No plugin hook: plugins load after it.
    fn game_init(&mut self, eng: &mut dyn crate::surface::EngineApi) {
        let _ = eng;
    }
    /// The map is active; `max_clients` is the player slot count.
    fn server_activate(&mut self, eng: &mut dyn crate::surface::EngineApi, max_clients: u8);
    /// The map is being left: the game's ServerDeactivate, before the next map loads.
    /// The `pfnServerDeactivate` call.
    fn server_deactivate(&mut self, eng: &mut dyn crate::surface::EngineApi) {
        let _ = eng;
    }
    /// The PVS origin for client `client`, looking through `view` (SetupVisibility). Both are edict
    /// numbers, read through `eng`. `None` for FL_PROXY, which sees everything.
    fn setup_visibility(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        view: u16,
        client: u16,
    ) -> Option<[f32; 3]>;
}

/// The arguments of pfnRunPlayerMove: one command of the fake client `ent`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerCmd {
    pub ent: u16,
    pub viewangles: [f32; 3],
    pub forwardmove: f32,
    pub sidemove: f32,
    pub upmove: f32,
    pub buttons: u16,
    pub impulse: u8,
    pub msec: u8,
}

/// The `TraceResult` a trace returns to the game (PF_traceline_DLL and TraceHull).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TraceResult {
    pub all_solid: bool,
    pub start_solid: bool,
    pub in_open: bool,
    pub in_water: bool,
    pub fraction: f32,
    pub end_pos: [f32; 3],
    pub plane_normal: [f32; 3],
    pub plane_dist: f32,
    /// The edict hit (`pHit`). 0 for the world, and when nothing is hit.
    pub hit: u16,
    pub hitgroup: i32,
}

impl TraceResult {
    /// Puts an edited result back inside what its readers rely on: a finite fraction from 0 to
    /// 1, finite vectors, a hit object for which `live` is true (else the world) and a hit
    /// group from 0 to 7.
    pub fn sanitize(&mut self, live: impl Fn(u16) -> bool) {
        self.fraction = if self.fraction.is_nan() {
            1.0
        } else {
            self.fraction.clamp(0.0, 1.0)
        };
        self.end_pos = checked_vec(self.end_pos, [0.0; 3]);
        self.plane_normal = checked_vec(self.plane_normal, [0.0; 3]);
        if !self.plane_dist.is_finite() {
            self.plane_dist = 0.0;
        }
        if !live(self.hit) {
            self.hit = 0;
        }
        self.hitgroup = self.hitgroup.clamp(0, 7);
    }
}

/// What the movement needs of its host: the engine services of `pmove` for its sounds, and
/// the engine a handler of a `Movement` chain gets.
pub trait PmHost {
    /// `pmove->RandomLong`: the engine's RANDOM_LONG stream on the server.
    fn random_long(&mut self, low: i32, high: i32) -> i32;
    /// `pmove->PM_PlaySound`: a sound from the moving player.
    fn play_sound(
        &mut self,
        channel: i32,
        sample: &'static str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    );
    /// `pmove->PM_TraceTexture`: the name of the texture the segment `start`..`end`
    /// hits on physent `ground`, or None.
    fn trace_texture(
        &self,
        ground: i32,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<std::borrow::Cow<'_, [u8]>>;
    /// The `CHAR_TEX_*` type of the texture `name`, from the game's table.
    fn texture_type(&mut self, name: &[u8]) -> u8;
    /// `iSkipStep`, the wade's step counter all players share.
    fn skip_step(&mut self) -> &mut i32;
    /// The engine, for a plugin's handler. None for a movement run without one.
    fn engine(&mut self) -> Option<&mut dyn EngineApi>;
    /// The edict number of the moving player.
    fn player(&self) -> u16;
}

/// The chains of pm_shared's functions. Like `Combat`, no type implements it: the movement
/// (gs-pm) runs the chains around its own ports. `player` is the moving player's edict
/// number. A handler gets the engine and the call's arguments, not the `pmove` state.
pub trait Movement {
    fn pm_move(&mut self, host: &mut dyn crate::surface::PmHost, player: u16, server: i32);
    fn pm_air_move(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_update_step_sound(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_ladder_move(&mut self, host: &mut dyn crate::surface::PmHost, player: u16, ladder: u16);
    fn pm_water_jump(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_check_water_jump(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_jump(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_duck(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_un_duck(&mut self, host: &mut dyn crate::surface::PmHost, player: u16);
    fn pm_play_step_sound(
        &mut self,
        host: &mut dyn crate::surface::PmHost,
        player: u16,
        step: i32,
        fvol: f32,
    );
    fn pm_air_accelerate(
        &mut self,
        host: &mut dyn crate::surface::PmHost,
        player: u16,
        wishdir: [f32; 3],
        wishspeed: f32,
        accel: f32,
    );
}

/// The player and damage hooks a plugin may run around, the chains the game owns (`CombatHooks` in
/// lib.rs). No type implements `Combat`: the lint and the codegen
/// read this declaration, and the game runs the chains around its own ports. `eng` is the
/// engine calls, as in `GameDll`. The victim, attacker and inflictor are edict numbers.
/// `killed`'s inflictor is `None` for the world (the `kill` of a suicide passes none).
pub trait Combat {
    /// The hit a bullet or a beam makes on `victim` (CBaseEntity::TraceAttack, and its player and
    /// monster ports). `dir` is the shot's direction and `hitgroup` the hit group of the trace and
    /// `end_pos` the point it hit. A handler may change `damage`, `hitgroup` and `end_pos`.
    #[allow(clippy::too_many_arguments)]
    fn trace_attack(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        attacker: u16,
        damage: f32,
        dir: [f32; 3],
        hitgroup: i32,
        bits: i32,
        end_pos: [f32; 3],
    );
    /// The TakeDamage of `victim` (CBasePlayer::TakeDamage, and the other kinds' TakeDamage).
    /// `true` when the victim took the damage. `Supercede(false)` in a pre handler stops it.
    fn take_damage(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        inflictor: u16,
        attacker: u16,
        damage: f32,
        bits: i32,
    ) -> bool;
    /// The Use of the object `ent` (CBaseEntity::Use of its class): a button pressed, a door
    /// or a trigger fired. `use_type` is 0 off, 1 on, 2 set (to `value`) or 3 toggle.
    fn use_entity(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        activator: Option<u16>,
        caller: Option<u16>,
        use_type: i32,
        value: f32,
    );
    /// The death of `victim` (CBaseMonster::Killed and CBasePlayer::Killed, which run through
    /// the same port). `inflictor` is `None` for the world.
    fn killed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        inflictor: Option<u16>,
        attacker: u16,
        gib: i32,
    );
    /// TakeHealth: `false` when nothing was healed.
    fn take_health(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        health: f32,
        bits: i32,
    ) -> bool;
    /// AddPoints: `score` frags for one player.
    fn add_points(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        score: i32,
        allow_negative: bool,
    );
    /// AddPointsToTeam: `score` for every teammate of the player.
    fn add_points_to_team(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        score: i32,
        allow_negative: bool,
    );
    /// AddAccount. `reward` is the RewardType number (2 player reset, 12 into the game).
    fn add_account(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        amount: i32,
        reward: i32,
        track: bool,
    );
    /// Spawn.
    fn player_spawn(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// RoundRespawn.
    fn round_respawn(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// GiveDefaultItems.
    fn give_default_items(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// EntSelectSpawnPoint: the spawn point's edict, 0 (the world) for none.
    fn select_spawn_point(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> u16;
    /// SetSpawnProtection for `seconds`.
    fn set_spawn_protection(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        seconds: f32,
    );
    /// RemoveSpawnProtection.
    fn remove_spawn_protection(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// SetAnimation. `anim` is the PLAYER_ANIM number.
    fn set_animation(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16, anim: i32);
    /// Pain: the sound of a hit on `hitgroup`.
    fn pain(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        hitgroup: i32,
        has_armor: bool,
    );
    /// DeathSound.
    fn death_sound(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// Disappear.
    fn disappear(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// PlayerDeathThink, each frame of a dead player.
    fn player_death_think(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// TakeDamageImpulse: the push of a hit.
    fn take_damage_impulse(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        attacker: u16,
        knockback: f32,
        velocity_modifier: f32,
    );
    /// CheckTimeBasedDamage, each frame of a living player.
    fn check_time_based_damage(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// Blind: the flash state of one player.
    #[allow(clippy::too_many_arguments)]
    fn blind(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        duration: f32,
        hold: f32,
        fade: f32,
        alpha: i32,
    );
    /// PlayerBlind: a flashbang blinds one player.
    #[allow(clippy::too_many_arguments)]
    fn player_blind(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        attacker: Option<u16>,
        fade_time: f32,
        fade_hold: f32,
        alpha: i32,
    );
    /// SetClientUserInfoModel. `model` is empty for none.
    fn set_user_info_model(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        model: &str,
    );
    /// SetClientUserInfoName: `false` when the name is refused.
    fn set_user_info_name(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        name: &str,
    ) -> bool;
    /// MakeVIP.
    fn make_vip(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// MakeBomber: `false` when the player cannot carry the bomb.
    fn make_bomber(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> bool;
    /// GetIntoGame.
    fn get_into_game(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// SwitchTeam.
    fn switch_team(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// CanSwitchTeam. `team` is 1 Terrorists, 2 Counter-Terrorists.
    fn can_switch_team(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        team: i32,
    ) -> bool;
    /// JoiningThink, each frame of a joining player.
    fn joining_think(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// DropIdlePlayer: `reason` is the kick text.
    fn drop_idle_player(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        reason: &str,
    );
    /// HandleMenu_ChooseAppearance.
    fn choose_appearance(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        slot: i32,
    );
    /// HandleMenu_ChooseTeam: `true` when the choice was taken.
    fn choose_team(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        slot: i32,
    ) -> bool;
    /// OnSpawnEquip of a spawn.
    fn spawn_equip(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// ResetMaxSpeed.
    fn reset_max_speed(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// The player's Precache of each Spawn: the geiger and HUD resets.
    fn precache(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// The player's UpdateClientData, each frame.
    fn update_client_data(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// ImpulseCommands: the use key and the impulse.
    fn impulse_commands(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// StartObserver at `position`, looking along `angles`.
    fn start_observer(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        position: [f32; 3],
        angles: [f32; 3],
    );
    /// StartDeathCam.
    fn start_death_cam(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// Observer_IsValidTarget: the player in slot `index`, if `player` may watch it.
    fn observer_is_valid_target(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        index: i32,
        same_team: bool,
    ) -> Option<u16>;
    /// Observer_SetMode.
    fn observer_set_mode(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        mode: i32,
    );
    /// Observer_FindNextPlayer: `name` is the wanted player of `follow`.
    fn observer_find_next_player(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        reverse: bool,
        by_name: bool,
        name: &str,
    );
    /// Observer_Think, each frame of an observer.
    fn observer_think(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// UpdateStatusBar, when its time has come.
    fn update_status_bar(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// GetForceCamera: the camera mode `player` is held to.
    fn get_force_camera(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> i32;
    /// RadiusFlash_TraceLine: one sight line of a flash on `player`, from `start` to `end`, ignoring `inflictor`.
    fn radius_flash_trace_line(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        inflictor: u16,
        attacker: Option<u16>,
        start: [f32; 3],
        end: [f32; 3],
    ) -> crate::surface::TraceResult;
    /// AddPlayerItem of the weapon `item`: whether the player took it.
    fn add_player_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
    ) -> bool;
    /// RemovePlayerItem: whether `item` left its slot list.
    fn remove_player_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
    ) -> bool;
    /// GiveAmmo: the ammo slot, or -1. An empty `name` is none, and a `max` of -1 the carry limit.
    fn give_ammo(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        count: i32,
        name: &str,
        max: i32,
    ) -> i32;
    /// GiveNamedItem: the item's edict.
    fn give_named_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        classname: &str,
    ) -> Option<u16>;
    /// GiveShield.
    fn give_shield(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16, deploy: bool);
    /// HasRestrictItem: `item` is an ItemID and `kind` an ItemRestType (0 buying, 1 touched, 2
    /// equipped). The server restricts nothing.
    fn has_restrict_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: i32,
        kind: i32,
    ) -> bool;
    /// DropPlayerItem of the classname `name`, or of the active item when it is empty: the box.
    fn drop_player_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        name: &str,
    ) -> Option<u16>;
    /// DropShield: the shield thrown.
    fn drop_shield(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        deploy: bool,
    ) -> Option<u16>;
    /// RemoveAllItems.
    fn remove_all_items(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        remove_suit: bool,
    );
    /// CanHavePlayerItem of the weapon `item`.
    fn can_have_player_item(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
    ) -> bool;
    /// DeadPlayerWeapons: a GR_PLR_DROP_GUN code (7 all, 8 active, 9 none, 13 best).
    fn dead_player_weapons(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> i32;
    /// PlayerGotWeapon: the player took the weapon `item`. The server does nothing here.
    fn player_got_weapon(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
    );
    /// FShouldSwitchWeapon: whether the player takes `item` in hand.
    fn should_switch_weapon(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
    ) -> bool;
    /// GetNextBestWeapon: switches away from `current`, and says whether it did.
    fn get_next_best_weapon(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        current: u16,
    ) -> bool;
    /// RemoveGuns of a round restart.
    fn remove_guns(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// GiveC4: the player who got the bomb.
    fn give_c4(&mut self, eng: &mut dyn crate::surface::EngineApi) -> Option<u16>;
    /// BuyGunAmmo: one clip for the weapon `item`.
    fn buy_gun_ammo(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
        blink: bool,
    ) -> bool;
    /// BuyWeaponByWeaponID of a WeaponIdType: the weapon bought.
    fn buy_weapon_by_weapon_id(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        weapon: i32,
    ) -> Option<u16>;
    /// BuyItem of a slot of the equipment menu.
    fn buy_item(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16, slot: i32);
    /// CreateWeaponBox: the box made for the weapon `item`.
    #[allow(clippy::too_many_arguments)]
    fn create_weapon_box(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        owner: Option<u16>,
        model: &str,
        origin: [f32; 3],
        angles: [f32; 3],
        velocity: [f32; 3],
        life: f32,
        pack_ammo: bool,
    ) -> Option<u16>;
    /// CWeaponBox::SetModel.
    fn weaponbox_set_model(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        weaponbox: u16,
        model: &str,
    );
    /// The end of a round (CSGameRules RoundEnd). `win_status` is WINSTATUS_* and `event` the
    /// ScenarioEventEndRound, which picks what ends the round. `true` when the round ended.
    fn round_end(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        win_status: i32,
        event: i32,
        delay: f32,
    ) -> bool;
    /// CheckWinConditions: the check for a side that has won.
    fn check_win_conditions(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// RestartRound: the start of the next round.
    fn restart_round(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// CleanUpMap: the map entities are put back for a new round.
    fn clean_up_map(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// CheckMapConditions: the map is searched for its scenario.
    fn check_map_conditions(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// OnRoundFreezeEnd: the freeze time is over.
    fn on_round_freeze_end(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// Think: the frame of the game rules.
    fn rules_think(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// BalanceTeams: players move to the smaller team.
    fn balance_teams(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// GoToIntermission: the map is over and the scoreboard shows.
    fn go_to_intermission(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// ChangeLevel: the next map of the cycle is loaded.
    fn change_level(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// ServerDeactivate: the map is about to be left.
    fn rules_server_deactivate(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// FlPlayerFallDamage: the damage of the fall `player` lands from.
    fn fplayer_fall_damage(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16) -> f32;
    /// FPlayerCanTakeDamage: whether `attacker` can hurt `player`.
    fn fplayer_can_take_damage(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        attacker: u16,
    ) -> bool;
    /// The PlayerSpawn of the rules, which gives a new life its equipment.
    fn rules_player_spawn(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// FPlayerCanRespawn: whether `player` may spawn now.
    fn fplayer_can_respawn(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16)
        -> bool;
    /// GetPlayerSpawnSpot: picks a spawn point, puts `player` there and fires its target. The
    /// result is the spawn point; `None` when the map has none.
    fn get_player_spawn_spot(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
    ) -> Option<u16>;
    /// ClientUserInfoChanged: the model and the preferences follow the user info `info`.
    fn rules_client_user_info_changed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        info: &str,
    );
    /// The PlayerKilled of the rules: scores, money and the death notice. `killer` 0 is the world.
    fn player_killed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        killer: u16,
        inflictor: Option<u16>,
    );
    /// DeathNotice: finds the weapon and the assister of a kill and reports it.
    fn death_notice(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        killer: u16,
        inflictor: Option<u16>,
    );
    /// SendDeathMessage: the DeathMsg of a kill. `None` is no player.
    #[allow(clippy::too_many_arguments)]
    fn send_death_message(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        killer: Option<u16>,
        victim: u16,
        assister: Option<u16>,
        inflictor: Option<u16>,
        weapon: &str,
        flags: i32,
        rarity: i32,
    );
    /// TeamFull: whether team `team` (1 T, 2 CT) has no spawn point left.
    fn team_full(&mut self, eng: &mut dyn crate::surface::EngineApi, team: i32) -> bool;
    /// TeamStacked: whether a move from `cur_team` to `new_team` unbalances the teams.
    fn team_stacked(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        new_team: i32,
        cur_team: i32,
    ) -> bool;
    /// CanPlayerHearPlayer: whether `listener` gets the voice of `sender`.
    fn can_player_hear_player(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        listener: u16,
        sender: u16,
    ) -> bool;
    /// InternalCommand: a client command of `player`, with its first argument.
    fn internal_command(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        command: &str,
        arg: &str,
    );
    /// InstallGameRules: the game rules of a new map are made.
    fn install_game_rules(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// CBasePlayerWeapon::CanDeploy.
    fn can_deploy(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;
    /// CBasePlayerWeapon::DefaultDeploy.
    #[allow(clippy::too_many_arguments)]
    fn default_deploy(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        view_model: &str,
        weapon_model: &str,
        anim: i32,
        anim_ext: &str,
        skiplocal: bool,
    ) -> bool;
    /// CBasePlayerWeapon::DefaultReload.
    fn default_reload(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        clip_size: i32,
        anim: i32,
        delay: f32,
    ) -> bool;
    /// CBasePlayerWeapon::DefaultShotgunReload. An empty sound is none.
    #[allow(clippy::too_many_arguments)]
    fn default_shotgun_reload(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        anim: i32,
        start_anim: i32,
        delay: f32,
        start_delay: f32,
        sound1: &str,
        sound2: &str,
    ) -> bool;
    /// CBasePlayerWeapon::ItemPostFrame.
    fn item_post_frame(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);
    /// CBasePlayerWeapon::KickBack.
    #[allow(clippy::too_many_arguments)]
    fn kick_back(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        up_base: f32,
        lateral_base: f32,
        up_modifier: f32,
        lateral_modifier: f32,
        up_max: f32,
        lateral_max: f32,
        direction_change: i32,
    );
    /// CBasePlayerWeapon::SendWeaponAnim.
    fn send_weapon_anim(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        anim: i32,
        skiplocal: bool,
    );
    /// CBasePlayer::ThrowGrenade. The result is the grenade.
    #[allow(clippy::too_many_arguments)]
    fn throw_grenade(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        item: u16,
        src: [f32; 3],
        velocity: [f32; 3],
        time: f32,
        usevent: u16,
    ) -> Option<u16>;
    /// CBasePlayer::UseEmpty.
    fn use_empty(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// CGrenade::DefuseBombStart.
    fn defuse_bomb_start(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        bomb: u16,
        player: u16,
    );
    /// CGrenade::DefuseBombEnd.
    fn defuse_bomb_end(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        bomb: u16,
        player: u16,
        defused: bool,
    );
    /// CGrenade::Explode3, with the fields of its trace.
    fn explode_he_grenade(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        grenade: u16,
        fraction: f32,
        end_pos: [f32; 3],
        plane_normal: [f32; 3],
        bits: i32,
    );
    /// CGrenade::Explode, with the fields of its trace.
    fn explode_flashbang(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        grenade: u16,
        fraction: f32,
        end_pos: [f32; 3],
        plane_normal: [f32; 3],
        bits: i32,
    );
    /// CGrenade::SG_Detonate.
    fn explode_smoke_grenade(&mut self, eng: &mut dyn crate::surface::EngineApi, grenade: u16);
    /// CGrenade::Explode2, with the fields of its trace.
    fn explode_bomb(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        grenade: u16,
        fraction: f32,
        end_pos: [f32; 3],
        plane_normal: [f32; 3],
        bits: i32,
    );
    /// CGrenade::ShootTimed2. The result is the grenade.
    #[allow(clippy::too_many_arguments)]
    fn throw_he_grenade(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        owner: u16,
        start: [f32; 3],
        velocity: [f32; 3],
        time: f32,
        team: i32,
        usevent: u16,
    ) -> Option<u16>;
    /// CGrenade::ShootTimed. The result is the grenade.
    fn throw_flashbang(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        owner: u16,
        start: [f32; 3],
        velocity: [f32; 3],
        time: f32,
    ) -> Option<u16>;
    /// CGrenade::ShootSmokeGrenade. The result is the grenade.
    fn throw_smoke_grenade(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        owner: u16,
        start: [f32; 3],
        velocity: [f32; 3],
        time: f32,
        usevent: u16,
    ) -> Option<u16>;
    /// CGrenade::ShootSatchelCharge. The result is the bomb.
    fn plant_bomb(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        owner: u16,
        start: [f32; 3],
        angles: [f32; 3],
    ) -> Option<u16>;
    /// IsPenetrableEntity: `false` stops the bullet at what it hit.
    fn is_penetrable_entity(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        src: [f32; 3],
        end: [f32; 3],
        attacker: u16,
        hit: u16,
    ) -> bool;
    /// CBaseEntity::FireBullets.
    #[allow(clippy::too_many_arguments)]
    fn fire_bullets(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        entity: u16,
        shots: u32,
        src: [f32; 3],
        dir: [f32; 3],
        spread: [f32; 3],
        distance: f32,
        bullet_type: i32,
        tracer_freq: i32,
        damage: i32,
        attacker: u16,
    );
    /// CBaseEntity::FireBuckshots.
    #[allow(clippy::too_many_arguments)]
    fn fire_buckshots(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        entity: u16,
        shots: u32,
        src: [f32; 3],
        dir: [f32; 3],
        spread: [f32; 3],
        distance: f32,
        tracer_freq: i32,
        damage: i32,
        attacker: u16,
    );
    /// CBaseEntity::FireBullets3. The result is the spread the shot used.
    #[allow(clippy::too_many_arguments)]
    fn fire_bullets3(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        entity: u16,
        src: [f32; 3],
        dir: [f32; 3],
        spread: f32,
        distance: f32,
        penetration: i32,
        bullet_type: i32,
        damage: i32,
        range_modifier: f32,
        attacker: u16,
        pistol: bool,
        shared_rand: i32,
    ) -> [f32; 3];
    /// ClearMultiDamage.
    fn clear_multi_damage(&mut self, eng: &mut dyn crate::surface::EngineApi);
    /// AddMultiDamage.
    fn add_multi_damage(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        inflictor: u16,
        entity: u16,
        damage: f32,
        bits: i32,
    );
    /// ApplyMultiDamage.
    fn apply_multi_damage(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        inflictor: u16,
        attacker: u16,
    );
    /// CBasePlayer::Jump.
    fn player_jump(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// CBasePlayer::Duck.
    fn player_duck(&mut self, eng: &mut dyn crate::surface::EngineApi, player: u16);
    /// CBasePlayer::Radio.
    fn player_radio(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        msg_id: &str,
        msg_verbose: Option<&str>,
        pitch: i32,
        show_icon: bool,
    );
    /// ShowMenu.
    fn show_menu(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        bits: i32,
        time: i32,
        need_more: u8,
        text: &str,
    );
    /// ShowVGUIMenu.
    fn show_vgui_menu(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        menu: i32,
        bits: i32,
        old_menu: &str,
    );
    /// CBasePlayer::HintMessageEx. `true` when the player may get the hint.
    fn hint_message_ex(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        text: &str,
        duration: f32,
        display_if_dead: bool,
        is_override: bool,
    ) -> bool;
    /// CBaseAnimating::ResetSequenceInfo.
    fn reset_sequence_info(&mut self, eng: &mut dyn crate::surface::EngineApi, entity: u16);
    /// CGib::SpawnHeadGib. The result is the gib.
    fn spawn_head_gib(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
    ) -> Option<u16>;
    /// CGib::SpawnRandomGibs.
    fn spawn_random_gibs(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        victim: u16,
        count: i32,
        human: bool,
    );
    /// CGib::Spawn, on the gib just made.
    fn gib_spawn(&mut self, eng: &mut dyn crate::surface::EngineApi, gib: u16, model: &str);
    /// CGib::BounceGibTouch.
    fn gib_bounce_touch(&mut self, eng: &mut dyn crate::surface::EngineApi, gib: u16, other: u16);
    /// CGib::WaitTillLand.
    fn gib_wait_till_land(&mut self, eng: &mut dyn crate::surface::EngineApi, gib: u16);
    /// SendSayMessage: one chat line to its readers, the console and the log.
    #[allow(clippy::too_many_arguments)]
    fn send_say_message(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        cmd: &str,
        teamonly: bool,
        text: &[u8],
        format: &str,
        console_format: &str,
        sender_dead: bool,
        place: Option<&[u8]>,
        console_uses_place: bool,
    );
    /// CBotManager::OnEvent: an event of `GameEventType`, told to the bots.
    fn bot_manager_on_event(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        event: i32,
        entity: Option<u16>,
        other: Option<u16>,
    );

    /// A weapon's primary fire, its PrimaryAttack.
    fn weapon_primary_attack(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's other fire, its SecondaryAttack.
    fn weapon_secondary_attack(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's Reload, called also when nothing can be loaded.
    fn weapon_reload(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's WeaponIdle, called in each frame with no button held.
    fn weapon_idle(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// An item's Deploy: it is taken into the hands. The result is whether it was.
    fn item_deploy(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// An item's Holster: it is put away.
    fn item_holster(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// An item's AddToPlayer: the player takes it. A false result refuses it.
    fn item_add_to_player(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        player: u16,
    ) -> bool;

    /// An item's AddDuplicate: the held `item` takes what `copy` carries. A true
    /// result removes the copy.
    fn item_add_duplicate(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        copy: u16,
    ) -> bool;

    /// An item's AttachToPlayer: it follows the player from now on, unseen.
    fn item_attach_to_player(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        player: u16,
    );

    /// An item's Drop, which also ends one that is used up.
    fn item_drop(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's PlayEmptySound, the click of a dry fire.
    fn weapon_play_empty_sound(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's ResetEmptySound: the next dry fire clicks again.
    fn weapon_reset_empty_sound(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's RetireWeapon: it is used up and another is taken.
    fn weapon_retire(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// A weapon's ExtractAmmo: its default ammo goes to `original`, the held weapon
    /// of its kind or itself.
    fn weapon_extract_ammo(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        original: u16,
    ) -> bool;

    /// A weapon's ExtractClipAmmo: its clip goes to the reserve. The result is
    /// what GiveAmmo gave, -1 for nothing.
    fn weapon_extract_clip_ammo(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
    ) -> i32;

    /// An item's CanHolster: whether it may be put away. False keeps it in the hands.
    fn item_can_holster(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// An item's GetMaxSpeed: how fast its owner may run with it.
    fn item_max_speed(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> f32;

    /// An item's CanDrop: whether its owner may drop it.
    fn item_can_drop(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// An item's ItemPreFrame: the held item, before the player thinks. It does
    /// nothing of its own.
    fn item_pre_frame(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// The Respawn of an item or of ammo that was taken (CItem::Respawn, CBasePlayerAmmo::Respawn). Block it and the taken one stays as it is.
    fn item_respawn(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16);

    /// The Restart of one map entity for a new round.
    fn entity_restart(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);

    /// BloodColor of an entity that is hit: -1 for no blood, 247 red, 195 yellow.
    fn blood_color(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> i32;

    /// TraceBleed: the blood that a hit on `ent` leaves on the wall behind it.
    fn trace_bleed(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        damage: f32,
        dir: [f32; 3],
        bits: i32,
    );

    /// ObjectCaps: the flags that say how a player may use an entity.
    fn object_caps(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> i32;

    /// GetNextTarget: the entity a train or a path goes to next, 0 for none.
    fn next_target(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> u16;

    /// GetDelay: how long a train or a camera waits at `ent`.
    fn toggle_delay(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> f32;

    /// OnControls: whether `player` stands where `ent` is driven or aimed from.
    fn on_controls(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        player: u16,
    ) -> bool;

    /// BodyTarget: the point of `ent` that a blast or a tank aims at. `target` is the game's own.
    fn body_target(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        target: [f32; 3],
    ) -> [f32; 3];

    /// UpdateClientData of one item of a player: its HUD messages.
    fn item_update_client_data(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        player: u16,
    );

    /// IsInWorld: false removes a grenade or the bomb that left the map.
    fn is_in_world(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// PrimaryAmmoIndex: the ammo slot of the clip, -1 for none.
    fn primary_ammo_index(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> i32;

    /// SecondaryAmmoIndex.
    fn secondary_ammo_index(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> i32;

    /// iItemSlot: the 1-based list of the inventory.
    fn item_slot(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> i32;

    /// AddWeapon: false and the player does not take the weapon.
    fn add_weapon(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        item: u16,
        player: u16,
    ) -> bool;

    /// IsUseable: whether an empty weapon reloads by itself.
    fn is_useable(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// ShouldWeaponIdle: true runs WeaponIdle on a frame with a held button.
    fn should_weapon_idle(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// OnTouchingWeapon: a bot may drop its rifle for the box's.
    fn on_touching_weapon(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        player: u16,
        weaponbox: u16,
    );

    /// IsWeapon.
    fn is_weapon(&mut self, eng: &mut dyn crate::surface::EngineApi, item: u16) -> bool;

    /// Activate: the second pass over a spawned entity.
    fn activate(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);

    /// SetObjectCollisionBox of the classes that set their own box.
    fn set_object_collision_box(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);

    /// IsTriggered: a master or spawn spot lets `activator` through.
    fn is_triggered(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        activator: u16,
    ) -> bool;

    /// IsMoving of a hostage.
    fn is_moving(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// IsBSPModel.
    fn bsp_model_question(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// HasTarget: a multisource counts the entity as an input.
    fn has_target(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        target: &str,
    ) -> bool;

    /// IsNetClient: a client that messages go to.
    fn is_net_client(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// TeamID: the team name a game_player_team gives its player.
    fn team_id(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> String;

    /// EarPosition: where a flash is heard.
    fn ear_position(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> [f32; 3];

    /// ShouldFadeOnDeath: true removes a gibbed body.
    fn should_fade_on_death(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// FVisible of a place: whether `ent` sees it.
    fn fvec_visible(
        &mut self,
        eng: &mut dyn crate::surface::EngineApi,
        ent: u16,
        place: [f32; 3],
    ) -> bool;

    /// Classify: the class number of the entity (2 a player, 3 a hostage, 14 a vehicle, 0 none).
    fn classify(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> i32;

    /// GetGunPosition: where the shots of `ent` start.
    fn gun_position(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> [f32; 3];

    /// IsAlive as combat asks it: the damage and knife code.
    fn is_alive(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// IsPlayer as the damage code asks it.
    fn is_player(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// IsBot: whether a player is run by the game.
    fn is_bot(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> bool;

    /// Center: the middle of the box of `ent`.
    fn center(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> [f32; 3];

    /// EyePosition: where `ent` looks from.
    fn eye_position(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16) -> [f32; 3];
}

#[cfg(test)]
mod tests {
    use super::MovementVersion;

    /// A sscanf of `%hhu.%hhu.%hhu`, as glibc reads it.
    #[test]
    fn a_movement_version_is_read_as_sscanf_reads_it() {
        let packed = |text| MovementVersion::parse(text).0;
        for (text, want) in [
            ("1.2.3", 0x01_02_03),
            ("1.2.3.4", 0x01_02_03),
            ("1", 0x01_00_00),
            ("1.", 0x01_00_00),
            ("1..3", 0x01_00_00),
            ("1.0abc.7", 0x01_00_00),
            ("256.257", 0x00_01_00),
            ("-1.+2", 0xff_02_00),
            ("--1", 0),
            ("99999999999", 0xff_00_00),
            ("v1", 0),
            ("", 0),
        ] {
            assert_eq!(packed(text), want, "{text}");
        }
        assert!(MovementVersion::parse("1.0") == MovementVersion::SERVER);
        assert!(MovementVersion::parse("0.255.255") < MovementVersion::SERVER);
    }
}
