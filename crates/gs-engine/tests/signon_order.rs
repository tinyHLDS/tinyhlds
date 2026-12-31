//! Signon order on de_dust2, from `new` through the resource list, against the
//! map's real delta tables, movevars and resource list. The map and game dir
//! come from `TINYHLDS_DE_DUST2`, the path to `maps/de_dust2.bsp`. The test
//! is skipped when the variable is unset.
//!
//! The order is the one SV_New_f and SV_SendRes_f write. The delta section is checked byte for byte
//! against the writer, and the rest is read field by field.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gs_engine::connect::Lobby;
use gs_engine::connectionless::Challenges;
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::movevars::Movevars;
use gs_engine::signon::{load_delta_tables, SignonData, SignonInfo, SignonServer};
use gs_engine::spawn::{GameHooks, GameSide, Server};
use gs_hooks::surface::{ClientData, GameDll};
use gs_hooks::surface::{CvarRef, EngineApi};
use gs_hooks::surface::{
    Encoder, EntVars, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
};
use gs_proto::bits::{SizeBuf, PAD};
use gs_proto::delta;
use gs_proto::netchan::{NetMessage, Netchan};

const MAX_PLAYERS: u8 = 8;
const BLOCKSIZE: usize = 1024;
/// Each round is one sim tick, spaced so the channel is never choked.
const ROUND: Duration = Duration::from_millis(50);
const ROUNDS: u32 = 400;
const SVC_NOP: u8 = 1;
const SVC_SETVIEW: u8 = 5;
const SVC_STUFFTEXT: u8 = 9;
const SVC_UPDATEUSERINFO: u8 = 13;
const SVC_SENDEXTRAINFO: u8 = 54;
const SVC_CDTRACK: u8 = 32;
const SVC_NEWMOVEVARS: u8 = 44;
const SVC_SERVERINFO: u8 = 11;
const SVC_PRINT: u8 = 8;
const SVC_RESOURCEREQUEST: u8 = 45;
const SVC_RESOURCELIST: u8 = 43;

/// Keeps every entity the map's spawn functions keep, as the engine test does.
#[derive(Default)]
struct StubGame;

impl GameView for StubGame {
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

impl gs_hooks::save::SaveGame for StubGame {}

impl GameDll for StubGame {
    fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
        true
    }
    fn touch(&mut self, _eng: &mut dyn EngineApi, _touched: u16, _other: u16) {}
    fn blocked(&mut self, _eng: &mut dyn EngineApi, _pusher: u16, _other: u16) {}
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

fn connect_packet() -> Vec<u8> {
    // The challenge a server with the zero salt gives 127.0.0.1.
    let challenge = Challenges::default().get(Ipv4Addr::LOCALHOST);
    let mut p = b"\xff\xff\xff\xffconnect 48 ".to_vec();
    p.extend_from_slice(format!("{challenge} \"").as_bytes());
    p.extend_from_slice(b"\\prot\\3\\raw\\steam\\cdkey\\");
    p.extend_from_slice(&[b'0'; 32]);
    p.extend_from_slice(b"\" \"\\name\\probe\"\n");
    p.extend_from_slice(&[0u8; 16]);
    p
}

/// clc_stringcmd with its NUL-terminated line.
fn stringcmd(cmd: &str) -> Vec<u8> {
    let mut p = vec![3u8];
    p.extend_from_slice(cmd.as_bytes());
    p.push(0);
    p
}

/// The bytes SV_WriteDeltaDescriptionsToClient writes for `deltas`.
fn delta_section(deltas: &[delta::Delta]) -> Vec<u8> {
    let refs: Vec<&delta::Delta> = deltas.iter().rev().collect();
    let mut sb = SizeBuf::new(vec![0u8; 65_536 + PAD], 65_536, 0, 0);
    delta::write_svc_deltadescription(&mut sb, &refs);
    sb.bytes().to_vec()
}

/// The next `n` bytes of `r`, read raw.
fn take(r: &mut NetMessage, n: usize) -> Vec<u8> {
    let bytes = r.data[r.readcount..r.readcount + n].to_vec();
    r.readcount += n;
    bytes
}

/// Runs `rounds` sim ticks from `start`, each round the client acking what it got.
/// Returns the reliable stream the client reassembled.
fn pump(
    lobby: &mut Lobby,
    signon: &mut SignonServer<StubGame>,
    client: &mut Netchan,
    from: SocketAddrV4,
    start: Instant,
    first_round: u32,
    rounds: u32,
) -> Vec<u8> {
    let mut stream = Vec::new();
    for round in first_round..first_round + rounds {
        let mut out = Vec::new();
        signon.tick(start + ROUND * round, &mut out);
        for o in out {
            let mut msg = NetMessage::new(o.data);
            if !client.process(&mut msg) {
                continue;
            }
            if client.incoming_ready() {
                client.copy_normal_fragments(&mut msg);
            }
            stream.extend_from_slice(&msg.data[msg.readcount..]);
        }
        let ack = client.transmit(&[]).expect("ack");
        assert!(lobby.route(from, &ack), "the client's route is live");
    }
    stream
}

#[test]
fn de_dust2_signon_runs_in_original_order_from_new_to_the_resource_list() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let game: &Path = path
        .parent()
        .and_then(Path::parent)
        .expect("game dir above maps/");
    let mapcycle = std::fs::read(game.join("mapcycle.txt")).expect("read mapcycle.txt");

    let fs = GameFs::of_game(game);
    let mut server = Server::new(StubGame);
    server
        .spawn_server("de_dust2", &file, usize::from(MAX_PLAYERS), &fs)
        .expect("spawn_server");
    server.activate();
    let deltas = load_delta_tables(&fs).expect("delta.lst");
    let want_deltas = delta_section(&deltas);

    let data = SignonData {
        consistency_files: Default::default(),
        filecheck: None,
        map_crc: server.sv.map_crc,
        client_dll_md5: [0; 16],
        mod_known: Default::default(),
        cd_audio_track: server.sv.cd_audio_track,
        user_msgs: server.sv.user_msgs.iter().cloned().collect(),
        deltas,
        encoder_init: Default::default(),
        movevars: Movevars::defaults(),
        resources: server.sv.resources.clone().into(),
        consistency_count: None,
        download_url: String::new(),
        baselines: server.sv.baselines.clone(),
        edicts: server.sv.edicts.clone(),
        world: server.sv.world.clone(),
        precache: server.sv.precache(),
        activation: gs_engine::signon::Activation::of(&server.sv),
    };
    let info = SignonInfo {
        hostname: "tiny".into(),
        folder: "cstrike".into(),
        map: "de_dust2".into(),
        max_clients: MAX_PLAYERS,
        spawncount: 7,
        fs_root: game.to_path_buf(),
        data,
        debug: false,
    };

    let (connects, _) = mpsc::sync_channel(1);
    let (frees_tx, free_rx) = mpsc::channel();
    let mut lobby = Lobby::new(usize::from(MAX_PLAYERS), connects, free_rx);
    let mut cvars = Cvars::engine();
    cvars.set_game_folder("cstrike");
    cvars.set_serverinfo("pmove", "1.0");
    cvars.set_string(CvarRef::Name("sv_tinyhlds_send_mapcycle"), "1");
    cvars.set_serverinfo("*gamedir", "a star key is refused");
    let side = GameSide {
        random: gs_engine::random::EngineRandom::from_idum(-1),
        cvars,
        game: StubGame,
        hooks: GameHooks::default(),
        engine_hooks: Default::default(),
    };
    let mut signon = SignonServer::new(info, usize::from(MAX_PLAYERS), frees_tx, side);
    let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40100);
    let reply = signon.connect(from, &connect_packet(), Instant::now());
    assert_eq!(reply[4], b'B', "admitted");
    lobby.reap();

    let start = Instant::now();
    let mut client = Netchan::new(game.to_path_buf(), BLOCKSIZE);
    let packet = client.transmit(&stringcmd("new")).expect("packet");
    assert!(lobby.route(from, &packet));
    let burst = pump(&mut lobby, &mut signon, &mut client, from, start, 1, ROUNDS);

    let mut r = NetMessage::new(burst);
    assert_eq!(r.read_byte(), Some(SVC_PRINT));
    r.read_string();
    assert_eq!(r.read_byte(), Some(SVC_SERVERINFO));
    assert_eq!(
        r.read_long(),
        Some(u32::from(gs_engine::connectionless::PROTOCOL_VERSION))
    );
    assert_eq!(r.read_long(), Some(7), "spawncount");
    r.read_long(); // the map CRC, munged per client
    take(&mut r, 16); // the client-side hash the serverinfo carries
    assert_eq!(r.read_byte(), Some(MAX_PLAYERS));
    assert_eq!(r.read_byte(), Some(0), "playernum");
    assert_eq!(r.read_byte(), Some(0), "the default deathmatch cvar");
    assert_eq!(r.read_string(), b"cstrike");
    assert_eq!(r.read_string(), b"Half-Life");
    assert_eq!(r.read_string(), b"maps/de_dust2.bsp");
    assert_eq!(r.read_string(), mapcycle, "the game-folder mapcycle");
    assert_eq!(r.read_byte(), Some(0), "isVAC2Secure");
    assert_eq!(r.read_byte(), Some(SVC_SENDEXTRAINFO));
    assert_eq!(r.read_string(), b"", "com_clientfallback");
    assert_eq!(r.read_byte(), Some(0), "sv_cheats");

    assert_eq!(
        take(&mut r, want_deltas.len()),
        want_deltas,
        "svc_deltadescription for every table, the last of delta.lst first"
    );

    assert_eq!(r.read_byte(), Some(SVC_NEWMOVEVARS));
    for _ in 0..(16 + 8) {
        r.read_long();
    }
    r.read_byte(); // footsteps
    assert_eq!(r.read_string(), b"desert", "skyname");
    assert_eq!(r.read_byte(), Some(SVC_CDTRACK));
    assert_eq!(r.read_byte(), Some(0));
    assert_eq!(r.read_byte(), Some(0));
    assert_eq!(r.read_byte(), Some(SVC_SETVIEW));
    assert_eq!(take(&mut r, 2), vec![1, 0], "view entity is playernum + 1");
    assert_eq!(r.read_byte(), Some(SVC_STUFFTEXT));
    assert_eq!(
        r.read_string(),
        b"fullserverinfo \"\\*gamedir\\cstrike\\pmove\\1.0\"\n"
    );
    assert_eq!(r.read_byte(), Some(SVC_UPDATEUSERINFO));
    assert_eq!(r.read_byte(), Some(0), "slot");
    assert_eq!(r.read_long(), Some(1), "userid");
    assert_eq!(r.read_string(), b"\\name\\probe\\*sid\\0");
    take(&mut r, 16); // hashedcdkey
    while let Some(b) = r.read_byte() {
        assert_eq!(b, SVC_NOP, "only nop padding follows the update");
    }

    // SV_SendRes_f: the resource request, then the resource list.
    let packet = client.transmit(&stringcmd("sendres")).expect("packet");
    assert!(lobby.route(from, &packet));
    let res = pump(
        &mut lobby,
        &mut signon,
        &mut client,
        from,
        start,
        ROUNDS + 1,
        ROUNDS,
    );
    let mut r = NetMessage::new(res);
    while r.data.get(r.readcount) == Some(&SVC_NOP) {
        r.read_byte();
    }
    assert_eq!(r.read_byte(), Some(SVC_RESOURCEREQUEST));
    assert_eq!(r.read_long(), Some(7), "spawncount");
    assert_eq!(r.read_long(), Some(0));
    assert_eq!(
        r.read_byte(),
        Some(SVC_RESOURCELIST),
        "the resource list follows"
    );
    assert!(!server.sv.resources.is_empty(), "de_dust2 has resources");
}
