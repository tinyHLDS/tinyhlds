//! The thread that talks to Steam. The server sends it requests and takes events from it
//! without ever waiting.

use std::path::PathBuf;
use std::sync::mpsc::{
    channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError,
};
use std::time::{Duration, Instant};

use crate::callbacks::{self, Callback};
use crate::ffi::Library;

/// The game Steam is told the server runs: Counter-Strike.
const APP_ID: u32 = 10;
/// k_unServerFlagSecure.
const FLAG_SECURE: u32 = 2;
/// The seconds between two heartbeats that cstrike asks for.
const HEARTBEAT: i32 = 400;
/// Incoming packets that wait for the thread; more are lost, as on a slow line.
const PACKETS: usize = 256;
/// The longest packet in either direction.
const PACKET_MAX: usize = 16 * 1024;
/// How long the thread sleeps between two looks at Steam.
const PACE: Duration = Duration::from_millis(10);
const CALLBACK_PACE: Duration = Duration::from_millis(100);
/// How long the end of the server waits for the logoff.
const END_WAIT: Duration = Duration::from_secs(3);

/// What one logon needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The places of the library, the first that exists is used.
    pub libraries: Vec<PathBuf>,
    /// The address the server is bound to, 0 for all.
    pub ip: u32,
    pub game_port: u16,
    pub steam_port: u16,
    pub secure: bool,
    pub list: bool,
    pub version: String,
    pub product: String,
    pub mod_dir: String,
    pub description: String,
}

/// What Steam shows of the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub max_players: i32,
    pub bots: i32,
    pub name: String,
    pub map: String,
    pub tags: String,
    pub password: bool,
    /// The key values, when they changed.
    pub rules: Option<Vec<(String, String)>>,
    /// Id, name and score of each player Steam knows.
    pub players: Vec<(u64, String, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Accepted(u64),
    Refused,
    /// There is no session with Steam.
    Unavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// A line for the console.
    Line(String),
    /// Steam cannot be used; the line says why.
    Unavailable(String),
    /// The thread has stopped. Every [`Worker::take`] says so from then on.
    Gone,
    State {
        id: u64,
        secure: bool,
        connected: bool,
    },
    Ticket {
        token: u64,
        verdict: Verdict,
    },
    Approve(u64),
    /// Steam refuses a player it had taken.
    Deny {
        id: u64,
        text: String,
    },
    /// A packet to send on the game socket.
    Send {
        data: Vec<u8>,
        ip: u32,
        port: u16,
    },
}

enum Request {
    Start(Box<Session>),
    Stop,
    #[cfg(feature = "fake")]
    Die,
    Details(Box<Details>),
    Authenticate {
        token: u64,
        ip: u32,
        ticket: Vec<u8>,
    },
    Disconnect(u64),
}

struct Packet {
    data: Vec<u8>,
    ip: u32,
    port: u16,
}

/// Where the network thread puts the packets that are Steam's.
#[derive(Debug, Clone)]
pub struct PacketSink(SyncSender<Packet>);

impl PacketSink {
    pub fn send(&self, data: &[u8], ip: u32, port: u16) {
        if data.len() <= PACKET_MAX {
            let _ = self.0.try_send(Packet {
                data: data.to_vec(),
                ip,
                port,
            });
        }
    }
}

/// Every sink of one server feeds the same thread.
impl PartialEq for PacketSink {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

pub struct Worker {
    requests: Option<Sender<Request>>,
    events: Receiver<Event>,
    packets: PacketSink,
    /// Closed when the thread has ended.
    ended: Receiver<()>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Worker")
    }
}

impl Worker {
    /// Starts the thread, which loads nothing until [`Worker::start_session`]. None where no
    /// thread can start.
    pub fn start() -> Option<Self> {
        let (requests, taken) = channel();
        let (give, events) = channel();
        let (packets, incoming) = sync_channel(PACKETS);
        let (ending, ended) = channel();
        std::thread::Builder::new()
            .name("steam".into())
            .spawn(move || {
                run(&taken, &incoming, &give);
                drop(ending);
            })
            .ok()?;
        Some(Self {
            requests: Some(requests),
            events,
            packets: PacketSink(packets),
            ended,
        })
    }

    fn request(&self, request: Request) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(request);
        }
    }

    /// Logs on, after it has logged off a session that runs.
    pub fn start_session(&self, session: Session) {
        self.request(Request::Start(Box::new(session)));
    }

    pub fn stop_session(&self) {
        self.request(Request::Stop);
    }

    pub fn details(&self, details: Details) {
        self.request(Request::Details(Box::new(details)));
    }

    /// Asks Steam about a ticket. The answer is an [`Event::Ticket`] with `token`.
    pub fn authenticate(&self, token: u64, ip: u32, ticket: Vec<u8>) {
        self.request(Request::Authenticate { token, ip, ticket });
    }

    /// Ends the session of a player.
    pub fn disconnect(&self, id: u64) {
        self.request(Request::Disconnect(id));
    }

    pub fn packets(&self) -> PacketSink {
        self.packets.clone()
    }

    /// The next event that is ready, without waiting.
    pub fn take(&self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            // Only a panic ends the thread while its handle lives.
            Err(TryRecvError::Disconnected) => Some(Event::Gone),
        }
    }

    /// Ends the thread as a fault would, for tests.
    #[cfg(feature = "fake")]
    pub fn die(&self) {
        self.request(Request::Die);
    }
}

impl Drop for Worker {
    /// Logs off, and waits a short time for it, so that the process does not end first.
    fn drop(&mut self) {
        self.requests = None;
        let _ = self.ended.recv_timeout(END_WAIT);
    }
}

/// A logon that runs.
struct Running {
    library: Library,
    session: Session,
    /// Whether the first answer of the logon has come.
    answered: bool,
    state: (u64, bool, bool),
    next_callbacks: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.library.heartbeats(false);
        self.library.log_off();
    }
}

fn run(requests: &Receiver<Request>, packets: &Receiver<Packet>, events: &Sender<Event>) {
    let mut running: Option<Running> = None;
    let mut buffer = vec![0; PACKET_MAX];
    loop {
        let request = if running.is_some() {
            requests.recv_timeout(PACE)
        } else {
            requests.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match request {
            Ok(Request::Start(session)) => {
                running = None;
                match open(*session) {
                    Ok(new) => running = Some(new),
                    Err(line) => {
                        let _ = events.send(Event::Unavailable(line));
                    }
                }
            }
            Ok(Request::Stop) => running = None,
            #[cfg(feature = "fake")]
            Ok(Request::Die) => panic!("the test ends the steam thread"),
            Ok(Request::Details(details)) => {
                if let Some(running) = &mut running {
                    apply(running, *details, events);
                }
            }
            Ok(Request::Authenticate { token, ip, ticket }) => {
                let verdict = match &mut running {
                    Some(running) => running
                        .library
                        .authenticate(ip, &ticket)
                        .map_or(Verdict::Refused, Verdict::Accepted),
                    None => Verdict::Unavailable,
                };
                let _ = events.send(Event::Ticket { token, verdict });
            }
            Ok(Request::Disconnect(id)) => {
                if let Some(running) = &mut running {
                    running.library.disconnect(id);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // Without a session the packets have nowhere to go.
        for packet in packets.try_iter().take(PACKETS) {
            if let Some(running) = &mut running {
                running
                    .library
                    .incoming_packet(&packet.data, packet.ip, packet.port);
            }
        }
        if let Some(running) = &mut running {
            poll(running, events);
            for _ in 0..PACKETS {
                let Some((len, ip, port)) = running.library.outgoing_packet(&mut buffer) else {
                    break;
                };
                let data = buffer[..len].to_vec();
                let _ = events.send(Event::Send { data, ip, port });
            }
        }
    }
}

fn open(session: Session) -> Result<Running, String> {
    let Some(path) = session.libraries.iter().find(|path| path.is_file()) else {
        return Err(format!(
            "Steam: no {} found (see steam.toml), running without Steam.\n",
            crate::LIBRARY
        ));
    };
    let fail = |why: String| {
        let why = why.replace('\n', " ");
        format!("Steam: {}: {why}, running without Steam.\n", path.display())
    };
    let mut library = Library::open(path, session.ip, session.steam_port).map_err(fail)?;
    let flags = if session.secure { FLAG_SECURE } else { 0 };
    if !library.init(
        session.ip,
        session.game_port,
        flags,
        APP_ID,
        &session.version,
    ) {
        return Err(fail("the game server did not start".into()));
    }
    library.set_product(&session.product);
    library.set_mod_dir(&session.mod_dir);
    library.set_dedicated();
    library.set_description(&session.description);
    library.log_on_anonymous();
    if session.list {
        library.heartbeats(true);
        library.heartbeat_interval(HEARTBEAT);
    }
    Ok(Running {
        library,
        session,
        answered: false,
        state: (0, false, false),
        next_callbacks: Instant::now(),
    })
}

fn apply(running: &mut Running, details: Details, events: &Sender<Event>) {
    let library = &mut running.library;
    library.set_max_players(details.max_players);
    library.set_bot_count(details.bots);
    library.set_server_name(&details.name);
    library.set_map_name(&details.map);
    library.set_tags(&details.tags);
    library.set_password(details.password);
    library.set_description(&running.session.description);
    if let Some(rules) = details.rules {
        library.clear_key_values();
        for (key, value) in rules {
            library.set_key_value(&key, &value);
        }
    }
    for (id, name, score) in details.players {
        library.update_user(id, &name, score);
    }
    if library.restart_requested() {
        let _ = events.send(Event::Line(
            "Your server is out of date.  Please update and restart.\n".into(),
        ));
    }
}

/// The callbacks that wait, and the state of the session when it changed.
fn poll(running: &mut Running, events: &Sender<Event>) {
    let now = Instant::now();
    if now < running.next_callbacks {
        return;
    }
    running.next_callbacks = now + CALLBACK_PACE;
    let line = |text: &str| {
        let _ = events.send(Event::Line(text.to_string()));
    };
    for _ in 0..PACKETS {
        let Some((id, data)) = running.library.callback() else {
            break;
        };
        match callbacks::parse(id, &data) {
            Some(Callback::Connected) => {
                line(if running.answered {
                    "Reconnected to Steam servers.\n"
                } else {
                    "Connection to Steam servers successful.\n"
                });
                running.answered = true;
            }
            Some(Callback::ConnectFailure(result)) if !running.answered => {
                if result == callbacks::SERVICE_UNAVAILABLE {
                    line("Connection to Steam servers successful (SU).\n");
                    if running.session.secure {
                        line("   VAC secure mode not available.\n");
                    }
                } else {
                    line("Could not establish connection to Steam servers.\n");
                }
                running.answered = true;
            }
            Some(Callback::ConnectFailure(_) | Callback::Disconnected) | None => {}
            Some(Callback::Policy { secure }) => line(if secure {
                "   VAC secure mode is activated.\n"
            } else {
                "   VAC secure mode disabled.\n"
            }),
            Some(Callback::Approve(id)) => {
                let _ = events.send(Event::Approve(id));
            }
            Some(Callback::Deny { id, reason, text }) => {
                if let Some(text) = callbacks::deny_text(reason, &text) {
                    let _ = events.send(Event::Deny { id, text });
                }
            }
        }
    }
    let library = &mut running.library;
    let state = (library.steam_id(), library.secure(), library.logged_on());
    if state != running.state {
        running.state = state;
        let (id, secure, connected) = state;
        let _ = events.send(Event::State {
            id,
            secure,
            connected,
        });
    }
}
