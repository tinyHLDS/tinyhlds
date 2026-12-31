//! A small server with the game on it, and a client that sends it anything. A second client plays
//! fair, and must be served as before.

use std::cell::OnceCell;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gs_cstrike::Game;
use gs_engine::connect::Lobby;
use gs_engine::connectionless::Challenges;
use gs_engine::movevars::Movevars;
use gs_engine::random::EngineRandom;
use gs_engine::resources::{Resource, RES_CHECKFILE};
use gs_engine::signon::{Activation, SignonData, SignonInfo, SignonServer};
use gs_engine::spawn::{GameHooks, LoadApi, Server};
use gs_hooks::surface::{CvarRef, GameDll};
use gs_proto::bits::{BitWriter, SizeBuf, PAD};
use gs_proto::crc::com_block_sequence_crc_byte;
use gs_proto::delta::{layout, lst, Delta};
use gs_proto::munge::{com_munge, com_munge2};
use gs_proto::netchan::{NetMessage, Netchan};

use super::{cvars, step, take, Folder, DELTA_LST};

const MAP: &[u8] = include_bytes!("../../testdata/maps/testroom.bsp");
const WAD: &[u8] = include_bytes!("../../testdata/wads/testmap.wad");
const SLOTS: usize = 4;
const SPAWN_COUNT: i32 = 7;
const ROUND: Duration = Duration::from_millis(50);

const CLC_MOVE: u8 = 2;
const CLC_STRINGCMD: u8 = 3;
const CLC_RESOURCELIST: u8 = 5;
const CLC_FILECONSISTENCY: u8 = 7;

struct Client {
    addr: SocketAddrV4,
    chan: Netchan,
    /// What the server said to it since the last look.
    heard: Vec<u8>,
}

struct Room {
    lobby: Lobby,
    signon: SignonServer<Game>,
    clients: Vec<Client>,
    crc: u32,
    /// The right answer to the list of files to check. Empty when the server checks none.
    answer: Vec<u8>,
    now: Instant,
    folder: Folder,
}

impl Room {
    /// `checked` asks each client about files. Without it no client must answer, because the
    /// game also puts files in the list.
    fn new(checked: bool) -> Self {
        thread_local!(static DELTAS: OnceCell<Vec<Delta>> = const { OnceCell::new() });
        let table = |t: &&layout::LayoutTable| lst::load(DELTA_LST, t.name).expect("delta.lst");
        let load = || layout::TABLES.iter().map(table).collect::<Vec<_>>();
        let deltas = DELTAS.with(|d| d.get_or_init(load).clone());

        let folder = Folder::new();
        // The map names this file, and a server without it stops.
        std::fs::write(folder.game().join("testmap.wad"), WAD).expect("the wad of the map");
        let game = Game::default();
        let mut cvars = cvars();
        cvars.set_string(CvarRef::Name("sv_tinyhlds_maxclients_from_single_ip"), "9");
        // The start of a server with more than one slot sets it. With 0 the training rules run.
        cvars.set_string(CvarRef::Name("deathmatch"), "1");
        if !checked {
            cvars.set_string(CvarRef::Name("mp_consistency"), "0");
        }
        let random = EngineRandom::from_idum(-1);
        let mut server = Server::with_parts(game, GameHooks::default(), cvars, random);
        // The folder holds no model, and a server that misses one stops.
        server.allow_missing_models();
        let mut eng = LoadApi {
            random: &mut server.random,
            sv: &mut server.sv,
            hooks: &server.engine_hooks,
            cvars: &mut server.cvars,
            console: &mut server.console,
        };
        server.game.game_init(&mut eng);
        server
            .spawn_server("testroom", MAP, SLOTS, &folder.fs())
            .expect("the committed map");
        server.activate();
        let mut resources = server.sv.resources.clone();
        if checked {
            // Four files, not the hundreds of the game: a hash, and then each force type with the
            // bounds that a model must have.
            for resource in &mut resources {
                resource.flags &= !RES_CHECKFILE;
            }
            for (i, resource) in resources.iter_mut().take(4).enumerate() {
                resource.flags |= RES_CHECKFILE;
                resource.md5 = [i as u8 + 1; 16];
                resource.reserved = [0; 32];
                if i > 0 {
                    resource.reserved[0] = i as u8;
                    for (at, bound) in (1..25)
                        .step_by(4)
                        .zip([-16.0f32, -16.0, 0.0, 16.0, 16.0, 72.0])
                    {
                        resource.reserved[at..at + 4].copy_from_slice(&bound.to_le_bytes());
                    }
                }
            }
        }
        let answer = if checked {
            right_answer(&resources)
        } else {
            Vec::new()
        };
        let data = SignonData {
            consistency_files: Default::default(),
            map_crc: server.sv.map_crc,
            client_dll_md5: [0; 16],
            mod_known: Default::default(),
            cd_audio_track: server.sv.cd_audio_track,
            user_msgs: server.sv.user_msgs.iter().cloned().collect(),
            deltas,
            encoder_init: Default::default(),
            movevars: Movevars::from_cvars(&server.cvars),
            resources: resources.into(),
            consistency_count: None,
            filecheck: None,
            download_url: String::new(),
            baselines: server.sv.baselines.clone(),
            edicts: server.sv.edicts.clone(),
            world: server.sv.world.clone(),
            precache: server.sv.precache(),
            activation: Activation::of(&server.sv),
        };
        let crc = data.map_crc;
        let info = SignonInfo {
            hostname: "tiny".into(),
            folder: "cstrike".into(),
            map: "testroom".into(),
            max_clients: SLOTS as u8,
            spawncount: SPAWN_COUNT as u32,
            fs_root: folder.game(),
            data,
            debug: false,
        };
        let now = Instant::now();
        let (connects, _) = mpsc::sync_channel(1);
        let (frees, freed) = mpsc::channel();
        let side = server.into_game_side();
        Room {
            lobby: Lobby::new(SLOTS, connects, freed),
            signon: SignonServer::new(info, SLOTS, frees, side).with_started(now),
            clients: Vec::new(),
            crc,
            answer,
            now,
            folder,
        }
    }

    /// Admits a client that plays fair, and answers its `new`.
    fn join(&mut self) -> usize {
        let i = self.clients.len();
        let ip = Ipv4Addr::new(127, 0, 1, i as u8 + 1);
        let addr = SocketAddrV4::new(ip, 27005);
        let line = format!(
            "\"\\prot\\3\\raw\\steam\\cdkey\\{:032}\" \"\\name\\p{i}\\rate\\100000\\cl_updaterate\\100\"\n{}",
            0, "ticket of steam"
        );
        let reply = self
            .signon
            .connect(addr, &connect_line(ip, line.as_bytes()), self.now);
        assert_eq!(
            reply.get(4),
            Some(&b'B'),
            "{}",
            String::from_utf8_lossy(&reply)
        );
        self.lobby.reap();
        self.clients.push(Client {
            addr,
            chan: Netchan::new(self.folder.game(), 1024),
            heard: Vec::new(),
        });
        self.say(i, "new");
        self.until_quiet();
        i
    }

    /// The commands that bring a client into the game.
    fn enter(&mut self, i: usize) {
        self.say(i, "sendres");
        self.until_quiet();
        if !self.answer.is_empty() {
            self.send(i, &consistency_command(&self.answer.clone()));
        }
        self.say(i, &spawn_line(self.crc));
        self.until_quiet();
        self.say(i, "sendents");
        self.until(|room| room.signon.player(i).is_some());
        // Else the server has dropped it, and all that follows goes to nobody.
        let heard = &self.clients[i].heard;
        assert!(
            self.signon.player(i).is_some(),
            "the client is not in the game: {:?}",
            String::from_utf8_lossy(&heard[heard.len().saturating_sub(200)..])
        );
    }

    /// Takes a team, so that the client has a living player.
    fn live(&mut self, i: usize) {
        self.say(i, "jointeam 2");
        self.tick();
        self.say(i, "joinclass 1");
        let lives = |room: &Room| room.signon.player(i).is_some_and(|v| v.health == 100.0);
        self.until(lives);
        assert!(lives(self), "the player does not live");
    }

    /// What a command of the client changes in its player. `None` when it is not in the game.
    fn seen(&self, i: usize) -> Seen {
        self.signon.player(i).map(|v| (v.v_angle, v.button))
    }

    fn say(&mut self, i: usize, line: &str) {
        self.send(i, &string_command(line.as_bytes()));
    }

    fn send(&mut self, i: usize, message: &[u8]) {
        let client = &mut self.clients[i];
        if let Some(packet) = client.chan.transmit(message) {
            self.lobby.route(client.addr, &packet);
        }
    }

    /// One frame of the server. Every client takes its packets and acknowledges them. Returns
    /// whether one of them has heard something new.
    fn tick(&mut self) -> bool {
        self.now += ROUND;
        let mut out = Vec::new();
        self.signon.tick(self.now, &mut out);
        self.lobby.reap();
        assert!(out.len() <= 64, "{} packets in a frame", out.len());
        let mut more = false;
        for packet in out {
            assert!(packet.data.len() <= 4096, "{} bytes", packet.data.len());
            let Some(client) = self.clients.iter_mut().find(|c| c.addr == packet.to) else {
                continue;
            };
            let mut msg = NetMessage::new(packet.data);
            let mut good = client.chan.process(&mut msg);
            let waits = msg.data.len() > 16;
            if client.chan.incoming_ready() {
                good = client.chan.copy_normal_fragments(&mut msg);
            }
            if good {
                more |= waits;
                client.heard.extend_from_slice(&msg.data[msg.readcount..]);
            }
        }
        for i in 0..self.clients.len() {
            self.clients[i].chan.env.realtime += ROUND.as_secs_f64();
            self.send(i, &[]);
        }
        more
    }

    /// Frames until `done`. A client in the game gets a full packet in each frame, so it never
    /// counts as quiet.
    fn until(&mut self, done: impl Fn(&Self) -> bool) {
        for _ in 0..20 {
            if done(self) {
                return;
            }
            self.tick();
        }
    }

    /// Frames until the answer of the last command has arrived.
    fn until_quiet(&mut self) {
        let mut quiet = 0;
        for _ in 0..200 {
            quiet = if self.tick() { 0 } else { quiet + 1 };
            if quiet == 3 {
                return;
            }
        }
    }

    /// The client that plays fair still gets an answer.
    fn served(&mut self, i: usize) {
        self.clients[i].heard.clear();
        self.say(i, "ping");
        let text = b"Client ping times";
        let mut answer = false;
        for _ in 0..20 {
            self.tick();
            answer = self.clients[i].heard.windows(text.len()).any(|w| w == text);
            if answer {
                break;
            }
        }
        assert!(
            answer,
            "no answer to ping: {:?}",
            String::from_utf8_lossy(&self.clients[i].heard)
        );
        self.folder.check();
    }
}

type Seen = Option<([f32; 3], i32)>;

/// The answer of a client that has every file as the server wants it.
fn right_answer(resources: &[Resource]) -> Vec<u8> {
    let mut sb = SizeBuf::new(vec![0; 4096 + PAD], 4096, 0, 0);
    let mut w = BitWriter::start(&mut sb);
    for (i, resource) in resources.iter().enumerate() {
        if resource.flags & RES_CHECKFILE == 0 {
            continue;
        }
        w.write_one_bit(1);
        w.write_bits(i as u32, 12);
        if resource.reserved == [0; 32] {
            w.write_bit_data(&resource.md5[..4]);
        } else {
            w.write_bit_data(&resource.reserved[1..25]);
        }
    }
    w.write_one_bit(0);
    w.end();
    let length = sb.cursize();
    let mut answer = sb.into_data();
    answer.truncate(length);
    answer
}

/// Changes the answer where the input says it: two bytes for the place, and one that is not
/// zero where a bit changes. An empty input leaves it right.
fn near(answer: &[u8], changes: &[u8]) -> Vec<u8> {
    let mut answer = answer.to_vec();
    let length = answer.len();
    for [lo, hi, bits] in changes.as_chunks::<3>().0 {
        answer[usize::from(u16::from_le_bytes([*lo, *hi])) % length] ^= bits;
    }
    answer
}

/// The `spawn` of a client that has the map of the server.
fn spawn_line(map_crc: u32) -> String {
    let mut crc = map_crc.to_le_bytes();
    com_munge2(&mut crc, (-1 - SPAWN_COUNT) & 0xff);
    format!("spawn {SPAWN_COUNT} {}", i32::from_le_bytes(crc))
}

/// A `connect` with the right challenge.
fn connect_line(ip: Ipv4Addr, rest: &[u8]) -> Vec<u8> {
    let challenge = Challenges::default().get(ip);
    let start = format!("connect 48 {challenge} ");
    [b"\xff\xff\xff\xff", start.as_bytes(), rest].concat()
}

fn string_command(line: &[u8]) -> Vec<u8> {
    [&[CLC_STRINGCMD], line, &[0]].concat()
}

/// A body with its checksum, as the client sends it in packet `sequence`.
fn move_command(body: &[u8], sequence: i32) -> Vec<u8> {
    let body = &body[..body.len().min(255)];
    let checksum = com_block_sequence_crc_byte(body, body.len(), sequence);
    let mut munged = body.to_vec();
    com_munge(&mut munged, sequence);
    [&[CLC_MOVE, body.len() as u8, checksum], &munged[..]].concat()
}

/// The answer to a list of files to check.
fn consistency_command(body: &[u8]) -> Vec<u8> {
    let body = &body[..body.len().min(1000)];
    let mut munged = body.to_vec();
    com_munge(&mut munged, SPAWN_COUNT);
    let length = (body.len() as u16).to_le_bytes();
    [&[CLC_FILECONSISTENCY][..], &length, &munged].concat()
}

/// Plays the messages of one client. The low bits of the first byte: 0 for a client that has just
/// connected, 1 for one in the game, 2 and 3 for one with a living player. `wrap` makes a message for the server out of each of them.
/// Says whether `reached` held for what was seen of the client before and after one of them.
fn play(
    checked: bool,
    mut data: &[u8],
    reached: impl Fn(Seen, Seen) -> bool,
    wrap: impl Fn(&Room, u8, &[u8], i32) -> Vec<u8>,
) -> bool {
    let [kind] = take(&mut data);
    let mut room = Room::new(checked);
    let fair = room.join();
    let other = room.join();
    if kind & 3 != 0 {
        room.enter(other);
    }
    if kind & 2 != 0 {
        room.live(other);
    }
    let mut seen = room.seen(other);
    let mut got_there = false;
    for _ in 0..32 {
        let Some((kind, message)) = step(&mut data) else {
            break;
        };
        let sequence = room.clients[other].chan.outgoing_sequence() as i32;
        let message = wrap(&room, kind, message, sequence);
        if kind & 0x40 != 0 && !message.is_empty() {
            let chan = &mut room.clients[other].chan;
            chan.create_fragments(&message);
            chan.frag_send();
            for _ in 0..message.len() / 1024 + 2 {
                room.tick();
            }
        } else {
            room.send(other, &message);
        }
        if kind & 0x80 != 0 || data.is_empty() {
            room.tick();
            let now = room.seen(other);
            got_there |= reached(seen, now);
            seen = now;
        }
    }
    room.tick();
    room.served(fair);
    got_there
}

/// The messages of a client, as they are after the unmunge. They got there when the client was
/// in the game after one of them.
pub fn clc(data: &[u8]) -> bool {
    play(
        false,
        data,
        |_, now| now.is_some(),
        |_, kind, message, _| match kind & 1 {
            0 => message.to_vec(),
            _ => string_command(message),
        },
    )
}

/// The moves of a client: one clc_move in each message, with the right checksum. They got there
/// when one of them turned the player or held a button.
pub fn moves(data: &[u8]) -> bool {
    play(
        false,
        data,
        |old, now| old.is_some() && now.is_some() && old != now,
        |_, _, body, sequence| move_command(body, sequence),
    )
}

/// What a client says about files: clc_resourcelist and clc_fileconsistency. They got there when
/// the client was in the game after one of them, because the server lets nobody in who has not
/// given the right answer.
pub fn lists(data: &[u8]) -> bool {
    play(
        true,
        data,
        |_, now| now.is_some(),
        |room, kind, body, _| match kind & 7 {
            0 => [&[CLC_RESOURCELIST], body].concat(),
            1 => consistency_command(body),
            2 => string_command(b"sendres"),
            3 => string_command(spawn_line(room.crc).as_bytes()),
            4 => string_command(b"sendents"),
            5 => string_command(b"new"),
            6 => consistency_command(&near(&room.answer, body)),
            _ => consistency_command(&room.answer),
        },
    )
}

/// Up to three `connect` packets from three addresses. A client that plays fair joins after them.
/// They got there when one of them got a slot.
pub fn connect(mut data: &[u8]) -> bool {
    let mut room = Room::new(false);
    let mut admitted = false;
    for i in 0..SLOTS as u8 - 1 {
        let Some((kind, message)) = step(&mut data) else {
            break;
        };
        let ip = Ipv4Addr::new(127, 0, 2, 1 + i);
        let packet = match kind & 1 {
            0 => connect_line(ip, message),
            _ => [b"\xff\xff\xff\xffconnect", message].concat(),
        };
        let from = SocketAddrV4::new(ip, 27005);
        let reply = room.signon.connect(from, &packet, room.now);
        assert!(reply.starts_with(b"\xff\xff\xff\xff") && reply.len() <= 1400);
        room.lobby.reap();
        // Only a client that is admitted has a channel.
        assert_eq!(reply[4] == b'B', room.lobby.route(from, &[]), "{reply:?}");
        admitted |= reply[4] == b'B';
        room.tick();
    }
    let fair = room.join();
    room.served(fair);
    admitted
}
