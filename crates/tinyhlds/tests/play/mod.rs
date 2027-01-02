//! The server with scripts and bots, for the tests of the guide and of the mods.

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use gs_proto::munge::com_munge2;
use gs_proto::netchan::{NetMessage, Netchan};
use tinyhlds::{start, Level, Log, Options, Running};

use crate::common;

pub mod files;

/// A page of the guide in docs/src/mods.
pub fn guide_page(name: &str) -> String {
    let path = format!("{}/../../docs/src/mods/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The start page and the pages of the guide after each other, without the two plugins of
/// library-example.md, which run in a test of their own.
pub fn guide() -> String {
    let dir = format!("{}/../../docs/src/mods", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("docs/src/mods")
        .map(|f| {
            f.expect("a page")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .filter(|name| name.ends_with(".md") && name != "library-example.md")
        .collect();
    names.push("../index.md".to_string());
    names.sort();
    names.iter().map(|name| guide_page(name)).collect()
}

/// The game folder, when it has what bots need.
pub fn game_with_bots(test: &str) -> Option<PathBuf> {
    let game = common::game_dir_or_skip(test)?;
    if !game.join("BotProfile.db").exists() || !game.join("maps/de_dust2.nav").exists() {
        eprintln!("skipped {test}: no bot files");
        return None;
    }
    Some(game)
}

/// A running server and the lines it logged: (an error, the text).
pub struct Server {
    running: Running,
    logged: Receiver<(bool, String)>,
    lines: Vec<(bool, String)>,
}

impl Server {
    /// Starts de_dust2 on a loopback port with `scripts` (name, source), in the folder
    /// `dir` of the test's temporary files.
    pub fn start(game: PathBuf, dir: &str, scripts: &[(String, String)]) -> Server {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
        // Every script in the folder is loaded, also one that an older run left there.
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("empty dir");
        }
        std::fs::create_dir_all(&dir).expect("create dir");
        for (name, source) in scripts {
            std::fs::write(dir.join(format!("{name}.lua")), source).expect("write a script");
        }
        Server::with(Options {
            scripts: Some(dir),
            ..common::dust2(game, 0)
        })
    }

    /// Starts a server with `opts`.
    pub fn with(opts: Options) -> Server {
        // A channel, as a lock held while the lines are searched would stall the scripts'
        // hl.log and count as their time.
        let (sink, logged) = channel();
        let log: Log = Box::new(move |level: Level, msg: &str| {
            let _ = sink.send((matches!(level, Level::Error), msg.to_string()));
        });
        Server {
            running: start(opts, log).expect("server starts"),
            logged,
            lines: Vec::new(),
        }
    }

    pub fn console(&self, line: &str) {
        self.running.send_console(line).expect("the server runs");
    }

    /// `ct` and `t` bots, whatever the game folder's configs say.
    pub fn add_bots(&self, ct: usize, t: usize) {
        for line in [
            "mp_freezetime 1",
            "mp_autoteambalance 0",
            "mp_limitteams 0",
            "bot_join_after_player 0",
            "bot_quota_mode normal",
            "bot_quota 0",
        ] {
            self.console(line);
        }
        for _ in 0..ct {
            self.console("bot_add_ct");
        }
        for _ in 0..t {
            self.console("bot_add_t");
        }
    }

    /// Calls `step` every 50 ms with the lines so far and the count of calls, until it
    /// answers true or `seconds` are over.
    pub fn run_until(
        &mut self,
        seconds: u64,
        mut step: impl FnMut(&Server, &[(bool, String)], u32) -> bool,
    ) -> bool {
        let start = Instant::now();
        for ticks in 0.. {
            std::thread::sleep(Duration::from_millis(50));
            self.lines.extend(self.logged.try_iter());
            let lines = std::mem::take(&mut self.lines);
            let done = step(self, &lines, ticks);
            self.lines = lines;
            if done {
                return true;
            }
            if start.elapsed() > Duration::from_secs(seconds) {
                break;
            }
        }
        false
    }

    /// A client of its own on loopback, connected and not yet in the game.
    pub fn client(&self) -> Client {
        self.client_with("\\name\\script-test")
    }

    /// A client with this userinfo.
    pub fn client_with(&self, userinfo: &str) -> Client {
        let port = self.running.local_addr().port();
        Client::connect(SocketAddr::from(([127, 0, 0, 1], port)), userinfo)
    }

    /// A client that connects with `protocol` and `ticket`, or what it was told instead.
    #[allow(dead_code)]
    pub fn client_as(&self, userinfo: &str, protocol: u8, ticket: &[u8]) -> Result<Client, String> {
        let port = self.running.local_addr().port();
        let to = SocketAddr::from(([127, 0, 0, 1], port));
        Client::connect_as(to, userinfo, protocol, ticket)
    }

    /// The loopback address it listens on.
    #[allow(dead_code)]
    pub fn address(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.running.local_addr().port()))
    }

    /// Stops the server and gives all its lines.
    pub fn stop(mut self) -> Vec<(bool, String)> {
        self.running.stop().expect("server stops");
        self.lines.extend(self.logged.try_iter());
        self.lines
    }
}

/// A client that only sends commands: it acknowledges what the server sends, and reads
/// only the count of map starts, which its `spawn` must give back.
pub struct Client {
    sock: UdpSocket,
    to: SocketAddr,
    chan: Netchan,
    spawncount: Option<u32>,
    /// The split packet being put together: its number, and the pieces that came.
    split: (u32, Vec<Option<Vec<u8>>>),
    /// Everything the server's messages held.
    pub heard: Vec<u8>,
    /// Sends a usercmd with every pump, without which the game does not think for the
    /// player and so never spawns it.
    pub moves: bool,
    /// Where the player looks (up and down, around) and the buttons held, with `moves`.
    pub aim: ([f32; 2], u16),
}

impl Client {
    fn connect(to: SocketAddr, userinfo: &str) -> Client {
        match Client::connect_as(to, userinfo, 48, &[0; 16]) {
            Ok(client) => client,
            Err(told) => panic!("connection reply: {told:?}"),
        }
    }

    fn connect_as(
        to: SocketAddr,
        userinfo: &str,
        protocol: u8,
        ticket: &[u8],
    ) -> Result<Client, String> {
        let sock = UdpSocket::bind("127.0.0.1:0").expect("a socket");
        sock.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a timeout");
        sock.send_to(b"\xff\xff\xff\xffgetchallenge\n", to)
            .expect("ask for a challenge");
        let mut reply = [0; 4096];
        let (len, _) = sock.recv_from(&mut reply).expect("a challenge");
        assert_eq!(reply[4], b'A', "S2C_CHALLENGE");
        let challenge = std::str::from_utf8(&reply[5..len])
            .expect("challenge text")
            .split_ascii_whitespace()
            .nth(1)
            .expect("challenge number")
            .to_string();
        let mut connect = vec![0xff; 4];
        connect.extend_from_slice(
            format!(
                "connect {protocol} {challenge} \"\\prot\\3\\raw\\steam\\cdkey\\{}\" \
                 \"{userinfo}\"\n",
                "0".repeat(32)
            )
            .as_bytes(),
        );
        connect.extend_from_slice(ticket);
        sock.send_to(&connect, to).expect("connect");
        let (len, _) = sock.recv_from(&mut reply).expect("an answer");
        if reply[4] != b'B' {
            return Err(String::from_utf8_lossy(&reply[4..len]).into_owned());
        }
        sock.set_nonblocking(true).expect("nonblocking");
        let SocketAddr::V4(v4) = to else {
            panic!("an IPv4 server")
        };
        let mut chan = Netchan::new(PathBuf::new(), 1024);
        chan.addr = SocketAddrV4::new(*v4.ip(), v4.port());
        Ok(Client {
            sock,
            to,
            chan,
            spawncount: None,
            split: (0, Vec::new()),
            heard: Vec::new(),
            moves: false,
            aim: ([0.0; 2], 0),
        })
    }

    /// Takes what came and answers it.
    pub fn pump(&mut self) {
        let mut buf = [0; 65536];
        while let Ok((len, _)) = self.sock.recv_from(&mut buf) {
            let Some(data) = self.join_split(&buf[..len]) else {
                continue;
            };
            if data.starts_with(&[0xff; 4]) {
                continue;
            }
            let mut packet = NetMessage::new(data);
            // A packet of fragments alone leaves no payload, but may complete a message.
            let payload = self.chan.process(&mut packet);
            let mut whole = NetMessage::new(Vec::new());
            if self.chan.copy_normal_fragments(&mut whole) {
                self.read(&whole.data);
            }
            if payload {
                self.read(&packet.data);
            }
        }
        let message = if self.moves {
            self.idle_move()
        } else {
            Vec::new()
        };
        if let Some(packet) = self.chan.transmit(&message) {
            self.sock.send_to(&packet, self.to).expect("send");
        }
    }

    /// clc_move with one usercmd of 10 ms.
    fn idle_move(&mut self) -> Vec<u8> {
        let sequence = self.chan.outgoing_sequence() as i32;
        let ([pitch, yaw], buttons) = self.aim;
        let turn = |angle: f32| (angle.rem_euclid(360.0) * 65536.0 / 360.0) as u16;
        // One byte of the mask, with the fields 1 to 4 of usercmd_t: msec, the yaw, the
        // pitch and the buttons. The fields follow, the lowest bit first.
        let mut bits = 1 | 0b11110 << 3 | 10 << 11;
        for (i, field) in [turn(yaw), turn(pitch), buttons].into_iter().enumerate() {
            bits |= u128::from(field) << (19 + 16 * i);
        }
        // Loss, backups, new commands.
        let mut body = vec![0, 0, 1];
        body.extend_from_slice(&bits.to_le_bytes()[..9]);
        let checksum = gs_proto::crc::com_block_sequence_crc_byte(&body, body.len(), sequence);
        gs_proto::munge::com_munge(&mut body, sequence);
        let mut message = vec![2, body.len() as u8, checksum];
        message.extend_from_slice(&body);
        message
    }

    /// A datagram of more than 1400 bytes comes split (NET_SendLong). Without its pieces
    /// the client never acknowledges the reliable part, and the server sends it for ever.
    /// Gives the whole datagram once it is there.
    fn join_split(&mut self, datagram: &[u8]) -> Option<Vec<u8>> {
        if !datagram.starts_with(&[0xfe, 0xff, 0xff, 0xff]) {
            return Some(datagram.to_vec());
        }
        let sequence = u32::from_le_bytes(datagram[4..8].try_into().expect("four bytes"));
        let (number, count) = (datagram[8] >> 4, datagram[8] & 15);
        if self.split.0 != sequence || self.split.1.len() != usize::from(count) {
            self.split = (sequence, vec![None; usize::from(count)]);
        }
        self.split.1[usize::from(number)] = Some(datagram[9..].to_vec());
        if self.split.1.iter().any(Option::is_none) {
            return None;
        }
        Some(self.split.1.drain(..).flatten().flatten().collect())
    }

    fn read(&mut self, data: &[u8]) {
        self.heard.extend_from_slice(data);
        // svc_serverinfo and the protocol, then the count.
        let found = data
            .windows(9)
            .find(|w| matches!(w[..5], [11, 47 | 48, 0, 0, 0]));
        if let Some(w) = found {
            self.spawncount = Some(u32::from_le_bytes([w[5], w[6], w[7], w[8]]));
        }
    }

    /// Whether a message held `text`.
    pub fn has(&self, text: &str) -> bool {
        let text = text.as_bytes();
        self.heard.windows(text.len()).any(|w| w == text)
    }

    /// Pumps until a message holds `text`.
    pub fn expect(&mut self, text: &str) {
        let start = Instant::now();
        while !self.has(text) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the client never got {text:?}: {:?}",
                String::from_utf8_lossy(&self.heard[self.heard.len().saturating_sub(600)..])
            );
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
        self.heard.clear();
    }

    /// Sends an answer to the server's question `id` about the cvar `name`.
    pub fn answer_cvar(&mut self, id: i32, name: &str, value: &str) {
        let mut message = vec![11];
        message.extend_from_slice(&id.to_le_bytes());
        for text in [name, value] {
            message.extend_from_slice(text.as_bytes());
            message.push(0);
        }
        self.chan.write(&message);
        self.pump();
    }

    /// Sends a command, as typed in a client's console.
    pub fn send(&mut self, command: &str) {
        let mut message = vec![3];
        message.extend_from_slice(command.as_bytes());
        message.push(0);
        self.chan.write(&message);
        self.pump();
    }

    /// Enters the game, so that the server has a player for this client.
    pub fn join(&mut self) {
        self.send("new");
        let start = Instant::now();
        while self.spawncount.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "no serverinfo");
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
        let count = self.spawncount.unwrap_or_default();
        // No map CRC, munged: a client with a wrong one is dropped after some seconds.
        let mut crc = [0; 4];
        com_munge2(&mut crc, (-1 - count as i32) & 0xff);
        self.send(&format!("spawn {count} {}", i32::from_le_bytes(crc)));
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
    }
}
