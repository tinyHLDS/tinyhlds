//! Remote console (rcon). SV_Rcon_Validate, SV_Rcon, SV_AddFailedRcon, SV_CheckRconFailure and
//! SV_CheckRconAllowed, the rcon user commands, and the packet redirect of SV_BeginRedirect,
//! SV_FlushRedirect and SV_EndRedirect, with the Con_Printf flush rule.
//!
//! The net thread owns the challenge table, so it decides the challenge and passes each
//! rcon datagram here as a `RconRequest`. The sim thread validates it, runs the command
//! and returns the reply datagrams. The failure table and the user list sit with the IP
//! filters, where the console commands reach them.

use gs_proto::text::Text as _;
use std::fmt::Write as _;
use std::net::SocketAddrV4;
use std::sync::Arc;

use gs_hooks::surface::CvarRef;
use gs_proto::strtools::{atoi, com_parse};

use crate::cmd::{Args, Console, Env};
use crate::connect::no_challenge;
use crate::connectionless::read_string_line;
use crate::cvars::Cvars;
use crate::ipfilter::{self, string_to_filter, IpFilter, SharedFilters};
use crate::log::{send_lines, Level, Sink};
use crate::net::Outgoing;

/// Replies longer than this get no answer (`sizeof(rcon_buff)` in SV_Rcon).
const RCON_BUF: usize = 512;
/// `sizeof(remaining)` in SV_Rcon, less the terminator.
const REMAINING_MAX: usize = 1023;
/// Failure entries kept at once (MAX_RCON_FAILURES_STORAGE).
const MAX_RCON_FAILURES_STORAGE: usize = 32;
/// Failure times kept per entry (MAX_RCON_FAILURES).
const MAX_RCON_FAILURES: usize = 20;
/// Entries of the rcon user list (MAX_RCON_USERS).
const MAX_RCON_USERS: usize = 128;
/// The redirect buffer is MAX_ROUTEABLE_PACKET bytes, less the terminator.
const REDIRECT_MAX: usize = 1399;
const HEADER: [u8; 4] = [0xff; 4];
/// The answer to a ping. A server that gets one only prints it.
const A2A_ACK: u8 = b'j';
/// A2A_PRINT, the connectionless reply that carries redirected text.
const A2A_PRINT: u8 = b'l';

/// Rcon datagrams the net thread may have queued for the sim thread. More are dropped, as a
/// full socket buffer drops them.
pub const RCON_QUEUE: usize = 64;

/// One rcon datagram the net thread passed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RconRequest {
    pub from: SocketAddrV4,
    /// The datagram after its four-byte header. Its first word is `rcon`, or one that
    /// `prints` takes.
    pub body: Vec<u8>,
    /// SV_CheckChallenge's answer for the challenge the packet carries.
    pub challenge_ok: bool,
    /// How many `connect` datagrams the net thread queued before this one (`Lobby::queued`).
    pub connects: u64,
}

/// Review-8 probes: a cfg larger than the command buffer makes Cmd_Exec_f run Cbuf_Execute inside
/// the exec command, so Console::execute and execute_string nest. Every Con_Printf still prints
/// exactly once.
#[cfg(test)]
mod exec_output_tests {
    use super::*;
    use crate::fs::GameFs;
    use crate::server_log::ConsoleCapture;

    fn big_cfg_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tinyhlds-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut text = String::new();
        for i in 0..240 {
            text.push_str(&format!(
                "// padding line {i:04} to make this cfg larger than the 16 KB command buffer\n"
            ));
        }
        text.push_str("echo bigline\nsv_gravity 555\nsv_gravity\n");
        assert!(text.len() > crate::cmd::MAX_CMD_BUFFER);
        std::fs::write(dir.join("big.cfg"), text).unwrap();
        dir
    }

    fn count(lines: &[String], needle: &str) -> usize {
        lines.iter().filter(|l| l.contains(needle)).count()
    }

    /// rcon `exec big.cfg`: the original console shows `bigline ` and the log line once
    #[test]
    fn rcon_big_exec_prints_each_line_once() {
        let dir = big_cfg_dir("rcon");
        let files = GameFs::new(vec![dir.clone()]);
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("rcon_password"), "pw");
        cvars.set_string(CvarRef::Name("developer"), "1");
        let lines = ConsoleCapture::default();
        lines.install(&mut cvars, dir.clone());
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let mut text = String::new();
        let sink = lines.sink();
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(&files),
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: SocketAddrV4::new(std::net::Ipv4Addr::new(192, 0, 2, 5), 27005),
            body: b"rcon 1 pw exec big.cfg".to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        rcon.run(&req, 1.0, &mut env, &mut console, &sink, &mut out);
        let got = lines.lines();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(count(&got, "bigline"), 1, "{got:?}");
        assert_eq!(
            count(&got, "\"sv_gravity\" changed to \"555\""),
            1,
            "{got:?}"
        );
    }

    /// Stdin `echo before; exec big.cfg`: the original console shows `before `, `bigline ` and the
    /// echo once each. signon.rs prints take_output().
    #[test]
    fn local_big_exec_keeps_earlier_output_and_prints_once() {
        let dir = big_cfg_dir("local");
        let files = GameFs::new(vec![dir.clone()]);
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("developer"), "1");
        let mut console = Console::new();
        let mut text = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(&files),
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, b"echo before; exec big.cfg\n");
        console.execute(&mut env);
        let shown: Vec<(Level, String)> = console
            .take_output()
            .into_iter()
            .flat_map(|o| {
                o.text
                    .lines()
                    .map(|l| (o.level, l.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        let lines: Vec<String> = shown.iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(count(&lines, "before"), 1, "{shown:?}");
        assert_eq!(count(&lines, "bigline"), 1, "{shown:?}");
        let echo: Vec<_> = shown
            .iter()
            .filter(|(_, l)| l.contains("changed to"))
            .collect();
        assert_eq!(echo.len(), 1, "{shown:?}");
        assert_eq!(echo[0].0, Level::Redirected, "{shown:?}");
    }
}

/// The result of SV_Rcon_Validate that decides the reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Success,
    BadPassword,
    BadChallenge,
    Banning,
    NoSetPassword,
    NoPrivilege,
}

/// One entry of g_rgRconFailures.
#[derive(Debug, Clone, PartialEq)]
struct Failure {
    adr: SocketAddrV4,
    shouldreject: bool,
    last_update: f32,
    num_failures: usize,
    failure_times: [f32; MAX_RCON_FAILURES],
}

/// g_rgRconFailures and rconusers. The entries in use come first, as the C arrays fill.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RconLists {
    failures: Vec<Failure>,
    users: Vec<IpFilter>,
}

impl RconLists {
    /// True when `adr` has been banned for rcon guessing.
    fn check_failure(&self, adr: SocketAddrV4) -> bool {
        self.failures
            .iter()
            .any(|r| crate::net::compare_socket_adr(r.adr, adr) && r.shouldreject)
    }

    /// An empty list lets every address in.
    fn allowed(&self, ip: [u8; 4]) -> bool {
        self.users.is_empty()
            || self
                .users
                .iter()
                .rev()
                .any(|f| f.compare == [0xff; 4] || f.matches(ip))
    }
}

/// The rcon state the sim thread keeps between requests: the tokens of the request, and the
/// lists for a run without a server view.
#[derive(Debug, Default)]
pub struct Rcon {
    args: Args,
    tok: Vec<u8>,
    own: SharedFilters,
}

impl Rcon {
    /// Validates `req` and sends an error reply, or returns the authenticated command text.
    ///
    /// This is separate from [`Self::run_authorized`] so the server can authenticate a packet
    /// before it builds the console's map snapshot. `realtime` is seconds since start.
    pub fn authenticate(
        &mut self,
        req: &RconRequest,
        realtime: f64,
        env: &mut Env,
        console: &mut Console,
        log: &Sink,
        out: &mut Vec<Outgoing>,
    ) -> Option<Vec<u8>> {
        match self.check(req, realtime, env, console, log, out) {
            Checked::Command(command) => Some(command),
            Checked::Silent => None,
            Checked::Reply => {
                if env.cvars.float(CvarRef::Name("sv_rcon_condebug")) > 0.0 {
                    send_lines(log, Level::Redirected, env.out);
                }
                Self::reply(req.from, &std::mem::take(env.out), out);
                None
            }
        }
    }

    /// `authenticate` without the reply: the text of a refusal stays in `env.out`, for a
    /// caller that runs the Con_Printf chain on it. `out` gets the challenge rejection only.
    pub(crate) fn check(
        &mut self,
        req: &RconRequest,
        realtime: f64,
        env: &mut Env,
        console: &mut Console,
        log: &Sink,
        out: &mut Vec<Outgoing>,
    ) -> Checked {
        let body = req.body.as_slice();
        self.args.tokenize(read_string_line(body));
        let filters = env
            .sv
            .as_ref()
            .map_or_else(|| Arc::clone(&self.own), |sv| Arc::clone(&sv.filters));
        let outcome = self.validate(req, realtime, &filters, env, console, log);
        // SV_RejectConnection clears the packet, so SV_Rcon finds it empty and says no more.
        if outcome == Outcome::BadChallenge {
            let data = no_challenge();
            out.push(Outgoing { to: req.from, data });
            return Checked::Silent;
        }
        // The original checks the length after validating, so a long packet still counts.
        if body.is_empty() || body.len() >= RCON_BUF {
            return Checked::Silent;
        }
        // rcon_buff is read as a C string from here on.
        let buff = &body[..body.iter().position(|&c| c == 0).unwrap_or(body.len())];
        let tag = if outcome == Outcome::Success {
            "Rcon"
        } else {
            "Bad Rcon"
        };
        // Logged before the redirect starts, so the echo goes to the console, not to the reply.
        if env.cvars.float(CvarRef::Name("sv_rcon_condebug")) > 0.0 {
            let text = gs_proto::text::decode(buff);
            con_print(env, log, &format!("{tag} from {}:\n{text}", req.from));
            // Bytes, so rcon text that is not UTF-8 is logged as it came.
            let mut line = Vec::with_capacity(buff.len() + 48);
            line.extend_from_slice(&tag.raw());
            line.extend_from_slice(b": \"");
            line.extend_from_slice(buff);
            line.extend_from_slice(&format!("\" from \"{}\"\n", req.from).raw());
            env.cvars.log_line(&line);
        }

        env.out.clear();
        match outcome {
            Outcome::Success => {
                // Three COM_Parse calls step over `rcon`, the challenge and the password.
                let (mut at, mut quotes) = (Some(0), false);
                for _ in 0..3 {
                    at = at.and_then(|i| com_parse(buff, i, &mut quotes, &mut self.tok));
                }
                match at {
                    Some(i) => {
                        let rest = &buff[i..][..(buff.len() - i).min(REMAINING_MAX)];
                        return Checked::Command(rest.to_vec());
                    }
                    None => env.out.push_str("Empty rcon\n"),
                }
            }
            Outcome::BadPassword | Outcome::Banning => env.out.push_str("Bad rcon_password.\n"),
            Outcome::NoPrivilege => env.out.push_str("Bad rcon_password.\nNo privilege.\n"),
            Outcome::NoSetPassword => {
                env.out
                    .push_str("Bad rcon_password.\nNo password set for this server.\n");
            }
            Outcome::BadChallenge => {}
        }
        Checked::Reply
    }

    /// Runs command text that [`Self::authenticate`] already accepted and returns its reply.
    pub fn run_authorized(
        &mut self,
        req: &RconRequest,
        command: &[u8],
        env: &mut Env,
        console: &mut Console,
        _log: &Sink,
        out: &mut Vec<Outgoing>,
    ) {
        Self::execute(command, env, console);
        Self::reply(req.from, &std::mem::take(env.out), out);
    }

    /// `run_authorized` without the reply, whose text is left in `env.out`.
    pub(crate) fn execute(command: &[u8], env: &mut Env, console: &mut Console) {
        env.out.clear();
        let condebug = env.cvars.float(CvarRef::Name("sv_rcon_condebug")) > 0.0;
        let nested = env.cvars.log_mut().begin_packet_redirect(env.out, condebug);
        console.execute_string(env, command);
        env.cvars.log_mut().end_redirect(env.out, nested);
    }

    /// Validates `req`, runs the command, and returns the reply datagrams in `out`.
    /// `realtime` is seconds since start. This keeps the standalone rcon API as one call.
    pub fn run(
        &mut self,
        req: &RconRequest,
        realtime: f64,
        env: &mut Env,
        console: &mut Console,
        log: &Sink,
        out: &mut Vec<Outgoing>,
    ) {
        if let Some(command) = self.authenticate(req, realtime, env, console, log, out) {
            self.run_authorized(req, &command, env, console, log, out);
        }
    }

    /// Sends the accumulated RD_PACKET text.
    pub(crate) fn reply(to: SocketAddrV4, text: &str, out: &mut Vec<Outgoing>) {
        // The output keeps no Con_Printf boundaries, so each line stands for one call.
        let mut redirect = Redirect::begin(to);
        for line in text.split_inclusive('\n') {
            redirect.print(&line.raw(), out);
        }
        redirect.end(out);
    }

    /// The console line of a packet that `prints` takes: an A2A_ACK with `developer`, a log line
    /// with sv_logrelay. False for an rcon packet.
    pub fn print_packet(&mut self, req: &RconRequest, cvars: &Cvars, log: &Sink) -> bool {
        let line = read_string_line(&req.body);
        self.args.tokenize(line);
        if !prints(&self.args) {
            return false;
        }
        if self.args.argv(0) == [A2A_ACK] {
            // Con_NetPrintf is Con_DPrintf with the fixes.
            if cvars.float(CvarRef::Name("developer")) != 0.0 {
                log(
                    Level::Info,
                    &format!(
                        "A2A_ACK from {}",
                        crate::net::socket_adr_to_string(req.from)
                    ),
                );
            }
        } else if cvars.float(CvarRef::Name("sv_logrelay")) != 0.0 && line.len() > 4 {
            log(Level::Info, &gs_proto::text::decode(&line[4..]));
        }
        true
    }

    /// The order of its checks is kept. Cmd_Argv holds the first line of the packet.
    fn validate(
        &mut self,
        req: &RconRequest,
        realtime: f64,
        filters: &SharedFilters,
        env: &mut Env,
        console: &mut Console,
        log: &Sink,
    ) -> Outcome {
        if self.args.argc() < 3 {
            return Outcome::BadPassword;
        }
        let password = env.cvars.string(CvarRef::Name("rcon_password")).to_string();
        if password.is_empty() {
            return Outcome::NoSetPassword;
        }
        if env.cvars.float(CvarRef::Name("sv_rcon_banpenalty")) < 0.0 {
            env.cvars
                .set_float(CvarRef::Name("sv_rcon_banpenalty"), 0.0);
        }
        let ip = req.from.ip().octets();
        let mut lists = ipfilter::lock(filters);
        if lists.rcon.check_failure(req.from) {
            drop(lists);
            con_print(
                env,
                log,
                &format!(
                    "Banning {} for rcon hacking attempts",
                    crate::net::socket_adr_to_string(req.from)
                ),
            );
            ban(req.from, env, console);
            return Outcome::Banning;
        }
        if !req.challenge_ok {
            return Outcome::BadChallenge;
        }
        if self.args.argv(2) != password.raw() {
            add_failed(&mut lists.rcon, req.from, realtime, env, log);
            return Outcome::BadPassword;
        }
        if !lists.rcon.allowed(ip) {
            drop(lists);
            con_print(
                env,
                log,
                &format!(
                    "Banning {} for rcon attempts without privileged",
                    crate::net::socket_adr_to_string(req.from)
                ),
            );
            ban(req.from, env, console);
            return Outcome::NoPrivilege;
        }
        Outcome::Success
    }
}

/// True for a packet that SV_ConnectionlessPacket only prints: an A2A_ACK, or `log` with
/// another server's log line. `args` holds the tokens of its first line.
pub fn prints(args: &Args) -> bool {
    args.argv(0) == [A2A_ACK] || args.argv(0).eq_ignore_ascii_case(b"log")
}

/// Con_Printf outside a redirect: it waits with the other texts when the chain has a handler.
fn con_print(env: &mut Env, log: &Sink, text: &str) {
    if env.cvars.log().holding() {
        env.cvars.log_mut().print(&format!("{text}\n"));
    } else {
        log(Level::Info, text);
    }
}

/// The `addip` that SV_Rcon_Validate queues for `adr`, for sv_rcon_banpenalty minutes.
fn ban(adr: SocketAddrV4, env: &mut Env, console: &mut Console) {
    let penalty = env.cvars.float(CvarRef::Name("sv_rcon_banpenalty")) as i32;
    let line = format!("addip {penalty} {}\n", adr.ip());
    console.add_text(env, &line.raw());
}

/// Clamps the sv_rcon_* cvars as the original does, records the failure, and bans `adr` once
/// `sv_rcon_minfailures` fall within `sv_rcon_minfailuretime`.
fn add_failed(lists: &mut RconLists, adr: SocketAddrV4, realtime: f64, env: &mut Env, log: &Sink) {
    let limit = MAX_RCON_FAILURES as f32;
    let min = clamp_cvar(env, "sv_rcon_minfailures", 1.0, limit);
    let max = clamp_cvar(env, "sv_rcon_maxfailures", 1.0, limit);
    // A `nan` passes the range checks and the one at 3559, and then 3577 writes past failure_times.
    // Here it counts as the most the array holds.
    let max = if max.is_nan() { limit } else { max };
    let (min, max) = if max < min {
        env.cvars
            .set_float(CvarRef::Name("sv_rcon_maxfailures"), min);
        env.cvars
            .set_float(CvarRef::Name("sv_rcon_minfailures"), max);
        (max, min)
    } else {
        (min, max)
    };
    let window = env.cvars.float(CvarRef::Name("sv_rcon_minfailuretime"));
    let window = if window < 1.0 {
        env.cvars
            .set_float(CvarRef::Name("sv_rcon_minfailuretime"), 1.0);
        1.0
    } else {
        window
    };

    // The entry for `adr`, else a free one, else the one updated longest ago.
    let mut found = None;
    let mut best = 0;
    let mut best_update = -99_999.0_f32;
    for (i, r) in lists.failures.iter().enumerate() {
        if crate::net::compare_socket_adr(r.adr, adr) {
            found = Some(i);
            break;
        }
        let since = (realtime - f64::from(r.last_update)) as f32;
        if since >= best_update {
            best = i;
            best_update = since;
        }
    }
    let idx = match found {
        Some(i) if lists.failures[i].shouldreject => return,
        Some(i) => i,
        None => {
            let fresh = Failure {
                adr,
                shouldreject: false,
                last_update: 0.0,
                num_failures: 0,
                failure_times: [0.0; MAX_RCON_FAILURES],
            };
            if lists.failures.len() < MAX_RCON_FAILURES_STORAGE {
                lists.failures.push(fresh);
                lists.failures.len() - 1
            } else {
                // A reused entry keeps its old times; only the count starts again.
                let r = &mut lists.failures[best];
                *r = Failure {
                    failure_times: r.failure_times,
                    ..fresh
                };
                best
            }
        }
    };

    let r = &mut lists.failures[idx];
    r.last_update = realtime as f32;
    if r.num_failures as f32 >= max {
        let mut i = 0;
        while (i as f32) < max - 1.0 {
            r.failure_times[i] = r.failure_times[i + 1];
            i += 1;
        }
        r.num_failures = (max - 1.0) as usize;
    }
    r.failure_times[r.num_failures] = realtime as f32;
    r.num_failures += 1;
    let failed = r.failure_times[..r.num_failures]
        .iter()
        .filter(|&&t| realtime - f64::from(t) <= f64::from(window))
        .count();
    if failed as f32 >= min {
        con_print(
            env,
            log,
            &format!(
                "User {} will be banned for rcon hacking",
                crate::net::socket_adr_to_string(r.adr)
            ),
        );
        r.shouldreject = true;
    }
}

/// Clamps a float cvar to [lo, hi], writing the clamped value back as the original does.
fn clamp_cvar(env: &mut Env, name: &str, lo: f32, hi: f32) -> f32 {
    let v = env.cvars.float(CvarRef::Name(name));
    let clamped = v.clamp(lo, hi);
    if v < lo || v > hi {
        env.cvars.set_float(CvarRef::Name(name), clamped);
    }
    clamped
}

/// What `Rcon::check` found.
pub(crate) enum Checked {
    Command(Vec<u8>),
    /// A refusal, whose text is in `env.out`.
    Reply,
    Silent,
}

/// The output of rcon, sent in `A2A_PRINT` datagrams.
struct Redirect {
    to: SocketAddrV4,
    buf: Vec<u8>,
}

impl Redirect {
    fn begin(to: SocketAddrV4) -> Self {
        Self {
            to,
            buf: Vec::new(),
        }
    }

    /// Follows the redirected Con_Printf: flush first when the text would not fit, then strncat
    /// keeps what fits of it.
    fn print(&mut self, text: &[u8], out: &mut Vec<Outgoing>) {
        if self.buf.len() + text.len() > REDIRECT_MAX {
            self.flush(out);
        }
        let take = text.len().min(REDIRECT_MAX - self.buf.len());
        self.buf.extend_from_slice(&text[..take]);
    }

    /// for RD_PACKET. Sends even an empty buffer, as the original does.
    fn flush(&mut self, out: &mut Vec<Outgoing>) {
        let mut data = Vec::with_capacity(self.buf.len() + 7);
        data.extend_from_slice(&HEADER);
        data.push(A2A_PRINT);
        data.extend_from_slice(&self.buf);
        data.push(0); // the NUL MSG_WriteString adds
        data.push(0); // MSG_WriteByte(0)
        out.push(Outgoing { to: self.to, data });
        self.buf.clear();
    }

    fn end(mut self, out: &mut Vec<Outgoing>) {
        self.flush(out);
    }
}

/// The challenge of an rcon packet: atoi of Cmd_Argv(1) when Cmd_Argv(0) of its first line
/// is `rcon` (SV_ConnectionlessPacket), else None. `args` holds the tokens of that line.
pub fn rcon_challenge(args: &Args) -> Option<i32> {
    (args.argv(0) == b"rcon").then(|| atoi(args.argv(1)))
}

/// The rcon lists of the server, for the commands. None without a server view.
fn lists<'a>(env: &'a Env) -> Option<std::sync::MutexGuard<'a, ipfilter::IpFilters>> {
    env.sv.as_deref().map(|sv| ipfilter::lock(&sv.filters))
}

pub fn reset(env: &mut Env, _args: &Args) {
    if let Some(mut l) = lists(env) {
        l.rcon.failures.clear();
    }
}

pub fn add_user(env: &mut Env, args: &Args) {
    if args.argc() != 2 {
        env.out.push_str(
            "Usage: rcon_adduser <ipaddress/CIDR>\nipaddress A.B.C.D/24 is equivalent to A.B.C.0 and A.B.C\n",
        );
        return;
    }
    let filter = match string_to_filter(&gs_proto::text::decode(args.argv(1))) {
        Ok(f) => f,
        Err(msg) => {
            env.out.push_str(&msg);
            env.out
                .push_str("Invalid IP address!\nUsage: rcon_adduser <ipaddress>\n");
            return;
        }
    };
    let Some(mut l) = lists(env) else {
        return;
    };
    let users = &mut l.rcon.users;
    if let Some(u) = users
        .iter_mut()
        .find(|u| u.mask == filter.mask && u.compare == filter.compare)
    {
        u.cidr = filter.cidr;
        return;
    }
    if users.len() >= MAX_RCON_USERS {
        drop(l);
        env.out.push_str("IP rcon users is full\n");
        return;
    }
    users.push(filter);
}

/// With a third argument every entry the address includes goes.
pub fn del_user(env: &mut Env, args: &Args) {
    let argc = args.argc();
    if argc != 2 && argc != 3 {
        env.out.push_str(
            "Usage: rcon_deluser <ipaddress> {removeAll}\nremoveip <ipaddress/CIDR> {removeAll}\nUse removeAll to delete all Rcon ip users which ipaddress or ipaddress/CIDR includes\n",
        );
        return;
    }
    let f = match string_to_filter(&gs_proto::text::decode(args.argv(1))) {
        Ok(f) => f,
        Err(msg) => {
            env.out.push_str(&msg);
            env.out.push_str(
                "Invalid IP address\nUsage: rcon_deluser <ipaddress> {removeAll}\n       rcon_deluser <ipaddress/CIDR> {removeAll}\nUse removeAll to delete all Rcon ip users which ipaddress or ipaddress/CIDR includes\n",
            );
            return;
        }
    };
    let Some(mut l) = lists(env) else {
        return;
    };
    let users = &mut l.rcon.users;
    let before = users.len();
    if argc == 2 {
        if let Some(i) = users
            .iter()
            .position(|u| u.mask == f.mask && u.compare == f.compare)
        {
            users.remove(i);
        }
    } else {
        users.retain(|u| !f.includes(u));
    }
    let found = users.len() != before;
    drop(l);
    if found {
        env.out.push_str("Rcon user IP removed.\n");
    } else {
        let _ = writeln!(
            env.out,
            "rcon_deluser: couldn't find {}.",
            gs_proto::text::decode(args.argv(1))
        );
    }
}

/// With no argument the list is in the old fixed-width form, which leaves out the CIDR
/// entries; with one, in the new form, filtered when the argument is an address.
pub fn users(env: &mut Env, args: &Args) {
    let Some(l) = lists(env) else {
        return;
    };
    let users = l.rcon.users.clone();
    drop(l);
    if users.is_empty() {
        env.out.push_str("Rcon user IP list: empty\n");
        return;
    }
    let is_new = args.argc() == 2;
    let search = is_new && args.argv(1).first().is_some_and(u8::is_ascii_digit);
    let mut filter = None;
    if search {
        let text = gs_proto::text::decode(args.argv(1));
        match string_to_filter(&text) {
            Ok(f) => filter = Some(f),
            Err(msg) => {
                env.out.push_str(&msg);
                return;
            }
        }
        let _ = writeln!(env.out, "Rcon user IP list for {text}:");
    } else {
        env.out.push_str("Rcon user IP list:\n");
    }
    for u in &users {
        if is_new {
            if filter.as_ref().is_none_or(|f| f.includes(u)) {
                let _ = writeln!(env.out, "{u:<18}");
            }
        } else if u.cidr.is_none() {
            let [a, b, c, d] = u.compare;
            let _ = writeln!(env.out, "{a:3}.{b:3}.{c:3}.{d:3}");
        }
    }
}

/// Review-9 probes: the level and the sv_rcon_condebug choice of direct command text (`cvarlist`)
/// under each redirect.
#[cfg(test)]
mod direct_text_tests {
    use super::*;
    use crate::server_log::LogSetup;
    use std::sync::Mutex;

    type Seen = Arc<Mutex<Vec<(Level, String)>>>;

    fn cvars_with_levels() -> (Cvars, Seen) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: std::env::temp_dir(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 8,
            con: Arc::new(move |level, line| sink.lock().unwrap().push((level, line.to_owned()))),
        });
        cvars.set_string(CvarRef::Name("rcon_password"), "pw");
        (cvars, seen)
    }

    fn rcon_cvarlist(condebug: &str) -> Vec<(Level, String)> {
        let (mut cvars, seen) = cvars_with_levels();
        cvars.set_string(CvarRef::Name("sv_rcon_condebug"), condebug);
        seen.lock().unwrap().clear();
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let mut text = String::new();
        let sink: Sink = Arc::new(|_, _| {});
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: SocketAddrV4::new(std::net::Ipv4Addr::new(192, 0, 2, 5), 27005),
            body: b"rcon 1 pw cvarlist sv_grav".to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        rcon.run(&req, 1.0, &mut env, &mut console, &sink, &mut out);
        let got = seen.lock().unwrap().clone();
        got
    }

    /// sv_rcon_condebug 0: Con_Printf under RD_PACKET goes only to outputbuf.
    #[test]
    fn rcon_direct_text_stays_off_console_without_condebug() {
        let got = rcon_cvarlist("0");
        assert!(
            !got.iter().any(|(_, line)| line.contains("CVar List")),
            "{got:?}"
        );
    }

    /// sv_rcon_condebug 1: Sys_Printf only, never Con_DebugLog.
    #[test]
    fn rcon_direct_text_is_stdout_only_with_condebug() {
        let got = rcon_cvarlist("1");
        let hit: Vec<_> = got
            .iter()
            .filter(|(_, line)| line.contains("CVar List"))
            .collect();
        assert_eq!(hit.len(), 1, "{got:?}");
        assert_eq!(hit[0].0, Level::Redirected, "{got:?}");
    }

    /// Stdin: no redirect, so Con_Printf goes to Sys_Printf and Con_DebugLog.
    #[test]
    fn local_direct_text_is_info() {
        let (mut cvars, _seen) = cvars_with_levels();
        let mut console = Console::new();
        let mut text = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, b"cvarlist sv_grav\n");
        console.execute(&mut env);
        let shown = console.take_output();
        let hit: Vec<_> = shown
            .iter()
            .filter(|output| output.text.contains("CVar List"))
            .collect();
        assert_eq!(hit.len(), 1, "{shown:?}");
        assert_eq!(hit[0].level, Level::Info, "{shown:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cvars::Cvars;
    use crate::server_log::ConsoleCapture;
    use std::net::Ipv4Addr;

    fn addr(last: u8) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, last), 27005)
    }

    #[test]
    fn the_challenge_comes_from_the_first_line() {
        let mut args = Args::default();
        let mut challenge = |body: &[u8]| {
            args.tokenize(read_string_line(body));
            rcon_challenge(&args)
        };
        assert_eq!(challenge(b"rcon 42 \"pw x\" sv_gravity 800\n"), Some(42));
        assert_eq!(challenge(b"rcon\n42 pw"), Some(0));
        assert_eq!(challenge(b"rconx 1"), None);
        assert_eq!(atoi(b"  -7x"), -7);
    }

    #[test]
    fn redirect_sends_each_buffer_as_one_print_packet() {
        let mut r = Redirect::begin(addr(1));
        let mut out = Vec::new();
        let chunk = [b'a'; 1000];
        r.print(&chunk, &mut out);
        r.print(&chunk, &mut out);
        r.print(&chunk, &mut out);
        r.flush(&mut out);
        let payloads: Vec<usize> = out.iter().map(|o| o.data.len() - 7).collect();
        assert_eq!(payloads, vec![1000, 1000, 1000]);
        for o in &out {
            assert_eq!(&o.data[..5], &[0xff, 0xff, 0xff, 0xff, b'l']);
            assert_eq!(&o.data[o.data.len() - 2..], &[0, 0]);
            assert_eq!(o.to, addr(1));
        }
    }

    /// The failures of one address ban it, and no other, once sv_rcon_minfailures fall
    /// within the window.
    #[test]
    fn a_ban_follows_minfailures_within_the_window() {
        let mut cvars = with_password();
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        for i in 0..6 {
            assert!(!contains(console.pending(), b"addip"), "{i} failures");
            let now = 10.0 + f64::from(i);
            let got = ask(&mut rcon, &mut cvars, &mut console, b"rcon 1 no", now);
            assert_eq!(got, b"Bad rcon_password.\n");
        }
        assert!(contains(console.pending(), b"addip 0 192.0.2.5\n"));
        let lists = ipfilter::lock(&rcon.own);
        assert!(lists.rcon.check_failure(addr(5)));
        assert!(!lists.rcon.check_failure(addr(6)));
    }

    /// Runs one rcon request against `cvars` and returns the printed text of the replies.
    fn ask(
        rcon: &mut Rcon,
        cvars: &mut Cvars,
        console: &mut Console,
        body: &[u8],
        now: f64,
    ) -> Vec<u8> {
        let mut text = String::new();
        let sink: Sink = std::sync::Arc::new(|_, _| {});
        let mut env = Env {
            cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: addr(5),
            body: body.to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        rcon.run(&req, now, &mut env, console, &sink, &mut out);
        out.iter()
            .flat_map(|o| o.data[5..o.data.len() - 2].to_vec())
            .collect()
    }

    /// Con_DPrintf writes to stdout, not the rcon redirect, so a server-cvar change reaches the
    /// console even with sv_rcon_condebug off.
    #[test]
    fn developer_echo_stays_out_of_the_rcon_reply() {
        let mut cvars = with_password();
        let lines = ConsoleCapture::default();
        lines.install(&mut cvars, std::path::PathBuf::new());
        cvars.set_string(CvarRef::Name("developer"), "1");
        cvars.set_string(CvarRef::Name("sv_rcon_condebug"), "0");
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let got = ask(
            &mut rcon,
            &mut cvars,
            &mut console,
            b"rcon 1 pw sv_gravity 123",
            1.0,
        );
        assert_eq!(got, b"");
        assert_eq!(lines.lines(), ["\"sv_gravity\" changed to \"123\""]);
    }

    /// REVIEW5 probe: with rcon console debugging on, Con_Printf reaches stdout before the
    /// Cvar_DirectSet Con_DPrintf echo.
    #[test]
    fn rcon_condebug_console_order() {
        let mut cvars = with_password();
        let lines = ConsoleCapture::default();
        lines.install(&mut cvars, std::path::PathBuf::new());
        let mut console = Console::new();
        {
            let mut out = String::new();
            let mut env = Env {
                cvars: &mut cvars,
                files: None,
                out: &mut out,
                sv: None,
                meta: None,
                game: None,
                engine_hooks: None,
            };
            console.add_text(
                &mut env,
                b"mp_logfile 0\nlog on\ndeveloper 1\nsv_rcon_condebug 1\n",
            );
            console.execute(&mut env);
        }
        lines.clear();
        let mut text = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: addr(5),
            body: b"rcon 1 pw sv_gravity 123".to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        let mut rcon = Rcon::default();
        let log = lines.sink();
        rcon.run(&req, 1.0, &mut env, &mut console, &log, &mut out);
        let got = lines.lines();
        let log = got
            .iter()
            .position(|line| line.contains("Server cvar \"sv_gravity\" = \"123\""));
        let echo = got
            .iter()
            .position(|line| line == "\"sv_gravity\" changed to \"123\"");
        assert!(log.is_some() && echo.is_some(), "{got:?}");
        assert!(log < echo, "original prints the log line first: {got:?}");
    }

    /// SV_Rcon makes one pre-redirect Con_Printf record. With the binary's println sink, its
    /// printed bytes equal `Con_Printf("Rcon from %s:\n%s\n")` for either packet-body ending.
    #[test]
    fn rcon_console_audit_ends_the_packet_text_with_a_newline() {
        for body in [
            &b"rcon 1 pw sv_gravity 321\n"[..],
            &b"rcon 1 pw sv_gravity 321"[..],
        ] {
            let (_, lines) = console_of(body);
            let audit = lines
                .iter()
                .find(|line| line.starts_with("Rcon from"))
                .unwrap();
            let stdout = format!("{audit}\n");
            let cpp = format!(
                "Rcon from 192.0.2.5:27005:\n{}\n",
                String::from_utf8_lossy(body)
            );
            assert_eq!(stdout, cpp, "body {:?}", String::from_utf8_lossy(body));
        }
    }

    /// With the default sv_rcon_condebug 1, Con_Printf_internal Sys_Printfs redirected output,
    /// including Cvar_Command replies and SV_Rcon errors.
    fn console_of(body: &[u8]) -> (Vec<u8>, Vec<String>) {
        let mut cvars = with_password();
        let lines = ConsoleCapture::default();
        lines.install(&mut cvars, std::path::PathBuf::new());
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let mut text = String::new();
        let sink = lines.sink();
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: addr(5),
            body: body.to_vec(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        rcon.run(&req, 1.0, &mut env, &mut console, &sink, &mut out);
        let reply = out.iter().flat_map(|o| o.data.clone()).collect();
        (reply, lines.lines())
    }

    #[test]
    fn query_reply_reaches_the_console() {
        let (reply, lines) = console_of(b"rcon 1 pw sv_gravity");
        assert!(String::from_utf8_lossy(&reply).contains("\"sv_gravity\" is \"800\""));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("\"sv_gravity\" is \"800\"")),
            "{lines:?}"
        );
    }

    #[test]
    fn echo_reply_reaches_the_console() {
        let (reply, lines) = console_of(b"rcon 1 pw echo hello");
        assert!(String::from_utf8_lossy(&reply).contains("hello"));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("hello") && !l.contains("rcon")),
            "{lines:?}"
        );
    }

    #[test]
    fn bad_password_reaches_the_console() {
        let (reply, lines) = console_of(b"rcon 1 nope sv_gravity");
        assert!(String::from_utf8_lossy(&reply).contains("Bad rcon_password."));
        assert!(lines.iter().any(|l| l == "Bad rcon_password."), "{lines:?}");
    }

    /// SV_Rcon emits one Con_Printf("Rcon from %s:\n%s\n"). The binary appends one newline per sink
    /// record, so those bytes must equal the original bytes.
    #[test]
    fn stdout_bytes() {
        for body in [
            &b"rcon 1 pw sv_gravity 321\n"[..],
            &b"rcon 1 pw sv_gravity 321"[..],
        ] {
            let (_, lines) = console_of(body);
            let audit = lines.iter().find(|l| l.starts_with("Rcon from")).unwrap();
            let stdout = format!("{audit}\n");
            let cpp = format!(
                "Rcon from 192.0.2.5:27005:\n{}\n",
                String::from_utf8_lossy(body)
            );
            assert_eq!(stdout, cpp, "body {:?}", String::from_utf8_lossy(body));
        }
    }

    /// A `nan` passes the range checks, so the cvars keep it and no address is banned. The original
    /// then writes past failure_times, tinyhlds does not.
    #[test]
    fn a_maxfailures_that_is_not_a_number_keeps_the_failure_times_in_bounds() {
        let mut cvars = with_password();
        for name in ["sv_rcon_minfailures", "sv_rcon_maxfailures"] {
            cvars.set_string(CvarRef::Name(name), "nan");
        }
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        for i in 0..=MAX_RCON_FAILURES {
            let now = 10.0 + i as f64;
            let got = ask(&mut rcon, &mut cvars, &mut console, b"rcon 1 no", now);
            assert_eq!(got, b"Bad rcon_password.\n");
        }
        let lists = ipfilter::lock(&rcon.own);
        assert_eq!(lists.rcon.failures[0].num_failures, MAX_RCON_FAILURES);
        assert_eq!(cvars.string(CvarRef::Name("sv_rcon_maxfailures")), "nan");
    }

    fn with_password() -> Cvars {
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("rcon_password"), "pw");
        cvars
    }

    /// Host_Tell_f forwards a console-originated line to the nonexistent dedicated client, so
    /// the rcon redirect receives Cmd_ForwardToServerInternal's exact refusal.
    #[test]
    fn rcon_tell_is_refused_as_a_dedicated_console_command() {
        let mut cvars = with_password();
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        assert_eq!(
            ask(
                &mut rcon,
                &mut cvars,
                &mut console,
                b"rcon 1 pw tell bob hello",
                1.0,
            ),
            b"Can't \"tell\", not connected\n"
        );
    }

    /// Cmd_Argv reads the first line alone (MSG_ReadStringLine), so a password on the second
    /// line is not there.
    #[test]
    fn the_password_must_be_on_the_first_line() {
        let mut cvars = with_password();
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let got = ask(
            &mut rcon,
            &mut cvars,
            &mut console,
            b"rcon 1\npw echo hi",
            1.0,
        );
        assert_eq!(got, b"Bad rcon_password.\n");
    }

    /// The `%s` of the console verdict and the command both stop at the first NUL of rcon_buff.
    #[test]
    fn the_command_stops_at_a_nul() {
        let mut cvars = with_password();
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        let got = ask(
            &mut rcon,
            &mut cvars,
            &mut console,
            b"rcon 1 pw echo hi\0there",
            1.0,
        );
        assert_eq!(got, b"hi \n");
    }

    /// The engine-fix shift of SV_AddFailedRcon keeps sv_rcon_maxfailures - 1 of the oldest times
    /// when the cvar went down, so the newer failures no longer count.
    #[test]
    fn a_lowered_maxfailures_keeps_the_oldest_times() {
        let mut cvars = with_password();
        cvars.set_float(CvarRef::Name("sv_rcon_minfailures"), 20.0);
        cvars.set_float(CvarRef::Name("sv_rcon_maxfailures"), 20.0);
        cvars.set_float(CvarRef::Name("sv_rcon_minfailuretime"), 1.0);
        let mut console = Console::new();
        let mut rcon = Rcon::default();
        for i in 0..10 {
            ask(
                &mut rcon,
                &mut cvars,
                &mut console,
                b"rcon 1 no",
                f64::from(i) * 10.0,
            );
        }
        cvars.set_float(CvarRef::Name("sv_rcon_minfailures"), 3.0);
        cvars.set_float(CvarRef::Name("sv_rcon_maxfailures"), 3.0);
        cvars.set_float(CvarRef::Name("sv_rcon_minfailuretime"), 25.0);
        ask(&mut rcon, &mut cvars, &mut console, b"rcon 1 no", 100.0);
        ask(
            &mut rcon,
            &mut cvars,
            &mut console,
            b"rcon 1 pw echo x",
            100.0,
        );
        assert!(
            !contains(console.pending(), b"addip"),
            "banned: {:?}",
            String::from_utf8_lossy(console.pending())
        );
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    /// Con_Printf_internal flushes when the text would not fit, then strncat keeps 1399 bytes of a
    /// longer text: the rest is lost.
    #[test]
    fn redirect_keeps_1399_bytes_of_a_longer_text() {
        let mut r = Redirect::begin(addr(1));
        let mut out = Vec::new();
        r.print(&[b'b'; 3000], &mut out);
        r.flush(&mut out);
        let sizes: Vec<usize> = out.iter().map(|o| o.data.len() - 7).collect();
        assert_eq!(sizes, [0, REDIRECT_MAX]);
    }

    /// A `log` packet prints its text after `log ` when sv_logrelay is set, an A2A_ACK its
    /// sender when developer is, and neither gets a reply.
    #[test]
    fn a_log_or_ack_packet_prints_when_its_cvar_is_set() {
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&lines);
        let sink: Sink = Arc::new(move |_, l: &str| seen.lock().unwrap().push(l.to_owned()));
        let mut cvars = Cvars::engine();
        let mut rcon = Rcon::default();
        for on in [0.0, 1.0] {
            cvars.set_float(CvarRef::Name("sv_logrelay"), on);
            cvars.set_float(CvarRef::Name("developer"), on);
            for body in [&b"log L 01/01: hi\nmore"[..], b"log", b"j\0"] {
                let req = RconRequest {
                    from: addr(5),
                    body: body.to_vec(),
                    challenge_ok: false,
                    connects: 0,
                };
                assert!(rcon.print_packet(&req, &cvars, &sink));
            }
        }
        assert_eq!(
            *lines.lock().unwrap(),
            ["L 01/01: hi", "A2A_ACK from 192.0.2.5:27005"]
        );
    }
}
