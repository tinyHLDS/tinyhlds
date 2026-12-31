//! Starts and stops a tinyhlds server in this process. The binary and the C ABI in
//! `tinyhlds-ffi` both start through `start`.

#[cfg(all(
    feature = "dynplugins",
    not(any(target_os = "linux", target_os = "android"))
))]
compile_error!("the dynplugins feature loads .so files, which needs Linux or Android");

use gs_proto::text::Text as _;
use std::fs::OpenOptions;
use std::io::{self, BufReader, Write as _};
#[cfg(test)]
use std::net::UdpSocket;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gs_cstrike::Game;
use gs_engine::cmd::{Console, Env, HostAsk, ServerCommands};
use gs_engine::connect::SlotPool;
use gs_engine::connectionless::{LiveInfo, ServerInfo};
use gs_engine::cvars::Cvars;
use gs_engine::decals::load_start_wads;
use gs_engine::fs::{in_any_case, GameFs, LIBLIST_MAX};
use gs_engine::hashpak;
use gs_engine::idle::Idle;
use gs_engine::movevars::Movevars;
use gs_engine::net;
use gs_engine::netthread::{shared_socket, NetStats, SharedSocket};
use gs_engine::random::EngineRandom;
use gs_engine::save::SavedGlobal;
use gs_engine::server::{self, Config, StartupNetwork, TickStats};
use gs_engine::signon::{load_delta_tables, EncoderInit, SignonData, UpdateRates};
use gs_engine::signon::{
    Activation, ConsoleRun, FrameHost, MapLoadConsole, MapLoadError, MapLoaderFn, Stopped,
};
use gs_proto::delta::Delta;

/// The spawn of a saved game: its global states, and no first physics turns.
fn load_game(server: &mut Server<Game>, globals: &[SavedGlobal]) {
    server.load_game();
    server.game.restore_global_state(
        globals
            .iter()
            .map(|g| (g.name.as_str(), g.level.as_str(), g.state)),
    );
}

/// A failed map switch: the game's hooks and cvars handed back, and the reason.
type SwitchFailure = (
    GameHooks<Game>,
    EngineHooks,
    Cvars,
    EngineRandom,
    MapLoadError,
);
use gs_engine::buildnum::build_number;
use gs_engine::connectionless::PROTOCOL_VERSION;
use gs_engine::server_log::LogSetup;
use gs_engine::shutdown::ProgramStop;
use gs_engine::spawn::{EngineHooks, GameHooks, GameSide, LoadApi, Server, UserMsgs};
use gs_engine::stdin;
use gs_engine::svcmd::{
    clear_save_directory, shared_local_address, HostStats, LevelChange, LocalAddress, Stop, SvView,
};
pub use gs_engine::terminal;
use gs_engine::textconsole::ConsoleInput;
use gs_engine::version::host_strings;
use gs_hooks::surface::{CvarRef, GameDll};
use gs_mod::{HostConfig, Plugin, PluginHost};

/// The slots of an embedder's server that does not name a number.
const DEFAULT_MAX_PLAYERS: u8 = 32;

pub use gs_engine::log::Level;
use gs_engine::log::{send_lines, Sink};

/// The sink `start` reports through. The binary prints `Info` to stdout.
pub type Log = Box<dyn Fn(Level, &str) + Send + Sync>;

/// What hlds_linux reads from its command line. The fields are the options of the same name.
#[derive(Default, Debug)]
pub struct Hlds {
    /// The `+` commands, one per line, which `stuffcmds` runs.
    pub commands: String,
    pub max_players: u8,
    /// `-num_edicts`: at least this many edicts before those of the player slots.
    pub num_edicts: Option<i32>,
    /// `-port`, which sets the cvar `hostport`.
    pub hostport: Option<f32>,
    pub sys_ticrate: Option<f32>,
    /// `+maxfps`, an option of tinyhlds: the frames a second to hold.
    pub max_fps: Option<NonZeroU32>,
    /// `-pingboost 3`.
    pub net_sleep: bool,
    /// `-ad`: the file of the advertisement decals.
    pub ad_file: Option<String>,
    pub clockwindow: Option<f32>,
    pub dev: bool,
    pub condebug: bool,
    /// `-heapsize`, in kilobytes.
    pub heapsize: Option<i32>,
    pub minmemory: bool,
    pub noip: bool,
    pub reuse: bool,
    pub tos: bool,
    pub loopback: bool,
    /// Leaves the `_hd` folders out of the search path.
    pub nohdmodels: bool,
    /// `-insecure`, `-sport` and `-nomaster`, which win over `steam.toml`.
    pub steam: gs_engine::signon::SteamStart,
    /// `-basedir`, the folder of the default game, whose files come after the game's own.
    /// `valve` when empty.
    pub default_game: String,
}

/// What a server is started with. The command line parses into this, and so does the
/// JSON config of the C ABI.
#[derive(Default, Debug)]
pub struct Options {
    /// The seed of the game's random numbers; the time of the start when None.
    pub seed: Option<i64>,
    /// The game folder, e.g. `.../cstrike`. Required.
    pub game: Option<PathBuf>,
    pub ip: Option<Ipv4Addr>,
    /// 0 asks the OS for a free port, which `Running::local_addr` reports.
    pub port: Option<u16>,
    pub pin_sim: Option<usize>,
    pub send_workers: Option<usize>,
    pub stats: bool,
    /// The frame times of hlds_linux, which gives fewer frames than `sys_ticrate` asks for.
    pub hlds_timing: bool,
    pub debug: bool,
    /// Stop after this many seconds. Only the binary sets it.
    pub run_for: Option<u64>,
    /// Set by the binary: start as hlds_linux does, which also stays up without a map.
    /// Without it, the server needs a `map` in `cvars`.
    pub hlds: Option<Hlds>,
    /// `+name value` pairs in order. `map` and `maxplayers` are read from here too.
    pub cvars: Vec<(String, String)>,
    /// Read console commands from standard input. The binary sets it; an
    /// embedder leaves it off (an app has no stdin) and sends lines with
    /// `Running::send_console` instead.
    pub read_stdin: bool,
    /// The line typed at standard input before its newline, for whoever writes to the same
    /// terminal. See [`terminal::print`].
    pub typed_line: terminal::TypedLine,
    /// Make `<game>/addons/th` with its folders and default files where missing, and
    /// write its logs. The binary sets it.
    pub make_addons: bool,
    /// A directory of `*.lua` script plugins, loaded in file name order after the native ones.
    pub scripts: Option<PathBuf>,
    /// A directory of `*.so` C ABI plugins, loaded in file name order after the native
    /// ones and before the scripts. Needs the `dynplugins` feature.
    pub plugins: Option<PathBuf>,
}

/// The counters of the last map, and whether `_restart` asked to start the program again.
pub type Ended = (NetStats, TickStats, bool);

/// The library's Sys_Error sentinel.  The dedicated binary turns it into the native SIGSEGV
/// after all Sys_Error log output is written, before normal server shutdown.
pub const SYS_ERROR_EXIT: &str = "fatal server error";

/// A startup failure. Sys_Error failures have already printed their native output and must make
/// the binary take its fatal exit, while ordinary option and socket errors remain reportable.
#[derive(Debug)]
struct BootError {
    text: String,
    fatal: bool,
}

impl BootError {
    fn fatal(text: String) -> Self {
        Self { text, fatal: true }
    }
}

impl From<String> for BootError {
    fn from(text: String) -> Self {
        Self { text, fatal: false }
    }
}

impl From<&str> for BootError {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<BootError> for String {
    fn from(error: BootError) -> Self {
        error.text
    }
}

/// A started server. `stop` ends it and waits; `wait` waits for it to end by itself.
pub struct Running {
    stop: ProgramStop,
    network: Arc<Mutex<Network>>,
    /// The sending end of the console line channel the stdin reader also feeds.
    console: mpsc::Sender<Vec<u8>>,
    handle: JoinHandle<io::Result<Ended>>,
}

impl Running {
    /// The address the server is bound to, with the port the OS picked for port 0.
    pub fn local_addr(&self) -> SocketAddrV4 {
        self.network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bound
    }

    /// Sets the stop flag without waiting. The server ends on its next loop.
    pub fn request_stop(&self) {
        self.stopper()();
    }

    /// `request_stop` for another thread.
    pub fn stopper(&self) -> impl FnOnce() + Send + 'static {
        let stop = self.stop.clone();
        move || stop.set()
    }

    /// Queues `line` for the server console, as if it arrived on stdin: the sim thread
    /// runs it at the start of its next tick and its output goes to the `Log` sink.
    /// Trailing line endings are dropped, as the stdin reader drops them. Fails only when
    /// the server has ended.
    pub fn send_console(&self, line: &str) -> Result<(), String> {
        let line = line.trim_end_matches(['\n', '\r']);
        self.console
            .send(line.raw().to_vec())
            .map_err(|_| "the server has ended".to_string())
    }

    /// Waits for the server thread to end without setting the stop flag. The thread itself runs
    /// NET_Shutdown before it returns; this method only joins it. A stop that came during a
    /// `_restart` wins, as in the loop of the launcher.
    pub fn wait(self) -> Result<Ended, String> {
        let (net, ticks, restart) = self
            .handle
            .join()
            .map_err(|_| "server thread panicked".to_string())?
            .map_err(|e| {
                if e.to_string() == SYS_ERROR_EXIT {
                    SYS_ERROR_EXIT.to_string()
                } else {
                    format!("server error: {e}")
                }
            })?;
        Ok((net, ticks, restart && !self.stop.is_set()))
    }

    /// Sets the stop flag, then waits for the server to end.
    pub fn stop(self) -> Result<Ended, String> {
        self.request_stop();
        self.wait()
    }
}

/// Binds the port, loads the map and starts the server on its own thread. The bound
/// address is logged as the `listening` line. With `Options::hlds` and no map, the thread
/// waits for a `map` command.
pub fn start(opts: Options, log: Log) -> Result<Running, String> {
    let log: Sink = Arc::from(log);
    // Console lines come from the stdin reader when it runs, and from
    // `Running::send_console`, which keeps a sender for as long as the handle lives.
    let (line_tx, line_rx) = mpsc::channel();
    let (input, keys) = if opts.read_stdin {
        let (key_tx, key_rx) = mpsc::channel();
        let typed = Arc::clone(&opts.typed_line);
        (
            ConsoleInput::with_keys(line_rx, key_rx, typed),
            Some(key_tx),
        )
    } else {
        (ConsoleInput::new(line_rx), None)
    };
    let random = opts
        .seed
        .map_or_else(EngineRandom::seeded_now, EngineRandom::seeded);
    let mut boot = Boot::new(&opts, &log, random).map_err(|error| {
        if error.fatal {
            SYS_ERROR_EXIT.to_string()
        } else {
            error.text
        }
    })?;
    let running_network = Arc::clone(&boot.network);
    let stop = ProgramStop::default();
    // After a `quit`, the idle loop ends the server at once.
    let first = boot.map.take().filter(|_| boot.view.stop.is_none());
    // A map on the command line loads here, so that the caller gets the error.
    let (mut ready, mut idle) = match first {
        Some(map) => {
            let ready = boot.load(&map, input).map_err(|error| {
                if error.fatal {
                    SYS_ERROR_EXIT.to_string()
                } else {
                    error.text
                }
            })?;
            (Some(ready), None)
        }
        None => {
            boot.finish_startup_network("(null)").map_err(|error| {
                if error.fatal {
                    SYS_ERROR_EXIT.to_string()
                } else {
                    error.text
                }
            })?;
            (None, Some((Box::new(boot), input)))
        }
    };
    if let Some(keys) = keys {
        stdin::spawn(BufReader::new(io::stdin()), keys)
            .map_err(|e| format!("cannot start the stdin reader: {e}"))?;
    }
    if let Some(secs) = opts.run_for {
        let timer = stop.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(secs));
            timer.set();
        });
    }
    let server_stop = stop.clone();
    // With a map, then without one after a `shutdownserver`, until something ends the program.
    let run = move || {
        let (mut net, mut ticks) = Default::default();
        let restart = loop {
            if let Some((sock, cfg, game, next)) = ready.take() {
                let program = server_stop.clone();
                let close_socket = sock.clone();
                let left;
                (net, ticks, left) = server::run(sock, cfg, program, game, Arc::clone(&log))?;
                if left.stop == Some(Stop::Fatal) {
                    return Err(io::Error::other(SYS_ERROR_EXIT));
                }
                if left.stop != Some(Stop::Map) {
                    // Host_Shutdown closes TCP/IP before its final Log_Printf. The map's shutdown
                    // has already sent its log line and closed the file; this one is therefore
                    // console-only.
                    close_socket.close();
                    let mut left = left;
                    left.side.cvars.log_mut().set_socket(None);
                    left.side.cvars.log_line(b"Server shutdown\n");
                    break left.stop == Some(Stop::Restart);
                }
                idle = next(left);
            }
            let Some((mut boot, mut input)) = idle.take() else {
                break false;
            };
            let Some(map) = boot.wait_for_map(&mut input, &server_stop)? else {
                break boot.view.stop == Some(Stop::Restart);
            };
            ready = Some(boot.load(&map, input).map_err(|error| {
                io::Error::other(if error.fatal {
                    SYS_ERROR_EXIT.to_string()
                } else {
                    error.text
                })
            })?);
        };
        Ok((net, ticks, restart))
    };
    let handle = thread::Builder::new()
        .name("tinyhlds-server".into())
        .spawn(run)
        .map_err(|e| format!("cannot start the server thread: {e}"))?;
    Ok(Running {
        stop,
        network: running_network,
        console: line_tx,
        handle,
    })
}

/// What `server::run` takes: the socket, the config and the game. The last part makes the
/// server without a map from what the run leaves.
type Ready = (SharedSocket, Config<Game>, GameSide<Game>, Next);
type Next = Box<dyn FnOnce(Stopped<Game>) -> Option<(Box<Boot>, ConsoleInput)> + Send>;

/// The startup switches that stay in effect when `NET_Config(TRUE)` reopens TCP/IP.
#[derive(Clone, Copy)]
struct NetOptions {
    ephemeral_port: bool,
    dedicated: bool,
    noip: bool,
    reuse: bool,
    tos: bool,
    loopback: bool,
}

/// The dedicated program's TCP/IP state.  The shared descriptor is borrowed by the packet
/// worker, while this state follows `NET_Config` on the simulation thread at SV_SpawnServer.
struct Network {
    sockets: SharedSocket,
    bound: SocketAddrV4,
    /// `net_local_adr`, the one address that NET_GetLocalAddress writes and status reads.
    local_address: LocalAddress,
    options: NetOptions,
    /// `NET_Config`'s static `old_config`; static storage starts false.
    net_configured: bool,
    /// `NET_GetLocalAddress`'s static first-call guard.
    address_reported: bool,
}

impl Network {
    fn new(options: NetOptions, local_address: LocalAddress) -> Self {
        Self {
            sockets: shared_socket(None),
            bound: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            local_address,
            options,
            net_configured: false,
            address_reported: false,
        }
    }

    /// Opens TCP/IP and reports its first address. Its caller supplies the original Sys_Error
    /// context: startup has no pr_strings map, while a later spawn has an empty name.
    fn open(&mut self, cvars: &mut Cvars, log: &Sink) -> Result<(), BootError> {
        if self.options.noip {
            if !self.address_reported {
                cvars.con_dprintf("TCP/IP Disabled.\n");
                self.address_reported = true;
            }
            cvars.log_mut().set_socket(None);
            return Ok(());
        }

        let name = cvars.string(CvarRef::Name("ip")).to_string();
        let ip = net::bind_ip(&name);
        let port = if self.options.ephemeral_port {
            0
        } else {
            net::server_port(cvars)
        };
        // NET_IPSocket gives only -1 its special PORT_ANY meaning. Other integers undergo the same
        // u_short truncation that htons receives.
        let bind_port = if port == -1 { 0 } else { port as u16 };
        let addr = SocketAddrV4::new(ip, bind_port);
        let opened = match net::open_server_socket_with_options(
            addr,
            self.options.reuse,
            self.options.tos,
            self.options.loopback,
        ) {
            Ok(opened) => opened,
            Err(error) => {
                if tos_option_was_reached(self.options.tos, &error) {
                    (log)(Level::Info, "Enabling LOWDELAY TOS option");
                }
                let error_text = error.to_string();
                let detail = error_text.split(" (os error").next().unwrap_or_default();
                if !silent_socket_error(&error) {
                    let gap = matches!(error, net::ServerSocketError::Socket(_))
                        .then_some(" ")
                        .unwrap_or("  ");
                    (log)(
                        Level::Info,
                        &format!(
                            "WARNING: UDP_OpenSocket: port: {port}{gap}{}: {detail}",
                            error.diagnostic()
                        ),
                    );
                }
                let fatal =
                    format!("NET_OpenIP: Couldn't allocate dedicated server IP port {port}.");
                return Err(BootError::fatal(fatal));
            }
        };
        // NET_IPSocket reaches IP_TOS after FIONBIO, broadcast and SO_REUSEADDR.  Printing only
        // once that operation was reached also avoids advertising LOWDELAY after an earlier
        // socket setup failure.
        if self.options.tos {
            (log)(Level::Info, "Enabling LOWDELAY TOS option");
        }
        for warning in opened.debug_warnings {
            cvars.con_dprintf(&format!("{warning}\n"));
        }
        for warning in opened.warnings {
            (log)(Level::Info, &warning);
        }
        let socket = opened.socket;
        let own = socket.local_addr();
        self.sockets.open(socket);
        self.get_local_address(own, &name, cvars, log)
    }

    /// The getsockname half of NET_GetLocalAddress. Keeping it separate makes its one-way noip
    /// transition explicit: a failed getsockname leaves the opened descriptor alone but prevents
    /// every later TCP/IP open, as the original does.
    fn get_local_address(
        &mut self,
        own: io::Result<SocketAddr>,
        name: &str,
        cvars: &mut Cvars,
        log: &Sink,
    ) -> Result<(), BootError> {
        self.bound = match own {
            Ok(SocketAddr::V4(addr)) => addr,
            Ok(SocketAddr::V6(_)) => {
                return Err("server error: bound socket has no IPv4 address".into());
            }
            Err(error) => {
                self.options.noip = true;
                let error_text = error.to_string();
                let detail = error_text.split(" (os error").next().unwrap_or_default();
                (log)(
                    Level::Info,
                    &format!("Could not get TCP/IP address, TCP/IP disabled\nReason:  {detail}"),
                );
                cvars.log_mut().set_socket(None);
                return Ok(());
            }
        };
        if !self.address_reported {
            let shown = if self.options.dedicated {
                net::local_ip(name).map(|ip| SocketAddrV4::new(ip, self.bound.port()))
            } else {
                Ok(self.bound)
            };
            match shown {
                Ok(addr) => {
                    if self.options.dedicated {
                        (log)(Level::Info, &format!("Server IP address {addr}"));
                    }
                    let _ = cvars.set_string(CvarRef::Name("net_address"), &addr.to_string());
                    *self
                        .local_address
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(addr.to_string());
                }
                Err(name) => (log)(
                    Level::Info,
                    &format!("Could not get TCP/IP address, Invalid hostname '{name}'"),
                ),
            }
            self.address_reported = true;
        }
        let log_socket = self.sockets.try_clone().and_then(Result::ok);
        cvars.log_mut().set_socket(log_socket);
        Ok(())
    }

    fn configure(
        &mut self,
        multiplayer: bool,
        cvars: &mut Cvars,
        log: &Sink,
        replies_before_close: Option<usize>,
    ) -> Result<bool, BootError> {
        // Options::hlds == None is the embedding API, not a listen server. It deliberately keeps
        // its one socket for every slot count; the close/reopen state machine is dedicated program
        // behavior only.
        if !self.options.dedicated {
            return Ok(false);
        }
        if self.net_configured == multiplayer {
            return Ok(false);
        }
        self.net_configured = multiplayer;
        if multiplayer {
            self.open(cvars, log)?;
            return Ok(self.sockets.is_open());
        }
        cvars.log_mut().set_socket(None);
        // A map can drop a player during this simulation tick.  Its svc_disconnect has to leave
        // before this descriptor closes, while SV_ActivateServer's later replies cannot use it.
        // The running packet worker performs that ordered close.
        let deferred = match replies_before_close {
            Some(count) => self.sockets.defer_close_after(count),
            None => self.sockets.defer_close(),
        };
        if !deferred {
            self.sockets.close();
        }
        Ok(false)
    }

    /// Opens the embedding API's one immutable transport.
    fn open_embedded(&mut self, cvars: &mut Cvars, log: &Sink) -> Result<(), BootError> {
        self.open(cvars, log)
    }
}

fn tos_option_was_reached(tos: bool, error: &net::ServerSocketError) -> bool {
    tos && matches!(
        error,
        net::ServerSocketError::Tos(_) | net::ServerSocketError::Bind(_)
    )
}

#[cfg(unix)]
use libc::{EAFNOSUPPORT, ENOPROTOOPT};
/// WSAENOPROTOOPT and WSAEAFNOSUPPORT.
#[cfg(not(unix))]
const ENOPROTOOPT: i32 = 10042;
#[cfg(not(unix))]
const EAFNOSUPPORT: i32 = 10047;

fn silent_socket_error(error: &net::ServerSocketError) -> bool {
    matches!(error, net::ServerSocketError::Tos(_))
        && error.error().raw_os_error() == Some(ENOPROTOOPT)
        || matches!(error, net::ServerSocketError::Socket(_))
            && error.error().raw_os_error() == Some(EAFNOSUPPORT)
}

/// The server from its start to its first map: the cvars, the game, the plugins and the
/// socket, and the console as it runs while no map does.
struct Boot {
    loader: MapLoader,
    server: Server<Game>,
    plugins: Box<dyn FrameHost<Game>>,
    network: Arc<Mutex<Network>>,
    /// The server as the console commands see it, with no map.
    view: SvView,
    /// The first map, if the command line names one.
    map: Option<String>,
    /// The global states of the saved game that the next map is of.
    saved_game: Option<Vec<SavedGlobal>>,
    /// servercfgfile is in the console buffer, or has run.
    server_cfg_queued: bool,
    /// Sys_InitGame's NET_Config(TRUE), which follows Host_InitializeGameDLL at startup.
    startup_network_pending: bool,
    /// GameDLLInit has run, so the commands of the game answer.
    game_loaded: bool,
    idle: Idle,
    ticrate: Option<f32>,
    max_fps: Option<NonZeroU32>,
    net_sleep: bool,
    /// `--hlds-timing`.
    hlds_timing: bool,
    /// `-ad`, until the first map has looked for it.
    ad_file: Option<String>,
    pin_sim: Option<usize>,
    send_workers: usize,
    steam: gs_engine::signon::SteamStart,
    stats: bool,
    debug: bool,
    log: Sink,
}

impl Boot {
    /// All of the original's start that comes before the first map, in its order: the options and
    /// the `+` commands, TCP/IP, then GameDLLInit. The `+` commands run in the first Cbuf_Execute
    /// of Host_InitializeGameDLL, while only the engine cvars exist, so `+mp_roundtime 2` does
    /// nothing, as on Valve's server. `random` is the generator as SeedRandomNumberGenerator leaves
    /// it. `Cvars::engine` and `Console::new` hold the cvars and commands that SV_Init registers.
    fn new(opts: &Options, log: &Sink, random: EngineRandom) -> Result<Self, BootError> {
        if opts.scripts.is_some() && !cfg!(feature = "scripts") {
            return Err("--scripts needs a build with the scripts feature".into());
        }
        if opts.plugins.is_some() && !cfg!(feature = "dynplugins") {
            return Err("--plugins needs a build with the dynplugins feature".into());
        }
        let game = opts.game.clone().ok_or("the game folder is required")?;
        let folder = game
            .file_name()
            .map(|s| gs_proto::text::of_os(&s).into_owned())
            .ok_or_else(|| format!("bad game dir {}", game.display()))?;
        let dir = in_any_case(game);
        let embedded = Hlds::default();
        let hlds = opts.hlds.as_ref().unwrap_or(&embedded);
        let net_options = NetOptions {
            ephemeral_port: opts.port == Some(0),
            dedicated: opts.hlds.is_some(),
            noip: hlds.noip,
            reuse: hlds.reuse,
            tos: hlds.tos,
            loopback: hlds.loopback,
        };
        let (map, max_players) = match &opts.hlds {
            Some(hlds) => (None, hlds.max_players),
            None => {
                let (map, max_players) = check_pairs(&dir, &opts.cvars)?;
                (Some(map), max_players)
            }
        };
        // Off until Con_Init reads -condebug.
        let con_debug = Arc::new(AtomicBool::new(false));
        let log = with_debug_log(log, dir.join("qconsole.log"), &con_debug);
        let default_game = match hlds.default_game.as_str() {
            "" => "valve",
            named => named,
        };
        let mut fs = GameFs::with_default_game(&dir, default_game, !hlds.nohdmodels);
        if let Some(edicts) = hlds.num_edicts {
            fs.raise_edicts(edicts);
        }
        let mut server = Server::with_parts(
            Game::default(),
            GameHooks::default(),
            Cvars::engine(),
            random,
        );
        // GameDLLInit runs game_init.cfg, before the spawn gives the server its files.
        server.sv.files = fs.clone();
        server.cvars.set_game_folder(&folder);
        server.game.set_game_folder(&folder);
        let (version, product) = host_strings(&fs);
        let server_log = server.cvars.log_mut();
        server_log.setup(LogSetup {
            game_dir: dir.clone(),
            game: folder,
            version: version.clone(),
            max_clients: usize::from(max_players),
            con: Arc::clone(&log),
        });
        server_log.set_con_debug(Arc::clone(&con_debug));
        set_start_cvars(&mut server.cvars, max_players, hlds);
        // Host_Init
        clear_save_directory(&mut server.cvars, &fs, &mut String::new());
        // Host_Init
        if let Err(text) = load_start_wads(&mut server.cvars, &fs) {
            // Sys_Error.
            server.cvars.sys_error(&fs, "(null)", &text);
            return Err(BootError::fatal(text));
        }
        // After the startup WADs, in Host_Init.
        con_init(&con_debug, hlds.condebug, &mut server.cvars);
        // NET_Init: this is a developer-only console line before SV_Init, so on Linux it does not
        // enter qconsole.log.
        server.cvars.con_dprintf("Base networking initialized.\n");
        // SV_Init, before SV_InitDeltas: with developer on, this FCVAR_SERVER change echoes through
        // SV_BroadcastPrintf's Con_DPrintf.
        if hlds.dev {
            server.cvars.set_float(CvarRef::Name("sv_cheats"), 1.0);
        }
        // SV_InitDeltas. Con_DPrintf observes -dev, set above.
        server.cvars.con_dprintf("Initializing deltas\n");
        let loader = match MapLoader::new(&dir, fs.clone(), max_players) {
            Ok(loader) => loader,
            Err(text) => {
                // Sys_Error.
                server.cvars.sys_error(&fs, "(null)", &text);
                return Err(BootError::fatal(text));
            }
        };
        server.slots = Arc::clone(&loader.slots);
        // Host_Version, the dedicated branch. tinyhlds records no date.
        server.cvars.log_mut().print(&format!(
            "Protocol version {PROTOCOL_VERSION}\nExe version {version} ({product})\n\
             Exe build: not recorded ({})\n",
            build_number()
        ));
        // Host_Init: after SV_Init, so -dev echoes the FCVAR_SERVER change.
        let text = format!("{},{PROTOCOL_VERSION},{}", version, build_number());
        let _ = server.cvars.set_string(CvarRef::Name("sv_version"), &text);
        let heap = f64::from(heap_bytes(hlds.heapsize, hlds.minmemory)) / (1024.0 * 1024.0);
        server.cvars.con_dprintf(&format!("{heap:4.1} Mb heap\n"));
        // Host_Init: before the `+` commands.
        hashpak::check_integrity(&mut server.cvars, &loader.fs, "custom");
        // Sys_InitGame: LoadEntityDLLs.
        if let Err(text) = load_entity_dlls(&mut server.cvars, &loader.fs, &loader.folder()) {
            server.cvars.sys_error(&fs, "(null)", &text);
            return Err(BootError::fatal(text));
        }
        // An embedder names its address here, not with `+ip` and `-port`.
        if let Some(ip) = opts.ip {
            let ip = ip.to_string();
            let _ = server.cvars.set_string(CvarRef::Name("ip"), &ip);
        }
        if let Some(port) = opts.port {
            let port = f32::from(port);
            server.cvars.set_float(CvarRef::Name("hostport"), port);
        }

        let local_address = shared_local_address(None);
        let network = Arc::new(Mutex::new(Network::new(
            net_options,
            Arc::clone(&local_address),
        )));
        let mut boot = Boot {
            view: SvView {
                max_clients: usize::from(max_players),
                version,
                product,
                build: build_number(),
                clock: 1.0,
                local_address,
                ..SvView::default()
            },
            loader,
            server,
            plugins: Box::new(PluginHost::new(HostConfig::default(), Arc::clone(&log))),
            network,
            map,
            saved_game: None,
            server_cfg_queued: false,
            // Sys_InitGame calls NET_Config(TRUE) for every dedicated start after the command
            // buffer and Host_InitializeGameDLL.  Its old_config guard makes an earlier open a
            // no-op, while a later `maxplayers 1` still gets this final transition.
            startup_network_pending: net_options.dedicated,
            game_loaded: false,
            idle: Idle::default(),
            ticrate: hlds.sys_ticrate,
            max_fps: hlds.max_fps,
            net_sleep: hlds.net_sleep,
            ad_file: hlds.ad_file.clone(),
            pin_sim: opts.pin_sim,
            send_workers: opts.send_workers.unwrap_or_else(default_send_workers),
            steam: hlds.steam,
            stats: opts.stats,
            hlds_timing: opts.hlds_timing,
            debug: opts.debug,
            log,
        };
        boot.view.defer_map_errors = true;
        // Sys_InitGame: after Host_Init, which only queues valve.rc, and before the startup
        // commands run.
        init_authentication(&boot.log);
        boot.run_command_line(opts);
        // A `wait` leaves later startup text for Host_InitializeGameDLL's second Cbuf pass.
        // If that text starts a one-slot map, an earlier multiplayer open is provisional: the
        // map closes it before Sys_InitGame opens the final query socket.
        let startup_waiting = boot.server.console.has_work();
        let mut initial_opened = false;
        if !net_options.dedicated {
            boot.open_embedded_socket()?;
        } else {
            // Host_InitializeGameDLL runs this after its first Cbuf_Execute and before it loads the
            // game DLL. A one-slot start leaves old_config false.
            initial_opened = boot.config_socket(boot.loader.max_players > 1, "(null)")?;
            if initial_opened && !startup_waiting {
                boot.log_listening();
            }
        }
        game_init(&mut boot.server);
        boot.game_loaded = true;
        boot.finish_startup_commands();
        if initial_opened && startup_waiting && (boot.map.is_none() || boot.loader.max_players > 1)
        {
            boot.log_listening();
        }
        boot.flush_deferred_start_map_errors();
        boot.load_plugins(opts)?;
        Ok(boot)
    }

    /// Runs valve.rc, which runs the `+` commands with `stuffcmds`, and then an embedder's pairs.
    fn run_command_line(&mut self, opts: &Options) {
        if let Some(hlds) = &opts.hlds {
            self.server.console.set_command_line(&hlds.commands);
            // The `+` commands must run without Valve's file too.
            let script: &[u8] = match self.loader.fs.resolve("valve.rc") {
                Some(_) => b"exec valve.rc\n",
                None => b"exec autoexec.cfg\nstuffcmds\n",
            };
            self.server.console.queue(script);
            // The first `map` starts the game, and the rest of the line runs before it. What
            // follows a `wait` runs in the later frames.
            self.run_console();
            while let Some((map, saved)) = self.take_map() {
                if self.map.is_none() {
                    (self.map, self.saved_game) = (Some(map), saved);
                }
                self.run_console();
            }
        }
        let mut startup = String::new();
        let unknown = apply_command_line(
            &mut self.server.cvars,
            &mut self.server.console,
            Some(&self.loader.fs),
            &opts.cvars,
            &mut startup,
        );
        send_lines(&self.log, Level::Info, &startup);
        for name in unknown {
            let text = format!("tinyhlds: unknown cvar {name} ignored");
            (self.log)(Level::Info, &text);
        }
    }

    /// Host_InitializeGameDLL gives the startup command buffer one more pass after GameInit. That
    /// second pass runs a map after its first `wait` before Sys_InitGame performs
    /// `NET_Config(TRUE)`, without draining an unbounded `wait` loop that belongs to later
    /// dedicated frames.
    fn finish_startup_commands(&mut self) {
        // The first pass can enter Host_InitializeGameDLL from Host_Map_f, which nests its
        // errors. Its second Cbuf_Execute runs after the DLL is initialized, so its map errors
        // are ordinary console output instead.
        self.view.defer_map_errors = false;
        let second_pass_owns_start_map = self.map.is_none();
        self.run_console();
        while let Some((map, saved)) = self.take_map() {
            if second_pass_owns_start_map {
                (self.map, self.saved_game) = (Some(map), saved);
            }
            self.run_console();
        }
    }

    fn flush_deferred_start_map_errors(&mut self) {
        self.view.defer_map_errors = false;
        // Host_InitializeGameDLL nests the deferred command buffer, so the final `+map` error
        // surfaces first.
        for error in std::mem::take(&mut self.view.deferred_map_errors)
            .into_iter()
            .rev()
        {
            (self.log)(Level::Info, &error.message());
        }
    }

    fn open_embedded_socket(&mut self) -> Result<(), BootError> {
        let result = self
            .network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .open_embedded(&mut self.server.cvars, &self.log);
        if let Err(error) = &result {
            if error.fatal {
                self.server
                    .cvars
                    .sys_error(&self.loader.fs, "(null)", &error.text);
            }
        }
        result.map(|_| ())
    }

    /// Runs one dedicated NET_Config transition and keeps the address exposed to the server
    /// browser in step with the shared socket.
    fn config_socket(&mut self, multiplayer: bool, map: &str) -> Result<bool, BootError> {
        let result = self
            .network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .configure(multiplayer, &mut self.server.cvars, &self.log, None);
        if let Err(error) = &result {
            if error.fatal {
                self.server
                    .cvars
                    .sys_error(&self.loader.fs, map, &error.text);
            }
        }
        result
    }

    fn finish_startup_network(&mut self, map: &str) -> Result<(), BootError> {
        if std::mem::replace(&mut self.startup_network_pending, false) {
            // Sys_InitGame calls this after Host_InitializeGameDLL has run the first map.
            let opened = self.config_socket(true, map)?;
            if opened {
                self.log_listening();
            }
        }
        Ok(())
    }

    /// Every dedicated first map defers Sys_InitGame's unconditional `NET_Config(TRUE)` until
    /// its deferred `Started map` line has run. The callback runs before the workers; its
    /// `configure` result, rather than whether a socket happens to exist, says whether to
    /// announce a newly opened port.
    fn take_startup_network(&mut self, map: &str) -> Option<StartupNetwork> {
        if !std::mem::replace(&mut self.startup_network_pending, false) {
            return None;
        }
        let network = Arc::clone(&self.network);
        let log = Arc::clone(&self.log);
        let files = self.loader.fs.clone();
        let map = map.to_owned();
        Some(Box::new(move |cvars| {
            let mut network = network
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let result = network.configure(true, cvars, &log, None);
            let bound = network.bound;
            drop(network);
            match result {
                Ok(opened) => {
                    // This is Sys_InitGame's unconditional NET_Config(TRUE).  Its return says
                    // whether this call, rather than an earlier configuration, opened TCP/IP.
                    if opened {
                        let hostname = cvars.string(CvarRef::Name("hostname"));
                        log(
                            Level::Info,
                            &format!(
                                "tinyhlds: {hostname} on {bound} (protocol 48), listening for queries"
                            ),
                        );
                    }
                    Ok(bound)
                }
                Err(error) => {
                    if error.fatal {
                        cvars.sys_error(&files, &map, &error.text);
                    }
                    Err(())
                }
            }
        }))
    }

    fn log_listening(&self) {
        let network = self
            .network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if network.sockets.is_open() {
            let hostname = self.server.cvars.string(CvarRef::Name("hostname"));
            (self.log)(
                Level::Info,
                &format!(
                    "tinyhlds: {hostname} on {} (protocol 48), listening for queries",
                    network.bound
                ),
            );
        }
    }

    /// Loads the native plugins, the C ABI plugins and the scripts, in this order.
    fn load_plugins(&mut self, opts: &Options) -> Result<(), String> {
        let server = &mut self.server;
        let mut plugins = PluginHost::new(HostConfig::default(), Arc::clone(&self.log));
        plugins.set_actions(gs_cstrike::actions::begin);
        plugins.set_menus(gs_cstrike::actions::take_plugin_menu);
        for plugin in native_plugins() {
            let mut eng = LoadApi {
                random: &mut server.random,
                sv: &mut server.sv,
                hooks: &server.engine_hooks,
                cvars: &mut server.cvars,
                console: &mut server.console,
            };
            plugins.load(
                plugin,
                &mut server.game_hooks,
                &mut eng,
                Some(server.game.combat_hooks_mut()),
            )?;
        }
        #[cfg(feature = "dynplugins")]
        if let Some(dir) = &opts.plugins {
            load_dynplugins(dir, &mut plugins, server, &self.log);
        }
        #[cfg(feature = "scripts")]
        if let Some(dir) = &opts.scripts {
            load_scripts(dir, &mut plugins, server, &self.log);
        }
        #[cfg(feature = "scripts")]
        if let Some(addons) =
            gs_script::Addons::open(&self.loader.game, opts.make_addons, Arc::clone(&self.log))
        {
            plugins.set_manager(Box::new(addons));
            server.console.add_th_command();
        }
        #[cfg(not(any(feature = "dynplugins", feature = "scripts")))]
        let _ = opts;
        server.apply_engine_edits();
        self.plugins = Box::new(plugins);
        Ok(())
    }

    /// Runs the waiting console text with no map, up to a `map`, a `quit`, a `wait` or the
    /// end.
    fn run_console(&mut self) {
        let mut out = String::new();
        let mut console = Console::new();
        let server = &mut self.server;
        let mut game = game_without_map(
            self.game_loaded,
            &mut server.game,
            &mut server.random,
            &mut server.sv,
            &server.engine_hooks,
            &mut console,
        );
        let mut env = Env {
            cvars: &mut server.cvars,
            files: Some(&self.loader.fs),
            out: &mut out,
            sv: Some(&mut self.view),
            // The plugins need a map.
            meta: None,
            game: Some(&mut game),
            engine_hooks: None,
        };
        server.console.execute(&mut env);
        let console_output = server.console.take_output();
        if console_output.is_empty() {
            send_lines(&self.log, Level::Info, &out);
        } else {
            for output in console_output {
                send_lines(&self.log, output.level, &output.text);
            }
        }
        // The borrow of the server ends here.
        drop(game);
        self.after_commands();
    }

    /// Waits up to `wait_ms` for packets, and runs the rcon commands in them.
    fn answer_rcon(&mut self, wait_ms: i32) -> io::Result<()> {
        let filters = Arc::clone(&self.view.filters);
        let mut scratch = Console::new();
        let server = &mut self.server;
        let mut game = game_without_map(
            self.game_loaded,
            &mut server.game,
            &mut server.random,
            &mut server.sv,
            &server.engine_hooks,
            &mut scratch,
        );
        let mut env = Env {
            cvars: &mut server.cvars,
            files: Some(&self.loader.fs),
            out: &mut String::new(),
            sv: Some(&mut self.view),
            meta: None,
            game: Some(&mut game),
            engine_hooks: None,
        };
        let console = &mut server.console;
        let sockets = self
            .network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sockets
            .clone();
        if let Some(result) = sockets.with_socket(|socket| {
            self.idle
                .poll(socket, wait_ms, &filters, &mut env, console, &self.log)
        }) {
            result?;
        } else if wait_ms > 0 {
            thread::sleep(Duration::from_millis(wait_ms as u64));
        }
        // The borrow of the server ends here.
        drop(game);
        self.after_commands();
        Ok(())
    }

    /// Takes what `maxplayers` set, and writes the log.
    fn after_commands(&mut self) {
        self.loader.max_players = self.view.max_clients as u8;
        let log = self.server.cvars.log_mut();
        log.set_max_clients(self.view.max_clients);
        log.flush();
    }

    /// The map a command asked for. After a `quit` or a `_restart` there is no next one.
    /// The map, and the global states when a saved game asks for it.
    fn take_map(&mut self) -> Option<(String, Option<Vec<SavedGlobal>>)> {
        if self.view.stop.is_some() {
            return None;
        }
        match self.view.level_change.take()? {
            LevelChange::Map(map)
            | LevelChange::Changelevel(map)
            | LevelChange::Restart(map)
            | LevelChange::Changelevel2 { map, .. } => Some((map, None)),
            // A level that is missing ends the server inside the sim thread, and `reload`
            // needs a running one.
            LevelChange::Load { map, globals, .. } => Some((map, Some(globals))),
            LevelChange::Reload => None,
        }
    }

    /// Queues `exec <servercfgfile>`, which the original does once, after the `+` commands and the
    /// first map.
    fn queue_server_cfg(&mut self) {
        if self.take_server_cfg() {
            let file = self.server.cvars.string(CvarRef::Name("servercfgfile"));
            let line = gs_engine::signon::server_cfg_line(file);
            self.server.console.queue_front(&line);
        }
    }

    /// Takes the launcher-inserted server config exactly once. A first `+map` carries it through
    /// `server::run`, so that the map-change config and the first one-slot bind come before this
    /// file, as it is in the dedicated startup sequence.
    fn take_server_cfg(&mut self) -> bool {
        !std::mem::replace(&mut self.server_cfg_queued, true)
    }

    /// Runs the console and rcon until a `map` names a map that exists. None when the server
    /// ends before that.
    fn wait_for_map(
        &mut self,
        lines: &mut ConsoleInput,
        stop: &ProgramStop,
    ) -> io::Result<Option<String>> {
        self.queue_server_cfg();
        while self.view.stop.is_none() && !stop.is_set() {
            let scale = self.server.cvars.float(CvarRef::Name("sys_timescale"));
            let now = Instant::now();
            self.idle.advance(now, scale);
            if self.server.cvars.float(CvarRef::Name("sv_stats")) == 1.0 {
                self.idle.host_stats.update(now);
            }
            self.view.clock = self.idle.clock.time;
            self.view.stats = HostStats {
                cpu_percent: self.idle.host_stats.value().cpu_percent,
                uptime_secs: self.idle.start.elapsed().as_secs().min(i32::MAX as u64) as i32,
                users: self.loader.slots.next_userid().saturating_sub(1),
                fps: if self.idle.host_frametime == 0.0 {
                    0.0
                } else {
                    1.0 / self.idle.host_frametime
                },
            };
            let hostname = self.server.cvars.string(CvarRef::Name("hostname"));
            self.view.hostname = hostname.to_string();
            // Host_Frame profiles with no map too, where no client is active.
            let profiling = self.server.cvars.float(CvarRef::Name("host_profile")) != 0.0;
            let from = profiling.then(Instant::now);
            self.run_console();
            if let Some(from) = from {
                if let Some(line) = self.idle.host_stats.profile(from.elapsed(), 0) {
                    self.server.cvars.log_mut().print(&line);
                }
            }
            if let Some((map, saved)) = self.take_map() {
                self.saved_game = saved;
                return Ok(Some(map));
            }
            let Server { console, cvars, .. } = &mut self.server;
            let wait_ms = match lines.next(&|text| console.matches(cvars, text)) {
                Some(mut line) => {
                    line.push(b'\n');
                    if !console.queue(&line) {
                        cvars.log_mut().print("Cbuf_AddText: overflow\n");
                    }
                    0
                }
                None => 10,
            };
            self.answer_rcon(wait_ms)?;
            if let Some((map, saved)) = self.take_map() {
                self.saved_game = saved;
                return Ok(Some(map));
            }
        }
        hashpak::flush(&mut self.server.cvars, &self.loader.fs);
        // NET_Shutdown closes TCP/IP before Host_Shutdown's final Log_Printf. Its line is
        // console/file only, never a logaddress datagram.
        self.config_socket(false, "")
            .map_err(|error| io::Error::other(error.text))?;
        self.server.cvars.log_line(b"Server shutdown\n");
        self.server.cvars.log_close(None);
        Ok(None)
    }

    /// The first map looks once. The decals of a file that is there are textures, for the
    /// renderer alone.
    fn ad_init(&mut self) {
        let Some(name) = self.ad_file.take().filter(|name| !name.is_empty()) else {
            return;
        };
        if self.loader.fs.file_size(&name) <= 0 {
            self.server
                .cvars
                .log_mut()
                .print("No -ad file specified, skipping\n");
        }
    }

    /// Spawns the first map and makes what the running server needs. server.cfg waits in
    /// the console buffer, behind the text of the load.
    fn load(mut self, map: &str, lines: ConsoleInput) -> Result<Ready, BootError> {
        let started = Instant::now();
        let file = self.loader.read(map)?;
        self.ad_init();
        let loaded_game = self.saved_game.is_some();
        match self.saved_game.take() {
            Some(globals) => load_game(&mut self.server, &globals),
            // Host_Map_f.
            None => drop(self.server.cvars.set_string(CvarRef::Name("HostMap"), map)),
        }
        // SV_SpawnServer opens and describes the log before its TCP/IP transition. The first
        // one-slot call is a false -> false no-op. The plugins of addons/th load before the map, so
        // that they can precache.
        {
            let server = &mut self.server;
            let mut eng = LoadApi {
                random: &mut server.random,
                sv: &mut server.sv,
                hooks: &server.engine_hooks,
                cvars: &mut server.cvars,
                console: &mut server.console,
            };
            self.plugins.control(
                Some(map),
                &mut server.game_hooks,
                Some(server.game.combat_hooks_mut()),
                &mut eng,
            );
            server.apply_engine_edits();
        }
        self.loader.begin_spawn(&mut self.server, map);
        let opened = self.config_socket(self.loader.max_players > 1, "")?;
        if opened {
            self.log_listening();
        }
        self.loader
            .spawn_after_network(&mut self.server, map, &file, |_| {})?;
        let startup_network = self.take_startup_network(map);
        if self.server.sv.fatal_error.is_none() {
            let mut eng = LoadApi {
                random: &mut self.server.random,
                sv: &mut self.server.sv,
                hooks: &self.server.engine_hooks,
                cvars: &mut self.server.cvars,
                console: &mut self.server.console,
            };
            self.plugins.map_start(&mut eng);
        }
        // The `map` command's Cbuf_Execute goes on with the texts the map has queued. The server
        // config follows that pass, inserted before a `wait` tail.
        let startup_server_cfg = self.take_server_cfg();
        let elapsed = started.elapsed();
        let next = self.after_map()?;
        let Boot {
            mut loader,
            mut server,
            network,
            log,
            ..
        } = self;
        if self.stats {
            log(
                Level::Info,
                &format!(
                    "tinyhlds: loaded maps/{map}.bsp in {:.1} ms: {} edicts, {} spawn points, {} precached models, {} unhandled entities",
                    elapsed.as_secs_f64() * 1e3,
                    server.sv.edicts.num_edicts,
                    server.game.state.spawn_points.len(),
                    server.sv.models.len(),
                    server.game.state.unknown.values().sum::<u32>(),
                ),
            );
        }
        let signon = loader.signon(&server)?;
        // A level change loads through the same loader, with the user messages the first
        // map registered, so the next map keeps their ids.
        loader.user_msgs = server.sv.user_msgs.clone();
        let console = ConsoleRun {
            console: std::mem::take(&mut server.console),
            lines,
            files: loader.fs.clone(),
            log: Arc::clone(&log),
            version: self.view.version.clone(),
            product: self.view.product.clone(),
            local_address: Arc::clone(&self.view.local_address),
        };
        let (bound, dedicated) = {
            let network = network
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (network.bound, network.options.dedicated)
        };
        let info = {
            let mut info = server_info(&loader, &server.cvars, map, &self.view, bound);
            let name = std::mem::take(&mut info.game_description);
            info.game_description =
                gs_hooks::net::game_description::dispatch_split(&mut server, &name, |_, name| {
                    name.to_string()
                });
            info
        };
        if !dedicated
            && network
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .sockets
                .is_open()
        {
            log(
                Level::Info,
                &format!(
                    "tinyhlds: {} on {bound} (protocol 48), listening for queries",
                    info.hostname
                ),
            );
        }
        let slots = Arc::clone(&loader.slots);
        let game_dir = loader.game.clone();
        loader.network = Some(Arc::clone(&network));
        loader.log = Some(Arc::clone(&log));
        let switch: MapLoaderFn<Game> = Box::new(
            move |change: &LevelChange,
                  old: &Game,
                  hooks,
                  engine_hooks,
                  cvars,
                  random,
                  MapLoadConsole {
                      console,
                      replies_before_close,
                  }| {
                loader.switch(
                    change,
                    old,
                    hooks,
                    engine_hooks,
                    cvars,
                    random,
                    MapLoadConsole {
                        console,
                        replies_before_close,
                    },
                )
            },
        );
        let cfg = Config {
            bind: bound,
            info,
            ticrate: self.ticrate,
            max_fps: self.max_fps,
            net_sleep: self.net_sleep,
            update: UpdateRates {
                max_updaterate: server.cvars.float(CvarRef::Name("sv_maxupdaterate")),
                min_updaterate: server.cvars.float(CvarRef::Name("sv_minupdaterate")),
            },
            pin_sim: self.pin_sim,
            send_workers: self.send_workers,
            steam: self.steam,
            stats: self.stats,
            hlds_timing: self.hlds_timing,
            game_dir,
            signon,
            debug: self.debug,
            plugins: Some(self.plugins),
            console: Some(console),
            map_loader: Some(switch),
            slots,
            ip_filters: self.view.filters,
            idle: self.idle,
            startup_network,
            startup_server_cfg,
            loaded_game,
        };
        let sockets = network
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sockets
            .clone();
        Ok((sockets, cfg, server.into_game_side(), next))
    }

    /// Makes the server without a map that follows a `shutdownserver`: the program's own state
    /// comes from here, the rest from what the map leaves.
    fn after_map(&self) -> Result<Next, String> {
        let mut loader = self.loader.after_map();
        loader.slots = Arc::clone(&self.loader.slots);
        let mut view = SvView {
            max_clients: self.view.max_clients,
            version: self.view.version.clone(),
            product: self.view.product.clone(),
            build: self.view.build,
            local_address: Arc::clone(&self.view.local_address),
            filters: Arc::clone(&self.view.filters),
            ..SvView::default()
        };
        let (start, challenges) = (self.idle.start, self.idle.challenges);
        let (ticrate, max_fps, pin_sim) = (self.ticrate, self.max_fps, self.pin_sim);
        let network = Arc::clone(&self.network);
        let (send_workers, stats, debug) = (self.send_workers, self.stats, self.debug);
        let (net_sleep, hlds_timing) = (self.net_sleep, self.hlds_timing);
        let steam = self.steam;
        let log = Arc::clone(&self.log);
        Ok(Box::new(move |left| {
            let run = left.console?;
            view.max_clients = left.max_clients;
            loader.max_players = left.max_clients as u8;
            let game = left.side.game.for_next_map(false);
            let mut server =
                Server::with_parts(game, left.side.hooks, left.side.cvars, left.side.random);
            server.engine_hooks = left.side.engine_hooks;
            server.console = run.console;
            server.slots = Arc::clone(&loader.slots);
            server.sv.user_msgs = left.user_msgs.into();
            let boot = Boot {
                loader,
                server,
                plugins: left.plugins?,
                network,
                view,
                game_loaded: true,
                map: None,
                saved_game: None,
                ad_file: None,
                server_cfg_queued: true,
                startup_network_pending: false,
                idle: Idle::resume(
                    start,
                    left.clock,
                    challenges,
                    left.rcon,
                    left.host_stats,
                    left.host_frametime,
                    left.split_seq
                        .expect("a running server carries its split sequence into idle"),
                ),
                ticrate,
                max_fps,
                net_sleep,
                hlds_timing,
                pin_sim,
                send_workers,
                steam,
                stats,
                debug,
                log,
            };
            Some((Box::new(boot), run.lines))
        }))
    }
}

/// `-condebug` counts from here on. The `condebug` command is one of `Console`'s own.
fn con_init(con_debug: &AtomicBool, condebug: bool, cvars: &mut Cvars) {
    con_debug.store(condebug, Ordering::Relaxed);
    cvars.con_dprintf("Console initialized.\n");
}

/// Sys_Printf shows the line on the console alone.
fn init_authentication(log: &Sink) {
    log(Level::Redirected, "STEAM Auth Server\r");
}

/// The cvars that the original sets from its options, before any command runs.
fn set_start_cvars(cvars: &mut Cvars, max_players: u8, hlds: &Hlds) {
    let mut set = |name, value| cvars.set_float(CvarRef::Name(name), value);
    // SV_SetMaxclients.
    set("deathmatch", if max_players >= 2 { 1.0 } else { 0.0 });
    // Host_Init. sv_cheats follows in SV_Init, after Con_Init.
    if hlds.dev {
        set("developer", 1.0);
    }
    // NET_Init.
    if let Some(port) = hlds.hostport {
        set("hostport", port);
    }
    if let Some(window) = hlds.clockwindow {
        set("clockwindow", window);
    }
}

/// The size of the engine's heap: `-heapsize` in kilobytes and `-minmemory`. This server takes
/// no block of that size, so it only shows in the developer console.
fn heap_bytes(heapsize: Option<i32>, minmemory: bool) -> i32 {
    const DEFAULT: i32 = 0x280_0000;
    const MINIMUM: i32 = 0x0e0_0000;
    const MAXIMUM: i32 = 0x800_0000;
    if minmemory {
        return MINIMUM;
    }
    match heapsize.map_or(0, |kilobytes| kilobytes.saturating_mul(1024)) {
        bytes if bytes < MINIMUM => DEFAULT,
        bytes => bytes.min(MAXIMUM),
    }
}

/// `log`, which also writes the console text to `path` while `on` is set. No text reaches the 8191
/// bytes of the original buffer: Con_Printf cuts at 4095 before it.
fn with_debug_log(log: &Sink, path: PathBuf, on: &Arc<AtomicBool>) -> Sink {
    let (log, on) = (Arc::clone(log), Arc::clone(on));
    Arc::new(move |level, text: &str| {
        log(level, text);
        let end: &[u8] = match level {
            Level::Info => b"\n",
            Level::InfoOpen => b"",
            _ => return,
        };
        if on.load(Ordering::Relaxed) {
            let file = OpenOptions::new().append(true).create(true).open(&path);
            // A failed write is dropped, as FS_FPrintf drops it.
            let _ = file.and_then(|mut file| file.write_all(&[&*text.raw(), end].concat()));
        }
    })
}

/// The game that the server browser shows, by the name of the game folder.
fn game_description(folder: &str) -> &'static str {
    if folder.eq_ignore_ascii_case("czero") {
        "Condition Zero"
    } else {
        "Counter-Strike"
    }
}

/// The A2S_INFO fields at the start. The running server sends the ones that change.
fn server_info(
    loader: &MapLoader,
    cvars: &Cvars,
    map: &str,
    view: &SvView,
    bound: SocketAddrV4,
) -> ServerInfo {
    let live = LiveInfo::read(cvars, map, loader.max_players);
    let folder = loader.folder();
    ServerInfo {
        hostname: live.hostname,
        map: live.map,
        game_description: game_description(&folder).to_string(),
        folder,
        max_players: loader.max_players,
        visible_max_players: live.visible_max_players,
        password: live.password,
        port: bound.port(),
        bind: bound.to_string(),
        version: view.version.clone(),
        // Set by server::run from the cvar store.
        rules: Vec::new(),
    }
}

/// The native plugins the features compile in, loaded in this order.
// Each push is behind a feature, so the list cannot be one vec![].
#[allow(unused_mut, clippy::vec_init_then_push)]
fn native_plugins() -> Vec<Box<dyn Plugin<Game>>> {
    let mut list: Vec<Box<dyn Plugin<Game>>> = Vec::new();
    #[cfg(feature = "example-hello")]
    list.push(Box::new(example_hello::Hello::new()));
    #[cfg(feature = "example-touchlog")]
    list.push(Box::new(example_touchlog::TouchLog::new()));
    list
}

/// Loads every `*.lua` in `dir` as a script plugin, in file name order, through the
/// same host as the native plugins. A file that cannot be read or is refused is logged
/// and skipped; the server keeps running.
#[cfg(feature = "scripts")]
fn load_scripts(dir: &Path, plugins: &mut PluginHost<Game>, server: &mut Server<Game>, log: &Sink) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log(
                Level::Error,
                &format!("tinyhlds: cannot read scripts dir {}: {e}", dir.display()),
            );
            return;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "lua"))
        // A `.d.lua` file only describes a library for editors.
        .filter(|p| !gs_proto::text::of_os(p).ends_with(".d.lua"))
        .collect();
    files.sort();
    for path in files {
        let name = path
            .file_stem()
            .map(|s| gs_proto::text::of_os(&s).into_owned())
            .unwrap_or_default();
        let loaded = gs_script::ScriptPlugin::from_file(&name, &path)
            .map_err(|e| format!("cannot read: {e}"))
            .and_then(|script| {
                let mut eng = LoadApi {
                    random: &mut server.random,
                    sv: &mut server.sv,
                    hooks: &server.engine_hooks,
                    cvars: &mut server.cvars,
                    console: &mut server.console,
                };
                plugins.load(
                    Box::new(script),
                    &mut server.game_hooks,
                    &mut eng,
                    Some(server.game.combat_hooks_mut()),
                )
            });
        match loaded {
            Ok(_) => log(
                Level::Info,
                &format!("tinyhlds: script {name} loaded from {}", path.display()),
            ),
            Err(e) => log(
                Level::Error,
                &format!("tinyhlds: script {} skipped: {e}", path.display()),
            ),
        }
    }
}

/// Loads every `*.so` in `dir` as a C ABI plugin, in file name order, through the same
/// host as the native plugins. A file that cannot be opened or is refused is logged and
/// skipped; the server keeps running.
#[cfg(feature = "dynplugins")]
fn load_dynplugins(
    dir: &Path,
    plugins: &mut PluginHost<Game>,
    server: &mut Server<Game>,
    log: &Sink,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log(
                Level::Error,
                &format!("tinyhlds: cannot read plugins dir {}: {e}", dir.display()),
            );
            return;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "so"))
        .collect();
    files.sort();
    for path in files {
        let loaded = gs_mod::DynPlugin::open(&path).and_then(|plugin| {
            let mut eng = LoadApi {
                random: &mut server.random,
                sv: &mut server.sv,
                hooks: &server.engine_hooks,
                cvars: &mut server.cvars,
                console: &mut server.console,
            };
            plugins.load(
                Box::new(plugin),
                &mut server.game_hooks,
                &mut eng,
                Some(server.game.combat_hooks_mut()),
            )
        });
        match loaded {
            Ok(_) => log(
                Level::Info,
                &format!("tinyhlds: C plugin {} loaded", path.display()),
            ),
            Err(e) => log(
                Level::Error,
                &format!("tinyhlds: C plugin {} skipped: {e}", path.display()),
            ),
        }
    }
}

/// Loads maps into a server: the game folder, its file system, and the player slot count.
/// `start` uses it for the first map; the sim thread keeps one for map changes.
struct MapLoader {
    game: PathBuf,
    fs: GameFs,
    /// SV_InitDeltas reads these before the first map; level changes keep the same tables.
    deltas: Vec<Delta>,
    /// The original game encoder statics persist while this process loads later maps.
    encoder_init: Arc<EncoderInit>,
    max_players: u8,
    /// The user messages the game registered. They outlive a map, as the original keeps them.
    user_msgs: UserMsgs,
    /// The engine's table of models, which lasts from map to map.
    mod_known: gs_engine::mod_known::ModKnown,
    /// The client slots of the running server, for the fake clients the game adds in a load.
    slots: Arc<SlotPool>,
    /// Dedicated NET_Config state, installed when this loader becomes a running map loader.
    network: Option<Arc<Mutex<Network>>>,
    /// The server console sink for NET_IPSocket diagnostics on later map spawns.
    log: Option<Sink>,
}

impl MapLoader {
    fn new(game: &Path, fs: GameFs, max_players: u8) -> Result<Self, String> {
        Ok(MapLoader {
            game: game.to_path_buf(),
            deltas: load_delta_tables(&fs)?,
            fs,
            encoder_init: Arc::default(),
            max_players,
            user_msgs: UserMsgs::default(),
            mod_known: Default::default(),
            slots: Arc::default(),
            network: None,
            log: None,
        })
    }

    /// The loader after `shutdownserver`: the original process keeps its initialized delta tables.
    fn after_map(&self) -> Self {
        MapLoader {
            game: self.game.clone(),
            fs: self.fs.clone(),
            deltas: self.deltas.clone(),
            encoder_init: Arc::clone(&self.encoder_init),
            max_players: self.max_players,
            user_msgs: UserMsgs::default(),
            mod_known: Default::default(),
            slots: Arc::default(),
            network: None,
            log: None,
        }
    }

    /// The level change load: reads `maps/<map>.bsp`, builds a fresh game around the
    /// hooks and cvars the sim thread holds, and spawns and activates the map. The hooks
    /// and cvars come back with the error on failure, so the old map can keep them.
    /// `console` is the running server's, for the command text the game runs during the load.
    /// The plugins' map_start runs after this, on the sim thread.
    #[allow(clippy::too_many_arguments)] // The arguments of MapLoaderFn.
    fn switch(
        &mut self,
        change: &LevelChange,
        old: &Game,
        hooks: GameHooks<Game>,
        engine_hooks: EngineHooks,
        cvars: Cvars,
        random: EngineRandom,
        MapLoadConsole {
            console,
            replies_before_close,
        }: MapLoadConsole<'_>,
    ) -> Result<(GameSide<Game>, SignonData), Box<SwitchFailure>> {
        let network = Arc::clone(
            self.network
                .as_ref()
                .expect("a running map loader has NET_Config state"),
        );
        let log = Arc::clone(
            self.log
                .as_ref()
                .expect("a running map loader has the console sink"),
        );
        let (map, keep_globals) = match change {
            LevelChange::Map(map) | LevelChange::Restart(map) => (map, false),
            LevelChange::Changelevel(map) | LevelChange::Changelevel2 { map, .. } => (map, true),
            LevelChange::Load { map, .. } => (map, false),
            LevelChange::Reload => unreachable!("the sim thread runs the reload itself"),
        };
        if let LevelChange::Load { one_slot: true, .. } = change {
            self.max_players = 1;
        }
        let file = match self.read(map) {
            Ok(file) => file,
            Err(e) => return Err(Box::new((hooks, engine_hooks, cvars, random, e.into()))),
        };
        let mut server = Server::with_parts(old.for_next_map(keep_globals), hooks, cvars, random);
        server.engine_hooks = engine_hooks;
        if let LevelChange::Load { globals, .. } = change {
            load_game(&mut server, globals);
        }
        if let LevelChange::Changelevel2 { startspot, .. } = change {
            server.set_start_spot(startspot.clone());
        }
        server.sv.user_msgs = self.user_msgs.clone();
        server.slots = Arc::clone(&self.slots);
        std::mem::swap(&mut server.console, console);
        let loaded = (|| -> Result<SignonData, MapLoadError> {
            // SV_SpawnServer opens its log and prints its header before NET_Config, before the game
            // DLL loads the new map or its config.
            self.begin_spawn(&mut server, map);
            let opened = network
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .configure(
                    self.max_players > 1,
                    &mut server.cvars,
                    &log,
                    Some(replies_before_close),
                )
                .map_err(|error| {
                    if error.fatal {
                        MapLoadError::Fatal(error.text)
                    } else {
                        MapLoadError::Recoverable(error.text)
                    }
                })?;
            if opened {
                let network = network
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                log(
                    Level::Info,
                    &format!(
                        "tinyhlds: {} on {} (protocol 48), listening for queries",
                        server.cvars.string(CvarRef::Name("hostname")),
                        network.bound
                    ),
                );
            }
            self.spawn_after_network(&mut server, map, &file, |server| {
                if matches!(change, LevelChange::Changelevel2 { .. }) {
                    new_unit(server, &self.fs);
                }
            })
            .map_err(MapLoadError::Recoverable)?;
            self.signon(&server).map_err(MapLoadError::Recoverable)
        })();
        std::mem::swap(&mut server.console, console);
        match loaded {
            Ok(data) => {
                self.user_msgs = server.sv.user_msgs.clone();
                Ok((server.into_game_side(), data))
            }
            Err(e) => {
                let side = server.into_game_side();
                Err(Box::new((
                    side.hooks,
                    side.engine_hooks,
                    side.cvars,
                    side.random,
                    e,
                )))
            }
        }
    }

    /// The name of the game folder.
    fn folder(&self) -> String {
        self.game
            .file_name()
            .map(|s| gs_proto::text::of_os(&s).into_owned())
            .unwrap_or_default()
    }

    /// Reads `maps/<map>.bsp` from the game folders.
    fn read(&self, map: &str) -> Result<Vec<u8>, String> {
        let rel = format!("maps/{map}.bsp");
        self.fs
            .read(&rel)
            .map_err(|e| format!("cannot read {rel}: {e}"))
    }

    /// The log header at the start of `SV_SpawnServer`, before its NET_Config call.
    fn begin_spawn(&self, server: &mut Server<Game>, map: &str) {
        server.sv.mod_known = self.mod_known.clone();
        server.begin_spawn_server(map);
    }

    /// Loads the decals, then does the part of `SV_SpawnServer` after NET_Config.
    fn spawn_after_network(
        &self,
        server: &mut Server<Game>,
        map: &str,
        file: &[u8],
        spawned: impl FnOnce(&mut Server<Game>),
    ) -> Result<(), String> {
        server
            .load_decals(&self.fs)
            .map_err(|e| format!("cannot load decals: {e}"))?;
        // After NET_Config.
        if server.cvars.string(CvarRef::Name("hostname")).is_empty() {
            let name = game_description(&self.folder());
            server.cvars.set_string(CvarRef::Name("hostname"), name);
        }
        // SignonServer encodes SV_CreateBaseline after this loader returns. Preserve the original
        // order of encoder diagnostics before SV_ActivateServer's final map-start lines.
        server.defer_start_log();
        server
            .spawn_server_after_log(map, file, usize::from(self.max_players), &self.fs)
            .map_err(|e| format!("cannot load maps/{map}.bsp: {e}"))?;
        spawned(server);
        server.activate();
        Ok(())
    }

    /// The sign-on data of the spawned map. Built after `map_start`, which may change the
    /// precache lists.
    fn signon(&self, server: &Server<Game>) -> Result<SignonData, String> {
        let mut data = SignonData {
            consistency_files: (server.sv.consistency.entries().iter())
                .map(|e| e.name.clone())
                .collect(),
            map_crc: server.sv.map_crc,
            client_dll_md5: server.sv.client_dll_md5,
            mod_known: server.sv.mod_known.clone(),
            cd_audio_track: server.sv.cd_audio_track,
            user_msgs: server.sv.user_msgs.iter().cloned().collect(),
            deltas: self.deltas.clone(),
            encoder_init: Arc::clone(&self.encoder_init),
            movevars: Movevars::from_cvars(&server.cvars),
            resources: Arc::from(server.sv.resources.clone()),
            consistency_count: server.sv.consistency_count,
            filecheck: server.sv.filecheck.clone(),
            download_url: String::new(), // sv_downloadurl is unset
            baselines: server.sv.baselines.clone(),
            edicts: server.sv.edicts.clone(),
            world: server.sv.world.clone(),
            precache: server.sv.precache(),
            activation: Activation::of(&server.sv),
        };
        data.activation.deferred_start_log = true;
        let cfg = server.cvars.string(CvarRef::Name("mapchangecfgfile"));
        data.activation.deferred_mapchange_cfg = (!cfg.is_empty()).then(|| cfg.to_owned());
        Ok(data)
    }
}

/// The new map of `changelevel2` came from its BSP file, so it starts a unit: with `sv_newunit`
/// set, the saved levels go. SV_ActivateServer then clears the cvar.
fn new_unit(server: &mut Server<Game>, fs: &GameFs) {
    if server.cvars.float(CvarRef::Name("sv_newunit")) != 0.0 {
        let mut out = String::new();
        gs_engine::svcmd::clear_save_directory(&mut server.cvars, fs, &mut out);
    }
}

/// What LoadEntityDLLs says and refuses. The game itself is part of the program.
fn load_entity_dlls(cvars: &mut Cvars, fs: &GameFs, folder: &str) -> Result<(), String> {
    let liblist = fs.liblist();
    if let Some(size) = liblist.size {
        if size == 0 || size > LIBLIST_MAX {
            // Sys_Error.
            return Err(format!(
                "LoadEntityDLLs: Game listing file size is bogus [liblist.gam: size {size}]"
            ));
        }
    }
    let is_mod = liblist.is_mod || !folder.eq_ignore_ascii_case("valve");
    if let Some(library) = &liblist.dll {
        if library.ends_with(".so") {
            cvars.con_dprintf(&format!("\nAdding:  {folder}/{library}\n"));
        } else {
            cvars.con_dprintf(&format!("Skipping non-dll:  {library}\n"));
        }
    }
    let kind = if is_mod { "mod" } else { "game" };
    let description = game_description(folder);
    cvars.con_dprintf(&format!("Dll loaded for {kind} {description}\n"));
    Ok(())
}

/// GameDLLInit: the game registers its cvars and runs game_init.cfg. Once per process. `Boot`
/// performs the original calls before and after this game-DLL boundary, including the initial
/// command buffer execution, networking setup and the player-hull/encoder installation.
fn game_init(server: &mut Server<Game>) {
    let mut eng = LoadApi {
        random: &mut server.random,
        sv: &mut server.sv,
        hooks: &server.engine_hooks,
        cvars: &mut server.cvars,
        console: &mut server.console,
    };
    server.game.game_init(&mut eng);
}

/// The commands of the game while no map runs: the DLL answers them from GameDLLInit on. Only
/// `game` does a thing then, the others need the rules or the bots of a map.
fn game_without_map<'a>(
    loaded: bool,
    game: &'a mut Game,
    random: &'a mut EngineRandom,
    sv: &'a mut gs_engine::spawn::Sv,
    hooks: &'a EngineHooks,
    console: &'a mut Console,
) -> impl FnMut(&mut Cvars, HostAsk<'_>, &mut ServerCommands) -> bool + 'a {
    move |cvars, ask, _| {
        let HostAsk::Command(args) = ask else {
            return false;
        };
        let words = args.words();
        let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
        let known = |w: &&str| w.eq_ignore_ascii_case("game");
        if !loaded || !words.first().is_some_and(known) {
            return false;
        }
        let mut eng = LoadApi {
            random: &mut *random,
            sv: &mut *sv,
            hooks,
            cvars,
            console: &mut *console,
        };
        game.console_command(&mut eng, &words)
    }
}

/// Runs each `+name value` entry in command-line order, as the lines stuffcmds builds: a cvar is
/// set to the value, and a console command runs as the line `name value` through `console`, its
/// text going to `out`. `map` and `maxplayers` are neither here; check_pairs reads them. Returns
/// the names that are neither a cvar nor a command, which the caller reports and then ignores.
fn apply_command_line(
    store: &mut Cvars,
    console: &mut Console,
    files: Option<&GameFs>,
    pairs: &[(String, String)],
    out: &mut String,
) -> Vec<String> {
    let mut unknown = Vec::new();
    for (name, value) in pairs {
        if matches!(name.as_str(), "map" | "maxplayers") {
            continue;
        }
        if store.set_string(CvarRef::Name(name), value).is_some() {
            continue;
        }
        if !console.has_command(name) {
            unknown.push(name.clone());
            continue;
        }
        let mut env = Env {
            cvars: store,
            files,
            out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, &format!("{name} {value}\n").raw());
        console.execute(&mut env);
    }
    unknown
}

/// The datagram workers when `--send-workers` is not given: the cores less two, for the
/// net and sim threads, but at most two. A 32-player frame is too little work for more:
/// each extra thread then costs more CPU in wakes than it takes off the frame.
fn default_send_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .saturating_sub(2)
        .clamp(1, 2)
}

/// Checks an embedder's pairs, and returns the map and the slots they name.
fn check_pairs(game: &Path, pairs: &[(String, String)]) -> Result<(String, u8), String> {
    let mut map = String::new();
    let mut max_players = DEFAULT_MAX_PLAYERS;
    for (name, value) in pairs {
        match name.as_str() {
            "hostname" => {
                if value.len() > 64 || value.bytes().any(|b| b < 0x20) {
                    return Err("hostname must be at most 64 printable bytes".into());
                }
            }
            "map" => {
                if !valid_map_name(value) {
                    return Err(format!("bad map name {value}"));
                }
                map = value.clone();
            }
            "maxplayers" => max_players = parse_range(name, value, 1, 32)?,
            "sv_visiblemaxplayers" => {
                parse_range(name, value, 1, 32)?;
            }
            "max_queries_sec" | "max_queries_sec_global" | "max_queries_window" => {
                parse_f32(name, value)?;
            }
            "sv_maxupdaterate" | "sv_minupdaterate" => {
                parse_rate(name, value)?;
            }
            _ => {}
        }
    }
    if map.is_empty() {
        return Err("+map NAME is required".into());
    }
    let bsp = game
        .join("maps")
        .join(gs_proto::text::path(&format!("{map}.bsp")));
    if !bsp.is_file() {
        return Err(format!("map not found: {}", bsp.display()));
    }
    Ok((map, max_players))
}

fn valid_map_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn parse_range(name: &str, value: &str, lo: u8, hi: u8) -> Result<u8, String> {
    value
        .parse::<u8>()
        .ok()
        .filter(|v| (lo..=hi).contains(v))
        .ok_or_else(|| format!("{name} must be {lo}..{hi}, got {value}"))
}

/// An update rate cvar: zero removes its bound, as in SV_CheckUpdateRate.
fn parse_rate(name: &str, value: &str) -> Result<f32, String> {
    value
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| format!("{name} must be a number of at least 0, got {value}"))
}

fn parse_f32(name: &str, value: &str) -> Result<f32, String> {
    value
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| format!("{name} must be a positive number, got {value}"))
}

#[cfg(test)]
#[path = "../../gs-engine/tests/common/save_writer.rs"]
mod save_writer;

#[cfg(test)]
mod tests {
    use super::*;
    use gs_hooks::actions::{Action, Begin, Reply};
    use std::sync::atomic::AtomicU32;

    #[cfg(unix)]
    use libc::{EACCES, EADDRINUSE};
    /// WSAEACCES and WSAEADDRINUSE.
    #[cfg(windows)]
    const EACCES: i32 = 10013;
    #[cfg(windows)]
    const EADDRINUSE: i32 = 10048;

    #[test]
    fn socket_open_silences_only_the_cxx_unsupported_protocol_errors() {
        let unsupported = || io::Error::from_raw_os_error(EAFNOSUPPORT);
        assert!(silent_socket_error(&net::ServerSocketError::Socket(
            unsupported()
        )));
        assert!(!silent_socket_error(&net::ServerSocketError::Socket(
            io::Error::from_raw_os_error(EACCES)
        )));
        assert!(tos_option_was_reached(
            true,
            &net::ServerSocketError::Bind(io::Error::from_raw_os_error(EADDRINUSE))
        ));
        assert!(!tos_option_was_reached(
            true,
            &net::ServerSocketError::Broadcast(io::Error::from_raw_os_error(EACCES))
        ));
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    /// Con_Printf writes redirected text to the console alone.
    #[test]
    fn the_debug_log_leaves_out_redirected_text() {
        let path = std::env::temp_dir().join(format!("tinyhlds-condebug-{}", std::process::id()));
        let shown = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&shown);
        let sink: Sink = Arc::new(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        let log = with_debug_log(&sink, path.clone(), &Arc::new(AtomicBool::new(true)));
        log(Level::Info, "kept");
        log(Level::Redirected, "left out");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(text, "kept\n");
        assert_eq!(shown.load(Ordering::Relaxed), 2);
    }

    /// Con_Printf adds no line end, and its 4096-byte buffer takes the line end of a long text with
    /// it.
    #[test]
    fn a_text_without_a_line_end_gets_none_in_the_debug_log() {
        let path = std::env::temp_dir().join(format!("tinyhlds-open-{}", std::process::id()));
        let sink: Sink = Arc::new(|_, _| {});
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: std::env::temp_dir(),
            game: "cstrike".into(),
            version: "1.1.2.7".into(),
            max_clients: 8,
            con: with_debug_log(&sink, path.clone(), &Arc::new(AtomicBool::new(true))),
        });
        cvars.log_mut().print("motd:");
        cvars.log_mut().print("a\nb");
        cvars.log_mut().print("c\n");
        cvars.log_mut().print(&format!("{}\n", "x".repeat(4095)));
        cvars.log_mut().print("next\n");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(text, format!("motd:a\nbc\n{}next\n", "x".repeat(4095)));
    }

    /// The start-up console must replay a Local Con_DPrintf as stdout-only, rather than as
    /// qconsole.log input.
    #[test]
    fn startup_console_keeps_developer_echo_stdout_only() {
        let levels = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&levels);
        let log: Sink = Arc::new(move |level, line| {
            seen.lock().unwrap().push((level, line.to_owned()));
        });
        let mut boot =
            try_boot("tinyhlds-startup-console", "", &[("gfx.wad", "WAD3")], &log).expect("starts");
        levels.lock().unwrap().clear();
        boot.server
            .console
            .queue(b"mp_logfile 0\nlog on\ndeveloper 1\nsv_gravity 555\n");
        boot.run_console();
        let got = levels.lock().unwrap().clone();
        assert!(
            got.iter().any(|(level, line)| *level == Level::Info
                && line.contains("Server cvar \"sv_gravity\" = \"555\"")),
            "Log_Printf reaches the debug-log channel: {got:?}"
        );
        assert_eq!(
            got.iter()
                .filter(|(_, line)| line == "\"sv_gravity\" changed to \"555\"")
                .collect::<Vec<_>>(),
            [&(
                Level::Redirected,
                "\"sv_gravity\" changed to \"555\"".to_owned()
            )],
            "Con_DPrintf stays stdout-only: {got:?}"
        );
    }

    /// With -dev, NET_Init's base-networking diagnostic comes before SV_Init. Host_Init then sets
    /// sv_version after SV_Init, so its FCVAR_SERVER change echoes after the delta line, and
    /// sv_cheats's echo before it.
    #[test]
    fn dev_start_echoes_sv_cheats_before_deltas_and_sv_version_after() {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("dev-start-echoes");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/delta.lst"),
            dir.join("delta.lst"),
        )
        .unwrap();
        std::fs::write(dir.join("gfx.wad"), "WAD3").unwrap();
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line: &str| kept.lock().unwrap().push(line.to_string()));
        let opts = Options {
            game: Some(dir.clone()),
            port: Some(0),
            ip: Some(Ipv4Addr::LOCALHOST),
            hlds: Some(Hlds {
                max_players: 6,
                dev: true,
                condebug: true,
                ..Hlds::default()
            }),
            ..Options::default()
        };
        let boot = Boot::new(&opts, &log, EngineRandom::seeded(1)).expect("starts");
        let got = lines.lock().unwrap().clone();
        let at = |prefix: &str| got.iter().position(|line| line.starts_with(prefix));
        let networking = at("Base networking initialized.");
        let cheats = at("\"sv_cheats\" changed to \"1\"");
        let deltas = at("Initializing deltas");
        let version = at("\"sv_version\" changed to \"");
        assert!(
            networking.is_some() && cheats.is_some() && deltas.is_some() && version.is_some(),
            "{got:?}"
        );
        assert!(
            at("Console initialized.") < networking && networking < cheats,
            "{got:?}"
        );
        assert!(cheats < deltas && deltas < version, "{got:?}");
        // Host_Init, with Sys_InitMemory's default size.
        assert!(version < at("40.0 Mb heap"), "{got:?}");
        let qconsole = std::fs::read_to_string(dir.join("qconsole.log")).unwrap_or_default();
        assert!(
            !qconsole.contains("Base networking initialized."),
            "Linux Con_DPrintf does not enter qconsole.log: {qconsole:?}"
        );
        drop(boot);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The console lines of a start: Host_Version's, the developer heap line and
    /// Sys_InitAuthentication's, which comes before the `+` commands run and stays out of
    /// qconsole.log.
    #[test]
    fn the_start_prints_the_version_heap_and_auth_lines() {
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&got);
        let log: Sink =
            Arc::new(move |level, line: &str| kept.lock().unwrap().push((level, line.to_string())));
        let files = [("gfx.wad", "WAD3"), ("steam.inf", "PatchVersion=1.1.2.7\n")];
        let boot = try_boot("tinyhlds-start-lines", "echo typed\n", &files, &log).expect("starts");
        let got = got.lock().unwrap().clone();
        let at = |level: Level, line: &str| {
            got.iter()
                .position(|(l, text)| *l == level && text == line)
                .unwrap_or_else(|| panic!("no {line:?} in {got:?}"))
        };
        let protocol = at(Level::Info, "Protocol version 48");
        let exe = at(Level::Info, "Exe version 1.1.2.7/Stdio (valve)");
        let built = at(
            Level::Info,
            &format!("Exe build: not recorded ({})", build_number()),
        );
        let auth = at(Level::Redirected, "STEAM Auth Server\r");
        let typed = at(Level::Info, "typed ");
        assert!(
            protocol < exe && exe < built && built < auth && auth < typed,
            "{got:?}"
        );
        drop(boot);
    }

    /// Sys_InitMemory.
    #[test]
    fn the_heap_size_is_bounded_as_sys_init_memory_bounds_it() {
        assert_eq!(heap_bytes(None, false), 0x280_0000);
        assert_eq!(heap_bytes(Some(1024), false), 0x280_0000);
        assert_eq!(heap_bytes(Some(65536), false), 0x400_0000);
        assert_eq!(heap_bytes(Some(i32::MAX), false), 0x800_0000);
        assert_eq!(heap_bytes(Some(65536), true), 0xe0_0000);
    }

    /// Con_Init: -condebug takes effect after the start-up WADs, and Host_Version's lines are the
    /// first that qconsole.log holds.
    #[test]
    fn the_debug_log_starts_at_con_init() {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!("con-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/delta.lst"),
            dir.join("delta.lst"),
        )
        .unwrap();
        std::fs::write(dir.join("gfx.wad"), "WAD3").unwrap();
        let opts = Options {
            game: Some(dir.clone()),
            port: Some(0),
            ip: Some(Ipv4Addr::LOCALHOST),
            hlds: Some(Hlds {
                max_players: 6,
                condebug: true,
                ..Hlds::default()
            }),
            ..Options::default()
        };
        let log: Sink = Arc::new(|_, _: &str| {});
        let boot = Boot::new(&opts, &log, EngineRandom::seeded(1)).expect("starts");
        let qconsole = std::fs::read_to_string(dir.join("qconsole.log")).unwrap();
        assert!(
            qconsole.starts_with("Protocol version 48\n"),
            "{qconsole:?}"
        );
        assert!(!qconsole.contains("STEAM Auth Server"), "{qconsole:?}");
        drop(boot);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The server before its first map, with a gfx.wad and `files` in its game folder.
    fn boot(name: &str, commands: &str, files: &[(&str, &str)]) -> Boot {
        let files = [&[("gfx.wad", "WAD3")], files].concat();
        let log: Sink = Arc::new(|_, _: &str| {});
        try_boot(name, commands, &files, &log).expect("starts")
    }

    /// `load` with a saved game starts its map as Host_Map does with `loadGame`, as the first map
    /// and as a level change. The file of the map's level is missing here, which LoadGamestate
    /// tells.
    #[test]
    fn a_saved_game_starts_the_first_map_and_a_later_one() {
        use gs_engine::signon::MapLoadConsole;
        use std::sync::Mutex;

        let wad = "WAD3\0\0\0\0\x0c\0\0\0";
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line: &str| sink.lock().unwrap().push(line.to_owned()));
        let files = [("gfx.wad", "WAD3"), ("fonts.wad", wad), ("decals.wad", wad)];
        let mut boot = try_boot("tinyhlds-load-saved-game", "", &files, &log).expect("starts");
        let game = boot.loader.game.clone();
        std::fs::create_dir_all(game.join("maps")).unwrap();
        std::fs::create_dir_all(game.join("SAVE")).unwrap();
        let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        std::fs::copy(
            testdata.join("maps/testroom.bsp"),
            game.join("maps/testroom.bsp"),
        )
        .unwrap();
        std::fs::copy(testdata.join("wads/testmap.wad"), game.join("testmap.wad")).unwrap();
        let mut save = crate::save_writer::Writer::new();
        save.block("GameHeader", &[("mapName", b"testroom\0")]);
        save.block("GLOBAL", &[]);
        std::fs::write(game.join("SAVE/quick.sav"), save.finish(&[])).unwrap();
        boot.server.allow_missing_models();
        let sink = Arc::clone(&lines);
        boot.server.cvars.log_mut().setup(LogSetup {
            game_dir: game.clone(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 1,
            con: Arc::new(move |_, line| sink.lock().unwrap().push(line.to_owned())),
        });

        boot.server.console.queue(b"load quick\n");
        boot.run_console();
        let (map, saved) = boot.take_map().expect("the saved game names a map");
        assert_eq!(map, "testroom");
        boot.saved_game = saved;
        let (_sock, mut cfg, side, _next) = boot
            .load(&map, ConsoleInput::new(mpsc::channel().1))
            .expect("loads");
        assert!(cfg.loaded_game, "the first map starts paused too");
        let text = std::mem::take(&mut *lines.lock().unwrap()).join("\n");
        for line in [
            "Loading game from SAVE/quick.sav...",
            "Loading game from SAVE/testroom.HL1...",
            "ERROR: couldn't open.",
        ] {
            assert!(text.contains(line), "{line}: {text}");
        }
        assert_eq!(
            side.cvars.string(CvarRef::Name("HostMap")),
            "C1A0",
            "no `map` ran"
        );

        let mut console = Console::default();
        let next = cfg.map_loader.as_mut().expect("a loader");
        let change = LevelChange::Load {
            map,
            globals: Vec::new(),
            there: true,
            one_slot: false,
        };
        // The folder holds no model, and the loader of a later map takes no missing one, so
        // this load stops at the first, which comes after the line about the level's file.
        let stopped = next(
            &change,
            &side.game,
            side.hooks,
            side.engine_hooks,
            side.cvars,
            side.random,
            MapLoadConsole {
                console: &mut console,
                replies_before_close: 0,
            },
        );
        assert!(stopped.is_err());
        let text = std::mem::take(&mut *lines.lock().unwrap()).concat();
        assert!(
            text.contains("Loading game from SAVE/testroom.HL1..."),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// Host_Init: only the levels of a saved game go, not the saved game.
    #[test]
    fn the_start_deletes_the_level_files_of_a_saved_game() {
        let files = [("SAVE/de_dust.HL1", ""), ("SAVE/quick.sav", "")];
        let boot = boot("tinyhlds-start-clears-save", "", &files);
        let save = boot.loader.game.join("SAVE");
        assert!(!save.join("de_dust.HL1").exists());
        assert!(save.join("quick.sav").exists());
        let _ = std::fs::remove_dir_all(&boot.loader.game);
    }

    /// Host_Map_f's plugin map_start is after ServerActivate. If activation has reached Sys_Error,
    /// it cannot run the plugin callback.
    #[test]
    fn a_load_fatal_skips_plugin_map_start() {
        use gs_hooks::surface::MsgDest;
        use std::sync::Mutex;

        struct MapStarts(Arc<AtomicU32>);

        impl FrameHost<Game> for MapStarts {
            fn pump(&mut self, _eng: &mut dyn gs_hooks::surface::EngineApi) {}

            fn end_frame(&mut self) {}

            fn meta(&mut self, _args: &[String], _hooks: &mut GameHooks<Game>) -> String {
                String::new()
            }

            fn map_start(&mut self, _eng: &mut dyn gs_hooks::surface::EngineApi) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }

            fn map_end(&mut self, _eng: &mut dyn gs_hooks::surface::EngineApi) {}
        }

        // A server with the test room for its first map.
        let room = |name: &str| {
            let wad = "WAD3\0\0\0\0\x0c\0\0\0";
            let mut boot = boot(name, "", &[("fonts.wad", wad), ("decals.wad", wad)]);
            let game = boot.loader.game.clone();
            std::fs::create_dir_all(game.join("maps")).unwrap();
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/testroom.bsp"),
                game.join("maps/testroom.bsp"),
            )
            .unwrap();
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/wads/testmap.wad"),
                game.join("testmap.wad"),
            )
            .unwrap();
            // The folder holds no model, and a server that misses one stops before the
            // activation.
            boot.server.allow_missing_models();
            boot
        };

        // The control: without a fatal the same load does run map_start.
        let mut calm = room("tinyhlds-load-runs-plugin-map-start");
        let game = calm.loader.game.clone();
        let starts = Arc::new(AtomicU32::new(0));
        calm.plugins = Box::new(MapStarts(Arc::clone(&starts)));
        let _ready = calm
            .load("testroom", ConsoleInput::new(mpsc::channel().1))
            .expect("loads");
        assert_eq!(starts.load(Ordering::Relaxed), 1, "map_start ran");
        let _ = std::fs::remove_dir_all(game);

        let mut boot = room("tinyhlds-load-fatal-skips-plugin-map-start");
        let game = boot.loader.game.clone();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        boot.server.cvars.log_mut().setup(LogSetup {
            game_dir: game.clone(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 1,
            con: Arc::new(move |_, line| sink.lock().unwrap().push(line.to_owned())),
        });
        boot.server
            .game_hooks
            .server_activate
            .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, eng, _| {
                eng.message(MsgDest::Init, 30, &vec![0; gs_engine::messages::SIGNON_CAP]);
                gs_hooks::Status::Ignored
            });
        let starts = Arc::new(AtomicU32::new(0));
        boot.plugins = Box::new(MapStarts(Arc::clone(&starts)));

        let (_sock, cfg, game_side, _next) = boot
            .load("testroom", ConsoleInput::new(mpsc::channel().1))
            .expect("ServerActivate reaches the running server");
        let max_clients = usize::from(cfg.info.max_players);
        let info = gs_engine::signon::SignonInfo {
            hostname: cfg.info.hostname,
            folder: cfg.info.folder,
            map: cfg.info.map,
            max_clients: cfg.info.max_players,
            spawncount: 1,
            fs_root: cfg.game_dir,
            data: cfg.signon,
            debug: cfg.debug,
        };
        let (routes, _events) = mpsc::channel();
        let started = Instant::now();
        let mut server = gs_engine::signon::SignonServer::new(info, max_clients, routes, game_side)
            .with_started(started)
            .with_slots(cfg.slots);
        server.tick(started, &mut Vec::new());
        let stopped = server.into_stopped();

        assert_eq!(stopped.stop, Some(Stop::Fatal));
        assert!(lines.lock().unwrap().concat().contains(
            "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Server Signon Buffer"
        ));
        assert_eq!(
            starts.load(Ordering::Relaxed),
            0,
            "map_start did not run after ServerActivate's fatal"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// What a test asks of the frame host.
    type Ask = Box<dyn FnMut(&mut dyn gs_hooks::surface::EngineApi) -> Vec<Action> + Send>;

    /// A plugin host that queues what `ask` picks and keeps how each action went.
    struct Asks {
        ask: Ask,
        queue: std::collections::VecDeque<Action>,
        /// Set while one of them runs.
        acting: Arc<AtomicBool>,
        ran: Arc<std::sync::Mutex<Vec<Result<(), String>>>>,
    }

    impl FrameHost<Game> for Asks {
        fn pump(&mut self, eng: &mut dyn gs_hooks::surface::EngineApi) {
            self.queue.extend((self.ask)(eng));
        }

        fn next_action(&mut self) -> Option<Action> {
            let next = self.queue.pop_front();
            self.acting.store(next.is_some(), Ordering::Relaxed);
            next
        }

        fn end_action(&mut self, ran: Result<(), String>) {
            self.acting.store(false, Ordering::Relaxed);
            self.ran.lock().unwrap().push(ran);
        }

        fn end_frame(&mut self) {}

        fn meta(&mut self, _args: &[String], _hooks: &mut GameHooks<Game>) -> String {
            String::new()
        }

        fn map_start(&mut self, _eng: &mut dyn gs_hooks::surface::EngineApi) {}

        fn map_end(&mut self, _eng: &mut dyn gs_hooks::surface::EngineApi) {}
    }

    /// The test room on a running server, two frames, with `asks` as its plugins. The
    /// entity allocation writes more than the sign-on holds while `overflow` is set.
    fn frames_with(name: &str, asks: Asks, overflow: Arc<AtomicBool>) -> Option<Stop> {
        run_frames(name, asks, overflow, 2)
    }

    fn run_frames(
        name: &str,
        mut asks: Asks,
        overflow: Arc<AtomicBool>,
        frames: u64,
    ) -> Option<Stop> {
        let wad = "WAD3\0\0\0\0\x0c\0\0\0";
        let mut boot = boot(name, "", &[("fonts.wad", wad), ("decals.wad", wad)]);
        let game = boot.loader.game.clone();
        std::fs::create_dir_all(game.join("maps")).unwrap();
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        std::fs::copy(
            from.join("maps/testroom.bsp"),
            game.join("maps/testroom.bsp"),
        )
        .unwrap();
        std::fs::copy(from.join("wads/testmap.wad"), game.join("testmap.wad")).unwrap();
        boot.server.allow_missing_models();
        boot.server.engine_hooks.ed_alloc.on_pre(
            gs_hooks::PRIORITY_DEFAULT,
            move |_: &mut (), eng, _| {
                if overflow.load(Ordering::Relaxed) {
                    let body = vec![0; gs_engine::messages::SIGNON_CAP];
                    eng.message(gs_hooks::surface::MsgDest::Init, 30, &body);
                }
                gs_hooks::Status::Ignored
            },
        );
        asks.queue.reserve(8);
        boot.plugins = Box::new(asks);
        let (_sock, cfg, game_side, _next) = boot
            .load("testroom", ConsoleInput::new(mpsc::channel().1))
            .expect("the map loads");
        let max_clients = usize::from(cfg.info.max_players);
        let info = gs_engine::signon::SignonInfo {
            hostname: cfg.info.hostname,
            folder: cfg.info.folder,
            map: cfg.info.map,
            max_clients: cfg.info.max_players,
            spawncount: 1,
            fs_root: cfg.game_dir,
            data: cfg.signon,
            debug: cfg.debug,
        };
        let (routes, _events) = mpsc::channel();
        let started = Instant::now();
        let mut server = gs_engine::signon::SignonServer::new(info, max_clients, routes, game_side)
            .with_started(started)
            .with_slots(cfg.slots)
            .with_plugins(cfg.plugins.expect("the plugins"));
        for frame in 1..=frames {
            server.tick(
                started + Duration::from_millis(100 * frame),
                &mut Vec::new(),
            );
        }
        let stop = server.into_stopped().stop;
        let _ = std::fs::remove_dir_all(game);
        stop
    }

    /// Makes an entity of `class`; answers it and the queued spawn of it.
    fn make(eng: &mut dyn gs_hooks::surface::EngineApi, class: &str) -> (u16, Action) {
        let classname = class.to_string();
        let action = Action::CreateEntity { classname };
        match gs_cstrike::actions::begin(eng, action).expect("made") {
            Begin::Queue(spawn, Reply::Int(ent)) => (ent as u16, spawn),
            other => panic!("{other:?}"),
        }
    }

    /// A late precache and a sign-on overflow fail the action that raised them, and the
    /// server goes on. A second spawn of an entity is refused.
    #[test]
    fn a_plugin_action_that_raises_an_error_does_not_stop_the_server() {
        let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
        let acting = Arc::new(AtomicBool::new(false));
        let overflow = Arc::new(AtomicBool::new(false));
        let hostage = Arc::new(std::sync::Mutex::new(None));
        let (seen, armed, running) = (
            Arc::clone(&hostage),
            Arc::clone(&overflow),
            Arc::clone(&acting),
        );
        let mut frame = 0;
        let asks = Asks {
            ask: Box::new(move |eng| {
                frame += 1;
                if frame == 1 {
                    // The room has no hostage, so its model was not precached.
                    let (ent, late) = make(eng, "hostage_entity");
                    *seen.lock().unwrap() = Some((ent, eng.serial(ent)));
                    let (_, fine) = make(eng, "info_target");
                    vec![late, fine.clone(), fine]
                } else {
                    let (ent, serial) = seen.lock().unwrap().expect("made");
                    // Removed, or marked for it until the physics frees it.
                    let kill_me = eng.ent(ent).is_some_and(|v| v.flags & (1 << 30) != 0);
                    assert!(eng.serial(ent) != serial || kill_me, "the hostage stays");
                    let (victim, _) = make(eng, "info_target");
                    armed.store(true, Ordering::Relaxed);
                    vec![Action::SpawnHeadGib { victim }]
                }
            }),
            queue: Default::default(),
            acting: running,
            ran: Arc::clone(&ran),
        };
        let stop = frames_with("tinyhlds-action-raises", asks, overflow);
        assert_eq!(stop, None);
        let ran = ran.lock().unwrap();
        let text = |i: usize| ran[i].clone().err().unwrap_or_default();
        assert!(
            text(0).contains("Precache can only be done in spawn functions"),
            "{ran:?}"
        );
        assert_eq!(ran[1], Ok(()));
        assert!(text(2).contains("has spawned already"), "{ran:?}");
        assert!(text(3).contains("Server Signon Buffer"), "{ran:?}");
    }

    /// The same overflow outside an action is the game's own and stops the server.
    #[test]
    fn an_overflow_outside_a_plugin_action_still_stops_the_server() {
        let overflow = Arc::new(AtomicBool::new(false));
        let armed = Arc::clone(&overflow);
        let asks = Asks {
            ask: Box::new(move |eng| {
                armed.store(true, Ordering::Relaxed);
                eng.create_entity();
                armed.store(false, Ordering::Relaxed);
                Vec::new()
            }),
            queue: Default::default(),
            acting: Default::default(),
            ran: Default::default(),
        };
        let stop = frames_with("tinyhlds-own-overflow", asks, overflow);
        assert_eq!(stop, Some(Stop::Fatal));
    }

    /// Entities with each field at an end of its range, then in each movetype and solid,
    /// go through the physics with no fatal error.
    #[test]
    fn entities_with_extreme_game_data_do_not_stop_the_server() {
        use gs_hooks::actions::Value;
        use gs_hooks::gamedata::{self, Kind, FIELDS};
        use std::sync::atomic::AtomicUsize;

        let wrote = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&wrote);
        let mut frame = 0;
        let mut made = Vec::new();
        let asks = Asks {
            ask: Box::new(move |eng| {
                frame += 1;
                if frame == 1 {
                    let mut spawns = Vec::new();
                    for _ in 0..FIELDS.len() * 2 {
                        let (ent, spawn) = make(eng, "info_target");
                        made.push(ent);
                        spawns.push(spawn);
                    }
                    return spawns;
                }
                if frame == 3 {
                    let movetypes = [0, 4, 5, 6, 8, 9, 10, 11, 12];
                    for (i, &ent) in made.iter().enumerate() {
                        let id = i / 2;
                        let Some(field) = FIELDS.get(id).filter(|f| f.read_only.is_none()) else {
                            continue;
                        };
                        let end = if i % 2 == 0 { field.min } else { field.max };
                        let value = match field.kind {
                            Kind::Num => Value::Num(end as f32),
                            Kind::Vec3 => Value::Vec3([end as f32; 3]),
                            Kind::Int => Value::Int(end as i32),
                            Kind::Ent => Value::Int(i32::from(ent)),
                            Kind::Text => Value::Text(String::new()),
                        };
                        let movetype = gamedata::find("movetype").expect("a row");
                        let solid = gamedata::find("solid").expect("a row");
                        let step = Value::Int(movetypes[i % movetypes.len()]);
                        gamedata::set(eng, ent, movetype, step).expect("a movetype");
                        assert!(
                            gamedata::set(eng, ent, movetype, Value::Int(3)).is_err(),
                            "only a player walks"
                        );
                        gamedata::set(eng, ent, solid, Value::Int(i as i32 % 4)).expect("a solid");
                        // Ends a row does not take (no model, a mask) are refused.
                        if gamedata::set(eng, ent, id, value).is_ok() {
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                Vec::new()
            }),
            queue: Default::default(),
            acting: Default::default(),
            ran: Default::default(),
        };
        let stop = run_frames("tinyhlds-game-data", asks, Default::default(), 12);
        assert_eq!(stop, None);
        let wrote = wrote.load(Ordering::Relaxed);
        assert!(wrote > FIELDS.len(), "{wrote} writes");
    }

    fn try_boot(
        name: &str,
        commands: &str,
        files: &[(&str, &str)],
        log: &Sink,
    ) -> Result<Boot, String> {
        try_boot_with_slots(name, commands, files, 6, log)
    }

    fn try_boot_with_slots(
        name: &str,
        commands: &str,
        files: &[(&str, &str)],
        max_players: u8,
        log: &Sink,
    ) -> Result<Boot, String> {
        let build = std::env::current_exe().unwrap();
        let dir = build.parent().unwrap().parent().unwrap().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/delta.lst"),
            dir.join("delta.lst"),
        )
        .unwrap();
        for (file, text) in files {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), text).unwrap();
        }
        let opts = Options {
            game: Some(dir),
            port: Some(0),
            ip: Some(Ipv4Addr::LOCALHOST),
            hlds: Some(Hlds {
                commands: commands.to_string(),
                max_players,
                ..Hlds::default()
            }),
            ..Options::default()
        };
        Ok(Boot::new(&opts, log, EngineRandom::seeded(1))?)
    }

    /// SV_InitDeltas reads delta.lst before the first map; map changes and a later `shutdownserver`
    /// keep that initialized table set.
    #[test]
    fn delta_tables_are_not_reloaded_for_each_map() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-delta-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/delta.lst"),
            dir.join("delta.lst"),
        )
        .unwrap();
        let loader = MapLoader::new(&dir, GameFs::of_game(&dir), 8).expect("first delta load");
        std::fs::write(dir.join("delta.lst"), "not a delta list").unwrap();
        let server = Server::new(Game::default());
        assert!(loader.signon(&server).is_ok());
        assert!(loader.after_map().signon(&server).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// DELTA_Load's Sys_Error reaches the dedicated console as the engine's fatal line, rather
    /// than a filesystem path from the Rust reader.
    #[test]
    fn a_missing_delta_lst_is_a_fatal_engine_error() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-no-delta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line: &str| kept.lock().unwrap().push(line.to_string()));
        let opts = Options {
            game: Some(dir.clone()),
            hlds: Some(Hlds::default()),
            ..Options::default()
        };
        let error = match Boot::new(&opts, &log, EngineRandom::seeded(1)) {
            Ok(_) => panic!("the missing file must stop the server"),
            Err(error) => error,
        };
        assert!(error.fatal);
        assert_eq!(error.text, "W_LoadWadFile: couldn't load gfx.wad");
        assert_eq!(
            *lines.lock().unwrap(),
            ["FATAL ERROR (shutting down): W_LoadWadFile: couldn't load gfx.wad"]
        );
        assert!(
            std::fs::read_to_string(dir.join("sys_error.log"))
                .unwrap()
                .contains("(map \"(null)\")"),
            "Host_Init reaches Sys_Error before SV_SpawnServer initializes pr_strings"
        );
        let error = match start(opts, Box::new(|_, _| {})) {
            Ok(_) => panic!("a Sys_Error must not start a server"),
            Err(error) => error,
        };
        assert_eq!(
            error, SYS_ERROR_EXIT,
            "the binary takes Sys_Error's exit path"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Host_Init loads the startup WADs and decals, then Con_Init, NET_Init, SV_Init's -dev
    /// sv_cheats echo and SV_InitDeltas emit their developer lines before the delta load fails.
    #[test]
    fn startup_wads_console_and_deltas_precede_the_delta_failure() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-delta-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A header with no lumps is a valid WAD3. The original engine opens decals.wad during
        // Host_Init, so this fixture must contain every startup asset before it can test delta.lst.
        let empty_wad = b"WAD3\0\0\0\0\x0c\0\0\0";
        for name in ["gfx.wad", "fonts.wad", "decals.wad"] {
            std::fs::write(dir.join(name), empty_wad).unwrap();
        }
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line: &str| kept.lock().unwrap().push(line.to_string()));
        let opts = Options {
            game: Some(dir.clone()),
            hlds: Some(Hlds {
                max_players: 6,
                dev: true,
                ..Hlds::default()
            }),
            ..Options::default()
        };
        let error = match Boot::new(&opts, &log, EngineRandom::seeded(1)) {
            Ok(_) => panic!("the missing file must stop the server"),
            Err(error) => error,
        };
        assert!(error.fatal);
        assert_eq!(error.text, "DELTA_Load:  Couldn't load file delta.lst\n");
        assert_eq!(
            *lines.lock().unwrap(),
            [
                "Console initialized.",
                "Base networking initialized.",
                "\"sv_cheats\" changed to \"1\"",
                "Initializing deltas",
                "FATAL ERROR (shutting down): DELTA_Load:  Couldn't load file delta.lst",
                "",
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Host_Init reads gfx.wad and fonts.wad. Only the first wad must be there.
    #[test]
    fn the_server_starts_with_a_gfx_wad_only() {
        let start = |files: &[(&str, &str)]| {
            let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
            let kept = Arc::clone(&lines);
            let log: Sink = Arc::new(move |_, text: &str| kept.lock().unwrap().push(text.into()));
            let end = try_boot("startup-wads", "", files, &log).err();
            let lines: Vec<String> = std::mem::take(&mut lines.lock().unwrap());
            let wads: Vec<String> = lines
                .into_iter()
                .filter(|line| line.contains("W_LoadWadFile"))
                .collect();
            (end, wads)
        };
        let fatal = |text: &str| {
            let line = format!("FATAL ERROR (shutting down): {text}");
            (Some(text.to_string()), vec![line])
        };
        let gfx = ("gfx.wad", "WAD3");
        assert_eq!(start(&[]), fatal("W_LoadWadFile: couldn't load gfx.wad"));
        assert_eq!(
            start(&[("gfx.wad", "WAD2")]),
            fatal("W_LoadWadFile: Wad file gfx.wad doesn't have WAD3 id")
        );
        assert_eq!(
            start(&[gfx, ("fonts.wad", "")]),
            fatal("W_LoadWadFile: Wad file fonts.wad doesn't have WAD3 id")
        );
        let missing = "WARNING:  W_LoadWadFile, couldn't load fonts.wad";
        assert_eq!(start(&[gfx]), (None, vec![missing.to_string()]));
        assert_eq!(start(&[gfx, ("fonts.wad", "WAD3")]), (None, vec![]));
    }

    /// NET_OpenIP calls Sys_Error for a dedicated bind failure, including its independent the
    /// engine-fix error-file row.
    #[test]
    fn a_dedicated_port_failure_is_a_common_sys_error() {
        let name = format!("tinyhlds-net-open-ip-{}", std::process::id());
        let log: Sink = Arc::new(|_, _: &str| {});
        let mut boot = try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log)
            .expect("one-slot Host_InitializeGameDLL leaves TCP/IP closed");
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(&name);
        let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve port");
        let port = held.local_addr().unwrap().port();
        boot.network.lock().unwrap().options.ephemeral_port = false;
        boot.server
            .cvars
            .set_float(CvarRef::Name("hostport"), f32::from(port));

        let error = boot.finish_startup_network("(null)").unwrap_err();
        assert!(error.fatal);
        assert_eq!(
            error.text,
            format!("NET_OpenIP: Couldn't allocate dedicated server IP port {port}.")
        );
        assert!(
            std::fs::read_to_string(dir.join("sys_error.log"))
                .unwrap()
                .contains("(map \"(null)\") NET_OpenIP"),
            "the sys_error file is distinct from the normal server log"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// NET_Config(FALSE), which SV_SpawnServer calls for a one-player map, releases the dedicated
    /// port.
    #[test]
    fn a_one_player_net_config_releases_the_dedicated_port() {
        let name = format!("tinyhlds-one-player-net-config-{}", std::process::id());
        let mut boot = boot(&name, "", &[]);
        let game = boot.loader.game.clone();
        boot.finish_startup_network("(null)")
            .expect("startup opens TCP/IP");
        let addr = boot.network.lock().unwrap().bound;
        boot.config_socket(false, "")
            .expect("NET_Config(FALSE) closes the port");
        UdpSocket::bind(addr).expect("NET_Config(FALSE) released the dedicated port");

        let _ = std::fs::remove_dir_all(game);
    }

    #[test]
    fn a_later_multiplayer_net_config_reopens_the_dedicated_port() {
        let name = format!("tinyhlds-reopen-net-config-{}", std::process::id());
        let mut boot = boot(&name, "", &[]);
        let game = boot.loader.game.clone();
        boot.finish_startup_network("(null)")
            .expect("startup opens TCP/IP");
        let addr = boot.network.lock().unwrap().bound;
        boot.network.lock().unwrap().options.ephemeral_port = false;
        boot.server
            .cvars
            .set_float(CvarRef::Name("hostport"), f32::from(addr.port()));
        boot.config_socket(false, "")
            .expect("NET_Config(FALSE) closes the port");
        let released = UdpSocket::bind(addr).expect("one player released the dedicated port");
        drop(released);

        boot.config_socket(true, "")
            .expect("NET_Config(TRUE) reopens the port");
        assert_eq!(
            UdpSocket::bind(addr).unwrap_err().kind(),
            io::ErrorKind::AddrInUse,
            "NET_Config(TRUE) restores the dedicated port for the next multiplayer map"
        );

        let _ = std::fs::remove_dir_all(game);
    }

    /// The no-socket console loop has no packet worker to sleep for it. Keep the original host poll
    /// pace instead of turning an idle one-slot dedicated process into a busy loop.
    #[test]
    fn answer_rcon_waits_without_a_socket() {
        let name = format!("tinyhlds-answer-rcon-wait-{}", std::process::id());
        let log: Sink = Arc::new(|_, _: &str| {});
        let mut boot = try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log)
            .expect("one slot starts without TCP/IP before Sys_InitGame");
        let game = boot.loader.game.clone();
        let started = Instant::now();
        for _ in 0..50 {
            boot.answer_rcon(10).expect("idle rcon poll");
        }
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "a no-socket rcon loop keeps the ordinary poll cadence"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// NET_GetLocalAddress has a static first-call guard. Reopening TCP/IP cannot print a second
    /// server address after a one-slot map released its socket.
    #[test]
    fn opening_tcpip_reports_the_server_address_once_across_a_reopen() {
        let name = format!("tinyhlds-address-once-{}", std::process::id());
        let lines = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line| kept.lock().unwrap().push(line.to_owned()));
        let mut boot =
            try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log).expect("starts");
        let game = boot.loader.game.clone();
        lines.lock().unwrap().clear();
        boot.finish_startup_network("(null)").expect("first open");
        boot.config_socket(false, "").expect("close");
        boot.config_socket(true, "").expect("reopen");
        assert_eq!(
            lines
                .lock()
                .unwrap()
                .iter()
                .filter(|line| line.starts_with("Server IP address "))
                .count(),
            1,
            "NET_GetLocalAddress reports only its first TCP/IP address"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// NET_IPSocket treats only -1 as PORT_ANY. It must not narrow -1 to port 65535 before the
    /// bind call sees it.
    #[test]
    fn a_negative_port_binds_an_ephemeral_socket_instead_of_65535() {
        let name = format!("tinyhlds-negative-port-{}", std::process::id());
        let log: Sink = Arc::new(|_, _: &str| {});
        let mut boot =
            try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log).expect("starts");
        let game = boot.loader.game.clone();
        boot.network.lock().unwrap().options.ephemeral_port = false;
        boot.server.cvars.set_string(CvarRef::Name("port"), "-1");
        boot.finish_startup_network("(null)")
            .expect("PORT_ANY opens");
        assert_ne!(
            boot.network.lock().unwrap().bound.port(),
            u16::MAX,
            "-1 remains NET_IPSocket's PORT_ANY value"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// -loopback reaches NET_IPSocket's multicast option, rather than only being parsed from
    /// the command line.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn loopback_option_enables_udp_multicast_loopback_on_the_opened_socket() {
        use std::os::fd::AsRawFd;

        let name = format!("tinyhlds-loopback-option-{}", std::process::id());
        let log: Sink = Arc::new(|_, _: &str| {});
        let mut boot =
            try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log).expect("starts");
        let game = boot.loader.game.clone();
        boot.network.lock().unwrap().options.loopback = true;
        boot.finish_startup_network("(null)").expect("opens TCP/IP");
        let enabled = boot
            .network
            .lock()
            .unwrap()
            .sockets
            .with_socket(|socket| {
                let mut loopback: libc::c_uchar = 0;
                let mut len = std::mem::size_of_val(&loopback) as libc::socklen_t;
                // SAFETY: both mutable buffers have the sizes supplied to getsockopt.
                assert_eq!(
                    unsafe {
                        libc::getsockopt(
                            socket.as_raw_fd(),
                            libc::IPPROTO_IP,
                            libc::IP_MULTICAST_LOOP,
                            std::ptr::addr_of_mut!(loopback).cast(),
                            &mut len,
                        )
                    },
                    0
                );
                loopback
            })
            .expect("opened socket");
        assert_eq!(enabled, 1, "-loopback is present");
        let _ = std::fs::remove_dir_all(game);
    }

    /// NET_OpenIP passes its socket to the server-log transport immediately, before the map's first
    /// Log_Printf can emit a UDP line.
    #[test]
    fn opening_tcpip_sets_the_server_log_socket() {
        let name = format!("tinyhlds-net-log-socket-{}", std::process::id());
        let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind log receiver");
        receiver
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set log receiver timeout");
        let log_port = receiver.local_addr().expect("log receiver address").port();
        let mut boot = boot(
            &name,
            &format!("logaddress_add 127.0.0.1 {log_port}\n"),
            &[],
        );
        let game = boot.loader.game.clone();
        boot.finish_startup_network("(null)").expect("opens TCP/IP");
        let server_port = boot.network.lock().unwrap().bound.port();
        boot.server.cvars.log_line(b"socket clone proof\n");

        let mut packet = [0; 1400];
        let (_, from) = receiver
            .recv_from(&mut packet)
            .expect("UDP server log line");
        assert_eq!(
            from.port(),
            server_port,
            "the log clone uses the server socket"
        );

        let _ = std::fs::remove_dir_all(game);
    }

    #[test]
    fn noip_is_a_developer_only_network_diagnostic() {
        let name = format!("tinyhlds-noip-diagnostic-{}", std::process::id());
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line| kept.lock().unwrap().push(line.to_string()));
        let mut boot = try_boot_with_slots(&name, "", &[("gfx.wad", "WAD3")], 1, &log)
            .expect("one-slot Host_InitializeGameDLL leaves TCP/IP closed");
        let game = boot.loader.game.clone();
        lines.lock().unwrap().clear();

        boot.network.lock().unwrap().options.noip = true;
        boot.finish_startup_network("(null)")
            .expect("a noip dedicated server starts");

        assert!(
            boot.network.lock().unwrap().address_reported,
            "NET_GetLocalAddress's first-call guard is set even with -noip"
        );
        assert!(
            !boot.network.lock().unwrap().sockets.is_open(),
            "NET_Config(TRUE) must retain the -noip guard"
        );

        assert!(
            lines
                .lock()
                .unwrap()
                .iter()
                .all(|line| line != "TCP/IP Disabled."),
            "NET_GetLocalAddress uses Con_DPrintf for -noip"
        );
        let _ = std::fs::remove_dir_all(game);
    }

    /// NET_GetLocalAddress turns a failed getsockname into its sticky noip state, reports the
    /// original text, and leaves no transport exposed to the server log.
    #[test]
    fn a_getsockname_failure_disables_tcpip_without_closing_the_opened_socket() {
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line| kept.lock().unwrap().push(line.to_string()));
        let local_address = shared_local_address(None);
        let mut network = Network::new(
            NetOptions {
                ephemeral_port: false,
                dedicated: true,
                noip: false,
                reuse: false,
                tos: false,
                loopback: false,
            },
            Arc::clone(&local_address),
        );
        network
            .sockets
            .open(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("opened UDP descriptor"));
        let mut cvars = Cvars::engine();
        network
            .get_local_address(
                Err(io::Error::from_raw_os_error(EACCES)),
                "127.0.0.1",
                &mut cvars,
                &log,
            )
            .expect("a getsockname failure disables TCP/IP instead of stopping the server");

        assert!(network.options.noip);
        assert!(local_address.lock().expect("local address").is_none());
        assert!(
            network.sockets.is_open(),
            "NET_GetLocalAddress leaves the descriptor open"
        );
        // Each system has its own words for the error.
        let reason = if cfg!(unix) {
            "Permission denied".to_string()
        } else {
            let text = io::Error::from_raw_os_error(EACCES).to_string();
            text.split(" (os error").next().unwrap_or_default().into()
        };
        let want = format!("Could not get TCP/IP address, TCP/IP disabled\nReason:  {reason}");
        let lines = lines.lock().unwrap().clone();
        assert!(lines.contains(&want), "{lines:?}");
    }

    /// A renamed copy of the game folder is still Counter-Strike.
    #[test]
    fn the_server_browser_shows_the_game_and_not_the_folder() {
        assert_eq!(game_description("cstrike"), "Counter-Strike");
        assert_eq!(game_description("my_cs"), "Counter-Strike");
        assert_eq!(game_description("czero"), "Condition Zero");
    }

    #[test]
    fn the_plus_commands_run_before_the_file_of_servercfgfile() {
        let mut boot = boot(
            "startup-server-cfg",
            "mp_roundtime 2\nsv_gravity 400\nmap nosuch\nsv_friction 3\nservercfgfile my.cfg\n",
            &[
                ("my.cfg", "mp_freezetime 3\nsv_gravity 500\n"),
                ("server.cfg", "sv_friction 9\n"),
            ],
        );
        let get = |boot: &Boot, name| boot.server.cvars.float(CvarRef::Name(name));
        // The game cvars do not exist yet when stuffcmds runs.
        assert_eq!(get(&boot, "mp_roundtime"), 5.0);
        assert_eq!(get(&boot, "sv_gravity"), 400.0);
        boot.queue_server_cfg();
        boot.run_console();
        assert_eq!(get(&boot, "mp_freezetime"), 3.0);
        assert_eq!(get(&boot, "sv_gravity"), 500.0);
        assert_eq!(get(&boot, "sv_friction"), 3.0);
    }

    /// CDedicatedServerAPI::Init inserts the `exec` in front of what still waits behind a `wait`.
    /// The two Cbuf passes of the start have passed two of the three.
    #[test]
    fn the_file_of_servercfgfile_runs_before_a_wait_tail() {
        let mut boot = boot(
            "startup-cfg-wait",
            "wait\nwait\nwait\nsv_gravity 400\n",
            &[("server.cfg", "sv_gravity 500\nsv_friction 9\n")],
        );
        boot.queue_server_cfg();
        boot.run_console();
        boot.run_console();
        assert_eq!(boot.server.cvars.float(CvarRef::Name("sv_friction")), 9.0);
        assert_eq!(boot.server.cvars.float(CvarRef::Name("sv_gravity")), 400.0);
    }

    /// The `exec` line of CDedicatedServerAPI::Init has 256 bytes with its end.
    #[test]
    fn the_line_of_a_very_long_servercfgfile_is_cut_at_255_bytes() {
        let commands = format!("servercfgfile {}\n", "x".repeat(300));
        let heard = Arc::new(std::sync::Mutex::new(String::new()));
        let hears = Arc::clone(&heard);
        let log: Sink = Arc::new(move |_, line: &str| hears.lock().unwrap().push_str(line));
        let files = [("gfx.wad", "WAD3")];
        let mut boot = try_boot("startup-long-cfg", &commands, &files, &log).expect("starts");
        boot.queue_server_cfg();
        boot.run_console();
        let heard = heard.lock().unwrap();
        // What is left of the name has no ".cfg" for Cmd_Exec_f.
        let cut = format!("exec {}: not a .cfg or .rc file", "x".repeat(250));
        assert!(heard.contains(&cut), "{heard}");
    }

    #[test]
    fn a_startup_wait_keeps_its_map_for_the_second_host_command_pass() {
        let boot = boot(
            "startup-wait-second-pass",
            "ip 127.0.0.1\nwait\nmap testroom\n",
            &[("maps/testroom.bsp", "")],
        );
        assert_eq!(boot.map.as_deref(), Some("testroom"));
    }

    /// The command buffer reaches `Host_InitializeGameDLL` once more after its first `wait`. A map
    /// already taken in the first pass stays the startup map; maps first taken in the second pass
    /// replace each other as Host_Map_f runs them.
    #[test]
    fn startup_command_passes_keep_a_first_map_but_end_second_passes_on_the_last_map() {
        let log: Sink = Arc::new(|_, _| {});
        for (name, slots, commands, first) in [
            (
                "last-second-pass-map",
                8,
                "wait\nmap de_dust2\nmap cs_italy\n",
                Some("cs_italy"),
            ),
            (
                "two-waits",
                8,
                "wait\nwait\nmap de_dust2\nmap cs_italy\n",
                Some("cs_italy"),
            ),
            (
                "wait-between-maps",
                8,
                "wait\nmap de_dust2\nwait\nmap cs_italy\n",
                Some("cs_italy"),
            ),
            (
                "one-slot-last-map",
                1,
                "wait\nmap de_dust2\nmap cs_italy\n",
                Some("cs_italy"),
            ),
            (
                "first-pass-map",
                8,
                "map de_dust2\nwait\nmap cs_italy\n",
                Some("de_dust2"),
            ),
        ] {
            let boot = try_boot_with_slots(
                &format!("startup-command-pass-{name}"),
                commands,
                &[
                    ("gfx.wad", "WAD3"),
                    ("maps/de_dust2.bsp", ""),
                    ("maps/cs_italy.bsp", ""),
                ],
                slots,
                &log,
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(boot.map.as_deref(), first, "{name}: startup map");
            let _ = std::fs::remove_dir_all(boot.loader.game);
        }
    }

    /// game_init.cfg runs inside GameDLLInit, so it can turn on the hostage cvars.
    #[test]
    fn game_init_cfg_runs_at_once() {
        let boot = boot(
            "startup-game-init",
            "",
            &[("game_init.cfg", "hostage_ai_enable 1\n")],
        );
        assert!(boot.server.cvars.find("hostage_stop").is_some());
    }

    /// The DLL is loaded before the second startup Cbuf_Execute, so `game version` answers there
    /// without a map, and not in the first pass.
    #[test]
    fn a_game_command_runs_before_the_first_map_once_the_game_is_loaded() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line: &str| sink.lock().unwrap().push(line.to_owned()));
        let files = [("gfx.wad", "WAD3")];
        let count = |commands: &str| {
            lines.lock().unwrap().clear();
            try_boot("startup-game-version", commands, &files, &log).expect("starts");
            let lines = lines.lock().unwrap();
            (lines.iter().filter(|l| l.starts_with("Build from: "))).count()
        };
        assert_eq!(count("game version\n"), 0);
        assert_eq!(count("wait\ngame version\n"), 1);
    }

    /// ADD_SERVER_COMMAND in GameDLLInit, so the Tab key finds the command before a map runs.
    #[test]
    fn the_tab_key_finds_the_commands_of_the_game() {
        let boot = boot("startup-game-commands", "", &[]);
        let Server { console, cvars, .. } = &boot.server;
        assert_eq!(console.matches(cvars, b"endr"), ["endround"]);
    }

    #[test]
    fn plus_sv_gravity_sets_the_movevars_gravity() {
        let mut store = Cvars::engine();
        let unknown = apply(&mut store, &pairs(&[("sv_gravity", "400")]));
        assert!(unknown.is_empty());
        assert_eq!(Movevars::from_cvars(&store).gravity, 400.0);
    }

    #[test]
    fn an_unknown_plus_name_is_reported_and_the_rest_apply() {
        let mut store = Cvars::engine();
        let list = pairs(&[
            ("mp_unknown", "1"),
            ("map", "de_dust2"),
            ("sv_gravity", "400"),
        ]);
        let unknown = apply(&mut store, &list);
        assert_eq!(unknown, ["mp_unknown"]);
        assert_eq!(Movevars::from_cvars(&store).gravity, 400.0);
    }

    /// apply_command_line with a fresh console and no game folder; the text is dropped.
    fn apply(store: &mut Cvars, list: &[(String, String)]) -> Vec<String> {
        apply_command_line(store, &mut Console::new(), None, list, &mut String::new())
    }

    /// `+log on` and `+logaddress_add` run as console commands before the map spawns (stuffcmds),
    /// so the map's own Log_Open and lines find logging on.
    #[test]
    fn plus_log_on_and_plus_logaddress_add_run_before_the_first_map() {
        let dir = std::env::temp_dir().join(format!("tinyhlds-plus-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = Cvars::engine();
        store.log_mut().setup(gs_engine::server_log::LogSetup {
            game_dir: dir.clone(),
            game: "cstrike".into(),
            version: "1.1.2.7/Stdio".into(),
            max_clients: 32,
            con: Arc::new(|_, _| {}),
        });
        let list = pairs(&[
            ("sv_gravity", "400"),
            ("log", "on"),
            ("logaddress_add", "127.0.0.1 27500"),
        ]);
        let mut out = String::new();
        let unknown = apply_command_line(&mut store, &mut Console::new(), None, &list, &mut out);
        assert!(unknown.is_empty(), "{unknown:?}");
        assert!(
            out.starts_with("Server logging data to file logs/L"),
            "{out}"
        );
        assert!(out.ends_with("logaddress_add:  127.0.0.1:27500\n"), "{out}");
        assert!(store.log().active());
        assert!(store.log().has_file());
        assert_eq!(store.log().addresses().len(), 1);
        // The map's Log_Open then opens the next file, and its first line reaches it.
        store.log_open(None);
        store.log_line(b"Loading map \"de_dust2\"\n");
        store.log_close(None);
        let mut names: Vec<_> = std::fs::read_dir(dir.join("logs"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2);
        let text = std::fs::read_to_string(dir.join("logs").join(&names[1])).unwrap();
        assert!(text.contains(": Loading map \"de_dust2\"\n"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
