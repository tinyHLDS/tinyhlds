//! The config files the game runs itself: game_init.cfg once per process and game.cfg at every
//! map. The files of `servercfgfile` and `mapchangecfgfile`, and a start as hlds_linux makes
//! it, with no map at first. Needs TINYHLDS_DE_DUST2.

#[allow(dead_code)]
mod common;

#[path = "common/link.rs"]
mod link;
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gs_proto::netchan::{NetMessage, Netchan};
use tinyhlds::{start, Hlds, Level, Log, Options, SYS_ERROR_EXIT};

type History = Arc<Mutex<Vec<String>>>;
type StartSignal = Arc<(Mutex<StartResult>, Condvar)>;

/// A copy of the game folder made of links under `name`, so a test can add its own config
/// files. The default game's folder is linked next to it.
fn linked_game(game: &Path, name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let copy = root.join("cstrike");
    std::fs::create_dir_all(&copy).expect("create the game folder");
    std::fs::create_dir(copy.join("logs")).expect("create empty test logs");
    std::fs::File::create(copy.join("sys_error.log")).expect("create empty test sys_error log");
    let link = link::link;
    link(&game.with_file_name("valve"), &root.join("valve"));
    for entry in std::fs::read_dir(game).expect("read the game folder") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let own = copy.join(&name);
        if name != "logs"
            // A saved game is written into the copy, never through to the source.
            && name != "SAVE"
            && name != "sys_error.log"
            && entry.path().extension().is_none_or(|e| e != "cfg")
        {
            link(&entry.path(), &own);
        }
    }
    copy
}

#[test]
fn game_init_cfg_runs_once_and_game_cfg_at_every_map() {
    let Some(game) = common::game_dir_or_skip("game_init_cfg_runs_once_and_game_cfg_at_every_map")
    else {
        return;
    };
    let game = linked_game(&game, "config-files");
    let cfg = |name: &str, text: &str| std::fs::write(game.join(name), text).expect("write");
    cfg("game_init.cfg", "echo ran game_init\n");
    cfg("game.cfg", "echo ran game\n");
    let (tx, rx) = mpsc::channel();
    let log: Log = Box::new(move |_: Level, line: &str| {
        let _ = tx.send(line.to_string());
    });
    let running = start(common::dust2(game, 0), log).expect("server starts");
    running.send_console("changelevel de_dust2").expect("send");
    let mut ran = Vec::new();
    while ran.len() < 3 {
        let text = rx.recv_timeout(Duration::from_secs(20)).expect("a line");
        for line in text.lines() {
            ran.extend(line.trim().strip_prefix("ran ").map(str::to_string));
        }
    }
    // The running server's console reaches the game's own commands.
    running.send_console("game version").expect("send");
    while !rx
        .recv_timeout(Duration::from_secs(20))
        .expect("a line")
        .starts_with("Build from: ")
    {}
    running.stop().expect("server stops");
    assert_eq!(ran, ["game_init", "game", "game"]);
}

/// A log that sends its lines, and the lines.
fn lines() -> (Log, Receiver<String>) {
    let (tx, rx) = mpsc::channel();
    let log = move |_: Level, text: &str| {
        for line in text.lines() {
            let _ = tx.send(line.to_string());
        }
    };
    (Box::new(log), rx)
}

fn lines_with_history() -> (Log, Receiver<String>, History) {
    let (tx, rx) = mpsc::channel();
    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = std::sync::Arc::clone(&history);
    let log = move |_: Level, text: &str| {
        kept.lock().expect("history").push(text.to_owned());
        for line in text.lines() {
            let _ = tx.send(line.to_string());
        }
    };
    (Box::new(log), rx, history)
}

#[derive(Default)]
struct StartResult {
    terminal: bool,
    marker: bool,
}

/// Like [`lines_with_history`], with an event for the first successful socket announcement or
/// startup Sys_Error. It lets the port-retry helper wait for the real transition rather than
/// guessing how long a one-slot map takes to load.
fn lines_with_start_result() -> (Log, Receiver<String>, History, StartSignal) {
    let (tx, rx) = mpsc::channel();
    let history = Arc::new(Mutex::new(Vec::new()));
    let result = Arc::new((Mutex::new(StartResult::default()), Condvar::new()));
    let kept_history = Arc::clone(&history);
    let kept_result = Arc::clone(&result);
    let log = move |_: Level, text: &str| {
        kept_history.lock().expect("history").push(text.to_owned());
        if text.contains("listening for queries")
            || text.contains("FATAL ERROR")
            || text.contains("socket retry ready")
        {
            let (done, wake) = &*kept_result;
            let mut done = done.lock().expect("startup result");
            done.terminal |= text.contains("listening for queries") || text.contains("FATAL ERROR");
            done.marker |= text.contains("socket retry ready");
            wake.notify_one();
        }
        for line in text.lines() {
            let _ = tx.send(line.to_string());
        }
    };
    (Box::new(log), rx, history, result)
}

/// Waits for a line that starts with `start`, and returns it with the `echo` lines before it.
fn until(rx: &Receiver<String>, start: &str) -> (Vec<String>, String) {
    let mut ran = Vec::new();
    loop {
        let line = rx.recv_timeout(Duration::from_secs(20)).expect(start);
        if line.starts_with(start) {
            return (ran, line);
        }
        ran.extend(line.trim().strip_prefix("ran ").map(str::to_string));
    }
}

fn as_hlds(game: PathBuf, commands: &str) -> Options {
    Options {
        game: Some(game),
        port: Some(0),
        hlds: Some(Hlds {
            commands: format!("ip 127.0.0.1\n{commands}"),
            max_players: 16,
            ..Hlds::default()
        }),
        ..Options::default()
    }
}

/// A dedicated server needs a stable port across NET_Config transitions. Reserve a candidate only
/// long enough to name it, then retry the complete startup if another local process wins it.
fn start_dedicated_with_port_retry(
    game: PathBuf,
    commands: &str,
    max_players: u8,
) -> (
    tinyhlds::Running,
    Receiver<String>,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    u16,
) {
    start_dedicated_with_port_retry_inner(game, commands, max_players, false)
}

/// Keeps the first reservation through the one-slot `Sys_InitGame` callback only for the
/// regression below. Normal callers release every reservation before `start`.
fn start_dedicated_with_port_retry_inner(
    game: PathBuf,
    commands: &str,
    max_players: u8,
    hold_first_reservation: bool,
) -> (
    tinyhlds::Running,
    Receiver<String>,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    u16,
) {
    let mut failures = Vec::new();
    for attempt in 0..8 {
        let reservation =
            UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve candidate port");
        let port = reservation.local_addr().expect("candidate address").port();
        let held = hold_first_reservation && attempt == 0;
        let reservation = if held {
            Some(reservation)
        } else {
            drop(reservation);
            None
        };
        let (log, rx, history, result) = lines_with_start_result();
        let opts = Options {
            game: Some(game.clone()),
            port: Some(port),
            hlds: Some(Hlds {
                commands: commands.to_owned(),
                max_players,
                ..Hlds::default()
            }),
            ..Options::default()
        };
        match start(opts, log) {
            Ok(running) => {
                let (done, wake) = &*result;
                let done = done.lock().expect("startup result");
                let (done, _) = wake
                    .wait_timeout_while(done, Duration::from_secs(5), |done| !done.terminal)
                    .expect("startup result");
                let listening = done.terminal
                    && history
                        .lock()
                        .expect("history")
                        .iter()
                        .any(|line| line.contains("listening for queries"));
                drop(done);
                if listening && running.send_console("echo socket retry ready").is_ok() {
                    let (done, wake) = &*result;
                    let done = done.lock().expect("startup result");
                    let (done, _) = wake
                        .wait_timeout_while(done, Duration::from_secs(5), |done| !done.marker)
                        .expect("startup result");
                    let marker = done.marker;
                    drop(done);
                    if marker && UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_err() {
                        drop(reservation);
                        return (running, rx, history, port);
                    }
                }
                failures.push(format!("port {port}: listening={listening}"));
                let _ = running.stop();
            }
            Err(error) => failures.push(format!("port {port}: start {error}")),
        }
        drop(reservation);
    }
    panic!("another process repeatedly took the dedicated test port: {failures:?}");
}

#[test]
fn a_port_retry_waits_for_a_one_slot_startup_socket() {
    let test = "a_port_retry_waits_for_a_one_slot_startup_socket";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "one-slot-port-retry");
    let (running, rx, _history, port) =
        start_dedicated_with_port_retry_inner(game, "ip 127.0.0.1\nmap de_dust2\n", 1, true);
    until(&rx, "tinyhlds: ");
    assert_eq!(
        UdpSocket::bind((Ipv4Addr::LOCALHOST, port))
            .expect_err("the one-slot retry bound its port")
            .kind(),
        std::io::ErrorKind::AddrInUse,
        "the retry waits for Sys_InitGame to open the one-slot port"
    );
    running.stop().expect("server stops");
}

/// The A2S_INFO reply of the server on `port`, or None when none comes.
fn a2s_info(port: u16, wait: Duration) -> Option<Vec<u8>> {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    sock.set_read_timeout(Some(wait)).expect("timeout");
    sock.send_to(
        b"\xff\xff\xff\xffTSource Engine Query\0",
        (Ipv4Addr::LOCALHOST, port),
    )
    .expect("send");
    let mut buf = [0; 1400];
    let (len, _) = sock.recv_from(&mut buf).ok()?;
    Some(buf[..len].to_vec())
}

fn ping(port: u16, wait: Duration) -> bool {
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    sock.set_read_timeout(Some(wait)).expect("timeout");
    sock.send_to(b"\xff\xff\xff\xffping\n", (Ipv4Addr::LOCALHOST, port))
        .expect("send");
    let mut buf = [0; 16];
    matches!(sock.recv_from(&mut buf), Ok((6, _)) if buf[..6] == *b"\xff\xff\xff\xffj\0")
}

#[test]
fn one_slot_dedicated_map_opens_after_load_then_later_maps_follow_net_config() {
    let test = "one_slot_dedicated_map_opens_after_load_then_later_maps_follow_net_config";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "net-config-console");
    // Keep the command-line port deliberately different.  Host_InitializeGameDLL runs this
    // file before Sys_InitGame opens the first one-slot socket, so these cvars select its port.
    let reservation = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve config port");
    let port = reservation.local_addr().expect("config address").port();
    drop(reservation);
    let command_line = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve command port");
    let command_line_port = command_line.local_addr().expect("command address").port();
    drop(command_line);
    std::fs::write(
        game.join("change.cfg"),
        format!("echo changed map\nip 127.0.0.1\nhostport {port}\nport {port}\n"),
    )
    .expect("map-change cfg");
    let (log, rx, history) = lines_with_history();
    let running = start(
        Options {
            game: Some(game),
            port: Some(command_line_port),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\nmapchangecfgfile change.cfg\nmap de_dust2\n".into(),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("server starts");
    until(&rx, "tinyhlds: ");
    assert_eq!(
        running.local_addr().port(),
        port,
        "map-change port selects first bind"
    );
    let started = history.lock().expect("history").clone();
    let position = |needle: &str| {
        started
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("startup output has {needle}: {started:?}"))
    };
    assert!(
        position("changed map") < position("Server IP address")
            && position("Server IP address") < position("listening for queries"),
        "mapchangecfgfile precedes the first TCP/IP bind: {started:?}"
    );
    assert!(
        ping(port, Duration::from_secs(5)),
        "Sys_InitGame opens the port after the first one-slot map"
    );
    running.send_console("status").expect("status");
    until(&rx, "tcp/ip  :");

    running
        .send_console("changelevel de_dust2")
        .expect("queue changelevel");
    until(&rx, "changed map");
    // The packet worker closes the port on its next pass, which a busy computer can delay.
    let deadline = Instant::now() + Duration::from_secs(5);
    while UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_err() {
        assert!(Instant::now() < deadline, "the port is not released");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !ping(port, Duration::from_secs(5)),
        "the second one-slot SV_SpawnServer closes the dedicated port"
    );
    assert_eq!(
        history
            .lock()
            .expect("history")
            .iter()
            .filter(|line| line.contains("listening for queries"))
            .count(),
        1,
        "a closed one-slot socket does not print a listening line"
    );

    running
        .send_console("shutdownserver")
        .expect("queue shutdownserver");
    running.send_console("echo idle").expect("queue idle echo");
    until(&rx, "idle");
    running
        .send_console("maxplayers 8")
        .expect("queue maxplayers");
    running.send_console("map de_dust2").expect("queue map");
    running.send_console("echo eight open").expect("queue echo");
    until(&rx, "eight open");
    assert!(
        a2s_info(port, Duration::from_secs(5)).is_some(),
        "NET_Config(TRUE) reopens the original dedicated port"
    );
    running.send_console("status").expect("status");
    until(&rx, "tcp/ip  :");
    let finished = history.lock().expect("history").clone();
    assert_eq!(
        finished
            .iter()
            .filter(|line| line.contains("listening for queries"))
            .count(),
        2,
        "each opened dedicated port announces query listening exactly once: {finished:?}"
    );
    running.stop().expect("server stops");
}

#[test]
fn idle_one_slot_start_announces_its_startup_open_before_the_first_map() {
    let test = "idle_one_slot_start_announces_its_startup_open_before_the_first_map";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let (log, rx, history) = lines_with_history();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\n".into(),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("idle one-slot server starts");
    until(&rx, "tinyhlds: ");
    running.send_console("map de_dust2").expect("first map");
    running.send_console("echo first map done").expect("marker");
    until(&rx, "first map done");
    let lines = history.lock().expect("history").clone();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("listening for queries"))
            .count(),
        1,
        "the idle first open, not its later one-slot close, announces: {lines:?}"
    );
    running.stop().expect("server stops");
}

/// `servercfgfile` is inserted by the dedicated launcher, but Sys_InitGame binds before that
/// command buffer runs. A one-slot `+map` therefore keeps its command-line port and its startup
/// `status` sees the already-open TCP/IP address.
#[test]
fn one_slot_startup_server_cfg_runs_after_the_first_bind() {
    let test = "one_slot_startup_server_cfg_runs_after_the_first_bind";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "server-cfg-after-first-bind");
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("hold alternate cfg port");
    let cfg_port = held.local_addr().expect("alternate cfg port").port();
    let command = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve command-line port");
    let command_port = command.local_addr().expect("command-line port").port();
    drop(command);
    std::fs::write(
        game.join("server.cfg"),
        format!("status\nhostport {cfg_port}\n"),
    )
    .expect("server config");
    let (log, rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\nmap de_dust2\n".into(),
                max_players: 1,
                hostport: Some(f32::from(command_port)),
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("the held server.cfg port cannot select the first bind");
    let (_, status) = until(&rx, "tcp/ip  :");
    assert!(
        status.contains(&running.local_addr().to_string()),
        "server.cfg status follows the bind: {status:?}"
    );
    assert_eq!(running.local_addr().port(), command_port);
    drop(held);
    running.stop().expect("server stops");
}

/// A bad `ip` in server.cfg is too late to alter the already-bound one-slot startup socket.
#[test]
fn one_slot_startup_server_cfg_bad_ip_does_not_stop_the_server() {
    let test = "one_slot_startup_server_cfg_bad_ip_does_not_stop_the_server";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "server-cfg-after-bad-ip");
    std::fs::write(game.join("server.cfg"), "ip 192.0.2.7\n").expect("server config");
    let (log, rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\nmap de_dust2\n".into(),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("server.cfg ip cannot replace an established socket");
    running
        .send_console("echo server cfg kept startup alive")
        .expect("queue marker");
    until(&rx, "server cfg kept startup alive");
    assert_eq!(*running.local_addr().ip(), Ipv4Addr::LOCALHOST);
    running.stop().expect("server stops");
}

/// Every dedicated port opened before, during, or after a first map gets exactly one announcement.
/// In particular Host_InitializeGameDLL's multiplayer open is announced even when there is no
/// usable `+map`.
#[test]
fn multiplayer_startup_announces_once_with_no_bad_or_good_start_map() {
    let test = "multiplayer_startup_announces_once_with_no_bad_or_good_start_map";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    for (name, commands) in [
        ("no-start-map", "ip 127.0.0.1\n"),
        ("bad-start-map", "ip 127.0.0.1\nmap nosuch\n"),
        ("good-start-map", "ip 127.0.0.1\nmap de_dust2\n"),
    ] {
        let game = linked_game(&game, &format!("multiplayer-announcement-{name}"));
        let (log, rx, history) = lines_with_history();
        let running = start(
            Options {
                game: Some(game),
                port: Some(0),
                hlds: Some(Hlds {
                    commands: commands.into(),
                    max_players: 8,
                    ..Hlds::default()
                }),
                ..Options::default()
            },
            log,
        )
        .expect(name);
        running
            .send_console("echo startup announcements finished")
            .expect(name);
        until(&rx, "startup announcements finished");
        let history = history.lock().expect("history").clone();
        assert_eq!(
            history
                .iter()
                .filter(|line| line.contains("listening for queries"))
                .count(),
            1,
            "{name}: exactly one announcement per opened port: {history:?}"
        );
        running.stop().expect(name);
    }
}

/// Sys_InitGame always performs its final `NET_Config(TRUE)` after the command buffer has set
/// `maxplayers`. The option only supplies the initial cvar value: either a `+maxplayers` command or
/// autoexec.cfg may replace it before every startup map case.
#[test]
fn dedicated_startup_slot_sources_always_open_once() {
    let test = "dedicated_startup_slot_sources_always_open_once";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let maps = [
        ("no-map", ""),
        ("bad-map", "map nosuch\n"),
        ("good-map", "map de_dust2\n"),
    ];
    for option_slots in [1, 8] {
        for (source, changed_slots) in [
            ("plus-none", None),
            ("plus-one", Some(1)),
            ("plus-eight", Some(8)),
            ("autoexec-none", None),
            ("autoexec-one", Some(1)),
            ("autoexec-eight", Some(8)),
        ] {
            for (map_case, map) in maps {
                let name = format!("startup-slots-{option_slots}-{source}-{map_case}");
                let game = linked_game(&game, &name);
                let mut commands = format!("ip 127.0.0.1\n{map}");
                if let Some(slots) = changed_slots {
                    if source.starts_with("plus") {
                        commands = format!("ip 127.0.0.1\nmaxplayers {slots}\n{map}");
                    } else {
                        std::fs::write(game.join("autoexec.cfg"), format!("maxplayers {slots}\n"))
                            .expect("autoexec maxplayers");
                        std::fs::write(game.join("valve.rc"), "exec autoexec.cfg\nstuffcmds\n")
                            .expect("valve rc runs autoexec");
                    }
                } else if source.starts_with("autoexec") {
                    std::fs::write(game.join("autoexec.cfg"), "").expect("empty autoexec");
                    std::fs::write(game.join("valve.rc"), "exec autoexec.cfg\nstuffcmds\n")
                        .expect("valve rc runs autoexec");
                }
                let (log, rx, history) = lines_with_history();
                let running = start(
                    Options {
                        game: Some(game),
                        port: Some(0),
                        hlds: Some(Hlds {
                            commands,
                            max_players: option_slots,
                            ..Hlds::default()
                        }),
                        ..Options::default()
                    },
                    log,
                )
                .unwrap_or_else(|error| panic!("{name}: {error}"));
                running
                    .send_console("echo startup slot table ready")
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                until(&rx, "startup slot table ready");
                let query = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("query socket");
                query
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("query timeout");
                let port = running.local_addr().port();
                assert_ne!(port, 0, "{name}: the dedicated startup port is bound");
                assert!(
                    ask(&query, port, "challenge rcon\n").starts_with("challenge rcon "),
                    "{name}: the dedicated startup port answers a query"
                );
                let history = history.lock().expect("history").clone();
                assert_eq!(
                    history
                        .iter()
                        .filter(|line| line.contains("listening for queries"))
                        .count(),
                    1,
                    "{name}: one announcement for one opened port: {history:?}"
                );
                running.stop().expect("server stops");
            }
        }
    }
}

/// `Host_InitializeGameDLL` gets a second command-buffer pass before Sys_InitGame's final
/// `NET_Config(TRUE)`. A `wait` in the first pass must therefore not make the first one-slot map
/// close the just-opened startup socket.
#[test]
fn one_slot_startup_waits_finish_before_sys_initgame_configures() {
    let test = "one_slot_startup_waits_finish_before_sys_initgame_configures";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    for (name, slots, commands, autoexec) in [
        ("command", 1, "wait\nmap de_dust2\n", None),
        ("maxplayers", 8, "wait\nmaxplayers 1\nmap de_dust2\n", None),
        ("eight-slots", 8, "wait\nmap de_dust2\n", None),
        ("two-waits", 8, "wait\nwait\nmap de_dust2\n", None),
        (
            "wait-between-maps",
            8,
            "wait\nmap de_dust2\nwait\nmap de_dust2\n",
            None,
        ),
        (
            "one-slot-two-maps",
            1,
            "wait\nmap de_dust2\nmap de_dust2\n",
            None,
        ),
        (
            "first-pass-map-stays",
            8,
            "map de_dust2\nwait\nmap de_dust2\n",
            None,
        ),
        ("two-commands", 1, "wait\nwait\nmap de_dust2\n", None),
        ("autoexec", 1, "", Some("wait\nmap de_dust2\n")),
        ("bad-map", 1, "wait\nmap nosuch\n", None),
    ] {
        let game = linked_game(&game, &format!("startup-wait-{name}"));
        if let Some(autoexec) = autoexec {
            std::fs::write(game.join("autoexec.cfg"), autoexec).expect("write autoexec");
            std::fs::write(game.join("valve.rc"), "exec autoexec.cfg\nstuffcmds\n")
                .expect("write valve rc");
        }
        let (log, rx, history) = lines_with_history();
        let running = start(
            Options {
                game: Some(game),
                port: Some(0),
                hlds: Some(Hlds {
                    commands: format!("ip 127.0.0.1\n{commands}"),
                    max_players: slots,
                    ..Hlds::default()
                }),
                ..Options::default()
            },
            log,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        running
            .send_console("echo startup wait ready")
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        until(&rx, "startup wait ready");
        let port = running.local_addr().port();
        let query = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("query socket");
        query
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("query timeout");
        assert!(
            ask(&query, port, "challenge rcon\n").starts_with("challenge rcon "),
            "{name}: the completed startup socket answers a query"
        );
        assert_eq!(
            history
                .lock()
                .expect("history")
                .iter()
                .filter(|line| line.contains("listening for queries"))
                .count(),
            1,
            "{name}: exactly one startup socket announcement"
        );
        running.stop().expect("server stops");
    }
}

#[test]
fn embedded_port_zero_stays_open_across_one_and_eight_slot_maps() {
    let test = "embedded_port_zero_stays_open_across_one_and_eight_slot_maps";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let (log, rx) = lines();
    let running = start(common::dust2(game, 0), log).expect("embedded server starts");
    let addr = running.local_addr();
    until(&rx, "tinyhlds: ");
    assert!(a2s_info(addr.port(), Duration::from_secs(5)).is_some());

    for (slots, marker) in [(1, "embedded one"), (8, "embedded eight")] {
        running
            .send_console("shutdownserver")
            .expect("queue shutdownserver");
        running.send_console("echo idle").expect("queue idle echo");
        until(&rx, "idle");
        running
            .send_console(&format!("maxplayers {slots}"))
            .expect("queue maxplayers");
        running.send_console("map de_dust2").expect("queue map");
        running
            .send_console(&format!("echo {marker}"))
            .expect("queue echo");
        until(&rx, marker);
        assert_eq!(
            running.local_addr(),
            addr,
            "the embedding API keeps its port 0 choice"
        );
        assert!(
            ping(addr.port(), Duration::from_secs(5)),
            "the embedding socket remains open at {slots} slots"
        );
    }
    running.stop().expect("server stops");
}

#[test]
fn a_taken_reopen_is_the_empty_map_sys_error() {
    let test = "a_taken_reopen_is_the_empty_map_sys_error";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "net-reopen-sys-error");
    std::fs::write(game.join("change.cfg"), "echo changed map\n").expect("map-change cfg");
    std::fs::write(game.join("game.cfg"), "echo game config ran\n").expect("game config");
    let (running, rx, _history, port) = start_dedicated_with_port_retry(
        game.clone(),
        "ip 127.0.0.1\nmap de_dust2\nmapchangecfgfile change.cfg\n",
        1,
    );
    until(&rx, "tinyhlds: ");
    running
        .send_console("changelevel de_dust2")
        .expect("queue changelevel");
    until(&rx, "changed map");
    running
        .send_console("shutdownserver")
        .expect("queue shutdownserver");
    running.send_console("echo idle").expect("queue idle echo");
    until(&rx, "idle");
    while rx.try_recv().is_ok() {}
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).expect("the one-slot map released it");
    running
        .send_console("maxplayers 8")
        .expect("queue maxplayers");
    running.send_console("map de_dust2").expect("queue map");
    let stop = running.stopper();
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || done.send(running.wait()));
    let ended = match ended.recv_timeout(Duration::from_secs(20)) {
        Ok(ended) => ended,
        Err(error) => {
            stop();
            panic!(
                "the reopen must reach Sys_Error: {error}; console={:?}",
                rx.try_iter().collect::<Vec<_>>()
            );
        }
    };
    assert_eq!(ended.unwrap_err(), SYS_ERROR_EXIT);
    drop(held);
    let error = std::fs::read_to_string(game.join("sys_error.log")).expect("Sys_Error log");
    assert!(
        error.contains("(map \"\") NET_OpenIP: Couldn't allocate dedicated server IP port"),
        "the SV_SpawnServer reopen names C++'s empty map: {error}"
    );
    assert!(
        rx.try_iter().all(|line| !line.contains("game config ran")),
        "NET_Config fails before the new map runs game.cfg"
    );
}

/// NET_Config in Host_InitializeGameDLL opens multiplayer TCP/IP before the game DLL, so a log
/// address installed by the command buffer already sees the complete first SV_SpawnServer block.
#[test]
fn multiplayer_opens_before_game_load_and_the_log_address_sees_the_first_map_block() {
    let test = "multiplayer_opens_before_game_load_and_the_log_address_sees_the_first_map_block";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "startup-network-order");
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind log receiver");
    receiver
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set log timeout");
    let log_port = receiver.local_addr().expect("log receiver address").port();
    let (log, rx, history) = lines_with_history();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: format!(
                    "ip 127.0.0.1\nlog on\nlogaddress_add 127.0.0.1 {log_port}\nmap de_dust2\n"
                ),
                max_players: 2,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("multiplayer server starts");
    until(&rx, "tinyhlds: ");
    running.send_console("status").expect("status");
    until(&rx, "tcp/ip  :");
    assert_eq!(
        history
            .lock()
            .expect("history")
            .iter()
            .filter(|line| line.contains("listening for queries"))
            .count(),
        1,
        "Sys_InitGame's callback is the one dedicated listening announcement"
    );

    let mut packets = Vec::new();
    let mut buffer = [0; 1400];
    while packets
        .last()
        .is_none_or(|text: &String| !text.contains("Server cvars end"))
    {
        let (len, _) = receiver
            .recv_from(&mut buffer)
            .expect("first map log packet");
        packets.push(String::from_utf8_lossy(&buffer[..len]).into_owned());
    }
    let packet_at = |text: &str| {
        packets
            .iter()
            .position(|packet| packet.contains(text))
            .expect(text)
    };
    assert!(
        packet_at("Log file closed") < packet_at("Log file started")
            && packet_at("Log file started") < packet_at("Loading map \"de_dust2\"")
            && packet_at("Loading map \"de_dust2\"") < packet_at("Server cvars start"),
        "first-map log order: {packets:?}"
    );
    running.stop().expect("server stops");
}

/// Sys_InitGame opens one-slot TCP/IP only after `Started map`, so the first map's log block
/// cannot be sent to an address that was installed by the command buffer.
#[test]
fn one_slot_opens_the_log_transport_after_the_first_map_block() {
    let test = "one_slot_opens_the_log_transport_after_the_first_map_block";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "one-slot-startup-log-order");
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind log receiver");
    receiver
        .set_read_timeout(Some(Duration::from_millis(250)))
        .expect("set log timeout");
    let log_port = receiver.local_addr().expect("log receiver address").port();
    let (log, rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: format!(
                    "ip 127.0.0.1\nlog on\nlogaddress_add 127.0.0.1 {log_port}\nmap de_dust2\n"
                ),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("one-slot server starts");
    until(&rx, "tinyhlds: ");
    assert_ne!(
        running.local_addr().port(),
        0,
        "Running reports the one-slot port that Sys_InitGame opened"
    );
    let mut packets = Vec::new();
    let mut packet = [0; 1400];
    while let Ok((len, _)) = receiver.recv_from(&mut packet) {
        packets.push(String::from_utf8_lossy(&packet[..len]).into_owned());
    }
    assert!(
        packets
            .iter()
            .all(|packet| !packet.contains("Started map \"de_dust2\"")),
        "the port opens after the first map starts: {packets:?}"
    );
    running.stop().expect("server stops");
}

/// Each SV_SpawnServer opens its log and writes its `Loading map` header before it changes the
/// network state, including a later level change.
#[test]
fn a_map_change_keeps_its_loading_map_log_header() {
    let test = "a_map_change_keeps_its_loading_map_log_header";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "map-change-log-header");
    let logs = game.join("logs");
    let (running, rx, _history, _port) =
        start_dedicated_with_port_retry(game, "ip 127.0.0.1\nlog on\nmap de_dust2\n", 2);
    until(&rx, "tinyhlds: ");
    running
        .send_console("changelevel de_dust2")
        .expect("changelevel");
    running.send_console("echo changed map").expect("marker");
    until(&rx, "changed map");
    running.stop().expect("server stops");
    let headers = std::fs::read_dir(logs)
        .expect("test-local logs")
        .filter_map(Result::ok)
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .map(|text| text.matches("Loading map \"de_dust2\"").count())
        .sum::<usize>();
    assert_eq!(headers, 2, "one log header for each map spawn");
}

/// Host_Shutdown runs NET_Shutdown before its last Log_Printf. A map has already sent its own
/// shutdown and close lines, but the final console line cannot become a third UDP log packet.
#[test]
fn quit_after_a_map_keeps_the_second_shutdown_line_off_the_log_address() {
    let test = "quit_after_a_map_keeps_the_second_shutdown_line_off_the_log_address";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "quit-log-socket");
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind log receiver");
    receiver
        .set_read_timeout(Some(Duration::from_millis(250)))
        .expect("set log timeout");
    let log_port = receiver.local_addr().expect("log receiver address").port();
    let (log, rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: format!(
                    "ip 127.0.0.1\nlog on\nmp_logecho 1\nlogaddress_add 127.0.0.1 {log_port}\nmap de_dust2\n"
                ),
                max_players: 2,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("server starts");
    until(&rx, "tinyhlds: ");
    let mut discard = [0; 1400];
    while receiver.recv_from(&mut discard).is_ok() {}

    running.send_console("quit").expect("queue quit");
    running.wait().expect("server exits");

    let mut packets = Vec::new();
    while let Ok((len, _)) = receiver.recv_from(&mut discard) {
        packets.push(String::from_utf8_lossy(&discard[..len]).into_owned());
    }
    assert_eq!(
        packets
            .iter()
            .filter(|packet| packet.contains("Server shutdown"))
            .count(),
        1,
        "only Host_ShutdownServer reaches logaddress: {packets:?}"
    );
    assert_eq!(
        packets
            .iter()
            .filter(|packet| packet.contains("Log file closed"))
            .count(),
        1,
        "the active log closes before NET_Shutdown: {packets:?}"
    );
}

#[test]
fn quit_after_a_map_keeps_both_shutdown_lines_on_the_console() {
    let test = "quit_after_a_map_keeps_both_shutdown_lines_on_the_console";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "quit-console-shutdown-lines");
    let (running, rx, history, _port) = start_dedicated_with_port_retry(
        game,
        "ip 127.0.0.1\nlog on\nmp_logecho 1\nmap de_dust2\n",
        2,
    );
    until(&rx, "tinyhlds: ");
    running.send_console("quit").expect("quit");
    running.wait().expect("server exits");
    let lines = history.lock().expect("history").clone();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("Server shutdown"))
            .count(),
        2,
        "Host_ShutdownServer and Host_Shutdown each print their own console line"
    );
}

/// With no map, Host_Shutdown still prints its one shutdown line after NET_Shutdown, so neither
/// it nor the log-file close can be emitted to a log address through a closed descriptor.
#[test]
fn quit_without_a_map_sends_no_shutdown_packets_after_net_shutdown() {
    let test = "quit_without_a_map_sends_no_shutdown_packets_after_net_shutdown";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "idle-quit-log-socket");
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind log receiver");
    receiver
        .set_read_timeout(Some(Duration::from_millis(250)))
        .expect("set log timeout");
    let log_port = receiver.local_addr().expect("log receiver address").port();
    let (log, _rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: format!("ip 127.0.0.1\nlog on\nlogaddress_add 127.0.0.1 {log_port}\n"),
                max_players: 2,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("idle server starts");
    let mut discard = [0; 1400];
    while receiver.recv_from(&mut discard).is_ok() {}

    running.send_console("quit").expect("queue quit");
    running.wait().expect("server exits");

    let mut packets = Vec::new();
    while let Ok((len, _)) = receiver.recv_from(&mut discard) {
        packets.push(String::from_utf8_lossy(&discard[..len]).into_owned());
    }
    assert!(
        packets.iter().all(
            |packet| !packet.contains("Server shutdown") && !packet.contains("Log file closed")
        ),
        "NET_Shutdown has already closed the log socket: {packets:?}"
    );
}

#[test]
fn the_map_change_file_runs_before_the_server_file_and_at_every_map() {
    let test = "the_map_change_file_runs_before_the_server_file_and_at_every_map";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "mapchange");
    std::fs::write(game.join("own.cfg"), "echo ran own\nhostname of_own\n").expect("write");
    std::fs::write(game.join("server.cfg"), "echo ran server\n").expect("write");
    std::fs::write(game.join("change.cfg"), "echo ran change\n").expect("write");
    let (log, rx) = lines();
    let commands = "map de_dust2\nservercfgfile own.cfg\nmapchangecfgfile change.cfg\n";
    let running = start(as_hlds(game, commands), log).expect("server starts");
    running.send_console("echo first done").expect("send");
    let (ran, _) = until(&rx, "first done");
    assert_eq!(ran, ["change", "own"]);
    let port = running.local_addr().port();
    let reply = a2s_info(port, Duration::from_secs(5)).expect("a reply");
    assert!(reply[6..].starts_with(b"of_own\0de_dust2\0"));
    running.send_console("changelevel de_dust2").expect("send");
    let (ran, _) = until(&rx, "ran change");
    assert!(ran.is_empty(), "{ran:?}");
    running.stop().expect("server stops");
}

#[test]
fn a_wrong_map_leaves_the_server_up_for_a_map_command() {
    let Some(game) = common::game_dir_or_skip("a_wrong_map_leaves_the_server_up_for_a_map_command")
    else {
        return;
    };
    let game = linked_game(&game, "no-map");
    std::fs::write(game.join("server.cfg"), "echo ran server\n").expect("write");
    let (log, rx) = lines();
    let running = start(as_hlds(game, "map nosuch\n"), log).expect("server starts");
    until(&rx, "ran server");
    running.send_console("status").expect("send");
    until(&rx, "Can't \"status\", not connected");
    let port = running.local_addr().port();
    assert_eq!(a2s_info(port, Duration::from_millis(300)), None);
    running.send_console("maxplayers 12").expect("send");
    running.send_console("map de_dust2").expect("send");
    running.send_console("maxplayers").expect("send");
    let (ran, line) = until(&rx, "\"maxplayers\" is");
    assert_eq!(line, "\"maxplayers\" is \"12\"");
    assert!(ran.is_empty(), "server.cfg runs once: {ran:?}");
    let reply = a2s_info(port, Duration::from_secs(5)).expect("a reply");
    assert!(reply[6..].starts_with(b"Half-Life\0de_dust2\0"));
    running.stop().expect("server stops");
}

/// Host_InitializeGameDLL configures TCP/IP and initializes the game DLL before a bad `+map`
/// command reaches Host_Map_f.
#[test]
fn a_missing_start_map_reports_after_network_and_game_dll_initialization() {
    let test = "a_missing_start_map_reports_after_network_and_game_dll_initialization";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "missing-start-map-order");
    let (log, rx, history) = lines_with_history();
    let running = start(as_hlds(game, "map nosuch\n"), log).expect("server starts without a map");
    until(&rx, "map change failed: 'nosuch' not found on server.");
    let lines = history.lock().expect("history").clone();
    let at = |text: &str| {
        lines
            .iter()
            .position(|line| line.contains(text))
            .expect(text)
    };
    assert!(
        at("Server IP address") < at("tinyhlds game version")
            && at("tinyhlds game version") < at("map change failed: 'nosuch'"),
        "bad +map order: {lines:?}"
    );
    running.stop().expect("server stops");
}

#[test]
fn startup_map_errors_keep_their_cxx_timing_and_nested_order() {
    let test = "startup_map_errors_keep_their_cxx_timing_and_nested_order";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "startup-map-error-order");
    let (log, rx, history) = lines_with_history();
    let too_long = "x".repeat(55);
    let running = start(
        as_hlds(
            game,
            &format!("map {too_long}\nmap first_missing\nmap last_missing\n"),
        ),
        log,
    )
    .expect("invalid maps leave an idle server");
    until(
        &rx,
        "map change failed: 'first_missing' not found on server.",
    );
    let lines = history.lock().expect("history").clone();
    let at = |text: &str| {
        lines
            .iter()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:?}"))
    };
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("Base networking initialized."))
            && at("command string is too long") < at("Server IP address")
            && at("Server IP address") < at("tinyhlds game version"),
        "the overlong command is not deferred: {lines:?}"
    );
    assert!(
        at("last_missing") < at("first_missing"),
        "nested deferred +map errors are last-first: {lines:?}"
    );
    running.stop().expect("server stops");
}

/// The second Cbuf_Execute of Host_InitializeGameDLL runs with the game DLL loaded, so each
/// Host_Map_f prints its own error at once, in the order of the line.
#[test]
fn second_pass_map_errors_keep_command_order() {
    let test = "second_pass_map_errors_keep_command_order";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "second-pass-map-error-order");
    let (log, rx, history) = lines_with_history();
    let running = start(as_hlds(game, "wait\nmap nosuch1\nmap nosuch2\n"), log)
        .expect("invalid maps leave an idle server");
    until(&rx, "map change failed: 'nosuch2' not found on server.");
    let lines = history.lock().expect("history").clone();
    let at = |text: &str| {
        lines
            .iter()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text}: {lines:?}"))
    };
    assert!(
        at("nosuch1") < at("nosuch2"),
        "second-pass errors come without first-pass nesting: {lines:?}"
    );
    running.stop().expect("server stops");
}

/// A real client has already received its connectionless `B` reply.  The following netchan
/// packet is decoded with the client channel, rather than checked as raw UDP bytes, so the
/// assertion sees the `svc_disconnect` text that a player sees.
fn connected_client(sock: &UdpSocket, to: SocketAddr) -> Netchan {
    sock.send_to(b"\xff\xff\xff\xffgetchallenge\n", to)
        .expect("ask for connection challenge");
    let mut reply = [0; 1400];
    let (len, _) = sock.recv_from(&mut reply).expect("connection challenge");
    assert_eq!(reply[4], b'A', "S2C_CHALLENGE");
    let challenge = std::str::from_utf8(&reply[5..len])
        .expect("connection challenge text")
        .split_ascii_whitespace()
        .nth(1)
        .expect("connection challenge number");
    let mut connect = vec![0xff; 4];
    connect.extend_from_slice(
        format!(
            "connect 48 {challenge} \"\\prot\\3\\raw\\steam\\cdkey\\{}\" \"\\name\\map-test\"\n",
            "0".repeat(32)
        )
        .as_bytes(),
    );
    connect.extend([0; 16]);
    sock.send_to(&connect, to).expect("connect player");
    let (len, _) = sock.recv_from(&mut reply).expect("connection accepted");
    assert_eq!(reply[4], b'B', "connection reply: {:?}", &reply[..len]);
    Netchan::new(PathBuf::new(), 1024)
}

/// Host_Map drops its clients before the later `NET_Config(FALSE)` of a one-slot map. The packet
/// worker must deliver that same tick's goodbye before that close, just as it does when the
/// two-slot server keeps its port open.
#[test]
fn map_change_sends_the_connected_client_the_shutdown_packet_before_closing() {
    let test = "map_change_sends_the_connected_client_the_shutdown_packet_before_closing";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    for slots in [1, 2] {
        let (log, rx) = lines();
        let running = start(
            Options {
                game: Some(game.clone()),
                port: Some(0),
                hlds: Some(Hlds {
                    commands: "ip 127.0.0.1\nmap de_dust2\n".into(),
                    max_players: slots,
                    ..Hlds::default()
                }),
                ..Options::default()
            },
            log,
        )
        .expect("dedicated server starts");
        until(&rx, "tinyhlds:");
        let to = SocketAddr::V4(running.local_addr());
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind player");
        sock.set_read_timeout(Some(Duration::from_secs(3)))
            .expect("player timeout");
        let mut client = connected_client(&sock, to);
        running.send_console("map de_dust2").expect("change map");

        let mut wire = [0; 1400];
        let (len, _) = sock
            .recv_from(&mut wire)
            .unwrap_or_else(|error| panic!("{slots}-slot shutdown datagram: {error}"));
        let mut packet = NetMessage::new(wire[..len].to_vec());
        assert!(client.process(&mut packet), "{slots}-slot netchan packet");
        assert!(
            packet.data[packet.readcount..]
                .windows(b"Server shutting down\0".len())
                .any(|part| part == b"Server shutting down\0"),
            "{slots}-slot shutdown payload: {:?}",
            &packet.data[packet.readcount..]
        );
        running.stop().expect("server stops");
    }
}

/// `SV_ActivateServer` queues serverinfo for a connected one-slot client after `SV_SpawnServer` has
/// called `NET_Config(FALSE)`. The closed descriptor must not deliver those later packets. This
/// guard already passed before round 7; it protects existing behavior rather than proving the
/// deferred-close repair.
#[test]
fn one_slot_changelevel_keeps_activate_server_packets_off_the_closed_socket() {
    let test = "one_slot_changelevel_keeps_activate_server_packets_off_the_closed_socket";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let (log, rx) = lines();
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\nmap de_dust2\n".into(),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("one-slot dedicated server starts");
    until(&rx, "tinyhlds:");
    let to = SocketAddr::V4(running.local_addr());
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind player");
    sock.set_read_timeout(Some(Duration::from_millis(300)))
        .expect("player timeout");
    let _client = connected_client(&sock, to);
    let mut stale = [0; 1400];
    while sock.recv_from(&mut stale).is_ok() {}
    running
        .send_console("changelevel de_dust2")
        .expect("change level");
    running
        .send_console("echo one-slot changelevel complete")
        .expect("changelevel marker");
    until(&rx, "one-slot changelevel complete");
    let error = sock
        .recv_from(&mut stale)
        .expect_err("SV_ActivateServer packets must not use the closed one-slot socket");
    assert!(
        matches!(
            error.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ),
        "unexpected socket error: {error}"
    );
    running.stop().expect("server stops");
}

/// `changelevel2` loads the next map of a one-slot server, to the named start spot, and ends
/// the server when there is no such map.
#[test]
fn one_slot_changelevel2_loads_the_next_map() {
    let test = "one_slot_changelevel2_loads_the_next_map";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let (log, rx) = lines();
    let game = linked_game(&game, "changelevel2");
    let save = game.join("SAVE");
    let running = start(
        Options {
            game: Some(game),
            port: Some(0),
            hlds: Some(Hlds {
                commands: "ip 127.0.0.1\ndeveloper 1\nmap de_dust2\n".into(),
                max_players: 1,
                ..Hlds::default()
            }),
            ..Options::default()
        },
        log,
    )
    .expect("one-slot dedicated server starts");
    until(&rx, "tinyhlds:");
    while rx.try_recv().is_ok() {}
    running
        .send_console("changelevel2 de_dust2 spot")
        .expect("console");
    let mut seen = Vec::new();
    while !seen.iter().any(|l: &String| l.contains("Game Started")) {
        seen.push(rx.recv_timeout(Duration::from_secs(20)).expect("new map"));
    }
    let all = seen.join("\n");
    assert!(all.contains("Spawn Server de_dust2: [spot]"), "{all}");
    check_saved_level(&save);
    running
        .send_console("changelevel2 nowhere")
        .expect("console");
    let mut last = Vec::new();
    while let Ok(line) = rx.recv_timeout(Duration::from_secs(20)) {
        last.push(line);
    }
    let all = last.join("\n");
    assert!(
        all.contains("Host_Changelevel2_f: Couldn't load map nowhere"),
        "{all}"
    );
    assert!(running.stop().is_err(), "the server ended in Sys_Error");
}

/// The level left behind, as ParseSaveTables reads it: the entity table, then "Save Header" and the
/// light styles, then the entities the table points at.
fn check_saved_level(save: &Path) {
    let file = std::fs::read(save.join("de_dust2.HL1")).expect("the level's file");
    let int = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().expect("int")) as usize;
    assert_eq!(&file[..8], b"VALV\x71\0\0\0");
    let (size, edicts, tokens, token_size) = (int(8), int(12), int(16), int(20));
    assert_eq!(tokens, 0xfff);
    assert_eq!(file.len(), 24 + token_size + size);
    let names: Vec<&[u8]> = file[24..24 + token_size].split(|&b| b == 0).collect();
    let data = &file[24 + token_size..];
    // One block: its name and the fields by name.
    let block = |at: &mut usize| {
        let mut record = || {
            let short = |a: usize| usize::from(u16::from_le_bytes([data[a], data[a + 1]]));
            let (len, name) = (short(*at), names[short(*at + 2)]);
            let payload = &data[*at + 4..*at + 4 + len];
            *at += 4 + len;
            (String::from_utf8_lossy(name).into_owned(), payload.to_vec())
        };
        let (name, count) = record();
        let count = u32::from_le_bytes(count.try_into().expect("count"));
        let fields: BTreeMap<_, _> = (0..count).map(|_| record()).collect();
        (name, fields)
    };
    let number = |v: Option<&Vec<u8>>| {
        v.map_or(0, |v| {
            u32::from_le_bytes(v[..4].try_into().expect("int")) as usize
        })
    };
    let mut at = 0;
    let rows: Vec<_> = (0..edicts).map(|_| block(&mut at)).collect();
    assert!(rows.iter().all(|(name, _)| name == "ETABLE"));
    let start = at;
    let (name, header) = block(&mut at);
    assert_eq!(name, "Save Header");
    assert_eq!(number(header.get("entityCount")), edicts);
    assert_eq!(&header["mapName"][..9], b"de_dust2\0");
    for i in 0..number(header.get("lightStyleCount")) {
        let (name, style) = block(&mut at);
        assert_eq!(
            (name.as_str(), style["style"].len()),
            ("LIGHTSTYLE", 64),
            "{i}"
        );
    }
    let mut world = start + number(rows[0].1.get("location"));
    assert_eq!(world, at, "the entities follow the light styles");
    assert_eq!(&rows[0].1["classname"], b"worldspawn\0");
    let (name, entvars) = block(&mut world);
    assert_eq!(name, "ENTVARS");
    assert_eq!(entvars["classname"], b"worldspawn\0");
    assert_eq!(block(&mut world).0, "BASE");
    let patch = std::fs::read(save.join("de_dust2.HL3")).expect("the removed entities");
    assert_eq!(patch, [0; 4]);
}

/// Sends one connectionless packet to the server on `port` and returns the reply.
fn ask(sock: &UdpSocket, port: u16, text: &str) -> String {
    let packet = [&[0xff; 4], text.as_bytes()].concat();
    sock.send_to(&packet, (Ipv4Addr::LOCALHOST, port))
        .expect("send");
    let mut buf = [0; 1400];
    let (len, _) = sock.recv_from(&mut buf).expect(text);
    String::from_utf8_lossy(&buf[4..len]).into_owned()
}

#[test]
fn rcon_starts_the_first_map_and_keeps_its_challenge() {
    let test = "rcon_starts_the_first_map_and_keeps_its_challenge";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "rcon-no-map");
    let (log, _rx) = lines();
    let running = start(as_hlds(game, "rcon_password pw\n"), log).expect("server starts");
    let port = running.local_addr().port();
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(20)))
        .expect("timeout");
    // Nothing but rcon gets an answer, so the next reply is the one to the next question.
    let to = (Ipv4Addr::LOCALHOST, port);
    sock.send_to(b"\xff\xff\xff\xffgetchallenge\n", to)
        .expect("send");
    let reply = ask(&sock, port, "challenge rcon\n");
    let challenge = reply
        .strip_prefix("challenge rcon ")
        .and_then(|r| r.strip_suffix("\n\0"))
        .expect("a challenge")
        .to_string();
    let rcon = |words: &str| ask(&sock, port, &format!("rcon {challenge} {words}\n"));
    assert!(rcon("wrong echo hi").starts_with("lBad rcon_password."));
    assert!(rcon("pw hostname of_rcon").starts_with('l'));
    assert!(rcon("pw hostname").contains("\"hostname\" is \"of_rcon\""));
    assert!(rcon("pw map de_dust2").starts_with('l'));
    // Waits in the socket until the map runs.
    let reply = a2s_info(port, Duration::from_secs(20)).expect("a reply with a map");
    assert!(reply[6..].starts_with(b"of_rcon\0de_dust2\0"));
    assert!(rcon("pw hostname").contains("of_rcon"));
    running.stop().expect("server stops");
}

#[test]
fn a_bad_custom_hpk_is_deleted_before_the_commands_run() {
    let test = "a_bad_custom_hpk_is_deleted_before_the_commands_run";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "custom-hpk");
    let pak = game.join("custom.hpk");
    let _ = std::fs::remove_file(&pak);
    std::fs::write(&pak, "not a file of lumps").expect("write");
    let (log, rx) = lines();
    let running = start(as_hlds(game, "hpklist custom\n"), log).expect("server starts");
    until(&rx, "custom.hpk is not a PAK file, deleting");
    until(&rx, "ERROR: couldn't open custom.hpk.");
    assert!(!pak.exists());
    running.stop().expect("server stops");
}

#[test]
fn a_quit_after_the_map_on_the_command_line_ends_the_server() {
    let test = "a_quit_after_the_map_on_the_command_line_ends_the_server";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "map-quit");
    let (log, _rx) = lines();
    let running = start(as_hlds(game, "map de_dust2\nquit\n"), log).expect("server starts");
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || done.send(running.wait().is_ok()));
    assert_eq!(ended.recv_timeout(Duration::from_secs(20)), Ok(true));
}

#[test]
fn a_map_after_a_wait_on_the_command_line_still_loads() {
    let test = "a_map_after_a_wait_on_the_command_line_still_loads";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "wait-map");
    let (log, _rx) = lines();
    let commands = "wait\nhostname waited\nmap de_dust2\n";
    let running = start(as_hlds(game, commands), log).expect("server starts");
    let port = running.local_addr().port();
    let reply = a2s_info(port, Duration::from_secs(20)).expect("a reply with a map");
    assert!(reply[6..].starts_with(b"waited\0de_dust2\0"));
    running.stop().expect("server stops");
}

#[test]
fn a_command_line_that_always_waits_does_not_stop_the_start() {
    let test = "a_command_line_that_always_waits_does_not_stop_the_start";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "wait-loop");
    std::fs::write(game.join("loop.cfg"), "wait\nexec loop.cfg\n").expect("write");
    let (done, started) = mpsc::channel();
    std::thread::spawn(move || {
        let (log, _rx) = lines();
        let running = start(as_hlds(game, "exec loop.cfg\n"), log).expect("server starts");
        done.send(running.stop().is_ok())
    });
    assert_eq!(started.recv_timeout(Duration::from_secs(20)), Ok(true));
}

/// Host_KillServer_f ends the map and leaves the console, where the next map may have other player
/// slots.
#[test]
fn shutdownserver_ends_the_map_and_the_console_starts_the_next() {
    let test = "shutdownserver_ends_the_map_and_the_console_starts_the_next";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "shutdownserver");
    let (log, rx) = lines();
    let running = start(as_hlds(game, "map de_dust2\n"), log).expect("server starts");
    let port = running.local_addr().port();
    let before = a2s_info(port, Duration::from_secs(20)).expect("a reply with a map");
    running.send_console("shutdownserver").expect("send");
    running.send_console("changelevel de_dust2").expect("send");
    until(&rx, "Only the server may changelevel");
    assert_eq!(a2s_info(port, Duration::from_millis(300)), None);
    running.send_console("maxplayers 10").expect("send");
    running.send_console("hostname again").expect("send");
    running.send_console("map de_dust2").expect("send");
    // A question before the map runs gets no answer.
    let ask = |_| a2s_info(port, Duration::from_millis(200));
    let after = (0..100).find_map(ask);
    let after = after.expect("a reply with the next map");
    assert!(after[6..].starts_with(b"again\0de_dust2\0"));
    // The byte after the players is the number of slots.
    let slots = |reply: &[u8]| {
        let mut texts = reply[6..].splitn(5, |b| *b == 0);
        texts.nth(4).expect("the numbers")[3]
    };
    assert_ne!(slots(&before), 10);
    assert_eq!(slots(&after), 10);
    let (_, _, restart) = running.stop().expect("server stops");
    assert!(!restart);
}

#[test]
fn the_restart_command_ends_the_server_to_start_it_again() {
    let test = "the_restart_command_ends_the_server_to_start_it_again";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "restart-command");
    for commands in ["", "map de_dust2\n"] {
        let (log, _rx) = lines();
        let running = start(as_hlds(game.clone(), commands), log).expect("server starts");
        if !commands.is_empty() {
            a2s_info(running.local_addr().port(), Duration::from_secs(20)).expect("a map");
        }
        running.send_console("_restart").expect("send");
        let (done, ended) = mpsc::channel();
        std::thread::spawn(move || done.send(running.wait().is_ok_and(|(.., restart)| restart)));
        assert_eq!(ended.recv_timeout(Duration::from_secs(20)), Ok(true));
    }
}

/// A stop of the program that comes while a map ends is not lost, and a frame that the scale
/// makes minutes long does not hold it up.
#[test]
fn a_stop_is_seen_at_the_end_of_a_map_and_in_a_long_frame() {
    let test = "a_stop_is_seen_at_the_end_of_a_map_and_in_a_long_frame";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "stop");
    let ends = ["shutdownserver"; 8].into_iter().chain(["_restart"; 2]);
    for (n, command) in ends.chain(["sys_timescale 0.00001"]).enumerate() {
        let (log, rx) = lines();
        let running = start(as_hlds(game.clone(), "map de_dust2\n"), log).expect("starts");
        running.send_console(command).expect("send");
        if command.starts_with("sys_timescale") {
            running.send_console("echo heard").expect("send");
            until(&rx, "heard");
        }
        // Another moment of the end of the map each time, and the long frame has begun.
        std::thread::sleep(Duration::from_millis(5 * n as u64));
        let (done, ended) = mpsc::channel();
        std::thread::spawn(move || done.send(running.stop().map(|ended| ended.2)));
        let ended = ended.recv_timeout(Duration::from_secs(2));
        assert_eq!(ended, Ok(Ok(false)), "{command}, run {n}");
    }
}

/// `realtime` goes on at its scale when the map ends, and the bans with it.
#[test]
fn the_scaled_clock_goes_on_without_a_map() {
    let test = "the_scaled_clock_goes_on_without_a_map";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "scaled-clock");
    let (log, rx) = lines();
    let running = start(as_hlds(game, "map de_dust2\n"), log).expect("server starts");
    let port = running.local_addr().port();
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(20)))
        .expect("timeout");
    // Five minutes are a second here.
    let ban = "sys_timescale 300; addip 5 127.0.0.1; echo banned";
    for line in [&format!("{ban}; shutdownserver"), ban] {
        running.send_console(line).expect("send");
        until(&rx, "banned");
        assert!(
            ask(&sock, port, "challenge rcon\n").starts_with('l'),
            "{line}"
        );
        std::thread::sleep(Duration::from_millis(1500));
        let reply = ask(&sock, port, "challenge rcon\n");
        assert!(reply.starts_with("challenge rcon "), "{line}: {reply}");
    }
    running.stop().expect("server stops");
}

/// The options of the command line reach the session with Steam of the running server.
#[test]
fn nomaster_reaches_the_steam_session() {
    let test = "nomaster_reaches_the_steam_session";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    for nomaster in [false, true] {
        let game = linked_game(&game, &format!("steam-nomaster-{nomaster}"));
        // A link to the add-ons of the real folder would be written through.
        let _ = std::fs::remove_file(game.join("addons"));
        let configs = game.join("addons/th/configs");
        std::fs::create_dir_all(&configs).expect("configs");
        std::fs::write(
            configs.join("steam.toml"),
            "enabled = true\nlibrary = \"/nonexistent/steamclient.so\"\n",
        )
        .expect("steam.toml");
        let (log, rx, history) = lines_with_history();
        let mut opts = as_hlds(game, "sv_lan 0\nmap de_dust2\n");
        opts.hlds.as_mut().expect("hlds").steam.nomaster = nomaster;
        let running = start(opts, log).expect("server starts");
        let missing = if cfg!(windows) {
            "Steam: no steamclient64.dll found"
        } else {
            "Steam: no steamclient.so found"
        };
        until(&rx, missing);
        let told = history
            .lock()
            .expect("history")
            .iter()
            .any(|line| line.contains("Master server communication disabled."));
        assert_eq!(told, nomaster);
        drop(running);
    }
}

/// LoadEntityDLLs: an empty liblist.gam stops the start, and with `-dev` the console names the game
/// library of the file.
#[test]
fn liblist_gam_is_checked_and_named_at_the_start() {
    let test = "liblist_gam_is_checked_and_named_at_the_start";
    let Some(game) = common::game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game, "liblist-start");
    // A link to the file of the real folder would be written through.
    let liblist = game.join("liblist.gam");
    std::fs::remove_file(&liblist).expect("the game has a liblist.gam");
    std::fs::write(&liblist, "").expect("write");
    let (log, _rx, history) = lines_with_history();
    assert!(start(as_hlds(game.clone(), "map de_dust2\n"), log).is_err());
    let why = "Game listing file size is bogus [liblist.gam: size 0]";
    let said = history
        .lock()
        .expect("history")
        .iter()
        .any(|line| line.contains(why));
    assert!(said);
    std::fs::write(&liblist, "gamedll_linux \"dlls/cs.so\"\n").expect("write");
    let (log, rx, history) = lines_with_history();
    let mut opts = as_hlds(game, "map de_dust2\n");
    opts.hlds.as_mut().expect("hlds").dev = true;
    let running = start(opts, log).expect("server starts");
    until(&rx, "Dll loaded for mod Counter-Strike");
    let told = history
        .lock()
        .expect("history")
        .iter()
        .any(|line| line.contains("Adding:  cstrike/dlls/cs.so"));
    assert!(told);
    drop(running);
}

/// SV_CheckConnectionLessRateLimits: with `sv_logblocks` the log names an address whose packet was
/// over the rate limit.
#[test]
fn sv_logblocks_logs_a_packet_over_the_rate_limit() {
    let Some(game) = common::game_dir_or_skip("sv_logblocks_logs_a_packet_over_the_rate_limit")
    else {
        return;
    };
    let game = linked_game(&game, "logblocks");
    let (log, _rx, history) = lines_with_history();
    let commands = "log on\nsv_logblocks 1\nmap de_dust2\n";
    let running = start(as_hlds(game, commands), log).expect("server starts");
    let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let to = SocketAddr::from((Ipv4Addr::LOCALHOST, running.local_addr().port()));
    let want = format!(
        "Traffic from {} was blocked for exceeding rate limits",
        client.local_addr().expect("address")
    );
    let end = Instant::now() + Duration::from_secs(20);
    let mut logged = false;
    while !logged && Instant::now() < end {
        // More than the 180 that one address may send in the window.
        for _ in 0..50 {
            client.send_to(b"\xff\xff\xff\xffping", to).expect("send");
        }
        std::thread::sleep(Duration::from_millis(50));
        logged = history
            .lock()
            .expect("history")
            .iter()
            .any(|line| line.contains(&want));
    }
    assert!(logged);
}

/// Mod_AdInit: the first map says that the file of `-ad` is not there.
#[test]
fn a_missing_ad_file_is_named_at_the_first_map() {
    let Some(game) = common::game_dir_or_skip("a_missing_ad_file_is_named_at_the_first_map") else {
        return;
    };
    let game = linked_game(&game, "ad-file");
    let (log, _rx, history) = lines_with_history();
    let mut opts = as_hlds(game, "map de_dust2\n");
    opts.hlds.as_mut().expect("hlds").ad_file = Some("no-such.wad".to_string());
    let running = start(opts, log).expect("server starts");
    let said = history
        .lock()
        .expect("history")
        .iter()
        .any(|line| line.contains("No -ad file specified, skipping"));
    assert!(said);
    drop(running);
}
