//! Dedicated-process socket transition checks.  The binary path is used here because Sys_Error
//! ends by SIGSEGV after it writes its files, which the in-process API deliberately represents
//! with `SYS_ERROR_EXIT`.

#[path = "common/link.rs"]
mod link;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// Sys_Error ends the process by SIGSEGV on Linux, and with code 255 on Windows.
fn assert_sys_error_status(status: std::process::ExitStatus) {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGSEGV));
    }
    #[cfg(not(unix))]
    assert_eq!(status.code(), Some(255));
}

static COPY_ID: AtomicUsize = AtomicUsize::new(0);

/// A failing assertion must not leave a dedicated server listening for the next test.
struct ChildGuard(Child);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(child)
    }
}

impl std::ops::Deref for ChildGuard {
    type Target = Child;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ChildGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn game_dir_or_skip(test: &str) -> Option<PathBuf> {
    let Some(bsp) = std::env::var_os("TINYHLDS_DE_DUST2").map(PathBuf::from) else {
        eprintln!("skipped {test}: TINYHLDS_DE_DUST2 is not set");
        return None;
    };
    bsp.parent()?.parent().map(Path::to_path_buf)
}

fn linked_game(game: &Path) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "net-socket-lifecycle-{}-{}",
        std::process::id(),
        COPY_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let copy = root.join("cstrike");
    std::fs::create_dir_all(&copy).expect("create game folder");
    std::fs::create_dir(copy.join("logs")).expect("create empty test logs");
    std::fs::File::create(copy.join("sys_error.log")).expect("create empty test sys_error log");
    let link = link::link;
    link(&game.with_file_name("valve"), &root.join("valve"));
    for entry in std::fs::read_dir(game).expect("read game folder") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let own = copy.join(&name);
        if name != "logs" && name != "sys_error.log" {
            link(&entry.path(), &own);
        }
    }
    copy
}

fn wait_for(rx: &mpsc::Receiver<String>, text: &str) -> String {
    loop {
        let line = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("dedicated console line");
        if line.contains(text) {
            return line;
        }
    }
}

#[test]
fn a_taken_reopen_has_sys_error_text_and_native_signal() {
    let test = "a_taken_reopen_has_sys_error_text_and_native_signal";
    let Some(game) = game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game);
    let reservation = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve dedicated port");
    let port_text = reservation
        .local_addr()
        .expect("reserved address")
        .port()
        .to_string();
    drop(reservation);
    std::fs::write(game.join("change.cfg"), "echo changed map\n").expect("map-change cfg");
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
            .args([
                "-game",
                game.to_str().expect("UTF-8 game path"),
                "-port",
                &port_text,
                "-maxplayers",
                "1",
                "+ip",
                "127.0.0.1",
                "+log",
                "on",
                "+map",
                "de_dust2",
                "+mapchangecfgfile",
                "change.cfg",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start dedicated binary with +ip 127.0.0.1"),
    );
    let stdout = child.stdout.take().expect("stdout");
    let (lines_tx, lines_rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(stdout).lines() {
            let line = line.expect("dedicated stdout");
            all.push_str(&line);
            all.push('\n');
            let _ = lines_tx.send(line);
        }
        all
    });
    let mut stdin = child.stdin.take().expect("stdin");

    let server_ip = wait_for(&lines_rx, "Server IP address");
    let port = server_ip
        .rsplit(':')
        .next()
        .expect("address has a port")
        .parse::<u16>()
        .expect("server port");
    wait_for(&lines_rx, "listening for queries");
    writeln!(stdin, "changelevel de_dust2").expect("changelevel");
    wait_for(&lines_rx, "changed map");
    writeln!(stdin, "shutdownserver\necho idle").expect("shutdownserver");
    wait_for(&lines_rx, "idle");
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).expect("one-slot port is released");
    writeln!(stdin, "maxplayers 8\nmap de_dust2").expect("reopen map");

    let status = child.wait().expect("dedicated process ends");
    drop(stdin);
    let stdout = reader.join().expect("stdout reader");
    let mut stderr_bytes = Vec::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_end(&mut stderr_bytes)
        .expect("read stderr");
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    drop(held);

    assert_sys_error_status(status);
    let error = std::fs::read_to_string(game.join("sys_error.log")).expect("Sys_Error log");
    assert!(error.contains("(map \"\") NET_OpenIP: Couldn't allocate dedicated server IP port"));
    assert!(
        !stdout.contains("tinyhlds: server error:") && !stderr.contains("tinyhlds: server error:"),
        "Sys_Error exits directly instead of wrapping its text: stdout={stdout:?}, stderr={stderr:?}"
    );
    let _ = std::fs::remove_dir_all(game.parent().expect("test root"));
}

#[test]
fn a_taken_one_slot_first_open_names_the_loaded_map_in_sys_error() {
    let test = "a_taken_one_slot_first_open_names_the_loaded_map_in_sys_error";
    let Some(game) = game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game);
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("hold dedicated port");
    let port = held.local_addr().expect("held address").port();
    let port_text = port.to_string();
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
            .args([
                "-game",
                game.to_str().expect("UTF-8 game path"),
                "-port",
                &port_text,
                "-maxplayers",
                "1",
                "+ip",
                "127.0.0.1",
                "+log",
                "on",
                "+sv_log_singleplayer",
                "1",
                "+map",
                "de_dust2",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start dedicated binary with +ip 127.0.0.1"),
    );
    let status = child.wait().expect("dedicated process ends");
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    drop(held);

    assert_sys_error_status(status);
    let error = std::fs::read_to_string(game.join("sys_error.log")).expect("Sys_Error log");
    assert!(
        error.contains("(map \"de_dust2\") NET_OpenIP: Couldn't allocate dedicated server IP port")
    );
    let started = std::fs::read_dir(game.join("logs"))
        .expect("map logging started")
        .filter_map(Result::ok)
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .any(|text| text.contains("Started map \"de_dust2\""));
    assert!(
        started,
        "Sys_InitGame reaches NET_Config only after the one-slot map starts"
    );
    assert!(
        !stdout.contains("tinyhlds: server error:") && !stderr.contains("tinyhlds: server error:"),
        "Sys_Error exits directly instead of wrapping its text: stdout={stdout:?}, stderr={stderr:?}"
    );
    let _ = std::fs::remove_dir_all(game.parent().expect("test root"));
}

#[test]
fn a_taken_multiplayer_start_stops_before_the_game_dll_with_a_null_map() {
    let test = "a_taken_multiplayer_start_stops_before_the_game_dll_with_a_null_map";
    let Some(game) = game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game);
    std::fs::write(game.join("game.cfg"), "echo game config ran\n").expect("game config");
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("hold dedicated port");
    let port_text = held.local_addr().expect("held address").port().to_string();
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
            .args([
                "-game",
                game.to_str().expect("UTF-8 game path"),
                "-port",
                &port_text,
                "-maxplayers",
                "2",
                "+ip",
                "127.0.0.1",
                "+map",
                "de_dust2",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start dedicated binary with +ip 127.0.0.1"),
    );
    let status = child.wait().expect("dedicated process ends");
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    drop(held);

    assert_sys_error_status(status);
    let error = std::fs::read_to_string(game.join("sys_error.log")).expect("Sys_Error log");
    assert!(
        error.contains("(map \"(null)\") NET_OpenIP: Couldn't allocate dedicated server IP port"),
        "Host_InitializeGameDLL opens TCP/IP before the map: {error}"
    );
    assert!(
        !stdout.contains("tinyhlds game version") && !stdout.contains("game config ran"),
        "the bind failure precedes the game DLL and map load: stdout={stdout:?}, stderr={stderr:?}"
    );
    let _ = std::fs::remove_dir_all(game.parent().expect("test root"));
}

/// The dedicated launcher reads stdin in its frame loop, after Sys_InitGame has bound the one-slot
/// port and the inserted server.cfg has run. Its waiting commands therefore cannot choose that
/// first socket, and they follow rather than lose to server.cfg.
#[test]
fn waiting_stdin_runs_after_the_one_slot_bind_and_server_cfg() {
    let test = "waiting_stdin_runs_after_the_one_slot_bind_and_server_cfg";
    let Some(game) = game_dir_or_skip(test) else {
        return;
    };
    let game = linked_game(&game);
    std::fs::write(game.join("server.cfg"), "hostname from-server-cfg\n").expect("server config");
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("hold stdin hostport");
    let held_port = held.local_addr().expect("held port").port().to_string();
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
            .args([
                "-game",
                game.to_str().expect("UTF-8 game path"),
                "-port",
                "0",
                "-maxplayers",
                "1",
                "+ip",
                "127.0.0.1",
                "+map",
                "de_dust2",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start dedicated binary with +ip 127.0.0.1"),
    );
    let stdout = child.stdout.take().expect("stdout");
    let (lines_tx, lines_rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(stdout).lines() {
            let line = line.expect("dedicated stdout");
            all.push_str(&line);
            all.push('\n');
            let _ = lines_tx.send(line);
        }
        all
    });
    let mut stdin = child.stdin.take().expect("stdin");
    writeln!(
        stdin,
        "ip 192.0.2.7\nhostport {held_port}\nhostname from-waiting-stdin\necho waiting stdin complete"
    )
    .expect("queue waiting stdin");

    let server_ip = wait_for(&lines_rx, "Server IP address");
    let port = server_ip
        .rsplit(':')
        .next()
        .expect("address has a port")
        .parse::<u16>()
        .expect("server port");
    wait_for(&lines_rx, "listening for queries");
    wait_for(&lines_rx, "waiting stdin complete");
    writeln!(stdin, "hostname").expect("query hostname");
    wait_for(&lines_rx, "\"hostname\" is \"from-waiting-stdin\"");
    assert!(
        UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_err(),
        "stdin ip and hostport leave the first socket bound"
    );
    let query = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("query socket");
    query
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("query timeout");
    query
        .send_to(b"\xff\xff\xff\xffping\n", (Ipv4Addr::LOCALHOST, port))
        .expect("send query");
    let mut reply = [0; 16];
    assert!(
        matches!(query.recv_from(&mut reply), Ok((6, _)) if reply[..6] == *b"\xff\xff\xff\xffj\0"),
        "the bound one-slot port answers after waiting stdin"
    );
    assert_ne!(
        port.to_string(),
        held_port,
        "stdin hostport cannot select the bind"
    );

    writeln!(stdin, "quit").expect("quit");
    drop(stdin);
    let _ = child.wait();
    let _ = reader.join().expect("stdout reader");
    let _ = std::fs::remove_dir_all(game.parent().expect("test root"));
}
