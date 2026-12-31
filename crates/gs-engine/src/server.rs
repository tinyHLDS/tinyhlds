//! Starts the sim thread and the net thread, and stops them together.

use std::io;
use std::net::SocketAddrV4;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::connect::{Lobby, SlotPool, CONNECT_QUEUE};
use crate::connectionless::{Responder, ServerInfo};
use crate::cvars::Cvars;
use crate::idle::Idle;
use crate::ipfilter::SharedFilters;
use crate::log::{Level, Sink};
use crate::net::{LagCvars, Outgoing, SplitSeq};
use crate::netthread::{self, FrameWake, NetStats, ReplySender, SharedSocket, SimLinks};
use crate::rcon::RCON_QUEUE;
use crate::rng::ServerRng;
use crate::shutdown::ProgramStop;
use crate::signon::{
    ConsoleRun, FrameHost, MapLoaderFn, SignonData, SignonInfo, SignonServer, Stopped, UpdateRates,
};
use crate::spawn::GameSide;
use crate::tick::{self, Ticker};
use gs_hooks::surface::{GameDll, GameView};

/// A stopped packet worker must not let an untrusted client turn simulated replies into an
/// unbounded allocation. This covers more than one 10 ms worker poll at the busiest supported
/// tick rate without making the simulation wait for the worker.
const REPLY_QUEUE: usize = 1024;

/// Sys_InitGame's first dedicated `NET_Config(TRUE)`. It runs after the first map's deferred
/// `Started map` line but before either worker starts.
pub type StartupNetwork = Box<dyn FnOnce(&mut Cvars) -> Result<SocketAddrV4, ()> + Send>;

/// Everything the servers needs before it binds.
pub struct Config<G> {
    pub bind: SocketAddrV4,
    pub info: ServerInfo,
    /// `-sys_ticrate`, which beats the cvar.
    pub ticrate: Option<f32>,
    /// `+maxfps`, which beats both.
    pub max_fps: Option<NonZeroU32>,
    /// `-pingboost 3`.
    pub net_sleep: bool,
    /// The frame times of the launcher of HLDS, in place of the rate `sys_ticrate` asks for.
    pub hlds_timing: bool,
    /// sv_maxupdaterate, sv_minupdaterate and the tick period for the send schedule.
    pub update: UpdateRates,
    /// CPU core for the sim thread, if pinning was asked for.
    pub pin_sim: Option<usize>,
    /// Workers that build the client datagrams each tick. One builds on the sim thread.
    pub send_workers: usize,
    /// The start options of the session with Steam.
    pub steam: crate::signon::SteamStart,
    pub stats: bool,
    /// The game directory; file fragments are read from it.
    pub game_dir: PathBuf,
    /// The map and game data the sign-on burst carries.
    pub signon: SignonData,
    /// Log the client commands sign-on logs, to stderr.
    pub debug: bool,
    /// The native plugin host, pumped and ended by each tick.
    pub plugins: Option<Box<dyn FrameHost<G>>>,
    /// The command console the sim thread runs each tick, if any.
    pub console: Option<ConsoleRun>,
    /// Loads the map a level change names. None when the server cannot change level.
    pub map_loader: Option<MapLoaderFn<G>>,
    /// The client slots, shared with `map_loader`.
    pub slots: Arc<SlotPool>,
    /// The IP filter list, with what `addip` on the command line put in it.
    pub ip_filters: SharedFilters,
    /// The clock, the challenges and the rcon state from before the first map.
    pub idle: Idle,
    /// The one-slot dedicated startup transition. Later SV_SpawnServer transitions belong to
    /// the map loader, not this once-only Sys_InitGame call.
    pub startup_network: Option<StartupNetwork>,
    /// `servercfgfile` runs after the startup commands of the first map and, with one slot, after
    /// Sys_InitGame has bound the dedicated socket.
    pub startup_server_cfg: bool,
    /// The first map is that of a saved game: it starts paused.
    pub loaded_game: bool,
}

/// Sim-thread tick lateness, summarised over one window.
#[derive(Debug, Default)]
pub struct TickStats {
    pub ticks: u64,
    pub p50: Duration,
    pub p99: Duration,
    pub max: Duration,
}

impl TickStats {
    /// Sorts `lateness` in place and takes its percentiles. Empty input gives all zeros.
    pub fn from_lateness(lateness: &mut [Duration]) -> Self {
        if lateness.is_empty() {
            return Self::default();
        }
        lateness.sort_unstable();
        let at = |pct: usize| lateness[(lateness.len() * pct / 100).min(lateness.len() - 1)];
        Self {
            ticks: lateness.len() as u64,
            p50: at(50),
            p99: at(99),
            max: lateness[lateness.len() - 1],
        }
    }
}

/// Runs the server on the socket `NET_Config` may change while this map runs, until the map ends
/// or `program` does. Returns the net counters, the last tick summary and what outlives the map.
/// The game moves to the sim thread, which answers its clients with it. Messages go to `log`.
pub fn run<G: GameDll + GameView + Send + 'static>(
    sockets: SharedSocket,
    cfg: Config<G>,
    program: ProgramStop,
    game: GameSide<G>,
    log: Sink,
) -> io::Result<(NetStats, TickStats, Stopped<G>)> {
    let startup_network = cfg.startup_network;
    let startup_server_cfg = cfg.startup_server_cfg;
    let Idle {
        start,
        clock,
        challenges,
        rcon,
        host_stats,
        host_frametime,
        mut seq,
        ..
    } = cfg.idle;
    let seed = start.elapsed().as_nanos() as u64 ^ u64::from(std::process::id()) << 32;
    let max_clients = usize::from(cfg.info.max_players);
    let signon_info = SignonInfo {
        hostname: cfg.info.hostname.clone(),
        folder: cfg.info.folder.clone(),
        map: cfg.info.map.clone(),
        max_clients: cfg.info.max_players,
        spawncount: ServerRng::new(seed).next_u32() & 0x7fff_ffff,
        fs_root: cfg.game_dir,
        data: cfg.signon,
        debug: cfg.debug,
    };
    let (connect_tx, connect_rx) = mpsc::sync_channel(CONNECT_QUEUE);
    let (reply_tx, reply_rx) = netthread::reply_queue(REPLY_QUEUE);
    let (route_tx, route_rx) = mpsc::channel();
    let (rcon_tx, rcon_rx) = mpsc::sync_channel(RCON_QUEUE);
    let wake = FrameWake::new()?;
    sockets.set_wake(wake.clone());
    let ip_filters = cfg.ip_filters;
    let lag_cvars = LagCvars::shared();
    let mut lobby = Lobby::new(max_clients, connect_tx, route_rx);
    // The rules list comes from the cvar store, and the sim thread sends a new one
    // whenever an FCVAR_SERVER cvar changes (SignonServer::tick).
    let (rules_tx, rules_rx) = mpsc::channel();
    let mut info = cfg.info;
    info.rules = game.cvars.server_rules();
    // The A2S_INFO fields and the query limits come the same way.
    let (live_tx, live_rx) = mpsc::channel();
    // The sim thread counts its frames here, for the A2S bound of the responder.
    let frames = Arc::new(AtomicU64::new(0));
    // The packet worker publishes completed lag passes here. The bounded channel is only a
    // wake: the atomic frame number remains authoritative when notifications coalesce.
    let completed_frames = Arc::new(AtomicU64::new(0));
    let (frame_pass_tx, frame_pass_rx) = mpsc::sync_channel(1);
    let mut responder = Responder::new(info)
        .with_challenges(challenges)
        .with_rules_feed(rules_rx)
        .with_live_feed(live_rx)
        .with_frame_count(Arc::clone(&frames));
    let signon = SignonServer::new(signon_info, max_clients, route_tx, game)
        .with_idle(start, clock, rcon, host_stats, host_frametime)
        .with_update_rates(cfg.update)
        .with_send_workers(cfg.send_workers)
        .with_loaded_game(cfg.loaded_game)
        .with_steam_start(cfg.steam)
        .with_frame_stats(cfg.stats, Arc::clone(&log))
        .with_rules_feed(rules_tx)
        .with_live_feed(live_tx)
        .with_ticrate_option(cfg.ticrate)
        .with_max_fps(cfg.max_fps)
        .with_net_sleep(cfg.net_sleep)
        .with_hlds_timing(cfg.hlds_timing)
        .with_player_list(responder.player_list())
        .with_slots(cfg.slots)
        .with_rcon(rcon_rx)
        .with_connects(connect_rx)
        .with_challenges(challenges)
        .with_ip_filters(Arc::clone(&ip_filters));
    let signon = signon.with_lag_cvars(Arc::clone(&lag_cvars));
    let signon = match cfg.map_loader {
        Some(loader) => signon.with_map_loader(loader, Arc::clone(&log)),
        None => signon,
    };
    let signon = match cfg.plugins {
        Some(host) => signon.with_plugins(host),
        None => signon,
    };
    let mut signon = match cfg.console {
        Some(run) => signon.with_console(run),
        None => signon,
    };

    signon.run_startup();
    // A baseline error happens while SV_ActivateServer is still building this map.  There is no
    // startup console pass, sim thread, or net thread after Sys_Error.
    if signon.stop_requested() == Some(crate::svcmd::Stop::Fatal) {
        let mut stopped = signon.into_stopped();
        stopped.split_seq = Some(seq);
        return Ok((NetStats::default(), TickStats::default(), stopped));
    }
    // Host_InitializeGameDLL runs mapchangecfgfile before Sys_InitGame reaches NET_Config(TRUE).
    // That lets its ip/port settings select this first one-slot dedicated bind.
    if let Some(configure) = startup_network {
        match signon.configure_startup_network(configure) {
            Ok(bind) => responder.set_bind(bind),
            Err(()) => {
                signon.stop_fatal();
                let mut stopped = signon.into_stopped();
                stopped.split_seq = Some(seq);
                return Ok((NetStats::default(), TickStats::default(), stopped));
            }
        }
    }
    // CDedicatedServerAPI queues server.cfg early, but the first startup console pass here must
    // leave it out: Sys_InitGame has now bound it, so `status`, `ip`, and `hostport` in that file
    // cannot select or observe a pre-bind state.
    if startup_server_cfg {
        signon.run_startup_server_cfg();
    }
    // Either thread ends the map for the other one.
    let ended = Arc::new(AtomicBool::new(false));
    let sim_ended = EndsMap(Arc::clone(&ended));
    let sim_frames = Arc::clone(&frames);
    let sim_completed_frames = Arc::clone(&completed_frames);
    let sim_wake = wake.clone();
    let sim_lag_cvars = Arc::clone(&lag_cvars);
    let sim_log = Arc::clone(&log);
    let sim_sockets = sockets.clone();
    let (pin, stats) = (cfg.pin_sim, cfg.stats);
    let sim = thread::Builder::new().name("sim".into()).spawn(move || {
        if let Some(core) = pin {
            if let Err(e) = tick::pin_to_core(core) {
                sim_log(
                    Level::Error,
                    &format!("tinyhlds: sim thread not pinned to core {core}: {e}"),
                );
            }
        }
        let links = SimFrameLinks {
            frames: &sim_frames,
            wake: &sim_wake,
            completed_frames: &sim_completed_frames,
            frame_pass: &frame_pass_rx,
            lag_cvars: &sim_lag_cvars,
        };
        run_sim(
            &|| program.is_set() || sim_ended.0.load(Ordering::Relaxed),
            stats,
            signon,
            &reply_tx,
            &sim_sockets,
            &links,
            &sim_log,
        )
    })?;

    let links = SimLinks {
        replies: &reply_rx,
        rcon: &rcon_tx,
        filters: &ip_filters,
        lag: &lag_cvars,
        frames: &frames,
        wake: &wake,
        completed_frames: &completed_frames,
        frame_pass: &frame_pass_tx,
        log: &log,
    };
    let net = netthread::run_shared(
        &sockets,
        &mut responder,
        &mut lobby,
        &links,
        &mut seq,
        &ended,
        start,
    );
    ended.store(true, Ordering::Relaxed);
    let (tick_stats, stopped) = sim
        .join()
        .map_err(|_| io::Error::other("sim thread panicked"))?;
    // The players' last packets.
    send_last_replies(&sockets, &reply_rx, &mut seq, &lag_cvars, &log);
    sockets.clear_wake();
    let mut stopped = stopped;
    stopped.split_seq = Some(seq);
    Ok((net?, tick_stats, stopped))
}

/// Flushes the shutdown replies after the simulation has joined and before the map hands its
/// socket to the next idle/server state.
fn send_last_replies(
    sockets: &SharedSocket,
    replies: &netthread::ReplyReceiver,
    seq: &mut SplitSeq,
    lag_cvars: &LagCvars,
    log: &Sink,
) {
    if let Some(socket) = sockets.take_pass() {
        let (_, _, close) = netthread::send_replies(
            socket.socket(),
            replies,
            seq,
            &mut Vec::new(),
            lag_cvars.show_packets(),
            log,
        );
        if close {
            sockets.close_at_marker();
            while replies.try_recv().is_ok() {}
        }
    }
}

/// Ends the map when the sim thread does, also by a panic.
struct EndsMap(Arc<AtomicBool>);

impl Drop for EndsMap {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// The packet-thread handoff that gives lagged input the order of `SV_Frame`.
struct SimFrameLinks<'a> {
    frames: &'a AtomicU64,
    wake: &'a FrameWake,
    completed_frames: &'a AtomicU64,
    frame_pass: &'a mpsc::Receiver<u64>,
    lag_cvars: &'a LagCvars,
}

/// The lateness of the last `LATENESS_KEPT` ticks, and the count of all.
#[derive(Default)]
struct Lateness {
    last: Vec<Duration>,
    ticks: u64,
}

/// About eleven minutes at 100 ticks a second.
const LATENESS_KEPT: usize = 1 << 16;

impl Lateness {
    fn push(&mut self, late: Duration) {
        let at = self.ticks as usize % LATENESS_KEPT;
        match self.last.get_mut(at) {
            Some(slot) => *slot = late,
            None => self.last.push(late),
        }
        self.ticks += 1;
    }

    fn summary(mut self) -> TickStats {
        TickStats {
            ticks: self.ticks,
            ..TickStats::from_lateness(&mut self.last)
        }
    }
}

fn run_sim<G: GameDll + GameView>(
    stop: &impl Fn() -> bool,
    stats: bool,
    mut signon: SignonServer<G>,
    replies: &ReplySender,
    sockets: &SharedSocket,
    links: &SimFrameLinks<'_>,
    log: &Sink,
) -> (TickStats, Stopped<G>) {
    let mut ticker = Ticker::new(signon.frame_period());
    ticker.precise = signon.holds_rate();
    ticker.set_look(signon.launcher_look());
    ticker.set_net_sleep(signon.net_sleep_fps(), sockets.bell());
    let mut window = Lateness::default();
    'ticks: while let Some(late) = ticker.wait(stop) {
        window.push(late);
        let frame = links.frames.fetch_add(1, Ordering::Release).wrapping_add(1);
        // `SV_Frame` reads and applies lagged input before game code runs. Wake the worker at
        // the start of this frame and wait only while fake lag is enabled or draining.
        if links.lag_cvars.frame_paced() {
            links.wake.notify();
            if !wait_for_lag_pass(stop, frame, links) {
                break 'ticks;
            }
        }
        let mut out = Vec::new();
        // The time the wait ended, so that no two frames are closer than their period.
        signon.tick(ticker.last(), &mut out);
        ticker.set_period(signon.frame_period());
        ticker.precise = signon.holds_rate();
        ticker.set_look(signon.launcher_look());
        ticker.set_net_sleep(signon.net_sleep_fps(), sockets.bell());
        // SV_SpawnServer can request NET_Config(FALSE) from inside this tick. Its close marker
        // enters the reply FIFO after the replies made before that call, so the packet worker
        // cannot send later activation or shutdown packets through the old descriptor.
        queue_replies_and_notify(replies, out, sockets.take_close_marker(), links.wake, log);
        if signon.stop_requested().is_some() {
            break;
        }
    }
    let mut out = Vec::new();
    signon.shutdown(&mut out);
    queue_replies(replies, out, None, log);
    let summary = window.summary();
    if stats {
        signon.print_frame_stats();
        log(
            Level::Diag,
            &format!(
                "tinyhlds: sim ticks={} lateness p50={:?} p99={:?} max={:?}",
                summary.ticks, summary.p50, summary.p99, summary.max
            ),
        );
    }
    (summary, signon.into_stopped())
}

/// Waits only while fake lag needs the current frame's packet pass. A pass that completed before
/// the wait looks returns true; the ticker checks a program stop next.
fn wait_for_lag_pass(stop: &impl Fn() -> bool, frame: u64, links: &SimFrameLinks<'_>) -> bool {
    while (links
        .completed_frames
        .load(Ordering::Acquire)
        .wrapping_sub(frame) as i64)
        < 0
    {
        match links.frame_pass.recv_timeout(Duration::from_millis(10)) {
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
        if stop() {
            return false;
        }
    }
    true
}

/// Adds one frame's replies without ever blocking the simulation on the packet worker.  Once
/// the bounded handoff is full, the rest of that frame is dropped and reported once to the
/// administrator rather than silently delaying a game frame.
fn queue_replies(
    replies: &ReplySender,
    packets: impl IntoIterator<Item = Outgoing>,
    close_after: Option<usize>,
    log: &Sink,
) -> bool {
    let mut packets = packets.into_iter();
    let mut queued = false;
    let mut before_close = close_after.unwrap_or(usize::MAX);
    let mut dropped = 0;
    while before_close != 0 {
        let Some(packet) = packets.next() else {
            break;
        };
        before_close -= 1;
        match replies.try_send_packet(packet) {
            Ok(()) => queued = true,
            Err(mpsc::TrySendError::Full(_)) => {
                // A later packet must not fill a slot the packet worker happens to free: that
                // would leave a hole in this frame before its ordered close marker.
                // Packets behind the marker had no socket left to go to, so they do not count.
                dropped += 1 + packets.by_ref().take(before_close).count();
                break;
            }
            Err(mpsc::TrySendError::Disconnected(_)) => break,
        }
    }
    if close_after.is_some() {
        let _ = packets.count();
        queued |= replies.try_send_close();
    }
    if dropped != 0 {
        let noun = if dropped == 1 { "packet" } else { "packets" };
        log(
            Level::Error,
            &format!("tinyhlds: reply queue full; dropped {dropped} reply {noun}"),
        );
    }
    queued
}

/// A reply can arrive just after the worker starts its socket poll.  Only a queued reply needs
/// this descriptor wake; empty frames retain NET_QueuePacket's 10 ms poll cadence.  After a
/// receive error without a queued reply, that pause can therefore last until the ordinary 10 ms
/// poll ends.
fn queue_replies_and_notify(
    replies: &ReplySender,
    packets: impl IntoIterator<Item = Outgoing>,
    close_after: Option<usize>,
    wake: &FrameWake,
    log: &Sink,
) -> bool {
    let queued = queue_replies(replies, packets, close_after, log);
    if queued {
        wake.notify();
    }
    queued
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

    struct PacketsAfterFull {
        to: SocketAddrV4,
        next: u8,
        reached_remainder: mpsc::SyncSender<()>,
        continue_remainder: mpsc::Receiver<()>,
    }

    impl Iterator for PacketsAfterFull {
        type Item = Outgoing;

        fn next(&mut self) -> Option<Self::Item> {
            let number = self.next;
            self.next += 1;
            match number {
                0 => Some(Outgoing {
                    to: self.to,
                    data: vec![1],
                }),
                1 => {
                    self.reached_remainder
                        .send(())
                        .expect("the test is waiting for the remainder");
                    self.continue_remainder
                        .recv()
                        .expect("the test releases the remainder");
                    Some(Outgoing {
                        to: self.to,
                        data: vec![2],
                    })
                }
                _ => None,
            }
        }
    }

    #[test]
    fn percentiles_come_from_the_sorted_lateness() {
        let mut ms: Vec<Duration> = (1..=100).rev().map(Duration::from_millis).collect();
        let s = TickStats::from_lateness(&mut ms);
        assert_eq!(s.ticks, 100);
        assert_eq!(s.p50, Duration::from_millis(51));
        assert_eq!(s.p99, Duration::from_millis(100));
        assert_eq!(s.max, Duration::from_millis(100));
    }

    #[test]
    fn a_long_run_keeps_the_last_ticks_only() {
        let mut window = Lateness::default();
        window.push(Duration::from_secs(9));
        for _ in 0..LATENESS_KEPT {
            window.push(Duration::from_millis(1));
        }
        assert_eq!(window.last.len(), LATENESS_KEPT);
        let s = window.summary();
        assert_eq!(s.ticks, LATENESS_KEPT as u64 + 1);
        assert_eq!(s.max, Duration::from_millis(1));
    }

    #[test]
    fn no_ticks_gives_zeros() {
        let s = TickStats::from_lateness(&mut []);
        assert_eq!(s.ticks, 0);
        assert_eq!(s.max, Duration::ZERO);
    }

    #[test]
    fn ending_a_map_sends_its_replies_after_the_workers_join() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("server socket");
        let sockets = netthread::shared_socket(Some(server));
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("client socket");
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("reply timeout");
        let SocketAddr::V4(to) = client.local_addr().expect("client address") else {
            panic!("IPv4 client socket");
        };
        let (tx, rx) = netthread::reply_queue(1);
        tx.try_send_packet(Outgoing {
            to,
            data: b"final reply".to_vec(),
        })
        .expect("queue the shutdown reply");
        let lag = LagCvars::shared();
        let log: Sink = Arc::new(|_, _| {});
        send_last_replies(&sockets, &rx, &mut SplitSeq::default(), &lag, &log);
        let mut got = [0; 64];
        let (len, _) = client.recv_from(&mut got).expect("final reply arrives");
        assert_eq!(&got[..len], b"final reply");
    }

    #[test]
    fn stopping_after_a_deferred_close_keeps_later_replies_off_the_old_port() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("server socket");
        let address = server.local_addr().expect("server address");
        let sockets = netthread::shared_socket(Some(server));
        sockets.set_wake(FrameWake::new().expect("worker wake"));
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("client socket");
        client
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("reply timeout");
        let SocketAddr::V4(to) = client.local_addr().expect("client address") else {
            panic!("IPv4 client socket");
        };
        let (tx, rx) = netthread::reply_queue(2);
        assert!(
            sockets.defer_close_after(1),
            "running worker defers the close"
        );
        assert!(
            tx.try_send_packet(Outgoing {
                to,
                data: b"closing reply".to_vec(),
            })
            .is_ok(),
            "queue reply made before NET_Config(FALSE)"
        );
        assert_eq!(
            sockets.take_close_marker(),
            Some(1),
            "queue the close marker"
        );
        assert!(
            tx.try_send_close(),
            "the close marker has its reserved slot"
        );
        tx.try_send_packet(Outgoing {
            to,
            data: b"reply after close".to_vec(),
        })
        .expect("queue later reply");
        let lag = LagCvars::shared();
        let log: Sink = Arc::new(|_, _| {});

        // The packet worker stopped after the sim tick captured its close. A later reply has no the
        // original descriptor to use; only the earlier closing-tick reply can leave this port.
        send_last_replies(&sockets, &rx, &mut SplitSeq::default(), &lag, &log);
        let mut got = [0; 64];
        let (len, _) = client.recv_from(&mut got).expect("deferred reply arrives");
        assert_eq!(&got[..len], b"closing reply");
        assert!(
            client.recv_from(&mut got).is_err(),
            "a reply made after NET_Config(FALSE) must not use the old descriptor"
        );
        UdpSocket::bind(address).expect("deferred close releases the port after both replies");
    }

    #[test]
    fn stopping_after_a_deferred_close_sends_earlier_channel_replies_first() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("server socket");
        let address = server.local_addr().expect("server address");
        let sockets = netthread::shared_socket(Some(server));
        sockets.set_wake(FrameWake::new().expect("worker wake"));
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("client socket");
        client
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("reply timeout");
        let SocketAddr::V4(to) = client.local_addr().expect("client address") else {
            panic!("IPv4 client socket");
        };
        let (tx, rx) = netthread::reply_queue(2);
        tx.try_send_packet(Outgoing {
            to,
            data: b"channel reply".to_vec(),
        })
        .expect("queue reply made before NET_Config(FALSE)");
        assert!(
            sockets.defer_close(),
            "one-slot map asks to close after the queued reply"
        );
        assert_eq!(
            sockets.take_close_marker(),
            Some(0),
            "queue the close marker"
        );
        assert!(
            tx.try_send_close(),
            "the close marker has its reserved slot"
        );
        tx.try_send_packet(Outgoing {
            to,
            data: b"reply after close".to_vec(),
        })
        .expect("queue reply made after NET_Config(FALSE)");
        let lag = LagCvars::shared();
        let log: Sink = Arc::new(|_, _| {});

        send_last_replies(&sockets, &rx, &mut SplitSeq::default(), &lag, &log);
        let mut got = [0; 64];
        let (len, _) = client
            .recv_from(&mut got)
            .expect("channel reply arrives first");
        assert_eq!(&got[..len], b"channel reply");
        assert!(
            client.recv_from(&mut got).is_err(),
            "a reply made after NET_Config(FALSE) must not use the old descriptor"
        );
        UdpSocket::bind(address).expect("the closing descriptor is released");
    }

    #[test]
    fn stopping_during_a_lag_frame_wait_ends_the_sim_wait() {
        let completed_frames = Arc::new(AtomicU64::new(0));
        let (frame_pass, frame_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let lag_cvars = LagCvars::shared();
        let frames = AtomicU64::new(1);
        let links = SimFrameLinks {
            frames: &frames,
            wake: &wake,
            completed_frames: &completed_frames,
            frame_pass: &frame_rx,
            lag_cvars: &lag_cvars,
        };
        let stopped = Arc::new(AtomicBool::new(false));
        let setter_stop = Arc::clone(&stopped);
        let setter = std::thread::spawn(move || {
            setter_stop.store(true, Ordering::Relaxed);
        });
        assert!(
            !wait_for_lag_pass(&|| stopped.load(Ordering::Relaxed), 1, &links),
            "a stop request must win the lag-frame handoff"
        );
        drop(frame_pass);
        setter.join().unwrap();
    }

    #[test]
    fn a_stalled_packet_worker_reports_and_bounds_one_reply_frame_without_waiting() {
        let (tx, rx) = netthread::reply_queue(1);
        let to = SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 27015);
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let log: Sink = Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        let packets = (0..16).map(move |number| Outgoing {
            to,
            data: vec![number],
        });
        let worker_log = Arc::clone(&log);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            done_tx
                .send(queue_replies(&tx, packets, None, &worker_log))
                .unwrap();
        });
        assert!(
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("a full reply handoff must return without waiting"),
            "the first packet must enter the handoff"
        );
        worker.join().unwrap();
        assert!(matches!(
            rx.try_recv(),
            Ok(netthread::Reply::Packet(packet)) if packet.data == [0]
        ));
        assert!(
            rx.try_recv().is_err(),
            "the full queue drops the rest of the frame"
        );
        assert_eq!(
            *lines.lock().unwrap(),
            vec![(
                (Level::Error),
                "tinyhlds: reply queue full; dropped 15 reply packets".into()
            )]
        );
    }

    #[test]
    fn a_full_reply_queue_drops_the_rest_before_its_close_marker() {
        let (tx, rx) = netthread::reply_queue(1);
        let to = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
        tx.try_send_packet(Outgoing { to, data: vec![0] })
            .expect("fill the ordinary reply slot");
        let (reached_remainder, at_remainder) = mpsc::sync_channel(0);
        let (release_remainder, continue_remainder) = mpsc::sync_channel(0);
        let log: Sink = Arc::new(|_, _| {});
        let worker_tx = tx.clone();
        let worker_log = Arc::clone(&log);
        let worker = std::thread::spawn(move || {
            queue_replies(
                &worker_tx,
                PacketsAfterFull {
                    to,
                    next: 0,
                    reached_remainder,
                    continue_remainder,
                },
                Some(2),
                &worker_log,
            )
        });

        at_remainder
            .recv_timeout(Duration::from_secs(2))
            .expect("the first full send reaches the remaining frame packets");
        assert!(matches!(
            rx.try_recv(),
            Ok(netthread::Reply::Packet(packet)) if packet.data == [0]
        ));
        release_remainder
            .send(())
            .expect("release the remaining packet");
        assert!(worker.join().expect("reply queue returns"));
        assert!(matches!(rx.try_recv(), Ok(netthread::Reply::Close)));
        assert!(
            rx.try_recv().is_err(),
            "no packet can fill the gap after the first full send"
        );
    }

    #[test]
    fn a_full_reply_queue_counts_only_packets_before_the_close() {
        let to = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
        for (close_after, lost) in [(Some(1), "1 reply packet"), (None, "3 reply packets")] {
            let (tx, _rx) = netthread::reply_queue(1);
            tx.try_send_packet(Outgoing { to, data: vec![0] })
                .expect("fill the ordinary reply slot");
            let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
            let kept = Arc::clone(&lines);
            let log: Sink = Arc::new(move |_, line| kept.lock().unwrap().push(line.to_owned()));
            let packets = (1..=3).map(|n| Outgoing { to, data: vec![n] });
            queue_replies(&tx, packets, close_after, &log);
            assert_eq!(
                *lines.lock().unwrap(),
                [format!("tinyhlds: reply queue full; dropped {lost}")]
            );
        }
    }

    #[test]
    fn queue_replies_and_notify_wakes_the_always_running_packet_worker_only_for_a_reply() {
        let (tx, _rx) = netthread::reply_queue(1);
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let to = SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 27015);
        assert!(!queue_replies_and_notify(&tx, [], None, &wake, &log));
        assert!(
            !wake.wait(0).unwrap(),
            "an empty simulation frame must leave the worker in its normal poll"
        );

        assert!(queue_replies_and_notify(
            &tx,
            [Outgoing {
                to,
                data: b"reply".to_vec(),
            }],
            None,
            &wake,
            &log,
        ));
        assert!(wake.wait(0).unwrap(), "a queued reply must wake the worker");
        wake.drain();
    }
}
