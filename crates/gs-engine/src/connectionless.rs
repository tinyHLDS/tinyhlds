//! Connectionless (out-of-band) queries: the server browser and getchallenge.
//!
//! The original server (Valve HLDS with Steam) answers A2S_INFO, A2S_PLAYER and A2S_RULES itself,
//! without a challenge; tinyhlds answers them here. The byte layouts follow the original server's
//! replies (scripts/a2s_probe.py output).

use gs_identity::Answer;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gs_hooks::surface::CvarRef;
use gs_proto::md5::md5;

use crate::cmd::Args;
use crate::cvars::Cvars;

/// The name and value pairs of A2S_RULES, as `Cvars::server_rules` gives them.
pub type Rules = Vec<(String, String)>;

const HEADER: [u8; 4] = [0xff; 4];

const A2A_PING: u8 = b'i';
const A2A_ACK: u8 = b'j';
const A2S_INFO_QUERY: &[u8] = b"TSource Engine Query";
const A2S_PLAYER: u8 = b'U';
const A2S_RULES: u8 = b'V';
const S2C_CHALLENGE: u8 = b'A';
const S2A_INFO_SOURCE: u8 = b'I';
const S2A_PLAYERS: u8 = b'D';
const S2A_RULES: u8 = b'E';
const S2A_INFO_DETAILED: u8 = b'm';
const OLD_PROTOCOL_VERSION: u8 = 47;

/// Protocol 48, the GoldSrc version this server speaks (PROTOCOL_VERSION).
pub const PROTOCOL_VERSION: u8 = 48;
/// The app id the original server reports for Counter-Strike.
const APP_ID_CS: u16 = 10;
/// SteamID of getchallenge steam without LAN mode: a public universe with account 0.
const STEAM_ID_ANON: u64 = 0x0100_0000_0000_0000;
/// SteamID of getchallenge steam in LAN mode: the public universe, instance 1, account 0.
const STEAM_ID_LAN: u64 = 0x0100_0001_0000_0000;
/// The SteamID A2S_INFO carries: an anonymous game server (universe 1, type 4) with instance and
/// account 0. Steam gives the original server a random one at each logon, which tinyhlds never has.
const STEAM_ID_ANON_GS: u64 = 0x0140_0000_0000_0000;
/// The Source 'dedicated server' and 'linux' type bytes the original server sends in A2S_INFO. The
/// Steam library answers A2S_INFO in the original, so this is not a reference port.
const SERVER_TYPE_DEDICATED: u8 = b'd';
const ENVIRONMENT_LINUX: u8 = b'l';
/// The extra data flags of A2S_INFO the original server sends: the game port (0x80), the SteamID
/// (0x10), the keywords (0x20) and the 64-bit game id (0x01).
const EDF_PORT: u8 = 0x80;
const EDF_STEAM_ID: u8 = 0x10;
const EDF_KEYWORDS: u8 = 0x20;
const EDF_GAME_ID: u8 = 0x01;
/// The game tags Steam keeps, NUL included (MAX_STEAM_TAGS_LENGTH).
const MAX_STEAM_TAGS_LENGTH: usize = 128;
/// The A2S queries Steam's game-server library answers in one host frame. The original server drops
/// the rest; this is measured, as the library is closed.
const STEAM_QUERIES_PER_FRAME: u32 = 20;

/// Values a query reply reads. The sim thread sends the ones in `LiveInfo` again when they
/// change.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerInfo {
    pub hostname: String,
    pub map: String,
    /// Basename of the game folder, e.g. `cstrike`.
    pub folder: String,
    pub game_description: String,
    pub max_players: u8,
    /// `sv_visiblemaxplayers` when set, else `max_players`.
    pub visible_max_players: u8,
    pub password: bool,
    pub port: u16,
    /// The address the server is bound to, as printed in the info reply.
    pub bind: String,
    pub version: String,
    /// The A2S_RULES list. A `Responder` built with a rules feed replaces it when the feed sends.
    pub rules: Rules,
}

/// The bytes Steam's SetServerName keeps of a name (k_cbMaxGameServerName with the NUL is 64).
/// Both originals answer A2S_INFO with 63 of a longer hostname.
const NAME_MAX: usize = 63;

/// What the net thread follows while the server runs: the A2S_INFO fields that CSteam3Server
/// gives Steam in RunFrame, and the query limits.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveInfo {
    pub hostname: String,
    pub map: String,
    /// Loading a saved game leaves one slot.
    pub max_players: u8,
    pub visible_max_players: u8,
    pub password: bool,
    pub rate: RateConfig,
    /// sv_lan, which Steam's LAN mode follows. The sim thread sends the value it had when the
    /// map started.
    pub lan: bool,
    /// The game tags, the A2S_INFO keywords.
    pub tags: String,
    /// The session with Steam, None without one.
    pub steam: Option<LiveSteam>,
    /// The `[queries]` of `identity.toml`, None without it.
    pub queries: Option<Arc<gs_identity::Queries>>,
}

/// What the net thread needs of the session with Steam.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSteam {
    /// The id Steam gave the server, 0 before the logon.
    pub id: u64,
    pub secure: bool,
    /// Takes the connectionless packets the server does not answer itself.
    pub packets: gs_steam::PacketSink,
}

impl LiveInfo {
    /// The values for the cvars in `cvars`, with `map` running. The bot count, which it gives
    /// Steam too, is counted from `PlayerEntry::bot` for each reply.
    pub fn read(cvars: &Cvars, map: &str, max_players: u8) -> Self {
        let float = |name| cvars.float(CvarRef::Name(name));
        let visible = float("sv_visiblemaxplayers") as i32;
        let password = cvars.string(CvarRef::Name("sv_password"));
        let hostname = cvars.string(CvarRef::Name("hostname"));
        let hostname = gs_proto::text::cut(hostname, NAME_MAX).into_owned();
        Self {
            hostname,
            map: map.to_string(),
            max_players,
            visible_max_players: if visible < 0 {
                max_players
            } else {
                visible as u8
            },
            password: !password.is_empty() && !password.eq_ignore_ascii_case("none"),
            lan: float("sv_lan") != 0.0,
            tags: game_tags(cvars.string(CvarRef::Name("sv_tags"))),
            steam: None,
            queries: None,
            rate: RateConfig {
                max_queries_sec: float("max_queries_sec"),
                max_queries_sec_global: float("max_queries_sec_global"),
                max_queries_window: float("max_queries_window"),
            },
        }
    }
}

/// The tags Steam is given: sv_tags in lower case, cut to fit the buffer. Without the fix
/// there are none.
fn game_tags(sv_tags: &str) -> String {
    gs_proto::text::cut(sv_tags, MAX_STEAM_TAGS_LENGTH - 1).to_ascii_lowercase()
}

/// One player of the A2S_PLAYER reply.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerEntry {
    pub name: String,
    pub frags: i32,
    /// When the time of the player starts.
    pub since: Instant,
    pub bot: bool,
}

impl PlayerEntry {
    pub fn new(since: Instant) -> Self {
        Self {
            name: String::new(),
            frags: 0,
            since,
            bot: false,
        }
    }
}

/// The players on the server. The sim thread writes the list once a second, as the original tells
/// Steam (CSteam3Server::RunFrame), and the net thread answers queries from it.
pub type PlayerList = Arc<Mutex<Vec<PlayerEntry>>>;

/// The rate cvars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateConfig {
    pub max_queries_sec: f32,
    pub max_queries_sec_global: f32,
    pub max_queries_window: f32,
}

impl Default for RateConfig {
    fn default() -> Self {
        Self {
            max_queries_sec: 3.0,
            max_queries_sec_global: 30.0,
            max_queries_window: 60.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct IpRate {
    last_time: i64,
    count: i32,
}

/// One entry per IPv4 address, and one
/// global counter. The key is the address as the reference holds it in memory, so the map has
/// the order of its tree.
pub struct RateLimiter {
    per_ip: BTreeMap<u32, IpRate>,
    global_count: i32,
    last_time: i64,
    /// The second in which no more entry could go.
    trimmed: i64,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self {
            per_ip: BTreeMap::new(),
            global_count: 0,
            last_time: -1,
            trimmed: -1,
        }
    }
}

const RATE_MAX_TREE_SIZE: usize = 512;
const RATE_TRIM_TARGET: usize = (2 * RATE_MAX_TREE_SIZE) / 3;
const RATE_FLUSH_TIMEOUT: i64 = 120;

impl RateLimiter {
    /// `now` is Unix time in seconds.
    /// Returns false if this query is over a limit and must be dropped.
    pub fn check(&mut self, ip: Ipv4Addr, now: i64, cfg: &RateConfig) -> bool {
        let key = u32::from_ne_bytes(ip.octets());
        if self.per_ip.len() > RATE_MAX_TREE_SIZE && self.trimmed != now {
            // Trim stale entries, walking from the highest address, until the table is small enough.
            let keys: Vec<u32> = self.per_ip.keys().rev().copied().collect();
            for k in keys {
                if self.per_ip.len() <= RATE_TRIM_TARGET {
                    break;
                }
                let stale = self
                    .per_ip
                    .get(&k)
                    .is_some_and(|e| now - e.last_time > RATE_FLUSH_TIMEOUT);
                if stale && k != key {
                    self.per_ip.remove(&k);
                }
            }
            // What is left gets stale in a later second only.
            if self.per_ip.len() > RATE_TRIM_TARGET {
                self.trimmed = now;
            }
        }

        match self.per_ip.get_mut(&key) {
            Some(entry) => {
                entry.count += 1;
                if (now - entry.last_time) as f32 > cfg.max_queries_window {
                    entry.last_time = now;
                    entry.count = 1;
                } else {
                    let rate = entry.count as f32 / cfg.max_queries_window;
                    if rate > cfg.max_queries_sec {
                        return false;
                    }
                }
            }
            None => {
                self.per_ip.insert(
                    key,
                    IpRate {
                        last_time: now,
                        count: 1,
                    },
                );
            }
        }

        self.global_count += 1;
        if (now - self.last_time) as f32 > cfg.max_queries_window {
            self.last_time = now;
            self.global_count = 1;
        } else {
            let rate = self.global_count as f32 / cfg.max_queries_window;
            if rate > cfg.max_queries_sec_global {
                return false;
            }
        }
        true
    }
}

/// as the engine fixes has it: no table and no RandomLong draw. The challenge is the MD5 of the
/// 64-byte `g_raw_challenge_buf` (the address, then a salt made once at start), so one address
/// keeps its challenge for the whole run, whatever its port, and other addresses cannot work
/// it out. The net thread, the idle loop and the sim thread each hold a copy of the salt.
#[derive(Clone, Copy, Default)]
pub struct Challenges {
    salt: [u32; 15],
}

/// The salt is a secret, so it does not show.
impl std::fmt::Debug for Challenges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Challenges")
    }
}

impl Challenges {
    /// the original engine fills the salt with `__rdtsc * rand`; this takes it from the OS random
    /// keys of the standard hasher. `Default` is the zero salt, for tests that build a connect
    /// packet without asking for a challenge.
    pub fn new() -> Self {
        let key = RandomState::new();
        Self {
            salt: std::array::from_fn(|i| key.hash_one(i) as u32),
        }
    }

    /// The challenge of `ip`, from 0 to `i32::MAX`. No allocation: one MD5 over 64 bytes.
    pub fn get(&self, ip: Ipv4Addr) -> i32 {
        let mut buf = [0u8; 64];
        buf[..4].copy_from_slice(&ip.octets());
        for (chunk, salt) in buf[4..].as_chunks_mut::<4>().0.iter_mut().zip(self.salt) {
            *chunk = salt.to_le_bytes();
        }
        let digest = md5(&buf);
        i32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) & 0x7fff_ffff
    }

    /// without its reject, which the caller sends. NET_IsLocalAddress is true only for the
    /// loopback type a listen server's own client uses, never for a UDP address, so every
    /// address here is checked.
    pub fn matches(&self, ip: Ipv4Addr, challenge: i32) -> bool {
        self.get(ip) == challenge
    }

    /// The reply to `getchallenge` and `challenge rcon`. None for any other packet. `lan` is
    /// Steam's LAN mode (sv_lan when the map started), which picks the steam reply's SteamID.
    /// `args` holds the tokens of the packet's first line.
    /// `session` is the one with Steam.
    pub fn answer(
        &self,
        ip: Ipv4Addr,
        args: &Args,
        lan: bool,
        session: Option<&LiveSteam>,
    ) -> Option<Vec<u8>> {
        if args.argv(0) == b"getchallenge" {
            let steam = args.argc() == 2 && args.argv(1).eq_ignore_ascii_case(b"steam");
            return Some(self.steam_or_plain(ip, steam, lan, session));
        }
        self.answer_rcon(ip, args)
    }

    /// The reply to `challenge rcon` alone, the only question a server without a map answers.
    pub fn answer_rcon(&self, ip: Ipv4Addr, args: &Args) -> Option<Vec<u8>> {
        args.argv(0)
            .eq_ignore_ascii_case(b"challenge")
            .then(|| self.service(ip, args))?
    }

    /// `challenge rcon`, which remote console tools send before an rcon command. The reply
    /// repeats the type as it was typed.
    fn service(&self, ip: Ipv4Addr, args: &Args) -> Option<Vec<u8>> {
        let kind = args.argv(1);
        if args.argc() != 2 || !kind.eq_ignore_ascii_case(b"rcon") {
            return None;
        }
        let challenge = self.get(ip);
        let mut out = header();
        out.extend_from_slice(b"challenge ");
        out.extend_from_slice(kind);
        out.extend_from_slice(&format!(" {challenge}\n\0").raw());
        Some(out)
    }

    /// The reply carries a NUL after the text, as `Q_strlen(data) + 1` sends it. The steam form
    /// carries CSteam3Server::GetSteamID and Steam_GSBSecure. In LAN mode that is `CSteamID(0,
    /// k_EUniversePublic, k_EAccountTypeInvalid)`, which takes the desktop instance 1, and not
    /// secure. Without LAN mode it is the id Steam gave at logon, `session`; without a session it
    /// is the public universe with account 0, and not secure.
    fn steam_or_plain(
        &self,
        ip: Ipv4Addr,
        steam: bool,
        lan: bool,
        session: Option<&LiveSteam>,
    ) -> Vec<u8> {
        let challenge = self.get(ip) as u32;
        let text = if steam {
            let (id, secure) = match session {
                _ if lan => (STEAM_ID_LAN, false),
                Some(live) if live.id != 0 => (live.id, live.secure),
                _ => (STEAM_ID_ANON, false),
            };
            format!("00000000 {challenge} 3 {id} {}\n", u8::from(secure))
        } else {
            format!("00000000 {challenge} 2\n")
        };
        let mut out = header();
        out.push(S2C_CHALLENGE);
        out.extend_from_slice(&text.raw());
        out.push(0);
        out
    }
}

/// The text of a packet up to its first NUL or newline. A 0xff does not end it: MSG_ReadChar
/// reads unsigned bytes, so only the end of the packet gives -1.
pub fn read_string_line(body: &[u8]) -> &[u8] {
    let end = body
        .iter()
        .position(|&c| matches!(c, 0 | b'\n'))
        .unwrap_or(body.len());
    &body[..end.min(MAX_STRING_LINE)]
}

/// The room a reply starts with: A2S_INFO fits, so it takes one allocation.
const REPLY_ROOM: usize = 256;

/// The bytes MSG_ReadStringLine keeps, less its NUL.
const MAX_STRING_LINE: usize = 2047;

/// Answers connectionless queries from one thread (the net thread owns it).
pub struct Responder {
    info: ServerInfo,
    challenges: Challenges,
    /// The sim thread's rules, sent after each change to a FCVAR_SERVER cvar.
    rules_feed: Option<Receiver<Rules>>,
    /// The sim thread's hostname, map and the rest of `LiveInfo`, sent when one changes.
    live_feed: Option<Receiver<LiveInfo>>,
    rate: RateConfig,
    players: PlayerList,
    /// Steam's LAN mode, from the live feed.
    lan: bool,
    /// sv_tags as Steam has it, from the live feed.
    tags: String,
    /// The session with Steam, from the live feed.
    steam: Option<LiveSteam>,
    /// The tokens of the last packet, none for an A2S query.
    args: Args,
    /// The sim thread's frame count, which bounds the A2S answers of a frame.
    frames: Option<Arc<AtomicU64>>,
    /// The frame `steam_answers` counts in.
    steam_frame: u64,
    steam_since: Instant,
    steam_answers: u32,
    /// `identity.toml` on queries, from the live feed. None changes nothing.
    queries: Option<Arc<gs_identity::Queries>>,
    guard: gs_identity::Guard,
    /// The replies that follow the one `handle` returns.
    more: Vec<Vec<u8>>,
    started: Instant,
}

impl Responder {
    pub fn new(info: ServerInfo) -> Self {
        Self {
            info,
            challenges: Challenges::default(),
            rules_feed: None,
            live_feed: None,
            rate: RateConfig::default(),
            players: PlayerList::default(),
            lan: false,
            tags: String::new(),
            steam: None,
            args: Args::default(),
            frames: None,
            steam_frame: 0,
            steam_since: Instant::now(),
            steam_answers: 0,
            queries: None,
            guard: gs_identity::Guard::default(),
            more: Vec::new(),
            started: Instant::now(),
        }
    }

    /// Counts the A2S answers per frame of `frames`, which the sim thread advances.
    /// Without it there is no bound.
    pub fn with_frame_count(mut self, frames: Arc<AtomicU64>) -> Self {
        self.frames = Some(frames);
        self
    }

    /// NET_GetLocalAddress finishes after a one-slot map starts, before the packet worker can
    /// answer its first query.
    pub fn set_bind(&mut self, bind: SocketAddrV4) {
        self.info.port = bind.port();
        self.info.bind = bind.to_string();
    }

    /// True while Steam takes another A2S query in this frame.
    fn steam_takes_query(&mut self) -> bool {
        let Some(frames) = &self.frames else {
            return true;
        };
        let frame = frames.load(Ordering::Relaxed);
        // No frame runs while a map loads. The reference answers what waited in its socket after
        // the load; here each second stands for a frame.
        let now = Instant::now();
        if frame != self.steam_frame || now - self.steam_since >= Duration::from_secs(1) {
            self.steam_frame = frame;
            self.steam_since = now;
            self.steam_answers = 0;
        }
        self.steam_answers += 1;
        self.steam_answers <= STEAM_QUERIES_PER_FRAME
    }

    /// The challenges that clients got before the first map.
    pub fn with_challenges(mut self, challenges: Challenges) -> Self {
        self.challenges = challenges;
        self
    }

    /// The list `SignonServer::with_player_list` writes.
    pub fn player_list(&self) -> PlayerList {
        Arc::clone(&self.players)
    }

    /// The query limits until the live feed sends others.
    pub fn with_rate(mut self, rate: RateConfig) -> Self {
        self.rate = rate;
        self
    }

    /// Takes the values of `LiveInfo` from `feed`, so A2S_INFO answers with the ones of now.
    pub fn with_live_feed(mut self, feed: Receiver<LiveInfo>) -> Self {
        self.live_feed = Some(feed);
        self
    }

    /// Keeps the newest values the feed holds. A closed feed keeps the last ones.
    fn take_live(&mut self) {
        let Some(feed) = &self.live_feed else {
            return;
        };
        while let Ok(live) = feed.try_recv() {
            self.info.hostname = live.hostname;
            self.info.map = live.map;
            self.info.max_players = live.max_players;
            self.info.visible_max_players = live.visible_max_players;
            self.info.password = live.password;
            self.rate = live.rate;
            self.lan = live.lan;
            self.tags = live.tags;
            self.steam = live.steam;
            if live.queries.is_none() {
                self.guard = gs_identity::Guard::default();
            }
            self.queries = live.queries;
        }
    }

    /// The query limits of the last `take_feeds`.
    pub fn rate(&self) -> RateConfig {
        self.rate
    }

    /// Takes what the sim thread sent. The net thread calls it in every round, so the feeds
    /// stay empty on a server that gets no query.
    pub fn take_feeds(&mut self) {
        self.take_rules();
        self.take_live();
    }

    /// Takes the A2S_RULES list from `feed` as the sim thread sends it.
    pub fn with_rules_feed(mut self, feed: Receiver<Rules>) -> Self {
        self.rules_feed = Some(feed);
        self
    }

    /// Keeps the newest rules list the feed holds. A closed feed keeps the last list.
    fn take_rules(&mut self) {
        let Some(feed) = &self.rules_feed else {
            return;
        };
        while let Ok(rules) = feed.try_recv() {
            self.info.rules = rules;
        }
    }

    /// False for a connectionless packet that the query limit of `identity.toml` drops: of a
    /// banned address, over the limit all share under a flood, or a challenge too many.
    /// Packets of the game itself never come here, so a forged query cannot cut off a player.
    pub fn admits(&mut self, from: SocketAddrV4, packet: &[u8]) -> bool {
        let Some(queries) = &self.queries else {
            return true;
        };
        let now = self.started.elapsed().as_secs_f64();
        if self.guard.is_banned(queries, from, now) || !self.guard.arrived(queries, now) {
            return false;
        }
        let body = packet.get(HEADER.len()..).unwrap_or_default();
        let join = body.starts_with(b"getchallenge") || body.starts_with(b"challenge ");
        !join || self.guard.allow(queries, from, true)
    }

    /// The replies after the one of the last `handle`, in the order to send them.
    pub fn take_more(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.more)
    }

    /// What the query limit has to say on the console.
    pub fn take_lines(&mut self) -> Vec<String> {
        self.guard.take_lines()
    }

    /// for the queries the net thread answers: Steam's A2S queries first, as
    /// Steam_HandleIncomingPacket takes them, then ping and the challenges. `netthread`
    /// passes `connect`, `rcon` and the packets that only print to the sim thread. The game
    /// has no `pstat` function.
    /// `packet` is the whole datagram, header included. Returns the reply message before
    /// splitting, or None for a query tinyhlds does not answer or a malformed packet.
    pub fn handle(&mut self, from: SocketAddrV4, packet: &[u8]) -> Option<Vec<u8>> {
        self.take_feeds();
        self.more.clear();
        let body = packet.strip_prefix(&HEADER)?;
        // A2S queries carry a binary challenge after the name, so match them before
        // reading a text line (MSG_ReadStringLine would stop at a 0x0A byte).
        let a2s = match body.first() {
            _ if body.starts_with(A2S_INFO_QUERY) => Some(0),
            Some(&A2S_PLAYER) if body.len() >= 5 => Some(1),
            Some(&A2S_RULES) if body.len() >= 5 => Some(2),
            _ => None,
        };
        if let Some(kind) = a2s {
            self.args.tokenize(b"");
            if !self.steam_takes_query() {
                return None;
            }
            if let Some(queries) = self.queries.clone() {
                return self.a2s_guarded(&queries, from, kind, body);
            }
            return match kind {
                0 => self.a2s_info(),
                1 => Some(self.a2s_player()),
                _ => self.a2s_rules(),
            };
        }

        self.args.tokenize(read_string_line(body));
        let c = self.args.argv(0);
        if c == b"ping" || c == [A2A_PING] {
            return Some(ack());
        }
        if let Some(queries) = self.queries.clone() {
            if queries.answer != Answer::Source && (c == b"details" || c == b"players") {
                return self.old_query(&queries, from, c == b"players");
            }
        }
        let session = self.steam.as_ref();
        self.challenges
            .answer(*from.ip(), &self.args, self.lan, session)
    }

    /// Hands a packet that `handle` does not answer to the session with Steam, as
    /// Steam_HandleIncomingPacket gets every connectionless one. Those the server answers
    /// itself are kept, so that Steam does not answer them a second time.
    pub fn pass_to_steam(&self, from: SocketAddrV4, packet: &[u8]) {
        if let Some(steam) = &self.steam {
            steam
                .packets
                .send(packet, u32::from(*from.ip()), from.port());
        }
    }

    /// The tokens of the packet `handle` saw last, for the ones it does not answer itself.
    pub fn args(&self) -> &Args {
        &self.args
    }

    /// True when `challenge` is the value this address gets from getchallenge.
    pub fn challenge_matches(&self, ip: Ipv4Addr, challenge: i32) -> bool {
        self.challenges.matches(ip, challenge)
    }

    /// The A2S queries under `identity.toml`: the info in the format it names, and the
    /// players and rules only for an address that shows the number it was given.
    fn a2s_guarded(
        &mut self,
        queries: &gs_identity::Queries,
        from: SocketAddrV4,
        kind: u8,
        body: &[u8],
    ) -> Option<Vec<u8>> {
        if kind != 0 {
            let given = i32::from_le_bytes(body.get(1..5)?.try_into().ok()?);
            if given == -1 || !self.challenges.matches(*from.ip(), given) {
                let mut out = header();
                out.push(S2C_CHALLENGE);
                out.extend_from_slice(&self.challenges.get(*from.ip()).to_le_bytes());
                return Some(out);
            }
            return if kind == 1 {
                Some(self.a2s_player())
            } else {
                self.a2s_rules()
            };
        }
        if !self.guard.allow(queries, from, false) {
            return None;
        }
        let source = self.a2s_info()?;
        match queries.answer {
            Answer::Source => Some(source),
            Answer::GoldSource => Some(self.details()),
            // Under a flood one reply is enough.
            Answer::Hybrid if self.guard.flooded() => Some(source),
            Answer::Hybrid => {
                let now = self.started.elapsed().as_secs_f64();
                if queries.fix_server_browser && self.guard.asked_twice(*from.ip(), now) {
                    self.more.push(no_players());
                }
                self.more.push(source);
                Some(self.details())
            }
        }
    }

    /// `details` and `players`, the queries of the old engine.
    fn old_query(
        &mut self,
        queries: &gs_identity::Queries,
        from: SocketAddrV4,
        players: bool,
    ) -> Option<Vec<u8>> {
        let answered = self.guard.allow(queries, from, false) && !self.guard.flooded();
        if players {
            Some(if answered {
                self.a2s_player()
            } else {
                no_players()
            })
        } else {
            (answered && self.info.max_players > 1).then(|| self.details())
        }
    }

    fn player_counts(&self) -> (u8, u8) {
        let list = self.players.lock().unwrap_or_else(PoisonError::into_inner);
        let bots = list.iter().filter(|p| p.bot).count();
        (list.len() as u8, bots as u8)
    }

    /// The info reply of the old engine.
    fn details(&self) -> Vec<u8> {
        let info = &self.info;
        let (players, bots) = self.player_counts();
        let secure = self.steam.as_ref().is_some_and(|s| s.secure);
        let mut out = header();
        out.push(S2A_INFO_DETAILED);
        for text in [
            &info.bind,
            &info.hostname,
            &info.map,
            &info.folder,
            &info.game_description,
        ] {
            put_str(&mut out, text);
        }
        out.extend_from_slice(&[
            players,
            info.visible_max_players,
            OLD_PROTOCOL_VERSION,
            SERVER_TYPE_DEDICATED,
            ENVIRONMENT_LINUX,
            u8::from(info.password),
            0, // no web page or download of a mod follows
            u8::from(secure),
            bots,
        ]);
        out
    }

    /// Builds the A2S_INFO reply in the Source 'I' layout the original server sends. Steam knows
    /// nothing of a server with one slot, so that one gives no reply.
    fn a2s_info(&self) -> Option<Vec<u8>> {
        let info = &self.info;
        if info.max_players <= 1 {
            return None;
        }
        let (players, bots) = self.player_counts();
        // Under a flood the reply is kept short.
        let short = self.queries.is_some() && self.guard.flooded();
        let long = |text| if short { "" } else { text };
        let mut out = header();
        out.push(S2A_INFO_SOURCE);
        out.push(PROTOCOL_VERSION);
        put_str(&mut out, &info.hostname);
        put_str(&mut out, &info.map);
        put_str(&mut out, long(&info.folder));
        put_str(&mut out, long(&info.game_description));
        out.extend_from_slice(&APP_ID_CS.to_le_bytes());
        out.push(players);
        out.push(info.visible_max_players);
        out.push(bots);
        out.push(SERVER_TYPE_DEDICATED);
        out.push(ENVIRONMENT_LINUX);
        out.push(u8::from(info.password));
        let session = self.steam.as_ref();
        out.push(u8::from(session.is_some_and(|s| s.secure))); // VAC
        put_str(&mut out, &info.version);
        out.push(EDF_PORT | EDF_STEAM_ID | EDF_KEYWORDS | EDF_GAME_ID);
        out.extend_from_slice(&info.port.to_le_bytes());
        let id = session.map(|s| s.id).filter(|&id| id != 0);
        out.extend_from_slice(&id.unwrap_or(STEAM_ID_ANON_GS).to_le_bytes());
        put_str(&mut out, &self.tags);
        out.extend_from_slice(&u64::from(APP_ID_CS).to_le_bytes());
        Some(out)
    }

    /// A2S_PLAYER: 'D', the player count, then an index, the name, the frags and the time of
    /// each player. Steam sends 0 as every index.
    fn a2s_player(&self) -> Vec<u8> {
        let players = self.players.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = header();
        out.push(S2A_PLAYERS);
        out.push(players.len() as u8);
        for p in players.iter() {
            out.push(0);
            put_str(&mut out, &p.name);
            out.extend_from_slice(&p.frags.to_le_bytes());
            out.extend_from_slice(&p.since.elapsed().as_secs_f32().to_le_bytes());
        }
        out
    }

    /// A2S_RULES: 'E', a short count, then name and value pairs. Nothing is sent for a
    /// single-player server or an empty list.
    fn a2s_rules(&self) -> Option<Vec<u8>> {
        if self.info.max_players <= 1 || self.info.rules.is_empty() {
            return None;
        }
        let mut out = header();
        out.push(S2A_RULES);
        let count = self.info.rules.len().min(u16::MAX as usize) as u16;
        out.extend_from_slice(&count.to_le_bytes());
        for (name, value) in self.info.rules.iter().take(count as usize) {
            put_str(&mut out, name);
            put_str(&mut out, value);
        }
        Some(out)
    }
}

/// A player list with nobody on it. The count stays 0: some clients break otherwise.
fn no_players() -> Vec<u8> {
    let mut out = header();
    out.extend_from_slice(&[S2A_PLAYERS, 0]);
    out
}

/// The reply: the 6-byte A2A_ACK with a trailing NUL.
fn ack() -> Vec<u8> {
    let mut out = header();
    out.push(A2A_ACK);
    out.push(0);
    out
}

/// A reply that starts with the header and has room for most replies.
fn header() -> Vec<u8> {
    let mut out = Vec::with_capacity(REPLY_ROOM);
    out.extend_from_slice(&HEADER);
    out
}

/// The bytes up to the first NUL, then a NUL.
fn put_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.raw();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    out.extend_from_slice(&bytes[..end]);
    out.push(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ServerInfo {
        ServerInfo {
            hostname: "Counter-Strike 1.6 Server".into(),
            map: "de_dust2".into(),
            folder: "cstrike".into(),
            game_description: "Counter-Strike".into(),
            max_players: 32,
            visible_max_players: 32,
            password: false,
            port: 27015,
            bind: "127.0.0.1:27015".into(),
            version: "1.1.2.7/Stdio".into(),
            rules: vec![("max_queries_sec".into(), "3.0".into())],
        }
    }

    fn responder() -> Responder {
        Responder::new(info())
    }

    fn from() -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 40000)
    }

    fn cstr(buf: &[u8], off: &mut usize) -> String {
        let end = buf[*off..].iter().position(|&b| b == 0).expect("nul") + *off;
        let s = String::from_utf8(buf[*off..end].to_vec()).unwrap();
        *off = end + 1;
        s
    }

    #[test]
    fn a2s_info_has_the_fields_the_original_reports() {
        let mut r = responder();
        let mut q = HEADER.to_vec();
        q.extend_from_slice(b"TSource Engine Query\0");
        let reply = r.handle(from(), &q).unwrap();
        assert_eq!(&reply[..5], b"\xff\xff\xff\xffI");
        assert_eq!(reply[5], 48);
        let mut off = 6;
        assert_eq!(cstr(&reply, &mut off), "Counter-Strike 1.6 Server");
        assert_eq!(cstr(&reply, &mut off), "de_dust2");
        assert_eq!(cstr(&reply, &mut off), "cstrike");
        assert_eq!(cstr(&reply, &mut off), "Counter-Strike");
        assert_eq!(u16::from_le_bytes([reply[off], reply[off + 1]]), 10);
        off += 2;
        assert_eq!(reply[off], 0); // players
        assert_eq!(reply[off + 1], 32); // max players
        assert_eq!(reply[off + 2], 0); // bots
        assert_eq!(reply[off + 3], b'd');
        assert_eq!(reply[off + 4], b'l');
    }

    #[test]
    fn a2s_info_accepts_a_trailing_challenge() {
        let mut r = responder();
        let mut q = HEADER.to_vec();
        q.extend_from_slice(b"TSource Engine Query\0\x0a\x00\x00\x00");
        assert_eq!(r.handle(from(), &q).unwrap()[4], b'I');
    }

    #[test]
    fn player_and_rules_queries_answer_with_or_without_challenge() {
        let mut r = responder();
        for q in [
            b"U\xff\xff\xff\xff".as_slice(),
            b"U\x00\x00\x00\x00".as_slice(),
        ] {
            let mut p = HEADER.to_vec();
            p.extend_from_slice(q);
            assert_eq!(r.handle(from(), &p).unwrap(), b"\xff\xff\xff\xffD\x00");
        }
        let mut p = HEADER.to_vec();
        p.extend_from_slice(b"V\xff\xff\xff\xff");
        let reply = r.handle(from(), &p).unwrap();
        assert_eq!(reply[4], b'E');
        assert_eq!(u16::from_le_bytes([reply[5], reply[6]]), 1);
        let mut off = 7;
        assert_eq!(cstr(&reply, &mut off), "max_queries_sec");
        assert_eq!(cstr(&reply, &mut off), "3.0");
        assert_eq!(off, reply.len());
    }

    fn rules_query() -> Vec<u8> {
        let mut p = HEADER.to_vec();
        p.extend_from_slice(b"V\xff\xff\xff\xff");
        p
    }

    #[test]
    fn a2s_rules_reply_is_the_header_count_and_pairs_in_order() {
        let mut info = info();
        info.rules = vec![
            ("sv_gravity".into(), "800".into()),
            ("max_queries_sec".into(), "1".into()),
        ];
        let mut r = Responder::new(info);
        let reply = r.handle(from(), &rules_query()).unwrap();
        assert_eq!(
            reply,
            b"\xff\xff\xff\xffE\x02\x00sv_gravity\x00800\x00max_queries_sec\x001\x00"
        );
    }

    #[test]
    fn a2s_rules_from_the_store_list_server_cvars_in_steams_order() {
        let mut cvars = crate::cvars::Cvars::engine();
        cvars.set_string(gs_hooks::surface::CvarRef::Name("max_queries_sec"), "2");
        let mut info = info();
        info.rules = cvars.server_rules();
        let mut r = Responder::new(info);
        let reply = r.handle(from(), &rules_query()).unwrap();
        let count = u16::from_le_bytes([reply[5], reply[6]]) as usize;
        assert_eq!(count, cvars.server_rules().len());
        let mut off = 7;
        let mut pairs = Vec::new();
        for _ in 0..count {
            let name = cstr(&reply, &mut off);
            let value = cstr(&reply, &mut off);
            pairs.push((name, value));
        }
        assert_eq!(off, reply.len());
        let names: Vec<String> = pairs.iter().map(|(n, _)| n.to_ascii_uppercase()).collect();
        assert!(names.windows(2).all(|w| w[0] <= w[1]), "{names:?}");
        assert!(!names.iter().any(|n| n == "SV_LAN"), "{names:?}");
        assert!(pairs.contains(&("max_queries_sec".into(), "1".into())));
        assert!(pairs.contains(&("sv_gravity".into(), "800".into())));
    }

    #[test]
    fn a2s_rules_is_not_answered_for_one_player_or_an_empty_list() {
        let mut single = info();
        single.max_players = 1;
        single.rules = vec![("sv_gravity".into(), "800".into())];
        assert!(Responder::new(single)
            .handle(from(), &rules_query())
            .is_none());

        let mut empty = info();
        empty.rules = Vec::new();
        assert!(Responder::new(empty)
            .handle(from(), &rules_query())
            .is_none());
    }

    #[test]
    fn a2s_rules_follows_the_newest_list_from_the_feed() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut r = Responder::new(info()).with_rules_feed(rx);
        tx.send(vec![("a".into(), "1".into())]).unwrap();
        tx.send(vec![("b".into(), "2".into()), ("c".into(), "3".into())])
            .unwrap();
        let reply = r.handle(from(), &rules_query()).unwrap();
        assert_eq!(reply, b"\xff\xff\xff\xffE\x02\x00b\x002\x00c\x003\x00");
    }

    #[test]
    fn a2s_info_follows_the_cvars_and_the_map_through_the_live_feed() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut r = Responder::new(info()).with_live_feed(rx);
        let mut cvars = Cvars::engine();
        // Name, map, folder, description, app id, then players, max players, bots, dedicated,
        // Linux, password.
        let mut ask = |cvars: &Cvars| {
            tx.send(LiveInfo::read(cvars, "de_aztec", 32)).unwrap();
            let mut query = HEADER.to_vec();
            query.extend_from_slice(A2S_INFO_QUERY);
            let reply = r.handle(from(), &query).unwrap();
            let mut off = 6;
            let (name, map) = (cstr(&reply, &mut off), cstr(&reply, &mut off));
            cstr(&reply, &mut off);
            cstr(&reply, &mut off);
            (name, map, reply[off + 3], reply[off + 7])
        };
        cvars.set_string(CvarRef::Name("hostname"), "new name");
        cvars.set_string(CvarRef::Name("sv_password"), "pw");
        cvars.set_float(CvarRef::Name("sv_visiblemaxplayers"), 10.0);
        let map = "de_aztec".to_string();
        assert_eq!(ask(&cvars), ("new name".to_string(), map.clone(), 10, 1));
        cvars.set_string(CvarRef::Name("sv_password"), "None");
        cvars.set_float(CvarRef::Name("sv_visiblemaxplayers"), -1.0);
        assert_eq!(ask(&cvars), ("new name".to_string(), map, 32, 0));
        cvars.set_string(CvarRef::Name("hostname"), &"n".repeat(120));
        assert_eq!(ask(&cvars).0, "n".repeat(63));
    }

    #[test]
    fn a2s_info_carries_the_bytes_of_a_name_and_a_map_that_are_not_utf8() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut r = Responder::new(info()).with_live_feed(rx);
        let mut cvars = Cvars::engine();
        let (name, map) = (b"\xcf\xf0\xe8 \xc3 \x80\xff", b"de_\xcf\xff");
        cvars.set_string(CvarRef::Name("hostname"), &gs_proto::text::decode(name));
        let live = LiveInfo::read(&cvars, &gs_proto::text::decode(map), 32);
        tx.send(live).unwrap();
        let mut query = HEADER.to_vec();
        query.extend_from_slice(A2S_INFO_QUERY);
        let reply = r.handle(from(), &query).unwrap();
        let want = [b"".as_slice(), name, b"\0", map, b"\0"].concat();
        assert_eq!(&reply[6..6 + want.len()], want);
    }

    #[test]
    fn a_server_with_one_slot_does_not_answer_a2s_info() {
        let mut single = info();
        single.max_players = 1;
        let mut query = HEADER.to_vec();
        query.extend_from_slice(A2S_INFO_QUERY);
        assert!(Responder::new(single).handle(from(), &query).is_none());
    }

    #[test]
    fn a_server_left_with_one_slot_stops_answering_a2s_info() {
        let (feed, live) = std::sync::mpsc::channel();
        let mut r = Responder::new(info()).with_live_feed(live);
        let mut query = HEADER.to_vec();
        query.extend_from_slice(A2S_INFO_QUERY);
        assert!(r.handle(from(), &query).is_some());
        feed.send(LiveInfo::read(&Cvars::default(), "crossfire", 1))
            .unwrap();
        r.take_live();
        assert!(r.handle(from(), &query).is_none());
    }

    #[test]
    fn getchallenge_plain_and_steam_match_the_original_shape() {
        let mut r = responder();
        let mut plain = HEADER.to_vec();
        plain.extend_from_slice(b"getchallenge\n");
        let reply = r.handle(from(), &plain).unwrap();
        let text = std::str::from_utf8(&reply[5..reply.len() - 1]).unwrap();
        assert!(text.starts_with("00000000 "), "{text}");
        assert!(text.ends_with(" 2\n"), "{text}");
        assert_eq!(*reply.last().unwrap(), 0);

        let mut steam = HEADER.to_vec();
        steam.extend_from_slice(b"getchallenge steam\n");
        let reply = r.handle(from(), &steam).unwrap();
        let text = std::str::from_utf8(&reply[5..reply.len() - 1]).unwrap();
        assert!(text.ends_with(" 3 72057594037927936 0\n"), "{text}");
        // In LAN mode the original sends CSteamID(0, public, invalid): instance 1.
        r.lan = true;
        let lan = r.handle(from(), &steam).unwrap();
        let lan_text = std::str::from_utf8(&lan[5..lan.len() - 1]).unwrap();
        assert!(lan_text.ends_with(" 3 72057598332895232 0\n"), "{lan_text}");
        // The same address keeps the same challenge.
        let first: Vec<&str> = text.split(' ').collect();
        let again = r.handle(from(), &plain).unwrap();
        let again_text = std::str::from_utf8(&again[5..again.len() - 1]).unwrap();
        assert_eq!(first[1], again_text.split(' ').nth(1).unwrap());
    }

    /// The challenge is the first four bytes of the MD5 of the address and the salt, read
    /// little-endian with the sign bit cleared. The values were made with Python's hashlib.
    #[test]
    fn a_challenge_is_the_md5_of_the_address_and_the_salt() {
        let ip = Ipv4Addr::new(10, 1, 2, 3);
        assert_eq!(Challenges::default().get(ip), 1_600_325_194);
        let salted = Challenges {
            salt: std::array::from_fn(|i| i as u32 + 1),
        };
        assert_eq!(salted.get(ip), 1_676_077_332);
        assert!(salted.matches(ip, 1_676_077_332));
        assert!(!salted.matches(Ipv4Addr::new(10, 1, 2, 4), 1_676_077_332));
        // Two runs get different salts.
        assert_ne!(Challenges::new().get(ip), Challenges::new().get(ip));
    }

    /// `challenge rcon` gets the address's challenge with the type as typed. Any other type or
    /// count of words gets nothing.
    #[test]
    fn challenge_rcon_answers_with_the_challenge_of_the_address() {
        let mut r = responder();
        let reply = r.handle(from(), b"\xff\xff\xff\xffchallenge Rcon\n");
        let value = r.challenges.get(*from().ip());
        let expected = format!("challenge Rcon {value}\n\0");
        assert_eq!(reply.unwrap()[4..], *expected.as_bytes());
        for bad in [
            &b"\xff\xff\xff\xffchallenge\n"[..],
            b"\xff\xff\xff\xffchallenge log\n",
            b"\xff\xff\xff\xffchallenge rcon x\n",
        ] {
            assert_eq!(r.handle(from(), bad), None, "{bad:?}");
        }
    }

    #[test]
    fn ping_is_acknowledged_in_both_spellings() {
        let mut r = responder();
        assert_eq!(
            r.handle(from(), b"\xff\xff\xff\xffi").unwrap(),
            b"\xff\xff\xff\xffj\x00"
        );
        assert_eq!(
            r.handle(from(), b"\xff\xff\xff\xffping\n").unwrap(),
            b"\xff\xff\xff\xffj\x00"
        );
    }

    #[test]
    fn text_info_query_gets_no_reply_as_in_the_original() {
        let mut r = responder();
        assert_eq!(r.handle(from(), b"\xff\xff\xff\xffinfo\n"), None);
    }

    #[test]
    fn malformed_and_unanswered_packets_are_dropped() {
        let mut r = responder();
        for bad in [
            &b""[..],
            b"\xff\xff\xff",
            b"\xff\xff\xff\xff",
            b"\xff\xff\xff\xffU\x01",
            b"\xff\xff\xff\xffV",
            b"\xff\xff\xff\xffT",
            b"\xff\xff\xff\xffconnect x",
            b"\xff\xff\xff\xffinfo\n",
            b"\xff\xff\xff\xffrcon pw cmd",
            b"\x00\x00\x00\x00getchallenge\n",
            b"\xfe\xff\xff\xff\x01\x00\x00\x00\x02",
        ] {
            assert_eq!(r.handle(from(), bad), None, "{bad:?}");
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut r = responder();
        let mut rng = crate::rng::ServerRng::new(7);
        for _ in 0..20_000 {
            let len = rng.below(41) as usize;
            let mut p = HEADER.to_vec();
            for _ in 0..len {
                p.push(rng.below(256) as u8);
            }
            let _ = r.handle(from(), &p);
        }
    }

    #[test]
    fn rate_limit_blocks_over_the_per_ip_rate() {
        let cfg = RateConfig::default();
        let mut rl = RateLimiter::default();
        let ip = Ipv4Addr::new(10, 0, 0, 1);
        let now = 1_000_000;
        // 3 per second over a 60 s window: the 181st query in the window is over the limit.
        let allowed = (0..200).filter(|_| rl.check(ip, now, &cfg)).count();
        assert_eq!(allowed, 180);
        // Another address is still allowed.
        assert!(rl.check(Ipv4Addr::new(10, 0, 0, 2), now, &cfg));
    }

    #[test]
    fn rate_limit_global_cap_applies_across_addresses() {
        let cfg = RateConfig {
            max_queries_sec_global: 1.0,
            max_queries_window: 60.0,
            ..RateConfig::default()
        };
        let mut rl = RateLimiter::default();
        let now = 2_000_000;
        let allowed = (0..200u8)
            .filter(|i| rl.check(Ipv4Addr::new(10, 1, 0, *i), now, &cfg))
            .count();
        assert_eq!(allowed, 60);
    }

    /// The original server's extra data: flags 0xb1, then the port, a SteamID, the keywords
    /// (sv_tags in lower case, CSteam3Server::UpdateGameTags) and the 64-bit game id 10.
    #[test]
    fn a2s_info_ends_with_the_extra_data_steam_sends() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut r = Responder::new(info()).with_live_feed(rx);
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("sv_tags"), "Dust,FUN");
        tx.send(LiveInfo::read(&cvars, "de_dust2", 32)).unwrap();
        let mut query = HEADER.to_vec();
        query.extend_from_slice(A2S_INFO_QUERY);
        let reply = r.handle(from(), &query).unwrap();
        let version = b"1.1.2.7/Stdio\0";
        let at = reply
            .windows(version.len())
            .position(|w| w == version)
            .unwrap()
            + version.len();
        let mut want = vec![0xb1];
        want.extend_from_slice(&27015u16.to_le_bytes());
        want.extend_from_slice(&STEAM_ID_ANON_GS.to_le_bytes());
        want.extend_from_slice(b"dust,fun\0");
        want.extend_from_slice(&10u64.to_le_bytes());
        assert_eq!(&reply[at..], want.as_slice());
    }

    /// Steam answers 20 A2S queries of a host frame and drops the rest. The other queries of
    /// the frame still get their answer.
    #[test]
    fn a_frame_answers_twenty_a2s_queries() {
        let frames = Arc::new(AtomicU64::new(0));
        let mut r = Responder::new(info()).with_frame_count(Arc::clone(&frames));
        let players = b"\xff\xff\xff\xffU\xff\xff\xff\xff";
        for _ in 0..2 {
            frames.fetch_add(1, Ordering::Relaxed);
            let answers = (0..50)
                .filter(|_| r.handle(from(), players).is_some())
                .count();
            assert_eq!(answers, 20);
            assert!(r.handle(from(), b"\xff\xff\xff\xffping\n").is_some());
        }
        // A map load runs no frame. The queries go on after a second.
        assert!(r.handle(from(), players).is_none());
        r.steam_since -= Duration::from_secs(1);
        assert!(r.handle(from(), players).is_some());
    }

    /// Steam sends 0 as the index of every player.
    #[test]
    fn a2s_player_lists_every_player_with_index_0() {
        let mut r = Responder::new(info());
        let since = Instant::now();
        for (name, frags) in [("ann", 3), ("bob", -1)] {
            let mut entry = PlayerEntry::new(since);
            entry.name = name.into();
            entry.frags = frags;
            r.player_list().lock().unwrap().push(entry);
        }
        let reply = r
            .handle(from(), b"\xff\xff\xff\xffU\xff\xff\xff\xff")
            .unwrap();
        assert_eq!(&reply[4..15], b"D\x02\0ann\0\x03\0\0\0");
        assert_eq!(&reply[19..28], b"\0bob\0\xff\xff\xff\xff");
    }

    #[test]
    fn random_and_cut_off_queries_under_identity_toml_are_bounded() {
        let queries = gs_identity::Queries {
            answer: gs_identity::Answer::Hybrid,
            ..gs_identity::Queries::default()
        };
        let mut r = responder();
        r.queries = Some(Arc::new(queries));
        let known: [&[u8]; 6] = [
            b"TSource Engine Query\0",
            b"U\x01\x02\x03\x04",
            b"V\xff\xff\xff\xff",
            b"details",
            b"players",
            b"getchallenge\n",
        ];
        let mut seed = 1u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for n in 0..50_000u32 {
            let mut packet = HEADER.to_vec();
            if n % 2 == 0 {
                let whole = known[next() as usize % known.len()];
                packet.extend_from_slice(&whole[..next() as usize % (whole.len() + 1)]);
            } else {
                packet.extend((0..next() % 40).map(|_| next() as u8));
            }
            packet.truncate(next() as usize % (packet.len() + 5));
            let from = SocketAddrV4::new(Ipv4Addr::from(next() % 500), 27005);
            if r.admits(from, &packet) {
                let replies = r.handle(from, &packet).into_iter().chain(r.take_more());
                assert!(replies.count() <= 3);
            }
            assert!(r.take_lines().len() <= 4);
        }
    }
}
