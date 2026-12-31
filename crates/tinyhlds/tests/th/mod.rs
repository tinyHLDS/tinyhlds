//! A server with the plugins of `plugins/th`, and clients on it.

#[path = "../common/link.rs"]
mod links;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tinyhlds::Options;

use crate::common;
use crate::play::{Client, Server};

/// Who joins: every right, a moderator with immunity, and a plain player. All clients
/// have the address of loopback, so they are told apart by name and password.
pub const BOSS: &str = "boss";
pub const MOD: &str = "mod";
pub const USER: &str = "user";

const ADMINS: &str = r#"
[[admin]]
player_name = "boss"
password = "pw"
can = ["all"]

[[admin]]
player_name = "mod"
password = "pw"
can = ["kick", "ban", "slay", "cvar", "chat", "immunity"]
"#;

pub struct Th {
    pub server: Server,
    dir: PathBuf,
    clients: Vec<(&'static str, Client)>,
    seen: usize,
    lines: Vec<(bool, String)>,
    slots: usize,
}

/// The words of what a client was sent, without the bytes between them.
fn text_of(heard: &[u8]) -> String {
    let words: Vec<String> = heard
        .split(|b| !(32..127).contains(b))
        .filter(|w| w.len() > 3)
        .map(|w| String::from_utf8_lossy(w).into_owned())
        .collect();
    words[words.len().saturating_sub(8)..].join(" | ")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dirs");
    for entry in std::fs::read_dir(from).expect("read").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

pub fn link(from: &Path, to: &Path, skip: &[&str]) {
    for entry in std::fs::read_dir(from).expect("read").flatten() {
        let name = entry.file_name();
        if !skip.iter().any(|s| name == *s) {
            let target = entry.path().canonicalize().expect("path");
            links::link(&target, &to.join(name));
        }
    }
}

fn serve(dir: &Path, slots: usize) -> Server {
    let mut opts = Options {
        make_addons: true,
        ..common::dust2(dir.to_path_buf(), 0)
    };
    opts.cvars.retain(|(k, _)| k != "maxplayers");
    opts.cvars
        .push(("maxplayers".to_string(), slots.to_string()));
    let server = Server::with(opts);
    // Commands of the game log in the lines a test reads.
    server.console("log on");
    server.console("mp_logecho 1");
    server.console("mp_autokick 0");
    server
}

impl Th {
    /// A game folder of the test's own with the plugins, the server, and `who` on it.
    pub fn start(test: &str, who: &[&'static str]) -> Option<Th> {
        let started = Th::start_with(test, who, &[], 32);
        if started.is_none() {
            eprintln!("skipped {test}: no game folder");
        }
        started
    }

    pub fn start_with(
        test: &str,
        who: &[&'static str],
        files: &[(&str, &str)],
        slots: usize,
    ) -> Option<Th> {
        let Some(real) = common::game_dir_or_skip(test) else {
            eprintln!("skipped {test}: no game folder");
            return None;
        };
        let top = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("th-{test}"));
        let _ = std::fs::remove_dir_all(&top);
        let dir = top.join("cstrike");
        std::fs::create_dir_all(&dir).expect("game dir");
        let skip = ["addons", "logs", "qconsole.log", "listip.cfg", "banned.cfg"];
        link(&real, &dir, &skip);
        link(real.parent().expect("a parent"), &top, &["cstrike"]);
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/th");
        let addons = dir.join("addons/th");
        copy(&shipped, &addons);
        for (name, text) in [("configs/admins.toml", ADMINS)].iter().chain(files) {
            let path = addons.join(name);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("dirs");
            std::fs::write(path, text).expect("write");
        }
        let mut th = Th {
            server: serve(&dir, slots),
            dir,
            clients: Vec::new(),
            seen: 0,
            lines: Vec::new(),
            slots,
        };
        for name in who {
            th.join(name);
        }
        Some(th)
    }

    /// `name` joins the team (1: terrorists, 2: counter-terrorists) and plays: its client
    /// sends usercmds from now on.
    #[allow(dead_code)]
    pub fn play(&mut self, name: &str, team: u8) {
        self.client(name).moves = true;
        self.wait(10);
        for command in [format!("jointeam {team}"), "joinclass 1".to_string()] {
            self.client(name).send(&command);
            self.wait(10);
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join("addons/th").join(name)
    }

    pub fn join(&mut self, name: &'static str) {
        let password = match name {
            USER => "",
            _ => "\\_pw\\pw",
        };
        let mut client = self
            .server
            .client_with(&format!("\\name\\{name}{password}"));
        client.join();
        self.clients.push((name, client));
    }

    /// `name` connects with `protocol` and `ticket` and joins, or gives what it was told.
    #[allow(dead_code)]
    pub fn join_as(
        &mut self,
        name: &'static str,
        protocol: u8,
        ticket: &[u8],
    ) -> Result<(), String> {
        let userinfo = format!("\\name\\{name}");
        let mut client = self.server.client_as(&userinfo, protocol, ticket)?;
        client.join();
        self.clients.push((name, client));
        Ok(())
    }

    /// The server stops, `gone` is deleted from the game folder, and it starts again.
    pub fn restart(self, gone: &[&str]) -> Th {
        let Th {
            server, dir, slots, ..
        } = self;
        server.stop();
        for name in gone {
            let _ = std::fs::remove_file(dir.join(name));
        }
        Th {
            server: serve(&dir, slots),
            dir,
            clients: Vec::new(),
            seen: 0,
            lines: Vec::new(),
            slots,
        }
    }

    /// The first client of this name.
    pub fn client(&mut self, name: &str) -> &mut Client {
        if name == USER {
            return self.client_last(name);
        }
        &mut self
            .clients
            .iter_mut()
            .find(|(n, _)| *n == name)
            .expect("such a client")
            .1
    }

    /// The client of this name that joined last.
    pub fn client_last(&mut self, name: &str) -> &mut Client {
        &mut self
            .clients
            .iter_mut()
            .rfind(|(n, _)| *n == name)
            .expect("such a client")
            .1
    }

    /// Sends what `name` types, and waits until it is told `answer`.
    pub fn run(&mut self, name: &str, command: &str, answer: &str) {
        self.client(name).heard.clear();
        self.client(name).send(command);
        self.hear(name, answer, command);
    }

    /// Waits until `name` is told `answer`.
    pub fn hear(&mut self, name: &str, answer: &str, after: &str) {
        let at = self
            .clients
            .iter()
            .rposition(|(n, _)| *n == name)
            .expect("such a client");
        let start = Instant::now();
        while !self.clients[at].1.has(answer) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{after:?}: {name} never got {answer:?}: {:?}\n{:#?}",
                text_of(&self.clients[at].1.heard),
                &self.lines[self.lines.len().saturating_sub(4)..]
            );
            self.wait(1);
        }
    }

    /// The server's lines up to the last wait: true for one of its own prints.
    #[allow(dead_code)]
    pub fn lines(&self) -> &[(bool, String)] {
        &self.lines
    }

    /// Lets the server and the clients run `steps` times 50 ms.
    pub fn wait(&mut self, steps: u32) {
        let clients = &mut self.clients;
        let lines = &mut self.lines;
        self.server.run_until(30, |_, all, tick| {
            clients.iter_mut().for_each(|(_, c)| c.pump());
            lines.clear();
            lines.extend_from_slice(all);
            tick + 1 >= steps
        });
    }

    /// Every line so far with `text`.
    pub fn all(&self, text: &str) -> Vec<String> {
        let with = self.lines.iter().filter(|(_, l)| l.contains(text));
        with.map(|(_, l)| l.clone()).collect()
    }

    /// Waits for a new line of the server with `text`.
    pub fn line(&mut self, text: &str) -> String {
        let start = Instant::now();
        loop {
            let found = self
                .lines
                .iter()
                .skip(self.seen)
                .position(|(_, l)| l.contains(text));
            if let Some(at) = found {
                self.seen += at + 1;
                return self.lines[self.seen - 1].1.clone();
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no line with {text:?} in {:#?}",
                &self.lines[self.lines.len().saturating_sub(6)..]
            );
            self.wait(1);
        }
    }

    /// Types `command` on the server console and waits for a line with `text`.
    pub fn server_command(&mut self, command: &str, text: &str) {
        self.wait(2);
        self.seen = self.lines.len();
        self.server.console(command);
        self.line(text);
    }

    /// Stops the server; a script error fails the test.
    pub fn stop(self) -> Vec<(bool, String)> {
        let lines = self.server.stop();
        let errors: Vec<_> = lines
            .iter()
            .filter(|(e, l)| *e && l.contains("tinyhlds:") && !common::slow_frame(l))
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        lines
    }
}

/// Runs `test` on a thread of its own, so a server that hangs fails it.
#[allow(dead_code)]
pub fn within(seconds: u64, test: impl FnOnce() + Send + 'static) {
    let (done, wait) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        test();
        let _ = done.send(());
    });
    match wait.recv_timeout(Duration::from_secs(seconds)) {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the server hangs"),
        Err(_) => std::panic::resume_unwind(thread.join().expect_err("a panic")),
    }
}
