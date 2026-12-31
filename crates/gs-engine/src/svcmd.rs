//! The server console commands: `status`, `kick`, `users`, `maxplayers`, `cvarlist`,
//! `quit` and `exit`.
//!
//! They read the server through `Env::sv`, a snapshot the sim thread takes before the
//! console runs (`SignonServer::run_console`). A kick or a quit is a request in the
//! snapshot, and the sim thread carries it out after the run, so a command never
//! reaches into the clients itself.

use gs_proto::text::Text as _;
use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};

use gs_hooks::surface::{fcvar, CvarRef};
use gs_proto::info::MAX_KV_LEN;
use gs_proto::strtools::{atoi, token_waiting};

use crate::cmd::{cut_at_nul, file_extension, Args, Console, Env};
use crate::cvars::Cvars;
use crate::filecheck::is_added;
use crate::fs::{GameFs, SAVE_FOLDER};
use crate::ipfilter::SharedFilters;
use crate::mod_known::{NL_NEEDS_LOADED, NL_UNREFERENCED};
use crate::precache::{MAX_EVENTS, MAX_GENERIC, MAX_MODELS, MAX_SOUNDS, RES_FATALIFMISSING};
use crate::resources::{ResType, Resource, RES_CHECKFILE};
use crate::save::{self, SavedGlobal};
use crate::userban::{id_text, is_id_text, lan, UserId};

/// PROTOCOL_VERSION, as `status` prints it.
const PROTOCOL_VERSION: u32 = 48;

/// `g_psvs.maxclientslimit`.
const MAX_CLIENTS: u32 = 32;

/// Counter-Strike 1.6, the only game, is Steam app 10.
const GAME_APP_ID: u32 = 10;
/// `MAX_DECALS`.
const MAX_DECALS: usize = 512;

/// `net_local_adr`, written once by `NET_GetLocalAddress` and read by every `status` view.
/// It is shared instead of copied across the startup, map, and simulation threads.
pub type LocalAddress = Arc<Mutex<Option<String>>>;

pub fn shared_local_address(address: Option<String>) -> LocalAddress {
    Arc::new(Mutex::new(address))
}

pub fn read_local_address(address: &LocalAddress) -> Option<String> {
    address
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The process and frame values that `stats` prints.  The sim thread updates this once per
/// `sv_stats` frame, then copies it into the console's read-only [`SvView`].
#[derive(Debug, Clone, Copy, Default)]
pub struct HostStats {
    /// `100 * cpuPercent`, already limited to the original engine's 0.00 through 99.90 range.
    pub cpu_percent: f64,
    /// The elapsed real seconds since the process started.
    pub uptime_secs: i32,
    /// `g_userid - 1`, including users who have since left.
    pub users: u32,
    /// `1.0 / host_frametime`; zero before the first frame.
    pub fps: f64,
}

/// What a player's row of `status` and `users` shows, from the sim thread's clients.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerRow {
    /// The client slot, from 0.
    pub slot: usize,
    pub name: String,
    pub userid: u32,
    /// `network_userid`. SV_GetClientIDString gives its text, which depends on `sv_lan`.
    pub id: UserId,
    pub frags: i32,
    /// Seconds since the client was admitted.
    pub connected_secs: i32,
    pub ping: u16,
    pub loss: u8,
    /// `netchan_t::flow[FLOW_INCOMING].avgkbytespersec`.
    pub avg_in: f32,
    /// `netchan_t::flow[FLOW_OUTGOING].avgkbytespersec`.
    pub avg_out: f32,
    /// The client's address, as NET_AdrToString prints it.
    pub address: String,
    /// `client->active`: set by the spawn. `status` lists only these, and counts every row.
    pub active: bool,
    /// A fake client, which has no address.
    pub fake: bool,
    /// For an HLTV proxy, its `hspecs`, `hslots` and `hdelay` userinfo values, each None when
    /// the key is empty. None for a player.
    pub hltv: Option<[Option<i32>; 3]>,
    /// `client->userinfo`, for `user`.
    pub userinfo: Vec<u8>,
}

/// A kick the command asked for. The sim thread drops the slot with `reason`, which
/// svc_disconnect carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KickRequest {
    pub slot: usize,
    pub reason: String,
    /// What the client reads in its console before the disconnect (SV_ClientPrintf).
    pub print: Option<String>,
}

/// A level change a console command asked for. The sim thread carries it out at the
/// start of the next tick, never in the middle of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LevelChange {
    /// `map`: Host_Map_f. The new map starts from a cleared game.
    Map(String),
    /// `changelevel`: Host_Changelevel_f. The game state carries over.
    Changelevel(String),
    /// `changelevel2`: Host_Changelevel2_f. A one-slot server moves on in its unit, to the start
    /// spot that was named.
    Changelevel2 {
        map: String,
        startspot: Option<String>,
    },
    /// `restart` and `reload`: Host_Restart_f and Host_Reload_f. The clients stay, as with
    /// `changelevel`, and the game is cleared, as with `map`.
    Restart(String),
    /// A saved game: Host_Map with `loadGame`. The clients are dropped, and the new map starts
    /// paused, with the global state of the file.
    Load {
        map: String,
        globals: Vec<SavedGlobal>,
        /// The map file exists.
        there: bool,
        /// A folder where a saved game is for one player: `maxplayers` is 1 from here on.
        one_slot: bool,
    },
    /// `reload`: the level ends first, then `host_reload` picks what follows.
    Reload,
}

/// A `map` command that was rejected before it could request a level change.  Startup carries
/// this typed result across Host_InitializeGameDLL instead of recognizing its rendered text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapCommandError {
    TooLong,
    NotFound(String),
}

impl MapCommandError {
    pub fn message(&self) -> String {
        match self {
            Self::TooLong => "map change failed: command string is too long.".into(),
            Self::NotFound(name) => format!("map change failed: '{name}' not found on server."),
        }
    }
}

/// What a command asks for that ends the running map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// `shutdownserver`: the map ends and the console stays.
    Map,
    /// `quit` and `exit`.
    Quit,
    /// Sys_Error: terminate the process without Host_ShutdownServer.
    Fatal,
    /// `_restart`: the program starts again from its command line.
    Restart,
}

/// The server as the console commands see it. Built by the sim thread for one run.
#[derive(Debug, Default)]
pub struct SvView {
    /// A map is loaded. Without one, `users` and `status` say so.
    pub active: bool,
    pub paused: bool,
    pub hostname: String,
    /// gpszVersionString, as `version` in the status output.
    pub version: String,
    /// ProductName from the selected game's steam.inf (`cstrike` for Counter-Strike).
    pub product: String,
    /// build_number().
    pub build: u32,
    /// `net_local_adr`, for the `tcp/ip` line.
    pub local_address: LocalAddress,
    /// Steam_GSBSecure.
    pub secure: bool,
    /// What `status` says of Steam after `secure` or `insecure`.
    pub steam_note: &'static str,
    /// And the universe of the server's id, which the public one leaves empty.
    pub steam_universe: &'static str,
    pub map: String,
    /// `g_psvs.maxclients`.
    pub max_clients: usize,
    /// Host_InitializeGameDLL delays failed `+map` output until after Sys_InitGame and the game
    /// DLL.  This marker is typed so ordinary console text cannot accidentally enter that path.
    pub defer_map_errors: bool,
    pub deferred_map_errors: Vec<MapCommandError>,
    /// `mod_known` as `mcache` lists it: each name with its `needload`.
    pub cached_models: Vec<(String, u8)>,
    /// The admitted clients, in slot order.
    pub players: Vec<PlayerRow>,
    /// `sv.resources`, for the reference `rescount` and `reslist` commands.
    pub resources: Arc<[Resource]>,
    /// The process statistics Host_UpdateStats keeps for the `stats` command.
    pub stats: HostStats,
    /// The players the last command kicked. They are dropped before another command runs, so
    /// `players` never holds one whose kick is waiting.
    pub kicks: Vec<KickRequest>,
    /// The SayText texts of `say` for the players, to send after the run.
    pub says: Vec<Vec<u8>>,
    /// For each of `says`, the changed cvars that the players hear of before it.
    pub told_before_says: Vec<Vec<String>>,
    /// The commands for every client, which SV_BroadcastCommand puts in a svc_stufftext.
    pub stuffs: Vec<Vec<u8>>,
    /// A game command ran, which may have made a fake client that `players` does not have.
    pub stale: bool,
    /// The host clock (`realtime`), which the ban times count from.
    pub clock: f64,
    /// The IP filter list, shared with the net thread.
    pub filters: SharedFilters,
    /// Set by `quit`, `_restart` and `shutdownserver`. The sim thread obeys it after the run.
    pub stop: Option<Stop>,
    /// Set by `map` and `changelevel`. The sim thread takes it after the run.
    pub level_change: Option<LevelChange>,
    /// pfnResetGlobalState is to run on the running game.
    pub reset_global_state: bool,
}

/// What a command that a dedicated server without a map forwards to nobody prints. A dedicated
/// server has no client state, so the original ends at 1015. It is silent for `setinfo`, which does
/// not come here.
pub fn not_connected(env: &mut Env, args: &Args) {
    let name = gs_proto::text::decode(args.argv(0));
    let _ = writeln!(env.out, "Can't \"{name}\", not connected");
}

/// A command of the sign-on, typed at the console: only `spawn` answers, SV_New_f,
/// SV_SendRes_f (1642) and SV_BeginFileDownload_f (8070) return at once.
pub fn of_signon(env: &mut Env, args: &Args) {
    if !args.argv(0).eq_ignore_ascii_case(b"spawn") {
        return;
    }
    env.out.push_str(if args.argc() == 3 {
        "spawn is not valid from the console\n"
    } else {
        "spawn is not valid\n"
    });
}

/// The console port leaves the Steam
/// lines left out (no Steam here), the `log` argument left out, and the
/// `version`'s secure-mode text fixed at "insecure".
pub fn status(env: &mut Env, args: &Args) {
    name_server(env);
    let Some(sv) = env.sv.as_deref().filter(|sv| sv.active) else {
        not_connected(env, args);
        return;
    };
    let no_ip = env.cvars.float(CvarRef::Name("noip")) != 0.0;
    let out = &mut *env.out;
    let lan = lan(env.cvars);
    let (game, cvars) = (&mut env.game, &mut *env.cvars);
    let ids = &mut |id: &UserId| id_text(game, cvars, id, lan);
    status_prints(sv, no_ip, ids, true, &mut |text| out.push_str(text));
}

/// What COM_Log keeps of each piece that it writes to status.log.
const LOG_PIECE_MAX: usize = 1022;

pub fn stat(env: &mut Env, args: &Args) {
    name_server(env);
    let Some(sv) = env.sv.as_deref().filter(|sv| sv.active) else {
        not_connected(env, args);
        return;
    };
    let no_ip = env.cvars.float(CvarRef::Name("noip")) != 0.0;
    let lan = lan(env.cvars);
    let mut logged = String::new();
    let (game, cvars) = (&mut env.game, &mut *env.cvars);
    let ids = &mut |id: &UserId| id_text(game, cvars, id, lan);
    status_formatted_prints(sv, no_ip, ids, &mut |piece| {
        env.out.push_str(piece);
        logged.push_str(&cut_bytes(piece, LOG_PIECE_MAX));
    });
    if args.argc() == 2 && args.argv(1).eq_ignore_ascii_case(b"log") {
        if let Some(files) = env.files {
            let _ = files.append_game("status.log", &logged.raw());
        }
    }
}

/// Puts the `hostname` of this moment into the server's view: a line before this one may
/// have changed it.
fn name_server(env: &mut Env) {
    if let (Some(sv), Some(cvar)) = (
        env.sv.as_deref_mut(),
        env.cvars.get(CvarRef::Name("hostname")),
    ) {
        cvar.string().clone_into(&mut sv.hostname);
    }
}

fn secure_word(sv: &SvView) -> &'static str {
    if sv.secure {
        "secure"
    } else {
        "insecure"
    }
}

/// The calls of `Host_Status_Formatted_f` on the dedicated console and rcon path.
pub(crate) fn status_formatted_prints(
    sv: &SvView,
    no_ip: bool,
    ids: &mut dyn FnMut(&UserId) -> String,
    print: &mut dyn FnMut(&str),
) {
    print(&format!("hostname:  {}\n", sv.hostname));
    print(&format!(
        "version :  {PROTOCOL_VERSION}/{} {} {} tinyhlds {}\n",
        sv.version,
        sv.build,
        secure_word(sv),
        crate::VERSION
    ));
    if !no_ip {
        let local = read_local_address(&sv.local_address).unwrap_or_default();
        print(&format!("tcp/ip  :  {local}\n"));
    }
    print(&format!("map     :  {} at: 0 x, 0 y, 0 z\n", sv.map));
    let count = sv.players.len();
    print(&format!(
        "players :  {count} active ({} max)\n\n",
        sv.max_clients
    ));
    print(&format!(
        "{:<2}\t{:<9}\t{:<7}\t{:<20}\t{:<4}\t{:<8}\t{:<4}\t{:<4}\t{:<21}\n",
        "# ", "name", "userid ", "uniqueid ", "frag", "time    ", "ping", "loss", "adr"
    ));
    for p in sv.players.iter().filter(|p| p.active) {
        let minutes = p.connected_secs / 60;
        let hours = minutes / 60;
        let time = if minutes != 0 && hours != 0 {
            format!(
                "{hours:<2}:{:02}:{:02}",
                minutes % 60,
                p.connected_secs % 60
            )
        } else {
            format!("{minutes:02}:{:02}", p.connected_secs % 60)
        };
        let id = if p.fake { "BOT".to_owned() } else { ids(&p.id) };
        let name = byte_field(&format!("\"{}\"", p.name), 9);
        print(&format!(
            "{:<2.2}\t{}\t{:<7.7}\t{:<20.20}\t{:<4.4}\t{:<8.8}\t{:<4.4}\t{:<4.4}\t{:<21.21}\n",
            format!("{:<2}", p.slot + 1),
            name,
            format!("{:<7}", p.userid),
            id,
            format!("{:<4}", p.frags),
            time,
            format!("{:<4}", p.ping),
            format!("{:<4}", p.loss),
            p.address,
        ));
    }
    print(&format!("{count} users\n"));
}

/// `%-9.9s` limits and pads bytes, unlike Rust's Unicode-scalar string precision.  Names arrive
/// as UTF-8 here, so a partial code point has no `String` representation; retaining only whole
/// code points still makes the field's byte width and following columns match C for every valid
/// client name.
fn byte_field(text: &str, width: usize) -> String {
    let text = cut_bytes(text, width);
    format!("{text}{}", " ".repeat(width.saturating_sub(text.len())))
}

pub fn motd(env: &mut Env) {
    let name = env.cvars.string(CvarRef::Name("motdfile"));
    // `COM_IsAbsolutePath` has its historic inverted return value: it returns true for a relative
    // name. Host_Motd_f therefore refuses the default `motd.txt`; the original engine really prints
    // this bug, as the original does.
    if !com_is_valid_path(name) || com_is_absolute_path(name) {
        let _ = writeln!(
            env.out,
            "Unable to open {name} (contains illegal characters)"
        );
        return;
    }
    if !file_extension(&name.raw()).eq_ignore_ascii_case(b"txt") {
        let _ = writeln!(
            env.out,
            "Invalid motdfile name {name} (wrong file extension, must be .txt)"
        );
        return;
    }
    // The name goes behind each folder of the search path, so its leading slash does not leave
    // them.
    let Some(data) = env.files.and_then(|files| files.read(name).ok()) else {
        let _ = writeln!(env.out, "Unable to open {name}");
        return;
    };
    if data.is_empty() {
        return;
    }
    env.out.push_str("motd:");
    // strchr stops at the first zero byte, and Con_Printf cuts a line at 4095 bytes, its
    // newline too.
    for line in cut_at_nul(&data).split(|&byte| byte == b'\n') {
        let line = [line, b"\n"].concat();
        let line = &line[..line.len().min(4095)];
        env.out.push_str(&gs_proto::text::decode(line));
    }
}

pub fn motd_write(env: &mut Env, args: &Args) {
    // A map must be active, just as `g_psv.active` gates the original file creation.
    if !env.sv.as_deref().is_some_and(|sv| sv.active) {
        return;
    }
    let name = env.cvars.string(CvarRef::Name("motdfile"));
    if !safe_motd_write_name(name) {
        let _ = writeln!(env.out, "Invalid motdfile name ({name})");
        return;
    }
    let Some(files) = env.files else {
        let _ = writeln!(env.out, "Unable to open {name}");
        return;
    };
    let mut text = args.args().to_vec();
    // `Cmd_Args` is bounded by MAX_CMD_LINE, below the original engine's 2048-byte temporary. The
    // loop follows its in-place `\\n` replacement, including its one-byte advance after a removal.
    let mut at = 0;
    while at + 1 < text.len() {
        if text[at] == b'\\' && text[at + 1] == b'n' {
            text[at] = b'\n';
            text.remove(at + 1);
        }
        at += 1;
    }
    if files.write_game(name, &text).is_ok() {
        env.out.push_str("Done.\n");
    } else {
        let _ = writeln!(env.out, "Unable to open {name}");
    }
}

/// Its test deliberately permits one leading slash or
/// backslash; Host_Motd_f's following, inverted `COM_IsAbsolutePath` call decides the result.
fn com_is_valid_path(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("\\\\")
        && !name.contains([':', '~', '\n', '\r'])
        && !name.contains("..")
}

/// The source's misnamed function: false for an actual absolute path and true for a relative one.
fn com_is_absolute_path(name: &str) -> bool {
    !name.contains(':') && !name.starts_with(['/', '\\'])
}

/// `IsSafeFileToDownload` plus Host_Motd_Write_f's case-sensitive `.txt` test. The original looks
/// at the first MAX_PATH - 1 bytes only, and refuses no length.
fn safe_motd_write_name(name: &str) -> bool {
    if name.starts_with('!') {
        return name.contains(".txt");
    }
    let lower = gs_proto::text::cut(name, 259).to_ascii_lowercase();
    let first = lower.find('.');
    let Some(first) = first else {
        return false;
    };
    let Some(last) = lower.rfind('.') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains(['\\', ':', '~'])
        && first == last
        && lower[first..].len() == 4
        && ![
            ".cfg", ".lst", ".exe", ".vbs", ".com", ".bat", ".dll", ".ini", ".log", ".sys",
        ]
        .iter()
        .any(|extension| &lower[first..] == *extension)
        && !lower.contains("halflife.wad")
        && !lower.contains("pak0.pak")
        && !lower.contains("xeno.wad")
        && name.contains(".txt")
        && std::path::Path::new(name).components().all(|part| {
            matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

pub fn stats(env: &mut Env) {
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let (players, avg_in, avg_out) = sv.players.iter().filter(|p| !p.fake).fold(
        (0usize, 0.0f64, 0.0f64),
        |(players, avg_in, avg_out), player| {
            (
                players + 1,
                avg_in + f64::from(player.avg_in),
                avg_out + f64::from(player.avg_out),
            )
        },
    );
    let stats = sv.stats;
    let _ = writeln!(env.out, "CPU   In    Out   Uptime  Users   FPS    Players");
    let _ = writeln!(
        env.out,
        "{:5.2} {:5.2} {:5.2} {:7} {:5} {:7.2} {:7}",
        stats.cpu_percent as f32,
        avg_in as f32,
        avg_out as f32,
        stats.uptime_secs / 60,
        stats.users,
        stats.fps as f32,
        players
    );
}

/// Career state only changes Condition Zero's
/// client UI; its dedicated-server effect is the same map command.
pub fn career(env: &mut Env, args: &Args) {
    map_level(env, args);
}

pub fn maps(env: &mut Env, args: &Args) {
    if args.argc() != 2 {
        env.out
            .push_str("Usage:  maps <substring>\nmaps * for full listing\n");
        return;
    }
    let query = args.argv(1);
    if query.is_empty() {
        return;
    }
    let query = (!query.starts_with(b"*")).then_some(query);
    env.out.push_str("-------------\n");
    for outdated in [true, false] {
        let mut failed = String::new();
        let names = env.files.map_or_else(Vec::new, |files| {
            files.list_maps(|dir| {
                let _ = writeln!(failed, "scandir failed:{}", dir.display());
            })
        });
        // FindFirstFile's printf: to stdout, so an rcon reply has none.
        if !failed.is_empty() {
            env.cvars.log_mut().print_stdout(env.out, &failed);
        }
        for name in &names {
            if !name.to_ascii_lowercase().ends_with(".bsp") {
                continue;
            }
            if query.is_some_and(|query| {
                name.raw()
                    .get(..query.len())
                    .is_none_or(|prefix| !prefix.eq_ignore_ascii_case(query))
            }) {
                continue;
            }
            if name.raw().len() + "maps/".len() >= 64 {
                let _ = writeln!(env.out, "Map name too long: {name}");
                continue;
            }
            let bytes = env
                .files
                .and_then(|files| {
                    files
                        .read_prefix(&format!("maps/{name}"), 124)
                        .ok()
                        .flatten()
                })
                .unwrap_or_default();
            let version = bytes
                .get(..4)
                .and_then(|bytes| bytes.try_into().ok())
                .map(i32::from_le_bytes);
            match (outdated, version == Some(30)) {
                (true, false) => {
                    let _ = writeln!(env.out, "OUTDATED:  {name}");
                }
                (false, true) => {
                    let _ = writeln!(env.out, "{name}");
                }
                _ => {}
            }
        }
    }
}

/// Unlike the original engine, tinyhlds deliberately has no build date or source hash in its
/// reproducible binaries.
pub fn version(env: &mut Env) {
    let version = env
        .sv
        .as_deref()
        .map_or("1.0.1.4", |sv| sv.version.as_str());
    let build = env.sv.as_deref().map_or(0, |sv| sv.build);
    let product = env
        .sv
        .as_deref()
        .filter(|sv| !sv.product.is_empty())
        .map_or("valve", |sv| sv.product.as_str());
    let _ = write!(
        env.out,
        "Protocol version {PROTOCOL_VERSION}\nExe version {version} ({product})\n"
    );
    let _ = write!(
        env.out,
        "tinyhlds version: {}\nBuild date: not recorded ({build})\nBuild from: https://github.com/tinyHLDS/tinyhlds\n",
        crate::VERSION
    );
}

/// A tinyhlds process has no Steam server
/// object, so this is the branch the original takes before one is initialized.
pub fn setmaster(env: &mut Env, args: &Args) {
    if !env.sv.as_deref().is_some_and(|sv| sv.active) {
        env.out
            .push_str("Usage:\nSetmaster unavailable, start a server first.\n");
    } else if !(2..=5).contains(&args.argc()) {
        env.out.push_str("Usage:\nSetmaster <enable | disable>\n");
    }
}

pub fn load(console: &mut Console, env: &mut Env, args: &Args) {
    if args.argc() != 2 {
        env.out.push_str("load <savename> : load a game\n");
        return;
    }
    if !host_load(console, env, args.argv(1)) {
        env.out.push_str("Error loading saved game\n");
    }
}

/// Loads the saved game `name`. False when there is none that can be read.
///
/// The files of the levels are unpacked as the original unpacks them, cut short. The map that
/// follows starts with its own entities: LoadGamestate, which would restore them from such a file,
/// is not ported.
fn host_load(console: &mut Console, env: &mut Env, name: &[u8]) -> bool {
    // A `_N` slot name never loads: the original reads the number from the underscore on, which
    // gives 0. COM_TokenWaiting is true for any character that is not a space.
    let slot = name.first() == Some(&b'_') && token_waiting(&name[1..]);
    if name.windows(2).any(|two| two == b"..") {
        env.out.push_str("Relative pathnames are not allowed.\n");
        return false;
    }
    if name.is_empty() || slot {
        return false;
    }
    let mut path = [&*SAVE_FOLDER.raw(), b"/", name].concat();
    path.truncate(251);
    // COM_DefaultExtension looks for a dot in the last part of the path only.
    let last = path.rsplit(|c| matches!(c, b'/' | b'\\')).next();
    if !last.is_some_and(|last| last.contains(&b'.')) {
        path.extend_from_slice(b".sav");
    }
    let path = gs_proto::text::decode(&path).replace('\\', "/");
    let _ = writeln!(env.out, "Loading game from {path}...");
    let Some(files) = env.files else {
        return false;
    };
    let Some(saved) = files.read_save(&path, save::MAX_SAVE_BYTES) else {
        return false;
    };
    clear_game_state(env);
    let Some(header) = save::read_header(&saved) else {
        // No dedicated server knows this command: it only makes a line with sv_echo_unknown_cmd.
        console.add_text(env, b"\ndisconnect\n");
        return false;
    };
    // Each file is `mapCount` bytes long. A count past the limit of the entries is no real
    // one, and such a file stays as short as the saved game.
    let count = usize::try_from(header.map_count).ok();
    let count = count
        .filter(|&count| count <= save::MAX_ENTRIES)
        .unwrap_or(0);
    for (name, data) in save::level_files(&saved, &header) {
        let mut data = data.to_vec();
        data.resize(data.len().max(count), 0);
        files.write_level_file(&name, &data);
    }
    env.cvars.set_float(CvarRef::Name("deathmatch"), 0.0);
    env.cvars.set_float(CvarRef::Name("coop"), 0.0);
    let folder = files.game_name();
    let one_slot = ["valve", "bshift", "gearbox"]
        .iter()
        .any(|one| folder.eq_ignore_ascii_case(one));
    if one_slot {
        // `maxplayers` is a command, so Cvar_SetValue finds no variable.
        env.cvars
            .con_dprintf("Cvar_Set: variable \"maxplayers\" not found\n");
    }
    let map = gs_proto::text::decode(&header.map).into_owned();
    // The name is from the file, so it stays in `maps`.
    let there = !map.contains("..")
        && !map.contains(['/', '\\'])
        && files.resolve(&format!("maps/{map}.bsp")).is_some();
    let running = env.sv.as_deref().is_some_and(|sv| sv.active);
    if let Some(sv) = env.sv.as_deref_mut().filter(|_| one_slot && !running) {
        sv.max_clients = 1;
    }
    // A running map is left first, and the sim thread says that the next one is missing.
    if there || running {
        if let Some(sv) = env.sv.as_deref_mut() {
            sv.level_change = Some(LevelChange::Load {
                map,
                globals: header.globals,
                there,
                one_slot,
            });
        }
    } else {
        // Host_Map has shut the server down when SV_SpawnServer finds no map.
        let _ = writeln!(env.out, "Couldn't spawn server maps/{map}.bsp");
        stop(env, Stop::Map);
    }
    true
}

/// Forgets the levels and the global state of the last saved game.
///
/// S_StopAllSounds is for a client.
fn clear_game_state(env: &mut Env) {
    if let Some(files) = env.files {
        clear_save_directory(env.cvars, files, env.out);
    }
    if let Some(sv) = env.sv.as_deref_mut() {
        sv.reset_global_state = true;
    }
}

/// `GameFs::clear_save_directory`, with the printf of FindFirstFile.
pub fn clear_save_directory(cvars: &mut Cvars, files: &GameFs, out: &mut String) {
    files.clear_save_directory(|dir| scandir_failed(cvars, out, dir));
}

/// FindFirstFile's printf: to stdout, so an rcon reply has none.
fn scandir_failed(cvars: &mut Cvars, out: &mut String, dir: &Path) {
    let text = format!("scandir failed:{}\n", dir.display());
    cvars.log_mut().print_stdout(out, &text);
}

/// Why no game is saved. A dedicated server has no local client, so there is always a reason,
/// and the words after the command are never read.
fn valid_save_error(env: &mut Env) {
    match env.sv.as_deref() {
        None | Some(SvView { active: false, .. }) => {
            env.out.push_str("Not playing a local game.\n")
        }
        Some(sv) if sv.max_clients != 1 => env.out.push_str("Can't save multiplayer games.\n"),
        Some(_) => env.out.push_str("Can't save during transition.\n"),
    }
}

pub fn save(env: &mut Env) {
    valid_save_error(env);
}

pub fn autosave(env: &mut Env) {
    valid_save_error(env);
}

/// The original prints where each model's cache is, an address that says nothing here.
pub fn mcache(env: &mut Env) {
    env.out.push_str("Cached models:\n");
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    for (name, needload) in &sv.cached_models {
        let mark = |bit, mark| if needload & bit != 0 { mark } else { "" };
        let unreferenced = mark(NL_UNREFERENCED, " (!R)");
        let unloaded = mark(NL_NEEDS_LOADED, " (!P)");
        let _ = writeln!(env.out, "   (nil) : {name}{unreferenced}{unloaded}");
    }
}

pub fn rescount(env: &mut Env) {
    let resources = env
        .sv
        .as_deref()
        .map_or(&[][..], |sv| sv.resources.as_ref());
    // The files of `filecheck.toml` are not the map's resources.
    let resources: Vec<_> = resources.iter().filter(|r| !is_added(r)).collect();
    if resources.is_empty() {
        env.out
            .push_str("--------------\nNo precached resources.\n\n");
        return;
    }
    let count = |kind| {
        resources
            .iter()
            .filter(|resource| resource.kind == kind)
            .count()
    };
    let _ = writeln!(env.out, "\n  Type    : Total Limit\n");
    let _ = writeln!(
        env.out,
        "  model   : {:<5} {:<5}",
        count(ResType::Model),
        MAX_MODELS - 2
    );
    let _ = writeln!(
        env.out,
        "  sound   : {:<5} {:<5}",
        count(ResType::Sound),
        MAX_SOUNDS - 1
    );
    let _ = writeln!(
        env.out,
        "  generic : {:<5} {:<5}",
        count(ResType::Generic),
        MAX_GENERIC
    );
    let _ = writeln!(
        env.out,
        "  event   : {:<5} {:<5}",
        count(ResType::EventScript),
        MAX_EVENTS - 1
    );
    let _ = writeln!(
        env.out,
        "  decal   : {:<5} {:<5}",
        count(ResType::Decal),
        MAX_DECALS - 1
    );
    let _ = writeln!(
        env.out,
        "------------------------\n{} Total of precached resource count\n",
        resources.len()
    );
}

pub fn reslist(env: &mut Env, args: &Args) {
    let name = args.argv(1);
    let known = [
        b"sound".as_slice(),
        b"model",
        b"decal",
        b"generic",
        b"event",
    ];
    if args.argc() == 1
        || (!name.is_empty() && !known.iter().any(|kind| name.eq_ignore_ascii_case(kind)))
    {
        env.out
            .push_str("Usage:  reslist <sound | model | decal | generic | event>\n");
        return;
    }
    // The original validates without case but selects with the original first byte.
    let kind = match name.first() {
        Some(b'm') => ResType::Model,
        Some(b'd') => ResType::Decal,
        Some(b'g') => ResType::Generic,
        Some(b'e') => ResType::EventScript,
        _ => ResType::Sound,
    };
    let Some(sv) = env.sv.as_deref() else {
        return;
    };
    let resources: Vec<_> = sv
        .resources
        .iter()
        .filter(|resource| resource.kind == kind && !is_added(resource))
        .collect();
    let width = resources
        .iter()
        .map(|resource| resource.name.len())
        .max()
        .unwrap_or(0)
        .max(8);
    let _ = writeln!(
        env.out,
        "\n{:>4}  {:<4} : {:<width$} {:<10} {:<8} {:<26}\n",
        "#", "Index", "FileName", "Size", "MD5", "Flags"
    );
    for (pos, resource) in resources.iter().enumerate() {
        let mut flags = String::new();
        if resource.flags & RES_CHECKFILE != 0 {
            flags.push_str("CHECKFILE");
        }
        if resource.flags & RES_FATALIFMISSING != 0 {
            if !flags.is_empty() {
                flags.push(' ');
            }
            flags.push_str("FATALIFMISSING");
        }
        let md5: String = resource.md5[..4]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let size = format!("{:.2}K", resource.size as f32 / 1024.0);
        let _ = writeln!(
            env.out,
            "{:>4}. {:<4}  : {:<width$} {:<10} {:<8} {:<26}",
            pos + 1,
            resource.index,
            resource.name,
            size,
            md5,
            if flags.is_empty() { "-" } else { &flags },
        );
    }
    let _ = writeln!(
        env.out,
        "--------------\n{} Total {}'s\n",
        resources.len(),
        gs_proto::text::decode(name)
    );
}

/// The `SWDS` branch.
pub fn writecfg(env: &mut Env, args: &Args) {
    let name = gs_proto::text::decode(args.args());
    let name = &*gs_proto::text::cut(&name, 256);
    if name.contains("..")
        || ["config", "autoexec", "listenserver", "server", "userconfig"]
            .iter()
            .any(|blocked| name.eq_ignore_ascii_case(blocked))
    {
        env.out
            .push_str("skipping writecfg output, invalid filename given\n");
    }
}

/// What pfnEndSection prints before it queues `disconnect`, and whether the line is for a developer
/// only. The original also sets the state of the DLL, which a dedicated server reads for its quit
/// alone.
pub(crate) fn end_section_notice(section: &str) -> Option<(bool, &'static str)> {
    if section.is_empty() {
        return Some((false, " endsection with no arguments\n"));
    }
    let known = ["_oem_end_training", "_oem_end_logo", "_oem_end_demo"];
    let unknown = !known.iter().any(|name| section.eq_ignore_ascii_case(name));
    unknown.then_some((true, " endsection with unknown Section keyvalue\n"))
}

/// The valid command only changes the absent local
/// client's sound state on a dedicated server.
pub fn soundfade(env: &mut Env, args: &Args) {
    if !matches!(args.argc(), 3 | 5) {
        env.out
            .push_str("soundfade <percent> <hold> [<out> <int>]\n");
    }
}

/// Dedicated-server branch.
pub fn startdemos(env: &mut Env) {
    if !env.sv.as_deref().is_some_and(|sv| sv.active) {
        env.out
            .push_str("Cannot play demos on a dedicated server.\n");
    }
}

/// The calls of Host_Status_f, one `print` per call. The release ends the version line instead of
/// having its own: tools that read this text count its lines. A client's `status` (`conprint` false) sends
/// each as its own svc_print, and shows an address only for a proxy. Every row of `sv.players` is
/// an admitted client, a bot too, so their number is the count.
pub(crate) fn status_prints(
    sv: &SvView,
    no_ip: bool,
    ids: &mut dyn FnMut(&UserId) -> String,
    conprint: bool,
    print: &mut dyn FnMut(&str),
) {
    print(&format!("hostname:  {}\n", sv.hostname));
    print(&format!(
        "version :  {}/{} {} {} {}{} ({}) tinyhlds {}\n",
        PROTOCOL_VERSION,
        sv.version,
        sv.build,
        secure_word(sv),
        sv.steam_note,
        sv.steam_universe,
        GAME_APP_ID,
        crate::VERSION
    ));
    if !no_ip {
        let local = read_local_address(&sv.local_address).unwrap_or_default();
        print(&format!("tcp/ip  :  {local}\n"));
    }
    print(&format!("map     :  {} at: 0 x, 0 y, 0 z\n", sv.map));
    // SV_CountPlayers counts every admitted client; the rows are the active ones.
    let count = sv.players.len();
    print(&format!(
        "players :  {} active ({} max)\n\n",
        count, sv.max_clients
    ));
    print("#      name userid uniqueid frag time ping loss adr\n");
    // hltv_specs, hltv_slots and hltv_delay are declared once for the whole loop, so a proxy
    // without a key shows the previous proxy's value.
    let mut hltv_vals = [0i32; 3];
    for p in sv.players.iter().filter(|p| p.active) {
        print(&format!(
            "#{:>2} {:>8} {} {}",
            p.slot + 1,
            format!("\"{}\"", p.name),
            p.userid,
            if p.fake { "BOT".into() } else { ids(&p.id) }
        ));
        if let Some(hltv) = p.hltv {
            for (kept, got) in hltv_vals.iter_mut().zip(hltv) {
                if let Some(v) = got {
                    *kept = v;
                }
            }
            let [specs, slots, delay] = hltv_vals.map(|v| v as u32);
            print(&format!(" hltv:{specs}/{slots} delay:{delay}"));
        } else {
            print(&format!(" {:>3}", p.frags));
        }
        let minutes = p.connected_secs / 60;
        let seconds = p.connected_secs % 60;
        let hours = minutes / 60;
        if hours != 0 {
            print(&format!(" {:>2}:{:02}:{:02}", hours, minutes % 60, seconds));
        } else {
            print(&format!(" {:02}:{:02}", minutes, seconds));
        }
        print(&format!(" {:>4}  {:>3}", p.ping, p.loss));
        // Only an internet address is shown.
        if !p.fake && (conprint || p.hltv.is_some()) {
            print(&format!(" {}\n", p.address));
        } else {
            print("\n");
        }
    }
    print(&format!("{count} users\n"));
}

pub fn users(env: &mut Env) {
    let lan = lan(env.cvars);
    let out = &mut *env.out;
    let Some(sv) = env.sv.as_deref().filter(|sv| sv.active) else {
        let _ = writeln!(out, "Can't 'users', not running a server");
        return;
    };
    let _ = writeln!(out, "userid : uniqueid : name");
    let _ = writeln!(out, "------ : ---------: ----");
    let mut count = 0;
    for p in sv.players.iter().filter(|p| !p.fake && !p.name.is_empty()) {
        let id = id_text(&mut env.game, env.cvars, &p.id, lan);
        let _ = writeln!(out, "{:>6} : {} : {}", p.userid, id, p.name);
        count += 1;
    }
    let _ = writeln!(out, "{count} users");
}

/// `say` and `say_team` of the console, where both do the same. The sim thread sends the text
/// to the players after the run. Without a map the line shows all the same.
pub fn say(env: &mut Env, args: &Args) {
    const TEXT_MAX: usize = 127;
    let Some(sv) = env.sv.as_deref_mut().filter(|_| args.argc() >= 2) else {
        return;
    };
    let mut said = args.args();
    // The quotes of `say "text"` go.
    if let Some(rest) = said.strip_prefix(b"\"") {
        said = &rest[..rest.len().saturating_sub(1)];
    }
    let hostname = env.cvars.string(CvarRef::Name("hostname"));
    let mut text = format!("<{hostname}> ").raw().into_owned();
    text.truncate(TEXT_MAX);
    said = &said[..said.len().min(63).min(TEXT_MAX - text.len())];
    text.extend_from_slice(said);

    let mut prepared = Vec::with_capacity(TEXT_MAX);
    for byte in &text {
        // The full width forms of the two characters, which the client does not replace.
        let bytes = match byte {
            b'#' => "\u{FF03}".as_bytes(), // lossy: a constant
            b'%' => "\u{FF05}".as_bytes(), // lossy: a constant
            _ => std::slice::from_ref(byte),
        };
        if prepared.len() + bytes.len() > TEXT_MAX {
            break;
        }
        prepared.extend_from_slice(bytes);
    }
    // The original prints a change inside the command that makes it, so those of the lines before
    // this one go out in front of the message.
    sv.told_before_says.push(env.cvars.take_server_notices());
    sv.says.push(prepared);

    let _ = writeln!(env.out, "{}", gs_proto::text::decode(&text));
    let line = [b"Server say \"".as_slice(), said, b"\"\n"].concat();
    env.cvars.log_printf(&line, Some(env.out));
}

/// Kicks by a user id, a Steam id or a name. The sim thread sends the print and the disconnect
/// with the reason, before another command runs.
pub fn kick(env: &mut Env, args: &Args) {
    if args.argc() <= 1 {
        let _ = writeln!(env.out, "usage:  kick < name > | < # userid > [reason]");
        return;
    }
    let Some(sv) = env.sv.as_deref_mut().filter(|sv| sv.active) else {
        not_connected(env, args);
        return;
    };
    let lan = lan(env.cvars);
    let first = args.argv(1);
    let players = &sv.players;
    let find = |wanted: &dyn Fn(&PlayerRow) -> bool| players.iter().find(|p| wanted(p)).cloned();
    let (hit, message) = if first.first() == Some(&b'#') {
        let (id_text, mut args_start) = if args.argc() <= 2 || first.len() > 1 {
            (&first[1..], 2)
        } else {
            (args.argv(2), 3)
        };
        let searchid = atoi(id_text) as u32;
        let is_steam = is_id_text(id_text);
        let id = if is_steam {
            // The tokenizer splits `STEAM_0:1:2` at the colons.
            let parts = [
                id_text,
                args.argv(args_start + 1),
                args.argv(args_start + 3),
            ];
            args_start += 4;
            let id = parts.join(&b':');
            id[..id.len().min(62)].to_vec()
        } else {
            id_text[..id_text.len().min(63)].to_vec()
        };
        let hit = players
            .iter()
            .find(|p| {
                (searchid != 0 && p.userid == searchid)
                    || crate::userban::id_text(&mut env.game, env.cvars, &p.id, lan)
                        .raw()
                        .eq_ignore_ascii_case(&id)
            })
            .cloned();
        (hit, kick_message(args, args_start, is_steam))
    } else {
        let hit = find(&|p| p.name.raw().eq_ignore_ascii_case(first));
        (hit, kick_message(args, 2, false))
    };
    let Some(player) = hit else {
        return;
    };
    let (who, id) = (
        "Console",
        id_text(&mut env.game, env.cvars, &player.id, lan),
    );
    let (reason, print, text) = match message {
        Some(m) => (
            // SV_DropClient takes it as a format. Any other use of `%` prints what is in memory.
            format!("Kicked :{}", m.replace("%%", "%")),
            format!("Kicked by {who}: {m}\n"),
            format!(
                "Kick: \"{}<{}><{}><>\" was kicked by \"{who}\" (message \"{m}\")\n",
                player.name, player.userid, id
            ),
        ),
        None => (
            "Kicked".to_string(),
            format!("Kicked by {who}\n"),
            format!(
                "Kick: \"{}<{}><{}><>\" was kicked by \"{who}\"\n",
                player.name, player.userid, id
            ),
        ),
    };
    sv.kicks.push(KickRequest {
        slot: player.slot,
        reason,
        print: Some(print),
    });
    env.cvars.log_printf(&text.raw(), Some(env.out));
}

/// The reason after the id or name: the original takes `dataLen` bytes of the argument text, where
/// `dataLen` is the arguments before `args_start` each with a NUL. The reason is what is left, if
/// the text reaches past them. The parts of a Steam id have no separator, so four bytes less. The
/// reason is cut to 255 bytes, then its escapes are replaced.
fn kick_message(args: &Args, args_start: usize, is_steam: bool) -> Option<String> {
    if args.argc() <= args_start {
        return None;
    }
    let mut data_len: usize = (1..args_start).map(|i| args.argv(i).len() + 1).sum();
    if is_steam {
        data_len -= 4;
    }
    let reason = args.args().get(data_len..)?;
    let reason = replace_escape_sequences(&reason[..reason.len().min(255)]);
    Some(gs_proto::text::decode(&reason).into_owned())
}

/// `\t`, `\n` and `\\` become their character; any other escape keeps its backslash.
fn replace_escape_sequences(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.iter().copied();
    while let Some(byte) = rest.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match rest.next() {
            Some(b't') => out.push(b'\t'),
            Some(b'n') => out.push(b'\n'),
            Some(b'\\') => out.push(b'\\'),
            other => {
                out.push(b'\\');
                out.extend(other);
            }
        }
    }
    out
}

/// Whether `text` starts with `prefix`, in any letter case.
pub(crate) fn has_prefix_ignore_case(text: &[u8], prefix: &[u8]) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// With an argument the engine pauses (DLL_PAUSED), and a dedicated server goes on all the same.
pub fn quit(env: &mut Env, args: &Args) {
    if args.argc() == 1 {
        stop(env, Stop::Quit);
    }
}

/// Asks the sim thread to end the map.
///
/// They only set `giActive`, so the rest of the line still runs, and the later one of `quit` and
/// `_restart` counts. `quit` has shut the server down by then.
pub fn stop(env: &mut Env, how: Stop) {
    let Some(sv) = env.sv.as_deref_mut() else {
        return;
    };
    if how != Stop::Map || (sv.active && sv.stop.is_none()) {
        sv.stop = Some(how);
    }
    sv.active &= how != Stop::Quit;
}

/// `restart` loads the running map again. `reload` ends the level, and `host_reload` follows.
pub fn restart(env: &mut Env, args: &Args) {
    let Some(sv) = env.sv.as_deref().filter(|sv| sv.active) else {
        return;
    };
    let change = if args.argv(0).eq_ignore_ascii_case(b"reload") {
        LevelChange::Reload
    } else {
        LevelChange::Restart(sv.map.clone())
    };
    clear_game_state(env);
    if let Some(sv) = env.sv.as_deref_mut() {
        sv.level_change = Some(change);
    }
}

/// The part of `reload` after the level has ended: the newest saved game, or else the map of
/// the last `map` command. The sim thread calls it for `LevelChange::Reload`.
pub fn host_reload(console: &mut Console, env: &mut Env) {
    let (cvars, out) = (&mut *env.cvars, &mut *env.out);
    let newest = env
        .files
        .and_then(|files| files.newest_save(|dir| scandir_failed(cvars, out, dir)));
    if newest.is_some_and(|name| host_load(console, env, &gs_proto::text::of_os(&name).raw())) {
        return;
    }
    let map = env.cvars.string(CvarRef::Name("HostMap")).to_string();
    if let Some(sv) = env.sv.as_deref_mut() {
        sv.level_change = Some(LevelChange::Restart(map));
    }
}

/// The refusals, and what the command line asks for. The sim thread does the rest.
pub fn changelevel2(env: &mut Env, args: &Args) {
    let refusal = match env.sv.as_deref_mut() {
        _ if args.argc() < 2 => {
            "changelevel2 <levelname> : continue game on a new level in the unit"
        }
        Some(sv) if sv.active && !sv.paused && sv.max_clients == 1 => {
            // `char level[64]` and `_startspot[64]`; a spot only with more than the map.
            let text = |n| {
                let arg = args.argv(n);
                gs_proto::text::decode(&arg[..arg.len().min(63)]).into_owned()
            };
            sv.level_change = Some(LevelChange::Changelevel2 {
                map: text(1),
                startspot: (args.argc() != 2).then(|| text(2)),
            });
            return;
        }
        Some(sv) if sv.active && !sv.paused => {
            "changelevel2 <levelname> : not for use with multiplayer games"
        }
        _ => "Only the server may changelevel",
    };
    let _ = writeln!(env.out, "{refusal}");
}

pub(crate) fn info_print(out: &mut String, mut rest: &[u8]) {
    let until_slash = |text: &[u8]| text.iter().position(|&c| c == b'\\').unwrap_or(text.len());
    let cut = |text: &[u8]| text[..text.len().min(MAX_KV_LEN)].to_vec();
    while !rest.is_empty() {
        rest = rest.strip_prefix(b"\\").unwrap_or(rest);
        let (key, after) = rest.split_at(until_slash(rest));
        let after = after.strip_prefix(b"\\").unwrap_or(after);
        let (value, next) = after.split_at(until_slash(after));
        let mut line = cut(key);
        line.resize(line.len().max(20), b' ');
        line.extend(if after.is_empty() {
            b"MISSING VALUE".to_vec()
        } else {
            cut(value)
        });
        let _ = writeln!(out, "{}", gs_proto::text::decode(&line));
        rest = next;
    }
}

/// What `serverinfo` and `localinfo` have in common: the list, and the checks before a change.
/// Returns the key and the value to set.
fn info_command<'a>(env: &mut Env, args: &'a Args, title: &str) -> Option<(&'a [u8], &'a [u8])> {
    let name = title.to_lowercase() + "info";
    let refusal = match args.argc() {
        1 => {
            let _ = writeln!(env.out, "{title} info settings:");
            let info = if title == "Server" {
                env.cvars.serverinfo()
            } else {
                &env.cvars.localinfo
            };
            info_print(env.out, info);
            return None;
        }
        3 if args.argv(1).starts_with(b"*") => "Star variables cannot be changed.",
        3 => return Some((args.argv(1), args.argv(2))),
        _ => &format!("usage: {name} [ <key> <value> ]"),
    };
    let _ = writeln!(env.out, "{refusal}");
    None
}

pub fn serverinfo(env: &mut Env, args: &Args) {
    let Some((key, value)) = info_command(env, args, "Server") else {
        return;
    };
    env.cvars.set_serverinfo_cvar(key, value);
    if let Some(sv) = env.sv.as_deref_mut().filter(|sv| sv.active) {
        let info = env.cvars.serverinfo();
        sv.stuffs
            .push([b"fullserverinfo \"", info, b"\"\n"].concat());
    }
}

pub fn localinfo(env: &mut Env, args: &Args) {
    if let Some((key, value)) = info_command(env, args, "Local") {
        env.cvars.set_localinfo(key, value);
    }
}

pub fn user(env: &mut Env, args: &Args) {
    let Some(sv) = env.sv.as_deref().filter(|sv| sv.active) else {
        env.out.push_str("Can't 'user', not running a server\n");
        return;
    };
    if args.argc() != 2 {
        env.out.push_str("Usage: user <username / userid>\n");
        return;
    }
    let wanted = args.argv(1);
    let id = atoi(wanted) as u32;
    let mut players = sv.players.iter().filter(|p| !p.fake && !p.name.is_empty());
    match players.find(|p| p.userid == id || p.name.raw() == wanted) {
        Some(player) => info_print(env.out, &player.userinfo),
        None => env.out.push_str("User not in server.\n"),
    }
}

/// PF_IsMapValid_I: `maps/<name>.bsp` exists, with the name cut to 32 bytes in the path.
fn map_is_valid(env: &Env, name: &str) -> bool {
    map_file_is_valid(env.files, name)
}

/// IS_MAP_VALID: whether `maps/<name>.bsp` is in the game folder. The name is cut to 32 bytes.
pub(crate) fn map_file_is_valid(files: Option<&GameFs>, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let rel = format!("maps/{}.bsp", gs_proto::text::cut(name, 32));
    files.is_some_and(|fs| fs.resolve(&rel).is_some())
}

/// Cuts `text` to at most `max` bytes, as Q_strncpy does.
pub(crate) fn cut_bytes(text: &str, max: usize) -> Cow<'_, str> {
    gs_proto::text::cut(text, max)
}

/// The server-console port checks the name
/// against `maps/<name>.bsp` before anything is torn down; the change itself waits for the
/// sim thread. The `-steam`, career and loading-plaque parts are not ported.
pub fn map_level(env: &mut Env, args: &Args) {
    if args.argc() > 1 && args.args().len() > 54 {
        map_error(env, MapCommandError::TooLong);
        return;
    }
    if args.argc() < 2 {
        let _ = writeln!(env.out, "map <levelname> : changes server to specified map");
        return;
    }
    let raw = gs_proto::text::decode(args.argv(1)).into_owned();
    let mut name = cut_bytes(&raw, 63);
    if name.len() > 4 && name.raw().to_ascii_lowercase().ends_with(b".bsp") {
        let end = name.len() - 4;
        name.to_mut().truncate(end);
    }
    let name = &*name;
    if !map_is_valid(env, name) {
        map_error(env, MapCommandError::NotFound(name.to_owned()));
        return;
    }
    crate::cmd::set_cvar(&mut env.game, env.cvars, CvarRef::Name("HostMap"), name);
    clear_game_state(env); // Host_Map
    if let Some(sv) = env.sv.as_deref_mut() {
        sv.level_change = Some(LevelChange::Map(name.to_string()));
    }
}

fn map_error(env: &mut Env, error: MapCommandError) {
    if let Some(sv) = env.sv.as_deref_mut() {
        // Host_Map_f rejects an overlong command before Host_InitializeGameDLL defers its map
        // command buffer.  A missing map, on the other hand, returns from that later buffer.
        if sv.defer_map_errors && !matches!(&error, MapCommandError::TooLong) {
            sv.deferred_map_errors.push(error);
            return;
        }
    }
    let _ = writeln!(env.out, "{}", error.message());
}

/// Follows Host_Changelevel_f, for the server console. The second argument, the start spot, is read
/// by the original and not here: tinyhlds has no spawn selection by name, so it is ignored.
pub fn changelevel(env: &mut Env, args: &Args) {
    if args.argc() < 2 {
        let _ = writeln!(
            env.out,
            "changelevel <levelname> : continue game on a new level"
        );
        return;
    }
    if !env.sv.as_deref().is_some_and(|sv| sv.active) {
        let _ = writeln!(env.out, "Only the server may changelevel");
        return;
    }
    let raw = gs_proto::text::decode(args.argv(1)).into_owned();
    let name = &*cut_bytes(&raw, 63);
    if !map_is_valid(env, name) {
        let _ = writeln!(env.out, "changelevel failed: '{name}' not found on server.");
        return;
    }
    if let Some(sv) = env.sv.as_deref_mut() {
        sv.level_change = Some(LevelChange::Changelevel(name.to_string()));
    }
}

/// The caller gives the running server the new `max_clients`.
pub fn maxplayers(env: &mut Env, args: &Args) {
    let max = env.sv.as_deref().map_or(0, |sv| sv.max_clients);
    let out = &mut *env.out;
    if args.argc() != 2 {
        let _ = writeln!(out, "\"maxplayers\" is \"{max}\"");
        return;
    }
    let Some(sv) = env.sv.as_deref_mut() else {
        return;
    };
    if sv.active {
        let _ = writeln!(
            out,
            "maxplayers cannot be changed while a server is running."
        );
        return;
    }
    let wanted = atoi(args.argv(1)).max(1) as u32;
    if wanted > MAX_CLIENTS {
        let _ = writeln!(out, "\"maxplayers\" set to \"{MAX_CLIENTS}\"");
    }
    sv.max_clients = wanted.min(MAX_CLIENTS) as usize;
    let deathmatch = if sv.max_clients == 1 { 0.0 } else { 1.0 };
    crate::cmd::set_cvar(
        &mut env.game,
        env.cvars,
        CvarRef::Name("deathmatch"),
        &crate::cvars::format_float(deathmatch),
    );
}

const CVARLIST_SYNTAX: &str = "CVarList           : List all cvars\nCvarList [Partial] : List cvars starting with 'Partial'\nCvarList log [Partial] : Logs cvars to file \"cvarlist.txt\" in the gamedir.\n";

/// The text Cmd_CvarListPrintCvar writes for one cvar. It is kept apart so the console and its
/// `cvarlistNN.txt` have byte-for-byte identical rows.
fn cvarlist_line(var: &crate::cvars::Cvar) -> String {
    let flags = var.flags();
    // Q_snprintf's `%s` widths and its 255-byte destination count bytes, not Unicode scalars.
    let mut line = String::with_capacity(254);
    let name = var.name().raw();
    line.push_str(var.name());
    line.extend(std::iter::repeat_n(' ', 28usize.saturating_sub(name.len())));
    line.push_str(" : ");
    let value = var.string().raw();
    line.extend(std::iter::repeat_n(
        ' ',
        16usize.saturating_sub(value.len()),
    ));
    line.push_str(var.string());
    let mut line = cut_bytes(&line, 254).into_owned();
    if flags & fcvar::ARCHIVE != 0 {
        line.push_str(", a");
    }
    if flags & fcvar::SERVER != 0 {
        line.push_str(", sv");
    }
    if flags & fcvar::USERINFO != 0 {
        line.push_str(", i");
    }
    line.push('\n');
    line
}

/// The list is walked in cvar_vars order, which is `Q_stricmp` order.
pub fn cvarlist(env: &mut Env, args: &Args) {
    let mut archive_only = false;
    let mut server_only = false;
    let mut partial = args.argv(1);
    let mut log_name = None;
    if !partial.is_empty() {
        let arg1 = partial;
        if arg1 == b"?" {
            env.out.push_str(CVARLIST_SYNTAX);
            return;
        }
        if arg1.eq_ignore_ascii_case(b"log") {
            let Some(files) = env.files else {
                return;
            };
            let Some(name) = (0..100)
                .map(|index| format!("cvarlist{index:02}.txt"))
                .find(|name| files.resolve(name).is_none())
            else {
                env.out.push_str(
                    "Can't cvarlist! Too many existing cvarlist output files in the gamedir!\n",
                );
                return;
            };
            if files.write_game(&name, &[]).is_err() {
                let _ = writeln!(env.out, "Couldn't open \"{name}\" for writing!");
                return;
            }
            log_name = Some(name);
            partial = args.argv(2);
        } else if arg1.eq_ignore_ascii_case(b"-a") {
            archive_only = true;
            partial = b"";
        } else if arg1.eq_ignore_ascii_case(b"-s") {
            server_only = true;
            partial = b"";
        }
    }

    let out = &mut *env.out;
    let _ = writeln!(out, "CVar List\n--------------");
    let mut count = 0usize;
    let mut logged = String::new();
    for var in env.cvars.sorted() {
        let flags = var.flags();
        if archive_only && flags & fcvar::ARCHIVE == 0 {
            continue;
        }
        if server_only && flags & fcvar::SERVER == 0 {
            continue;
        }
        let name = var.name();
        if !partial.is_empty()
            && !name
                .raw()
                .get(..partial.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(partial))
        {
            continue;
        }
        let line = cvarlist_line(var);
        out.push_str(&line);
        logged.push_str(&line);
        count += 1;
    }
    if partial.is_empty() {
        let _ = writeln!(out, "--------------\n{count:>3} Total CVars");
    } else {
        let _ = writeln!(
            out,
            "--------------\n{count:>3} CVars for [{}]",
            gs_proto::text::decode(partial)
        );
    }
    let _ = writeln!(out, "CvarList ? for syntax");
    if let Some(name) = log_name {
        let wrote = env
            .files
            .is_some_and(|files| files.write_game(&name, &logged.raw()).is_ok());
        if wrote {
            let _ = writeln!(out, "cvarlist logged to {name}");
        } else {
            let _ = writeln!(out, "Couldn't open \"{name}\" for writing!");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildnum::build_number;
    use crate::connect::IdType;
    use crate::server_log::{LocalTime, LogSetup};

    fn lan_server() -> Cvars {
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("sv_lan"), "1");
        cvars
    }

    /// Mod_Print marks a model that this map did not ask for.
    #[test]
    fn mcache_marks_a_model_of_an_earlier_map() {
        let mut view = server(Vec::new());
        view.cached_models = vec![("a".into(), 0), ("b".into(), 2), ("c".into(), 1)];
        assert_eq!(
            run(&mut view, &mut Cvars::engine(), "mcache"),
            "Cached models:\n   (nil) : a\n   (nil) : b (!R)\n   (nil) : c (!P)\n"
        );
    }

    /// COM_IsValidPath has no byte limit. Host_Motd_f then takes its historic inverted
    /// COM_IsAbsolutePath branch, before its FS_Open fixed path buffer can see this long name.
    #[test]
    fn a_long_motdfile_follows_the_host_command_path() {
        let name = format!("/{}.txt", "a".repeat(252));
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("motdfile"), &name);
        assert_eq!(
            run(&mut server(Vec::new()), &mut cvars, "motd"),
            format!("Unable to open {name}\n")
        );
    }

    /// IsSafeFileToDownload: no length is refused, and what follows the first 259 bytes is not
    /// looked at.
    #[test]
    fn a_long_motdfile_is_safe_to_write() {
        let long = |length: usize| format!("{}.txt", "a".repeat(length - 4));
        assert!(safe_motd_write_name(&long(255)));
        assert!(safe_motd_write_name(&long(259)));
        assert!(!safe_motd_write_name(&long(260)));
        assert!(safe_motd_write_name(&(long(259) + ".bak")));
    }

    /// Cmd_CvarListPrintCvar: `%s` field widths and Q_snprintf's buffer are byte-counted. Its
    /// 254-byte head is complete before the flags are appended.
    #[test]
    fn cvarlist_line_is_byte_padded_and_cuts_its_head_before_flags() {
        let mut cvars = Cvars::new();
        let hostname = cvars.register("hostname", "Сервер", 0);
        assert_eq!(
            cvarlist_line(cvars.get(CvarRef::Handle(hostname)).unwrap()).as_bytes(),
            [
                b"hostname".as_slice(),
                b"                    ",
                b" : ",
                b"    ",
                "Сервер".as_bytes(),
                b"\n",
            ]
            .concat()
        );

        let long = cvars.register("long", &"x".repeat(300), fcvar::SERVER);
        let line = cvarlist_line(cvars.get(CvarRef::Handle(long)).unwrap());
        let expected = [
            b"long".as_slice(),
            b"                        ",
            b" : ",
            &b"x".repeat(223),
            b", sv\n",
        ]
        .concat();
        assert_eq!(line.as_bytes(), expected);
        assert_eq!(line.len(), 259);
    }

    /// The engine cvars with `log on` to the console only, a fixed clock and 8 slots,
    /// so that the log lines echo into the command's text.
    fn logging() -> Cvars {
        let mut cvars = lan_server();
        cvars.log_mut().setup(LogSetup {
            game_dir: std::path::PathBuf::new(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 8,
            con: std::sync::Arc::new(|_, _| {}),
        });
        cvars.log_mut().set_clock(std::sync::Arc::new(|| LocalTime {
            year: 2026,
            mon: 3,
            mday: 7,
            hour: 9,
            min: 5,
            sec: 2,
        }));
        let mut sv = server(Vec::new());
        assert_eq!(
            run(&mut sv, &mut cvars, "mp_logfile 0") + &run(&mut sv, &mut cvars, "log on"),
            "Server logging data to console.\n"
        );
        cvars
    }

    fn bob() -> PlayerRow {
        PlayerRow {
            slot: 0,
            name: "bob".into(),
            userid: 3,
            id: UserId {
                idtype: IdType::Steam,
                account: None,
                form: Default::default(),
            },
            frags: 0,
            connected_secs: 125,
            ping: 40,
            loss: 1,
            avg_in: 0.0,
            avg_out: 0.0,
            address: "10.0.0.2:27005".into(),
            active: true,
            fake: false,
            hltv: None,
            userinfo: br"\name\bob\rate\25000".to_vec(),
        }
    }

    fn server(players: Vec<PlayerRow>) -> SvView {
        SvView {
            active: true,
            hostname: "tiny".into(),
            version: "1.0.1.4".into(),
            build: build_number(),
            local_address: shared_local_address(Some("127.0.0.1:27015".into())),
            map: "de_dust2".into(),
            max_clients: 8,
            players,
            clock: 1.0,
            ..SvView::default()
        }
    }

    /// Runs one console line with `sv` and `cvars` as the server and the cvar list.
    fn run(sv: &mut SvView, cvars: &mut Cvars, line: &str) -> String {
        let mut console = Console::new();
        let mut out = String::new();
        {
            let mut env = Env {
                cvars,
                files: None,
                out: &mut out,
                sv: Some(sv),
                meta: None,
                game: None,
                engine_hooks: None,
            };
            console.execute_string(&mut env, line.as_bytes());
        }
        out
    }

    /// The replies are those of an original dedicated server to the same lines over rcon.
    #[test]
    fn the_rare_server_commands_answer_as_the_reference_does() {
        let mut sv = server(vec![bob()]);
        let mut cvars = Cvars::engine();
        let mut say = |line: &str| run(&mut sv, &mut cvars, line);
        assert_eq!(say("reconnect"), "");
        assert_eq!(say("spawn 1"), "spawn is not valid\n");
        assert_eq!(say("spawn 1 2"), "spawn is not valid from the console\n");
        assert_eq!(say("new"), "");
        assert_eq!(say("dropclient"), "Can't \"dropclient\", not connected\n");
        let usage = "changelevel2 <levelname> : continue game on a new level in the unit\n";
        assert_eq!(say("changelevel2"), usage);
        assert_eq!(
            say("changelevel2 de_dust2"),
            "changelevel2 <levelname> : not for use with multiplayer games\n"
        );
        assert_eq!(say("localinfo"), "Local info settings:\n");
        assert_eq!(say("localinfo a b"), "");
        assert_eq!(
            say("localinfo"),
            "Local info settings:\na                   b\n"
        );
        assert_eq!(say("localinfo a"), "usage: localinfo [ <key> <value> ]\n");
        assert_eq!(
            say("serverinfo *a b"),
            "Star variables cannot be changed.\n"
        );
        assert_eq!(say("user"), "Usage: user <username / userid>\n");
        assert_eq!(say("user tim"), "User not in server.\n");
        let bobs = "name                bob\nrate                25000\n";
        assert_eq!((say("user bob"), say("user 3")), (bobs.into(), bobs.into()));
        let mut list = String::new();
        info_print(&mut list, br"\a\\b\1\c\");
        let rows = [
            "a",
            "b                   1",
            "c                   MISSING VALUE",
        ];
        assert_eq!(list.lines().map(str::trim_end).collect::<Vec<_>>(), rows);
        // By byte, and cut at MAX_KV_LEN.
        let long = |c: &str, n| c.repeat(n);
        info_print(&mut list, format!("\\é\\{}", long("x", 130)).as_bytes());
        info_print(&mut list, format!("\\{}\\y", long("k", 130)).as_bytes());
        let cut = format!(
            "é{}{}\n{}y\n",
            long(" ", 18),
            long("x", 127),
            long("k", 127)
        );
        assert!(list.ends_with(&cut), "{list}");
        sv.paused = true;
        let mut say = |line: &str| run(&mut sv, &mut cvars, line);
        assert_eq!(say("changelevel2 x"), "Only the server may changelevel\n");
        sv.paused = false;
        sv.active = false;
        let mut say = |line: &str| run(&mut sv, &mut cvars, line);
        assert_eq!(say("changelevel2 x"), "Only the server may changelevel\n");
        assert_eq!(say("user"), "Can't 'user', not running a server\n");
    }

    /// One slot: the map and the start spot wait for the sim thread, as long as argv[2] is
    /// the only argument after the map.
    #[test]
    fn changelevel2_on_a_one_slot_server_asks_for_the_change() {
        let mut cvars = Cvars::engine();
        let long = "m".repeat(70);
        for (line, map, spot) in [
            ("changelevel2 c1a0a".to_string(), "c1a0a", None),
            ("changelevel2 c1a0a lm".to_string(), "c1a0a", Some("lm")),
            (
                "changelevel2 c1a0a lm more".to_string(),
                "c1a0a",
                Some("lm"),
            ),
            (format!("changelevel2 {long}"), &long[..63], None),
        ] {
            let mut sv = server(Vec::new());
            sv.max_clients = 1;
            assert_eq!(run(&mut sv, &mut cvars, &line), "", "{line}");
            let want = LevelChange::Changelevel2 {
                map: map.to_string(),
                startspot: spot.map(str::to_string),
            };
            assert_eq!(sv.level_change, Some(want), "{line}");
        }
    }

    /// The cvar of that name changes with the key, and every client hears the whole text.
    #[test]
    fn serverinfo_sets_the_key_the_cvar_and_tells_the_players() {
        let mut sv = server(Vec::new());
        let mut cvars = Cvars::engine();
        assert_eq!(run(&mut sv, &mut cvars, "serverinfo sv_gravity 700"), "");
        assert_eq!(cvars.float(CvarRef::Name("sv_gravity")), 700.0);
        let list = run(&mut sv, &mut cvars, "serverinfo");
        assert!(list.starts_with("Server info settings:\n"), "{list}");
        assert!(list.contains("\nsv_gravity          700\n"), "{list}");
        let [text] = &sv.stuffs[..] else {
            panic!("one command for the players: {:?}", sv.stuffs)
        };
        let text = String::from_utf8_lossy(text);
        assert!(text.starts_with("fullserverinfo \"\\"), "{text}");
        assert!(text.contains("\\sv_gravity\\700"), "{text}");
        assert!(text.ends_with("\"\n"), "{text}");
    }

    #[test]
    fn restart_loads_the_same_map_and_reload_the_last_named_one() {
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("HostMap"), "de_nuke");
        let mut sv = server(Vec::new());
        run(&mut sv, &mut cvars, "restart");
        let want = LevelChange::Restart("de_dust2".into());
        assert_eq!(sv.level_change.take(), Some(want));

        // Without a saved game, what follows the end of the level is the last `map`.
        run(&mut sv, &mut cvars, "reload");
        assert_eq!(sv.level_change.take(), Some(LevelChange::Reload));
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut String::new(),
            sv: Some(&mut sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        host_reload(&mut Console::new(), &mut env);
        let want = LevelChange::Restart("de_nuke".into());
        assert_eq!(sv.level_change, Some(want));
    }

    /// With no map running, the slot is set where the command is.
    #[test]
    fn a_saved_game_sets_one_slot_before_a_map_runs_in_the_valve_folders() {
        for (folder, slots) in [("Valve", 1), ("gearbox", 1), ("cstrike", 8)] {
            let top = std::env::temp_dir()
                .join(format!("tinyhlds-one-slot-{}-{folder}", std::process::id()));
            let root = top.join(folder);
            std::fs::create_dir_all(root.join("SAVE")).unwrap();
            let mut save = crate::save::save_writer::Writer::new();
            save.block("GameHeader", &[("mapName", b"nowhere\0")]);
            save.block("GLOBAL", &[]);
            std::fs::write(root.join("SAVE/quick.sav"), save.finish(&[])).unwrap();
            let files = GameFs::new(vec![root]);
            let mut sv = server(Vec::new());
            sv.active = false;
            let mut cvars = Cvars::engine();
            let mut env = Env {
                cvars: &mut cvars,
                files: Some(&files),
                out: &mut String::new(),
                sv: Some(&mut sv),
                meta: None,
                game: None,
                engine_hooks: None,
            };
            assert!(host_load(&mut Console::new(), &mut env, b"quick"));
            // The map is missing, and the original has set it already.
            assert_eq!(sv.max_clients, slots, "{folder}");
            let _ = std::fs::remove_dir_all(top);
        }
    }

    #[test]
    fn only_a_server_with_a_map_shuts_its_map_down() {
        let mut cvars = Cvars::engine();
        let mut sv = server(Vec::new());
        run(&mut sv, &mut cvars, "shutdownserver");
        assert_eq!(sv.stop, Some(Stop::Map));
        let mut sv = server(Vec::new());
        sv.active = false;
        run(&mut sv, &mut cvars, "shutdownserver");
        assert_eq!(sv.stop, None);
        run(&mut sv, &mut cvars, "_restart");
        assert_eq!(sv.stop, Some(Stop::Restart));
    }

    /// Host_Changelevel_f spawns the new map inside the command, so the text after it in
    /// the buffer (a map cycle's rule commands) runs on the new map. Here the change waits
    /// for the next tick, and the rest of the buffer waits with it.
    #[test]
    fn the_text_after_a_changelevel_waits_for_the_new_map() {
        let mut sv = server(Vec::new());
        let mut cvars = Cvars::new();
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let files = GameFs::new(vec![root]);
        let mut console = Console::new();
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(&files),
            out: &mut out,
            sv: Some(&mut sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, b"changelevel testroom\necho after\n");
        console.execute(&mut env);
        assert_eq!(console.pending(), b"echo after\n");
        assert!(matches!(&sv.level_change, Some(LevelChange::Changelevel(m)) if m == "testroom"));
    }

    #[test]
    fn status_prints_the_dedicated_server_lines() {
        let mut sv = server(vec![bob()]);
        let mut cvars = lan_server();
        cvars.set_string(CvarRef::Name("hostname"), "tiny");
        let got = run(&mut sv, &mut cvars, "status");
        let want = format!(
            "hostname:  tiny\n\
             version :  48/1.0.1.4 {} insecure  (10) tinyhlds {}\n\
             tcp/ip  :  127.0.0.1:27015\n\
             map     :  de_dust2 at: 0 x, 0 y, 0 z\n\
             players :  1 active (8 max)\n\
             \n\
             #      name userid uniqueid frag time ping loss adr\n\
             # 1    \"bob\" 3 STEAM_ID_LAN   0 02:05   40    1 10.0.0.2:27005\n\
             1 users\n",
            build_number(),
            crate::VERSION
        );
        assert_eq!(got, want);
        for name in ["server", "serverstatus"] {
            assert_eq!(run(&mut sv, &mut cvars, name), want, "{name}");
        }
        // The time on a clock that a `sys_timescale` has put out of range.
        sv.players[0].connected_secs = i32::MIN;
        let got = run(&mut sv, &mut Cvars::new(), "status");
        assert!(got.contains("  0 -596523:-14:-8 "), "{got}");
        // The note and the universe follow one space, with one before (10).
        sv.steam_note = "(secure mode enabled, disconnected from Steam3)";
        sv.steam_universe = "(u)";
        let got = run(&mut sv, &mut Cvars::new(), "status");
        let want = "insecure (secure mode enabled, disconnected from Steam3)(u) (10) tinyhlds ";
        assert!(got.contains(want), "{got}");
        // Cvar_VariableString("hostname") as it is now, not as it was when the console's lines
        // started to run.
        let mut cvars = Cvars::new();
        cvars.register("hostname", "typed", 0);
        for command in ["status", "stat"] {
            let got = run(&mut sv, &mut cvars, command);
            assert!(got.starts_with("hostname:  typed\n"), "{got}");
        }
    }

    #[test]
    fn status_keeps_the_blank_tcpip_row_before_the_first_open() {
        let mut sv = server(vec![]);
        sv.local_address = shared_local_address(None);
        let normal = run(&mut sv, &mut Cvars::new(), "status");
        assert!(normal.contains("tcp/ip  :  \n"), "{normal}");
        let formatted = run(&mut sv, &mut Cvars::new(), "stat");
        assert!(formatted.contains("tcp/ip  :  \n"), "{formatted}");
    }

    /// A dedicated server is never a connected client, with or without a map.
    #[test]
    fn a_command_of_players_has_no_server_to_go_to() {
        for name in ["showinfo", "sendents", "fullupdate"] {
            assert_eq!(
                run(&mut server(vec![bob()]), &mut Cvars::new(), name),
                format!("Can't \"{name}\", not connected\n")
            );
        }
    }

    #[test]
    fn status_and_kick_say_so_without_a_map() {
        let mut sv = server(vec![bob()]);
        sv.active = false;
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "status"),
            "Can't \"status\", not connected\n"
        );
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "kick bob"),
            "Can't \"kick\", not connected\n"
        );
        assert!(sv.kicks.is_empty());
    }

    #[test]
    fn maxplayers_sets_the_slots_while_no_map_runs() {
        let mut sv = server(Vec::new());
        sv.active = false;
        let mut cvars = Cvars::engine();
        assert_eq!(run(&mut sv, &mut cvars, "maxplayers 12"), "");
        assert_eq!(sv.max_clients, 12);
        assert_eq!(cvars.float(CvarRef::Name("deathmatch")), 1.0);
        assert_eq!(
            run(&mut sv, &mut cvars, "maxplayers 64"),
            "\"maxplayers\" set to \"32\"\n"
        );
        assert_eq!(sv.max_clients, 32);
        for low in ["maxplayers 0", "maxplayers -5"] {
            assert_eq!(run(&mut sv, &mut cvars, low), "");
            assert_eq!(sv.max_clients, 1);
            assert_eq!(cvars.float(CvarRef::Name("deathmatch")), 0.0);
        }
    }

    #[test]
    fn users_lists_named_players_and_counts_them() {
        // A fake client is not listed.
        let bot = PlayerRow {
            slot: 1,
            name: "Yuri".into(),
            fake: true,
            ..bob()
        };
        let mut sv = server(vec![bob(), bot]);
        let got = run(&mut sv, &mut lan_server(), "users");
        assert_eq!(
            got,
            "userid : uniqueid : name\n\
             ------ : ---------: ----\n\
             \x20    3 : STEAM_ID_LAN : bob\n\
             1 users\n"
        );
        sv.active = false;
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "users"),
            "Can't 'users', not running a server\n"
        );
    }

    /// The console prints and logs the text as typed. The players get full width forms of the two
    /// characters that their own client would replace.
    #[test]
    fn say_goes_to_the_players_the_console_and_the_log() {
        let mut sv = server(Vec::new());
        let mut cvars = logging();
        cvars.set_string(CvarRef::Name("hostname"), "tiny");
        assert_eq!(
            run(&mut sv, &mut cvars, "say \"100% #1\""),
            "<tiny> 100% #1\nL 03/07/2026 - 09:05:02: Server say \"100% #1\"\n"
        );
        assert_eq!(sv.says, ["<tiny> 100\u{ff05} \u{ff03}1".as_bytes()]);
        assert_eq!(run(&mut sv, &mut cvars, "say"), "");
        assert_eq!(sv.says.len(), 1, "no text, no message");
    }

    #[test]
    fn kick_by_name_with_a_reason_asks_for_the_drop_with_kicked_and_the_message() {
        let mut sv = server(vec![bob()]);
        let out = run(&mut sv, &mut logging(), "kick bob too slow");
        assert_eq!(sv.kicks.len(), 1);
        assert_eq!(sv.kicks[0].slot, 0);
        assert_eq!(sv.kicks[0].reason, "Kicked :too slow");
        assert_eq!(
            out,
            "L 03/07/2026 - 09:05:02: Kick: \"bob<3><STEAM_ID_LAN><>\" was kicked by \"Console\" (message \"too slow\")\n"
        );
    }

    #[test]
    fn kick_by_userid_without_a_reason_says_kicked() {
        let mut sv = server(vec![bob()]);
        let out = run(&mut sv, &mut logging(), "kick #3");
        assert_eq!(sv.kicks.len(), 1);
        assert_eq!(sv.kicks[0].reason, "Kicked");
        assert_eq!(
            out,
            "L 03/07/2026 - 09:05:02: Kick: \"bob<3><STEAM_ID_LAN><>\" was kicked by \"Console\"\n"
        );
    }

    #[test]
    fn kick_by_a_userid_past_the_numbers_of_the_engine_kicks_nobody() {
        // atoi saturates at 2147483647, so 2^32 + 3 is not player 3.
        let mut sv = server(vec![bob()]);
        run(&mut sv, &mut logging(), "kick #4294967299");
        assert!(sv.kicks.is_empty());
    }

    #[test]
    fn kick_by_steam_id_finds_the_player_and_takes_the_rest_as_the_reason() {
        for (line, reason) in [
            ("kick #STEAM_0:1:22", "Kicked"),
            ("kick #steam_0:1:22 too slow", "Kicked :too slow"),
            ("kick # STEAM_0:1:22 too slow", "Kicked :too slow"),
        ] {
            let mut sv = server(vec![
                bob(),
                PlayerRow {
                    slot: 1,
                    name: "eve".into(),
                    userid: 4,
                    id: UserId {
                        idtype: IdType::Steam,
                        account: Some(45),
                        form: Default::default(),
                    },
                    ..bob()
                },
            ]);
            run(&mut sv, &mut Cvars::new(), line);
            assert_eq!(sv.kicks.len(), 1, "{line}");
            assert_eq!(sv.kicks[0].slot, 1, "{line}");
            assert_eq!(sv.kicks[0].reason, reason, "{line}");
        }
    }

    /// Without `sv_lan` the ids of SV_GetIDString show: none is known of bob, and the one of a fake
    /// client has the account number 0.
    #[test]
    fn the_ids_show_without_sv_lan() {
        let bot = PlayerRow {
            slot: 1,
            name: "Ron".into(),
            userid: 6,
            id: UserId {
                idtype: IdType::Steam,
                account: Some(0),
                form: Default::default(),
            },
            fake: true,
            ..bob()
        };
        let mut sv = server(vec![bob(), bot]);
        let mut cvars = logging();
        cvars.set_string(CvarRef::Name("sv_lan"), "0");
        let status = run(&mut sv, &mut cvars, "status");
        assert!(status.contains(" 3 STEAM_ID_PENDING "), "{status}");
        assert!(status.contains(" 6 BOT "), "{status}");
        let users = run(&mut sv, &mut cvars, "users");
        assert!(
            users.contains("3 : STEAM_ID_PENDING : bob\n1 users"),
            "{users}"
        );
        for (name, who) in [
            ("bob", "bob<3><STEAM_ID_PENDING>"),
            ("ron", "Ron<6><STEAM_0:0:0>"),
        ] {
            assert_eq!(
                run(&mut sv, &mut cvars, &format!("kick {name}")),
                format!("L 03/07/2026 - 09:05:02: Kick: \"{who}<>\" was kicked by \"Console\"\n")
            );
        }
    }

    /// `sv_logbans` sends the line of a ban to the log too, which shows it on the console once
    /// more. It is off at first.
    #[test]
    fn sv_logbans_decides_whether_a_ban_is_logged() {
        let mut cvars = logging();
        for (command, line) in [
            (
                "addip 0 10.0.0.9",
                "Ban: \"10.0.0.9\" was added to the IP ban list permanently\n",
            ),
            (
                "banid 0 STEAM_ID_LAN",
                "Ban: \"<><STEAM_ID_LAN><>\" was banned \"permanently\" by \"Console\"\n",
            ),
            (
                "banid 0 STEAM_ID_LAN kick",
                "Ban: \"bob<3><STEAM_ID_LAN><>\" was kicked and banned \"permanently\" by \"Console\"\n",
            ),
        ] {
            let mut say = |on| {
                cvars.set_string(CvarRef::Name("sv_logbans"), on);
                run(&mut server(vec![bob()]), &mut cvars, command)
            };
            assert_eq!(say("0"), line);
            assert_eq!(say("1"), format!("{line}L 03/07/2026 - 09:05:02: {line}"));
        }
        assert_eq!(Cvars::engine().string(CvarRef::Name("sv_logbans")), "0");
    }

    /// The reason is the format of SV_DropClient, but a text in the print.
    #[test]
    fn two_percent_signs_of_a_kick_reason_are_one_in_the_disconnect() {
        let mut sv = server(vec![bob()]);
        run(&mut sv, &mut Cvars::new(), "kick bob 100%% sure, 50%");
        assert_eq!(sv.kicks[0].reason, "Kicked :100% sure, 50%");
        let print = sv.kicks[0].print.as_deref();
        assert_eq!(print, Some("Kicked by Console: 100%% sure, 50%\n"));
    }

    #[test]
    fn a_kick_reason_is_cut_to_255_bytes_and_its_escapes_are_replaced() {
        let reason = |text: &str| {
            let mut sv = server(vec![bob()]);
            run(&mut sv, &mut Cvars::new(), &format!("kick bob {text}"));
            sv.kicks[0].reason.clone()
        };
        assert_eq!(reason(r"a\nb\tc\\d\e"), "Kicked :a\nb\tc\\d\\e");
        assert_eq!(
            reason(&"x".repeat(300)),
            format!("Kicked :{}", "x".repeat(255))
        );
        let cut = format!("{}\\nyy", "x".repeat(254));
        assert_eq!(reason(&cut), format!("Kicked :{}\\", "x".repeat(254)));
    }

    #[test]
    fn kick_of_an_unknown_player_does_nothing() {
        let mut sv = server(vec![bob()]);
        assert_eq!(run(&mut sv, &mut Cvars::new(), "kick #9"), "");
        assert_eq!(run(&mut sv, &mut Cvars::new(), "kick alice"), "");
        assert!(sv.kicks.is_empty());
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "kick"),
            "usage:  kick < name > | < # userid > [reason]\n"
        );
    }

    #[test]
    fn quit_and_exit_stop_the_server_but_quit_with_an_argument_does_not() {
        let mut sv = server(vec![]);
        run(&mut sv, &mut Cvars::new(), "quit now");
        assert_eq!(sv.stop, None);
        run(&mut sv, &mut Cvars::new(), "exit");
        assert_eq!(sv.stop, Some(Stop::Quit));
        let mut sv = server(vec![]);
        run(&mut sv, &mut Cvars::new(), "quit");
        assert_eq!(sv.stop, Some(Stop::Quit));
    }

    #[test]
    fn maxplayers_queries_and_refuses_a_change_while_a_map_runs() {
        let mut sv = server(vec![]);
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "maxplayers"),
            "\"maxplayers\" is \"8\"\n"
        );
        assert_eq!(
            run(&mut sv, &mut Cvars::new(), "maxplayers 4"),
            "maxplayers cannot be changed while a server is running.\n"
        );
    }

    /// Cmd_CvarListPrintCvar, with the engine fixes: values are strings, held in a 28-column name
    /// field and a 16-column value field, then the applicable flags.
    #[test]
    fn cvarlist_filters_by_server_flag_and_partial_name_and_counts() {
        let mut cvars = Cvars::new();
        cvars.register("sv_gravity", "800", fcvar::SERVER);
        cvars.register("sv_friction", "four", fcvar::ARCHIVE | fcvar::USERINFO);
        let mut sv = server(vec![]);
        let all = run(&mut sv, &mut cvars, "cvarlist");
        assert_eq!(
            all,
            "CVar List\n--------------\n\
             sv_friction                  :             four, a, i\n\
             sv_gravity                   :              800, sv\n\
             --------------\n  2 Total CVars\nCvarList ? for syntax\n"
        );
        let server_only = run(&mut sv, &mut cvars, "cvarlist -s");
        assert_eq!(
            server_only,
            "CVar List\n--------------\n\
             sv_gravity                   :              800, sv\n\
             --------------\n  1 Total CVars\nCvarList ? for syntax\n"
        );
        assert_eq!(
            run(&mut sv, &mut cvars, "cvarlist -a"),
            "CVar List\n--------------\n\
             sv_friction                  :             four, a, i\n\
             --------------\n  1 Total CVars\nCvarList ? for syntax\n"
        );
        let partial = run(&mut sv, &mut cvars, "cvarlist SV_F");
        assert!(partial.contains("sv_friction"));
        assert!(!partial.contains("sv_gravity"));
        assert!(partial.contains("  1 CVars for [SV_F]\n"));
        assert_eq!(run(&mut sv, &mut cvars, "cvarlist ?"), CVARLIST_SYNTAX);
    }

    #[test]
    fn cvarlist_lists_the_cvars_in_name_order_whatever_the_registration_order() {
        let mut cvars = Cvars::new();
        cvars.register("Zeta", "1", 0);
        cvars.register("beta", "2", 0);
        cvars.register("ALPHA", "3", 0);
        let mut sv = server(vec![]);
        let got = run(&mut sv, &mut cvars, "cvarlist");
        let at = |name: &str| got.find(name).expect("listed");
        assert!(
            at("ALPHA") < at("beta") && at("beta") < at("Zeta"),
            "Q_stricmp order, as Cvar_RegisterVariable links them: {got}"
        );
    }
}
