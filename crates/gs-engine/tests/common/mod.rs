//! The harness the gs-engine integration tests share: a stub game that packs entities,
//! and a bench that signs clients on to a real map and drives play ticks. Each test
//! binary includes this file, so an item that one binary does not use is allowed here.

#![allow(dead_code)]

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gs_engine::connect::Lobby;
use gs_engine::connectionless::Challenges;
use gs_engine::events::FEV_GLOBAL;
use gs_engine::fs::GameFs;
use gs_engine::movevars::Movevars;
use gs_engine::signon::{load_delta_tables, SignonData, SignonInfo, SignonServer};
use gs_engine::spawn::{GameHooks, GameSide, Server};
use gs_hooks::surface::EngineApi;
use gs_hooks::surface::{
    ClientData, Encoder, EntVars, EntityState, EventArgs, FieldEdits, FullPackHost, GameDll,
    GameView, PvsStatus,
};
use gs_proto::munge::com_munge2;
use gs_proto::netchan::{NetMessage, Netchan};

pub const CLIENTS: usize = 32;
pub const BLOCKSIZE: usize = 1024;
/// One sim tick. The client update interval is far under this, so every client is due
/// on every tick.
pub const ROUND: Duration = Duration::from_millis(50);
pub const SIGNON_ROUNDS: u32 = 64;
/// clc_delta, as the client sends it in every move packet once it holds a frame.
const CLC_DELTA: u8 = 4;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// What the clients send back after each tick.
#[derive(Clone, Copy, Debug)]
pub enum Ack {
    /// clc_delta with the sequence of the last packet received, so the next packet is
    /// a delta against it.
    Delta,
    /// An empty packet, so every packet is a full update.
    Never,
}

/// Packs the first `players` player slots, and every modelled edict in the client's PVS,
/// with its placement fields, so the build does the engine's real per-entity work: the
/// PVS test, the images and the deltas. The stub gives players no model, so they are
/// packed by slot. Each packed origin moves with the
/// server clock, as 32 running players would, so every entity is a delta record on every
/// tick.
pub struct StubGame {
    pub players: u16,
    /// Client events each datagram build plays for its client, through `setup_visibility`
    /// (which only the datagram build calls). Zero for the sign-on and play benches.
    pub playbacks: u16,
}

/// The event script the playbacks use; it must exist in the game dir.
pub const PLAY_EVENT: &str = "events/createexplo.sc";

/// The playbacks the stub has made, across every bench in the test binary.
pub static PLAYED: AtomicUsize = AtomicUsize::new(0);

impl GameView for StubGame {
    fn add_to_full_pack(
        &self,
        state: &mut EntityState,
        e: u16,
        ent: &EntVars,
        host: &FullPackHost<'_>,
        player: bool,
        _pvs: &mut PvsStatus,
        visible: &dyn Fn() -> bool,
    ) -> bool {
        if player && e > self.players {
            return false;
        }
        if !player && (ent.modelindex == 0 || !visible()) {
            return false;
        }
        state.entity_type = 1;
        state.number = i32::from(e);
        let phase = host.time * 8.0 + f32::from(e);
        state.origin = [
            ent.origin[0] + 64.0 * phase.sin(),
            ent.origin[1] + 64.0 * phase.cos(),
            ent.origin[2],
        ];
        state.angles = ent.angles;
        state.modelindex = i32::from(ent.modelindex.max(1));
        state.movetype = i32::from(ent.movetype);
        state.solid = i16::from(ent.solid);
        true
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
    fn server_activate(&mut self, eng: &mut dyn EngineApi, _max_clients: u8) {
        if self.playbacks > 0 {
            eng.precache_event(0, PLAY_EVENT);
        }
    }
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
    fn setup_visibility(
        &mut self,
        eng: &mut dyn EngineApi,
        view: u16,
        _client: u16,
    ) -> Option<[f32; 3]> {
        // The eye position, as SetupVisibility gives it, so each build runs SV_FatPVS.
        if self.playbacks > 0 {
            let index = eng.precache_event(0, PLAY_EVENT);
            for i in 0..self.playbacks {
                let args = EventArgs {
                    fparam1: f32::from(i),
                    ..EventArgs::default()
                };
                // FEV_GLOBAL reaches every ready client; the stub clients stand at origin 0, outside any PAS.
                eng.playback_event(FEV_GLOBAL, Some(view), index, 0.0, args);
                PLAYED.fetch_add(1, Ordering::Relaxed);
            }
        }
        let view = eng.ent(view).expect("view edict");
        Some(std::array::from_fn(|i| view.origin[i] + view.view_ofs[i]))
    }
}

/// A connect packet whose userinfo is `userinfo`.
fn connect_packet(userinfo: &str) -> Vec<u8> {
    // The challenge a server with the zero salt gives 127.0.0.1.
    let challenge = Challenges::default().get(Ipv4Addr::LOCALHOST);
    let mut p = b"\xff\xff\xff\xffconnect 48 ".to_vec();
    p.extend_from_slice(format!("{challenge} \"").as_bytes());
    p.extend_from_slice(b"\\prot\\3\\raw\\steam\\cdkey\\");
    p.extend_from_slice(&[b'0'; 32]);
    p.extend_from_slice(b"\" \"");
    p.extend_from_slice(userinfo.as_bytes());
    p.extend_from_slice(b"\"\n");
    p.extend_from_slice(&[0u8; 16]);
    p
}

/// clc_stringcmd with its NUL-terminated line.
pub fn stringcmd(cmd: &str) -> Vec<u8> {
    let mut p = vec![3u8];
    p.extend_from_slice(cmd.as_bytes());
    p.push(0);
    p
}

/// The `spawn` argument: the map CRC munged for `spawncount`, as the client sends it.
fn munged_crc_arg(crc: u32, spawncount: i32) -> String {
    let mut bytes = crc.to_le_bytes();
    com_munge2(&mut bytes, (-1 - spawncount) & 0xff);
    i32::from_le_bytes(bytes).to_string()
}

pub struct Session {
    pub addr: SocketAddrV4,
    pub chan: Netchan,
}

/// One server with its clients, driven one tick at a time.
pub struct Bench {
    pub lobby: Lobby,
    pub signon: SignonServer<StubGame>,
    pub sessions: Vec<Session>,
    pub now: Instant,
    pub ack: Ack,
    /// FNV-1a 64 over every byte the server has sent since `play` started it.
    hash: u64,
}

impl Bench {
    /// Ticks once, then delivers what the server sent and acks it from every client.
    /// Returns the number of packets the server sent and their total bytes.
    pub fn tick(&mut self) -> (usize, usize) {
        self.now += ROUND;
        let mut out = Vec::new();
        self.signon.tick(self.now, &mut out);
        let sent = (out.len(), out.iter().map(|o| o.data.len()).sum());
        for o in &out {
            for &b in &o.data {
                self.hash = (self.hash ^ u64::from(b)).wrapping_mul(FNV_PRIME);
            }
        }
        for o in out {
            let session = self
                .sessions
                .iter_mut()
                .find(|s| s.addr == o.to)
                .expect("packet for a known client");
            let mut msg = NetMessage::new(o.data);
            if !session.chan.process(&mut msg) {
                continue;
            }
            if session.chan.incoming_ready() {
                session.chan.copy_normal_fragments(&mut msg);
            }
        }
        for s in &mut self.sessions {
            let body = match self.ack {
                Ack::Delta => vec![CLC_DELTA, s.chan.incoming_sequence() as u8],
                Ack::Never => Vec::new(),
            };
            let ack = s.chan.transmit(&body).expect("ack");
            assert!(self.lobby.route(s.addr, &ack), "the client's route is live");
        }
        sent
    }

    /// Ticks `n` times, the signon rounds between commands.
    pub fn run(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// Sends `cmd` from every client, as a stringcmd packet routed to the server.
    pub fn command(&mut self, cmd: impl Fn(usize) -> String) {
        for (i, s) in self.sessions.iter_mut().enumerate() {
            let packet = s.chan.transmit(&stringcmd(&cmd(i))).expect("packet");
            assert!(self.lobby.route(s.addr, &packet));
        }
    }

    /// Switches every client to `ack`, runs two ticks so the clients settle on it, and
    /// starts the byte hash at the first play tick.
    pub fn play(&mut self, ack: Ack) {
        self.ack = ack;
        self.run(2);
        self.hash = FNV_OFFSET;
    }

    /// FNV-1a 64 of every byte sent since `play`.
    pub fn hash(&self) -> u64 {
        self.hash
    }
}

/// Signs `CLIENTS` clients on to `de_dust2`, the map file `file` in the game dir `game`,
/// with `workers` build workers. Every client is at the start of play but acks nothing
/// yet; call `Bench::play` to start it. Each client's packets carry the first `players`
/// player slots.
pub fn sign_on(game: &Path, file: &[u8], workers: usize, players: u16) -> Bench {
    sign_on_playing(game, file, workers, players, 0)
}

/// `sign_on`, with every datagram build playing `playbacks` events for its client.
pub fn sign_on_playing(
    game: &Path,
    file: &[u8],
    workers: usize,
    players: u16,
    playbacks: u16,
) -> Bench {
    // The map's wads are in the game folder and in `valve`.
    let fs = GameFs::of_game(game);
    let mut server = Server::new(StubGame { players, playbacks });
    server
        .spawn_server("de_dust2", file, CLIENTS, &fs)
        .expect("spawn_server");
    server.activate();
    let deltas = load_delta_tables(&fs).expect("delta.lst");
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
    let crc = data.map_crc;
    let info = SignonInfo {
        hostname: "tiny".into(),
        folder: "cstrike".into(),
        map: "de_dust2".into(),
        max_clients: CLIENTS as u8,
        spawncount: 7,
        fs_root: game.to_path_buf(),
        data,
        debug: false,
    };

    // The clock svc_time counts from is the bench clock, so the bytes do not depend on
    // when the server was built.
    let now = Instant::now();
    let (connects, _) = mpsc::sync_channel(1);
    let (frees_tx, free_rx) = mpsc::channel();
    let lobby = Lobby::new(CLIENTS, connects, free_rx);
    // Every client connects from 127.0.0.1 before any is fully connected.
    let mut cvars = gs_engine::cvars::Cvars::engine();
    cvars.set_string(
        gs_hooks::surface::CvarRef::Name("sv_tinyhlds_maxclients_from_single_ip"),
        &CLIENTS.to_string(),
    );
    let side = GameSide {
        random: gs_engine::random::EngineRandom::from_idum(-1),
        cvars,
        game: StubGame { players, playbacks },
        hooks: GameHooks::default(),
        engine_hooks: Default::default(),
    };
    let signon = SignonServer::new(info, CLIENTS, frees_tx, side)
        .with_send_workers(workers)
        .with_started(now);
    let mut bench = Bench {
        lobby,
        signon,
        sessions: Vec::new(),
        now,
        ack: Ack::Never,
        hash: FNV_OFFSET,
    };

    // Connect and send `new` from every client. The rate and update rate keep the
    // channel unchoked and each client due on every tick.
    for i in 0..CLIENTS {
        let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40100 + i as u16);
        let userinfo = format!("\\name\\p{i}\\rate\\100000\\cl_updaterate\\100");
        let reply = bench.signon.connect(addr, &connect_packet(&userinfo), now);
        assert_eq!(reply[4], b'B', "client {i} admitted");
        bench.lobby.reap();
        let mut chan = Netchan::new(game.to_path_buf(), BLOCKSIZE);
        let packet = chan.transmit(&stringcmd("new")).expect("packet");
        assert!(bench.lobby.route(addr, &packet));
        bench.sessions.push(Session { addr, chan });
    }
    bench.run(SIGNON_ROUNDS);
    bench.command(|_| format!("spawn 7 {}", munged_crc_arg(crc, 7)));
    bench.run(SIGNON_ROUNDS);
    bench.command(|_| "sendents".to_string());
    bench.run(SIGNON_ROUNDS);
    bench
}
