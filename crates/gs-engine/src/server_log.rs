//! The server log: the `L MM/DD/YYYY - HH:MM:SS: ` lines that admin and stats tools read from
//! `logs/` and from the `logaddress` UDP feed. Port, with AlertMessage, the engine's ALERT.
//!
//! The log state lives in the cvar store (`Cvars::log`), as one process-wide value, the way the
//! original keeps it in `g_psvs.log` and `firstLog`. The store reaches every place that logs: the
//! console commands (`Env::cvars`), the game's engine calls (`LoadApi` and `SignonApi`), and
//! Cvar_DirectSet's change line, and it moves with the cvars from one map to the next.
//!
//! Output: Con_Printf text goes to the caller's console text when it has one (a console command),
//! or to the redirect a running console command set (SV_BeginRedirect), or else to the console sink
//! given by `ServerLog::setup`. A local redirect models one stdout stream; a packet redirect leaves
//! debug output at the console and copies ordinary output there only with `sv_rcon_condebug`. The
//! file is written through an 8 KiB user-space buffer, as stdio buffers the original's FILE, and
//! flushed by Log_Close and at the end of a tick that wrote to it. The UDP lines leave from the
//! server's socket, sent from the sim thread without blocking it, not through the net thread.
//!
//! Text is bytes: a player name or rcon text in CP1251 or Latin-1 reaches the file and the
//! UDP lines unchanged. Only the console copy is made UTF-8, lossily.

use gs_proto::text::Text as _;
use std::fmt;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::net::{SocketAddrV4, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;

use gs_hooks::surface::{fcvar, AlertType, CvarRef};
use gs_proto::strtools::atoi;

use crate::buildnum::build_number;
use crate::cmd::{Args, Env};
use crate::cvars::Cvars;
use crate::fs::{make_folders, match_path, GameFs};
use crate::log::{send_lines, Level, Sink};
pub use crate::net::string_to_adr;

/// The stdout-shaped redirect used by a local command, or the packet one that rcon sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RedirectKind {
    Local,
    Packet,
}

/// The Rust form of `sv_redirected`, `outputbuf`, and the rcon console-debug condition.
struct Redirect {
    kind: RedirectKind,
    text: String,
    output: Vec<ConsoleOutput>,
    condebug: bool,
    /// How much of the caller's `out` this redirect has already shown or recorded.
    seen: usize,
}

/// One part of a local console stream, with the qconsole.log treatment it needs after capture.
#[derive(Debug)]
pub struct ConsoleOutput {
    /// The console destination that must receive this part.
    pub level: Level,
    /// The captured text, which can contain several newline-delimited console lines.
    pub text: String,
}

impl ConsoleOutput {
    pub(crate) fn new(level: Level, text: String) -> Self {
        ConsoleOutput { level, text }
    }
}

impl Redirect {
    /// Text a command wrote straight to `out` since the last mark: Sys_Printf it under
    /// RD_PACKET with condebug, or record it in the Local stream, once.
    fn take_direct(&mut self, out: &str, con: &Option<Sink>) {
        let direct = out.get(self.seen..).unwrap_or("");
        if !direct.is_empty() {
            match self.kind {
                RedirectKind::Packet => {
                    if let (true, Some(con)) = (self.condebug, con) {
                        send_lines(con, Level::Redirected, direct);
                    }
                }
                RedirectKind::Local => {
                    if let Some(last) = self.output.last_mut().filter(|l| l.level == Level::Info) {
                        last.text.push_str(direct);
                    } else {
                        self.output
                            .push(ConsoleOutput::new(Level::Info, direct.to_owned()));
                    }
                }
            }
        }
        self.seen = out.len();
    }

    fn push(&mut self, level: Level, text: &str) {
        self.text.push_str(text);
        if let Some(last) = self.output.last_mut().filter(|last| last.level == level) {
            last.text.push_str(text);
        } else {
            self.output.push(ConsoleOutput::new(level, text.to_owned()));
        }
    }
}

/// `char string[1024]` in Log_Printf: a line is at most 1023 bytes, the prefix included.
const LOG_LINE_MAX: usize = 1023;
/// `char szOut[2048]` in AlertMessage.
const ALERT_MAX: usize = 2047;
/// PROTOCOL_VERSION, for the `Log file started` line.
const PROTOCOL_VERSION: u32 = 48;
/// The files Log_Open tries per day, `L<MMDD>000.log` to `L<MMDD>999.log`.
const LOG_FILES_PER_DAY: u32 = 1000;
/// The connectionless header of Netchan_OutOfBand.
const OOB_HEADER: [u8; 4] = [0xff; 4];
const S2A_LOGKEY: u8 = b'S';

/// The fields of `struct tm` the log reads, already in calendar form: `mon` is 1 to 12
/// (tm_mon + 1) and `year` the full year (tm_year + 1900).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub mon: u32,
    pub mday: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
}

/// The wall clock the log stamps lines with: `localtime(time(NULL))`. Tests give a fixed one.
pub type Clock = Arc<dyn Fn() -> LocalTime + Send + Sync>;

/// The local time from the C library, as the original reads it.
pub fn system_clock() -> Clock {
    Arc::new(local_now)
}

#[cfg(unix)]
fn local_now() -> LocalTime {
    // localtime_r reads the TZ environment variable. An embedding host (the Android app)
    // that calls setenv while the sim thread logs races with that read inside libc, as any
    // getenv does; the host must set TZ before it starts the server, or not at all.
    // SAFETY: time(NULL) has no pointer to write; localtime_r writes only `tm`, which is
    // a plain C struct that all-zero bytes make valid.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    LocalTime {
        year: tm.tm_year + 1900,
        mon: (tm.tm_mon + 1) as u32,
        mday: tm.tm_mday as u32,
        hour: tm.tm_hour as u32,
        min: tm.tm_min as u32,
        sec: tm.tm_sec as u32,
    }
}

#[cfg(windows)]
fn local_now() -> LocalTime {
    crate::win::local_time()
}

/// Without libc the time is UTC: there is no time zone database to read.
#[cfg(not(any(unix, windows)))]
fn local_now() -> LocalTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days to the civil date, Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(mon <= 2)) as i32;
    LocalTime {
        year,
        mon,
        mday,
        hour: (rem / 3600) as u32,
        min: (rem / 60 % 60) as u32,
        sec: (rem % 60) as u32,
    }
}

/// What the log needs from the server it runs in.
pub struct LogSetup {
    /// The game folder; `logs/` is made under it (FS_OpenPathID's GAMECONFIG path). `setup`
    /// makes it absolute, so a later change of the working directory does not move it.
    pub game_dir: PathBuf,
    /// The serverinfo `*gamedir`, e.g. `cstrike`.
    pub game: String,
    /// gpszVersionString.
    pub version: String,
    /// `g_psvs.maxclients`.
    pub max_clients: usize,
    /// Where Con_Printf text goes when no console command is running.
    pub con: Sink,
}

/// `g_psvs.log` and `firstLog`: whether logging is on, the open file and the UDP addresses.
pub struct ServerLog {
    /// `g_psvs.log.active`: `log on` was given.
    active: bool,
    /// `g_psvs.log.file`, with the name Log_Open printed.
    file: Option<BufWriter<File>>,
    /// `g_psvs.log.net_log_` and `net_address_`: the one `logaddress` address.
    net_address: Option<SocketAddrV4>,
    /// `firstLog`: the `logaddress_add` addresses, oldest first.
    addresses: Vec<SocketAddrV4>,
    /// The server's socket, which the UDP lines leave from. None drops them.
    socket: Option<UdpSocket>,
    /// SV_BeginRedirect's buffer: while a console command runs, the Con_Printf text that
    /// has no caller's text to go to collects here, for the command's output.
    redirect: Option<Redirect>,
    /// Log_Printf's `string`, kept between lines so a line does not allocate.
    line: Vec<u8>,
    /// The datagram Netchan_OutOfBandPrint builds, kept between lines.
    packet: Vec<u8>,
    con: Option<Sink>,
    /// Console texts that wait for the `con_printf` chain. None when it has no handler.
    held: Option<Vec<String>>,
    /// The one completed Local redirect. Console takes it before the next command starts.
    ended_local: Vec<ConsoleOutput>,
    /// `con_debuglog`, which the sink reads.
    con_debug: Arc<AtomicBool>,
    clock: Clock,
    max_clients: usize,
    game_dir: PathBuf,
    game: String,
    version: String,
}

impl Default for ServerLog {
    fn default() -> Self {
        ServerLog {
            active: false,
            file: None,
            net_address: None,
            addresses: Vec::new(),
            socket: None,
            redirect: None,
            line: Vec::new(),
            packet: Vec::new(),
            con: None,
            held: None,
            ended_local: Vec::new(),
            con_debug: Arc::default(),
            clock: system_clock(),
            max_clients: 0,
            game_dir: PathBuf::new(),
            game: String::new(),
            version: String::new(),
        }
    }
}

impl fmt::Debug for ServerLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerLog")
            .field("active", &self.active)
            .field("file", &self.file.is_some())
            .field("net_address", &self.net_address)
            .field("addresses", &self.addresses)
            .field("max_clients", &self.max_clients)
            .field("game_dir", &self.game_dir)
            .finish_non_exhaustive()
    }
}

impl ServerLog {
    /// Tells the log about the server it runs in.
    pub fn setup(&mut self, setup: LogSetup) {
        self.game_dir = std::path::absolute(&setup.game_dir).unwrap_or(setup.game_dir);
        self.game = setup.game;
        self.version = setup.version;
        self.max_clients = setup.max_clients;
        self.con = Some(setup.con);
    }

    /// The socket the UDP lines are sent from.
    pub fn set_socket(&mut self, socket: Option<UdpSocket>) {
        self.socket = socket;
    }

    /// `g_psvs.maxclients`, after `maxplayers` changed it.
    pub fn set_max_clients(&mut self, max_clients: usize) {
        self.max_clients = max_clients;
    }

    /// The flag `condebug` switches. The console sink writes qconsole.log while it is set.
    pub fn set_con_debug(&mut self, flag: Arc<AtomicBool>) {
        self.con_debug = flag;
    }

    /// Replaces the wall clock, for tests.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// `g_psvs.log.active`.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Whether a log file is open.
    pub fn has_file(&self) -> bool {
        self.file.is_some()
    }

    /// The `logaddress_add` list, oldest first.
    pub fn addresses(&self) -> &[SocketAddrV4] {
        &self.addresses
    }

    /// Writes the buffered file lines out, when there are any. The sim thread calls it once
    /// per tick, so a line reaches the disk within a tick where stdio would keep it until
    /// its buffer fills.
    pub fn flush(&mut self) {
        if let Some(file) = self.file.as_mut() {
            if !file.buffer().is_empty() {
                // A failed write is dropped, as FS_FPrintf drops it.
                let _ = file.flush();
            }
        }
    }

    /// Starts the Local stdout-shaped capture that a console command uses. Returns whether a
    /// redirect was already running (a command run from inside another); its text so far moves
    /// to `out` first, so the order is kept.
    pub fn begin_redirect(&mut self, out: &mut String) -> bool {
        self.begin_redirect_as(out, RedirectKind::Local, false)
    }

    /// Starts rcon's RD_PACKET redirect. `condebug` is `sv_rcon_condebug` at command entry: the
    /// original sends each Con_Printf to stdout immediately in that case.
    pub fn begin_packet_redirect(&mut self, out: &mut String, condebug: bool) -> bool {
        self.begin_redirect_as(out, RedirectKind::Packet, condebug)
    }

    /// Applies a changed `sv_rcon_condebug` value to the running RD_PACKET redirect before its next
    /// Con_Printf, just as the original reads the cvar for each call.
    pub fn set_packet_condebug(&mut self, condebug: bool) {
        if let Some(redirect) = self.redirect.as_mut() {
            if redirect.kind == RedirectKind::Packet {
                redirect.condebug = condebug;
            }
        }
    }

    fn begin_redirect_as(&mut self, out: &mut String, kind: RedirectKind, condebug: bool) -> bool {
        match self.redirect.as_mut() {
            Some(redirect) => {
                redirect.take_direct(
                    out,
                    if self.held.is_some() {
                        &None
                    } else {
                        &self.con
                    },
                );
                out.push_str(&redirect.text);
                redirect.text.clear();
                redirect.seen = out.len();
                true
            }
            None => {
                self.ended_local.clear();
                self.redirect = Some(Redirect {
                    kind,
                    text: String::new(),
                    output: Vec::new(),
                    condebug,
                    seen: out.len(),
                });
                false
            }
        }
    }

    /// SV_EndRedirect: moves the redirected text to `out`. `nested` is what `begin_redirect`
    /// returned; when it is true the outer command keeps redirecting.
    pub fn end_redirect(&mut self, out: &mut String, nested: bool) {
        if let Some(redirect) = self.redirect.as_mut() {
            redirect.take_direct(
                out,
                if self.held.is_some() {
                    &None
                } else {
                    &self.con
                },
            );
            out.push_str(&redirect.text);
            redirect.text.clear();
            redirect.seen = out.len();
        }
        if !nested {
            if let Some(redirect) = self.redirect.take() {
                if redirect.kind == RedirectKind::Local {
                    self.ended_local = redirect.output;
                }
            }
        }
    }

    /// Whether a console command is running (a redirect is open).
    pub(crate) fn redirecting(&self) -> bool {
        self.redirect.is_some()
    }

    /// Takes the level-preserving output of the Local redirect that just ended.
    pub(crate) fn take_ended_local(&mut self) -> Vec<ConsoleOutput> {
        std::mem::take(&mut self.ended_local)
    }

    /// Prints stdout-shaped text to the console sink.
    fn con_print_to_sink(&self, text: &str) {
        self.con_print_level(Level::Info, text);
    }

    fn con_print_level(&self, level: Level, text: &str) {
        if let Some(con) = &self.con {
            // What Con_Printf's buffer keeps of a text, taken for one line: the texts here can hold
            // the lines of many calls. A line that is cut loses its end.
            for line in text.split_inclusive('\n') {
                send_lines(con, level, &gs_proto::text::cut(line, 4095));
            }
        }
    }

    /// Replays captured Linux Con_DPrintf text through the stdout-only sink path.
    pub(crate) fn print_redirected(&self, text: &str) {
        self.con_print_level(Level::Redirected, text);
    }

    /// Prints Con_Printf text: into `out` when the caller gives one, else into the redirect of a
    /// running console command, else to the sink. RD_PACKET also mirrors every call to the sink at
    /// once when `sv_rcon_condebug` is on.
    ///
    /// The binary makes Sys_Printf's cut at 1023 bytes, as only it writes to stdout.
    fn con_print(&mut self, out: &mut Option<&mut String>, text: &[u8]) {
        let text = gs_proto::text::decode(text);
        if let Some(out) = out {
            out.push_str(&text);
        } else if matches!(
            self.redirect.as_ref(),
            Some(redirect) if redirect.kind == RedirectKind::Packet && redirect.condebug
        ) && self.held.is_none()
        {
            self.con_print_level(Level::Redirected, &text);
            self.redirect.as_mut().unwrap().push(Level::Info, &text);
        } else if let Some(redirect) = self.redirect.as_mut() {
            redirect.push(Level::Info, &text);
        } else if let Some(held) = self.held.as_mut() {
            held.push(text.into_owned());
        } else {
            self.con_print_to_sink(&text);
        }
    }

    /// Holds the console texts from now on, or stops, and gives those held until now.
    pub(crate) fn hold(&mut self, on: bool) -> Vec<String> {
        std::mem::replace(&mut self.held, on.then(Vec::new)).unwrap_or_default()
    }

    /// Whether the texts wait for the `con_printf` chain.
    pub(crate) fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// Holds texts again, after `lines` that waited already.
    pub(crate) fn hold_after(&mut self, lines: Vec<String>) {
        self.held = Some(lines);
    }

    /// Writes a text that waited for the chain.
    pub(crate) fn release(&self, text: &str) {
        self.con_print_to_sink(text);
    }

    /// Con_DPrintf's Linux stdout branch. A Local redirect is the same stdout stream, while an
    /// RD_PACKET redirect is not.
    fn con_dprint(&mut self, text: &[u8]) {
        let text = gs_proto::text::decode(text);
        if matches!(
            self.redirect.as_ref(),
            Some(redirect) if redirect.kind == RedirectKind::Local
        ) {
            self.redirect
                .as_mut()
                .unwrap()
                .push(Level::Redirected, &text);
        } else {
            self.con_print_level(Level::Redirected, &text);
        }
    }

    /// Text that goes to stdout alone, at any `developer` value: neither rcon nor qconsole.log
    /// gets it.
    pub(crate) fn con_safe_printf(&mut self, text: &str) {
        self.con_dprint(&text.raw());
    }

    /// A plain printf of a console command, after the text that it wrote to `out` before. Only
    /// the console of the server shows it.
    pub(crate) fn print_stdout(&mut self, out: &mut String, text: &str) {
        let nested = self.begin_redirect(out);
        self.con_dprint(&text.raw());
        self.end_redirect(out, nested);
    }

    /// Con_Printf of `text`: to the running console command's output, else to the sink.
    ///
    /// The original cuts each call's text at 4095 bytes; the sink cuts each line there, and
    /// `server_print` the whole text of a game's or a plugin's call.
    pub fn print(&mut self, text: &str) {
        self.print_bytes(&text.raw());
    }

    /// The Con_Printf of SERVER_PRINT: the whole text is one call, cut at 4095 bytes before
    /// anything gets it.
    pub(crate) fn server_print(&mut self, text: &[u8]) {
        self.print_bytes(&text[..text.len().min(4095)]);
    }

    /// `print` of a text that need not be UTF-8.
    pub fn print_bytes(&mut self, text: &[u8]) {
        self.con_print(&mut None, text);
    }

    /// The extra engine-fix Sys_Error file row. It is distinct from Log_Printf: it is written even
    /// when normal server logging is disabled.
    pub fn sys_error_line(&self, map: &str, text: &str) -> String {
        let t = (self.clock)();
        format!(
            "L {:02}/{:02}/{:04} - {:02}:{:02}:{:02}: (map \"{map}\") {text}\n",
            t.mday, t.mon, t.year, t.hour, t.min, t.sec
        )
    }

    /// A note for the operator that the original does not print.
    pub(crate) fn diag(&self, text: &str) {
        if let Some(con) = &self.con {
            con(Level::Diag, text);
        }
    }
}

/// One test console capture for output that would reach `Sys_Printf`.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct ConsoleCapture {
    lines: Arc<Mutex<Vec<String>>>,
}

#[cfg(test)]
impl ConsoleCapture {
    /// A console sink that appends each stdout line to this capture.
    pub(crate) fn sink(&self) -> Sink {
        let lines = Arc::clone(&self.lines);
        Arc::new(move |_, line: &str| lines.lock().unwrap().push(line.to_owned()))
    }

    /// Installs the normal dedicated-server console sink for a focused test.
    pub(crate) fn install(&self, cvars: &mut Cvars, game_dir: PathBuf) {
        cvars.log_mut().setup(LogSetup {
            game_dir,
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 8,
            con: self.sink(),
        });
    }

    /// Drops the lines this capture has received.
    pub(crate) fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    /// The lines this capture received, in `Sys_Printf` order.
    pub(crate) fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    /// The shared test sink, for fixtures that need to inspect it directly.
    pub(crate) fn shared(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.lines)
    }
}

/// Builds the datagram in `packet`: the header, `head`, `line`, and the terminating NUL, which
/// is sent too.
fn build_packet(packet: &mut Vec<u8>, head: &[&[u8]], line: &[u8]) {
    packet.clear();
    packet.extend_from_slice(&OOB_HEADER);
    for part in head {
        packet.extend_from_slice(part);
    }
    packet.extend_from_slice(line);
    packet.push(0);
}

/// NET_SendPacket for a log line, without blocking the sim thread: a full socket buffer
/// drops the line, as any failed send is dropped. MSG_DONTWAIT is per call; NET_IPSocket has
/// already made the shared descriptor nonblocking with FIONBIO.
#[cfg(unix)]
fn send_packet(sock: &UdpSocket, packet: &[u8], to: SocketAddrV4) {
    use std::os::fd::AsRawFd;
    // SAFETY: sockaddr_in is a plain C struct that all-zero bytes make valid.
    let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sa.sin_family = libc::AF_INET as libc::sa_family_t;
    sa.sin_port = to.port().to_be();
    sa.sin_addr = libc::in_addr {
        s_addr: u32::from_ne_bytes(to.ip().octets()),
    };
    #[cfg(target_vendor = "apple")]
    {
        sa.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
    }
    // SAFETY: the fd is the open socket `sock` owns; `packet` and `sa` outlive the call,
    // and the lengths passed are theirs.
    unsafe {
        libc::sendto(
            sock.as_raw_fd(),
            packet.as_ptr().cast(),
            packet.len(),
            libc::MSG_DONTWAIT,
            std::ptr::addr_of!(sa).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        );
    }
}

/// Without libc the send is the plain one.
#[cfg(not(unix))]
fn send_packet(sock: &UdpSocket, packet: &[u8], to: SocketAddrV4) {
    let _ = sock.send_to(packet, to);
}

/// The text of a C string: up to its first NUL.
fn c_str(text: &[u8]) -> &[u8] {
    &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]
}

/// The prefix of Log_Printf.
pub fn log_prefix(t: &LocalTime) -> String {
    let mut out = Vec::with_capacity(32);
    write_prefix(&mut out, t);
    gs_proto::text::decode(&out).into_owned()
}

/// Appends the prefix of Log_Printf to `out` without allocating once it has room.
fn write_prefix(out: &mut Vec<u8>, t: &LocalTime) {
    // Writing to a Vec does not fail.
    let _ = write!(
        out,
        "L {:02}/{:02}/{:04} - {:02}:{:02}:{:02}: ",
        t.mon, t.mday, t.year, t.hour, t.min, t.sec
    );
}

pub fn condebug(env: &mut Env) {
    let was_on = env.cvars.log().con_debug.fetch_xor(true, Ordering::Relaxed);
    let state = if was_on { "disabled" } else { "enabled" };
    env.out.push_str(&format!("condebug {state}\n"));
}

impl Cvars {
    /// The server log, which lives with the cvars. See the module docs.
    pub fn log(&self) -> &ServerLog {
        &self.log
    }

    /// The server log, to set it up.
    pub fn log_mut(&mut self) -> &mut ServerLog {
        &mut self.log
    }

    /// Prints recoverable trace errors through the same console, rcon, and server-log paths as
    /// `Sys_Error`. The collision world only records them because a trace has no mutable Cvars.
    pub(crate) fn world_notices(&mut self, edicts: &crate::edict::EdictTable) {
        for notice in edicts.take_world_notices() {
            let line = match notice {
                crate::edict::WorldNotice::BadModelIndex(index) => {
                    format!("Mod_Handle: bad modelindex #{index}\n")
                }
                crate::edict::WorldNotice::MissingBrush { ent, .. } => {
                    let v = edicts.edicts.get(usize::from(ent)).map(|e| &e.v);
                    format!(
                        "SV_HullForBsp: Hit a {} with no model ({})\n",
                        v.map_or("", |v| v.classname.as_str()),
                        v.map_or("", |v| v.model.as_str())
                    )
                }
                crate::edict::WorldNotice::NonPusher(ent) => {
                    let v = edicts.edicts.get(usize::from(ent)).map(|e| &e.v);
                    format!(
                        "SV_HullForEntity: SOLID_BSP without MOVETYPE_PUSH\nEntity classname = {}, model = {}\n",
                        v.map_or("", |v| v.classname.as_str()),
                        v.map_or("", |v| v.model.as_str())
                    )
                }
            };
            self.log_printf(&line.raw(), None);
            // Log_Printf already reaches Con_Printf (and an rcon redirect) when its echo is on.
            // Otherwise give the ordinary console path the unprefixed diagnostic, without
            // making an active log echo it twice.
            let echoed = self.log.active
                && (self.log.max_clients > 1
                    || self.float(CvarRef::Name("sv_log_singleplayer")) != 0.0)
                && self.float(CvarRef::Name("mp_logecho")) != 0.0;
            if !echoed {
                self.log_mut().print(&line);
            }
        }
    }

    /// Dedicated-server output: Log_Printf, the engine-fix error file, then the console. The
    /// caller performs the non-graceful stop.
    pub fn sys_error(&mut self, files: &GameFs, map: &str, text: &str) {
        // Sys_Error formats `%s\n`; the original's bit-count messages already contain `\n`.
        let fatal = format!("FATAL ERROR (shutting down): {text}\n");
        self.log_line(&fatal.raw());
        let filename = self.string(CvarRef::Name("syserror_logfile")).to_owned();
        if !filename.is_empty() {
            let line = self.log.sys_error_line(map, text);
            let _ = files.append_game(&filename, &line.raw());
        }
        self.log_mut().print(&fatal);
    }

    /// `text` is the formatted line after the prefix. Without an address or `log on` it
    /// does nothing. Con_Printf text goes to `out`, or to the console sink when None.
    pub fn log_printf(&mut self, text: &[u8], mut out: Option<&mut String>) {
        let log = &self.log;
        if log.net_address.is_none() && log.addresses.is_empty() && !log.active {
            return;
        }
        let mut line = std::mem::take(&mut self.log.line);
        line.clear();
        write_prefix(&mut line, &(self.log.clock)());
        line.extend_from_slice(c_str(text));
        line.truncate(LOG_LINE_MAX);

        if self.log.net_address.is_some() || !self.log.addresses.is_empty() {
            let mut packet = std::mem::take(&mut self.log.packet);
            let log = &self.log;
            if let (Some(adr), Some(sock)) = (log.net_address, &log.socket) {
                build_packet(&mut packet, &[b"log "], &line);
                send_packet(sock, &packet, adr);
            }
            if let (false, Some(sock)) = (log.addresses.is_empty(), &log.socket) {
                // The test is on the value, atof of the string: a secret that is not a
                // number reads 0 and sends the plain `log` lines.
                let secret = self.get(CvarRef::Name("sv_logsecret"));
                match secret.filter(|c| c.value() != 0.0) {
                    Some(c) => build_packet(
                        &mut packet,
                        &[&[S2A_LOGKEY], c_str(&c.string().raw())],
                        &line,
                    ),
                    None => build_packet(&mut packet, &[b"log "], &line),
                }
                for &adr in &log.addresses {
                    send_packet(sock, &packet, adr);
                }
            }
            self.log.packet = packet;
        }
        let singleplayer = self.float(CvarRef::Name("sv_log_singleplayer")) != 0.0;
        if self.log.active && (self.log.max_clients > 1 || singleplayer) {
            if self.float(CvarRef::Name("mp_logecho")) != 0.0 {
                self.log.con_print(&mut out, &line);
            }
            if self.float(CvarRef::Name("mp_logfile")) != 0.0 {
                if let Some(file) = self.log.file.as_mut() {
                    // A failed write is dropped, as FS_FPrintf drops it.
                    let _ = file.write_all(&line);
                }
            }
        }
        self.log.line = line;
    }

    /// Log_Printf with its Con_Printf text sent to the redirect or the console sink.
    pub fn log_line(&mut self, text: &[u8]) {
        self.log_printf(text, None);
    }

    /// Every FCVAR_SERVER cvar with its value, in the `Q_stricmp` order Cvar_RegisterVariable keeps
    /// cvar_vars in. A FCVAR_PROTECTED value is printed as it is: the original does not hide it
    /// here.
    pub fn log_print_server_vars(&mut self, mut out: Option<&mut String>) {
        if !self.log.active {
            return;
        }
        let lines: Vec<Vec<u8>> = self
            .sorted()
            .filter(|c| c.flags() & fcvar::SERVER != 0)
            .map(|c| {
                format!("Server cvar \"{}\" = \"{}\"\n", c.name(), c.string())
                    .raw()
                    .into_owned()
            })
            .collect();
        self.log_printf(b"Server cvars start\n", out.as_deref_mut());
        for line in &lines {
            self.log_printf(line, out.as_deref_mut());
        }
        self.log_printf(b"Server cvars end\n", out);
    }

    pub fn log_close(&mut self, out: Option<&mut String>) {
        if self.log.file.is_some() {
            self.log_printf(b"Log file closed\n", out);
            self.log.flush();
        }
        self.log.file = None;
    }

    /// Opens the first free `L<MMDD><NNN>.log` under `logsdir` in the game folder, unless
    /// logging is off or sv_log_onefile keeps the file already open.
    pub fn log_open(&mut self, mut out: Option<&mut String>) {
        let onefile = self.float(CvarRef::Name("sv_log_onefile")) != 0.0;
        if !self.log.active || (onefile && self.log.file.is_some()) {
            return;
        }
        if self.float(CvarRef::Name("mp_logfile")) == 0.0 {
            self.log
                .con_print(&mut out, b"Server logging data to console.\n");
            return;
        }
        self.log_close(out.as_deref_mut());
        let today = (self.log.clock)();
        let dir = self.string(CvarRef::Name("logsdir"));
        let base = if dir.is_empty() || dir.contains(':') || dir.contains("..") {
            format!("logs/L{:02}{:02}", today.mon, today.mday)
        } else {
            format!("{dir}/L{:02}{:02}", today.mon, today.mday)
        };
        for i in 0..LOG_FILES_PER_DAY {
            // COM_FixSlashes: back slashes become forward ones on Linux.
            let name = format!("{base}{i:03}.log").replace('\\', "/");
            let inside = name.trim_start_matches('/');
            // `logsdir` may not be a device of Windows or another name it reads its own way.
            if !gs_proto::winname::allowed(inside) {
                break;
            }
            make_folders(&self.log.game_dir, &name);
            let path = match_path(&self.log.game_dir, inside, true)
                .unwrap_or_else(|| self.log.game_dir.join(gs_proto::text::path(inside)));
            if path.exists() {
                continue;
            }
            // A file that cannot be made leaves logging on without a file, and the original says
            // nothing; the operator gets a diagnostic note.
            match File::create(&path) {
                Ok(file) => {
                    self.log.file = Some(BufWriter::new(file));
                    self.log.con_print(
                        &mut out,
                        &format!("Server logging data to file {name}\n").raw(),
                    );
                    let line = format!(
                        "Log file started (file \"{name}\") (game \"{}\") (version \"{PROTOCOL_VERSION}/{}/{}\")\n",
                        self.log.game,
                        self.log.version,
                        build_number() as i32
                    );
                    self.log_printf(&line.raw(), out);
                }
                Err(e) => self.log.diag(&format!(
                    "tinyhlds: cannot create the log file {}: {e}",
                    path.display()
                )),
            }
            return;
        }
        self.log.con_print(
            &mut out,
            &format!("Unable to open logfiles under {base}\nLogging disabled\n").raw(),
        );
        self.log.active = false;
    }

    /// The Linux branch through 1440 writes to stdout while `developer` is on: a Local capture
    /// keeps that stream in call order, whereas an rcon RD_PACKET redirect leaves it at console.
    pub fn con_dprintf(&mut self, text: &str) {
        if self.float(CvarRef::Name("developer")) != 0.0 {
            self.log.con_dprint(&text.raw());
        }
    }

    /// The notice of SV_RecursiveHullCheck for each trace since the last call that backed up to its
    /// own start.
    pub(crate) fn trace_notices(&mut self) {
        for _ in 0..gs_bsp::take_backups() {
            self.con_dprintf("backup past 0\n");
        }
    }

    /// The notice of SV_LinkEdict for a SOLID_BSP edict with no model.
    pub(crate) fn no_model_notice(&mut self, classname: &str) {
        self.con_dprintf(&format!("Inserted {classname} with no model\n"));
    }

    /// `at_logged` goes to Log_Printf when there is more than one player slot. The rest,
    /// and `at_logged` in a single-player game, print to the console with `developer` on
    /// (`at_aiconsole` needs 2); a single-player `at_logged` prints nothing even then.
    pub fn alert_message(&mut self, atype: AlertType, text: &[u8]) {
        let text = c_str(text);
        let text = &text[..text.len().min(ALERT_MAX)];
        if atype == AlertType::Logged && self.log.max_clients > 1 {
            self.log_line(text);
            return;
        }
        let developer = self.float(CvarRef::Name("developer"));
        if developer == 0.0 || (atype == AlertType::AiConsole && developer < 2.0) {
            return;
        }
        let prefix: &[u8] = match atype {
            AlertType::Notice => b"NOTE:  ",
            AlertType::Console | AlertType::AiConsole => b"",
            AlertType::Warning => b"WARNING:  ",
            AlertType::Error => b"ERROR:  ",
            AlertType::Logged => return,
        };
        self.log.con_print(&mut None, &[prefix, text].concat());
    }
}

/// The address a logaddress command names, or the message that refuses it. `cmd` is the
/// command name the messages start with.
fn parse_log_address(cmd: &str, args: &Args) -> Result<SocketAddrV4, String> {
    let port = atoi(args.argv(2));
    if port == 0 {
        return Err(format!("{cmd}:  must specify a valid port\n"));
    }
    let host = gs_proto::text::decode(c_str(args.argv(1))).into_owned();
    if host.is_empty() {
        return Err(format!("{cmd}:  unparseable address\n"));
    }
    let text = format!("{host}:{port}");
    string_to_adr(&text).ok_or_else(|| format!("{cmd}:  unable to resolve {text}\n"))
}

pub fn logaddress(env: &mut Env, args: &Args) {
    if args.argc() != 3 {
        env.out.push_str("logaddress:  usage\nlogaddress ip port\n");
        let log = env.cvars.log();
        if log.active {
            // NET_AdrToString of the all-zero NA_UNUSED address is "".
            let adr = log
                .net_address
                .map(crate::net::socket_adr_to_string)
                .unwrap_or_default();
            env.out.push_str(&format!("current:  {adr}\n"));
        }
        return;
    }
    match parse_log_address("logaddress", args) {
        Ok(adr) => {
            env.cvars.log_mut().net_address = Some(adr);
            env.out.push_str(&format!(
                "logaddress:  {}\n",
                crate::net::socket_adr_to_string(adr)
            ));
        }
        Err(msg) => env.out.push_str(&msg),
    }
}

fn print_current(env: &mut Env) {
    let lines: String = env
        .cvars
        .log()
        .addresses
        .iter()
        .map(|&a| format!("current:  {}\n", crate::net::socket_adr_to_string(a)))
        .collect();
    env.out.push_str(&lines);
}

/// An address is in the list when its IP and port match.
pub fn logaddress_add(env: &mut Env, args: &Args) {
    if args.argc() != 3 {
        env.out
            .push_str("logaddress_add:  usage\nlogaddress_add ip port\n");
        print_current(env);
        return;
    }
    let adr = match parse_log_address("logaddress_add", args) {
        Ok(adr) => adr,
        Err(msg) => return env.out.push_str(&msg),
    };
    let list = &mut env.cvars.log_mut().addresses;
    if list
        .iter()
        .copied()
        .any(|old| crate::net::compare_socket_adr(old, adr))
    {
        env.out
            .push_str("logaddress_add:  address already in list\n");
        return;
    }
    list.push(adr);
    env.out.push_str(&format!(
        "logaddress_add:  {}\n",
        crate::net::socket_adr_to_string(adr)
    ));
}

/// The first entry whose IP and port match is removed.
pub fn logaddress_del(env: &mut Env, args: &Args) {
    if args.argc() != 3 {
        env.out
            .push_str("logaddress_del:  usage\nlogaddress_del ip port\n");
        print_current(env);
        return;
    }
    let adr = match parse_log_address("logaddress_del", args) {
        Ok(adr) => adr,
        Err(msg) => return env.out.push_str(&msg),
    };
    let list = &mut env.cvars.log_mut().addresses;
    if list.is_empty() {
        env.out
            .push_str("logaddress_del:  No addresses added yet\n");
        return;
    }
    match list
        .iter()
        .position(|&old| crate::net::compare_socket_adr(old, adr))
    {
        Some(i) => {
            list.remove(i);
            env.out.push_str(&format!(
                "deleting:  {}\n",
                crate::net::socket_adr_to_string(adr)
            ));
        }
        None => env
            .out
            .push_str("logaddress_del:  Couldn't find address in list\n"),
    }
}

pub fn log_command(env: &mut Env, args: &Args) {
    if args.argc() != 2 {
        env.out.push_str("usage:  log < on | off >\n");
        if env.cvars.log().active {
            env.out.push_str("currently logging\n");
        } else {
            env.out.push_str("not currently logging\n");
        }
        return;
    }
    let s = c_str(args.argv(1));
    if !s.eq_ignore_ascii_case(b"off") {
        if !s.eq_ignore_ascii_case(b"on") {
            env.out.push_str(&format!(
                "log:  unknown parameter {}, 'on' and 'off' are valid\n",
                gs_proto::text::decode(s)
            ));
        } else {
            env.cvars.log_mut().active = true;
            env.cvars.log_open(Some(env.out));
        }
    } else if env.cvars.log().active {
        // Log_Close runs while logging is still on, so its closing line is echoed too.
        env.cvars.log_close(Some(env.out));
        env.out.push_str("Server logging disabled.\n");
        env.cvars.log_mut().active = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::Console;
    use std::net::Ipv4Addr;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::Duration;

    const NOON: LocalTime = LocalTime {
        year: 2026,
        mon: 3,
        mday: 7,
        hour: 9,
        min: 5,
        sec: 2,
    };

    /// A fresh folder under the system temp dir, unique to this test.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tinyhlds-server-log-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The engine cvars with a log in `dir`, 32 slots, a fixed clock, and a console sink
    /// whose lines land in the returned list.
    fn store(dir: &Path) -> (Cvars, Arc<Mutex<Vec<String>>>) {
        store_with(dir, 32)
    }

    /// `store` with `max_clients` player slots.
    fn store_with(dir: &Path, max_clients: usize) -> (Cvars, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink_lines = Arc::clone(&lines);
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: dir.to_path_buf(),
            game: "cstrike".into(),
            version: "1.1.2.7/Stdio".into(),
            max_clients,
            con: Arc::new(move |_, l| sink_lines.lock().unwrap().push(l.to_string())),
        });
        cvars.log_mut().set_clock(Arc::new(|| NOON));
        (cvars, lines)
    }

    fn run(cvars: &mut Cvars, text: &str) -> String {
        let mut console = Console::new();
        let mut out = String::new();
        let mut env = Env {
            cvars,
            files: None,
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, text.as_bytes());
        console.execute(&mut env);
        out
    }

    /// Con_Printf's buffer is 4096 bytes.
    #[test]
    fn a_console_line_is_cut_at_4095_bytes() {
        let shown = ConsoleCapture::default();
        let mut cvars = Cvars::engine();
        shown.install(&mut cvars, PathBuf::new());
        cvars
            .log_mut()
            .print(&format!("{}\u{e9}\nnext\n", "x".repeat(4094)));
        // The buffer keeps the first byte of the character at the cut.
        let cut = format!("{}{}", "x".repeat(4094), gs_proto::text::decode(b"\xc3"));
        assert_eq!(shown.lines(), [cut, "next".to_string()]);
        cvars.log_mut().print(&"y".repeat(5000));
        assert_eq!(shown.lines()[2], "y".repeat(4095));
    }

    /// SERVER_PRINT is one Con_Printf call, so its lines share the 4095 bytes.
    #[test]
    fn a_server_print_is_cut_at_4095_bytes_over_all_its_lines() {
        let shown = ConsoleCapture::default();
        let mut cvars = Cvars::engine();
        shown.install(&mut cvars, PathBuf::new());
        let line = format!("{}\n", "x".repeat(999));
        cvars.log_mut().server_print(line.repeat(6).as_bytes());
        let lines = shown.lines();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[4], "x".repeat(95));
    }

    #[test]
    fn the_prefix_is_month_day_year_and_the_time_zero_padded() {
        assert_eq!(log_prefix(&NOON), "L 03/07/2026 - 09:05:02: ");
    }

    #[test]
    fn log_on_opens_the_first_free_file_of_the_day_and_log_off_closes_it() {
        let dir = temp_dir("onoff");
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("logs/L0307000.log"), b"old").unwrap();
        std::fs::write(dir.join("logs/L0307001.log"), b"old").unwrap();
        let (mut cvars, _) = store(&dir);
        let build = build_number();
        let started = format!(
            "L 03/07/2026 - 09:05:02: Log file started (file \"logs/L0307002.log\") (game \"cstrike\") (version \"48/1.1.2.7/Stdio/{build}\")\n"
        );
        assert_eq!(
            run(&mut cvars, "log on"),
            format!("Server logging data to file logs/L0307002.log\n{started}")
        );
        assert!(cvars.log().active());
        assert_eq!(
            run(&mut cvars, "log off"),
            "L 03/07/2026 - 09:05:02: Log file closed\nServer logging disabled.\n"
        );
        assert!(!cvars.log().active());
        let text = std::fs::read_to_string(dir.join("logs/L0307002.log")).unwrap();
        assert_eq!(
            text,
            format!("{started}L 03/07/2026 - 09:05:02: Log file closed\n")
        );
        // Off again says nothing, and a bad word is named.
        assert_eq!(run(&mut cvars, "log off"), "");
        assert_eq!(
            run(&mut cvars, "log maybe"),
            "log:  unknown parameter maybe, 'on' and 'off' are valid\n"
        );
        assert_eq!(
            run(&mut cvars, "log"),
            "usage:  log < on | off >\nnot currently logging\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CreateDirHierarchy and the path match behind mkdir and fopen.
    #[test]
    #[cfg(unix)]
    fn the_log_folder_is_found_in_any_case_and_made_for_the_owner_to_enter() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("folder-case");
        std::fs::create_dir_all(dir.join("Logs")).unwrap();
        let (mut cvars, _) = store(&dir);
        run(&mut cvars, "log on\n");
        assert!(dir.join("Logs/L0307000.log").is_file());
        let _ = cvars.set_string(CvarRef::Name("logsdir"), "new/deep");
        run(&mut cvars, "log on\n");
        assert!(dir.join("new/deep/L0307000.log").is_file());
        for folder in ["new", "new/deep"] {
            let mode = std::fs::metadata(dir.join(folder))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o033, 0, "{folder}: {mode:o}");
        }
        // A name that starts with a slash is in the game folder too.
        let top = dir.join("top").to_string_lossy().into_owned();
        let _ = cvars.set_string(CvarRef::Name("logsdir"), &top);
        run(&mut cvars, "log on\n");
        assert!(!Path::new(&top).exists());
        assert!(dir.join(&top[1..]).join("L0307000.log").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_map_opens_the_next_file_unless_sv_log_onefile() {
        let dir = temp_dir("next");
        let (mut cvars, _) = store(&dir);
        run(&mut cvars, "log on");
        cvars.log_open(None);
        assert!(dir.join("logs/L0307001.log").exists());
        let first = std::fs::read_to_string(dir.join("logs/L0307000.log")).unwrap();
        assert!(first.ends_with("L 03/07/2026 - 09:05:02: Log file closed\n"));
        run(&mut cvars, "sv_log_onefile 1");
        cvars.log_open(None);
        assert!(!dir.join("logs/L0307002.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn with_mp_logfile_off_logging_goes_to_the_console_only() {
        let dir = temp_dir("console");
        let (mut cvars, _) = store(&dir);
        run(&mut cvars, "mp_logfile 0");
        assert_eq!(
            run(&mut cvars, "log on"),
            "Server logging data to console.\n"
        );
        assert!(!dir.join("logs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_logaddress_receives_the_out_of_band_log_line() {
        let dir = temp_dir("udp");
        let (mut cvars, _) = store(&dir);
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tool = UdpSocket::bind("127.0.0.1:0").unwrap();
        tool.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = tool.local_addr().unwrap().port();
        cvars.log_mut().set_socket(Some(server));
        assert_eq!(
            run(&mut cvars, &format!("logaddress_add 127.0.0.1 {port}")),
            format!("logaddress_add:  127.0.0.1:{port}\n")
        );
        assert_eq!(
            run(&mut cvars, &format!("logaddress_add 127.0.0.1 {port}")),
            "logaddress_add:  address already in list\n"
        );
        // Logging is off: an address alone is enough for the UDP line.
        cvars.log_line(b"World triggered \"Round_Start\"\n");
        let mut buf = [0u8; 2048];
        let n = tool.recv(&mut buf).unwrap();
        assert_eq!(
            &buf[..n],
            b"\xff\xff\xff\xfflog L 03/07/2026 - 09:05:02: World triggered \"Round_Start\"\n\0"
        );
        // A numeric sv_logsecret sends the keyed form: 'S', the secret, then the line.
        run(&mut cvars, "sv_logsecret 1234");
        cvars.log_line(b"x\n");
        let n = tool.recv(&mut buf).unwrap();
        assert_eq!(
            &buf[..n],
            b"\xff\xff\xff\xffS1234L 03/07/2026 - 09:05:02: x\n\0"
        );
        assert_eq!(
            run(&mut cvars, &format!("logaddress_del 127.0.0.1 {port}")),
            format!("deleting:  127.0.0.1:{port}\n")
        );
        assert_eq!(
            run(&mut cvars, &format!("logaddress_del 127.0.0.1 {port}")),
            "logaddress_del:  No addresses added yet\n"
        );
        assert_eq!(
            run(&mut cvars, "logaddress_add 127.0.0.1 0"),
            "logaddress_add:  must specify a valid port\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recoverable_world_notice_reaches_console_rcon_and_server_log() {
        let dir = temp_dir("world-notice");
        let (mut cvars, con) = store(&dir);
        run(&mut cvars, "log on");
        con.lock().unwrap().clear();
        let edicts = crate::edict::EdictTable::new(0, 0);
        edicts.note_world_notice(crate::edict::WorldNotice::BadModelIndex(99));
        let mut reply = String::new();
        let nested = cvars.log_mut().begin_packet_redirect(&mut reply, true);
        cvars.world_notices(&edicts);
        cvars.log_mut().end_redirect(&mut reply, nested);
        let line = "L 03/07/2026 - 09:05:02: Mod_Handle: bad modelindex #99\n";
        assert_eq!(reply, line, "the rcon reply");
        assert_eq!(*con.lock().unwrap(), [line.trim_end()], "the console");
        cvars.log_mut().flush();
        assert!(
            std::fs::read_to_string(dir.join("logs/L0307000.log"))
                .unwrap()
                .ends_with(line),
            "the server log"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn at_logged_goes_to_the_log_only_and_nowhere_when_logging_is_off() {
        let dir = temp_dir("alert");
        let (mut cvars, con) = store(&dir);
        cvars.alert_message(
            AlertType::Logged,
            b"Team \"CT\" scored \"1\" with \"2\" players\n",
        );
        assert!(con.lock().unwrap().is_empty());
        run(&mut cvars, "log on");
        con.lock().unwrap().clear();
        cvars.alert_message(
            AlertType::Logged,
            b"Team \"CT\" scored \"1\" with \"2\" players\n",
        );
        assert_eq!(
            *con.lock().unwrap(),
            ["L 03/07/2026 - 09:05:02: Team \"CT\" scored \"1\" with \"2\" players"]
        );
        // The file is buffered: the line is on disk after the tick's flush.
        let path = dir.join("logs/L0307000.log");
        let line = "L 03/07/2026 - 09:05:02: Team \"CT\" scored \"1\" with \"2\" players\n";
        assert!(!std::fs::read_to_string(&path).unwrap().contains(line));
        cvars.log_mut().flush();
        assert!(std::fs::read_to_string(&path).unwrap().ends_with(line));
        // at_console is a developer print, not a log line.
        con.lock().unwrap().clear();
        cvars.alert_message(AlertType::Console, b"CHANGE LEVEL: de_dust\n");
        assert!(con.lock().unwrap().is_empty());
        run(&mut cvars, "developer 1");
        cvars.alert_message(AlertType::Warning, b"w\n");
        cvars.alert_message(AlertType::AiConsole, b"ai\n");
        cvars.alert_message(AlertType::Notice, b"n\n");
        cvars.alert_message(AlertType::Error, b"e\n");
        cvars.alert_message(AlertType::Console, b"c\n");
        assert_eq!(
            *con.lock().unwrap(),
            ["WARNING:  w", "NOTE:  n", "ERROR:  e", "c"]
        );
        con.lock().unwrap().clear();
        run(&mut cvars, "developer 2");
        cvars.alert_message(AlertType::AiConsole, b"ai\n");
        assert_eq!(*con.lock().unwrap(), ["ai"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With one player slot at_logged is not a log line, even with developer on, and Log_Printf
    /// writes the file and echoes only with sv_log_singleplayer.
    #[test]
    fn a_single_player_server_logs_only_with_sv_log_singleplayer() {
        let dir = temp_dir("single");
        let (mut cvars, con) = store_with(&dir, 1);
        run(&mut cvars, "log on");
        run(&mut cvars, "developer 1");
        con.lock().unwrap().clear();
        cvars.alert_message(AlertType::Logged, b"Team \"CT\" scored\n");
        cvars.log_line(b"one\n");
        assert!(con.lock().unwrap().is_empty());
        run(&mut cvars, "sv_log_singleplayer 1");
        cvars.log_line(b"two\n");
        cvars.alert_message(AlertType::Logged, b"Team \"CT\" scored\n");
        assert_eq!(*con.lock().unwrap(), ["L 03/07/2026 - 09:05:02: two"]);
        run(&mut cvars, "log off");
        let text = std::fs::read_to_string(dir.join("logs/L0307000.log")).unwrap();
        assert_eq!(
            text,
            "L 03/07/2026 - 09:05:02: two\nL 03/07/2026 - 09:05:02: Log file closed\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Under a console command, and so under rcon, the Con_Printf echo of a cvar change
    /// goes to the command's output (SV_BeginRedirect), not to the console.
    #[test]
    fn a_server_cvar_change_is_logged_and_a_protected_one_hidden() {
        let dir = temp_dir("cvar");
        let (mut cvars, con) = store(&dir);
        run(&mut cvars, "log on");
        con.lock().unwrap().clear();
        let mut out = run(&mut cvars, "sv_gravity 600");
        out.push_str(&run(&mut cvars, "max_queries_sec 9"));
        out.push_str(&run(&mut cvars, "sv_gravity 600"));
        assert_eq!(
            out,
            "L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"600\"\n\
             L 03/07/2026 - 09:05:02: Server cvar \"max_queries_sec\" = \"***PROTECTED***\"\n"
        );
        assert!(con.lock().unwrap().is_empty());
        // Away from a command the echo goes to the console.
        cvars.set_string(CvarRef::Name("sv_gravity"), "700");
        assert_eq!(
            *con.lock().unwrap(),
            ["L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"700\""]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn under_rcon_the_cvar_change_echo_goes_to_the_reply() {
        use crate::rcon::{Rcon, RconRequest};
        let dir = temp_dir("rcon");
        let (mut cvars, con) = store(&dir);
        run(&mut cvars, "log on");
        run(&mut cvars, "rcon_password pw");
        con.lock().unwrap().clear();
        let from = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27005);
        let req = RconRequest {
            from,
            body: b"rcon 1 pw sv_gravity 650".to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut console = Console::new();
        let mut text = String::new();
        let mut sent = Vec::new();
        let sink: Sink = Arc::new(|_, _| {});
        {
            let mut env = Env {
                cvars: &mut cvars,
                files: None,
                out: &mut text,
                sv: None,
                meta: None,
                game: None,
                engine_hooks: None,
            };
            let mut rcon = Rcon::default();
            rcon.run(&req, 1.0, &mut env, &mut console, &sink, &mut sent);
        }
        let reply: Vec<u8> = sent.iter().flat_map(|o| o.data.clone()).collect();
        let reply = String::from_utf8_lossy(&reply);
        assert!(
            reply.contains("L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"650\"\n"),
            "{reply}"
        );
        // The Rcon line is logged before the redirect starts, and `sv_rcon_condebug`'s default
        // lets the changed-cvar Log_Printf line reach the console during RD_PACKET too.
        assert_eq!(
            *con.lock().unwrap(),
            [
                "L 03/07/2026 - 09:05:02: Rcon: \"rcon 1 pw sv_gravity 650\" from \"192.0.2.7:27005\"",
                "L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"650\"",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Con_Printf_internal reads sv_rcon_condebug for each call, rather than keeping the value that
    /// started RD_PACKET.
    #[test]
    fn a_packet_redirect_uses_the_current_rcon_condebug_value() {
        let dir = temp_dir("rcon-condebug");
        let (mut cvars, con) = store(&dir);
        let mut out = String::new();
        let nested = cvars.log_mut().begin_packet_redirect(&mut out, true);
        cvars.set_string(CvarRef::Name("sv_rcon_condebug"), "0");
        cvars.log_mut().print("quiet\n");
        cvars.set_string(CvarRef::Name("sv_rcon_condebug"), "1");
        cvars.log_mut().print("shown\n");
        cvars.log_mut().end_redirect(&mut out, nested);
        assert_eq!(out, "quiet\nshown\n");
        assert_eq!(*con.lock().unwrap(), ["shown"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Con_Printf_internal writes qconsole.log only when not redirected. The debug logger saves
    /// Level::Info and leaves out Level::Redirected, so a packet mirror must not use Level::Info.
    #[test]
    fn packet_mirror_is_not_debug_logged() {
        let levels = Arc::new(Mutex::new(Vec::new()));
        let got = Arc::clone(&levels);
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: std::path::PathBuf::new(),
            game: "cstrike".into(),
            version: "1.1.2.7/Stdio".into(),
            max_clients: 8,
            con: Arc::new(move |level, line| got.lock().unwrap().push((level, line.to_string()))),
        });
        let mut out = String::new();
        let nested = cvars.log_mut().begin_packet_redirect(&mut out, true);
        cvars.log_mut().print("mirrored\n");
        cvars.log_mut().end_redirect(&mut out, nested);
        let levels = levels.lock().unwrap().clone();
        assert_eq!(levels.len(), 1, "{levels:?}");
        assert!(levels[0].0 != Level::Info, "{levels:?}");
    }

    /// cvar_vars is in Q_stricmp order, so the dump is too, whatever order the cvars were
    /// registered in.
    #[test]
    fn the_server_cvars_dump_is_in_name_order() {
        let dir = temp_dir("dump");
        let (mut cvars, _) = store(&dir);
        cvars.register("zz_last", "1", fcvar::SERVER);
        cvars.register("AA_first", "2", fcvar::SERVER);
        cvars.register("mm_not_server", "3", 0);
        run(&mut cvars, "log on");
        let mut out = String::new();
        cvars.log_print_server_vars(Some(&mut out));
        let lines: Vec<&str> = out
            .lines()
            .map(|l| l.strip_prefix("L 03/07/2026 - 09:05:02: ").unwrap())
            .collect();
        assert_eq!(lines.first(), Some(&"Server cvars start"));
        assert_eq!(lines.last(), Some(&"Server cvars end"));
        let names: Vec<String> = lines[1..lines.len() - 1]
            .iter()
            .map(|l| l.split('"').nth(1).unwrap().to_ascii_lowercase())
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert_eq!(names.first().map(String::as_str), Some("aa_first"));
        assert_eq!(names.last().map(String::as_str), Some("zz_last"));
        assert!(!names.iter().any(|n| n == "mm_not_server"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Latin-1 name (0xE9, `é`) reaches the file and the UDP line as the same byte.
    #[test]
    fn a_name_that_is_not_utf8_is_logged_byte_for_byte() {
        let dir = temp_dir("bytes");
        let (mut cvars, con) = store(&dir);
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tool = UdpSocket::bind("127.0.0.1:0").unwrap();
        tool.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = tool.local_addr().unwrap().port();
        cvars.log_mut().set_socket(Some(server));
        run(&mut cvars, &format!("logaddress_add 127.0.0.1 {port}"));
        run(&mut cvars, "log on");
        let line = b"\"Jos\xe9<2><STEAM_ID_LAN><>\" connected, address \"192.0.2.7:27005\"\n";
        cvars.alert_message(AlertType::Logged, line);
        let mut want = b"L 03/07/2026 - 09:05:02: ".to_vec();
        want.extend_from_slice(line);
        let mut buf = [0u8; 2048];
        let packet = loop {
            let n = tool.recv(&mut buf).unwrap();
            if buf[..n].windows(4).any(|w| w == b"Jos\xe9") {
                break buf[..n].to_vec();
            }
        };
        let mut wire = b"\xff\xff\xff\xfflog ".to_vec();
        wire.extend_from_slice(&want);
        wire.push(0);
        assert_eq!(packet, wire);
        run(&mut cvars, "log off");
        let file = std::fs::read(dir.join("logs/L0307000.log")).unwrap();
        assert!(file.windows(want.len()).any(|w| w == want.as_slice()));
        // The console copy holds the byte too.
        assert!(con
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains(&*gs_proto::text::decode(b"Jos\xe9<2>"))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_logaddress_sends_log_lines_and_prints_an_empty_current_address() {
        let dir = temp_dir("plain");
        let (mut cvars, _) = store(&dir);
        run(&mut cvars, "mp_logfile 0");
        run(&mut cvars, "log on");
        // No address yet: NET_AdrToString of the unused address is "".
        assert_eq!(
            run(&mut cvars, "logaddress"),
            "logaddress:  usage\nlogaddress ip port\ncurrent:  \n"
        );
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tool = UdpSocket::bind("127.0.0.1:0").unwrap();
        tool.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = tool.local_addr().unwrap().port();
        cvars.log_mut().set_socket(Some(server));
        assert_eq!(
            run(&mut cvars, &format!("logaddress 127.0.0.1 {port}")),
            format!("logaddress:  127.0.0.1:{port}\n")
        );
        assert_eq!(
            run(&mut cvars, "logaddress"),
            format!("logaddress:  usage\nlogaddress ip port\ncurrent:  127.0.0.1:{port}\n")
        );
        // sv_logsecret does not apply to the `logaddress` address.
        run(&mut cvars, "sv_logsecret 99");
        let mut buf = [0u8; 2048];
        cvars.log_line(b"y\n");
        let n = tool.recv(&mut buf).unwrap();
        assert_eq!(
            &buf[..n],
            b"\xff\xff\xff\xfflog L 03/07/2026 - 09:05:02: y\n\0"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_secret_that_is_not_a_number_sends_the_plain_log_form() {
        let dir = temp_dir("secret");
        let (mut cvars, _) = store(&dir);
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tool = UdpSocket::bind("127.0.0.1:0").unwrap();
        tool.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = tool.local_addr().unwrap().port();
        cvars.log_mut().set_socket(Some(server));
        run(&mut cvars, "sv_logsecret abc");
        run(&mut cvars, &format!("logaddress_add 127.0.0.1 {port}"));
        cvars.log_line(b"z\n");
        let mut buf = [0u8; 2048];
        let n = tool.recv(&mut buf).unwrap();
        assert_eq!(
            &buf[..n],
            b"\xff\xff\xff\xfflog L 03/07/2026 - 09:05:02: z\n\0"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
