//! The program itself, started with a command line and typed at through a pipe.
#![cfg(target_os = "linux")]

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::UdpSocket;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// A game folder `name` with the gfx.wad and delta.lst that a start needs.
fn folder(name: &str) -> PathBuf {
    let game = std::env::temp_dir().join(format!("tinyhlds-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&game).expect("a game folder");
    // The engine does not start without one.
    std::fs::write(game.join("gfx.wad"), "WAD3").expect("gfx.wad");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/delta.lst"),
        game.join("delta.lst"),
    )
    .expect("delta.lst");
    game
}

/// The server without a map in `game`, on a free port. It ends after 60 s at the latest.
fn command(game: &Path) -> Command {
    let free = UdpSocket::bind("127.0.0.1:0").and_then(|s| s.local_addr());
    let port = free.expect("a free port").port().to_string();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tinyhlds"));
    command
        .args(["+ip", "127.0.0.1", "-port", &port, "--run-for", "60"])
        .arg("-game")
        .arg(game);
    command
}

/// Such a server in its own folder, with pipes for its standard input and output.
fn start(name: &str) -> (Child, PathBuf) {
    let game = folder(name);
    let server = command(&game)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the server starts");
    (server, game)
}

/// Types `keys` at such a server, and returns what it prints up to its end.
fn typed(keys: &[u8]) -> String {
    let (mut server, game) = start("program");
    let mut stdin = server.stdin.take().expect("a pipe");
    stdin.write_all(keys).expect("the server reads");
    let out = server.wait_with_output().expect("the server ends");
    drop(stdin);
    let _ = std::fs::remove_dir_all(&game);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// CTextConsole::Init says so before the engine starts. Then the lines run as they were edited: a
/// backspace, the line before, a completed name, and a letter put in with the arrows.
#[test]
fn the_console_is_announced_and_edits_what_is_typed() {
    let out = typed(b"echo onx\x7fe\n\x1b[A two\nsv_gravit\t\nech three\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D\x1b[Do\nquit\n");
    assert!(out.starts_with("\nConsole initialized.\n"), "{out}");
    let lines: Vec<&str> = out.lines().map(str::trim_end).collect();
    for line in ["one", "one two", "\"sv_gravity\" is \"800\"", "three"] {
        assert!(lines.contains(&line), "no line {line:?} in {out}");
    }
}

/// ConsoleCtrlHandler only sets a flag, so a second signal does not cut the shutdown short. Both
/// are there when the stopped process goes on.
#[test]
fn a_second_signal_does_not_cut_the_shutdown_short() {
    let (mut server, game) = start("signals");
    let mut out = BufReader::new(server.stdout.take().expect("a pipe")).lines();
    let mut next = || out.next().map(|line| line.expect("a line"));
    while !next().expect("a start").contains("listening for queries") {}
    let pid = i32::try_from(server.id()).expect("a pid");
    for signal in [libc::SIGSTOP, libc::SIGINT, libc::SIGTERM, libc::SIGCONT] {
        // SAFETY: kill takes numbers alone, and the child is not reaped yet.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    }
    let rest: Vec<String> = std::iter::from_fn(next).collect();
    let status = server.wait().expect("the server ends");
    let _ = std::fs::remove_dir_all(&game);
    assert!(status.success(), "{status}: {rest:?}");
    let stopped = rest
        .iter()
        .any(|line| line.starts_with("tinyhlds: stopped"));
    assert!(stopped, "{rest:?}");
}

/// BuildCmdLine prints this to standard output and ends with -1. An error ends with the same code
/// (CSys::ErrorMessage).
#[test]
fn a_bad_command_line_ends_the_program_with_255() {
    let too_long = "x".repeat(3000);
    let runs = [
        (vec![&*too_long], "command line too long, 2048 max\n"),
        (vec!["--send-workers", "0"], ""),
    ];
    for (args, says) in runs {
        let out = Command::new(env!("CARGO_BIN_EXE_tinyhlds"))
            .args(["+ip", "127.0.0.1"])
            .args(args)
            .output()
            .expect("the program runs");
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(String::from_utf8_lossy(&out.stdout), says);
    }
}

/// A terminal for one server: what it writes, and its modes.
struct Pty {
    master: File,
    /// Kept open, so that the modes can be read after the server has ended.
    slave: OwnedFd,
    said: Receiver<Vec<u8>>,
    heard: Vec<u8>,
}

impl Pty {
    fn open(columns: u16) -> Pty {
        let (mut master, mut slave) = (0, 0);
        let size = libc::winsize {
            ws_row: 24,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty writes the two descriptors and reads `size`, which all outlive it.
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
            )
        };
        assert_eq!(opened, 0);
        // SAFETY: openpty has just made both, and nothing else owns them.
        let (master, slave) = unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        let mut reads = master.try_clone().expect("a second handle");
        let (says, said) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(n @ 1..) = reads.read(&mut bytes) {
                if says.send(bytes[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
        Pty {
            master,
            slave,
            said,
            heard: Vec::new(),
        }
    }

    /// Starts `command` with this as its controlling terminal.
    fn spawn(&self, command: &mut Command) -> Child {
        let end = || Stdio::from(self.slave.try_clone().expect("a handle"));
        command.stdin(end()).stdout(end()).stderr(end());
        // SAFETY: between fork and exec, the closure makes three system calls and no
        // allocation.
        unsafe {
            command.pre_exec(|| {
                // A shell starts its background jobs with SIGQUIT ignored, and the server
                // leaves an ignored signal alone.
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn().expect("the server starts")
    }

    /// All that was written, once it holds `text`.
    fn until(&mut self, text: &str) -> String {
        self.until_after("", text)
    }

    /// All that was written, once it holds `text` after `mark`.
    fn until_after(&mut self, mark: &str, text: &str) -> String {
        loop {
            let heard = String::from_utf8_lossy(&self.heard).into_owned();
            let from = heard.find(mark).map(|at| at + mark.len());
            if from.is_some_and(|at| heard[at..].contains(text)) {
                return heard;
            }
            let more = self.said.recv_timeout(Duration::from_secs(60));
            self.heard
                .extend(more.unwrap_or_else(|_| panic!("no {text:?} in {heard:?}")));
        }
    }

    /// Whether the terminal reads by lines and shows what is typed.
    fn cooked(&self) -> [bool; 2] {
        // SAFETY: termios is plain data that tcgetattr fills.
        let modes = unsafe {
            let mut modes: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(self.slave.as_raw_fd(), &mut modes), 0);
            modes
        };
        [libc::ICANON, libc::ECHO].map(|mode| modes.c_lflag & mode != 0)
    }
}

/// CTextConsoleUnix::Init and ShutDown around the run, the echo of each key, the width that the
/// terminal has for a list of names, and CTextConsole::Print, which puts output under the typed
/// line.
#[test]
fn the_console_of_a_terminal_takes_it_and_gives_it_back() {
    let game = folder("terminal");
    let mut pty = Pty::open(24);
    assert_eq!(pty.cooked(), [true, true]);
    let mut server = pty.spawn(&mut command(&game));
    pty.until("listening for queries");
    assert_eq!(pty.cooked(), [false, false]);
    // Two names of 15 and 16 letters do not fit side by side in 24 columns.
    pty.master.write_all(b"sv_allow\t").expect("typed");
    // The list, then the typed line again under it.
    let list = pty.until_after("sv_allowupload", "\r\nsv_allow");
    assert!(
        list.contains("sv_allow_dlfile  \r\nsv_allowdownload "),
        "{list:?}"
    );
    let pid = i32::try_from(server.id()).expect("a pid");
    // SAFETY: kill takes numbers alone, and the child is not reaped yet.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
    let wiped = "\x08 \x08".repeat("sv_allow".len());
    let stopped = format!("{wiped}tinyhlds: stopped");
    pty.until(&stopped);
    // The typed line comes back under the output.
    pty.until_after(&stopped, "\r\nsv_allow");
    assert!(server.wait().expect("the server ends").success());
    assert_eq!(pty.cooked(), [true, true]);
    let _ = std::fs::remove_dir_all(&game);
}

/// The ways out that drop nothing give the terminal back too.
#[test]
fn a_fatal_start_and_a_quit_signal_give_the_terminal_back() {
    let game = folder("terminal-fatal");
    std::fs::remove_file(game.join("gfx.wad")).expect("no wad");
    let mut pty = Pty::open(80);
    let status = pty.spawn(&mut command(&game)).wait().expect("it ends");
    assert_eq!(status.signal(), Some(libc::SIGSEGV));
    assert_eq!(pty.cooked(), [true, true]);

    std::fs::write(game.join("gfx.wad"), "WAD3").expect("gfx.wad");
    let mut server = pty.spawn(&mut command(&game));
    pty.until("listening for queries");
    let pid = i32::try_from(server.id()).expect("a pid");
    // SAFETY: kill takes numbers alone, and the child is not reaped yet.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGQUIT) }, 0);
    let status = server.wait().expect("it ends");
    assert_eq!(status.signal(), Some(libc::SIGQUIT));
    assert_eq!(pty.cooked(), [true, true]);
    let _ = std::fs::remove_dir_all(&game);
}
