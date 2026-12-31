//! The session with Steam, through `connect` and the frame, against a stand-in library.

use std::path::Path;

use super::*;
use crate::server_log::ConsoleCapture;

pub(super) struct Harness {
    pub(super) folder: crate::hashpak::tests::Folder,
    pub(super) library: PathBuf,
    pub(super) server: SignonServer<Quiet>,
    pub(super) lines: mpsc::Sender<Vec<u8>>,
    pub(super) shown: ConsoleCapture,
    pub(super) _lobby: Lobby,
    pub(super) now: Instant,
    pub(super) out: Vec<Outgoing>,
}

/// A server with these `steam.toml` settings, where `LIB` stands for the stand-in library.
/// None leaves the file out.
fn harness(test: &str, settings: Option<&str>) -> Harness {
    harness_with(test, settings, SteamStart::default())
}

fn harness_with(test: &str, settings: Option<&str>, start: SteamStart) -> Harness {
    harness_files(test, settings, start, None)
}

/// With `identity.toml` too.
pub(super) fn harness_files(
    test: &str,
    settings: Option<&str>,
    start: SteamStart,
    identity: Option<&str>,
) -> Harness {
    harness_lan(test, settings, start, identity, false)
}

/// With `sv_lan` as the map starts with it, before the first frame can start a session.
fn harness_lan(
    test: &str,
    settings: Option<&str>,
    start: SteamStart,
    identity: Option<&str>,
    lan: bool,
) -> Harness {
    let folder = crate::hashpak::tests::Folder::new(test);
    std::fs::create_dir_all(folder.dir.join("addons/th/configs")).expect("configs");
    let library = gs_steam::fake::build(&folder.dir);
    if let Some(settings) = settings {
        // A TOML string in quotes reads a `\` as the start of an escape.
        let path = library
            .to_str()
            .expect("a plain path")
            .replace('\\', "\\\\");
        let settings = settings.replace("LIB", &path);
        std::fs::write(folder.dir.join("addons/th/configs/steam.toml"), settings)
            .expect("steam.toml");
    }
    if let Some(identity) = identity {
        std::fs::write(folder.dir.join("addons/th/configs/identity.toml"), identity)
            .expect("identity.toml");
    }
    let info = SignonInfo {
        fs_root: folder.dir.clone(),
        ..info_with_deltas()
    };
    let (lobby, frees_tx) = lobby_pair(4);
    let (lines, rx) = mpsc::channel();
    let shown = ConsoleCapture::default();
    let mut run = console_run(rx);
    run.log = shown.sink();
    // The last folder is the game's own.
    run.files = GameFs::new(vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata"),
        folder.dir.clone(),
    ]);
    let mut server = SignonServer::new(info, 4, frees_tx, quiet())
        .with_console(run)
        .with_steam_start(start);
    server.steam_lan = lan;
    shown.install(&mut server.cvars, PathBuf::new());
    let mut h = Harness {
        folder,
        library,
        server,
        lines,
        shown,
        _lobby: lobby,
        now: Instant::now(),
        out: Vec::new(),
    };
    h.command("mp_logfile 0; log on; mp_logecho 1; developer 0");
    h
}

pub(super) const ON: &str = "enabled = true\nlibrary = \"LIB\"\n";

impl Harness {
    pub(super) fn tick(&mut self) {
        self.now += Duration::from_millis(2);
        self.server.tick(self.now, &mut self.out);
    }

    pub(super) fn command(&mut self, line: &str) {
        self.lines.send(line.as_bytes().to_vec()).expect("console");
        self.tick();
    }

    /// Each line of the console, without its newline.
    pub(super) fn console(&self) -> String {
        self.shown.lines().join("\n") + "\n"
    }

    fn log(&self) -> String {
        gs_steam::fake::log(&self.library)
    }

    /// Ticks until `done`, which the Steam thread brings about.
    #[track_caller]
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..2000 {
            self.tick();
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("no {what}\n{}\n{}", self.console(), self.log());
    }

    pub(super) fn logged_on(&mut self) {
        self.until("logon", |h| h.server.steam.secure());
    }

    /// The first reply to `from` that is a connect answer.
    pub(super) fn reply(&self, from: SocketAddrV4) -> Option<&[u8]> {
        self.out
            .iter()
            .find(|o| o.to == from && matches!(o.data.get(4), Some(b'B' | b'9')))
            .map(|o| &o.data[4..])
    }

    /// Connects with `ticket` and waits for the answer.
    pub(super) fn join(&mut self, from: SocketAddrV4, ticket: &[u8]) -> Vec<u8> {
        self.out.clear();
        let first = self
            .server
            .connect(from, &connect_ticket(*from.ip(), ticket), self.now);
        if !first.is_empty() {
            return first[4..].to_vec();
        }
        self.until("answer", |h| h.reply(from).is_some());
        self.reply(from).expect("a reply").to_vec()
    }

    pub(super) fn account(&self, slot: usize) -> Option<u32> {
        self.server.infos[slot].id.account
    }

    pub(super) fn connected(&self, slot: usize) -> bool {
        self.server.clients[slot].is_some()
    }
}

pub(super) fn connect_ticket(ip: Ipv4Addr, ticket: &[u8]) -> Vec<u8> {
    let mut packet = connect_from(ip, b"\\name\\probe\\rate\\100000");
    packet.truncate(packet.len() - 16);
    packet.extend_from_slice(ticket);
    packet
}

pub(super) fn address(n: u8) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, n), 40000 + u16::from(n))
}

/// The 64-bit id of account `n`.
fn id(n: u32) -> u64 {
    0x0110_0001_0000_0000 + u64::from(n)
}

pub(super) fn ticket(n: u32) -> Vec<u8> {
    format!("id:{}", id(n)).into_bytes()
}

#[test]
fn a_player_joins_with_the_id_steam_approves() {
    let mut h = harness("steam-join", Some(ON));
    h.logged_on();
    assert!(h
        .console()
        .contains("Connection to Steam servers successful.\n"));
    assert!(h.console().contains("   VAC secure mode is activated.\n"));
    let log = h.log();
    for call in [
        "bind 2130706433 26900\n",
        "user type 3\n",
        "init 2130706433 27015 65535 2 10 1.0.1.4\n",
        "product valve\n",
        "dedicated 1\n",
        "logon\n",
        "heartbeats 1\ninterval 400\n",
    ] {
        assert!(log.contains(call), "{call}{log}");
    }

    let from = address(1);
    let reply = h.join(from, &ticket(7));
    let text = String::from_utf8_lossy(&reply);
    assert!(
        text.starts_with("B ") && text.contains("\" 1 "),
        "secure: {text}"
    );
    h.until("approval", |h| h.account(0) == Some(7));
    h.until("log line", |h| {
        h.console()
            .contains("<STEAM_0:1:3><>\" STEAM USERID validated")
    });
    assert!(h.log().contains(&format!("auth {} ", 0x7f00_0001u32)));
    let userinfo = &h.server.infos[0].ident.userinfo;
    let sid = id(7).to_string();
    assert_eq!(
        gs_proto::info::info_value_for_key(userinfo, b"*sid"),
        sid.as_bytes()
    );
    // Steam is told what the server is, with its key values.
    h.now += Duration::from_secs(2);
    h.until("details", |h| h.log().contains("key mp_"));
    for call in [
        "clearkeys\n",
        "maxplayers 4\n",
        "bots 0\n",
        "map de_dust2\n",
    ] {
        assert!(h.log().contains(call), "{call}{}", h.log());
    }

    h.command("status");
    h.until("status", |h| {
        let end = format!(" secure  (10) tinyhlds {}\n", crate::VERSION);
        h.console().contains(&end)
    });
    let live = h.server.live_info().steam.expect("a session");
    assert_eq!((live.id, live.secure), (90000000000000001, true));

    // A packet the server does not answer is Steam's, and Steam's packets go out.
    live.packets
        .send(b"\xff\xff\xff\xffmaster", 0x7f00_0001, 27011);
    h.out.clear();
    h.until("a packet", |h| {
        h.out
            .iter()
            .any(|o| o.data == b"\xff\xff\xff\xffsteam:\xff\xff\xff\xffmaster")
    });
}

#[test]
fn a_ticket_steam_refuses_takes_no_slot() {
    let mut h = harness("steam-refused", Some(ON));
    h.logged_on();
    let reply = h.join(address(1), b"forged");
    assert_eq!(reply, b"9STEAM validation rejected\n\0");
    assert!(!h.connected(0));
    let reply = h.join(address(2), b"");
    assert!(reply.starts_with(b"9STEAM certificate length error! 0/1024"));
}

#[test]
fn a_player_steam_refuses_later_is_dropped_and_logged_off() {
    let mut h = harness("steam-deny", Some(ON));
    h.logged_on();
    h.join(address(1), &ticket(7));
    h.join(address(2), format!("id:{} wait", id(8)).as_bytes());
    gs_steam::fake::command(&h.library, &format!("deny {} 5", id(7)));
    gs_steam::fake::command(&h.library, &format!("kick {} 4", id(8)));
    h.until("drops", |h| !h.connected(0) && !h.connected(1));
    h.until("logoffs", |h| {
        [7, 8]
            .iter()
            .all(|&n| h.log().contains(&format!("disconnect {}\n", id(n))))
    });
    assert!(h.console().contains("VAC banned from secure server"));
}

/// The approval comes after the join: the ban is checked then, and admins see the id then.
#[test]
fn an_id_approved_after_the_join_is_checked_against_the_bans() {
    let mut h = harness("steam-ban", Some(ON));
    h.logged_on();
    h.command("banid 0 STEAM_0:1:3");
    h.join(address(1), format!("id:{} wait", id(7)).as_bytes());
    assert_eq!(h.account(0), None, "not approved yet");
    h.out.clear();
    gs_steam::fake::command(&h.library, &format!("approve {}", id(7)));
    h.until("the ban", |h| !h.connected(0));
    assert!(h.out.iter().any(|o| o
        .data
        .ends_with(b"You have been banned from this server\n\0")));
    assert!(h.console().contains("is in server ban list"));
}

#[test]
fn the_same_id_twice_is_refused() {
    let mut h = harness("steam-twice", Some(ON));
    h.logged_on();
    h.join(address(1), &ticket(7));
    h.until("approval", |h| h.account(0) == Some(7));
    h.join(address(2), &ticket(7));
    h.until("the drop", |h| h.connected(0) && !h.connected(1));
    assert!(h.console().contains("in use on this server"));
}

#[test]
fn a_reconnect_ends_the_old_session_first_and_a_shutdown_logs_off() {
    let mut h = harness("steam-again", Some(ON));
    h.logged_on();
    h.join(address(1), &ticket(7));
    h.join(address(1), &ticket(7));
    let log = h.log();
    let first = log.find("auth ").expect("asked");
    let second = log.rfind("auth ").expect("asked again");
    let end = log.find(&format!("disconnect {}\n", id(7)));
    assert!(end.is_some_and(|end| first < end && end < second), "{log}");
    h.until("approval", |h| h.account(0) == Some(7));
    // What the server loop does after the tick that runs "quit".
    h.command("quit");
    h.server.shutdown(&mut Vec::new());
    for _ in 0..1000 {
        if h.log().contains("shutdown\n") {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let log = h.log();
    assert!(
        log.contains("heartbeats 0\nlogoff\nrelease user\nrelease pipe\nshutdown\n"),
        "{log}"
    );
}

/// Without the file, with it off and with sv_lan 1 a connect is answered at once with the
/// bytes it is answered with today, and no library is loaded.
#[test]
fn without_steam_nothing_changes() {
    let mut replies = Vec::new();
    for (test, settings, lan) in [
        ("steam-none", None, false),
        (
            "steam-off",
            Some("enabled = false\nlibrary = \"LIB\"\n"),
            false,
        ),
        ("steam-lan", Some(ON), true),
    ] {
        let mut h = harness_lan(test, settings, SteamStart::default(), None, lan);
        h.tick();
        let now = h.now;
        let from = address(1);
        let reply = h
            .server
            .connect(from, &connect_ticket(*from.ip(), b"forged"), now);
        replies.push(reply);
        assert!(h.server.steam.worker.is_none(), "{test}");
        assert_eq!(h.log(), "");
        assert!(h.server.live_info().steam.is_none());
        h.command("status");
        let end = format!(" insecure  (10) tinyhlds {}\n", crate::VERSION);
        assert!(h.console().contains(&end));
        assert!(Path::new(&h.folder.dir).exists());
    }
    assert_eq!(replies[0].get(4), Some(&b'B'));
    assert!(replies.iter().all(|r| r == &replies[0]), "{replies:?}");
}

#[test]
fn a_missing_library_is_said_once_and_the_server_runs_as_before() {
    let mut h = harness(
        "steam-missing",
        Some("enabled = true\nlibrary = \"/nonexistent/steamclient.so\"\n"),
    );
    h.until("the line", |h| {
        h.console().contains("running without Steam")
    });
    for _ in 0..50 {
        h.tick();
    }
    assert_eq!(h.console().matches("running without Steam").count(), 1);
    let reply = h.join(address(1), b"anything");
    assert_eq!(reply[0], b'B');
    assert_eq!(h.account(0), None);
}

/// Random and cut-off connects while Steam is asked: nothing panics, and the waiting ones are
/// bounded.
#[test]
fn hostile_connects_with_steam_are_bounded() {
    let mut h = harness("steam-hostile", Some(ON));
    h.logged_on();
    let mut seed = 0x9e37_79b9_u64;
    let mut random = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize
    };
    for round in 0..600 {
        let from = address((round % 200) as u8 + 1);
        let ticket: Vec<u8> = (0..random() % 1100).map(|_| random() as u8).collect();
        let mut packet = connect_ticket(*from.ip(), &ticket);
        match round % 3 {
            0 => packet.truncate(random() % (packet.len() + 1)),
            1 => {
                let at = random() % packet.len();
                packet[at] = random() as u8;
            }
            _ => {}
        }
        h.server.connect(from, &packet, h.now);
    }
    h.now += Duration::from_secs(20);
    for _ in 0..200 {
        h.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    // Callbacks too short for their layout change nothing.
    for callback in [101, 102, 103, 115, 201, 202, 203, 999] {
        gs_steam::fake::command(&h.library, &format!("raw {callback} 3"));
    }
    for _ in 0..200 {
        h.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(h.join(address(1), b"forged")[0], b'9');
}

/// CSteam3Server::Activate says it of `-nomaster` once for the map, with `sv_lan 1` and without
/// Steam too.
#[test]
fn nomaster_is_said_once_without_a_session() {
    let start = SteamStart {
        nomaster: true,
        ..SteamStart::default()
    };
    let mut h = harness_with("steam-nomaster-said", None, start);
    h.command("sv_lan 1");
    h.command("sv_lan 0");
    let said = h
        .console()
        .matches("Master server communication disabled.\n")
        .count();
    assert_eq!(said, 1, "{}", h.console());
}

#[test]
fn the_start_options_win_over_the_file() {
    let start = SteamStart {
        insecure: true,
        port: Some(27777),
        nomaster: true,
    };
    let mut h = harness_with("steam-options", Some(ON), start);
    h.until("logon", |h| {
        h.console()
            .contains("Connection to Steam servers successful.\n")
    });
    let log = h.log();
    assert!(log.contains("bind 2130706433 27777\n"), "{log}");
    assert!(log.contains("user type 3\n"), "{log}");
    assert!(log.contains("init 2130706433 27015 65535 0 10 "), "{log}");
    assert!(!log.contains("heartbeats 1"), "{log}");
    assert!(h
        .console()
        .contains("Master server communication disabled.\n"));
    assert!(!h.server.steam.secure());
}

#[test]
fn a_dead_steam_thread_answers_the_tickets_that_wait() {
    let mut h = harness("steam-dead", Some(ON));
    h.logged_on();
    h.server.steam.die();
    let reply = h.join(address(1), &ticket(7));
    assert!(reply.starts_with(b"B "), "{reply:?}");
    assert!(
        String::from_utf8_lossy(&reply).contains("\" 0 "),
        "insecure"
    );
    assert!(h
        .console()
        .contains("Steam: its thread has stopped, running without Steam.\n"));
    assert!(h.server.live_info().steam.is_none());
    assert!(h.connected(0));
    assert_eq!(h.join(address(2), b"forged")[0], b'B');
}

/// The old player of a refused reconnect keeps the slot, with its Steam session ended.
#[test]
fn a_refused_reconnect_leaves_the_old_player_without_a_session() {
    let mut h = harness("steam-reconnect-refused", Some(ON));
    h.logged_on();
    h.join(address(1), &ticket(7));
    h.until("approval", |h| h.account(0) == Some(7));
    let userid = h.server.infos[0].ident.userid;
    let reply = h.join(address(1), b"forged");
    assert_eq!(reply, b"9STEAM validation rejected\n\0");
    assert!(h.connected(0));
    assert_eq!(h.account(0), None);
    assert_ne!(h.server.infos[0].ident.userid, userid);
    assert!(h.console().contains(":reconnect\n"));
    h.until("logoff", |h| {
        h.log().contains(&format!("disconnect {}\n", id(7)))
    });
}
