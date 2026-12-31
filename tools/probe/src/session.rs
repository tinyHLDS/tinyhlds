//! One headless session: challenge, connect, signon, then scripted usercmds.

use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gs_proto::crc::com_block_sequence_crc_byte;
use gs_proto::md5::md5;
use gs_proto::munge::com_munge;
use gs_proto::netchan::{NetMessage, Netchan};

use crate::consistency;
use crate::mapcrc;
use crate::play::{PlayFile, Step, Usercmd};
use crate::proto::{image_fields, usercmd_image, write_usercmd, Ctx, Frame, Tables};
use crate::script::{Logo, Script};
use crate::split::{SplitAssembler, SPLIT_FLAG};
use crate::transcript::{hex, Event, Transcript};

/// Protocol version the server must speak (PROTOCOL_VERSION).
pub const PROTOCOL: u32 = 48;
/// Delta packets the run must decode before it counts as a pass.
pub const TARGET_DELTA_FRAMES: usize = 100;
/// Fragment size of a client netchan before the server raises it (CLIENT_FRAGMENT_SIZE_ONCONNECT).
/// Must stay below MAX_RELIABLE_PAYLOAD plus a fragment header, or the reliable batch never fits.
const CLIENT_FRAGMENT_SIZE: usize = 128;
/// How long a handshake waits for an answer, and how often it asks again in that time.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_RESEND: Duration = Duration::from_secs(1);
/// The earlier usercmds that each packet of a client on a bad line repeats: the most that a
/// client may set with cl_cmdbackup. With so many no usercmd is lost for good, so both servers
/// run the same walk.
const CMD_BACKUP: usize = 8;
/// On a bad line a numbered command goes with every so many usercmds. The game knows no such
/// command and says so in a reliable message: the numbers show that nothing got lost or came
/// twice, in both directions.
const NUMBERED_EVERY: usize = 10;
/// The name of such a command, before its number.
pub const NUMBERED: &str = "weather";
/// How long a client on a bad line stays after its walk: what was lost is sent again in that time.
const WEATHER_REST: Duration = Duration::from_secs(4);
/// How much time of late usercmds `--weather` makes up for at once.
const MAX_CATCH_UP: Duration = Duration::from_millis(200);
/// Delay from `specmode 2` to `jointeam`, and from `jointeam` to `joinclass`. These are the timings
/// the Xash client used against the original server.
const JOIN_DELAY: Duration = Duration::from_secs(3);
const CLASS_DELAY: Duration = Duration::from_secs(1);
/// How long the player may stay dead, spectating or frozen after `joinclass`.
/// CS spawns a late joiner at the next round start, and the freeze period
/// follows it, so this covers a round and the freeze.
const ALIVE_TIMEOUT: Duration = Duration::from_secs(30);
/// Player maxspeed while the CS freeze period holds the player still
/// (CBasePlayer::ResetMaxSpeed). Above it the player can walk.
const FREEZE_MAXSPEED: f32 = 1.0;
/// FL_SPECTATOR in the player's flags.
const FL_SPECTATOR: i32 = 1 << 26;
/// FL_ONGROUND in the player's flags.
const FL_ONGROUND: i32 = 1 << 9;
/// How long a replay waits for the sign-on.
const SIGNON_TIMEOUT: Duration = Duration::from_secs(30);
/// The server time at which a replay starts its steps. The round clock runs from the start of the
/// map, so every server must get the same step at the same time of its own. The intro camera moves
/// on 6 s after the spawn (CBasePlayer::JoiningThink), which is at 11.4 to 12 here: a client that
/// joins a team in its first seconds does so before that.
const REPLAY_START: f32 = 9.5;
/// How long a replay stays after its last packet, so that the last clientdata is the
/// state that all its commands left behind.
const REPLAY_REST: Duration = Duration::from_millis(1500);
/// Datagrams taken from the socket per pump, so the loop keeps sending acks.
const MAX_PACKETS_PER_PUMP: usize = 16;

const SVC_TIME: u8 = 7;
pub(crate) const SVC_CUSTOMIZATION: u8 = 46;
const CLC_NOP: u8 = 1;
const CLC_MOVE: u8 = 2;
const CLC_STRINGCMD: u8 = 3;
const CLC_DELTA: u8 = 4;
const CLC_RESOURCELIST: u8 = 5;
/// Clientdata samples in a row with the same origin z before the walk starts.
const SETTLE_SAMPLES: u32 = 20;

/// Milliseconds per idle usercmd: one client frame at `cmdrate` usercmds a second.
fn idle_msec(cmdrate: u32) -> u8 {
    (1000 / cmdrate.max(1)).clamp(1, 255) as u8
}

/// Outcome of a run: the transcript and how far the session got.
pub struct Outcome {
    pub transcript: Transcript,
    pub spawned: bool,
    pub delta_frames: usize,
    pub error: Option<String>,
}

/// What the server sent to one session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinkStats {
    /// Server datagrams received.
    pub packets_in: u64,
    pub bytes_in: u64,
    /// Server packet sequences that never arrived: the gaps before the newest one.
    pub drops: u64,
}

/// The sequence in one netchan header word. Bit 31 is the reliable flag and bit 30 marks a reliable
/// fragment; Netchan_Process strips both, so the sequence is the low 30 bits. Keeping bit 30 makes
/// a sequence that toggles it look like a gap or hide the packets after it.
fn header_seq(word: &[u8]) -> u32 {
    u32::from_le_bytes([word[0], word[1], word[2], word[3]]) & 0x3fff_ffff
}

/// Whether a run goes on after a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Done,
}

impl Play {
    /// Whether every command of the script was sent and is acknowledged.
    fn walked(&self) -> bool {
        self.state.phase == Phase::Playing && self.state.cmd_index >= self.cmds.len()
    }
}

/// The state of one scripted run between steps.
pub struct Play {
    state: Stage,
    extent: usize,
    usercmd: gs_proto::delta::Delta,
    next_cmd: Instant,
    cmds: Vec<Input>,
    /// Deadline for the signon and spawn wait; `None` when there is no deadline.
    until: Option<Instant>,
    /// Whether the run ends once the walk is acknowledged. A swarm client never walks.
    finish_after_walk: bool,
    /// Whether the client repeats its last usercmds, for a line that loses packets.
    weather: bool,
    /// The usercmds sent so far, the newest last, as many as are repeated.
    sent: Vec<Vec<u8>>,
}

pub struct Session {
    /// Game directory (the one holding delta.lst), where the checked files live.
    game_dir: PathBuf,
    sock: UdpSocket,
    chan: Netchan,
    ctx: Ctx,
    /// Next netchan outgoing sequence. The header of our n-th packet carries n.
    out_seq: u32,
    pub(crate) transcript: Transcript,
    /// Whether decoded events go into the transcript. A swarm client keeps only the counts.
    record: bool,
    last_send: Instant,
    /// Scripted usercmds in flight: (packet sequence, command index), oldest first.
    cmd_packets: VecDeque<(u32, u32)>,
    link: LinkStats,
    /// Sequence of the newest server packet, for the drop count.
    last_in_seq: Option<u32>,
    /// Delta frames decoded so far.
    delta_count: usize,
    /// Reason from the server's svc_disconnect.
    disconnected: Option<String>,
    /// Joins split pieces back into the packet the netchan reads.
    split: SplitAssembler,
    pub(crate) logo: Option<Logo>,
    /// Whether the session downloads each logo of another player that it hears of, as a client
    /// does.
    pub(crate) downloads: bool,
    /// The logos that were downloaded, with their names.
    pub(crate) files: Vec<(String, Vec<u8>)>,
}

impl Session {
    /// A session sending from `local`, so each swarm client has its own source address.
    pub fn bind(
        local: SocketAddr,
        server: SocketAddr,
        lst_text: &str,
        game_dir: PathBuf,
    ) -> Result<Self, String> {
        let sock = UdpSocket::bind(local).map_err(|e| format!("bind {local}: {e}"))?;
        sock.connect(server).map_err(|e| format!("connect: {e}"))?;
        sock.set_read_timeout(Some(Duration::from_millis(1)))
            .map_err(|e| e.to_string())?;
        let tables = Tables::load(lst_text)?;
        Ok(Self {
            game_dir,
            sock,
            chan: Netchan::new(PathBuf::from("/tmp"), CLIENT_FRAGMENT_SIZE),
            ctx: Ctx::new(tables),
            out_seq: 1,
            transcript: Transcript {
                server: server.to_string(),
                events: Vec::new(),
                map_crc: None,
            },
            record: true,
            last_send: Instant::now(),
            cmd_packets: VecDeque::new(),
            link: LinkStats::default(),
            last_in_seq: None,
            delta_count: 0,
            disconnected: None,
            split: SplitAssembler::default(),
            logo: None,
            downloads: false,
            files: Vec::new(),
        })
    }

    /// Switches the socket to non-blocking reads, for a loop that steps many sessions.
    pub fn set_nonblocking(&self) -> Result<(), String> {
        self.sock.set_nonblocking(true).map_err(|e| e.to_string())
    }

    /// Stops keeping decoded events; the counts stay.
    pub fn without_transcript(mut self) -> Self {
        self.record = false;
        self.ctx.keep_raw = false;
        self
    }

    pub fn spawned(&self) -> bool {
        self.ctx.spawned
    }

    pub fn disconnected(&self) -> Option<&str> {
        self.disconnected.as_deref()
    }

    pub fn link(&self) -> LinkStats {
        self.link
    }

    /// Adds an event to the transcript, unless this session keeps none.
    fn note(&mut self, ev: Event) {
        if self.record {
            self.transcript.events.push(ev);
        }
    }

    fn send_oob(&self, payload: &[u8]) -> Result<(), String> {
        let mut pkt = vec![0xff, 0xff, 0xff, 0xff];
        pkt.extend_from_slice(payload);
        self.send(&pkt)
    }

    fn send(&self, pkt: &[u8]) -> Result<(), String> {
        self.sock
            .send(pkt)
            .map(|_| ())
            .map_err(|e| format!("send: {e}"))
    }

    /// The next datagram. A split piece is held until its packet is whole, and
    /// the joined packet is returned instead. `None` when nothing more is waiting.
    fn recv(&mut self) -> Option<Vec<u8>> {
        read_datagram(&self.sock, &mut self.split)
    }

    /// Sends `request` until `answer` finds what it wants in a connectionless packet: the request
    /// or its answer can be lost on the way. `what` names it in the error.
    fn ask<T>(
        &mut self,
        request: &[u8],
        what: &str,
        answer: impl Fn(&str) -> Option<Result<T, String>>,
    ) -> Result<T, String> {
        let start = Instant::now();
        let mut asked: Option<Instant> = None;
        while start.elapsed() < HANDSHAKE_TIMEOUT {
            if asked.is_none_or(|at| at.elapsed() > HANDSHAKE_RESEND) {
                self.send_oob(request)?;
                asked = Some(Instant::now());
            }
            let Some(p) = self.recv() else {
                continue;
            };
            if p.len() > 5 && p[..4] == [0xff; 4] {
                if let Some(found) = answer(&String::from_utf8_lossy(&p[4..])) {
                    return found;
                }
            }
        }
        Err(format!("no {what} from server"))
    }

    /// The server's challenge for this address, which `connect` and `rcon` carry.
    fn challenge(&mut self) -> Result<u32, String> {
        self.ask(b"getchallenge\n", "challenge", |text| {
            let number = || text.split_whitespace().nth(1)?.parse().ok();
            text.starts_with('A')
                .then(|| number().ok_or("bad challenge reply".into()))
        })
    }

    /// Steps 1 and 2 of the handshake: getchallenge, then connect with `userinfo` and
    /// the placeholder ticket of a player, or of a proxy. Returns the userid.
    pub fn handshake(&mut self, userinfo: &str) -> Result<u32, String> {
        let challenge = self.challenge()?;
        self.ctx.proxy = userinfo.contains("\\*hltv\\");
        let protinfo = if self.ctx.proxy {
            // Auth protocol 2, which only a proxy may use: 32 characters of `raw`, no cdkey.
            format!("\\prot\\2\\unique\\-1\\raw\\{}", "0".repeat(32))
        } else {
            // Auth protocol 3 (Steam): the server accepts the literal raw value "steam" under sv_lan; 32-hex cdkey placeholder.
            format!("\\prot\\3\\raw\\steam\\cdkey\\{}", "0".repeat(32))
        };
        let connect = format!("connect {PROTOCOL} {challenge} \"{protinfo}\" \"{userinfo}\"\n");
        // Auth protocol 3 reads a binary ticket after the command string; the placeholder is 16 zero bytes.
        let mut pkt = connect.into_bytes();
        pkt.extend_from_slice(&[0u8; 16]);
        let userid = self.ask(&pkt, "connection reply", |text| {
            if let Some(rest) = text.strip_prefix('B') {
                let userid = rest.split_whitespace().next();
                let userid = userid.and_then(|t| t.parse().ok());
                return Some(userid.ok_or("bad connection reply".into()));
            }
            let refused = text.starts_with('j') || text.contains("reject");
            refused.then(|| Err(format!("server refused: {}", text.trim())))
        })?;
        self.note(Event::Connected { userid });
        // The server starts a new channel for this connection, also for a client that it knows.
        self.chan = Netchan::new(PathBuf::from("/tmp"), CLIENT_FRAGMENT_SIZE);
        self.out_seq = 1;
        self.last_in_seq = None;
        self.cmd_packets.clear();
        self.ctx.reset_for_new_map();
        Ok(userid)
    }

    /// Sends one netchan packet: reliable stringcmds (queued via `chan.write`)
    /// plus the unreliable `body`.
    fn send_packet(&mut self, body: &[u8]) -> Result<(), String> {
        let pkt = self
            .chan
            .transmit(body)
            .ok_or("netchan refused to transmit (overflow)")?;
        self.out_seq += 1;
        self.last_send = Instant::now();
        self.send(&pkt)
    }

    /// The idle packet. It names the last entity frame with clc_delta, as the
    /// client does on every move packet; without it the server keeps sending
    /// full entity updates and no delta frame arrives.
    fn nop_body(&self) -> Vec<u8> {
        match self.ctx.valid_frame {
            Some(seq) => vec![CLC_DELTA, seq, CLC_NOP],
            None => vec![CLC_NOP],
        }
    }

    pub(crate) fn stringcmd(&mut self, cmd: &str) {
        let mut msg = vec![CLC_STRINGCMD];
        msg.extend_from_slice(cmd.as_bytes());
        msg.push(0);
        self.chan.write(&msg);
    }

    /// CL_SendResourceListBlock: the list of the player's own files, which is the logo.
    fn announce_logo(&mut self, logo: Logo) {
        let file = logo.file();
        let mut msg = [&[CLC_RESOURCELIST, 1, 0][..], b"tempdecal.wad\0\x03\0\0"].concat();
        msg.extend((file.len() as u32).to_le_bytes());
        // RES_CUSTOM.
        msg.push(1 << 2);
        msg.extend(md5(&file));
        self.chan.write(&msg);
    }

    fn upload_logo(&mut self, logo: Logo) {
        let file = logo.file();
        let hash: String = md5(&file).iter().map(|b| format!("{b:02x}")).collect();
        let name = format!("!MD5{hash}");
        self.chan.create_file_fragments_from_buffer(&name, &file);
        self.chan.frag_send();
    }

    /// Drains every datagram that is waiting, decoding server messages.
    /// Returns the events, and records errors on the transcript.
    /// Returns how many datagrams were read. At most `MAX_PACKETS_PER_PUMP`
    /// are taken per call so that the sender keeps running under a steady stream.
    fn pump(&mut self, state: &mut Stage) -> Result<usize, String> {
        let mut received = 0;
        while received < MAX_PACKETS_PER_PUMP {
            let Some(p) = self.recv() else { break };
            received += 1;
            if p.len() < 4 || p[..4] == [0xff; 4] {
                continue;
            }
            let seq = header_seq(&p[0..4]);
            // The header's second word acknowledges our last packet the server received.
            let ack = header_seq(&p[4..8]);
            self.count_in(seq, p.len());
            let mut msg = NetMessage::new(p);
            let mut messages = Vec::new();
            if self.chan.process(&mut msg) && !msg.data.is_empty() {
                messages.push(msg);
            }
            // A packet that is not used any further can still bring the last fragment.
            if self
                .chan
                .copy_file_fragments(&mut NetMessage::new(Vec::new()))
            {
                let file = self.chan.tempbuffer.take().unwrap_or_default();
                let name = self.chan.incoming_filename.clone();
                self.files.push((name, file));
            }
            let mut whole = NetMessage::new(Vec::new());
            if self.chan.copy_normal_fragments(&mut whole) {
                messages.push(whole);
            }
            for msg in &messages {
                self.read_message(msg, seq, state)?;
            }
            if messages.is_empty() {
                continue;
            }
            let mut acked = None;
            while let Some(&(pkt, cmd)) = self.cmd_packets.front() {
                if pkt > ack {
                    break;
                }
                acked = Some(cmd);
                self.cmd_packets.pop_front();
            }
            if let Some(cmd) = acked {
                self.note(Event::CmdAck { cmd });
            }
        }
        Ok(received)
    }

    /// Decodes one message of the packet `seq`, and answers it.
    fn read_message(
        &mut self,
        msg: &NetMessage,
        seq: u32,
        state: &mut Stage,
    ) -> Result<(), String> {
        // Start from the previous frame: a packet that omits clientdata or
        // entities keeps the state it had.
        self.ctx.cur = match self.ctx.last_frame.and_then(|k| self.ctx.frames.get(&k)) {
            Some(f) => f.clone(),
            None => Frame::default(),
        };
        let start = msg.readcount;
        let key = (seq & 0xff) as u8;
        let (mut events, derr) = self.ctx.decode(&msg.data, start);
        for ev in &mut events {
            match ev {
                Event::Svc { svc: SVC_TIME, .. } => break,
                Event::Svc { reliable, .. } => *reliable = true,
                _ => {}
            }
        }
        let frame = std::mem::take(&mut self.ctx.cur);
        self.ctx.frames.insert(key, frame);
        self.ctx.last_frame = Some(key);
        if events
            .iter()
            .any(|e| matches!(e, Event::PacketEntities { .. }))
        {
            self.ctx.valid_frame = Some(key);
        }
        for ev in events {
            if matches!(ev, Event::PacketEntities { delta: true, .. }) {
                self.delta_count += 1;
            }
            if let Event::Other { svc: 2, name } = &ev {
                if let Some(reason) = name.strip_prefix("disconnect: ") {
                    self.disconnected.get_or_insert_with(|| reason.to_string());
                }
            }
            self.react(&ev, state)?;
            self.note(ev);
        }
        if let Some((svc, message)) = derr {
            self.note(Event::DecodeError {
                svc,
                message: message.clone(),
            });
            return Err(format!("decode error on svc {svc}: {message}"));
        }
        Ok(())
    }

    /// Counts one server datagram. A sequence that skips ahead counts the skipped ones as drops.
    fn count_in(&mut self, seq: u32, len: usize) {
        self.link.packets_in += 1;
        self.link.bytes_in += len as u64;
        match self.last_in_seq {
            Some(prev) if seq > prev => {
                self.link.drops += u64::from(seq - prev - 1);
                self.last_in_seq = Some(seq);
            }
            None => self.last_in_seq = Some(seq),
            Some(_) => {}
        }
    }

    /// Signon driver: the GoldSrc command sequence new, sendres, spawn, sendents.
    fn react(&mut self, ev: &Event, state: &mut Stage) -> Result<(), String> {
        match ev {
            Event::Time { time } => state.server_time = *time,
            // The message ends with the MD5 of the logo.
            Event::Svc { svc, raw, .. } if *svc == SVC_CUSTOMIZATION && self.downloads => {
                let md5_text = &raw[raw.len().saturating_sub(32)..];
                if self.logo.map(|logo| hex(&md5(&logo.file()))).as_deref() != Some(md5_text) {
                    self.stringcmd(&format!("dlfile !MD5{md5_text}"));
                }
            }
            Event::Serverinfo {
                spawncount,
                gamedir,
                map,
                ..
            } if state.phase == Phase::Connected => {
                state.spawncount = *spawncount;
                let crc = self.map_crc(gamedir, map)?;
                state.spawn_crc = mapcrc::spawn_value(crc, *spawncount);
                self.transcript.map_crc = Some(crc);
                state.phase = Phase::Resources;
                self.stringcmd("sendres");
            }
            Event::Resourcelist { .. } if state.phase == Phase::Resources => {
                if let Some(logo) = self.logo {
                    self.announce_logo(logo);
                    // Ahead of `spawn`: the server clears what it has not sent yet when it reads
                    // that, so a request for the logo would be lost with it.
                    self.send_packet(&self.nop_body())?;
                }
                if let Some(list) = self.ctx.consistency.clone() {
                    let msg = consistency::reply(
                        &self.ctx.resources,
                        &list,
                        state.spawncount,
                        &self.game_dir,
                    )?;
                    self.chan.create_fragments(&msg);
                }
                state.phase = Phase::Spawning;
                let cmd = format!("spawn {} {}", state.spawncount, state.spawn_crc);
                self.stringcmd(&cmd);
            }
            Event::Signonnum { value: 1 } if state.phase == Phase::Spawning => {
                state.phase = Phase::Entities;
                self.stringcmd("VModEnable 1");
                self.stringcmd("sendents");
            }
            // The server never sends signonnum 2 in protocol 48: the client is in the
            // game once the first packet entities arrive after sendents.
            Event::PacketEntities { .. } if state.phase == Phase::Entities => {
                state.phase = Phase::Playing;
                self.ctx.spawned = true;
                if !state.replay {
                    self.stringcmd("specmode 2");
                    state.join_at = Some(Instant::now() + JOIN_DELAY);
                }
            }
            // A level change: the server keeps the slot and sends "reconnect", as
            // SV_BuildReconnect does. The probe starts sign-on again with `new`;
            // the join and the walk then follow the new map's spawn.
            Event::Stufftext { text } if text.trim() == "reconnect" => {
                state.reconnects += 1;
                state.phase = Phase::Connected;
                state.join_at = None;
                state.class_at = None;
                state.class_sent_at = None;
                state.origin_z = None;
                state.still = 0;
                state.dropped = false;
                state.settled = false;
                self.ctx.reset_for_new_map();
                self.cmd_packets.clear();
                self.stringcmd("new");
            }
            Event::Stufftext { text } if text.starts_with("upload ") => {
                if let Some(logo) = self.logo {
                    self.upload_logo(logo);
                }
            }
            Event::Clientdata {
                origin,
                velocity,
                deadflag,
                flags,
                maxspeed,
                ..
            } => {
                state.alive = *deadflag == 0 && flags & FL_SPECTATOR == 0;
                state.maxspeed = *maxspeed;
                // Settle: the player drops onto the floor from the spawn before the walk.
                // A run before the first change is not a settle: the server may not
                // have simulated the spawn yet. A player still falling is not settled
                // either, and neither is one held in the air by the round freeze. The spawns of
                // cs_office are so low that a player stands before his first clientdata.
                if state.origin_z == Some(origin[2]) && velocity[2] == 0.0 && state.walk_ready() {
                    if state.dropped || flags & FL_ONGROUND != 0 {
                        state.still += 1;
                    }
                } else {
                    // A change is a real drop only while the player falls; a stale spawn
                    // sample that moves by a hair is not.
                    state.dropped |= state.origin_z.is_some() && velocity[2] != 0.0;
                    state.still = 0;
                    state.origin_z = Some(origin[2]);
                }
                if state.still >= SETTLE_SAMPLES {
                    state.settled = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The value for `spawn`: the CRC of the map file the server loaded,
    /// read from the game directory (the one holding delta.lst).
    /// The map file's CRC, before the spawncount munge that `spawn` carries.
    fn map_crc(&self, gamedir: &str, map: &str) -> Result<u32, String> {
        // The server sends the model path, for example maps/de_dust2.bsp.
        if !map.starts_with("maps/") || !map.ends_with(".bsp") || map.contains("..") {
            return Err(format!("serverinfo names a bad map: {map:?}"));
        }
        let path = self.game_dir.join(map);
        mapcrc::map_crc(&path, gamedir)
    }

    /// Runs the whole session: handshake, signon, usercmds, then listens
    /// until enough delta frames arrive or the deadline passes.
    pub fn run(mut self, script: &Script) -> Outcome {
        self.logo = script.logo;
        if let Err(e) = self.handshake(&script.userinfo.info()) {
            return self.finish(false, Some(e));
        }
        let mut play = match self.begin(script, true) {
            Ok(p) => p,
            Err(e) => return self.finish(false, Some(e)),
        };
        let mut error = None;
        loop {
            match self.step(script, &mut play) {
                Ok(Flow::Continue) => std::thread::sleep(Duration::from_millis(1)),
                Ok(Flow::Done) => {
                    if script.weather && play.walked() {
                        error = self.rest(script, &mut play).err();
                    }
                    break;
                }
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        self.close(error)
    }

    /// Stays in the game for `WEATHER_REST` after the walk, then notes how it ended.
    fn rest(&mut self, script: &Script, play: &mut Play) -> Result<(), String> {
        let (start, before) = (Instant::now(), self.link.packets_in);
        play.finish_after_walk = false;
        play.until = None;
        while start.elapsed() < WEATHER_REST && self.disconnected.is_none() {
            self.step(script, play)?;
            std::thread::sleep(Duration::from_millis(1));
        }
        self.note_end(before);
        Ok(())
    }

    /// Starts the signon after a handshake: `new`, then the first packet.
    /// `walk` is true for a scripted walk: it sets the signon deadline and ends the run
    /// once the walk is acknowledged. A run without it lasts until the caller stops it.
    pub fn begin(&mut self, script: &Script, walk: bool) -> Result<Play, String> {
        self.stringcmd("new");
        self.send_packet(&[])?;
        let extent = Tables::extent("usercmd_t").map_err(|e| e.0)?;
        let usercmd = self.ctx.tables.usercmd.clone();
        let mut cmds: Vec<Input> = Vec::new();
        for m in &script.moves {
            for _ in 0..m.cmds {
                cmds.push(Input {
                    msec: m.msec,
                    forward: m.forward,
                    side: m.side,
                    up: m.up,
                    yaw: m.yaw,
                    pitch: m.pitch,
                    buttons: m.buttons,
                    impulse: m.impulse,
                });
            }
        }
        // The deadline covers signon and the spawn wait, and restarts when the
        // walk starts: a slow spawn (the round freeze) must not cut the walk short.
        Ok(Play {
            state: Stage::default(),
            extent,
            usercmd,
            next_cmd: Instant::now(),
            cmds,
            until: walk
                .then(|| Instant::now() + Duration::from_secs(script.deadline_secs.unwrap_or(60))),
            finish_after_walk: walk,
            weather: script.weather,
            sent: Vec::new(),
        })
    }

    /// One pass of the session: read what arrived, then send the due usercmd or nop.
    pub fn step(&mut self, script: &Script, play: &mut Play) -> Result<Flow, String> {
        if play.until.is_some_and(|u| Instant::now() > u) {
            return Ok(Flow::Done);
        }
        let received = self.pump(&mut play.state)?;
        self.advance_join(script, &mut play.state, Instant::now())?;
        if let Some(rcon) = script.rcon.as_ref() {
            if !play.state.rcon_sent
                && play.state.phase == Phase::Playing
                && play.state.cmd_index >= rcon.after_cmd as usize
            {
                play.state.rcon_sent = true;
                self.rcon(&rcon.password, &rcon.command)?;
            }
        }
        if play.state.phase == Phase::Playing {
            // The server runs PreThink, and with it JoiningThink, only for
            // usercmds it receives: a client sends one every frame from
            // spawn on. Zero input until the player is alive.
            // In lockstep a scripted command waits for the ack of the one before it.
            let may_send = !script.lockstep || self.cmd_packets.is_empty();
            if Instant::now() >= play.next_cmd && may_send {
                let idle = Input::idle(idle_msec(script.userinfo.cl_cmdrate));
                let (input, scripted) = if play.state.walk_ready()
                    && play.state.settled
                    && play.state.cmd_index < play.cmds.len()
                {
                    if play.state.cmd_index == 0 {
                        play.until = Some(Instant::now() + Duration::from_secs(60));
                    }
                    let input = play.cmds[play.state.cmd_index];
                    if let Some(say) = script
                        .say
                        .iter()
                        .find(|s| s.after_cmd as usize == play.state.cmd_index)
                    {
                        self.stringcmd(&format!("say \"{}\"", say.text));
                    }
                    if play.weather && play.state.cmd_index.is_multiple_of(NUMBERED_EVERY) {
                        let number = play.state.cmd_index / NUMBERED_EVERY;
                        self.stringcmd(&format!("{NUMBERED}{number}"));
                    }
                    play.state.cmd_index += 1;
                    (input, Some(play.state.cmd_index as u32 - 1))
                } else {
                    (idle, None)
                };
                let image = usercmd_image(&play.usercmd, play.extent, input.fields());
                let backup = play.sent.len();
                play.sent.push(image);
                let seq = self.out_seq as i32;
                let body = clc_move_body(&play.usercmd, &play.sent, backup, seq)?;
                let keep = if play.weather { CMD_BACKUP } else { 0 };
                play.sent.drain(..play.sent.len().saturating_sub(keep));
                // clc_delta only once a valid frame exists, as Xash3D CL_WritePacket does.
                let pre = match self.ctx.valid_frame {
                    Some(seq) => [vec![CLC_DELTA, seq], body].concat(),
                    None => body,
                };
                let pkt_seq = self.out_seq;
                self.send_packet(&pre)?;
                if let Some(cmd) = scripted {
                    self.note(Event::Usercmd {
                        cmd,
                        packet: pkt_seq,
                        msec: input.msec,
                        viewangles: [input.pitch, input.yaw, 0.0],
                        forward: input.forward,
                        side: input.side,
                        up: input.up,
                        buttons: input.buttons,
                    });
                    self.cmd_packets.push_back((pkt_seq, cmd));
                }
                let pace = Duration::from_millis(u64::from(input.msec.max(1)));
                play.next_cmd = if script.lockstep && scripted.is_some() {
                    Instant::now()
                } else if play.weather {
                    // The commands must add up to the time that passes. The original engine leaves
                    // out commands of a client whose time falls 0.3 s behind when a gap in the
                    // packets comes on top (CUserCmdTimeLimiter::CheckLimits).
                    let behind = Instant::now() - MAX_CATCH_UP;
                    play.next_cmd.max(behind) + pace
                } else {
                    Instant::now() + pace
                };
            }
            // Stop once every scripted usercmd is acknowledged, so the
            // transcript ends with the state after the last command.
            // After a level change it also waits for the join: the first second after the
            // second spawn is compared too.
            let reconnected = play.state.reconnects >= u32::from(script.rcon.is_some())
                && play.state.join_at.is_none();
            if play.finish_after_walk
                && play.state.cmd_index >= play.cmds.len()
                && self.cmd_packets.is_empty()
                && self.delta_frames() >= TARGET_DELTA_FRAMES
                && reconnected
            {
                return Ok(Flow::Done);
            }
        } else {
            self.keep_alive(received)?;
        }
        Ok(Flow::Continue)
    }

    /// A client without commands to send only needs to keep the netchan acked.
    fn keep_alive(&mut self, received: usize) -> Result<(), String> {
        if received > 0 || self.last_send.elapsed() >= Duration::from_millis(50) {
            self.send_packet(&self.nop_body())?;
        }
        Ok(())
    }

    /// Connects as the client of a play file and sends what it sent, at its pace.
    pub fn replay(mut self, file: &PlayFile) -> Outcome {
        match self.handshake(&file.userinfo) {
            Err(e) => self.finish(false, Some(e)),
            Ok(_) => {
                let error = self.replay_steps(file).err();
                self.close(error)
            }
        }
    }

    fn replay_steps(&mut self, file: &PlayFile) -> Result<(), String> {
        let table = self.ctx.tables.usercmd.clone();
        let mut state = Stage {
            replay: true,
            ..Stage::default()
        };
        self.stringcmd("new");
        self.send_packet(&[])?;
        let connected = Instant::now();
        while state.phase != Phase::Playing || state.server_time < REPLAY_START {
            if connected.elapsed() > SIGNON_TIMEOUT {
                return Err("no sign-on".into());
            }
            let received = self.pump(&mut state)?;
            self.keep_alive(received)?;
        }
        let start = Instant::now();
        // The usercmds sent so far, the newest last: the backup commands come from here.
        let mut sent: Vec<Vec<u8>> = Vec::new();
        // The commands that travel with the next packet.
        let mut commands: Vec<&str> = Vec::new();
        for step in &file.steps {
            let (t, moves, backup, gap) = match step {
                Step::Command { cmd, .. } => {
                    commands.push(cmd);
                    continue;
                }
                Step::Packet {
                    t,
                    moves,
                    backup,
                    gap,
                } => (*t, moves, *backup, *gap),
            };
            while start.elapsed() < Duration::from_millis(t) {
                self.pump(&mut state)?;
            }
            if self.disconnected.is_some() {
                break;
            }
            if state.phase != Phase::Playing {
                return Err("the server changed the level during the replay".into());
            }
            for _ in 0..gap {
                self.lose_packet()?;
            }
            for cmd in commands.drain(..) {
                self.stringcmd(cmd);
            }
            let body = if moves.is_empty() {
                self.nop_body()
            } else {
                let from = queue_moves(&table, moves, backup, &mut sent)?;
                let mut body = match self.ctx.valid_frame {
                    Some(seq) => vec![CLC_DELTA, seq],
                    None => Vec::new(),
                };
                body.extend(clc_move_body(
                    &table,
                    &sent[from..],
                    sent.len() - from - moves.len(),
                    self.out_seq as i32,
                )?);
                body
            };
            self.send_packet(&body)?;
        }
        let end = Instant::now();
        let before = self.link.packets_in;
        while end.elapsed() < REPLAY_REST && self.disconnected.is_none() {
            let received = self.pump(&mut state)?;
            self.keep_alive(received)?;
        }
        self.note_end(before);
        Ok(())
    }

    /// Notes the last state, and whether a packet came since the count `before`.
    fn note_end(&mut self, before: u64) {
        let last = self.ctx.last_frame.and_then(|k| self.ctx.frames.get(&k));
        let tables = &self.ctx.tables;
        let (clientdata, weapons) = last.map_or_else(Default::default, |f| {
            let weapons = f.weapons.iter();
            (
                image_fields(&tables.clientdata, &f.clientdata),
                weapons
                    .map(|(id, w)| (id.to_string(), image_fields(&tables.weapon, w)))
                    .collect(),
            )
        });
        self.note(Event::End {
            connected: self.disconnected.is_none() && self.link.packets_in > before,
            clientdata,
            weapons,
        });
    }

    /// Numbers a packet and does not send it.
    fn lose_packet(&mut self) -> Result<(), String> {
        self.out_seq += 1;
        let lost = self.chan.transmit(&[]);
        lost.map(|_| ())
            .ok_or_else(|| "netchan refused to transmit (overflow)".into())
    }

    /// Sends `command` through rcon: a challenge first, then the rcon datagram.
    fn rcon(&mut self, password: &str, command: &str) -> Result<(), String> {
        let challenge = self.challenge()?;
        self.send_oob(format!("rcon {challenge} \"{password}\" {command}\n").as_bytes())
    }

    /// Leaves the server cleanly and returns the outcome. The run ends with `error`, if any.
    pub fn close(mut self, error: Option<String>) -> Outcome {
        // Leave the server cleanly so no probe stays connected after the run.
        // The handshake succeeded before the loop, so the server holds a slot.
        // `dropclient` is the whitelisted command that drops the sender
        // (SV_Drop_f); `disconnect` is not in the server's clc command list.
        self.stringcmd("dropclient");
        let _ = self.send_packet(&self.nop_body());
        let spawned = self.ctx.spawned;
        self.finish(spawned, error)
    }

    /// Team and class join, timed as the Xash client does it. The walk starts
    /// only once the player is alive and can move: a spectator's usercmds move
    /// nothing, and a frozen player's maxspeed is 1.
    fn advance_join(
        &mut self,
        script: &Script,
        state: &mut Stage,
        now: Instant,
    ) -> Result<(), String> {
        if state.join_at.is_some_and(|at| now >= at) {
            state.join_at = None;
            if let Some(t) = script.jointeam {
                self.stringcmd(&format!("jointeam {t}"));
            }
            state.class_at = Some(now + CLASS_DELAY);
        }
        if state.class_at.is_some_and(|at| now >= at) {
            state.class_at = None;
            if let Some(c) = script.joinclass {
                self.stringcmd(&format!("joinclass {c}"));
            }
            if let Some(logo) = self.logo.filter(|logo| logo.again) {
                self.upload_logo(logo);
            }
            state.class_sent_at = Some(now);
        }
        match state.class_sent_at {
            Some(_) if state.walk_ready() => state.class_sent_at = None,
            Some(at) if now.duration_since(at) > ALIVE_TIMEOUT => {
                let unmet = if state.alive {
                    format!("maxspeed still {} (CS freeze)", state.maxspeed)
                } else {
                    "player not alive".to_string()
                };
                return Err(format!(
                    "{unmet} {}s after joinclass",
                    ALIVE_TIMEOUT.as_secs()
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn delta_frames(&self) -> usize {
        self.delta_count
    }

    fn finish(mut self, spawned: bool, error: Option<String>) -> Outcome {
        let delta_frames = self.delta_frames();
        self.transcript.events.shrink_to_fit();
        Outcome {
            transcript: self.transcript,
            spawned,
            delta_frames,
            error,
        }
    }
}

/// Adds the new usercmds of one packet to `sent`, and returns where the packet starts in it:
/// `backup` commands earlier, as far as there are any.
fn queue_moves(
    table: &gs_proto::delta::Delta,
    moves: &[Usercmd],
    backup: usize,
    sent: &mut Vec<Vec<u8>>,
) -> Result<usize, String> {
    let extent = Tables::extent("usercmd_t").map_err(|e| e.0)?;
    let from = sent.len().saturating_sub(backup);
    for cmd in moves {
        let known = |k: &String| table.fields().iter().any(|f| f.name == *k);
        if let Some(name) = cmd.keys().find(|k| !known(k)) {
            return Err(format!("usercmd_t has no field {name:?}"));
        }
        let fields = cmd.iter().map(|(k, v)| (k.as_str(), *v));
        sent.push(usercmd_image(table, extent, fields));
    }
    Ok(from)
}

/// The clc_move body (loss, backup, count, then the byte-aligned usercmds), munged with
/// packet sequence `seq`. `cmds` holds the struct images, the oldest first, each written
/// against the one before it; the first `backup` of them were sent before. A usercmd has no
/// seed field (the server seeds from the sequence).
fn clc_move_body(
    table: &gs_proto::delta::Delta,
    cmds: &[Vec<u8>],
    backup: usize,
    seq: i32,
) -> Result<Vec<u8>, String> {
    let mut payload = vec![0u8, backup as u8, (cmds.len() - backup) as u8];
    let zero = vec![0u8; cmds.first().map_or(0, Vec::len)];
    let mut from = &zero;
    for cmd in cmds {
        payload.extend_from_slice(&write_usercmd(table, from, cmd));
        from = cmd;
    }
    let size = u8::try_from(payload.len()).map_err(|_| "too many usercmds for one packet")?;
    let crc = com_block_sequence_crc_byte(&payload, payload.len(), seq);
    com_munge(&mut payload, seq);
    let mut out = vec![CLC_MOVE, size, crc];
    out.extend_from_slice(&payload);
    Ok(out)
}

/// One usercmd's inputs, as the script gives them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Input {
    msec: u8,
    forward: f32,
    side: f32,
    up: f32,
    yaw: f32,
    pitch: f32,
    buttons: u16,
    impulse: u8,
}

impl Input {
    /// The usercmd fields of delta.lst that a script sets.
    fn fields(&self) -> [(&'static str, f64); 8] {
        [
            ("msec", f64::from(self.msec)),
            ("viewangles[0]", f64::from(self.pitch)),
            ("viewangles[1]", f64::from(self.yaw)),
            ("forwardmove", f64::from(self.forward)),
            ("sidemove", f64::from(self.side)),
            ("upmove", f64::from(self.up)),
            ("buttons", f64::from(self.buttons)),
            ("impulse", f64::from(self.impulse)),
        ]
    }

    /// The input of a usercmd sent before the walk starts.
    fn idle(msec: u8) -> Self {
        Self {
            msec,
            forward: 0.0,
            side: 0.0,
            up: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            buttons: 0,
            impulse: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Connected,
    Resources,
    Spawning,
    Entities,
    Playing,
}

#[derive(Default)]
struct Stage {
    phase: Phase,
    /// A replay sends the commands of its play file only: no join of its own.
    replay: bool,
    /// The last svc_time.
    server_time: f32,
    spawncount: i32,
    /// The value sent with `spawn`, from `Session::spawn_crc`.
    spawn_crc: i32,
    cmd_index: usize,
    /// Set from the last clientdata: dead and spectating players are not alive.
    alive: bool,
    /// Maxspeed from the last clientdata.
    maxspeed: f32,
    join_at: Option<Instant>,
    class_at: Option<Instant>,
    class_sent_at: Option<Instant>,
    /// The origin z of the last clientdata, and how many samples in a row kept it.
    origin_z: Option<f32>,
    still: u32,
    /// Set once z has changed: the drop from the spawn, which the still count must follow.
    dropped: bool,
    /// Latched once z has held for SETTLE_SAMPLES samples: the walk may start.
    settled: bool,
    /// Whether the script's rcon command has been sent.
    rcon_sent: bool,
    /// Server "reconnect" stufftexts seen: each one sends the probe back to `new`.
    reconnects: u32,
}

impl Stage {
    /// True once the player is alive and out of the freeze period.
    fn walk_ready(&self) -> bool {
        self.alive && self.maxspeed > FREEZE_MAXSPEED
    }
}

/// The next datagram from `sock` with split pieces joined: a piece is held until its
/// packet is whole, and the joined packet is returned instead. `None` once the socket
/// has nothing more to read.
fn read_datagram(sock: &UdpSocket, split: &mut SplitAssembler) -> Option<Vec<u8>> {
    loop {
        let mut buf = vec![0u8; 8192];
        let n = sock.recv(&mut buf).ok()?;
        buf.truncate(n);
        if buf.len() >= 4 && buf[..4] == SPLIT_FLAG {
            if let Some(whole) = split.get_long(&buf) {
                return Some(whole);
            }
            continue;
        }
        return Some(buf);
    }
}

#[cfg(test)]
mod tests {
    use super::{clc_move_body, header_seq, queue_moves, read_datagram, Input};
    use crate::play::{PlayFile, Step, Usercmd};
    use crate::proto::{usercmd_image, Tables};
    use crate::split::{SplitAssembler, SPLIT_FLAG};
    use std::net::UdpSocket;
    use std::time::Duration;

    fn aim(pitch: f32) -> Input {
        Input {
            msec: 10,
            forward: 0.0,
            side: 0.0,
            up: 0.0,
            yaw: -90.0,
            pitch,
            buttons: 1,
            impulse: 0,
        }
    }

    /// The packets of the play file that is written by hand: each repeats the last commands.
    #[test]
    fn a_packet_of_a_play_file_repeats_the_commands_before_it() {
        let file = PlayFile::parse(include_str!("../testdata/join_and_walk.json")).unwrap();
        let tables = Tables::load(include_str!("../../../testdata/delta.lst")).unwrap();
        let table = &tables.usercmd;
        let (mut sent, mut sizes) = (Vec::new(), Vec::new());
        for step in &file.steps {
            if let Step::Packet { moves, backup, .. } = step {
                let from = queue_moves(table, moves, *backup, &mut sent).unwrap();
                sizes.push((sent.len() - from - moves.len(), moves.len()));
                clc_move_body(table, &sent[from..], sizes.last().unwrap().0, 7).unwrap();
            }
        }
        let want = [
            (0, 0),
            (0, 0),
            (0, 1),
            (1, 1),
            (2, 2),
            (2, 2),
            (2, 2),
            (2, 2),
        ];
        assert_eq!(sizes, want);
        let unknown = Usercmd::from([("speed".to_string(), 1.0)]);
        assert!(queue_moves(table, &[unknown], 0, &mut sent).is_err());
    }

    #[test]
    fn the_written_usercmd_carries_pitch_and_no_seed() {
        let tables = Tables::load(include_str!("../../../testdata/delta.lst")).unwrap();
        let extent = Tables::extent("usercmd_t").unwrap();
        let table = &tables.usercmd;
        // The pitch reaches the packet: a different pitch changes its bytes.
        let image = |pitch| usercmd_image(table, extent, aim(pitch).fields());
        let level = clc_move_body(table, &[image(0.0)], 0, 7);
        let down = clc_move_body(table, &[image(24.1)], 0, 7);
        assert_ne!(level, down);
        // The delta writer has no field for random_seed and drops it: adding it changes nothing.
        let fields = [
            ("msec", 10.0),
            ("viewangles[0]", 24.1),
            ("viewangles[1]", -90.0),
            ("buttons", 1.0),
        ];
        let plain = usercmd_image(table, extent, fields);
        let mut with_seed = fields.to_vec();
        with_seed.push(("random_seed", 4242.0));
        assert_eq!(plain, usercmd_image(table, extent, with_seed));
    }

    #[test]
    fn split_pieces_reach_the_netchan_as_one_packet() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        tx.connect(rx.local_addr().unwrap()).unwrap();
        rx.connect(tx.local_addr().unwrap()).unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();

        // A plain datagram passes through untouched.
        tx.send(b"plain").unwrap();
        let mut split = SplitAssembler::default();
        assert_eq!(read_datagram(&rx, &mut split), Some(b"plain".to_vec()));

        // Three pieces of one message, as NET_SendLong writes them (payload 1391 bytes).
        let msg: Vec<u8> = (0..1391 * 2 + 10).map(|i| (i % 251) as u8).collect();
        let seq: i32 = 7;
        for (n, chunk) in msg.chunks(1391).enumerate() {
            let mut p = SPLIT_FLAG.to_vec();
            p.extend_from_slice(&seq.to_le_bytes());
            p.push(((n as u8) << 4) | 3);
            p.extend_from_slice(chunk);
            tx.send(&p).unwrap();
        }
        assert_eq!(read_datagram(&rx, &mut split), Some(msg));
    }

    #[test]
    fn fragment_flag_is_not_part_of_the_sequence() {
        // Packets 8 and 9 of a signon burst: 8 carries the fragment flag, 9 does not.
        assert_eq!(header_seq(&0x4000_0008u32.to_le_bytes()), 8);
        assert_eq!(header_seq(&9u32.to_le_bytes()), 9);
        // The reliable bit (31) is masked too.
        assert_eq!(header_seq(&0x8000_000au32.to_le_bytes()), 10);
    }
}
